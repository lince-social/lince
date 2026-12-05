//! Memoised queries with early cutoff over versioned inputs (INC.T01, M4.R1, R0175, R0179).
//!
//! An input is a field the store holds; a query is a pure function of inputs and other queries,
//! given by a [`Rules`] value. Each memo keeps the digest of everything it read, in the order it
//! read it, and the engine keeps the reverse edges.
//!
//! - **Push dirt.** Setting an input to a value with another digest marks its readers dirty, and
//!   theirs, stopping at a memo that is dirty already. The work is the size of what the change
//!   can affect, never the size of the scene.
//! - **Pull, verify, cut off.** Asking for a dirty query brings its reads up to date one by one,
//!   in the order they were read. When every read still has the digest it had, the memo is reused
//!   without running. When one differs, the query runs; if its new value has the old digest,
//!   readers above it are reused in turn: propagation stops where a result did not change.
//! - **Recall.** A memo keeps its last few results with their reads. When the reads of an older
//!   result hold again (a value changed back), that result returns without running. Reads are
//!   checked in the order the query made them, so only reads the query itself would make are
//!   brought up to date.
//! - **Laziness.** Nothing runs until asked (M4.R5). A query nobody asks for again, such as a
//!   closed inspector's, is only marked dirty; [`Engine::release`] drops it so that an edit does
//!   not even mark it.
//!
//! Every query that runs, is reused or is recalled is logged ([`Engine::take_log`]): the list a
//! "What recomputed" view shows, and the count a test bounds.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Debug;
use std::hash::Hash;

use crate::digest::{Content, ContentHasher, Digest};

/// How many older results a memo keeps for recall.
pub const HISTORY: usize = 4;

/// The domain of the digest an absent input reads as: no value has it.
const ABSENT_DOMAIN: &str = "lince-incremental 2026-12-05 absent input";

/// The queries of one model: their inputs, their keys, their values and how each is computed.
pub trait Rules: Sized {
    /// A versioned field of the store: an entity and a field id.
    type Input: Copy + Eq + Hash + Debug;
    /// A query and its arguments.
    type Query: Copy + Eq + Hash + Debug;
    type Value: Clone + Debug + Content;

    /// Computes `query`, reading inputs and other queries only through `cx`. Must be
    /// deterministic: the same reads give the same value.
    fn compute(&self, query: Self::Query, cx: &mut Cx<'_, Self>) -> Self::Value;
}

/// What a query or an input is, as a node of the dependency graph.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Node<I, Q> {
    Input(I),
    Query(Q),
}

/// One read: what was read and the digest it had.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Read<I, Q> {
    node: Node<I, Q>,
    digest: Digest,
}

type ReadOf<R> = Read<<R as Rules>::Input, <R as Rules>::Query>;
type NodeOf<R> = Node<<R as Rules>::Input, <R as Rules>::Query>;

/// A result and the reads that made it.
struct Past<R: Rules> {
    value: R::Value,
    digest: Digest,
    reads: Vec<ReadOf<R>>,
}

struct Memo<R: Rules> {
    current: Past<R>,
    dirty: bool,
    /// Older results, newest first, at most the engine's history length.
    history: VecDeque<Past<R>>,
}

struct Slot<V> {
    value: V,
    digest: Digest,
}

/// What happened to a query that was asked for while dirty or new.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Outcome {
    /// It ran and its value changed (or it is new).
    Ran,
    /// It ran and its value kept its digest: readers above it are not run for it.
    Unchanged,
    /// Every read held: it did not run.
    Reused,
    /// The reads of an older result held: that result came back without running.
    Recalled,
}

impl Outcome {
    /// Whether the query's function ran.
    pub fn ran(self) -> bool {
        matches!(self, Outcome::Ran | Outcome::Unchanged)
    }
}

/// One line of the log.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry<Q> {
    pub query: Q,
    pub outcome: Outcome,
}

/// Counts since the last [`Engine::take_stats`].
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Stats {
    /// Queries whose function ran, [`Stats::unchanged`] included.
    pub ran: u64,
    /// Runs whose value kept its digest.
    pub unchanged: u64,
    pub reused: u64,
    pub recalled: u64,
    /// Asks answered by a clean memo.
    pub hits: u64,
    /// Memos an input change marked dirty.
    pub marked: u64,
}

/// The memo tables, the inputs they read and the reverse edges.
pub struct Engine<R: Rules> {
    inputs: HashMap<R::Input, Slot<R::Value>>,
    memos: HashMap<R::Query, Memo<R>>,
    /// For each node, the queries whose current result read it.
    readers: HashMap<NodeOf<R>, HashSet<R::Query>>,
    /// Queries being computed, innermost last: a query met again here is a cycle.
    active: Vec<R::Query>,
    log: Vec<Entry<R::Query>>,
    stats: Stats,
    history: usize,
    absent: Digest,
}

