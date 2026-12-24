use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BinaryHeap};

use lince_wire::stepping::{Microstep, PortId, SOURCE_INPUT, SourceId, Stamp, Time, Value};

use crate::form::TimerIx;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Job {
    Start,
    Deliver { port: PortId, value: Value },
    Fire { timer: TimerIx, generation: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rank {
    External,
    Scheduled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub time: Time,
    pub micro: Microstep,
    pub rank: Rank,
    pub source: SourceId,
    pub id: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Pending {
    pub stamp: Stamp,
    pub id: u64,
    pub node: u32,
    pub job: Job,
    pub cause: Option<u64>,
}

impl Pending {
    pub fn rank(&self) -> Rank {
        if self.stamp.source == SOURCE_INPUT {
            Rank::External
        } else {
            Rank::Scheduled
        }
    }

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Generations {
    pub live: u64,
    pub cancelled: u64,
}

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
    timers: BTreeMap<(u32, TimerIx), Edge>,
    live: u64,
    cancelled: u64,
}

impl Agenda {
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

    pub fn next_id(&self) -> u64 {
        self.next_id
    }

    pub fn generations(&self) -> Generations {
        Generations {
            live: self.live,
            cancelled: self.cancelled,
        }
    }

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

    pub fn pending_through(&self, time: Time) -> usize {
        self.heap.iter().filter(|entry| entry.0.stamp.time <= time).count()
    }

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
