use super::{CellTable, FALLBACK_FAMILIES, Face, TextSys};
use parley::FontStyle;
use parley::fontique::Blob;

pub use lince_wire::fonts::{LATE_SCRIPTS, is_late_char, needs_late_face};

pub type LateLoader = Box<dyn FnOnce() -> Option<Face> + Send>;

#[derive(Default)]
pub(super) struct Late {
    loader: Option<LateLoader>,
    wanted: bool,
    taken: bool,
}

impl TextSys {
    pub fn set_late_loader(&mut self, loader: LateLoader) {
        if !self.late.taken && self.db.late().is_none() {
            self.late.loader = Some(loader);
        }
    }

    #[inline]
    pub(crate) fn note_late(&mut self, text: &str) {
        if self.late.loader.is_some() && !self.late.wanted && needs_late_face(text) {
            self.late.wanted = true;
        }
    }

    pub fn take_late_want(&mut self) -> Option<LateLoader> {
        if self.late.wanted {
            self.late.loader.take()
        } else {
            None
        }
    }

    pub fn late_face_taken(&self) -> bool {
        self.late.taken && self.families.len() > self.db.late_id() as usize
    }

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
        let info = infos
            .iter()
            .find(|i| i.index() == face.index)
            .or(infos.first());
        self.attrs.push(info.map_or((400.0, false), |i| {
            (i.weight().value(), !matches!(i.style(), FontStyle::Normal))
        }));
        self.blobs.push((blob_id, face.index, id));
        self.metrics.push(None);
        if self.per_face.len() <= id as usize {
            self.per_face.resize(id as usize + 1, 0);
        }
        let tags = FALLBACK_FAMILIES
            .iter()
            .find(|(known, _)| *known == name)
            .map_or(LATE_SCRIPTS, |(_, tags)| *tags);
        for tag in tags {
            self.fcx.collection.append_fallbacks(
                parley::fontique::Script::from_bytes(*tag),
                std::iter::once(*family),
            );
        }
        self.families.push(name);
        self.words.retain(|(_, word), _| !needs_late_face(word));
        self.cells.retain(|(_, c), _| !is_late_char(*c));
        true
    }
}

impl CellTable {
    pub fn forget_late(&mut self) {
        self.other.retain(|(c, _), _| !is_late_char(*c));
        self.clusters.retain(|(text, _), _| !needs_late_face(text));
    }
}

#[cfg(test)]
mod tests {
    use crate::style::TextStyle;
    use crate::text::face_from_bytes;
    use crate::text::tests::text_sys;
    use std::sync::Arc;

    const SYMBOLS: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/assets/fonts/DejaVuSans/DejaVuSans.ttf"
    ));

    #[test]
    fn the_loader_is_handed_out_once_when_a_text_needs_the_face() {
        let mut t = text_sys();
        let st = TextStyle {
            face: 0,
            size: 14.0,
            line_height: 1.25,
            colour: 0xFFFF_FFFF,
        };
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
        let before = t.word(0, "\u{2603}");
        assert!(before.glyphs.iter().all(|g| g.0 == 0));
        assert!(t.db.set_late(face_from_bytes(Arc::new(SYMBOLS.to_vec()), 0).unwrap()));
        assert!(t.take_late_face());
        assert!(t.late_face_taken());
        assert!(!t.take_late_face(), "once");
        assert_eq!(t.family(late), "DejaVu Sans");
        let after = t.word(0, "\u{2603}\u{2603}");
        assert!(
            after.glyphs.iter().all(|g| g.0 == late),
            "{:?}",
            after.glyphs
        );
        let (slot, visible) = t.glyph_slot(late, after.glyphs[0].1).expect("a slot");
        assert!(visible && slot != lince_wire::gpu::NONE);
        assert_ne!(t.font_inst(late, 14.0), lince_wire::gpu::NONE);
    }
}
