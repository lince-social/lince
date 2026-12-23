//! Editable fields (`04` change 17, `02c` §7.2 "Caret, selection, IME", C12.2, `05b` §5).
//!
//! A field's text, its caret and its selection are an [`Area`]: paragraphs, each laid out with
//! Parley on its own (C-131) — one paragraph for a single-line field. What stands around it here:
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

use super::area::Area;
use super::keys::keysym;
use super::{TextLayout, TextSys};
use crate::style::TextStyle;
use lince_wire::{ImeEvent, Mods};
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
    Key {
        keysym: u32,
        mods: Mods,
        text: Option<String>,
    },
    Ime(ImeEvent),
    Paste(String),
}

/// The most bytes of a field's text an input method is given as what surrounds the caret.
pub const SURROUNDING_BYTES: usize = 4000;

/// An editable text field.
pub struct Field {
    /// Its text as paragraphs, its caret and its selection.
    area: Area,
    mask: Option<Box<Area>>,
    pub style: TextStyle,
    pub multiline: bool,
    pub secret: bool,
    /// Longest committed text, in characters.
    pub max_chars: usize,
    pub filter: Filter,
    pub focused: bool,
    width: Option<f32>,
    pub held: VecDeque<Held>,
    pub loading: bool,
}

impl std::fmt::Debug for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Field")
            .field("text", &if self.secret { "[hidden]" } else { self.text() })
            .field("focused", &self.focused)
            .finish_non_exhaustive()
    }
}

impl Field {
    /// A field over `text`: a single-line one never wraps; a multi-line one wraps at the width
    /// it is given ([`Field::set_width`]).
    pub fn new(sys: &TextSys, text: &str, style: TextStyle, multiline: bool) -> Self {
        Field {
            area: Area::new(sys, text, style),
            mask: None,
            style,
            multiline,
            secret: false,
            max_chars: 4096,
            filter: Filter::Any,
            focused: false,
            width: None,
            held: VecDeque::new(),
            loading: false,
        }
    }

    /// A new text style (a change of theme): the paragraphs are laid out again if its shape
    /// changed.
    pub fn set_style(&mut self, sys: &TextSys, style: TextStyle) {
        self.style = style;
        self.area.set_style(sys, style);
    }

    /// The committed text: without the input method's preedit.
    pub fn text(&self) -> &str {
        self.area.text()
    }

    pub fn is_composing(&self) -> bool {
        self.area.is_composing()
    }

    /// The field's paragraphs.
    pub fn area(&self) -> &Area {
        &self.area
    }

    pub fn area_mut(&mut self) -> &mut Area {
        &mut self.area
    }

    /// Wrap width (multi-line fields) in logical px.
    pub fn set_width(&mut self, w: f32) {
        let w = if self.multiline {
            Some(w.max(1.0))
        } else {
            None
        };
        if w != self.width {
            self.width = w;
            self.area.set_width(w);
        }
    }

    /// Single-line secrets use a separate layout for painting and hit testing.
    /// The real text, including any unfinished preedit, stays out of the display.
    fn display_area(&mut self, sys: &TextSys) -> &mut Area {
        if !self.secret {
            return &mut self.area;
        }
        let mask = self
            .mask
            .get_or_insert_with(|| Box::new(Area::new(sys, "", self.style)));
        mask.set_style(sys, self.style);
        if mask.chars() != self.area.chars() {
            mask.set_text(&"•".repeat(self.area.chars()));
        }
        mask.mirror_selection(&self.area);
        mask
    }

    /// The whole text's layout as positioned glyphs, every paragraph laid out for it (a
    /// single-line field's drawing, and tests; a multi-line field is drawn paragraph by
    /// paragraph, [`Area::glyphs`]).
    pub fn layout(&mut self, sys: &mut TextSys) -> TextLayout {
        let mut out = self.display_area(sys).whole_layout(sys);
        out.wrap = self.width.unwrap_or(f32::INFINITY);
        out
    }

    /// Natural width: the text with no soft break taken.
    pub fn natural_width(&mut self, sys: &mut TextSys) -> f32 {
        self.display_area(sys).natural_width(sys)
    }

