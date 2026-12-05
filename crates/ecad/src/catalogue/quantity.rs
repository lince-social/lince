//! Typed catalogue quantities: a KiCad-style value ("10k", "4k7", "4R7", "100n", "4.7 µF") read
//! in the unit its field is configured with, and a datasheet tolerance read as the half-width of
//! a rectangular distribution (contract 16's value, standard uncertainty and distribution tag).
use crate::Result;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unit {
    Ohm,
    Farad,
    Henry,
    Volt,
    Ampere,
    Watt,
    Hertz,
}

impl Unit {
    pub fn symbol(self) -> &'static str {
        match self {
            Unit::Ohm => "Ω",
            Unit::Farad => "F",
            Unit::Henry => "H",
            Unit::Volt => "V",
            Unit::Ampere => "A",
            Unit::Watt => "W",
            Unit::Hertz => "Hz",
        }
    }

    /// The spellings a catalogue value may end with.
    fn aliases(self) -> &'static [&'static str] {
        match self {
            Unit::Ohm => &["ohms", "Ohms", "ohm", "Ohm", "OHM", "\u{3a9}", "\u{2126}"],
            Unit::Farad => &["F"],
            Unit::Henry => &["H"],
            Unit::Volt => &["V"],
            Unit::Ampere => &["A"],
            Unit::Watt => &["W"],
            Unit::Hertz => &["Hz", "HZ"],
        }
    }
}

/// How a parameter's spread is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Distribution {
    /// A tolerance band ±a: rectangular, standard uncertainty a/√3.
    Uniform,
    /// No spread is stated: the standard uncertainty is unknown, not zero.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quantity {
    /// In the unit's coherent SI base (ohms, farads, volts...).
    pub value: f64,
    pub unit: Unit,
}

impl Quantity {
    pub fn new(value: f64, unit: Unit) -> Self {
        Self { value, unit }
    }
    pub fn parse(text: &str, unit: Unit) -> Result<Self> {
        Ok(Self::new(parse_value(text, unit)?, unit))
    }
}

impl std::fmt::Display for Quantity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&format_value(self.value, self.unit))
    }
}

fn prefix(c: char, unit: Unit) -> Option<f64> {
    Some(match c {
        'p' => 1e-12,
        'n' => 1e-9,
        'u' | '\u{b5}' | '\u{3bc}' => 1e-6,
        'm' => 1e-3,
        'k' | 'K' => 1e3,
        'M' => 1e6,
        'G' => 1e9,
        'R' if unit == Unit::Ohm => 1.0,
        _ => return None,
    })
}

/// Reads a catalogue value in `unit`: an optional sign, digits with an optional decimal point, an
/// optional SI prefix (or `R` for ohms) which may stand for the decimal point ("4k7"), and an
/// optional unit spelling. A value with another unit is refused, not converted.
pub fn parse_value(text: &str, unit: Unit) -> Result<f64> {
    let refuse = || format!("cannot read {text:?} in {}", unit.symbol());
    let mut t = text.trim();
    for alias in unit.aliases() {
        if let Some(rest) = t.strip_suffix(alias) {
            t = rest.trim_end();
            break;
        }
    }
    let (negative, t) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    let split = t
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_digit() || *c == '.'))
        .map_or(t.len(), |(i, _)| i);
    let (number, rest) = t.split_at(split);
    let mut rest = rest.trim_start().chars();
    let (scale, tail) = match rest.next() {
        None => (1.0, ""),
        Some(c) => (prefix(c, unit).ok_or_else(refuse)?, rest.as_str()),
    };
    if number.is_empty() || number.starts_with('.') {
        return Err(refuse());
    }
    let mantissa = if tail.is_empty() {
        number.parse::<f64>()
    } else if !number.contains('.') && tail.bytes().all(|b| b.is_ascii_digit()) {
        format!("{number}.{tail}").parse::<f64>()
    } else {
        return Err(refuse());
    };
    let mantissa = mantissa.map_err(|_| refuse())?;
    let value = mantissa * scale;
    if !value.is_finite() {
        return Err(refuse());
    }
    Ok(if negative { -value } else { value })
}

