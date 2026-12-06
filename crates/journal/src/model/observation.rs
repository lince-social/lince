//! Model once (stage 097; DCV.4, DCV.5; tasks OMD.T01, OMD.T02): a vision model runs once over a
//! bounded window of frames from one camera and gives an observed layer candidate for an explicit
//! target component: image-space regions, and, with a calibration, ground proxies with their
//! uncertainty, coverage, source and capture time. The candidate is adopted through stage 041's
//! delegation desk, checked against the target revision and the camera's calibration
//! generation; its attribution is saved beside the store. No frame is kept.
//!
//! **The camera** ([`Camera`]) has an id, its image size and, once calibrated, a pinhole
//! [`Calibration`]: intrinsics, the pose in the target's frame (DCV.5: with the estimator's pixel
//! residual and the position's standard deviation), and the pixel noise. Each change of
//! calibration is a new generation ([`Camera::recalibrate`]); a candidate made under an older one
//! is refused on adoption ([`NotAdopted::OldGeneration`]).
//!
//! **Frames** ([`Frame`]) carry their clock domain, the start of their exposure, the exposure and
//! the rolling-shutter readout (DCV.4): a region's capture time is the exposure midpoint of the
//! row at its middle. A window holds at most [`MAX_FRAMES`] frames of one camera and clock, in
//! time order; it is dropped after the run, and nothing derived keeps a pixel.
//!
//! **The model** ([`VisionModel`]): [`Blobs`] is the implemented one: the last frame against the
//! first, each with its mean taken out, so that an auto-exposure change of the whole image is not
//! an event (DCV.4's main false-event source); the connected regions that differ by more than a
//! threshold are objects. Tests may use their own [`VisionModel`]; nothing contacts a provider.
//!
//! **Calibrated proxies.** A region's corners are cast as rays onto the target's floor plane
//! (Y = 0 of its frame); the middle is the proxy's position, the corners its footprint. The pixel
//! covariance goes through the ray-to-plane Jacobian (central differences) to a ground ellipse,
//! with the pose's variance added. Coverage is the floor the image corners reach within the
//! target's box; the rest is unknown, not observed absent. A single view gives no height: the
//! proxy's height is unknown and is not presented as measured. Without a calibration the
//! candidate keeps its image-space regions and gives no proxy.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use lince_scene::doc::{Coordinate, Decimal};
use lince_scene::ids::{RevisionId, SlotId};
use lince_scene::model::Text;

use super::chunks::Chunks;
use super::delegation::{Desk, Done, Operation, Refused};
use super::store::ModelStore;
use super::tree::Revision;
use crate::codec::{Codec, Decoded, Reader, Writer};
use crate::frame;
use crate::storage::Storage;

pub mod fixture;

/// The most frames one window holds.
pub const MAX_FRAMES: usize = 8;
/// The largest image, in pixels.
pub const MAX_PIXELS: usize = 1 << 20;
/// The most regions one run gives.
pub const MAX_REGIONS: usize = 64;
/// The largest attribution file read back.
pub const MAX_LAYER_BYTES: usize = 1 << 20;

const MAGIC: [u8; 8] = *b"LINCEOBS";
const FORMAT: u8 = 1;

/// A pinhole camera's intrinsics, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Intrinsics {
    pub fx: f64,
    pub fy: f64,
    pub cx: f64,
    pub cy: f64,
}

/// A camera's calibration in the target's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Calibration {
    pub intrinsics: Intrinsics,
    /// Where the camera stands, in metres of the target's frame.
    pub position: [f64; 3],
    /// The target frame's axes from the camera's (X right, Y down the image, Z forward), by
    /// rows.
    pub rotation: [[f64; 3]; 3],
    /// The pixel noise, one standard deviation.
    pub pixel_sigma: f64,
    /// The pose estimator's position standard deviation, in metres, and its pixel residual.
    pub pose_sigma: f64,
    pub residual_px: f64,
}

impl Calibration {
    fn valid(&self) -> bool {
        let i = self.intrinsics;
        [
            i.fx,
            i.fy,
            i.cx,
            i.cy,
            self.pixel_sigma,
            self.pose_sigma,
            self.residual_px,
        ]
        .iter()
        .chain(self.position.iter())
        .chain(self.rotation.iter().flatten())
        .all(|v| v.is_finite())
            && i.fx > 0.0
            && i.fy > 0.0
            && self.pixel_sigma >= 0.0
            && self.pose_sigma >= 0.0
    }

