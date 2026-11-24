//! Property tests of the reactive core (`02b` §4.6: "random graphs, random writes, assert each
//! computation ran ≤ 1 per flush and saw consistent inputs; assert zero live slots after
//! disposing the root"; `05x`: tested without a GPU, the Stage or the backend).

use lince_content::reactive::{Boundary, CompId, EventName, Host, LiveCounts, Memo, Rt, RtExt, ScopeId, Signal};
use proptest::prelude::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

// ── a world that is only the runtime ─────────────────────────────────────────────────────────

struct W {
    rt: Rt<W>,
    released: Vec<u32>,
}

impl Host for W {
    fn rt(&mut self) -> &mut Rt<W> {
        &mut self.rt
    }
    fn rt_ref(&self) -> &Rt<W> {
        &self.rt
    }
    fn release_node(&mut self, n: u32) {
        self.released.push(n);
    }
}

fn world() -> W {
    W { rt: Rt::new(), released: Vec::new() }
}

// ── 1. random graphs, random writes ──────────────────────────────────────────────────────────

/// A computation of the random graph: reads `deps` (indices into the node list), combines
/// them with `op`; an effect may also write output signal `writes`.
#[derive(Clone, Debug)]
struct CompSpec {
    memo: bool,
    deps: Vec<usize>,
    op: u8,
    writes: Option<usize>,
}

#[derive(Clone, Debug)]
struct GraphSpec {
    inputs: usize,
    comps: Vec<CompSpec>,
    batches: Vec<Vec<(usize, i64)>>,
}

/// Nodes are numbered: inputs first, then one output signal per effect that writes, then the
/// computations in order. A computation reads only earlier inputs, earlier memos, and outputs
/// written by earlier effects, so the graph has no cycle.
fn graph_spec() -> impl Strategy<Value = GraphSpec> {
    (1usize..6, 1usize..14).prop_flat_map(|(inputs, n)| {
        let comps = proptest::collection::vec((any::<bool>(), proptest::collection::vec(any::<prop::sample::Index>(), 1..4), 0u8..4, any::<bool>()), n);
        let batches = proptest::collection::vec(proptest::collection::vec((0..inputs, -5i64..5), 1..4), 1..8);
        (Just(inputs), comps, batches).prop_map(|(inputs, raw, batches)| {
            let mut comps: Vec<CompSpec> = Vec::new();
            let mut outputs = 0usize;
            for (k, (memo, deps, op, write)) in raw.into_iter().enumerate() {
                // Readable so far: inputs, outputs of earlier effects, earlier memos.
                let mut readable: Vec<Node> = (0..inputs).map(Node::Input).collect();
                readable.extend((0..outputs).map(Node::Output));
                readable.extend((0..k).filter(|&j| comps[j].memo).map(Node::Comp));
                let deps: Vec<usize> = deps.iter().map(|i| encode(*i.get(&readable), inputs)).collect();
                let writes = if !memo && write {
                    outputs += 1;
                    Some(outputs - 1)
                } else {
                    None
                };
                comps.push(CompSpec { memo, deps, op, writes });
            }
            GraphSpec { inputs, comps, batches }
        })
    })
}

#[derive(Clone, Copy, Debug)]
enum Node {
    Input(usize),
    Output(usize),
    Comp(usize),
}

/// Inputs are `0..inputs`, outputs `1000 + i`, computations `2000 + k`.
fn encode(n: Node, _inputs: usize) -> usize {
    match n {
        Node::Input(i) => i,
        Node::Output(i) => 1000 + i,
        Node::Comp(k) => 2000 + k,
    }
}

fn combine(op: u8, vals: &[i64]) -> i64 {
    match op {
        0 => vals.iter().fold(0i64, |a, v| a.wrapping_add(*v)),
        1 => vals.iter().fold(1i64, |a, v| a.wrapping_mul(v.rem_euclid(5) + 1)) % 97,
        2 => vals.iter().copied().max().unwrap_or(0),
        // Cut-off prone: many inputs map to the same value.
        _ => vals.iter().fold(0i64, |a, v| a.wrapping_add(*v)).rem_euclid(3),
    }
}

