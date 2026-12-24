use super::{Decimal, MAX_SCALE};

pub const MIN_UNIT: f64 = 1e-15;
pub const MAX_UNIT: f64 = 1e21;
pub const MIN_MAGNIFICATION: f64 = 1e-12;
pub const MAX_MAGNIFICATION: f64 = 1e15;

fn reduced(d: Decimal) -> Decimal {
    let mut d = d;
    while d.scale > 0 && d.mantissa % 10 == 0 {
        d.mantissa /= 10;
        d.scale -= 1;
    }
    d
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameUnit {
    pub metres: Decimal,
}

impl FrameUnit {
    pub const METRE: FrameUnit = FrameUnit {
        metres: Decimal {
            mantissa: 1,
            scale: 0,
        },
    };

    pub const fn of(metres: Decimal) -> FrameUnit {
        FrameUnit { metres }
    }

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

    pub fn to_metres(self) -> f64 {
        self.metres.to_f64()
    }

    pub fn valid(&self) -> bool {
        let m = self.to_metres();
        self.metres.mantissa > 0
            && self.metres.scale <= MAX_SCALE
            && m.is_finite()
            && (MIN_UNIT..=MAX_UNIT).contains(&m)
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Calibration {
    pub canvas: Decimal,
    pub magnification: Decimal,
}

impl Default for Calibration {
    fn default() -> Calibration {
        Calibration::DEFAULT
    }
}

fn pow10(k: u8) -> Option<i128> {
    10i128.checked_pow(u32::from(k))
}

impl Calibration {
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

    pub fn canvas_units(&self, metres: f64) -> f64 {
        metres * self.units_per_metre()
    }

    pub fn metres(&self, canvas_units: f64) -> f64 {
        canvas_units / self.units_per_metre()
    }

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
