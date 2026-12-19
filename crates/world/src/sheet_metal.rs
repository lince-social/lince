//! Constant-width sheet strip with parallel cylindrical bends. Dimensions refer to
//! tangent lengths, so no outside setback is subtracted a second time.
//!
//! A [`Sheet`] is one strip as a part states it once: its stock and, in order, its flanges and
//! the bends between them. Its folded cross-section ([`Sheet::folded`]), which a part extrudes
//! across the stock's width, and its flat drawing ([`Sheet::flat`], [`Sheet::flat_drawing`]) are
//! both derived from that one statement, so the folded carrier and the blank it is cut from can
//! never disagree about a bend or the stock.
use crate::cad::sketch::{Curve, Drawing};
use crate::cad::solid::{Loop, Region, Segment};
use crate::cad_history::{self, Match};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::FRAC_PI_2;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stock {
    pub thickness: f64,
    pub width: f64,
    pub k: f64,
}
/// A bend: positive angles turn the strip counter-clockwise (to the left of its run), negative
/// clockwise, in degrees; the inside radius is on the side the strip turns towards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bend {
    pub inside_radius: f64,
    pub angle_deg: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BendLine {
    pub station: f64,
    pub bend: Bend,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub length: f64,
    pub stock: Stock,
    pub bends: Vec<BendLine>,
}
impl Stock {
    fn validate(self) -> Result<(), String> {
        if [self.thickness, self.width]
            .iter()
            .any(|x| !x.is_finite() || *x <= 0. || *x > 1e6)
            || !(0.0..=1.).contains(&self.k)
        {
            return Err("positive thickness and width and K in [0,1] required".into());
        }
        Ok(())
    }
}
impl Bend {
    fn allowance(self, s: Stock) -> Result<f64, String> {
        if !self.inside_radius.is_finite()
            || self.inside_radius <= 0.
            || self.inside_radius > 1e6
            || !self.angle_deg.is_finite()
            || !(0.001..179.).contains(&self.angle_deg.abs())
        {
            return Err("supported bends have positive inside radius and angle magnitude from 0.001 to below 179 degrees; hems are unsupported".into());
        }
        Ok((self.inside_radius + s.k * s.thickness) * self.angle_deg.to_radians().abs())
    }
}
pub fn unfold(stock: Stock, flanges: &[f64], bends: &[Bend]) -> Result<Pattern, String> {
    stock.validate()?;
    if bends.len() > 64
        || flanges.len() != bends.len() + 1
        || flanges
            .iter()
            .any(|x| !x.is_finite() || *x <= 0. || *x > 1e6)
    {
        return Err("one positive straight tangent length per flange and at most 64 parallel bends required".into());
    }
    let mut x = flanges[0];
    let mut lines = Vec::new();
    for (i, &b) in bends.iter().enumerate() {
        let a = b.allowance(stock)?;
        lines.push(BendLine {
            station: x + a / 2.,
            bend: b,
        });
        x += a + flanges[i + 1];
    }
    Ok(Pattern {
        length: x,
        stock,
        bends: lines,
    })
}
/// Cross-section of the folded neutral surface; each sample spans the full sheet width.
/// Source IDs identify authored flanges (odd) and bends (even), in construction order.
pub struct Folded {
    pub rows: Vec<(u64, [f64; 2])>,
    pub tangent_lengths: Vec<f64>,
    pub turning_degrees: f64,
}
impl Pattern {
    pub fn refold(&self) -> Result<Folded, String> {
        self.stock.validate()?;
        if !self.length.is_finite() || self.length <= 0. || self.bends.len() > 64 {
            return Err("invalid flat pattern length or feature count".into());
        }
        let (mut x, mut y, mut heading, mut last) = (0f64, 0f64, 0f64, 0f64);
        let mut rows = vec![(1, [x, y])];
        let mut tangents = Vec::new();
        for (i, line) in self.bends.iter().enumerate() {
            let a = line.bend.allowance(self.stock)?;
            let straight = line.station - a / 2. - last;
            if !straight.is_finite() || straight <= 0. {
                return Err("flat bend zones overlap or collapse a flange".into());
            }
            let id = 2 * i as u64 + 1;
            tangents.push(straight);
            x += straight * heading.cos();
            y += straight * heading.sin();
            rows.push((id, [x, y]));
            let turn = line.bend.angle_deg.to_radians();
            let radius = a / turn;
            let steps = (line.bend.angle_deg.abs() / 5.).ceil() as usize;
            let (cx, cy) = (x - radius * heading.sin(), y + radius * heading.cos());
            for j in 1..=steps {
                let angle = heading + turn * j as f64 / steps as f64;
                x = cx + radius * angle.sin();
                y = cy - radius * angle.cos();
                rows.push((id + 1, [x, y]))
            }
            heading += turn;
            last = line.station + a / 2.;
        }
        let remaining = self.length - last;
        if remaining <= 0. {
            return Err("last bend crosses the sheet edge".into());
        }
        tangents.push(remaining);
        rows.push((
            2 * self.bends.len() as u64 + 1,
            [x + remaining * heading.cos(), y + remaining * heading.sin()],
        ));
        Ok(Folded {
            rows,
            tangent_lengths: tangents,
            turning_degrees: heading.to_degrees(),
        })
    }
    pub fn trace_to_flat(&self, face: u64) -> Match {
        let map: BTreeMap<_, _> = (1..=(2 * self.bends.len() + 1) as u64)
            .map(|f| (f, BTreeSet::from([f])))
            .collect();
        cad_history::trace(face, &[map])
    }
}

