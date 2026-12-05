//! Block-compressed textures for tile payloads (D05.2, RP.R2): colour as BC7 and two-channel data
//! (normal maps) as BC5, both 16 bytes per 4 × 4 block — one byte a texel against four for RGBA8.
//!
//! No KTX2 or Basis transcoder is in the locked crates, so this writes the GPU blocks directly: a
//! BC7 encoder using mode 6 only (one subset, RGBA endpoints of 7 bits plus a shared bit, 4-bit
//! indices), endpoints from the block's box inset by a sixteenth, each texel taking its nearest
//! palette entry; and a BC5 encoder of two BC4 channels, each with the eight-value palette. The
//! decoders are here for checks and for a reader without the formats.

/// A texture's format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// sRGB colour with alpha, as BC7 (`BC7_SRGB_BLOCK`).
    Bc7,
    /// Two unsigned channels, as BC5 (`BC5_UNORM_BLOCK`).
    Bc5,
}

impl Format {
    /// Bytes per texel of the uncompressed source: RGBA8 for colour, RG8 for two channels.
    pub const fn source_bytes_per_texel(self) -> usize {
        match self {
            Format::Bc7 => 4,
            Format::Bc5 => 2,
        }
    }
}

/// A block-compressed image of one level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texture {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    /// 16-byte blocks, row by row.
    pub blocks: Vec<u8>,
}

impl Texture {
    /// Bytes of the source this replaces.
    pub fn source_bytes(&self) -> usize {
        self.width as usize * self.height as usize * self.format.source_bytes_per_texel()
    }

    /// Blocks across and down.
    pub fn block_dims(&self) -> (usize, usize) {
        (
            (self.width as usize).div_ceil(4),
            (self.height as usize).div_ceil(4),
        )
    }
}

/// BC7 mode 6's interpolation weights (of 64).
const WEIGHTS4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// The 4 × 4 block at block `(bx, by)` of an image `width` × `height` with `channels` bytes a
/// texel, edges repeated.
fn gather<const C: usize>(
    texels: &[u8],
    width: usize,
    height: usize,
    bx: usize,
    by: usize,
) -> [[u8; C]; 16] {
    let mut out = [[0u8; C]; 16];
    for (i, px) in out.iter_mut().enumerate() {
        let x = (bx * 4 + i % 4).min(width - 1);
        let y = (by * 4 + i / 4).min(height - 1);
        let at = (y * width + x) * C;
        px.copy_from_slice(&texels[at..at + C]);
    }
    out
}

/// Encodes RGBA8 texels (`width` × `height`, row by row) as BC7. `None` for an empty image or a
/// short buffer.
pub fn encode_bc7(rgba: &[u8], width: u32, height: u32) -> Option<Texture> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return None;
    }
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    let mut blocks = Vec::with_capacity(bw * bh * 16);
    for by in 0..bh {
        for bx in 0..bw {
            let px = gather::<4>(rgba, w, h, bx, by);
            blocks.extend_from_slice(&bc7_block(&px).to_le_bytes());
        }
    }
    Some(Texture {
        format: Format::Bc7,
        width,
        height,
        blocks,
    })
}

/// The palette of a mode-6 block from its 8-bit endpoints.
fn bc7_palette(e0: [u32; 4], e1: [u32; 4]) -> [[u32; 4]; 16] {
    let mut p = [[0u32; 4]; 16];
    for (entry, &w) in p.iter_mut().zip(WEIGHTS4.iter()) {
        *entry = std::array::from_fn(|c| ((64 - w) * e0[c] + w * e1[c] + 32) >> 6);
    }
    p
}

fn distance(a: [u32; 4], b: [u8; 4]) -> u32 {
    (0..4)
        .map(|c| {
            let d = a[c] as i32 - b[c] as i32;
            (d * d) as u32
        })
        .sum()
}

/// A 7-bit endpoint and its shared bit, nearest to `v`, as the 8-bit values it decodes to.
fn quantise_endpoint(v: [f32; 4]) -> ([u32; 4], [u32; 4], u32) {
    let mut best = ([0u32; 4], [0u32; 4], 0u32, f32::MAX);
    for p in 0..2u32 {
        let q: [u32; 4] =
            std::array::from_fn(|c| ((v[c] - p as f32) / 2.0).round().clamp(0.0, 127.0) as u32);
        let e = q.map(|k| (k << 1) | p);
        let err: f32 = (0..4)
            .map(|c| {
                let d = e[c] as f32 - v[c];
                d * d
            })
            .sum();
        if err < best.3 {
            best = (q, e, p, err);
        }
    }
    (best.0, best.1, best.2)
}