impl<R: Rules> Default for Engine<R> {
    fn default() -> Engine<R> {
        Engine::new()
    }
}

impl<R: Rules> Engine<R> {
    pub fn new() -> Engine<R> {
        Engine::with_history(HISTORY)
    }

    /// An engine whose memos keep `history` older results for recall.
    pub fn with_history(history: usize) -> Engine<R> {
        Engine {
            inputs: HashMap::new(),
            memos: HashMap::new(),
            readers: HashMap::new(),
            active: Vec::new(),
            log: Vec::new(),
            stats: Stats::default(),
            history,
            absent: ContentHasher::new(ABSENT_DOMAIN).finish(),
        }
    }

    /// Sets an input. `false`, and nothing is marked, when the value has the digest it had.
    pub fn set(&mut self, input: R::Input, value: R::Value) -> bool {
        let digest = value.digest();
        if self.input_digest(input) == digest {
            return false;
        }
        self.inputs.insert(input, Slot { value, digest });
        self.mark(Node::Input(input));
        true
    }

    /// Removes an input. `false` when it was absent.
    pub fn remove(&mut self, input: R::Input) -> bool {
        if self.inputs.remove(&input).is_none() {
            return false;
        }
        self.mark(Node::Input(input));
        true
    }

    /// An input's value as the store last set it.
    pub fn input(&self, input: R::Input) -> Option<&R::Value> {
        self.inputs.get(&input).map(|slot| &slot.value)
    }

    /// The value of `query`, computed or brought up to date as needed.
    pub fn get(&mut self, rules: &R, query: R::Query) -> R::Value {
        self.fetch(rules, query).1
    }

    /// Whether `query` has a memo, and whether it is dirty.
    pub fn state(&self, query: R::Query) -> Option<bool> {
        self.memos.get(&query).map(|memo| memo.dirty)
    }

    /// Drops the memo of a query nobody will ask for (a closed view), so that edits no longer
    /// mark it. `false`, and nothing changes, while another memo reads it.
    pub fn release(&mut self, query: R::Query) -> bool {
        if self
            .readers
            .get(&Node::Query(query))
            .is_some_and(|readers| !readers.is_empty())
        {
            return false;
        }
        let Some(memo) = self.memos.remove(&query) else {
            return false;
        };
        self.unlink(query, &memo.current.reads);
        true
    }

    /// The queries that ran, were reused or were recalled since the last call, in order.
    pub fn take_log(&mut self) -> Vec<Entry<R::Query>> {
        std::mem::take(&mut self.log)
    }

    pub fn take_stats(&mut self) -> Stats {
        std::mem::take(&mut self.stats)
    }

    /// How many queries have a memo.
    pub fn memo_count(&self) -> usize {
        self.memos.len()
    }

    fn input_digest(&self, input: R::Input) -> Digest {
        self.inputs
            .get(&input)
            .map_or(self.absent, |slot| slot.digest)
    }

    /// Marks every reader of `node` dirty, transitively, stopping at memos dirty already.
    fn mark(&mut self, node: NodeOf<R>) {
        let mut stack: Vec<R::Query> = self
            .readers
            .get(&node)
            .map(|readers| readers.iter().copied().collect())
            .unwrap_or_default();
        while let Some(query) = stack.pop() {
            let Some(memo) = self.memos.get_mut(&query) else {
                continue;
            };
            if memo.dirty {
                continue;
            }
            memo.dirty = true;
            self.stats.marked += 1;
            if let Some(readers) = self.readers.get(&Node::Query(query)) {
                stack.extend(readers.iter().copied());
            }
        }
    }

    /// Brings `query` up to date; returns its digest and value.
    fn fetch(&mut self, rules: &R, query: R::Query) -> (Digest, R::Value) {
        if let Some(memo) = self.memos.get(&query)
            && !memo.dirty
        {
            self.stats.hits += 1;
            return (memo.current.digest, memo.current.value.clone());
        }
        assert!(
            !self.active.contains(&query),
            "the query {query:?} reads itself through {:?}",
            self.active
        );
        self.active.push(query);
        let result = self.refresh(rules, query);
        self.active.pop();
        result
    }

