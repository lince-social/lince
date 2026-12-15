//! Optional semantic analysis runs after geometric extraction in the same
//! bounded worker. It cannot promote a subject, supply hidden dimensions,
//! change the camera mask or confer a weight measurement.
use super::{Digest, Fidelity, Region, Review, Source, digest, label};
use crate::geist::control::model::Model;
use crate::geist::site::survey::Capture;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Estimator {
    pub version: u16,
    /// Input order in v1 is extent XYZ in metres, positional uncertainty
    /// in metres, visible count, metric flag, fitted slice count, plane flag.
    pub model: Model,
    pub labels: Vec<String>,
    /// Required separation between the first and second softmax scores.
    pub minimum_margin: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slice {
    pub centre_m: [f64; 3],
    pub radius_m: [f64; 2],
    pub samples: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub first_primitive: u64,
    pub estimator: Digest,
    pub visible: usize,
    pub bounds_m: Option<[[f64; 3]; 2]>,
    pub axis: Option<[f64; 3]>,
    pub slices: Vec<Slice>,
    /// Measured horizontal surface with support below. No claim about
    /// hidden legs, joint type, load limits or unseen height.
    pub support_plane_m: Option<[f64; 2]>,
    pub label: Option<String>,
    pub competing: Vec<(String, f64)>,
    pub next_measurement: String,
}

fn metric(source: &Source) -> Result<BTreeMap<u64, [f64; 3]>, String> {
    let source = match source {
        Source::Masked { source, .. } => source.as_ref(),
        _ => source,
    };
    let samples = match source {
        Source::Cloud { samples, appearance_only: false, .. } => samples.clone(),
        Source::Depth { frame, .. } => frame.samples()?,
        _ => vec![],
    };
    Ok(samples.into_iter().map(|p| (p.primitive, p.at_m)).collect())
}

fn bounds(rows: &[[f64; 3]]) -> [[f64; 3]; 2] {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for row in rows {
        for i in 0..3 {
            lo[i] = lo[i].min(row[i]);
            hi[i] = hi[i].max(row[i]);
        }
    }
    [lo, hi]
}

fn fit(region: &Region, points: &BTreeMap<u64, [f64; 3]>, estimator: Digest) -> Result<Profile, String> {
    let mut result = Profile {
        first_primitive: *region.primitives.first().ok_or("Missing source membership")?,
        estimator,
        visible: region.primitives.len(),
        bounds_m: None, axis: None, slices: vec![], support_plane_m: None,
        label: None, competing: vec![],
        next_measurement: "Obtain registered metric depth or a second calibrated view".into(),
    };
    if region.fidelity == Fidelity::Appearance || points.is_empty() {
        return Ok(result);
    }
    let rows = region.primitives.iter().map(|id| points.get(id).copied()
        .ok_or_else(|| "Missing measured primitive".to_string())).collect::<Result<Vec<_>, _>>()?;
    let [lo, hi] = bounds(&rows);
    result.bounds_m = Some([lo, hi]);
    let sigma = region.sigma_m;
    let height = hi[2] - lo[2];
    if height <= 2. * sigma || rows.len() < 6 {
        result.next_measurement = "Measure the full vertical extent from a different elevation".into();
        return Ok(result);
    }
    let mut bands: [Vec<[f64; 3]>; 8] = Default::default();
    for &point in &rows {
        let k = (((point[2] - lo[2]) * 8. / height) as usize).min(7);
        bands[k].push(point);
    }
    let mut support = 0;
    for (i, points) in bands.iter().enumerate().filter(|(_, b)| b.len() >= 3) {
        let [a, b] = bounds(points);
        let centre_m = std::array::from_fn(|j| (a[j] + b[j]) * 0.5);
        if (2..=6).contains(&i) && points.len() > support
            && b[2] - a[2] <= 2. * sigma.max(1e-5)
            && (0..2).all(|j| b[j] - a[j] > 2. * sigma && b[j] - a[j] >= 0.5 * (hi[j] - lo[j]))
        {
            result.support_plane_m = Some([a[2] - sigma, b[2] + sigma]);
            support = points.len();
        }
        let (mut min, mut max) = (f64::INFINITY, 0_f64);
        let mut quadrants = 0_u8;
        for p in points {
            let (x, y) = (p[0] - centre_m[0], p[1] - centre_m[1]);
            let r = x.hypot(y);
            min = min.min(r);
            max = max.max(r);
            quadrants |= 1 << (u8::from(x >= 0.) + 2 * u8::from(y >= 0.));
        }
        if quadrants.count_ones() >= 3 && min > sigma && max - min <= 2. * sigma + max * 0.2 {
            result.slices.push(Slice {
                centre_m, radius_m: [(min - sigma).max(0.), max + sigma], samples: points.len(),
            });
        }
    }
    if result.slices.len() >= 3 {
        let n = result.slices.len() as f64;
        let mean_z = result.slices.iter().map(|s| s.centre_m[2]).sum::<f64>() / n;
        let variance = result.slices.iter().map(|s| (s.centre_m[2] - mean_z).powi(2)).sum::<f64>();
        if variance > n * sigma.powi(2) {
            let slope = |axis: usize| result.slices.iter()
                .map(|s| (s.centre_m[axis] - lo[axis]) * (s.centre_m[2] - mean_z))
                .sum::<f64>() / variance;
            let v = [slope(0), slope(1), 1.];
            let norm = v[0].hypot(v[1]).hypot(1.);
            result.axis = Some(v.map(|x| x / norm));
        }
    }
    result.next_measurement = if result.axis.is_some() {
        "Survey the base and highest usable section independently of the visible profile"
    } else if result.support_plane_m.is_some() {
        "Capture the underside and joints to distinguish support mechanisms"
    } else {
        "Measure the occluded surfaces before making an interior or material claim"
    }.into();
    Ok(result)
}

pub(super) fn extract(
    source: Source,
    estimator: Option<Estimator>,
    review: &mut Review,
    stop: &dyn Fn() -> bool,
    coverage: Option<&Capture>,
) -> Result<Vec<Region>, String> {
    if matches!(&source, Source::Estimated { .. }) {
        return Err("Use one estimator per capture".into());
    }
    let points = metric(&source)?;
    let mut regions = source.extract(review, stop, coverage)?;
    let mut membership = BTreeSet::new();
    if regions.len() > 1024 || regions.iter().any(|r| !r.valid()
        || !r.primitives.iter().all(|p| membership.insert(*p)))
    {
        return Err("Invalid or overlapping candidate masks".into());
    }
    let revision = digest(&("registered-profile/1", &estimator))?;
    let mut program = if let Some(spec) = &estimator {
        if spec.version != 1 || !(2..=64).contains(&spec.labels.len())
            || spec.labels.iter().any(|s| !label(s))
            || spec.labels.iter().collect::<BTreeSet<_>>().len() != spec.labels.len()
            || !(0.0..=1.).contains(&spec.minimum_margin)
        {
            return Err("Choose distinct class names and a valid estimator margin".into());
        }
        spec.model.verify_import()?;
        let machine = spec.model.prepare()?;
        let cost = machine.requirements();
        if machine.shape() != (8, spec.labels.len()) || cost.registers > 0
            || cost.period_ns.is_some() || cost.work.saturating_mul(regions.len()) > 256 << 20
        {
            return Err("Use a bounded stateless estimator with eight inputs and one score per class".into());
        }
        Some((machine, vec![0.; spec.labels.len()]))
    } else { None };
    for r in &mut regions {
        if stop() {
            return Err("Semantic reconstruction cancelled".into());
        }
        let mut profile = fit(r, &points, revision)?;
        if let (Some(spec), Some((machine, scores))) = (&estimator, &mut program) {
            let [x, y, z] = r.extent_m;
            machine.infer(&[
                x, y, z, r.sigma_m, profile.visible as f64,
                f64::from(u8::from(profile.bounds_m.is_some())),
                profile.slices.len() as f64, f64::from(u8::from(profile.support_plane_m.is_some())),
            ], scores)?;
            let max = scores.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let sum = scores.iter().map(|v| (v - max).exp()).sum::<f64>();
            let mut ranked: Vec<_> = spec.labels.iter().cloned()
                .zip(scores.iter().map(|v| (v - max).exp() / sum)).collect();
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            if ranked[0].1 - ranked[1].1 > spec.minimum_margin {
                profile.label = Some(ranked[0].0.clone());
            }
            ranked.truncate(3);
            profile.competing = ranked;
        } else if profile.axis.is_some() {
            profile.label = Some("upright profile".into());
        } else if profile.support_plane_m.is_some() {
            profile.label = Some("supported surface".into());
        }
        // Classification is advisory. Its score never changes identity or
        // upgrades an appearance-only shell to measured material.
        review.profiles.push(profile);
    }
    Ok(regions)
}
