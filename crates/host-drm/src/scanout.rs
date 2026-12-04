//! Scan-out buffers: the images an output's frames are rendered into and its primary plane
//! shows (design: `04c` C4 steps 10–11; B5). A ring per output; each buffer has a framebuffer on
//! the KMS device made once, when the ring is made.
//!
//! [`ScanoutAllocator`] is the seam:
//! - [`GpuScanout`]: images on the Stage's Vulkan device (Stage · render's `ScanoutImage`),
//!   exported as dmabufs with a modifier the primary plane accepts. The real one.
//! - [`DumbScanout`]: linear CPU buffers on the KMS device, for frames painted without the
//!   Stage (no user of it remains since the TTY check was removed).
//! - tests use a recording allocator.

use crate::kms::device::{DumbBuffer, KmsDevice, import_dmabuf_fb};
use crate::kms::formats::{MOD_INVALID, MOD_LINEAR, XRGB8888};
use lince_stage::gpu::scanout::ScanoutImage;
use lince_stage::gpu::target::{SDR_TARGET, TargetFormat};
use lince_stage::gpu::{Gpu, TargetImage};
use std::collections::HashMap;
use std::io;

/// A ring to make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RingRequest {
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    /// The modifiers allowed, best first (the allocator or its driver picks among them).
    pub modifiers: Vec<u64>,
    pub count: usize,
}

/// One buffer of a ring: its framebuffer, and the allocator's key for the image behind it.
#[derive(Debug, PartialEq, Eq)]
pub struct ScanoutBuffer {
    pub fb: u32,
    pub key: u64,
    pub width: u32,
    pub height: u32,
    /// The modifier the buffer got.
    pub modifier: u64,
}

/// Makes scan-out rings.
pub trait ScanoutAllocator {
    fn name(&self) -> &'static str;
    /// The colour formats its targets use (`Host::target_formats`).
    fn target_formats(&self) -> Vec<TargetFormat>;
    /// Of `candidates` (the primary plane's modifiers for `fourcc`), those it can make, with their
    /// memory-plane counts, best first.
    fn modifiers(&self, fourcc: u32, candidates: &[u64]) -> Vec<(u64, u32)>;
    /// `count` buffers, each with a framebuffer on `dev`.
    fn allocate(
        &mut self,
        dev: &dyn KmsDevice,
        req: &RingRequest,
    ) -> io::Result<Vec<ScanoutBuffer>>;
    /// The target a frame renders buffer `buf` into: `index` its place in the ring, `age` frames
    /// since it last held a complete frame (0: redraw everything).
    fn target(&self, buf: &ScanoutBuffer, index: u32, age: u8) -> TargetImage;
    /// Removes the framebuffer and frees the buffer. Called only once the display no longer
    /// shows it and no frame renders into it.
    fn release(&mut self, dev: &dyn KmsDevice, buf: ScanoutBuffer);
    /// CPU access to the pixels (`bytes`, `pitch`), for allocators that have it.
    fn pixels(&mut self, _buf: &ScanoutBuffer) -> Option<(&mut [u8], u32)> {
        None
    }
}

/// Scan-out images on the Stage's GPU.
pub struct GpuScanout {
    gpu: Gpu,
    images: HashMap<u64, ScanoutImage>,
    next: u64,
    format: Option<TargetFormat>,
}

impl std::fmt::Debug for GpuScanout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuScanout")
            .field("images", &self.images.len())
            .finish()
    }
}

impl GpuScanout {
    /// `gpu` must be the device of the GPU that drives the displays (`DeviceConfig` selects it
    /// by the KMS device's node).
    pub fn new(gpu: Gpu) -> GpuScanout {
        GpuScanout {
            gpu,
            images: HashMap::new(),
            next: 1,
            format: None,
        }
    }
}

impl ScanoutAllocator for GpuScanout {
    fn name(&self) -> &'static str {
        "gpu"
    }

    fn target_formats(&self) -> Vec<TargetFormat> {
        vec![self.format.unwrap_or(SDR_TARGET)]
    }

    fn modifiers(&self, fourcc: u32, candidates: &[u64]) -> Vec<(u64, u32)> {
        self.gpu.scanout_modifiers(fourcc, candidates)
    }

    fn allocate(
        &mut self,
        dev: &dyn KmsDevice,
        req: &RingRequest,
    ) -> io::Result<Vec<ScanoutBuffer>> {
        let mut out: Vec<ScanoutBuffer> = Vec::with_capacity(req.count);
        for _ in 0..req.count {
            let made = self
                .gpu
                .create_scanout_image(req.width, req.height, req.fourcc, &req.modifiers)
                .map_err(|e| io::Error::other(e.to_string()))
                .and_then(|img| {
                    let desc = img.dmabuf().map_err(|e| io::Error::other(e.to_string()))?;
                    let fb = import_dmabuf_fb(dev, &desc)?;
                    Ok((img, fb, desc.modifier))
                });
            match made {
                Ok((img, fb, modifier)) => {
                    let key = self.next;
                    self.next += 1;
                    self.format.get_or_insert(img.format());
                    self.images.insert(key, img);
                    out.push(ScanoutBuffer {
                        fb,
                        key,
                        width: req.width,
                        height: req.height,
                        modifier,
                    });
                }
                Err(e) => {
                    for b in out {
                        self.release(dev, b);
                    }
                    return Err(e);
                }
            }
        }
        Ok(out)
    }

    fn target(&self, buf: &ScanoutBuffer, index: u32, age: u8) -> TargetImage {
        match self.images.get(&buf.key) {
            Some(img) => img.target(index, age),
            None => {
                let mut t = TargetImage::null(buf.width, buf.height, 0);
                t.index = index;
                t
            }
        }
    }

    fn release(&mut self, dev: &dyn KmsDevice, buf: ScanoutBuffer) {
        dev.remove_fb(buf.fb);
        self.images.remove(&buf.key);
    }
}

