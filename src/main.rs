//! (11.1) gamepad-remapper: reads real input devices, merges them as a config file says,
//! and presents the result to games as one virtual controller. This file only reads the
//! command line and starts the engine (remapper.rs), with or without the window (gui.rs).

mod codes;
mod config;
mod evdev;
mod event_loop;
mod input_device;
mod remapper;
mod sinput;
mod state;
mod uhid;
mod watcher;

use anyhow::{Result, bail};

use config::Config;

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
    remapper::run(config, None)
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
