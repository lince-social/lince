//! Bounded camera, splat, document and point-cloud adapters. Every capture
//! has a separate digest and timestamp. Only derived tracks survive adoption.
use super::{Digest, Geometry, Origin, Part, World, digest, identity, label};
use crate::geist::site::survey::{self, Accuracy, Capture, Registration, View};
use lince_world::{imported::CopyView, photo_geometry, splat::Gaussian};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fidelity {
    Appearance,
    Inferred,
    Surveyed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub name: String,
    pub at_m: [f64; 3],
    pub extent_m: [f64; 3],
    pub sigma_m: f64,
    pub primitives: BTreeSet<u64>,
    pub fidelity: Fidelity,
}

impl Region {
    fn valid(&self) -> bool {
        label(&self.name)
            && self.at_m.iter().all(|v| (-1e9..=1e9).contains(v))
            && self.extent_m.iter().all(|v| (1e-9..=1e7).contains(v))
            && (0.0..=1e6).contains(&self.sigma_m)
            && (1..=32768).contains(&self.primitives.len())
            && !self.primitives.contains(&0)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub primitive: u64,
    pub at_m: [f64; 3],
}

/// Pixel-centred depth map, in metres along the optical axis. An optional
/// segmentation mask is indexed exactly like the depth array. A missing
/// image or all-invalid depth map is not evidence for an empty room.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepthFrame {
    pub size: [usize; 2],
    pub focal_px: f64,
    pub principal_px: [f64; 2],
    pub axes: [[f64; 3]; 3],
    pub centre_m: [f64; 3],
    pub depth_mm: Vec<u32>,
    pub selected: Option<Vec<bool>>,
}

