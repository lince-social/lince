//! A view's render unit (M3.R5, contract 03 D03.4): the unit, the GPU cell size and the near
//! plane come from the view's root frame.
//!
//! The GPU keeps its fixed shape — cells of [`CELL`] render units and single-precision offsets
//! inside them, `rel = (cell_n − cell_v) · 64 + (off_n − off_v)` ([`crate::coords`]), a near plane
//! of [`NEAR_UNITS`] render units with reversed depth and no far plane ([`crate::camera`],
//! D05.13) — and what changes per view is how long a render unit is: one unit of its root frame.
//! So a view rooted at a frame of 10 µm units has a 640 µm cell and a 5 µm near plane, and one
//! rooted at a frame of 1 km units a 64 km cell and a 500 m near plane. Today's Stage is the
//! special case of one root frame of 1 cm units ([`RenderUnit::FIXED`]).
//!
//! **The error bound.** A point drawn at distance `d` render units from the view's origin, `l`
//! render units from its element's centre, is off by at most
//! `3 · 2⁻¹⁹ + 2⁻²⁴ · (d + 4 l)` render units: the two offsets rounded once each (half a unit in
//! the last place of a number below 64), their difference rounded once, the cell difference
//! exact, the sum rounded once, and the element's local vector rotated and scaled in single
//! precision. A feature of size `s` that is drawn at all (at least one pixel, so `d` is at most
//! about `935 s` at 1080 px and a field of view of one radian) is therefore drawn within `s / 1,000`
//! as long as `s` is at least [`RenderUnit::smallest_feature`] — about 0.006 render units — which
//! the frames' reaches guarantee: a camera near a small feature is inside a frame whose unit
//! suits it.
//!
//! Content farther than [`FAR_UNITS`] from the camera is drawn at that distance, scaled by the
//! same factor ([`far_factor`]): the same direction and angular size, inside the range the
//! GPU's 32-bit cells reach.

use super::frame::{Decimal, Frame, FrameKey};
use crate::coords::CELL;

/// The near plane in render units: the scene's camera keeps today's 0.5 (`02e` §11.1).
pub const NEAR_UNITS: f32 = 0.5;
/// Beyond this many render units from the camera, content is drawn at this distance and scaled
/// down to keep its angular size: 2³⁶ units are 2³⁰ cells, half the 32-bit cell range.
pub const FAR_UNITS: f64 = 68_719_476_736.0;
/// Single precision's relative step at the bottom of a binade, 2⁻²⁴.
const EPS32: f64 = 1.0 / 16_777_216.0;
/// Half a unit in the last place of an offset below 64, 2⁻¹⁹.
const HALF_ULP_OFFSET: f64 = 1.0 / 524_288.0;

/// The scale factor that draws something `distance` render units away at [`FAR_UNITS`]
/// instead (1 when it is nearer).
#[inline]
pub fn far_factor(distance: f64) -> f64 {
    if distance > FAR_UNITS {
        FAR_UNITS / distance
    } else {
        1.0
    }
}

/// A view's render unit: one unit of its root frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderUnit {
    /// The root frame it came from.
    pub frame: FrameKey,
    /// Metres per render unit, as the frame's unit was authored and rounded once.
    pub authored: Decimal,
    pub metres: f64,
}

impl RenderUnit {
    /// Today's Stage: one fixed unit of 1 cm (100 units per metre), one origin.
    pub const FIXED: RenderUnit = RenderUnit {
        frame: FrameKey(0),
        authored: Decimal::new(1, -2),
        metres: 0.01,
    };

    /// The render unit of a view rooted at `frame`.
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

    /// The GPU cell, metres.
    pub fn cell_metres(&self) -> f64 {
        CELL * self.metres
    }

    /// The near plane, metres.
    pub fn near_metres(&self) -> f64 {
        NEAR_UNITS as f64 * self.metres
    }

    /// The reach of the GPU's 32-bit cells around the view's origin, metres.
    pub fn cell_reach_metres(&self) -> f64 {
        2_147_483_648.0 * self.cell_metres()
    }

    /// The largest error, in render units, of a point drawn `distance` render units from the
    /// view's origin and `local` render units from its element's centre (see the module's
    /// bound).
    pub fn error_units(distance: f64, local: f64) -> f64 {
        3.0 * HALF_ULP_OFFSET + EPS32 * (distance + 4.0 * local)
    }

    /// The same, metres.
    pub fn error_metres(&self, distance: f64, local: f64) -> f64 {
        Self::error_units(distance, local) * self.metres
    }

    /// The smallest feature, metres, drawn within a thousandth of its size wherever it covers
    /// a pixel: a thousand times the bound's constant term.
    pub fn smallest_feature(&self) -> f64 {
        1_000.0 * 3.0 * HALF_ULP_OFFSET * self.metres
    }

    /// For the readout: "10 µm (100,000 per metre), GPU cell 640 µm, near plane 5 µm".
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

/// A length for people: the largest of km, m, mm, µm and nm that keeps it at least one, with at
/// most four decimals and no trailing zeros.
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

/// A number with at most four decimals and no trailing zeros; in scientific notation past 10⁷.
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

/// Units per metre for people: "100", "100,000", "0.001".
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
