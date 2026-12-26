use std::sync::{Arc, Mutex};

use super::Encoding;

pub const SYNTHETIC_MIME: &str = "video/x-lince-synthetic";
pub const SYNTHETIC_MAGIC: [u8; 4] = *b"LSYN";
pub const SQUARE: u32 = 64;
pub const PITCH_ALIGN: u32 = 64;
pub const MOD_LINEAR: u64 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodePath {
    Hardware { modelled: bool },
    Cpu,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Unsupported,
    Malformed(String),
    Full,
    TooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub size: [u32; 2],
    pub pitch: u32,
    pub modifier: u64,
}

impl Layout {
    pub fn nv12(size: [u32; 2]) -> Option<Layout> {
        let pitch = size[0].checked_add(PITCH_ALIGN - 1)? / PITCH_ALIGN * PITCH_ALIGN;
        Some(Layout {
            size,
            pitch,
            modifier: MOD_LINEAR,
        })
    }

    pub fn bytes(&self) -> Option<usize> {
        let rows = u64::from(self.size[1]).checked_add(u64::from(self.size[1].div_ceil(2)))?;
        usize::try_from(rows.checked_mul(u64::from(self.pitch))?).ok()
    }
}

struct Picture {
    bytes: Vec<u8>,
}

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

pub trait DmaBuf: Send + Sync + std::fmt::Debug {
    #[cfg(target_os = "linux")]
    fn fd(&self) -> std::os::fd::BorrowedFd<'_>;
    fn offsets(&self) -> [u32; 2];
    fn length(&self) -> u64;
    fn sample(&self, size: [u32; 2]) -> Option<Vec<u8>>;
    fn luma(&self, x: u32, y: u32) -> Option<u8>;
}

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

    pub fn same(&self, other: &Lease) -> bool {
        Arc::ptr_eq(&self.surface, &other.surface)
    }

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

#[derive(Debug)]
pub struct Pool {
    surfaces: Vec<Arc<Surface>>,
    max: [u32; 2],
    surface_bytes: usize,
}

impl Pool {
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

    pub fn held(&self) -> usize {
        self.surfaces
            .iter()
            .filter(|s| Arc::strong_count(s) > 1)
            .count()
    }

    pub fn bytes(&self) -> usize {
        self.surface_bytes.saturating_mul(self.surfaces.len())
    }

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

pub trait Decoder: Send + std::fmt::Debug {
    fn name(&self) -> &str;
    fn path(&self) -> DecodePath;
    fn supports(&self, encoding: Encoding) -> bool;
    fn decode(
        &mut self,
        bytes: &[u8],
        encoding: Encoding,
        pool: &Pool,
    ) -> Result<Lease, DecodeError>;
}

#[derive(Debug, Default)]
pub struct SurfaceDouble {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Synthetic {
    pub size: [u32; 2],
    pub sequence: u64,
    pub light: u8,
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
        let chroma = h as usize * pitch;
        if let Some(rest) = out.get_mut(chroma..) {
            rest.fill(128);
        }
    }
}
