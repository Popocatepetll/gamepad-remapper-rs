//! (3.19) The settings file: which devices to read, what each of their keys and axes means,
//! and what the finished controller should claim to be. Every check happens while reading,
//! so a config that loads is a config the rest of the program can trust.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::codes;
use crate::sinput::{EnabledFeatures, FaceStyle, Feature, OutputConfig, PhysicalType};
use crate::state::{Axis, AxisRange, Button};

/// (3.20) The whole file. physical_type, face_style and serial describe the virtual pad to
/// games, gyro_max tells them how fast the gyro can turn (degrees per second), and inputs
/// lists the real devices to merge.
#[derive(Debug, Deserialize, Serialize)]
pub struct Config {
    pub physical_type: PhysicalType,
    pub face_style: FaceStyle,
    pub gyro_max: u16,
    pub serial: Serial,
    pub inputs: Vec<InputConfig>,
}

/// (3.21) One real device. source is the path of its event file, best taken from
/// /dev/input/by-id so it survives being plugged into another port. keys and axes may be
/// left out of the file, which means an empty list.
#[derive(Debug, Deserialize, Serialize)]
pub struct InputConfig {
    pub source: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<KeyEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub axes: Vec<AxisEntry>,
}

/// (3.22) One line like ["BTN_SOUTH", "south"]: when the device reports key 0x130, press
/// south. The file holds a name, but we keep the number, because that is what the device
/// sends.
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(try_from = "(String, Button)", into = "(String, Button)")]
pub struct KeyEntry {
    pub code: u16,
    pub button: Button,
}

/// (3.23) serde reads the pair, and this turns the name into its code. An unknown name
/// becomes an error that quotes the name, and serde adds the line and column.
impl TryFrom<(String, Button)> for KeyEntry {
    type Error = String;

    fn try_from((name, button): (String, Button)) -> Result<Self, String> {
        let code = codes::parse_key(&name).ok_or_else(|| format!("unknown key name {name:?}"))?;
        Ok(KeyEntry { code, button })
    }
}

/// (15.1) The way back, for saving: the code becomes the kernel's name again. A code with
/// no name (possible after learning a key in the window) is written as KEY_<number>.
impl From<KeyEntry> for (String, Button) {
    fn from(entry: KeyEntry) -> (String, Button) {
        let name = codes::key_name(entry.code).map_or_else(|| format!("KEY_{}", entry.code), str::to_string);
        (name, entry.button)
    }
}

/// (3.24) Abs axes report where something is (a stick), Rel axes report how far it moved (a
/// mouse). Their codes overlap, so we must remember which kind a code is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisKind {
    Abs,
    Rel,
}

/// (3.25) One axis line, ["ABS_X", "lthumb_x"] or with a range of its own, ["REL_X",
/// "yaw_diff", 1023, -1023]. Without a range, an Abs axis asks the device for its range and
/// a Rel axis is taken as already on our scale.
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(try_from = "Vec<serde_json::Value>", into = "Vec<serde_json::Value>")]
pub struct AxisEntry {
    pub kind: AxisKind,
    pub code: u16,
    pub axis: Axis,
    pub src: Option<AxisRange>,
}

/// (3.26) The two shapes mix strings and numbers, so serde hands us a loose list and we
/// check it by hand. That way each mistake gets its own message instead of serde's "did not
/// match".
impl TryFrom<Vec<serde_json::Value>> for AxisEntry {
    type Error = String;

    fn try_from(items: Vec<serde_json::Value>) -> Result<Self, String> {
        if items.len() != 2 && items.len() != 4 {
            return Err(format!("an axis needs 2 or 4 items, got {}", items.len()));
        }
        let name = items[0].as_str().ok_or("the first item of an axis must be a name")?;
        // (3.27) The second item must be one of our axis names (see Axis in state.rs).
        let axis: Axis = serde_json::from_value(items[1].clone())
            .map_err(|_| format!("{name}: unknown axis {}", items[1]))?;

        // (3.28) With four items, the last two are the device's own range for this axis.
        let src = if items.len() == 4 {
            let number = |v: &serde_json::Value| v.as_i64().and_then(|n| i32::try_from(n).ok());
            let (Some(min), Some(max)) = (number(&items[2]), number(&items[3])) else {
                return Err(format!("{name}: the range must be two whole numbers"));
            };
            // (3.29) A range with no width would make remap divide by zero.
            if min == max {
                return Err(format!("{name}: a range from {min} to {max} has no width"));
            }
            Some(AxisRange::new(min, max))
        } else {
            None
        };

        // (3.30) The name decides the kind: an ABS_ name is absolute, a REL_ name is
        // relative.
        if let Some(code) = codes::parse_abs_axis(name) {
            Ok(AxisEntry { kind: AxisKind::Abs, code, axis, src })
        } else if let Some(code) = codes::parse_rel_axis(name) {
            Ok(AxisEntry { kind: AxisKind::Rel, code, axis, src })
        } else {
            Err(format!("unknown axis name {name:?}"))
        }
    }
}

