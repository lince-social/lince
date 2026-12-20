//! A lens is presentation state. Capture a part's plan view once, when it
//! is chosen. Animation, inspection and checkpoint restore need no CAD
//! evaluation, and a later mechanical edit cannot change other copies.
use super::Lamps;
use lince_ailuros_project::session::{Session, sha256_hex};
use lince_world::{cad::exchange, interference::spatial::Geometry};

const SIDE: i64 = 50;
const CENTRE: [i64; 2] = [44, 40];

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Lens {
    #[default]
    Dome,
    Sphere,
    Disc,
    Bar,
    Part {
        path: String,
        revision: String,
        rows: Vec<u64>,
    },
}

impl Lens {
    fn read(s: &Session, name: &str) -> Result<Self, String> {
        let path = name.trim();
        match path {
            "dome" => Ok(Self::Dome),
            "sphere" => Ok(Self::Sphere),
            "disc" => Ok(Self::Disc),
            "bar" => Ok(Self::Bar),
            _ => {
                let part = exchange::part_of(path).ok_or(
                    "Choose dome, sphere, disc, bar or a project part such as mechanical/lens.json",
                )?;
                let bytes = s
                    .bytes_of(path)
                    .ok_or_else(|| format!("The project holds no {path}"))?;
                let record = s.bytes_of(&exchange::record_path(part));
                let shape = super::super::assembly::model::part_design_with(path, bytes, record)?;
                let block = shape
                    .blocks
                    .first()
                    .ok_or("The selected part has no body")?;
                let [dx, dy, _] = block.half;
                if !(dx > 0. && dy > 0. && dx.is_finite() && dy.is_finite()) {
                    return Err("The selected shape has no plan view".into());
                }
                let scale = (SIDE - 2) as f64 / (2. * dx.max(dy));
                let mut rows = vec![0; SIDE as usize];
                match &block.geometry {
                    Geometry::Box => fill(
                        &mut rows,
                        scale,
                        &[[-dx, -dy, 0.], [dx, -dy, 0.], [dx, dy, 0.], [-dx, dy, 0.]],
                    ),
                    Geometry::Profile { vertices, .. } => fill(&mut rows, scale, vertices),
                    Geometry::Cells { parts, .. } => {
                        for part in parts.iter() {
                            fill(&mut rows, scale, part)
                        }
                    }
                    Geometry::Envelope | Geometry::Preview => {
                        return Err(format!(
                            "Only an envelope or preview is available for {path}. Choose a part with a defined profile."
                        ));
                    }
                };
                let lens = Self::Part {
                    path: path.into(),
                    revision: sha256_hex(bytes),
                    rows,
                };
                lens.validate()?;
                Ok(lens)
            }
        }
    }
    pub(super) fn validate(&self) -> Result<(), String> {
        if let Self::Part {
            path,
            revision,
            rows,
        } = self
            && (exchange::part_of(path).is_none()
                || revision.len() != 64
                || !revision.bytes().all(|c| c.is_ascii_hexdigit())
                || rows.len() != SIDE as usize
                || rows.iter().any(|row| row >> SIDE != 0)
                || rows.iter().all(|row| *row == 0))
        {
            return Err("The lens needs a project part with a visible outline".into());
        }
        Ok(())
    }
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Dome => "dome",
            Self::Sphere => "sphere",
            Self::Disc => "disc",
            Self::Bar => "bar",
            Self::Part { path, .. } => path,
        }
    }
    pub(super) fn contains(&self, x: i64, y: i64) -> bool {
        let Self::Part { rows, .. } = self else {
            return false;
        };
        let col = x - CENTRE[0] + SIDE / 2;
        let row = y - CENTRE[1] + SIDE / 2;
        (0..SIDE).contains(&col)
            && rows
                .get(row as usize)
                .is_some_and(|bits| bits & (1u64 << col) != 0)
    }
}

type P = [f64; 2];
// Each cell is convex in 3D. Its XY projection is the hull of its
// projected vertices. Union the filled cells, retaining through holes.
fn fill(rows: &mut [u64], scale: f64, vertices: &[[f64; 3]]) {
    let origin = SIDE as f64 / 2.;
    let mut pts: Vec<P> = vertices
        .iter()
        .map(|p| [origin + scale * p[0], origin - scale * p[1]])
        .collect();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return;
    }
    let turn = |a: P, b: P, c: P| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let mut hull = Vec::with_capacity(pts.len() + 1);
    for _ in 0..2 {
        let base = hull.len();
        for &p in &pts {
            while hull.len() >= base + 2
                && turn(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.
            {
                hull.pop();
            }
            hull.push(p)
        }
        hull.pop();
        pts.reverse();
    }
    if hull.len() < 3 {
        return;
    }
    hull.push(hull[0]);
    for (j, bits) in rows.iter_mut().enumerate() {
        let y = j as f64 + 0.5;
        let (mut left, mut right) = (f64::INFINITY, f64::NEG_INFINITY);
        for edge in hull.windows(2) {
            let ([x0, y0], [x1, y1]) = (edge[0], edge[1]);
            if (y0 <= y) != (y1 <= y) {
                let x = x0 + (y - y0) * (x1 - x0) / (y1 - y0);
                left = left.min(x);
                right = right.max(x);
            }
        }
        for i in 0..SIDE {
            if (left..right).contains(&(i as f64 + 0.5)) {
                *bits |= 1u64 << i;
            }
        }
    }
}

impl Lamps {
    pub(crate) fn lens_of(&self, index: Option<usize>) -> &Lens {
        index
            .and_then(|i| self.lamps.get(i))
            .map_or(&self.lens, |l| &l.lens)
    }
    pub(crate) fn choose_lens(
        &mut self,
        s: &Session,
        index: Option<usize>,
        name: &str,
    ) -> Result<(), String> {
        let lens = Lens::read(s, name)?;
        if let Some(i) = index {
            self.lamps
                .get_mut(i)
                .ok_or("Choose a lamp still in this room")?
                .lens = lens;
        } else {
            self.lens = lens;
        }
        Ok(())
    }
}
