//! Camera feeds attached to places (Workspace stage 094: CFE.T01 to CFE.T04, CV.R01 to CV.R04,
//! DCV.1, DCV.4, DCV.5 and DCV.8).
//!
//! ```text
//!  a provider (the ESP camera's wire, an in-process plugin producer)
//!      │  Encoded frames: epoch, sequence, capture time, encoding, bytes (bounded)
//!      ▼
//!  Feeds::pump ── duplicates, late frames, oversize and malformed input counted and dropped
//!      │          the newest admissible frame of the turn only
//!      ▼
//!  a Decoder (the video path; [`decode`]) ── a Surface in the bounded shared Pool, by lease
//!      │
//!      ▼
//!  the transient preview: FrameMeta (source, view, generation, sequence, size, capture time,
//!  pose and calibration revisions) + a Lease, handed to every viewer allowed pixels
//! ```
//!
//! What is saved is the [`Descriptor`] alone ([`Descriptor::encode`]): identity, binding to a
//! place, pose relative to the place's frame, image and optical metadata with their four states
//! ([`Known`]: absent, unknown, estimated, calibrated) and the clock's quality. The transport
//! (endpoint and credential reference) is kept beside it and never in it, so rotating a URL does
//! not change the camera. No frame, encoded or decoded, is ever written: surfaces live in a pool
//! of a fixed number of slots, and a frame no one holds is overwritten.
//!
//! Registering a source starts nothing: the acquisition opens with the first viewer allowed
//! pixels and closes with the last one ([`Feeds::grant`], [`Feeds::revoke`]). Every viewer of a
//! source shares one acquisition and one decoded surface a frame.
//!
//! [`observation`] carries each frame out of here as an observation of a sensor *occurrence*,
//! with its installation, calibration revision, capture time mapped into this process's clock
//! with its bounds, sequence and validity interval, beside temperature, airflow and inertial
//! readings on the same path ([`Feeds::observe`], Ailuros 16).

pub mod calibrate;
pub mod decode;
pub mod fixture;
pub mod ingress;
pub mod model;
pub mod observation;
pub mod recording;
#[cfg(test)]
mod tests;
pub mod vision;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use decode::{DecodeError, DecodePath, Decoder, Lease, Pool};
use ingress::{Encoded, Provider};

/// The version of the descriptor's byte form.
pub const VERSION: u16 = 1;
/// The longest text a descriptor holds, in bytes.
pub const MAX_TEXT: usize = 256;
/// The most pixels a feed's frame may have (3840 × 2160).
pub const MAX_PIXELS: u64 = 8_294_400;
/// The most bytes an encoded frame may have (the ESP wire's own limit).
pub const MAX_ENCODED: usize = ingress::MAX_DATA;
/// How long a live source may go without a frame before it is stalled.
pub const STALL_NS: u64 = 2_000_000_000;
/// The highest frame rate a descriptor may declare, in frames a second.
pub const MAX_RATE: u32 = 240;

/// A value of a camera's metadata in one of its four states (DCV.8).
#[derive(Clone, Debug, PartialEq)]
pub enum Known<T> {
    /// Not supplied and not applicable to this camera.
    Absent,
    /// Applicable, and nobody knows it.
    Unknown,
    /// Estimated (by the pose estimator, from a label, from the first frames).
    Estimated(T),
    /// Measured by a calibration.
    Calibrated(T),
}

impl<T> Known<T> {
    /// The value, estimated or calibrated.
    pub fn value(&self) -> Option<&T> {
        match self {
            Known::Estimated(v) | Known::Calibrated(v) => Some(v),
            Known::Absent | Known::Unknown => None,
        }
    }

    /// The state in a word.
    pub fn state(&self) -> &'static str {
        match self {
            Known::Absent => "absent",
            Known::Unknown => "unknown",
            Known::Estimated(_) => "estimated",
            Known::Calibrated(_) => "calibrated",
        }
    }

    fn tag(&self) -> u8 {
        match self {
            Known::Absent => 0,
            Known::Unknown => 1,
            Known::Estimated(_) => 2,
            Known::Calibrated(_) => 3,
        }
    }
}

/// A camera's stable identity: it outlasts endpoints, credentials and descriptor revisions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceId(pub u64);

/// A rigid pose in metres and a unit quaternion `[x, y, z, w]`, relative to a named frame. The
/// optical convention ([`CONVENTION`]): the camera looks along +Z, +X is the image's right and
/// +Y its down; right-handed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub at: [f64; 3],
    pub rotation: [f64; 4],
}

/// The optical axes and units every descriptor uses, in words.
pub const CONVENTION: &str =
    "metres; optical +Z forward, +X right, +Y down; right-handed; world +Z up";

impl Pose {
    pub const IDENTITY: Pose = Pose {
        at: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
    };

    /// The pose of a frame posed `child` in this one, in this one's parent frame.
    pub fn compose(&self, child: &Pose) -> Pose {
        let turned = model::rotate(self.rotation, child.at);
        Pose {
            at: [
                self.at[0] + turned[0],
                self.at[1] + turned[1],
                self.at[2] + turned[2],
            ],
            rotation: model::normalized(model::multiply(self.rotation, child.rotation)),
        }
    }

    /// Finite, with a unit rotation.
    pub fn valid(&self) -> bool {
        let n: f64 = self.rotation.iter().map(|v| v * v).sum();
        self.at
            .iter()
            .chain(self.rotation.iter())
            .all(|v| v.is_finite())
            && (n - 1.0).abs() < 1e-6
    }
}

/// A camera pose with its quality (DCV.5): the estimator's reprojection residual and the pose's
/// covariance, row-major 6 × 6 over x, y, z (m²) and the three rotation angles (rad²).
#[derive(Clone, Debug, PartialEq)]
pub struct PoseEstimate {
    pub pose: Pose,
    pub residual_px: f64,
    pub covariance: [f64; 36],
}

impl PoseEstimate {
    /// A pose with an isotropic position deviation `metres` and angle deviation `radians`.
    pub fn isotropic(pose: Pose, residual_px: f64, metres: f64, radians: f64) -> PoseEstimate {
        let mut covariance = [0.0; 36];
        for i in 0..3 {
            covariance[i * 7] = metres * metres;
            covariance[(i + 3) * 7] = radians * radians;
        }
        PoseEstimate {
            pose,
            residual_px,
            covariance,
        }
    }
}

