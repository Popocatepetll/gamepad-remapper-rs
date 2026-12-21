//! (8.82) The virtual controller, made through /dev/uhid: we describe a HID device to the
//! kernel, and from then on games see a real-looking gamepad that we feed with reports.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::mem::size_of;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;

use anyhow::{Context, Result};

use crate::config::Config;
use crate::sinput::{self, FEATURES_PAYLOAD_SIZE, HID_DESCRIPTOR, INPUT_REPORT_SIZE};

/// (8.83) Message types from linux/uhid.h. CREATE2 makes the device, INPUT2 sends it a
/// report, and OUTPUT is the kernel passing on something a game wrote to the device.
const UHID_OUTPUT: u32 = 6;
const UHID_CREATE2: u32 = 11;
const UHID_INPUT2: u32 = 12;

/// (8.84) The bus, vendor and product the virtual pad claims: USB, and the vendor and
/// product ids SInput devices use, which is how games recognise the protocol.
const BUS_USB: u16 = 0x03;
const VENDOR_ID: u32 = 0x2E8A;
const PRODUCT_ID: u32 = 0x10C6;

/// (8.85) uhid's fixed buffer size for descriptors and reports.
const DATA_MAX: usize = 4096;

/// (8.86) struct uhid_create2_req, field by field. packed, because the kernel's struct has
/// no padding: rd_size sits right after the 64-byte uniq field.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Create2 {
    // (8.87) name, phys and uniq are C strings in fixed buffers of the kernel's sizes.
    name: [u8; 128],
    phys: [u8; 64],
    uniq: [u8; 64],
    // (8.88) The report descriptor's length, then the descriptor itself in rd_data.
    rd_size: u16,
    bus: u16,
    vendor: u32,
    product: u32,
    version: u32,
    country: u32,
    rd_data: [u8; DATA_MAX],
}

/// (8.89) struct uhid_input2_req: the length of the report, then the report.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Input2 {
    size: u16,
    data: [u8; DATA_MAX],
}

/// (8.90) The part of uhid_event after the type: one of the request structs, depending on
/// the type. `raw` is the largest member and gives the union the kernel's size.
#[repr(C, packed)]
#[derive(Clone, Copy)]
union Payload {
    create2: Create2,
    input2: Input2,
    raw: [u8; PAYLOAD_SIZE],
}

/// (8.91) struct uhid_event: a u32 type, then the payload.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Event {
    kind: u32,
    payload: Payload,
}

/// (8.92) The size of the kernel's payload union. Our Payload must be exactly this big.
const PAYLOAD_SIZE: usize = 4376;
const EVENT_SIZE: usize = size_of::<Event>();
/// (8.93) Checked while compiling: if our layout differs from the kernel's by one byte, the
/// kernel would read our fields in the wrong places, so the build fails instead.
const _: () = assert!(EVENT_SIZE == 4380, "our Event must be as big as the kernel's struct uhid_event");
const _: () = assert!(size_of::<Create2>() == 4372);

impl Event {
    /// (8.94) An all-zero message of one type. Zero is a valid value for every field, and
    /// the kernel expects unused bytes to be zero.
    fn new(kind: u32) -> Event {
        // (8.95) SAFETY: Event holds only integers and byte arrays, for which all zeros is
        // valid.
        let mut event: Event = unsafe { std::mem::zeroed() };
        event.kind = kind;
        event
    }

    /// (8.96) The message as the bytes we write to /dev/uhid.
    fn as_bytes(&self) -> &[u8] {
        // (8.97) SAFETY: Event is plain data with no padding (packed), so all EVENT_SIZE
        // bytes are initialised, and the slice borrows self, so it cannot outlive it.
        unsafe { std::slice::from_raw_parts((self as *const Event).cast::<u8>(), EVENT_SIZE) }
    }
}

/// (8.98) Copy text into a fixed C string field. It is cut to leave room for the closing
/// zero, so a long name can never run past the field.
fn copy_text(field: &mut [u8], text: &str) {
    field.fill(0);
    let n = text.len().min(field.len() - 1);
    field[..n].copy_from_slice(&text.as_bytes()[..n]);
}

/// (8.99) The answer to a features request: report id 2, command 2, then the 24 byte
/// payload, padded to 64 bytes.
pub fn features_reply(payload: &[u8; FEATURES_PAYLOAD_SIZE]) -> [u8; 64] {
    let mut reply = [0u8; 64];
    reply[0] = 0x02;
    reply[1] = 0x02;
    reply[2..2 + FEATURES_PAYLOAD_SIZE].copy_from_slice(payload);
    reply
}

/// (8.100) Is this output report a game asking "what can you do?" (report id 3, command 2)?
pub fn is_features_request(data: &[u8]) -> bool {
    data.len() >= 2 && data[0] == 0x03 && data[1] == 0x02
}

/// (8.101) The open /dev/uhid file, which is the virtual device: closing it removes the
/// device. The features answer is built once, when the pad is created, because a game asks
/// for it only when it opens the pad.
pub struct VirtualPad {
    file: File,
    features: [u8; 64],
}

impl VirtualPad {
    /// (8.102) Open /dev/uhid and ask the kernel to create our gamepad.
    pub fn create(config: &Config) -> Result<VirtualPad> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            // (8.103) Non-blocking, so that handle_requests can read until nothing is left
            // and return.
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/uhid")
            .context("cannot open /dev/uhid (see the README about permissions)")?;

