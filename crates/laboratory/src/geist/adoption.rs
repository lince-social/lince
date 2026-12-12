//! Atomic publication for private scenarios. All writers use this directory's lock.
//! The only visible decision is HEAD. Nothing here can publish an independent Desk edit
//! alongside a ledger. Those owners must first participate in the same transaction.
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{Digest, digest, encode};

const LIMIT: usize = 64 << 20;
const INDEX_LIMIT: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Product {
    Scene,
    Layout,
    State,
    Ledger,
    Policy,
    Evidence,
    Selection,
    Feedback,
    Matrix,
    /// Undo of the first generation keeps an immutable history without an active product.
    Empty,
    Binding,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    version: u8,
    pub parent: Option<Digest>,
    pub actor: Digest,
    pub transaction: Digest,
    pub source: Digest,
    pub products: BTreeMap<Product, Digest>,
    /// Ordered, unique resource IDs and their pinned generations.
    pub reservations: BTreeMap<u64, u64>,
}

#[derive(Debug)]
pub struct Proposal {
    pub parent: Option<Digest>,
    pub actor: Digest,
    pub transaction: Digest,
    pub source: Digest,
    pub reservations: BTreeMap<u64, u64>,
    pub products: BTreeMap<Product, Vec<u8>>,
}

impl Proposal {
    fn manifest(&self) -> Result<Manifest, String> {
        if self.products.is_empty()
            || !self.products.contains_key(&Product::Evidence)
            || self.products.values().any(Vec::is_empty)
            || self.reservations.len() > 8192
            || (!self.reservations.is_empty() && !self.products.contains_key(&Product::Ledger))
            || self
                .products
                .values()
                .try_fold(0usize, |n, v| n.checked_add(v.len()))
                .is_none_or(|n| n > LIMIT)
        {
            return Err("incomplete or oversized bundle".into());
        }
        Ok(Manifest {
            version: 1,
            parent: self.parent,
            actor: self.actor,
            transaction: self.transaction,
            source: self.source,
            reservations: self.reservations.clone(),
            products: self.products.iter().map(|(k, v)| (*k, digest(v))).collect(),
        })
    }
}

fn read(file: &Path, cap: usize) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    File::open(file)?
        .take((cap + 1) as u64)
        .read_to_end(&mut data)?;
    if data.len() > cap {
        return Err(io::Error::other("oversized branch object"));
    }
    Ok(data)
}

fn io_error(e: io::Error) -> String {
    e.to_string()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Intent,
    Stored(Product),
    Prepared,
    Head,
    Published,
    Acknowledged,
}

pub struct Branch<'a> {
    dir: &'a Path,
    // Drop releases all volatile reservations even when preparation unwinds.
    _lock: File,
}