/// What a camera is attached to (CV.R02 "Identity and target").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    /// The place (a placement of the place's document).
    pub place: u64,
    /// A component of the place, when the camera is attached to one.
    pub component: Option<u64>,
    /// The frame its pose is written in.
    pub frame: String,
}

/// Whether the camera moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Static,
    Moving,
    /// Pan, tilt and zoom: the pose and the intrinsics change with the head.
    Ptz,
}

/// How frames are encoded on the way in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Encoding {
    /// Still JPEG pictures (the ESP camera's frames).
    Jpeg,
    /// An H.264 elementary stream.
    H264,
    /// The deterministic synthetic codec of the tests and the Laboratory ([`decode::Synthetic`]).
    Synthetic,
}

impl Encoding {
    /// The content type the wire names it by.
    pub fn mime(self) -> &'static str {
        match self {
            Encoding::Jpeg => "image/jpeg",
            Encoding::H264 => "video/h264",
            Encoding::Synthetic => decode::SYNTHETIC_MIME,
        }
    }

    /// The encoding of a content type.
    pub fn from_mime(mime: &str) -> Option<Encoding> {
        [Encoding::Jpeg, Encoding::H264, Encoding::Synthetic]
            .into_iter()
            .find(|e| e.mime() == mime)
    }

    fn tag(self) -> u8 {
        match self {
            Encoding::Jpeg => 0,
            Encoding::H264 => 1,
            Encoding::Synthetic => 2,
        }
    }

    fn from_tag(tag: u8) -> Option<Encoding> {
        match tag {
            0 => Some(Encoding::Jpeg),
            1 => Some(Encoding::H264),
            2 => Some(Encoding::Synthetic),
            _ => None,
        }
    }
}

/// The picture a camera advertises and the one it actually delivers (CV.R02 "Image").
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub advertised: [u32; 2],
    /// The size of the frames that actually came; `None` before the first.
    pub delivered: Option<[u32; 2]>,
    pub encoding: Encoding,
    /// Still pictures on request rather than a stream.
    pub still: bool,
    /// Frames a second.
    pub rate: Known<u32>,
}

/// Pinhole intrinsics at the resolution they were measured at, with two radial distortion terms.
#[derive(Clone, Debug, PartialEq)]
pub struct Intrinsics {
    /// Focal lengths in pixels.
    pub focal: [f64; 2],
    /// The principal point in pixels.
    pub centre: [f64; 2],
    /// The resolution they hold for.
    pub at: [u32; 2],
    /// k1, k2.
    pub distortion: [f64; 2],
}

/// The rolling shutter (DCV.4): the time between the starts of two rows, and the exposure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shutter {
    pub line_ns: u32,
    pub exposure_ns: u32,
}

/// The clock frames are stamped on and how well it is known.
#[derive(Clone, Debug, PartialEq)]
pub struct Clock {
    /// Frames from two domains are not compared.
    pub domain: String,
    pub uncertainty_ns: Known<u64>,
}

/// A camera as saved (CV.R01 to CV.R03): no endpoint, no credential, no frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Descriptor {
    pub source: SourceId,
    /// The provider, namespaced: `ailuros.wire`, `plugin:<name>`.
    pub provider: String,
    /// The camera's name at its provider.
    pub camera: String,
    pub view: u32,
    /// Counts accepted changes of the metadata below.
    pub revision: u32,
    pub binding: Binding,
    /// The camera's pose in [`Binding::frame`].
    pub pose: Known<PoseEstimate>,
    pub motion: Motion,
    pub image: Image,
    pub intrinsics: Known<Intrinsics>,
    pub shutter: Known<Shutter>,
    pub clock: Clock,
}

/// Where a camera is reached: kept beside its descriptor, never saved in it.
#[derive(Clone, PartialEq, Eq)]
pub struct Transport {
    pub endpoint: String,
    /// The name of a credential in the owner's credential store; never the secret.
    pub credential: Option<String>,
}

impl std::fmt::Debug for Transport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transport")
            .field("endpoint", &self.endpoint)
            .field(
                "credential",
                &self.credential.as_ref().map(|_| "(a reference)"),
            )
            .finish()
    }
}

/// Why a feed operation was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeedError {
    Invalid(String),
    NoSource(SourceId),
    Duplicate(SourceId),
    /// No decoder off a pipe takes this encoding.
    NoDecoder(Encoding),
    /// The viewer may not see this source's pixels (or anything of it).
    Denied,
    Provider(String),
}

impl std::fmt::Display for FeedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FeedError::Invalid(why) => write!(f, "invalid camera descriptor: {why}"),
            FeedError::NoSource(s) => write!(f, "no camera {}", s.0),
            FeedError::Duplicate(s) => write!(f, "camera {} is attached already", s.0),
            FeedError::NoDecoder(e) => write!(
                f,
                "no decoder on the video path takes {}; a decoder behind a pipe is refused",
                e.mime()
            ),
            FeedError::Denied => f.write_str("not permitted"),
            FeedError::Provider(why) => write!(f, "provider: {why}"),
        }
    }
}

fn text_ok(t: &str) -> bool {
    t.len() <= MAX_TEXT && !t.chars().any(char::is_control)
}

fn size_ok(size: [u32; 2]) -> bool {
    size[0] > 0 && size[1] > 0 && u64::from(size[0]) * u64::from(size[1]) <= MAX_PIXELS
}

