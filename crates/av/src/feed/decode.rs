//! Decoding on the video path (DCV.1): encoded frames become pictures in shared surfaces, handed
//! to consumers by lease, never copied and never sent through a pipe.
//!
//! The Linux interface supplies a VA-API JPEG decoder. Its [`DmaBuf`] exports
//! occupy the same bounded pool as the synthetic [`SurfaceDouble`]. The latter
//! only accepts the synthetic codec and always reports a modelled backend.

use std::sync::{Arc, Mutex};

use super::Encoding;

/// The content type of the synthetic codec.
pub const SYNTHETIC_MIME: &str = "video/x-lince-synthetic";
/// The synthetic codec's first bytes.
pub const SYNTHETIC_MAGIC: [u8; 4] = *b"LSYN";
/// The side of the synthetic scene's moving square, in pixels.
pub const SQUARE: u32 = 64;
/// The row alignment of a surface, as VA drivers export it.
pub const PITCH_ALIGN: u32 = 64;
/// `DRM_FORMAT_MOD_LINEAR`.
pub const MOD_LINEAR: u64 = 0;

/// Where a decoder's pictures come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodePath {
    /// The GPU's video decoder into shared surfaces; `modelled` while it is the CPU double.
    Hardware { modelled: bool },
    /// A decoder in this process writing shared surfaces on the CPU.
    Cpu,
    /// Raw pictures piped out of another process: refused for live feeds.
    Pipe,
}

impl DecodePath {
    pub fn describe(self) -> &'static str {
        match self {
            DecodePath::Hardware { modelled: false } => "the GPU's video path",
            DecodePath::Hardware { modelled: true } => {
                "the video path (modelled: a CPU double of VA-API surfaces)"
            }
            DecodePath::Cpu => "a CPU decoder in this process",
            DecodePath::Pipe => "a pipe from another process",
        }
    }
}

/// Why a frame was not decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// This decoder does not take the encoding.
    Unsupported,
    Malformed(String),
    /// Every surface is held by a consumer: the frame is dropped.
    Full,
    /// Larger than the pool's surfaces.
    TooLarge,
}

/// A decoded picture's layout: NV12, a luma plane then an interleaved chroma plane at half
/// resolution, both rows `pitch` bytes apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub size: [u32; 2],
    pub pitch: u32,
    pub modifier: u64,
}

impl Layout {
    /// The NV12 layout of a picture of `size`, rows aligned to [`PITCH_ALIGN`].
    pub fn nv12(size: [u32; 2]) -> Option<Layout> {
        let pitch = size[0].checked_add(PITCH_ALIGN - 1)? / PITCH_ALIGN * PITCH_ALIGN;
        Some(Layout {
            size,
            pitch,
            modifier: MOD_LINEAR,
        })
    }

    /// The bytes of both planes.
    pub fn bytes(&self) -> Option<usize> {
        let rows = u64::from(self.size[1]).checked_add(u64::from(self.size[1].div_ceil(2)))?;
        usize::try_from(rows.checked_mul(u64::from(self.pitch))?).ok()
    }
}

struct Picture {
    bytes: Vec<u8>,
}

/// A surface of the pool: the model of a dmabuf-backed VA surface, filled by the decoder and read
/// in place by every consumer holding a lease on it.
pub struct Surface {
    id: u32,
    picture: Mutex<Picture>,
}

impl std::fmt::Debug for Surface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Surface")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// One exported linear NV12 buffer. Its descriptor stays valid as long as
/// the lease. Small CPU observations synchronize reads through the exporter.
pub trait DmaBuf: Send + Sync + std::fmt::Debug {
    #[cfg(unix)]
    fn fd(&self) -> std::os::fd::BorrowedFd<'_>;
    fn offsets(&self) -> [u32; 2];
    fn length(&self) -> u64;
    fn sample(&self, size: [u32; 2]) -> Option<Vec<u8>>;
    fn luma(&self, x: u32, y: u32) -> Option<u8>;
}

