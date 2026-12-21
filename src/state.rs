//! (2.1) The words the whole program speaks: buttons, axes, and one snapshot of the pretend
//! controller. Input devices are translated into these types, and the virtual device is
//! built from them, so nothing else needs to know what a particular pad calls things.

use serde::{Deserialize, Serialize};

/// (2.2) Every button the virtual controller has. Face buttons are named by where they sit
/// (south is the bottom one, A on an Xbox pad), so the names hold for any brand of pad. The
/// order matters: a button's position in this list is its bit in ControllerState.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    North,
    South,
    East,
    West,
    RightBumper,
    LeftBumper,
    LeftStick,
    RightStick,
    Select,
    Start,
    Share,
    Mode,
    L4,
    R4,
    L5,
    R5,
}

impl Button {
    /// (14.31) The letter printed on an Xbox-style pad, for messages in the window. "B
    /// (East)" is quicker to understand than "East" alone.
    pub fn label(self) -> &'static str {
        match self {
            Button::South => "A",
            Button::East => "B",
            Button::West => "X",
            Button::North => "Y",
            Button::LeftBumper => "LB",
            Button::RightBumper => "RB",
            Button::LeftStick => "left stick click",
            Button::RightStick => "right stick click",
            Button::Select => "select",
            Button::Start => "start",
            Button::Share => "share",
            Button::Mode => "mode",
            Button::L4 => "L4",
            Button::R4 => "R4",
            Button::L5 => "L5",
            Button::R5 => "R5",
        }
    }

    /// (2.3) Every button in declaration order, for code that has to visit each one (the
    /// window's buttons, the label test). The array length makes the compiler check we did
    /// not forget one when the enum grows.
    pub const ALL: [Button; 16] = [
        Button::North,
        Button::South,
        Button::East,
        Button::West,
        Button::RightBumper,
        Button::LeftBumper,
        Button::LeftStick,
        Button::RightStick,
        Button::Select,
        Button::Start,
        Button::Share,
        Button::Mode,
        Button::L4,
        Button::R4,
        Button::L5,
        Button::R5,
    ];
}

/// (2.4) Everything that has a value on a scale instead of on or off. The serde renames
/// keep the names the config file uses (lthumb_x and friends) while the Rust names stay
/// readable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    #[serde(rename = "lthumb_x")]
    LeftThumbX,
    #[serde(rename = "lthumb_y")]
    LeftThumbY,
    #[serde(rename = "rthumb_x")]
    RightThumbX,
    #[serde(rename = "rthumb_y")]
    RightThumbY,
    Lt,
    Rt,
    DpadX,
    DpadY,
    // (2.5) YawDiff and PitchDiff are gyro movement since the last report, not a position.
    // They are added up between reports and cleared after each one (see push_action and
    // clear_motion).
    YawDiff,
    PitchDiff,
    // (2.6) Gravity as the accelerometer sees it. Nothing in this project moves it, but a
    // controller lying flat still feels 1G, and some games refuse a gyro that reads 0 here.
    AccelY,
}

impl Axis {
    /// (2.7) Every axis, in declaration order. ControllerState sizes its array from this,
    /// so an axis's index in the array is `axis as usize`.
    pub const ALL: [Axis; 11] = [
        Axis::LeftThumbX,
        Axis::LeftThumbY,
        Axis::RightThumbX,
        Axis::RightThumbY,
        Axis::Lt,
        Axis::Rt,
        Axis::DpadX,
        Axis::DpadY,
        Axis::YawDiff,
        Axis::PitchDiff,
        Axis::AccelY,
    ];

    /// (2.8) The one scale each axis uses inside the program. Every device's numbers are
    /// stretched onto it on the way in, and from it onto the output's scale on the way out,
    /// so no two devices ever have to agree with each other. Sticks and gyro are centred on
    /// 0, triggers start at 0, the d-pad is just -1, 0 or 1.
    pub fn canonical_range(self) -> AxisRange {
        match self {
            Axis::LeftThumbX
            | Axis::LeftThumbY
            | Axis::RightThumbX
            | Axis::RightThumbY
            | Axis::YawDiff
            | Axis::PitchDiff
            | Axis::AccelY => AxisRange::new(-32767, 32767),
            Axis::Lt | Axis::Rt => AxisRange::new(0, 32767),
            Axis::DpadX | Axis::DpadY => AxisRange::new(-1, 1),
        }
    }
}

