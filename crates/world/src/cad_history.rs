//! Correspondence products and a bounded rebuild cache for linear feature histories.
//! The shape and element map come from the selected geometry adapter.
//!
//! [`Correspondence`] is the record one operation leaves: what it generated, what it modified and
//! into what, what it deleted, and the complete map [`trace`] follows. Every adapter reports it;
//! nothing here infers it from facet labels or proximity. The ordered features themselves — their
//! parameters, units and persistent references — live in [`crate::cad::history`].
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};
pub type Face = u64;
pub type Key = [u8; 32];
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Match {
    Exact(Face),
    Split(BTreeSet<Face>),
    Removed,
    Unknown,
}
impl Match {
    /// Explicitly repair a split. A candidate outside the operation map cannot be accepted.
    pub fn repair(&self, pick: Face) -> Option<Face> {
        match self {
            Self::Split(candidates) if candidates.contains(&pick) => Some(pick),
            Self::Exact(id) if *id == pick => Some(pick),
            _ => None,
        }
    }
}
/// Each adapter reports surviving, split or removed faces explicitly. Missing entries are unknown.
pub fn trace(face: Face, operations: &[BTreeMap<Face, BTreeSet<Face>>]) -> Match {
    let mut faces = BTreeSet::from([face]);
    for op in operations {
        let mut next = BTreeSet::new();
        for id in faces {
            let Some(to) = op.get(&id) else {
                return Match::Unknown;
            };
            next.extend(to);
        }
        faces = next;
    }
    match faces.len() {
        0 => Match::Removed,
        1 => Match::Exact(*faces.first().unwrap()),
        _ => Match::Split(faces),
    }
}
/// What one operation did to the faces it was given. An adapter fills `map` and `generated` as it
/// produces each face; [`Correspondence::classify`] then sorts the map into deletions and
/// modifications.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Correspondence {
    pub generated: BTreeSet<Face>,
    pub modified: BTreeMap<Face, BTreeSet<Face>>,
    pub deleted: BTreeSet<Face>,
    pub map: BTreeMap<Face, BTreeSet<Face>>,
}

impl Correspondence {
    /// Sorts `map` into what the operation deleted and what it modified: an empty target set is a
    /// deletion, anything else a modification.
    pub fn classify(&mut self) {
        for (&source, targets) in &self.map {
            if targets.is_empty() {
                self.deleted.insert(source);
            } else {
                self.modified.insert(source, targets.clone());
            }
        }
    }
}

/// Adapter-defined shape data with its accounted retained size.
pub struct Product<S> {
    pub shape: S,
    pub bytes: usize,
}
pub struct Cache<S> {
    limit: usize,
    used: usize,
    stride: usize,
    entries: BTreeMap<Key, Arc<Product<S>>>,
    order: VecDeque<Key>,
}
// A candidate rebuild needs its own eviction order and checkpoint table.
// Immutable products are shared with the accepted generation until commit.
impl<S> Clone for Cache<S> {
    fn clone(&self) -> Self {
        Self {
            limit: self.limit,
            used: self.used,
            stride: self.stride,
            entries: self.entries.clone(),
            order: self.order.clone(),
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    Cancelled,
    Adapter(E),
    TooManyFeatures,
}
impl<S> Cache<S> {
    pub fn new(limit: usize, stride: usize) -> Self {
        Self {
            limit,
            used: 0,
            stride: stride.max(1),
            entries: BTreeMap::new(),
            order: VecDeque::new(),
        }
    }
    pub fn stride(&self) -> usize {
        self.stride
    }
    pub fn checkpoints(&self) -> usize {
        self.entries.len()
    }
    pub fn bytes(&self) -> usize {
        self.used
    }
    fn remember(&mut self, key: Key, product: Arc<Product<S>>) {
        let bytes = product.bytes.max(1);
        if bytes > self.limit || self.entries.contains_key(&key) {
            return;
        }
        while self.used > self.limit - bytes {
            let old = self.order.pop_front().unwrap();
            self.used -= self.entries.remove(&old).unwrap().bytes.max(1);
        }
        self.used += bytes;
        self.order.push_back(key);
        self.entries.insert(key, product);
    }
    /// Key each feature by its predecessor, versioned adapter/settings/source key, and its bytes.
    /// Work always starts at the latest cached matching checkpoint. For an edit to the last
    /// feature, the penultimate product is also retained when it fits the memory budget.
    pub fn rebuild<E>(
        &mut self,
        source: Key,
        base: Arc<Product<S>>,
        ops: &[Vec<u8>],
        mut cancelled: impl FnMut() -> bool,
        mut evaluate: impl FnMut(&S, &[u8]) -> Result<Product<S>, E>,
    ) -> Result<(Arc<Product<S>>, usize), Error<E>> {
        if ops.len() > 4096 {
            return Err(Error::TooManyFeatures);
        }
        let mut keys = Vec::with_capacity(ops.len());
        let mut key = source;
        for op in ops {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let mut h = blake3::Hasher::new_derive_key("lince cad feature chain v1");
            h.update(&key);
            h.update(op);
            key = *h.finalize().as_bytes();
            keys.push(key);
        }
        let (mut start, mut current) = (0, base);
        for (i, k) in keys.iter().enumerate().rev() {
            if let Some(product) = self.entries.get(k) {
                start = i + 1;
                current = product.clone();
                break;
            }
        }
        // Never mutate accepted checkpoints until the complete rebuild has
        // returned. Bound the unpublished generation as well as the cache.
        let mut pending: VecDeque<(Key, Arc<Product<S>>)> = VecDeque::new();
        let mut pending_bytes = 0usize;
        for i in start..ops.len() {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            current = Arc::new(evaluate(&current.shape, &ops[i]).map_err(Error::Adapter)?);
            if cancelled() {
                return Err(Error::Cancelled);
            }
            if (i + 1) % self.stride == 0 || i + 2 >= ops.len() {
                let bytes = current.bytes.max(1);
                if bytes <= self.limit {
                    while pending_bytes > self.limit - bytes {
                        let (_, old) = pending.pop_front().expect("pending byte accounting");
                        pending_bytes -= old.bytes.max(1);
                    }
                    pending.push_back((keys[i], current.clone()));
                    pending_bytes += bytes;
                }
            }
        }
        if cancelled() {
            return Err(Error::Cancelled);
        }
        for (key, product) in pending {
            self.remember(key, product);
        }
        Ok((current, ops.len() - start))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn final_feature_uses_the_cached_predecessor_and_a_split_requires_repair() {
        let mut cache = Cache::new(200, 3);
        let base = Arc::new(Product {
            shape: 0u64,
            bytes: 8,
        });
        let mut ops = vec![vec![1]; 10];
        let sum = |s: &u64, b: &[u8]| {
            Ok::<_, ()>(Product {
                shape: s + u64::from(b[0]),
                bytes: 8,
            })
        };
        assert_eq!(
            cache
                .rebuild([0; 32], base.clone(), &ops, || false, sum)
                .unwrap()
                .1,
            10
        );
        ops[9][0] = 2;
        let (out, work) = cache.rebuild([0; 32], base, &ops, || false, sum).unwrap();
        assert_eq!((out.shape, work), (11, 1));
        let maps = [BTreeMap::from([(1, [3, 4].into())])];
        let m = trace(1, &maps);
        assert_eq!(m.repair(3), Some(3));
        assert_eq!(m.repair(5), None);
        assert_eq!(trace(2, &maps), Match::Unknown);
    }
}
