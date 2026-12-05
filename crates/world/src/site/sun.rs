use super::HeightGrid;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Geometric direction toward the sun, in local east, north, up coordinates.
/// UTC Julian day, geodetic latitude and east longitude in degrees. Uses
/// JPL's 1800–2050 Earth/Moon barycentre elements, solved for Kepler anomaly,
/// mean ecliptic/equinox of date, and Greenwich mean sidereal rotation. Omits
/// refraction, nutation and lunar displacement. See the stage handoff for errors.
pub fn sun_direction(jd: f64, latitude: f64, longitude: f64) -> Result<[f64; 3], &'static str> {
    if !(2_378_496.5..2_470_172.5).contains(&jd)
        || !(-90.0..=90.0).contains(&latitude)
        || !longitude.is_finite()
    {
        return Err("expected a date in the fitted epoch and a valid location");
    }
    let days = jd - 2_451_545.0;
    let t = days / 36_525.0;
    let e = 0.01671123 - 0.00004392 * t;
    let peri = 102.93768193 + 0.32327364 * t;
    let m = (100.46457166 + 35999.37244981 * t - peri)
        .rem_euclid(360.0)
        .to_radians();
    let mut anomaly = m;
    for _ in 0..3 {
        anomaly -= (anomaly - e * anomaly.sin() - m) / (1.0 - e * anomaly.cos());
    }
    let true_anomaly = ((1.0 - e * e).sqrt() * anomaly.sin()).atan2(anomaly.cos() - e);
    let lambda = true_anomaly + (peri + 180.0 + 1.397 * t).to_radians();
    let obliquity = (23.43928 - 0.01300 * t).to_radians();
    let (sl, cl) = lambda.sin_cos();
    let ra = (sl * obliquity.cos()).atan2(cl);
    let (sd, cd) = (sl * obliquity.sin()).asin().sin_cos();
    let rotation = 280.46061837 + 360.98564736629 * days + 0.000387933 * t * t;
    let (sh, ch) = ((rotation + longitude.rem_euclid(360.0))
        .rem_euclid(360.0)
        .to_radians()
        - ra)
        .sin_cos();
    let (sp, cp) = latitude.to_radians().sin_cos();
    Ok([-cd * sh, cp * sd - sp * cd * ch, sp * sd + cp * cd * ch])
}

/// Opaque, axis-aligned building proxy. Grid-edge coordinates in cells
/// (exclusive upper bounds), and absolute roof elevation in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Proxy {
    pub min: [usize; 2],
    pub end: [usize; 2],
    pub roof_m: f64,
}

struct Sample {
    direction: [f64; 3],
    /// One bit per receiver with direct sun before adding buildings.
    terrain_lit: Vec<u64>,
}

/// Cached hour counts at the centres of terrain cells. A building edit visits
/// its old and new projected shadows; idle plots do no work.
pub struct SunHours {
    grid: Arc<HeightGrid>,
    floor: f64,
    samples: Vec<Sample>,
    buildings: HashMap<u64, Proxy>,
    lit_count: Vec<usize>,
    step_hours: f64,
}

impl SunHours {
    pub const DESCRIPTION: &'static str = "Direct sun (h), geometric estimate";

    /// Midpoint integration from the supplied UTC start, in whole 24 h days.
    /// For a civil or local solar day the caller supplies its UTC beginning.
    pub fn compute(
        grid: Arc<HeightGrid>,
        latitude: f64,
        longitude: f64,
        start_jd: f64,
        days: u16,
        samples_per_day: u16,
    ) -> Result<Self, &'static str> {
        if days == 0 || samples_per_day == 0 {
            return Err("empty sunlight interval");
        }
        // Bound both worker visits and the persistent daylight mask cache
        // before allocating. The limits admit a full season at 30-min steps
        // on a 512² plot, even in polar daylight.
        let steps = u32::from(days) * u32::from(samples_per_day);
        let cell_visits = u64::from(steps) * grid.ground.len() as u64;
        if steps > 32_768 || cell_visits > 1 << 31 {
            return Err("sun interval exceeds worker budget; reduce time samples or plot size");
        }
        let step_hours = 24.0 / f64::from(samples_per_day);
        let mut lit_count = vec![0; grid.ground.len()];
        let mut samples = Vec::new();
        for k in 0..steps {
            let jd = start_jd + (f64::from(k) + 0.5) / f64::from(samples_per_day);
            let direction = sun_direction(jd, latitude, longitude)?;
            if direction[2] <= 0.0 {
                continue;
            }
            let terrain_lit = terrain_sweep(&grid, direction, &mut lit_count);
            samples.push(Sample {
                direction,
                terrain_lit,
            });
        }
        let floor = grid.ground.iter().copied().fold(f64::INFINITY, f64::min);
        Ok(Self {
            grid,
            floor,
            samples,
            buildings: HashMap::new(),
            lit_count,
            step_hours,
        })
    }

    /// Row-major hour field. No work is scheduled when a caller holds this layer.
    pub fn hours(&self) -> impl ExactSizeIterator<Item = f64> + '_ {
        self.lit_count.iter().map(|&n| n as f64 * self.step_hours)
    }

    /// Insert, move, or remove one building. Returns the number of distinct
    /// receivers whose visibility changed in one or more time samples.
    pub fn set_proxy(&mut self, id: u64, new: Option<Proxy>) -> Result<usize, &'static str> {
        if let Some(p) = new
            && (!p.roof_m.is_finite()
                || p.min[0] >= p.end[0]
                || p.min[1] >= p.end[1]
                || p.end[0] > self.grid.width
                || p.end[1] > self.grid.height)
        {
            return Err("proxy must have a finite roof and a nonempty on-plot footprint");
        }
        let old = self.buildings.get(&id).copied();
        if old == new {
            return Ok(0);
        }
        let mut changed = HashSet::new();
        for sample in &self.samples {
            let before = shadow(&self.grid, self.floor, sample, old);
            let after = shadow(&self.grid, self.floor, sample, new);
            for &i in before.symmetric_difference(&after) {
                // Other buildings may still shade this receiver. Test just
                // this ray, keeping persistent storage independent of shadows.
                if self.buildings.iter().any(|(&other_id, &p)| {
                    other_id != id && blocks(&self.grid, sample.direction, p, i)
                }) {
                    continue;
                }
                if after.contains(&i) {
                    self.lit_count[i] -= 1;
                } else {
                    self.lit_count[i] += 1;
                }
                changed.insert(i);
            }
        }
        if let Some(p) = new {
            self.buildings.insert(id, p);
        } else {
            self.buildings.remove(&id);
        }
        Ok(changed.len())
    }
}