struct Graph {
    inputs: Vec<Signal<i64>>,
    outputs: Vec<Signal<i64>>,
    memos: HashMap<usize, Memo<i64>>,
    spec: Rc<GraphSpec>,
}

/// The value of node `n` computed from the committed signal values, without tracking: what any
/// read during a turn must return (consistency, C2).
fn eval(w: &W, g: &Graph, n: usize) -> i64 {
    if n < 1000 {
        w.peek(g.inputs[n]).unwrap()
    } else if n < 2000 {
        w.peek(g.outputs[n - 1000]).unwrap()
    } else {
        let c = &g.spec.comps[n - 2000];
        let vals: Vec<i64> = c.deps.iter().map(|&d| eval(w, g, d)).collect();
        combine(c.op, &vals)
    }
}

fn read_node(w: &mut W, g: &Graph, n: usize) -> i64 {
    if n < 1000 {
        w.get(g.inputs[n])
    } else if n < 2000 {
        w.get(g.outputs[n - 1000])
    } else {
        w.read(g.memos[&n])
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, ..ProptestConfig::default() })]

    #[test]
    fn each_computation_runs_at_most_once_per_turn_and_sees_consistent_values(spec in graph_spec()) {
        let mut w = world();
        let spec = Rc::new(spec);
        let inputs: Vec<Signal<i64>> = (0..spec.inputs).map(|i| w.signal(i as i64)).collect();
        let n_out = spec.comps.iter().filter(|c| c.writes.is_some()).count();
        let outputs: Vec<Signal<i64>> = (0..n_out).map(|_| w.signal(0i64)).collect();
        let graph = Rc::new(RefCell::new(Graph { inputs, outputs, memos: HashMap::new(), spec: spec.clone() }));
        let runs: Rc<RefCell<HashSet<(CompId, u64)>>> = Rc::default();
        let twice: Rc<RefCell<u32>> = Rc::default();
        {
            let (runs, twice) = (runs.clone(), twice.clone());
            w.rt.on_run = Some(Box::new(move |c, turn| {
                if !runs.borrow_mut().insert((c, turn)) {
                    *twice.borrow_mut() += 1;
                }
            }));
        }
        let inconsistent: Rc<RefCell<Vec<String>>> = Rc::default();
        // Last inputs each effect saw, to check that nothing is left stale at rest.
        let seen: Rc<RefCell<HashMap<usize, Vec<i64>>>> = Rc::default();
        for (k, c) in spec.comps.iter().enumerate() {
            let node = 2000 + k;
            let (g, bad, seen) = (graph.clone(), inconsistent.clone(), seen.clone());
            let deps = c.deps.clone();
            let op = c.op;
            if c.memo {
                let m = w.memo(move |w| {
                    let g2 = g.clone();
                    let vals: Vec<i64> = deps.iter().map(|&d| {
                        let v = read_node(w, &g2.borrow(), d);
                        let e = eval(w, &g2.borrow(), d);
                        if v != e { bad.borrow_mut().push(format!("memo {node} read {d}: {v} != {e}")); }
                        v
                    }).collect();
                    combine(op, &vals)
                });
                graph.borrow_mut().memos.insert(node, m);
            } else {
                let writes = c.writes;
                let out_index = writes.map(|o| graph.borrow().outputs[o]);
                w.effect(move |w| {
                    let g2 = g.clone();
                    let vals: Vec<i64> = deps.iter().map(|&d| {
                        let v = read_node(w, &g2.borrow(), d);
                        let e = eval(w, &g2.borrow(), d);
                        if v != e { bad.borrow_mut().push(format!("effect {node} read {d}: {v} != {e}")); }
                        v
                    }).collect();
                    seen.borrow_mut().insert(node, vals.clone());
                    if let Some(out) = out_index {
                        w.set(out, combine(op, &vals));
                    }
                });
            }
        }
        w.flush();
        for batch in &spec.batches {
            for &(i, v) in batch {
                let s = graph.borrow().inputs[i];
                w.set(s, v);
            }
            w.flush();
            prop_assert_eq!(w.rt.stats.double_runs, 0);
            prop_assert_eq!(w.rt.stats.rounds_overflowed, 0, "an acyclic graph settles");
            // At rest, every effect saw the current values of what it reads.
            for (k, c) in spec.comps.iter().enumerate() {
                if c.memo { continue; }
                let expect: Vec<i64> = c.deps.iter().map(|&d| eval(&w, &graph.borrow(), d)).collect();
                let got = seen.borrow().get(&(2000 + k)).cloned();
                prop_assert_eq!(got, Some(expect), "effect {} is stale", k);
            }
        }
        prop_assert_eq!(*twice.borrow(), 0, "a computation ran twice in one turn");
        prop_assert!(inconsistent.borrow().is_empty(), "{:?}", inconsistent.borrow());
    }
}

