//! The face that comes while running (`lince_wire::fonts`, "One face may come while running"):
//! the CJK face, for Han, Kana and Hangul text (the old interface's `theme/cjk.rs`).
//!
//! The face is 16 MB, so nothing reads it at start. The Program names a loader
//! ([`TextSys::set_late_loader`]); the first text laid out that holds a character the face is
//! for ([`needs_late_face`]: text without one returns at its first pass over the bytes) marks
//! the face wanted; the World runs the loader on a worker (`crate::late_face`), which sets the
//! face in the shared [`FontDb`](super::FontDb); in the turn the answer lands,
//! [`TextSys::take_late_face`] registers it with Parley as the fallback of its scripts and
//! forgets what was shaped without it, and the World lays the texts that hold such characters
//! out again. Until then they show the faces' missing-glyph boxes, as text no face covers does.
//!
//! At rest and for text in Latin letters this costs one test of a flag per word shaped for the
//! first time, and nothing per frame.

use super::{CellTable, Face, FALLBACK_FAMILIES, TextSys};
use parley::FontStyle;
use parley::fontique::Blob;

pub use lince_wire::fonts::{is_late_char, needs_late_face, LATE_SCRIPTS};

/// Reads the late face. Run once, on a worker, the first time a text needs the face; `None`
/// when it cannot be read (the loader says why itself): the texts keep their boxes.
pub type LateLoader = Box<dyn FnOnce() -> Option<Face> + Send>;

/// What the Content thread keeps for the late face.
#[derive(Default)]
pub(super) struct Late {
    /// Reads the face; taken by the World when the first text needs it.
    loader: Option<LateLoader>,
    /// A text that needs the face was laid out, and the loader was not taken yet.
    wanted: bool,
    /// The face was taken from the database (registered, or refused: not tried again).
    taken: bool,
}

impl TextSys {
    /// Names what reads the late face. Without one, text the start's faces lack stays as it is.
    /// A face that is already set, or was taken, needs none: the loader is dropped.
    pub fn set_late_loader(&mut self, loader: LateLoader) {
        if !self.late.taken && self.db.late().is_none() {
            self.late.loader = Some(loader);
        }
    }

    /// Notes a text that is being laid out: the face is wanted once one holds its characters.
    /// One test of a flag when no loader waits (none named, or taken already).
    #[inline]
    pub(crate) fn note_late(&mut self, text: &str) {
        if self.late.loader.is_some() && !self.late.wanted && needs_late_face(text) {
            self.late.wanted = true;
        }
    }

    /// The loader, once, when a text laid out so far needs the face: the caller runs it off the
    /// Content thread and sets what it returns in the database.
    pub fn take_late_want(&mut self) -> Option<LateLoader> {
        if self.late.wanted { self.late.loader.take() } else { None }
    }

    /// Whether the late face is registered here: glyphs may name its id.
    pub fn late_face_taken(&self) -> bool {
        self.late.taken && self.families.len() > self.db.late_id() as usize
    }

