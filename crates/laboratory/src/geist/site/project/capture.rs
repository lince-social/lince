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
    pub(super) fn valid(&self) -> bool {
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

/// Disjoint visible memberships selected in a registered cloud or depth
/// image. Shape, scale, visibility and fidelity still come from the source.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Membership {
    pub name: String,
    pub primitives: BTreeSet<u64>,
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
    pub(super) fn samples(&self) -> Result<Vec<Sample>, String> {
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
            || !self.centre_m.iter().all(|v| (-1e9..=1e9).contains(v))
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
    Estimated {
        source: Box<Source>,
        estimator: Option<super::Estimator>,
    },
    Masked {
        source: Box<Source>,
        masks: Vec<Membership>,
    },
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
    pub fn contains_frames(&self) -> bool {
        match self {
            Self::Estimated { source, .. } | Self::Masked { source, .. } => source.contains_frames(),
            Self::Photos(_) | Self::Depth { .. } => true,
            Self::Regions(_) | Self::Views { .. } | Self::Cloud { .. } | Self::Stereo { .. } => false,
        }
    }

    /// The caller supplies a registered selection of ground returns.
    /// A semantic proxy or a visible Gaussian is not a ground measurement.
    pub(super) fn ground_samples(self) -> Result<(Vec<Sample>, f64), String> {
        match self {
            Self::Cloud {
                samples,
                sigma_m,
                appearance_only: false,
                ..
            } => Ok((samples, sigma_m)),
            Self::Depth { frame, sigma_m, .. } => Ok((frame.samples()?, sigma_m)),
            _ => Err("Select registered metric depth or ground points".into()),
        }
    }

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
        coverage: Option<&Capture>,
    ) -> Result<Vec<Region>, String> {
        match self {
            Self::Regions(regions) => Ok(regions),
            Self::Estimated { source, estimator } => {
                super::estimator::extract(*source, estimator, review, stop, coverage)
            }
            Self::Masked { source, masks } => {
                let (samples, voxel_m, sigma_m, appearance) = match *source {
                    Self::Cloud {
                        samples,
                        voxel_m,
                        sigma_m,
                        appearance_only,
                    } => (samples, voxel_m, sigma_m, appearance_only),
                    Self::Depth {
                        frame,
                        voxel_m,
                        sigma_m,
                    } => (frame.samples()?, voxel_m, sigma_m, false),
                    _ => return Err("select visible members of a cloud or depth frame".into()),
                };
                masked(samples, voxel_m, sigma_m, appearance, masks, coverage, stop)
            }
            Self::Photos(pair) => pair.extract(review, stop),
            Self::Views {
                registration,
                views,
            } => {
                let r = survey::reconstruct(&registration, &views)?;
                review.stems = Some(RegisteredStems {
                    registration: digest(&registration)?,
                    subjects: r.subjects.iter().filter(|s| s.class == "tree").cloned().collect(),
                });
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
            } => cluster(samples, voxel_m, sigma_m, appearance_only, coverage, stop),
            Self::Depth {
                frame,
                voxel_m,
                sigma_m,
            } => cluster(frame.samples()?, voxel_m, sigma_m, false, coverage, stop),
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
                cluster(samples, voxel_m, sigma_m, false, coverage, stop)
            }
        }
    }
}

fn covered(sample: &Sample, pin: Option<&Capture>) -> bool {
    sample.primitive != 0
        && sample.at_m.iter().all(|n| (-1e9..=1e9).contains(n))
        && pin.is_none_or(|p| {
            (0..2).all(|axis| {
                let mm = sample.at_m[axis] * 1000.;
                mm >= p.coverage_mm[0][axis] as f64 && mm <= p.coverage_mm[1][axis] as f64
            })
        })
}

