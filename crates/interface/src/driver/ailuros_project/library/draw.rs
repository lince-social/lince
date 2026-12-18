//! The two pictures of the **New component** editor, drawn as pixels.
//!
//! [`component`] shows the symbol on the left, the package on the right and one line from each
//! pin's connection point to the pad it lands on, which is the terminal map seen at once.
//! [`sheet`] shows the symbol as the new sheet read it back. Every state is a shape as well as a
//! colour, so nothing rests on colour alone: a pin with no pad ends in a cross instead of a
//! square, a pad with no pin is an outline instead of a filled land, a drill is a hole cut through
//! its land, and two pins the sheet would join are ringed. An aligned body is a box crossed
//! corner to corner over the package, and the reserved courtyard a double box around everything.

use std::sync::Arc;

use lince_ecad::kicad::component::{ComponentDraft, PIN_LENGTH, SheetPreview};
use lince_ecad::kicad::footprint::PadShape;

/// The size of the component drawing, pixels.
pub(super) const DRAWING: [u32; 2] = [480, 192];
/// The size of the sheet preview drawing, pixels.
pub(super) const SHEET: [u32; 2] = [240, 192];

const BACKGROUND: [u8; 4] = [24, 27, 31, 255];
const BODY: [u8; 4] = [210, 210, 215, 255];
const PIN: [u8; 4] = [140, 140, 150, 255];
const COPPER: [u8; 4] = [196, 140, 72, 255];
const LINK: [u8; 4] = [90, 173, 189, 255];
const OUTLINE: [u8; 4] = [120, 120, 128, 255];
const OPEN: [u8; 4] = [236, 120, 110, 255];
const RESERVE: [u8; 4] = [150, 120, 200, 255];

/// An opaque picture of `size`, so an image key has a natural size before its first drawing.
pub(super) fn blank_png(size: [u32; 2]) -> Vec<u8> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let pixels = vec![0u8; (size[0] * size[1] * 4) as usize];
    let mut out = Vec::new();
    let encoded =
        PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::NoFilter)
            .write_image(&pixels, size[0], size[1], image::ExtendedColorType::Rgba8);
    if encoded.is_err() { Vec::new() } else { out }
}

/// RGBA pixels with plotting helpers.
struct Canvas {
    size: [u32; 2],
    pixels: Vec<u8>,
}

impl Canvas {
    fn new(size: [u32; 2]) -> Canvas {
        let mut pixels = vec![0u8; (size[0] * size[1] * 4) as usize];
        for p in pixels.chunks_exact_mut(4) {
            p.copy_from_slice(&BACKGROUND);
        }
        Canvas { size, pixels }
    }

    fn plot(&mut self, x: i64, y: i64, colour: [u8; 4]) {
        if x < 0 || y < 0 || x >= i64::from(self.size[0]) || y >= i64::from(self.size[1]) {
            return;
        }
        let at = 4 * (self.size[0] as usize * y as usize + x as usize);
        self.pixels[at..at + 4].copy_from_slice(&colour);
    }

    /// A straight line, every pixel it crosses.
    fn line(&mut self, a: [i64; 2], b: [i64; 2], colour: [u8; 4]) {
        let steps = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).clamp(1, 4096);
        for i in 0..=steps {
            let x = a[0] + (b[0] - a[0]) * i / steps;
            let y = a[1] + (b[1] - a[1]) * i / steps;
            self.plot(x, y, colour);
        }
    }

    fn rect(&mut self, lo: [i64; 2], hi: [i64; 2], colour: [u8; 4], filled: bool) {
        let (x0, x1) = (lo[0].min(hi[0]), lo[0].max(hi[0]));
        let (y0, y1) = (lo[1].min(hi[1]), lo[1].max(hi[1]));
        if filled {
            for y in y0.max(-1)..=y1.min(i64::from(self.size[1])) {
                for x in x0.max(-1)..=x1.min(i64::from(self.size[0])) {
                    self.plot(x, y, colour);
                }
            }
        } else {
            self.line([x0, y0], [x1, y0], colour);
            self.line([x1, y0], [x1, y1], colour);
            self.line([x1, y1], [x0, y1], colour);
            self.line([x0, y1], [x0, y0], colour);
        }
    }

    fn disc(&mut self, centre: [i64; 2], radius: i64, colour: [u8; 4], filled: bool) {
        let r = radius.clamp(1, 512);
        for dy in -r..=r {
            for dx in -r..=r {
                let d = dx * dx + dy * dy;
                let inside = if filled {
                    d <= r * r
                } else {
                    d <= r * r && d >= (r - 1) * (r - 1)
                };
                if inside {
                    self.plot(centre[0] + dx, centre[1] + dy, colour);
                }
            }
        }
    }

    fn cross(&mut self, at: [i64; 2], colour: [u8; 4]) {
        self.line([at[0] - 3, at[1] - 3], [at[0] + 3, at[1] + 3], colour);
        self.line([at[0] - 3, at[1] + 3], [at[0] + 3, at[1] - 3], colour);
    }

    fn done(self) -> Arc<[u8]> {
        self.pixels.into()
    }
}

