//! A multi-line field's text as paragraphs (C-131; `02c` §7.2 "Caret, selection, IME", `05b` §5).
//!
//! Parley's `PlainEditor` lays out its whole buffer again at every edit, so a key in a long text
//! cost the whole text (Records measured 0.3 µs a byte: 17 ms a key at 58 KB). A multi-line field
//! keeps its text as paragraphs instead — one per hard line — each laid out on its own:
//!
//! - an edit lays out the paragraph it is in and no other; the paragraphs after it only move;
//! - only the paragraphs something asks for hold a layout (those a view shows, those the caret
//!   and the selection stand in); the others hold a height, estimated from their length until
//!   they are laid out once;
//! - the committed text is one string, changed in place by each edit (never copied whole), with
//!   the paragraphs as byte ranges of it; the input method's preedit is never part of it.
//!
//! The caret and the selection are places (paragraph, byte). Inside a paragraph they move by
//! Parley's own cursor rules — clusters, words, visual lines, bidirectional text — on that
//! paragraph's layout. A paragraph is laid out *with the line break that ends it*, so a caret
//! before the break, a selection through it and the word rules at a paragraph's two ends are
//! what Parley gives in one layout of the whole text; the empty line Parley adds after that
//! break is left out of the paragraph's height, and a caret there is the next paragraph's start.

use super::field::{Edit, Splice};
use super::{FaceId, TextSys};
use crate::list::SumTree;
use crate::style::TextStyle;
use parley::{
    Affinity, Alignment, AlignmentOptions, Cluster, Cursor, FontFamily, Layout, LineHeight,
    PositionedLayoutItem, Selection, StyleProperty,
};
use smallvec::SmallVec;

/// A place in the text: a paragraph and a byte of the text it lays out — its own, and while the
/// input method composes in it, the preedit too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pos {
    para: u32,
    index: u32,
    aff: Affinity,
}

impl Pos {
    const START: Pos = Pos {
        para: 0,
        index: 0,
        aff: Affinity::Downstream,
    };

    fn key(self) -> (u32, u32) {
        (self.para, self.index)
    }
}

/// What a selection grows by: clusters, or the word or line a double or triple press took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Base {
    Cluster,
    Word(Pos, Pos),
    Line(Pos, Pos),
}

struct Para {
    /// Bytes of its committed text, without the line break.
    len: u32,
    /// Moves when what it shows may have changed (its text, its layout, its preedit).
    stamp: u32,
    /// Its height comes from its layout at this width, not from an estimate.
    measured: bool,
    /// Its layout is of an older text or width: made again before it is used.
    stale: bool,
    lay: Option<Box<Layout<u32>>>,
    /// Its width with no soft break taken; `NAN` until asked.
    max_w: f32,
    /// What assistive technology was last given of it (C-110).
    access: Option<Box<ParaAccess>>,
}

/// A paragraph's text runs as assistive technology has them: Parley's id maps, the ids in order,
/// and where and when they were built.
struct ParaAccess {
    maps: parley::LayoutAccessibility,
    ids: Vec<accesskit::NodeId>,
    stamp: u32,
    origin: [f32; 2],
    /// The run of the empty line after its break was kept (the last, empty paragraph's line).
    phantom: bool,
}

impl Para {
    fn new(len: usize) -> Para {
        Para {
            len: len as u32,
            stamp: 0,
            measured: false,
            stale: false,
            lay: None,
            max_w: f32::NAN,
            access: None,
        }
    }
}

/// The input method's preedit: its text, and where it stands in the committed text.
struct Compose {
    byte: usize,
    text: String,
}

/// What changed since a view last looked ([`Area::take_changes`]).
#[derive(Debug, Default)]
pub struct Changes {
    /// The whole text was replaced: every paragraph is another.
    pub reset: bool,
    /// Paragraphs `at..at + removed` became `inserted` paragraphs, in the order it happened.
    pub splices: SmallVec<[(u32, u32, u32); 2]>,
    /// The text below content y `at` moved by `delta` (a paragraph's height changed, paragraphs
    /// came or went): what a scroll container above the field is told when it looks below.
    pub moved: SmallVec<[(f32, f32); 4]>,
    /// The caret, the selection or the preedit changed.
    pub marks: bool,
}

/// A multi-line field's text, caret and selection.
pub struct Area {
    text: String,
    /// Characters in `text` (the length limit counts them).
    chars: usize,
    paras: Vec<Para>,
    /// Where each paragraph begins in `text`.
    starts: Vec<u32>,
    heights: SumTree,
    style: TextStyle,
    family: String,
    line_h: f32,
    width: Option<f32>,
    anchor: Pos,
    focus: Pos,
    base: Base,
    /// The x a run of line moves keeps (Up, Down).
    h_pos: Option<f32>,
    compose: Option<Compose>,
    /// The input method may hide the caret while it composes.
    show_cursor: bool,
    changes: Changes,
    /// Layouts given back, their allocations kept for the next paragraph laid out.
    #[expect(
        clippy::vec_box,
        reason = "a paragraph holds its layout boxed: the box moves here and back, never the layout"
    )]
    spare: Vec<Box<Layout<u32>>>,
    scratch: String,
    stamp: u32,
    /// The newest selection change asks for no scrolling ([`Area::take_quiet`]).
    quiet: bool,
}

impl std::fmt::Debug for Area {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Area")
            .field("bytes", &self.text.len())
            .field("paragraphs", &self.paras.len())
            .finish_non_exhaustive()
    }
}

/// How many layouts are kept for reuse.
const SPARE: usize = 64;

/// The bytes two texts share at their start and, after it, at their end: the one splice between
/// them, on character boundaries of both.
pub(crate) fn diff_bytes<'a>(old: &str, new: &'a str) -> (usize, usize, &'a str) {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let n = a.len().min(b.len());
    let mut p = 0;
    while p + 64 <= n && a[p..p + 64] == b[p..p + 64] {
        p += 64;
    }
    while p < n && a[p] == b[p] {
        p += 1;
    }
    while !old.is_char_boundary(p) || !new.is_char_boundary(p) {
        p -= 1;
    }
    let max = n - p;
    let mut s = 0;
    while s + 64 <= max && a[a.len() - s - 64..a.len() - s] == b[b.len() - s - 64..b.len() - s] {
        s += 64;
    }
    while s < max && a[a.len() - s - 1] == b[b.len() - s - 1] {
        s += 1;
    }
    while !old.is_char_boundary(a.len() - s) || !new.is_char_boundary(b.len() - s) {
        s -= 1;
    }
    (p, a.len() - p - s, &new[p..b.len() - s])
}

impl Area {
    pub fn new(sys: &TextSys, text: &str, style: TextStyle) -> Area {
        let mut a = Area {
            text: String::new(),
            chars: 0,
            paras: Vec::new(),
            starts: Vec::new(),
            heights: SumTree::default(),
            style,
            family: sys.family(style.face).to_owned(),
            line_h: style.size * style.line_height,
            width: None,
            anchor: Pos::START,
            focus: Pos::START,
            base: Base::Cluster,
            h_pos: None,
            compose: None,
            show_cursor: true,
            changes: Changes::default(),
            spare: Vec::new(),
            scratch: String::new(),
            stamp: 0,
            quiet: false,
        };
        a.set_text(text);
        a.changes = Changes::default();
        a
    }

    /// The committed text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Characters of the committed text.
    pub fn chars(&self) -> usize {
        self.chars
    }

    pub fn style(&self) -> TextStyle {
        self.style
    }

    pub fn is_composing(&self) -> bool {
        self.compose.is_some()
    }

    pub fn para_count(&self) -> u32 {
        self.paras.len() as u32
    }

    /// Replaces the whole text; the caret goes to its start.
    pub fn set_text(&mut self, text: &str) {
        self.text.clear();
        self.text.push_str(text);
        self.chars = text.chars().count();
        for p in self.paras.drain(..) {
            if let Some(l) = p.lay
                && self.spare.len() < SPARE
            {
                self.spare.push(l);
            }
        }
        self.starts.clear();
        let mut start = 0usize;
        while let Some(n) = text[start..].find('\n') {
            self.paras.push(Para::new(n));
            self.starts.push(start as u32);
            start += n + 1;
        }
        self.paras.push(Para::new(text.len() - start));
        self.starts.push(start as u32);
        let est: Vec<f32> = (0..self.paras.len()).map(|k| self.estimate(k)).collect();
        self.heights = SumTree::default();
        self.heights.splice(0, 0, est);
        self.compose = None;
        self.show_cursor = true;
        self.anchor = Pos::START;
        self.focus = Pos::START;
        self.base = Base::Cluster;
        self.h_pos = None;
        self.changes = Changes {
            reset: true,
            marks: true,
            ..Default::default()
        };
    }

    fn range(&self, k: usize) -> std::ops::Range<usize> {
        let s = self.starts[k] as usize;
        s..s + self.paras[k].len as usize
    }

    /// Whether paragraph `k` ends with a line break (every one but the last).
    fn breaks(&self, k: usize) -> bool {
        k + 1 < self.paras.len()
    }

    /// The paragraph holding committed byte `b` (a byte at a line break is its paragraph's end).
    fn para_of(&self, b: usize) -> usize {
        self.starts
            .partition_point(|s| (*s as usize) <= b)
            .saturating_sub(1)
    }

    /// The preedit in paragraph `k`: where it starts in the paragraph, and its length.
    fn preedit_in(&self, k: usize) -> Option<(usize, usize)> {
        let c = self.compose.as_ref()?;
        (self.para_of(c.byte) == k).then(|| (c.byte - self.starts[k] as usize, c.text.len()))
    }

    /// The length of what paragraph `k` lays out, without its line break.
    fn lay_len(&self, k: usize) -> usize {
        self.paras[k].len as usize + self.preedit_in(k).map_or(0, |p| p.1)
    }

    /// The committed byte, inside its paragraph, of place `p` (a place in the preedit is where
    /// the preedit stands).
    fn committed_index(&self, p: Pos) -> usize {
        let i = p.index as usize;
        match self.preedit_in(p.para as usize) {
            Some((at, len)) if i >= at + len => i - len,
            Some((at, _)) if i > at => at,
            _ => i,
        }
    }

    /// The committed byte of place `p`.
    fn global(&self, p: Pos) -> usize {
        self.starts[p.para as usize] as usize + self.committed_index(p)
    }

    /// The place of committed byte `b` (after the preedit when the preedit stands there).
    fn place(&self, b: usize, aff: Affinity) -> Pos {
        let b = b.min(self.text.len());
        let k = self.para_of(b);
        let mut i = b - self.starts[k] as usize;
        if let Some((at, len)) = self.preedit_in(k)
            && i >= at
        {
            i += len;
        }
        Pos {
            para: k as u32,
            index: i as u32,
            aff: if i == 0 { Affinity::Downstream } else { aff },
        }
    }

    /// The end of the text.
    fn end(&self) -> Pos {
        let k = self.paras.len() - 1;
        let i = self.lay_len(k);
        Pos {
            para: k as u32,
            index: i as u32,
            aff: if i == 0 {
                Affinity::Downstream
            } else {
                Affinity::Upstream
            },
        }
    }