    /// Verifies, recalls or runs a dirty or new query. Its memo is out of the table meanwhile:
    /// only a cycle could ask for it, and [`Engine::fetch`] refuses cycles.
    fn refresh(&mut self, rules: &R, query: R::Query) -> (Digest, R::Value) {
        let Some(mut memo) = self.memos.remove(&query) else {
            return self.run(rules, query, None);
        };
        if self.reads_hold(rules, &memo.current.reads) {
            memo.dirty = false;
            let result = (memo.current.digest, memo.current.value.clone());
            self.memos.insert(query, memo);
            self.stats.reused += 1;
            self.log.push(Entry {
                query,
                outcome: Outcome::Reused,
            });
            return result;
        }
        let recalled =
            (0..memo.history.len()).find(|&at| self.reads_hold(rules, &memo.history[at].reads));
        match recalled {
            Some(at) => self.recall(query, memo, at),
            None => self.run(rules, query, Some(memo)),
        }
    }

    /// Whether every read still has its digest, bringing read queries up to date in order and
    /// stopping at the first that differs.
    fn reads_hold(&mut self, rules: &R, reads: &[ReadOf<R>]) -> bool {
        for read in reads {
            let now = match read.node {
                Node::Input(input) => self.input_digest(input),
                Node::Query(query) => self.fetch(rules, query).0,
            };
            if now != read.digest {
                return false;
            }
        }
        true
    }

    /// Makes the older result at `at` current again.
    fn recall(&mut self, query: R::Query, mut memo: Memo<R>, at: usize) -> (Digest, R::Value) {
        if let Some(past) = memo.history.remove(at) {
            self.unlink(query, &memo.current.reads);
            self.link(query, &past.reads);
            let previous = std::mem::replace(&mut memo.current, past);
            memo.history.push_front(previous);
            memo.history.truncate(self.history);
        }
        memo.dirty = false;
        let result = (memo.current.digest, memo.current.value.clone());
        self.memos.insert(query, memo);
        self.stats.recalled += 1;
        self.log.push(Entry {
            query,
            outcome: Outcome::Recalled,
        });
        result
    }

    /// Runs `query`'s function; `old` is its memo before, if it had one.
    fn run(&mut self, rules: &R, query: R::Query, old: Option<Memo<R>>) -> (Digest, R::Value) {
        let mut cx = Cx::new(self, rules);
        let value = rules.compute(query, &mut cx);
        let reads = cx.reads;
        let digest = value.digest();
        let result = (digest, value.clone());
        let fresh = Past {
            value,
            digest,
            reads,
        };
        let (memo, outcome) = match old {
            None => {
                self.link(query, &fresh.reads);
                let memo = Memo {
                    current: fresh,
                    dirty: false,
                    history: VecDeque::new(),
                };
                (memo, Outcome::Ran)
            }
            Some(mut memo) => {
                self.unlink(query, &memo.current.reads);
                self.link(query, &fresh.reads);
                let previous = std::mem::replace(&mut memo.current, fresh);
                memo.dirty = false;
                if previous.digest == digest {
                    (memo, Outcome::Unchanged)
                } else {
                    memo.history.retain(|past| past.digest != digest);
                    memo.history.push_front(previous);
                    memo.history.truncate(self.history);
                    (memo, Outcome::Ran)
                }
            }
        };
        self.memos.insert(query, memo);
        self.stats.ran += 1;
        if outcome == Outcome::Unchanged {
            self.stats.unchanged += 1;
        }
        self.log.push(Entry { query, outcome });
        result
    }

    fn link(&mut self, query: R::Query, reads: &[ReadOf<R>]) {
        for read in reads {
            self.readers.entry(read.node).or_default().insert(query);
        }
    }

    fn unlink(&mut self, query: R::Query, reads: &[ReadOf<R>]) {
        for read in reads {
            if let Some(readers) = self.readers.get_mut(&read.node) {
                readers.remove(&query);
                if readers.is_empty() {
                    self.readers.remove(&read.node);
                }
            }
        }
    }
}

/// What a running query reads through: each read is recorded with its digest.
pub struct Cx<'a, R: Rules> {
    engine: &'a mut Engine<R>,
    rules: &'a R,
    reads: Vec<ReadOf<R>>,
}

impl<'a, R: Rules> Cx<'a, R> {
    fn new(engine: &'a mut Engine<R>, rules: &'a R) -> Cx<'a, R> {
        Cx {
            engine,
            rules,
            reads: Vec::new(),
        }
    }

    /// Reads an input; `None` when the store has no value for it (a read too: setting it later
    /// makes this query dirty).
    pub fn input(&mut self, input: R::Input) -> Option<R::Value> {
        let digest = self.engine.input_digest(input);
        self.reads.push(Read {
            node: Node::Input(input),
            digest,
        });
        self.engine.input(input).cloned()
    }

    /// Reads another query, bringing it up to date first.
    pub fn query(&mut self, query: R::Query) -> R::Value {
        let (digest, value) = self.engine.fetch(self.rules, query);
        self.reads.push(Read {
            node: Node::Query(query),
            digest,
        });
        value
    }
}

#[cfg(test)]
mod tests;
