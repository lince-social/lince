use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::bus::{FieldId, RecordId};
use crate::world::{FieldBinding, World};

pub const MAX_CURSORS: usize = 256;

const HUES: [[u8; 3]; 6] = [
    [226, 122, 44],
    [58, 158, 92],
    [168, 92, 204],
    [40, 148, 204],
    [212, 72, 112],
    [148, 138, 40],
];
const SELECTION_ALPHA: u8 = 70;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteCursor {
    pub session: Arc<str>,
    pub name: Arc<str>,
    pub anchor: u32,
    pub focus: u32,
}

impl RemoteCursor {
    pub fn label(&self) -> &str {
        if self.name.is_empty() {
            "Local editor"
        } else {
            &self.name
        }
    }
}

pub fn colour_of(session: &str) -> (u32, u32) {
    let hash = session.bytes().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    let [r, g, b] = HUES[hash as usize % HUES.len()];
    (
        crate::style::rgba(r, g, b, 255),
        crate::style::rgba(r, g, b, SELECTION_ALPHA),
    )
}

pub(crate) fn drawn(
    marks: &[RemoteCursor],
    area: &mut crate::text::area::Area,
    first: u32,
    last: u32,
) -> Vec<([f32; 4], u32)> {
    let mut ranges = Vec::new();
    let mut carets = Vec::new();
    for mark in marks {
        let (caret_colour, range_colour) = colour_of(&mark.session);
        let (caret, range) =
            area.mark_rects(mark.anchor as usize, mark.focus as usize, first, last);
        ranges.extend(
            range
                .into_iter()
                .map(|r| ([r[0], r[1], r[2] - r[0], r[3] - r[1]], range_colour)),
        );
        carets.extend(caret.map(|c| {
            (
                [c[0], c[1], (c[2] - c[0]).max(1.5), c[3] - c[1]],
                caret_colour,
            )
        }));
    }
    ranges.append(&mut carets);
    ranges
}

fn moved(pos: u32, at: usize, delete: usize, inserted: usize) -> u32 {
    let p = pos as usize;
    let to = if p <= at {
        p
    } else if p >= at + delete {
        p - delete + inserted
    } else {
        at
    };
    to.min(u32::MAX as usize) as u32
}

#[derive(Debug, Default)]
pub struct RemoteCursors {
    texts: FxHashMap<(RecordId, FieldId), Vec<RemoteCursor>>,
}

impl RemoteCursors {
    pub fn set(&mut self, record: RecordId, field: FieldId, cursors: Vec<RemoteCursor>) -> bool {
        let mut kept: Vec<RemoteCursor> = Vec::with_capacity(cursors.len().min(MAX_CURSORS));
        for cursor in cursors {
            match kept.iter().position(|k| k.session == cursor.session) {
                Some(at) => kept[at] = cursor,
                None if kept.len() < MAX_CURSORS => kept.push(cursor),
                None => {}
            }
        }
        let key = (record, field);
        if self
            .texts
            .get(&key)
            .map_or(kept.is_empty(), |old| *old == kept)
        {
            return false;
        }
        if kept.is_empty() {
            self.texts.remove(&key);
        } else {
            self.texts.insert(key, kept);
        }
        true
    }

    pub fn of(&self, record: RecordId, field: FieldId) -> &[RemoteCursor] {
        self.texts.get(&(record, field)).map_or(&[], Vec::as_slice)
    }

    pub fn splice(
        &mut self,
        record: RecordId,
        field: FieldId,
        at: usize,
        delete: usize,
        inserted: usize,
    ) -> bool {
        let Some(cursors) = self.texts.get_mut(&(record, field)) else {
            return false;
        };
        let mut any = false;
        for c in cursors {
            let (anchor, focus) = (
                moved(c.anchor, at, delete, inserted),
                moved(c.focus, at, delete, inserted),
            );
            any |= (anchor, focus) != (c.anchor, c.focus);
            c.anchor = anchor;
            c.focus = focus;
        }
        any
    }

    pub fn is_empty(&self) -> bool {
        self.texts.is_empty()
    }
}

impl World {
    pub fn set_remote_cursors(
        &mut self,
        record: RecordId,
        field: FieldId,
        mut cursors: Vec<RemoteCursor>,
    ) {
        if let Some(session) = self.store.sessions.get(&(record, field)) {
            for op in session.outbox.iter().filter(|op| op.seq > session.sent) {
                let adjust = |p| moved(p, op.at as usize, op.delete as usize, op.insert.len());
                for cursor in &mut cursors {
                    cursor.anchor = adjust(cursor.anchor);
                    cursor.focus = adjust(cursor.focus);
                }
            }
        }
        if self.remote_cursors.set(record, field, cursors) {
            self.repaint_text(record, field);
        }
    }

