//! Bind the Rust peripheral values that the generated C3 programs actually
//! consume. The Inspector edits only these named declarations and the ADC
//! pad type. The compiler sees the exact same bytes as the IDE and archive.
use super::{Chip, Pin, PinBindings, PinRole, Result, starter_bindings};
use crate::firmware::{isolated_bindings, motion_bindings, role_word};
use std::{collections::BTreeMap, sync::LazyLock};

static ADAPTER_ROLES: LazyLock<BTreeMap<String, PinRole>> = LazyLock::new(|| {
    [starter_bindings(), isolated_bindings(), motion_bindings()]
        .into_iter()
        .flat_map(|bindings| bindings.by_signal)
        .map(|(name, pin)| (name, pin.role))
        .collect()
});

fn declaration(name: &str, pin: &Pin) -> Result<String> {
    if name.contains('-') {
        return Err(format!("Use a Rust identifier for the signal `{name}`."));
    }
    if let Some(&role) = ADAPTER_ROLES.get(name)
        && role != pin.role
    {
        return Err(format!(
            "The adapter requires `{name}` to be {}.",
            role_word(role)
        ));
    }
    Ok(format!("let pin_{name} = peripherals.GPIO{};", pin.gpio))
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

/// A comment or example can contain the expected line verbatim. Inspect
/// Rust tokens as well as the editable lines, without expanding macros or
/// running a compiler. The supplied adapter takes each GPIO once in main.
fn active_bindings(source: &str, pins: &PinBindings) -> Result<bool> {
    use proc_macro2::{Delimiter, TokenStream, TokenTree};
    use std::collections::BTreeSet;

    fn ident(t: &TokenTree, s: &str) -> bool {
        matches!(t, TokenTree::Ident(i) if i == s)
    }
    fn punct(t: &TokenTree, c: char) -> bool {
        matches!(t, TokenTree::Punct(p) if p.as_char() == c)
    }
    let program: TokenStream = source
        .parse()
        .map_err(|_| "Review the Rust syntax in src/main.rs before mapping pins.")?;
    let mut pending = vec![(program, true, false)];
    let mut mapped = BTreeSet::new();
    let mut gpio_reads = 0;
    let mut adc = false;
    let mut alias = false;
    let mut entries = 0;
    while let Some((stream, root, main)) = pending.pop() {
        let tokens: Vec<_> = stream.into_iter().collect();
        let mut entry = false;
        for (i, t) in tokens.iter().enumerate() {
            if root && ident(t, "fn") {
                entry = tokens.get(i + 1).is_some_and(|v| ident(v, "main"));
            }
            if let TokenTree::Group(group) = t {
                let body = entry && group.delimiter() == Delimiter::Brace;
                if body {
                    entries += 1;
                    entry = false;
                }
                pending.push((group.stream(), false, body));
            }
            if i > 0
                && punct(&tokens[i - 1], '.')
                && let TokenTree::Ident(id) = t
                && id.to_string().trim_start_matches("r#").starts_with("GPIO")
            {
                gpio_reads += 1;
            }
            adc |= ident(t, "SensorPad");
            if root && ident(t, "as") && tokens.get(i + 1).is_some_and(|v| ident(v, "SensorPad")) {
                let sensor = pins
                    .by_signal
                    .get("sensor")
                    .ok_or("The ADC needs a sensor pin.")?;
                if alias || i == 0 || !ident(&tokens[i - 1], &format!("GPIO{}", sensor.gpio)) {
                    return Err("The SensorPad alias does not match the selected GPIO.".into());
                }
                alias = true;
            }
            if !main || !ident(t, "let") {
                continue;
            }
            let Some(TokenTree::Ident(binding)) = tokens.get(i + 1) else {
                continue;
            };
            let word = binding.to_string();
            let Some(name) = word.trim_start_matches("r#").strip_prefix("pin_") else {
                continue;
            };
            let expected = pins
                .by_signal
                .get(name)
                .ok_or_else(|| format!("Unmapped Rust binding pin_{name}."))?;
            let conditional = i > 0
                && matches!(&tokens[i - 1], TokenTree::Group(g) if g.delimiter() == Delimiter::Bracket);
            let valid = tokens.get(i + 2..i + 7).is_some_and(|tail| {
                punct(&tail[0], '=')
                    && ident(&tail[1], "peripherals")
                    && punct(&tail[2], '.')
                    && ident(&tail[3], &format!("GPIO{}", expected.gpio))
                    && punct(&tail[4], ';')
            });
            if conditional || !valid || !mapped.insert(name.to_owned()) {
                return Err(format!(
                    "Check the unconditional binding for pin_{name} in main."
                ));
            }
        }
    }
    if (!pins.is_empty() && entries != 1)
        || mapped.len() != pins.by_signal.len()
        || gpio_reads != mapped.len()
    {
        return Err("Every GPIO in src/main.rs needs one named pin assignment inside main.".into());
    }
    if adc != alias {
        return Err("The sensor ADC needs its SensorPad import.".into());
    }
    Ok(adc)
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
    if active_bindings(source, pins)? {
        let sensor = pins
            .by_signal
            .get("sensor")
            .ok_or("The ADC needs a sensor pin.")?;
        if sensor.role != PinRole::Analog {
            return Err("The sensor pad must be analog.".into());
        }
        unique(source, &sensor_type(sensor))?;
    }
    Ok(())
}

/// Generate the same edit for a project folder and for the Inspector. Never
/// overwrite a hand edit of a declaration or unrelated text mentioning a pin.
pub fn remap(main: &[u8], old: &PinBindings, new: &PinBindings) -> Result<Vec<u8>> {
    check(main, old)?;
    new.validate(Chip::Esp32C3)?;
    let source = std::str::from_utf8(main).map_err(|_| "src/main.rs must be UTF-8")?;
    let mut changes = BTreeMap::new();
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
