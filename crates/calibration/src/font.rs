//! Font access shared by the GPU text tests and the CPU text benchmarks: outlines as quadratic curves in em
//! units, shaping with HarfRust, a page layout, and the two glyph rasterisers of the pinned stack
//! (skrifa outlines + zeno coverage masks, and swash's scaler + renderer).

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, Engine, HintingInstance, HintingOptions, OutlinePen, SmoothMode, Target};
use skrifa::{FontRef, MetadataProvider};

pub const DEFAULT_FONT: &str = "institute/assets/fonts/Lato/Lato-Regular.ttf";

/// English prose used for every text workload. Written for this program; letter and word statistics are those of
/// ordinary technical writing, which is what the interface mostly shows.
pub const CORPUS: &str = "A workspace holds every item the user has placed, and each item keeps its own size, position and \
content. When nothing changes, nothing is drawn: the screen keeps showing the last frame and every thread sleeps. \
When the user drags a card across the canvas, only its placement changes, so the card itself is not rebuilt; the \
compositor moves it by writing one small record and redraws the pixels it uncovered. Text is laid out once, in \
logical units, and stays valid at every zoom level. A paragraph that was shaped yesterday can be shown today at \
twice the size without asking the shaper again. Glyphs are cached at the exact size that is on screen, with four \
horizontal positions per pixel, because a quarter of a pixel is enough to keep letter spacing even. Numbers such \
as 1,024 or 16.67 ms, dates like 2026-11-23, and symbols (brackets, slashes / and dashes - too) appear often in \
titles and field values. The quick brown fox jumps over the lazy dog; Jackdaws love my big sphinx of quartz. \
Zoom out far enough and a card becomes a frame with a title; zoom out further and it becomes a coloured box. \
Queries run in the background and answer with small deltas: one row changed, two rows arrived, a link was \
removed. The interface applies each delta to the component that shows that row and leaves its neighbours alone. \
Physics runs at a fixed rate of 120 steps per second on its own thread, and the compositor samples the newest \
poses when it builds a frame. Because every frame is latched as late as possible, the image on the glass is at \
most one refresh old. What matters is not how many items exist but how many pixels they cover and how often \
those pixels change. ";

pub struct FontData {
    pub bytes: Vec<u8>,
    pub path: String,
}

impl FontData {
    pub fn load(path: &str) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read font {path}: {e} (run from the repository root or pass --font)"))?;
        FontRef::new(&bytes).map_err(|e| format!("cannot parse font {path}: {e}"))?;
        Ok(Self { bytes, path: path.to_string() })
    }

    pub fn font(&self) -> FontRef<'_> {
        FontRef::new(&self.bytes).expect("font was validated at load")
    }

    pub fn upem(&self) -> f32 {
        self.font().metrics(Size::unscaled(), LocationRef::default()).units_per_em as f32
    }

    /// (ascent, descent, line gap) in em units; descent is negative.
    pub fn vertical_metrics(&self) -> (f32, f32, f32) {
        let m = self.font().metrics(Size::unscaled(), LocationRef::default());
        let u = m.units_per_em as f32;
        (m.ascent / u, m.descent / u, m.leading / u)
    }

    pub fn has_tt_instructions(&self) -> bool {
        let f = self.font();
        f.table_data(skrifa::Tag::new(b"fpgm")).is_some() || f.table_data(skrifa::Tag::new(b"prep")).is_some()
    }
}

// ── outlines as quadratic curves ─────────────────────────────────────────────────────────────────────────────

/// One quadratic Bézier segment. Coordinates are in em units with y pointing down (screen orientation).
#[derive(Clone, Copy, Debug)]
pub struct Quad {
    pub p1: [f32; 2],
    pub p2: [f32; 2],
    pub p3: [f32; 2],
}

#[derive(Clone, Debug, Default)]
pub struct GlyphOutline {
    pub contours: Vec<Vec<Quad>>,
    /// x0, y0, x1, y1 of the control hull, em units, y down.
    pub bbox: [f32; 4],
}

impl GlyphOutline {
    pub fn curve_count(&self) -> usize {
        self.contours.iter().map(|c| c.len()).sum()
    }
}

struct QuadPen {
    scale: f32,
    contours: Vec<Vec<Quad>>,
    current: Vec<Quad>,
    start: [f32; 2],
    at: [f32; 2],
}

