use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FocusPolicy {
    pub click: bool,
    pub pointer_follow: bool,
    pub warp: bool,
    pub on_open: bool,
}

impl Default for FocusPolicy {
    fn default() -> Self {
        Self {
            click: true,
            pointer_follow: false,
            warp: false,
            on_open: true,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeyboardSettings {
    pub layout: String,
    pub variant: String,
    pub options: String,
    pub repeat_rate: u32,
    pub repeat_delay_ms: u32,
}

impl Default for KeyboardSettings {
    fn default() -> Self {
        Self {
            layout: String::new(),
            variant: String::new(),
            options: String::new(),
            repeat_rate: 25,
            repeat_delay_ms: 500,
        }
    }
}

impl KeyboardSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.repeat_rate > 100 || self.repeat_delay_ms > 5000 {
            return Err("Keyboard repeat needs a rate of 0–100 and a delay of 0–5000 ms.".into());
        }
        let valid_names = |value: &str, limit: usize, options: bool| {
            value.len() <= limit
                && value.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric()
                        || matches!(byte, b'_' | b'-' | b',')
                        || options && matches!(byte, b':' | b'+')
                })
        };
        if !valid_names(&self.layout, 128, false)
            || !valid_names(&self.variant, 128, false)
            || self.layout.split(',').count() > 4
            || self.variant.split(',').count() > self.layout.split(',').count()
            || !self.layout.is_empty() && self.layout.split(',').any(str::is_empty)
            || self.layout.is_empty() && !self.variant.is_empty()
        {
            return Err("Choose up to four comma-separated XKB layouts and matching variants, using letters, digits, underscores or hyphens.".into());
        }
        if !valid_names(&self.options, 512, true) {
            return Err("Use comma-separated XKB options, such as caps:escape, with at most 512 characters.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AbsolutePreference {
    pub output: Option<String>,
    pub calibration: Option<[f32; 6]>,
    pub buttons: BTreeMap<u32, u32>,
}

impl AbsolutePreference {
    pub fn validate(&self) -> Result<(), String> {
        if self.output.as_ref().is_some_and(|name| {
            name.is_empty() || name.len() > 256 || name.chars().any(char::is_control)
        }) {
            return Err("Choose an output name of at most 256 characters.".into());
        }
        if let Some([a, b, c, d, e, f]) = self.calibration {
            let determinant = f64::from(a) * f64::from(e) - f64::from(b) * f64::from(d);
            if [a, b, c, d, e, f]
                .iter()
                .any(|value| !value.is_finite() || value.abs() > 16.0)
                || !determinant.is_finite()
                || determinant.abs() < 1e-8
            {
                return Err("Calibration needs six finite values between -16 and 16 with an invertible linear transform.".into());
            }
        }
        if self.buttons.len() > 16
            || self.buttons.iter().any(|(source, target)| {
                !(0x100..=0x15f).contains(source) || !(0x100..=0x15f).contains(target)
            })
        {
            return Err(
                "Map at most 16 supported tool buttons using Linux button codes 256–351.".into(),
            );
        }
        Ok(())
    }

    pub fn calibrated(&self, norm: [f64; 2]) -> [f64; 2] {
        match self.calibration {
            Some([a, b, c, d, e, f]) => {
                let x = f64::from(a) * norm[0] + f64::from(b) * norm[1] + f64::from(c);
                let y = f64::from(d) * norm[0] + f64::from(e) * norm[1] + f64::from(f);
                [x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)]
            }
            None => norm,
        }
    }

    pub fn button(&self, button: u32) -> u32 {
        self.buttons.get(&button).copied().unwrap_or(button)
    }
}

pub type AbsolutePreferences = BTreeMap<String, AbsolutePreference>;

pub fn validate_absolute(settings: &AbsolutePreferences) -> Result<(), String> {
    if settings.len() > 128
        || settings
            .keys()
            .any(|key| key.is_empty() || key.len() > 1024 || key.chars().any(char::is_control))
    {
        return Err("Absolute input settings accept at most 128 stable device identities.".into());
    }
    for preference in settings.values() {
        preference.validate()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_settings_bound_names_and_rates_without_accepting_paths_or_control_characters() {
        let mut settings = KeyboardSettings {
            layout: "us,br".into(),
            variant: ",abnt2".into(),
            options: "grp:alt_shift_toggle,caps:escape".into(),
            repeat_rate: 35,
            repeat_delay_ms: 300,
        };
        settings.validate().expect("valid");
        for layout in ["../br", "us\0", "us,,br", "us,br,us,br,us", " br"] {
            let mut candidate = settings.clone();
            candidate.layout = layout.into();
            assert!(candidate.validate().is_err(), "{layout:?}");
        }
        settings.layout = "br".into();
        settings.variant.clear();
        settings.repeat_rate = 0;
        settings.validate().expect("no repeat is a setting");
        settings.repeat_rate = 101;
        assert!(settings.validate().is_err());
        settings.repeat_rate = 35;
        settings.repeat_delay_ms = 5001;
        assert!(settings.validate().is_err());
        settings.repeat_delay_ms = 300;
        settings.options = "caps:escape\n".into();
        assert!(settings.validate().is_err());
    }

    #[test]
    fn calibration_and_button_limits_reject_nonfinite_singular_and_key_injection() {
        let mut value = AbsolutePreference {
            calibration: Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
            ..Default::default()
        };
        assert!(value.validate().is_ok());
        for matrix in [
            [0.0; 6],
            [f32::NAN; 6],
            [f32::INFINITY; 6],
            [17.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        ] {
            value.calibration = Some(matrix);
            assert!(value.validate().is_err());
        }
        value.calibration = None;
        value.buttons.insert(331, 30);
        assert!(value.validate().is_err());
        value.buttons.insert(331, 332);
        assert!(value.validate().is_ok());
        assert_eq!((value.button(331), value.button(330)), (332, 330));
        value.output = Some("DP-1\n".into());
        assert!(value.validate().is_err());
        let mut all = AbsolutePreferences::new();
        all.insert(String::new(), AbsolutePreference::default());
        assert!(validate_absolute(&all).is_err());
    }

    #[test]
    fn a_calibration_maps_the_devices_point_and_stays_on_the_surface() {
        let flipped = AbsolutePreference {
            calibration: Some([-1.0, 0.0, 1.0, 0.0, -1.0, 1.0]),
            ..Default::default()
        };
        assert_eq!(flipped.calibrated([0.25, 0.75]), [0.75, 0.25]);
        let shifted = AbsolutePreference {
            calibration: Some([1.0, 0.0, 0.5, 0.0, 1.0, 0.0]),
            ..Default::default()
        };
        assert_eq!(shifted.calibrated([0.75, 0.5]), [1.0, 0.5], "kept inside");
        assert_eq!(
            AbsolutePreference::default().calibrated([0.3, 0.4]),
            [0.3, 0.4]
        );
    }

    #[test]
    fn windows_take_focus_on_open_and_on_click_by_default() {
        assert_eq!(
            FocusPolicy::default(),
            FocusPolicy {
                click: true,
                pointer_follow: false,
                warp: false,
                on_open: true,
            }
        );
    }
}