    /// Height at the current width (a multi-line field's paragraphs not laid out yet at their
    /// estimate).
    pub fn height(&mut self, _sys: &mut TextSys) -> f32 {
        self.area.height()
    }

    /// Caret rectangle (x0, y0, x1, y1) in field coordinates, when it is shown.
    pub fn caret(&mut self, sys: &mut TextSys) -> Option<[f32; 4]> {
        self.display_area(sys).caret(sys)
    }

    /// Selection rectangles in field coordinates, every selected paragraph laid out for them (a
    /// view of a multi-line field asks [`Area::selection_drawn`] for the paragraphs it shows).
    pub fn selection(&mut self, sys: &mut TextSys) -> Vec<[f32; 4]> {
        let area = self.display_area(sys);
        area.selection(sys, 0, area.para_count() - 1)
    }

    /// Rectangles of the preedit text, to underline.
    pub fn preedit(&mut self, sys: &mut TextSys) -> Vec<[f32; 4]> {
        let mut out = Vec::new();
        if self.secret {
            return out;
        }
        if let Some(i) = self.area.preedit_para() {
            self.area.ensure(sys, i);
            self.area.preedit_in_para(i, &mut out);
            let top = self.area.top(i);
            for r in &mut out {
                r[1] += top;
                r[3] += top;
            }
        }
        out
    }

    /// The rectangle the input method's popup avoids.
    pub fn ime_area(&mut self, sys: &mut TextSys) -> [f32; 4] {
        self.display_area(sys).ime_area(sys)
    }

    /// The text around the caret an input method may be given, with the caret and the anchor as
    /// bytes of it: the whole text of a short field, at most [`SURROUNDING_BYTES`] of a long one,
    /// cut around the caret at character boundaries.
    pub fn surrounding(&self) -> (std::sync::Arc<str>, u32, u32) {
        let text = self.text();
        let (head, anchor) = self.selection_bytes();
        if text.len() <= SURROUNDING_BYTES {
            return (std::sync::Arc::from(text), head as u32, anchor as u32);
        }
        let mut from = head.saturating_sub(SURROUNDING_BYTES / 2);
        while !text.is_char_boundary(from) {
            from += 1;
        }
        let mut to = (from + SURROUNDING_BYTES).min(text.len());
        while !text.is_char_boundary(to) {
            to -= 1;
        }
        let within = |b: usize| (b.clamp(from, to) - from) as u32;
        (
            std::sync::Arc::from(&text[from..to]),
            within(head),
            within(anchor),
        )
    }

    /// The field's text for assistive technology (C-110): Parley's spans of one style, each a
    /// `TextRun` child of `node` with its characters' lengths, positions and widths and its
    /// words, placed from `origin` (the text's top-left in the item's space); the caret and the
    /// selection on `node` (`text_selection`) and the `SetTextSelection` action. A new span takes
    /// its id from `next_id`; a span that stays keeps its id. The paragraphs `paras` (first,
    /// last) are given — those a view of a multi-line field shows; `None`: all.
    pub fn access_runs(
        &mut self,
        sys: &mut TextSys,
        paras: Option<(u32, u32)>,
        update: &mut accesskit::TreeUpdate,
        node: &mut accesskit::Node,
        next_id: impl FnMut() -> accesskit::NodeId,
        origin: [f32; 2],
    ) {
        let (first, last) = paras.unwrap_or((0, self.area.para_count() - 1));
        if first <= last {
            self.area
                .access_runs(sys, first, last, update, node, next_id, origin);
        }
    }

    /// Assistive technology set the caret or the selection (`SetTextSelection`, C-110), by the
    /// text runs it was last given; not while the input method composes.
    pub fn select_from_access(
        &mut self,
        _sys: &mut TextSys,
        sel: &accesskit::TextSelection,
    ) -> Edit {
        if self.is_composing() || !self.area.select_from_access(sel) {
            return Edit::None;
        }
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
        self.text()
            .get(lo..hi)
            .filter(|t| !t.is_empty())
            .map(|t| (lo, t.to_string()))
    }