// ── 2. random scope trees, dispose the root ─────────────────────────────────────────────────

#[derive(Clone, Debug)]
enum Op {
    /// A child scope of scope `parent` (index into the scopes made so far).
    Scope(prop::sample::Index),
    Signal(prop::sample::Index),
    /// An effect in a scope, reading signals of that scope or its ancestors.
    Effect(prop::sample::Index, Vec<prop::sample::Index>),
    Memo(prop::sample::Index, Vec<prop::sample::Index>),
    Node(prop::sample::Index),
    Cleanup(prop::sample::Index),
    Listener(prop::sample::Index, bool),
    Boundary(prop::sample::Index),
    Emit(prop::sample::Index),
    Write(prop::sample::Index, i64),
    /// Dispose a scope other than the root.
    Dispose(prop::sample::Index),
    Flush,
}

fn op() -> impl Strategy<Value = Op> {
    let idx = any::<prop::sample::Index>;
    prop_oneof![
        3 => idx().prop_map(Op::Scope),
        3 => idx().prop_map(Op::Signal),
        3 => (idx(), proptest::collection::vec(idx(), 0..3)).prop_map(|(a, b)| Op::Effect(a, b)),
        2 => (idx(), proptest::collection::vec(idx(), 0..3)).prop_map(|(a, b)| Op::Memo(a, b)),
        2 => idx().prop_map(Op::Node),
        2 => idx().prop_map(Op::Cleanup),
        2 => (idx(), any::<bool>()).prop_map(|(a, b)| Op::Listener(a, b)),
        1 => idx().prop_map(Op::Boundary),
        2 => idx().prop_map(Op::Emit),
        3 => (idx(), -3i64..3).prop_map(|(a, b)| Op::Write(a, b)),
        1 => idx().prop_map(Op::Dispose),
        2 => Just(Op::Flush),
    ]
}

struct Tree {
    scopes: Vec<ScopeId>,
    parent: Vec<Option<usize>>,
    alive: Vec<bool>,
    /// Signals per scope.
    signals: Vec<Vec<Signal<i64>>>,
}

impl Tree {
    /// Signals readable from scope `s`: its own and its ancestors', if still alive.
    fn readable(&self, s: usize) -> Vec<Signal<i64>> {
        let mut out = Vec::new();
        let mut cur = Some(s);
        while let Some(c) = cur {
            out.extend(self.signals[c].iter().copied());
            cur = self.parent[c];
        }
        out
    }

    fn mark_dead(&mut self, s: usize) {
        self.alive[s] = false;
        for c in 0..self.scopes.len() {
            if self.parent[c] == Some(s) && self.alive[c] {
                self.mark_dead(c);
            }
        }
    }

