use std::collections::HashMap;
use std::sync::Arc;

use lince_content::remote_cursors::RemoteCursor;
use lince_content::text::session::{TextOp, diff};
use transport::protocol::CollabCursor;
use transport::text_replica::{TextField, TextReplica};

use crate::bus::{FieldId, MutationId, RecordId, RemoteOp};
use crate::fields;

pub fn text_field(field: FieldId) -> Option<TextField> {
    match field {
        fields::HEAD => Some(TextField::Head),
        fields::BODY => Some(TextField::Body),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prim {
    Insert(usize, Arc<str>),
    Delete(usize, usize),
}

impl Prim {
    fn remote(&self) -> RemoteOp {
        match self {
            Prim::Insert(at, text) => RemoteOp {
                at: *at as u32,
                delete: 0,
                insert: Arc::clone(text),
            },
            Prim::Delete(at, n) => RemoteOp {
                at: *at as u32,
                delete: *n as u32,
                insert: Arc::from(""),
            },
        }
    }

    pub fn apply(&self, text: &mut String) -> bool {
        match self {
            Prim::Insert(at, s) if text.is_char_boundary(*at) => text.insert_str(*at, s),
            Prim::Delete(at, n)
                if at + n <= text.len()
                    && text.is_char_boundary(*at)
                    && text.is_char_boundary(at + n) =>
            {
                text.replace_range(*at..at + n, "");
            }
            _ => return false,
        }
        true
    }
}

pub fn prims(at: usize, delete: usize, insert: &str) -> Vec<Prim> {
    let mut out = Vec::with_capacity(2);
    if delete > 0 {
        out.push(Prim::Delete(at, delete));
    }
    if !insert.is_empty() {
        out.push(Prim::Insert(at, Arc::from(insert)));
    }
    out
}

fn transform(a: &Prim, b: &Prim, a_first: bool) -> (Vec<Prim>, Vec<Prim>) {
    use Prim::{Delete, Insert};
    match (a, b) {
        (Insert(p1, s1), Insert(p2, s2)) => {
            if *p1 < *p2 || (*p1 == *p2 && a_first) {
                (vec![a.clone()], vec![Insert(p2 + s1.len(), Arc::clone(s2))])
            } else {
                (vec![Insert(p1 + s2.len(), Arc::clone(s1))], vec![b.clone()])
            }
        }
        (Insert(p1, s1), Delete(p2, n2)) => {
            if p1 <= p2 {
                (vec![a.clone()], vec![Delete(p2 + s1.len(), *n2)])
            } else if *p1 >= p2 + n2 {
                (vec![Insert(p1 - n2, Arc::clone(s1))], vec![b.clone()])
            } else {
                let before = p1 - p2;
                (
                    vec![Insert(*p2, Arc::clone(s1))],
                    vec![Delete(*p2, before), Delete(p2 + s1.len(), n2 - before)],
                )
            }
        }
        (Delete(..), Insert(..)) => {
            let (b2, a2) = transform(b, a, !a_first);
            (a2, b2)
        }
        (Delete(p1, n1), Delete(p2, n2)) => (rest(*p1, *n1, *p2, *n2), rest(*p2, *n2, *p1, *n1)),
    }
}

fn rest(p1: usize, n1: usize, p2: usize, n2: usize) -> Vec<Prim> {
    if p1 + n1 <= p2 {
        return vec![Prim::Delete(p1, n1)];
    }
    if p1 >= p2 + n2 {
        return vec![Prim::Delete(p1 - n2, n1)];
    }
    let length = p2.saturating_sub(p1) + (p1 + n1).saturating_sub(p2 + n2);
    if length == 0 {
        Vec::new()
    } else {
        vec![Prim::Delete(p1.min(p2), length)]
    }
}

pub fn transform_lists(a: &[Prim], b: &[Prim], a_first: bool) -> (Vec<Prim>, Vec<Prim>) {
    match (a, b) {
        ([], _) | (_, []) => (a.to_vec(), b.to_vec()),
        ([x], [y]) => transform(x, y, a_first),
        ([x, more @ ..], _) if !more.is_empty() => {
            let (x2, b1) = transform_lists(std::slice::from_ref(x), b, a_first);
            let (more2, b2) = transform_lists(more, &b1, a_first);
            ([x2, more2].concat(), b2)
        }
        (_, [y, more @ ..]) => {
            let (a1, y2) = transform_lists(a, std::slice::from_ref(y), a_first);
            let (a2, more2) = transform_lists(&a1, more, a_first);
            (a2, [y2, more2].concat())
        }
    }
}

pub fn apply_ops(
    replica: &mut TextReplica,
    field: TextField,
    base: &str,
    ops: &[TextOp],
) -> Result<Vec<RemoteOp>, String> {
    let mut content = base.to_string();
    let mut mine: Vec<Prim> = Vec::with_capacity(ops.len() * 2);
    for op in ops {
        for p in prims(op.at as usize, op.delete as usize, &op.insert) {
            if p.apply(&mut content) {
                mine.push(p);
            }
        }
    }
    let held = replica.text(field);
    let (mine, remote) = if held == base {
        (mine, Vec::new())
    } else {
        let (at, delete, insert) = diff(base, &held);
        transform_lists(&mine, &prims(at, delete, insert), true)
    };
    for p in &mine {
        match p {
            Prim::Insert(at, s) => replica.splice(field, *at, 0, s)?,
            Prim::Delete(at, n) => replica.splice(field, *at, *n, "")?,
        }
    }
    Ok(remote.iter().map(Prim::remote).collect())
}

pub fn set_text(replica: &mut TextReplica, field: TextField, value: &str) -> Result<(), String> {
    let held = replica.text(field);
    let (at, delete, insert) = diff(&held, value);
    if delete == 0 && insert.is_empty() {
        return Ok(());
    }
    replica.splice(field, at, delete, insert)
}

pub fn marks(
    replica: &TextReplica,
    field: TextField,
    cursors: &[CollabCursor],
) -> Vec<RemoteCursor> {
    let byte = |cursor: &str| {
        replica
            .cursor_byte(field, cursor)
            .and_then(|b| u32::try_from(b).ok())
    };
    cursors
        .iter()
        .filter(|c| c.property == field.name())
        .filter_map(|c| {
            let focus = byte(&c.focus)?;
            let anchor = if c.anchor == c.focus {
                focus
            } else {
                byte(&c.anchor).unwrap_or(focus)
            };
            let name = c.person.as_deref().or(c.organ.as_deref()).unwrap_or("");
            Some(RemoteCursor {
                session: Arc::from(c.session.as_str()),
                name: Arc::from(name),
                anchor,
                focus,
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Waiter {
    Session {
        record: RecordId,
        field: FieldId,
        through: u64,
    },
    Mutation {
        id: MutationId,
        warnings: Vec<Arc<str>>,
    },
}

#[derive(Debug)]
pub struct Doc {
    pub record: RecordId,
    pub uid: Arc<str>,
    pub replica: Option<TextReplica>,
    pub held: HashMap<FieldId, String>,
    pub applied: HashMap<FieldId, u64>,
    pub waiting: Vec<Waiter>,
    pub in_flight: usize,
    pub used: u64,
    pub cursors: Vec<CollabCursor>,
    pub marked: HashMap<FieldId, Arc<[RemoteCursor]>>,
}

impl Doc {
    pub fn new(record: RecordId, uid: Arc<str>, replica: TextReplica) -> Doc {
        Doc {
            record,
            uid,
            replica: Some(replica),
            held: HashMap::new(),
            applied: HashMap::new(),
            waiting: Vec::new(),
            in_flight: 0,
            used: 0,
            cursors: Vec::new(),
            marked: HashMap::new(),
        }
    }

    pub fn remark(&mut self) -> Vec<(FieldId, Arc<[RemoteCursor]>)> {
        let mut out = Vec::new();
        if self.cursors.is_empty() && self.marked.is_empty() {
            return out;
        }
        for field in [fields::HEAD, fields::BODY] {
            let now = match (&self.replica, text_field(field)) {
                (Some(replica), Some(tf)) if !self.cursors.is_empty() => {
                    marks(replica, tf, &self.cursors)
                }
                _ => Vec::new(),
            };
            let before: &[RemoteCursor] = self.marked.get(&field).map_or(&[], |m| &m[..]);
            if now.as_slice() == before {
                continue;
            }
            let now: Arc<[RemoteCursor]> = Arc::from(now);
            if now.is_empty() {
                self.marked.remove(&field);
            } else {
                self.marked.insert(field, Arc::clone(&now));
            }
            out.push((field, now));
        }
        out
    }

    pub fn wait(&mut self, waiter: Waiter) {
        if let Waiter::Session { record, field, through } = &waiter
            && let Some(Waiter::Session { through: t, .. }) = self.waiting.iter_mut().find(|w| matches!(w, Waiter::Session { record: r, field: f, .. } if r == record && f == field))
        {
            *t = (*t).max(*through);
            return;
        }
        self.waiting.push(waiter);
    }

    pub fn base(&self, field: FieldId, seen: Option<&str>) -> String {
        if let Some(text) = self.held.get(&field) {
            return text.clone();
        }
        match (seen, &self.replica, text_field(field)) {
            (Some(s), _, _) => s.to_string(),
            (None, Some(r), Some(f)) => r.text(f),
            _ => String::new(),
        }
    }

    pub fn merge(&mut self, update_base64: &str) -> Result<Vec<(FieldId, Vec<RemoteOp>)>, String> {
        let Some(replica) = self.replica.as_mut() else {
            return Ok(Vec::new());
        };
        replica.import(update_base64)?;
        Ok(self.follow())
    }

    pub fn follow(&mut self) -> Vec<(FieldId, Vec<RemoteOp>)> {
        let Some(replica) = self.replica.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (field, text) in self.held.iter_mut() {
            let Some(f) = text_field(*field) else {
                continue;
            };
            let now = replica.text(f);
            if now != *text {
                let (at, delete, insert) = diff(text, &now);
                out.push((
                    *field,
                    prims(at, delete, insert).iter().map(Prim::remote).collect(),
                ));
                *text = now;
            }
        }
        out.sort_by_key(|(f, _)| *f);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply_all(text: &str, ops: &[Prim]) -> String {
        let mut t = text.to_string();
        for op in ops {
            assert!(op.apply(&mut t), "{op:?} fits {t:?}");
        }
        t
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        fn below(&mut self, n: usize) -> usize {
            if n == 0 {
                0
            } else {
                (self.next() % n as u64) as usize
            }
        }
    }

    fn edits(rng: &mut Rng, text: &str, count: usize) -> Vec<Prim> {
        let words = ["a", "é", "☕", "xy", " ", "zz"];
        let mut t = text.to_string();
        let mut out = Vec::new();
        for _ in 0..count {
            let bounds: Vec<usize> = t
                .char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(t.len()))
                .collect();
            let at = bounds[rng.below(bounds.len())];
            let op = if rng.below(2) == 0 || t.is_empty() {
                Prim::Insert(at, Arc::from(words[rng.below(words.len())]))
            } else {
                let ends: Vec<usize> = bounds.iter().copied().filter(|e| *e > at).collect();
                if ends.is_empty() {
                    Prim::Insert(at, Arc::from("q"))
                } else {
                    let end = ends[rng.below(ends.len().min(4))];
                    Prim::Delete(at, end - at)
                }
            };
            assert!(op.apply(&mut t));
            out.push(op);
        }
        out
    }

    #[test]
    fn rebased_edits_converge() {
        let mut rng = Rng(7);
        for round in 0..3000 {
            let n = 1 + rng.below(6);
            let base: String = edits(&mut rng, "", n)
                .iter()
                .fold(String::new(), |mut t, op| {
                    op.apply(&mut t);
                    t
                });
            let (na, nb) = (rng.below(4), rng.below(4));
            let a = edits(&mut rng, &base, na);
            let b = edits(&mut rng, &base, nb);
            for a_first in [true, false] {
                let (a2, b2) = transform_lists(&a, &b, a_first);
                let left = apply_all(&apply_all(&base, &a), &b2);
                let right = apply_all(&apply_all(&base, &b), &a2);
                assert_eq!(
                    left, right,
                    "round {round}: base {base:?}, a {a:?}, b {b:?}"
                );
            }
        }
    }

    #[test]
    fn concurrent_insertions_keep_both_and_deletions_do_not_take_new_text() {
        let a = prims(3, 0, "X");
        let b = prims(1, 4, "");
        let (a2, b2) = transform_lists(&a, &b, true);
        assert_eq!(apply_all(&apply_all("abcdef", &a), &b2), "aXf");
        assert_eq!(apply_all(&apply_all("abcdef", &b), &a2), "aXf");
        let (a2, b2) = transform_lists(&prims(2, 0, "1"), &prims(2, 0, "2"), true);
        assert_eq!(apply_all(&apply_all("ab", &prims(2, 0, "1")), &b2), "ab12");
        assert_eq!(apply_all(&apply_all("ab", &prims(2, 0, "2")), &a2), "ab12");
    }
}