    pub fn remote_cursors_of(&self, record: RecordId, field: FieldId) -> &[RemoteCursor] {
        self.remote_cursors.of(record, field)
    }

    pub(crate) fn remote_cursors_follow(
        &mut self,
        record: RecordId,
        field: FieldId,
        at: usize,
        delete: usize,
        inserted: usize,
    ) {
        if self
            .remote_cursors
            .splice(record, field, at, delete, inserted)
        {
            self.repaint_text(record, field);
        }
    }

    fn repaint_text(&mut self, record: RecordId, field: FieldId) {
        let bound = FieldBinding::Cell { record, field };
        let chunks: Vec<_> = self
            .fields
            .iter()
            .filter(|(n, fs)| fs.binding == bound && self.rows.is_live(**n))
            .map(|(n, _)| self.rows.boundary[*n as usize])
            .collect();
        self.paint_dirty.extend(chunks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cursor(session: &str, anchor: u32, focus: u32) -> RemoteCursor {
        RemoteCursor {
            session: session.into(),
            name: "".into(),
            anchor,
            focus,
        }
    }

    #[test]
    fn a_list_replaces_the_one_before_and_keeps_one_mark_a_session() {
        let mut all = RemoteCursors::default();
        assert!(
            !all.set(1, 2, Vec::new()),
            "nothing where there was nothing"
        );
        assert!(all.set(
            1,
            2,
            vec![cursor("a", 0, 3), cursor("b", 5, 5), cursor("a", 4, 9)]
        ));
        assert_eq!(all.of(1, 2), [cursor("a", 4, 9), cursor("b", 5, 5)]);
        assert!(
            !all.set(1, 2, vec![cursor("a", 4, 9), cursor("b", 5, 5)]),
            "the same list changes nothing"
        );
        assert!(all.of(1, 3).is_empty() && all.of(2, 2).is_empty());
        let many: Vec<RemoteCursor> = (0..300).map(|i| cursor(&format!("s{i}"), i, i)).collect();
        assert!(all.set(1, 2, many));
        assert_eq!(all.of(1, 2).len(), MAX_CURSORS);
        assert!(all.set(1, 2, Vec::new()) && all.is_empty());
        assert_eq!(cursor("a", 0, 0).label(), "Local editor");
    }

    #[test]
    fn marks_follow_an_edit_made_here() {
        let mut all = RemoteCursors::default();
        all.set(1, 2, vec![cursor("a", 2, 10), cursor("b", 6, 6)]);
        assert!(all.splice(1, 2, 4, 0, 3));
        assert_eq!(all.of(1, 2), [cursor("a", 2, 13), cursor("b", 9, 9)]);
        assert!(all.splice(1, 2, 5, 6, 0));
        assert_eq!(all.of(1, 2), [cursor("a", 2, 7), cursor("b", 5, 5)]);
        assert!(!all.splice(1, 2, 7, 0, 4));
        assert!(!all.splice(9, 9, 0, 0, 1), "another text");
    }

    #[test]
    fn marks_from_a_remote_snapshot_follow_unsent_multibyte_edits() {
        let mut w = crate::world::tests::world();
        w.session(4, 1).loaded("ab");
        w.edit_text(4, 1, 1, 0, "猫");
        w.set_remote_cursors(4, 1, vec![cursor("a", 1, 2)]);
        assert_eq!(w.remote_cursors_of(4, 1), [cursor("a", 1, 5)]);
    }

    #[test]
    fn the_backends_list_becomes_the_marks_of_the_text() {
        use crate::bus::{Body, Envelope};
        let mut w = crate::world::tests::world();
        let list: Arc<[RemoteCursor]> = Arc::from(vec![cursor("a", 1, 4)]);
        w.apply_envelope(&Envelope {
            stamp: 1,
            body: Body::RemoteCursors {
                record: 4,
                field: 1,
                cursors: list,
            },
        });
        assert_eq!(w.remote_cursors_of(4, 1), [cursor("a", 1, 4)]);
        assert!(w.remote_cursors_of(4, 2).is_empty());
        w.apply_envelope(&Envelope {
            stamp: 2,
            body: Body::RemoteCursors {
                record: 4,
                field: 1,
                cursors: Arc::from(Vec::new()),
            },
        });
        assert!(w.remote_cursors_of(4, 1).is_empty());
    }

    #[test]
    fn a_session_keeps_its_colour() {
        assert_eq!(colour_of("session-1"), colour_of("session-1"));
        let distinct: std::collections::HashSet<u32> =
            (0..64).map(|i| colour_of(&format!("s{i}")).0).collect();
        assert!(distinct.len() > 1 && distinct.len() <= HUES.len());
        let (caret, selection) = colour_of("x");
        assert_ne!(caret, selection);
    }
}
