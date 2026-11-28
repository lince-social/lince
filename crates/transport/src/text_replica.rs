//! A local client's replica of one Record's collaborative text, for a client that edits by byte
//! splices (the new interface's text sessions: transport DECISIONS-BUS D6).
//!
//! The replica starts from the document a session joined (`ServerMessage::CollabState`), takes
//! the client's splices as Loro operations of its own peer, and hands them to the Cell as one
//! `Mutation::Text` update per flush: Loro's JSON updates, the form the Cell's guard applies in
//! place (D6). The Cell's own changes (`ServerMessage::CollabChange`) merge into it, so a splice
//! always names a place in the text the client holds, and concurrent writers merge as the CRDT
//! merges them rather than by position.

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use loro::{LoroDoc, VersionVector};

/// A text field of a Record's document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextField {
    Head,
    Body,
}

impl TextField {
    /// The document's container of the field.
    pub fn name(self) -> &'static str {
        match self {
            Self::Head => "head",
            Self::Body => "body",
        }
    }
}

/// One Record's document as a client edits it.
pub struct TextReplica {
    doc: LoroDoc,
    /// What the Cell has of this replica's own changes: the version up to which they were taken,
    /// with every change merged from the Cell.
    taken: VersionVector,
}

impl std::fmt::Debug for TextReplica {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextReplica")
            .field("peer", &self.doc.peer_id())
            .finish_non_exhaustive()
    }
}

