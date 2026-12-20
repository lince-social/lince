//! An activity's agenda: every pending event and armed timer in one binary heap, ordered by its
//! [`Key`] — time, microstep, an external input before the scheduled edges of that microstep,
//! source id (M5.R1) — and then by the order they were made in, which is itself the same on every
//! run. A timer re-armed or cancelled leaves its old entry behind with an old generation; the
//! activity drops such entries from the head, so the head is always real work and the next
//! wake-up is always a due event (M5.R3: a heap, so nothing ticks while nothing is due; arming,
//! cancelling and finding the next due time cost O(log n) or less).
//!
//! # The order at one instant (EVT.T01, D03.7)
//!
//! At one nanosecond and one microstep an **external** input ([`Rank::External`]: the stamp's
//! source is [`SOURCE_INPUT`]) is settled before every **scheduled** edge of that microstep. A
//! known future input queued for the instant a timer is due therefore reaches its node first and
//! may retire that timer's generation, so the edge never fires. The order never depends on an
//! address, a hash seed or a thread: every part of [`Key`] is an integer.
//!
//! # Generations are reported, not hidden
//!
//! Timers are generational: [`Agenda::retire`] marks a generation cancelled instead of dropping
//! its edge silently, and [`Agenda::generations`] reports [`Generations::live`] apart from
//! [`Generations::cancelled`] — a cancelled generation is never counted as a live timer.
//! Retiring leaves the entry in the heap, so it costs no more than arming; the activity drops the
//! entry when it reaches the head.

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BinaryHeap};

use lince_wire::stepping::{Microstep, PortId, SOURCE_INPUT, SourceId, Stamp, Time, Value};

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

/// Where an entry stands among the entries of one microstep: an input from outside the activity
/// is settled before anything the activity itself scheduled for that microstep.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rank {
    /// From outside: the stamp's source is [`SOURCE_INPUT`].
    External,
    /// Scheduled by a node of the activity: a timer edge or a delivery over a connection.
    Scheduled,
}

/// The whole order of the agenda, as one comparable key: nanosecond, microstep, external before
/// scheduled, source id, then the order the entry was made in.
///
/// `rank` is implied by `source` — only [`SOURCE_INPUT`] is [`Rank::External`], and it is the
/// smallest source id — so the key states the rule the kernel relies on without changing the
/// order the stamps alone already give.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub time: Time,
    pub micro: Microstep,
    pub rank: Rank,
    pub source: SourceId,
    /// Made in this order; the last key of the order.
    pub id: u64,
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

impl Pending {
    /// Whether the entry came from outside the activity.
    pub fn rank(&self) -> Rank {
        if self.stamp.source == SOURCE_INPUT {
            Rank::External
        } else {
            Rank::Scheduled
        }
    }

    /// The entry's place in the one order.
    pub fn key(&self) -> Key {
        Key {
            time: self.stamp.time,
            micro: self.stamp.micro,
            rank: self.rank(),
            source: self.stamp.source,
            id: self.id,
        }
    }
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
        self.key().cmp(&other.key())
    }
}

/// Live timers and cancelled generations, counted apart (Blink: "count cancelled generations
/// separately from live timers").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Generations {
    /// Timers whose current generation has an edge still pending. An edge superseded by arming
    /// the timer again, and an edge whose generation was retired, is not one of them.
    pub live: u64,
    /// Edges [`Agenda::retire`] and [`Agenda::retire_timer`] have cancelled since the agenda
    /// began. A cancelled generation never returns to `live`; arming the timer again issues a
    /// fresh generation, which does.
    pub cancelled: u64,
}

/// The latest generation of one timer the agenda has seen, how many of its edges are pending, and
/// whether that generation was cancelled.
#[derive(Clone, Copy, Debug)]
struct Edge {
    generation: u32,
    pending: u32,
    retired: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Agenda {
    heap: BinaryHeap<Reverse<Pending>>,
    next_id: u64,
    /// Per (node, timer): what [`Generations`] counts. Kept beside the heap, which a binary heap
    /// cannot be asked about.
    timers: BTreeMap<(u32, TimerIx), Edge>,
    live: u64,
    cancelled: u64,
}

impl Agenda {
    /// Adds an entry; returns its id.
    pub fn push(&mut self, stamp: Stamp, node: u32, job: Job, cause: Option<u64>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        if let Job::Fire { timer, generation } = job {
            let edge = self.timers.entry((node, timer)).or_insert(Edge {
                generation,
                pending: 0,
                retired: false,
            });
            match generation.cmp(&edge.generation) {
                // A fresh generation: the edges of the one it replaces are superseded, and a
                // cancelled timer armed again is live once more.
                Ordering::Greater => {
                    self.live = self.live.saturating_sub(u64::from(edge.pending));
                    *edge = Edge {
                        generation,
                        pending: 1,
                        retired: false,
                    };
                    self.live = self.live.saturating_add(1);
                }
                Ordering::Equal if !edge.retired => {
                    edge.pending = edge.pending.saturating_add(1);
                    self.live = self.live.saturating_add(1);
                }
                // Superseded or cancelled: pending in the heap, never a live timer.
                _ => {}
            }
        }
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
        let entry = self.heap.pop().map(|r| r.0)?;
        if let Job::Fire { timer, generation } = entry.job {
            self.took(entry.node, timer, generation);
        }
        Some(entry)
    }

