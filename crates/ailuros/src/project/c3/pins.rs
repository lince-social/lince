//! Bind the Rust peripheral values that the generated C3 programs actually
//! consume. The Inspector edits only these named declarations and the ADC
//! pad type. The compiler sees the exact same bytes as the IDE and archive.
use super::{Chip, Pin, PinBindings, Result};
use crate::firmware::role_word;

fn declaration(name: &str, pin: &Pin) -> Result<String> {
    if name.contains('-') {
        return Err(format!("Use a Rust identifier for the signal `{name}`."));
    }
    Ok(format!(
        "let pin_{name} = peripherals.GPIO{}; // {}",
        pin.gpio,
        role_word(pin.role)
    ))
}

fn sensor_type(pin: &Pin) -> String {
    format!("use esp_hal::peripherals::GPIO{} as SensorPad;", pin.gpio)
}

fn unique(source: &str, expected: &str) -> Result<()> {
    if source
        .lines()
        .filter(|line| line.trim() == expected)
        .count()
        != 1
    {
        return Err(format!(
            "src/main.rs must have one assignment `{expected}`. Check the source and pin map."
        ));
    }
    Ok(())
}

/// Check the bytes entering Cargo, including edits made outside the Inspector.
/// This is a check of the supplied board adapter's binding convention, not
/// proof of the behavior of arbitrary Rust code.
pub fn check(main: &[u8], pins: &PinBindings) -> Result<()> {
    pins.validate(Chip::Esp32C3)?;
    let source = std::str::from_utf8(main).map_err(|_| "src/main.rs must be UTF-8")?;
    for (name, pin) in &pins.by_signal {
        unique(source, &declaration(name, pin)?)?;
    }
    if source.contains("as SensorPad;") || source.contains("AdcPin<SensorPad") {
        let sensor = pins
            .by_signal
            .get("sensor")
            .ok_or("The ADC needs a sensor pin.")?;
        if sensor.role != super::PinRole::Analog {
            return Err("The sensor pad must be analog.".into());
        }
        unique(source, &sensor_type(sensor))?;
    }
    let assignments = source
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//") && line.contains("peripherals.GPIO"))
        .count();
    if assignments != pins.by_signal.len() {
        return Err("Every GPIO in src/main.rs needs one named pin assignment.".into());
    }
    Ok(())
}

/// Generate the same edit for a project folder and for the Inspector. Never
/// overwrite a hand edit of a declaration or unrelated text mentioning a pin.
pub fn remap(main: &[u8], old: &PinBindings, new: &PinBindings) -> Result<Vec<u8>> {
    check(main, old)?;
    new.validate(Chip::Esp32C3)?;
    let source = std::str::from_utf8(main).map_err(|_| "src/main.rs must be UTF-8")?;
    let mut changes = std::collections::BTreeMap::new();
    for (name, was) in &old.by_signal {
        let now = new
            .by_signal
            .get(name)
            .ok_or_else(|| format!("Missing pin `{name}`."))?;
        if was.role != now.role {
            return Err(format!(
                "src/main.rs uses `{name}` as {}. Change the adapter before changing its role.",
                role_word(was.role)
            ));
        }
        if now.gpio != was.gpio {
            changes.insert(declaration(name, was)?, declaration(name, now)?);
            if name == "sensor" && source.contains("as SensorPad;") {
                changes.insert(sensor_type(was), sensor_type(now));
            }
        }
    }
    let mut result = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        if let Some(next) = changes.get(line.trim()) {
            result.push_str(&line.replacen(line.trim(), next, 1));
        } else {
            result.push_str(line);
        }
    }
    check(result.as_bytes(), new)?;
    Ok(result.into_bytes())
}
