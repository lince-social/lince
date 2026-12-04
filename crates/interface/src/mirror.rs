//! A stand-in for Content's store: applies the adapter's messages exactly as Content's store
//! does (`02b` §5.2 `drain_bus`), so headless runs and tests can check them.
//!
//! **Interim** (DECISIONS.md P-05): replaced by Content's thread when it is wired.

use std::collections::{BTreeMap, HashMap};

use crate::bus::{Body, Envelope, FieldId, ListOp, Patch, RecordId, Row, RowKey, SubId, Value};

#[derive(Debug, Default)]
struct MirrorSub {
    rev: u64,
    keys: Vec<RowKey>,
    total: u32,
    records: HashMap<RowKey, RecordId>,
}

/// Every subscription's keys and the Record store, as Content would hold them.
#[derive(Debug, Default)]
pub struct Mirror {
    subs: HashMap<SubId, MirrorSub>,
    records: HashMap<RecordId, (u64, BTreeMap<FieldId, Value>)>,
    /// Deltas whose base was not the revision held: Content would ask for a resynchronisation.
    pub out_of_order: u64,
    pub applied: u64,
    pub closed: Vec<(SubId, String)>,
}

impl Mirror {
    pub fn new() -> Mirror {
        Mirror::default()
    }

    fn upsert(&mut self, row: &Row) {
        let entry = self
            .records
            .entry(row.record)
            .or_insert_with(|| (0, BTreeMap::new()));
        if row.rev < entry.0 {
            return;
        }
        entry.0 = row.rev;
        for (f, v) in &row.values {
            entry.1.insert(*f, v.clone());
        }
    }

    fn patch(&mut self, p: &Patch) {
        let entry = self
            .records
            .entry(p.record)
            .or_insert_with(|| (0, BTreeMap::new()));
        if p.rev < entry.0 {
            return;
        }
        entry.0 = p.rev;
        match &p.value {
            Value::None => entry.1.remove(&p.field),
            v => entry.1.insert(p.field, v.clone()),
        };
    }

    /// Applies one message. Returns the subscription and revision to acknowledge.
    pub fn apply(&mut self, env: &Envelope) -> Option<(SubId, u64)> {
        self.applied += 1;
        match &env.body {
            Body::Snapshot(sn) => {
                let s = self.subs.entry(sn.sub).or_default();
                s.keys = sn.keys.to_vec();
                s.rev = sn.rev;
                s.total = sn.total;
                s.records = sn.rows.iter().map(|r| (r.key, r.record)).collect();
                for row in sn.rows.iter() {
                    self.upsert(row);
                }
                Some((sn.sub, sn.rev))
            }
            Body::Delta(d) => {
                let s = self.subs.entry(d.sub).or_default();
                if d.base != s.rev {
                    self.out_of_order += 1;
                    return None;
                }
                let mut rows = Vec::new();
                for op in &d.list {
                    match op {
                        ListOp::Insert { at, key, row } => {
                            s.keys.insert((*at as usize).min(s.keys.len()), *key);
                            if let Some(r) = row {
                                s.records.insert(*key, r.record);
                                rows.push((**r).clone());
                            }
                        }
                        ListOp::Remove { at } => {
                            if (*at as usize) < s.keys.len() {
                                let k = s.keys.remove(*at as usize);
                                s.records.remove(&k);
                            }
                        }
                        ListOp::Move { from, to } => {
                            if (*from as usize) < s.keys.len() {
                                let k = s.keys.remove(*from as usize);
                                s.keys.insert((*to as usize).min(s.keys.len()), k);
                            }
                        }
                        ListOp::Splice { at, remove, insert } => {
                            let at = (*at as usize).min(s.keys.len());
                            let end = (at + *remove as usize).min(s.keys.len());
                            s.keys.splice(at..end, insert.iter().copied());
                        }
                    }
                }
                s.rev = d.rev;
                s.total = d.total;
                for row in &rows {
                    self.upsert(row);
                }
                for p in &d.patches {
                    self.patch(p);
                }
                Some((d.sub, d.rev))
            }
            Body::Closed { sub, reason } => {
                self.closed.push((*sub, reason.to_string()));
                self.subs.remove(sub);
                None
            }
            _ => None,
        }
    }

    /// The keys of a subscription.
    pub fn keys(&self, sub: SubId) -> &[RowKey] {
        self.subs.get(&sub).map_or(&[], |s| s.keys.as_slice())
    }

    /// The value of a Record's field in the store.
    pub fn value(&self, record: RecordId, field: FieldId) -> Option<&Value> {
        self.records.get(&record)?.1.get(&field)
    }

    /// Records in the store.
    #[cfg(test)]
    pub fn record_count(&self) -> usize {
        self.records.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{Delta, Snapshot};
    use smallvec::smallvec;
    use std::sync::Arc;

    fn snapshot(rev: u64) -> Envelope {
        Envelope {
            stamp: 1,
            body: Body::Snapshot(Box::new(Snapshot {
                sub: 1,
                rev,
                total: 2,
                keys: Arc::from([1u64, 2]),
                window: 0..2,
                rows: Arc::from([]),
            })),
        }
    }

    #[test]
    fn a_delta_off_the_chain_is_refused() {
        let mut m = Mirror::new();
        assert_eq!(m.apply(&snapshot(5)), Some((1, 5)));
        let off = Envelope {
            stamp: 2,
            body: Body::Delta(Box::new(Delta {
                sub: 1,
                base: 4,
                rev: 6,
                total: 1,
                list: smallvec![ListOp::Remove { at: 0 }],
                patches: smallvec![],
            })),
        };
        assert_eq!(m.apply(&off), None);
        assert_eq!(m.out_of_order, 1);
        assert_eq!(m.keys(1), &[1, 2]);
        let on = Envelope {
            stamp: 3,
            body: Body::Delta(Box::new(Delta {
                sub: 1,
                base: 5,
                rev: 6,
                total: 1,
                list: smallvec![ListOp::Move { from: 0, to: 1 }],
                patches: smallvec![],
            })),
        };
        assert_eq!(m.apply(&on), Some((1, 6)));
        assert_eq!(m.keys(1), &[2, 1]);
    }
}
