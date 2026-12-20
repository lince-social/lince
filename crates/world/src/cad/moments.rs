//! Volume moments of the accepted extrusion program, independent of the
//! render tessellation. Use the history's closed volume as a conservation
//! check before subtracting a tool in full.
use super::{
    history::Built,
    solid::{BooleanOp, Frame, Region, Segment, Step},
};
use std::collections::BTreeMap;

type V = [f64; 3];
#[derive(Clone, Copy, Debug)]
pub struct Properties {
    pub volume_mm3: f64,
    pub centre_mm: V,
    /// Centre covariance, in part coordinates. Multiply tr(C)I-C by mass
    /// and 10⁻⁶ to obtain the inertia in kg m².
    pub covariance_mm2: [[f64; 3]; 3],
    pub uniform_section: bool,
}

#[derive(Default, Clone, Copy)]
struct Integral {
    volume: f64,
    first: V,
    second: [[f64; 3]; 3],
}
impl Integral {
    // Add a horizontal lamina of weight da at p. The principal axes of its
    // covariance are in the part frame.
    fn add(&mut self, da: f64, p: V, c: [[f64; 3]; 3]) {
        self.volume += da;
        for i in 0..3 {
            self.first[i] += da * p[i];
            for j in 0..3 {
                self.second[i][j] += da * (c[i][j] + p[i] * p[j]);
            }
        }
    }
    fn remove(&mut self, r: Self) {
        self.volume -= r.volume;
        for i in 0..3 {
            self.first[i] -= r.first[i];
            for j in 0..3 {
                self.second[i][j] -= r.second[i][j]
            }
        }
    }
}

/// By Green's theorem ∫ x^i y^j dA = ∮ x^(i+1) y^j dy / (i+1).
/// Integrate lines exactly and split analytic arcs into at most 45° panels.
fn section(region: &Region) -> Result<[f64; 6], String> {
    let mut acc = [0.; 6];
    for outline in std::iter::once(&region.outer).chain(&region.holes) {
        for seg in &outline.segments {
            let panels = match seg {
                Segment::Line { .. } => 1,
                Segment::Arc { sweep_rad, .. } => (sweep_rad.abs() / std::f64::consts::FRAC_PI_4)
                    .ceil()
                    .clamp(1., 16.) as usize,
            };
            for panel in 0..panels {
                for (node, weight) in [
                    (0.1834346424956498, 0.362683783378362),
                    (0.525532409916329, 0.3137066458778873),
                    (0.7966664774136267, 0.2223810344533745),
                    (0.9602898564975363, 0.1012285362903763),
                ] {
                    for xi in [-node, node] {
                        let t = (panel as f64 + 0.5 * (1. + xi)) / panels as f64;
                        let (x, y, dy) = match *seg {
                            Segment::Line { from, to } => (
                                from[0] + t * (to[0] - from[0]),
                                from[1] + t * (to[1] - from[1]),
                                to[1] - from[1],
                            ),
                            Segment::Arc {
                                centre,
                                radius,
                                start_rad,
                                sweep_rad,
                            } => {
                                let (sn, cs) = (start_rad + t * sweep_rad).sin_cos();
                                (
                                    centre[0] + radius * cs,
                                    centre[1] + radius * sn,
                                    radius * cs * sweep_rad,
                                )
                            }
                        };
                        let w = weight * dy * x / (2. * panels as f64);
                        for (slot, q) in
                            acc.iter_mut()
                                .zip([1., x / 2., y, x * x / 3., x * y / 2., y * y])
                        {
                            *slot += q * w
                        }
                    }
                }
            }
        }
    }
    if (acc[0] - region.area()).abs() > 1e-9 * acc[0].abs()
        || acc[0] <= 0.
        || acc.iter().any(|x| !x.is_finite())
    {
        return Err("Extrusion section and integrated area differ".into());
    }
    Ok(acc)
}
fn sweep(f: &Frame, region: &Region, h: f64, top: f64) -> Result<Integral, String> {
    let [a, x, y, xx, xy, yy] = section(region)?;
    let (cx, cy) = (x / a, y / a);
    let (xx, xy, yy) = (xx / a - cx * cx, xy / a - cx * cy, yy / a - cy * cy);
    let mut r = Integral::default();
    // Affine scale and z make each integrand at most quartic.
    let gauss = (3f64 / 5.).sqrt();
    for (xi, w) in [(-gauss, 5. / 9.), (0., 8. / 9.), (gauss, 5. / 9.)] {
        let t = (1. + xi) * 0.5;
        let k = 1. + (top - 1.) * t;
        let p = f.offset(h * t).point([cx * k, cy * k]);
        let c = [0, 1, 2].map(|i| {
            [0, 1, 2].map(|j| {
                k * k
                    * (f.x[i] * f.x[j] * xx
                        + (f.x[i] * f.y[j] + f.x[j] * f.y[i]) * xy
                        + f.y[i] * f.y[j] * yy)
            })
        });
        r.add(w * 0.5 * h * a * k * k, p, c);
    }
    Ok(r)
}

