//! (10.1) A pretend Xbox-style pad made with /dev/uinput, for testing hot-plugging without
//! pulling a real cable. It points a symlink at its event file, so a config can name the
//! symlink as its source, then taps A and sweeps the left stick and trigger until it is
//! stopped or its time is up. Run: cargo run --example fake_pad -- /tmp/fakepads/pad
//! [seconds]

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::mem::size_of;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// (10.2) The event types we send: the end-of-batch marker, keys, and absolute axes.
const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;

const BTN_SOUTH: u16 = 0x130;
/// (10.3) The buttons an Xbox 360 pad reports: A, B, X, Y, the bumpers, select, start, mode
/// and the two stick clicks.
const KEYS: [u16; 11] = [0x130, 0x131, 0x133, 0x134, 0x136, 0x137, 0x13a, 0x13b, 0x13c, 0x13d, 0x13e];
/// (10.4) The two axes the fake pad moves: the left stick's x and the left trigger.
const ABS_X: u16 = 0;
const ABS_Z: u16 = 2;
/// (10.5) Every axis the fake pad claims, with the range a real Xbox 360 pad reports.
const AXES: [(u16, i32, i32); 8] = [
    (0, -32768, 32767), // (10.6) ABS_X, left stick x
    (1, -32768, 32767), // (10.7) ABS_Y, left stick y
    (2, 0, 255), // (10.8) ABS_Z, left trigger
    (3, -32768, 32767), // (10.9) ABS_RX, right stick x
    (4, -32768, 32767), // (10.10) ABS_RY, right stick y
    (5, 0, 255), // (10.11) ABS_RZ, right trigger
    (0x10, -1, 1), // (10.12) ABS_HAT0X, d-pad left and right
    (0x11, -1, 1), // (10.13) ABS_HAT0Y, d-pad up and down
];

/// (10.14) The same request numbers as in evdev.rs, but with uinput's type letter 'U'.
const fn ioctl(direction: u32, number: u32, size: usize) -> libc::Ioctl {
    ((direction << 30) | ((size as u32) << 16) | (('U' as u32) << 8) | number) as libc::Ioctl
}
/// (10.15) Directions: no data, data to the kernel, data from the kernel.
const NONE: u32 = 0;
const WRITE: u32 = 1;
const READ: u32 = 2;

/// (10.16) struct uinput_setup from linux/uinput.h: the identity of the new device.
#[repr(C)]
struct UinputSetup {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
    name: [u8; 80],
    ff_effects_max: u32,
}

/// (10.17) struct uinput_abs_setup: one axis and its range.
#[repr(C)]
struct UinputAbsSetup {
    code: u16,
    absinfo: libc::input_absinfo,
}

