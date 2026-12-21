//! (1.1) gamepad-remapper: reads real input devices, merges them as a config file says, and
//! presents the result to games as one virtual controller.

#![allow(dead_code)]

mod codes;
mod config;
mod sinput;
mod state;

use anyhow::{Result, bail};

fn main() -> Result<()> {
    // (1.2) Log at info level unless RUST_LOG says otherwise; RUST_LOG=debug shows the
    // chatty messages.
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let mut args = std::env::args().skip(1);
    // (1.3) The config path is the one thing the program cannot guess. Without it, stop
    // with a usage line instead of a panic.
    let Some(config_path) = args.next() else {
        bail!("usage: gamepad-remapper <config.json>");
    };

    // (3.49) Read and check the config before anything else, so a typo is reported before
    // any device is touched.
    let config = config::Config::load(&config_path)?;
    // (3.50) Say what was read from the config, one line per device.
    for input in &config.inputs {
        log::info!(
            "{}: {} keys, {} axes",
            input.source,
            input.keys.len(),
            input.axes.len()
        );
    }
    Ok(())
}