/// One mode-6 block.
fn bc7_block(px: &[[u8; 4]; 16]) -> u128 {
    let mut lo = [255.0f32; 4];
    let mut hi = [0.0f32; 4];
    for p in px {
        for ((l, h), &x) in lo.iter_mut().zip(hi.iter_mut()).zip(p.iter()) {
            *l = l.min(x as f32);
            *h = h.max(x as f32);
        }
    }
    let a: [f32; 4] = std::array::from_fn(|c| lo[c] + (hi[c] - lo[c]) / 16.0);
    let b: [f32; 4] = std::array::from_fn(|c| hi[c] - (hi[c] - lo[c]) / 16.0);
    let (mut q0, e0, mut p0) = quantise_endpoint(a);
    let (mut q1, e1, mut p1) = quantise_endpoint(b);
    let palette = bc7_palette(e0, e1);
    let mut idx = [0u32; 16];
    for (i, p) in px.iter().enumerate() {
        let mut best = (u32::MAX, 0u32);
        for (k, entry) in palette.iter().enumerate() {
            let d = distance(*entry, *p);
            if d < best.0 {
                best = (d, k as u32);
            }
        }
        idx[i] = best.1;
    }
    // The anchor (texel 0) is stored with three bits: its index must be below 8.
    if idx[0] >= 8 {
        std::mem::swap(&mut q0, &mut q1);
        std::mem::swap(&mut p0, &mut p1);
        for v in idx.iter_mut() {
            *v = 15 - *v;
        }
    }
    let mut w = BitWriter::default();
    w.put(1 << 6, 7);
    for (&a, &b) in q0.iter().zip(q1.iter()) {
        w.put(a, 7);
        w.put(b, 7);
    }
    w.put(p0, 1);
    w.put(p1, 1);
    w.put(idx[0], 3);
    for &v in &idx[1..] {
        w.put(v, 4);
    }
    w.bits
}

#[derive(Default)]
struct BitWriter {
    bits: u128,
    at: u32,
}

impl BitWriter {
    fn put(&mut self, v: u32, n: u32) {
        self.bits |= ((v as u128) & ((1u128 << n) - 1)) << self.at;
        self.at += n;
    }
}

struct BitReader {
    bits: u128,
    at: u32,
}

impl BitReader {
    fn take(&mut self, n: u32) -> u32 {
        let v = ((self.bits >> self.at) & ((1u128 << n) - 1)) as u32;
        self.at += n;
        v
    }
}

/// Decodes a BC7 texture made of mode-6 blocks to RGBA8; `None` when a block uses another mode.
pub fn decode_bc7(t: &Texture) -> Option<Vec<u8>> {
    if t.format != Format::Bc7 {
        return None;
    }
    let (w, h) = (t.width as usize, t.height as usize);
    let (bw, bh) = t.block_dims();
    if t.blocks.len() < bw * bh * 16 {
        return None;
    }
    let mut out = vec![0u8; w * h * 4];
    for (b, chunk) in t.blocks.chunks_exact(16).take(bw * bh).enumerate() {
        let mut word = [0u8; 16];
        word.copy_from_slice(chunk);
        let mut r = BitReader {
            bits: u128::from_le_bytes(word),
            at: 0,
        };
        if r.take(7) != 1 << 6 {
            return None;
        }
        let (mut q0, mut q1) = ([0u32; 4], [0u32; 4]);
        for (a, b) in q0.iter_mut().zip(q1.iter_mut()) {
            *a = r.take(7);
            *b = r.take(7);
        }
        let (p0, p1) = (r.take(1), r.take(1));
        let e0 = q0.map(|v| (v << 1) | p0);
        let e1 = q1.map(|v| (v << 1) | p1);
        let palette = bc7_palette(e0, e1);
        let (bx, by) = (b % bw, b / bw);
        for i in 0..16 {
            let k = r.take(if i == 0 { 3 } else { 4 }) as usize;
            let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
            if x < w && y < h {
                let at = (y * w + x) * 4;
                for (o, &v) in out[at..at + 4].iter_mut().zip(palette[k].iter()) {
                    *o = v as u8;
                }
            }
        }
    }
    Some(out)
}

/// One BC4 channel: the largest value first (the eight-value palette).
fn bc4_block(v: &[u8; 16]) -> u64 {
    let hi = *v.iter().max().unwrap_or(&0);
    let lo = *v.iter().min().unwrap_or(&0);
    let mut bits = hi as u64 | ((lo as u64) << 8);
    if hi == lo {
        return bits;
    }
    let palette = bc4_palette(hi, lo);
    for (i, &x) in v.iter().enumerate() {
        let mut best = (u32::MAX, 0u64);
        for (k, &p) in palette.iter().enumerate() {
            let d = (p as i32 - x as i32).unsigned_abs();
            if d < best.0 {
                best = (d, k as u64);
            }
        }
        bits |= best.1 << (16 + 3 * i);
    }
    bits
}