    /// Whether field point (x, y) lies on the selection's highlight: a press there may drag the
    /// selection out instead of moving the caret (C-114). The paragraph under the point alone is
    /// asked.
    pub fn on_selection(&mut self, sys: &mut TextSys, x: f32, y: f32) -> bool {
        if self.selected().is_none() {
            return false;
        }
        let i = self.area.para_at(y);
        self.area
            .selection(sys, i, i)
            .iter()
            .any(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3])
    }

    /// Caret and anchor as byte offsets of the committed text.
    pub fn selection_bytes(&self) -> (usize, usize) {
        self.area.selection_bytes()
    }

    /// The one path text enters by (R9): the filter and the length limit apply here.
    pub fn insert_text(&mut self, _sys: &mut TextSys, text: &str, source: Source) -> Edit {
        if self.loading {
            if source == Source::Paste {
                self.held.push_back(Held::Paste(text.to_string()));
            } else {
                self.held
                    .push_back(Held::Ime(ImeEvent::Commit { text: text.into() }));
            }
            return Edit::None;
        }
        let plain = self.filter == Filter::Any
            && !text.bytes().any(|b| {
                (b < 0x20 && b != b'\t' && !(b == b'\n' && self.multiline))
                    || b == 0x7f
                    || b == 0xc2
            });
        let mut t: std::borrow::Cow<'_, str> = if plain {
            text.into()
        } else {
            text.chars()
                .filter(|c| self.accepts(*c))
                .collect::<String>()
                .into()
        };
        if t.is_empty() {
            return Edit::None;
        }
        let (count, selected) = (self.area.chars(), self.area.selected_chars());
        let room = self.max_chars.saturating_sub(count - selected.min(count));
        if t.len() > room && t.chars().count() > room {
            t = t.chars().take(room).collect::<String>().into();
            if t.is_empty() {
                return Edit::None;
            }
        }
        self.area.clear_compose();
        self.area.insert(&t)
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

    /// A key press for this field (focus is resolved by the caller, C12.2): each key is the one
    /// move or edit of the field's paragraphs it stands for.
    pub fn key(&mut self, sys: &mut TextSys, keysym: u32, mods: Mods, text: Option<&str>) -> Edit {
        if self.loading {
            self.held.push_back(Held::Key {
                keysym,
                mods,
                text: text.map(str::to_string),
            });
            return Edit::None;
        }
        let (ctrl, alt, shift) = (
            mods.has(Mods::CTRL),
            mods.has(Mods::ALT),
            mods.has(Mods::SHIFT),
        );
        let word = ctrl;
        let a = &mut self.area;
        match keysym {
            keysym::BACKSPACE | keysym::DELETE => {
                a.clear_compose();
                match (keysym == keysym::BACKSPACE, word) {
                    (true, false) => a.backdelete(sys),
                    (true, true) => a.backdelete_word(sys),
                    (false, false) => a.delete(sys),
                    (false, true) => a.delete_word(sys),
                }
            }
            keysym::LEFT | keysym::RIGHT => {
                let right = keysym == keysym::RIGHT;
                if word {
                    a.move_word(sys, right, shift);
                } else {
                    a.move_visual(sys, right, shift);
                }
                Edit::View
            }
            keysym::UP | keysym::DOWN => {
                a.move_line(sys, if keysym == keysym::UP { -1 } else { 1 }, shift);
                Edit::View
            }
            keysym::HOME | keysym::END => {
                let end = keysym == keysym::END;
                if word {
                    a.move_text_edge(end, shift);
                } else {
                    a.move_line_edge(sys, end, shift);
                }
                Edit::View
            }
            keysym::RETURN => {
                if self.multiline && !word {
                    return self.insert_text(sys, "\n", Source::Typing);
                }
                Edit::Submit
            }
            keysym::TAB => Edit::FocusNext(shift),
            keysym::ISO_LEFT_TAB => Edit::FocusNext(true),
            keysym::ESCAPE => Edit::Blur,
            keysym::LOWER_A if word => {
                a.select_all();
                Edit::View
            }
            keysym::LOWER_C if word => match a.selected_text() {
                Some(t) if !self.secret => Edit::Copy(t.to_string()),
                _ => Edit::None,
            },
            keysym::LOWER_X if word => {
                let Some(t) = a
                    .selected_text()
                    .filter(|_| !self.secret)
                    .map(str::to_string)
                else {
                    return Edit::None;
                };
                match a.delete_selection() {
                    Edit::Text(sp) => Edit::Cut(t, sp),
                    e => e,
                }
            }
            keysym::LOWER_V if word => Edit::Paste,
            keysym::LOWER_Z | keysym::UPPER_Z if word && shift => Edit::Redo,
            keysym::LOWER_Z | keysym::UPPER_Z if word => Edit::Undo,
            keysym::LOWER_Y if word && !shift => Edit::Redo,
            _ => {
                if word || alt {
                    return Edit::None;
                }
                match text {
                    Some(t) if !t.is_empty() => self.insert_text(sys, t, Source::Typing),
                    _ => Edit::None,
                }
            }
        }
    }

    /// An input-method event (`02e` §10.2 "Input methods").
    pub fn ime(&mut self, sys: &mut TextSys, ev: &ImeEvent) -> Edit {
        if self.loading {
            self.held.push_back(Held::Ime(ev.clone()));
            return Edit::None;
        }
        match ev {
            ImeEvent::Preedit { text, cursor } => {
                if text.is_empty() {
                    self.area.clear_compose();
                    Edit::View
                } else {
                    let len = text.len();
                    self.area.set_compose(
                        text,
                        cursor.map(|(x, y)| ((x as usize).min(len), (y as usize).min(len))),
                    )
                }
            }
            ImeEvent::Commit { text } => {
                self.area.clear_compose();
                match self.insert_text(sys, text, Source::Ime) {
                    Edit::None => Edit::View,
                    e => e,
                }
            }
            ImeEvent::DeleteSurrounding { before, after } => self
                .area
                .delete_surrounding(*before as usize, *after as usize),
        }
    }

    /// Places the caret after the text (a field that takes keyboard focus).
    pub fn caret_to_end(&mut self, _sys: &mut TextSys) {
        self.area.caret_to_end();
    }

    /// A pointer press at field coordinates: places the caret; a double click selects a word, a
    /// triple one a line; with Shift the selection reaches the point.
    pub fn press(&mut self, sys: &mut TextSys, x: f32, y: f32, clicks: u8, shift: bool) -> Edit {
        if self.secret && clicks >= 2 && !shift {
            self.area.select_all();
        } else {
            self.display_area(sys).press(sys, x, y, clicks, shift);
            if self.secret
                && let Some(mask) = &self.mask
            {
                self.area.mirror_selection(mask);
            }
        }
        Edit::View
    }

    /// Replaces the text from outside (a remote change, a receipt that reverted a value),
    /// keeping the caret at the same place relative to the change.
    pub fn replace_text(&mut self, _sys: &mut TextSys, text: &str) {
        self.area.replace_text(text);
    }

    /// Applies an edit from outside (an undo step of the session, a drop taken away) at byte
    /// offsets of the committed text.
    pub fn apply_splice(
        &mut self,
        _sys: &mut TextSys,
        at: usize,
        delete: usize,
        insert: &str,
    ) -> Edit {
        self.area.apply_splice(at, delete, insert)
    }

    /// The draft has loaded: replace the text, then apply the held input in order (R19).
    pub fn draft_loaded(&mut self, sys: &mut TextSys, text: &str) -> Vec<Edit> {
        self.loading = false;
        self.area.set_text(text);
        self.area.caret_to_end();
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
        TextStyle {
            face: 0,
            size: 14.0,
            line_height: 1.3,
            colour: 0xFFFF_FFFF,
        }
    }

    fn typed(f: &mut Field, sys: &mut TextSys, s: &str) -> Vec<Edit> {
        s.chars()
            .map(|c| f.key(sys, c as u32, Mods(0), Some(&c.to_string())))
            .collect()
    }

    #[test]
    fn secrets_draw_and_hit_test_only_the_mask() {
        let mut sys = text_sys();
        let mut key = Field::new(&sys, "i界Wé", style(), false);
        key.secret = true;
        let mut dots = Field::new(&sys, "••••", style(), false);
        assert_eq!(key.layout(&mut sys), dots.layout(&mut sys));
        assert!(!format!("{key:?}").contains(key.text()));
        dots.area.caret_to_byte("••".len());
        let [x, y, ..] = dots.caret(&mut sys).unwrap();
        key.press(&mut sys, x, y, 1, false);
        assert_eq!(key.selection_bytes(), ("i界".len(), "i界".len()));
        assert_eq!(key.caret(&mut sys), dots.caret(&mut sys));
        typed(&mut key, &mut sys, "x");
        assert_eq!(key.text(), "i界xWé");
        key.key(&mut sys, keysym::LOWER_A, Mods(Mods::CTRL), None);
        assert_eq!(
            key.key(&mut sys, keysym::LOWER_C, Mods(Mods::CTRL), None),
            Edit::None
        );
        assert!(key.selected().is_none());
    }

    #[test]
    fn typing_editing_and_selection() {
        let mut sys = text_sys();
        let mut f = Field::new(&sys, "Buy milk", style(), false);
        f.key(&mut sys, keysym::END, Mods(Mods::CTRL), None);
        let e = typed(&mut f, &mut sys, "!");
        assert_eq!(
            e,
            vec![Edit::Text(Splice {
                at: 8,
                delete: 0,
                insert: "!".into(),
                removed: String::new()
            })]
        );
        assert_eq!(f.text(), "Buy milk!");
        f.key(&mut sys, keysym::BACKSPACE, Mods(0), None);
        assert_eq!(f.text(), "Buy milk");
        f.key(&mut sys, keysym::BACKSPACE, Mods(Mods::CTRL), None);
        assert_eq!(f.text(), "Buy ");
        f.key(&mut sys, keysym::LOWER_A, Mods(Mods::CTRL), None);
        assert_eq!(
            f.key(&mut sys, keysym::LOWER_C, Mods(Mods::CTRL), None),
            Edit::Copy("Buy ".into())
        );
        assert!(
            matches!(f.key(&mut sys, keysym::LOWER_X, Mods(Mods::CTRL), None), Edit::Cut(t, _) if t == "Buy ")
        );
        assert_eq!(f.text(), "");
        assert_eq!(f.key(&mut sys, keysym::RETURN, Mods(0), None), Edit::Submit);
        assert_eq!(
            f.key(&mut sys, keysym::TAB, Mods(Mods::SHIFT), None),
            Edit::FocusNext(true)
        );
        // Shift+Tab as XKB sends it: ISO_Left_Tab, backwards.
        assert_eq!(
            f.key(&mut sys, keysym::ISO_LEFT_TAB, Mods(Mods::SHIFT), None),
            Edit::FocusNext(true)
        );
    }

    #[test]
    fn composition_is_not_committed_until_commit() {
        let mut sys = text_sys();
        let mut f = Field::new(&sys, "ab", style(), false);
        f.key(&mut sys, keysym::END, Mods(0), None);
        let e = f.ime(
            &mut sys,
            &ImeEvent::Preedit {
                text: "にほ".into(),
                cursor: Some((6, 6)),
            },
        );
        assert_eq!(e, Edit::View, "preedit changes what is shown, not the text");
        assert_eq!(f.text(), "ab");
        assert!(f.is_composing());
        assert!(
            !f.preedit(&mut sys).is_empty(),
            "the preedit has rectangles to underline"
        );
        f.ime(
            &mut sys,
            &ImeEvent::Preedit {
                text: "にほん".into(),
                cursor: Some((9, 9)),
            },
        );
        let e = f.ime(
            &mut sys,
            &ImeEvent::Commit {
                text: "日本".into(),
            },
        );
        assert_eq!(
            e,
            Edit::Text(Splice {
                at: 2,
                delete: 0,
                insert: "日本".into(),
                removed: String::new()
            })
        );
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
        assert_eq!(
            f.text(),
            "12345",
            "the input method goes through the same limit"
        );
        let mut g = Field::new(&sys, "", style(), false);
        g.insert_text(&mut sys, "two\nlines", Source::Paste);
        assert_eq!(
            g.text(),
            "twolines",
            "a single-line field drops line breaks"
        );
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
        assert_eq!(
            f.text(),
            "draft xy",
            "held input applies to the loaded draft, in order"
        );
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
        assert!(f.caret(&mut sys).is_some());
    }
}