impl Descriptor {
    /// Checks the metadata (CV.R02): texts, sizes, rates, poses and intrinsics.
    pub fn validate(&self) -> Result<(), FeedError> {
        let bad = |why: &str| Err(FeedError::Invalid(why.to_string()));
        if self.provider.is_empty() || !text_ok(&self.provider) || !text_ok(&self.camera) {
            return bad("names must be plain text of at most 256 bytes");
        }
        if !text_ok(&self.binding.frame) || !text_ok(&self.clock.domain) {
            return bad("frame and clock names must be plain text of at most 256 bytes");
        }
        if !size_ok(self.image.advertised) || self.image.delivered.is_some_and(|s| !size_ok(s)) {
            return bad("image sizes must be positive and at most 3840 × 2160");
        }
        if self
            .image
            .rate
            .value()
            .is_some_and(|r| *r == 0 || *r > MAX_RATE)
        {
            return bad("the frame rate must be between 1 and 240 a second");
        }
        if let Some(p) = self.pose.value() {
            if !p.pose.valid()
                || !p.residual_px.is_finite()
                || p.residual_px < 0.0
                || p.covariance.iter().any(|v| !v.is_finite())
                || (0..6).any(|i| p.covariance[i * 7] < 0.0)
            {
                return bad(
                    "the pose must be finite, its rotation a unit quaternion, its covariance non-negative",
                );
            }
        }
        if let Some(k) = self.intrinsics.value() {
            let finite = k
                .focal
                .iter()
                .chain(k.centre.iter())
                .chain(k.distortion.iter())
                .all(|v| v.is_finite());
            if !finite || k.focal.iter().any(|f| *f <= 0.0) || !size_ok(k.at) {
                return bad("intrinsics need positive focal lengths at a valid resolution");
            }
        }
        Ok(())
    }

    /// The intrinsics for the delivered picture (CV.R02 "Frame preprocessing"): the measured ones
    /// scaled from their resolution to the delivered one.
    pub fn delivered_intrinsics(&self) -> Option<Intrinsics> {
        let size = self.image.delivered.unwrap_or(self.image.advertised);
        self.intrinsics.value().map(|k| k.scaled_to(size))
    }

    /// The descriptor's byte form, versioned. The transport is not part of it.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::new());
        w.u16(VERSION);
        w.u64(self.source.0);
        w.text(&self.provider);
        w.text(&self.camera);
        w.u32(self.view);
        w.u32(self.revision);
        w.u64(self.binding.place);
        match self.binding.component {
            Some(c) => {
                w.u8(1);
                w.u64(c);
            }
            None => w.u8(0),
        }
        w.text(&self.binding.frame);
        w.known(&self.pose, |w, p| {
            w.pose(&p.pose);
            w.f64(p.residual_px);
            for v in p.covariance {
                w.f64(v);
            }
        });
        w.u8(match self.motion {
            Motion::Static => 0,
            Motion::Moving => 1,
            Motion::Ptz => 2,
        });
        w.size(self.image.advertised);
        match self.image.delivered {
            Some(s) => {
                w.u8(1);
                w.size(s);
            }
            None => w.u8(0),
        }
        w.u8(self.image.encoding.tag());
        w.u8(u8::from(self.image.still));
        w.known(&self.image.rate, |w, r| w.u32(*r));
        w.known(&self.intrinsics, |w, k| {
            for v in k.focal.iter().chain(k.centre.iter()) {
                w.f64(*v);
            }
            w.size(k.at);
            for v in k.distortion {
                w.f64(v);
            }
        });
        w.known(&self.shutter, |w, s| {
            w.u32(s.line_ns);
            w.u32(s.exposure_ns);
        });
        w.text(&self.clock.domain);
        w.known(&self.clock.uncertainty_ns, |w, u| w.u64(*u));
        w.0
    }

    /// Reads [`Descriptor::encode`]'s form and validates it.
    pub fn decode(bytes: &[u8]) -> Result<Descriptor, FeedError> {
        let mut r = Reader { bytes, at: 0 };
        let version = r.u16()?;
        if version != VERSION {
            return Err(FeedError::Invalid(format!(
                "descriptor version {version}, this reads {VERSION}"
            )));
        }
        let source = SourceId(r.u64()?);
        let provider = r.text()?;
        let camera = r.text()?;
        let view = r.u32()?;
        let revision = r.u32()?;
        let place = r.u64()?;
        let component = match r.u8()? {
            0 => None,
            1 => Some(r.u64()?),
            _ => return Err(r.bad()),
        };
        let frame = r.text()?;
        let pose = r.known(|r| {
            let pose = r.pose()?;
            let residual_px = r.f64()?;
            let mut covariance = [0.0; 36];
            for v in &mut covariance {
                *v = r.f64()?;
            }
            Ok(PoseEstimate {
                pose,
                residual_px,
                covariance,
            })
        })?;
        let motion = match r.u8()? {
            0 => Motion::Static,
            1 => Motion::Moving,
            2 => Motion::Ptz,
            _ => return Err(r.bad()),
        };
        let advertised = r.size()?;
        let delivered = match r.u8()? {
            0 => None,
            1 => Some(r.size()?),
            _ => return Err(r.bad()),
        };
        let encoding = Encoding::from_tag(r.u8()?).ok_or_else(|| r.bad())?;
        let still = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(r.bad()),
        };
        let rate = r.known(|r| r.u32())?;
        let intrinsics = r.known(|r| {
            let focal = [r.f64()?, r.f64()?];
            let centre = [r.f64()?, r.f64()?];
            let at = r.size()?;
            let distortion = [r.f64()?, r.f64()?];
            Ok(Intrinsics {
                focal,
                centre,
                at,
                distortion,
            })
        })?;
        let shutter = r.known(|r| {
            Ok(Shutter {
                line_ns: r.u32()?,
                exposure_ns: r.u32()?,
            })
        })?;
        let domain = r.text()?;
        let uncertainty_ns = r.known(|r| r.u64())?;
        if r.at != bytes.len() {
            return Err(FeedError::Invalid("bytes after the descriptor".into()));
        }
        let d = Descriptor {
            source,
            provider,
            camera,
            view,
            revision,
            binding: Binding {
                place,
                component,
                frame,
            },
            pose,
            motion,
            image: Image {
                advertised,
                delivered,
                encoding,
                still,
                rate,
            },
            intrinsics,
            shutter,
            clock: Clock {
                domain,
                uncertainty_ns,
            },
        };
        d.validate()?;
        Ok(d)
    }
}

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }
    fn size(&mut self, s: [u32; 2]) {
        self.u32(s[0]);
        self.u32(s[1]);
    }
    fn text(&mut self, t: &str) {
        // Texts are validated to at most MAX_TEXT bytes, which fits a u16.
        let n = u16::try_from(t.len()).unwrap_or(u16::MAX);
        self.u16(n);
        self.0.extend_from_slice(&t.as_bytes()[..usize::from(n)]);
    }
    fn pose(&mut self, p: &Pose) {
        for v in p.at.iter().chain(p.rotation.iter()) {
            self.f64(*v);
        }
    }
    fn known<T>(&mut self, k: &Known<T>, put: impl FnOnce(&mut Writer, &T)) {
        self.u8(k.tag());
        if let Some(v) = k.value() {
            put(self, v);
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn bad(&self) -> FeedError {
        FeedError::Invalid(format!("malformed descriptor at byte {}", self.at))
    }
    fn take(&mut self, n: usize) -> Result<&[u8], FeedError> {
        let end = self.at.checked_add(n).ok_or_else(|| self.bad())?;
        let bytes: &[u8] = self.bytes;
        let out = bytes.get(self.at..end).ok_or_else(|| self.bad())?;
        self.at = end;
        Ok(out)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], FeedError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
    fn u8(&mut self) -> Result<u8, FeedError> {
        Ok(self.array::<1>()?[0])
    }
    fn u16(&mut self) -> Result<u16, FeedError> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Result<u32, FeedError> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64, FeedError> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    fn f64(&mut self) -> Result<f64, FeedError> {
        Ok(f64::from_bits(self.u64()?))
    }
    fn size(&mut self) -> Result<[u32; 2], FeedError> {
        Ok([self.u32()?, self.u32()?])
    }
    fn text(&mut self) -> Result<String, FeedError> {
        let n = usize::from(self.u16()?);
        if n > MAX_TEXT {
            return Err(self.bad());
        }
        let bytes = self.take(n)?.to_vec();
        String::from_utf8(bytes).map_err(|_| self.bad())
    }
    fn pose(&mut self) -> Result<Pose, FeedError> {
        Ok(Pose {
            at: [self.f64()?, self.f64()?, self.f64()?],
            rotation: [self.f64()?, self.f64()?, self.f64()?, self.f64()?],
        })
    }
    fn known<T>(
        &mut self,
        get: impl FnOnce(&mut Self) -> Result<T, FeedError>,
    ) -> Result<Known<T>, FeedError> {
        Ok(match self.u8()? {
            0 => Known::Absent,
            1 => Known::Unknown,
            2 => Known::Estimated(get(self)?),
            3 => Known::Calibrated(get(self)?),
            _ => return Err(self.bad()),
        })
    }
}

/// Who looks at a feed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Viewer(pub u64);

/// What a viewer may have of a source (CV.R09): its metadata alone, or its pixels too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Metadata,
    Pixels,
}

