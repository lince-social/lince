//! Configuration of the physical-session host: outputs (mode, position, scale, VRR, off), input
//! devices (acceleration, natural scrolling, tapping), the keymap, key repeat, and the host's
//! own keys. The Program may fill [`DrmConfig`] itself; [`DrmConfig::from_lookup`] reads the
//! `LINCE_DRM_*` variables (`from_env` with the process environment).

use crate::kms::formats::XRGB8888;
use crate::kms::modes::ModeRequest;
use std::path::PathBuf;

/// libinput's pointer acceleration profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccelProfile {
    Flat,
    Adaptive,
}

/// Settings applied to every input device that supports them; `None` keeps libinput's default.
#[derive(Clone, Debug, PartialEq)]
pub struct InputConfig {
    pub accel_profile: Option<AccelProfile>,
    /// −1 … 1.
    pub accel_speed: Option<f64>,
    /// Natural scrolling on touchpads.
    pub natural_scroll: Option<bool>,
    /// Natural scrolling on mice.
    pub natural_scroll_mouse: Option<bool>,
    pub tap: Option<bool>,
    pub tap_drag: Option<bool>,
    pub left_handed: Option<bool>,
    /// Disable the touchpad while typing.
    pub dwt: Option<bool>,
    pub middle_emulation: Option<bool>,
}

impl Default for InputConfig {
    fn default() -> Self {
        InputConfig {
            accel_profile: None,
            accel_speed: None,
            natural_scroll: None,
            natural_scroll_mouse: None,
            tap: Some(true),
            tap_drag: None,
            left_handed: None,
            dwt: None,
            middle_emulation: None,
        }
    }
}

/// One output's settings, by connector name ("eDP-1", "HDMI-A-1").
#[derive(Clone, Debug, PartialEq)]
pub struct OutputConfig {
    pub name: String,
    pub enabled: bool,
    pub mode: Option<ModeRequest>,
    /// Top-left corner in the pointer's layout, logical px. Default: side by side, left to
    /// right in slot order.
    pub position: Option<[i32; 2]>,
    /// Device px per logical px. Default 1.
    pub scale: Option<f32>,
    /// Adaptive sync: `None` turns it on when the connector and the CRTC support it (the owner's
    /// priority: a frame shows the moment it is ready); `Some(false)` keeps it off.
    pub vrr: Option<bool>,
}

impl OutputConfig {
    pub fn named(name: &str) -> OutputConfig {
        OutputConfig {
            name: name.to_string(),
            enabled: true,
            mode: None,
            position: None,
            scale: None,
            vrr: None,
        }
    }
}

/// An XKB keymap by names (RMLVO). Empty fields take xkbcommon's defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeymapNames {
    pub rules: String,
    pub model: String,
    pub layout: String,
    pub variant: String,
    pub options: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DrmConfig {
    /// The card node; default: the seat's primary GPU.
    pub device: Option<PathBuf>,
    pub outputs: Vec<OutputConfig>,
    /// At most this many outputs (and never more than the Stage takes).
    pub max_outputs: usize,
    /// Scan-out buffers per output: 2 (one shown, one pending; the clock never has two frames
    /// in flight on one output) or 3.
    pub ring: usize,
    /// The scan-out format.
    pub format: u32,
    /// Show the pointer on the cursor plane.
    pub cursor_plane: bool,
    pub input: InputConfig,
    /// A keymap for the Stage's xkb state; `None`: the Stage's default (`XKB_DEFAULT_*`).
    pub keymap: Option<KeymapNames>,
    /// Key repeat (rate per second, delay ms) for native content; `None`: the Stage's default.
    pub repeat: Option<(u32, u32)>,
    /// Ctrl+Alt+F1…F12 switch virtual terminals (handled by the host: H-10).
    pub vt_switch_keys: bool,
    /// Ctrl+Alt+Backspace asks the Program to end (H-10).
    pub emergency_exit: bool,
    /// The output touch screens and tablets map to; default: the built-in panel, else the first.
    pub touch_output: Option<String>,
}

impl Default for DrmConfig {
    fn default() -> Self {
        DrmConfig {
            device: None,
            outputs: Vec::new(),
            max_outputs: lince_stage::stage::MAX_OUTPUTS,
            ring: 2,
            format: XRGB8888,
            cursor_plane: true,
            input: InputConfig::default(),
            keymap: None,
            repeat: None,
            vt_switch_keys: true,
            emergency_exit: true,
            touch_output: None,
        }
    }
}

