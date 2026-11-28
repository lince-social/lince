//! Editable fields over Parley's `PlainEditor` (`04` change 17, `02c` §7.2 "Caret, selection,
//! IME", C12.2, `05b` §5).
//!
//! - **One way in** (R9): typing, paste, input-method commit and dictation all enter through
//!   [`Field::insert_text`], where the length limit and the filter apply, and nowhere else.
//! - **Composition**: input-method preedit text is laid out inline (underlined when encoded)
//!   and is not part of the committed text until commit. Dead keys and compose sequences
//!   complete on the Stage, which sends the resulting text with the key (R8).
//! - **Clipboard through events**: copy and cut hand the text to the caller, which publishes a
//!   selection; paste is a request whose data comes back as an event.
//! - A field whose draft is still loading holds its input, in order, and applies it once the
//!   draft is in (R19); it never applies input to an older text.

use super::keys::keysym;
use super::session::diff;
use super::{extract, TextLayout, TextSys};
use crate::style::TextStyle;
use lince_wire::{ImeEvent, Mods};
use parley::{FontFamily, LineHeight, PlainEditor, StyleProperty};
use std::collections::VecDeque;

/// Which characters a field accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    Any,
    /// Digits, sign and decimal point: quantities.
    Number,
}

/// Where inserted text came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Typing,
    Paste,
    Ime,
    Dictation,
}

/// A committed-text change: replace `delete` bytes at `at` with `insert`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splice {
    pub at: usize,
    pub delete: usize,
    pub insert: String,
    /// The `delete` bytes it removed (what an undo puts back, C-125).
    pub removed: String,
}

/// What an input did, for the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// Nothing visible changed.
    None,
    /// Only the caret, the selection or the preedit moved: re-encode, no text change.
    View,
    /// The committed text changed.
    Text(Splice),
    /// Enter in a single-line field.
    Submit,
    /// Tab (true: Shift+Tab).
    FocusNext(bool),
    Blur,
    /// Copy: the caller publishes this text as the selection.
    Copy(String),
    /// Cut: publish the text; the splice removed it.
    Cut(String, Splice),
    /// Ctrl+V: the caller asks the Stage for the paste data.
    Paste,
    Undo,
    /// Ctrl+Shift+Z or Ctrl+Y (C-125).
    Redo,
}

/// Input held while the draft loads (R19).
#[derive(Clone, Debug, PartialEq)]
pub enum Held {
    Key { keysym: u32, mods: Mods, text: Option<String> },
    Ime(ImeEvent),
    Paste(String),
}

/// An editable text field.
pub struct Field {
    pub editor: PlainEditor<u32>,
    pub style: TextStyle,
    pub multiline: bool,
    pub secret: bool,
    /// Longest committed text, in characters.
    pub max_chars: usize,
    pub filter: Filter,
    pub focused: bool,
    /// The committed text as last reported.
    committed: String,
    width: Option<f32>,
    pub held: VecDeque<Held>,
    pub loading: bool,
}

impl std::fmt::Debug for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Field").field("text", &self.committed).field("focused", &self.focused).finish_non_exhaustive()
    }
}

impl Field {
    pub fn new(sys: &TextSys, text: &str, style: TextStyle, multiline: bool) -> Self {
        let mut editor = PlainEditor::new(style.size);
        let fam = sys.family(style.face).to_owned();
        let st = editor.edit_styles();
        st.insert(StyleProperty::FontFamily(FontFamily::named(&fam).into_owned()));
        st.insert(StyleProperty::LineHeight(LineHeight::FontSizeRelative(style.line_height)));
        st.insert(StyleProperty::Brush(style.colour));
        editor.set_text(text);
        editor.set_scale(1.0);
        Field { editor, style, multiline, secret: false, max_chars: 4096, filter: Filter::Any, focused: false, committed: text.to_string(), width: None, held: VecDeque::new(), loading: false }
    }

    /// The committed text: the buffer without the input method's preedit.
    pub fn text(&self) -> &str {
        &self.committed
    }