/// What travels with a frame (CV.R03).
#[derive(Clone, Debug, PartialEq)]
pub struct FrameMeta {
    pub source: SourceId,
    pub view: u32,
    /// Changes with the acquisition epoch, size, encoding, pose or calibration.
    pub generation: u32,
    pub sequence: u64,
    pub size: [u32; 2],
    pub encoding: Encoding,
    /// On the source's clock ([`Clock::domain`]), when the source stamps it.
    pub capture_ns: Option<u64>,
    /// On this process's clock.
    pub receive_ns: u64,
    /// The descriptor revision the pose and the calibration were read at.
    pub revision: u32,
    pub path: DecodePath,
}

/// The transient preview of a source: its newest decoded frame.
#[derive(Clone, Debug)]
pub struct Preview {
    pub meta: FrameMeta,
    pub lease: Lease,
}

/// What a viewer is given.
#[derive(Clone, Debug)]
pub struct View {
    pub descriptor: Descriptor,
    /// The newest frame's metadata, with its age in nanoseconds.
    pub frame: Option<(FrameMeta, u64)>,
    /// The frame's surface, for a viewer allowed pixels.
    pub pixels: Option<Lease>,
    pub status: Status,
}

/// Where a source's acquisition stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Registered; nothing needs its pixels, so nothing is acquired.
    Idle,
    /// Open; no frame yet.
    Opening,
    Live,
    /// Open, and no frame came for longer than [`STALL_NS`]: the preview is stale, not current.
    Stalled {
        since_ns: u64,
    },
    /// The provider failed or sent what cannot be used; reopened by the next grant.
    Failed(String),
}

/// A source's counts (CFE.T04): what came, what was dropped and why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub received: u64,
    pub decoded: u64,
    pub duplicates: u64,
    pub out_of_order: u64,
    /// Admissible frames replaced by a newer one in the same turn, or with no free surface.
    pub dropped: u64,
    pub oversize: u64,
    pub malformed: u64,
    pub unsupported: u64,
    pub encoded_bytes: u64,
    pub opened: u64,
    pub released: u64,
}

/// Weak proof that the same viewer still has access to the same generation.
/// Revocation or recalibration invalidates copies already sent to a worker.
/// This token is never usable to acquire another frame.
#[derive(Clone, Debug)]
pub struct PixelGrant(std::sync::Weak<()>);

impl PixelGrant {
    pub fn current(&self) -> bool {self.0.strong_count()!=0}
}

struct Attached {
    views: BTreeMap<Viewer,Arc<()>>,
    descriptor: Descriptor,
    transport: Transport,
    provider: Box<dyn Provider>,
    grants: BTreeMap<Viewer, Access>,
    held: BTreeMap<Viewer, Lease>,
    generation: u32,
    last: Option<(String, u64)>,
    preview: Option<Preview>,
    status: Status,
    last_receive: Option<u64>,
    stats: Stats,
    /// Frame references issued and not yet used, released or expired (stage 095).
    refs: BTreeMap<u64, Issued>,
    /// References retired by a revocation, so their use is told apart from an unknown token.
    revoked: BTreeSet<u64>,
}

/// A frame reference's hold on its surface.
struct Issued {
    viewer: Viewer,
    meta: FrameMeta,
    lease: Lease,
    expires_ns: u64,
    generation: u32,
}

/// The most revoked references remembered a source.
const REVOKED_KEPT: usize = 64;

impl Attached {
    fn pixel_viewers(&self) -> usize {
        self.grants
            .values()
            .filter(|a| **a == Access::Pixels)
            .count()
    }