fn bc4_palette(r0: u8, r1: u8) -> [u8; 8] {
    let (a, b) = (r0 as u32, r1 as u32);
    let mut p = [0u8; 8];
    p[0] = r0;
    p[1] = r1;
    if r0 > r1 {
        for (k, e) in p.iter_mut().enumerate().skip(2) {
            let k = k as u32;
            *e = (((8 - k) * a + (k - 1) * b + 3) / 7) as u8;
        }
    } else {
        for (k, e) in p.iter_mut().enumerate().take(6).skip(2) {
            let k = k as u32;
            *e = (((6 - k) * a + (k - 1) * b + 2) / 5) as u8;
        }
        p[6] = 0;
        p[7] = 255;
    }
    p
}

/// Encodes two-channel texels (`width` × `height`, two bytes each, row by row) as BC5.
pub fn encode_bc5(rg: &[u8], width: u32, height: u32) -> Option<Texture> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rg.len() < w * h * 2 {
        return None;
    }
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    let mut blocks = Vec::with_capacity(bw * bh * 16);
    for by in 0..bh {
        for bx in 0..bw {
            let px = gather::<2>(rg, w, h, bx, by);
            for c in 0..2 {
                let ch: [u8; 16] = std::array::from_fn(|i| px[i][c]);
                blocks.extend_from_slice(&bc4_block(&ch).to_le_bytes());
            }
        }
    }
    Some(Texture {
        format: Format::Bc5,
        width,
        height,
        blocks,
    })
}

/// Decodes a BC5 texture to two bytes a texel.
pub fn decode_bc5(t: &Texture) -> Option<Vec<u8>> {
    if t.format != Format::Bc5 {
        return None;
    }
    let (w, h) = (t.width as usize, t.height as usize);
    let (bw, bh) = t.block_dims();
    if t.blocks.len() < bw * bh * 16 {
        return None;
    }
    let mut out = vec![0u8; w * h * 2];
    for (b, chunk) in t.blocks.chunks_exact(16).take(bw * bh).enumerate() {
        let (bx, by) = (b % bw, b / bw);
        for c in 0..2 {
            let mut word = [0u8; 8];
            word.copy_from_slice(&chunk[c * 8..c * 8 + 8]);
            let bits = u64::from_le_bytes(word);
            let palette = bc4_palette(bits as u8, (bits >> 8) as u8);
            for i in 0..16 {
                let k = ((bits >> (16 + 3 * i)) & 7) as usize;
                let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                if x < w && y < h {
                    out[(y * w + x) * 2 + c] = palette[k];
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn max_error(a: &[u8], b: &[u8]) -> u8 {
        a.iter()
            .zip(b)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn bc7_keeps_a_flat_colour_and_a_gradient_close_at_a_quarter_of_the_bytes() {
        let flat: Vec<u8> = (0..16 * 16).flat_map(|_| [200u8, 90, 30, 255]).collect();
        let t = encode_bc7(&flat, 16, 16).unwrap();
        assert_eq!(t.blocks.len(), 16 * 16);
        assert_eq!(t.source_bytes(), 4 * t.blocks.len());
        assert!(max_error(&decode_bc7(&t).unwrap(), &flat) <= 1);
        let ramp: Vec<u8> = (0..32 * 32)
            .flat_map(|i| {
                let (x, y) = ((i % 32) as u8, (i / 32) as u8);
                [x * 8, y * 8, 128, 255]
            })
            .collect();
        let t = encode_bc7(&ramp, 32, 32).unwrap();
        assert!(max_error(&decode_bc7(&t).unwrap(), &ramp) <= 16);
        // An odd size repeats its edges into whole blocks.
        let small: Vec<u8> = (0..5 * 3).flat_map(|_| [10u8, 20, 30, 40]).collect();
        let t = encode_bc7(&small, 5, 3).unwrap();
        assert_eq!(t.blocks.len(), 2 * 16);
        assert_eq!(decode_bc7(&t).unwrap().len(), 5 * 3 * 4);
    }

    #[test]
    fn bc5_keeps_two_channels_within_a_few_steps_at_half_the_bytes_of_rg8() {
        let rg: Vec<u8> = (0..16 * 16)
            .flat_map(|i| [(i % 16 * 16) as u8, 255 - (i / 16 * 9) as u8])
            .collect();
        let t = encode_bc5(&rg, 16, 16).unwrap();
        assert_eq!(t.blocks.len(), 16 * 16);
        assert_eq!(t.source_bytes(), 2 * t.blocks.len());
        assert!(max_error(&decode_bc5(&t).unwrap(), &rg) <= 6);
        assert!(encode_bc5(&rg, 17, 16).is_none());
    }
}