    /// Takes the late face once the database holds it: registers it with Parley under the id
    /// after the start's faces, names its family as the fallback of its scripts (after the
    /// start's fallbacks, as [`TextSys::new`] would have), and forgets the words and cells shaped
    /// without it. `true` the one time it registered the face: the texts that hold its characters
    /// must then be laid out again (`World::late_face_arrived`).
    pub fn take_late_face(&mut self) -> bool {
        if self.late.taken {
            return false;
        }
        let Some(face) = self.db.late().cloned() else {
            return false;
        };
        self.late.taken = true;
        self.late.loader = None;
        let id = self.db.late_id();
        // The tables below are indexed by face id: the late face goes right after the start's.
        if self.families.len() != id as usize {
            return false;
        }
        let blob: Blob<u8> = Blob::new(face.data.clone());
        let blob_id = blob.id();
        let registered = self.fcx.collection.register_fonts(blob, None);
        let Some((family, infos)) = registered.first() else {
            return false;
        };
        let Some(name) = self.fcx.collection.family_name(*family).map(str::to_owned) else {
            return false;
        };
        let info = infos.iter().find(|i| i.index() == face.index).or(infos.first());
        self.attrs.push(info.map_or((400.0, false), |i| (i.weight().value(), !matches!(i.style(), FontStyle::Normal))));
        self.blobs.push((blob_id, face.index, id));
        self.metrics.push(None);
        if self.per_face.len() <= id as usize {
            self.per_face.resize(id as usize + 1, 0);
        }
        let tags = FALLBACK_FAMILIES.iter().find(|(known, _)| *known == name).map_or(LATE_SCRIPTS, |(_, tags)| *tags);
        for tag in tags {
            self.fcx.collection.append_fallbacks(parley::fontique::Script::from_bytes(*tag), std::iter::once(*family));
        }
        self.families.push(name);
        // What was shaped while no face had these characters holds the missing-glyph boxes.
        self.words.retain(|(_, word), _| !needs_late_face(word));
        self.cells.retain(|(_, c), _| !is_late_char(*c));
        true
    }
}

impl CellTable {
    /// Forgets the characters and clusters the late face is for, looked up before it came: a
    /// terminal's cells take them from the face at their next drawing. ASCII is untouched.
    pub fn forget_late(&mut self) {
        self.other.retain(|(c, _), _| !is_late_char(*c));
        self.clusters.retain(|(text, _), _| !needs_late_face(text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::TextStyle;
    use crate::text::face_from_bytes;
    use crate::text::tests::text_sys;
    use std::sync::Arc;

    /// A face with symbols Lato lacks, standing in for the CJK face (16 MB, not read by a test).
    const SYMBOLS: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/DejaVuSans/DejaVuSans.ttf"));

    #[test]
    fn the_loader_is_handed_out_once_when_a_text_needs_the_face() {
        let mut t = text_sys();
        let st = TextStyle { face: 0, size: 14.0, line_height: 1.25, colour: 0xFFFF_FFFF };
        // No loader: nothing is ever wanted.
        let _ = t.label("日本語", &st, f32::INFINITY);
        assert!(t.take_late_want().is_none());
        t.set_late_loader(Box::new(|| None));
        let _ = t.label("plain text", &st, f32::INFINITY);
        assert!(t.take_late_want().is_none(), "Latin text wants no face");
        let _ = t.label("かな", &st, f32::INFINITY);
        assert!(t.take_late_want().is_some());
        assert!(t.take_late_want().is_none(), "once");
    }

    #[test]
    fn a_face_set_while_running_is_registered_once_and_shapes_what_it_stands_in_for() {
        let mut t = text_sys();
        let late = t.db.late_id();
        assert_eq!(late, 1);
        assert!(!t.take_late_face(), "nothing set yet");
        // A snowman is a common-script character Lato lacks: the late face's scripts cover it.
        let before = t.word(0, "\u{2603}");
        assert!(before.glyphs.iter().all(|g| g.0 == 0));
        assert!(t.db.set_late(face_from_bytes(Arc::new(SYMBOLS.to_vec()), 0).unwrap()));
        assert!(t.take_late_face());
        assert!(t.late_face_taken());
        assert!(!t.take_late_face(), "once");
        assert_eq!(t.family(late), "DejaVu Sans");
        // A word shaped before stays in the cache unless it holds the face's characters; a new
        // one is shaped with the fallback.
        let after = t.word(0, "\u{2603}\u{2603}");
        assert!(after.glyphs.iter().all(|g| g.0 == late), "{:?}", after.glyphs);
        let (slot, visible) = t.glyph_slot(late, after.glyphs[0].1).expect("a slot");
        assert!(visible && slot != lince_wire::gpu::NONE);
        assert_ne!(t.font_inst(late, 14.0), lince_wire::gpu::NONE);
    }
}
