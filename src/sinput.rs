//! (3.51) The controller we pretend to be, in the SInput format
//! (https://docs.handheldlegend.com/s/sinput). Plain data in, plain bytes out: nothing in
//! this file touches a device, so all of it can be tested without a gamepad.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::state::{Axis, AxisRange, Button, ControllerState};

/// (3.52) What kind of pad the game should believe it sees. The number goes into byte 4 of
/// the features answer, so the values are the specification's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum PhysicalType {
    Unknown = 0,
    Standard = 1,
    #[serde(rename = "xbox_360")]
    Xbox360 = 2,
    XboxOne = 3,
    Ps3 = 4,
    Ps4 = 5,
    Ps5 = 6,
    NintendoSwitchPro = 7,
    JoyConLeft = 8,
    JoyConRight = 9,
    JoyConPair = 10,
    NintendoGamecube = 11,
    Steam = 12,
}

/// (3.53) How the game should label the face buttons (A/B/X/Y, shapes, ...). It goes into
/// the top three bits of byte 5 of the features answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum FaceStyle {
    Hid = 0,
    Xbox = 1,
    Gamecube = 2,
    Nintendo = 3,
    Sony = 4,
}

/// (3.54) The capabilities a game can ask about, in the specification's order: a feature's
/// position is its bit number. Rumble, LEDs and the touchpad are never switched on here,
/// but they stay listed so the others keep their bit numbers.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Feature {
    Rumble,
    PlayerLed,
    Accelerometer,
    Gyroscope,
    LeftStick,
    RightStick,
    LeftTrigger,
    RightTrigger,
    Touchpad,
    JoystickRgb,
    Handheld,
}

/// (3.55) What the virtual pad really has, worked out from the config by derive_features.
/// Games that see a feature switched off do not look for it, so we only claim what we can
/// feed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnabledFeatures {
    pub features: BTreeSet<Feature>,
    pub buttons: BTreeSet<Button>,
    pub axes: BTreeSet<Axis>,
    pub has_dpad: bool,
}

/// (4.2) The identity of the virtual pad: its type, its face style and its serial number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputConfig {
    pub physical_type: PhysicalType,
    pub face_style: FaceStyle,
    pub serial: [u8; 6],
}

/// (4.3) The accelerometer's full scale is 8 G, so 1 G is an eighth of the i16 range.
pub const ACCEL_MAX_G: u16 = 8;
/// (4.4) Every input report is 64 bytes, report id included.
pub const INPUT_REPORT_SIZE: usize = 64;
/// (4.5) The useful part of the features answer is 24 bytes.
pub const FEATURES_PAYLOAD_SIZE: usize = 24;

/// (4.6) Which of the 32 button bits belongs to each button. The same numbers are used in
/// the input report (which buttons are held) and the features answer (which buttons exist).
/// Bits 4 to 7 are the d-pad, see write_axis.
fn button_bit(button: Button) -> usize {
    match button {
        Button::South => 0,
        Button::East => 1,
        Button::West => 2,
        Button::North => 3,
        Button::LeftStick => 8,
        Button::RightStick => 9,
        Button::LeftBumper => 10,
        Button::RightBumper => 11,
        Button::L4 => 14,
        Button::R4 => 15,
        Button::Start => 16,
        Button::Select => 17,
        Button::Mode => 18,
        Button::Share => 19,
        Button::L5 => 20,
        Button::R5 => 21,
    }
}

/// (4.7) Switch on bit number `bit`, counting from the lowest bit of the first byte: bit /
/// 8 picks the byte, bit % 8 the place in it.
fn set_bit(bytes: &mut [u8], bit: usize) {
    bytes[bit / 8] |= 1 << (bit % 8);
}

/// (4.8) The d-pad's four directions are buttons in the report, at these bit numbers.
const DPAD_UP: usize = 4;
const DPAD_DOWN: usize = 5;
const DPAD_LEFT: usize = 6;
const DPAD_RIGHT: usize = 7;