    /// Where the ray through pixel `(u, v)` meets the floor plane Y = 0, as (X, Z); `None` when it
    /// does not reach it in front of the camera.
    pub fn ground(&self, u: f64, v: f64) -> Option<[f64; 2]> {
        let i = self.intrinsics;
        let camera = [(u - i.cx) / i.fx, (v - i.cy) / i.fy, 1.0];
        let r = self.rotation;
        let d: [f64; 3] = [0, 1, 2]
            .map(|row| r[row][0] * camera[0] + r[row][1] * camera[1] + r[row][2] * camera[2]);
        if d[1].abs() < 1e-12 {
            return None;
        }
        let t = -self.position[1] / d[1];
        if !t.is_finite() || t <= 0.0 {
            return None;
        }
        Some([self.position[0] + t * d[0], self.position[2] + t * d[2]])
    }

    /// The ground covariance (XX, XZ, ZZ) of pixel `(u, v)`: the pixel noise through the
    /// ray-to-plane Jacobian, plus the pose's variance.
    pub fn covariance(&self, u: f64, v: f64) -> Option<[f64; 3]> {
        const H: f64 = 0.5;
        let du = (self.ground(u + H, v)?, self.ground(u - H, v)?);
        let dv = (self.ground(u, v + H)?, self.ground(u, v - H)?);
        let j = [
            [
                (du.0[0] - du.1[0]) / (2.0 * H),
                (dv.0[0] - dv.1[0]) / (2.0 * H),
            ],
            [
                (du.0[1] - du.1[1]) / (2.0 * H),
                (dv.0[1] - dv.1[1]) / (2.0 * H),
            ],
        ];
        let s = self.pixel_sigma * self.pixel_sigma;
        let p = self.pose_sigma * self.pose_sigma;
        Some([
            s * (j[0][0] * j[0][0] + j[0][1] * j[0][1]) + p,
            s * (j[0][0] * j[1][0] + j[0][1] * j[1][1]),
            s * (j[1][0] * j[1][0] + j[1][1] * j[1][1]) + p,
        ])
    }
}

/// The semi-axes of the one-sigma ellipse of a 2×2 covariance (XX, XZ, ZZ), larger first, and
/// the angle of the larger from X, in radians.
pub fn ellipse(c: [f64; 3]) -> ([f64; 2], f64) {
    let mean = (c[0] + c[2]) / 2.0;
    let spread = (((c[0] - c[2]) / 2.0).powi(2) + c[1] * c[1]).sqrt();
    let major = (mean + spread).max(0.0).sqrt();
    let minor = (mean - spread).max(0.0).sqrt();
    let angle = 0.5 * (2.0 * c[1]).atan2(c[0] - c[2]);
    ([major, minor], angle)
}

/// A camera: its image size and, once calibrated, its calibration and generation.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub id: Text,
    pub width: u32,
    pub height: u32,
    calibration: Option<Calibration>,
    generation: u64,
}

impl Camera {
    /// An uncalibrated camera, generation 0.
    pub fn new(id: &str, width: u32, height: u32) -> Camera {
        Camera {
            id: Text::from(id),
            width,
            height,
            calibration: None,
            generation: 0,
        }
    }

    pub fn calibration(&self) -> Option<&Calibration> {
        self.calibration.as_ref()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Sets or clears the calibration: a new generation. Refused when the calibration is not
    /// finite and positive where it must be.
    pub fn recalibrate(&mut self, calibration: Option<Calibration>) -> Result<u64, Failed> {
        if calibration.is_some_and(|c| !c.valid()) {
            return Err(Failed::Invalid("the calibration is not valid"));
        }
        self.calibration = calibration;
        self.generation = self.generation.saturating_add(1);
        Ok(self.generation)
    }

    fn pixels(&self) -> usize {
        usize::try_from(u64::from(self.width) * u64::from(self.height)).unwrap_or(usize::MAX)
    }
}

/// One frame of luma: volatile, never saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub camera: Text,
    /// The clock its times are on.
    pub domain: Text,
    /// When its exposure started, its exposure, and its rolling-shutter readout from the first
    /// row to the last, in microseconds.
    pub at_us: u64,
    pub exposure_us: u64,
    pub readout_us: u64,
    /// One byte a pixel, by rows.
    pub luma: Vec<u8>,
}

