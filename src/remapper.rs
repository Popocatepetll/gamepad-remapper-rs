//! (11.2) The engine: opens the devices, creates the virtual pad and runs the event loop.
//! It also talks to the window, when there is one, through a shared View.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;

use crate::config::Config;
use crate::event_loop::{EventLoop, Source, Timer};
use crate::input_device::{InputDevice, Poll};
use crate::sinput;
use crate::state::{Axis, ControllerState};
use crate::uhid::VirtualPad;
use crate::watcher::DeviceWatcher;

/// (11.3) What the engine and the window share. The engine writes the controller's state
/// and the messages, the window writes what the user clicked (learning, save, reset).
#[derive(Default)]
pub struct View {
    pub state: ControllerState,
    // (11.4) The gyro added up since the start, so the window can draw where it points. The
    // state itself only holds movement since the last report.
    pub yaw: i64,
    pub pitch: i64,
    // (11.5) One entry per config input: is that device plugged in right now?
    pub connected: Vec<bool>,
}

/// (11.6) The View behind a lock, shared by the engine thread and the window thread.
pub type SharedView = Arc<Mutex<View>>;

/// (11.7) Run the remapper until an error stops it. `view` is None without a window.
pub fn run(config: Config, view: Option<SharedView>) -> Result<()> {
    // (11.8) Say what was read from the config, one line per device.
    for input in &config.inputs {
        log::info!(
            "{}: {} keys, {} axes",
            input.source,
            input.keys.len(),
            input.axes.len()
        );
    }

    let event_loop = EventLoop::new()?;

    // (11.9) The virtual pad first: it exists even while no real device is plugged in, so a
    // game never sees it disappear.
    let mut pad = VirtualPad::create(&config)?;
    event_loop.register(pad.fd(), Source::Uhid)?;
    log::info!("virtual gamepad created");

    // (11.10) One slot per config input, in config order. None while that device is
    // unplugged. A slot's number is also its epoll Source and its index in config.inputs.
    let mut devices: Vec<Option<InputDevice>> = Vec::new();
    for (slot, input) in config.inputs.iter().enumerate() {
        match InputDevice::open(input) {
            Ok(device) => {
                event_loop.register(device.fd(), Source::Input(slot))?;
                log::info!("connected {}", input.source);
                devices.push(Some(device));
            }
            // (11.11) A missing device is not an error: it gets connected when it shows up.
            Err(e) => {
                log::warn!("not connected yet: {e:#}");
                devices.push(None);
            }
        }
    }

    // (11.12) Watch for devices being plugged in.
    let watcher = DeviceWatcher::new(config.inputs.iter().map(|i| i.source.as_str()))?;
    event_loop.register(watcher.fd(), Source::Inotify)?;

    // (11.13) One report every millisecond, like a wired pad.
    let timer = Timer::every(Duration::from_millis(1))?;
    event_loop.register(timer.fd(), Source::Timer)?;

    let mut state = ControllerState::new();

    loop {
        // (11.14) Sleep until something is ready, then handle each ready source.
        for source in event_loop.wait(None)? {
            match source {
                Source::Input(slot) => {
                    // (11.15) The device may have been dropped earlier in this same batch.
                    let Some(device) = devices[slot].as_mut() else { continue };
                    // (11.16) Unplugged: stop watching it and free its slot. Buttons it
                    // held stay as they were until the device comes back.
                    if device.poll(&mut state) == Poll::Gone {
                        log::warn!("lost {}", config.inputs[slot].source);
                        event_loop.unregister(device.fd())?;
                        devices[slot] = None;
                    }
                }
                // (11.17) Time for a report: acknowledge the tick, send the state, and show
                // it in the window if there is one.
                Source::Timer => {
                    timer.acknowledge();
                    pad.send_report(&sinput::build_input_report(&state))?;
                    if let Some(view) = &view {
                        publish(view, &state, &devices);
                    }
                    // (11.18) Gyro movement has been reported, so start counting again from
                    // zero.
                    state.clear_motion();
                }
                // (11.19) A game wrote to the virtual pad, usually to ask what it can do.
                Source::Uhid => pad.handle_requests()?,
                Source::Inotify => {
                    // (11.20) Something changed in /dev/input: try to open every missing
                    // device.
                    if watcher.changed() {
                        connect_missing(&config, &mut devices, &event_loop)?;
                    }
                }
            }
        }
    }
}

/// (11.21) Copy what the window needs into the View. The lock is held only for the copy.
fn publish(view: &SharedView, state: &ControllerState, devices: &[Option<InputDevice>]) {
    let mut view = view.lock().unwrap();
    view.state = state.clone();
    view.yaw += i64::from(state.axis(Axis::YawDiff));
    view.pitch += i64::from(state.axis(Axis::PitchDiff));
    view.connected = devices.iter().map(Option::is_some).collect();
}

/// (11.22) Try to open every device that is not connected. A failure is normal here (the
/// file may appear before we are allowed to open it), so it is only a debug message, and
/// the next change will try again.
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
