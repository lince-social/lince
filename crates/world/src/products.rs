//! Shared products (Workspace stage 019; contract 05 D05.5, task 05.T10; architecture RP.R4):
//! what is made from a source for one purpose — a mesh to draw, a coarse cover, a collision proxy
//! — kept once however many views and occurrences use it.
//!
//! A product is keyed by its source (an id and the revision it was made from) and its purpose. A
//! consumer (a view, a physics world, a payload user) *demands* it; demand is counted across
//! consumers, so the second view to show a definition reuses what the first made. When the last
//! consumer lets go, the product is not dropped at once: it keeps the frame that last used it (its
//! fence) and is released only after that frame completed on the GPU, so nothing in flight reads
//! a freed payload. A demand before the release revives it without making it again.
//!
//! The store is a slab pool of fixed capacity: so many slots, each holding at most so many bytes
//! (D05.5, RP.R4: "a budget is a capacity"). Admission asks only whether a slot is free; a
//! payload larger than a slot is refused rather than evicting another consumer's product.
//!
//! An edit of a source makes a new revision, hence a new key: views demand the new product, keep
//! drawing the old one until it lands, then let the old one go — invalidation is the old key's
//! demand reaching zero, never a scan.

use std::collections::HashMap;
use std::sync::Arc;

/// What a product is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Purpose {
    /// The mesh with its detail levels that views draw.
    Draw,
    /// A cheap covering representation shown while finer products load.
    Coarse,
    /// The proxy physics and the camera collide with.
    Collision,
}

/// A source as one revision of it: an id (a definition's `Pid`) and the revision a product was
/// made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceKey {
    pub source: u128,
    pub revision: u64,
}

/// A product's key: its source and its purpose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProductKey {
    pub source: SourceKey,
    pub purpose: Purpose,
}

/// Who demands products: a view, a physics world, a payload user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Consumer(pub u32);

/// What a demand found.
#[derive(Clone, Debug, PartialEq)]
pub enum Demanded<T> {
    /// The product, ready.
    Ready(Arc<T>),
    /// Admitted by this demand: the caller makes it and gives it with [`Shared::fulfil`].
    Make,
    /// Admitted earlier and still being made.
    Waiting,
    /// No free slot: nothing is admitted (the caller keeps what it shows).
    Refused,
}

/// Counters since the store was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SharedStats {
    /// Products admitted to be made.
    pub admitted: u64,
    /// Products made and kept.
    pub made: u64,
    /// A consumer joined a product another had already made (no making).
    pub reused: u64,
    /// A product whose last consumer had let go was demanded again before its release.
    pub revived: u64,
    /// Products released after their last consumer and their fence.
    pub released: u64,
    /// Bytes those releases freed.
    pub released_bytes: u64,
    /// Demands refused for want of a free slot.
    pub refused: u64,
    /// Results no longer demanded, or larger than a slot: dropped.
    pub dropped: u64,
    pub peak_slots: usize,
    pub peak_bytes: usize,
}

#[derive(Clone, Debug)]
struct Slot<T> {
    key: ProductKey,
    payload: Option<Arc<T>>,
    bytes: usize,
    consumers: Vec<Consumer>,
    /// The newest frame that used it.
    fence: u64,
}

/// Products kept once for every consumer, in a slab of fixed capacity.
#[derive(Clone, Debug)]
pub struct Shared<T> {
    slots: Vec<Option<Slot<T>>>,
    free: Vec<u32>,
    index: HashMap<ProductKey, u32>,
    /// Bytes one slot holds at most.
    pub slot_bytes: usize,
    bytes: usize,
    pub stats: SharedStats,
}

impl<T> Shared<T> {
    /// A store of `slots` slots of at most `slot_bytes` bytes each.
    pub fn new(slots: usize, slot_bytes: usize) -> Shared<T> {
        Shared {
            slots: (0..slots).map(|_| None).collect(),
            free: (0..slots as u32).rev().collect(),
            index: HashMap::new(),
            slot_bytes,
            bytes: 0,
            stats: SharedStats::default(),
        }
    }