fn masked(
    samples: Vec<Sample>,
    voxel: f64,
    sigma: f64,
    appearance: bool,
    masks: Vec<Membership>,
    pin: Option<&Capture>,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<Region>, String> {
    if !(1..=1024).contains(&masks.len())
        || !(1..=131072).contains(&samples.len())
        || !(1e-5..=1e4).contains(&voxel)
        || !(0.0..=1e5).contains(&sigma)
    {
        return Err("invalid capture, scale or selection count".into());
    }
    let mut points = BTreeMap::new();
    for s in samples {
        if !covered(&s, pin) || points.insert(s.primitive, s.at_m).is_some() {
            return Err("invalid, repeated or unpermitted point".into());
        }
    }
    let mut out = Vec::with_capacity(masks.len());
    for Membership { name, primitives } in masks {
        if stop() {
            return Err("mask extraction cancelled".into());
        }
        if !label(&name) || !(1..=32768).contains(&primitives.len()) {
            return Err("choose a named selection of visible points".into());
        }
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for id in &primitives {
            let p = points
                .remove(id)
                .ok_or("missing or overlapping mask membership")?;
            for axis in 0..3 {
                lo[axis] = lo[axis].min(p[axis]);
                hi[axis] = hi[axis].max(p[axis]);
            }
        }
        out.push(Region {
            name,
            primitives,
            at_m: [0, 1, 2].map(|i| (lo[i] + hi[i]) * 0.5),
            extent_m: [0, 1, 2].map(|i| (hi[i] - lo[i]).max(voxel)),
            sigma_m: sigma + 0.5 * voxel,
            fidelity: if appearance {
                Fidelity::Appearance
            } else {
                Fidelity::Inferred
            },
        });
    }
    Ok(out)
}

/// Six-connected occupied cells provide candidate segments with measured
/// support. No shape template, number of objects or class labels are needed.
fn cluster(
    samples: Vec<Sample>,
    voxel: f64,
    sigma: f64,
    appearance: bool,
    coverage: Option<&Capture>,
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
        if !covered(&s, coverage) || !ids.insert(s.primitive) {
            return Err("invalid, unpermitted or duplicate cloud point".into());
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

/// Explicit one-to-one associations after an ambiguous frame. Supply the
/// lowest primitive ID of each incoming region and the prior subject, or
/// None for a new identity. A split keeps one subject and creates another.
/// A merge keeps one subject and leaves the other unseen with its overrides
/// untouched. No decision here combines or splits measured material.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reconciliation {
    pub previous: Capture,
    pub incoming: Observation,
    pub by_primitive: BTreeMap<u64, Option<u64>>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stems: Option<RegisteredStems>,
}

/// Only the registered physical observations survive capture. Neither a
/// classifier's verdict nor a fitted silhouette proves usable length.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredStems {
    pub registration: Digest,
    pub subjects: Vec<survey::Subject>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered: Option<Digest>,
    #[serde(skip)]
    pub(super) stems: Option<RegisteredStems>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<super::Profile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved: Vec<Region>,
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
                || layer.stems.as_ref().is_some_and(|s| s.registration == [0;32]
                    || s.subjects.len() > 1024 || s.subjects.iter().any(|t| t.class != "tree"
                        || t.primitives.is_empty() || t.primitives.len() > 32768
                        || t.profile_m.len() > 2048))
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
        self.associate(obs, None, stop)
    }

    pub(super) fn reconcile_capture(
        &mut self,
        resolution: Reconciliation,
        stop: &dyn Fn() -> bool,
    ) -> Result<Review, String> {
        if self
            .observations
            .get(&resolution.incoming.pin.camera)
            .map(|l| &l.pin)
            != Some(&resolution.previous)
        {
            return Err("the source changed after correspondence review".into());
        }
        self.associate(resolution.incoming, Some(resolution.by_primitive), stop)
    }

    fn associate(
        &mut self,
        obs: Observation,
        mut resolution: Option<BTreeMap<u64, Option<u64>>>,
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
        let regions = obs.source.extract(&mut review, stop, Some(&pin))?;
        if regions.len() > 1024 || regions.iter().any(|r| !r.valid()) {
            return Err("invalid observed region".into());
        }
        if regions.is_empty() {
            review
                .questions
                .push("No visible samples. Check coverage and occlusion.".into());
        }
        let mut claimed = BTreeSet::new();
        let mut ambiguous = false;
        for region in &regions {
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
            let matched = if let Some(decisions) = &mut resolution {
                let primitive = region.primitives.first().ok_or("missing region mask")?;
                let mapped = decisions
                    .remove(primitive)
                    .ok_or("review every incoming region")?;
                if let Some(key) = mapped
                    && (prior.is_none_or(|p| !p.tracks.contains_key(&key)) || !claimed.insert(key))
                {
                    return Err("missing or multiply assigned prior subject".into());
                }
                mapped
            } else if let Some((&key, _)) = matches.next() {
                if matches.next().is_some() || !claimed.insert(key) {
                    ambiguous = true;
                    review
                        .questions
                        .push(format!("Review split or merge for {}", region.name));
                    continue;
                }
                Some(key)
            } else {
                None
            };
            let id = if let Some(key) = matched {
                key
            } else {
                let key = identity(&(
                    "track",
                    &self.owner,
                    &pin.camera,
                    pin.digest,
                    &region.primitives,
                ))?;
                if prior.is_some_and(|p| p.tracks.contains_key(&key)) || !claimed.insert(key) {
                    return Err("new track identity collision".into());
                }
                key
            };
            review.subjects.push(id);
        }
        if resolution.is_some_and(|m| !m.is_empty()) {
            return Err("assignment refers to an absent region".into());
        }
        if !review.questions.is_empty() {
            // A half-matched frame must not restore a removed tree or erase
            // an existing mask. Hold the old observable layer for review.
            if ambiguous {
                review.unresolved = regions;
            }
            return Ok(review);
        }
        self.release_affected(|part| {
            matches!(&part.origin, Origin::Observation { camera, .. } if camera == &pin.camera)
        })?;
        // This private copy is discarded on failure. Reuse the old track
        // table and move accepted masks without duplicating point sets.
        let mut tracks = self
            .observations
            .remove(&pin.camera)
            .map(|p| p.tracks)
            .unwrap_or_default();
        for t in tracks.values_mut() {
            t.visible = false;
            t.primitives.clear();
        }
        for (&id, region) in review.subjects.iter().zip(regions) {
            let promoted = tracks.get(&id).is_some_and(|t| t.promoted);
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
                    promoted,
                },
            );
        }
        review.unseen = tracks
            .iter()
            .filter_map(|(&id, t)| (!t.visible).then_some(id))
            .collect();
        review.accepted = true;
        let stems = review.stems.take();
        if let Some(data) = &stems {
            review.registered = Some(digest(&(&pin, data))?);
        }
        self.observations.insert(pin.camera.clone(), Layer { pin, tracks, stems });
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