impl Frame {
    /// When the row `row` of an image `height` rows tall was at the middle of its exposure.
    pub fn captured(&self, row: f64, height: u32) -> u64 {
        let height = u64::from(height.max(1));
        let row = if row.is_finite() && row > 0.0 {
            (row as u64).min(height)
        } else {
            0
        };
        let readout = self
            .readout_us
            .checked_mul(row)
            .map_or(u64::MAX, |r| r / height);
        self.at_us
            .saturating_add(self.exposure_us / 2)
            .saturating_add(readout)
    }
}

/// What a vision model says of itself.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelInfo {
    pub name: Text,
    pub version: Text,
}

/// A region a model found, in pixels of the frame it was seen in.
#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    pub label: Text,
    pub lo: [f64; 2],
    pub hi: [f64; 2],
    pub confidence: f64,
    /// The frame of the window it was seen in.
    pub frame: usize,
}

/// A vision model run over a window.
pub trait VisionModel {
    fn info(&self) -> ModelInfo;
    fn detect(&mut self, camera: &Camera, frames: &[Frame]) -> Result<Vec<Detection>, Text>;
}

/// The implemented model: the regions of the last frame that differ from the first, each frame
/// with its mean taken out, by more than `threshold` levels of luma, of at least `min_pixels`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blobs {
    pub threshold: f64,
    pub min_pixels: usize,
}

impl Blobs {
    pub const DEFAULT: Blobs = Blobs {
        threshold: 40.0,
        min_pixels: 4,
    };
}

fn mean(luma: &[u8]) -> f64 {
    if luma.is_empty() {
        return 0.0;
    }
    luma.iter().map(|v| f64::from(*v)).sum::<f64>() / luma.len() as f64
}

impl VisionModel for Blobs {
    fn info(&self) -> ModelInfo {
        ModelInfo {
            name: Text::from("difference blobs"),
            version: Text::from("1"),
        }
    }

    fn detect(&mut self, camera: &Camera, frames: &[Frame]) -> Result<Vec<Detection>, Text> {
        let (Some(first), Some(last)) = (frames.first(), frames.last()) else {
            return Err(Text::from("the window is empty"));
        };
        let (w, h) = (camera.width as usize, camera.height as usize);
        if frames.len() < 2 {
            return Err(Text::from("a difference needs two frames"));
        }
        let pixels = w.saturating_mul(h);
        if first.luma.len() != pixels || last.luma.len() != pixels {
            return Err(Text::from("a frame is not the camera's size"));
        }
        let (m0, m1) = (mean(&first.luma), mean(&last.luma));
        let mut changed: Vec<bool> = first
            .luma
            .iter()
            .zip(&last.luma)
            .map(|(a, b)| ((f64::from(*b) - m1) - (f64::from(*a) - m0)).abs() > self.threshold)
            .collect();
        let mut out = Vec::new();
        let mut next = 0;
        while next < changed.len() {
            let start = next;
            next += 1;
            if !changed[start] {
                continue;
            }
            changed[start] = false;
            let mut stack = vec![start];
            let (mut lo, mut hi) = ([usize::MAX; 2], [0usize; 2]);
            let mut count = 0usize;
            while let Some(i) = stack.pop() {
                let (x, y) = (i % w, i / w);
                count = count.saturating_add(1);
                lo = [lo[0].min(x), lo[1].min(y)];
                hi = [hi[0].max(x), hi[1].max(y)];
                let mut near = Vec::with_capacity(4);
                if x > 0 {
                    near.push(i - 1);
                }
                if x + 1 < w {
                    near.push(i + 1);
                }
                if y > 0 {
                    near.push(i - w);
                }
                if y + 1 < h {
                    near.push(i + w);
                }
                for n in near {
                    if changed[n] {
                        changed[n] = false;
                        stack.push(n);
                    }
                }
            }
            if count < self.min_pixels {
                continue;
            }
            if out.len() >= MAX_REGIONS {
                return Err(Text::from("more regions changed than a run gives"));
            }
            let area = (hi[0] + 1 - lo[0]) * (hi[1] + 1 - lo[1]);
            out.push(Detection {
                label: Text::from("object"),
                lo: [lo[0] as f64, lo[1] as f64],
                hi: [(hi[0] + 1) as f64, (hi[1] + 1) as f64],
                confidence: count as f64 / area.max(1) as f64,
                frame: frames.len() - 1,
            });
        }
        Ok(out)
    }
}