impl QuadPen {
    fn pt(&self, x: f32, y: f32) -> [f32; 2] {
        [x * self.scale, -y * self.scale]
    }

    fn finish_contour(&mut self) {
        if !self.current.is_empty() {
            if self.at != self.start {
                let (a, b) = (self.at, self.start);
                self.current.push(Quad { p1: a, p2: [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5], p3: b });
            }
            self.contours.push(std::mem::take(&mut self.current));
        }
    }
}

impl OutlinePen for QuadPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.finish_contour();
        self.start = self.pt(x, y);
        self.at = self.start;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let b = self.pt(x, y);
        let a = self.at;
        if a != b {
            // A line is a quadratic whose control point is the midpoint (as the Slug method stores lines).
            self.current.push(Quad { p1: a, p2: [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5], p3: b });
        }
        self.at = b;
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let c = self.pt(cx0, cy0);
        let b = self.pt(x, y);
        self.current.push(Quad { p1: self.at, p2: c, p3: b });
        self.at = b;
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        // Cubic outlines (CFF) are approximated by four quadratics. Lato is a TrueType font and never gets here.
        let p0 = self.at;
        let p1 = self.pt(cx0, cy0);
        let p2 = self.pt(cx1, cy1);
        let p3 = self.pt(x, y);
        let eval = |t: f32| -> [f32; 2] {
            let u = 1.0 - t;
            [
                u * u * u * p0[0] + 3.0 * u * u * t * p1[0] + 3.0 * u * t * t * p2[0] + t * t * t * p3[0],
                u * u * u * p0[1] + 3.0 * u * u * t * p1[1] + 3.0 * u * t * t * p2[1] + t * t * t * p3[1],
            ]
        };
        let deriv = |t: f32| -> [f32; 2] {
            let u = 1.0 - t;
            [
                3.0 * u * u * (p1[0] - p0[0]) + 6.0 * u * t * (p2[0] - p1[0]) + 3.0 * t * t * (p3[0] - p2[0]),
                3.0 * u * u * (p1[1] - p0[1]) + 6.0 * u * t * (p2[1] - p1[1]) + 3.0 * t * t * (p3[1] - p2[1]),
            ]
        };
        for i in 0..4 {
            let (t0, t1) = (i as f32 * 0.25, (i + 1) as f32 * 0.25);
            let (a, b) = (eval(t0), eval(t1));
            let (da, db) = (deriv(t0), deriv(t1));
            // Control point: intersection of the end tangents, falling back to the midpoint when parallel.
            let det = da[0] * db[1] - da[1] * db[0];
            let c = if det.abs() > 1e-12 {
                let s = ((b[0] - a[0]) * db[1] - (b[1] - a[1]) * db[0]) / det;
                [a[0] + da[0] * s, a[1] + da[1] * s]
            } else {
                [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
            };
            self.current.push(Quad { p1: a, p2: c, p3: b });
        }
        self.at = p3;
    }

    fn close(&mut self) {
        self.finish_contour();
        self.at = self.start;
    }
}

/// The outline of a glyph in em units (y down), or None when the glyph has no contours (a space).
pub fn outline_em(font: &FontRef, gid: u32, upem: f32) -> Option<GlyphOutline> {
    let glyph = font.outline_glyphs().get(skrifa::GlyphId::new(gid))?;
    let mut pen = QuadPen { scale: 1.0 / upem, contours: Vec::new(), current: Vec::new(), start: [0.0; 2], at: [0.0; 2] };
    glyph.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut pen).ok()?;
    pen.finish_contour();
    if pen.contours.is_empty() {
        return None;
    }
    let mut bbox = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for q in pen.contours.iter().flatten() {
        for p in [q.p1, q.p2, q.p3] {
            bbox[0] = bbox[0].min(p[0]);
            bbox[1] = bbox[1].min(p[1]);
            bbox[2] = bbox[2].max(p[0]);
            bbox[3] = bbox[3].max(p[1]);
        }
    }
    Some(GlyphOutline { contours: pen.contours, bbox })
}

// ── shaping and page layout ──────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
pub struct ShapedGlyph {
    pub gid: u32,
    /// Advance and offsets in em units.
    pub advance: f32,
    pub x_offset: f32,
    pub y_offset: f32,
    /// Byte offset of the cluster in the source text.
    pub cluster: u32,
}