/// A configuration value that does not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

fn flag(name: &str, v: &str) -> Result<bool, ConfigError> {
    match v.trim() {
        "1" | "on" | "yes" | "true" => Ok(true),
        "0" | "off" | "no" | "false" => Ok(false),
        other => Err(ConfigError(format!(
            "{name}: expected 0 or 1, got {other:?}"
        ))),
    }
}

/// Parses one output entry: `NAME` or `NAME:opt,opt,…` with `off`, `mode=WxH[@R]`, `pos=XxY`,
/// `scale=S`, `vrr` (commas separate options, so a position is written `XxY`).
pub fn parse_output(entry: &str) -> Result<OutputConfig, ConfigError> {
    let (name, opts) = match entry.split_once(':') {
        Some((n, o)) => (n.trim(), o),
        None => (entry.trim(), ""),
    };
    if name.is_empty() {
        return Err(ConfigError(format!(
            "output entry {entry:?} has no connector name"
        )));
    }
    let mut o = OutputConfig::named(name);
    for opt in opts.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (key, value) = match opt.split_once('=') {
            Some((k, v)) => (k.trim(), Some(v.trim())),
            None => (opt, None),
        };
        match (key, value) {
            ("off", None) => o.enabled = false,
            ("on", None) => o.enabled = true,
            ("vrr", None) => o.vrr = Some(true),
            ("vrr", Some(v)) => o.vrr = Some(flag("vrr", v)?),
            ("mode", Some(v)) => {
                o.mode = Some(ModeRequest::parse(v).ok_or_else(|| {
                    ConfigError(format!("{name}: mode {v:?} is not WxH or WxH@R"))
                })?)
            }
            ("pos", Some(v)) => {
                let (x, y) = v
                    .split_once(['x', 'X'])
                    .ok_or_else(|| ConfigError(format!("{name}: pos {v:?} is not XxY")))?;
                let x: i32 = x
                    .trim()
                    .parse()
                    .map_err(|_| ConfigError(format!("{name}: pos {v:?} is not XxY")))?;
                let y: i32 = y
                    .trim()
                    .parse()
                    .map_err(|_| ConfigError(format!("{name}: pos {v:?} is not XxY")))?;
                o.position = Some([x, y]);
            }
            ("scale", Some(v)) => {
                let s: f32 = v
                    .parse()
                    .map_err(|_| ConfigError(format!("{name}: scale {v:?} is not a number")))?;
                if !(0.5..=4.0).contains(&s) {
                    return Err(ConfigError(format!("{name}: scale {s} is outside 0.5 … 4")));
                }
                o.scale = Some(s);
            }
            _ => return Err(ConfigError(format!("{name}: unknown option {opt:?}"))),
        }
    }
    Ok(o)
}

