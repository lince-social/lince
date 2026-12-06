//! Constant-width sheet strip with parallel cylindrical bends. Dimensions refer to
//! tangent lengths, so no outside setback is subtracted a second time.
use crate::cad_history::{self, Match};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Copy)]
pub struct Stock {
    pub thickness: f64,
    pub width: f64,
    pub k: f64,
}
#[derive(Clone, Copy)]
pub struct Bend {
    pub inside_radius: f64,
    pub angle_deg: f64,
}
#[derive(Clone, Copy)]
pub struct BendLine {
    pub station: f64,
    pub bend: Bend,
}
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
