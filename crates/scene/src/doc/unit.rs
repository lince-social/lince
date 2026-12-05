//! The unit each frame declares and the canvas calibration of a model document (stage 007;
//! contract 03 D03.1, task 03.T01, architecture M3.R1 and M3.R3).
//!
//! A placement is the frame its frame children are posed in ([`super::Placement::parent`]). It
//! may declare that frame's unit as exact metres per unit ([`FrameUnit`]); the numbers of its
//! children's poses are then in that unit. A placement that declares none has a frame of one
//! metre, as every placement had before (stage 005c). The unit governs the poses of frame
//! children only: a definition's own slots keep their metres wherever it is placed.
//!
//! The canvas calibration ([`Calibration`]) says how long one canvas unit is, as an exact
//! decimal, and how much the canvas magnifies the model. Magnification is kept apart from every
//! pose: changing it moves where a model is shown, never where it is.

use super::{Decimal, MAX_SCALE};

/// The shortest unit a frame declares: one femtometre.
pub const MIN_UNIT: f64 = 1e-15;
/// The longest unit a frame declares: 10²¹ m. Larger extents are parent frames (M3.R2).
pub const MAX_UNIT: f64 = 1e21;
/// The smallest and the largest magnification of the canvas.
pub const MIN_MAGNIFICATION: f64 = 1e-12;
pub const MAX_MAGNIFICATION: f64 = 1e15;

/// The decimal without trailing zeros after the point: 1.000 reads as 1.
fn reduced(d: Decimal) -> Decimal {
    let mut d = d;
    while d.scale > 0 && d.mantissa % 10 == 0 {
        d.mantissa /= 10;
        d.scale -= 1;
    }
    d
}

/// A frame's unit: exact metres per unit, as typed (M3.R3: rounded once, when it becomes
/// binary).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameUnit {
    pub metres: Decimal,
}

impl FrameUnit {
    /// One metre per unit: the frame of a placement that declares no unit.
    pub const METRE: FrameUnit = FrameUnit {
        metres: Decimal {
            mantissa: 1,
            scale: 0,
        },
    };

    /// The unit of `metres` metres, as typed.
    pub const fn of(metres: Decimal) -> FrameUnit {
        FrameUnit { metres }
    }

    /// `10^exponent` metres: a kilometre is 3, a micrometre −6.
    pub fn power_of_ten(exponent: i32) -> FrameUnit {
        let metres = if exponent >= 0 {
            Decimal {
                mantissa: 10i128.pow(exponent.unsigned_abs().min(30)),
                scale: 0,
            }
        } else {
            Decimal {
                mantissa: 1,
                scale: u8::try_from(exponent.unsigned_abs()).unwrap_or(MAX_SCALE),
            }
        };
        FrameUnit { metres }
    }

    /// Metres per unit in binary: the one rounding.
    pub fn to_metres(self) -> f64 {
        self.metres.to_f64()
    }

    /// Positive, at most [`MAX_SCALE`] digits after the point, from [`MIN_UNIT`] to
    /// [`MAX_UNIT`].
    pub fn valid(&self) -> bool {
        let m = self.to_metres();
        self.metres.mantissa > 0
            && self.metres.scale <= MAX_SCALE
            && m.is_finite()
            && (MIN_UNIT..=MAX_UNIT).contains(&m)
    }

    /// Its symbol when it has one ("km", "m", "cm", "mm", "µm", "nm", "pm", "fm"), else the
    /// metres it is ("0.25 m").
    pub fn symbol(&self) -> String {
        let d = reduced(self.metres);
        let named = match (d.mantissa, d.scale) {
            (1000, 0) => Some("km"),
            (1, 0) => Some("m"),
            (1, 2) => Some("cm"),
            (1, 3) => Some("mm"),
            (1, 6) => Some("µm"),
            (1, 9) => Some("nm"),
            (1, 12) => Some("pm"),
            (1, 15) => Some("fm"),
            _ => None,
        };
        match named {
            Some(s) => s.to_string(),
            None => format!("{d} m"),
        }
    }

    /// "1 µm (0.000001 m)": its symbol and the exact metres it is; "1 m" for the metre.
    pub fn text(&self) -> String {
        let d = reduced(self.metres);
        let symbol = self.symbol();
        if symbol == "m" {
            "1 m".to_string()
        } else if symbol.ends_with(" m") {
            symbol
        } else {
            format!("1 {symbol} ({d} m)")
        }
    }
}

/// How the canvas shows a model document: the metres one canvas unit stands for, and the
/// magnification it is shown at. Both are exact decimals as typed; the conversion between
/// canvas units and metres is one ratio of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Calibration {
    /// Metres one canvas unit stands for at magnification one.
    pub canvas: Decimal,
    /// How many times larger the canvas shows the model than it is (presentation only).
    pub magnification: Decimal,
}

impl Default for Calibration {
    fn default() -> Calibration {
        Calibration::DEFAULT
    }
}