/// A linear map from nanometres to pixels fitting `[lo, hi]` into a box of `span` pixels centred
/// on `centre`, with y flipped when `up` (a symbol's frame grows upwards).
struct Fit {
    scale: f64,
    middle: [f64; 2],
    centre: [i64; 2],
    up: bool,
}

impl Fit {
    fn new(lo: [i64; 2], hi: [i64; 2], span: [f64; 2], centre: [i64; 2], up: bool) -> Fit {
        let width = (hi[0] - lo[0]).max(1) as f64;
        let height = (hi[1] - lo[1]).max(1) as f64;
        Fit {
            scale: (span[0] / width).min(span[1] / height),
            middle: [
                (lo[0] as f64 + hi[0] as f64) / 2.0,
                (lo[1] as f64 + hi[1] as f64) / 2.0,
            ],
            centre,
            up,
        }
    }

    fn at(&self, p: [i64; 2]) -> [i64; 2] {
        let dx = (p[0] as f64 - self.middle[0]) * self.scale;
        let dy = (p[1] as f64 - self.middle[1]) * self.scale;
        let dy = if self.up { -dy } else { dy };
        [
            self.centre[0] + dx.round() as i64,
            self.centre[1] + dy.round() as i64,
        ]
    }

    fn length(&self, nm: i64) -> i64 {
        (nm as f64 * self.scale).round() as i64
    }
}

