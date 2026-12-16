//! Observation-side coordinates, calibrated depth and multiview proposals.
//! An observed subject, its editable proxy and each scenario override are distinct.
use super::Digest;
use lince_journal::model::observation::{Camera, Frame, Layer, MAX_FRAMES, MAX_PIXELS};
use lince_scene::ids::SlotId;
use lince_world::registration::{self, Control, Point, Scale};
use lince_world::splat::SplatFrame;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub fn to_site([x, y, z]: [f64; 3], origin: [f64; 3]) -> [f64; 3] {
    [origin[0] + x, origin[1] - z, origin[2] + y]
}

pub fn to_room([e, n, h]: [f64; 3], origin: [f64; 3]) -> [f64; 3] {
    [e - origin[0], h - origin[2], origin[1] - n]
}

pub struct GroundProxy {
    pub slot: SlotId,
    pub at_m: [f64; 3],
    pub footprint_m: [f64; 2],
    pub ellipse_m: [f64; 2],
    pub angle_rad: f64,
    pub captured_us: u64,
}

pub struct GroundSurvey {
    pub camera: String,
    pub clock: String,
    pub generation: u64,
    pub window_us: [u64; 2],
    pub unknown: f64,
    pub proxies: Vec<GroundProxy>,
}

impl GroundSurvey {
    /// Adopted ground-plane detections have a footprint. They confer no measured height.
    pub fn from_layer(layer: &Layer, camera: &Camera, origin: [f64; 3]) -> Result<Self, String> {
        let o = &layer.observed;
        if o.camera != camera.id
            || o.calibration != Some(camera.generation())
            || camera.calibration().is_none()
            || !origin.iter().all(|v| v.is_finite())
            || layer.slots.len() != o.proxies.len()
        {
            return Err("unavailable or obsolete calibrated observation".into());
        }
        let proxies = layer
            .slots
            .iter()
            .zip(&o.proxies)
            .map(|(&slot, p)| GroundProxy {
                slot,
                at_m: to_site(p.at.map(|x| x.metres), origin),
                footprint_m: p.footprint,
                ellipse_m: p.sigma,
                angle_rad: -p.angle,
                captured_us: p.captured_us,
            })
            .collect();
        Ok(Self {
            camera: o.camera.to_string(),
            clock: o.domain.to_string(),
            generation: camera.generation(),
            window_us: o.window,
            unknown: o.coverage.map_or(1., |c| c.unknown),
            proxies,
        })
    }
}

/// Exposure interval on the source clock. Offset and error come from clock
/// synchronization, independently of the camera pose calibration.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Capture {
    pub digest: Digest,
    pub camera: String,
    pub domain: String,
    pub exposure_ns: [u64; 2],
    pub offset_ns: i64,
    pub sync_error_ns: u64,
    pub received_ns: u64,
    pub calibration: u64,
    pub grant: u64,
    pub coverage_mm: [[i64; 2]; 2],
}

impl Capture {
    pub fn interval(&self) -> Option<[u64; 2]> {
        let [lo, hi] = self.exposure_ns;
        let start = lo
            .checked_add_signed(self.offset_ns)?
            .checked_sub(self.sync_error_ns)?;
        let end = hi
            .checked_add_signed(self.offset_ns)?
            .checked_add(self.sync_error_ns)?;
        (lo <= hi && end <= self.received_ns).then_some([start, end])
    }

    pub fn current(&self, calibration: u64, grant: u64, now_ns: u64, max_age_ns: u64) -> bool {
        self.digest != [0; 32]
            && !self.camera.is_empty()
            && !self.domain.is_empty()
            && calibration != 0
            && self.calibration == calibration
            && grant != 0
            && self.grant == grant
            && self.received_ns <= now_ns
            && (0..2).all(|i| self.coverage_mm[0][i] < self.coverage_mm[1][i])
            && self
                .interval()
                .is_some_and(|[start, _]| now_ns - start <= max_age_ns)
    }
}

