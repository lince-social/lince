//! Bring a selected, registered surface into an existing design. Initial
//! registration is separate from earthwork. Subsequent changes must go
//! through Grade and account for soil and water.
use super::{Digest, Source, Terrain, World, digest, label};
use crate::geist::site::survey::Capture;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteSurvey {
    pub frame: String,
    /// For ground samples supply the shape and protection map with no
    /// elevations. For a raster supply the measured cell-average elevations.
    pub terrain: Terrain,
    pub elevations: Elevations,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Elevations {
    Raster {
        report: Digest,
        sigma_m: f64,
    },
    /// Registered returns in the design's metre frame, already segmented
    /// by the caller. Every cell must have support inside the granted area.
    Ground {
        source: Box<Source>,
        pin: Capture,
        now_ns: u64,
        max_age_ns: u64,
        max_spread_m: f64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteSource {
    pub frame: String,
    pub report: Digest,
    pub capture: Option<Capture>,
    pub sigma_m: f64,
    pub samples: usize,
    pub largest_spread_m: f64,
    /// Hash of the opening surface. It remains fixed as earthwork proceeds.
    pub opening: Digest,
    /// Spatial support and exclusions remain pinned independently of height.
    pub footprint: Digest,
}

fn footprint(t: &Terrain) -> Result<Digest, String> {
    digest(&(t.size, t.origin_m, t.cell_m, &t.protected, &t.drainage))
}

impl SiteSource {
    pub(super) fn validate(&self, world: &World) -> Result<(), String> {
        let terrain = world.terrain.as_ref().ok_or("missing registered surface")?;
        if self.frame != world.frame
            || self.report == [0; 32]
            || self.opening == [0; 32]
            || self.footprint != footprint(terrain)?
            || !(0.0..=1e6).contains(&self.sigma_m)
            || !(0.0..=2e6).contains(&self.largest_spread_m)
            || self.samples < terrain.heights_m.len()
            || self.capture.as_ref().is_some_and(|p| {
                p.digest != self.report
                    || !label(&p.camera)
                    || !label(&p.domain)
                    || !p.current(p.calibration, world.grant_epoch, p.received_ns, u64::MAX)
            })
        {
            return Err("changed survey frame, permission or footprint".into());
        }
        Ok(())
    }
}

impl World {
    pub(super) fn survey_terrain(
        &mut self,
        survey: SiteSurvey,
        stop: &dyn Fn() -> bool,
    ) -> Result<SiteSource, String> {
        if self.terrain.is_some() || survey.frame != self.frame {
            return Err(
                "Choose the design frame and an unregistered site. Use Terrain for earthwork."
                    .into(),
            );
        }
        let mut t = survey.terrain;
        let (report, capture, sigma_m, samples, largest_spread_m) = match survey.elevations {
            Elevations::Raster { report, sigma_m } => {
                (report, None, sigma_m, t.heights_m.len(), 0.)
            }
            Elevations::Ground {
                source,
                pin,
                now_ns,
                max_age_ns,
                max_spread_m,
            } => {
                let n = t.size[0]
                    .checked_mul(t.size[1])
                    .ok_or("invalid surface size")?;
                if !(1..=131072).contains(&n)
                    || !t.heights_m.is_empty()
                    || !(0.0..=2e6).contains(&max_spread_m)
                    || !pin.current(pin.calibration, self.grant_epoch, now_ns, max_age_ns)
                    || pin.digest != source.fingerprint()?
                    || self.observations.get(&pin.camera).is_some_and(|layer| {
                        pin.domain != layer.pin.domain
                            || pin.calibration < layer.pin.calibration
                            || pin.received_ns < layer.pin.received_ns
                    })
                    || (0..2).any(|i| {
                        t.origin_m[i] * 1000. < pin.coverage_mm[0][i] as f64
                            || (t.origin_m[i] + t.size[i] as f64 * t.cell_m) * 1000.
                                > pin.coverage_mm[1][i] as f64
                    })
                {
                    return Err(
                        "invalid, unregistered, stale or out-of-bounds ground capture".into(),
                    );
                }
                t.heights_m.resize(n, 0.);
                t.validate()?;
                let (points, sigma) = source.ground_samples()?;
                if points.len() > 131072 || points.len() < n {
                    return Err("select a bounded, completely surveyed region".into());
                }
                let count = points.len();
                let mut seen = BTreeSet::new();
                let mut cells = vec![(0usize, f64::INFINITY, f64::NEG_INFINITY); n];
                for point in points {
                    if stop() {
                        return Err("ground registration cancelled".into());
                    }
                    let [e, north, z] = point.at_m;
                    if point.primitive == 0
                        || !seen.insert(point.primitive)
                        || !(-1e6..=1e6).contains(&z)
                    {
                        return Err("invalid or repeated ground sample".into());
                    }
                    let cell = t
                        .cell([e, north])
                        .ok_or("ground sample outside the chosen site")?;
                    let i = t.index(cell);
                    let (samples, lo, hi) = &mut cells[i];
                    *samples += 1;
                    *lo = lo.min(z);
                    *hi = hi.max(z);
                    let average = &mut t.heights_m[i];
                    *average += (z - *average) / *samples as f64;
                }
                let mut largest = 0f64;
                for (i, (k, lo, hi)) in cells.into_iter().enumerate() {
                    if k == 0 || hi - lo > max_spread_m {
                        return Err(format!(
                            "ground cell {i} needs more evidence or a finer selection"
                        ));
                    }
                    largest = largest.max(hi - lo);
                }
                (pin.digest, Some(pin), sigma, count, largest)
            }
        };
        t.grid()?;
        let source = SiteSource {
            frame: survey.frame,
            report,
            capture,
            sigma_m,
            samples,
            largest_spread_m,
            opening: digest(&t)?,
            footprint: footprint(&t)?,
        };
        self.terrain = Some(t);
        source.validate(self)?;
        self.site_source = Some(source.clone());
        Ok(source)
    }
}