/// A consumer's hold on a decoded picture. While any lease on a surface lives, the decoder does
/// not write it; the last lease dropped gives it back to the pool.
#[derive(Clone, Debug)]
pub struct Lease {
    surface: Arc<Surface>,
    layout: Layout,
    dma_buf: Option<Arc<dyn DmaBuf>>,
}

impl Lease {
    pub fn dma_buf(&self) -> Option<&dyn DmaBuf> {
        self.dma_buf.as_deref()
    }

    pub fn id(&self) -> u32 {
        self.surface.id
    }

    pub fn size(&self) -> [u32; 2] {
        self.layout.size
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// Whether two leases hold the same surface (one decode shared, nothing copied).
    pub fn same(&self, other: &Lease) -> bool {
        Arc::ptr_eq(&self.surface, &other.surface)
    }

    /// Explicit grayscale conversion into a caller's already reserved RGBA8
    /// slot. A linear CPU frame is read once under its existing lease. An
    /// exported surface needs a synchronized luma readback, charged separately.
    /// Returns the number of extra readback bytes, excluding the destination.
    pub fn write_luma_rgba(&self, out: &mut [u8]) -> Result<usize, DecodeError> {
        let [width, height] = self.layout.size.map(|n| n as usize);
        let samples = width.checked_mul(height).ok_or(DecodeError::TooLarge)?;
        if samples == 0 || samples.checked_mul(4) != Some(out.len()) {
            return Err(DecodeError::TooLarge);
        }
        let mut write = |data: &[u8], stride: usize| {
            if stride < width || stride.checked_mul(height).is_none_or(|n| n > data.len()) {
                return Err(DecodeError::Malformed("Truncated luma plane".into()));
            }
            for (src, dst) in data.chunks_exact(stride).zip(out.chunks_exact_mut(width * 4)) {
                for (&luma, pixel) in src[..width].iter().zip(dst.chunks_exact_mut(4)) {
                    pixel.copy_from_slice(&[luma, luma, luma, 255]);
                }
            }
            Ok(())
        };
        if let Some(buffer) = self.dma_buf() {
            let data = buffer.sample(self.layout.size).ok_or(DecodeError::Unsupported)?;
            write(&data, width)?;
            Ok(data.len())
        } else {
            let picture = self.surface.picture.lock().map_err(|_| DecodeError::Unsupported)?;
            write(&picture.bytes, self.layout.pitch as usize)?;
            Ok(0)
        }
    }

    /// The luma at `(x, y)`, read in place.
    pub fn luma(&self, x: u32, y: u32) -> Option<u8> {
        if x >= self.layout.size[0] || y >= self.layout.size[1] {
            return None;
        }
        if let Some(shared) = self.dma_buf() {
            return shared.luma(x, y);
        }
        let at =
            usize::try_from(u64::from(y) * u64::from(self.layout.pitch) + u64::from(x)).ok()?;
        let p = self.surface.picture.lock().ok()?;
        p.bytes.get(at).copied()
    }

    /// The luma plane scaled down to `size` by sampling (a consumer's small copy, made on its own
    /// time; the surface itself is never copied whole).
    pub fn luma_sampled(&self, size: [u32; 2]) -> Option<Vec<u8>> {
        let [w, h] = self.layout.size;
        if size[0] == 0 || size[1] == 0 {
            return None;
        }
        if let Some(shared) = self.dma_buf() {
            return shared.sample(size);
        }
        let p = self.surface.picture.lock().ok()?;
        let pitch = u64::from(self.layout.pitch);
        let mut out =
            Vec::with_capacity(usize::try_from(u64::from(size[0]) * u64::from(size[1])).ok()?);
        for j in 0..size[1] {
            let y = u64::from(j) * u64::from(h) / u64::from(size[1]);
            for i in 0..size[0] {
                let x = u64::from(i) * u64::from(w) / u64::from(size[0]);
                let at = usize::try_from(y * pitch + x).ok()?;
                out.push(*p.bytes.get(at)?);
            }
        }
        Some(out)
    }
}

/// A fixed number of surfaces of a bounded size: the only memory decoded pictures take
/// (CV.R04). Nothing here spills to disk.
#[derive(Debug)]
pub struct Pool {
    surfaces: Vec<Arc<Surface>>,
    max: [u32; 2],
    surface_bytes: usize,
}

impl Pool {
    /// `count` surfaces, each large enough for an NV12 picture of `max`.
    pub fn new(count: usize, max: [u32; 2]) -> Option<Pool> {
        let layout = Layout::nv12(max)?;
        let surface_bytes = layout.bytes()?;
        let surfaces = (0..count)
            .map(|i| {
                Some(Arc::new(Surface {
                    id: u32::try_from(i).ok()?,
                    picture: Mutex::new(Picture {
                        bytes: vec![0; surface_bytes],
                    }),
                }))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Pool {
            surfaces,
            max,
            surface_bytes,
        })
    }

    pub fn count(&self) -> usize {
        self.surfaces.len()
    }

    /// Surfaces some consumer holds.
    pub fn held(&self) -> usize {
        self.surfaces
            .iter()
            .filter(|s| Arc::strong_count(s) > 1)
            .count()
    }

    /// The pool's whole memory, in bytes.
    pub fn bytes(&self) -> usize {
        self.surface_bytes.saturating_mul(self.surfaces.len())
    }

    /// Admit an exported single-object NV12 picture. Drivers may align the
    /// chroma start separately, so always retain the reported plane offsets.
    pub fn import(&self, layout: Layout, buffer: Arc<dyn DmaBuf>) -> Result<Lease, DecodeError> {
        let [w, h] = layout.size;
        if w == 0 || h == 0 || w > self.max[0] || h > self.max[1] {
            return Err(DecodeError::TooLarge);
        }
        let [y, uv] = buffer.offsets().map(u64::from);
        let pitch = u64::from(layout.pitch);
        if layout.modifier != MOD_LINEAR
            || layout.pitch % PITCH_ALIGN != 0
            || pitch < u64::from(w).next_multiple_of(2)
            || y + pitch * u64::from(h) > uv
            || uv + pitch * u64::from(h.div_ceil(2)) > buffer.length()
        {
            return Err(DecodeError::Unsupported);
        }
        let surface = self
            .surfaces
            .iter()
            .find(|slot| Arc::strong_count(slot) == 1)
            .ok_or(DecodeError::Full)?;
        Ok(Lease {
            surface: surface.clone(),
            layout,
            dma_buf: Some(buffer),
        })
    }

    /// Fills a free surface with a picture of `size` through `fill(layout, bytes)`.
    pub fn fill(
        &self,
        size: [u32; 2],
        fill: impl FnOnce(&Layout, &mut [u8]),
    ) -> Result<Lease, DecodeError> {
        if size[0] > self.max[0] || size[1] > self.max[1] || size[0] == 0 || size[1] == 0 {
            return Err(DecodeError::TooLarge);
        }
        let layout = Layout::nv12(size).ok_or(DecodeError::TooLarge)?;
        let n = layout.bytes().ok_or(DecodeError::TooLarge)?;
        let surface = self
            .surfaces
            .iter()
            .find(|s| Arc::strong_count(s) == 1)
            .ok_or(DecodeError::Full)?;
        let mut p = surface
            .picture
            .lock()
            .map_err(|_| DecodeError::Malformed("a surface's lock was poisoned".into()))?;
        let bytes = p.bytes.get_mut(..n).ok_or(DecodeError::TooLarge)?;
        fill(&layout, bytes);
        drop(p);
        Ok(Lease {
            surface: Arc::clone(surface),
            layout,
            dma_buf: None,
        })
    }
}

/// A decoder of the video path.
pub trait Decoder: Send + std::fmt::Debug {
    fn name(&self) -> &str;
    fn path(&self) -> DecodePath;
    fn supports(&self, encoding: Encoding) -> bool;
    /// Decodes one frame into a free surface of `pool`.
    fn decode(
        &mut self,
        bytes: &[u8],
        encoding: Encoding,
        pool: &Pool,
    ) -> Result<Lease, DecodeError>;
}

/// The test double of the VA-API path (see the module's text): NV12 into shared surfaces.
#[derive(Debug, Default)]
pub struct SurfaceDouble {
    /// Frames decoded.
    pub decoded: u64,
}

impl Decoder for SurfaceDouble {
    fn name(&self) -> &str {
        "VA-API surfaces (CPU double)"
    }

