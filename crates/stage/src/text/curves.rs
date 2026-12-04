//! Curve data for the outline path (design: `04c` C6.1 "CURVE", `02c` §7.2 "Curve path": the
//! Slug method, dedicated to the public domain in March 2026).
//!
//! A glyph's outline becomes quadratic Bézier curves in font units, split into horizontal and
//! vertical bands. For a fragment at em-space point `q` the shader casts a ray along +x through
//! the curves of the horizontal band that holds `q`, and a ray along +y through those of the
//! vertical band; every crossing contributes a fraction of a pixel by how far it lies from `q`
//! (a one-pixel box filter along the ray), signed by the curve's direction; the two coverages are
//! combined by how close their crossings are. Exact at any scale and rotation; no raster, so a
//! glyph has it as soon as its data is built (invariant T2).
//!
//! Layout in 32-bit words, offsets relative to the glyph's first word:
//!
//! ```text
//! w0                 n_curves:16 | n_h:8 | n_v:8
//! w1                 offset of the curves
//! w2, w3             the band box: (x0:16 | y0:16), (x1:16 | y1:16), i16 font units
//! w4 .. 4+n_h        horizontal bands: offset of its index list:16 | count:16  (curves by descending max x)
//! .. +n_v            vertical bands, likewise (curves by descending max y)
//! index lists        one curve number per word
//! curves             3 words per curve: p1, p2, p3 as (x:16 | y:16), i16 in half font units
//! ```
//!
//! Bands split the outline's own box evenly, so the data needs nothing from elsewhere.
//! [`coverage`] is the shader's algorithm in Rust, for tests; `shaders/prim.wgsl` carries the
//! same lines.

use super::font::{FaceId, FontDb};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{GlyphId, MetadataProvider};

/// Most bands per direction.
pub const MAX_BANDS: usize = 8;
/// Curves per band the builder aims for.
const CURVES_PER_BAND: usize = 4;

/// One quadratic curve in font units: start, control, end.
pub type Quad = [[f32; 2]; 3];

/// Collects an outline as quadratic curves. Lines become quadratics with the control point at the
/// middle; cubics are split into quadratics by their midpoints.
#[derive(Default)]
struct QuadPen {
    quads: Vec<Quad>,
    start: [f32; 2],
    at: [f32; 2],
}

impl QuadPen {
    fn push(&mut self, c: [f32; 2], to: [f32; 2]) {
        if to != self.at || c != self.at {
            self.quads.push([self.at, c, to]);
        }
        self.at = to;
    }

    fn cubic(&mut self, p0: [f32; 2], c1: [f32; 2], c2: [f32; 2], p3: [f32; 2], depth: u32) {
        let q = [
            (3.0 * (c1[0] + c2[0]) - p0[0] - p3[0]) * 0.25,
            (3.0 * (c1[1] + c2[1]) - p0[1] - p3[1]) * 0.25,
        ];
        let err = ((p3[0] - 3.0 * c2[0] + 3.0 * c1[0] - p0[0]).powi(2)
            + (p3[1] - 3.0 * c2[1] + 3.0 * c1[1] - p0[1]).powi(2))
        .sqrt();
        if depth >= 4 || err < 2.0 {
            self.push(q, p3);
            return;
        }
        let mid = |a: [f32; 2], b: [f32; 2]| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let (p01, p12, p23) = (mid(p0, c1), mid(c1, c2), mid(c2, p3));
        let (p012, p123) = (mid(p01, p12), mid(p12, p23));
        let m = mid(p012, p123);
        self.cubic(p0, p01, p012, m, depth + 1);
        self.cubic(m, p123, p23, p3, depth + 1);
    }
}

impl OutlinePen for QuadPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = [x, y];
        self.at = [x, y];
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let mid = [(self.at[0] + x) * 0.5, (self.at[1] + y) * 0.5];
        self.push(mid, [x, y]);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.push([cx0, cy0], [x, y]);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let p0 = self.at;
        self.cubic(p0, [cx0, cy0], [cx1, cy1], [x, y], 0);
    }

    fn close(&mut self) {
        if self.at != self.start {
            let s = self.start;
            self.line_to(s[0], s[1]);
        }
    }
}

/// The outline of a glyph as quadratic curves in font units; empty for a glyph without one.
pub fn outline(db: &FontDb, face: FaceId, gid: u16) -> Vec<Quad> {
    let Some(f) = db.face(face) else {
        return Vec::new();
    };
    let Ok(font) = skrifa::FontRef::from_index(&f.data, f.index) else {
        return Vec::new();
    };
    let outlines = font.outline_glyphs();
    let Some(glyph) = outlines.get(GlyphId::new(gid as u32)) else {
        return Vec::new();
    };
    let mut pen = QuadPen::default();
    let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
    if glyph.draw(settings, &mut pen).is_err() {
        return Vec::new();
    }
    pen.quads
}

