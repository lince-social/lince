use crate::bus::{MutationId, Progress, RecordId, Reply, Request};
use crate::reactive::{RtExt, ScopeId, SignalId};
use crate::world::World;
use lince_wire::ItemId;
use rustc_hash::FxHashMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum RunState {
    Running(Progress),
    Stopping(Progress),
    Done(Option<Reply>),
    Failed(Arc<str>),
    Stopped(Option<Reply>),
}

impl RunState {
    pub fn running(&self) -> bool {
        matches!(self, RunState::Running(_) | RunState::Stopping(_))
    }

    pub fn progress(&self) -> Option<&Progress> {
        match self {
            RunState::Running(p) | RunState::Stopping(p) => Some(p),
            _ => None,
        }
    }

    pub fn reply(&self) -> Option<&Reply> {
        match self {
            RunState::Done(r) | RunState::Stopped(r) => r.as_ref(),
            _ => None,
        }
    }
}

pub type RunEndFn = Box<dyn FnOnce(&mut World, &RunState)>;

struct Entry {
    state: RunState,
    owner: Option<ItemId>,
    signal: Option<(ScopeId, SignalId)>,
    stop_sent: bool,
    ended: Option<u64>,
    on_end: Vec<RunEndFn>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunStats {
    pub started: u64,
    pub progress: u64,
    pub stops: u64,
    pub ended: u64,
    pub dropped: u64,
}

#[derive(Default)]
pub struct Runs {
    map: FxHashMap<MutationId, Entry>,
    graveyard: Vec<ScopeId>,
    pub stats: RunStats,
}

impl std::fmt::Debug for Runs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runs")
            .field("runs", &self.map.len())
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl Runs {
    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn under_way(&self) -> usize {
        self.map.values().filter(|e| e.state.running()).count()
    }

    pub fn knows(&self, id: MutationId) -> bool {
        self.map.contains_key(&id)
    }
}

const KEEP_TURNS: u64 = 64;

impl World {
    pub fn run(
        &mut self,
        owner: Option<ItemId>,
        record: Option<RecordId>,
        spec: &str,
    ) -> MutationId {
        let id = self.store.take_id();
        self.store.runs.map.insert(
            id,
            Entry {
                state: RunState::Running(Progress::default()),
                owner,
                signal: None,
                stop_sent: false,
                ended: None,
                on_end: Vec::new(),
            },
        );
        self.store.runs.stats.started += 1;
        self.queue_request(
            owner,
            Request::Run {
                id,
                record,
                spec: Arc::from(spec),
            },
        );
        id
    }

    pub fn run_state(&mut self, id: MutationId) -> Option<RunState> {
        let made = self.store.runs.map.get(&id)?.signal;
        let sig = match made {
            Some((_, s)) => s,
            None => {
                let parent = self.store_scope();
                let scope = self.new_scope_in(parent);
                let s = self.within(scope, |w| w.signal(())).id;
                if let Some(e) = self.store.runs.map.get_mut(&id) {
                    e.signal = Some((scope, s));
                }
                s
            }
        };
        self.track_signal(sig);
        self.store.runs.map.get(&id).map(|e| e.state.clone())
    }

    pub fn stop(&mut self, id: MutationId) {
        let Some(e) = self.store.runs.map.get_mut(&id) else {
            return;
        };
        let RunState::Running(p) = &mut e.state else {
            return;
        };
        let p = std::mem::take(p);
        e.state = RunState::Stopping(p);
        let sig = e.signal.map(|s| s.1);
        if !e.stop_sent {
            e.stop_sent = true;
            self.store.out.push(Request::Stop { id });
        }
        self.store.runs.stats.stops += 1;
        if let Some(s) = sig {
            self.notify(s);
        }
    }

    pub fn forget_run(&mut self, id: MutationId) {
        let Some(e) = self.store.runs.map.remove(&id) else {
            return;
        };
        if e.state.running() && !e.stop_sent {
            self.store.out.push(Request::Stop { id });
            self.store.runs.stats.stops += 1;
        }
        if let Some((scope, sig)) = e.signal {
            self.notify(sig);
            self.store.runs.graveyard.push(scope);
        }
    }

    pub fn on_run_end(&mut self, id: MutationId, f: impl FnOnce(&mut World, &RunState) + 'static) {
        let Some(e) = self.store.runs.map.get_mut(&id) else {
            return;
        };
        if e.state.running() {
            e.on_end.push(Box::new(f));
        } else {
            let state = e.state.clone();
            f(self, &state);
        }
    }

    pub(crate) fn run_progress(&mut self, id: MutationId, progress: &Progress) {
        let runs = &mut self.store.runs;
        let Some(e) = runs.map.get_mut(&id) else {
            runs.stats.dropped += 1;
            return;
        };
        match &mut e.state {
            RunState::Running(p) | RunState::Stopping(p) => *p = progress.clone(),
            _ => {
                runs.stats.dropped += 1;
                return;
            }
        }
        runs.stats.progress += 1;
        if let Some((_, s)) = e.signal {
            self.notify(s);
        }
    }

