use lince_wire::stepping::{PortId, Stamp, Value};

use crate::form::TimerIx;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Start,
    Input { port: PortId, value: Value },
    Timer { timer: TimerIx },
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

    pub fn written(&self) -> u64 {
        self.written
    }

    pub fn wrapped(&self) -> bool {
        self.written > self.capacity as u64
    }

    pub fn lost(&self) -> u64 {
        self.written.saturating_sub(self.capacity as u64)
    }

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