/// The symbol, the package and the terminal map between them.
pub(super) fn component(draft: Option<&ComponentDraft>) -> Arc<[u8]> {
    let mut canvas = Canvas::new(DRAWING);
    let Some(draft) = draft else {
        return canvas.done();
    };
    // The symbol, left: the body and every pin out to its connection point, y up.
    let [hw, hh] = [draft.body[0] / 2, draft.body[1] / 2];
    let reach = PIN_LENGTH + 1;
    let symbol = Fit::new(
        [-hw - reach, -hh - reach],
        [hw + reach, hh + reach],
        [180.0, 172.0],
        [100, 96],
        true,
    );
    canvas.rect(symbol.at([-hw, hh]), symbol.at([hw, -hh]), BODY, false);
    let map = draft.terminal_map();
    let mut tips = Vec::new();
    for pin in &draft.pins {
        let tip = pin.connection(draft.body);
        let inward = match pin.side.orientation_mdeg() {
            0 => [PIN_LENGTH, 0],
            180_000 => [-PIN_LENGTH, 0],
            270_000 => [0, -PIN_LENGTH],
            _ => [0, PIN_LENGTH],
        };
        let at = symbol.at(tip);
        canvas.line(at, symbol.at([tip[0] + inward[0], tip[1] + inward[1]]), PIN);
        if map.open_pins.contains(&pin.number) {
            canvas.cross(at, OPEN);
        } else {
            canvas.rect([at[0] - 2, at[1] - 2], [at[0] + 2, at[1] + 2], LINK, true);
            tips.push((pin.number.clone(), at));
        }
    }
    // The package, right: the measured outline and every land, y down from the anchor.
    let mut lo = [0i64, 0];
    let mut hi = [0i64, 0];
    let mut grow = |[a, b]: [[i64; 2]; 2]| {
        lo = [lo[0].min(a[0]), lo[1].min(a[1])];
        hi = [hi[0].max(b[0]), hi[1].max(b[1])];
    };
    for pad in &draft.pads {
        grow(pad.extent());
    }
    if let Some(outline) = &draft.outline {
        grow(outline.extent());
    }
    let body = draft.pose.as_ref().and_then(|pose| pose.footprint());
    let courtyard = draft.courtyard();
    for extent in body.iter().chain(courtyard.iter()) {
        grow(*extent);
    }
    let package = Fit::new(lo, hi, [180.0, 172.0], [380, 96], false);
    // The courtyard: a double box, so it is told from the outline by shape as well as colour.
    if let Some([a, b]) = courtyard {
        let (a, b) = (package.at(a), package.at(b));
        canvas.rect(a, b, RESERVE, false);
        canvas.rect([a[0] + 2, a[1] + 2], [b[0] - 2, b[1] - 2], RESERVE, false);
    }
    if let Some(outline) = &draft.outline {
        let [a, b] = outline.extent();
        canvas.rect(package.at(a), package.at(b), OUTLINE, false);
    }
    // The aligned body: its footprint crossed corner to corner, as a 3D body is marked in plan.
    if let Some([a, b]) = body {
        let (a, b) = (package.at(a), package.at(b));
        canvas.rect(a, b, BODY, false);
        canvas.line(a, b, BODY);
        canvas.line([a[0], b[1]], [b[0], a[1]], BODY);
    }
    let mut centres = Vec::new();
    for pad in &draft.pads {
        let open = map.open_pads.contains(&pad.number);
        let [a, b] = pad.extent();
        let centre = package.at(pad.at);
        match pad.shape {
            PadShape::Circle => {
                canvas.disc(centre, package.length(pad.size[0] / 2), COPPER, !open)
            }
            _ => canvas.rect(package.at(a), package.at(b), COPPER, !open),
        }
        if let Some(drill) = pad.drill {
            canvas.disc(centre, package.length(drill / 2).max(1), BACKGROUND, true);
        }
        centres.push((pad.number.clone(), centre));
    }
    // The map: one line from each pin that lands on a pad to that pad's centre.
    for (number, tip) in &tips {
        if let Some((_, centre)) = centres.iter().find(|(pad, _)| pad == number) {
            canvas.line(*tip, *centre, LINK);
        }
    }
    canvas.done()
}

/// The symbol as the new sheet read it back: its body, and every pin anchor a wire must touch.
pub(super) fn sheet(preview: Option<&SheetPreview>) -> Arc<[u8]> {
    let mut canvas = Canvas::new(SHEET);
    let Some(preview) = preview else {
        return canvas.done();
    };
    let mut lo = preview.at;
    let mut hi = preview.at;
    let points = preview
        .body
        .iter()
        .flatten()
        .copied()
        .chain(preview.pins.iter().map(|p| p.anchor));
    for p in points {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    let fit = Fit::new(
        [lo[0] - PIN_LENGTH, lo[1] - PIN_LENGTH],
        [hi[0] + PIN_LENGTH, hi[1] + PIN_LENGTH],
        [220.0, 172.0],
        [120, 96],
        false,
    );
    let mut edges = None;
    for [a, b] in &preview.body {
        canvas.rect(fit.at(*a), fit.at(*b), BODY, false);
        edges = Some([
            [a[0].min(b[0]), a[1].min(b[1])],
            [a[0].max(b[0]), a[1].max(b[1])],
        ]);
    }
    let shorted: Vec<&String> = preview.shorted.iter().flatten().collect();
    for pin in &preview.pins {
        let at = fit.at(pin.anchor);
        // The pin runs from its anchor to the body edge it faces.
        if let Some([blo, bhi]) = edges {
            let p = pin.anchor;
            let to = if p[0] < blo[0] {
                [blo[0], p[1]]
            } else if p[0] > bhi[0] {
                [bhi[0], p[1]]
            } else if p[1] < blo[1] {
                [p[0], blo[1]]
            } else {
                [p[0], bhi[1]]
            };
            canvas.line(at, fit.at(to), PIN);
        }
        canvas.rect([at[0] - 2, at[1] - 2], [at[0] + 2, at[1] + 2], LINK, true);
        if shorted.contains(&&pin.number) {
            canvas.disc(at, 6, OPEN, false);
        }
    }
    canvas.done()
}
