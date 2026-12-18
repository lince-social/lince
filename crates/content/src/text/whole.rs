//! A field as it was before C-131, kept for tests: Parley's `PlainEditor` over the whole text,
//! laid out again whole at every edit, with the keys mapped to its operations as the field mapped
//! them. It is the reference a field's paragraphs are compared with
//! (`area::tests::paragraphs_agree_with_one_layout_of_the_whole_text`): the same inputs must give
//! the same text, caret, selection and glyphs.

use super::field::{Edit, Filter, Source, Splice};
use super::keys::keysym;
use super::session::diff;
use super::{TextLayout, TextSys, extract};
use crate::style::TextStyle;
use lince_wire::{ImeEvent, Mods};
use parley::{FontFamily, LineHeight, PlainEditor, StyleProperty};

/// A field over one layout of its whole text.
pub(crate) struct Whole {
    pub editor: PlainEditor<u32>,
    pub style: TextStyle,
    pub multiline: bool,
    pub secret: bool,
    /// Longest committed text, in characters.
    pub max_chars: usize,
    pub filter: Filter,
    /// The committed text as last reported.
    committed: String,
    width: Option<f32>,
}

impl Whole {
    pub fn new(sys: &TextSys, text: &str, style: TextStyle, multiline: bool) -> Self {
        let mut editor = PlainEditor::new(style.size);
        let fam = sys.family(style.face).to_owned();
        let st = editor.edit_styles();
        st.insert(StyleProperty::FontFamily(
            FontFamily::named(&fam).into_owned(),
        ));
        st.insert(StyleProperty::LineHeight(LineHeight::FontSizeRelative(
            style.line_height,
        )));
        st.insert(StyleProperty::Brush(style.colour));
        editor.set_text(text);
        editor.set_scale(1.0);
        Whole {
            editor,
            style,
            multiline,
            secret: false,
            max_chars: 4096,
            filter: Filter::Any,
            committed: text.to_string(),
            width: None,
        }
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
        let w = if self.multiline {
            Some(w.max(1.0))
        } else {
            None
        };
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

    /// Caret rectangle (x0, y0, x1, y1) in field coordinates, when it is shown.
    pub fn caret(&self) -> Option<[f32; 4]> {
        self.editor
            .cursor_geometry(1.5)
            .map(|b| [b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32])
    }

    /// Selection rectangles in field coordinates.
    pub fn selection(&self) -> Vec<[f32; 4]> {
        if self.is_composing() {
            return Vec::new();
        }
        self.editor
            .selection_geometry()
            .into_iter()
            .map(|(b, _)| [b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32])
            .collect()
    }

    /// Rectangles of the preedit text, to underline.
    pub fn preedit(&self) -> Vec<[f32; 4]> {
        let mut out = Vec::new();
        if let Some(r) = self.editor.raw_compose().clone() {
            self.editor.try_range_geometry_with(r, |b, _| {
                out.push([b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32])
            });
        }
        out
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
        let sp = Splice {
            at,
            delete,
            insert: insert.to_string(),
            removed: self.committed[at..at + delete].to_string(),
        };
        self.committed = now;
        Edit::Text(sp)
    }

    /// The one path text enters by (R9): the filter and the length limit apply here.
    pub fn insert_text(&mut self, sys: &mut TextSys, text: &str, _source: Source) -> Edit {
        let mut t: String = text.chars().filter(|c| self.accepts(*c)).collect();
        if t.is_empty() {
            return Edit::None;
        }
        let sel = self.editor.raw_selection().text_range();
        let selected = self
            .editor
            .raw_text()
            .get(sel)
            .map_or(0, |s| s.chars().count());
        let room = self.max_chars.saturating_sub(
            self.committed.chars().count() - selected.min(self.committed.chars().count()),
        );
        if t.chars().count() > room {
            t = t.chars().take(room).collect();
            if t.is_empty() {
                return Edit::None;
            }
        }
        self.editor
            .driver(&mut sys.fcx, &mut sys.lcx)
            .insert_or_replace_selection(&t);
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
        let (ctrl, alt, shift) = (
            mods.has(Mods::CTRL),
            mods.has(Mods::ALT),
            mods.has(Mods::SHIFT),
        );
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
            keysym::ISO_LEFT_TAB => return Edit::FocusNext(true),
            keysym::ESCAPE => return Edit::Blur,
            keysym::LOWER_A if word => d.select_all(),
            keysym::LOWER_C if word => {
                return match self.editor.selected_text() {
                    Some(t) if !self.secret => Edit::Copy(t.to_string()),
                    _ => Edit::None,
                };
            }
            keysym::LOWER_X if word => {
                let Some(t) = self
                    .editor
                    .selected_text()
                    .filter(|_| !self.secret)
                    .map(str::to_string)
                else {
                    return Edit::None;
                };
                self.editor
                    .driver(&mut sys.fcx, &mut sys.lcx)
                    .delete_selection();
                return match self.settle() {
                    Edit::Text(sp) => Edit::Cut(t, sp),
                    e => e,
                };
            }
            keysym::LOWER_V if word => return Edit::Paste,
            keysym::LOWER_Z | keysym::UPPER_Z if word && shift => return Edit::Redo,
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
        match ev {
            ImeEvent::Preedit { text, cursor } => {
                let mut d = self.editor.driver(&mut sys.fcx, &mut sys.lcx);
                if text.is_empty() {
                    d.clear_compose();
                } else {
                    let len = text.len();
                    let cursor =
                        cursor.map(|(a, b)| ((a as usize).min(len), (b as usize).min(len)));
                    d.set_compose(text, cursor);
                }
                self.settle()
            }
            ImeEvent::Commit { text } => {
                self.editor
                    .driver(&mut sys.fcx, &mut sys.lcx)
                    .clear_compose();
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
        let new_caret = if caret <= at {
            caret
        } else if caret >= at + delete {
            caret - delete + insert.len()
        } else {
            at + insert.len()
        };
        if self.is_composing() {
            self.editor
                .driver(&mut sys.fcx, &mut sys.lcx)
                .clear_compose();
        }
        self.editor.set_text(text);
        self.committed = text.to_string();
        let c = new_caret.min(text.len());
        let c = (0..=c)
            .rev()
            .find(|i| text.is_char_boundary(*i))
            .unwrap_or(0);
        self.editor
            .driver(&mut sys.fcx, &mut sys.lcx)
            .move_to_byte(c);
    }

    /// Applies an undo edit (from the session) at byte offsets of the committed text.
    pub fn apply_splice(
        &mut self,
        sys: &mut TextSys,
        at: usize,
        delete: usize,
        insert: &str,
    ) -> Edit {
        if self.is_composing() {
            self.editor
                .driver(&mut sys.fcx, &mut sys.lcx)
                .clear_compose();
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
}