/// One sheet-metal strip: its stock, its straight flanges (tangent lengths, mm) and the bends
/// between them, one fewer than the flanges.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub stock: Stock,
    pub flanges: Vec<f64>,
    pub bends: Vec<Bend>,
}

impl Sheet {
    /// The flat pattern: [`unfold`] over this sheet's own stock, flanges and bends.
    pub fn flat(&self) -> Result<Pattern, String> {
        unfold(self.stock, &self.flanges, &self.bends)
    }

    /// The folded cross-section in its plane, exact: the strip starts at the origin running
    /// along +x with its thickness on +y. Each flange is a straight run; each bend an annular
    /// sector about its centre, of inside radius `inside_radius` on the side the strip turns
    /// towards and outside radius `inside_radius + thickness`. Its area is
    /// `t × (Σ flanges + Σ |θ| (R + t/2))`; extruded across the width it is the folded body.
    /// Refused when the flat pattern is (the same checks) or when the folds make the strip meet
    /// itself.
    pub fn folded(&self) -> Result<Region, String> {
        self.flat()?;
        let t = self.stock.thickness;
        let left = |h: f64| [-h.sin(), h.cos()];
        let (mut p, mut h) = ([0f64, 0f64], 0f64);
        let (mut right, mut inner): (Vec<Segment>, Vec<Segment>) = (Vec::new(), Vec::new());
        for (i, length) in self.flanges.iter().enumerate() {
            let d = [h.cos(), h.sin()];
            let l = left(h);
            let q = [p[0] + length * d[0], p[1] + length * d[1]];
            right.push(Segment::Line { from: p, to: q });
            inner.push(Segment::Line {
                from: [p[0] + t * l[0], p[1] + t * l[1]],
                to: [q[0] + t * l[0], q[1] + t * l[1]],
            });
            p = q;
            let Some(bend) = self.bends.get(i) else {
                break;
            };
            let theta = bend.angle_deg.to_radians();
            let r = bend.inside_radius;
            // Turning left, the centre lies beyond the left face; turning right, beyond the right.
            let (centre, start, r_right, r_left) = if theta > 0. {
                (
                    [p[0] + (r + t) * l[0], p[1] + (r + t) * l[1]],
                    h - FRAC_PI_2,
                    r + t,
                    r,
                )
            } else {
                ([p[0] - r * l[0], p[1] - r * l[1]], h + FRAC_PI_2, r, r + t)
            };
            right.push(Segment::Arc {
                centre,
                radius: r_right,
                start_rad: start,
                sweep_rad: theta,
            });
            inner.push(Segment::Arc {
                centre,
                radius: r_left,
                start_rad: start,
                sweep_rad: theta,
            });
            h += theta;
            p = [
                centre[0] + r_right * (start + theta).cos(),
                centre[1] + r_right * (start + theta).sin(),
            ];
        }
        let far_right = right.last().map(Segment::end).unwrap_or(p);
        let far_left = inner.last().map(Segment::end).unwrap_or(p);
        let near_left = inner.first().map(Segment::start).unwrap_or(p);
        let mut segments = right;
        segments.push(Segment::Line {
            from: far_right,
            to: far_left,
        });
        segments.extend(inner.iter().rev().map(Segment::reversed));
        segments.push(Segment::Line {
            from: near_left,
            to: [0., 0.],
        });
        let region = Region {
            outer: Loop { segments },
            holes: Vec::new(),
        };
        region
            .check()
            .map_err(|e| format!("the folded strip meets itself or collapses: {e}"))?;
        Ok(region)
    }

    /// The flat drawing: the blank, `length × width` from the origin along +x and +y, and each
    /// bend line across it at its station, drawn as lines `e5`, `e6`, … after the blank's four
    /// edges `e1`–`e4`.
    pub fn flat_drawing(&self) -> Result<Drawing, String> {
        let pattern = self.flat()?;
        let (l, w) = (pattern.length, self.stock.width);
        let mut d = Drawing {
            points: vec![[0., 0.], [l, 0.], [l, w], [0., w]],
            ..Drawing::default()
        };
        for i in 0..4 {
            d.curves.push(Curve::Line {
                a: i,
                b: (i + 1) % 4,
            });
        }
        for line in &pattern.bends {
            let a = d.points.len();
            d.points.push([line.station, 0.]);
            d.points.push([line.station, w]);
            d.curves.push(Curve::Line { a, b: a + 1 });
        }
        Ok(d)
    }
}
