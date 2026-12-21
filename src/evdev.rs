//! (5.2) Reading a real input device through Linux's evdev interface: every key, button and
//! axis change arrives as a fixed-size record read from /dev/input/eventN.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::mem::size_of;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use anyhow::{Context, Result};

use crate::state::AxisRange;

/// (5.3) Event types from input-event-codes.h. Keys and buttons, relative axes (a mouse)
/// and absolute axes (a stick) are all we use. Type 0, EV_SYN, only marks the end of a
/// batch.
pub const EV_KEY: u16 = 0x01;
pub const EV_REL: u16 = 0x02;
pub const EV_ABS: u16 = 0x03;

/// (5.4) One record from the device, without its timestamp: what kind of thing changed,
/// which one, and its new value (for a key: 1 pressed, 0 released, 2 auto-repeat).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputEvent {
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

/// (5.5) The kernel's struct input_event is a timeval followed by type (u16), code (u16)
/// and value (i32). The timeval is 16 bytes on a 64-bit machine, so a record is 24 bytes.
const TIMESTAMP_SIZE: usize = size_of::<libc::timeval>();
const EVENT_SIZE: usize = TIMESTAMP_SIZE + 2 + 2 + 4;

impl InputEvent {
    /// (5.6) Split a buffer of raw bytes into events. chunks_exact only hands over whole
    /// records, so a partial record at the end is dropped instead of being misread.
    pub fn parse_all(bytes: &[u8]) -> impl Iterator<Item = InputEvent> + '_ {
        bytes.chunks_exact(EVENT_SIZE).map(|raw| {
            // (5.7) Skip the timestamp. The fields are in the machine's own byte order, so
            // from_ne_bytes.
            let fields = &raw[TIMESTAMP_SIZE..];
            InputEvent {
                kind: u16::from_ne_bytes([fields[0], fields[1]]),
                code: u16::from_ne_bytes([fields[2], fields[3]]),
                value: i32::from_ne_bytes([fields[4], fields[5], fields[6], fields[7]]),
            }
        })
    }
}

/// (5.8) Build an ioctl request number the way the kernel's _IOC macro does: direction in
/// the top two bits, the size of the argument, the type letter ('E' for evdev) and the
/// number. libc does not export the EVIOC macros, so we compute them here, at compile time.
const fn ioctl_number(direction: u32, number: u32, size: usize) -> libc::Ioctl {
    const SIZE_SHIFT: u32 = 16;
    const TYPE_SHIFT: u32 = 8;
    const DIR_SHIFT: u32 = 30;
    ((direction << DIR_SHIFT) | ((size as u32) << SIZE_SHIFT) | (('E' as u32) << TYPE_SHIFT) | number) as libc::Ioctl
}
/// (5.9) Directions as seen from the program: write passes data to the kernel, read gets
/// data back.
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;

/// (5.10) EVIOCGRAB: with an argument of 1, only we receive this device's events. The
/// desktop and games stop seeing the real pad and see only the virtual one.
const EVIOCGRAB: libc::Ioctl = ioctl_number(IOC_WRITE, 0x90, size_of::<libc::c_int>());

/// (5.11) EVIOCGABS(axis): ask for an absolute axis's range. The axis code is part of the
/// request number, so each axis has its own.
fn eviocgabs(axis_code: u16) -> libc::Ioctl {
    ioctl_number(IOC_READ, 0x40 + u32::from(axis_code), size_of::<libc::input_absinfo>())
}

/// (5.12) An open event file of a real device. Closing the file (dropping this) also
/// releases a grab.
pub struct EvdevDevice {
    file: File,
}

impl EvdevDevice {
    /// (5.13) Open a device by path. The error names the path and the two usual reasons it
    /// fails.
    pub fn open(path: impl AsRef<Path>, grab: bool, nonblocking: bool) -> Result<EvdevDevice> {
        let path = path.as_ref();
        let mut options = OpenOptions::new();
        options.read(true);
        if nonblocking {
            // (5.14) Non-blocking: reading a quiet device returns WouldBlock at once
            // instead of waiting, so one idle pad cannot stop the whole program.
            options.custom_flags(libc::O_NONBLOCK);
        }
        let file = options
            .open(path)
            .with_context(|| format!("cannot open {} (is it plugged in, and are you allowed to read it?)", path.display()))?;
        let device = EvdevDevice { file };

        // (5.15) Take the device for ourselves (see EVIOCGRAB).
        if grab {
            // (5.16) SAFETY: the file descriptor is open for as long as `device` lives, and
            // EVIOCGRAB takes a plain int by value.
            let result = unsafe { libc::ioctl(device.fd(), EVIOCGRAB, 1 as libc::c_int) };
            if result < 0 {
                return Err(io::Error::last_os_error())
                    .with_context(|| format!("cannot grab {}", path.display()));
            }
        }
        Ok(device)
    }

    /// (5.17) The raw file descriptor, for ioctl and for epoll.
    pub fn fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }

    /// (5.18) The range the device reports for one absolute axis, for configs that do not
    /// give one.
    pub fn abs_range(&self, axis_code: u16) -> io::Result<AxisRange> {
        // (5.19) SAFETY: input_absinfo is six plain integers, and all zeros is a valid
        // value for it.
        let mut info: libc::input_absinfo = unsafe { std::mem::zeroed() };
        // (5.20) SAFETY: the request number carries the size of input_absinfo, and `info`
        // is exactly that type, so the kernel writes only into memory we own.
        let result = unsafe { libc::ioctl(self.fd(), eviocgabs(axis_code), &mut info as *mut libc::input_absinfo) };
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(AxisRange::new(info.minimum, info.maximum))
    }

    /// (5.21) Read as many whole events as fit into `buffer`. Turning them into InputEvents
    /// is parse_all's job.
    pub fn read_raw(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.file.read(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (5.22) The numbers the kernel's C macros EVIOCGRAB and EVIOCGABS give, so a slip in
    /// ioctl_number shows up here and not as a strange ioctl error.
    #[test]
    fn ioctl_numbers_match_the_kernel_headers() {
        assert_eq!(EVIOCGRAB as u64, 0x4004_4590);
        assert_eq!(eviocgabs(0) as u64, 0x8018_4540);
        assert_eq!(eviocgabs(0x10) as u64, 0x8018_4550);
    }

    /// (5.23) Two events written by hand into a buffer come back out with the right type,
    /// code and value.
    #[test]
    fn events_are_picked_out_of_a_buffer() {
        let mut bytes = vec![0u8; EVENT_SIZE * 2];
        bytes[TIMESTAMP_SIZE..TIMESTAMP_SIZE + 2].copy_from_slice(&EV_KEY.to_ne_bytes());
        bytes[TIMESTAMP_SIZE + 2..TIMESTAMP_SIZE + 4].copy_from_slice(&0x130u16.to_ne_bytes());
        bytes[TIMESTAMP_SIZE + 4..TIMESTAMP_SIZE + 8].copy_from_slice(&1i32.to_ne_bytes());
        let at = EVENT_SIZE + TIMESTAMP_SIZE;
        bytes[at..at + 2].copy_from_slice(&EV_ABS.to_ne_bytes());
        bytes[at + 2..at + 4].copy_from_slice(&1u16.to_ne_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&(-5i32).to_ne_bytes());

        let events: Vec<_> = InputEvent::parse_all(&bytes).collect();
        assert_eq!(
            events,
            [
                InputEvent { kind: EV_KEY, code: 0x130, value: 1 },
                InputEvent { kind: EV_ABS, code: 1, value: -5 },
            ]
        );
    }
}
