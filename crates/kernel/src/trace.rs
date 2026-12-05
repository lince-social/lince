//! The causal trace (M5.R5, EVT.T03): a ring of fixed size holding, for every event processed,
//! its id, its stamp, the node it reached, what it was and the event that caused it. It never
//! grows; when it has wrapped it says so and how many entries it lost.

use lince_wire::stepping::{PortId, Stamp, Value};

use crate::form::TimerIx;

/// What an event was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    /// The node joined its activity.
    Start,
    /// A value arrived at an input.
    Input { port: PortId, value: Value },
    /// A timer fired.
    Timer { timer: TimerIx },
    /// The activity's guard stopped the events of one time: too many microsteps (a run-time
    /// iteration cap, kept only as a guard behind the loop check at connection, M5.R2).
    Guard,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub stamp: Stamp,
    pub node: u32,
    pub what: What,
    pub cause: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct TraceRing {
    entries: Vec<Entry>,
    capacity: usize,
    written: u64,
}

impl TraceRing {
    /// A ring of `capacity` entries (at least one), allocated once.
    pub fn new(capacity: usize) -> TraceRing {
        let capacity = capacity.max(1);
        TraceRing {
            entries: Vec::with_capacity(capacity),
            capacity,
            written: 0,
        }
    }

    pub fn push(&mut self, entry: Entry) {
        if self.entries.len() < self.capacity {
            self.entries.push(entry);
        } else {
            let i = (self.written % self.capacity as u64) as usize;
            self.entries[i] = entry;
        }
        self.written += 1;
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Entries written since the ring began, kept or not.
    pub fn written(&self) -> u64 {
        self.written
    }

    /// Whether older entries were overwritten.
    pub fn wrapped(&self) -> bool {
        self.written > self.capacity as u64
    }

    /// Entries overwritten.
    pub fn lost(&self) -> u64 {
        self.written.saturating_sub(self.capacity as u64)
    }

    /// The entries kept, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &Entry> + '_ {
        let start = if self.wrapped() {
            (self.written % self.capacity as u64) as usize
        } else {
            0
        };
        self.entries[start..]
            .iter()
            .chain(self.entries[..start].iter())
    }

    /// The entry with id `id`, if it is still kept: what caused an entry, one step back.
    pub fn find(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.written = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64) -> Entry {
        Entry {
            id,
            stamp: Stamp::new(id, 0, 1),
            node: 0,
            what: What::Start,
            cause: id.checked_sub(1),
        }
    }

    #[test]
    fn the_ring_keeps_its_size_and_says_when_it_wrapped() {
        let mut ring = TraceRing::new(4);
        for id in 0..3 {
            ring.push(entry(id));
        }
        assert!(!ring.wrapped());
        assert_eq!(ring.iter().map(|e| e.id).collect::<Vec<_>>(), [0, 1, 2]);
        for id in 3..10 {
            ring.push(entry(id));
        }
        assert!(ring.wrapped());
        assert_eq!(ring.lost(), 6);
        assert_eq!(ring.len(), 4);
        assert_eq!(ring.iter().map(|e| e.id).collect::<Vec<_>>(), [6, 7, 8, 9]);
        assert_eq!(ring.find(9).and_then(|e| e.cause), Some(8));
        assert!(ring.find(2).is_none());
    }
}