/// Shape left-to-right Latin text with HarfRust (one call), default features (kerning and ligatures on).
pub fn shape(font: &FontData, text: &str) -> Vec<ShapedGlyph> {
    let fref = harfrust::FontRef::new(&font.bytes).expect("font");
    let data = harfrust::ShaperData::new(&fref);
    let shaper = data.shaper(&fref).instance(None).build();
    let upem = shaper.units_per_em() as f32;
    let mut buffer = harfrust::UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let out = shaper.shape(buffer, harfrust::ShapeOptions::new());
    out.glyph_infos()
        .iter()
        .zip(out.glyph_positions())
        .map(|(i, p)| ShapedGlyph {
            gid: i.glyph_id,
            advance: p.x_advance as f32 / upem,
            x_offset: p.x_offset as f32 / upem,
            y_offset: p.y_offset as f32 / upem,
            cluster: i.cluster,
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
pub struct PageGlyph {
    pub gid: u32,
    /// Pen position of the glyph origin on the baseline, in device pixels (x is fractional, y is whole).
    pub x: f32,
    pub y: f32,
}

/// Lay the corpus out as a page of justified-left text filling `width` × `height` pixels at `ppem`, repeating
/// the corpus as often as needed. Greedy line breaking at spaces; line height 1.35 em rounded to whole pixels.
pub fn layout_page(font: &FontData, ppem: f32, width: f32, height: f32, margin: f32) -> Vec<PageGlyph> {
    let shaped = shape(font, CORPUS);
    let bytes = CORPUS.as_bytes();
    // Words: maximal runs of glyphs whose cluster is not a space, each followed by its space glyph.
    struct Word {
        glyphs: std::ops::Range<usize>,
        width: f32,
        space: f32,
    }
    let mut words = Vec::new();
    let mut i = 0;
    while i < shaped.len() {
        let start = i;
        let mut w = 0.0;
        while i < shaped.len() && bytes[shaped[i].cluster as usize] != b' ' {
            w += shaped[i].advance;
            i += 1;
        }
        let mut space = 0.0;
        while i < shaped.len() && bytes[shaped[i].cluster as usize] == b' ' {
            space += shaped[i].advance;
            i += 1;
        }
        if i > start {
            words.push(Word { glyphs: start..i, width: w, space });
        }
    }
    let (ascent, _descent, _gap) = font.vertical_metrics();
    let line_h = (ppem * 1.35).round().max(1.0);
    let mut out = Vec::new();
    let mut y = (margin + ascent * ppem).round();
    let mut x = margin;
    let mut wi = 0usize;
    let max_x = width - margin;
    while y < height - margin {
        let word = &words[wi % words.len()];
        let w_px = word.width * ppem;
        if x + w_px > max_x && x > margin {
            x = margin;
            y += line_h;
            continue;
        }
        let mut pen = x;
        for g in &shaped[word.glyphs.clone()] {
            if bytes[g.cluster as usize] != b' ' {
                out.push(PageGlyph { gid: g.gid, x: pen + g.x_offset * ppem, y: y - g.y_offset * ppem });
            }
            pen += g.advance * ppem;
        }
        x += (word.width + word.space) * ppem;
        wi += 1;
    }
    out
}

// ── rasterisers ──────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    None,
    /// skrifa's default hinting target (FreeType "normal"): the font's own instructions when present.
    Full,
    /// Vertical-only: horizontal metrics preserved, the mode that goes with horizontal sub-pixel positioning.
    Vertical,
}

impl Hint {
    pub fn label(self) -> &'static str {
        match self {
            Hint::None => "unhinted",
            Hint::Full => "hinted",
            Hint::Vertical => "hinted_vertical_only",
        }
    }
}

struct ZenoPen<'a> {
    path: &'a mut Vec<zeno::Command>,
}