impl DepthFrame {
    fn samples(&self) -> Result<Vec<Sample>, String> {
        let [w, h] = self.size;
        let [x, y, z] = self.axes.map(lince_world::registration::Point::from);
        if w == 0
            || h == 0
            || w.checked_mul(h) != Some(self.depth_mm.len())
            || self.depth_mm.len() > 1_048_576
            || self
                .selected
                .as_ref()
                .is_some_and(|m| m.len() != self.depth_mm.len())
            || !(1.0..=1e6).contains(&self.focal_px)
            || !self.principal_px.iter().all(|v| (-1e7..=1e7).contains(v))
            || ![x.norm(), y.norm(), z.norm(), x.cross(&y).dot(&z)]
                .iter()
                .all(|n| (n - 1.).abs() < 1e-6)
        {
            return Err("invalid depth calibration or mask".into());
        }
        let mut points = Vec::new();
        for (i, &depth) in self.depth_mm.iter().enumerate() {
            if depth == 0 || self.selected.as_ref().is_some_and(|m| !m[i]) {
                continue;
            }
            let dx = ((i % w) as f64 - self.principal_px[0]) / self.focal_px;
            let dy = ((i / w) as f64 - self.principal_px[1]) / self.focal_px;
            let ray = z + x * dx + y * dy;
            let at_m = [0, 1, 2].map(|j| self.centre_m[j] + ray[j] * depth as f64 * 0.001);
            points.push(Sample {
                primitive: i as u64 + 1,
                at_m,
            });
            if points.len() > 131072 {
                return Err("select a smaller depth region".into());
            }
        }
        Ok(points)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Source {
    /// Calibrated detections from the registered estimator or a reviewed
    /// manual annotation. No class vocabulary is assumed.
    Views {
        registration: Registration,
        views: Vec<View>,
    },
    Regions(Vec<Region>),
    Cloud {
        samples: Vec<Sample>,
        voxel_m: f64,
        sigma_m: f64,
        appearance_only: bool,
    },
    Depth {
        frame: DepthFrame,
        voxel_m: f64,
        sigma_m: f64,
    },
    Photos(Box<super::Photos>),
    /// Matched landmarks in two photos. Baseline is independently measured.
    Stereo {
        matches: Vec<([f64; 2], [f64; 2])>,
        baseline_m: f64,
        focal_px: f64,
        principal_px: [f64; 2],
        voxel_m: f64,
        sigma_m: f64,
    },
}

impl Source {
    pub fn fingerprint(&self) -> Result<Digest, String> {
        match self {
            Self::Views { views, .. } => survey::fingerprint_views(views),
            _ => digest(self),
        }
    }

    /// The IDs are primitive IDs in host order, never draw-list positions.
    /// Gaussian centres yield appearance proxies only.
    pub fn splats<'a>(
        samples: impl IntoIterator<Item = (u64, &'a Gaussian)>,
        voxel_m: f64,
    ) -> Result<Self, String> {
        let mut out = Vec::new();
        for (primitive, g) in samples {
            if out.len() >= 131072 || !g.is_valid() {
                return Err("invalid or oversized splat selection".into());
            }
            out.push(Sample {
                primitive,
                at_m: [f64::from(g.pos.x), f64::from(g.pos.y), f64::from(g.pos.z)],
            });
        }
        Ok(Self::Cloud {
            samples: out,
            voxel_m,
            sigma_m: voxel_m,
            appearance_only: true,
        })
    }

    /// Import only visible source primitives. The original asset, textures
    /// and exact path remain available from the copy's native owner.
    pub fn imported(view: &CopyView, origin: [f64; 3]) -> Result<Self, String> {
        let mut regions = Vec::new();
        for e in view.elements.iter().filter(|e| !e.hidden) {
            let Some((a, b)) = e.bounds else { continue };
            let path: Vec<_> = e.path.iter().map(|s| s.pid().0.to_le_bytes()).collect();
            let key = identity(&("imported", view.placement.pid().0.to_le_bytes(), path))?;
            let x = survey::to_site(a, origin);
            let y = survey::to_site(b, origin);
            regions.push(Region {
                name: e.name.to_string(),
                at_m: [0, 1, 2].map(|i| (x[i] + y[i]) * 0.5),
                extent_m: [0, 1, 2].map(|i| (x[i] - y[i]).abs().max(1e-6)),
                sigma_m: 0.,
                primitives: BTreeSet::from([key]),
                fidelity: Fidelity::Inferred,
            });
            if regions.len() > 1024 {
                return Err("narrow imported selection".into());
            }
        }
        Ok(Self::Regions(regions))
    }

    pub(super) fn extract(
        self,
        review: &mut Review,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<Region>, String> {
        match self {
            Self::Regions(regions) => Ok(regions),
            Self::Photos(pair) => pair.extract(review, stop),
            Self::Views {
                registration,
                views,
            } => {
                let r = survey::reconstruct(&registration, &views)?;
                review.accuracy = Some(r.accuracy);
                review.questions = r.review;
                let mut out = Vec::new();
                for s in r.subjects {
                    if s.primitives.is_empty() {
                        review
                            .questions
                            .push(format!("{} needs a visible source mask", s.class));
                        continue;
                    }
                    let radius = s
                        .profile_m
                        .iter()
                        .map(|p| p[1])
                        .reduce(f64::max)
                        .unwrap_or_else(|| (s.sigma_m * 3.).max(0.01));
                    let z = s
                        .height_m
                        .or_else(|| s.profile_m.iter().map(|p| p[0]).reduce(f64::max))
                        .unwrap_or(2. * radius)
                        .max(1e-6);
                    let mut at = s.at_m;
                    at[2] += z * 0.5;
                    if s.height_m.is_none() {
                        review.unknown_height += 1;
                    }
                    out.push(Region {
                        name: s.class,
                        at_m: at,
                        extent_m: [2. * radius, 2. * radius, z],
                        sigma_m: s.sigma_m,
                        primitives: s.primitives,
                        fidelity: Fidelity::Inferred,
                    });
                }
                Ok(out)
            }
            Self::Cloud {
                samples,
                voxel_m,
                sigma_m,
                appearance_only,
            } => cluster(samples, voxel_m, sigma_m, appearance_only, stop),
            Self::Depth {
                frame,
                voxel_m,
                sigma_m,
            } => cluster(frame.samples()?, voxel_m, sigma_m, false, stop),
            Self::Stereo {
                matches,
                baseline_m,
                focal_px,
                principal_px,
                voxel_m,
                sigma_m,
            } => {
                if !(12..=4096).contains(&matches.len())
                    || !(0.001..=1e5).contains(&baseline_m)
                    || !(1.0..=1e6).contains(&focal_px)
                    || !matches
                        .iter()
                        .flat_map(|(a, b)| a.iter().chain(b))
                        .chain(&principal_px)
                        .all(|p| (-1e7..=1e7).contains(p))
                {
                    return Err("invalid photo landmarks or baseline".into());
                }
                let camera = photo_geometry::Camera {
                    focal: focal_px,
                    centre: principal_px,
                };
                let pose = photo_geometry::estimate(camera, &matches, baseline_m)?;
                if !(0.0..=2.0).contains(&pose.rms_pixels) {
                    return Err("photo reprojection exceeds two pixels".into());
                }
                review.reprojection_px = Some(pose.rms_pixels);
                let mut samples = Vec::new();
                // The pose fitter returns sorted depths of its inliers.
                // Re-triangulate each original pair to retain pixel identity.
                let centre = -(pose.rotation.transpose() * pose.translation);
                for (i, &(a, b)) in matches.iter().enumerate() {
                    let u = camera.ray(a).normalize();
                    let v = pose.rotation.transpose() * camera.ray(b).normalize();
                    let k = u.dot(&v);
                    let denominator = 1. - k * k;
                    if denominator < 1e-5 {
                        continue;
                    }
                    let range = (u.dot(&centre) - k * v.dot(&centre)) / denominator;
                    if range <= 0. || !range.is_finite() {
                        continue;
                    }
                    let p = u * range;
                    if let Some([x, y]) = camera.pixel(pose.rotation * p + pose.translation)
                        && (x - b[0]).hypot(y - b[1]) <= 2.
                    {
                        // Camera right, down and forward -> east, north, up.
                        samples.push(Sample {
                            primitive: i as u64 + 1,
                            at_m: [p.x, p.z, -p.y],
                        });
                    }
                }
                cluster(samples, voxel_m, sigma_m, false, stop)
            }
        }
    }
}

/// Six-connected occupied cells provide candidate segments with measured
/// support. No shape template, number of objects or class labels are needed.
fn cluster(
    samples: Vec<Sample>,
    voxel: f64,
    sigma: f64,
    appearance: bool,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<Region>, String> {
    if !(1..=131072).contains(&samples.len())
        || !(1e-5..=1e4).contains(&voxel)
        || !(0.0..=1e5).contains(&sigma)
    {
        return Err("invalid sampling density or missing evidence".into());
    }
    let mut cells = BTreeMap::<[i64; 3], Vec<Sample>>::new();
    let mut ids = BTreeSet::new();
    for s in samples {
        if s.primitive == 0
            || !ids.insert(s.primitive)
            || !s.at_m.iter().all(|n| (-1e9..=1e9).contains(n))
        {
            return Err("invalid cloud location or duplicate source identity".into());
        }
        cells
            .entry(s.at_m.map(|v| (v / voxel).floor() as i64))
            .or_default()
            .push(s);
    }
    let mut out = Vec::new();
    while let Some((at, items)) = cells.pop_first() {
        if stop() {
            return Err("capture cancelled".into());
        }
        let mut frontier = VecDeque::from([(at, items)]);
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let mut primitives = BTreeSet::new();
        while let Some((at, samples)) = frontier.pop_front() {
            for s in samples {
                primitives.insert(s.primitive);
                if primitives.len() > 32768 {
                    return Err("refine oversized segment".into());
                }
                for i in 0..3 {
                    lo[i] = lo[i].min(s.at_m[i]);
                    hi[i] = hi[i].max(s.at_m[i]);
                }
            }
            for i in 0..3 {
                for sign in [-1, 1] {
                    let mut n = at;
                    n[i] += sign;
                    if let Some(rows) = cells.remove(&n) {
                        frontier.push_back((n, rows));
                    }
                }
            }
        }
        out.push(Region {
            name: "unclassified".into(),
            at_m: [0, 1, 2].map(|i| (lo[i] + hi[i]) * 0.5),
            extent_m: [0, 1, 2].map(|i| (hi[i] - lo[i]).max(voxel)),
            sigma_m: sigma + voxel * 0.5,
            primitives,
            fidelity: if appearance {
                Fidelity::Appearance
            } else {
                Fidelity::Inferred
            },
        });
        if out.len() > 1024 {
            return Err("too many disconnected components, change the scale".into());
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub pin: Capture,
    pub now_ns: u64,
    pub max_age_ns: u64,
    pub match_radius_m: f64,
    pub source: Source,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub at_m: [f64; 3],
    pub extent_m: [f64; 3],
    pub name: String,
    pub fidelity: Fidelity,
    pub sigma_m: f64,
    pub primitives: BTreeSet<u64>,
    pub last_seen: Digest,
    pub visible: bool,
    pub promoted: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub pin: Capture,
    pub tracks: BTreeMap<u64, Track>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub accepted: bool,
    pub accuracy: Option<Accuracy>,
    pub reprojection_px: Option<f64>,
    pub subjects: Vec<u64>,
    pub unseen: Vec<u64>,
    pub unknown_height: usize,
    pub questions: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Promotion {
    pub camera: String,
    pub capture: Digest,
    pub subject: u64,
    pub part: u64,
}

impl World {
    pub(super) fn validate_layers(&self) -> Result<(), String> {
        for (camera, layer) in &self.observations {
            let mut primitives = BTreeSet::new();
            if camera != &layer.pin.camera
                || !label(camera)
                || !label(&layer.pin.domain)
                || !layer.pin.current(
                    layer.pin.calibration,
                    self.grant_epoch,
                    layer.pin.received_ns,
                    u64::MAX,
                )
                || layer.tracks.len() > 1024
            {
                return Err("invalid camera epoch, clock or calibration".into());
            }
            for (&id, t) in &layer.tracks {
                if id == 0
                    || !label(&t.name)
                    || t.last_seen == [0; 32]
                    || !t.at_m.iter().all(|v| (-1e9..=1e9).contains(v))
                    || !t.extent_m.iter().all(|v| (1e-9..=1e7).contains(v))
                    || !(0.0..=1e6).contains(&t.sigma_m)
                    || t.visible != !t.primitives.is_empty()
                    || (t.visible && t.last_seen != layer.pin.digest)
                    || t.primitives.len() > 32768
                    || t.primitives
                        .iter()
                        .any(|&id| id == 0 || !primitives.insert(id))
                {
                    return Err("invalid track or overlapping masks".into());
                }
            }
        }
        Ok(())
    }

    pub(super) fn observe(
        &mut self,
        obs: Observation,
        stop: &dyn Fn() -> bool,
    ) -> Result<Review, String> {
        let pin = obs.pin;
        let prior = self.observations.get(&pin.camera);
        if !pin.current(
            pin.calibration,
            self.grant_epoch,
            obs.now_ns,
            obs.max_age_ns,
        ) || !(0.0..=1e5).contains(&obs.match_radius_m)
            || pin.digest != obs.source.fingerprint()?
        {
            return Err("invalid, stale or revoked capture".into());
        }
        let end = pin.interval().ok_or("invalid camera interval")?[1];
        if let Some(old) = prior
            && (pin.domain != old.pin.domain
                || pin.calibration < old.pin.calibration
                || end <= old.pin.interval().ok_or("invalid prior interval")?[1]
                || pin.received_ns < old.pin.received_ns)
        {
            return Err("historical or duplicate observation".into());
        }
        let mut review = Review::default();
        let regions = obs.source.extract(&mut review, stop)?;
        if regions.len() > 1024 || regions.iter().any(|r| !r.valid()) {
            return Err("invalid observed region".into());
        }
        if regions.is_empty() {
            review
                .questions
                .push("No visible samples. Check coverage and occlusion.".into());
        }
        let mut tracks = prior.map(|p| p.tracks.clone()).unwrap_or_default();
        for t in tracks.values_mut() {
            t.visible = false;
            t.primitives.clear();
        }
        let mut claimed = BTreeSet::new();
        for region in regions {
            if stop() {
                return Err("camera job cancelled".into());
            }
            if (0..2).any(|axis| {
                region.at_m[axis] * 1000. < pin.coverage_mm[0][axis] as f64
                    || region.at_m[axis] * 1000. > pin.coverage_mm[1][axis] as f64
            }) {
                return Err("observation outside permitted footprint".into());
            }
            let mut matches = prior.into_iter().flat_map(|p| &p.tracks).filter(|(_, t)| {
                let [x, y, z] = [0, 1, 2].map(|i| t.at_m[i] - region.at_m[i]);
                t.name == region.name
                    && x.hypot(y).hypot(z) <= obs.match_radius_m + 3. * (t.sigma_m + region.sigma_m)
            });
            let id = if let Some((&key, _)) = matches.next() {
                if matches.next().is_some() || !claimed.insert(key) {
                    review
                        .questions
                        .push(format!("Review split or merge for {}", region.name));
                    continue;
                }
                key
            } else {
                let key = identity(&(
                    "track",
                    &self.owner,
                    &pin.camera,
                    pin.digest,
                    &region.primitives,
                ))?;
                if tracks.contains_key(&key) {
                    return Err("new track identity collision".into());
                }
                key
            };
            tracks.insert(
                id,
                Track {
                    at_m: region.at_m,
                    extent_m: region.extent_m,
                    name: region.name,
                    fidelity: region.fidelity,
                    sigma_m: region.sigma_m,
                    primitives: region.primitives,
                    last_seen: pin.digest,
                    visible: true,
                    promoted: prior
                        .and_then(|p| p.tracks.get(&id))
                        .is_some_and(|t| t.promoted),
                },
            );
            review.subjects.push(id);
        }
        if !review.questions.is_empty() {
            // A half-matched frame must not restore a removed tree or erase
            // an existing mask. Hold the old observable layer for review.
            return Ok(review);
        }
        review.unseen = tracks
            .iter()
            .filter_map(|(&id, t)| (!t.visible).then_some(id))
            .collect();
        review.accepted = true;
        self.release_affected(|part| {
            matches!(&part.origin, Origin::Observation { camera, .. } if camera == &pin.camera)
        })?;
        self.observations
            .insert(pin.camera.clone(), Layer { pin, tracks });
        self.validate_layers()?;
        Ok(review)
    }

    pub(super) fn promote(&mut self, p: Promotion) -> Result<u64, String> {
        let layer = self
            .observations
            .get_mut(&p.camera)
            .filter(|l| l.pin.digest == p.capture)
            .ok_or("observation changed")?;
        let track = layer
            .tracks
            .get_mut(&p.subject)
            .filter(|t| t.visible && !t.promoted)
            .ok_or("unknown or already replaced subject")?;
        track.promoted = true;
        let part = Part::proxy(p.part, track.name.clone(), track.at_m, track.extent_m);
        self.edit(Geometry::place(part), None)?;
        self.parts
            .get_mut(&p.part)
            .ok_or("missing promoted part")?
            .origin = Origin::Observation {
            camera: p.camera,
            subject: p.subject,
        };
        Ok(p.part)
    }

    pub(super) fn revert(&mut self, camera: &str, subject: u64) -> Result<(), String> {
        let track = self
            .observations
            .get_mut(camera)
            .and_then(|l| l.tracks.get_mut(&subject))
            .filter(|t| t.promoted)
            .ok_or("missing promoted object")?;
        let remove: BTreeMap<_, _> = self
            .parts
            .iter()
            .filter_map(|(&id, p)| match &p.origin {
                Origin::Observation {
                    camera: src,
                    subject: s,
                } if src == camera && *s == subject => Some((id, p.revision)),
                _ => None,
            })
            .collect();
        if remove.is_empty() {
            return Err("Restore the material transaction before restoring its source".into());
        }
        track.promoted = false;
        self.edit(
            Geometry {
                remove,
                put: vec![],
            },
            None,
        )?;
        Ok(())
    }
}