    /// One pending edge left the heap: no longer live, and not cancelled either.
    fn took(&mut self, node: u32, timer: TimerIx, generation: u32) {
        if let Some(edge) = self.timers.get_mut(&(node, timer))
            && edge.generation == generation
            && !edge.retired
            && edge.pending > 0
        {
            edge.pending -= 1;
            self.live = self.live.saturating_sub(1);
        }
    }

    pub fn len(&self) -> usize {
        self.heap.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    /// Discard superseded and cancelled timer edges without consuming ids,
    /// running jobs, or changing the order or accounting of any live entry.
    /// A caller that records stale deliveries may instead drain them normally.
    pub fn compact_retired(&mut self) -> usize {
        let before = self.heap.len();
        self.heap.retain(|Reverse(p)| match p.job {
            Job::Fire { timer, generation } => self
                .timers
                .get(&(p.node, timer))
                .is_none_or(|edge| !edge.retired && edge.generation == generation),
            _ => true,
        });
        before - self.heap.len()
    }

    /// The id the next entry will take.
    pub fn next_id(&self) -> u64 {
        self.next_id
    }

    /// Live timers and cancelled generations, counted apart.
    pub fn generations(&self) -> Generations {
        Generations {
            live: self.live,
            cancelled: self.cancelled,
        }
    }

    /// Cancels generation `generation` of every timer of `node`; the pending edges it retired.
    /// They leave the live count at once and the heap when the activity reaches them.
    pub fn retire(&mut self, node: u32, generation: u64) -> usize {
        let Ok(generation) = u32::try_from(generation) else {
            return 0;
        };
        let timers: Vec<TimerIx> = self
            .timers
            .range((node, TimerIx::MIN)..=(node, TimerIx::MAX))
            .filter(|(_, edge)| edge.generation == generation && !edge.retired)
            .map(|(&(_, timer), _)| timer)
            .collect();
        timers
            .into_iter()
            .map(|timer| self.retire_timer(node, timer, generation))
            .sum()
    }

    /// Cancels one generation of one timer; the pending edges it retired. Naming the timer is
    /// what [`Agenda::retire`] cannot do: two timers of one node number their generations apart.
    pub fn retire_timer(&mut self, node: u32, timer: TimerIx, generation: u32) -> usize {
        let Some(edge) = self.timers.get_mut(&(node, timer)) else {
            return 0;
        };
        if edge.generation != generation || edge.retired {
            return 0;
        }
        let retired = u64::from(edge.pending);
        edge.pending = 0;
        edge.retired = true;
        self.live = self.live.saturating_sub(retired);
        self.cancelled = self.cancelled.saturating_add(retired);
        retired as usize
    }

    /// Forget the timer slots owned by discarded nodes. Their indices may be
    /// reused starting at generation one, so remove both the generation
    /// records and *all* their pending edges, including retired generations.
    /// Other jobs, ids and the history of cancellations remain untouched.
    pub fn discard_timers_from(&mut self, first: u32) {
        self.heap.retain(|Reverse(p)| {
            p.node < first || !matches!(p.job, Job::Fire { .. })
        });
        for edge in self.timers.split_off(&(first, TimerIx::MIN)).into_values() {
            let retired = u64::from(edge.pending);
            self.live -= retired;
            self.cancelled += retired;
        }
    }

    /// Takes the entry made with id `id` out of the agenda, if it is still pending; whether it
    /// was there. For a known future input withdrawn before its instant: one pass over the
    /// entries, which is what a binary heap costs to amend anywhere but at its head.
    pub fn withdraw(&mut self, id: u64) -> bool {
        let Some(found) = self.heap.iter().find(|r| r.0.id == id).map(|r| r.0) else {
            return false;
        };
        self.heap.retain(|r| r.0.id != id);
        if let Job::Fire { timer, generation } = found.job {
            self.took(found.node, timer, generation);
        }
        true
    }

    /// Entries still to process through the given instant, including retired
    /// generations that must be taken off the heap. Counting the backlog
    /// needs neither a second queue nor an ordering of the entries.
    pub fn pending_through(&self, time: Time) -> usize {
        self.heap.iter().filter(|entry| entry.0.stamp.time <= time).count()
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
        self.timers.clear();
        self.live = 0;
        self.cancelled = 0;
    }
}

#[cfg(test)]
mod tests {
    use lince_wire::stepping::SECOND;