    fn bump(&mut self, k: usize) {
        self.stamp = self.stamp.wrapping_add(1);
        self.paras[k].stamp = self.stamp;
    }

    /// The height paragraph `k` is taken to have before it is laid out: its lines at half an em a
    /// Latin character (about an em for the others).
    fn estimate(&self, k: usize) -> f32 {
        let Some(w) = self.width else {
            return self.line_h;
        };
        let bytes = &self.text.as_bytes()[self.range(k)];
        if (bytes.len() as f32) * self.style.size <= w {
            return self.line_h;
        }
        let (mut ascii, mut other) = (0u32, 0u32);
        for &b in bytes {
            if b < 0x80 {
                ascii += 1;
            } else if b & 0xC0 != 0x80 {
                other += 1;
            }
        }
        let est = (ascii as f32 * 0.5 + other as f32 * 0.95) * self.style.size;
        (est / w.max(1.0)).ceil().max(1.0) * self.line_h
    }

    /// The wrap width (`None`: no wrapping). Every layout is of the old width: the measured
    /// heights become estimates again.
    pub fn set_width(&mut self, w: Option<f32>) {
        let w = w.map(|v| v.max(1.0));
        if w == self.width {
            return;
        }
        self.width = w;
        let total = self.heights.total();
        for k in 0..self.paras.len() {
            let p = &mut self.paras[k];
            p.measured = false;
            p.stale = p.lay.is_some();
            if p.stale {
                self.stamp = self.stamp.wrapping_add(1);
                p.stamp = self.stamp;
            }
            let e = self.estimate(k);
            self.heights.set(k, e);
        }
        let d = self.heights.total() - total;
        if d != 0.0 {
            self.changes.moved.push((0.0, d));
        }
        self.changes.marks = true;
    }

    pub fn width(&self) -> Option<f32> {
        self.width
    }

    /// A new text style (a change of theme). A new colour alone keeps every layout (the encoder
    /// reads the colour from the style); a new face, size or line height makes every layout one
    /// of the old style: the measured heights become estimates again, as after a new width.
    pub fn set_style(&mut self, sys: &TextSys, style: TextStyle) {
        let shape = (style.face, style.size, style.line_height)
            != (self.style.face, self.style.size, self.style.line_height);
        if !shape {
            if style.colour != self.style.colour {
                self.style = style;
                self.changes.marks = true;
            }
            return;
        }
        self.style = style;
        self.family = sys.family(style.face).to_owned();
        self.line_h = style.size * style.line_height;
        let total = self.heights.total();
        for k in 0..self.paras.len() {
            let p = &mut self.paras[k];
            p.measured = false;
            p.stale = p.lay.is_some();
            if p.stale {
                self.stamp = self.stamp.wrapping_add(1);
                p.stamp = self.stamp;
            }
            let e = self.estimate(k);
            self.heights.set(k, e);
        }
        let d = self.heights.total() - total;
        if d != 0.0 {
            self.changes.moved.push((0.0, d));
        }
        self.changes.marks = true;
    }

    /// The fonts changed under the text (the late face came: `TextSys::take_late_face`): every
    /// layout is one of the old fonts, as after a new width or a new face.
    pub fn fonts_changed(&mut self) {
        let total = self.heights.total();
        for k in 0..self.paras.len() {
            let p = &mut self.paras[k];
            p.measured = false;
            p.stale = p.lay.is_some();
            if p.stale {
                self.stamp = self.stamp.wrapping_add(1);
                p.stamp = self.stamp;
            }
            let e = self.estimate(k);
            self.heights.set(k, e);
        }
        let d = self.heights.total() - total;
        if d != 0.0 {
            self.changes.moved.push((0.0, d));
        }
        self.changes.marks = true;
    }

    /// The height of the whole text: laid-out paragraphs at their height, the others estimated.
    pub fn height(&mut self) -> f32 {
        self.heights.total().round().max(self.line_h)
    }

    /// The top of paragraph `i`, on a whole pixel (`i` may be the count: the text's bottom).
    pub fn top(&mut self, i: u32) -> f32 {
        self.heights.offset_of(i as usize).round()
    }

    /// The tops and heights of paragraphs `first..first + n`, each on whole pixels: `f(k, top,
    /// height)` for the `k`-th of them.
    pub fn tops(&mut self, first: u32, n: u32, mut f: impl FnMut(u32, f32, f32)) {
        let mut at = self.heights.offset_of(first as usize);
        for k in 0..n {
            let next = at + self.heights.get((first + k) as usize);
            f(k, at.round(), next.round() - at.round());
            at = next;
        }
    }

    /// The paragraph at content y `y`.
    pub fn para_at(&mut self, y: f32) -> u32 {
        let n = self.paras.len();
        let mut i = self.heights.index_at(y.max(0.0)).min(n - 1);
        while i > 0 && y < self.heights.offset_of(i).round() {
            i -= 1;
        }
        while i + 1 < n && y >= self.heights.offset_of(i + 1).round() {
            i += 1;
        }
        i as u32
    }

    /// Whether paragraph `i` holds a layout that is current.
    pub fn laid(&self, i: u32) -> bool {
        self.paras
            .get(i as usize)
            .is_some_and(|p| p.lay.is_some() && !p.stale)
    }

    /// What paragraph `i` last changed at: a view draws it again when this moved.
    pub fn para_stamp(&self, i: u32) -> u32 {
        self.paras.get(i as usize).map_or(0, |p| p.stamp)
    }