/// A region of the candidate, in image space.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub label: Text,
    pub lo: [f64; 2],
    pub hi: [f64; 2],
    pub confidence: f64,
    /// The exposure midpoint of its middle row, on the window's clock.
    pub captured_us: u64,
}

/// A calibrated ground proxy of a region, in the target's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Proxy {
    pub label: Text,
    /// Its footprint's middle on the floor, typed to the millimetre.
    pub at: [Coordinate; 3],
    /// Its footprint along X and Z, in metres; a single view gives no height.
    pub footprint: [f64; 2],
    /// The one-sigma ground ellipse: semi-axes, larger first, and the angle of the larger.
    pub sigma: [f64; 2],
    pub angle: f64,
    pub captured_us: u64,
    pub confidence: f64,
}

/// The floor the view reaches within the target's box, and the share of the box it does not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coverage {
    pub lo: [f64; 2],
    pub hi: [f64; 2],
    pub unknown: f64,
}

/// What is asked of a run: the target component, its floor box (lowest and highest X and Z in
/// its frame), the camera and the window.
#[derive(Clone, Copy, Debug)]
pub struct Task<'a> {
    pub target: SlotId,
    pub floor: [[f64; 2]; 2],
    pub camera: &'a Camera,
    pub window: &'a [Frame],
}

/// An observed layer candidate.
#[derive(Clone, Debug, PartialEq)]
pub struct Observed {
    pub target: SlotId,
    /// The store revision and log position it was made from.
    pub revision: Revision,
    pub seen: u64,
    pub camera: Text,
    pub domain: Text,
    /// The first and last exposure starts of the window, and its frames.
    pub window: [u64; 2],
    pub frames: usize,
    pub model: ModelInfo,
    /// The calibration generation it was made under; `None`: image space only.
    pub calibration: Option<u64>,
    pub regions: Vec<Region>,
    pub proxies: Vec<Proxy>,
    pub coverage: Option<Coverage>,
}

/// Why no candidate was made.
#[derive(Clone, Debug, PartialEq)]
pub enum Failed {
    NoModel,
    Invalid(&'static str),
    Model(Text),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failed::NoModel => f.write_str("no vision model is connected"),
            Failed::Invalid(why) => f.write_str(why),
            Failed::Model(why) => write!(f, "the model gave nothing: {why}"),
        }
    }
}

impl std::error::Error for Failed {}

/// Checks the window: one to [`MAX_FRAMES`] frames of the camera, on one clock, in time order,
/// each the camera's size.
fn check(task: &Task<'_>) -> Result<(), Failed> {
    let camera = task.camera;
    let pixels = camera.pixels();
    if pixels == 0 || pixels > MAX_PIXELS {
        return Err(Failed::Invalid("the camera's image size is not supported"));
    }
    let window = task.window;
    if window.is_empty() || window.len() > MAX_FRAMES {
        return Err(Failed::Invalid("a window holds 1 to 8 frames"));
    }
    if window
        .iter()
        .any(|f| f.camera != camera.id || f.luma.len() != pixels || f.domain.is_empty())
    {
        return Err(Failed::Invalid(
            "every frame of a window is of its camera and size",
        ));
    }
    if window
        .windows(2)
        .any(|p| p[0].domain != p[1].domain || p[0].at_us >= p[1].at_us)
    {
        return Err(Failed::Invalid(
            "a window's frames are on one clock, in time order",
        ));
    }
    let [lo, hi] = task.floor;
    let boxed = lo[0] < hi[0] && lo[1] < hi[1];
    if !boxed || lo.iter().chain(hi.iter()).any(|v| !v.is_finite()) {
        return Err(Failed::Invalid("the target's floor is not a box"));
    }
    Ok(())
}