    use super::*;

    #[test]
    fn pending_through_counts_all_microsteps_without_consuming_the_agenda() {
        let mut a = Agenda::default();
        assert_eq!(a.pending_through(0), 0);
        for (time, micro) in [(20, 0), (10, 2), (5, 0), (10, 0)] {
            a.push(Stamp::new(time, micro, 1), 0, Job::Start, None);
        }
        assert_eq!(a.pending_through(4), 0);
        assert_eq!(a.pending_through(9), 1);
        assert_eq!(a.pending_through(10), 3);
        assert_eq!(a.pending_through(20), 4);
        assert_eq!(a.pop().unwrap().stamp.time, 5);
        assert_eq!(a.pending_through(10), 2);
        assert_eq!(a.peek().unwrap().stamp.micro, 0);
    }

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

    #[test]
    fn an_external_input_precedes_a_scheduled_edge_of_the_same_microstep() {
        let mut a = Agenda::default();
        // The edge is made first and is due at the same nanosecond and microstep.
        a.push(
            Stamp::new(SECOND, 0, 7),
            0,
            Job::Fire {
                timer: 0,
                generation: 1,
            },
            None,
        );
        a.push(
            Stamp::new(SECOND, 0, SOURCE_INPUT),
            0,
            Job::Deliver {
                port: 0,
                value: Value::Bool(false),
            },
            None,
        );
        let ranks: Vec<Rank> = a.sorted().iter().map(Pending::rank).collect();
        assert_eq!(ranks, [Rank::External, Rank::Scheduled]);
        let head = a.pop().expect("the input");
        assert_eq!(head.rank(), Rank::External);
        assert!(matches!(head.job, Job::Deliver { .. }));
    }

    #[test]
    fn compaction_preserves_live_timers_and_same_instant_inputs() {
        let mut a = Agenda::default();
        let fire = |generation| Job::Fire {
            timer: 0,
            generation,
        };
        let stamp = Stamp::new(SECOND, 0, 7);
        a.push(stamp, 0, fire(1), None);
        a.push(stamp, 1, fire(1), None);
        let first = a.push(stamp, 0, fire(2), None);
        let next = a.push(stamp, 0, fire(2), Some(first));
        let input = a.push(
            Stamp::new(SECOND, 0, SOURCE_INPUT),
            1,
            Job::Deliver {
                port: 0,
                value: Value::Bool(true),
            },
            None,
        );
        assert_eq!(a.retire_timer(1, 0, 1), 1);
        assert_eq!(a.compact_retired(), 2);
        assert_eq!(a.compact_retired(), 0);
        assert_eq!(
            a.generations(),
            Generations {
                live: 2,
                cancelled: 1
            }
        );
        assert_eq!(a.next_id(), input + 1);
        let ids: Vec<_> = std::iter::from_fn(|| a.pop()).map(|p| p.id).collect();
        assert_eq!(ids, [input, first, next]);
        assert_eq!(
            a.generations(),
            Generations {
                live: 0,
                cancelled: 1
            }
        );
    }

    #[test]
    fn a_retired_generation_is_counted_apart_from_a_live_timer() {
        let mut a = Agenda::default();
        let fire = |generation| Job::Fire {
            timer: 0,
            generation,
        };
        a.push(Stamp::new(SECOND, 0, 1), 0, fire(1), None);
        assert_eq!(
            a.generations(),
            Generations {
                live: 1,
                cancelled: 0
            }
        );
        // Armed again: the earlier edge is superseded, not cancelled.
        a.push(Stamp::new(2 * SECOND, 0, 1), 0, fire(2), None);
        assert_eq!(
            a.generations(),
            Generations {
                live: 1,
                cancelled: 0
            }
        );
        assert_eq!(a.len(), 2, "the superseded edge is still in the heap");
        assert_eq!(a.retire(0, 2), 1, "one pending edge retired");
        assert_eq!(
            a.generations(),
            Generations {
                live: 0,
                cancelled: 1
            }
        );
        assert_eq!(a.retire(0, 2), 0, "cancelling twice cancels nothing twice");
        // Enabled again: a fresh generation, live again, the cancelled count kept.
        a.push(Stamp::new(3 * SECOND, 0, 1), 0, fire(3), None);
        assert_eq!(
            a.generations(),
            Generations {
                live: 1,
                cancelled: 1
            }
        );
    }
}