        let mut event = Event::new(UHID_CREATE2);
        // (8.104) SAFETY: the message is a CREATE2, so create2 is the member the kernel
        // will read.
        let create = unsafe { &mut event.payload.create2 };
        copy_text(&mut create.name, "Remapped Gamepad");
        // (8.105) uniq is the id the system lists for this device. The serial a game reads
        // is a separate thing, in the features answer.
        copy_text(&mut create.uniq, "000000000002");
        create.rd_size = HID_DESCRIPTOR.len() as u16;
        create.bus = BUS_USB;
        create.vendor = VENDOR_ID;
        create.product = PRODUCT_ID;
        create.rd_data[..HID_DESCRIPTOR.len()].copy_from_slice(HID_DESCRIPTOR);

        let mut pad = VirtualPad {
            file,
            features: features_reply(&sinput::build_features_payload(
                &config.derive_features(),
                &config.output_config(),
                config.gyro_max,
            )),
        };
        // (8.106) Writing the CREATE2 message is what makes the device appear.
        pad.file.write_all(event.as_bytes()).context("the kernel refused to create the virtual device")?;
        Ok(pad)
    }

    /// (8.107) The file descriptor, so the event loop can tell us when a game writes to the
    /// pad.
    pub fn fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }

    /// (8.108) Send one input report: the controller's current state.
    pub fn send_report(&mut self, report: &[u8; INPUT_REPORT_SIZE]) -> io::Result<()> {
        self.send_data(report)
    }

    /// (8.109) Wrap 64 bytes in an INPUT2 message and write it.
    fn send_data(&mut self, data: &[u8; 64]) -> io::Result<()> {
        let mut event = Event::new(UHID_INPUT2);
        // (8.110) SAFETY: the message is an INPUT2, so input2 is the member the kernel will
        // read.
        let input = unsafe { &mut event.payload.input2 };
        input.size = data.len() as u16;
        input.data[..data.len()].copy_from_slice(data);
        self.file.write_all(event.as_bytes())
    }

    /// (8.111) Read every message the kernel has for us. A features request gets our
    /// answer, anything else (rumble, LEDs) is logged and ignored.
    pub fn handle_requests(&mut self) -> io::Result<()> {
        let mut buffer = [0u8; EVENT_SIZE];
        loop {
            match self.file.read(&mut buffer) {
                Ok(n) if n >= 4 => {
                    let kind = u32::from_ne_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]);
                    // (8.112) struct uhid_output_req: 4096 bytes of data, then its real
                    // length as a u16.
                    if kind == UHID_OUTPUT {
                        let data = &buffer[4..4 + DATA_MAX];
                        let size = u16::from_ne_bytes([buffer[4 + DATA_MAX], buffer[5 + DATA_MAX]]) as usize;
                        let data = &data[..size.min(DATA_MAX)];
                        if is_features_request(data) {
                            let reply = self.features;
                            self.send_data(&reply)?;
                        } else {
                            log::debug!("ignoring an output report of {size} bytes");
                        }
                    }
                }
                // (8.113) A message too short to have a type: nothing more to read.
                Ok(_) => return Ok(()),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (8.114) The reply starts with report 2 and command 2, carries the payload, and is
    /// zero after it.
    #[test]
    fn the_features_reply_is_wrapped_in_its_header() {
        let payload = [0xAB; FEATURES_PAYLOAD_SIZE];
        let reply = features_reply(&payload);
        assert_eq!(&reply[..2], &[0x02, 0x02]);
        assert_eq!(&reply[2..26], &payload);
        assert!(reply[26..].iter().all(|&b| b == 0));
    }

    /// (8.115) Only report 3 with command 2 is a features request, and a short report is
    /// not one.
    #[test]
    fn only_the_right_output_report_counts_as_a_features_request() {
        assert!(is_features_request(&[0x03, 0x02, 0, 0]));
        assert!(!is_features_request(&[0x03, 0x01]), "another command");
        assert!(!is_features_request(&[0x04, 0x02]), "another report");
        assert!(!is_features_request(&[0x03]), "too short to hold a command");
        assert!(!is_features_request(&[]));
    }

    /// (8.116) The bytes we write match the kernel's layout: the type first, the name at
    /// offset 4, and the descriptor at offset 280.
    #[test]
    fn a_created_request_starts_with_its_kind_and_carries_the_descriptor() {
        let mut event = Event::new(UHID_CREATE2);
        let create = unsafe { &mut event.payload.create2 };
        copy_text(&mut create.name, "Pad");
        create.rd_data[..3].copy_from_slice(&[1, 2, 3]);

        let bytes = event.as_bytes();
        assert_eq!(bytes.len(), 4380);
        assert_eq!(u32::from_ne_bytes(bytes[..4].try_into().unwrap()), UHID_CREATE2);
        assert_eq!(&bytes[4..8], b"Pad\0");
        assert_eq!(&bytes[280..283], &[1, 2, 3]);
    }

    /// (8.117) A name longer than the field is cut, and the last byte stays the closing
    /// zero.
    #[test]
    fn long_names_are_cut_not_overflowed() {
        let mut field = [0xFFu8; 8];
        copy_text(&mut field, "a very long name");
        assert_eq!(&field, b"a very \0");
    }
}
