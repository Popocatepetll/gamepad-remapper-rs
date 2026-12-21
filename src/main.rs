//! (1.1) gamepad-remapper: reads real input devices, merges them as a config file says, and
//! presents the result to games as one virtual controller.

#![allow(dead_code)]

mod codes;
mod config;
mod evdev;
mod event_loop;
mod input_device;
mod sinput;
mod state;
mod uhid;
mod watcher;

use std::time::Duration;

use anyhow::{Result, bail};

use config::Config;
use event_loop::{EventLoop, Source, Timer};
use input_device::{InputDevice, Poll};
use state::ControllerState;
use uhid::VirtualPad;
use watcher::DeviceWatcher;

fn main() -> Result<()> {
    // (1.2) Log at info level unless RUST_LOG says otherwise; RUST_LOG=debug shows the
    // chatty messages.
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let mut args = std::env::args().skip(1);
    // (5.24) The first argument is either a command (watch, gui) or the config path.
    let Some(first) = args.next() else {
        bail!("usage: gamepad-remapper <config.json>\n       gamepad-remapper watch <device>");
    };

    // (5.25) `watch <device>` prints a device's raw events, to find out which code each
    // button and axis has before writing a config.
    if first == "watch" {
        let Some(device) = args.next() else {
            bail!("usage: gamepad-remapper watch /dev/input/by-id/<your device>");
        };
        return watch(&device);
    }
    // (5.26) Anything else is the path of a config file.
    let config_path = first;

    // (9.1) Read and check the config before anything else, so a typo is reported before
    // any device is touched.
    let config = Config::load(&config_path)?;
    // (3.50) Say what was read from the config, one line per device.
    for input in &config.inputs {
        log::info!(
            "{}: {} keys, {} axes",
            input.source,
            input.keys.len(),
            input.axes.len()
        );
    }

    // (7.29) From here on the program sleeps in epoll until a device, the timer or the
    // virtual pad needs it.
    let event_loop = EventLoop::new()?;

    // (8.1) The virtual pad first: it exists even while no real device is plugged in, so a
    // game never sees it disappear.
    let mut pad = VirtualPad::create(&config)?;
    event_loop.register(pad.fd(), Source::Uhid)?;
    log::info!("virtual gamepad created");

    // (7.30) One slot per config input, in config order. None while that device is
    // unplugged. A slot's number is also its epoll Source and its index in config.inputs.
    let mut devices: Vec<Option<InputDevice>> = Vec::new();
    for (slot, input) in config.inputs.iter().enumerate() {
        match InputDevice::open(input) {
            Ok(device) => {
                event_loop.register(device.fd(), Source::Input(slot))?;
                log::info!("connected {}", input.source);
                devices.push(Some(device));
            }
            // (7.31) A missing device is not an error: it can be connected later.
            Err(e) => {
                log::warn!("not connected yet: {e:#}");
                devices.push(None);
            }
        }
    }

    // (9.2) Watch for devices being plugged in.
    let watcher = DeviceWatcher::new(config.inputs.iter().map(|i| i.source.as_str()))?;
    event_loop.register(watcher.fd(), Source::Inotify)?;

    // (7.32) One report every millisecond, like a wired pad.
    let timer = Timer::every(Duration::from_millis(1))?;
    event_loop.register(timer.fd(), Source::Timer)?;

    let mut state = ControllerState::new();

    loop {
        // (7.34) Sleep until something is ready, then handle each ready source.
        for source in event_loop.wait(None)? {
            match source {
                Source::Input(slot) => {
                    // (7.35) The device may have been dropped earlier in this same batch.
                    let Some(device) = devices[slot].as_mut() else { continue };
                    // (7.36) Unplugged: stop watching it and free its slot.
                    if device.poll(&mut state) == Poll::Gone {
                        log::warn!("lost {}", config.inputs[slot].source);
                        event_loop.unregister(device.fd())?;
                        devices[slot] = None;
                    }
                }
                // (7.37) Time for a report. The tick must be acknowledged, or the timer
                // stays ready and epoll wakes us at once, over and over.
                Source::Timer => {
                    timer.acknowledge();
                    pad.send_report(&sinput::build_input_report(&state))?;
                    // (7.38) Gyro movement has been reported, so start counting again from
                    // zero.
                    state.clear_motion();
                }
                // (8.2) A game wrote to the virtual pad, usually to ask what it can do.
                Source::Uhid => pad.handle_requests()?,
                Source::Inotify => {
                    // (9.3) Something changed in /dev/input: try to open every missing
                    // device.
                    if watcher.changed() {
                        connect_missing(&config, &mut devices, &event_loop)?;
                    }
                }
            }
        }
    }
}

/// (9.4) Try to open every device that is not connected. A failure is normal here (the file
/// may appear before we are allowed to open it), so it is only a debug message, and the
/// next change will try again.
fn connect_missing(config: &Config, devices: &mut [Option<InputDevice>], event_loop: &EventLoop) -> Result<()> {
    for (slot, input) in config.inputs.iter().enumerate() {
        if devices[slot].is_some() {
            continue;
        }
        match InputDevice::open(input) {
            Ok(device) => {
                event_loop.register(device.fd(), Source::Input(slot))?;
                log::info!("connected {}", input.source);
                devices[slot] = Some(device);
            }
            Err(e) => log::debug!("{} is not ready: {e:#}", input.source),
        }
    }
    Ok(())
}

/// (5.27) Print every event of one device, to see which codes its buttons and axes use. The
/// device is not grabbed and reads block, because there is nothing else to do while
/// waiting.
fn watch(path: &str) -> Result<()> {
    let mut device = evdev::EvdevDevice::open(path, false, false)?;
    log::info!("watching {path}, press Ctrl-C to stop");

    // (5.28) Room for many events per read.
    let mut buffer = [0u8; 4096];
    loop {
        let n = device.read_raw(&mut buffer)?;
        // (5.29) End of file: the device was unplugged.
        if n == 0 {
            bail!("the device went away");
        }
        for event in evdev::InputEvent::parse_all(&buffer[..n]) {
            // (5.30) Type 0 is the "that is all for now" marker after each batch; printing
            // it only adds noise.
            if event.kind != 0 {
                println!("type {} code {:#05x} value {}", event.kind, event.code, event.value);
            }
        }
    }
}
