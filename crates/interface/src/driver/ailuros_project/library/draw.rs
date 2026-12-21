//! The two pictures of the **New component** editor, drawn as pixels.
//!
//! [`component`] shows the symbol on the left, the package on the right and one line from each
//! pin's connection point to the pad it lands on, which is the terminal map seen at once.
//! [`sheet`] shows the symbol as the new sheet read it back. Every state is a shape as well as a
//! colour, so nothing rests on colour alone: a pin with no pad ends in a cross instead of a
//! square, a pad with no pin is an outline instead of a filled land, a drill is a hole cut through
//! its land, and two pins the sheet would join are ringed. An aligned body is a box crossed
//! corner to corner over the package, and the reserved courtyard a double box around everything.
//!
//! A split symbol is drawn unit by unit, side by side. A pin stacked under another shares its
//! connection point, so one point sends a line to each pad of the function. A contact left unused
//! by design is crossed. The selected terminal is boxed twice, at every pin and every pad of it in
//! [`component`] and at every pin anchor in [`sheet`].

use std::sync::Arc;

use lince_ecad::kicad::component::{ComponentDraft, DraftTerminal, PIN_LENGTH, SheetPreview};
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
const SELECTED: [u8; 4] = [250, 220, 90, 255];

/// Two boxes around `at`, `r` and `r + 2` pixels out: the mark of the selected terminal.
fn selected(canvas: &mut Canvas, at: [i64; 2], r: i64) {
    for d in [r, r + 2] {
        canvas.rect([at[0] - d, at[1] - d], [at[0] + d, at[1] + d], SELECTED, false);
    }
}

/// RGBA pixels with plotting helpers.
pub(in crate::driver::ailuros_project) struct Canvas {
    size: [u32; 2],
    pixels: Vec<u8>,
}

impl Canvas {
    pub(in crate::driver::ailuros_project) fn new(size: [u32; 2]) -> Canvas {
        let mut pixels = vec![0u8; (size[0] * size[1] * 4) as usize];
        for p in pixels.chunks_exact_mut(4) {
            p.copy_from_slice(&BACKGROUND);
        }
        Canvas { size, pixels }
    }

    pub(in crate::driver::ailuros_project) fn plot(&mut self, x: i64, y: i64, colour: [u8; 4]) {
        if x < 0 || y < 0 || x >= i64::from(self.size[0]) || y >= i64::from(self.size[1]) {
            return;
        }
        let at = 4 * (self.size[0] as usize * y as usize + x as usize);
        self.pixels[at..at + 4].copy_from_slice(&colour);
    }

