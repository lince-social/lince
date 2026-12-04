//! Font data shared by every thread that needs outlines (design: `02c` §7.1 `FontDb`).
//!
//! Immutable after start-up and shared by `Arc`: Content shapes with it, the Stage's raster
//! workers scale outlines from it, the Stage builds curve data from it. A face is known
//! everywhere by its index, a [`FaceId`]: the Program builds one database and hands the same
//! `Arc` to Content and to the Stage, so a face has the same index on both sides.
//!
//! **One face may come while running** (the CJK face, 16 MB: read the first time a text needs
//! it, never at start). Its id is fixed from the start — the one after the start's faces,
//! [`FontDb::late_id`] — and it is set once, from any thread, through the shared `Arc`
//! ([`FontDb::set_late`]). [`FontDb::face`] answers it from then on with one atomic load and no
//! lock, and every id handed out before stays what it was. Whoever shapes text (Content, the
//! raster worker's title shaper) names the face in a glyph only after it saw the face set, so a
//! glyph of the late face never reaches a thread that cannot find it.

use crate::txn::FaceId;
use std::sync::{Arc, OnceLock};

/// One font face.
#[derive(Clone, Debug)]
pub struct Face {
    /// The font file, shared by reference count.
    pub data: Arc<Vec<u8>>,
    /// Index of the face in the file (0 for a single font).
    pub index: u32,
    pub units_per_em: u16,
}

/// The scripts the late face stands in for, as OpenType script tags: whoever shapes names its
/// family as the fallback of each (the old theme's list for the CJK face).
pub const LATE_SCRIPTS: &[[u8; 4]] = &[
    *b"Hani", *b"Hira", *b"Kana", *b"Hang", *b"Bopo", *b"Zyyy", *b"Zinh",
];

/// Whether `c` is a character the late face is for: Hangul Jamo, the CJK blocks from the
/// radicals to the unified ideographs (kana, bopomofo and CJK punctuation between them), Hangul
/// syllables, the compatibility and full-width forms, and the supplementary planes' kana,
/// enclosed ideographs and ideographs.
#[inline]
pub fn is_late_char(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x11FF
            | 0x2E80..=0x9FFF
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7FF
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE1F
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
            | 0x1B000..=0x1B16F
            | 0x1F200..=0x1F2FF
            | 0x20000..=0x323AF
    )
}

/// Whether `text` holds a character the late face is for. Every such character is U+1100 or
/// later, so its first byte is 0xE1 or more: text in Latin, Greek or Cyrillic letters, accented
/// or not, returns after one pass over its bytes.
#[inline]
pub fn needs_late_face(text: &str) -> bool {
    text.as_bytes().iter().any(|&b| b >= 0xE1) && text.chars().any(is_late_char)
}

/// The faces known to the process, by [`FaceId`].
#[derive(Clone, Debug, Default)]
pub struct FontDb {
    /// The start's faces: a face's id is its index here.
    pub faces: Vec<Face>,
    /// The face that comes while running, once it came. Shared by every clone of the database
    /// (the raster worker's title shaper holds one), so all of them see it set.
    late: Arc<OnceLock<Face>>,
}

impl FontDb {
    /// Adds a face; returns its id. Only while the database is being built: the late face's id
    /// is the one after the last face added.
    pub fn push(&mut self, face: Face) -> FaceId {
        debug_assert!(
            self.late.get().is_none(),
            "a face added after the late face was set"
        );
        self.faces.push(face);
        (self.faces.len() - 1) as FaceId
    }

    /// The face of `id`: one of the start's, or the late face once it is set.
    pub fn face(&self, id: FaceId) -> Option<&Face> {
        match self.faces.get(id as usize) {
            Some(face) => Some(face),
            None if id as usize == self.faces.len() => self.late.get(),
            None => None,
        }
    }

    /// The id the late face has, set or not: the one after the start's faces.
    pub fn late_id(&self) -> FaceId {
        self.faces.len() as FaceId
    }

    /// The late face, once set.
    pub fn late(&self) -> Option<&Face> {
        self.late.get()
    }

    /// Sets the late face, from any thread; `false` when one was set before (the first stays).
    pub fn set_late(&self, face: Face) -> bool {
        self.late.set(face).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(upem: u16) -> Face {
        Face {
            data: Arc::new(Vec::new()),
            index: 0,
            units_per_em: upem,
        }
    }

    #[test]
    fn only_text_with_the_late_faces_characters_needs_it() {
        for text in [
            "",
            "plain",
            "São Paulo, αβγ, Привет",
            "→ ✓ €",
            "\u{0E01}\u{0E32}",
        ] {
            assert!(!needs_late_face(text), "{text}");
        }
        for text in [
            "日本語",
            "a かな b",
            "한국어",
            "ｆｕｌｌ",
            "x\u{3001}y",
            "\u{20000}",
        ] {
            assert!(needs_late_face(text), "{text}");
        }
    }

    #[test]
    fn the_late_face_takes_the_id_after_the_starts_faces_once_and_for_every_clone() {
        let mut db = FontDb::default();
        assert_eq!((db.push(face(1000)), db.push(face(2048))), (0, 1));
        let db = Arc::new(db);
        let copy = FontDb::clone(&db);
        assert_eq!(db.late_id(), 2);
        assert!(db.face(2).is_none() && db.late().is_none());
        assert!(db.set_late(face(1024)));
        assert!(!db.set_late(face(500)), "the first face stays");
        assert_eq!(db.face(2).map(|f| f.units_per_em), Some(1024));
        assert_eq!(
            copy.face(2).map(|f| f.units_per_em),
            Some(1024),
            "a clone made before sees it"
        );
        assert_eq!(
            (db.face(1).map(|f| f.units_per_em), db.face(3).is_none()),
            (Some(2048), true)
        );
    }
}