fn pack(p: [f32; 2]) -> u32 {
    let h =
        |v: f32| ((v * 2.0).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16) as u16 as u32;
    h(p[0]) | (h(p[1]) << 16)
}

fn unpack(w: u32) -> [f32; 2] {
    [
        (w as u16 as i16) as f32 * 0.5,
        ((w >> 16) as u16 as i16) as f32 * 0.5,
    ]
}

/// The box of an outline in whole font units, rounded outward.
fn extent(quads: &[Quad]) -> [i16; 4] {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in quads.iter().flatten() {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    let c = |v: f32| v.clamp(i16::MIN as f32, i16::MAX as f32) as i16;
    [c(x0.floor()), c(y0.floor()), c(x1.ceil()), c(y1.ceil())]
}

/// Encodes curves into the word layout above, banded over the outline's own box. `None` for an
/// empty outline.
pub fn encode(quads: &[Quad]) -> Option<Vec<u32>> {
    if quads.is_empty() {
        return None;
    }
    let n = quads.len().min(u16::MAX as usize);
    let quads = &quads[..n];
    let bbox = extent(quads);
    let bands = n.div_ceil(CURVES_PER_BAND).clamp(1, MAX_BANDS);
    let mut lists: [Vec<Vec<u32>>; 2] = [vec![Vec::new(); bands], vec![Vec::new(); bands]];
    for (axis, list) in lists.iter_mut().enumerate() {
        let (split, along) = if axis == 0 { (1, 0) } else { (0, 1) };
        let (lo, hi) = if axis == 0 {
            (bbox[1] as f32, bbox[3] as f32)
        } else {
            (bbox[0] as f32, bbox[2] as f32)
        };
        let size = ((hi - lo) / bands as f32).max(1e-3);
        for (k, q) in quads.iter().enumerate() {
            let cmin = q[0][split].min(q[1][split]).min(q[2][split]);
            let cmax = q[0][split].max(q[1][split]).max(q[2][split]);
            if cmax - cmin < 1e-6 {
                continue;
            }
            let b0 = (((cmin - lo) / size).floor().max(0.0) as usize).min(bands - 1);
            let b1 = (((cmax - lo) / size).floor().max(0.0) as usize).min(bands - 1);
            for band in list.iter_mut().take(b1 + 1).skip(b0) {
                band.push(k as u32);
            }
        }
        for band in list.iter_mut() {
            band.sort_by(|&a, &b| {
                let ma = quads[a as usize]
                    .iter()
                    .map(|p| p[along])
                    .fold(f32::MIN, f32::max);
                let mb = quads[b as usize]
                    .iter()
                    .map(|p| p[along])
                    .fold(f32::MIN, f32::max);
                mb.total_cmp(&ma)
            });
        }
    }
    let header = 4 + 2 * bands;
    let indices: usize = lists.iter().flatten().map(Vec::len).sum();
    let curves_at = header + indices;
    if curves_at + 3 * n > u16::MAX as usize {
        return None;
    }
    let mut out = Vec::with_capacity(curves_at + 3 * n);
    out.push(n as u32 | ((bands as u32) << 16) | ((bands as u32) << 24));
    out.push(curves_at as u32);
    out.push(bbox[0] as u16 as u32 | ((bbox[1] as u16 as u32) << 16));
    out.push(bbox[2] as u16 as u32 | ((bbox[3] as u16 as u32) << 16));
    let mut cursor = header;
    for band in lists.iter().flatten() {
        out.push(cursor as u32 | ((band.len() as u32) << 16));
        cursor += band.len();
    }
    for band in lists.iter().flatten() {
        out.extend_from_slice(band);
    }
    for q in quads {
        out.extend(q.iter().map(|&p| pack(p)));
    }
    Some(out)
}

/// The curves of a glyph, built from its outline. `None` for a glyph without one.
pub fn build(db: &FontDb, face: FaceId, gid: u16) -> Option<Vec<u32>> {
    encode(&outline(db, face, gid))
}

/// The two crossings of the ray along +x through the origin with the curve `p` (relative to the
/// sample), as x coordinates: the roots t1 = (b − d)/a and t2 = (b + d)/a of the Slug solver,
/// computed in the cancellation-free form (t = c/q and q/a with q = b ± d). Coordinates are font
/// units (thousands), where a straight segment's `a` is never exactly zero after rounding, so the
/// formula must not depend on a threshold for the linear case (DECISIONS.md D-63).
fn solve(p1: [f32; 2], p2: [f32; 2], p3: [f32; 2]) -> (f32, f32) {
    let a = [p1[0] - 2.0 * p2[0] + p3[0], p1[1] - 2.0 * p2[1] + p3[1]];
    let b = [p1[0] - p2[0], p1[1] - p2[1]];
    let d = (b[1] * b[1] - a[1] * p1[1]).max(0.0).sqrt();
    let q = if b[1] >= 0.0 { b[1] + d } else { b[1] - d };
    let q = if q.abs() < 1e-30 {
        1e-30f32.copysign(q)
    } else {
        q
    };
    let (t1, t2) = if b[1] >= 0.0 {
        (p1[1] / q, q / a[1])
    } else {
        (q / a[1], p1[1] / q)
    };
    (
        (a[0] * t1 - b[0] * 2.0) * t1 + p1[0],
        (a[0] * t2 - b[0] * 2.0) * t2 + p1[0],
    )
}

/// Which crossings of a curve count, from the signs of its control points' heights: bit 0 the
/// first root (+), bit 1 the second (−). The table of the Slug method.
#[inline]
fn root_code(y1: f32, y2: f32, y3: f32) -> u32 {
    let i = (if y1 > 0.0 { 2 } else { 0 })
        + (if y2 > 0.0 { 4 } else { 0 })
        + (if y3 > 0.0 { 8 } else { 0 });
    (0x2E74u32 >> i) & 3
}

/// Coverage of the pixel centred at `q` (font units), with `ppu` device pixels per font unit
/// along x and y. The shader's algorithm, line for line.
pub fn coverage(words: &[u32], q: [f32; 2], ppu: [f32; 2]) -> f32 {
    let Some(&w0) = words.first() else {
        return 0.0;
    };
    let curves_at = words[1] as usize;
    let lo = [
        (words[2] as u16 as i16) as f32,
        ((words[2] >> 16) as u16 as i16) as f32,
    ];
    let hi = [
        (words[3] as u16 as i16) as f32,
        ((words[3] >> 16) as u16 as i16) as f32,
    ];
    let n_h = ((w0 >> 16) & 0xFF) as usize;
    let n_v = (w0 >> 24) as usize;
    let curve = |k: u32| -> [[f32; 2]; 3] {
        let c = curves_at + 3 * k as usize;
        [unpack(words[c]), unpack(words[c + 1]), unpack(words[c + 2])]
    };
    let band_of = |v: f32, lo: f32, hi: f32, n: usize| -> usize {
        let size = ((hi - lo) / n as f32).max(1e-3);
        (((v - lo) / size).floor().max(0.0) as usize).min(n - 1)
    };
    let (mut xcov, mut xwgt) = (0.0f32, 0.0f32);
    let hb = words[4 + band_of(q[1], lo[1], hi[1], n_h)];
    for i in 0..(hb >> 16) as usize {
        let c = curve(words[(hb & 0xFFFF) as usize + i]);
        let (p1, p2, p3) = (
            [c[0][0] - q[0], c[0][1] - q[1]],
            [c[1][0] - q[0], c[1][1] - q[1]],
            [c[2][0] - q[0], c[2][1] - q[1]],
        );
        if p1[0].max(p2[0]).max(p3[0]) * ppu[0] < -0.5 {
            break;
        }
        let code = root_code(p1[1], p2[1], p3[1]);
        if code != 0 {
            let (r1, r2) = solve(p1, p2, p3);
            let (r1, r2) = (r1 * ppu[0], r2 * ppu[0]);
            if code & 1 != 0 {
                xcov += (r1 + 0.5).clamp(0.0, 1.0);
                xwgt = xwgt.max((1.0 - r1.abs() * 2.0).clamp(0.0, 1.0));
            }
            if code > 1 {
                xcov -= (r2 + 0.5).clamp(0.0, 1.0);
                xwgt = xwgt.max((1.0 - r2.abs() * 2.0).clamp(0.0, 1.0));
            }
        }
    }
    let (mut ycov, mut ywgt) = (0.0f32, 0.0f32);
    let vb = words[4 + n_h + band_of(q[0], lo[0], hi[0], n_v)];
    for i in 0..(vb >> 16) as usize {
        let c = curve(words[(vb & 0xFFFF) as usize + i]);
        let (p1, p2, p3) = (
            [c[0][1] - q[1], c[0][0] - q[0]],
            [c[1][1] - q[1], c[1][0] - q[0]],
            [c[2][1] - q[1], c[2][0] - q[0]],
        );
        if p1[0].max(p2[0]).max(p3[0]) * ppu[1] < -0.5 {
            break;
        }
        let code = root_code(p1[1], p2[1], p3[1]);
        if code != 0 {
            let (r1, r2) = solve(p1, p2, p3);
            let (r1, r2) = (r1 * ppu[1], r2 * ppu[1]);
            if code & 1 != 0 {
                ycov -= (r1 + 0.5).clamp(0.0, 1.0);
                ywgt = ywgt.max((1.0 - r1.abs() * 2.0).clamp(0.0, 1.0));
            }
            if code > 1 {
                ycov += (r2 + 0.5).clamp(0.0, 1.0);
                ywgt = ywgt.max((1.0 - r2.abs() * 2.0).clamp(0.0, 1.0));
            }
        }
    }
    let weighted = (xcov * xwgt + ycov * ywgt).abs() / (xwgt + ywgt).max(1.0 / 65536.0);
    weighted.max(xcov.abs().min(ycov.abs())).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::font::ui_font_db;
    use swash::scale::{Render, ScaleContext, Source};
    use swash::zeno::Format;

    fn gid(db: &FontDb, ch: char) -> u16 {
        let face = db.face(0).unwrap();
        swash::FontRef::from_index(&face.data, 0)
            .unwrap()
            .charmap()
            .map(ch)
    }

    fn bbox(db: &FontDb, g: u16) -> [i16; 4] {
        let f = db.face(0).unwrap();
        let font = skrifa::FontRef::from_index(&f.data, f.index).unwrap();
        let b = font
            .glyph_metrics(Size::unscaled(), LocationRef::default())
            .bounds(GlyphId::new(g as u32))
            .unwrap();
        [
            b.x_min.floor() as i16,
            b.y_min.floor() as i16,
            b.x_max.ceil() as i16,
            b.y_max.ceil() as i16,
        ]
    }

    /// Mean and maximum difference between the curve coverage and an unhinted reference raster of
    /// the glyph at `ppem`, and the two ink totals.
    fn compare(ch: char, ppem: f32) -> (f32, f32, f32, f32) {
        let db = ui_font_db().unwrap();
        let g = gid(&db, ch);
        let b = bbox(&db, g);
        let words = build(&db, 0, g).unwrap();
        let _ = b;
        let face = db.face(0).unwrap();
        let font = swash::FontRef::from_index(&face.data, 0).unwrap();
        let mut ctx = ScaleContext::new();
        let mut scaler = ctx.builder(font).size(ppem).hint(false).build();
        let img = Render::new(&[Source::Outline])
            .format(Format::Alpha)
            .render(&mut scaler, g)
            .unwrap();
        let p = img.placement;
        let upem = face.units_per_em as f32;
        let ppu = ppem / upem;
        let (mut sum_diff, mut max_diff, mut ink_ref, mut ink_curve) =
            (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for j in 0..p.height as i32 {
            for i in 0..p.width as i32 {
                let reference = img.data[(j * p.width as i32 + i) as usize] as f32 / 255.0;
                let q = [
                    (p.left as f32 + i as f32 + 0.5) / ppu,
                    (p.top as f32 - j as f32 - 0.5) / ppu,
                ];
                let c = coverage(&words, q, [ppu, ppu]);
                let d = (c - reference).abs();
                sum_diff += d;
                max_diff = max_diff.max(d);
                ink_ref += reference;
                ink_curve += c;
            }
        }
        (
            sum_diff / (p.width * p.height) as f32,
            max_diff,
            ink_ref,
            ink_curve,
        )
    }

    #[test]
    fn curve_coverage_matches_a_reference_raster() {
        for ch in ['H', 'a', 'g', 'O', '@', 'e', '&', 'W'] {
            for ppem in [11.0, 24.0, 64.0] {
                let (mean, _max, ink_ref, ink_curve) = compare(ch, ppem);
                assert!(mean < 0.05, "{ch} at {ppem}: mean difference {mean}");
                let tolerance = if ppem <= 12.0 { 0.10 } else { 0.04 };
                assert!(
                    (ink_curve - ink_ref).abs() / ink_ref < tolerance,
                    "{ch} at {ppem}: ink {ink_curve} against {ink_ref}"
                );
            }
        }
    }

    #[test]
    fn far_inside_and_far_outside() {
        let db = ui_font_db().unwrap();
        let g = gid(&db, 'O');
        let b = bbox(&db, g);
        let words = build(&db, 0, g).unwrap();
        let (cx, cy) = ((b[0] + b[2]) as f32 * 0.5, (b[1] + b[3]) as f32 * 0.5);
        let ppu = [0.05, 0.05];
        assert_eq!(
            coverage(&words, [cx, cy], ppu),
            0.0,
            "the counter of the O is empty"
        );
        assert_eq!(
            coverage(&words, [b[2] as f32 + 500.0, cy], ppu),
            0.0,
            "right of the glyph"
        );
        let stroke_x = b[0] as f32 + 0.08 * (b[2] - b[0]) as f32;
        assert!(coverage(&words, [stroke_x, cy], ppu) > 0.95);
    }

    #[test]
    fn the_layout_holds_its_counts_and_a_space_has_no_curves() {
        let db = ui_font_db().unwrap();
        assert!(build(&db, 0, gid(&db, ' ')).is_none());
        let g = gid(&db, 'B');
        let words = build(&db, 0, g).unwrap();
        let n = (words[0] & 0xFFFF) as usize;
        let (n_h, n_v) = (
            ((words[0] >> 16) & 0xFF) as usize,
            (words[0] >> 24) as usize,
        );
        assert!(n > 4 && (1..=MAX_BANDS).contains(&n_h) && n_h == n_v);
        assert_eq!(words.len(), words[1] as usize + 3 * n);
        for b in 0..n_h + n_v {
            let e = words[4 + b];
            let (at, count) = ((e & 0xFFFF) as usize, (e >> 16) as usize);
            assert!(at >= 4 + n_h + n_v && at + count <= words[1] as usize);
        }
        let bb = bbox(&db, g);
        let lo = [(words[2] as u16 as i16), ((words[2] >> 16) as u16 as i16)];
        assert!(lo[0] <= bb[0] + 1 && lo[1] <= bb[1] + 1);
    }

    #[test]
    fn half_units_round_trip() {
        for p in [[0.0, 0.0], [12.5, -7.0], [-2000.5, 1999.0]] {
            assert_eq!(unpack(pack(p)), p);
        }
    }
}

#[cfg(test)]
mod stray {
    use super::*;
    use crate::text::font::ui_font_db;
    use swash::scale::{Render, ScaleContext, Source};
    use swash::zeno::{Format, Vector};

    /// No pixel gets ink from the curve path where the reference raster has none, for every glyph
    /// of the UI face's printable ASCII at three sizes and four sub-pixel offsets. (Before D-63, a
    /// straight segment crossed at a non-integral height gave a root at its end: 265 such pixels.)
    #[test]
    fn no_stray_pixels() {
        let db = ui_font_db().unwrap();
        let face = db.face(0).unwrap();
        let font = swash::FontRef::from_index(&face.data, 0).unwrap();
        let upem = face.units_per_em as f32;
        let mut ctx = ScaleContext::new();
        let mut found = 0;
        for ch in '!'..='~' {
            let g = font.charmap().map(ch);
            let Some(words) = build(&db, 0, g) else {
                continue;
            };
            for ppem in [11.0f32, 14.0, 17.0] {
                for off in [0.0f32, 0.25, 0.5, 0.75] {
                    let mut scaler = ctx.builder(font).size(ppem).hint(false).build();
                    let Some(img) = Render::new(&[Source::Outline])
                        .format(Format::Alpha)
                        .offset(Vector::new(off, 0.0))
                        .render(&mut scaler, g)
                    else {
                        continue;
                    };
                    let p = img.placement;
                    let ppu = ppem / upem;
                    for j in -2..p.height as i32 + 2 {
                        for i in -2..p.width as i32 + 2 {
                            let inside =
                                i >= 0 && j >= 0 && i < p.width as i32 && j < p.height as i32;
                            let reference = if inside {
                                img.data[(j * p.width as i32 + i) as usize] as f32 / 255.0
                            } else {
                                0.0
                            };
                            let q = [
                                (p.left as f32 + i as f32 + 0.5 - off) / ppu,
                                (p.top as f32 - j as f32 - 0.5) / ppu,
                            ];
                            let c = coverage(&words, q, [ppu, ppu]);
                            if c > 0.25 && reference < 0.02 {
                                found += 1;
                                if found < 30 {
                                    eprintln!(
                                        "{ch:?} ppem {ppem} off {off}: pixel ({i},{j}) curve {c:.2} reference {reference:.2} q {q:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(found, 0, "stray pixels");
    }
}
