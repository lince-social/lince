//! Integrate the positive and negative parts separately. Horizontal coordinates
//! and signed height (bank minus design) are metres in the survey frame.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Volumes {
    pub cut_m3: f64,
    pub fill_m3: f64,
}

type Vertex = [f64; 3];

fn clip(vertices: &[Vertex], axis: usize, limit: f64, sign: f64) -> Vec<Vertex> {
    let mut polygon = Vec::with_capacity(vertices.len() + 2);
    let Some(mut previous) = vertices.last().copied() else {
        return polygon;
    };
    for &v in vertices {
        let a = sign * (previous[axis] - limit);
        let b = sign * (v[axis] - limit);
        if (a < 0.) != (b < 0.) {
            let t = a / (a - b);
            let mut cross = [0, 1, 2].map(|i| previous[i] + t * (v[i] - previous[i]));
            cross[axis] = limit;
            polygon.push(cross);
        }
        if b >= 0. {
            polygon.push(v);
        }
        previous = v;
    }
    polygon
}

fn integral(poly: &[Vertex]) -> f64 {
    if poly.len() < 3 {
        return 0.;
    }
    let a = poly[0];
    poly[1..]
        .windows(2)
        .map(|p| {
            let (b, c) = (p[0], p[1]);
            let area2 = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
            area2.abs() * (a[2] + b[2] + c[2]) / 6.
        })
        .sum()
}

/// Piecewise-linear triangle heights over a rectangular site boundary.
/// Keeps cut and fill even in a cell with zero *net* signed volume.
pub fn integrate(triangles: &[[Vertex; 3]], bounds: [[f64; 2]; 2]) -> Result<Volumes, String> {
    if !bounds.iter().flatten().all(|v| v.is_finite())
        || (0..2).any(|i| bounds[0][i] >= bounds[1][i])
        || triangles.len() > 8_388_608
    {
        return Err("invalid site extent".into());
    }
    let mut total = Volumes::default();
    for tri in triangles {
        if !tri
            .iter()
            .flatten()
            .all(|v| v.is_finite() && v.abs() <= 1e9)
        {
            return Err("invalid terrain sample".into());
        }
        let mut poly = tri.to_vec();
        for axis in 0..2 {
            poly = clip(&poly, axis, bounds[0][axis], 1.);
            poly = clip(&poly, axis, bounds[1][axis], -1.);
        }
        total.cut_m3 += integral(&clip(&poly, 2, 0., 1.));
        total.fill_m3 -= integral(&clip(&poly, 2, 0., -1.));
    }
    Ok(total)
}

#[derive(Clone, Copy, Debug)]
pub struct Estimate {
    pub volumes: Volumes,
    pub cells: usize,
    pub converged: bool,
}