    /// Lays paragraph `i` out, unless it is: its height is then measured.
    pub fn ensure(&mut self, sys: &mut TextSys, i: u32) {
        let k = i as usize;
        if k >= self.paras.len() || (self.paras[k].lay.is_some() && !self.paras[k].stale) {
            return;
        }
        let brk = self.breaks(k);
        let pre = self.preedit_in(k);
        let r = self.range(k);
        let mut lay = self.paras[k]
            .lay
            .take()
            .or_else(|| self.spare.pop())
            .unwrap_or_default();
        {
            let text: &str = match (pre, &self.compose) {
                (Some((at, _)), Some(c)) => {
                    self.scratch.clear();
                    self.scratch.push_str(&self.text[r.start..r.start + at]);
                    self.scratch.push_str(&c.text);
                    self.scratch
                        .push_str(&self.text[r.start + at..r.end + brk as usize]);
                    &self.scratch
                }
                _ => &self.text[r.start..r.end + brk as usize],
            };
            sys.note_late(text);
            let mut b = sys.lcx.ranged_builder(&mut sys.fcx, text, 1.0, true);
            b.push_default(StyleProperty::FontSize(self.style.size));
            b.push_default(StyleProperty::FontFamily(FontFamily::named(&self.family)));
            b.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(
                self.style.line_height,
            )));
            b.push_default(StyleProperty::Brush(self.style.colour));
            if let Some((at, len)) = pre {
                b.push(StyleProperty::Underline(true), at..at + len);
            }
            b.build_into(&mut lay, text);
        }
        lay.break_all_lines(self.width);
        lay.align(Alignment::Start, AlignmentOptions::default());
        let h = real_height(&lay, brk, self.line_h);
        let p = &mut self.paras[k];
        p.lay = Some(lay);
        p.stale = false;
        p.measured = true;
        let d = self.heights.set(k, h);
        if d != 0.0 {
            let at = self.heights.offset_of(k);
            self.changes.moved.push((at, d));
        }
        sys.stats.paragraphs += 1;
    }

    /// Gives up paragraph `i`'s layout (it left every view); its height stays. The paragraphs the
    /// caret and the selection's other end stand in keep theirs.
    pub fn release(&mut self, i: u32) {
        if i == self.focus.para || i == self.anchor.para {
            return;
        }
        if let Some(p) = self.paras.get_mut(i as usize) {
            p.access = None;
            if let Some(l) = p.lay.take()
                && self.spare.len() < SPARE
            {
                self.spare.push(l);
            }
            p.stale = false;
        }
    }

    fn lay(&self, k: usize) -> &Layout<u32> {
        static EMPTY: std::sync::OnceLock<Layout<u32>> = std::sync::OnceLock::new();
        match self.paras[k].lay.as_deref() {
            Some(l) => l,
            None => EMPTY.get_or_init(Layout::default),
        }
    }

    /// Lines of paragraph `k`'s layout without the empty one after its break.
    fn real_lines(&self, k: usize) -> usize {
        let n = self.lay(k).len();
        if self.breaks(k) && n >= 2 { n - 1 } else { n }
    }

    /// The widest paragraph with no soft break taken: the text's natural width. Paragraphs not
    /// asked before are shaped once for it.
    pub fn natural_width(&mut self, sys: &mut TextSys) -> f32 {
        let mut max = 0.0f32;
        for k in 0..self.paras.len() {
            if self.paras[k].max_w.is_nan() {
                let w = match self.paras[k]
                    .lay
                    .as_deref()
                    .filter(|_| !self.paras[k].stale)
                {
                    Some(l) => l.calculate_content_widths().max,
                    None => {
                        let was = self.width;
                        self.width = None;
                        let held = self.paras[k].lay.take();
                        let (measured, stale) = (self.paras[k].measured, self.paras[k].stale);
                        let h = self.heights.get(k);
                        let moved = self.changes.moved.len();
                        self.ensure(sys, k as u32);
                        let w = self.lay(k).calculate_content_widths().max;
                        self.width = was;
                        if let Some(l) = self.paras[k].lay.take()
                            && self.spare.len() < SPARE
                        {
                            self.spare.push(l);
                        }
                        self.paras[k].lay = held;
                        self.paras[k].measured = measured;
                        self.paras[k].stale = stale;
                        self.heights.set(k, h);
                        self.changes.moved.truncate(moved);
                        w
                    }
                };
                self.paras[k].max_w = w;
            }
            max = max.max(self.paras[k].max_w);
        }
        max
    }

    fn cursor(&self, p: Pos) -> Cursor {
        Cursor::from_byte_index(self.lay(p.para as usize), p.index as usize, p.aff)
    }

    /// A cursor of paragraph `k`'s layout as a place: one past the line break is the next
    /// paragraph's start.
    fn pos(&self, k: usize, c: Cursor) -> Pos {
        if c.index() > self.lay_len(k) && self.breaks(k) {
            return Pos {
                para: k as u32 + 1,
                index: 0,
                aff: Affinity::Downstream,
            };
        }
        Pos {
            para: k as u32,
            index: c.index().min(self.lay_len(k)) as u32,
            aff: c.affinity(),
        }
    }

    fn collapsed(&self) -> bool {
        self.anchor.key() == self.focus.key()
    }

    /// The selection's two ends in text order.
    fn ordered(&self) -> (Pos, Pos) {
        if self.anchor.key() <= self.focus.key() {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }

    fn set_focus(&mut self, p: Pos, extend: bool) {
        if !extend {
            self.anchor = p;
        }
        self.focus = p;
        self.base = Base::Cluster;
        self.changes.marks = true;
    }

    fn caret_at(&mut self, p: Pos) {
        self.h_pos = None;
        self.set_focus(p, false);
    }

    /// Caret (the focus) and anchor as bytes of the committed text.
    pub fn selection_bytes(&self) -> (usize, usize) {
        (self.global(self.focus), self.global(self.anchor))
    }

    /// A password and its mask have the same number of characters but their
    /// UTF-8 byte offsets differ. Transfer only the selection, in either direction.
    pub(super) fn mirror_selection(&mut self, source: &Self) {
        let position = |p: Pos| {
            let index = source.text[..source.global(p)].chars().count();
            let byte = self
                .text
                .char_indices()
                .nth(index)
                .map_or(self.text.len(), |(b, _)| b);
            self.place(byte, p.aff)
        };
        (self.focus, self.anchor) = (position(source.focus), position(source.anchor));
        self.base = Base::Cluster;
        self.h_pos = None;
        self.changes.marks = true;
    }

    /// The selected text; none while composing or when nothing is selected.
    pub fn selected_text(&self) -> Option<&str> {
        if self.is_composing() || self.collapsed() {
            return None;
        }
        let (a, b) = self.ordered();
        self.text
            .get(self.global(a)..self.global(b))
            .filter(|t| !t.is_empty())
    }

    /// The paragraphs the selection's ends stand in.
    pub fn selection_paras(&self) -> (u32, u32) {
        let (a, b) = self.ordered();
        (a.para, b.para)
    }

    /// The caret's paragraph.
    pub fn focus_para(&self) -> u32 {
        self.focus.para
    }

    pub fn select_all(&mut self) {
        self.h_pos = None;
        self.anchor = Pos::START;
        self.focus = self.end();
        self.base = Base::Cluster;
        self.changes.marks = true;
        self.quiet = true;
    }

    /// Whether the newest change of the selection asks for nothing to be brought into view
    /// (select all: the caret goes to the text's end, the view stays); asked once.
    pub fn take_quiet(&mut self) -> bool {
        std::mem::take(&mut self.quiet)
    }

    /// Places the caret after the text.
    pub fn caret_to_end(&mut self) {
        let e = self.end();
        self.caret_at(e);
    }

    /// Places the caret at committed byte `b`.
    pub fn caret_to_byte(&mut self, b: usize) {
        let b = (0..=b.min(self.text.len()))
            .rev()
            .find(|i| self.text.is_char_boundary(*i))
            .unwrap_or(0);
        let p = self.place(
            b,
            if b >= self.text.len() {
                Affinity::Upstream
            } else {
                Affinity::Downstream
            },
        );
        self.caret_at(p);
    }

    /// A step left (`right`: right) in visual order, by a cluster.
    pub fn move_visual(&mut self, sys: &mut TextSys, right: bool, extend: bool) {
        self.h_pos = None;
        if !self.collapsed() && !extend {
            let (a, f) = (self.anchor, self.focus);
            self.ensure(sys, a.para);
            self.ensure(sys, f.para);
            let (ga, gf) = (
                self.cursor(a).geometry(self.lay(a.para as usize), 0.0),
                self.cursor(f).geometry(self.lay(f.para as usize), 0.0),
            );
            let (ka, kf) = ((a.para, ga.y0, ga.x0), (f.para, gf.y0, gf.x0));
            let to = if right == (ka > kf) { a } else { f };
            return self.set_focus(to, false);
        }
        let f = self.focus;
        let k = f.para as usize;
        self.ensure(sys, f.para);
        let c = self.cursor(f);
        let n = if right {
            c.next_visual(self.lay(k))
        } else {
            c.previous_visual(self.lay(k))
        };
        let to = if n == c {
            self.cross(sys, f, right)
        } else {
            self.pos(k, n)
        };
        self.set_focus(to, extend);
    }

    /// A step that found nothing further in its paragraph, to the right (`right`) or the left:
    /// in text order — the way the paragraph reads — the place before the break above its first
    /// byte, or the start of the paragraph below its last.
    fn cross(&mut self, sys: &mut TextSys, f: Pos, right: bool) -> Pos {
        let k = f.para as usize;
        let forward = right != self.lay(k).is_rtl();
        if !forward && f.index == 0 && k > 0 {
            self.ensure(sys, f.para - 1);
            return Pos {
                para: f.para - 1,
                index: self.lay_len(k - 1) as u32,
                aff: Affinity::Downstream,
            };
        }
        if forward && f.index as usize >= self.lay_len(k) && self.breaks(k) {
            return Pos {
                para: f.para + 1,
                index: 0,
                aff: Affinity::Downstream,
            };
        }
        f
    }

    /// A step left or right by a word.
    pub fn move_word(&mut self, sys: &mut TextSys, right: bool, extend: bool) {
        self.h_pos = None;
        let f = self.focus;
        let k = f.para as usize;
        self.ensure(sys, f.para);
        let c = self.cursor(f);
        let n = if right {
            c.next_visual_word(self.lay(k))
        } else {
            c.previous_visual_word(self.lay(k))
        };
        let mut to = if n == c {
            self.cross(sys, f, right)
        } else {
            self.pos(k, n)
        };
        if !right
            && n != c
            && to.para == f.para
            && to.index == 0
            && k > 0
            && Cluster::from_byte_index(self.lay(k), 0).is_none_or(|first| first.is_space_or_nbsp())
        {
            to = self.cross(sys, to, false);
        }
        self.set_focus(to, extend);
    }

    /// The line of paragraph `k` that holds content y `y` of its layout (the empty line after its
    /// break excepted).
    fn line_at(&self, k: usize, y: f32) -> usize {
        let lay = self.lay(k);
        let n = self.real_lines(k);
        (0..n)
            .find(|i| lay.get(*i).is_some_and(|l| y < l.metrics().block_max_coord))
            .unwrap_or(n.saturating_sub(1))
    }

    /// The place on line `line` of paragraph `k` nearest x `x`.
    fn on_line(&self, k: usize, line: usize, x: f32) -> Pos {
        let lay = self.lay(k);
        match lay.get(line) {
            Some(l) => {
                let m = l.metrics();
                self.pos(
                    k,
                    Cursor::from_point(lay, x, m.block_max_coord - m.ascent * 0.5),
                )
            }
            None => Pos {
                para: k as u32,
                index: 0,
                aff: Affinity::Downstream,
            },
        }
    }

    /// A line up (`delta` −1) or down (+1), keeping the x the run of moves began at; past the
    /// first line the text's start, past the last its end.
    pub fn move_line(&mut self, sys: &mut TextSys, delta: i32, extend: bool) {
        let f = self.focus;
        let k = f.para as usize;
        self.ensure(sys, f.para);
        let g = self.cursor(f).geometry(self.lay(k), 0.0);
        let x = self.h_pos.unwrap_or(g.x0 as f32);
        let line = self.line_at(k, g.y0 as f32) as i32;
        let lines = self.real_lines(k).max(1) as i32;
        let target = line + delta;
        let (to, keep) = if target < 0 {
            if k == 0 {
                (Pos::START, false)
            } else {
                self.ensure(sys, f.para - 1);
                (
                    self.on_line(k - 1, self.real_lines(k - 1).saturating_sub(1), x),
                    true,
                )
            }
        } else if target >= lines {
            if !self.breaks(k) {
                (self.end(), false)
            } else {
                self.ensure(sys, f.para + 1);
                (self.on_line(k + 1, 0, x), true)
            }
        } else {
            (self.on_line(k, target as usize, x), true)
        };
        self.set_focus(to, extend);
        self.h_pos = keep.then_some(x);
    }

    /// The start (`end`: the end) of the caret's visual line.
    pub fn move_line_edge(&mut self, sys: &mut TextSys, end: bool, extend: bool) {
        self.h_pos = None;
        let f = self.focus;
        let k = f.para as usize;
        self.ensure(sys, f.para);
        let lay = self.lay(k);
        let s: Selection = self.cursor(f).into();
        let c = if end {
            s.line_end(lay, false).focus()
        } else {
            s.line_start(lay, false).focus()
        };
        let to = self.pos(k, c);
        let to = if lay.is_empty() { f } else { to };
        self.set_focus(to, extend);
    }

    /// The start (`end`: the end) of the text.
    pub fn move_text_edge(&mut self, end: bool, extend: bool) {
        self.h_pos = None;
        let to = if end { self.end() } else { Pos::START };
        self.set_focus(to, extend);
    }

    /// Replaces `delete` committed bytes at `at` with `insert`: the one way the committed text
    /// changes. The caret goes after what was inserted. Only the paragraphs the change reaches
    /// are touched; the others move.
    pub fn edit(&mut self, at: usize, delete: usize, insert: &str) -> Splice {
        let at = at.min(self.text.len());
        let delete = delete.min(self.text.len() - at);
        let removed = self.text[at..at + delete].to_string();
        let (p0, p1) = (self.para_of(at), self.para_of(at + delete));
        let head = at - self.starts[p0] as usize;
        let tail = self.starts[p1] as usize + self.paras[p1].len as usize - (at + delete);
        self.text.replace_range(at..at + delete, insert);
        self.chars = self.chars + insert.chars().count() - removed.chars().count();
        if let Some(c) = &mut self.compose {
            if c.byte >= at + delete {
                c.byte = c.byte - delete + insert.len();
            } else if c.byte > at {
                c.byte = at + insert.len();
            }
        }
        let old = p1 - p0 + 1;
        let breaks = insert.bytes().filter(|b| *b == b'\n').count();
        let total = self.heights.total();
        let top = self.heights.offset_of(p0);
        if breaks == 0 && old == 1 {
            let p = &mut self.paras[p0];
            p.len = (head + insert.len() + tail) as u32;
            p.stale = p.lay.is_some();
            p.max_w = f32::NAN;
            if !p.stale {
                p.measured = false;
                let e = self.estimate(p0);
                self.heights.set(p0, e);
            }
            self.bump(p0);
            let d = insert.len() as i64 - delete as i64;
            if d != 0 {
                for s in &mut self.starts[p0 + 1..] {
                    *s = (*s as i64 + d) as u32;
                }
            }
        } else {
            let mut fresh: Vec<Para> = Vec::with_capacity(breaks + 1);
            let mut first = std::mem::replace(&mut self.paras[p0], Para::new(0));
            first.stale = first.lay.is_some();
            first.measured = false;
            first.max_w = f32::NAN;
            first.access = None;
            let mut lens = insert.split('\n').map(str::len);
            first.len = (head + lens.next().unwrap_or(0)) as u32;
            fresh.push(first);
            fresh.extend(lens.map(Para::new));
            if let Some(last) = fresh.last_mut() {
                last.len += tail as u32;
            }
            let new = fresh.len();
            for p in self.paras.splice(p0..=p1, fresh).skip(1) {
                if let Some(l) = p.lay
                    && self.spare.len() < SPARE
                {
                    self.spare.push(l);
                }
            }
            self.starts.truncate(p0 + 1);
            let mut s = self.starts[p0] as usize;
            for k in p0..self.paras.len() - 1 {
                s += self.paras[k].len as usize + 1;
                self.starts.push(s as u32);
            }
            let est: Vec<f32> = (p0..p0 + new).map(|k| self.estimate(k)).collect();
            self.heights.splice(p0, old, est);
            for k in p0..p0 + new {
                self.bump(k);
            }
            self.changes
                .splices
                .push((p0 as u32, old as u32, new as u32));
        }
        let d = self.heights.total() - total;
        if d != 0.0 {
            self.changes.moved.push((top, d));
        }
        let end = at + insert.len();
        let to = self.place(
            end,
            if insert.ends_with('\n') {
                Affinity::Downstream
            } else {
                Affinity::Upstream
            },
        );
        self.caret_at(to);
        Splice {
            at,
            delete,
            insert: insert.to_string(),
            removed,
        }
    }

    /// Replaces the selection with `t` (nothing selected: inserts at the caret).
    pub fn insert(&mut self, t: &str) -> Edit {
        let (a, b) = self.ordered();
        let (lo, hi) = (self.global(a), self.global(b));
        if lo == hi && t.is_empty() {
            return Edit::View;
        }
        text_edit(self.edit(lo, hi - lo, t))
    }

    /// Characters selected (the length limit leaves them out of the count).
    pub fn selected_chars(&self) -> usize {
        let (a, b) = self.ordered();
        self.text
            .get(self.global(a)..self.global(b))
            .map_or(0, |s| s.chars().count())
    }

    /// Removes the selection.
    pub fn delete_selection(&mut self) -> Edit {
        if self.collapsed() {
            return Edit::View;
        }
        self.insert("")
    }

    /// Backspace: the selection, else the cluster's last character before the caret — the whole
    /// cluster of an emoji or of a line break (Parley's rule).
    pub fn backdelete(&mut self, sys: &mut TextSys) -> Edit {
        if !self.collapsed() {
            return self.delete_selection();
        }
        let f = self.focus;
        let k = f.para as usize;
        if f.index == 0 {
            if k == 0 {
                return Edit::View;
            }
            let at = self.starts[k] as usize - 1;
            let sp = self.edit(at, 1, "");
            self.caret_affinity(Affinity::Downstream);
            return Edit::Text(sp);
        }
        self.ensure(sys, f.para);
        let lay = self.lay(k);
        let [up, _] = self.cursor(f).logical_clusters(lay);
        let Some(cluster) = up else {
            return Edit::View;
        };
        let r = cluster.text_range();
        let start = if cluster.is_hard_line_break() || cluster.is_emoji() {
            r.start
        } else {
            let s = self.starts[k] as usize;
            match self
                .text
                .get(s..s + r.end)
                .and_then(|t| t.char_indices().next_back())
            {
                Some((i, _)) => i,
                None => return Edit::View,
            }
        };
        let s = self.starts[k] as usize;
        let sp = self.edit(s + start, r.end - start, "");
        self.caret_affinity(Affinity::Downstream);
        Edit::Text(sp)
    }

    /// The caret (nothing selected) leans towards the text before it or after it: where it
    /// stands when a soft line break falls at its place.
    fn caret_affinity(&mut self, aff: Affinity) {
        let aff = if self.focus.index == 0 {
            Affinity::Downstream
        } else {
            aff
        };
        self.focus.aff = aff;
        self.anchor.aff = aff;
    }

    /// Delete: the selection, else the cluster after the caret (a line break included).
    pub fn delete(&mut self, sys: &mut TextSys) -> Edit {
        if !self.collapsed() {
            return self.delete_selection();
        }
        let f = self.focus;
        let k = f.para as usize;
        self.ensure(sys, f.para);
        let [_, down] = self.cursor(f).logical_clusters(self.lay(k));
        let Some(r) = down.map(|c| c.text_range()).filter(|r| !r.is_empty()) else {
            return Edit::View;
        };
        let s = self.starts[k] as usize;
        let x = self.h_pos;
        let sp = self.edit(s + r.start, r.len(), "");
        self.caret_affinity(f.aff);
        self.h_pos = x;
        Edit::Text(sp)
    }

    /// Ctrl+Backspace: the selection, else back to the previous word's start.
    pub fn backdelete_word(&mut self, sys: &mut TextSys) -> Edit {
        if !self.collapsed() {
            return self.delete_selection();
        }
        let f = self.focus;
        let end = self.global(f);
        let (j, i) = self.word_back(sys, f);
        let start = self.starts[j] as usize + i.min(self.paras[j].len as usize);
        if start >= end || !self.text.is_char_boundary(start) {
            return Edit::View;
        }
        let sp = self.edit(start, end - start, "");
        self.caret_affinity(Affinity::Downstream);
        Edit::Text(sp)
    }

    /// Where Parley's walk back to a word's start ends from place `f`, as it would in one layout
    /// of the whole text: from the cluster before the caret — the break above, at a paragraph's
    /// start — to the nearest cluster before it that starts a word, through the breaks above;
    /// that cluster itself when none does. A paragraph and a byte in it.
    fn word_back(&mut self, sys: &mut TextSys, f: Pos) -> (usize, usize) {
        let k = f.para as usize;
        let (mut j, at) = if f.index > 0 {
            (k, f.index as usize - 1)
        } else if k > 0 {
            (k - 1, self.lay_len(k - 1))
        } else {
            (k, 0)
        };
        self.ensure(sys, j as u32);
        let Some(origin) =
            Cluster::from_byte_index(self.lay(j), at).map(|c| (j, c.text_range().start))
        else {
            return (k, f.index as usize);
        };
        let mut from = origin.1;
        loop {
            if let Some(c) =
                Cluster::from_byte_index(self.lay(j), from).and_then(|c| c.previous_logical_word())
            {
                return (j, c.text_range().start);
            }
            if j == 0 {
                return origin;
            }
            j -= 1;
            self.ensure(sys, j as u32);
            let brk = self.lay_len(j);
            match Cluster::from_byte_index(self.lay(j), brk) {
                Some(c) if c.is_word_boundary() => return (j, brk),
                Some(_) => from = brk,
                None => return origin,
            }
        }
    }

    /// Ctrl+Delete: the selection, else up to the next word's start.
    pub fn delete_word(&mut self, sys: &mut TextSys) -> Edit {
        if !self.collapsed() {
            return self.delete_selection();
        }
        let f = self.focus;
        let k = f.para as usize;
        self.ensure(sys, f.para);
        let start = self.global(f);
        let local = self.cursor(f).next_logical_word(self.lay(k)).index();
        let mut end = self.starts[k] as usize
            + local.min(self.paras[k].len as usize + self.breaks(k) as usize);
        if local > self.paras[k].len as usize && self.breaks(k) {
            self.ensure(sys, f.para + 1);
            let lay = self.lay(k + 1);
            let first = Cursor::from_byte_index(lay, 0, Affinity::Downstream);
            let [_, c] = first.logical_clusters(lay);
            if c.is_some_and(|c| !c.is_word_boundary()) {
                end = self.starts[k + 1] as usize
                    + first
                        .next_logical_word(lay)
                        .index()
                        .min(self.paras[k + 1].len as usize);
            }
        }
        if end <= start || !self.text.is_char_boundary(end) {
            return Edit::View;
        }
        let sp = self.edit(start, end - start, "");
        self.caret_affinity(Affinity::Downstream);
        Edit::Text(sp)
    }

    /// An edit from outside (an undo step, a drop taken away): `delete` bytes at `at` become
    /// `insert`, the caret after them.
    pub fn apply_splice(&mut self, at: usize, delete: usize, insert: &str) -> Edit {
        self.clear_compose();
        if !self.text.is_char_boundary(at)
            || at + delete > self.text.len()
            || !self.text.is_char_boundary(at + delete)
        {
            return Edit::View;
        }
        if delete == 0 && insert.is_empty() {
            let to = self.place(at, Affinity::Upstream);
            self.caret_at(to);
            return Edit::View;
        }
        text_edit(self.edit(at, delete, insert))
    }

    /// The text changed elsewhere (another replica, a receipt that reverted a value): the one
    /// splice between the two texts is applied, and the caret keeps its place relative to it.
    pub fn replace_text(&mut self, text: &str) {
        if text == self.text {
            return;
        }
        self.clear_compose();
        let caret = self.global(self.focus);
        let (at, delete, insert) = diff_bytes(&self.text, text);
        let to = if caret <= at {
            caret
        } else if caret >= at + delete {
            caret - delete + insert.len()
        } else {
            at + insert.len()
        };
        if delete + insert.len() > (self.text.len() + text.len()) / 2 + 64 {
            self.set_text(text);
        } else {
            let insert = insert.to_string();
            self.edit(at, delete, &insert);
        }
        self.caret_to_byte(to);
    }

    /// The preedit: `text` stands where the selection was (which it replaces when it begins), the
    /// caret at `cursor` inside it, hidden when there is none.
    pub fn set_compose(&mut self, text: &str, cursor: Option<(usize, usize)>) -> Edit {
        let mut out = Edit::View;
        let byte = match &self.compose {
            Some(c) => c.byte,
            None => {
                if !self.collapsed() {
                    out = self.delete_selection();
                }
                self.global(self.focus)
            }
        };
        if let Some(old) = self.compose.take() {
            let k = self.para_of(old.byte);
            self.paras[k].stale = self.paras[k].lay.is_some();
        }
        let k = self.para_of(byte);
        self.compose = Some(Compose {
            byte,
            text: text.to_string(),
        });
        self.paras[k].stale = self.paras[k].lay.is_some();
        self.paras[k].max_w = f32::NAN;
        self.bump(k);
        self.show_cursor = cursor.is_some();
        let (a, b) = cursor.unwrap_or((0, 0));
        let at = byte - self.starts[k] as usize;
        let (len, last) = (self.lay_len(k), !self.breaks(k));
        let pos = |i: usize| Pos {
            para: k as u32,
            index: (at + i.min(text.len())) as u32,
            aff: if last && at + i >= len && len > 0 {
                Affinity::Upstream
            } else {
                Affinity::Downstream
            },
        };
        self.anchor = pos(a);
        self.focus = pos(b);
        self.base = Base::Cluster;
        self.h_pos = None;
        self.changes.marks = true;
        out
    }

    /// Ends composing: the preedit goes, the caret stands where it was.
    pub fn clear_compose(&mut self) {
        let Some(c) = self.compose.take() else {
            return;
        };
        let k = self.para_of(c.byte);
        self.paras[k].stale = self.paras[k].lay.is_some();
        self.paras[k].max_w = f32::NAN;
        self.bump(k);
        self.show_cursor = true;
        let to = self.place(
            c.byte,
            if c.byte >= self.text.len() {
                Affinity::Upstream
            } else {
                Affinity::Downstream
            },
        );
        self.caret_at(to);
    }

    /// The input method removes `before` bytes before the selection and `after` after it.
    pub fn delete_surrounding(&mut self, before: usize, after: usize) -> Edit {
        let (a, b) = self.ordered();
        let (lo, hi) = (self.global(a), self.global(b));
        let from = lo.saturating_sub(before);
        let from = if self.text.is_char_boundary(from) {
            from
        } else {
            lo
        };
        let to = (hi + after).min(self.text.len());
        let to = if self.text.is_char_boundary(to) {
            to
        } else {
            hi
        };
        if from == lo && to == hi {
            return Edit::View;
        }
        let kept = self.text[lo..hi].to_string();
        let (in_pre_a, in_pre_f) = (self.in_preedit(self.anchor), self.in_preedit(self.focus));
        let backwards = self.anchor.key() > self.focus.key();
        let (aff_a, aff_f) = if self.collapsed() {
            (Affinity::Downstream, Affinity::Downstream)
        } else {
            (self.anchor.aff, self.focus.aff)
        };
        let x = if from == lo { self.h_pos } else { None };
        let sp = self.edit(from, to - from, &kept);
        self.h_pos = x;
        let (s, e) = (from, from + kept.len());
        let (ab, fb) = if backwards { (e, s) } else { (s, e) };
        self.anchor = self.place_in(ab, in_pre_a, aff_a);
        self.focus = self.place_in(fb, in_pre_f, aff_f);
        self.changes.marks = true;
        Edit::Text(sp)
    }

    /// How far into the preedit place `p` stands, when it stands in it.
    fn in_preedit(&self, p: Pos) -> Option<usize> {
        let (at, len) = self.preedit_in(p.para as usize)?;
        let i = p.index as usize;
        (i >= at && i <= at + len).then(|| i - at)
    }

    /// The place of committed byte `b`, or of `pre` bytes into the preedit, leaning `aff`.
    fn place_in(&self, b: usize, pre: Option<usize>, aff: Affinity) -> Pos {
        match (pre, &self.compose) {
            (Some(off), Some(c)) => {
                let k = self.para_of(c.byte);
                let i = c.byte - self.starts[k] as usize + off.min(c.text.len());
                Pos {
                    para: k as u32,
                    index: i as u32,
                    aff: if i == 0 { Affinity::Downstream } else { aff },
                }
            }
            _ => self.place(b, aff),
        }
    }

    /// The paragraph under content point (x, y) and the point in its layout.
    fn point(&mut self, sys: &mut TextSys, y: f32) -> (usize, f32) {
        let i = self.para_at(y);
        self.ensure(sys, i);
        let top = self.top(i);
        let k = i as usize;
        let h = self
            .lay(k)
            .get(self.real_lines(k).saturating_sub(1))
            .map_or(self.line_h, |l| l.metrics().block_max_coord);
        (k, (y - top).clamp(0.0, (h - 0.01).max(0.0)))
    }

    /// A press at content point (x, y): one press places the caret, two take the word there,
    /// three the line; with Shift the selection reaches the point from its anchor.
    pub fn press(&mut self, sys: &mut TextSys, x: f32, y: f32, clicks: u8, shift: bool) {
        self.h_pos = None;
        let (k, ly) = self.point(sys, y);
        let lay = self.lay(k);
        if shift {
            let target = self.pos(k, Cursor::from_point(lay, x, ly));
            match self.base {
                Base::Cluster => {}
                Base::Word(s, e) | Base::Line(s, e) => {
                    self.anchor = if target.key() < s.key() { e } else { s }
                }
            }
            self.focus = target;
            self.changes.marks = true;
            return;
        }
        match clicks {
            2 => {
                let s = Selection::word_from_point(lay, x, ly);
                let (a, f) = (self.pos(k, s.anchor()), self.pos(k, s.focus()));
                self.anchor = a;
                self.focus = f;
                self.base = Base::Word(a, f);
            }
            3.. => {
                let s = Selection::line_from_point(lay, x, ly);
                let (a, f) = (self.pos(k, s.anchor()), self.pos(k, s.focus()));
                self.anchor = a;
                self.focus = f;
                self.base = Base::Line(a, f);
            }
            _ => {
                let to = self.pos(k, Cursor::from_point(lay, x, ly));
                self.anchor = to;
                self.focus = to;
                self.base = Base::Cluster;
            }
        }
        self.changes.marks = true;
    }

    /// The caret's rectangle (x0, y0, x1, y1) in content coordinates, when it is shown.
    pub fn caret(&mut self, sys: &mut TextSys) -> Option<[f32; 4]> {
        if !self.show_cursor {
            return None;
        }
        let f = self.focus;
        self.ensure(sys, f.para);
        let top = self.top(f.para);
        let lay = self.lay(f.para as usize);
        let b = self.cursor(f).geometry(lay, 1.5);
        let (y0, y1) = if lay.is_empty() {
            (0.0, self.line_h)
        } else {
            (b.y0 as f32, b.y1 as f32)
        };
        Some([b.x0 as f32, top + y0, b.x1 as f32, top + y1])
    }

    /// The rectangles of a mark another editor holds between committed bytes `anchor` and `focus`
    /// (`remote_cursors`), in content coordinates, over the paragraphs of `first..=last` that are
    /// laid out: its caret at `focus`, and the range between the two when they differ. Nothing of
    /// the area's own caret or selection changes, and nothing is laid out for it.
    pub fn mark_rects(
        &mut self,
        anchor: usize,
        focus: usize,
        first: u32,
        last: u32,
    ) -> (Option<[f32; 4]>, Vec<[f32; 4]>) {
        let end = self.text.len();
        let at = |s: &Self, b: usize| {
            let b = (0..=b.min(end))
                .rev()
                .find(|i| s.text.is_char_boundary(*i))
                .unwrap_or(0);
            s.place(
                b,
                if b >= end {
                    Affinity::Upstream
                } else {
                    Affinity::Downstream
                },
            )
        };
        let (a, f) = (at(self, anchor), at(self, focus));
        let caret = if f.para >= first && f.para <= last && self.laid(f.para) {
            let top = self.top(f.para);
            let lay = self.lay(f.para as usize);
            let b = self.cursor(f).geometry(lay, 1.5);
            let (y0, y1) = if lay.is_empty() {
                (0.0, self.line_h)
            } else {
                (b.y0 as f32, b.y1 as f32)
            };
            Some([b.x0 as f32, top + y0, b.x1 as f32, top + y1])
        } else {
            None
        };
        let mut range = Vec::new();
        let (from, to) = if a.key() <= f.key() { (a, f) } else { (f, a) };
        if from.key() != to.key() {
            for i in
                from.para.max(first)..=to.para.min(last).min(self.para_count().saturating_sub(1))
            {
                if !self.laid(i) {
                    continue;
                }
                let top = self.top(i);
                let lay = self.lay(i as usize);
                let start = if i == from.para {
                    Cursor::from_byte_index(lay, from.index as usize, from.aff)
                } else {
                    Cursor::from_byte_index(lay, 0, Affinity::Downstream)
                };
                let stop = if i == to.para {
                    Cursor::from_byte_index(lay, to.index as usize, to.aff)
                } else {
                    Cursor::from_byte_index(lay, usize::MAX, Affinity::Upstream)
                };
                Selection::new(start, stop).geometry_with(lay, |r, _| {
                    range.push([
                        r.x0 as f32,
                        top + r.y0 as f32,
                        r.x1 as f32,
                        top + r.y1 as f32,
                    ])
                });
            }
        }
        (caret, range)
    }

    /// The selection's rectangles inside paragraph `i`, in the paragraph's own coordinates
    /// (its top is y 0); a selection that goes on past the paragraph covers its line break.
    pub fn selection_in(&self, i: u32, out: &mut Vec<[f32; 4]>) {
        if self.collapsed() || self.is_composing() || !self.laid(i) {
            return;
        }
        let (a, b) = self.ordered();
        if i < a.para || i > b.para {
            return;
        }
        let k = i as usize;
        let lay = self.lay(k);
        let from = if i == a.para {
            Cursor::from_byte_index(lay, a.index as usize, a.aff)
        } else {
            Cursor::from_byte_index(lay, 0, Affinity::Downstream)
        };
        let to = if i == b.para {
            Cursor::from_byte_index(lay, b.index as usize, b.aff)
        } else {
            Cursor::from_byte_index(lay, usize::MAX, Affinity::Upstream)
        };
        Selection::new(from, to).geometry_with(lay, |r, _| {
            out.push([r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32])
        });
    }

    /// The selection's rectangles in content coordinates, over paragraphs `first..=last`, each
    /// laid out for it.
    pub fn selection(&mut self, sys: &mut TextSys, first: u32, last: u32) -> Vec<[f32; 4]> {
        if self.collapsed() || self.is_composing() {
            return Vec::new();
        }
        let (a, b) = self.selection_paras();
        for i in a.max(first)..=b.min(last).min(self.para_count() - 1) {
            self.ensure(sys, i);
        }
        self.selection_drawn(first, last)
    }

    /// The selection's rectangles in content coordinates over the paragraphs of `first..=last`
    /// that are laid out: what a view draws under the rows it shows.
    pub fn selection_drawn(&mut self, first: u32, last: u32) -> Vec<[f32; 4]> {
        let mut out = Vec::new();
        if self.collapsed() || self.is_composing() {
            return out;
        }
        let (a, b) = self.selection_paras();
        for i in a.max(first)..=b.min(last).min(self.para_count() - 1) {
            let n = out.len();
            self.selection_in(i, &mut out);
            if out.len() > n {
                let top = self.top(i);
                for r in &mut out[n..] {
                    r[1] += top;
                    r[3] += top;
                }
            }
        }
        out
    }

    /// The preedit's rectangles, in paragraph `i`'s coordinates, to underline (the paragraph laid
    /// out).
    pub fn preedit_in_para(&self, i: u32, out: &mut Vec<[f32; 4]>) {
        let Some((at, len)) = self.preedit_in(i as usize) else {
            return;
        };
        if !self.laid(i) {
            return;
        }
        let lay = self.lay(i as usize);
        let end = if at + len >= self.lay_len(i as usize) {
            Cursor::from_byte_index(lay, at + len, Affinity::Upstream)
        } else {
            Cursor::from_byte_index(lay, at + len, Affinity::Downstream)
        };
        Selection::new(Cursor::from_byte_index(lay, at, Affinity::Downstream), end)
            .geometry_with(lay, |r, _| {
                out.push([r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32])
            });
    }

    /// The preedit's paragraph.
    pub fn preedit_para(&self) -> Option<u32> {
        self.compose.as_ref().map(|c| self.para_of(c.byte) as u32)
    }

    /// The rectangle the input method's popup avoids, in content coordinates: the preedit, or
    /// the caret's line of the selection, with room for a few characters around it.
    pub fn ime_area(&mut self, sys: &mut TextSys) -> [f32; 4] {
        let f = self.focus;
        self.ensure(sys, f.para);
        let top = self.top(f.para);
        let k = f.para as usize;
        let mut rects = Vec::new();
        self.preedit_in_para(f.para, &mut rects);
        let lay = self.lay(k);
        let caret = self.cursor(f).geometry(lay, 0.0);
        let caret = if lay.is_empty() {
            [0.0, 0.0, 0.0, self.line_h]
        } else {
            [
                caret.x0 as f32,
                caret.y0 as f32,
                caret.x1 as f32,
                caret.y1 as f32,
            ]
        };
        let mut area = caret;
        if rects.is_empty() {
            let mut sel = Vec::new();
            self.selection_in(f.para, &mut sel);
            for r in sel.iter().filter(|r| r[1] == caret[1]) {
                area = [
                    area[0].min(r[0]),
                    area[1].min(r[1]),
                    area[2].max(r[2]),
                    area[3].max(r[3]),
                ];
            }
        } else {
            area = rects[0];
            for r in &rects[1..] {
                area = [
                    area[0].min(r[0]),
                    area[1].min(r[1]),
                    area[2].max(r[2]),
                    area[3].max(r[3]),
                ];
            }
        }
        let inflate = 3.0 * 0.6 * self.style.size;
        let w = self.width.unwrap_or(f32::INFINITY);
        [
            (area[0] - inflate).max(0.0),
            top + area[1],
            (area[2] + inflate).min(w),
            top + area[3],
        ]
    }

    /// Paragraph `i`'s glyphs — face, glyph, x and baseline y in the paragraph's coordinates —
    /// in drawing order. It must be laid out ([`Area::ensure`]).
    pub fn glyphs(&self, sys: &TextSys, i: u32, mut f: impl FnMut(FaceId, u16, f32, f32)) {
        let k = i as usize;
        if k >= self.paras.len() {
            return;
        }
        for line in self.lay(k).lines() {
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(run) = item else {
                    continue;
                };
                let font = run.run().font();
                let key = (font.data.id(), font.index);
                let face = sys
                    .blobs
                    .iter()
                    .find(|b| (b.0, b.1) == key)
                    .map_or(self.style.face, |b| b.2);
                for g in run.positioned_glyphs() {
                    f(face, g.id as u16, g.x, g.y);
                }
            }
        }
    }

    /// The whole text's layout as one, every paragraph laid out for it (tests, and whatever needs
    /// all of it at once; a view draws paragraph by paragraph).
    pub fn whole_layout(&mut self, sys: &mut TextSys) -> super::TextLayout {
        let mut out = super::TextLayout {
            wrap: self.width.unwrap_or(f32::INFINITY),
            ..Default::default()
        };
        for i in 0..self.para_count() {
            self.ensure(sys, i);
            let top = self.top(i);
            let k = i as usize;
            let lay = self.lay(k);
            for (n, line) in lay.lines().enumerate() {
                if n >= self.real_lines(k) {
                    break;
                }
                let m = line.metrics();
                let first = out.glyphs.len() as u32;
                for item in line.items() {
                    let PositionedLayoutItem::GlyphRun(run) = item else {
                        continue;
                    };
                    let font = run.run().font();
                    let key = (font.data.id(), font.index);
                    let face = sys
                        .blobs
                        .iter()
                        .find(|b| (b.0, b.1) == key)
                        .map_or(self.style.face, |b| b.2);
                    out.glyphs
                        .extend(run.positioned_glyphs().map(|g| super::PGlyph {
                            face,
                            gid: g.id as u16,
                            x: g.x,
                            y: top + g.y,
                        }));
                }
                let width = m.advance - m.trailing_whitespace;
                out.lines.push(super::LineInfo {
                    top: top + m.block_min_coord,
                    height: m.line_height,
                    baseline: top + m.baseline,
                    width,
                    glyphs: (first, out.glyphs.len() as u32),
                });
                out.width = out.width.max(width);
            }
            let w = lay.calculate_content_widths();
            out.max_content = out.max_content.max(w.max);
            out.min_content = out.min_content.max(w.min);
        }
        out.height = self.height();
        out
    }

    /// What changed since the last call.
    pub fn take_changes(&mut self) -> Changes {
        std::mem::take(&mut self.changes)
    }

    /// Whether something changed since the last [`Area::take_changes`].
    pub fn changed(&self) -> bool {
        let c = &self.changes;
        c.reset || c.marks || !c.splices.is_empty() || !c.moved.is_empty()
    }

    /// The text runs of paragraphs `first..=last` as children of `node`, placed from `origin` (the
    /// content's top-left in the item's space), and the caret and selection on `node`. A
    /// paragraph that did not change since it was last given keeps its runs: only its ids are
    /// named again. The runs of the empty line Parley lays after a paragraph's break are left
    /// out, except the one that is the text's last, empty line.
    #[allow(
        clippy::too_many_arguments,
        reason = "the paragraphs given, and where their runs go"
    )]
    pub fn access_runs(
        &mut self,
        sys: &mut TextSys,
        first: u32,
        last: u32,
        update: &mut accesskit::TreeUpdate,
        node: &mut accesskit::Node,
        mut next_id: impl FnMut() -> accesskit::NodeId,
        origin: [f32; 2],
    ) {
        let n = self.paras.len();
        let last = (last as usize).min(n - 1);
        for k in (first as usize).min(n)..=last {
            self.ensure(sys, k as u32);
            let top = self.top(k as u32);
            let at = [origin[0], origin[1] + top];
            let phantom =
                k + 2 == n && self.paras[n - 1].len == 0 && self.preedit_in(n - 1).is_none();
            if k + 1 == n && self.paras[k].len == 0 && k > 0 && self.preedit_in(k).is_none() {
                continue;
            }
            let stamp = self.paras[k].stamp;
            if let Some(acc) = self.paras[k].access.as_deref()
                && acc.stamp == stamp
                && acc.origin == at
                && acc.phantom == phantom
            {
                for id in &acc.ids {
                    node.push_child(*id);
                }
                continue;
            }
            let brk = self.breaks(k);
            let pre = self.preedit_in(k);
            let r = self.range(k);
            let text: String = match (pre, &self.compose) {
                (Some((p, _)), Some(c)) => format!(
                    "{}{}{}",
                    &self.text[r.start..r.start + p],
                    c.text,
                    &self.text[r.start + p..r.end + brk as usize]
                ),
                _ => self.text[r.start..r.end + brk as usize].to_string(),
            };
            let para = &mut self.paras[k];
            let mut acc = para.access.take().unwrap_or_else(|| {
                Box::new(ParaAccess {
                    maps: Default::default(),
                    ids: Vec::new(),
                    stamp: 0,
                    origin: at,
                    phantom: false,
                })
            });
            let Some(lay) = para.lay.as_deref() else {
                continue;
            };
            let (nodes0, kids0) = (update.nodes.len(), node.children().len());
            acc.maps.build_nodes(
                &text,
                lay,
                update,
                node,
                &mut next_id,
                f64::from(at[0]),
                f64::from(at[1]),
                |_, _| {},
            );
            if brk
                && !phantom
                && update.nodes.len() > nodes0
                && update
                    .nodes
                    .last()
                    .is_some_and(|(_, run)| run.value().is_none_or(str::is_empty))
            {
                update.nodes.pop();
                let mut kids: Vec<accesskit::NodeId> = node.children().to_vec();
                kids.pop();
                node.set_children(kids);
            }
            acc.ids = node.children()[kids0..].to_vec();
            acc.stamp = stamp;
            acc.origin = at;
            acc.phantom = phantom;
            self.paras[k].access = Some(acc);
        }
        if self.show_cursor {
            if let (Some(a), Some(f)) = (self.access_pos(self.anchor), self.access_pos(self.focus))
            {
                node.set_text_selection(accesskit::TextSelection {
                    anchor: a,
                    focus: f,
                });
            }
        } else {
            node.clear_text_selection();
        }
        node.add_action(accesskit::Action::SetTextSelection);
    }

    /// Place `p` as assistive technology names it: a run and a character in it.
    fn access_pos(&self, p: Pos) -> Option<accesskit::TextPosition> {
        let n = self.paras.len();
        let k = p.para as usize;
        if k + 1 == n && k > 0 && self.paras[k].len == 0 && self.preedit_in(k).is_none() {
            let acc = self.paras[k - 1].access.as_deref()?;
            let lay = self.paras[k - 1].lay.as_deref()?;
            return Cursor::from_byte_index(lay, usize::MAX, Affinity::Upstream)
                .to_access_position(lay, &acc.maps);
        }
        let acc = self.paras[k].access.as_deref()?;
        let lay = self.paras[k].lay.as_deref()?;
        self.cursor(p).to_access_position(lay, &acc.maps)
    }

    /// Assistive technology set the caret or the selection, by the runs it was last given.
    pub fn select_from_access(&mut self, sel: &accesskit::TextSelection) -> bool {
        let find = |a: &Area, pos: &accesskit::TextPosition| -> Option<Pos> {
            (0..a.paras.len()).find_map(|k| {
                let acc = a.paras[k].access.as_deref()?;
                let lay = a.paras[k].lay.as_deref()?;
                Cursor::from_access_position(pos, lay, &acc.maps).map(|c| a.pos(k, c))
            })
        };
        let (Some(a), Some(f)) = (find(self, &sel.anchor), find(self, &sel.focus)) else {
            return false;
        };
        self.h_pos = None;
        self.anchor = a;
        self.focus = f;
        self.base = Base::Cluster;
        self.changes.marks = true;
        true
    }
}