/// `v` metres to the nearest millimetre, typed.
fn mm(v: f64) -> Coordinate {
    Coordinate::typed(Decimal {
        mantissa: (v * 1_000.0).round() as i128,
        scale: 3,
    })
}

/// Runs `model` once over the task's window and makes the observed layer candidate for its
/// target. The window is the caller's to drop: nothing in the candidate holds a pixel.
pub fn model_once<S: Storage, C: Chunks>(
    store: &ModelStore<S, C>,
    model: Option<&mut dyn VisionModel>,
    task: &Task<'_>,
) -> Result<Observed, Failed> {
    let model = model.ok_or(Failed::NoModel)?;
    if !store.document().placements.contains_key(&task.target) {
        return Err(Failed::Invalid("the target is not in the document"));
    }
    check(task)?;
    let camera = task.camera;
    let detections = model.detect(camera, task.window).map_err(Failed::Model)?;
    if detections.len() > MAX_REGIONS {
        return Err(Failed::Model(Text::from("too many regions")));
    }
    let mut regions = Vec::new();
    let mut proxies = Vec::new();
    for d in &detections {
        let frame = task
            .window
            .get(d.frame)
            .ok_or_else(|| Failed::Model(Text::from("a region names no frame")))?;
        let middle = [(d.lo[0] + d.hi[0]) / 2.0, (d.lo[1] + d.hi[1]) / 2.0];
        let captured_us = frame.captured(middle[1], camera.height);
        regions.push(Region {
            label: d.label.clone(),
            lo: d.lo,
            hi: d.hi,
            confidence: d.confidence,
            captured_us,
        });
        let Some(c) = camera.calibration() else {
            continue;
        };
        let corners = [
            c.ground(d.lo[0], d.lo[1]),
            c.ground(d.hi[0], d.lo[1]),
            c.ground(d.lo[0], d.hi[1]),
            c.ground(d.hi[0], d.hi[1]),
        ];
        let (Some(at), Some(cov)) = (
            c.ground(middle[0], middle[1]),
            c.covariance(middle[0], middle[1]),
        ) else {
            continue;
        };
        let Some(corners) = corners.into_iter().collect::<Option<Vec<_>>>() else {
            continue;
        };
        let span = |axis: usize| {
            let (lo, hi) = corners.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
                (lo.min(p[axis]), hi.max(p[axis]))
            });
            hi - lo
        };
        let (sigma, angle) = ellipse(cov);
        proxies.push(Proxy {
            label: d.label.clone(),
            at: [mm(at[0]), mm(0.0), mm(at[1])],
            footprint: [span(0), span(1)],
            sigma,
            angle,
            captured_us,
            confidence: d.confidence,
        });
    }
    let coverage = camera
        .calibration()
        .map(|c| coverage(c, camera, task.floor));
    let first = task.window.first().map_or(0, |f| f.at_us);
    let last = task.window.last().map_or(0, |f| f.at_us);
    Ok(Observed {
        target: task.target,
        revision: store.revision(),
        seen: store.seen(),
        camera: camera.id.clone(),
        domain: task
            .window
            .first()
            .map_or_else(|| Text::from(""), |f| f.domain.clone()),
        window: [first, last],
        frames: task.window.len(),
        model: model.info(),
        calibration: camera.calibration().map(|_| camera.generation()),
        regions,
        proxies,
        coverage,
    })
}

/// The floor the image's corners reach, as a box, within `floor`, and the share of `floor`
/// outside it. Corners whose rays miss the floor leave the coverage empty.
fn coverage(c: &Calibration, camera: &Camera, floor: [[f64; 2]; 2]) -> Coverage {
    let (w, h) = (f64::from(camera.width), f64::from(camera.height));
    let corners: Option<Vec<[f64; 2]>> = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)]
        .into_iter()
        .map(|(u, v)| c.ground(u, v))
        .collect();
    let [flo, fhi] = floor;
    let area = (fhi[0] - flo[0]) * (fhi[1] - flo[1]);
    let Some(corners) = corners else {
        return Coverage {
            lo: flo,
            hi: flo,
            unknown: 1.0,
        };
    };
    let lo = [0, 1].map(|axis| {
        corners
            .iter()
            .map(|p| p[axis])
            .fold(f64::MAX, f64::min)
            .max(flo[axis])
    });
    let hi = [0, 1].map(|axis| {
        corners
            .iter()
            .map(|p| p[axis])
            .fold(f64::MIN, f64::max)
            .min(fhi[axis])
    });
    let seen = (hi[0] - lo[0]).max(0.0) * (hi[1] - lo[1]).max(0.0);
    Coverage {
        lo,
        hi,
        unknown: (1.0 - seen / area).clamp(0.0, 1.0),
    }
}

