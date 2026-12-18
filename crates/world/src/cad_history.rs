//! Correspondence products and a bounded rebuild cache for linear feature histories.
//! The shape and element map come from the selected geometry adapter.
//!
//! [`Correspondence`] is the record one operation leaves: what it generated, what it modified and
//! into what, what it deleted, and the complete map [`trace`] follows. Every adapter reports it;
//! nothing here infers it from facet labels or proximity. [`Correspondence::accounts_for`] checks
//! that a reply really maps the faces it was given onto the faces it returned, and
//! [`Correspondence::redistributed`] that every given face was modified or deleted and none is both
//! inherited and generated: the same two checks a rebuild applies to a worker's reply and a kernel
//! qualification applies to an adapter's evidence.
//!
//! [`Rebuild`] is the transactional feature chain any adapter runs: an accepted generation, a
//! bounded [`Cache`] of checkpoints, and a rebuild that publishes its product and its checkpoints
//! only when every operation completed and passed the caller's checks. A cancelled solve, a failed
//! dispatch, a corrupt reply or a crashed worker leaves the accepted product and every checkpoint
//! exactly as they were. The ordered features themselves — their parameters, units and persistent
//! references, saved under `mechanical/` — live in [`crate::cad::history`].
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

    /// Whether this record is the operation from the faces `before` to the faces `after`: it maps
    /// exactly the faces it was given, and the faces it inherited together with the ones it
    /// generated are exactly the faces it returned. A reply that fails this belongs to another
    /// operation and must never be accepted.
    pub fn accounts_for(
        &self,
        before: &BTreeSet<Face>,
        after: &BTreeSet<Face>,
    ) -> Result<(), String> {
        let given: BTreeSet<Face> = self.map.keys().copied().collect();
        if &given != before {
            return Err(format!(
                "the reply maps the faces {given:?}, not the {before:?} it was given"
            ));
        }
        let returned: BTreeSet<Face> = self
            .map
            .values()
            .flatten()
            .chain(self.generated.iter())
            .copied()
            .collect();
        if &returned != after {
            return Err(format!(
                "the reply accounts for the faces {returned:?}, not the {after:?} it returned"
            ));
        }
        Ok(())
    }

    /// Whether every face the operation was given is accounted for — modified into the faces the
    /// map names, or deleted — and no face is both inherited and generated. A face that simply
    /// disappears from the record is a lost reference.
    pub fn redistributed(&self) -> Result<(), String> {
        for (source, targets) in &self.map {
            let accounted = if targets.is_empty() {
                self.deleted.contains(source) && !self.modified.contains_key(source)
            } else {
                self.modified.get(source) == Some(targets) && !self.deleted.contains(source)
            };
            if !accounted {
                return Err(format!("the face {source} is neither modified nor deleted"));
            }
        }
        for source in self.modified.keys().chain(self.deleted.iter()) {
            if !self.map.contains_key(source) {
                return Err(format!(
                    "the face {source} is classified but missing from the map"
                ));
            }
        }
        if let Some(target) = self
            .map
            .values()
            .flatten()
            .find(|target| self.generated.contains(target))
        {
            return Err(format!(
                "the face {target} is reported as both generated and inherited"
            ));
        }
        Ok(())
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
/// One feature chain's accepted generation over a bounded [`Cache`].
///
/// [`Rebuild::rebuild`] evaluates the chain from the latest matching checkpoint. Its product and
/// its new checkpoints are published together, and only once every operation has completed and
/// passed `evaluate`'s own checks. Until then the accepted product, the checkpoints and the cache's
/// accounting stay exactly as they were, whatever interrupted the work.
pub struct Rebuild<S> {
    cache: Cache<S>,
    source: Key,
    base: Arc<Product<S>>,
    accepted: Arc<Product<S>>,
}

// A candidate rebuild is tried on a clone: the cache's table is copied, its products are shared.
impl<S> Clone for Rebuild<S> {
    fn clone(&self) -> Self {
        Self {
            cache: self.cache.clone(),
            source: self.source,
            base: self.base.clone(),
            accepted: self.accepted.clone(),
        }
    }
}

impl<S> Rebuild<S> {
    /// A chain over `base`, keyed by `source` (the adapter, its settings and the base's own
    /// identity), keeping checkpoints every `stride` features within `limit` bytes.
    pub fn new(source: Key, base: Product<S>, limit: usize, stride: usize) -> Self {
        let base = Arc::new(base);
        Self {
            cache: Cache::new(limit, stride),
            source,
            accepted: base.clone(),
            base,
        }
    }

    /// The product of the last complete rebuild, or the base before any.
    pub fn accepted(&self) -> &S {
        &self.accepted.shape
    }

    /// The product the chain starts from.
    pub fn base(&self) -> &S {
        &self.base.shape
    }

    /// The checkpoint stride, the checkpoints held and the bytes they retain.
    pub fn stats(&self) -> (usize, usize, usize) {
        (
            self.cache.stride(),
            self.cache.checkpoints(),
            self.cache.bytes(),
        )
    }

    /// Evaluates `ops` and, only if all of them complete, accepts the product. Returns how many
    /// operations had to be evaluated: the rest came from a checkpoint.
    pub fn rebuild<E>(
        &mut self,
        ops: &[Vec<u8>],
        cancelled: impl FnMut() -> bool,
        evaluate: impl FnMut(&S, &[u8]) -> Result<Product<S>, E>,
    ) -> Result<usize, Error<E>> {
        let (product, count) =
            self.cache
                .rebuild(self.source, self.base.clone(), ops, cancelled, evaluate)?;
        self.accepted = product;
        Ok(count)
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

    /// A chain that is cancelled, whose worker crashes or whose reply is corrupt publishes
    /// nothing: the accepted product, the checkpoints and their bytes are those of the last
    /// complete rebuild, and the next complete rebuild reuses them.
    #[test]
    fn an_interrupted_rebuild_keeps_the_accepted_generation() {
        let sum = |s: &u64, b: &[u8]| {
            Ok::<_, String>(Product {
                shape: s + u64::from(b[0]),
                bytes: 8,
            })
        };
        let mut chain = Rebuild::new([7; 32], Product { shape: 0u64, bytes: 8 }, 200, 3);
        let mut ops = vec![vec![1u8]; 10];
        assert_eq!(chain.rebuild(&ops, || false, sum), Ok(10));
        assert_eq!(*chain.accepted(), 10);
        let stats = chain.stats();
        assert_eq!((stats.0, stats.1), (3, 4));
        ops[0][0] = 2;
        for failure in ["cancel", "crash", "corrupt"] {
            let mut candidate = chain.clone();
            let mut calls = 0;
            let stop = std::cell::Cell::new(false);
            let result = candidate.rebuild(
                &ops,
                || stop.get(),
                |s: &u64, b: &[u8]| {
                    calls += 1;
                    if calls == 7 {
                        match failure {
                            "cancel" => stop.set(true),
                            "crash" => return Err("worker exited without answering".to_owned()),
                            _ => return Err("the reply maps other faces".to_owned()),
                        }
                    }
                    sum(s, b)
                },
            );
            assert!(result.is_err(), "{failure}");
            assert_eq!(*candidate.accepted(), 10, "{failure}");
            assert_eq!(candidate.stats(), stats, "{failure}");
        }
        assert_eq!(chain.rebuild(&ops, || false, sum), Ok(10));
        assert_eq!(*chain.accepted(), 11);
        assert_eq!(*chain.base(), 0);
    }

    #[test]
    fn a_reply_must_account_for_every_face_it_was_given_and_returned() {
        let mut op = Correspondence::default();
        op.map.insert(1, [11].into());
        op.map.insert(2, [12, 13].into());
        op.map.insert(3, BTreeSet::new());
        op.generated.insert(14);
        op.classify();
        let before: BTreeSet<Face> = [1, 2, 3].into();
        let after: BTreeSet<Face> = [11, 12, 13, 14].into();
        assert_eq!(op.accounts_for(&before, &after), Ok(()));
        assert_eq!(op.redistributed(), Ok(()));
        // Given a face it does not map, or returning a face it never accounts for: another
        // operation's reply.
        assert!(op.accounts_for(&[1, 2, 3, 4].into(), &after).is_err());
        assert!(op.accounts_for(&before, &[11, 12, 13, 14, 15].into()).is_err());
        // A face both inherited and generated, or one lost from the classification.
        let mut twice = op.clone();
        twice.generated.insert(11);
        assert!(twice.redistributed().is_err());
        let mut lost = op.clone();
        lost.modified.remove(&1);
        assert!(lost.redistributed().is_err());
    }
}