impl DrmConfig {
    /// Reads the `LINCE_DRM_*` variables through `get` (tests pass a map; `from_env` passes the
    /// process environment):
    ///
    /// | Variable | Meaning |
    /// | --- | --- |
    /// | `LINCE_DRM_DEVICE` | card node, e.g. `/dev/dri/card1` |
    /// | `LINCE_DRM_OUTPUTS` | `NAME[:opts];…`, opts `off`, `mode=WxH[@R]`, `pos=XxY`, `scale=S`, `vrr=0` (VRR is on where supported) |
    /// | `LINCE_DRM_RING` | 2 or 3 scan-out buffers per output |
    /// | `LINCE_DRM_CURSOR` | 0: no cursor plane |
    /// | `LINCE_DRM_ACCEL` | `flat` or `adaptive`; `LINCE_DRM_ACCEL_SPEED` −1 … 1 |
    /// | `LINCE_DRM_NATURAL_SCROLL`, `…_MOUSE` | 0 or 1 (touchpads; mice) |
    /// | `LINCE_DRM_TAP`, `LINCE_DRM_TAP_DRAG`, `LINCE_DRM_LEFT_HANDED`, `LINCE_DRM_DWT`, `LINCE_DRM_MIDDLE_EMULATION` | 0 or 1 |
    /// | `LINCE_DRM_TOUCH_OUTPUT` | connector name for touch screens and tablets |
    /// | `LINCE_DRM_XKB_LAYOUT`, `…_VARIANT`, `…_OPTIONS`, `…_MODEL` | a keymap by names, e.g. layout `us,br`, options `grp:alt_shift_toggle` |
    /// | `LINCE_DRM_REPEAT` | `rate,delay`, e.g. `25,600` |
    /// | `LINCE_DRM_VT_KEYS`, `LINCE_DRM_EMERGENCY_EXIT` | 0 or 1 (default 1) |
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<DrmConfig, ConfigError> {
        let mut c = DrmConfig::default();
        if let Some(v) = get("LINCE_DRM_DEVICE").filter(|v| !v.is_empty()) {
            c.device = Some(PathBuf::from(v));
        }
        if let Some(v) = get("LINCE_DRM_OUTPUTS") {
            for entry in v.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                c.outputs.push(parse_output(entry)?);
            }
        }
        if let Some(v) = get("LINCE_DRM_RING") {
            c.ring = match v.trim() {
                "2" => 2,
                "3" => 3,
                other => {
                    return Err(ConfigError(format!(
                        "LINCE_DRM_RING: 2 or 3, got {other:?}"
                    )));
                }
            };
        }
        if let Some(v) = get("LINCE_DRM_CURSOR") {
            c.cursor_plane = flag("LINCE_DRM_CURSOR", &v)?;
        }
        if let Some(v) = get("LINCE_DRM_ACCEL") {
            c.input.accel_profile = Some(match v.trim() {
                "flat" => AccelProfile::Flat,
                "adaptive" => AccelProfile::Adaptive,
                other => {
                    return Err(ConfigError(format!(
                        "LINCE_DRM_ACCEL: flat or adaptive, got {other:?}"
                    )));
                }
            });
        }
        if let Some(v) = get("LINCE_DRM_ACCEL_SPEED") {
            let s: f64 = v.trim().parse().map_err(|_| {
                ConfigError(format!("LINCE_DRM_ACCEL_SPEED: {v:?} is not a number"))
            })?;
            c.input.accel_speed = Some(s.clamp(-1.0, 1.0));
        }
        let opt = |name: &str| -> Result<Option<bool>, ConfigError> {
            get(name).map(|v| flag(name, &v)).transpose()
        };
        c.input.natural_scroll = opt("LINCE_DRM_NATURAL_SCROLL")?.or(c.input.natural_scroll);
        c.input.natural_scroll_mouse =
            opt("LINCE_DRM_NATURAL_SCROLL_MOUSE")?.or(c.input.natural_scroll_mouse);
        c.input.tap = opt("LINCE_DRM_TAP")?.or(c.input.tap);
        c.input.tap_drag = opt("LINCE_DRM_TAP_DRAG")?.or(c.input.tap_drag);
        c.input.left_handed = opt("LINCE_DRM_LEFT_HANDED")?.or(c.input.left_handed);
        c.input.dwt = opt("LINCE_DRM_DWT")?.or(c.input.dwt);
        c.input.middle_emulation = opt("LINCE_DRM_MIDDLE_EMULATION")?.or(c.input.middle_emulation);
        if let Some(v) = get("LINCE_DRM_TOUCH_OUTPUT").filter(|v| !v.is_empty()) {
            c.touch_output = Some(v);
        }
        let xkb = |k: &str| {
            get(k)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let (layout, variant, options, model) = (
            xkb("LINCE_DRM_XKB_LAYOUT"),
            xkb("LINCE_DRM_XKB_VARIANT"),
            xkb("LINCE_DRM_XKB_OPTIONS"),
            xkb("LINCE_DRM_XKB_MODEL"),
        );
        if layout.is_some() || variant.is_some() || options.is_some() || model.is_some() {
            c.keymap = Some(KeymapNames {
                rules: String::new(),
                model: model.unwrap_or_default(),
                layout: layout.unwrap_or_default(),
                variant: variant.unwrap_or_default(),
                options,
            });
        }
        if let Some(v) = get("LINCE_DRM_REPEAT") {
            let bad = || ConfigError(format!("LINCE_DRM_REPEAT: rate,delay, got {v:?}"));
            let (r, d) = v.split_once(',').ok_or_else(bad)?;
            let rate: u32 = r.trim().parse().map_err(|_| bad())?;
            let delay: u32 = d.trim().parse().map_err(|_| bad())?;
            c.repeat = Some((rate.min(100), delay.clamp(100, 2000)));
        }
        if let Some(v) = opt("LINCE_DRM_VT_KEYS")? {
            c.vt_switch_keys = v;
        }
        if let Some(v) = opt("LINCE_DRM_EMERGENCY_EXIT")? {
            c.emergency_exit = v;
        }
        Ok(c)
    }