/// An observed layer adopted: the slot of each proxy, the receipts, and the attribution saved
/// beside the store.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub observed: Observed,
    pub slots: Vec<SlotId>,
    pub receipts: Vec<Done>,
}

/// Why a candidate was not adopted.
#[derive(Debug)]
pub enum NotAdopted {
    /// It has image-space regions only: spatial output needs a calibration.
    ImageOnly,
    /// The camera was calibrated again since it was made.
    OldGeneration { made: u64, now: u64 },
    /// The document changed since it was made.
    Stale,
    /// The delegation has fewer edits left than the candidate has proxies.
    Budget,
    /// The desk refused a proxy; the proxies before it were adopted.
    Refused(Refused),
}

impl std::fmt::Display for NotAdopted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotAdopted::ImageOnly => {
                f.write_str("the candidate is image space only: spatial output needs a calibration")
            }
            NotAdopted::OldGeneration { made, now } => write!(
                f,
                "it was made under calibration generation {made}; the camera is at {now}"
            ),
            NotAdopted::Stale => f.write_str("the document changed since it was made"),
            NotAdopted::Budget => f.write_str("the delegation has too few edits left"),
            NotAdopted::Refused(why) => write!(f, "a proxy was refused: {why}"),
        }
    }
}

impl std::error::Error for NotAdopted {}

impl Observed {
    /// Adopts the candidate's proxies as placements of `proxy` in the target's frame, through
    /// the furnishing delegation `delegation` of `desk`, while the document is the revision it
    /// was made from and `camera` is at the calibration generation it was made under.
    pub fn adopt<S: Storage, C: Chunks>(
        &self,
        desk: &mut Desk,
        store: &mut ModelStore<S, C>,
        delegation: &str,
        camera: &Camera,
        proxy: RevisionId,
    ) -> Result<Layer, NotAdopted> {
        let Some(made) = self.calibration else {
            return Err(NotAdopted::ImageOnly);
        };
        if camera.id != self.camera || camera.generation() != made {
            return Err(NotAdopted::OldGeneration {
                made,
                now: camera.generation(),
            });
        }
        if store.revision() != self.revision {
            return Err(NotAdopted::Stale);
        }
        let left = desk.delegation(delegation).map_or(0, |d| d.left());
        if usize::try_from(left).unwrap_or(0) < self.proxies.len() {
            return Err(NotAdopted::Budget);
        }
        let mut layer = Layer {
            observed: self.clone(),
            slots: Vec::new(),
            receipts: Vec::new(),
        };
        for p in &self.proxies {
            let brief = format!("observed {} from {}", p.label, self.camera);
            let ask = desk
                .queue(&*store, delegation, &brief, None)
                .map_err(NotAdopted::Refused)?;
            let operation = Operation::Place {
                asset: proxy,
                parent: Some(self.target),
                at: p.at,
            };
            let done = desk
                .answer(store, &ask.request, &operation)
                .map_err(NotAdopted::Refused)?;
            layer.slots.extend(done.created.first().copied());
            layer.receipts.push(done);
        }
        Ok(layer)
    }
}

impl Codec for ModelInfo {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.name);
        w.text(&self.version);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(ModelInfo {
            name: r.text()?,
            version: r.text()?,
        })
    }
}

impl Codec for Region {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.label);
        for v in self.lo.iter().chain(self.hi.iter()) {
            w.f64(*v);
        }
        w.f64(self.confidence);
        w.var(self.captured_us);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Region {
            label: r.text()?,
            lo: [r.f64()?, r.f64()?],
            hi: [r.f64()?, r.f64()?],
            confidence: r.f64()?,
            captured_us: r.var()?,
        })
    }
}