/// (2.9) A button going Up (released) or Down (pressed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
}

/// (2.10) The smallest and largest value an axis reports. min may be larger than max: that
/// is how a config says "this axis runs backwards".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxisRange {
    pub min: i32,
    pub max: i32,
}

impl AxisRange {
    pub const fn new(min: i32, max: i32) -> Self {
        AxisRange { min, max }
    }

    /// (2.11) Stretch `value` from the scale `src` onto the scale `dst`, keeping how far
    /// along the scale it is. If src runs backwards, the result comes out flipped.
    pub fn remap(value: i32, src: AxisRange, dst: AxisRange) -> i32 {
        // (2.12) Same scale on both sides: nothing to stretch, and skipping the arithmetic
        // keeps the value exact.
        if src == dst {
            return value;
        }
        // (2.13) Work in i64: a value times a span can be far bigger than an i32 can hold.
        // Spans, not ends, because the two scales have different widths.
        let src_span = i64::from(src.max) - i64::from(src.min);
        let dst_span = i64::from(dst.max) - i64::from(dst.min);
        let shifted = i64::from(value) - i64::from(src.min);
        (shifted * dst_span / src_span + i64::from(dst.min)) as i32
    }
}

/// (2.14) One thing a device said, already in our words: an axis moved to a value, or a
/// button went up or down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Analog { axis: Axis, value: i32 },
    Digital { button: Button, dir: Dir },
}

/// (2.15) Everything we currently believe about the pretend controller. Devices push
/// Actions into it, and the timer reads the whole picture out about once a millisecond.
#[derive(Debug, Clone)]
pub struct ControllerState {
    // (2.16) One bit per button, bit number = `button as u32`. Sixteen buttons fit with
    // room to spare.
    buttons: u32,
    // (2.17) One value per axis, on that axis's canonical scale, indexed by `axis as
    // usize`.
    axes: [i32; Axis::ALL.len()],
}

impl ControllerState {
    /// (2.18) A controller at rest: no buttons down, sticks centred, and gravity pointing
    /// down.
    pub fn new() -> Self {
        let mut axes = [0; Axis::ALL.len()];
        // (2.19) 1G on the accelerometer's scale is about an eighth of the full range, and
        // pointing down is negative.
        axes[Axis::AccelY as usize] = -(i32::from(i16::MAX) / 8);
        ControllerState { buttons: 0, axes }
    }

    /// (2.20) Apply one Action to the state.
    pub fn push_action(&mut self, action: Action) {
        match action {
            Action::Digital { button, dir } => self.set_button(button, dir),
            Action::Analog { axis, value } => match axis {
                // (2.21) A stick says "I am here", so the newest value wins. A gyro says "I
                // turned this much since last time", so two readings between reports must
                // be added, or quick flicks lose half their movement.
                Axis::YawDiff | Axis::PitchDiff => self.axes[axis as usize] += value,
                _ => self.axes[axis as usize] = value,
            },
        }
    }

    /// (2.22) Press or release one button by setting or clearing only its own bit, so one
    /// button can never disturb another.
    pub fn set_button(&mut self, button: Button, dir: Dir) {
        let bit = 1 << (button as u32);
        match dir {
            Dir::Down => self.buttons |= bit,
            Dir::Up => self.buttons &= !bit,
        }
    }

    /// (14.32) Let go of every button at once. Used whenever the key-to-button table
    /// changes while keys may be held, so no button is left stuck down.
    pub fn release_all_buttons(&mut self) {
        self.buttons = 0;
    }

    /// (2.23) True while the button's bit is set.
    pub fn is_pressed(&self, button: Button) -> bool {
        self.buttons & (1 << (button as u32)) != 0
    }

    /// (2.24) The current value of one axis, on its canonical scale.
    pub fn axis(&self, axis: Axis) -> i32 {
        self.axes[axis as usize]
    }

    /// (2.25) Only for tests: put an axis exactly where a test wants it, without going
    /// through a device.
    #[cfg(test)]
    pub fn set_axis(&mut self, axis: Axis, value: i32) {
        self.axes[axis as usize] = value;
    }

    /// (2.26) Gyro movement is "since the last report", so once a report has been sent the
    /// counters start again from zero.
    pub fn clear_motion(&mut self) {
        self.axes[Axis::YawDiff as usize] = 0;
        self.axes[Axis::PitchDiff as usize] = 0;
    }
}