/// (4.9) The 64 bytes a game reads, built from the controller's state: byte 0 report id,
/// 1-2 unused, 3-6 button bits, 7-18 sticks and triggers (i16 each), 19-22 timestamp
/// (unused), 23-28 accelerometer, 29-34 gyroscope.
pub fn build_input_report(state: &ControllerState) -> [u8; INPUT_REPORT_SIZE] {
    let mut report = [0u8; INPUT_REPORT_SIZE];
    // (4.10) Report id 1, the main report described by HID_DESCRIPTOR.
    report[0] = 0x01;

    // (4.11) One bit per held button, in bytes 3 to 6.
    for button in Button::ALL {
        if state.is_pressed(button) {
            set_bit(&mut report[3..7], button_bit(button));
        }
    }
    // (4.12) Then every axis into its place.
    for axis in Axis::ALL {
        write_axis(&mut report, axis, state.axis(axis));
    }
    report
}

/// (4.13) Write one axis into the report.
fn write_axis(report: &mut [u8; INPUT_REPORT_SIZE], axis: Axis, value: i32) {
    match axis {
        // (4.14) The d-pad is an axis for us (-1, 0, 1) but four buttons for the game.
        Axis::DpadX => {
            match value {
                -1 => set_bit(&mut report[3..7], DPAD_LEFT),
                1 => set_bit(&mut report[3..7], DPAD_RIGHT),
                _ => {}
            }
            return;
        }
        Axis::DpadY => {
            match value {
                -1 => set_bit(&mut report[3..7], DPAD_UP),
                1 => set_bit(&mut report[3..7], DPAD_DOWN),
                _ => {}
            }
            return;
        }
        _ => {}
    }

    // (4.15) The first byte of each axis in the report. Each value is two bytes, little
    // endian.
    let offset = match axis {
        Axis::LeftThumbX => 7,
        Axis::LeftThumbY => 9,
        Axis::RightThumbX => 11,
        Axis::RightThumbY => 13,
        Axis::Lt => 15,
        Axis::Rt => 17,
        Axis::AccelY => 25,
        Axis::PitchDiff => 29,
        Axis::YawDiff => 33,
        Axis::DpadX | Axis::DpadY => unreachable!("handled above"),
    };

    // (4.16) The report uses one signed scale for sticks and triggers, so a trigger at rest
    // is at the bottom (-32767), not at 0. Gyro and accelerometer values are already on the
    // report's scale and only need clamping.
    let wire = AxisRange::new(-i32::from(i16::MAX), i32::from(i16::MAX));
    let target = match axis {
        Axis::Lt | Axis::Rt | Axis::LeftThumbX | Axis::LeftThumbY | Axis::RightThumbX | Axis::RightThumbY => wire,
        _ => axis.canonical_range(),
    };
    let stretched = AxisRange::remap(value, axis.canonical_range(), target);
    // (4.17) Clamp before the cast: `as i16` would quietly wrap a value that is too big to
    // the other end of the scale. The warning makes a config that keeps hitting the edge
    // visible.
    let clamped = stretched.clamp(wire.min, wire.max);
    if clamped != stretched {
        log::warn!("{axis:?} value {stretched} is off the scale, clamping");
    }
    report[offset..offset + 2].copy_from_slice(&(clamped as i16).to_le_bytes());
}

/// (4.18) A feature's bit number is its position in the Feature list.
fn feature_bit(feature: Feature) -> usize {
    feature as usize
}

/// (4.19) The answer to a game's "what can you do?", asked once when it opens the device:
/// 0-1 protocol version, 2-3 feature bits, 4 physical type, 5 face style and sub product,
/// 6-7 polling interval in microseconds, 8-9 accelerometer range in G, 10-11 gyroscope
/// range in degrees per second, 12-15 buttons that exist, 16-17 touchpads, 18-23 serial
/// number.
pub fn build_features_payload(
    enabled: &EnabledFeatures,
    output: &OutputConfig,
    gyro_max: u16,
) -> [u8; FEATURES_PAYLOAD_SIZE] {
    let mut payload = [0u8; FEATURES_PAYLOAD_SIZE];

    for &feature in &enabled.features {
        set_bit(&mut payload[2..4], feature_bit(feature));
    }
    payload[4] = output.physical_type as u8;
    // (4.20) Face style in the top three bits. The low five bits, 0x1f, mean "a generic
    // controller that describes itself with the bits above".
    payload[5] = ((output.face_style as u8) << 5) | 0x1f;
    // (4.21) We send a report every 1000 microseconds (the 1 ms timer).
    payload[6..8].copy_from_slice(&1000u16.to_le_bytes());
    payload[8..10].copy_from_slice(&ACCEL_MAX_G.to_le_bytes());
    payload[10..12].copy_from_slice(&gyro_max.to_le_bytes());

    for &button in &enabled.buttons {
        set_bit(&mut payload[12..16], button_bit(button));
    }
    // (4.22) A d-pad is four buttons, bits 4 to 7 of the first button byte.
    if enabled.has_dpad {
        payload[12] |= 0xf0;
    }
    // (4.23) The serial lets a game tell two of our pads apart.
    payload[18..24].copy_from_slice(&output.serial);
    payload
}

