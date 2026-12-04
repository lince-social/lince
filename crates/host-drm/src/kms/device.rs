//! The seam between the host's rules and a KMS device: [`KmsDevice`]. The real device
//! ([`super::real::DrmDevice`]) issues the ioctls; tests use a recording mock. Everything above
//! this trait is plain logic.

use super::commit::{AtomicRequest, CommitFlags};
use super::model::KmsSnapshot;
use lince_stage::surfaces::DmabufDesc;
use lince_stage::time::Ns;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};

/// A commit took effect on a CRTC at the vblank `ts` (`CLOCK_MONOTONIC`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipEvent {
    pub crtc: u32,
    /// The CRTC's vblank counter at that vblank.
    pub sequence: u32,
    pub ts: Ns,
}

/// `DRM_EVENT_VBLANK`.
pub const EVENT_VBLANK: u32 = 0x01;
/// `DRM_EVENT_FLIP_COMPLETE`.
pub const EVENT_FLIP_COMPLETE: u32 = 0x02;
/// Size of `struct drm_event_vblank`.
pub const EVENT_VBLANK_LEN: usize = 32;

/// Parses what a read of the DRM fd returned: a sequence of `struct drm_event { u32 type; u32
/// length; }` records, of which page-flip completions (and vblank events) are
/// `struct drm_event_vblank { drm_event base; u64 user_data; u32 tv_sec; u32 tv_usec; u32
/// sequence; u32 crtc_id; }`. Unknown records are skipped by their length; a truncated record
/// ends the parse.
pub fn parse_events(buf: &[u8], out: &mut Vec<FlipEvent>) {
    let u32_at = |at: usize| -> Option<u32> {
        buf.get(at..at + 4)
            .map(|s| u32::from_ne_bytes([s[0], s[1], s[2], s[3]]))
    };
    let mut at = 0;
    while at + 8 <= buf.len() {
        let (Some(kind), Some(len)) = (u32_at(at), u32_at(at + 4)) else {
            return;
        };
        let len = len as usize;
        if len < 8 || at + len > buf.len() {
            return;
        }
        if (kind == EVENT_FLIP_COMPLETE || kind == EVENT_VBLANK) && len >= EVENT_VBLANK_LEN {
            let sec = u32_at(at + 16).unwrap_or(0);
            let usec = u32_at(at + 20).unwrap_or(0);
            let sequence = u32_at(at + 24).unwrap_or(0);
            let crtc = u32_at(at + 28).unwrap_or(0);
            out.push(FlipEvent {
                crtc,
                sequence,
                ts: u64::from(sec) * 1_000_000_000 + u64::from(usec) * 1000,
            });
        }
        at += len;
    }
}

/// Encodes a page-flip event as the kernel writes it (for the mock and tests).
pub fn encode_flip_event(e: &FlipEvent) -> [u8; EVENT_VBLANK_LEN] {
    let mut b = [0u8; EVENT_VBLANK_LEN];
    b[0..4].copy_from_slice(&EVENT_FLIP_COMPLETE.to_ne_bytes());
    b[4..8].copy_from_slice(&(EVENT_VBLANK_LEN as u32).to_ne_bytes());
    b[16..20].copy_from_slice(&((e.ts / 1_000_000_000) as u32).to_ne_bytes());
    b[20..24].copy_from_slice(&(((e.ts % 1_000_000_000) / 1000) as u32).to_ne_bytes());
    b[24..28].copy_from_slice(&e.sequence.to_ne_bytes());
    b[28..32].copy_from_slice(&e.crtc.to_ne_bytes());
    b
}

/// The planes of a framebuffer to create (`DRM_IOCTL_MODE_ADDFB2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FbPlanes {
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    /// `None`: the implicit layout (no `DRM_MODE_FB_MODIFIERS`).
    pub modifier: Option<u64>,
    pub handles: [u32; 4],
    pub pitches: [u32; 4],
    pub offsets: [u32; 4],
}

/// CPU-visible memory of a dumb buffer.
pub enum Pixels {
    /// The mock's memory.
    Heap(Vec<u8>),
    /// A mapping of the buffer.
    Mapped(super::real::MmapRegion),
}

impl std::fmt::Debug for Pixels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Pixels::Heap(v) => write!(f, "Pixels::Heap({} bytes)", v.len()),
            Pixels::Mapped(m) => write!(f, "Pixels::Mapped({} bytes)", m.len()),
        }
    }
}

impl Pixels {
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        match self {
            Pixels::Heap(v) => v,
            Pixels::Mapped(m) => m.bytes_mut(),
        }
    }
}

/// A linear, CPU-written buffer (`DRM_IOCTL_MODE_CREATE_DUMB`), 32 bits per pixel: the cursor
/// image, and the check tool's frames.
#[derive(Debug)]
pub struct DumbBuffer {
    pub handle: u32,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub pixels: Pixels,
}

impl DumbBuffer {
    /// The planes of a framebuffer over this buffer.
    pub fn fb_planes(&self, fourcc: u32) -> FbPlanes {
        FbPlanes {
            width: self.width,
            height: self.height,
            fourcc,
            modifier: None,
            handles: [self.handle, 0, 0, 0],
            pitches: [self.pitch, 0, 0, 0],
            offsets: [0; 4],
        }
    }
}

