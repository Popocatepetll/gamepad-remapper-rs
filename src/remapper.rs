//! (11.2) The engine: opens the devices, creates the virtual pad and runs the event loop.
//! It also talks to the window, when there is one, through a shared View.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;

use crate::config::Config;
use crate::event_loop::{EventLoop, Source, Timer};
use crate::input_device::{InputDevice, Poll};
use crate::sinput;
use crate::state::{Axis, Button, ControllerState};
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
    // (14.23) Set when the user clicked a button in the window: the next key pressed
    // becomes it.
    pub learning: Option<Button>,
    // (14.24) One line of news for the window: what was learned, saved or reset, or what
    // went wrong.
    pub message: String,
    // (15.14) Requests from the window's buttons. The engine does the work on its own
    // thread and clears the flag.
    pub save_requested: bool,
    pub reset_requested: bool,
}

/// (11.6) The View behind a lock, shared by the engine thread and the window thread.
pub type SharedView = Arc<Mutex<View>>;

/// (11.7) Run the remapper until an error stops it. `view` is None without a window.
pub fn run(mut config: Config, config_path: PathBuf, view: Option<SharedView>) -> Result<()> {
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
                        continue;
                    }
                    // (14.25) A key went down: if the window is waiting to learn one, this
                    // is it.
                    if let (Some(code), Some(view)) = (device.last_key.take(), &view) {
                        learn_key(view, &mut config, slot, code, device, &mut state);
                    }
                }
                // (15.15) Time for a report: acknowledge the tick, send the state, update
                // the window, and carry out any request from it.
                Source::Timer => {
                    timer.acknowledge();
                    pad.send_report(&sinput::build_input_report(&state))?;
                    if let Some(view) = &view {
                        publish(view, &state, &devices);
                        save_if_asked(view, &config, &config_path);
                        reset_if_asked(view, &mut config, &config_path, &mut devices, &mut state);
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

/// (15.16) If the window asked for a save, write the config back to its file and say how it
/// went.
fn save_if_asked(view: &SharedView, config: &Config, path: &PathBuf) {
    let mut view = view.lock().unwrap();
    // (15.17) take() reads the flag and clears it in one step, so a request is handled
    // exactly once.
    if !std::mem::take(&mut view.save_requested) {
        return;
    }
    view.message = match config.save(path) {
        Ok(()) => format!("saved to {}", path.display()),
        Err(e) => format!("could not save: {e:#}"),
    };
    log::info!("{}", view.message);
}

/// (16.3) If the window asked for a reset, read the config file again and go back to it.
fn reset_if_asked(
    view: &SharedView,
    config: &mut Config,
    path: &PathBuf,
    devices: &mut [Option<InputDevice>],
    state: &mut ControllerState,
) {
    let mut view = view.lock().unwrap();
    // (16.4) Read and clear the request in one step.
    if !std::mem::take(&mut view.reset_requested) {
        return;
    }
    // (16.5) A reset also cancels a half-finished learn.
    view.learning = None;

    let fresh = match Config::load(path) {
        // (16.6) Open devices are matched to the config by position, so a file that now
        // lists other devices cannot be applied to them. Then the user has to restart.
        Ok(fresh) if fresh.same_devices(config) => fresh,
        Ok(_) => {
            view.message = "the file now lists other devices, restart to use it".to_string();
            return;
        }
        Err(e) => {
            view.message = format!("could not reset: {e:#}");
            return;
        }
    };
    *config = fresh;
    // (16.7) Give every open device the old rules back.
    for (slot, device) in devices.iter_mut().enumerate() {
        if let Some(device) = device {
            if let Err(e) = device.reload(&config.inputs[slot]) {
                log::warn!("could not rebuild the mapping for {}: {e}", config.inputs[slot].source);
            }
        }
    }
    // (14.29) The rules changed while keys may be held: let go of everything so no button
    // sticks.
    state.release_all_buttons();
    view.message = format!("back to the config in {}", path.display());
    log::info!("{}", view.message);
}

/// (14.26) Bind the key just pressed to the button the window is waiting for, and rebuild
/// that device's rules on the spot.
fn learn_key(
    view: &SharedView,
    config: &mut Config,
    slot: usize,
    code: u16,
    device: &mut InputDevice,
    state: &mut ControllerState,
) {
    let mut view = view.lock().unwrap();
    // (14.27) Not learning: the key press was just a key press.
    let Some(button) = view.learning.take() else { return };

    // (14.28) The press that started this was already counted under the old rules, and its
    // release will be counted under the new ones. Without releasing everything, the old
    // button would never be let go.
    config.assign_key(slot, code, button);
    state.release_all_buttons();
    // (14.30) Name the key the way the kernel does, with its code, for example BTN_SOUTH
    // (key 0x130).
    let key = format!("{} (key {code:#05x})", crate::codes::key_name(code).unwrap_or("an unnamed key"));
    let what = format!("{} ({button:?}) now follows {key}", button.label());
    match device.reload(&config.inputs[slot]) {
        Ok(()) => view.message = what.clone(),
        Err(e) => view.message = format!("could not rebuild the mapping: {e}"),
    }
    log::info!("{what} on {}", config.inputs[slot].source);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// (16.8) A copy of the Xbox-style config in the temp directory, so tests can save over
    /// it.
    fn temp_config(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("remapper-{name}-{}.json", std::process::id()));
        std::fs::write(&path, include_str!("../configs/xbox-style.json")).unwrap();
        path
    }

    /// (16.9) Teach South a new key, ask for a reset: South is back on its old key, the
    /// request and the half-finished learn are cleared, and the message says so.
    #[test]
    fn reset_brings_back_the_saved_config() {
        let path = temp_config("reset");
        let mut config = Config::load(&path).unwrap();
        let view: SharedView = Arc::new(Mutex::new(View::default()));
        let mut state = ControllerState::new();

        config.assign_key(0, 0x137, Button::South);
        let south_keys = |c: &Config| c.inputs[0].keys.iter().filter(|k| k.button == Button::South).map(|k| k.code).collect::<Vec<_>>();
        assert_eq!(south_keys(&config), [0x137]);

        {
            let mut v = view.lock().unwrap();
            v.reset_requested = true;
            v.learning = Some(Button::East);
        }
        reset_if_asked(&view, &mut config, &path, &mut [None], &mut state);

        assert_eq!(south_keys(&config), [0x130], "South is on its old key again");
        let v = view.lock().unwrap();
        assert!(!v.reset_requested && v.learning.is_none());
        assert!(v.message.starts_with("back to the config"), "{}", v.message);
        std::fs::remove_file(&path).unwrap();
    }

    /// (16.10) Without a request, the taught key stays.
    #[test]
    fn reset_does_nothing_unless_asked() {
        let path = temp_config("quiet");
        let mut config = Config::load(&path).unwrap();
        config.assign_key(0, 0x137, Button::South);
        let view: SharedView = Arc::new(Mutex::new(View::default()));
        reset_if_asked(&view, &mut config, &path, &mut [None], &mut ControllerState::new());
        assert!(config.inputs[0].keys.iter().any(|k| k.code == 0x137), "still as taught");
        std::fs::remove_file(&path).unwrap();
    }

    /// (16.11) A save writes the taught key to the file, and reading the file back finds
    /// it.
    #[test]
    fn saving_writes_what_was_taught() {
        let path = temp_config("save");
        let mut config = Config::load(&path).unwrap();
        config.assign_key(0, 0x137, Button::South);
        let view: SharedView = Arc::new(Mutex::new(View { save_requested: true, ..View::default() }));
        save_if_asked(&view, &config, &path);

        let reread = Config::load(&path).unwrap();
        assert!(reread.inputs[0].keys.iter().any(|k| k.code == 0x137 && k.button == Button::South));
        assert!(view.lock().unwrap().message.starts_with("saved to"));
        std::fs::remove_file(&path).unwrap();
    }
}