/// (15.2) The way back, for saving: the code becomes its kernel name again, and the range
/// is written only if the file had one.
impl From<AxisEntry> for Vec<serde_json::Value> {
    fn from(entry: AxisEntry) -> Vec<serde_json::Value> {
        let name = match entry.kind {
            AxisKind::Abs => codes::abs_axis_name(entry.code),
            AxisKind::Rel => codes::rel_axis_name(entry.code),
        };
        let mut items = vec![
            serde_json::json!(name.unwrap_or("ABS_X")),
            serde_json::to_value(entry.axis).unwrap(),
        ];
        if let Some(range) = entry.src {
            items.push(range.min.into());
            items.push(range.max.into());
        }
        items
    }
}

/// (3.31) The serial number the virtual pad reports: twelve hex digits in the file, six
/// bytes in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Serial(pub [u8; 6]);

/// (15.3) Six bytes back to twelve lowercase hex digits, for saving.
impl From<Serial> for String {
    fn from(serial: Serial) -> String {
        serial.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// (3.32) Twelve hex digits to six bytes. Anything else is refused with the text quoted.
impl TryFrom<String> for Serial {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        // (3.33) Check the length and ASCII first, so the slicing below can never split a
        // character.
        if text.len() != 12 || !text.is_ascii() {
            return Err(format!("serial must be 12 hex digits, got {text:?}"));
        }
        let mut bytes = [0u8; 6];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
                .map_err(|_| format!("serial {text:?} is not hexadecimal"))?;
        }
        Ok(Serial(bytes))
    }
}

/// (15.4) serde_json's pretty printer puts every item of a list on its own line, so one key
/// pair takes four lines. This puts each innermost list back on one line, so a saved file
/// still reads like the one written by hand.
fn one_line_pairs(pretty: &str) -> String {
    let mut out = Vec::new();
    let mut lines = pretty.lines();
    while let Some(line) = lines.next() {
        // (15.5) A line that is only "[" opens a list of plain values (a pair). Anything
        // else is copied as it is.
        if line.trim() != "[" {
            out.push(line.to_string());
            continue;
        }
        let indent = &line[..line.len() - line.trim_start().len()];
        let mut items = Vec::new();
        let mut closing = "]";
        // (15.6) Collect the items up to the closing bracket, then write them on a single
        // line.
        for inner in lines.by_ref() {
            if inner.trim_start().starts_with(']') {
                closing = inner.trim();
                break;
            }
            items.push(inner.trim().trim_end_matches(',').to_string());
        }
        out.push(format!("{indent}[{}{closing}", items.join(", ")));
    }
    out.join("\n")
}

impl Config {
    /// (3.34) Read and check a config file. The error says which file, and the parse error
    /// under it says what and where.
    pub fn load(path: impl AsRef<Path>) -> Result<Config> {
        let path = path.as_ref();
        let text = fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
        let config = Config::parse(&text).with_context(|| format!("bad config {}", path.display()))?;
        Ok(config)
    }

