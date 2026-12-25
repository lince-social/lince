use crate::bus::RemoteOp;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prim {
    Insert(usize, Arc<str>),
    Delete(usize, usize),
}

impl Prim {
    pub fn remote(&self) -> RemoteOp {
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