    pub fn is_composing(&self) -> bool {
        self.editor.is_composing()
    }

    /// Wrap width (multi-line fields) in logical px.
    pub fn set_width(&mut self, w: f32) {
        let w = if self.multiline { Some(w.max(1.0)) } else { None };
        if w != self.width {
            self.width = w;
            self.editor.set_width(w);
        }
    }

    /// Brings the editor's layout up to date and returns it as positioned glyphs.
    pub fn layout(&mut self, sys: &mut TextSys) -> TextLayout {
        self.editor.refresh_layout(&mut sys.fcx, &mut sys.lcx);
        let Some(l) = self.editor.try_layout() else {
            return TextLayout::default();
        };
        let mut out = extract(l, &sys.blobs, self.style.face, self.style.colour);
        let w = l.calculate_content_widths();
        out.max_content = w.max;
        out.min_content = w.min;
        out.wrap = self.width.unwrap_or(f32::INFINITY);
        if out.lines.is_empty() {
            out.height = self.style.size * self.style.line_height;
        }
        out
    }

    /// Natural width (no wrapping) and height at the current width, without extracting glyphs.
    pub fn measure(&mut self, sys: &mut TextSys) -> (f32, f32) {
        self.editor.refresh_layout(&mut sys.fcx, &mut sys.lcx);
        let line_h = self.style.size * self.style.line_height;
        match self.editor.try_layout() {
            Some(l) => (l.calculate_content_widths().max, l.height().max(line_h)),
            None => (0.0, line_h),
        }
    }

    /// Caret rectangle (x0, y0, x1, y1) in field coordinates, when it is shown.
    pub fn caret(&self) -> Option<[f32; 4]> {
        self.editor.cursor_geometry(1.5).map(|b| [b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32])
    }

    /// Selection rectangles in field coordinates.
    pub fn selection(&self) -> Vec<[f32; 4]> {
        if self.is_composing() {
            return Vec::new();
        }
        self.editor.selection_geometry().into_iter().map(|(b, _)| [b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32]).collect()
    }

    /// Rectangles of the preedit text, to underline.
    pub fn preedit(&self) -> Vec<[f32; 4]> {
        let mut out = Vec::new();
        if let Some(r) = self.editor.raw_compose().clone() {
            self.editor.try_range_geometry_with(r, |b, _| out.push([b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32]));
        }
        out
    }

    /// The rectangle the input method's popup avoids.
    pub fn ime_area(&self) -> [f32; 4] {
        let b = self.editor.ime_cursor_area();
        [b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32]
    }

    /// The field's text for assistive technology (C-110): Parley's spans of one style, each a
    /// `TextRun` child of `node` with its characters' lengths, positions and widths and its
    /// words, placed from `origin` (the text's top-left in the item's space); the caret and the
    /// selection on `node` (`text_selection`) and the `SetTextSelection` action. A new span takes
    /// its id from `next_id`; a span that stays keeps its id.
    pub fn access_runs(&mut self, sys: &mut TextSys, update: &mut accesskit::TreeUpdate, node: &mut accesskit::Node, next_id: impl FnMut() -> accesskit::NodeId, origin: [f32; 2]) {
        let _ = self.editor.driver(&mut sys.fcx, &mut sys.lcx).accessibility(update, node, next_id, f64::from(origin[0]), f64::from(origin[1]), |_, _| {});
    }

    /// Assistive technology set the caret or the selection (`SetTextSelection`, C-110), by the
    /// text runs it was last given; not while the input method composes.
    pub fn select_from_access(&mut self, sys: &mut TextSys, sel: &accesskit::TextSelection) -> Edit {
        if self.is_composing() {
            return Edit::None;
        }
        self.editor.driver(&mut sys.fcx, &mut sys.lcx).select_from_accesskit(sel);
        Edit::View
    }

