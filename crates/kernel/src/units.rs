//! The unit symbols an editor may write after a number, as a dimension and a factor to SI base
//! units.

use lince_wire::stepping::Dim;

const NEWTON: Dim = Dim::MASS.times(Dim::LENGTH).per(Dim::TIME).per(Dim::TIME);
const JOULE: Dim = NEWTON.times(Dim::LENGTH);
const WATT: Dim = JOULE.per(Dim::TIME);

/// `symbol` as a dimension and the factor that takes a value in it to SI base units.
pub fn unit(symbol: &str) -> Option<(Dim, f64)> {
    Some(match symbol {
        "1" => (Dim::NONE, 1.0),
        "m" => (Dim::LENGTH, 1.0),
        "km" => (Dim::LENGTH, 1e3),
        "cm" => (Dim::LENGTH, 1e-2),
        "mm" => (Dim::LENGTH, 1e-3),
        "um" | "µm" => (Dim::LENGTH, 1e-6),
        "s" => (Dim::TIME, 1.0),
        "ms" => (Dim::TIME, 1e-3),
        "us" | "µs" => (Dim::TIME, 1e-6),
        "ns" => (Dim::TIME, 1e-9),
        "min" => (Dim::TIME, 60.0),
        "h" => (Dim::TIME, 3_600.0),
        "kg" => (Dim::MASS, 1.0),
        "g" => (Dim::MASS, 1e-3),
        "A" => (Dim::CURRENT, 1.0),
        "mA" => (Dim::CURRENT, 1e-3),
        "K" => (Dim::TEMPERATURE, 1.0),
        "mol" => (Dim::AMOUNT, 1.0),
        "cd" => (Dim::LUMINOUS, 1.0),
        "Hz" => (Dim::NONE.per(Dim::TIME), 1.0),
        "N" => (NEWTON, 1.0),
        "J" => (JOULE, 1.0),
        "W" => (WATT, 1.0),
        "V" => (WATT.per(Dim::CURRENT), 1.0),
        "Pa" => (NEWTON.per(Dim::LENGTH).per(Dim::LENGTH), 1.0),
        "rad" => (Dim::NONE, 1.0),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_read_as_dimensions_and_factors() {
        assert_eq!(unit("mm"), Some((Dim::LENGTH, 1e-3)));
        assert_eq!(unit("N").map(|u| u.0.to_string()), Some("m·kg·s^-2".into()));
        assert_eq!(unit("furlong"), None);
    }
}
