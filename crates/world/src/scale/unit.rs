use super::frame::{Decimal, Frame, FrameKey};
use crate::coords::CELL;

pub const NEAR_UNITS: f32 = 0.5;
pub const FAR_UNITS: f64 = 68_719_476_736.0;
const EPS32: f64 = 1.0 / 16_777_216.0;
const HALF_ULP_OFFSET: f64 = 1.0 / 524_288.0;

#[inline]
pub fn far_factor(distance: f64) -> f64 {
    if distance > FAR_UNITS {
        FAR_UNITS / distance
    } else {
        1.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderUnit {
    pub frame: FrameKey,
    pub authored: Decimal,
    pub metres: f64,
}

impl RenderUnit {
    pub const FIXED: RenderUnit = RenderUnit {
        frame: FrameKey(0),
        authored: Decimal::new(1, -2),
        metres: 0.01,
    };

    pub fn of(frame: &Frame) -> RenderUnit {
        RenderUnit {
            frame: frame.key,
            authored: frame.unit.authored,
            metres: frame.unit.metres,
        }
    }

    pub fn units_per_metre(&self) -> f64 {
        1.0 / self.metres
    }

    pub fn cell_metres(&self) -> f64 {
        CELL * self.metres
    }

    pub fn near_metres(&self) -> f64 {
        NEAR_UNITS as f64 * self.metres
    }

    pub fn cell_reach_metres(&self) -> f64 {
        2_147_483_648.0 * self.cell_metres()
    }

    pub fn error_units(distance: f64, local: f64) -> f64 {
        3.0 * HALF_ULP_OFFSET + EPS32 * (distance + 4.0 * local)
    }

    pub fn error_metres(&self, distance: f64, local: f64) -> f64 {
        Self::error_units(distance, local) * self.metres
    }

    pub fn smallest_feature(&self) -> f64 {
        1_000.0 * 3.0 * HALF_ULP_OFFSET * self.metres
    }

    pub fn text(&self) -> String {
        format!(
            "{} ({} per metre), GPU cell {}, near plane {}",
            length(self.metres),
            per_metre(self.units_per_metre()),
            length(self.cell_metres()),
            length(self.near_metres())
        )
    }
}

pub fn length(m: f64) -> String {
    let a = m.abs();
    let (v, unit) = if a >= 1_000.0 {
        (m / 1_000.0, "km")
    } else if a >= 1.0 {
        (m, "m")
    } else if a >= 1e-3 {
        (m * 1e3, "mm")
    } else if a >= 1e-6 {
        (m * 1e6, "µm")
    } else {
        (m * 1e9, "nm")
    };
    format!("{} {unit}", trim(v))
}

pub fn trim(v: f64) -> String {
    if v.abs() >= 1e7 {
        return format!("{v:.3e}");
    }
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

fn per_metre(v: f64) -> String {
    if (1.0..1e15).contains(&v) {
        let n = v.round() as u64;
        let digits = n.to_string();
        let mut out = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
        }
        out
    } else {
        trim(v)
    }
}