    /// Drops the references of `viewer` (of everyone: `None`), remembering them as revoked.
    fn retire(&mut self, viewer: Option<Viewer>) {
        match viewer {
            Some(key)=>{ self.views.remove(&key); }
            None=>self.views.clear(),
        }
        let tokens: Vec<u64> = self
            .refs
            .iter()
            .filter(|(_, i)| viewer.is_none_or(|v| v == i.viewer))
            .map(|(t, _)| *t)
            .collect();
        for t in tokens {
            self.refs.remove(&t);
            self.revoked.insert(t);
        }
        while self.revoked.len() > REVOKED_KEPT {
            self.revoked.pop_first();
        }
    }

    fn release(&mut self) {
        self.provider.close();
        self.preview = None;
        self.held.clear();
        self.retire(None);
        self.last_receive = None;
        self.status = Status::Idle;
        self.stats.released = self.stats.released.saturating_add(1);
    }
}

/// What one turn of [`Feeds::pump`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pumped {
    pub decoded: usize,
    pub stalled: usize,
}

/// The camera feeds of a process: attached sources, their decoders and the shared surfaces.
pub struct Feeds {
    sources: BTreeMap<SourceId, Attached>,
    pool: Pool,
    decoders: Vec<Box<dyn Decoder>>,
    next_ref: u64,
    // Token numbers are local to a session. An earlier Feeds can issue the
    // same number, source, viewer and metadata after a device reconnects.
    session: Arc<()>,
}

#[derive(Clone, Debug)]
struct Receipt(Arc<()>, u64);

impl PartialEq for Receipt {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) && self.1 == other.1
    }
}

/// A permitted, expiring reference to one decoded frame (CV.R03, VSN.T01, DCV.8): what Fiote and
/// native controls are given. It carries the frame's metadata, never its pixels; the pixels stay
/// on their surface, held for the reference until it is used once ([`Feeds::resolve`]), released,
/// expired, or its viewer loses pixel access.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameRef {
    receipt: Receipt,
    pub token: u64,
    pub viewer: Viewer,
    pub meta: FrameMeta,
    pub expires_ns: u64,
}

/// Why a frame reference was not issued or not honoured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefRefused {
    NoSource,
    /// The viewer may not have this source's pixels.
    Denied,
    /// Nothing has been decoded yet.
    NoFrame,
    /// Its viewer's access was revoked: the frame was released.
    Revoked,
    Expired,
    /// The source changed its format, pose or calibration since: the mapping is no longer valid.
    Stale,
    /// Used already, released, or never issued.
    Unknown,
}

impl std::fmt::Display for RefRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            RefRefused::NoSource => "no such camera",
            RefRefused::Denied => "not permitted to see this camera's pixels",
            RefRefused::NoFrame => "no frame has come yet",
            RefRefused::Revoked => "access was revoked before the frame was used; it was released",
            RefRefused::Expired => "the frame reference expired; it was released",
            RefRefused::Stale => "the camera changed since; the frame no longer maps to it",
            RefRefused::Unknown => "the frame reference was used, released or never issued",
        })
    }
}

impl std::fmt::Debug for Feeds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Feeds")
            .field("sources", &self.sources.keys().collect::<Vec<_>>())
            .field("pool", &self.pool)
            .field("decoders", &self.decoders)
            .finish()
    }
}

impl Feeds {
    pub fn new(pool: Pool, decoders: Vec<Box<dyn Decoder>>) -> Feeds {
        Feeds {
            sources: BTreeMap::new(),
            pool,
            decoders,
            next_ref: 1,
            session: Arc::new(()),
        }
    }

    /// Pin only this grant. Re-granting the same viewer does not revive
    /// outstanding asynchronous decisions from a previous generation.
    pub fn pixel_grant(&mut self,source:SourceId,viewer:Viewer)->Option<PixelGrant> {
        let a=self.sources.get_mut(&source)?;
        if a.grants.get(&viewer)!=Some(&Access::Pixels) || !a.provider.is_open() {return None;}
        Some(PixelGrant(Arc::downgrade(a.views.entry(viewer).or_default())))
    }

    /// Issues `viewer` a reference to the source's newest frame, valid for `ttl_ns`.
    pub fn frame_ref(
        &mut self,
        source: SourceId,
        viewer: Viewer,
        now_ns: u64,
        ttl_ns: u64,
    ) -> Result<FrameRef, RefRefused> {
        let token = self.next_ref;
        let next = token.checked_add(1).ok_or(RefRefused::Unknown)?;
        let a = self.sources.get_mut(&source).ok_or(RefRefused::NoSource)?;
        if a.grants.get(&viewer) != Some(&Access::Pixels) {
            return Err(RefRefused::Denied);
        }
        let preview = a.preview.as_ref().ok_or(RefRefused::NoFrame)?;
        if preview.meta.generation != a.generation || preview.meta.revision != a.descriptor.revision {
            return Err(RefRefused::Stale);
        }
        let expires_ns = now_ns.saturating_add(ttl_ns);
        a.refs.insert(
            token,
            Issued {
                viewer,
                meta: preview.meta.clone(),
                lease: preview.lease.clone(),
                expires_ns,
                generation: a.generation,
            },
        );
        let meta = preview.meta.clone();
        self.next_ref = next;
        Ok(FrameRef {
            receipt: Receipt(Arc::clone(&self.session), token),
            token,
            viewer,
            meta,
            expires_ns,
        })
    }

    /// One observation of `source` for `viewer` (Ailuros 16 "Extend Camera feeds and the Ailuros
    /// Signal receiver to associate observations with an actual sensor occurrence, calibration,
    /// capture time, clock uncertainty, sequence and validity interval").
    ///
    /// The frame travels as a permitted, expiring reference, never as pixels. The capture time
    /// is the source's own stamp mapped into this process's clock: the frame's arrival is the
    /// mapped instant and the descriptor's declared clock uncertainty is the bound on it. A
    /// camera that declares none gets [`observation::Capture::UNBOUNDED`], so its observations
    /// are unusable for control — never assumed fresh.
    ///
    /// `validity_ns` is how long after the capture the observation is admissible; the window
    /// starts at the earliest the capture can have happened, so the bound is inside it.
    pub fn observe(
        &mut self,
        source: SourceId,
        viewer: Viewer,
        now_ns: u64,
        sensor: observation::SensorRef,
        installation: &str,
        validity_ns: u64,
    ) -> Result<observation::Observation<observation::Reading>, RefRefused> {
        self.observe_timed(source, viewer, now_ns, sensor, installation, validity_ns, |_| None)
    }