/// One in flight and one waiting. Only the worker owns active raw frames.
/// The host retains a ticket and discards completions under a previous grant.
pub struct Windows {
    camera: String,
    pixels: usize,
    calibration: u64,
    grant: u64,
    max_age_ns: u64,
    active: Option<Capture>,
    pending: Option<(Capture, Vec<Frame>)>,
    last: Option<[u64; 2]>,
    domain: Option<String>,
    pub replaced: u64,
    pub gaps: u64,
}

impl Windows {
    pub fn new(camera: &Camera, grant: u64, max_age_ns: u64) -> Self {
        Self {
            camera: camera.id.to_string(),
            calibration: camera.generation(),
            grant,
            max_age_ns,
            pixels: (camera.width as usize).saturating_mul(camera.height as usize),
            active: None,
            pending: None,
            last: None,
            domain: None,
            replaced: 0,
            gaps: 0,
        }
    }

    pub fn reset(&mut self, calibration: u64, grant: u64) {
        self.calibration = calibration;
        self.grant = grant;
        self.pending = None;
        self.last = None;
        self.domain = None;
        self.active = None;
    }

    /// Content identity covers framing and timing as well as every pixel.
    pub fn fingerprint(frames: &[Frame]) -> Digest {
        let mut h = blake3::Hasher::new();
        h.update(b"survey-window/1");
        for f in frames {
            for part in [f.camera.as_bytes(), f.domain.as_bytes(), f.luma.as_slice()] {
                h.update(&(part.len() as u64).to_le_bytes());
                h.update(part);
            }
            for t in [f.at_us, f.exposure_us, f.readout_us] {
                h.update(&t.to_le_bytes());
            }
        }
        *h.finalize().as_bytes()
    }

    pub fn offer(&mut self, pin: Capture, frames: Vec<Frame>, now_ns: u64) -> Result<(), String> {
        if pin.camera != self.camera
            || self.domain.as_ref().is_some_and(|d| d != &pin.domain)
            || !pin.current(self.calibration, self.grant, now_ns, self.max_age_ns)
            || !(1..=MAX_FRAMES).contains(&frames.len())
            || !(1..=MAX_PIXELS).contains(&self.pixels)
            || frames.windows(2).any(|pair| pair[0].at_us >= pair[1].at_us)
            || frames.iter().any(|f| {
                let end = f
                    .at_us
                    .checked_add(f.exposure_us)
                    .and_then(|us| us.checked_add(f.readout_us))
                    .and_then(|us| us.checked_mul(1000));
                f.luma.len() != self.pixels
                    || &*f.camera != pin.camera.as_str()
                    || &*f.domain != pin.domain.as_str()
                    || f.at_us.saturating_mul(1000) < pin.exposure_ns[0]
                    || end.is_none_or(|ns| ns > pin.exposure_ns[1])
            })
            || pin.digest != Self::fingerprint(&frames)
        {
            return Err("stale or invalid window".into());
        }
        let interval = pin.interval().ok_or("unaligned window")?;
        if let Some([_, last]) = self.last {
            if interval[1] <= last {
                return Err("duplicate or historical window".into());
            }
            if interval[0] > last {
                self.gaps += 1;
            }
        }
        self.last = Some(interval);
        if self.domain.is_none() {
            self.domain = Some(pin.domain.clone());
        }
        if self.pending.replace((pin, frames)).is_some() {
            self.replaced += 1;
        }
        Ok(())
    }

    pub fn take(&mut self, now_ns: u64) -> Option<(Capture, Vec<Frame>)> {
        if self.active.is_some() {
            return None;
        }
        let (pin, frames) = self.pending.take()?;
        if !pin.current(self.calibration, self.grant, now_ns, self.max_age_ns) {
            self.gaps += 1;
            return None;
        }
        self.active = Some(pin.clone());
        Some((pin, frames))
    }