/// At each refinement compare both signs with the previous complete grid.
/// Never certify convergence from a budget-truncated grid.
pub fn refine(
    bounds: [[f64; 2]; 2],
    tolerance_m3: f64,
    budget_cells: usize,
    sample: impl Fn(f64, f64) -> f64,
) -> Result<Estimate, String> {
    if !tolerance_m3.is_finite() || tolerance_m3 <= 0. || !(1..=4_194_304).contains(&budget_cells) {
        return Err("invalid terrain refinement budget".into());
    }
    let mut n = 1;
    let mut cells = 0;
    let mut previous = Volumes::default();
    while cells + n * n <= budget_cells {
        let mut total = Volumes::default();
        let point = |x: usize, y: usize| {
            let at = |i: usize, k: usize| {
                bounds[0][i] + (bounds[1][i] - bounds[0][i]) * k as f64 / n as f64
            };
            let x = at(0, x);
            let y = at(1, y);
            [x, y, sample(x, y)]
        };
        for y in 0..n {
            for x in 0..n {
                let (a, b, c, d) = (
                    point(x, y),
                    point(x + 1, y),
                    point(x + 1, y + 1),
                    point(x, y + 1),
                );
                let v = integrate(&[[a, b, c], [a, c, d]], bounds)?;
                total.cut_m3 += v.cut_m3;
                total.fill_m3 += v.fill_m3;
            }
        }
        cells += n * n;
        if n > 1
            && (total.cut_m3 - previous.cut_m3).abs() <= tolerance_m3
            && (total.fill_m3 - previous.fill_m3).abs() <= tolerance_m3
        {
            return Ok(Estimate {
                volumes: total,
                cells,
                converged: true,
            });
        }
        n *= 2;
        previous = total;
    }
    Ok(Estimate {
        volumes: previous,
        cells,
        converged: false,
    })
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Densities {
    pub bank_kg_m3: f64,
    pub compacted_kg_m3: f64,
    pub loose_kg_m3: f64,
}

impl Default for Densities {
    fn default() -> Self {
        Self {
            bank_kg_m3: 1600.,
            compacted_kg_m3: 1800.,
            loose_kg_m3: 1200.,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Earthworks {
    pub volumes: Volumes,
    pub bank_g: u64,
    pub fill_g: u64,
    pub pile_g: u64,
    pub pile_m3: f64,
    pub all_loose_m3: f64,
    pub bank_rounding_g: f64,
    pub fill_rounding_g: f64,
}

pub fn balance(
    volumes: Volumes,
    d: Densities,
    pile_capacity_m3: f64,
) -> Result<Earthworks, String> {
    if [d.bank_kg_m3, d.compacted_kg_m3, d.loose_kg_m3]
        .iter()
        .any(|&v| !(1.0..=50_000.).contains(&v))
        || [volumes.cut_m3, volumes.fill_m3, pile_capacity_m3]
            .iter()
            .any(|&v| !(0.0..=1e8).contains(&v))
    {
        return Err("invalid soil volume or density".into());
    }
    let bank = 1000. * volumes.cut_m3 * d.bank_kg_m3;
    let fill = 1000. * volumes.fill_m3 * d.compacted_kg_m3;
    let bank_g = bank.round() as u64;
    let fill_g = fill.round() as u64;
    let pile_g = bank_g
        .checked_sub(fill_g)
        .ok_or("mineral fill needs additional stock")?;
    let loose = |g: u64| g as f64 / (1000. * d.loose_kg_m3);
    if loose(pile_g) > pile_capacity_m3 {
        return Err(format!(
            "stockpile needs {:.3} m³ of loose capacity",
            loose(pile_g)
        ));
    }
    Ok(Earthworks {
        volumes,
        bank_g,
        fill_g,
        pile_g,
        pile_m3: loose(pile_g),
        all_loose_m3: loose(bank_g),
        bank_rounding_g: bank_g as f64 - bank,
        fill_rounding_g: fill_g as f64 - fill,
    })
}

/// Declared absolute bounds, not statistical confidence claims. Survey surface
/// and design datum can each move by elevation_m in opposite directions.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorBounds {
    pub elevation_m: f64,
    pub density_kg_m3: Densities,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Envelope {
    pub cut_m3: [f64; 2],
    pub fill_m3: [f64; 2],
    pub bank_g: [u64; 2],
    pub compacted_g: [u64; 2],
    pub surplus_g: [u64; 2],
    pub pile_m3: [f64; 2],
}

/// One-metre height cells, cut positive. Bound both signs before summing.
/// A cell whose sign might change appears in both upper bounds, never in
/// both lower bounds. Use the least favorable density for each endpoint.
pub fn envelope(
    differences: impl IntoIterator<Item = f64>,
    nominal: Densities,
    errors: ErrorBounds,
    pile_capacity_m3: f64,
) -> Result<Envelope, String> {
    let density = |value: f64, error: f64| {
        if !(0.0..=50_000.).contains(&error)
            || !(1.0..=50_000.).contains(&(value - error))
            || !(1.0..=50_000.).contains(&(value + error))
        {
            return Err("invalid density interval");
        }
        Ok([value - error, value + error])
    };
    if !(0.0..=100.).contains(&errors.elevation_m) || !(0.0..=1e8).contains(&pile_capacity_m3) {
        return Err("invalid survey error or pile capacity".into());
    }
    let d = errors.density_kg_m3;
    let bank = density(nominal.bank_kg_m3, d.bank_kg_m3)?;
    let fill = density(nominal.compacted_kg_m3, d.compacted_kg_m3)?;
    let loose = density(nominal.loose_kg_m3, d.loose_kg_m3)?;
    let dz = 2. * errors.elevation_m;
    let mut cut_m3 = [0.; 2];
    let mut fill_m3 = [0.; 2];
    for (i, z) in differences.into_iter().enumerate() {
        if i >= 4_194_304 || !z.is_finite() || z.abs() > 1e6 {
            return Err("invalid survey patch".into());
        }
        for (j, error) in [-dz, dz].into_iter().enumerate() {
            cut_m3[j] += (z + error).max(0.);
            fill_m3[j] += (-z + error).max(0.);
        }
    }
    if cut_m3[1] > 1e8 || fill_m3[1] > 1e8 {
        return Err("survey patch volume limit".into());
    }
    let grams = |volume: [f64; 2], density: [f64; 2]| {
        [0, 1].map(|i| (1000. * volume[i] * density[i]).round() as u64)
    };
    let bank_g = grams(cut_m3, bank);
    let compacted_g = grams(fill_m3, fill);
    let least = bank_g[0]
        .checked_sub(compacted_g[1])
        .ok_or("mineral fill unresolved within survey uncertainty")?;
    let surplus_g = [least, bank_g[1] - compacted_g[0]];
    let pile_m3 = [0, 1].map(|i| surplus_g[i] as f64 / (1000. * loose[1 - i]));
    if pile_m3[1] > pile_capacity_m3 {
        return Err(format!(
            "stockpile may need {:.3} m³ under survey and density uncertainty",
            pile_m3[1]
        ));
    }
    Ok(Envelope {
        cut_m3,
        fill_m3,
        bank_g,
        compacted_g,
        surplus_g,
        pile_m3,
    })
}