    /// [`Feeds::observe`], with the capture placed by a receiver that timed the frame itself
    /// (Ailuros 16): `received` answers, for the sequence of the frame observed, where the
    /// receiver mapped its capture on the receiver's own monotonic clock, with the mapping's
    /// offset, drift and bound. A frame the receiver did not time falls back to the descriptor's
    /// declared clock, and to [`observation::Capture::UNBOUNDED`] when it declares none.
    ///
    /// A capture the receiver placed is on the receiver's clock: the caller judges it
    /// ([`observation::Observation::usable`]) against the receiver's now, never this process's.
    #[allow(clippy::too_many_arguments)]
    pub fn observe_timed(
        &mut self,
        source: SourceId,
        viewer: Viewer,
        now_ns: u64,
        sensor: observation::SensorRef,
        installation: &str,
        validity_ns: u64,
        received: impl FnOnce(u64) -> Option<observation::Capture>,
    ) -> Result<observation::Observation<observation::Reading>, RefRefused> {
        let a = self.sources.get(&source).ok_or(RefRefused::NoSource)?;
        let descriptor = a.descriptor.clone();
        let reference = self.frame_ref(source, viewer, now_ns, vision::REF_TTL_NS)?;
        let meta = reference.meta.clone();
        let captured = received(meta.sequence).unwrap_or_else(|| {
            let error_ns = match &descriptor.clock.uncertainty_ns {
                Known::Estimated(ns) | Known::Calibrated(ns) => *ns,
                Known::Absent | Known::Unknown => observation::Capture::UNBOUNDED,
            };
            let device_ns = meta.capture_ns.unwrap_or(meta.receive_ns);
            observation::Capture {
                device_ns,
                monotonic_ns: meta.receive_ns,
                offset_ns: i64::try_from(meta.receive_ns)
                    .unwrap_or(i64::MAX)
                    .saturating_sub(i64::try_from(device_ns).unwrap_or(i64::MAX)),
                drift_ppm: 0.0,
                error_ns,
            }
        });
        let error_ns = captured.error_ns;
        Ok(observation::Observation {
            sensor,
            installation: installation.into(),
            calibration: format!(
                "revision {} · intrinsics {} · pose {}",
                descriptor.revision,
                descriptor.intrinsics.state(),
                descriptor.pose.state()
            ),
            sequence: meta.sequence,
            validity: observation::Validity::spanning(
                captured.earliest_ns(),
                error_ns
                    .saturating_mul(2)
                    .saturating_add(validity_ns),
            ),
            captured,
            origin: observation::Origin::Live,
            value: observation::Reading::Frame(reference),
        })
    }

    fn issued_here(&self, r: &FrameRef) -> bool {
        r.receipt.1 == r.token && Arc::ptr_eq(&self.session, &r.receipt.0)
    }

    fn check(a: &Attached, r: &FrameRef, now_ns: u64) -> Result<(), RefRefused> {
        if a.revoked.contains(&r.token) {
            return Err(RefRefused::Revoked);
        }
        let issued = a.refs.get(&r.token).ok_or(RefRefused::Unknown)?;
        if issued.viewer != r.viewer || a.grants.get(&r.viewer) != Some(&Access::Pixels) {
            return Err(RefRefused::Denied);
        }
        if now_ns > issued.expires_ns {
            return Err(RefRefused::Expired);
        }
        if issued.generation != a.generation
            || issued.meta != r.meta
            || issued.expires_ns != r.expires_ns
        {
            return Err(RefRefused::Stale);
        }
        Ok(())
    }

    /// The referenced frame's surface without using the reference (a bounded thumbnail for a
    /// provider allowed to see pixels).
    pub fn peek(&self, r: &FrameRef, now_ns: u64) -> Result<&Lease, RefRefused> {
        if !self.issued_here(r) {
            return Err(RefRefused::Unknown);
        }
        let a = self
            .sources
            .get(&r.meta.source)
            .ok_or(RefRefused::NoSource)?;
        Self::check(a, r, now_ns)?;
        a.refs
            .get(&r.token)
            .map(|i| &i.lease)
            .ok_or(RefRefused::Unknown)
    }

    /// Uses the reference once: its surface, if it is still permitted, unexpired and current.
    /// Whatever the answer, the reference is spent; a refused one has released its frame.
    pub fn resolve(&mut self, r: &FrameRef, now_ns: u64) -> Result<Lease, RefRefused> {
        if !self.issued_here(r) {
            return Err(RefRefused::Unknown);
        }
        let a = self
            .sources
            .get_mut(&r.meta.source)
            .ok_or(RefRefused::NoSource)?;
        let checked = Self::check(a, r, now_ns);
        a.revoked.remove(&r.token);
        let issued = a.refs.remove(&r.token);
        checked?;
        issued.map(|i| i.lease).ok_or(RefRefused::Unknown)
    }

    /// Gives a reference back unused.
    pub fn release_ref(&mut self, r: &FrameRef) {
        if !self.issued_here(r) {
            return;
        }
        if let Some(a) = self.sources.get_mut(&r.meta.source) {
            a.refs.remove(&r.token);
        }
    }

    /// Drops every expired reference; returns how many went.
    pub fn expire(&mut self, now_ns: u64) -> usize {
        let mut gone = 0usize;
        for a in self.sources.values_mut() {
            let before = a.refs.len();
            a.refs.retain(|_, i| now_ns <= i.expires_ns);
            gone = gone.saturating_add(before - a.refs.len());
        }
        gone
    }

    /// References of the source still holding a frame.
    pub fn refs_held(&self, source: SourceId) -> usize {
        self.sources.get(&source).map_or(0, |a| a.refs.len())
    }

    pub fn pool(&self) -> &Pool {
        &self.pool
    }

    fn decoder_for(&self, encoding: Encoding) -> Option<usize> {
        let usable = |d: &dyn Decoder| d.supports(encoding) && d.path() != DecodePath::Pipe;
        let hardware = self
            .decoders
            .iter()
            .position(|d| usable(d.as_ref()) && matches!(d.path(), DecodePath::Hardware { .. }));
        hardware.or_else(|| self.decoders.iter().position(|d| usable(d.as_ref())))
    }

