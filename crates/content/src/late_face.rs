//! The face loaded the first time a text needs it (the CJK face: Han, Kana, Hangul), on the
//! World's side. The text system's part is [`crate::text::late`]; the database's is
//! `lince_wire::fonts`.
//!
//! The Program names what reads the face ([`World::set_late_face_loader`]). At the end of a turn
//! in which a text holding the face's characters was laid out ([`World::late_face_poll`]: one
//! test of a flag in every other turn), the loader runs on a job worker — the face is 16 MB,
//! never read on the Content thread — and sets the face in the database Content shares with the
//! Stage's raster worker. In the turn the job lands ([`World::late_face_arrived`]) the text
//! system registers the face and the texts that hold its characters are laid out and drawn
//! again, in place: labels, code lines, fields (a composition in progress keeps going), Summary
//! titles and terminals' cells. Nothing is rebuilt, no focus moves, and text without such
//! characters is not touched.

use crate::rows::{NodeIdx, dirty};
use crate::text::late::{LateLoader, needs_late_face};
use crate::world::World;
use lince_wire::ItemId;

impl World {
    /// Names what reads the late face: run once, on a worker, the first time a text needs it.
    pub fn set_late_face_loader(&mut self, loader: LateLoader) {
        self.text.set_late_loader(loader);
    }

    /// The end of a turn: when a text laid out so far needs the late face, its loader starts on
    /// a worker. The answer lands in a later turn.
    pub(crate) fn late_face_poll(&mut self) {
        let Some(loader) = self.text.take_late_want() else {
            return;
        };
        let db = self.text.db.clone();
        self.job(
            move || match loader() {
                Some(face) => {
                    let _ = db.set_late(face);
                    true
                }
                None => false,
            },
            |w: &mut World, read: bool| {
                if read {
                    w.late_face_arrived();
                }
            },
        );
    }

    /// The late face is in the database: the text system takes it, and every text that holds its
    /// characters is laid out and drawn again where it stands. Does nothing when the face is not
    /// set or was taken before.
    pub fn late_face_arrived(&mut self) {
        if !self.text.take_late_face() {
            return;
        }
        let mut nodes: Vec<NodeIdx> = self
            .rows
            .text
            .iter()
            .filter(|(n, td)| self.rows.is_live(**n) && needs_late_face(&td.text))
            .map(|(n, _)| *n)
            .collect();
        nodes.sort_unstable();
        for n in nodes {
            if let Some(td) = self.rows.text.get_mut(&n) {
                td.layout = None;
            }
            let item = self.rows.item[n as usize];
            self.paint_dirty.insert(self.rows.boundary[n as usize]);
            if self.owners.contains_key(&n) {
                self.paint_dirty.insert(n);
            }
            self.rows
                .mark(n, dirty::MEASURE | dirty::PLACE | dirty::HIT);
            self.layout_dirty.insert(item);
            self.hit_dirty.insert(item);
        }
        let mut fields: Vec<NodeIdx> = self
            .fields
            .iter()
            .filter(|(n, fs)| {
                self.rows.is_live(**n)
                    && (fs.field.is_composing() || needs_late_face(fs.field.text()))
            })
            .map(|(n, _)| *n)
            .collect();
        fields.sort_unstable();
        for n in fields {
            let item = self.rows.item[n as usize];
            let rows = {
                let Some(fs) = self.fields.get_mut(&n) else {
                    continue;
                };
                fs.field.area_mut().fonts_changed();
                if fs.rows.is_none() {
                    let _ = fs.field.area_mut().take_changes();
                }
                fs.rows.is_some()
            };
            if rows {
                crate::field_rows::sync(self, n);
            } else {
                self.rows.mark(n, dirty::MEASURE);
                self.layout_dirty.insert(item);
                self.paint_dirty.insert(n);
            }
        }
        let mut titled: Vec<ItemId> = self
            .items
            .values()
            .filter(|it| needs_late_face(&it.title))
            .map(|it| it.id)
            .collect();
        titled.sort_unstable();
        for id in titled {
            if let Some(it) = self.items.get_mut(&id) {
                it.summary_dirty = true;
                self.items_dirty.insert(id);
            }
        }
        if !self.term_tables.is_empty() {
            for table in self.term_tables.values_mut() {
                table.forget_late();
            }
            let mut rows: Vec<NodeIdx> = self
                .term_rows
                .keys()
                .copied()
                .filter(|&n| self.rows.is_live(n))
                .collect();
            rows.sort_unstable();
            for n in rows {
                self.paint_dirty.insert(n);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{LayoutStyle, TextStyle};
    use crate::text::face_from_bytes;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A face with symbols the test World's face lacks, standing in for the CJK face.
    const SYMBOLS: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/assets/fonts/DejaVuSans/DejaVuSans.ttf"
    ));

    /// A label with Kana asks for the face once; when the job lands the face is registered, the
    /// label's layout is dropped for a new one and a Latin label keeps its own.
    #[test]
    fn a_label_that_needs_the_face_loads_it_once_and_is_laid_out_again() {
        let mut w = crate::world::tests::world();
        let loads = Arc::new(AtomicU32::new(0));
        let counted = loads.clone();
        w.set_late_face_loader(Box::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
            face_from_bytes(Arc::new(SYMBOLS.to_vec()), 0).ok()
        }));
        let nodes = Rc::new(std::cell::RefCell::new(Vec::new()));
        let made = nodes.clone();
        w.add_item(
            1,
            "t",
            Rc::new(move |w: &mut World, _item, root| {
                let st = TextStyle {
                    face: 0,
                    size: 14.0,
                    line_height: 1.2,
                    colour: 0xFFFF_FFFF,
                };
                let kana = w.label(root, LayoutStyle::default(), st, "かな");
                let latin = w.label(root, LayoutStyle::default(), st, "plain");
                made.borrow_mut().extend([kana, latin]);
            }),
        );
        w.build_item(1);
        let (kana, latin) = (nodes.borrow()[0], nodes.borrow()[1]);
        let _ = crate::layout::text_layout(&mut w, kana, f32::INFINITY);
        let kept = crate::layout::text_layout(&mut w, latin, f32::INFINITY);
        w.late_face_poll();
        assert_eq!(
            loads.load(Ordering::Relaxed),
            1,
            "the test World runs a job where it is started"
        );
        w.late_face_poll();
        assert_eq!(loads.load(Ordering::Relaxed), 1, "once");
        assert!(!w.text.late_face_taken(), "taken in the turn the job lands");
        w.jobs_landed();
        assert!(w.text.late_face_taken());
        assert!(
            w.rows.text[&kana].layout.is_none(),
            "laid out again at the next layout"
        );
        assert!(
            w.rows.text[&latin]
                .layout
                .as_ref()
                .is_some_and(|l| Arc::ptr_eq(l, &kept)),
            "untouched"
        );
        assert!(w.layout_dirty.contains(&1));
    }
}
