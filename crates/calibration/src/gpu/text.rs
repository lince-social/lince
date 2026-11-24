//! GPU text data for the three text paths of `04c` C6: curve and band buffers for analytic coverage from
//! outlines (the published Slug method: quadratic curves, horizontal and vertical bands, one ray per axis),
//! and R8 atlases for the exact (hinted, four sub-pixel bins) and ladder (unhinted, one bin) paths.
//!
//! Also a CPU reference of the curve fragment program, used to check the GPU output and to report the
//! fragment mix (iterations per fragment; inside, edge and empty fragments) of the measured pages.

use crate::font::{Bitmap, FontData, GlyphOutline, Hint, PageGlyph, SkrifaZeno, outline_em};
use bytemuck::{Pod, Zeroable};
use std::collections::HashMap;

pub const NONE: u32 = 0xFFFF_FFFF;
pub const ATLAS_SIZE: u32 = 2048;
const GUTTER: u32 = 2;
/// Bucket ppem of the size ladder: 64 · 2^(−k/2), k = 7 … 0 (`04c` C6.2).
pub const LADDER_PPEM: [f32; 8] = [5.656_854, 8.0, 11.313_708, 16.0, 22.627_417, 32.0, 45.254_834, 64.0];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct GlyphInfoGpu {
    /// x0, y0, x1, y1 of the outline in em units, y down.
    pub bbox: [f32; 4],
    /// Index of this glyph's band headers in the band buffer.
    pub band_base: u32,
    /// Horizontal band count in the low 16 bits, vertical band count in the high 16 bits.
    pub nbands: u32,
    pub g_local: u32,
    pub pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, Default)]
pub struct RasterEntryGpu {
    /// Atlas x in the low 16 bits, y in the high 16 bits.
    pub xy: u32,
    /// Width in the low 16 bits, height in the high 16 bits.
    pub wh: u32,
    /// Bearing: left (i16) in the low 16 bits, top (i16, pixels above the baseline) in the high 16 bits.
    pub bearing: u32,
    /// Atlas page (texture index) in the low 16 bits, valid flag in bit 16.
    pub page_valid: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct FontInstGpu {
    pub size: f32,
    pub inv_upem: f32,
    pub face: u32,
    pub pad: u32,
}

pub struct GlyphSet {
    /// slot → glyph id
    pub gids: Vec<u32>,
    pub slot_of: HashMap<u32, u32>,
    pub outlines: Vec<GlyphOutline>,
    /// Curve strips: entry i holds (p1.xy, p2.xy); p3 is the xy of entry i + 1. One extra entry ends a contour.
    pub curves: Vec<[f32; 4]>,
    pub bands: Vec<u32>,
    pub info: Vec<GlyphInfoGpu>,
    pub max_bands: u32,
}

impl GlyphSet {
    /// Collect the distinct glyphs of `pages` and build their curve and band data.
    pub fn build(font: &FontData, pages: &[&[PageGlyph]], max_bands: u32) -> Self {
        let fref = font.font();
        let upem = font.upem();
        let mut gids = Vec::new();
        let mut slot_of = HashMap::new();
        for page in pages {
            for g in page.iter() {
                if !slot_of.contains_key(&g.gid) {
                    slot_of.insert(g.gid, gids.len() as u32);
                    gids.push(g.gid);
                }
            }
        }
        let mut set = Self { gids, slot_of, outlines: Vec::new(), curves: Vec::new(), bands: Vec::new(), info: Vec::new(), max_bands };
        for slot in 0..set.gids.len() {
            let outline = outline_em(&fref, set.gids[slot], upem).unwrap_or_default();
            set.push_glyph(slot as u32, &outline);
            set.outlines.push(outline);
        }
        set
    }

