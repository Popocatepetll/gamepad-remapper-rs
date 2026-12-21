//! (11.1) gamepad-remapper: reads real input devices, merges them as a config file says,
//! and presents the result to games as one virtual controller. This file only reads the
//! command line and starts the engine (remapper.rs), with or without the window (gui.rs).

mod codes;
mod config;
mod evdev;
mod event_loop;
mod gui;
mod input_device;
mod remapper;
mod sinput;
mod state;
mod uhid;
mod watcher;

use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};

use config::Config;

fn main() -> Result<()> {
    // (12.28) Our own messages at info, other crates' only from warn up, because the
    // window's libraries are chatty. RUST_LOG still overrides both.
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,gamepad_remapper=info")).init();

    let mut args = std::env::args().skip(1);
    // (5.24) The first argument is either a command (watch, gui) or the config path.
    let Some(first) = args.next() else {
        bail!("usage: gamepad-remapper <config.json>\n       gamepad-remapper gui <config.json>\n       gamepad-remapper watch <device>");
    };

    // (5.25) `watch <device>` prints a device's raw events, to find out which code each
    // button and axis has before writing a config.
    if first == "watch" {
        let Some(device) = args.next() else {
            bail!("usage: gamepad-remapper watch /dev/input/by-id/<your device>");
        };
        return watch(&device);
    }

    // (12.29) `gui <config>` runs the same remapper with a window; a plain path runs it
    // without one.
    let show_window = first == "gui";
    let config_path = if show_window {
        let Some(path) = args.next() else {
            bail!("usage: gamepad-remapper gui <config.json>");
        };
        path
    } else {
        first
    };

    // (9.1) Read and check the config before anything else, so a typo is reported before
    // any device is touched.
    let config = Config::load(&config_path)?;

    // (12.30) Without a window, the engine runs on this thread until it stops.
    if !show_window {
        return remapper::run(config, config_path.into(), None);
    }

    // (12.31) With a window, the engine runs on its own thread and the window on this one:
    // most systems want windows on the main thread.
    let names = config.inputs.iter().map(|i| short_name(&i.source)).collect();
    // (12.32) The View is how the two threads talk. Each gets its own handle to it.
    let view = Arc::new(Mutex::new(remapper::View::default()));
    let for_engine = Arc::clone(&view);
    std::thread::spawn(move || {
        // (15.13) If the engine stops with an error, end the whole program: a window that
        // shows a dead controller would only mislead.
        if let Err(e) = remapper::run(config, config_path.into(), Some(for_engine)) {
            eprintln!("Error: {e:#}");
            std::process::exit(1);
        }
    });
    gui::show(view, names).map_err(|e| anyhow::anyhow!("the window failed: {e}"))
}

/// (12.33) The last part of a device path, which is enough to tell devices apart in the
/// window.
fn short_name(source: &str) -> String {
    source.rsplit('/').next().unwrap_or(source).to_string()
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
