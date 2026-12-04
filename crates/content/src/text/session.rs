//! Text sessions (`02b` §4.1 `TextSession`, §4.2 "Write path, collaborative text"; `05f` §9).
//!
//! A session exists per (Record, field) that is being edited or has operations not yet on
//! disk. It is keyed by the field, not by the editor, so paging, re-sorting or closing the
//! view cannot orphan a draft (C3); a session with a non-empty outbox is pinned.
//!
//! **Interim** (DECISIONS.md C-12): operations are byte splices on a `String`. The
//! collaborative replica (the backend's CRDT) plugs in behind [`TextSession::apply_local`] and
//! [`TextSession::apply_remote`], which are the only two ways the text changes.

use std::collections::VecDeque;
use std::sync::Arc;

/// Save state shown to the user (`05f` §9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveStatus {
    /// Nothing outstanding: "Saved".
    Clean,
    /// Operations not yet on disk: "Saving locally…".
    Dirty {
        since_ns: u64,
    },
    /// On disk here, not yet everywhere: "Saved locally · syncing…".
    Journaled,
    Failed(Arc<str>),
}

impl SaveStatus {
    pub fn label(&self) -> &str {
        match self {
            SaveStatus::Clean => "Saved",
            SaveStatus::Dirty { .. } => "Saving locally…",
            SaveStatus::Journaled => "Saved locally · syncing…",
            SaveStatus::Failed(m) => m,
        }
    }
}

/// One local text operation: replace `delete` bytes at byte `at` with `insert`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextOp {
    pub seq: u64,
    pub at: u32,
    pub delete: u32,
    pub insert: Arc<str>,
}

/// An editing session of one (Record, field).
#[derive(Clone, Debug)]
pub struct TextSession {
    pub text: String,
    /// Local operations not yet acknowledged as journaled, in order.
    pub outbox: VecDeque<TextOp>,
    pub next_seq: u64,
    pub sent: u64,
    pub journaled: u64,
    pub synced: u64,
    pub status: SaveStatus,
    failed_through: u64,
    /// Editors attached; the session survives zero editors while its outbox is not empty.
    pub editors: u32,
    /// The text's own undo and redo, shared by every field on the session (C-125).
    pub history: super::undo::TextUndo,
    /// The latest draft has not loaded yet (R19).
    pub loading: bool,
    /// Bumped on every change, local or remote.
    pub version: u64,
}

impl TextSession {
    pub fn new(text: &str) -> Self {
        TextSession {
            text: text.to_string(),
            outbox: VecDeque::new(),
            next_seq: 1,
            sent: 0,
            journaled: 0,
            synced: 0,
            status: SaveStatus::Clean,
            failed_through: 0,
            editors: 0,
            history: super::undo::TextUndo::default(),
            loading: false,
            version: 0,
        }
    }

    /// Whether demand may release the session: never while operations are outstanding.
    pub fn pinned(&self) -> bool {
        !self.outbox.is_empty() || self.editors > 0
    }

    /// Applies a local edit and queues it for the backend (`02b` §4.2: "ops leave in the turn
    /// they are made"); it is a step of the text's history.
    pub fn apply_local(
        &mut self,
        at: usize,
        delete: usize,
        insert: &str,
        now_ns: u64,
    ) -> Option<TextOp> {
        self.apply(at, delete, insert, now_ns, true)
    }

    /// Applies an undo or a redo the history gave ([`TextSession::undo_edit`],
    /// [`TextSession::redo_edit`]): an edit like any other for the backend, and not a new step.
    pub fn apply_history(
        &mut self,
        at: usize,
        delete: usize,
        insert: &str,
        now_ns: u64,
    ) -> Option<TextOp> {
        self.apply(at, delete, insert, now_ns, false)
    }

    fn apply(
        &mut self,
        at: usize,
        delete: usize,
        insert: &str,
        now_ns: u64,
        record: bool,
    ) -> Option<TextOp> {
        if !self.text.is_char_boundary(at)
            || at + delete > self.text.len()
            || !self.text.is_char_boundary(at + delete)
        {
            return None;
        }
        if delete == 0 && insert.is_empty() {
            return None;
        }
        let insert: Arc<str> = insert.into();
        if record {
            self.history
                .record(at, &self.text[at..at + delete], &insert, now_ns);
        }
        self.text.replace_range(at..at + delete, &insert);
        let op = TextOp {
            seq: self.next_seq,
            at: at as u32,
            delete: delete as u32,
            insert,
        };
        self.next_seq += 1;
        self.outbox.push_back(op.clone());
        if !matches!(self.status, SaveStatus::Dirty { .. }) {
            self.status = SaveStatus::Dirty { since_ns: now_ns };
        }
        self.version += 1;
        Some(op)
    }