    fn push_glyph(&mut self, slot: u32, outline: &GlyphOutline) {
        // Curve strips.
        let mut curve_ids: Vec<u32> = Vec::new();
        for contour in &outline.contours {
            for q in contour {
                curve_ids.push(self.curves.len() as u32);
                self.curves.push([q.p1[0], q.p1[1], q.p2[0], q.p2[1]]);
            }
            if let Some(last) = contour.last() {
                self.curves.push([last.p3[0], last.p3[1], last.p3[0], last.p3[1]]);
            }
        }
        let quads: Vec<_> = outline.contours.iter().flatten().copied().collect();
        let n = quads.len() as u32;
        let nb = (n.div_ceil(2)).clamp(1, self.max_bands);
        let (nh, nv) = (nb, nb);
        let [x0, y0, x1, y1] = if n == 0 { [0.0, 0.0, 0.0, 0.0] } else { outline.bbox };
        let band_base = self.bands.len() as u32;
        // Headers first (nh horizontal, then nv vertical), lists after.
        self.bands.resize((band_base + nh + nv) as usize, 0);
        let eps = 1.0 / 4096.0;
        for axis in 0..2usize {
            // axis 0: horizontal bands (split along y, ray along +x); axis 1: vertical bands (split along x, ray along +y).
            let (lo, hi, count) = if axis == 0 { (y0, y1, nh) } else { (x0, x1, nv) };
            let across = 1 - axis; // the coordinate the band is split along
            for bi in 0..count {
                let b0 = lo + (hi - lo) * bi as f32 / count as f32 - eps;
                let b1 = lo + (hi - lo) * (bi + 1) as f32 / count as f32 + eps;
                let mut list: Vec<(f32, u32)> = Vec::new();
                for (k, q) in quads.iter().enumerate() {
                    let c = [q.p1[across], q.p2[across], q.p3[across]];
                    let (cmin, cmax) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
                    if cmax < b0 || cmin > b1 {
                        continue;
                    }
                    // A straight segment parallel to the ray never crosses it.
                    if c[0] == c[1] && c[1] == c[2] {
                        continue;
                    }
                    let along = [q.p1[axis], q.p2[axis], q.p3[axis]];
                    let amax = along[0].max(along[1]).max(along[2]);
                    list.push((amax, curve_ids[k]));
                }
                // Descending by the largest coordinate along the ray: the loop stops at the first curve that
                // lies entirely behind the pixel.
                list.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
                let header_index = (band_base + if axis == 0 { bi } else { nh + bi }) as usize;
                let rel = self.bands.len() as u32 - band_base;
                assert!(rel < (1 << 20) && list.len() < (1 << 12), "band data out of range");
                self.bands[header_index] = ((list.len() as u32) << 20) | rel;
                self.bands.extend(list.iter().map(|(_, id)| *id));
            }
        }
        self.info.push(GlyphInfoGpu { bbox: [x0, y0, x1, y1], band_base, nbands: nh | (nv << 16), g_local: slot, pad: 0 });
    }

    /// CPU reference of the curve fragment program (same arithmetic, in f32). `em` is the sample position in em
    /// units, `ppe` the pixels per em on each axis. Returns coverage and the loop iterations of the two rays.
    pub fn coverage_ref(&self, slot: u32, em: [f32; 2], ppe: [f32; 2]) -> (f32, u32, u32) {
        let gi = &self.info[slot as usize];
        let nh = gi.nbands & 0xFFFF;
        let nv = gi.nbands >> 16;
        let bscale = [nv as f32 / (gi.bbox[2] - gi.bbox[0]).max(1e-9), nh as f32 / (gi.bbox[3] - gi.bbox[1]).max(1e-9)];
        let bx = (((em[0] - gi.bbox[0]) * bscale[0]).clamp(0.0, nv as f32 - 1.0)) as u32;
        let by = (((em[1] - gi.bbox[1]) * bscale[1]).clamp(0.0, nh as f32 - 1.0)) as u32;
        let sat = |v: f32| v.clamp(0.0, 1.0);
        let mut cov = [0.0f32; 2];
        let mut wgt = [0.0f32; 2];
        let mut iters = [0u32; 2];
        for axis in 0..2usize {
            let header = self.bands[(gi.band_base + if axis == 0 { by } else { nh + bx }) as usize];
            let count = header >> 20;
            let off = gi.band_base + (header & 0xF_FFFF);
            let (u, v) = (axis, 1 - axis); // u: along the ray, v: across
            for k in 0..count {
                let ci = self.bands[(off + k) as usize] as usize;
                let a = self.curves[ci];
                let b = self.curves[ci + 1];
                let p1 = [a[0] - em[0], a[1] - em[1]];
                let p2 = [a[2] - em[0], a[3] - em[1]];
                let p3 = [b[0] - em[0], b[1] - em[1]];
                iters[axis] += 1;
                if p1[u].max(p2[u]).max(p3[u]) * ppe[u] < -0.5 {
                    break;
                }
                let shift = (if p1[v] > 0.0 { 2 } else { 0 }) + (if p2[v] > 0.0 { 4 } else { 0 }) + (if p3[v] > 0.0 { 8 } else { 0 });
                let code = (0x2E74u32 >> shift) & 3;
                if code != 0 {
                    let au = p1[u] - p2[u] * 2.0 + p3[u];
                    let av = p1[v] - p2[v] * 2.0 + p3[v];
                    let bu = p1[u] - p2[u];
                    let bv = p1[v] - p2[v];
                    let ra = 1.0 / av;
                    let d = (bv * bv - av * p1[v]).max(0.0).sqrt();
                    let mut t1 = (bv - d) * ra;
                    let mut t2 = (bv + d) * ra;
                    if av.abs() < 1.0 / 65536.0 {
                        t1 = p1[v] * 0.5 / bv;
                        t2 = t1;
                    }
                    let c1 = ((au * t1 - bu * 2.0) * t1 + p1[u]) * ppe[u];
                    let c2 = ((au * t2 - bu * 2.0) * t2 + p1[u]) * ppe[u];
                    // The vertical ray accumulates with the opposite sign so both rays measure the same winding.
                    let s = if axis == 0 { 1.0 } else { -1.0 };
                    if code & 1 != 0 {
                        cov[axis] += s * sat(c1 + 0.5);
                        wgt[axis] = wgt[axis].max(sat(1.0 - c1.abs() * 2.0));
                    }
                    if code > 1 {
                        cov[axis] -= s * sat(c2 + 0.5);
                        wgt[axis] = wgt[axis].max(sat(1.0 - c2.abs() * 2.0));
                    }
                }
            }
        }
        let blended = (cov[0] * wgt[0] + cov[1] * wgt[1]).abs() / (wgt[0] + wgt[1]).max(1.0 / 65536.0);
        (sat(blended.max(cov[0].abs().min(cov[1].abs()))), iters[0], iters[1])
    }
}

// ── atlases ─────────────────────────────────────────────────────────────────────────────────────────────────

pub struct AtlasPage {
    pub pixels: Vec<u8>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
}

impl AtlasPage {
    pub fn new() -> Self {
        Self { pixels: vec![0; (ATLAS_SIZE * ATLAS_SIZE) as usize], shelf_x: GUTTER, shelf_y: GUTTER, shelf_h: 0 }
    }