impl Codec for Proxy {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.label);
        for c in &self.at {
            c.put(w);
        }
        for v in self
            .footprint
            .iter()
            .chain(self.sigma.iter())
            .chain(std::iter::once(&self.angle))
        {
            w.f64(*v);
        }
        w.var(self.captured_us);
        w.f64(self.confidence);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Proxy {
            label: r.text()?,
            at: [r.get()?, r.get()?, r.get()?],
            footprint: [r.f64()?, r.f64()?],
            sigma: [r.f64()?, r.f64()?],
            angle: r.f64()?,
            captured_us: r.var()?,
            confidence: r.f64()?,
        })
    }
}

impl Codec for Coverage {
    fn put(&self, w: &mut Writer<'_>) {
        for v in self.lo.iter().chain(self.hi.iter()) {
            w.f64(*v);
        }
        w.f64(self.unknown);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Coverage {
            lo: [r.f64()?, r.f64()?],
            hi: [r.f64()?, r.f64()?],
            unknown: r.f64()?,
        })
    }
}

impl Codec for Observed {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.target);
        super::codec::put_hash(w, &self.revision.0);
        w.var(self.seen);
        w.text(&self.camera);
        w.text(&self.domain);
        w.var(self.window[0]);
        w.var(self.window[1]);
        w.var(u64::try_from(self.frames).unwrap_or(u64::MAX));
        self.model.put(w);
        w.put(&self.calibration.map(Generation));
        w.put(&self.regions);
        w.put(&self.proxies);
        w.put(&self.coverage);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Observed {
            target: r.get()?,
            revision: Revision(super::codec::get_hash(r)?),
            seen: r.var()?,
            camera: r.text()?,
            domain: r.text()?,
            window: [r.var()?, r.var()?],
            frames: usize::try_from(r.var()?).unwrap_or(usize::MAX),
            model: r.get()?,
            calibration: r.get::<Option<Generation>>()?.map(|g| g.0),
            regions: r.get()?,
            proxies: r.get()?,
            coverage: r.get()?,
        })
    }
}

/// A calibration generation, as the attribution file writes it.
struct Generation(u64);

impl Codec for Generation {
    fn put(&self, w: &mut Writer<'_>) {
        w.var(self.0);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Generation(r.var()?))
    }
}

impl Layer {
    fn encode(&self) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.push(FORMAT);
        let mut w = Writer { buf: &mut bytes };
        self.observed.put(&mut w);
        w.put(&self.slots);
        w.put(&self.receipts);
        let crc = frame::crc32c(&[&bytes]);
        bytes.extend_from_slice(&crc.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Result<Layer, String> {
        if bytes.len() > MAX_LAYER_BYTES {
            return Err("it is larger than an attribution file may be".into());
        }
        if bytes.len() < MAGIC.len() + 1 + 4 || bytes[..MAGIC.len()] != MAGIC {
            return Err("it is not an observed layer's attribution".into());
        }
        let (body, crc) = bytes.split_at(bytes.len() - 4);
        let crc = u32::from_le_bytes(crc.try_into().map_err(|_| "its checksum is cut short")?);
        if frame::crc32c(&[body]) != crc {
            return Err("its checksum does not match".into());
        }
        if body[MAGIC.len()] != FORMAT {
            return Err(format!("its format {} is unknown", body[MAGIC.len()]));
        }
        let mut r = Reader::new(&body[MAGIC.len() + 1..]);
        let read = (|| -> Decoded<Layer> {
            let observed = r.get()?;
            let slots = r.get()?;
            let receipts = r.get()?;
            r.finish()?;
            Ok(Layer {
                observed,
                slots,
                receipts,
            })
        })();
        read.map_err(|e| e.to_string())
    }

    /// Writes the attribution to `path` whole: a temporary file beside it, synced, then
    /// renamed over it. It holds derived data and identities only, never a frame.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let bytes = self.encode();
        let tmp = path.with_extension("layer-tmp");
        {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        fs::rename(&tmp, path)
    }

    /// Reads the attribution saved at `path`.
    pub fn open(path: &Path) -> io::Result<Layer> {
        let bytes = fs::read(path)?;
        Layer::decode(&bytes).map_err(|why| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the observed layer could not be read: {why}"),
            )
        })
    }
}

#[cfg(test)]
mod tests;