/// (8.3) The HID report descriptor: the table of contents that tells the system what each
/// byte of each report means. It is the descriptor from the SInput specification, so a game
/// that knows SInput can read our reports. Each line is one item, decoded beside it.
pub const HID_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, // (8.4) Usage Page: Generic Desktop
    0x09, 0x05, // (8.5) Usage: Gamepad
    0xA1, 0x01, // (8.6) Collection: Application (closed by the last item)

    // (8.7) Report 1 is the main gamepad report, 64 bytes, sent about once a millisecond.
    0x85, 0x01, // (8.8) Report ID 1, byte 0 of the main report

    // (8.9) Two vendor bytes the SInput report keeps for plug status and charge. We leave
    // them 0.
    0x06, 0x00, 0xFF, // (8.10) Usage Page: vendor defined
    0x09, 0x01, // (8.11) Usage: vendor 1
    0x15, 0x00, // (8.12) Logical Minimum 0
    0x25, 0xFF, // (8.13) Logical Maximum 255
    0x75, 0x08, // (8.14) Report Size 8 bits
    0x95, 0x02, // (8.15) Report Count 2
    0x81, 0x02, // (8.16) Input: bytes 1 and 2 (plug status, charge)

    // (8.17) 32 buttons, one bit each. button_bit says which bit is ours for which button.
    0x05, 0x09, // (8.18) Usage Page: Button
    0x19, 0x01, // (8.19) Usage Minimum: button 1
    0x29, 0x20, // (8.20) Usage Maximum: button 32
    0x15, 0x00, // (8.21) Logical Minimum 0
    0x25, 0x01, // (8.22) Logical Maximum 1
    0x75, 0x01, // (8.23) Report Size 1 bit
    0x95, 0x20, // (8.24) Report Count 32
    0x81, 0x02, // (8.25) Input: bytes 3 to 6, one bit per button

    // (8.26) Six 16-bit axes: both sticks, then both triggers.
    0x05, 0x01, // (8.27) Usage Page: Generic Desktop
    0x09, 0x30, // (8.28) Usage X: left stick x, bytes 7-8
    0x09, 0x31, // (8.29) Usage Y: left stick y, bytes 9-10
    0x09, 0x32, // (8.30) Usage Z: right stick x, bytes 11-12
    0x09, 0x35, // (8.31) Usage Rz: right stick y, bytes 13-14
    0x09, 0x33, // (8.32) Usage Rx: left trigger, bytes 15-16
    0x09, 0x34, // (8.33) Usage Ry: right trigger, bytes 17-18
    0x16, 0x00, 0x80, // (8.34) Logical Minimum -32768
    0x26, 0xFF, 0x7F, // (8.35) Logical Maximum 32767
    0x75, 0x10, // (8.36) Report Size 16 bits
    0x95, 0x06, // (8.37) Report Count 6
    0x81, 0x02, // (8.38) Input: the six values above

    // (8.39) Everything after the axes is vendor defined: the motion data and padding.
    0x06, 0x00, 0xFF, // (8.40) Usage Page: vendor defined, for the motion data

    0x09, 0x20, // (8.41) Usage: vendor 0x20, motion timestamp in microseconds
    0x15, 0x00, // (8.42) Logical Minimum 0
    0x26, 0xFF, 0xFF, // (8.43) Logical Maximum 65535
    0x75, 0x20, // (8.44) Report Size 32 bits
    0x95, 0x01, // (8.45) Report Count 1
    0x81, 0x02, // (8.46) Input: bytes 19 to 22

    // (8.47) Motion: three accelerometer values in G and three gyroscope values in degrees
    // per second.
    0x09, 0x21, // (8.48) Usage: vendor 0x21, accelerometer x y z then gyroscope x y z
    0x16, 0x00, 0x80, // (8.49) Logical Minimum -32768
    0x26, 0xFF, 0x7F, // (8.50) Logical Maximum 32767
    0x75, 0x10, // (8.51) Report Size 16 bits
    0x95, 0x06, // (8.52) Report Count 6
    0x81, 0x02, // (8.53) Input: bytes 23 to 34

    // (8.54) Padding, so that report 1 is 64 bytes long in total.
    0x09, 0x22, // (8.55) Usage: vendor 0x22, reserved
    0x15, 0x00, // (8.56) Logical Minimum 0
    0x26, 0xFF, 0x00, // (8.57) Logical Maximum 255
    0x75, 0x08, // (8.58) Report Size 8 bits
    0x95, 0x1D, // (8.59) Report Count 29
    0x81, 0x02, // (8.60) Input: bytes 35 to 63, padding up to 64

    // (8.61) Report 2 is a 64 byte command report from the controller to the game. Our
    // answer to the features request travels in it.
    0x85, 0x02, // (8.62) Report ID 2
    0x09, 0x23, // (8.63) Usage: vendor 0x23
    0x15, 0x00, // (8.64) Logical Minimum 0
    0x26, 0xFF, 0x00, // (8.65) Logical Maximum 255
    0x75, 0x08, // (8.66) Report Size 8 bits
    0x95, 0x3F, // (8.67) Report Count 63, so 64 bytes with the id
    0x81, 0x02, // (8.68) Input

    // (8.69) Report 3 is the command report a game sends us. uhid.rs answers the features
    // request that comes this way and ignores the rest.
    0x85, 0x03, // (8.70) Report ID 3
    0x09, 0x24, // (8.71) Usage: vendor 0x24
    0x15, 0x00, // (8.72) Logical Minimum 0
    0x26, 0xFF, 0x00, // (8.73) Logical Maximum 255
    0x75, 0x08, // (8.74) Report Size 8 bits
    0x95, 0x2F, // (8.75) Report Count 47, so 48 bytes with the id
    0x91, 0x02, // (8.76) Output: what a game sends us

    0xC0, // (8.77) End Collection

];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Action, Dir};

    /// (4.24) Read one little-endian i16 out of a report.
    fn read_i16(bytes: &[u8], at: usize) -> i16 {
        i16::from_le_bytes([bytes[at], bytes[at + 1]])
    }

    /// (4.25) The whole features answer for the example config, byte for byte. Each line of
    /// `expected` is one field.
    #[test]
    fn features_for_the_gamesir_example() {
        let config = crate::config::Config::parse(include_str!("../configs/gamesir.json")).unwrap();
        let payload = build_features_payload(&config.derive_features(), &config.output_config(), config.gyro_max);

        let expected = [
            0x00, 0x00, // (4.26) protocol version
            0xFC, 0x00, // (4.27) feature bits: accelerometer, gyroscope, both sticks, both triggers
            0x07, // (4.28) physical type 7, Nintendo Switch Pro
            0x1F, // (4.29) face style hid (0 << 5), generic sub product 0x1f
            0xE8, 0x03, // (4.30) 1000 microseconds, little endian
            0x08, 0x00, // (4.31) 8 G
            0xF0, 0x0A, // (4.32) 2800 degrees per second
            0xFF, 0xCF, 0x3F, 0x00, // (4.33) the buttons that exist
            0x00, 0x00, // (4.34) no touchpads
            0xCA, 0xFE, 0xF0, 0x0D, 0xFF, 0xFF, // (4.35) serial cafef00dffff
        ];
        assert_eq!(payload, expected);
    }

    /// (8.78) A tiny descriptor reader for the test below: walks the items and adds up size
    /// times count for every Input item, per report id.
    fn input_bits_per_report(descriptor: &[u8]) -> Vec<(u8, usize)> {
        let (mut report_id, mut size, mut count) = (0u8, 0usize, 0usize);
        let mut reports: Vec<(u8, usize)> = Vec::new();
        let mut at = 0;
        while at < descriptor.len() {
            let prefix = descriptor[at];
            // (8.79) The low two bits of an item's first byte give its data length: 0, 1,
            // 2, or 3 meaning 4.
            let data_len = match prefix & 3 {
                3 => 4,
                n => n as usize,
            };
            let mut data = 0usize;
            for (i, byte) in descriptor[at + 1..at + 1 + data_len].iter().enumerate() {
                data |= (*byte as usize) << (8 * i);
            }
            // (8.80) The rest of the first byte says which item it is: Report ID, Report
            // Size, Report Count, or Input.
            match prefix & 0xFC {
                0x84 => report_id = data as u8,
                0x74 => size = data,
                0x94 => count = data,
                0x80 => {
                    match reports.iter_mut().find(|(id, _)| *id == report_id) {
                        Some((_, bits)) => *bits += size * count,
                        None => reports.push((report_id, size * count)),
                    }
                }
                _ => {}
            }
            at += 1 + data_len;
        }
        reports
    }

    /// (8.81) The descriptor must describe exactly the 64 bytes build_input_report writes,
    /// or a game would read our bytes in the wrong places.
    #[test]
    fn the_descriptor_promises_the_report_we_build() {
        let reports = input_bits_per_report(HID_DESCRIPTOR);
        let main_report_bytes = reports[0].1 / 8 + 1;
        assert_eq!(reports[0].0, 1);
        assert_eq!(main_report_bytes, INPUT_REPORT_SIZE);
        assert_eq!(reports[1].0, 2);
        assert_eq!(reports[1].1 / 8 + 1, 64);
    }

    /// (4.36) At rest: no buttons, sticks centred, triggers at the bottom of the scale, and
    /// 1 G of gravity on the accelerometer.
    #[test]
    fn a_resting_controller() {
        let report = build_input_report(&ControllerState::new());
        assert_eq!(report[0], 0x01);
        assert_eq!(&report[3..7], &[0, 0, 0, 0], "no buttons held");
        for stick in [7, 9, 11, 13] {
            assert_eq!(read_i16(&report, stick), 0);
        }
        assert_eq!(read_i16(&report, 15), -32767);
        assert_eq!(read_i16(&report, 17), -32767);
        assert_eq!(read_i16(&report, 25), -(i16::MAX / 8));
    }

    /// (4.37) South is bit 0 and R5 is bit 21, and nothing else is set.
    #[test]
    fn buttons_set_their_own_bit() {
        let mut state = ControllerState::new();
        state.set_button(Button::South, Dir::Down);
        state.set_button(Button::R5, Dir::Down);
        let report = build_input_report(&state);
        assert_eq!(report[3], 0b0000_0001);
        assert_eq!(report[4], 0);
        assert_eq!(report[5], 0b0010_0000, "R5 is bit 21, the sixth bit of byte 5");
    }

    /// (4.38) Left is bit 6, right bit 7 and down bit 5 of the first button byte.
    #[test]
    fn the_dpad_is_four_buttons() {
        let mut state = ControllerState::new();
        state.set_axis(Axis::DpadX, -1);
        assert_eq!(build_input_report(&state)[3], 0x40, "left is bit 6");
        state.set_axis(Axis::DpadX, 1);
        state.set_axis(Axis::DpadY, 1);
        assert_eq!(build_input_report(&state)[3], 0x80 | 0x20, "right and down");
    }

    /// (4.39) A full trigger reaches the top of the scale, a stick pushed fully left the
    /// bottom.
    #[test]
    fn a_full_trigger_and_a_full_stick() {
        let mut state = ControllerState::new();
        state.push_action(Action::Analog { axis: Axis::Rt, value: 32767 });
        state.push_action(Action::Analog { axis: Axis::LeftThumbX, value: -32767 });
        let report = build_input_report(&state);
        assert_eq!(read_i16(&report, 17), 32767);
        assert_eq!(read_i16(&report, 7), -32767);
    }

    /// (4.40) Yaw lands at byte 33 and pitch at byte 29.
    #[test]
    fn gyro_goes_to_the_right_places() {
        let mut state = ControllerState::new();
        state.push_action(Action::Analog { axis: Axis::YawDiff, value: 1234 });
        state.push_action(Action::Analog { axis: Axis::PitchDiff, value: -55 });
        let report = build_input_report(&state);
        assert_eq!(read_i16(&report, 33), 1234);
        assert_eq!(read_i16(&report, 29), -55);
    }
}