    /// Shelf packing with a two-texel gutter (the ladder path samples up to 1.19 texels outside a raster).
    /// Returns the top-left texel, or None when the page is full.
    pub fn place(&mut self, bm: &Bitmap) -> Option<(u32, u32)> {
        if self.shelf_x + bm.width + GUTTER > ATLAS_SIZE {
            self.shelf_x = GUTTER;
            self.shelf_y += self.shelf_h + GUTTER;
            self.shelf_h = 0;
        }
        if self.shelf_y + bm.height + GUTTER > ATLAS_SIZE {
            return None;
        }
        let (x, y) = (self.shelf_x, self.shelf_y);
        for row in 0..bm.height {
            let src = (row * bm.width) as usize;
            let dst = ((y + row) * ATLAS_SIZE + x) as usize;
            self.pixels[dst..dst + bm.width as usize].copy_from_slice(&bm.data[src..src + bm.width as usize]);
        }
        self.shelf_x += bm.width + GUTTER;
        self.shelf_h = self.shelf_h.max(bm.height);
        Some((x, y))
    }
}

/// Rasterise every glyph of `set` at `ppem` with `bins` horizontal sub-pixel positions into `page`
/// (texture index `page_index`), appending `bins` entries per glyph to `entries`. Returns the base index.
pub fn fill_raster_set(
    font: &FontData,
    set: &GlyphSet,
    ppem: f32,
    bins: u32,
    hint: Hint,
    page: &mut AtlasPage,
    page_index: u32,
    entries: &mut Vec<RasterEntryGpu>,
) -> u32 {
    let base = entries.len() as u32;
    let fref = font.font();
    let mut raster = SkrifaZeno::new(&fref, ppem, hint);
    let mut bm = Bitmap::default();
    for &gid in &set.gids {
        let has_outline = raster.outline(gid);
        for bin in 0..bins {
            if !has_outline {
                entries.push(RasterEntryGpu::default());
                continue;
            }
            raster.raster(bin as f32 / bins as f32, &mut bm);
            if bm.width == 0 || bm.height == 0 {
                entries.push(RasterEntryGpu::default());
                continue;
            }
            let (x, y) = page.place(&bm).expect("atlas page full: raise ATLAS_SIZE");
            entries.push(RasterEntryGpu {
                xy: x | (y << 16),
                wh: bm.width | (bm.height << 16),
                bearing: (bm.left as i16 as u16 as u32) | ((bm.top as i16 as u16 as u32) << 16),
                page_valid: page_index | (1 << 16),
            });
        }
    }
    base
}