    /// A straight line, every pixel it crosses.
    pub(in crate::driver::ailuros_project) fn line(&mut self, a: [i64; 2], b: [i64; 2], colour: [u8; 4]) {
        let steps = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).clamp(1, 4096);
        for i in 0..=steps {
            let x = a[0] + (b[0] - a[0]) * i / steps;
            let y = a[1] + (b[1] - a[1]) * i / steps;
            self.plot(x, y, colour);
        }
    }

    pub(in crate::driver::ailuros_project) fn rect(&mut self, lo: [i64; 2], hi: [i64; 2], colour: [u8; 4], filled: bool) {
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

    pub(in crate::driver::ailuros_project) fn disc(&mut self, centre: [i64; 2], radius: i64, colour: [u8; 4], filled: bool) {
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

    /// Fill or stroke the locus within r of the inset rectangle. At
    /// half the short dimension this gives the two caps of an oval.
    fn rounded(&mut self, a: [i64; 2], b: [i64; 2], radius: i64, filled: bool) {
        let [x0, y0] = [a[0].min(b[0]), a[1].min(b[1])];
        let [x1, y1] = [a[0].max(b[0]), a[1].max(b[1])];
        let r = radius.max(0).min((x1 - x0).min(y1 - y0) / 2);
        let inside = |x: i64, y: i64| {
            let dx = x - x.clamp(x0 + r, x1 - r);
            let dy = y - y.clamp(y0 + r, y1 - r);
            dx * dx + dy * dy <= r * r
        };
        for y in y0.max(0)..=y1.min(i64::from(self.size[1]) - 1) {
            for x in x0.max(0)..=x1.min(i64::from(self.size[0]) - 1) {
                if inside(x, y) && (filled || !inside(x - 1, y) || !inside(x + 1, y)
                    || !inside(x, y - 1) || !inside(x, y + 1))
                {
                    self.plot(x, y, COPPER);
                }
            }
        }
    }

    pub(in crate::driver::ailuros_project) fn cross(&mut self, at: [i64; 2], colour: [u8; 4]) {
        self.line([at[0] - 3, at[1] - 3], [at[0] + 3, at[1] + 3], colour);
        self.line([at[0] - 3, at[1] + 3], [at[0] + 3, at[1] - 3], colour);
    }

    pub(in crate::driver::ailuros_project) fn done(self) -> Arc<[u8]> {
        self.pixels.into()
    }
}

/// A linear map from nanometres to pixels fitting `[lo, hi]` into a box of `span` pixels centred
/// on `centre`, with y flipped when `up` (a symbol's frame grows upwards).
pub(in crate::driver::ailuros_project) struct Fit {
    scale: f64,
    middle: [f64; 2],
    centre: [i64; 2],
    up: bool,
}

impl Fit {
    pub(in crate::driver::ailuros_project) fn new(lo: [i64; 2], hi: [i64; 2], span: [f64; 2], centre: [i64; 2], up: bool) -> Fit {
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

    pub(in crate::driver::ailuros_project) fn at(&self, p: [i64; 2]) -> [i64; 2] {
        let dx = (p[0] as f64 - self.middle[0]) * self.scale;
        let dy = (p[1] as f64 - self.middle[1]) * self.scale;
        let dy = if self.up { -dy } else { dy };
        [
            self.centre[0] + dx.round() as i64,
            self.centre[1] + dy.round() as i64,
        ]
    }

    pub(in crate::driver::ailuros_project) fn length(&self, nm: i64) -> i64 {
        (nm as f64 * self.scale).round() as i64
    }
}

/// The symbol, unit by unit, the package and the terminal map between them, with `chosen` boxed.
pub(super) fn component(
    draft: Option<&ComponentDraft>,
    chosen: Option<&DraftTerminal>,
) -> Arc<[u8]> {
    let mut canvas = Canvas::new(DRAWING);
    let Some(draft) = draft else {
        return canvas.done();
    };
    let pin_chosen =
        |number: &str| chosen.is_some_and(|t| t.pins.iter().any(|n| n == number));
    let pad_chosen =
        |number: &str| chosen.is_some_and(|t| t.pads.iter().any(|n| n == number));
    // The symbol, left: each unit's body and every pin out to its connection point, y up.
    let [hw, hh] = [draft.body[0] / 2, draft.body[1] / 2];
    let reach = PIN_LENGTH + 1;
    let units: std::collections::BTreeSet<u8> = draft.pins.iter().map(|p| p.unit).collect();
    let width = 180.0 / units.len().max(1) as f64;
    let map = draft.terminal_map();
    let mut tips = Vec::new();
    for (i, unit) in units.iter().chain(units.is_empty().then_some(&1)).enumerate() {
        let symbol = Fit::new(
            [-hw - reach, -hh - reach],
            [hw + reach, hh + reach],
            [width, 172.0],
            [10 + (width * (i as f64 + 0.5)) as i64, 96],
            true,
        );
        canvas.rect(symbol.at([-hw, hh]), symbol.at([hw, -hh]), BODY, false);
        for pin in draft.pins.iter().filter(|p| p.unit == *unit) {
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
            if pin_chosen(&pin.number) {
                selected(&mut canvas, at, 4);
            }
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
            PadShape::Oval | PadShape::RoundRect { .. } => {
                match pad.shape.corner_radius(pad.size) {
                    Ok(r) => canvas.rounded(package.at(a), package.at(b), package.length(r), !open),
                    Err(_) => canvas.cross(centre, OPEN),
                }
            }
            PadShape::Rect => canvas.rect(package.at(a), package.at(b), COPPER, !open),
            PadShape::Custom => canvas.cross(centre, OPEN),
        }
        if let Some(drill) = pad.drill {
            canvas.disc(centre, package.length(drill / 2).max(1), BACKGROUND, true);
        }
        // Left open by design: crossed, so it is told from a pad still waiting for a pin.
        if pad.unused {
            let (pa, pb) = (package.at(a), package.at(b));
            canvas.line(pa, pb, OUTLINE);
            canvas.line([pa[0], pb[1]], [pb[0], pa[1]], OUTLINE);
        }
        if pad_chosen(&pad.number) {
            let r = package.length(pad.size[0].max(pad.size[1]) / 2).max(2);
            selected(&mut canvas, centre, r + 2);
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

/// The symbol as the new sheet read it back: each unit's body, and every pin anchor a wire must
/// touch, with the pins of `chosen` boxed.
pub(super) fn sheet(preview: Option<&SheetPreview>, chosen: Option<&DraftTerminal>) -> Arc<[u8]> {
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
        if chosen.is_some_and(|t| t.pins.contains(&pin.number)) {
            selected(&mut canvas, at, 4);
        }
    }
    canvas.done()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_and_oval_copper_leave_the_cut_corners_empty_in_the_package_drawing() {
        let pixel = |r, filled, x: usize, y: usize| {
            let mut canvas = Canvas::new([32, 24]);
            canvas.rounded([2, 2], [30, 22], r, filled);
            let ix = 4 * (32 * y + x);
            canvas.pixels[ix..ix + 4] == COPPER
        };
        for filled in [true, false] {
            assert!(pixel(0, filled, 2, 2));
            assert!(!pixel(5, filled, 2, 2));
            assert!(pixel(5, filled, 7, 2));
            assert!(!pixel(10, filled, 7, 2));
            assert!(pixel(10, filled, 12, 2));
            assert!(pixel(10, filled, 2, 12));
            assert_eq!(pixel(10, filled, 12, 12), filled);
        }
    }

    /// Whether any pixel of `pixels` (`width` wide) between columns `columns` is `colour`.
    fn painted(
        pixels: &[u8],
        width: usize,
        columns: std::ops::Range<usize>,
        colour: [u8; 4],
    ) -> bool {
        pixels
            .chunks_exact(4)
            .enumerate()
            .any(|(i, p)| p == colour && columns.contains(&(i % width)))
    }

    /// GND of a split symbol, with the exposed pad stacked under it, is boxed at its pins on the
    /// symbol half and at its pads on the package half of the component drawing, and at its
    /// anchors on the sheet preview; with nothing selected nothing is boxed.
    #[test]
    fn the_selected_terminal_is_boxed_on_the_symbol_the_package_and_the_sheet() {
        let mut draft = ComponentDraft::new("U_Test", "U").expect("a draft");
        draft.draw_body("5.08", "7.62").expect("a body");
        draft.add_pin("1", "IN", "input", "left").expect("IN");
        draft.add_pin("3", "GND", "power_in", "left").expect("GND");
        draft.set_unit("3", "2").expect("GND in unit 2");
        for (number, x, w, h) in [
            ("1", "-1.5", "0.6", "0.4"),
            ("3", "1.5", "0.6", "0.4"),
            ("EP", "0", "1.6", "2"),
        ] {
            draft
                .add_pad(number, "smd", "rect", x, "0", w, h, "")
                .expect("a pad");
        }
        draft.join("EP", "3").expect("EP lands on GND");
        let ground = draft.terminal("EP").expect("EP is GND's");
        assert_eq!(ground.pins, ["3", "EP"]);

        let width = DRAWING[0] as usize;
        let none = component(Some(&draft), None);
        assert!(!painted(&none, width, 0..width, SELECTED));
        let chosen = component(Some(&draft), Some(&ground));
        assert!(painted(&chosen, width, 0..190, SELECTED), "GND's pin is boxed");
        assert!(painted(&chosen, width, 290..width, SELECTED), "GND's pads are boxed");

        let preview = draft.preview("draw").expect("a preview");
        let width = SHEET[0] as usize;
        assert!(!painted(&sheet(Some(&preview), None), width, 0..width, SELECTED));
        assert!(painted(&sheet(Some(&preview), Some(&ground)), width, 0..width, SELECTED));
    }
}