    pub(crate) fn run_ended(&mut self, id: MutationId, state: RunState) -> bool {
        let turn = self.store.turn;
        let runs = &mut self.store.runs;
        let Some(e) = runs.map.get_mut(&id) else {
            return false;
        };
        if !e.state.running() {
            runs.stats.dropped += 1;
            return true;
        }
        e.state = state;
        e.ended = Some(turn);
        runs.stats.ended += 1;
        let sig = e.signal.map(|s| s.1);
        let on_end = std::mem::take(&mut e.on_end);
        if let Some(s) = sig {
            self.notify(s);
        }
        if !on_end.is_empty() {
            let state = self.store.runs.map.get(&id).map(|e| e.state.clone());
            if let Some(state) = state {
                for f in on_end {
                    f(self, &state);
                }
            }
        }
        true
    }

    pub(crate) fn runs_owner_removed(&mut self, item: ItemId) {
        if self.store.runs.map.is_empty() {
            return;
        }
        let mut owned: Vec<MutationId> = self
            .store
            .runs
            .map
            .iter()
            .filter(|(_, e)| e.owner == Some(item))
            .map(|(id, _)| *id)
            .collect();
        owned.sort_unstable();
        for id in owned {
            self.forget_run(id);
        }
    }

    pub(crate) fn prune_runs(&mut self, turn: u64) {
        for scope in std::mem::take(&mut self.store.runs.graveyard) {
            if self.rt.scope_alive(scope) {
                self.dispose(scope);
            }
        }
        if self.store.runs.map.is_empty() {
            return;
        }
        let mut old: Vec<MutationId> = self
            .store
            .runs
            .map
            .iter()
            .filter(|(_, e)| {
                e.owner.is_none() && e.ended.is_some_and(|t| turn.saturating_sub(t) > KEEP_TURNS)
            })
            .map(|(id, _)| *id)
            .collect();
        old.sort_unstable();
        for id in old {
            self.forget_run(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{Body, Envelope, MutationOk, Receipt};
    use crate::store::ReceiptState;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Debug, PartialEq)]
    struct Report {
        cases: u32,
    }

    fn env(body: Body) -> Envelope {
        Envelope { stamp: 1, body }
    }

    fn stops(w: &World) -> Vec<MutationId> {
        w.store
            .out
            .iter()
            .filter_map(|r| {
                if let Request::Stop { id } = r {
                    Some(*id)
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn a_run_reports_progress_stops_at_once_and_ends_with_its_reply() {
        let mut w = crate::world::tests::world();
        let a = w.run(None, Some(7), r#"{"life":"simulate"}"#);
        let b = w.run(None, None, r#"{"life":"preview"}"#);
        assert!(
            matches!(w.store.out.first(), Some(Request::Run { id, record: Some(7), spec }) if *id == a && spec.contains("simulate"))
        );
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (s, s2) = (seen.clone(), Rc::new(RefCell::new(0u32)));
        w.effect(move |w| {
            let st = w.run_state(a);
            s.borrow_mut().push(st);
        });
        let other = s2.clone();
        w.effect(move |w| {
            let _ = w.run_state(b);
            *other.borrow_mut() += 1;
        });
        assert_eq!(
            seen.borrow().last().cloned().flatten(),
            Some(RunState::Running(Progress::default()))
        );
        for done in [10, 20, 30] {
            w.apply_envelope(&env(Body::Progress {
                id: a,
                progress: Progress {
                    done,
                    total: 100,
                    note: Some("best so far: 3 days".into()),
                    partial: None,
                },
            }));
        }
        let runs0 = seen.borrow().len();
        w.flush();
        assert_eq!(seen.borrow().len(), runs0 + 1);
        assert_eq!(*s2.borrow(), 1, "only this run's readers");
        let shown = seen.borrow().last().cloned().flatten().unwrap();
        assert_eq!(
            shown.progress().map(|p| (p.done, p.fraction())),
            Some((30, Some(0.3)))
        );
        w.stop(a);
        w.stop(a);
        w.flush();
        assert!(
            matches!(seen.borrow().last().cloned().flatten(), Some(RunState::Stopping(p)) if p.done == 30)
        );
        assert_eq!(stops(&w), vec![a]);
        let ended = Rc::new(RefCell::new(0u32));
        let e2 = ended.clone();
        w.on_run_end(a, move |_, st| {
            assert!(matches!(st, RunState::Stopped(Some(r)) if r.get::<Report>() == Some(&Report { cases: 30 })));
            *e2.borrow_mut() += 1;
        });
        w.apply_envelope(&env(Body::Receipt(Receipt::Stopped {
            id: a,
            partial: Some(Reply::new(Report { cases: 30 })),
        })));
        w.apply_envelope(&env(Body::Receipt(Receipt::Done {
            id: a,
            result: Ok(None),
        })));
        w.flush();
        assert_eq!(*ended.borrow(), 1);
        assert!(matches!(
            seen.borrow().last().cloned().flatten(),
            Some(RunState::Stopped(Some(_)))
        ));
        assert_eq!(w.store.runs.stats.dropped, 1, "the second end");
        w.apply_envelope(&env(Body::Receipt(Receipt::Done {
            id: b,
            result: Ok(Some(Reply::new(Report { cases: 4 }))),
        })));
        w.apply_envelope(&env(Body::Progress {
            id: b,
            progress: Progress::default(),
        }));
        let st = w.run_state(b).unwrap();
        assert_eq!(
            st.reply().and_then(|r| r.get::<Report>()),
            Some(&Report { cases: 4 })
        );
        assert_eq!(
            st.reply().and_then(|r| r.get::<u32>()),
            None,
            "another type is not it"
        );
        assert_eq!(w.store.runs.stats.dropped, 2);
        let c = w.run(None, None, "nonsense");
        w.apply_envelope(&env(Body::Receipt(Receipt::Mutation {
            id: c,
            result: Err("this run is not one the Program knows".into()),
        })));
        assert_eq!(
            w.run_state(c),
            Some(RunState::Failed(
                "this run is not one the Program knows".into()
            ))
        );
        assert_eq!(
            w.store.receipt_states_len(),
            0,
            "a run makes no receipt state"
        );
    }

    #[test]
    fn forgotten_and_removed_runs_stop_and_their_answers_are_dropped() {
        let mut w = crate::world::tests::world();
        let old = w.run(None, None, "preview 1");
        let seen = Rc::new(RefCell::new(Vec::new()));
        let s = seen.clone();
        w.effect(move |w| {
            let st = w.run_state(old);
            s.borrow_mut().push(st);
        });
        w.forget_run(old);
        let new = w.run(None, None, "preview 2");
        w.flush();
        assert_eq!(
            seen.borrow().last().cloned(),
            Some(None),
            "its readers find nothing"
        );
        assert_eq!(stops(&w), vec![old]);
        w.apply_envelope(&env(Body::Receipt(Receipt::Done {
            id: old,
            result: Ok(Some(Reply::new(1u32))),
        })));
        assert_eq!(w.store.runs.stats.dropped, 1);
        assert_eq!(w.run_state(old), None);
        assert!(w.run_state(new).is_some_and(|s| s.running()));
        let live = w.rt.live().signals;
        w.prune_receipts(1);
        assert_eq!(w.rt.live().signals, live - 1);
        w.add_item(
            5,
            "component",
            Rc::new(|w: &mut World, _, root| {
                w.node(
                    root,
                    crate::rows::NodeKind::Box,
                    Default::default(),
                    crate::style::Visual::NONE,
                );
            }),
        );
        let owned = w.run(Some(5), None, "import");
        w.release_item(5);
        assert!(
            w.run_state(owned).is_some_and(|s| s.running()),
            "a release keeps it"
        );
        w.remove_item(5);
        assert_eq!(w.run_state(owned), None);
        assert_eq!(stops(&w), vec![old, owned]);
        w.apply_envelope(&env(Body::Receipt(Receipt::Done {
            id: new,
            result: Ok(None),
        })));
        w.prune_receipts(60);
        assert_eq!(w.run_state(new), Some(RunState::Done(None)));
        w.prune_receipts(70);
        assert_eq!(w.run_state(new), None);
        assert_eq!(
            stops(&w),
            vec![old, owned],
            "nothing to stop for an ended run"
        );
        assert!(w.store.runs.is_empty());
    }

    #[test]
    fn an_action_answers_with_data() {
        let mut w = crate::world::tests::world();
        let id = w.action(None, r#"{"life":"reading","of":"@balance"}"#);
        w.apply_envelope(&env(Body::Receipt(Receipt::MutationJournaled { id })));
        w.apply_envelope(&env(Body::Receipt(Receipt::Done {
            id,
            result: Ok(Some(Reply::new(12.5f64))),
        })));
        match w.receipt(id) {
            Some(ReceiptState::Accepted {
                reply: Some(r),
                created: None,
                ..
            }) => assert_eq!(r.get::<f64>(), Some(&12.5)),
            other => panic!("{other:?}"),
        }
        let refused = w.action(None, "{}");
        w.apply_envelope(&env(Body::Receipt(Receipt::Done {
            id: refused,
            result: Err("no".into()),
        })));
        assert_eq!(w.receipt(refused), Some(ReceiptState::Refused("no".into())));
        let plain = w.action(None, "{}");
        w.apply_envelope(&env(Body::Receipt(Receipt::Mutation {
            id: plain,
            result: Ok(MutationOk {
                record_rev: 1,
                warnings: vec![],
                created: Some(9),
            }),
        })));
        assert!(matches!(
            w.receipt(plain),
            Some(ReceiptState::Accepted {
                created: Some(9),
                reply: None,
                ..
            })
        ));
    }
}