impl<'a> Branch<'a> {
    /// Open in a host-owned directory. Never wait behind another writer on a UI thread.
    pub fn open(dir: &'a Path) -> Result<Self, String> {
        fs::create_dir_all(dir).map_err(io_error)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("lease"))
            .map_err(io_error)?;
        lock.try_lock().map_err(|e| format!("branch busy: {e}"))?;
        let branch = Self { dir, _lock: lock };
        // A prepare file cannot decide a commit. HEAD already points at either the complete
        // old tree or the complete new one. Verify it before releasing an abandoned intent.
        if let Some(hash) = branch.head()? {
            let manifest = branch.manifest(hash)?;
            for h in manifest.products.values() {
                branch.blob(*h, LIMIT)?;
            }
            branch.acknowledge(hash, manifest.transaction)?;
        }
        branch.cleanup()?;
        Ok(branch)
    }

    // Published heads form one immutable chain. A receipt is written only after
    // HEAD is durable. The next opener repairs a crash in the intervening gap
    // before allowing another writer. Thus retries need no walk of the history.
    fn receipt(&self, transaction: Digest) -> Result<Option<Digest>, String> {
        let name = format!("receipt-{}", blake3::Hash::from_bytes(transaction));
        match read(&self.dir.join(name), 32) {
            Ok(bytes) => Ok(Some(bytes.try_into().map_err(|_| "torn receipt")?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_error(e)),
        }
    }

    fn acknowledge(&self, root: Digest, transaction: Digest) -> Result<(), String> {
        match self.receipt(transaction)? {
            Some(h) if h == root => Ok(()),
            Some(_) => Err("conflicting receipt".into()),
            None => self.write(
                &format!("receipt-{}", blake3::Hash::from_bytes(transaction)),
                &root,
            ),
        }
    }

    fn cleanup(&self) -> Result<(), String> {
        for name in ["writing", "intent"] {
            match fs::remove_file(self.dir.join(name)) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(io_error(e)),
            }
        }
        Ok(())
    }

    fn sync(&self) -> Result<(), String> {
        File::open(self.dir)
            .and_then(|f| f.sync_all())
            .map_err(io_error)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.dir.join("writing");
        let mut file = File::create(&path).map_err(io_error)?;
        file.write_all(bytes).map_err(io_error)?;
        file.sync_all().map_err(io_error)?;
        fs::rename(path, self.dir.join(name)).map_err(io_error)?;
        self.sync()
    }

    fn blob(&self, hash: Digest, cap: usize) -> Result<Vec<u8>, String> {
        let name = blake3::Hash::from_bytes(hash).to_string();
        let bytes = read(&self.dir.join(name), cap).map_err(io_error)?;
        if digest(&bytes) != hash {
            return Err("branch object failed its digest".into());
        }
        Ok(bytes)
    }

    fn put(&self, bytes: &[u8]) -> Result<Digest, String> {
        let hash = digest(bytes);
        let name = blake3::Hash::from_bytes(hash).to_string();
        if self.dir.join(&name).try_exists().map_err(io_error)? {
            self.blob(hash, bytes.len())?;
        } else {
            self.write(&name, bytes)?;
        }
        Ok(hash)
    }

    pub fn head(&self) -> Result<Option<Digest>, String> {
        match read(&self.dir.join("HEAD"), 32) {
            Ok(bytes) => Ok(Some(bytes.try_into().map_err(|_| "torn branch head")?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_error(e)),
        }
    }

    pub fn manifest(&self, root: Digest) -> Result<Manifest, String> {
        let manifest: Manifest =
            serde_json::from_slice(&self.blob(root, INDEX_LIMIT)?).map_err(|e| e.to_string())?;
        if manifest.version != 1 {
            return Err("unsupported branch format".into());
        }
        Ok(manifest)
    }

    /// Pin once, then read all products using the same immutable root.
    pub fn product(&self, root: Digest, kind: Product) -> Result<Vec<u8>, String> {
        let m = self.manifest(root)?;
        self.blob(*m.products.get(&kind).ok_or("product absent")?, LIMIT)
    }

    /// The host checks current authority, source, scope and resource generations under the
    /// same lock immediately before the one durable decision. A lost answer is safe to retry.
    pub fn publish(
        &mut self,
        change: &Proposal,
        validate: impl FnOnce(&Manifest) -> Result<(), String>,
    ) -> Result<Digest, String> {
        self.commit(change, validate, |_| Ok(()))
    }

    fn commit(
        &mut self,
        change: &Proposal,
        validate: impl FnOnce(&Manifest) -> Result<(), String>,
        mut at: impl FnMut(Phase) -> Result<(), String>,
    ) -> Result<Digest, String> {
        let manifest = change.manifest()?;
        let bytes = encode(&manifest)?;
        if bytes.len() > INDEX_LIMIT {
            return Err("transaction too large".into());
        }
        let head = self.head()?;
        if let Some(root) = head {
            let current = self.manifest(root)?;
            self.acknowledge(root, current.transaction)?;
        }
        if let Some(root) = self.receipt(manifest.transaction)? {
            return if self.manifest(root)? == manifest {
                Ok(root)
            } else {
                Err("transaction ID reused with different content".into())
            };
        }
        if head != change.parent {
            return Err("the branch has advanced".into());
        }
        self.write("intent", &bytes)?;
        at(Phase::Intent)?;
        for (kind, data) in &change.products {
            self.put(data)?;
            at(Phase::Stored(*kind))?;
        }
        let root = self.put(&bytes)?;
        at(Phase::Prepared)?;
        if let Err(e) = validate(&manifest) {
            self.cleanup()?;
            return Err(e);
        }
        self.write("HEAD", &root)?;
        at(Phase::Head)?;
        self.acknowledge(root, manifest.transaction)?;
        self.cleanup()?;
        self.sync()?;
        at(Phase::Published)?;
        at(Phase::Acknowledged)?;
        Ok(root)
    }

    /// Undo is a new transaction. A later writer invalidates the expected head.
    pub fn restore(
        &mut self,
        expected: Digest,
        actor: Digest,
        transaction: Digest,
        validate: impl FnOnce(&Manifest) -> Result<(), String>,
    ) -> Result<Digest, String> {
        let current = self.manifest(expected)?;
        if current.actor != actor {
            return Err("owner changed".into());
        }
        let mut products = BTreeMap::new();
        let (source, reservations) = if let Some(parent) = current.parent {
            let old = self.manifest(parent)?;
            if old.actor != actor {
                return Err("cannot restore a different owner's generation".into());
            }
            for (kind, hash) in old.products {
                products.insert(kind, self.blob(hash, LIMIT)?);
            }
            (old.source, old.reservations)
        } else {
            products.insert(Product::Empty, vec![1]);
            products.insert(Product::Evidence, encode(&("empty", 1))?);
            (current.source, BTreeMap::new())
        };
        self.publish(
            &Proposal {
                parent: Some(expected),
                actor,
                transaction,
                source,
                products,
                reservations,
            },
            validate,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Report each phase separately. Preparation includes writing the products.
    /// The acknowledgement here follows durability. Screen latency is measured
    /// by the native harness independently.
    #[test]
    #[ignore = "100 cold and warm filesystem commits per workload in a scratch directory"]
    fn measure_durable_publication() {
        use std::time::Instant;
        for count in [1usize, 10, 100] {
            let dir = tempfile::tempdir().unwrap();
            let mut prepare = Vec::new();
            let mut decision = Vec::new();
            let mut acknowledgement = Vec::new();
            let mut reopen = Vec::new();
            let mut parent = None;
            for i in 0..=100u64 {
                let mut payload = vec![0u8; count * 4096];
                payload[..8].copy_from_slice(&i.to_le_bytes());
                let change = Proposal {
                    parent,
                    actor: [1; 32],
                    transaction: digest(&i.to_le_bytes()),
                    source: [2; 32],
                    reservations: BTreeMap::new(),
                    products: BTreeMap::from([(Product::Evidence, payload)]),
                };
                let mut b = Branch::open(dir.path()).unwrap();
                let start = Instant::now();
                let mut ready = start;
                let mut durable = start;
                let root = b
                    .commit(
                        &change,
                        |_| Ok(()),
                        |phase| {
                            match phase {
                                Phase::Prepared => ready = Instant::now(),
                                Phase::Head => durable = Instant::now(),
                                _ => (),
                            }
                            Ok(())
                        },
                    )
                    .unwrap();
                let ack = Instant::now();
                drop(b);
                let b = Branch::open(dir.path()).unwrap();
                assert_eq!(b.head().unwrap(), Some(root));
                let reopened = Instant::now();
                let times = [ready - start, durable - ready, ack - ready, reopened - ack]
                    .map(|t| t.as_nanos());
                if i == 0 {
                    println!("cold {count} pages prepare, durable, ack, reopen ns {times:?}");
                } else {
                    prepare.push(times[0]);
                    decision.push(times[1]);
                    acknowledgement.push(times[2]);
                    reopen.push(times[3]);
                }
                parent = Some(root);
            }
            for (phase, mut values) in [
                ("prepare", prepare),
                ("durable", decision),
                ("ack", acknowledgement),
                ("reopen", reopen),
            ] {
                values.sort_unstable();
                println!(
                    "{count} pages {phase} ns p50={} p95={} p99={} worst={}",
                    values[49], values[94], values[98], values[99]
                );
            }
        }
    }

    #[test]
    fn recovery_has_one_visible_decision() {
        for phase in [
            Phase::Intent,
            Phase::Stored(Product::Scene),
            Phase::Stored(Product::Ledger),
            Phase::Stored(Product::Evidence),
            Phase::Prepared,
            Phase::Head,
            Phase::Published,
            Phase::Acknowledged,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut b = Branch::open(dir.path()).unwrap();
            assert!(Branch::open(dir.path()).is_err());
            let mut p = Proposal {
                parent: None,
                actor: [1; 32],
                transaction: [2; 32],
                source: [3; 32],
                reservations: [(1, 2)].into(),
                products: [
                    (Product::Scene, vec![4]),
                    (Product::Ledger, vec![5]),
                    (Product::Evidence, vec![6]),
                ]
                .into(),
            };
            let before = b.publish(&p, |_| Ok(())).unwrap();
            p.parent = Some(before);
            p.transaction = [7; 32];
            p.products.insert(Product::Scene, vec![8]);
            p.products.insert(Product::Ledger, vec![9]);
            assert!(
                b.commit(
                    &p,
                    |_| Ok(()),
                    |s| if s == phase {
                        Err("interrupted".into())
                    } else {
                        Ok(())
                    }
                )
                .is_err()
            );
            drop(b);
            let mut b = Branch::open(dir.path()).unwrap();
            let current = b.head().unwrap().unwrap();
            let committed = matches!(phase, Phase::Head | Phase::Published | Phase::Acknowledged);
            assert_eq!(
                b.product(current, Product::Ledger).unwrap(),
                [if committed { 9 } else { 5 }]
            );
            assert_eq!(
                b.product(current, Product::Scene).unwrap(),
                [if committed { 8 } else { 4 }]
            );
            let after = b.publish(&p, |_| Ok(())).unwrap();
            assert_eq!(b.publish(&p, |_| panic!()).unwrap(), after);
            p.products.insert(Product::Ledger, vec![0]);
            assert!(b.publish(&p, |_| Ok(())).is_err());
            assert_eq!(b.head().unwrap(), Some(after));
        }
    }
}