/// `10^k` as an exact integer, while it fits.
fn pow10(k: u8) -> Option<i128> {
    10i128.checked_pow(u32::from(k))
}

impl Calibration {
    /// One canvas unit is one centimetre (100 to the metre, the canvas's unit until now),
    /// shown at its own size.
    pub const DEFAULT: Calibration = Calibration {
        canvas: Decimal {
            mantissa: 1,
            scale: 2,
        },
        magnification: Decimal {
            mantissa: 1,
            scale: 0,
        },
    };

    /// Canvas units in one metre of the model, magnification included: the exact ratio
    /// `magnification / canvas`, rounded once when both its terms fit in 53 bits.
    pub fn units_per_metre(&self) -> f64 {
        let (c, m) = (self.canvas, self.magnification);
        let exact = (|| {
            let numerator = m.mantissa.checked_mul(pow10(c.scale)?)?;
            let denominator = c.mantissa.checked_mul(pow10(m.scale)?)?;
            const LIMIT: i128 = 1 << 53;
            (numerator.abs() <= LIMIT && denominator.abs() <= LIMIT && denominator != 0)
                .then(|| numerator as f64 / denominator as f64)
        })();
        exact.unwrap_or_else(|| m.to_f64() / c.to_f64())
    }

    /// Where `metres` of the model fall on the canvas, in canvas units.
    pub fn canvas_units(&self, metres: f64) -> f64 {
        metres * self.units_per_metre()
    }

    /// The metres of the model `canvas_units` on the canvas stand for.
    pub fn metres(&self, canvas_units: f64) -> f64 {
        canvas_units / self.units_per_metre()
    }

    /// Both terms positive and within bounds: a canvas unit from [`MIN_UNIT`] to
    /// [`MAX_UNIT`], a magnification from [`MIN_MAGNIFICATION`] to [`MAX_MAGNIFICATION`].
    pub fn valid(&self) -> bool {
        let (c, m) = (self.canvas.to_f64(), self.magnification.to_f64());
        self.canvas.mantissa > 0
            && self.magnification.mantissa > 0
            && self.canvas.scale <= MAX_SCALE
            && self.magnification.scale <= MAX_SCALE
            && (MIN_UNIT..=MAX_UNIT).contains(&c)
            && (MIN_MAGNIFICATION..=MAX_MAGNIFICATION).contains(&m)
            && self.units_per_metre().is_finite()
    }

    /// "1 canvas unit = 0.01 m, shown at magnification 1".
    pub fn text(&self) -> String {
        format!(
            "1 canvas unit = {} m, shown at magnification {}",
            reduced(self.canvas),
            reduced(self.magnification)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(mantissa: i128, scale: u8) -> Decimal {
        Decimal { mantissa, scale }
    }

    #[test]
    fn units_read_by_symbol_and_round_once() {
        assert_eq!(FrameUnit::power_of_ten(3).symbol(), "km");
        assert_eq!(FrameUnit::power_of_ten(0), FrameUnit::METRE);
        assert_eq!(FrameUnit::power_of_ten(-6).symbol(), "µm");
        assert_eq!(FrameUnit::power_of_ten(-6).to_metres(), 1e-6);
        assert_eq!(FrameUnit::power_of_ten(-6).text(), "1 µm (0.000001 m)");
        assert_eq!(FrameUnit::METRE.text(), "1 m");
        assert_eq!(FrameUnit::power_of_ten(3).text(), "1 km (1000 m)");
        assert_eq!(
            FrameUnit::of(d(1000, 3)).symbol(),
            "m",
            "1.000 m is a metre"
        );
        assert_eq!(FrameUnit::of(d(25, 2)).symbol(), "0.25 m");
        assert!(FrameUnit::power_of_ten(-15).valid());
        assert!(!FrameUnit::power_of_ten(-16).valid(), "below a femtometre");
        assert!(!FrameUnit::of(d(0, 0)).valid());
        assert!(!FrameUnit::of(d(-1, 0)).valid());
        assert!(!FrameUnit::power_of_ten(22).valid());
    }

    #[test]
    fn the_calibration_converts_by_one_exact_ratio() {
        let c = Calibration::DEFAULT;
        assert!(c.valid());
        assert_eq!(c.units_per_metre(), 100.0);
        assert_eq!(c.canvas_units(2.5), 250.0);
        assert_eq!(c.metres(250.0), 2.5);
        let magnified = Calibration {
            magnification: d(1_000_000, 0),
            ..c
        };
        assert_eq!(magnified.units_per_metre(), 100_000_000.0);
        assert_eq!(magnified.canvas_units(7e-6), 700.0);
        let fine = Calibration {
            canvas: d(25, 5),
            magnification: d(3, 0),
        };
        assert_eq!(fine.units_per_metre(), 3.0 * 100_000.0 / 25.0);
        assert_eq!(
            fine.text(),
            "1 canvas unit = 0.00025 m, shown at magnification 3"
        );
        assert!(
            !Calibration {
                magnification: d(0, 0),
                ..c
            }
            .valid()
        );
    }
}
