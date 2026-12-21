//! (6.1) One real device, plus the rules that turn what it says into Actions. The rules
//! (Mapping) are kept apart from the open file on purpose: a Mapping never touches the
//! system, so tests can feed it made-up events with no gamepad plugged in.

use std::collections::HashMap;
use std::io;

use anyhow::Result;

use crate::config::{AxisKind, InputConfig};
use crate::evdev::{EV_ABS, EV_KEY, EV_REL, EvdevDevice, InputEvent};
use crate::state::{Action, Axis, AxisRange, Button, ControllerState, Dir};

/// (6.2) Which key code presses which button, and which axis code feeds which axis on what
/// scale. ABS and REL codes overlap (both have a code 0), so each kind gets a table of its
/// own.
pub struct Mapping {
    keys: HashMap<u16, Button>,
    abs_axes: HashMap<u16, (Axis, AxisRange)>,
    rel_axes: HashMap<u16, (Axis, AxisRange)>,
}

impl Mapping {
    /// (6.3) Build the tables for one device from its config entry. `ask_range` is how an
    /// absolute axis without a range in the config learns one: for a real device it asks
    /// the kernel, in a test it is a plain closure. Passing the question, not the device,
    /// keeps this testable.
    pub fn new(
        config: &InputConfig,
        mut ask_range: impl FnMut(u16) -> io::Result<AxisRange>,
    ) -> io::Result<Mapping> {
        let keys = config.keys.iter().map(|k| (k.code, k.button)).collect();

        let mut abs_axes = HashMap::new();
        let mut rel_axes = HashMap::new();
        for entry in &config.axes {
            // (6.4) Where the axis's range comes from: the config if it gives one,
            // otherwise the device for an ABS axis. A REL axis (a mouse) has no range to
            // ask for, so it is taken as already on our scale.
            let range = match (entry.src, entry.kind) {
                (Some(range), _) => range,
                (None, AxisKind::Abs) => ask_range(entry.code)?,
                (None, AxisKind::Rel) => entry.axis.canonical_range(),
            };
            let table = match entry.kind {
                AxisKind::Abs => &mut abs_axes,
                AxisKind::Rel => &mut rel_axes,
            };
            table.insert(entry.code, (entry.axis, range));
        }
        Ok(Mapping { keys, abs_axes, rel_axes })
    }

    /// (6.5) What one event means for the controller, if anything. Codes the config does
    /// not mention, and the EV_SYN batch markers, give None.
    pub fn translate(&self, event: InputEvent) -> Option<Action> {
        match event.kind {
            EV_KEY => {
                let button = *self.keys.get(&event.code)?;
                // (6.6) 1 is a press and 0 a release. 2 is the key repeating while held,
                // which is still "down".
                let dir = if event.value != 0 { Dir::Down } else { Dir::Up };
                Some(Action::Digital { button, dir })
            }
            EV_ABS => Self::stretch(self.abs_axes.get(&event.code)?, event.value),
            EV_REL => Self::stretch(self.rel_axes.get(&event.code)?, event.value),
            _ => None,
        }
    }

    /// (6.7) Put a raw axis value on the axis's canonical scale.
    fn stretch(&(axis, source): &(Axis, AxisRange), value: i32) -> Option<Action> {
        let value = AxisRange::remap(value, source, axis.canonical_range());
        Some(Action::Analog { axis, value })
    }
}

/// (6.8) An open real device and its mapping.
pub struct InputDevice {
    device: EvdevDevice,
    mapping: Mapping,
    // (14.20) The last key that went down on this device. The window's "press the key you
    // want" reads it.
    pub last_key: Option<u16>,
}

/// (6.9) What polling found when it stopped: Idle means everything was read and the device
/// is fine, Gone means the device was unplugged or failed.
#[derive(Debug, PartialEq, Eq)]
pub enum Poll {
    Idle,
    Gone,
}

impl InputDevice {
    /// (6.10) Open the device from the config, grabbed and non-blocking, and build its
    /// mapping by asking it for the ranges the config leaves out.
    pub fn open(config: &InputConfig) -> Result<InputDevice> {
        let device = EvdevDevice::open(&config.source, true, true)?;
        let mapping = Mapping::new(config, |code| device.abs_range(code))?;
        Ok(InputDevice { device, mapping, last_key: None })
    }

    /// (6.11) The file descriptor, so the event loop can wait on it.
    pub fn fd(&self) -> std::os::fd::RawFd {
        self.device.fd()
    }

    /// (14.21) Rebuild the mapping from a changed config without closing the device.
    pub fn reload(&mut self, config: &InputConfig) -> io::Result<()> {
        self.mapping = Mapping::new(config, |code| self.device.abs_range(code))?;
        Ok(())
    }

