use crate::host::Host;
use crate::stage::Stage;
use crate::time::Ns;
use std::collections::BTreeMap;
#[cfg(not(target_os = "linux"))]
use std::fs::File as OwnedFd;
#[cfg(target_os = "linux")]
use std::os::fd::{BorrowedFd, OwnedFd};
use std::sync::Arc;

pub mod drm_format {
    const fn fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 {
        a as u32 | (b as u32) << 8 | (c as u32) << 16 | (d as u32) << 24
    }
    pub const ARGB8888: u32 = fourcc(b'A', b'R', b'2', b'4');
    pub const XRGB8888: u32 = fourcc(b'X', b'R', b'2', b'4');
    pub const ABGR8888: u32 = fourcc(b'A', b'B', b'2', b'4');
    pub const XBGR8888: u32 = fourcc(b'X', b'B', b'2', b'4');
    pub const MOD_LINEAR: u64 = 0;
    pub const MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

    pub fn info(fourcc: u32) -> Option<(u32, bool)> {
        match fourcc {
            ARGB8888 | ABGR8888 => Some((4, false)),
            XRGB8888 | XBGR8888 => Some((4, true)),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct DmabufPlane {
    pub fd: OwnedFd,
    pub offset: u32,
    pub stride: u32,
}

#[derive(Debug)]
pub struct DmabufDesc {
    pub fourcc: u32,
    pub width: u32,
    pub height: u32,
    pub modifier: u64,
    pub y_inverted: bool,
    pub planes: Vec<DmabufPlane>,
}

pub type ShmCopy = Arc<dyn Fn([i32; 4], &mut [u8], usize) -> bool + Send + Sync>;

#[derive(Clone)]
pub struct ShmDesc {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub fourcc: u32,
    pub bytes_per_pixel: u32,
    pub copy: ShmCopy,
}

impl std::fmt::Debug for ShmDesc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShmDesc")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("stride", &self.stride)
            .field("fourcc", &self.fourcc)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Attach {
    #[default]
    Unchanged,
    Buffer(u64),
    Detach,
}

#[derive(Debug, Default)]
pub struct Commit {
    pub serial: u64,
    pub attach: Attach,
    pub damage: Vec<[i32; 4]>,
    pub ready: Option<OwnedFd>,
    pub wants_frame: bool,
    pub wants_feedback: bool,
    pub source: Option<[f32; 4]>,
    pub transform: BufferTransform,
    pub target_time: Option<Ns>,
    pub fifo_barrier: bool,
    pub fifo_wait: bool,
    pub presentation_hint: PresentationHint,
    pub content_type: ContentType,
    pub cursor_hotspot: Option<[i32; 2]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BufferTransform {
    #[default]
    Normal,
    R90,
    R180,
    R270,
    Flipped,
    Flipped90,
    Flipped180,
    Flipped270,
}

impl BufferTransform {
    pub fn from_wl(v: u32) -> BufferTransform {
        use BufferTransform::*;
        [
            Normal, R90, R180, R270, Flipped, Flipped90, Flipped180, Flipped270,
        ]
        .get(v as usize)
        .copied()
        .unwrap_or(Normal)
    }

    pub fn affine(self) -> ([f32; 2], [f32; 2], [f32; 2]) {
        use BufferTransform::*;
        match self {
            Normal => ([1.0, 0.0], [0.0, 1.0], [0.0, 0.0]),
            R90 => ([0.0, -1.0], [1.0, 0.0], [0.0, 1.0]),
            R180 => ([-1.0, 0.0], [0.0, -1.0], [1.0, 1.0]),
            R270 => ([0.0, 1.0], [-1.0, 0.0], [1.0, 0.0]),
            Flipped => ([-1.0, 0.0], [0.0, 1.0], [1.0, 0.0]),
            Flipped90 => ([0.0, 1.0], [1.0, 0.0], [0.0, 0.0]),
            Flipped180 => ([1.0, 0.0], [0.0, -1.0], [0.0, 1.0]),
            Flipped270 => ([0.0, -1.0], [-1.0, 0.0], [1.0, 1.0]),
        }
    }

    pub fn inverse(self) -> BufferTransform {
        match self {
            BufferTransform::R90 => BufferTransform::R270,
            BufferTransform::R270 => BufferTransform::R90,
            t => t,
        }
    }

    pub fn apply(self, p: [f32; 2]) -> [f32; 2] {
        let (a, b, c) = self.affine();
        [
            a[0] * p[0] + b[0] * p[1] + c[0],
            a[1] * p[0] + b[1] * p[1] + c[1],
        ]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PresentationHint {
    #[default]
    Vsync,
    Async,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ContentType {
    #[default]
    None,
    Photo,
    Video,
    Game,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurfaceView {
    pub source: Option<[f32; 4]>,
    pub transform: BufferTransform,
}

impl SurfaceView {
    pub fn source_in(&self, size: [u32; 2]) -> [f32; 4] {
        let (bw, bh) = (size[0] as f32, size[1] as f32);
        match self.source {
            Some([x, y, w, h])
                if w > 0.0
                    && h > 0.0
                    && x.is_finite()
                    && y.is_finite()
                    && w.is_finite()
                    && h.is_finite() =>
            {
                let x0 = x.clamp(0.0, bw);
                let y0 = y.clamp(0.0, bh);
                let x1 = (x + w).clamp(x0, bw);
                let y1 = (y + h).clamp(y0, bh);
                if x1 > x0 && y1 > y0 {
                    [x0, y0, x1 - x0, y1 - y0]
                } else {
                    [0.0, 0.0, bw, bh]
                }
            }
            _ => [0.0, 0.0, bw, bh],
        }
    }

    pub fn uv_xf(&self, size: [u32; 2], y_inverted: bool) -> [f32; 6] {
        let (bw, bh) = (size[0].max(1) as f32, size[1].max(1) as f32);
        let [sx, sy, sw, sh] = self.source_in(size);
        let (ku, kv, ou, ov) = (sw / bw, sh / bh, sx / bw, sy / bh);
        let (a, b, c) = self.transform.affine();
        let mut uv = [
            ku * a[0],
            kv * a[1],
            ku * b[0],
            kv * b[1],
            ou + ku * c[0],
            ov + kv * c[1],
        ];
        if y_inverted {
            uv[1] = -uv[1];
            uv[3] = -uv[3];
            uv[5] = 1.0 - uv[5];
        }
        uv
    }

    pub fn unit_rect(&self, size: [u32; 2], r: &[i32; 4]) -> Option<[f32; 4]> {
        let [sx, sy, sw, sh] = self.source_in(size);
        let u0 = ((r[0] as f32 - sx) / sw).clamp(0.0, 1.0);
        let v0 = ((r[1] as f32 - sy) / sh).clamp(0.0, 1.0);
        let u1 = ((r[0] as f32 + r[2] as f32 - sx) / sw).clamp(0.0, 1.0);
        let v1 = ((r[1] as f32 + r[3] as f32 - sy) / sh).clamp(0.0, 1.0);
        if u1 <= u0 || v1 <= v0 {
            return None;
        }
        let inv = self.transform.inverse();
        let p = inv.apply([u0, v0]);
        let q = inv.apply([u1, v1]);
        Some([
            p[0].min(q[0]),
            p[1].min(q[1]),
            p[0].max(q[0]),
            p[1].max(q[1]),
        ])
    }

    pub fn plane_source(&self, size: [u32; 2]) -> Option<[u32; 4]> {
        if self.transform != BufferTransform::Normal {
            return None;
        }
        let s = self.source_in(size);
        s.iter()
            .all(|v| v.fract() == 0.0)
            .then(|| [s[0] as u32, s[1] as u32, s[2] as u32, s[3] as u32])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeSurface {
    pub surface: u64,
    pub offset: [f32; 2],
    pub size: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputRect {
    pub rect: [i32; 4],
    pub add: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SurfaceEvent {
    Release { buffer: u64 },
    FrameDone { surface: u64, time_ms: u32 },
    Presented {
        surface: u64,
        through: u64,
        output: usize,
        time_ns: Ns,
        refresh_ns: u64,
        variable_refresh: bool,
        seq: u64,
        flags: u32,
    },
    Discarded { surface: u64, through: u64 },
    Scanout {
        surface: u64,
        output: usize,
        candidate: bool,
    },
    WindowOutputs {
        window: u32,
        outputs: u32,
        scale_120: u32,
    },
    OutputChanged { output: usize },
}

#[derive(Clone, Debug)]
pub struct SyncPoint {
    pub timeline: Arc<OwnedFd>,
    pub point: u64,
}

#[derive(Clone, Debug)]
pub struct ExplicitSync {
    pub acquire: SyncPoint,
    pub release: SyncPoint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureTarget {
    Output {
        output: usize,
        region: Option<[i32; 4]>,
    },
    Window { root: u64 },
}

pub type ShmWrite = Arc<dyn Fn([i32; 4], &[u8], usize) -> bool + Send + Sync>;

#[derive(Clone)]
pub enum CaptureDst {
    Dmabuf { buffer: u64 },
    Shm {
        width: u32,
        height: u32,
        stride: u32,
        fourcc: u32,
        write: ShmWrite,
    },
}

impl std::fmt::Debug for CaptureDst {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureDst::Dmabuf { buffer } => {
                f.debug_struct("Dmabuf").field("buffer", buffer).finish()
            }
            CaptureDst::Shm {
                width,
                height,
                stride,
                fourcc,
                ..
            } => f
                .debug_struct("Shm")
                .field("width", width)
                .field("height", height)
                .field("stride", stride)
                .field("fourcc", fourcc)
                .finish_non_exhaustive(),
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureFailure {
    Unknown = 0,
    BufferConstraints = 1,
    Stopped = 2,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureEvent {
    Done {
        frame: u64,
        damage: Vec<[i32; 4]>,
        time_ns: Ns,
        transform: u32,
    },
    Failed {
        frame: u64,
        reason: CaptureFailure,
    },
}

pub mod presentation_flags {
    pub const VSYNC: u32 = 0x1;
    pub const HW_CLOCK: u32 = 0x2;
    pub const HW_COMPLETION: u32 = 0x4;
    pub const ZERO_COPY: u32 = 0x8;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DmabufFormats {
    pub main_device: u64,
    pub formats: BTreeMap<u32, Vec<u64>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportError {
    Unsupported { fourcc: u32, modifier: u64 },
    Malformed(String),
    Duplicate,
    Device(String),
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImportError::Unsupported { fourcc, modifier } => write!(
                f,
                "unsupported format {fourcc:#010x} with modifier {modifier:#x}"
            ),
            ImportError::Malformed(s) => write!(f, "malformed buffer: {s}"),
            ImportError::Duplicate => f.write_str("buffer id already imported"),
            ImportError::Device(s) => write!(f, "device: {s}"),
        }
    }
}

impl std::error::Error for ImportError {}

pub trait StageExtension<H: Host> {
    #[cfg(target_os = "linux")]
    fn sources(&self) -> Vec<BorrowedFd<'_>>;

    fn dispatch(&mut self, stage: &mut Stage<H>, now: Ns);

    fn surface_events(&mut self, stage: &mut Stage<H>, events: &[SurfaceEvent]);

    fn program_input(&mut self, stage: &mut Stage<H>, input: &[crate::stage::ProgramInput]) {
        let _ = (stage, input);
    }

    fn capture_events(&mut self, stage: &mut Stage<H>, events: &[CaptureEvent]) {
        let _ = (stage, events);
    }

    fn file_gestures(&mut self, stage: &mut Stage<H>) {
        let _ = stage;
    }
}

#[derive(Debug, Default)]
pub struct NoExtension;

impl<H: Host> StageExtension<H> for NoExtension {
    #[cfg(target_os = "linux")]
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        Vec::new()
    }

    fn dispatch(&mut self, _stage: &mut Stage<H>, _now: Ns) {}

    fn surface_events(&mut self, stage: &mut Stage<H>, events: &[SurfaceEvent]) {
        if let Ok(mut out) = stage.status.surface_events.lock() {
            out.extend_from_slice(events);
        }
    }

    fn program_input(&mut self, stage: &mut Stage<H>, input: &[crate::stage::ProgramInput]) {
        if let Ok(mut out) = stage.status.program_input.lock() {
            out.extend_from_slice(input);
        }
    }

    fn capture_events(&mut self, stage: &mut Stage<H>, events: &[CaptureEvent]) {
        if let Ok(mut out) = stage.status.capture_events.lock() {
            out.extend_from_slice(events);
        }
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;

    #[test]
    fn each_transform_maps_the_surface_corners_onto_the_buffer_as_weston_does() {
        let cases = [
            (BufferTransform::Normal, [0.25, 0.75], [0.25, 0.75]),
            (BufferTransform::R90, [0.25, 0.75], [0.75, 0.75]),
            (BufferTransform::R180, [0.25, 0.75], [0.75, 0.25]),
            (BufferTransform::R270, [0.25, 0.75], [0.25, 0.25]),
            (BufferTransform::Flipped, [0.25, 0.75], [0.75, 0.75]),
            (BufferTransform::Flipped90, [0.25, 0.75], [0.75, 0.25]),
            (BufferTransform::Flipped180, [0.25, 0.75], [0.25, 0.25]),
            (BufferTransform::Flipped270, [0.25, 0.75], [0.25, 0.75]),
        ];
        for (t, p, want) in cases {
            assert_eq!(t.apply(p), want, "{t:?}");
            assert_eq!(t.inverse().apply(t.apply(p)), p, "{t:?} undone");
        }
        for v in 0..8 {
            assert_eq!(BufferTransform::from_wl(v) as u32, v);
        }
    }

    #[test]
    fn a_crop_of_a_decoder_buffer_samples_only_its_rows() {
        let v = SurfaceView {
            source: Some([0.0, 0.0, 1920.0, 1080.0]),
            transform: BufferTransform::Normal,
        };
        let uv = v.uv_xf([1920, 1088], false);
        assert_eq!(uv, [1.0, 0.0, 0.0, 1080.0 / 1088.0, 0.0, 0.0]);
        assert_eq!(v.plane_source([1920, 1088]), Some([0, 0, 1920, 1080]));
        assert_eq!(v.unit_rect([1920, 1088], &[0, 1080, 1920, 8]), None);
        assert_eq!(
            v.unit_rect([1920, 1088], &[0, 540, 960, 600]),
            Some([0.0, 0.5, 0.5, 1.0])
        );
        assert_eq!(
            SurfaceView::default().uv_xf([64, 32], false),
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
        );
        assert_eq!(
            SurfaceView::default().uv_xf([64, 32], true),
            [1.0, 0.0, 0.0, -1.0, 0.0, 1.0]
        );
    }

    #[test]
    fn a_rotated_buffer_maps_its_damage_back_onto_the_surface() {
        let v = SurfaceView {
            source: None,
            transform: BufferTransform::R90,
        };
        assert_eq!(
            v.unit_rect([100, 200], &[0, 0, 50, 100]),
            Some([0.5, 0.0, 1.0, 0.5])
        );
        assert_eq!(v.plane_source([100, 200]), None);
        let uv = v.uv_xf([100, 200], false);
        assert_eq!([uv[4], uv[5]], [0.0, 1.0]);
    }
}