    /// Registers a source (CFE.T01). Nothing is opened: capture starts with the first viewer
    /// allowed pixels.
    pub fn attach(
        &mut self,
        descriptor: Descriptor,
        transport: Transport,
        provider: Box<dyn Provider>,
    ) -> Result<(), FeedError> {
        descriptor.validate()?;
        if self.sources.contains_key(&descriptor.source) {
            return Err(FeedError::Duplicate(descriptor.source));
        }
        let offer = provider.offer();
        if !offer.encodings.contains(&descriptor.image.encoding) {
            return Err(FeedError::Provider(format!(
                "{} does not offer {}",
                offer.provider,
                descriptor.image.encoding.mime()
            )));
        }
        if self.decoder_for(descriptor.image.encoding).is_none() {
            return Err(FeedError::NoDecoder(descriptor.image.encoding));
        }
        self.sources.insert(
            descriptor.source,
            Attached {
                descriptor,
                transport,
                provider,
                views:BTreeMap::new(),
                grants: BTreeMap::new(),
                held: BTreeMap::new(),
                generation: 1,
                last: None,
                preview: None,
                status: Status::Idle,
                last_receive: None,
                stats: Stats::default(),
                refs: BTreeMap::new(),
                revoked: BTreeSet::new(),
            },
        );
        Ok(())
    }

    fn get(&self, source: SourceId) -> Result<&Attached, FeedError> {
        self.sources.get(&source).ok_or(FeedError::NoSource(source))
    }

    fn get_mut(&mut self, source: SourceId) -> Result<&mut Attached, FeedError> {
        self.sources
            .get_mut(&source)
            .ok_or(FeedError::NoSource(source))
    }