/// Reads a tolerance ("1%", "±5 %", "±0.2 V") as the half-width of its band around `nominal`.
pub fn parse_tolerance(text: &str, nominal: f64, unit: Unit) -> Result<f64> {
    let t = text.trim();
    let t = t
        .strip_prefix('±')
        .or_else(|| t.strip_prefix("+/-"))
        .unwrap_or(t)
        .trim();
    let half = match t.strip_suffix('%') {
        Some(p) => {
            let p: f64 = p
                .trim()
                .parse()
                .map_err(|_| format!("cannot read tolerance {text:?}"))?;
            nominal.abs() * p / 100.0
        }
        None => parse_value(t, unit)?,
    };
    if !half.is_finite() || half < 0.0 {
        return Err(format!("cannot read tolerance {text:?}"));
    }
    Ok(half)
}

/// The standard uncertainty of a rectangular band of half-width `half`.
pub fn uniform_standard_uncertainty(half: f64) -> f64 {
    half / 3f64.sqrt()
}

/// Engineering notation with at most three decimals: "10 kΩ", "4.7 kΩ", "57.735 Ω".
pub fn format_value(value: f64, unit: Unit) -> String {
    const PREFIXES: [(i32, &str); 8] = [
        (-12, "p"),
        (-9, "n"),
        (-6, "µ"),
        (-3, "m"),
        (0, ""),
        (3, "k"),
        (6, "M"),
        (9, "G"),
    ];
    let exponent = if value == 0.0 || !value.is_finite() {
        0
    } else {
        ((value.abs().log10() / 3.0).floor() as i32 * 3).clamp(-12, 9)
    };
    let (power, name) = PREFIXES
        .iter()
        .copied()
        .find(|(p, _)| *p == exponent)
        .unwrap_or((0, ""));
    let mantissa = value / 10f64.powi(power);
    let mut digits = format!("{mantissa:.3}");
    if digits.contains('.') {
        while digits.ends_with('0') {
            digits.pop();
        }
        if digits.ends_with('.') {
            digits.pop();
        }
    }
    format!("{digits} {name}{}", unit.symbol())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-12 * b.abs().max(1.0)
    }

    #[test]
    fn kicad_values_read_in_their_configured_unit() {
        for (text, unit, value) in [
            ("10k", Unit::Ohm, 10e3),
            ("4k7", Unit::Ohm, 4.7e3),
            ("4R7", Unit::Ohm, 4.7),
            ("10 kΩ", Unit::Ohm, 10e3),
            ("100k ohm", Unit::Ohm, 100e3),
            ("100n", Unit::Farad, 100e-9),
            ("4.7µF", Unit::Farad, 4.7e-6),
            ("1MHz", Unit::Hertz, 1e6),
            ("2.0V", Unit::Volt, 2.0),
            ("-5 V", Unit::Volt, -5.0),
            ("32", Unit::Volt, 32.0),
        ] {
            let read = parse_value(text, unit).unwrap();
            assert!(close(read, value), "{text}: {read} != {value}");
        }
        for (text, unit) in [
            ("10kV", Unit::Ohm),
            ("4R7", Unit::Farad),
            ("", Unit::Ohm),
            ("k", Unit::Ohm),
            ("1.5k7", Unit::Ohm),
            ("ten", Unit::Volt),
        ] {
            assert!(parse_value(text, unit).is_err(), "{text}");
        }
    }

    #[test]
    fn tolerances_are_half_widths_of_a_rectangular_band() {
        assert!(close(
            parse_tolerance("1%", 10e3, Unit::Ohm).unwrap(),
            100.0
        ));
        assert!(close(
            parse_tolerance("±5 %", 4.7e3, Unit::Ohm).unwrap(),
            235.0
        ));
        assert!(close(
            parse_tolerance("±0.2 V", 2.0, Unit::Volt).unwrap(),
            0.2
        ));
        assert!(parse_tolerance("-1%", 10.0, Unit::Ohm).is_err());
        assert!(close(
            uniform_standard_uncertainty(100.0),
            100.0 / 3f64.sqrt()
        ));
    }

    #[test]
    fn values_are_written_in_engineering_notation() {
        assert_eq!(format_value(10e3, Unit::Ohm), "10 kΩ");
        assert_eq!(format_value(4.7e3, Unit::Ohm), "4.7 kΩ");
        assert_eq!(format_value(100.0 / 3f64.sqrt(), Unit::Ohm), "57.735 Ω");
        assert_eq!(format_value(1e6, Unit::Hertz), "1 MHz");
        assert_eq!(format_value(0.0, Unit::Volt), "0 V");
    }
}
