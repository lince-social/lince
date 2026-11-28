//! Deliver each request and its demand, acknowledgements and cancellation to one Cell.
use super::Service;
use crate::{
    adapter::{self, BusOut},
    bus::*,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

#[derive(Default, Debug)]
pub struct Pending {
    subs: HashMap<SubId, Arc<str>>,
    runs: HashMap<MutationId, Arc<str>>,
    fetches: HashMap<FetchId, Arc<str>>,
}

#[derive(Clone)]
pub struct Output {
    sink: Arc<Mutex<(Box<dyn BusOut>, u64)>>,
    pending: Arc<Mutex<Pending>>,
    pub(super) scoped: Arc<std::sync::atomic::AtomicBool>,
}

impl Output {
    pub fn new(out: impl BusOut + 'static) -> Self {
        Self {
            sink: Arc::new(Mutex::new((Box::new(out), 0))),
            pending: Default::default(),
            scoped: Default::default(),
        }
    }

    pub fn respond(&self, body: Body) {
        match &body {
            Body::Receipt(
                Receipt::Done { id, .. }
                | Receipt::Stopped { id, .. }
                | Receipt::Mutation { id, .. },
            ) => {
                self.pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .runs
                    .remove(id);
            }
            Body::Fetched { id, .. } => {
                self.pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .fetches
                    .remove(id);
            }
            _ => (),
        }
        self.deliver(body);
    }

    pub(super) fn reading(&self, id: FetchId, source: &str) -> bool {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .fetches
            .get(&id)
            .is_some_and(|s| &**s == source)
    }

    pub(super) fn finish_read(
        &self,
        id: FetchId,
        source: &str,
        result: Result<Arc<[u8]>, Arc<str>>,
    ) {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if pending.fetches.get(&id).is_some_and(|s| &**s == source) {
            pending.fetches.remove(&id);
            self.deliver(Body::Fetched { id, result });
        }
    }

    pub(super) fn retire(&self, source: &str) {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        pending.fetches.retain(|&id, s| {
            if &**s != source {
                return true;
            }
            self.deliver(Body::Fetched {
                id,
                result: Err("The sample Cell closed".into()),
            });
            false
        });
        // Keep subscription and run ownership until unsubscribe/stop. A late demand or stop must
        // still be refused by the retired Cell, never delivered to the primary adapter.
    }

    fn deliver(&self, body: Body) {
        let mut sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
        sink.1 += 1;
        let stamp = sink.1;
        sink.0.send(Envelope { stamp, body });
    }
}

impl BusOut for Output {
    fn send(&mut self, env: Envelope) {
        self.respond(env.body);
    }
    fn pump(&mut self) {
        self.sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .pump();
    }
}

pub fn refused(r: Request, reason: Arc<str>) -> Option<Body> {
    Some(match r {
        Request::Subscribe { sub, .. }
        | Request::SetDemand { sub, .. }
        | Request::Resync { sub } => Body::Closed { sub, reason },
        Request::TextOps {
            record,
            field,
            from,
            ops,
        } => Body::Receipt(Receipt::TextFailed {
            record,
            field,
            through: ops.last().map_or(from, |op| op.seq),
            reason,
        }),
        Request::Mutate { id, .. }
        | Request::Change { id, .. }
        | Request::Create { id, .. }
        | Request::Action { id, .. }
        | Request::Delete { id, .. } => Body::Receipt(Receipt::Mutation {
            id,
            result: Err(reason),
        }),
        Request::Run { id, .. } => Body::Receipt(Receipt::Done {
            id,
            result: Err(reason),
        }),
        Request::SaveFile { id, .. } => Body::Receipt(Receipt::Saved {
            id,
            outcome: SaveOutcome::Refused(reason),
        }),
        Request::Fetch { id, .. } => Body::Fetched {
            id,
            result: Err(reason),
        },
        Request::Stop { id } => Body::Receipt(Receipt::Stopped { id, partial: None }),
        _ => return None,
    })
}

impl Service {
    pub fn route(&self, owner: Option<&str>, mut r: Request) -> Option<Request> {
        use std::sync::atomic::Ordering;
        if owner.is_none() && !self.out.scoped.load(Ordering::Acquire) {
            return Some(r);
        }

        // Summary watches can mix Records from different sources as items enter or leave view.
        if let Request::Summaries { records, watch } = &r {
            let ids = self.uids.lock().unwrap_or_else(PoisonError::into_inner);
            let mut main = Vec::new();
            let mut cells = HashMap::<Arc<str>, Vec<RecordId>>::new();
            for &id in records.iter() {
                if let Some(source) = ids.source(id) {
                    if owner.is_some_and(|expected| expected != &**source) {
                        continue;
                    }
                    cells.entry(source.clone()).or_default().push(id);
                } else if owner.is_none() {
                    main.push(id);
                }
            }
            drop(ids);
            if cells.is_empty() {
                return if owner.is_none() { Some(r) } else { None };
            }
            for (source, records) in cells {
                self.send_request(
                    source,
                    Request::Summaries {
                        records: records.into(),
                        watch: *watch,
                    },
                );
            }
            return (!main.is_empty()).then(|| Request::Summaries {
                records: main.into(),
                watch: *watch,
            });
        }

        let record = match &r {
            Request::Mutate { record, .. }
            | Request::Delete { record, .. }
            | Request::Change { record, .. }
            | Request::TextOps { record, .. } => Some(*record),
            Request::Run { record, .. } | Request::Action { record, .. } => *record,
            _ => None,
        };
        let record_source = record.and_then(|id| {
            self.uids
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .source(id)
                .cloned()
        });
        if owner.is_some() && record.is_some() && owner != record_source.as_deref() {
            if let Some(body) = refused(r, "The Record belongs to another Cell".into()) {
                self.out.respond(body);
            }
            return None;
        }
        let mut book = self
            .out
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let known = match &r {
            Request::Subscribe { sub, .. }
            | Request::SetDemand { sub, .. }
            | Request::Resync { sub } => book.subs.get(sub).cloned(),
            Request::Unsubscribe { sub } => book.subs.get(sub).cloned(),
            Request::Stop { id } => book.runs.get(id).cloned(),
            Request::CancelFetch { id } => book.fetches.get(id).cloned(),
            _ => None,
        };
        if let (Some(owner), Some(actual)) = (owner, known.as_deref())
            && owner != actual
        {
            return None;
        }
        match &r {
            Request::Unsubscribe { sub } => {
                book.subs.remove(sub);
            }
            Request::CancelFetch { id } => {
                book.fetches.remove(id);
            }
            _ => (),
        }
        let Some(source) = owner.map(Arc::from).or(known).or(record_source) else {
            return Some(r);
        };
        match &mut r {
            Request::Subscribe { sub, demand, .. } => {
                book.subs.insert(*sub, source.clone());
                // An unqualified backend row key cannot identify a Record across two Cells.
                demand.keys_only = false;
            }
            Request::SetDemand { demand, .. } => demand.keys_only = false,
            Request::Run { id, .. } => {
                book.runs.insert(*id, source.clone());
            }
            Request::Fetch { id, .. } => {
                book.fetches.insert(*id, source.clone());
            }
            _ => (),
        }
        drop(book);
        self.send_request(source, r);
        None
    }

    pub fn ack(&self, sub: SubId, rev: u64, local: Option<&Arc<adapter::Acks>>) {
        let source = self
            .out
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .subs
            .get(&sub)
            .cloned();
        if let Some(source) = source {
            let _ = self.tx.send(super::Command::Ack(source, sub, rev));
        } else if let Some(local) = local {
            local.set(sub, rev);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::rows::Interner;

    #[derive(Clone, Default)]
    struct Answers(Arc<Mutex<Vec<Envelope>>>);
    impl BusOut for Answers {
        fn send(&mut self, env: Envelope) {
            self.0.lock().unwrap().push(env);
        }
        fn pump(&mut self) {}
    }
    #[test]
    fn identical_uids_and_retired_sources_never_fall_back_to_the_primary_cell() {
        let ids = Arc::new(Mutex::new(Interner::default()));
        let a: Arc<str> = "g_alpha".into();
        let b: Arc<str> = "g_beta".into();
        let local = ids.lock().unwrap().id("r_example");
        let one = Interner::in_cell(a.clone(), ids.clone()).id("r_example");
        let two = Interner::in_cell(b.clone(), ids.clone()).id("r_example");
        assert_ne!(one, two);
        assert_ne!(local, one);
        let answers = Answers::default();
        let output = Output::new(answers.clone());
        output
            .scoped
            .store(true, std::sync::atomic::Ordering::Release);
        let (service, server) = super::super::channel(Default::default(), ids, output);
        drop(server);
        for (id, owner, record) in [(1, Some(&*a), two), (2, Some(&*a), local), (3, None, one)] {
            assert!(
                service
                    .route(
                        owner,
                        Request::Run {
                            id,
                            record: Some(record),
                            spec: "example".into()
                        }
                    )
                    .is_none()
            );
        }
        assert!(matches!(
            service.route(
                None,
                Request::Run {
                    id: 4,
                    record: Some(local),
                    spec: "example".into()
                }
            ),
            Some(Request::Run { id: 4, .. })
        ));
        let answers = answers.0.lock().unwrap();
        assert_eq!(answers.len(), 3);
        for (idx, env) in answers.iter().enumerate() {
            assert!(
                matches!(&env.body,Body::Receipt(Receipt::Done{id,result:Err(_ )}) if *id==idx as u64+1)
            );
        }
    }

    #[test]
    fn late_recording_bytes_are_dropped_after_cancellation() {
        let answers = Answers::default();
        let out = Output::new(answers.clone());
        out.pending
            .lock()
            .unwrap()
            .fetches
            .insert(7, "g_alpha".into());
        out.retire("g_alpha");
        out.finish_read(7, "g_alpha", Ok(Arc::from(&b"old"[..])));
        assert!(matches!(
            &answers.0.lock().unwrap()[..],
            [Envelope {
                body: Body::Fetched {
                    id: 7,
                    result: Err(_)
                },
                ..
            }]
        ));
    }
}
