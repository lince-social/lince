use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveStatus {
    Clean,
    Dirty {
        since_ns: u64,
    },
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextOp {
    pub seq: u64,
    pub at: u32,
    pub delete: u32,
    pub insert: Arc<str>,
}

#[derive(Clone, Debug)]
pub struct TextSession {
    pub text: String,
    pub outbox: VecDeque<TextOp>,
    base: Arc<str>,
    through: u64,
    pub next_seq: u64,
    pub sent: u64,
    pub journaled: u64,
    pub synced: u64,
    pub status: SaveStatus,
    failed_through: u64,
    pub editors: u32,
    pub history: super::undo::TextUndo,
    pub loading: bool,
    pub version: u64,
}

impl TextSession {
    pub fn new(text: &str) -> Self {
        TextSession {
            text: text.to_string(),
            outbox: VecDeque::new(),
            base: text.into(),
            through: 0,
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

    pub fn pinned(&self) -> bool {
        !self.outbox.is_empty() || self.editors > 0
    }

    pub fn apply_local(
        &mut self,
        at: usize,
        delete: usize,
        insert: &str,
        now_ns: u64,
    ) -> Option<TextOp> {
        self.apply(at, delete, insert, now_ns, true)
    }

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

    pub fn undo_edit(&mut self) -> Option<(usize, usize, Arc<str>)> {
        self.history.undo()
    }

    pub fn redo_edit(&mut self) -> Option<(usize, usize, Arc<str>)> {
        self.history.redo()
    }

    fn base_after(&self, through: u64) -> Arc<str> {
        if through <= self.through {
            return self.base.clone();
        }
        let mut base = self.base.to_string();
        for op in self
            .outbox
            .iter()
            .filter(|op| op.seq > self.through && op.seq <= through)
        {
            let at = op.at as usize;
            base.replace_range(at..at + op.delete as usize, &op.insert);
        }
        base.into()
    }

    pub fn send_base(&self) -> Option<Arc<str>> {
        (self.next_seq > self.sent + 1).then(|| self.base_after(self.sent))
    }

    pub fn reconcile(&mut self, through: u64, snapshot: &str) -> Vec<crate::bus::RemoteOp> {
        use super::transform::{prims, transform_lists};
        if through < self.through {
            return Vec::new();
        }
        let old = self.base_after(through);
        let (at, delete, insert) = diff(&old, snapshot);
        let mut incoming = prims(at, delete, insert);
        let mut outbox = VecDeque::new();
        for op in &self.outbox {
            if op.seq <= through || incoming.is_empty() {
                outbox.push_back(op.clone());
                continue;
            }
            let local = prims(op.at as usize, op.delete as usize, &op.insert);
            let (changes, rest) = transform_lists(&local, &incoming, true);
            incoming = rest;
            if changes.is_empty() {
                outbox.push_back(TextOp {
                    seq: op.seq,
                    at: 0,
                    delete: 0,
                    insert: "".into(),
                });
            }
            for part in changes {
                let part = part.remote();
                outbox.push_back(TextOp {
                    seq: op.seq,
                    at: part.at,
                    delete: part.delete,
                    insert: part.insert,
                });
            }
        }
        self.base = snapshot.into();
        self.through = through;
        self.outbox = outbox;
        incoming.iter().map(|p| p.remote()).collect()
    }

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

    pub fn on_journaled(&mut self, through: u64) {
        if through > self.through {
            self.base = self.base_after(through);
            self.through = through;
        }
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

    pub fn loaded(&mut self, text: &str) {
        self.base = text.into();
        self.history.clear();
        self.text = text.to_string();
        self.loading = false;
        self.version += 1;
    }
}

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
    fn remote_changes_rebase_pending_unicode_edits_once() {
        let mut s = TextSession::new("a喵z");
        s.apply_local(4, 0, "!", 10).unwrap();
        for op in s.reconcile(0, "éa喵z") {
            s.apply_remote(op.at as usize, op.delete as usize, &op.insert)
                .unwrap();
        }
        assert_eq!(s.text, "éa喵!z");
        assert_eq!(s.send_base().as_deref(), Some("éa喵z"));
        assert_eq!(s.take_unsent()[0].at, 6);
        assert!(s.reconcile(1, "éa喵!z").is_empty());
        assert_eq!(s.undo_edit().unwrap().0, 6);
    }

    #[test]
    fn overlapping_deletes_keep_a_concurrent_insertion() {
        let mut s = TextSession::new("abcd");
        s.apply_local(1, 2, "", 10).unwrap();
        for op in s.reconcile(0, "ab猫cd") {
            s.apply_remote(op.at as usize, op.delete as usize, &op.insert)
                .unwrap();
        }
        let mut sent = s.send_base().unwrap().to_string();
        for op in s.take_unsent() {
            sent.replace_range(op.at as usize..(op.at + op.delete) as usize, &op.insert);
        }
        assert_eq!(sent, "a猫d");
        assert_eq!(sent, s.text);
    }

    #[test]
    fn a_crossed_acknowledgement_does_not_repeat_the_first_keystroke() {
        let mut s = TextSession::new("ab");
        s.apply_local(1, 0, "1", 1).unwrap();
        assert_eq!(s.take_unsent().len(), 1);
        s.apply_local(2, 0, "2", 2).unwrap();
        for op in s.reconcile(0, "猫ab") {
            s.apply_remote(op.at as usize, op.delete as usize, &op.insert)
                .unwrap();
        }
        s.on_journaled(1);
        assert!(s.reconcile(1, "猫a1b").is_empty());
        assert_eq!(&s.text, "猫a12b");
        assert_eq!(s.send_base().as_deref(), Some("猫a1b"));
        let ops = s.take_unsent();
        assert_eq!(ops.len(), 1);
        assert_eq!((ops[0].at, &*ops[0].insert), (5, "2"));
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