impl OutlinePen for ZenoPen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.push(zeno::Command::MoveTo(zeno::Point::new(x, y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.push(zeno::Command::LineTo(zeno::Point::new(x, y)));
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.path.push(zeno::Command::QuadTo(zeno::Point::new(cx0, cy0), zeno::Point::new(x, y)));
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.path.push(zeno::Command::CurveTo(zeno::Point::new(cx0, cy0), zeno::Point::new(cx1, cy1), zeno::Point::new(x, y)));
    }
    fn close(&mut self) {
        self.path.push(zeno::Command::Close);
    }
}

/// A coverage bitmap and where it sits relative to the glyph origin: `left` pixels to the right of the pen,
/// `top` pixels above the baseline (both for the top-left texel).
#[derive(Clone, Debug, Default)]
pub struct Bitmap {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// skrifa outline (optionally hinted) → zeno analytic coverage mask.
pub struct SkrifaZeno<'a> {
    outlines: skrifa::outline::OutlineGlyphCollection<'a>,
    hinting: Option<HintingInstance>,
    size: Size,
    pub path: Vec<zeno::Command>,
    scratch: zeno::Scratch,
}

impl<'a> SkrifaZeno<'a> {
    pub fn new(font: &FontRef<'a>, ppem: f32, hint: Hint) -> Self {
        let outlines = font.outline_glyphs();
        let size = Size::new(ppem);
        let hinting = match hint {
            Hint::None => None,
            Hint::Full => Some(
                HintingInstance::new(&outlines, size, LocationRef::default(), HintingOptions::default()).expect("hinting instance"),
            ),
            Hint::Vertical => {
                let options = HintingOptions {
                    engine: Engine::AutoFallback,
                    target: Target::Smooth { mode: SmoothMode::Normal, symmetric_rendering: true, preserve_linear_metrics: true },
                };
                Some(HintingInstance::new(&outlines, size, LocationRef::default(), options).expect("hinting instance"))
            }
        };
        Self { outlines, hinting, size, path: Vec::with_capacity(128), scratch: zeno::Scratch::new() }
    }

    /// Scale (and hint) the outline of `gid` into `self.path`, in pixels with y up. False for an empty glyph.
    pub fn outline(&mut self, gid: u32) -> bool {
        self.path.clear();
        let Some(glyph) = self.outlines.get(skrifa::GlyphId::new(gid)) else { return false };
        let mut pen = ZenoPen { path: &mut self.path };
        let ok = match &self.hinting {
            Some(h) => glyph.draw(DrawSettings::hinted(h, false), &mut pen).is_ok(),
            None => glyph.draw(DrawSettings::unhinted(self.size, LocationRef::default()), &mut pen).is_ok(),
        };
        ok && !self.path.is_empty()
    }

    /// Rasterise the outline last produced by `outline`, shifted right by `dx` pixels (the sub-pixel bin).
    pub fn raster(&mut self, dx: f32, out: &mut Bitmap) {
        let mut mask = zeno::Mask::with_scratch(&self.path, &mut self.scratch);
        let data = &mut out.data;
        let placement = mask
            .format(zeno::Format::Alpha)
            .origin(zeno::Origin::BottomLeft)
            .offset(zeno::Vector::new(dx, 0.0))
            .inspect(|fmt, w, h| {
                data.clear();
                data.resize(fmt.buffer_size(w, h), 0);
            })
            .render_into(&mut data[..], None);
        out.left = placement.left;
        out.top = placement.top;
        out.width = placement.width;
        out.height = placement.height;
    }
}

/// swash's own scaler and renderer (its hinter, zeno underneath).
pub struct SwashRaster<'a> {
    scaler: swash::scale::Scaler<'a>,
    image: swash::scale::image::Image,
}

impl<'a> SwashRaster<'a> {
    pub fn new(ctx: &'a mut swash::scale::ScaleContext, font: swash::FontRef<'a>, ppem: f32, hint: bool) -> Self {
        let scaler = ctx.builder(font).size(ppem).hint(hint).build();
        Self { scaler, image: swash::scale::image::Image::new() }
    }

    pub fn raster(&mut self, gid: u32, dx: f32, out: &mut Bitmap) -> bool {
        use swash::scale::{Render, Source};
        let ok = Render::new(&[Source::Outline])
            .format(zeno::Format::Alpha)
            .offset(zeno::Vector::new(dx, 0.0))
            .render_into(&mut self.scaler, gid as u16, &mut self.image);
        if ok {
            out.left = self.image.placement.left;
            out.top = self.image.placement.top;
            out.width = self.image.placement.width;
            out.height = self.image.placement.height;
            out.data.clear();
            out.data.extend_from_slice(&self.image.data);
        }
        ok
    }
}