    fn path(&self) -> DecodePath {
        DecodePath::Hardware { modelled: true }
    }

    fn supports(&self, encoding: Encoding) -> bool {
        encoding == Encoding::Synthetic
    }

    fn decode(
        &mut self,
        bytes: &[u8],
        encoding: Encoding,
        pool: &Pool,
    ) -> Result<Lease, DecodeError> {
        if encoding != Encoding::Synthetic {
            return Err(DecodeError::Unsupported);
        }
        let frame = Synthetic::decode(bytes)?;
        let lease = pool.fill(frame.size, |layout, out| frame.render(layout, out))?;
        self.decoded = self.decoded.saturating_add(1);
        Ok(lease)
    }
}

/// The synthetic codec: a frame described by its size, a light level and where a square stands.
/// What it shows is fully determined by these, so a test knows every pixel independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Synthetic {
    pub size: [u32; 2],
    pub sequence: u64,
    /// The room's light level (0 dark to 255 bright).
    pub light: u8,
    /// The moving square's top-left pixel.
    pub square: [u32; 2],
}

impl Synthetic {
    pub const BYTES: usize = 4 + 8 + 8 + 1 + 8;

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::BYTES);
        out.extend_from_slice(&SYNTHETIC_MAGIC);
        out.extend_from_slice(&self.size[0].to_le_bytes());
        out.extend_from_slice(&self.size[1].to_le_bytes());
        out.extend_from_slice(&self.sequence.to_le_bytes());
        out.push(self.light);
        out.extend_from_slice(&self.square[0].to_le_bytes());
        out.extend_from_slice(&self.square[1].to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Synthetic, DecodeError> {
        let bad = |why: &str| DecodeError::Malformed(why.to_string());
        if bytes.len() != Self::BYTES {
            return Err(bad("a synthetic frame is 29 bytes"));
        }
        if bytes[..4] != SYNTHETIC_MAGIC {
            return Err(bad("not a synthetic frame"));
        }
        let u32_at = |at: usize| {
            let mut b = [0u8; 4];
            b.copy_from_slice(&bytes[at..at + 4]);
            u32::from_le_bytes(b)
        };
        let mut seq = [0u8; 8];
        seq.copy_from_slice(&bytes[12..20]);
        let frame = Synthetic {
            size: [u32_at(4), u32_at(8)],
            sequence: u64::from_le_bytes(seq),
            light: bytes[20],
            square: [u32_at(21), u32_at(25)],
        };
        if frame.size[0] == 0 || frame.size[1] == 0 {
            return Err(bad("a synthetic frame has a size"));
        }
        Ok(frame)
    }

    /// The luma at `(x, y)`: the light level with a gentle diagonal ramp, and the square in the
    /// light's opposite.
    pub fn luma(&self, x: u32, y: u32) -> u8 {
        let in_square = x >= self.square[0]
            && y >= self.square[1]
            && x - self.square[0] < SQUARE
            && y - self.square[1] < SQUARE;
        if in_square {
            255 - self.light
        } else {
            let ramp = ((x / 8 + y / 8) % 16) as u8;
            self.light.saturating_add(ramp)
        }
    }

    fn render(&self, layout: &Layout, out: &mut [u8]) {
        let pitch = layout.pitch as usize;
        let [w, h] = layout.size;
        for y in 0..h {
            let row = y as usize * pitch;
            for x in 0..w {
                if let Some(px) = out.get_mut(row + x as usize) {
                    *px = self.luma(x, y);
                }
            }
        }
        // Neutral chroma: the scene is grey.
        let chroma = h as usize * pitch;
        if let Some(rest) = out.get_mut(chroma..) {
            rest.fill(128);
        }
    }
}