/// What the host needs from a KMS device. Every method is non-blocking except `snapshot` with a
/// forced probe and a commit without `nonblock`, which only the helper thread makes.
pub trait KmsDevice: Send + Sync {
    /// Reads every resource. `force_probe` re-detects connectors and reads their EDID (master
    /// only, slow: the helper thread's job); without it the kernel's last result is returned.
    fn snapshot(&self, force_probe: bool) -> io::Result<KmsSnapshot>;
    fn create_blob(&self, data: &[u8]) -> io::Result<u32>;
    fn destroy_blob(&self, id: u32);
    /// A GEM handle for a dmabuf.
    fn prime_import(&self, fd: BorrowedFd<'_>) -> io::Result<u32>;
    fn gem_close(&self, handle: u32);
    fn add_fb(&self, fb: &FbPlanes) -> io::Result<u32>;
    fn remove_fb(&self, fb: u32);
    fn commit(&self, req: &AtomicRequest, flags: CommitFlags) -> io::Result<()>;
    /// Appends the events waiting on the fd; returns at once when there are none.
    fn read_events(&self, out: &mut Vec<FlipEvent>) -> io::Result<()>;
    /// The fd that becomes readable when an event waits (for the host's epoll set).
    fn event_fd(&self) -> BorrowedFd<'_>;
    /// The vblank counter and time of the CRTC's last vblank, without waiting.
    fn vblank_time(&self, crtc_index: usize) -> io::Result<(u32, Ns)>;
    fn create_dumb(&self, width: u32, height: u32) -> io::Result<DumbBuffer>;
    fn destroy_dumb(&self, buffer: DumbBuffer);
}

/// Creates a framebuffer over a dmabuf: each plane's fd becomes a GEM handle (planes of one
/// buffer share it), `ADDFB2` with the modifier, then the handles are closed (the framebuffer
/// holds its own reference).
pub fn import_dmabuf_fb(dev: &dyn KmsDevice, desc: &DmabufDesc) -> io::Result<u32> {
    if desc.planes.is_empty() || desc.planes.len() > 4 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a framebuffer has 1 to 4 planes",
        ));
    }
    let mut handles = [0u32; 4];
    let mut pitches = [0u32; 4];
    let mut offsets = [0u32; 4];
    let mut opened: Vec<u32> = Vec::with_capacity(4);
    let mut result = Ok(());
    for (i, p) in desc.planes.iter().enumerate() {
        match dev.prime_import(p.fd.as_fd()) {
            Ok(h) => {
                handles[i] = h;
                pitches[i] = p.stride;
                offsets[i] = p.offset;
                if !opened.contains(&h) {
                    opened.push(h);
                }
            }
            Err(e) => {
                result = Err(e);
                break;
            }
        }
    }
    let fb = result.and_then(|()| {
        let modifier = (desc.modifier != super::formats::MOD_INVALID).then_some(desc.modifier);
        dev.add_fb(&FbPlanes {
            width: desc.width,
            height: desc.height,
            fourcc: desc.fourcc,
            modifier,
            handles,
            pitches,
            offsets,
        })
    });
    for h in opened {
        dev.gem_close(h);
    }
    fb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_flip_events_parse_with_their_crtc_and_monotonic_time() {
        let a = FlipEvent {
            crtc: 101,
            sequence: 4242,
            ts: 12_345_678_000,
        };
        let b = FlipEvent {
            crtc: 100,
            sequence: 7,
            ts: 99_000_001_000,
        };
        let mut buf = Vec::new();
        buf.extend_from_slice(&encode_flip_event(&a));
        buf.extend_from_slice(&0x8000_0001u32.to_ne_bytes());
        buf.extend_from_slice(&12u32.to_ne_bytes());
        buf.extend_from_slice(&[0; 4]);
        buf.extend_from_slice(&encode_flip_event(&b));
        let mut out = Vec::new();
        parse_events(&buf, &mut out);
        assert_eq!(out, vec![a, b]);
    }

    #[test]
    fn a_truncated_record_ends_the_parse() {
        let a = FlipEvent {
            crtc: 1,
            sequence: 1,
            ts: 1_000,
        };
        let mut buf = encode_flip_event(&a).to_vec();
        buf.extend_from_slice(&encode_flip_event(&a)[..20]);
        let mut out = Vec::new();
        parse_events(&buf, &mut out);
        assert_eq!(out.len(), 1);
        let mut zero = [0u8; 16];
        zero[0..4].copy_from_slice(&EVENT_FLIP_COMPLETE.to_ne_bytes());
        out.clear();
        parse_events(&zero, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn microseconds_become_nanoseconds() {
        let e = FlipEvent {
            crtc: 3,
            sequence: 9,
            ts: 5_000_123_000,
        };
        let mut out = Vec::new();
        parse_events(&encode_flip_event(&e), &mut out);
        assert_eq!(out[0].ts, 5_000_123_000);
    }
}
