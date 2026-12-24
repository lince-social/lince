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
    pub fn repair(&self, pick: Face) -> Option<Face> {
        match self {
            Self::Split(candidates) if candidates.contains(&pick) => Some(pick),
            Self::Exact(id) if *id == pick => Some(pick),
            _ => None,
        }
    }
}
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
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Correspondence {
    pub generated: BTreeSet<Face>,
    pub modified: BTreeMap<Face, BTreeSet<Face>>,
    pub deleted: BTreeSet<Face>,
    pub map: BTreeMap<Face, BTreeSet<Face>>,
}

impl Correspondence {
    pub fn classify(&mut self) {
        for (&source, targets) in &self.map {
            if targets.is_empty() {
                self.deleted.insert(source);
            } else {
                self.modified.insert(source, targets.clone());
            }
        }
    }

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
pub struct Rebuild<S> {
    cache: Cache<S>,
    source: Key,
    base: Arc<Product<S>>,
    accepted: Arc<Product<S>>,
}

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
    pub fn new(source: Key, base: Product<S>, limit: usize, stride: usize) -> Self {
        let base = Arc::new(base);
        Self {
            cache: Cache::new(limit, stride),
            source,
            accepted: base.clone(),
            base,
        }
    }

    pub fn accepted(&self) -> &S {
        &self.accepted.shape
    }

    pub fn base(&self) -> &S {
        &self.base.shape
    }

    pub fn stats(&self) -> (usize, usize, usize) {
        (
            self.cache.stride(),
            self.cache.checkpoints(),
            self.cache.bytes(),
        )
    }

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
        assert!(op.accounts_for(&[1, 2, 3, 4].into(), &after).is_err());
        assert!(op.accounts_for(&before, &[11, 12, 13, 14, 15].into()).is_err());
        let mut twice = op.clone();
        twice.generated.insert(11);
        assert!(twice.redistributed().is_err());
        let mut lost = op.clone();
        lost.modified.remove(&1);
        assert!(lost.redistributed().is_err());
    }
}