pub fn integrate(b: &Built) -> Result<Properties, String> {
    let expected = b.solid.volume_mm3;
    if !(expected.is_finite() && expected > 0.) || b.bodies.len() != 1 {
        return Err("Use one closed analytical solid or give measured mass properties".into());
    }
    let [lo, hi] = b.solid.extent_mm[2];
    let height = hi - lo;
    let mut parts = BTreeMap::new();
    let mut uniform = true;
    for step in &b.program.steps {
        match step {
            Step::Extrude {
                body,
                frame,
                region,
                height_mm,
                top_scale,
            } => {
                uniform &= *top_scale == 1.
                    && frame.normal[2].abs() > 1. - 1e-12
                    && (*height_mm - height).abs() < 1e-9;
                let cut = sweep(frame, region, *height_mm, *top_scale)?;
                if parts.insert(body, cut).is_some() {
                    return Err("Duplicate extrusion".into());
                }
            }
            Step::Boolean {
                body,
                operation: BooleanOp::Subtract,
                target,
                tool,
            } => {
                let mut original = parts.remove(target).ok_or("No body for cut")?;
                original.remove(parts.remove(tool).ok_or("No tool for cut")?);
                if parts.insert(body, original).is_some() {
                    return Err("Duplicate Boolean result".into());
                }
            }
            Step::Hole {
                body,
                origin,
                direction,
                diameter_mm,
                depth_mm,
            } => {
                if direction[2].abs() < 1. - 1e-12 {
                    return Err("A side drilling needs a measured tensor".into());
                }
                let h = depth_mm.unwrap_or(height);
                let start = if direction[2] < 0. { hi } else { lo };
                if (start - origin[2]).abs() > 1e-8 || h > height + 1e-8 {
                    return Err("A drill extends outside its cap".into());
                }
                uniform &= (h - height).abs() < 1e-9;
                let centre = [origin[0], origin[1], start + direction[2] * h * 0.5];
                let r = diameter_mm * 0.5;
                let mut bore = Integral::default();
                bore.add(
                    std::f64::consts::PI * r * r * h,
                    centre,
                    [
                        [r * r / 4., 0., 0.],
                        [0., r * r / 4., 0.],
                        [0., 0., h * h / 12.],
                    ],
                );
                parts
                    .get_mut(body)
                    .ok_or("No body for drilling")?
                    .remove(bore);
            }
            other => return Err(format!("{} needs a measured tensor", other.word())),
        }
    }
    let r = parts.values().next().ok_or("No integrated body")?;
    if parts.len() != 1 || (r.volume - expected).abs() > expected * 1e-8 {
        return Err(
            "Integrated material differs from the finished volume. Measure this body".into(),
        );
    }
    let p = r.first.map(|v| v / r.volume);
    let c = [0, 1, 2].map(|i| [0, 1, 2].map(|j| r.second[i][j] / r.volume - p[i] * p[j]));
    if !r.volume.is_finite() || p.iter().chain(c.iter().flatten()).any(|v| !v.is_finite()) {
        return Err("Mass moments exceed the finite range".into());
    }
    Ok(Properties {
        volume_mm3: r.volume,
        centre_mm: [0, 1, 2].map(|i| p[i] + b.offset_mm[i]),
        covariance_mm2: c,
        uniform_section: uniform,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad::history::{Parameter, plate, rebuild};
    #[test]
    fn eccentric_blind_drill_changes_mass_and_products() {
        let mut h = plate(80., 40., 8., 10.).unwrap();
        let p = &mut h.features.last_mut().unwrap().parameters;
        p.insert("x_mm".into(), Parameter::of(20., "mm").unwrap());
        p.insert("depth_mm".into(), Parameter::of(3., "mm").unwrap());
        let b = rebuild(&h).unwrap();
        let r = integrate(&b).unwrap();
        let tool = std::f64::consts::PI * 25. * 3.;
        let full = 80. * 40. * 8.;
        let k = tool / (full - tool);
        assert!(!r.uniform_section);
        assert!((r.centre_mm[0] - 40. + k * 20.).abs() < 1e-9);
        assert!((r.centre_mm[2] - 4. + k * 2.5).abs() < 1e-9);
        assert!((r.covariance_mm2[0][2] + (1. + k) * k * 20. * 2.5).abs() < 1e-9);
        assert!(
            (r.covariance_mm2[1][1] - ((1. + k) * 40. * 40. / 12. - k * 25. / 4.)).abs() < 1e-8
        );
    }
}