    /// Slots in all.
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// Slots in use (made, being made or waiting for their fence).
    pub fn len(&self) -> usize {
        self.slots.len() - self.free.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Bytes of the payloads kept.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// The most bytes the store can ever hold: its capacity.
    pub fn capacity_bytes(&self) -> usize {
        self.slots.len() * self.slot_bytes
    }

    /// `consumer` uses `key` in frame `frame`: counted once per consumer, however often asked.
    pub fn demand(&mut self, key: ProductKey, consumer: Consumer, frame: u64) -> Demanded<T> {
        if let Some(&i) = self.index.get(&key)
            && let Some(slot) = self.slots[i as usize].as_mut()
        {
            slot.fence = slot.fence.max(frame);
            if !slot.consumers.contains(&consumer) {
                if slot.consumers.is_empty() {
                    self.stats.revived += 1;
                } else if slot.payload.is_some() {
                    self.stats.reused += 1;
                }
                slot.consumers.push(consumer);
            }
            return match &slot.payload {
                Some(p) => Demanded::Ready(p.clone()),
                None => Demanded::Waiting,
            };
        }
        let Some(i) = self.free.pop() else {
            self.stats.refused += 1;
            return Demanded::Refused;
        };
        self.slots[i as usize] = Some(Slot {
            key,
            payload: None,
            bytes: 0,
            consumers: vec![consumer],
            fence: frame,
        });
        self.index.insert(key, i);
        self.stats.admitted += 1;
        self.stats.peak_slots = self.stats.peak_slots.max(self.len());
        Demanded::Make
    }

    /// The product of `key`, made: kept if it is still admitted and fits a slot, else dropped
    /// (a stale result, or one too large). Whether it was kept.
    pub fn fulfil(&mut self, key: ProductKey, payload: Arc<T>, bytes: usize) -> bool {
        let Some(&i) = self.index.get(&key) else {
            self.stats.dropped += 1;
            return false;
        };
        if bytes > self.slot_bytes {
            self.stats.dropped += 1;
            self.free_slot(i);
            return false;
        }
        let Some(slot) = self.slots[i as usize].as_mut() else {
            self.stats.dropped += 1;
            return false;
        };
        if slot.payload.is_some() {
            self.stats.dropped += 1;
            return false;
        }
        slot.payload = Some(payload);
        slot.bytes = bytes;
        self.bytes += bytes;
        self.stats.made += 1;
        self.stats.peak_bytes = self.stats.peak_bytes.max(self.bytes);
        true
    }

    /// The product of `key`, if made.
    pub fn get(&self, key: ProductKey) -> Option<&Arc<T>> {
        let i = *self.index.get(&key)?;
        self.slots[i as usize].as_ref()?.payload.as_ref()
    }

    /// Consumers demanding `key`.
    pub fn consumers(&self, key: ProductKey) -> usize {
        self.index
            .get(&key)
            .and_then(|&i| self.slots[i as usize].as_ref())
            .map_or(0, |s| s.consumers.len())
    }

    /// Whether `key` is held (made, being made or waiting for its fence).
    pub fn holds(&self, key: ProductKey) -> bool {
        self.index.contains_key(&key)
    }

    /// `consumer` no longer uses `key`; `frame` is the newest frame that may have drawn it. The
    /// last consumer's release leaves the product to its fence.
    pub fn release(&mut self, key: ProductKey, consumer: Consumer, frame: u64) {
        if let Some(&i) = self.index.get(&key)
            && let Some(slot) = self.slots[i as usize].as_mut()
        {
            slot.consumers.retain(|c| *c != consumer);
            slot.fence = slot.fence.max(frame);
        }
    }

    /// `consumer` is gone (a view closed): it lets go of everything. How many products it held.
    pub fn release_all(&mut self, consumer: Consumer, frame: u64) -> usize {
        let mut n = 0;
        for slot in self.slots.iter_mut().flatten() {
            let before = slot.consumers.len();
            slot.consumers.retain(|c| *c != consumer);
            if slot.consumers.len() != before {
                slot.fence = slot.fence.max(frame);
                n += 1;
            }
        }
        n
    }

    /// The keys a consumer demands.
    pub fn demanded_by(&self, consumer: Consumer) -> Vec<ProductKey> {
        self.slots
            .iter()
            .flatten()
            .filter(|s| s.consumers.contains(&consumer))
            .map(|s| s.key)
            .collect()
    }

    /// Products no consumer demands, still waiting for their fence.
    pub fn retiring(&self) -> usize {
        self.slots
            .iter()
            .flatten()
            .filter(|s| s.consumers.is_empty())
            .count()
    }

    /// Frames up to `completed` finished on the GPU: products no consumer demands whose fence is
    /// at most `completed` are released. Returns them, for the caller to free what they name (a
    /// mesh's arena ranges).
    pub fn frames_completed(&mut self, completed: u64) -> Vec<(ProductKey, Option<Arc<T>>)> {
        let gone: Vec<u32> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                s.as_ref()
                    .filter(|s| s.consumers.is_empty() && s.fence <= completed)
                    .map(|_| i as u32)
            })
            .collect();
        let mut out = Vec::with_capacity(gone.len());
        for i in gone {
            if let Some((key, payload)) = self.free_slot(i) {
                self.stats.released += 1;
                out.push((key, payload));
            }
        }
        out
    }

    /// Empties slot `i`: its key, its payload.
    fn free_slot(&mut self, i: u32) -> Option<(ProductKey, Option<Arc<T>>)> {
        let slot = self.slots.get_mut(i as usize)?.take()?;
        self.index.remove(&slot.key);
        self.bytes -= slot.bytes;
        self.stats.released_bytes += slot.bytes as u64;
        self.free.push(i);
        Some((slot.key, slot.payload))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(source: u128, revision: u64) -> ProductKey {
        ProductKey {
            source: SourceKey { source, revision },
            purpose: Purpose::Draw,
        }
    }

    #[test]
    fn two_views_share_one_product_made_once() {
        let mut s: Shared<String> = Shared::new(4, 1 << 20);
        let (a, b) = (Consumer(1), Consumer(2));
        assert_eq!(s.demand(key(7, 1), a, 1), Demanded::Make);
        assert_eq!(s.demand(key(7, 1), b, 1), Demanded::Waiting);
        assert!(s.fulfil(key(7, 1), Arc::new("mesh".into()), 1000));
        assert!(matches!(s.demand(key(7, 1), b, 2), Demanded::Ready(_)));
        // Asking again every frame counts once.
        assert!(matches!(s.demand(key(7, 1), a, 2), Demanded::Ready(_)));
        assert_eq!(s.consumers(key(7, 1)), 2);
        assert_eq!(s.stats.admitted, 1);
        assert_eq!(s.stats.made, 1);
        assert_eq!(s.len(), 1);
        // Another purpose of the same source is another product.
        let collision = ProductKey {
            purpose: Purpose::Collision,
            ..key(7, 1)
        };
        assert_eq!(s.demand(collision, a, 2), Demanded::Make);
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn a_payload_is_released_after_its_last_consumer_and_its_fence() {
        let mut s: Shared<u32> = Shared::new(4, 64);
        let (a, b) = (Consumer(1), Consumer(2));
        s.demand(key(1, 1), a, 3);
        s.demand(key(1, 1), b, 3);
        s.fulfil(key(1, 1), Arc::new(5), 40);
        s.release(key(1, 1), a, 5);
        assert!(s.frames_completed(100).is_empty(), "b still uses it");
        s.release(key(1, 1), b, 10);
        assert_eq!(s.retiring(), 1);
        assert!(
            s.frames_completed(9).is_empty(),
            "frame 10 may still read it"
        );
        assert!(s.get(key(1, 1)).is_some());
        let gone = s.frames_completed(10);
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].1.as_deref(), Some(&5));
        assert!(!s.holds(key(1, 1)));
        assert_eq!(s.bytes(), 0);
        assert_eq!(s.stats.released_bytes, 40);
        assert_eq!(s.stats.peak_bytes, 40);
    }

    #[test]
    fn a_demand_before_the_release_revives_without_making_again() {
        let mut s: Shared<u32> = Shared::new(2, 64);
        let a = Consumer(1);
        s.demand(key(1, 1), a, 1);
        s.fulfil(key(1, 1), Arc::new(1), 8);
        s.release_all(a, 4);
        assert!(matches!(
            s.demand(key(1, 1), Consumer(2), 5),
            Demanded::Ready(_)
        ));
        assert_eq!(s.stats.revived, 1);
        assert!(s.frames_completed(100).is_empty());
        assert_eq!(s.stats.made, 1);
    }

    #[test]
    fn admission_asks_only_for_a_free_slot_and_a_slot_bounds_a_payload() {
        let mut s: Shared<u32> = Shared::new(2, 64);
        let a = Consumer(1);
        assert_eq!(s.demand(key(1, 1), a, 1), Demanded::Make);
        assert_eq!(s.demand(key(2, 1), a, 1), Demanded::Make);
        assert_eq!(s.demand(key(3, 1), a, 1), Demanded::Refused);
        assert_eq!(s.stats.refused, 1);
        assert!(!s.fulfil(key(2, 1), Arc::new(0), 65), "larger than a slot");
        assert!(!s.holds(key(2, 1)), "its slot is free again");
        assert_eq!(s.demand(key(3, 1), a, 2), Demanded::Make);
        assert!(s.capacity_bytes() == 128 && s.bytes() <= s.capacity_bytes());
        // A result nobody admitted (or no longer) is dropped.
        assert!(!s.fulfil(key(9, 1), Arc::new(0), 8));
    }

    #[test]
    fn an_edit_is_a_new_revision_and_the_old_one_goes_once_nobody_draws_it() {
        let mut s: Shared<u32> = Shared::new(4, 64);
        let views = [Consumer(1), Consumer(2)];
        for v in views {
            s.demand(key(1, 1), v, 1);
        }
        s.fulfil(key(1, 1), Arc::new(1), 8);
        // The edit: both views ask for revision 2, still drawing revision 1.
        assert_eq!(s.demand(key(1, 2), views[0], 2), Demanded::Make);
        assert_eq!(s.demand(key(1, 2), views[1], 2), Demanded::Waiting);
        s.fulfil(key(1, 2), Arc::new(2), 8);
        for v in views {
            s.release(key(1, 1), v, 3);
        }
        assert_eq!(s.frames_completed(3).len(), 1);
        assert!(s.get(key(1, 2)).is_some() && !s.holds(key(1, 1)));
        assert_eq!(s.stats.made, 2);
        assert_eq!(s.demanded_by(views[1]), vec![key(1, 2)]);
    }
}