/// (10.18) Create the device, link it, then keep it busy.
fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let link = args.next().expect("usage: fake_pad <symlink path> [seconds to live]");
    // (10.19) Without a number of seconds it runs until Ctrl-C.
    let lifetime = args.next().map(|s| Duration::from_secs(s.parse().expect("seconds must be a number")));

    let mut file = OpenOptions::new().write(true).open("/dev/uinput")?;
    let fd = file.as_raw_fd();
    let int = size_of::<libc::c_int>();

    // (10.20) SAFETY: every ioctl gets the request number for its argument type, and each
    // argument is either an int by value or a pointer to a struct that lives until the call
    // returns.
    unsafe {
        libc::ioctl(fd, ioctl(WRITE, 100, int), EV_KEY as libc::c_int); // (10.21) UI_SET_EVBIT: this device sends key events
        libc::ioctl(fd, ioctl(WRITE, 100, int), EV_ABS as libc::c_int); // (10.22) UI_SET_EVBIT: and absolute axes
        for key in KEYS {
            libc::ioctl(fd, ioctl(WRITE, 101, int), key as libc::c_int); // (10.23) UI_SET_KEYBIT: one button it has
        }
        for (code, min, max) in AXES {
            libc::ioctl(fd, ioctl(WRITE, 103, int), code as libc::c_int); // (10.24) UI_SET_ABSBIT: one axis it has
            let mut absinfo: libc::input_absinfo = std::mem::zeroed();
            absinfo.minimum = min;
            absinfo.maximum = max;
            let setup = UinputAbsSetup { code, absinfo };
            libc::ioctl(fd, ioctl(WRITE, 4, size_of::<UinputAbsSetup>()), &setup); // (10.25) UI_ABS_SETUP: that axis's range
        }

        // (10.26) Claim to be an Xbox 360 pad on USB (vendor 045e, product 028e), as the
        // Kreo pad does.
        let mut setup: UinputSetup = std::mem::zeroed();
        setup.bustype = 0x03;
        setup.vendor = 0x045e;
        setup.product = 0x028e;
        let name = b"Fake Xbox Pad";
        setup.name[..name.len()].copy_from_slice(name);
        libc::ioctl(fd, ioctl(WRITE, 3, size_of::<UinputSetup>()), &setup); // (10.27) UI_DEV_SETUP: name and ids
        libc::ioctl(fd, ioctl(NONE, 1, 0)); // (10.28) UI_DEV_CREATE: the device appears
    }

    // (10.29) Find our event file: ask uinput for the device's name in /sys, and look in
    // its folder for the eventN entry.
    let mut sysname = [0u8; 64];
    unsafe { libc::ioctl(fd, ioctl(READ, 44, sysname.len()), sysname.as_mut_ptr()) }; // (10.30) UI_GET_SYSNAME, for example input42
    let sysname = String::from_utf8_lossy(&sysname).trim_end_matches('\0').to_string();
    let sys_dir = format!("/sys/devices/virtual/input/{sysname}");
    // (10.31) The event entry appears a moment after the device, so look again until it is
    // there.
    let event_name = loop {
        let found = fs::read_dir(&sys_dir)?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .find(|n| n.starts_with("event"));
        if let Some(name) = found {
            break name;
        }
        sleep(Duration::from_millis(10));
    };
    let node = format!("/dev/input/{event_name}");
    // (10.32) Wait until udev has given us permission to read it, like the remapper has to.
    while OpenOptions::new().read(true).open(&node).is_err() {
        sleep(Duration::from_millis(50));
    }

    // (10.33) Replace any old link, and make its folder if needed.
    let _ = fs::remove_file(&link);
    if let Some(dir) = Path::new(&link).parent() {
        fs::create_dir_all(dir)?;
    }
    std::os::unix::fs::symlink(&node, &link)?;
    eprintln!("fake pad is {node}, linked as {link}");

    let started = Instant::now();
    let mut tick = 0u32;
    // (10.34) Every 100 ms: press or release A, move the stick along a triangle wave, step
    // the trigger, and end the batch.
    while lifetime.is_none_or(|l| started.elapsed() < l) {
        let down = tick % 2 == 0;
        send(&mut file, EV_KEY, BTN_SOUTH, down as i32)?;
        let phase = (tick % 40) as i32;
        let x = if phase < 20 { -32768 + phase * 3276 } else { 32767 - (phase - 20) * 3276 };
        send(&mut file, EV_ABS, ABS_X, x)?;
        send(&mut file, EV_ABS, ABS_Z, (tick % 256) as i32)?;
        send(&mut file, EV_SYN, 0, 0)?;
        tick += 1;
        sleep(Duration::from_millis(100));
    }

    // (10.35) Going away: remove the link first, then the device.
    let _ = fs::remove_file(&link);
    unsafe { libc::ioctl(fd, ioctl(NONE, 2, 0)) }; // (10.36) UI_DEV_DESTROY
    Ok(())
}

/// (10.37) Write one event as the kernel's struct input_event. The timestamp can be zero:
/// uinput fills in the time itself.
fn send(file: &mut std::fs::File, kind: u16, code: u16, value: i32) -> std::io::Result<()> {
    let mut bytes = vec![0u8; size_of::<libc::timeval>()];
    bytes.extend(kind.to_ne_bytes());
    bytes.extend(code.to_ne_bytes());
    bytes.extend(value.to_ne_bytes());
    file.write_all(&bytes)
}
