//! (3.51) The controller we pretend to be, in the SInput format
//! (https://docs.handheldlegend.com/s/sinput). Plain data in, plain bytes out: nothing in
//! this file touches a device, so all of it can be tested without a gamepad.

use std::collections::BTreeSet;

use serde::Deserialize;

use crate::state::{Axis, Button};

/// (3.52) What kind of pad the game should believe it sees. The number goes into byte 4 of
/// the features answer, so the values are the specification's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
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