    fn live_scope(&self, i: &prop::sample::Index) -> Option<usize> {
        let live: Vec<usize> = (0..self.scopes.len()).filter(|&s| self.alive[s]).collect();
        if live.is_empty() { None } else { Some(live[i.index(live.len())]) }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, ..ProptestConfig::default() })]

    #[test]
    fn nothing_survives_disposing_the_root(ops in proptest::collection::vec(op(), 1..80)) {
        let mut w = world();
        let root = w.rt.root();
        let ping: EventName = w.rt().event_name("ping");
        let mut t = Tree { scopes: vec![root], parent: vec![None], alive: vec![true], signals: vec![Vec::new()] };
        let mut nodes = 0u32;
        let cleanups_made = Rc::new(RefCell::new(0u32));
        let cleanups_run = Rc::new(RefCell::new(0u32));
        let heard = Rc::new(RefCell::new(0u32));
        for o in &ops {
            match o {
                Op::Scope(p) => {
                    let Some(p) = t.live_scope(p) else { continue };
                    let s = w.new_scope_in(t.scopes[p]);
                    t.scopes.push(s); t.parent.push(Some(p)); t.alive.push(true); t.signals.push(Vec::new());
                }
                Op::Signal(s) => {
                    let Some(s) = t.live_scope(s) else { continue };
                    let sig = w.within(t.scopes[s], |w| w.signal(0i64));
                    t.signals[s].push(sig);
                }
                Op::Effect(s, reads) | Op::Memo(s, reads) => {
                    let Some(s) = t.live_scope(s) else { continue };
                    let readable = t.readable(s);
                    let picked: Vec<Signal<i64>> = if readable.is_empty() { Vec::new() } else { reads.iter().map(|i| readable[i.index(readable.len())]).collect() };
                    let is_memo = matches!(o, Op::Memo(..));
                    w.within(t.scopes[s], |w| {
                        if is_memo {
                            let m = w.memo(move |w| picked.iter().map(|p| w.get(*p)).sum::<i64>());
                            // Something reads the memo, so it is part of the graph.
                            w.effect(move |w| { let _ = w.read(m); });
                        } else {
                            w.effect(move |w| {
                                let total: i64 = picked.iter().map(|p| w.get(*p)).sum();
                                // Effects create things in their own scope; those go on re-run.
                                if total % 2 == 0 { let _ = w.signal(total); }
                            });
                        }
                    });
                }
                Op::Node(s) => {
                    let Some(s) = t.live_scope(s) else { continue };
                    nodes += 1;
                    w.own_node_in(t.scopes[s], nodes);
                }
                Op::Cleanup(s) => {
                    let Some(s) = t.live_scope(s) else { continue };
                    *cleanups_made.borrow_mut() += 1;
                    let run = cleanups_run.clone();
                    w.within(t.scopes[s], |w| w.on_cleanup(move |_| *run.borrow_mut() += 1));
                }
                Op::Listener(s, emits) => {
                    let Some(s) = t.live_scope(s) else { continue };
                    let (h, emits, scope) = (heard.clone(), *emits, t.scopes[s]);
                    w.within(scope, |w| { w.listen(ping, move |w, _| { *h.borrow_mut() += 1; if emits { w.emit(scope, ping, Rc::new(())); } }); });
                }
                Op::Boundary(s) => {
                    let Some(s) = t.live_scope(s) else { continue };
                    if s != 0 { w.set_boundary(t.scopes[s], Some(Boundary::All)); }
                }
                Op::Emit(s) => {
                    let Some(s) = t.live_scope(s) else { continue };
                    w.emit(t.scopes[s], ping, Rc::new(()));
                }
                Op::Write(s, v) => {
                    let Some(s) = t.live_scope(s) else { continue };
                    let readable = t.readable(s);
                    if let Some(sig) = readable.first() { w.set(*sig, *v); }
                }
                Op::Dispose(s) => {
                    let Some(s) = t.live_scope(s) else { continue };
                    if s == 0 { continue; }
                    w.dispose(t.scopes[s]);
                    t.mark_dead(s);
                }
                Op::Flush => { w.flush(); }
            }
        }
        w.flush();
        prop_assert_eq!(w.rt.stats.double_runs, 0);
        w.dispose(root);
        prop_assert_eq!(w.rt.live(), LiveCounts::default(), "live slots after disposing the root");
        prop_assert_eq!(*cleanups_run.borrow(), *cleanups_made.borrow(), "every clean-up ran once");
        let mut released = w.released.clone();
        released.sort_unstable();
        prop_assert_eq!(released, (1..=nodes).collect::<Vec<_>>(), "every row released once");
    }
}