    /// (6.12) Read everything the device has waiting and push the Actions into `state`.
    /// Keep reading until the kernel says there is nothing left, so a burst of events is
    /// never half handled.
    pub fn poll(&mut self, state: &mut ControllerState) -> Poll {
        // (6.13) Room for 20 events of 24 bytes per read. A burst can be longer; the loop
        // simply reads again.
        let mut buffer = [0u8; 20 * 24];
        loop {
            match self.device.read_raw(&mut buffer) {
                // (6.14) Reading 0 bytes means the file has ended: the device is gone.
                Ok(0) => return Poll::Gone,
                Ok(n) => {
                    for event in InputEvent::parse_all(&buffer[..n]) {
                        // (14.22) Remember every fresh key press (not releases or repeats)
                        // for the window to learn from.
                        if event.kind == EV_KEY && event.value == 1 {
                            self.last_key = Some(event.code);
                        }
                        if let Some(action) = self.mapping.translate(event) {
                            state.push_action(action);
                        }
                    }
                }
                // (6.15) Nothing left to read. For a non-blocking file this is how a read
                // normally ends.
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Poll::Idle,
                // (6.16) Any other error (ENODEV when unplugged) means the device cannot be
                // used any more.
                Err(e) => {
                    log::warn!("lost a device: {e}");
                    return Poll::Gone;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    /// (6.17) A mapping for one input of a config, where every device range is 0..255.
    fn mapping_for(config_json: &str, input: usize) -> Mapping {
        let config = Config::parse(config_json).unwrap();
        Mapping::new(&config.inputs[input], |_| Ok(AxisRange::new(0, 255))).unwrap()
    }

    /// (6.18) Shorthand for an InputEvent in the tests.
    fn event(kind: u16, code: u16, value: i32) -> InputEvent {
        InputEvent { kind, code, value }
    }

    /// (6.19) The example config. Input 0 is a pad, input 2 is a mouse used as a gyro.
    const GAMESIR: &str = include_str!("../configs/gamesir.json");

    /// (6.20) 1 presses, 0 releases, 2 (auto-repeat) still counts as pressed.
    #[test]
    fn keys_press_and_release_buttons() {
        let mapping = mapping_for(GAMESIR, 0);
        let south = 0x130;
        assert_eq!(
            mapping.translate(event(EV_KEY, south, 1)),
            Some(Action::Digital { button: Button::South, dir: Dir::Down })
        );
        assert_eq!(
            mapping.translate(event(EV_KEY, south, 0)),
            Some(Action::Digital { button: Button::South, dir: Dir::Up })
        );
        assert_eq!(
            mapping.translate(event(EV_KEY, south, 2)),
            Some(Action::Digital { button: Button::South, dir: Dir::Down })
        );
    }

    /// (6.21) An unknown key, an unmapped axis and the sync marker all give nothing.
    #[test]
    fn unmapped_things_are_ignored() {
        let mapping = mapping_for(GAMESIR, 0);
        assert_eq!(mapping.translate(event(EV_KEY, 0x999, 1)), None);
        assert_eq!(mapping.translate(event(EV_ABS, 0x2f, 5)), None);
        assert_eq!(mapping.translate(event(0, 0, 0)), None, "the sync marker");
    }

    /// (6.22) A one-byte trigger at 255 and 0 lands on the top and bottom of our trigger
    /// scale.
    #[test]
    fn a_trigger_is_stretched_to_our_scale() {
        let mapping = mapping_for(GAMESIR, 0);
        let gas = 0x09;
        assert_eq!(
            mapping.translate(event(EV_ABS, gas, 255)),
            Some(Action::Analog { axis: Axis::Rt, value: 32767 })
        );
        assert_eq!(
            mapping.translate(event(EV_ABS, gas, 0)),
            Some(Action::Analog { axis: Axis::Rt, value: 0 })
        );
    }

    /// (6.23) The mouse's backwards range makes a move to the right turn the gyro the other
    /// way, as the config asks.
    #[test]
    fn a_mouse_moving_right_turns_the_gyro() {
        let mapping = mapping_for(GAMESIR, 2);
        assert_eq!(
            mapping.translate(event(EV_REL, 0, 1023)),
            Some(Action::Analog { axis: Axis::YawDiff, value: -32767 })
        );
    }

    /// (6.24) The mouse maps REL code 0, so an ABS event with code 0 must not be taken for
    /// it.
    #[test]
    fn the_same_code_means_different_things_for_abs_and_rel() {
        let mapping = mapping_for(GAMESIR, 2);
        assert_eq!(mapping.translate(event(EV_ABS, 0, 100)), None);
    }

    /// (6.25) The mouse's axes carry their own range, so the device is never asked.
    #[test]
    fn the_range_is_only_asked_for_when_the_config_is_silent() {
        let config = Config::parse(GAMESIR).unwrap();
        let mut asked = Vec::new();
        Mapping::new(&config.inputs[2], |code| {
            asked.push(code);
            Ok(AxisRange::new(0, 1))
        })
        .unwrap();
        assert!(asked.is_empty(), "the mouse axes carry their own range");
    }
}