    /// The edit that undoes the newest step of the text's history, as (at, delete, insert); apply
    /// it with [`TextSession::apply_history`].
    pub fn undo_edit(&mut self) -> Option<(usize, usize, Arc<str>)> {
        self.history.undo()
    }

    /// The edit that redoes the newest undone step, as (at, delete, insert).
    pub fn redo_edit(&mut self) -> Option<(usize, usize, Arc<str>)> {
        self.history.redo()
    }

    /// Operations not sent yet; marks them sent.
    pub fn take_unsent(&mut self) -> Vec<TextOp> {
        let out: Vec<TextOp> = self
            .outbox
            .iter()
            .filter(|o| o.seq > self.sent)
            .cloned()
            .collect();
        if let Some(last) = out.last() {
            self.sent = last.seq;
        }
        out
    }

    /// `Receipt::Journaled{through}`.
    pub fn on_journaled(&mut self, through: u64) {
        self.journaled = self.journaled.max(through);
        while self.outbox.front().is_some_and(|o| o.seq <= through) {
            self.outbox.pop_front();
        }
        if self.outbox.is_empty()
            && (!matches!(self.status, SaveStatus::Failed(_)) || through > self.failed_through)
        {
            self.status = if self.synced >= self.journaled {
                SaveStatus::Clean
            } else {
                SaveStatus::Journaled
            };
        }
    }

    /// `Receipt::Synced{through}`.
    pub fn on_synced(&mut self, through: u64) {
        self.synced = self.synced.max(through);
        if self.outbox.is_empty()
            && self.synced >= self.journaled
            && self.synced >= self.failed_through
        {
            self.status = SaveStatus::Clean;
        }
    }

    pub fn on_failed(&mut self, through: u64, msg: &str) {
        if through > self.synced && through >= self.failed_through {
            self.failed_through = through;
            self.status = SaveStatus::Failed(msg.into());
        }
    }

    /// A remote operation, merged into the text. Returns the splice so carets can move.
    pub fn apply_remote(
        &mut self,
        at: usize,
        delete: usize,
        insert: &str,
    ) -> Option<(usize, usize, usize)> {
        if !self.text.is_char_boundary(at)
            || at + delete > self.text.len()
            || !self.text.is_char_boundary(at + delete)
        {
            return None;
        }
        self.text.replace_range(at..at + delete, insert);
        self.history.remote(at, delete, insert.len());
        self.version += 1;
        Some((at, delete, insert.len()))
    }

    /// The loaded draft replaces the text before any held input is applied (R19).
    pub fn loaded(&mut self, text: &str) {
        self.history.clear();
        self.text = text.to_string();
        self.loading = false;
        self.version += 1;
    }
}

/// The single splice that turns `old` into `new`: common prefix and suffix on character
/// boundaries. Returns (at, delete, insert).
pub fn diff<'a>(old: &str, new: &'a str) -> (usize, usize, &'a str) {
    let mut p = 0;
    for ((i, a), b) in old.char_indices().zip(new.chars()) {
        if a != b {
            break;
        }
        p = i + a.len_utf8();
    }
    let (o, n) = (&old[p..], &new[p..]);
    let mut s = 0;
    for (a, b) in o.chars().rev().zip(n.chars().rev()) {
        if a != b {
            break;
        }
        s += a.len_utf8();
    }
    let s = s.min(o.len()).min(n.len());
    (p, o.len() - s, &n[..n.len() - s])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_finds_the_single_splice() {
        assert_eq!(diff("Buy milk", "Buy oat milk"), (4, 0, "oat "));
        assert_eq!(diff("Buy oat milk", "Buy milk"), (4, 4, ""));
        assert_eq!(diff("abc", "abc"), (3, 0, ""));
        assert_eq!(diff("café", "cafe"), (3, 2, "e"));
        assert_eq!(diff("aaa", "aa"), (2, 1, ""));
    }

    #[test]
    fn outbox_unwinds_with_receipts() {
        let mut s = TextSession::new("Buy milk");
        s.apply_local(4, 0, "oat ", 10).unwrap();
        s.apply_local(0, 0, "!", 11).unwrap();
        assert_eq!(s.text, "!Buy oat milk");
        assert_eq!(s.status, SaveStatus::Dirty { since_ns: 10 });
        assert!(s.pinned());
        let sent = s.take_unsent();
        assert_eq!(sent.len(), 2);
        assert!(s.take_unsent().is_empty(), "nothing is sent twice");
        s.on_journaled(1);
        assert_eq!(s.outbox.len(), 1);
        s.on_journaled(2);
        assert_eq!(s.status, SaveStatus::Journaled);
        s.on_synced(2);
        assert_eq!(s.status, SaveStatus::Clean);
        assert!(!s.pinned());
        let (at, del, ins) = s.undo_edit().unwrap();
        assert_eq!((at, del, &*ins), (0, 1, ""));
    }
}