// Sweep parallel digital rays from the sun-facing edge(s). Within each ray
// the largest previously seen projected elevation is the terrain horizon.
// Rounding shifts each row/column by at most half a cell across the ray.
fn terrain_sweep(grid: &HeightGrid, sun: [f64; 3], count: &mut [usize]) -> Vec<u64> {
    let mut lit = vec![0; grid.ground.len().div_ceil(64)];
    let east_major = sun[0].abs() >= sun[1].abs();
    let (major, minor, steps, lanes) = if east_major {
        (sun[0], sun[1], grid.width, grid.height)
    } else {
        (sun[1], sun[0], grid.height, grid.width)
    };
    let mut horizon = vec![f64::NEG_INFINITY; lanes + steps];
    let vertical = major.abs() < 1e-14;
    let drop = if vertical {
        0.0
    } else {
        grid.cell_m * sun[2] / major.abs()
    };
    for k in 0..steps {
        let a = if major > 0.0 { steps - 1 - k } else { k };
        let shift = if vertical {
            0
        } else {
            (k as f64 * minor / major.abs()).round() as isize
        };
        for b in 0..lanes {
            let i = if east_major {
                b * grid.width + a
            } else {
                a * grid.width + b
            };
            let offset = if minor < 0.0 { steps } else { 0 };
            let lane = (b + offset).checked_add_signed(shift).unwrap();
            let z = grid.ground[i] + k as f64 * drop;
            if vertical || z > horizon[lane] {
                lit[i / 64] |= 1 << (i % 64);
                count[i] += 1;
                horizon[lane] = z;
            }
        }
    }
    lit
}

// Signed vertical travel interval for a ray inside one axis of the footprint.
fn clip(origin: f64, slope: f64, lo: f64, hi: f64, enter: &mut f64, leave: &mut f64) -> bool {
    if slope == 0.0 {
        return origin >= lo && origin <= hi;
    }
    let (a, b) = ((lo - origin) / slope, (hi - origin) / slope);
    *enter = enter.max(a.min(b));
    *leave = leave.min(a.max(b));
    *enter <= *leave
}

fn blocks(grid: &HeightGrid, direction: [f64; 3], p: Proxy, i: usize) -> bool {
    let [east, north, up] = direction;
    let mut near = 0.0;
    let mut far = p.roof_m - grid.ground[i];
    far > 0.0
        && clip(
            (i % grid.width) as f64 + 0.5,
            east / up / grid.cell_m,
            p.min[0] as f64,
            p.end[0] as f64,
            &mut near,
            &mut far,
        )
        && clip(
            (i / grid.width) as f64 + 0.5,
            north / up / grid.cell_m,
            p.min[1] as f64,
            p.end[1] as f64,
            &mut near,
            &mut far,
        )
}

fn shadow(grid: &HeightGrid, floor: f64, sample: &Sample, proxy: Option<Proxy>) -> HashSet<usize> {
    let mut cells = HashSet::new();
    let Some(p) = proxy else {
        return cells;
    };
    let [east, north, up] = sample.direction;
    let (sx, sy) = (east / up / grid.cell_m, north / up / grid.cell_m);
    let travel = p.roof_m - floor;
    if travel <= 0.0 {
        return cells;
    }
    // Clip projected footprint one scanline at a time. Even very long,
    // diagonal sunrise shadows visit just a strip across the plot.
    let rows = projected_range(p.min[1], p.end[1], 0.0, travel, sy, grid.height);
    for y in rows {
        let (mut near, mut far) = (0.0, travel);
        if !clip(
            y as f64 + 0.5,
            sy,
            p.min[1] as f64,
            p.end[1] as f64,
            &mut near,
            &mut far,
        ) {
            continue;
        }
        for x in projected_range(p.min[0], p.end[0], near, far, sx, grid.width) {
            let i = y * grid.width + x;
            if sample.terrain_lit[i / 64] & (1 << (i % 64)) == 0 {
                continue;
            }
            if blocks(grid, sample.direction, p, i) {
                cells.insert(i);
            }
        }
    }
    cells
}

fn projected_range(
    lo: usize,
    hi: usize,
    near: f64,
    far: f64,
    slope: f64,
    limit: usize,
) -> std::ops::Range<usize> {
    let (a, b) = (near * slope, far * slope);
    let start = (lo as f64 - a.max(b) - 0.5).ceil() as usize;
    let inclusive_end = (hi as f64 - a.min(b) - 0.5).floor();
    start.min(limit)..((inclusive_end + 1.0) as usize).min(limit)
}
