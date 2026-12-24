use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Debug;
use std::hash::Hash;

use crate::digest::{Content, ContentHasher, Digest};

pub const HISTORY: usize = 4;

const ABSENT_DOMAIN: &str = "lince-incremental 2026-12-05 absent input";

pub trait Rules: Sized {
    type Input: Copy + Eq + Hash + Debug;
    type Query: Copy + Eq + Hash + Debug;
    type Value: Clone + Debug + Content;

    fn compute(&self, query: Self::Query, cx: &mut Cx<'_, Self>) -> Self::Value;
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Node<I, Q> {
    Input(I),
    Query(Q),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Read<I, Q> {
    node: Node<I, Q>,
    digest: Digest,
}

type ReadOf<R> = Read<<R as Rules>::Input, <R as Rules>::Query>;
type NodeOf<R> = Node<<R as Rules>::Input, <R as Rules>::Query>;

struct Past<R: Rules> {
    value: R::Value,
    digest: Digest,
    reads: Vec<ReadOf<R>>,
}

struct Memo<R: Rules> {
    current: Past<R>,
    dirty: bool,
    history: VecDeque<Past<R>>,
}

struct Slot<V> {
    value: V,
    digest: Digest,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Outcome {
    Ran,
    Unchanged,
    Reused,
    Recalled,
}

impl Outcome {
    pub fn ran(self) -> bool {
        matches!(self, Outcome::Ran | Outcome::Unchanged)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry<Q> {
    pub query: Q,
    pub outcome: Outcome,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Stats {
    pub ran: u64,
    pub unchanged: u64,
    pub reused: u64,
    pub recalled: u64,
    pub hits: u64,
    pub marked: u64,
}

pub struct Engine<R: Rules> {
    inputs: HashMap<R::Input, Slot<R::Value>>,
    memos: HashMap<R::Query, Memo<R>>,
    readers: HashMap<NodeOf<R>, HashSet<R::Query>>,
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

    pub fn set(&mut self, input: R::Input, value: R::Value) -> bool {
        let digest = value.digest();
        if self.input_digest(input) == digest {
            return false;
        }
        self.inputs.insert(input, Slot { value, digest });
        self.mark(Node::Input(input));
        true
    }

    pub fn remove(&mut self, input: R::Input) -> bool {
        if self.inputs.remove(&input).is_none() {
            return false;
        }
        self.mark(Node::Input(input));
        true
    }

    pub fn input(&self, input: R::Input) -> Option<&R::Value> {
        self.inputs.get(&input).map(|slot| &slot.value)
    }

    pub fn get(&mut self, rules: &R, query: R::Query) -> R::Value {
        self.fetch(rules, query).1
    }

    pub fn state(&self, query: R::Query) -> Option<bool> {
        self.memos.get(&query).map(|memo| memo.dirty)
    }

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

    pub fn take_log(&mut self) -> Vec<Entry<R::Query>> {
        std::mem::take(&mut self.log)
    }

    pub fn take_stats(&mut self) -> Stats {
        std::mem::take(&mut self.stats)
    }

    pub fn memo_count(&self) -> usize {
        self.memos.len()
    }

    fn input_digest(&self, input: R::Input) -> Digest {
        self.inputs
            .get(&input)
            .map_or(self.absent, |slot| slot.digest)
    }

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

    pub fn input(&mut self, input: R::Input) -> Option<R::Value> {
        let digest = self.engine.input_digest(input);
        self.reads.push(Read {
            node: Node::Input(input),
            digest,
        });
        self.engine.input(input).cloned()
    }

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