    /// [`DrmConfig::from_lookup`] over the process environment.
    pub fn from_env() -> Result<DrmConfig, ConfigError> {
        DrmConfig::from_lookup(|k| std::env::var(k).ok())
    }

    /// The settings of a connector: its entry, or the defaults.
    pub fn output(&self, name: &str) -> OutputConfig {
        self.outputs
            .iter()
            .find(|o| o.name == name)
            .cloned()
            .unwrap_or_else(|| OutputConfig::named(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn from(pairs: &[(&str, &str)]) -> Result<DrmConfig, ConfigError> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        DrmConfig::from_lookup(|k| m.get(k).cloned())
    }

    #[test]
    fn nothing_set_gives_the_defaults() {
        let c = from(&[]).expect("parses");
        assert_eq!(c, DrmConfig::default());
        assert_eq!(c.ring, 2);
        assert!(c.vt_switch_keys && c.emergency_exit && c.cursor_plane);
    }

    #[test]
    fn outputs_parse_with_every_option() {
        let c = from(&[(
            "LINCE_DRM_OUTPUTS",
            "eDP-1:off; HDMI-A-1:mode=1920x1080@60,pos=1366x0,scale=1.25,vrr",
        )])
        .expect("parses");
        assert_eq!(c.outputs.len(), 2);
        assert!(!c.outputs[0].enabled);
        let h = &c.outputs[1];
        assert_eq!(
            h.mode,
            Some(ModeRequest {
                width: 1920,
                height: 1080,
                refresh_mhz: Some(60_000)
            })
        );
        assert_eq!(h.position, Some([1366, 0]));
        assert_eq!(h.scale, Some(1.25));
        assert!(h.vrr == Some(true) && h.enabled);
        assert_eq!(c.output("DP-2"), OutputConfig::named("DP-2"));
    }

    #[test]
    fn bad_values_are_errors_not_silent_defaults() {
        assert!(from(&[("LINCE_DRM_OUTPUTS", "HDMI-A-1:mode=big")]).is_err());
        assert!(from(&[("LINCE_DRM_OUTPUTS", "HDMI-A-1:scale=9")]).is_err());
        assert!(from(&[("LINCE_DRM_OUTPUTS", "HDMI-A-1:sideways")]).is_err());
        assert!(from(&[("LINCE_DRM_OUTPUTS", ":vrr")]).is_err());
        assert!(from(&[("LINCE_DRM_RING", "5")]).is_err());
        assert!(from(&[("LINCE_DRM_TAP", "maybe")]).is_err());
        assert!(from(&[("LINCE_DRM_REPEAT", "fast")]).is_err());
    }

    #[test]
    fn input_keymap_and_repeat_settings_parse() {
        let c = from(&[
            ("LINCE_DRM_ACCEL", "flat"),
            ("LINCE_DRM_ACCEL_SPEED", "2.5"),
            ("LINCE_DRM_NATURAL_SCROLL", "1"),
            ("LINCE_DRM_TAP", "0"),
            ("LINCE_DRM_XKB_LAYOUT", "us,br"),
            ("LINCE_DRM_XKB_OPTIONS", "grp:alt_shift_toggle"),
            ("LINCE_DRM_REPEAT", "35,300"),
            ("LINCE_DRM_VT_KEYS", "0"),
        ])
        .expect("parses");
        assert_eq!(c.input.accel_profile, Some(AccelProfile::Flat));
        assert_eq!(
            c.input.accel_speed,
            Some(1.0),
            "clamped to libinput's range"
        );
        assert_eq!(c.input.natural_scroll, Some(true));
        assert_eq!(c.input.tap, Some(false));
        let k = c.keymap.expect("keymap");
        assert_eq!(
            (k.layout.as_str(), k.variant.as_str(), k.options.as_deref()),
            ("us,br", "", Some("grp:alt_shift_toggle"))
        );
        assert_eq!(c.repeat, Some((35, 300)));
        assert!(!c.vt_switch_keys);
    }
}
