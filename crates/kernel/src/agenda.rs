//! An activity's agenda: every pending event and armed timer in one binary heap, ordered by
//! stamp — time, microstep, source id (M5.R1) — and then by the order they were made in, which
//! is itself the same on every run. A timer re-armed or cancelled leaves its old entry behind with
//! an old generation; the activity drops such entries from the head, so the head is always real
//! work and the next wake-up is always a due event (M5.R3: a heap, so nothing ticks while nothing
//! is due; arming, cancelling and finding the next due time cost O(log n) or less).

use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

use lince_wire::stepping::{PortId, Stamp, Value};

use crate::form::TimerIx;

/// What a pending entry does when its time comes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Job {
    /// The node's start reactions.
    Start,
    /// A value arrives at an input of the node.
    Deliver { port: PortId, value: Value },
    /// A timer of the node fires, if it was not armed again or cancelled since.
    Fire { timer: TimerIx, generation: u32 },
}

#[derive(Clone, Copy, Debug)]
pub struct Pending {
    pub stamp: Stamp,
    /// Made in this order; the last key of the order, and the event's id in the trace.
    pub id: u64,
    pub node: u32,
    pub job: Job,
    pub cause: Option<u64>,
}

impl PartialEq for Pending {
    fn eq(&self, other: &Self) -> bool {
        (self.stamp, self.id) == (other.stamp, other.id)
    }
}

impl Eq for Pending {}

impl PartialOrd for Pending {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Pending {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.stamp, self.id).cmp(&(other.stamp, other.id))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Agenda {
    heap: BinaryHeap<Reverse<Pending>>,
    next_id: u64,
}

impl Agenda {
    /// Adds an entry; returns its id.
    pub fn push(&mut self, stamp: Stamp, node: u32, job: Job, cause: Option<u64>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.heap.push(Reverse(Pending {
            stamp,
            id,
            node,
            job,
            cause,
        }));
        id
    }

    pub fn peek(&self) -> Option<&Pending> {
        self.heap.peek().map(|r| &r.0)
    }

    pub fn pop(&mut self) -> Option<Pending> {
        self.heap.pop().map(|r| r.0)
    }

    pub fn len(&self) -> usize {
        self.heap.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    /// The id the next entry will take.
    pub fn next_id(&self) -> u64 {
        self.next_id
    }

    /// The entries in their order, for hashing a state.
    pub fn sorted(&self) -> Vec<Pending> {
        let mut v: Vec<Pending> = self.heap.iter().map(|r| r.0).collect();
        v.sort_unstable();
        v
    }

    pub fn clear(&mut self) {
        self.heap.clear();
        self.next_id = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agenda_pops_by_stamp_then_by_making_order() {
        let mut a = Agenda::default();
        a.push(Stamp::new(10, 0, 2), 0, Job::Start, None);
        a.push(Stamp::new(10, 0, 1), 1, Job::Start, None);
        a.push(Stamp::new(5, 3, 9), 2, Job::Start, None);
        a.push(Stamp::new(10, 0, 1), 3, Job::Start, None);
        let order: Vec<u32> = std::iter::from_fn(|| a.pop()).map(|p| p.node).collect();
        assert_eq!(order, [2, 1, 3, 0]);
    }
}