fn failed(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl TextReplica {
    /// The replica of a joined document, from its snapshot. Its changes are made by a new peer.
    pub fn from_snapshot(snapshot_base64: &str) -> Result<Self, String> {
        let bytes = B64.decode(snapshot_base64).map_err(failed)?;
        let doc = LoroDoc::new();
        doc.import(&bytes).map_err(failed)?;
        let taken = doc.oplog_vv();
        Ok(Self { doc, taken })
    }

    /// The field's text.
    pub fn text(&self, field: TextField) -> String {
        self.doc.get_text(field.name()).to_string()
    }

    /// The field's length in bytes.
    pub fn len(&self, field: TextField) -> usize {
        self.doc.get_text(field.name()).len_utf8()
    }

    /// The byte of the field's text where a cursor another editor published stands now
    /// (`CollabCursor::anchor` or `focus`: Loro's encoded cursor, base64). `None` when it is not
    /// a cursor, is not one of this field, or names a place this document does not hold yet.
    /// Reads only: the text and what was taken stay as they are.
    pub fn cursor_byte(&self, field: TextField, cursor_base64: &str) -> Option<usize> {
        use loro::ContainerTrait as _;
        use loro::cursor::{Cursor, PosType};
        let cursor = Cursor::decode(&B64.decode(cursor_base64).ok()?).ok()?;
        let text = self.doc.get_text(field.name());
        if cursor.container != text.id() {
            return None;
        }
        // The place comes in the unit of Loro's events (what the old interface read as
        // characters); Loro converts it to bytes from the text's own index.
        let place = self.doc.get_cursor_pos(&cursor).ok()?.current.pos;
        text.convert_pos(place, PosType::Event, PosType::Bytes)
    }

    /// Replaces `delete` bytes at byte `at` of the field with `insert`. Both ends must fall on
    /// character boundaries of the field's text.
    pub fn splice(&mut self, field: TextField, at: usize, delete: usize, insert: &str) -> Result<(), String> {
        let text = self.doc.get_text(field.name());
        let length = text.len_utf8();
        if at.checked_add(delete).is_none_or(|end| end > length) {
            return Err(format!(
                "the splice {at}+{delete} is outside the {length} bytes of the {}",
                field.name()
            ));
        }
        if delete > 0 {
            text.delete_utf8(at, delete).map_err(failed)?;
        }
        if !insert.is_empty() {
            text.insert_utf8(at, insert).map_err(failed)?;
        }
        Ok(())
    }

    /// Whether changes were made since the last [`Self::take_update`].
    pub fn has_changes(&self) -> bool {
        self.doc.commit();
        self.doc.oplog_vv() != self.taken
    }

    /// The changes made since the last call, as a `Mutation::Text` update (Loro's JSON updates,
    /// base64); `None` when there are none.
    pub fn take_update(&mut self) -> Result<Option<String>, String> {
        self.doc.commit();
        let now = self.doc.oplog_vv();
        if now == self.taken {
            return Ok(None);
        }
        let json = self
            .doc
            .export_json_updates_without_peer_compression(&self.taken, &now)
            .map_err(failed)?;
        let bytes = serde_json::to_vec(&json).map_err(failed)?;
        self.taken = now;
        Ok(Some(B64.encode(bytes)))
    }

    /// Merges the Cell's changes (a `CollabChange` update). The replica's own changes not taken
    /// yet stay untaken; what the Cell sent is never sent back.
    pub fn import(&mut self, update_base64: &str) -> Result<(), String> {
        let bytes = B64.decode(update_base64).map_err(failed)?;
        self.doc.commit();
        let peer = self.doc.peer_id();
        let own = self.taken.get(&peer).copied();
        self.doc.import(&bytes).map_err(failed)?;
        let mut taken = self.doc.oplog_vv();
        match own {
            Some(counter) => {
                taken.insert(peer, counter);
            }
            None => {
                taken.remove(&peer);
            }
        }
        self.taken = taken;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(head: &str, body: &str) -> (LoroDoc, String) {
        let doc = LoroDoc::new();
        doc.get_text("head").insert(0, head).unwrap();
        doc.get_text("body").insert(0, body).unwrap();
        doc.commit();
        let bytes = doc.export(loro::ExportMode::Snapshot).unwrap();
        (doc, B64.encode(bytes))
    }

    fn apply_json(doc: &LoroDoc, update: &str) {
        let json: loro::JsonSchema = serde_json::from_slice(&B64.decode(update).unwrap()).unwrap();
        doc.import_json_updates(json).unwrap();
    }

    #[test]
    fn splices_become_one_update_the_cell_merges() {
        let (cell, snapshot) = snapshot("Buy milk", "");
        let mut replica = TextReplica::from_snapshot(&snapshot).unwrap();
        assert_eq!(replica.text(TextField::Head), "Buy milk");
        assert_eq!(replica.take_update().unwrap(), None, "nothing to send");
        replica.splice(TextField::Head, 4, 0, "oat ").unwrap();
        replica.splice(TextField::Head, 0, 3, "Get").unwrap();
        replica.splice(TextField::Body, 0, 0, "café ☕").unwrap();
        assert!(replica.has_changes());
        let update = replica.take_update().unwrap().expect("an update");
        assert!(!replica.has_changes());
        apply_json(&cell, &update);
        assert_eq!(cell.get_text("head").to_string(), "Get oat milk");
        assert_eq!(cell.get_text("body").to_string(), "café ☕");
        assert!(replica.splice(TextField::Body, 4, 1, "").is_err(), "a splice inside a character is refused");
        assert_eq!(replica.text(TextField::Body), "café ☕");
    }

    #[test]
    fn the_cells_changes_merge_and_are_never_sent_back() {
        let (cell, snapshot) = snapshot("ab", "");
        let mut replica = TextReplica::from_snapshot(&snapshot).unwrap();
        // The Cell changes the head; the replica types meanwhile.
        let before = cell.oplog_vv();
        cell.get_text("head").insert(2, "c").unwrap();
        cell.commit();
        let change = B64.encode(cell.export(loro::ExportMode::updates(&before)).unwrap());
        replica.splice(TextField::Head, 0, 0, "x").unwrap();
        replica.import(&change).unwrap();
        assert_eq!(replica.text(TextField::Head), "xabc");
        let update = replica.take_update().unwrap().expect("the replica's own change");
        let json: serde_json::Value = serde_json::from_slice(&B64.decode(&update).unwrap()).unwrap();
        let changes = json["changes"].as_array().unwrap();
        assert_eq!(changes.len(), 1, "only the replica's change goes back: {json}");
        apply_json(&cell, &update);
        assert_eq!(cell.get_text("head").to_string(), "xabc");
        // Importing what it already has changes nothing.
        replica.import(&change).unwrap();
        assert_eq!(replica.take_update().unwrap(), None);
    }

    #[test]
    fn a_published_cursor_resolves_to_a_byte_of_the_text_held_now() {
        let (cell, snapshot) = snapshot("café ☕ here", "body");
        let mut replica = TextReplica::from_snapshot(&snapshot).unwrap();
        // Another editor's caret after "café ☕" (six characters, ten bytes), as it publishes it.
        let caret = cell.get_text("head").get_cursor(6, Default::default()).unwrap();
        let wire = B64.encode(caret.encode());
        assert_eq!(replica.cursor_byte(TextField::Head, &wire), Some(10));
        assert_eq!(replica.cursor_byte(TextField::Body, &wire), None, "a cursor of another field");
        assert_eq!(replica.cursor_byte(TextField::Head, "not a cursor"), None);
        // Text typed before it here moves it; resolving it sends nothing and changes nothing.
        replica.splice(TextField::Head, 0, 0, "é").unwrap();
        assert_eq!(replica.cursor_byte(TextField::Head, &wire), Some(12));
        assert_eq!(replica.text(TextField::Head), "écafé ☕ here");
        assert!(replica.has_changes());
        // A change merged from the Cell moves it too.
        let before = cell.oplog_vv();
        cell.get_text("head").insert(0, "ab").unwrap();
        cell.commit();
        let change = B64.encode(cell.export(loro::ExportMode::updates(&before)).unwrap());
        replica.import(&change).unwrap();
        let text = replica.text(TextField::Head);
        let byte = replica.cursor_byte(TextField::Head, &wire).expect("still in the text");
        assert_eq!(&text[byte..], " here");
    }

    #[test]
    fn splices_outside_the_text_are_refused() {
        let (_cell, snapshot) = snapshot("abc", "");
        let mut replica = TextReplica::from_snapshot(&snapshot).unwrap();
        assert!(replica.splice(TextField::Head, 2, 2, "").is_err());
        assert!(replica.splice(TextField::Head, 4, 0, "x").is_err());
        assert_eq!(replica.len(TextField::Head), 3);
        assert_eq!(replica.take_update().unwrap(), None);
    }
}