/// (2.27) Default is the controller at rest, the same as new().
impl Default for ControllerState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (2.28) Two scales the tests use a lot: a one-byte trigger and our canonical trigger.
    const BYTE: AxisRange = AxisRange::new(0, 255);
    const TRIGGER: AxisRange = AxisRange::new(0, 32767);

    /// (2.29) Same scale in and out: the value must come back untouched.
    #[test]
    fn same_range_changes_nothing() {
        assert_eq!(AxisRange::remap(123, BYTE, BYTE), 123);
    }

    /// (2.30) The bottom and top of one scale must land exactly on the bottom and top of
    /// the other.
    #[test]
    fn ends_land_on_ends() {
        assert_eq!(AxisRange::remap(0, BYTE, TRIGGER), 0);
        assert_eq!(AxisRange::remap(255, BYTE, TRIGGER), 32767);
    }

    /// (2.31) A centred stick has to stay centred. Off by one is allowed because the two
    /// scales have an even and an odd number of steps.
    #[test]
    fn middle_lands_in_the_middle() {
        let stick = AxisRange::new(-32768, 32767);
        let centred = AxisRange::remap(0, stick, Axis::LeftThumbX.canonical_range());
        assert!(centred.abs() <= 1, "centre drifted to {centred}");
    }

    /// (2.32) A range written backwards in the config turns the axis around.
    #[test]
    fn a_backwards_source_flips_the_axis() {
        let mouse = AxisRange::new(1023, -1023);
        let canon = Axis::YawDiff.canonical_range();
        assert_eq!(AxisRange::remap(1023, mouse, canon), -32767);
        assert_eq!(AxisRange::remap(-1023, mouse, canon), 32767);
    }

    /// (2.33) The widest possible scale must not overflow. In a debug build an overflow
    /// would stop the program, so reaching the end of this test is the check.
    #[test]
    fn big_values_do_not_overflow() {
        let wide = AxisRange::new(i32::MIN, i32::MAX);
        let _ = AxisRange::remap(i32::MAX, wide, TRIGGER);
    }

    /// (2.34) Pressing two buttons and releasing one must leave the other pressed.
    #[test]
    fn buttons_go_down_and_up() {
        let mut state = ControllerState::new();
        state.set_button(Button::South, Dir::Down);
        state.set_button(Button::R5, Dir::Down);
        assert!(state.is_pressed(Button::South) && state.is_pressed(Button::R5));
        assert!(!state.is_pressed(Button::North));

        state.set_button(Button::South, Dir::Up);
        assert!(!state.is_pressed(Button::South));
        assert!(state.is_pressed(Button::R5));
    }

    /// (14.33) Every button needs a letter for the window's messages.
    #[test]
    fn every_button_has_a_label() {
        for button in Button::ALL {
            assert!(!button.label().is_empty(), "{button:?}");
        }
    }

    /// (14.34) After release_all_buttons nothing is held, whatever was down before.
    #[test]
    fn releasing_all_buttons_lets_go_of_everything() {
        let mut state = ControllerState::new();
        state.set_button(Button::South, Dir::Down);
        state.set_button(Button::L5, Dir::Down);
        state.release_all_buttons();
        assert!(!state.is_pressed(Button::South) && !state.is_pressed(Button::L5));
    }

    /// (2.35) Stick values replace each other, gyro values add up, and clear_motion empties
    /// the gyro.
    #[test]
    fn positions_replace_but_motion_adds_up() {
        let mut state = ControllerState::new();
        state.push_action(Action::Analog { axis: Axis::LeftThumbX, value: 10 });
        state.push_action(Action::Analog { axis: Axis::LeftThumbX, value: 20 });
        assert_eq!(state.axis(Axis::LeftThumbX), 20);

        state.push_action(Action::Analog { axis: Axis::YawDiff, value: 10 });
        state.push_action(Action::Analog { axis: Axis::YawDiff, value: 20 });
        assert_eq!(state.axis(Axis::YawDiff), 30);

        state.clear_motion();
        assert_eq!(state.axis(Axis::YawDiff), 0);
    }

    /// (2.36) A fresh controller already feels gravity.
    #[test]
    fn gravity_starts_pointing_down() {
        assert!(ControllerState::new().axis(Axis::AccelY) < 0);
    }
}