    pub fn sources(&self) -> impl Iterator<Item = SourceId> + '_ {
        self.sources.keys().copied()
    }

    pub fn descriptor(&self, source: SourceId) -> Option<&Descriptor> {
        self.sources.get(&source).map(|a| &a.descriptor)
    }

    pub fn transport(&self, source: SourceId) -> Option<&Transport> {
        self.sources.get(&source).map(|a| &a.transport)
    }

    pub fn status(&self, source: SourceId) -> Option<&Status> {
        self.sources.get(&source).map(|a| &a.status)
    }

    pub fn stats(&self, source: SourceId) -> Option<&Stats> {
        self.sources.get(&source).map(|a| &a.stats)
    }

    pub fn generation(&self, source: SourceId) -> Option<u32> {
        self.sources.get(&source).map(|a| a.generation)
    }

    /// Whether the source's acquisition is open.
    pub fn acquiring(&self, source: SourceId) -> bool {
        self.sources
            .get(&source)
            .is_some_and(|a| a.provider.is_open())
    }

    /// Lets `viewer` have `access` to the source; the first viewer allowed pixels opens the one
    /// acquisition every later viewer shares.
    pub fn grant(
        &mut self,
        source: SourceId,
        viewer: Viewer,
        access: Access,
    ) -> Result<(), FeedError> {
        let a = self.get_mut(source)?;
        a.grants.insert(viewer, access);
        if access == Access::Metadata {
            a.held.remove(&viewer);
            a.retire(Some(viewer));
            if a.pixel_viewers() == 0 && a.provider.is_open() {
                a.release();
            }
        }
        if a.pixel_viewers() > 0 && !a.provider.is_open() {
            a.provider.open().map_err(FeedError::Provider)?;
            if a.stats.opened > 0 {
                a.generation = a.generation.saturating_add(1);
            }
            a.stats.opened = a.stats.opened.saturating_add(1);
            a.status = Status::Opening;
            a.last = None;
            a.last_receive = None;
        }
        Ok(())
    }

    /// Takes the viewer's access away: its lease goes, and with the last viewer allowed pixels the
    /// acquisition is released and the preview dropped (CV.R08 "last-consumer release").
    pub fn revoke(&mut self, source: SourceId, viewer: Viewer) -> Result<(), FeedError> {
        let a = self.get_mut(source)?;
        a.grants.remove(&viewer);
        a.held.remove(&viewer);
        a.retire(Some(viewer));
        if a.pixel_viewers() == 0 && a.provider.is_open() {
            a.release();
        }
        Ok(())
    }

    /// Gives back the viewer's lease without revoking its access.
    pub fn put_down(&mut self, source: SourceId, viewer: Viewer) -> Result<(), FeedError> {
        self.get_mut(source)?.held.remove(&viewer);
        Ok(())
    }

    /// What `viewer` may see of the source now: metadata, and the newest frame's surface when it
    /// is allowed pixels (the lease is held for it until [`Feeds::put_down`] or a newer view).
    pub fn view(
        &mut self,
        source: SourceId,
        viewer: Viewer,
        now_ns: u64,
    ) -> Result<View, FeedError> {
        let a = self.get_mut(source)?;
        let access = *a.grants.get(&viewer).ok_or(FeedError::Denied)?;
        let frame = a
            .preview
            .as_ref()
            .map(|p| (p.meta.clone(), now_ns.saturating_sub(p.meta.receive_ns)));
        let pixels = match (access, &a.preview) {
            (Access::Pixels, Some(p)) => {
                a.held.insert(viewer, p.lease.clone());
                Some(p.lease.clone())
            }
            _ => None,
        };
        Ok(View {
            descriptor: a.descriptor.clone(),
            frame,
            pixels,
            status: a.status.clone(),
        })
    }

    /// Replaces the camera's pose (an accepted edit or a new estimate, DCV.5): a new revision and
    /// a new generation, so consumers revalidate their mappings.
    pub fn set_pose(
        &mut self,
        source: SourceId,
        pose: Known<PoseEstimate>,
    ) -> Result<u32, FeedError> {
        let a = self.get_mut(source)?;
        let mut d = a.descriptor.clone();
        d.pose = pose;
        d.revision = d.revision.saturating_add(1);
        d.validate()?;
        a.views.clear();
        a.descriptor = d;
        a.generation = a.generation.saturating_add(1);
        Ok(a.descriptor.revision)
    }

    /// Replaces the camera's intrinsics (an edited or a new calibration).
    pub fn set_intrinsics(
        &mut self,
        source: SourceId,
        intrinsics: Known<Intrinsics>,
    ) -> Result<u32, FeedError> {
        let a = self.get_mut(source)?;
        let mut d = a.descriptor.clone();
        d.intrinsics = intrinsics;
        d.revision = d.revision.saturating_add(1);
        d.validate()?;
        a.views.clear();
        a.descriptor = d;
        a.generation = a.generation.saturating_add(1);
        Ok(a.descriptor.revision)
    }

    /// Points the source at another endpoint or credential: the camera, its descriptor and its
    /// generation stay.
    pub fn rotate_transport(
        &mut self,
        source: SourceId,
        transport: Transport,
    ) -> Result<(), FeedError> {
        self.get_mut(source)?.transport = transport;
        Ok(())
    }

    /// The camera's view volume in the frame `parent` is posed in, out to `far` metres; `None`
    /// when the pose or the intrinsics are unknown (the picture can still be viewed in image
    /// space).
    pub fn frustum(
        &self,
        source: SourceId,
        parent: &Pose,
        far: f64,
    ) -> Result<Option<model::Frustum>, FeedError> {
        let a = self.get(source)?;
        let d = &a.descriptor;
        let (Some(pose), Some(k)) = (d.pose.value(), d.delivered_intrinsics()) else {
            return Ok(None);
        };
        let size = d.image.delivered.unwrap_or(d.image.advertised);
        Ok(Some(model::frustum(
            &parent.compose(&pose.pose),
            &k,
            size,
            far,
        )))
    }

    /// One turn: every open source's provider is read, its frames checked, the newest admissible
    /// one decoded into a shared surface and made the preview; sources quiet for longer than
    /// [`STALL_NS`] are stalled.
    pub fn pump(&mut self, now_ns: u64) -> Pumped {
        let mut out = Pumped::default();
        let ids: Vec<SourceId> = self.sources.keys().copied().collect();
        for id in ids {
            let Some(decoder) = self
                .sources
                .get(&id)
                .and_then(|a| self.decoder_for(a.descriptor.image.encoding))
            else {
                continue;
            };
            let Some(a) = self.sources.get_mut(&id) else {
                continue;
            };
            if !a.provider.is_open() {
                continue;
            }
            let frames = match a.provider.poll(now_ns) {
                Ok(frames) => frames,
                Err(why) => {
                    a.stats.malformed = a.stats.malformed.saturating_add(1);
                    a.provider.close();
                    a.preview = None;
                    a.held.clear();
                    a.retire(None);
                    a.status = Status::Failed(why);
                    continue;
                }
            };
            let mut newest: Option<Encoded> = None;
            for f in frames {
                a.stats.received = a.stats.received.saturating_add(1);
                a.stats.encoded_bytes = a
                    .stats
                    .encoded_bytes
                    .saturating_add(u64::try_from(f.bytes.len()).unwrap_or(u64::MAX));
                if f.bytes.len() > MAX_ENCODED || f.size.is_some_and(|s| !size_ok(s)) {
                    a.stats.oversize = a.stats.oversize.saturating_add(1);
                    continue;
                }
                match &a.last {
                    Some((epoch, _)) if *epoch != f.epoch => {
                        a.generation = a.generation.saturating_add(1);
                        a.preview = None;
                        a.held.clear();
                        a.retire(None);
                    }
                    Some((epoch, seq)) if *epoch == f.epoch && f.sequence == *seq => {
                        a.stats.duplicates = a.stats.duplicates.saturating_add(1);
                        continue;
                    }
                    Some((epoch, seq)) if *epoch == f.epoch && f.sequence < *seq => {
                        a.stats.out_of_order = a.stats.out_of_order.saturating_add(1);
                        continue;
                    }
                    _ => {}
                }
                a.last = Some((f.epoch.clone(), f.sequence));
                if newest.replace(f).is_some() {
                    a.stats.dropped = a.stats.dropped.saturating_add(1);
                }
            }
            if let Some(f) = newest {
                a.last_receive = Some(now_ns);
                let path = self.decoders[decoder].path();
                match self.decoders[decoder].decode(&f.bytes, f.encoding, &self.pool) {
                    Ok(lease) => {
                        let size = lease.size();
                        let d = &mut a.descriptor;
                        if d.image.delivered != Some(size) || d.image.encoding != f.encoding {
                            if d.image.delivered.is_some() {
                                a.generation = a.generation.saturating_add(1);
                                d.revision = d.revision.saturating_add(1);
                            }
                            d.image.delivered = Some(size);
                            d.image.encoding = f.encoding;
                        }
                        a.stats.decoded = a.stats.decoded.saturating_add(1);
                        a.preview = Some(Preview {
                            meta: FrameMeta {
                                source: id,
                                view: d.view,
                                generation: a.generation,
                                sequence: f.sequence,
                                size,
                                encoding: f.encoding,
                                capture_ns: f.capture_ns,
                                receive_ns: now_ns,
                                revision: d.revision,
                                path,
                            },
                            lease,
                        });
                        a.status = Status::Live;
                        out.decoded = out.decoded.saturating_add(1);
                    }
                    Err(DecodeError::Full) => a.stats.dropped = a.stats.dropped.saturating_add(1),
                    Err(DecodeError::Unsupported) => {
                        a.stats.unsupported = a.stats.unsupported.saturating_add(1)
                    }
                    Err(DecodeError::TooLarge) => {
                        a.stats.oversize = a.stats.oversize.saturating_add(1)
                    }
                    Err(DecodeError::Malformed(_)) => {
                        a.stats.malformed = a.stats.malformed.saturating_add(1)
                    }
                }
            }
            if matches!(a.status, Status::Opening) && a.last_receive.is_none() {
                // Opened this turn: a source that never sends stalls from here.
                a.last_receive = Some(now_ns);
            }
            if let Some(last) = a.last_receive
                && matches!(a.status, Status::Live | Status::Opening)
                && now_ns.saturating_sub(last) > STALL_NS
            {
                a.status = Status::Stalled { since_ns: last };
                out.stalled = out.stalled.saturating_add(1);
            }
        }
        out
    }
}