/// What a splice did, for the caller: a change of text, unless it put back what it took (the
/// caret moved, the text did not: no step of anyone's history).
fn text_edit(sp: Splice) -> Edit {
    if sp.removed == sp.insert {
        Edit::View
    } else {
        Edit::Text(sp)
    }
}

/// The height of a paragraph's own lines: its layout's, less the empty line after its break.
fn real_height(lay: &Layout<u32>, brk: bool, line_h: f32) -> f32 {
    let n = lay.len();
    if n == 0 {
        return line_h;
    }
    if brk && n >= 2 {
        let phantom = lay.get(n - 1).map_or(line_h, |l| l.metrics().line_height);
        return (lay.height() - phantom).max(line_h);
    }
    lay.height().max(line_h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::field::{Field, Source};
    use crate::text::keys::keysym;
    use crate::text::tests::text_sys;
    use crate::text::whole::Whole;
    use lince_wire::{ImeEvent, Mods};

    /// What the comparison drives: a field, and the reference it is compared with — Parley's
    /// editor over one layout of the whole text ([`Whole`], the field as it was before C-131).
    trait Engine {
        fn key(&mut self, sys: &mut TextSys, ks: u32, mods: Mods, text: Option<&str>) -> Edit;
        fn ime(&mut self, sys: &mut TextSys, ev: &ImeEvent) -> Edit;
        fn press(&mut self, sys: &mut TextSys, x: f32, y: f32, clicks: u8, shift: bool) -> Edit;
        fn insert_text(&mut self, sys: &mut TextSys, t: &str, source: Source) -> Edit;
        fn apply_splice(
            &mut self,
            sys: &mut TextSys,
            at: usize,
            delete: usize,
            insert: &str,
        ) -> Edit;
        fn caret(&mut self, sys: &mut TextSys) -> Option<[f32; 4]>;
        fn selection(&mut self, sys: &mut TextSys) -> Vec<[f32; 4]>;
        fn preedit(&mut self, sys: &mut TextSys) -> Vec<[f32; 4]>;
    }

    impl Engine for Field {
        fn key(&mut self, sys: &mut TextSys, ks: u32, mods: Mods, text: Option<&str>) -> Edit {
            Field::key(self, sys, ks, mods, text)
        }
        fn ime(&mut self, sys: &mut TextSys, ev: &ImeEvent) -> Edit {
            Field::ime(self, sys, ev)
        }
        fn press(&mut self, sys: &mut TextSys, x: f32, y: f32, clicks: u8, shift: bool) -> Edit {
            Field::press(self, sys, x, y, clicks, shift)
        }
        fn insert_text(&mut self, sys: &mut TextSys, t: &str, source: Source) -> Edit {
            Field::insert_text(self, sys, t, source)
        }
        fn apply_splice(
            &mut self,
            sys: &mut TextSys,
            at: usize,
            delete: usize,
            insert: &str,
        ) -> Edit {
            Field::apply_splice(self, sys, at, delete, insert)
        }
        fn caret(&mut self, sys: &mut TextSys) -> Option<[f32; 4]> {
            Field::caret(self, sys)
        }
        fn selection(&mut self, sys: &mut TextSys) -> Vec<[f32; 4]> {
            Field::selection(self, sys)
        }
        fn preedit(&mut self, sys: &mut TextSys) -> Vec<[f32; 4]> {
            Field::preedit(self, sys)
        }
    }

    impl Engine for Whole {
        fn key(&mut self, sys: &mut TextSys, ks: u32, mods: Mods, text: Option<&str>) -> Edit {
            Whole::key(self, sys, ks, mods, text)
        }
        fn ime(&mut self, sys: &mut TextSys, ev: &ImeEvent) -> Edit {
            Whole::ime(self, sys, ev)
        }
        fn press(&mut self, sys: &mut TextSys, x: f32, y: f32, clicks: u8, shift: bool) -> Edit {
            Whole::press(self, sys, x, y, clicks, shift)
        }
        fn insert_text(&mut self, sys: &mut TextSys, t: &str, source: Source) -> Edit {
            Whole::insert_text(self, sys, t, source)
        }
        fn apply_splice(
            &mut self,
            sys: &mut TextSys,
            at: usize,
            delete: usize,
            insert: &str,
        ) -> Edit {
            Whole::apply_splice(self, sys, at, delete, insert)
        }
        fn caret(&mut self, _sys: &mut TextSys) -> Option<[f32; 4]> {
            Whole::caret(self)
        }
        fn selection(&mut self, _sys: &mut TextSys) -> Vec<[f32; 4]> {
            Whole::selection(self)
        }
        fn preedit(&mut self, _sys: &mut TextSys) -> Vec<[f32; 4]> {
            Whole::preedit(self)
        }
    }

    fn style() -> TextStyle {
        TextStyle {
            face: 0,
            size: 14.0,
            line_height: 1.3,
            colour: 0xFFFF_FFFF,
        }
    }

    /// The same text twice: in one layout of the whole (the reference), and in a field. Every
    /// input goes to both; they must agree.
    struct Pair {
        whole: Whole,
        paras: Field,
    }

    impl Pair {
        fn new(sys: &mut TextSys, text: &str, width: f32) -> Pair {
            Pair::of(sys, text, width, true)
        }

        fn of(sys: &mut TextSys, text: &str, width: f32, multiline: bool) -> Pair {
            let mut p = Pair {
                whole: Whole::new(sys, text, style(), multiline),
                paras: Field::new(sys, text, style(), multiline),
            };
            p.whole.max_chars = 100_000;
            p.paras.max_chars = 100_000;
            p.whole.set_width(width);
            p.paras.set_width(width);
            p
        }

        fn both(
            &mut self,
            sys: &mut TextSys,
            what: &str,
            f: impl Fn(&mut dyn Engine, &mut TextSys) -> Edit,
        ) {
            let before = self.whole.text().to_string();
            let (a, b) = (f(&mut self.whole, sys), f(&mut self.paras, sys));
            let shape = |e: &Edit| match e {
                Edit::Text(sp) | Edit::Cut(_, sp) => {
                    let mut t = before.clone();
                    t.replace_range(sp.at..sp.at + sp.delete, &sp.insert);
                    assert_eq!(
                        &before[sp.at..sp.at + sp.delete],
                        sp.removed,
                        "{what}: what a splice says it removed"
                    );
                    format!(
                        "{} -> {t:?}",
                        if matches!(e, Edit::Cut(..)) {
                            "cut"
                        } else {
                            "text"
                        }
                    )
                }
                other => format!("{other:?}"),
            };
            assert_eq!(
                shape(&a),
                shape(&b),
                "{what}: what the input did to {before:?}"
            );
            self.agree(sys, what);
        }

        /// The two agree: the text, the caret and the anchor, the caret's rectangle, the
        /// selection's rectangles and every glyph. A paragraph's lines stand on whole pixels from
        /// its own top, so a line may sit a pixel from where one layout of the whole puts it.
        fn agree(&mut self, sys: &mut TextSys, what: &str) {
            assert_eq!(self.whole.text(), self.paras.text(), "{what}: the text");
            assert_eq!(
                self.whole.selection_bytes(),
                self.paras.selection_bytes(),
                "{what}: the caret and the anchor in {:?}",
                self.whole.text()
            );
            let near = |a: f32, b: f32, tol: f32| (a - b).abs() <= tol;
            let (wl, pl) = (self.whole.layout(sys), self.paras.layout(sys));
            assert_eq!(
                wl.lines.len().max(1),
                pl.lines.len().max(1),
                "{what}: lines of {:?}",
                self.whole.text()
            );
            assert_eq!(
                wl.glyphs.len(),
                pl.glyphs.len(),
                "{what}: glyphs of {:?}",
                self.whole.text()
            );
            for (k, (a, b)) in wl.glyphs.iter().zip(&pl.glyphs).enumerate() {
                assert!(
                    a.gid == b.gid && near(a.x, b.x, 0.05) && near(a.y, b.y, 1.01),
                    "{what}: glyph {k}: {a:?} against {b:?} in {:?}",
                    self.whole.text()
                );
            }
            assert!(
                near(wl.height, pl.height, 1.01 + wl.lines.len() as f32 * 0.01),
                "{what}: height {} against {}",
                wl.height,
                pl.height
            );
            match (Engine::caret(&mut self.whole, sys), self.paras.caret(sys)) {
                (Some(a), Some(b)) => assert!(
                    near(a[0], b[0], 0.05)
                        && near(a[2], b[2], 0.05)
                        && near(a[1], b[1], 1.01)
                        && near(a[3], b[3], 1.01),
                    "{what}: caret {a:?} against {b:?} in {:?} at {:?}",
                    self.whole.text(),
                    self.whole.selection_bytes()
                ),
                (None, None) => {}
                (a, b) => panic!("{what}: caret {a:?} against {b:?}"),
            }
            let (ws, ps) = (
                Engine::selection(&mut self.whole, sys),
                self.paras.selection(sys),
            );
            assert_eq!(
                ws.len(),
                ps.len(),
                "{what}: selection rectangles {ws:?} against {ps:?} in {:?} at {:?}",
                self.whole.text(),
                self.whole.selection_bytes()
            );
            for (a, b) in ws.iter().zip(&ps) {
                assert!(
                    near(a[0], b[0], 0.05)
                        && near(a[2], b[2], 0.05)
                        && near(a[1], b[1], 1.01)
                        && near(a[3], b[3], 1.01),
                    "{what}: selection {a:?} against {b:?} in {:?}",
                    self.whole.text()
                );
            }
            let (wp, pp) = (
                Engine::preedit(&mut self.whole, sys),
                self.paras.preedit(sys),
            );
            assert_eq!(wp.len(), pp.len(), "{what}: preedit rectangles");
            for (a, b) in wp.iter().zip(&pp) {
                assert!(
                    near(a[0], b[0], 0.05) && near(a[2], b[2], 0.05) && near(a[1], b[1], 1.01),
                    "{what}: preedit {a:?} against {b:?}"
                );
            }
        }

        fn key(&mut self, sys: &mut TextSys, ks: u32, mods: u32, text: Option<&str>) {
            self.both(
                sys,
                &format!("key {ks:#x} mods {mods} text {text:?}"),
                |f, sys| f.key(sys, ks, Mods(mods), text),
            );
        }
    }

    /// Word moves at paragraphs' ends go where one layout of the whole text takes them: to the
    /// left past leading spaces to the break above, to the right to the start of the paragraph
    /// below, from every byte.
    #[test]
    fn word_moves_cross_paragraphs_as_one_layout_does() {
        let mut sys = text_sys();
        for text in [
            "\n,.emote\n-",
            "ab cd\n  ef, gh\n\nij",
            "one\n\n\n two  \nthree",
        ] {
            for ks in [keysym::LEFT, keysym::RIGHT] {
                for b in 0..=text.len() {
                    let mut whole = Whole::new(&sys, text, style(), true);
                    whole.set_width(400.0);
                    whole
                        .editor
                        .driver(&mut sys.fcx, &mut sys.lcx)
                        .move_to_byte(b);
                    whole.key(&mut sys, ks, Mods(Mods::CTRL), None);
                    let mut field = Field::new(&sys, text, style(), true);
                    field.set_width(400.0);
                    field.apply_splice(&mut sys, b, 0, "");
                    field.key(&mut sys, ks, Mods(Mods::CTRL), None);
                    assert_eq!(
                        whole.selection_bytes().0,
                        field.selection_bytes().0,
                        "{text:?}: Ctrl+{} from byte {b}",
                        if ks == keysym::LEFT { "Left" } else { "Right" }
                    );
                }
            }
        }
    }

    const BODY: &str = "# Title\n\nA first paragraph, long enough to wrap over a few lines of a narrow field, with words.\n\nShort.\n\n\nTwo lines\nin a row, the second one also long enough that it wraps at this width.\n- item one\n- item two é ü ñ\n";

    /// Paragraphs as the text has them, estimates before layout, measured heights after.
    #[test]
    fn a_text_is_its_paragraphs() {
        let mut sys = text_sys();
        let mut a = Area::new(
            &sys,
            "one\n\nthree is longer and wraps at a narrow width for sure\n",
            style(),
        );
        assert_eq!(
            a.para_count(),
            4,
            "a text that ends with a break ends with an empty paragraph"
        );
        assert_eq!(
            a.text(),
            "one\n\nthree is longer and wraps at a narrow width for sure\n"
        );
        a.set_width(Some(120.0));
        let est = a.height();
        for i in 0..a.para_count() {
            a.ensure(&mut sys, i);
        }
        let lh = 14.0 * 1.3;
        assert!(
            a.height() >= est - 3.0 * lh && a.height() > 5.0 * lh,
            "measured {} from an estimate of {est}",
            a.height()
        );
        assert_eq!(a.top(0), 0.0);
        assert!(
            (a.top(1) - lh).abs() <= 0.6 && (a.top(2) - 2.0 * lh).abs() <= 0.6,
            "{} {}",
            a.top(1),
            a.top(2)
        );
        let y = a.top(2) + 1.0;
        assert_eq!(a.para_at(y), 2);
        assert_eq!(a.para_at(1e9), 3);
        assert_eq!(
            a.lay(0).len(),
            2,
            "its line and the empty one after its break"
        );
        assert_eq!(a.real_lines(0), 1);
        assert_eq!(
            (a.lay(3).len(), a.real_lines(3)),
            (1, 1),
            "the last, empty paragraph is one empty line"
        );
        assert!(a.caret(&mut sys).is_some());
    }

    /// An edit touches the paragraphs it reaches and no other: their layouts stay, they move.
    #[test]
    fn an_edit_lays_out_its_paragraph_only() {
        let mut sys = text_sys();
        let text: String = (0..200)
            .map(|i| format!("Paragraph {i} of the text.\n"))
            .collect();
        let mut a = Area::new(&sys, &text, style());
        a.set_width(Some(400.0));
        for i in 90..110 {
            a.ensure(&mut sys, i);
        }
        let _ = a.take_changes();
        let laid = sys.stats.paragraphs;
        a.caret_to_byte(text.find("Paragraph 100 ").unwrap() + 9);
        let Edit::Text(sp) = a.insert("x") else {
            panic!("an edit")
        };
        assert_eq!((sp.delete, sp.insert.as_str()), (0, "x"));
        let _ = a.caret(&mut sys);
        assert_eq!(
            sys.stats.paragraphs - laid,
            1,
            "one paragraph laid out for a key"
        );
        let ch = a.take_changes();
        assert!(
            ch.splices.is_empty() && !ch.reset,
            "no paragraph came or went"
        );
        assert!(
            a.laid(99) && a.laid(101),
            "its neighbours keep their layouts"
        );
        let stamp = a.para_stamp(101);
        a.insert("\n");
        let ch = a.take_changes();
        assert_eq!(ch.splices.as_slice(), &[(100, 1, 2)]);
        assert_eq!(a.para_count(), 202);
        assert_eq!(
            a.para_stamp(102),
            stamp,
            "the paragraph below is the one it was"
        );
        assert!(
            a.text().contains("Paragraphx\n 100 of"),
            "the break after the caret's place"
        );
        a.select_all();
        a.insert("all gone");
        assert_eq!((a.para_count(), a.text()), (1, "all gone"));
        assert_eq!(a.chars(), 8);
    }

    /// A paragraph that reads right to left: alone it is the whole text, so the two agree on every
    /// move and edit; among paragraphs that read left to right each keeps its own direction, and
    /// the caret always stands on a character boundary of the text.
    #[test]
    fn right_to_left_paragraphs_move_and_edit() {
        let mut sys = text_sys();
        let mut p = Pair::new(&mut sys, "שלום עולם abc דג", 160.0);
        p.agree(&mut sys, "a right-to-left paragraph");
        let keys = [
            keysym::LEFT,
            keysym::RIGHT,
            keysym::HOME,
            keysym::END,
            keysym::UP,
            keysym::DOWN,
        ];
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _ in 0..300 {
            match next(8) {
                0 => p.key(&mut sys, 0x61, 0, Some(["ש", "a", " "][next(3)])),
                1 => p.key(&mut sys, keysym::BACKSPACE, 0, None),
                2 => p.key(&mut sys, keysym::DELETE, 0, None),
                _ => {
                    let ks = keys[next(keys.len())];
                    let mods = if matches!(ks, keysym::UP | keysym::DOWN) {
                        [0, Mods::SHIFT][next(2)]
                    } else {
                        [0, Mods::SHIFT, Mods::CTRL][next(3)]
                    };
                    p.key(&mut sys, ks, mods, None);
                }
            }
        }
        let mut f = Field::new(&sys, "abc def\nשלום עולם\n\nxyz שלום\n", style(), true);
        f.set_width(120.0);
        let mut text = f.text().to_string();
        for _ in 0..600 {
            let ks = [
                keysym::LEFT,
                keysym::RIGHT,
                keysym::UP,
                keysym::DOWN,
                keysym::HOME,
                keysym::END,
                keysym::BACKSPACE,
                keysym::DELETE,
                0x61,
            ][next(9)];
            let mods = if matches!(ks, keysym::UP | keysym::DOWN) {
                [0, Mods::SHIFT][next(2)]
            } else {
                [0, Mods::SHIFT, Mods::CTRL][next(3)]
            };
            let typed = (ks == 0x61).then(|| ["ש", "a", "\n"][next(3)]);
            match f.key(
                &mut sys,
                ks,
                Mods(if typed.is_some() { 0 } else { mods }),
                typed,
            ) {
                Edit::Text(sp) | Edit::Cut(_, sp) => {
                    assert_eq!(&text[sp.at..sp.at + sp.delete], sp.removed);
                    text.replace_range(sp.at..sp.at + sp.delete, &sp.insert);
                }
                _ => {}
            }
            assert_eq!(f.text(), text, "the text is what its splices made");
            let (caret, anchor) = f.selection_bytes();
            assert!(
                text.is_char_boundary(caret) && text.is_char_boundary(anchor),
                "the caret {caret} and the anchor {anchor} on boundaries of {text:?}"
            );
            assert!(
                f.caret(&mut sys).is_some_and(|c| c[3] > c[1]),
                "a caret with a height"
            );
        }
    }

    /// The paragraphs agree with one layout of the whole text over the keys, presses, input-method
    /// events and outside edits a field gets: the text, the caret, the selection and every glyph.
    #[test]
    fn paragraphs_agree_with_one_layout_of_the_whole_text() {
        let mut sys = text_sys();
        let seeds: u64 = std::env::var("LINCE_AREA_SEEDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(4);
        for s in 0..seeds {
            let mut seed = 0x9E37_79B9_7F4A_7C15u64 ^ s.wrapping_mul(0xD1B5_4A32_D192_ED03);
            let mut next = move |n: usize| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % n.max(1) as u64) as usize
            };
            let typed = [
                "a", "b", " ", " ", "e", "x", ".", ",", "é", "ß", "-", "W", "i", "1",
            ];
            let pasted = [
                "two\nlines",
                "\n",
                "a longer piece of text that will wrap when it lands in a narrow field",
                "\n\n",
                "tail\n",
            ];
            for (round, width) in [(0, 170.0f32), (1, 420.0), (2, 90.0), (3, 300.0)] {
                let mut p = Pair::of(
                    &mut sys,
                    if round == 3 {
                        "A single line of text, e ü ñ, with words in it."
                    } else {
                        BODY
                    },
                    width,
                    round != 3,
                );
                p.agree(&mut sys, "at the start");
                for step in 0..700 {
                    let what = format!("seed {s} round {round} step {step}");
                    match next(24) {
                        0..=4 => p.key(&mut sys, 0x61, 0, Some(typed[next(typed.len())])),
                        5 => p.key(&mut sys, keysym::RETURN, 0, None),
                        6 => p.key(
                            &mut sys,
                            keysym::BACKSPACE,
                            if next(4) == 0 { Mods::CTRL } else { 0 },
                            None,
                        ),
                        7 => p.key(
                            &mut sys,
                            keysym::DELETE,
                            if next(4) == 0 { Mods::CTRL } else { 0 },
                            None,
                        ),
                        8..=11 => {
                            let ks =
                                [keysym::LEFT, keysym::RIGHT, keysym::UP, keysym::DOWN][next(4)];
                            let mods =
                                [0, 0, Mods::SHIFT, Mods::CTRL, Mods::CTRL | Mods::SHIFT][next(5)];
                            let mods = if matches!(ks, keysym::UP | keysym::DOWN) {
                                mods & Mods::SHIFT
                            } else {
                                mods
                            };
                            p.key(&mut sys, ks, mods, None);
                        }
                        12 | 13 => {
                            let ks = [keysym::HOME, keysym::END][next(2)];
                            p.key(
                                &mut sys,
                                ks,
                                [0, Mods::SHIFT, Mods::CTRL, Mods::CTRL | Mods::SHIFT][next(4)],
                                None,
                            );
                        }
                        14 => p.key(&mut sys, keysym::LOWER_A, Mods::CTRL, None),
                        15 => {
                            if next(3) == 0 {
                                p.key(&mut sys, keysym::LOWER_X, Mods::CTRL, None);
                            }
                        }
                        16..=18 => {
                            let l = p.whole.layout(&mut sys);
                            if !l.lines.is_empty() {
                                let line = l.lines[next(l.lines.len())];
                                let (x, y) = (
                                    next(width as usize + 30) as f32,
                                    line.top + line.height * 0.5,
                                );
                                let (clicks, shift) = ([1, 1, 1, 2, 3][next(5)], next(4) == 0);
                                p.both(
                                    &mut sys,
                                    &format!(
                                        "{what}: press at ({x}, {y}) × {clicks} shift {shift}"
                                    ),
                                    |f, sys| f.press(sys, x, y, clicks, shift),
                                );
                            }
                        }
                        19 => {
                            let t = pasted[next(pasted.len())];
                            p.both(&mut sys, &format!("{what}: paste {t:?}"), |f, sys| {
                                f.insert_text(sys, t, Source::Paste)
                            });
                        }
                        20 => {
                            let pre = ["n", "ni", "nih"];
                            for (k, t) in pre.iter().enumerate().take(1 + next(3)) {
                                let cursor = if next(5) == 0 {
                                    None
                                } else {
                                    Some((t.len() as u32, t.len() as u32))
                                };
                                let _ = k;
                                p.both(&mut sys, &format!("{what}: preedit {t:?}"), |f, sys| {
                                    f.ime(
                                        sys,
                                        &ImeEvent::Preedit {
                                            text: (*t).into(),
                                            cursor,
                                        },
                                    )
                                });
                            }
                            if next(3) == 0 {
                                p.both(&mut sys, &format!("{what}: preedit cleared"), |f, sys| {
                                    f.ime(
                                        sys,
                                        &ImeEvent::Preedit {
                                            text: "".into(),
                                            cursor: None,
                                        },
                                    )
                                });
                            } else {
                                p.both(&mut sys, &format!("{what}: commit"), |f, sys| {
                                    f.ime(
                                        sys,
                                        &ImeEvent::Commit {
                                            text: "nihon".into(),
                                        },
                                    )
                                });
                            }
                        }
                        21 => {
                            let text = p.whole.text().to_string();
                            let mut at = next(text.len() + 1);
                            while !text.is_char_boundary(at) {
                                at -= 1;
                            }
                            let mut end = (at + next(40)).min(text.len());
                            while !text.is_char_boundary(end) {
                                end -= 1;
                            }
                            let ins = ["", "", "new", "a\nb", "\n"][next(5)];
                            p.both(
                                &mut sys,
                                &format!("{what}: splice {at}..{end} with {ins:?}"),
                                |f, sys| f.apply_splice(sys, at, end - at, ins),
                            );
                        }
                        22 => {
                            let mut text = p.whole.text().to_string();
                            let mut at = next(text.len() + 1);
                            while !text.is_char_boundary(at) {
                                at -= 1;
                            }
                            text.insert_str(at, ["remote ", "\nremote\n", "é"][next(3)]);
                            p.whole.replace_text(&mut sys, &text);
                            p.paras.replace_text(&mut sys, &text);
                            p.agree(&mut sys, &format!("{what}: replaced from outside at {at}"));
                        }
                        _ => {
                            if next(6) == 0 {
                                let w = [width, width + 37.0, width * 0.7][next(3)];
                                p.whole.set_width(w);
                                p.paras.set_width(w);
                                p.agree(&mut sys, &format!("{what}: width {w}"));
                            }
                        }
                    }
                }
            }
        }
    }
}