/// Linear CPU buffers on the KMS device (frames painted on the CPU).
#[derive(Debug, Default)]
pub struct DumbScanout {
    bufs: HashMap<u64, DumbBuffer>,
    next: u64,
}

impl DumbScanout {
    pub fn new() -> DumbScanout {
        DumbScanout {
            bufs: HashMap::new(),
            next: 1,
        }
    }
}

impl ScanoutAllocator for DumbScanout {
    fn name(&self) -> &'static str {
        "dumb"
    }

    fn target_formats(&self) -> Vec<TargetFormat> {
        vec![SDR_TARGET]
    }

    fn modifiers(&self, fourcc: u32, candidates: &[u64]) -> Vec<(u64, u32)> {
        if fourcc != XRGB8888 {
            return Vec::new();
        }
        if candidates.contains(&MOD_LINEAR) {
            vec![(MOD_LINEAR, 1)]
        } else if candidates.contains(&MOD_INVALID) {
            vec![(MOD_INVALID, 1)]
        } else {
            Vec::new()
        }
    }

    fn allocate(
        &mut self,
        dev: &dyn KmsDevice,
        req: &RingRequest,
    ) -> io::Result<Vec<ScanoutBuffer>> {
        let mut out = Vec::with_capacity(req.count);
        for _ in 0..req.count {
            let made = dev.create_dumb(req.width, req.height).and_then(|d| {
                match dev.add_fb(&d.fb_planes(req.fourcc)) {
                    Ok(fb) => Ok((d, fb)),
                    Err(e) => {
                        dev.destroy_dumb(d);
                        Err(e)
                    }
                }
            });
            match made {
                Ok((d, fb)) => {
                    let key = self.next;
                    self.next += 1;
                    self.bufs.insert(key, d);
                    out.push(ScanoutBuffer {
                        fb,
                        key,
                        width: req.width,
                        height: req.height,
                        modifier: MOD_LINEAR,
                    });
                }
                Err(e) => {
                    for b in out {
                        self.release(dev, b);
                    }
                    return Err(e);
                }
            }
        }
        Ok(out)
    }

    fn target(&self, buf: &ScanoutBuffer, index: u32, age: u8) -> TargetImage {
        let mut t = TargetImage::null(buf.width, buf.height, age);
        t.index = index;
        t
    }

    fn release(&mut self, dev: &dyn KmsDevice, buf: ScanoutBuffer) {
        dev.remove_fb(buf.fb);
        if let Some(d) = self.bufs.remove(&buf.key) {
            dev.destroy_dumb(d);
        }
    }

    fn pixels(&mut self, buf: &ScanoutBuffer) -> Option<(&mut [u8], u32)> {
        let d = self.bufs.get_mut(&buf.key)?;
        let pitch = d.pitch;
        Some((d.pixels.bytes_mut(), pitch))
    }
}

/// The modifier tiers tried in turn when a commit with the buffers fails its test: everything
/// the plane and the allocator share (compressed first), then single-plane modifiers only, then
/// linear (DECISIONS.md H-07).
pub fn modifier_tiers(supported: &[(u64, u32)]) -> Vec<Vec<u64>> {
    let all: Vec<u64> = supported.iter().map(|m| m.0).collect();
    let single: Vec<u64> = supported.iter().filter(|m| m.1 <= 1).map(|m| m.0).collect();
    let linear: Vec<u64> = supported
        .iter()
        .filter(|m| m.0 == MOD_LINEAR || m.0 == MOD_INVALID)
        .map(|m| m.0)
        .collect();
    let mut tiers: Vec<Vec<u64>> = Vec::new();
    for t in [all, single, linear] {
        if !t.is_empty() && !tiers.contains(&t) {
            tiers.push(t);
        }
    }
    tiers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kms::formats::{I915_X_TILED, I915_Y_TILED, I915_Y_TILED_GEN12_RC_CCS};

    #[test]
    fn tiers_go_from_compressed_to_single_plane_to_linear() {
        let s = [
            (I915_Y_TILED_GEN12_RC_CCS, 2),
            (I915_Y_TILED, 1),
            (I915_X_TILED, 1),
            (MOD_LINEAR, 1),
        ];
        assert_eq!(
            modifier_tiers(&s),
            vec![
                vec![
                    I915_Y_TILED_GEN12_RC_CCS,
                    I915_Y_TILED,
                    I915_X_TILED,
                    MOD_LINEAR
                ],
                vec![I915_Y_TILED, I915_X_TILED, MOD_LINEAR],
                vec![MOD_LINEAR]
            ]
        );
        assert_eq!(modifier_tiers(&[(MOD_LINEAR, 1)]), vec![vec![MOD_LINEAR]]);
        assert!(modifier_tiers(&[]).is_empty());
    }

    #[test]
    fn dumb_buffers_offer_linear_only() {
        let d = DumbScanout::new();
        assert_eq!(
            d.modifiers(XRGB8888, &[I915_X_TILED, MOD_LINEAR]),
            vec![(MOD_LINEAR, 1)]
        );
        assert_eq!(
            d.modifiers(XRGB8888, &[MOD_INVALID]),
            vec![(MOD_INVALID, 1)]
        );
        assert!(d.modifiers(XRGB8888, &[I915_X_TILED]).is_empty());
    }
}