    /// (15.7) Write the config back to a file, with kernel names and tidy pairs.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        let text = one_line_pairs(&serde_json::to_string_pretty(self)?);
        // (15.8) Write a temporary file and rename it over the real one. A rename is all or
        // nothing, so a crash half way cannot leave a broken config behind.
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, text + "\n").with_context(|| format!("cannot write {}", temporary.display()))?;
        fs::rename(&temporary, path).with_context(|| format!("cannot replace {}", path.display()))?;
        Ok(())
    }

    /// (3.35) Parse a config from text. Kept apart from load so tests can feed it strings.
    pub fn parse(text: &str) -> Result<Config> {
        let config: Config = serde_json::from_str(text)?;
        // (3.36) Valid JSON with no devices could never do anything, so say so instead of
        // running quietly.
        if config.inputs.is_empty() {
            bail!("the config lists no inputs, so there is nothing to merge");
        }
        Ok(config)
    }

    /// (14.8) Make key `code` on device `slot` press `button`. A button has only one key in
    /// the whole config, and a key means only one button on its device, so both old
    /// bindings go first.
    pub fn assign_key(&mut self, slot: usize, code: u16, button: Button) {
        for input in &mut self.inputs {
            // (14.9) Take the button away from every device...
            input.keys.retain(|k| k.button != button);
        }
        // (14.10) ...and take the key away from whatever button it pressed before.
        self.inputs[slot].keys.retain(|k| k.code != code);
        self.inputs[slot].keys.push(KeyEntry { code, button });
    }

    /// (16.1) True if both configs list the same device paths in the same order. Open
    /// devices are matched to the config by position, so only then may one config replace
    /// the other while the program runs.
    pub fn same_devices(&self, other: &Config) -> bool {
        self.inputs.len() == other.inputs.len()
            && self.inputs.iter().zip(&other.inputs).all(|(a, b)| a.source == b.source)
    }

    /// (4.1) The part of the config that describes the virtual pad.
    pub fn output_config(&self) -> OutputConfig {
        OutputConfig {
            physical_type: self.physical_type,
            face_style: self.face_style,
            serial: self.serial.0,
        }
    }

    /// (3.37) Work out what the virtual pad has, from what the inputs map. A pad with no
    /// gyro lines must not tell games it has a gyro.
    pub fn derive_features(&self) -> EnabledFeatures {
        let mut enabled = EnabledFeatures::default();

        // (3.38) Every button and axis mapped by any device.
        for input in &self.inputs {
            enabled.buttons.extend(input.keys.iter().map(|k| k.button));
            enabled.axes.extend(input.axes.iter().map(|a| a.axis));
        }

        let has = |axis| enabled.axes.contains(&axis);
        let mut features = Vec::new();
        if has(Axis::LeftThumbX) || has(Axis::LeftThumbY) {
            features.push(Feature::LeftStick);
        }
        if has(Axis::RightThumbX) || has(Axis::RightThumbY) {
            features.push(Feature::RightStick);
        }
        if has(Axis::Lt) {
            features.push(Feature::LeftTrigger);
        }
        if has(Axis::Rt) {
            features.push(Feature::RightTrigger);
        }
        // (3.39) The gyro and the accelerometer travel together in the report, so one
        // brings the other.
        if has(Axis::YawDiff) || has(Axis::PitchDiff) {
            features.push(Feature::Gyroscope);
            features.push(Feature::Accelerometer);
        }
        enabled.has_dpad = has(Axis::DpadX) || has(Axis::DpadY);
        enabled.features.extend(features);
        enabled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (3.40) A full config with three devices, including a mouse used as a gyro.
    const EXAMPLE: &str = include_str!("../configs/gamesir.json");

    /// (3.41) The example file loads, and its first key reads as the right code and button.
    #[test]
    fn the_example_config_loads() {
        let config = Config::parse(EXAMPLE).unwrap();
        assert_eq!(config.physical_type, PhysicalType::NintendoSwitchPro);
        assert_eq!(config.gyro_max, 2800);
        assert_eq!(config.serial, Serial([0xca, 0xfe, 0xf0, 0x0d, 0xff, 0xff]));
        assert_eq!(config.inputs.len(), 3);
        assert_eq!(config.inputs[0].keys.len(), 11);
        assert_eq!(config.inputs[0].keys[0].code, 0x130);
        assert_eq!(config.inputs[0].keys[0].button, Button::South);
    }

    /// (5.1) The Xbox-style config: a d-pad and triggers, no gyro, and the Kreo pad's axis
    /// codes (right stick on ABS_RX, left trigger on ABS_Z).
    #[test]
    fn the_xbox_style_config_has_no_gyro() {
        let config = Config::parse(include_str!("../configs/xbox-style.json")).unwrap();
        assert_eq!(config.physical_type, PhysicalType::Xbox360);
        let enabled = config.derive_features();
        assert!(enabled.has_dpad);
        assert!(!enabled.features.contains(&Feature::Gyroscope));
        assert!(enabled.features.contains(&Feature::RightTrigger));
        let axes = &config.inputs[0].axes;
        assert_eq!(axes[2].code, 3);
        assert_eq!(axes[4].code, 2);
    }

    /// (13.1) The xpad driver reports the X button as BTN_X, which the kernel defines as
    /// BTN_NORTH. The Xbox config swaps north and west so X and Y end up where they are
    /// printed.
    #[test]
    fn on_an_xbox_pad_btn_north_is_the_left_button() {
        let config = Config::parse(include_str!("../configs/xbox-style.json")).unwrap();
        let button_for = |code: u16| config.inputs[0].keys.iter().find(|k| k.code == code).unwrap().button;
        assert_eq!(button_for(0x133), Button::West, "BTN_NORTH, pressed by X");
        assert_eq!(button_for(0x134), Button::North, "BTN_WEST, pressed by Y");
    }

    /// (14.11) Assigning the right bumper's key to South: South has only that key, the old
    /// South key is unbound, and the right bumper button lost its key.
    #[test]
    fn assigning_a_key_moves_the_button_to_it() {
        let mut config = Config::parse(include_str!("../configs/xbox-style.json")).unwrap();
        config.assign_key(0, 0x137, Button::South);

        let keys = &config.inputs[0].keys;
        let south: Vec<u16> = keys.iter().filter(|k| k.button == Button::South).map(|k| k.code).collect();
        assert_eq!(south, [0x137], "South has exactly one key now, the new one");
        assert!(keys.iter().all(|k| k.button != Button::RightBumper || k.code != 0x137));
        assert_eq!(keys.iter().filter(|k| k.code == 0x137).count(), 1, "a key means one thing");
        assert!(!keys.iter().any(|k| k.code == 0x130));
        assert!(!keys.iter().any(|k| k.button == Button::RightBumper));
    }

    /// (16.2) Same file twice matches, a file with other devices does not.
    #[test]
    fn a_config_can_only_be_swapped_for_one_with_the_same_devices() {
        let a = Config::parse(include_str!("../configs/xbox-style.json")).unwrap();
        let b = Config::parse(include_str!("../configs/xbox-style.json")).unwrap();
        let other = Config::parse(EXAMPLE).unwrap();
        assert!(a.same_devices(&b));
        assert!(!a.same_devices(&other), "different devices");
    }

    /// (14.12) Repeating an assignment must not add a second copy of the key.
    #[test]
    fn assigning_the_same_key_again_changes_nothing() {
        let mut config = Config::parse(include_str!("../configs/xbox-style.json")).unwrap();
        let before = config.inputs[0].keys.len();
        config.assign_key(0, 0x130, Button::South);
        assert_eq!(config.inputs[0].keys.len(), before);
    }

    /// (15.9) Round trip: write a config out, read it back, and nothing has changed.
    #[test]
    fn a_saved_config_reads_back_the_same() {
        for example in [EXAMPLE, include_str!("../configs/xbox-style.json")] {
            let config = Config::parse(example).unwrap();
            let written = serde_json::to_string_pretty(&config).unwrap();
            let again = Config::parse(&written).unwrap();
            assert_eq!(serde_json::to_string(&config).unwrap(), serde_json::to_string(&again).unwrap());
            assert_eq!(again.derive_features(), config.derive_features());
        }
    }

    /// (15.10) The tidied file has each pair on one line and still reads back the same.
    #[test]
    fn pairs_are_put_back_on_one_line() {
        let config = Config::parse(EXAMPLE).unwrap();
        let tidy = one_line_pairs(&serde_json::to_string_pretty(&config).unwrap());
        assert!(tidy.contains(r#"["BTN_SOUTH", "south"],"#), "{tidy}");
        assert!(tidy.contains(r#"["REL_X", "yaw_diff", 1023, -1023],"#), "{tidy}");
        let again = Config::parse(&tidy).unwrap();
        assert_eq!(again.derive_features(), config.derive_features());
        assert_eq!(again.inputs[2].axes[0].src, config.inputs[2].axes[0].src);
    }

    /// (15.11) A saved file holds names, not numbers, keeps the mouse's range, and writes
    /// the serial as hex.
    #[test]
    fn saving_uses_the_kernel_names_and_keeps_ranges() {
        let text = serde_json::to_string(&Config::parse(EXAMPLE).unwrap()).unwrap();
        assert!(text.contains(r#"["BTN_SOUTH","south"]"#), "{text}");
        assert!(text.contains(r#"["REL_X","yaw_diff",1023,-1023]"#), "{text}");
        assert!(text.contains(r#""serial":"cafef00dffff""#), "{text}");
        assert!(text.contains(r#""physical_type":"nintendo_switch_pro""#), "{text}");
    }

    /// (3.42) The mouse line is a relative axis with its own backwards range, while the
    /// pad's sticks have none and will ask the device.
    #[test]
    fn the_mouse_is_a_gyro_with_a_backwards_range() {
        let config = Config::parse(EXAMPLE).unwrap();
        let yaw = config.inputs[2].axes[0];
        assert_eq!(yaw.kind, AxisKind::Rel);
        assert_eq!(yaw.axis, Axis::YawDiff);
        assert_eq!(yaw.src, Some(AxisRange::new(1023, -1023)));
        assert_eq!(config.inputs[0].axes[0].src, None);
        assert_eq!(config.inputs[0].axes[0].kind, AxisKind::Abs);
    }

    /// (3.43) The example maps sticks, triggers and a gyro, so exactly those features are
    /// claimed, plus the d-pad and all sixteen buttons.
    #[test]
    fn features_follow_the_mappings() {
        let enabled = Config::parse(EXAMPLE).unwrap().derive_features();
        let expected: Vec<Feature> = vec![
            Feature::Accelerometer,
            Feature::Gyroscope,
            Feature::LeftStick,
            Feature::RightStick,
            Feature::LeftTrigger,
            Feature::RightTrigger,
        ];
        for feature in &expected {
            assert!(enabled.features.contains(feature), "{feature:?} missing");
        }
        assert_eq!(enabled.features.len(), expected.len());
        assert!(enabled.has_dpad);
        assert_eq!(enabled.buttons.len(), 16);
        assert!(enabled.buttons.contains(&Button::L4));
    }

    /// (3.44) One stick and one button: only the left stick is claimed, and there is no
    /// d-pad.
    #[test]
    fn a_pad_without_gyro_does_not_claim_one() {
        let config = Config::parse(&with_input(
            r#"{"source":"/x","axes":[["ABS_X","lthumb_x"]],"keys":[["BTN_SOUTH","south"]]}"#,
        ))
        .unwrap();
        let enabled = config.derive_features();
        assert_eq!(enabled.features.len(), 1);
        assert!(enabled.features.contains(&Feature::LeftStick));
        assert!(!enabled.has_dpad);
    }

    /// (3.45) A minimal config around one input entry, for the tests below.
    fn with_input(input: &str) -> String {
        format!(
            r#"{{"physical_type":"standard","face_style":"hid","gyro_max":1,
                 "serial":"000000000000","inputs":[{input}]}}"#
        )
    }

    /// (3.46) A typo in a key name or an axis name ends up in the error message.
    #[test]
    fn typos_are_reported_by_name() {
        let err = Config::parse(&with_input(r#"{"source":"/x","keys":[["BTN_SOTH","south"]]}"#)).unwrap_err();
        assert!(err.to_string().contains("BTN_SOTH"), "{err}");

        let err = Config::parse(&with_input(r#"{"source":"/x","axes":[["ABS_X","left_stik"]]}"#)).unwrap_err();
        assert!(err.to_string().contains("left_stik"), "{err}");
    }

    /// (3.47) A range from 5 to 5 is refused.
    #[test]
    fn a_range_with_no_width_is_refused() {
        let err = Config::parse(&with_input(r#"{"source":"/x","axes":[["REL_X","yaw_diff",5,5]]}"#)).unwrap_err();
        assert!(err.to_string().contains("no width"), "{err}");
    }

    /// (3.48) Too short, not hex, and too long are all refused.
    #[test]
    fn bad_serials_are_refused() {
        for serial in ["abc", "zzzzzzzzzzzz", "cafef00dffffff"] {
            let text = format!(
                r#"{{"physical_type":"standard","face_style":"hid","gyro_max":1,"serial":"{serial}",
                    "inputs":[{{"source":"/x"}}]}}"#
            );
            assert!(Config::parse(&text).is_err(), "{serial} was accepted");
        }
    }
}