    /// The selected text and the byte offset it starts at, unless the field is secret or
    /// composing: what a drag out of the selection offers (C-114).
    pub fn selected(&self) -> Option<(usize, String)> {
        if self.secret || self.is_composing() {
            return None;
        }
        let (c, a) = self.selection_bytes();
        let (lo, hi) = (c.min(a), c.max(a));
        self.committed.get(lo..hi).filter(|t| !t.is_empty()).map(|t| (lo, t.to_string()))
    }

    /// Whether field point (x, y) lies on the selection's highlight: a press there may drag the
    /// selection out instead of moving the caret (C-114).
    pub fn on_selection(&self, x: f32, y: f32) -> bool {
        self.selected().is_some() && self.selection().iter().any(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3])
    }

    /// Caret and anchor as byte offsets of the committed text.
    pub fn selection_bytes(&self) -> (usize, usize) {
        let r = self.editor.raw_selection();
        let (a, f) = (r.anchor().index(), r.focus().index());
        let c = self.editor.raw_compose().clone();
        let map = |i: usize| match &c {
            Some(c) if i >= c.end => i - c.len(),
            Some(c) if i > c.start => c.start,
            _ => i,
        };
        (map(f), map(a))
    }

    fn committed_now(&self) -> String {
        let raw = self.editor.raw_text();
        match self.editor.raw_compose() {
            Some(r) => {
                let mut s = String::with_capacity(raw.len());
                s.push_str(&raw[..r.start]);
                s.push_str(&raw[r.end..]);
                s
            }
            None => raw.to_string(),
        }
    }

    /// Compares the committed text with the last report.
    fn settle(&mut self) -> Edit {
        let now = self.committed_now();
        if now == self.committed {
            return Edit::View;
        }
        let (at, delete, insert) = diff(&self.committed, &now);
        let sp = Splice { at, delete, insert: insert.to_string(), removed: self.committed[at..at + delete].to_string() };
        self.committed = now;
        Edit::Text(sp)
    }

    /// The one path text enters by (R9): the filter and the length limit apply here.
    pub fn insert_text(&mut self, sys: &mut TextSys, text: &str, source: Source) -> Edit {
        if self.loading {
            if source == Source::Paste {
                self.held.push_back(Held::Paste(text.to_string()));
            } else {
                self.held.push_back(Held::Ime(ImeEvent::Commit { text: text.into() }));
            }
            return Edit::None;
        }
        let mut t: String = text.chars().filter(|c| self.accepts(*c)).collect();
        if t.is_empty() {
            return Edit::None;
        }
        let sel = self.editor.raw_selection().text_range();
        let selected = self.editor.raw_text().get(sel).map_or(0, |s| s.chars().count());
        let room = self.max_chars.saturating_sub(self.committed.chars().count() - selected.min(self.committed.chars().count()));
        if t.chars().count() > room {
            t = t.chars().take(room).collect();
            if t.is_empty() {
                return Edit::None;
            }
        }
        self.editor.driver(&mut sys.fcx, &mut sys.lcx).insert_or_replace_selection(&t);
        self.settle()
    }

    fn accepts(&self, c: char) -> bool {
        if c == '\n' && !self.multiline {
            return false;
        }
        if c.is_control() && c != '\n' && c != '\t' {
            return false;
        }
        match self.filter {
            Filter::Any => true,
            Filter::Number => c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | ',' | '\u{2212}'),
        }
    }

    /// A key press for this field (focus is resolved by the caller, C12.2).
    pub fn key(&mut self, sys: &mut TextSys, keysym: u32, mods: Mods, text: Option<&str>) -> Edit {
        if self.loading {
            self.held.push_back(Held::Key { keysym, mods, text: text.map(str::to_string) });
            return Edit::None;
        }
        let (ctrl, alt, shift) = (mods.has(Mods::CTRL), mods.has(Mods::ALT), mods.has(Mods::SHIFT));
        let word = ctrl;
        let mut d = self.editor.driver(&mut sys.fcx, &mut sys.lcx);
        match keysym {
            keysym::BACKSPACE => {
                if word {
                    d.backdelete_word()
                } else {
                    d.backdelete()
                }
            }
            keysym::DELETE => {
                if word {
                    d.delete_word()
                } else {
                    d.delete()
                }
            }
            keysym::LEFT => match (shift, word) {
                (false, false) => d.move_left(),
                (false, true) => d.move_word_left(),
                (true, false) => d.select_left(),
                (true, true) => d.select_word_left(),
            },
            keysym::RIGHT => match (shift, word) {
                (false, false) => d.move_right(),
                (false, true) => d.move_word_right(),
                (true, false) => d.select_right(),
                (true, true) => d.select_word_right(),
            },
            keysym::UP => {
                if shift {
                    d.select_up()
                } else {
                    d.move_up()
                }
            }
            keysym::DOWN => {
                if shift {
                    d.select_down()
                } else {
                    d.move_down()
                }
            }
            keysym::HOME => match (shift, word) {
                (false, false) => d.move_to_line_start(),
                (false, true) => d.move_to_text_start(),
                (true, false) => d.select_to_line_start(),
                (true, true) => d.select_to_text_start(),
            },
            keysym::END => match (shift, word) {
                (false, false) => d.move_to_line_end(),
                (false, true) => d.move_to_text_end(),
                (true, false) => d.select_to_line_end(),
                (true, true) => d.select_to_text_end(),
            },
            keysym::RETURN => {
                if self.multiline && !word {
                    return self.insert_text(sys, "\n", Source::Typing);
                }
                return Edit::Submit;
            }
            keysym::TAB => return Edit::FocusNext(shift),
            keysym::ESCAPE => return Edit::Blur,
            keysym::LOWER_A if word => d.select_all(),
            keysym::LOWER_C if word => {
                return match self.editor.selected_text() {
                    Some(t) if !self.secret => Edit::Copy(t.to_string()),
                    _ => Edit::None,
                };
            }
            keysym::LOWER_X if word => {
                let Some(t) = self.editor.selected_text().filter(|_| !self.secret).map(str::to_string) else {
                    return Edit::None;
                };
                self.editor.driver(&mut sys.fcx, &mut sys.lcx).delete_selection();
                return match self.settle() {
                    Edit::Text(sp) => Edit::Cut(t, sp),
                    e => e,
                };
            }
            keysym::LOWER_V if word => return Edit::Paste,
            keysym::LOWER_Z | keysym::UPPER_Z if word && shift => return Edit::Redo,
            // A capital without Shift is Caps Lock's: still an undo.
            keysym::LOWER_Z | keysym::UPPER_Z if word => return Edit::Undo,
            keysym::LOWER_Y if word && !shift => return Edit::Redo,
            _ => {
                if word || alt {
                    return Edit::None;
                }
                return match text {
                    Some(t) if !t.is_empty() => self.insert_text(sys, t, Source::Typing),
                    _ => Edit::None,
                };
            }
        }
        self.settle()
    }

    /// An input-method event (`02e` §10.2 "Input methods").
    pub fn ime(&mut self, sys: &mut TextSys, ev: &ImeEvent) -> Edit {
        if self.loading {
            self.held.push_back(Held::Ime(ev.clone()));
            return Edit::None;
        }
        match ev {
            ImeEvent::Preedit { text, cursor } => {
                let mut d = self.editor.driver(&mut sys.fcx, &mut sys.lcx);
                if text.is_empty() {
                    d.clear_compose();
                } else {
                    let len = text.len();
                    let cursor = cursor.map(|(a, b)| ((a as usize).min(len), (b as usize).min(len)));
                    d.set_compose(text, cursor);
                }
                self.settle()
            }
            ImeEvent::Commit { text } => {
                self.editor.driver(&mut sys.fcx, &mut sys.lcx).clear_compose();
                match self.insert_text(sys, text, Source::Ime) {
                    Edit::None => self.settle(),
                    e => e,
                }
            }
            ImeEvent::DeleteSurrounding { before, after } => {
                let mut d = self.editor.driver(&mut sys.fcx, &mut sys.lcx);
                if let Some(n) = std::num::NonZeroUsize::new(*before as usize) {
                    d.delete_bytes_before_selection(n);
                }
                if let Some(n) = std::num::NonZeroUsize::new(*after as usize) {
                    d.delete_bytes_after_selection(n);
                }
                self.settle()
            }
        }
    }

    /// Places the caret after the text (a field that takes keyboard focus).
    pub fn caret_to_end(&mut self, sys: &mut TextSys) {
        self.editor.driver(&mut sys.fcx, &mut sys.lcx).move_to_text_end();
    }

    /// A pointer press at field coordinates: places the caret; a double click selects a word.
    pub fn press(&mut self, sys: &mut TextSys, x: f32, y: f32, clicks: u8, shift: bool) -> Edit {
        let mut d = self.editor.driver(&mut sys.fcx, &mut sys.lcx);
        match (clicks, shift) {
            (_, true) => d.shift_click_extension(x, y),
            (2, _) => d.select_word_at_point(x, y),
            (3.., _) => d.select_line_at_point(x, y),
            _ => d.move_to_point(x, y),
        }
        Edit::View
    }

    /// Replaces the text from outside (a remote change, a receipt that reverted a value),
    /// keeping the caret at the same place relative to the change.
    pub fn replace_text(&mut self, sys: &mut TextSys, text: &str) {
        if text == self.committed {
            return;
        }
        let (caret, _) = self.selection_bytes();
        let (at, delete, insert) = diff(&self.committed, text);
        let new_caret = if caret <= at { caret } else if caret >= at + delete { caret - delete + insert.len() } else { at + insert.len() };
        if self.is_composing() {
            self.editor.driver(&mut sys.fcx, &mut sys.lcx).clear_compose();
        }
        self.editor.set_text(text);
        self.committed = text.to_string();
        let c = new_caret.min(text.len());
        let c = (0..=c).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
        self.editor.driver(&mut sys.fcx, &mut sys.lcx).move_to_byte(c);
    }

    /// Applies an undo edit (from the session) at byte offsets of the committed text.
    pub fn apply_splice(&mut self, sys: &mut TextSys, at: usize, delete: usize, insert: &str) -> Edit {
        if self.is_composing() {
            self.editor.driver(&mut sys.fcx, &mut sys.lcx).clear_compose();
        }
        let mut d = self.editor.driver(&mut sys.fcx, &mut sys.lcx);
        d.select_byte_range(at, at + delete);
        if insert.is_empty() {
            d.delete_selection();
        } else {
            d.insert_or_replace_selection(insert);
        }
        self.settle()
    }

    /// The draft has loaded: replace the text, then apply the held input in order (R19).
    pub fn draft_loaded(&mut self, sys: &mut TextSys, text: &str) -> Vec<Edit> {
        self.loading = false;
        self.editor.set_text(text);
        self.committed = text.to_string();
        self.editor.driver(&mut sys.fcx, &mut sys.lcx).move_to_text_end();
        let held: Vec<Held> = self.held.drain(..).collect();
        held.into_iter()
            .map(|h| match h {
                Held::Key { keysym, mods, text } => self.key(sys, keysym, mods, text.as_deref()),
                Held::Ime(ev) => self.ime(sys, &ev),
                Held::Paste(t) => self.insert_text(sys, &t, Source::Paste),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::text_sys;

    fn style() -> TextStyle {
        TextStyle { face: 0, size: 14.0, line_height: 1.3, colour: 0xFFFF_FFFF }
    }

    fn typed(f: &mut Field, sys: &mut TextSys, s: &str) -> Vec<Edit> {
        s.chars().map(|c| f.key(sys, c as u32, Mods(0), Some(&c.to_string()))).collect()
    }

    #[test]
    fn typing_editing_and_selection() {
        let mut sys = text_sys();
        let mut f = Field::new(&sys, "Buy milk", style(), false);
        f.key(&mut sys, keysym::END, Mods(Mods::CTRL), None);
        let e = typed(&mut f, &mut sys, "!");
        assert_eq!(e, vec![Edit::Text(Splice { at: 8, delete: 0, insert: "!".into(), removed: String::new() })]);
        assert_eq!(f.text(), "Buy milk!");
        f.key(&mut sys, keysym::BACKSPACE, Mods(0), None);
        assert_eq!(f.text(), "Buy milk");
        // Ctrl+Backspace removes the word before the caret.
        f.key(&mut sys, keysym::BACKSPACE, Mods(Mods::CTRL), None);
        assert_eq!(f.text(), "Buy ");
        f.key(&mut sys, keysym::LOWER_A, Mods(Mods::CTRL), None);
        assert_eq!(f.key(&mut sys, keysym::LOWER_C, Mods(Mods::CTRL), None), Edit::Copy("Buy ".into()));
        assert!(matches!(f.key(&mut sys, keysym::LOWER_X, Mods(Mods::CTRL), None), Edit::Cut(t, _) if t == "Buy "));
        assert_eq!(f.text(), "");
        assert_eq!(f.key(&mut sys, keysym::RETURN, Mods(0), None), Edit::Submit);
        assert_eq!(f.key(&mut sys, keysym::TAB, Mods(Mods::SHIFT), None), Edit::FocusNext(true));
    }

    #[test]
    fn composition_is_not_committed_until_commit() {
        let mut sys = text_sys();
        let mut f = Field::new(&sys, "ab", style(), false);
        f.key(&mut sys, keysym::END, Mods(0), None);
        let e = f.ime(&mut sys, &ImeEvent::Preedit { text: "にほ".into(), cursor: Some((6, 6)) });
        assert_eq!(e, Edit::View, "preedit changes what is shown, not the text");
        assert_eq!(f.text(), "ab");
        assert!(f.is_composing());
        assert!(!f.preedit().is_empty(), "the preedit has rectangles to underline");
        f.ime(&mut sys, &ImeEvent::Preedit { text: "にほん".into(), cursor: Some((9, 9)) });
        let e = f.ime(&mut sys, &ImeEvent::Commit { text: "日本".into() });
        assert_eq!(e, Edit::Text(Splice { at: 2, delete: 0, insert: "日本".into(), removed: String::new() }));
        assert_eq!(f.text(), "ab日本");
        assert!(!f.is_composing());
        assert_eq!(f.selection_bytes(), (8, 8));
    }

    #[test]
    fn one_path_applies_the_limit_and_the_filter() {
        let mut sys = text_sys();
        let mut f = Field::new(&sys, "", style(), false);
        f.max_chars = 5;
        f.filter = Filter::Number;
        typed(&mut f, &mut sys, "1a2b3");
        assert_eq!(f.text(), "123");
        f.insert_text(&mut sys, "45678", Source::Paste);
        assert_eq!(f.text(), "12345", "the paste is cut at the limit");
        f.ime(&mut sys, &ImeEvent::Commit { text: "9".into() });
        assert_eq!(f.text(), "12345", "the input method goes through the same limit");
        let mut g = Field::new(&sys, "", style(), false);
        g.insert_text(&mut sys, "two\nlines", Source::Paste);
        assert_eq!(g.text(), "twolines", "a single-line field drops line breaks");
    }

    #[test]
    fn input_waits_for_the_draft() {
        let mut sys = text_sys();
        let mut f = Field::new(&sys, "", style(), false);
        f.loading = true;
        typed(&mut f, &mut sys, "xy");
        assert_eq!(f.text(), "");
        let edits = f.draft_loaded(&mut sys, "draft ");
        assert_eq!(edits.len(), 2);
        assert_eq!(f.text(), "draft xy", "held input applies to the loaded draft, in order");
    }

    #[test]
    fn a_remote_change_keeps_the_caret_in_place() {
        let mut sys = text_sys();
        let mut f = Field::new(&sys, "Buy milk", style(), false);
        f.key(&mut sys, keysym::END, Mods(0), None);
        f.replace_text(&mut sys, "Please buy milk");
        assert_eq!(f.selection_bytes().0, "Please buy milk".len());
        let l = f.layout(&mut sys);
        assert!(!l.glyphs.is_empty());
        assert!(f.caret().is_some());
    }
}
