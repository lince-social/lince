use crate::txn::FaceId;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Debug)]
pub struct Face {
    pub data: Arc<Vec<u8>>,
    pub index: u32,
    pub units_per_em: u16,
}

pub const LATE_SCRIPTS: &[[u8; 4]] = &[
    *b"Hani", *b"Hira", *b"Kana", *b"Hang", *b"Bopo", *b"Zyyy", *b"Zinh",
];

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

#[inline]
pub fn needs_late_face(text: &str) -> bool {
    text.as_bytes().iter().any(|&b| b >= 0xE1) && text.chars().any(is_late_char)
}

#[derive(Clone, Debug, Default)]
pub struct FontDb {
    pub faces: Vec<Face>,
    late: Arc<OnceLock<Face>>,
}

impl FontDb {
    pub fn push(&mut self, face: Face) -> FaceId {
        debug_assert!(
            self.late.get().is_none(),
            "a face added after the late face was set"
        );
        self.faces.push(face);
        (self.faces.len() - 1) as FaceId
    }

    pub fn face(&self, id: FaceId) -> Option<&Face> {
        match self.faces.get(id as usize) {
            Some(face) => Some(face),
            None if id as usize == self.faces.len() => self.late.get(),
            None => None,
        }
    }

    pub fn late_id(&self) -> FaceId {
        self.faces.len() as FaceId
    }

    pub fn late(&self) -> Option<&Face> {
        self.late.get()
    }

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