    pub fn complete(&mut self, pin: &Capture, now_ns: u64) -> bool {
        if self.active.as_ref() != Some(pin) {
            return false;
        }
        self.active = None;
        pin.current(self.calibration, self.grant, now_ns, self.max_age_ns)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Landmark {
    pub local: [f64; 3],
    pub target_m: [f64; 3],
    pub sigma_m: f64,
}

impl Landmark {
    fn control(&self) -> Control {
        Control {
            local: Point::from(self.local),
            target_m: Point::from(self.target_m),
            sigma_m: self.sigma_m,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Registration {
    pub controls: Vec<Landmark>,
    pub checks: Vec<Landmark>,
    pub vertical_datum: String,
    pub frame: String,
    pub revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Accuracy {
    pub scale: f64,
    pub rms_m: f64,
    pub worst_m: f64,
    pub within_3sigma: usize,
    pub residuals_m: Vec<f64>,
    pub checks_m: Vec<f64>,
}

impl Registration {
    pub fn fit(&self) -> Result<(registration::Fit, Accuracy), String> {
        let mut seen = BTreeSet::new();
        if self.frame.is_empty()
            || self.vertical_datum.is_empty()
            || self.revision == 0
            || !(3..=64).contains(&self.controls.len())
            || !(1..=1024).contains(&self.checks.len())
            || self.controls.iter().chain(&self.checks).any(|c| {
                !c.sigma_m.is_finite()
                    || c.sigma_m <= 0.
                    || !seen.insert(c.local.map(|v| if v == 0. { 0 } else { v.to_bits() }))
            })
        {
            return Err("missing independent controls, frame or datum".into());
        }
        let controls: Vec<_> = self.controls.iter().map(Landmark::control).collect();
        let checks: Vec<_> = self.checks.iter().map(Landmark::control).collect();
        let result = registration::register(&controls, &checks, Scale::Estimate)?;
        let checks_m = result.withheld_residual_m;
        let n = checks_m.len() as f64;
        let rms_m = (checks_m.iter().map(|x| x * x).sum::<f64>() / n).sqrt();
        let worst_m = checks_m.iter().copied().fold(0., f64::max);
        if !rms_m.is_finite() || !result.fit_residual_m.iter().all(|r| r.is_finite()) {
            return Err("non-finite survey residual".into());
        }
        let within_3sigma = checks
            .iter()
            .zip(&checks_m)
            .filter(|(p, error)| {
                let variance =
                    result.estimate.position_covariance(p.local).trace() + 3. * p.sigma_m.powi(2);
                **error <= 3. * variance.sqrt()
            })
            .count();
        let accuracy = Accuracy {
            scale: result.estimate.scale,
            rms_m,
            worst_m,
            within_3sigma,
            residuals_m: result.fit_residual_m,
            checks_m,
        };
        Ok((result.estimate, accuracy))
    }
}

/// Calibrated rays, in the capture's local frame. Depth, when supplied, is
/// along the optical axis. Class and pixel extent come from the detector.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct View {
    pub id: u64,
    pub centre: [f64; 3],
    /// Unit right, down and forward vectors.
    pub axes: [[f64; 3]; 3],
    pub focal_px: f64,
    pub principal_px: [f64; 2],
    pub detections: Vec<Detection>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Detection {
    pub class: String,
    pub pixel: [f64; 2],
    pub sigma_px: f64,
    pub depth: Option<f64>,
    /// Visible samples. Height above base and apparent radius in pixels.
    pub profile: Vec<[f64; 2]>,
    pub crown_visible: bool,
    pub visible: bool,
    pub primitives: Vec<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Subject {
    pub id: u64,
    pub class: String,
    pub at_m: [f64; 3],
    pub sigma_m: f64,
    pub views: Vec<u64>,
    pub profile_m: Vec<[f64; 2]>,
    pub height_m: Option<f64>,
    pub primitives: BTreeSet<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reconstruction {
    pub accuracy: Accuracy,
    pub subjects: Vec<Subject>,
    pub review: Vec<String>,
}

fn validate_views(views: &[View]) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    if !(1..=8).contains(&views.len()) || views.iter().any(|v| !v.valid() || !ids.insert(v.id)) {
        return Err("invalid calibrated view or duplicate camera".into());
    }
    let (mut primitives, mut profiles) = (0usize, 0usize);
    for d in views.iter().flat_map(|v| &v.detections) {
        primitives += d.primitives.len();
        profiles += d.profile.len();
        if primitives > 262_144 || profiles > 65_536 {
            return Err("survey evidence budget exhausted".into());
        }
    }
    Ok(())
}

/// Canonical bytes for the calibrated detections in a pinned survey. Validate
/// first so an unbounded image collection cannot enter the serialization path.
pub fn fingerprint_views(views: &[View]) -> Result<Digest, String> {
    validate_views(views)?;
    super::digest(&views)
}

impl View {
    fn valid(&self) -> bool {
        let [x, y, z] = self.axes.map(Point::from);
        let pairs = [
            x.dot(&y),
            y.dot(&z),
            x.dot(&z),
            x.norm() - 1.,
            y.norm() - 1.,
            z.norm() - 1.,
        ];
        self.id != 0
            && self.centre.iter().all(|v| v.is_finite())
            && self.principal_px.iter().all(|v| v.is_finite())
            && (1.0..=1e6).contains(&self.focal_px)
            && pairs.iter().all(|n| n.abs() < 1e-6)
            && x.cross(&y).dot(&z) > 0.
            && self.detections.len() <= 256
            && self.detections.iter().all(|d| {
                (1..=128).contains(&d.class.len())
                    && d.pixel.iter().all(|v| v.is_finite())
                    && (0.01..=100.).contains(&d.sigma_px)
                    && d.depth.is_none_or(|z| (1e-6..=1e8).contains(&z))
                    && d.profile.len() <= 256
                    && d.primitives.len() <= 4096
                    && d.profile
                        .iter()
                        .all(|[h, r]| h.is_finite() && *h >= 0. && r.is_finite() && *r > 0.)
            })
    }

    fn ray(&self, d: &Detection) -> Point {
        let [x, y, z] = self.axes.map(Point::from);
        z + x * ((d.pixel[0] - self.principal_px[0]) / self.focal_px)
            + y * ((d.pixel[1] - self.principal_px[1]) / self.focal_px)
    }

    fn project(&self, p: Point) -> Option<([f64; 2], f64)> {
        let d = p - Point::from(self.centre);
        let z = d.dot(&Point::from(self.axes[2]));
        if z <= 1e-6 {
            return None;
        }
        let px = [0, 1]
            .map(|i| self.principal_px[i] + self.focal_px * d.dot(&Point::from(self.axes[i])) / z);
        Some((px, z))
    }

    fn error(&self, d: &Detection, p: Point) -> Option<f64> {
        let ([x, y], z) = self.project(p)?;
        let e = (x - d.pixel[0]).hypot(y - d.pixel[1]);
        let depth_ok = d
            .depth
            .is_none_or(|depth| (z - depth).abs() <= 3. * d.sigma_px * z / self.focal_px);
        (d.visible && depth_ok && e <= 2. && e <= 3. * d.sigma_px).then_some(e)
    }
}

fn triangulate(a: &View, d: &Detection, b: &View, e: &Detection) -> Option<Point> {
    let (p, q) = (Point::from(a.centre), Point::from(b.centre));
    let (u, v) = (a.ray(d).normalize(), b.ray(e).normalize());
    let parallel = u.dot(&v);
    let determinant = 1. - parallel * parallel;
    if determinant < 1e-6 || (p - q).norm() < 1e-6 {
        return None;
    }
    let (du, dv) = (u.dot(&(q - p)), v.dot(&(q - p)));
    let s = (du - parallel * dv) / determinant;
    let t = (parallel * du - dv) / determinant;
    (s > 0. && t > 0.).then_some((p + s * u + q + t * v) * 0.5)
}

/// Seed proposals from trusted depths, otherwise intersect rays. Reproject in
/// every usable view. Each detection belongs to at most one subject. A tie is
/// sent to review rather than guessed. Repeated views cannot increase stock.
pub fn reconstruct(registration: &Registration, views: &[View]) -> Result<Reconstruction, String> {
    validate_views(views)?;
    let (fit, accuracy) = registration.fit()?;
    let mut subjects = Vec::new();
    let mut review = Vec::new();
    let mut used = BTreeSet::new();
    let mut visits = 0usize;
    // Process measured range before triangulation, even if its packet
    // arrived last. An unmeasured ray can then join that observation
    // without a false "no baseline" finding. Keep the input fingerprint
    // in capture order and the derived association in camera order.
    let mut views=views.iter().collect::<Vec<_>>();
    views.sort_by_key(|v|v.id);
    let mut candidates=Vec::new();
    for (i,view) in views.iter().enumerate() {
        for (j,d) in view.detections.iter().enumerate() {
            if d.visible {
                candidates.push((i,j));
            }
        }
    }
    for measured in [true,false] {
        for &(i,j) in &candidates {
            let a=views[i];
            let d=&a.detections[j];
            if d.depth.is_some()!=measured || used.contains(&(i,j)) {
                continue;
            }
            let mut seeds = Vec::new();
            if let Some(z) = d.depth {
                seeds.push((0., Point::from(a.centre) + a.ray(d) * z));
            } else {
                for (k,b) in views.iter().enumerate().skip(i+1) {
                    for (m,e) in b.detections.iter().enumerate() {
                        if e.class!=d.class || !e.visible || used.contains(&(k,m)) {
                            continue;
                        }
                        visits += 1;
                        if let Some(p) = triangulate(a, d, b, e)
                            && let (Some(x), Some(y)) = (a.error(d, p), b.error(e, p))
                        {
                            seeds.push((x + y, p));
                        }
                    }
                }
            }
            if visits > 4_194_304 {
                return Err("multiview association budget exhausted".into());
            }
            seeds.sort_by(|a, b| a.0.total_cmp(&b.0));
            let Some(&(error, local)) = seeds.first() else {
                review.push(format!(
                    "view {} detection {j} needs a second view or depth",
                    a.id
                ));
                continue;
            };
            if seeds
                .iter()
                .skip(1)
                .any(|(e, p)| (e - error).abs() < 1e-8 && (local - p).norm() > 1e-5)
            {
                review.push(format!("ambiguous rays at view {} detection {j}", a.id));
                continue;
            }
            let mut links = Vec::new();
            let mut mismatch = false;
            for (k, v) in views.iter().enumerate() {
                let mut scores = Vec::new();
                for (m, e) in v.detections.iter().enumerate() {
                    visits += 1;
                    if visits>4_194_304 {
                        return Err("multiview association budget exhausted".into());
                    }
                    if e.class == d.class
                        && let Some(score) = v.error(e, local)
                    {
                        scores.push((score, m));
                    }
                }
                scores.sort_by(|a, b| a.0.total_cmp(&b.0));
                if let Some(&(score, m)) = scores.first() {
                    if used.contains(&(k, m))
                        || scores.get(1).is_some_and(|s| (s.0 - score).abs() < 1e-8)
                    {
                        mismatch = true;
                        break;
                    }
                    links.push((k, m));
                }
            }
            if mismatch || !links.contains(&(i, j)) || (d.depth.is_none() && links.len() < 2) {
                review.push(format!("identity conflict at view {} detection {j}", a.id));
                continue;
            }
            let mut profile_m = Vec::new();
            let mut primitives = BTreeSet::new();
            let mut height_m: Option<f64> = None;
            let mut sigma = 0.0_f64;
            let mut rays = Vec::new();
            let mut depth = false;
            let mut crown_estimates = Vec::new();
            let mut cameras = Vec::new();
            for &(k, m) in &links {
                let view = &views[k];
                let e = &view.detections[m];
                let (_, z) = view.project(local).ok_or("unprojectable feature")?;
                let unit = z * fit.scale / view.focal_px;
                // A repeated view is correlated evidence. Do not shrink the
                // error by adding identical observations.
                sigma = sigma.max(unit * e.sigma_px);
                depth |= e.depth.is_some();
                rays.push(view.ray(e).normalize());
                primitives.extend(&e.primitives);
                cameras.push(view.id);
                for [h, r] in &e.profile {
                    profile_m.push([h * unit, r * unit]);
                }
                if e.crown_visible
                    && let Some(h) = e.profile.iter().map(|v| v[0] * unit).reduce(f64::max)
                {
                    crown_estimates.push(h);
                }
            }
            if !depth {
                // Triangulated range uncertainty grows at shallow parallax.
                let mut separation = 0.0_f64;
                for (i, ray) in rays.iter().enumerate() {
                    for other in &rays[i + 1..] {
                        let cos = ray.dot(other);
                        separation = separation.max((1. - cos * cos).max(0.).sqrt());
                    }
                }
                if separation < 1e-3 {
                    review.push(format!(
                        "insufficient parallax at view {} detection {j}",
                        a.id
                    ));
                    continue;
                }
                sigma *= 2f64.sqrt() / separation;
            }
            used.extend(links);
            if let Some(low) = crown_estimates.iter().copied().reduce(f64::min) {
                if crown_estimates.iter().any(|h| h - low > 3. * sigma) {
                    review.push(format!(
                        "crown height disagreement at view {} detection {j}",
                        a.id
                    ));
                } else {
                    height_m = Some(low);
                }
            }
            // At a repeated height keep the narrower section. A second camera
            // cannot produce a duplicate radial slice of the same stem.
            profile_m.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
            profile_m.dedup_by(|a, b| {
                if (a[0] - b[0]).abs() > 1e-7 {
                    return false;
                }
                b[1] = a[1].min(b[1]);
                true
            });
            let at = fit.apply(local);
            let sigma_m = (sigma * sigma + fit.position_covariance(local).trace()).sqrt();
            if !sigma_m.is_finite() || !at.iter().all(|v| v.is_finite()) {
                return Err("unbounded position uncertainty".into());
            }
            subjects.push(Subject {
                id: subjects.len() as u64 + 1,
                class: d.class.clone(),
                at_m: [at.x, at.y, at.z],
                sigma_m,
                views: cameras,
                profile_m,
                height_m,
                primitives,
            });
        }
    }
    // Recover a stable initial numbering from source primitives. Subsequent
    // captures use the prior tracks, never this ordinal for reassociation.
    subjects.sort_by_key(|s|s.primitives.first().copied());
    let mut claimed = BTreeSet::new();
    for (index,subject) in subjects.iter_mut().enumerate() {
        subject.id=index as u64+1;
        if subject
            .primitives
            .iter()
            .any(|&id| id == 0 || !claimed.insert(id))
        {
            review.push(format!(
                "ambiguous source membership at subject {}",
                subject.id
            ));
        }
    }
    Ok(Reconstruction {
        accuracy,
        subjects,
        review,
    })
}

#[cfg(test)]
mod association_tests {
    use super::*;
    use crate::geist::site::{Study, synthetic_views};

    #[test]
    fn later_depth_resolves_a_repeated_camera_without_inventing_parallax() {
        let registration=Study::default().registration;
        let mut lens=synthetic_views().remove(0);
        let mut depth=lens.clone();
        depth.id=2;
        for d in &mut lens.detections {
            d.depth=None;
        }
        let unsupported=reconstruct(&registration,&[lens.clone()]).unwrap();
        assert!(unsupported.subjects.is_empty() && !unsupported.review.is_empty());
        let matched=reconstruct(&registration,&[lens.clone(),depth.clone()]).unwrap();
        assert!(matched.review.is_empty());
        assert_eq!(matched.subjects.len(),12);
        assert!(matched.subjects.iter().all(|s|s.views==[1,2]));
        depth.detections.reverse();
        let reordered=reconstruct(&registration,&[depth,lens]).unwrap();
        assert_eq!(serde_json::to_value(matched).unwrap(),serde_json::to_value(reordered).unwrap());
    }

    #[test]
    fn a_depth_tie_does_not_allocate_either_copy_as_stock() {
        let registration=Study::default().registration;
        let mut view=synthetic_views().remove(0);
        view.detections.truncate(1);
        let mut second=view.detections[0].clone();
        second.primitives=vec![501];
        view.detections.push(second);
        let result=reconstruct(&registration,&[view]).unwrap();
        assert!(!result.review.is_empty());
        assert!(result.subjects.is_empty());
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Override {
    pub occurrence: u64,
    pub at_m: [f64; 3],
    pub extent_m: [f64; 3],
    pub suppressed: BTreeSet<u64>,
    pub removed: bool,
}

/// Replacement, pick and collision use one record. Reverting it restores all three.
/// Primitive IDs are stable source IDs, never transient GPU addresses.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scenario {
    pin: Capture,
    pub source: Digest,
    pub calibration: u64,
    pub revision: u64,
    replacements: BTreeMap<u64, Override>,
}

impl Scenario {
    pub fn new(pin: &Capture) -> Self {
        Self {
            pin: pin.clone(),
            source: pin.digest,
            calibration: pin.calibration,
            revision: 0,
            replacements: BTreeMap::new(),
        }
    }

    pub fn pinned_to(&self, pin: &Capture) -> bool {
        &self.pin == pin
            && self.source == pin.digest
            && self.calibration == pin.calibration
            && pin.current(pin.calibration, pin.grant, pin.received_ns, u64::MAX)
    }

    pub fn replace(&mut self, pin: &Capture, object: Override) -> Result<(), String> {
        if !self.pinned_to(pin)
            || object.occurrence == 0
            || object.suppressed.is_empty()
            || object.suppressed.contains(&0)
            || object.suppressed.len() > 32_768
            || !object.extent_m.iter().all(|v| v.is_finite() && *v > 0.)
            || !object.at_m.iter().all(|v| v.is_finite())
            || self.replacements.values().any(|prior| {
                prior.occurrence != object.occurrence
                    && !prior.suppressed.is_disjoint(&object.suppressed)
            })
        {
            return Err("stale capture, ambiguous mask or invalid proxy".into());
        }
        self.revision = self.revision.checked_add(1).ok_or("revision overflow")?;
        self.replacements.insert(object.occurrence, object);
        Ok(())
    }

    pub fn undo(&mut self, id: u64) -> Result<(), String> {
        let revision = self.revision.checked_add(1).ok_or("revision overflow")?;
        self.replacements
            .remove(&id)
            .ok_or("unavailable override")?;
        self.revision = revision;
        Ok(())
    }

    pub fn follows_capture(&self, id: u64) -> bool {
        !self.replacements.contains_key(&id)
    }

    pub fn contacts(&self) -> impl Iterator<Item = &Override> {
        self.replacements.values().filter(|r| !r.removed)
    }

    /// Resolve every GPU key through the active cut's source membership, including
    /// coarse fallback. A merged primitive with mixed eligibility requires finer
    /// geometry. Refuse the frame atomically rather than hide a neighbouring tree.
    pub fn mask_frame<'a>(
        &self,
        pin: &Capture,
        frame: &mut SplatFrame,
        members: impl Fn(u32) -> Option<&'a [u64]>,
    ) -> Result<usize, String> {
        if !self.pinned_to(pin) || frame.n as usize != frame.order.len() {
            return Err("mask source changed".into());
        }
        let suppressed: BTreeSet<u64> = self
            .replacements
            .values()
            .flat_map(|r| r.suppressed.iter().copied())
            .collect();
        let mut kept = Vec::with_capacity(frame.order.len());
        for &key in &frame.order {
            let ids = members(key)
                .filter(|ids| !ids.is_empty())
                .ok_or("missing source membership")?;
            let count = ids.iter().filter(|id| suppressed.contains(*id)).count();
            if count == 0 {
                kept.push(key);
            } else if count != ids.len() {
                return Err("mixed primitive needs refinement".into());
            }
        }
        let removed = frame.order.len() - kept.len();
        frame.n = u32::try_from(kept.len()).map_err(|_| "draw list overflow")?;
        frame.order = kept;
        Ok(removed)
    }
}
