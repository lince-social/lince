//! Atomic publication for private scenarios. All writers use this directory's lock.
//! A private change is decided by a checksummed, durable root. For a
//! joined scene change the model journal's receipt decides. Both paths
//! repair HEAD before the scenario may be read or written again.
mod preparation;
#[cfg(test)]
mod preparation_tests;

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
    Journal,
    Native,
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
    #[cfg(test)]
    BeforeJournal,
    #[cfg(test)]
    AfterJournal,
    #[cfg(test)]
    Recorded,
    #[cfg(test)]
    Renamed,
    Head,
    Published,
    Acknowledged,
}

pub struct Branch<'a> {
    dir: &'a Path,
    // Drop releases all volatile reservations even when preparation unwinds.
    _lock: File,
    // An error during a decision can leave a visible but unconfirmed write.
    // Require recovery under a fresh lease before serving even a retry.
    awaiting_sync: bool,
    #[cfg(test)]
    interrupt: Option<Phase>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    root: Digest,
    document: [u8; 16],
    request: String,
    edit: Digest,
    seen: u64,
}

impl<'a> Branch<'a> {
    /// The fault belongs to this scratch branch, never to other running jobs.
    #[cfg(test)]
    pub(crate) fn interrupt_at(&mut self, phase: Phase) {
        self.interrupt = Some(phase);
    }

    /// Open in a host-owned directory. Never wait behind another writer on a UI thread.
    pub fn open(dir: &'a Path) -> Result<Self, String> {
        Self::recover(dir, |_| Err("reopen with the bound scene journal".into()))
    }

    /// Supply the recovered, authoritative document journal. A missing
    /// receipt after a clean reopen means the edit never committed.
    pub fn open_model<S: lince_journal::Storage, C: lince_journal::model::Chunks>(
        dir: &'a Path,
        store: &lince_journal::model::ModelStore<S, C>,
    ) -> Result<Self, String> {
        Self::recover(dir, |pending| {
            if store.document().id.pid().0.to_le_bytes() != pending.document
                || store.seen() < pending.seen
            {
                return Err("wrong or historical journal supplied for recovery".into());
            }
            let Some(receipt) = store.receipt(&pending.request) else {
                return Ok(false);
            };
            let note = journal_detail(pending.root);
            if receipt.digest != pending.edit || receipt.detail.as_deref() != Some(note.as_str()) {
                return Err("scene receipt disagrees with scenario intent".into());
            }
            Ok(true)
        })
    }

    fn recover(
        dir: &'a Path,
        resolve: impl FnOnce(&Pending) -> Result<bool, String>,
    ) -> Result<Self, String> {
        preparation::provision(dir).map_err(io_error)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("lease"))
            .map_err(io_error)?;
        lock.try_lock().map_err(|e| format!("branch busy: {e}"))?;
        let branch = Self {
            dir,
            _lock: lock,
            awaiting_sync: false,
            #[cfg(test)]
            interrupt: None,
        };
        match read(&dir.join("awaiting-scene"), INDEX_LIMIT) {
            Ok(bytes) => {
                let pending: Pending = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                let manifest = branch.prepared(pending.root)?;
                let head = branch.read_head()?;
                if !manifest.products.contains_key(&Product::Journal)
                    || (head != manifest.parent && head != Some(pending.root))
                {
                    return Err("scene intent disagrees with current branch".into());
                }
                let ops =
                    lince_journal::codec::decode(&branch.blob(manifest.products[&Product::Journal], LIMIT)?)
                        .map_err(|_| "invalid pending journal operations")?;
                let edit = lince_journal::model::Edit {
                    actor: None,
                    request: pending.request.clone().into(),
                    ops,
                };
                if edit.digest() != pending.edit {
                    return Err("pending journal operation digest mismatch".into());
                }
                if resolve(&pending)? {
                    for h in manifest.products.values() {
                        branch.blob(*h, LIMIT)?;
                    }
                    branch.write("HEAD", &pending.root)?;
                    branch.acknowledge(pending.root, manifest.transaction)?;
                } else if head == Some(pending.root) {
                    return Err("missing scene receipt for committed scenario".into());
                }
                branch.retire_join()?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_error(e)),
        }
        branch.recover_private()?;
        // The preparation alone never decides a commit. Verify all products
        // under the recovered root before releasing an abandoned intent.
        if let Some(hash) = branch.head()? {
            let manifest = branch.manifest(hash)?;
            for h in manifest.products.values() {
                branch.blob(*h, LIMIT)?;
            }
            let receipt = branch.receipt(manifest.transaction)?;
            if receipt.is_none() {
                // Either the index alone was lost, or a writer stopped after
                // rename but before its directory barrier. Confirm HEAD first.
                branch.sync()?;
                branch.acknowledge(hash, manifest.transaction)?;
            } else if receipt != Some(hash) {
                return Err("conflicting receipt".into());
            }
        }
        branch.cleanup()?;
        Ok(branch)
    }

    // A private decision occupies one fixed slot. Its name, the complete
    // immutable tree, and the previous HEAD and receipt are all durable
    // before a writer may overwrite the slot. Thus a short or torn write
    // leaves an independently recoverable predecessor. The slot includes
    // the root itself, so even a lost rename and a subsequent abandoned
    // preparation cannot hide an acknowledged decision.
    fn decision_record(root: Digest) -> [u8; 64] {
        let mut bytes = [0; 64];
        bytes[..32].copy_from_slice(&root);
        let check = blake3::derive_key("Lince Geist private branch decision v1", &root);
        bytes[32..].copy_from_slice(&check);
        bytes
    }

    fn decision_slot(&self) -> Result<File, String> {
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join("private-decision"))
            .map_err(io_error)
    }

    fn recover_private(&self) -> Result<(), String> {
        let bytes = match read(&self.dir.join("private-decision"), 64) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(io_error(e)),
        };
        if bytes.len() != 64 {
            return Ok(());
        }
        let mut root = [0; 32];
        root.copy_from_slice(&bytes[..32]);
        if bytes.as_slice() != Self::decision_record(root) {
            return Ok(());
        }
        let current = self.read_head()?;
        if current == Some(root) {
            return Ok(());
        }
        let manifest = self.prepared(root)?;
        if manifest.products.contains_key(&Product::Journal) {
            return Err("A private decision cannot commit a scene edit".into());
        }
        let prior = self.receipt(manifest.transaction)?;
        if manifest.parent != current {
            // A joined scene publication may have succeeded the last
            // private head. Its journal decision always takes precedence.
            if prior == Some(root) {
                return Ok(());
            }
            return Err("private decision does not follow the current head".into());
        }
        if prior.is_some_and(|recorded| recorded != root) {
            return Err("conflicting receipt".into());
        }
        for object in manifest.products.values() {
            self.blob(*object, LIMIT)?;
        }
        // A process can exit after the write but before sync_data. Recover
        // under the lease with a full pointer and directory barrier before
        // allowing any caller to rely on that decision.
        self.write("HEAD", &root)
    }

    // The current receipt is derived from the recovered head. A subsequent
    // prepare must sync both before replacing the decision record.
    fn receipt(&self, transaction: Digest) -> Result<Option<Digest>, String> {
        let name = format!("receipt-{}", blake3::Hash::from_bytes(transaction));
        match read(&self.dir.join(name), 32) {
            Ok(bytes) => Ok(Some(bytes.try_into().map_err(|_| "torn receipt")?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_error(e)),
        }
    }

    /// Look up a prior decision within this owner's branch. A caller must
    /// still verify the effect against the request it is acknowledging.
    pub fn published(&self, actor: Digest, transaction: Digest) -> Result<Option<Digest>, String> {
        self.head()?;
        if let Some(root) = self.receipt(transaction)? {
            let record = self.manifest(root)?;
            if record.actor != actor || record.transaction != transaction {
                return Err("conflicting receipt".into());
            }
            Ok(Some(root))
        } else {
            Ok(None)
        }
    }

    fn acknowledge(&self, root: Digest, transaction: Digest) -> Result<(), String> {
        match self.receipt(transaction)? {
            Some(h) if h == root => Ok(()),
            Some(_) => Err("conflicting receipt".into()),
            None => {
                if self.read_head()? != Some(root) {
                    return Err("Cannot index an unpublished generation".into());
                }
                // HEAD is replaced by rename and never edited in place. Link
                // its immutable, synced bytes instead of issuing two extra
                // write barriers for a second copy of the same 32 bytes.
                let index = format!("receipt-{}", blake3::Hash::from_bytes(transaction));
                if fs::hard_link(self.dir.join("HEAD"), self.dir.join(&index)).is_err() {
                    // Branches on filesystems without hard links retain the
                    // original format and durability guarantees.
                    self.write(&index, &root)?;
                }
                Ok(())
            }
        }
    }

    fn cleanup(&self) -> Result<(), String> {
        for name in preparation::SCRATCH.into_iter().chain(["intent", "prepared-head"]) {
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
        self.stage(name, bytes)?;
        self.sync()
    }

    // Every file has durable content. The last write of the preparation
    // group syncs all of its directory entries before validation can begin.
    fn stage(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.dir.join("writing");
        let mut file = File::create(&path).map_err(io_error)?;
        file.write_all(bytes).map_err(io_error)?;
        file.sync_all().map_err(io_error)?;
        fs::rename(path, self.dir.join(name)).map_err(io_error)
    }

    fn blob(&self, hash: Digest, cap: usize) -> Result<Vec<u8>, String> {
        let name = blake3::Hash::from_bytes(hash).to_string();
        let bytes = read(&self.dir.join(name), cap).map_err(io_error)?;
        if digest(&bytes) != hash {
            return Err("branch object failed its digest".into());
        }
        Ok(bytes)
    }

    #[cfg(test)]
    fn put(&self, bytes: &[u8]) -> Result<Digest, String> {
        let hash = digest(bytes);
        let name = blake3::Hash::from_bytes(hash).to_string();
        if self.dir.join(&name).try_exists().map_err(io_error)? {
            self.blob(hash, bytes.len())?;
        } else {
            self.stage(&name, bytes)?;
        }
        Ok(hash)
    }

    pub fn head(&self) -> Result<Option<Digest>, String> {
        if self.awaiting_sync {
            return Err("reopen to confirm the pending branch decision".into());
        }
        if self
            .dir
            .join("awaiting-scene")
            .try_exists()
            .map_err(io_error)?
        {
            return Err("reopen with the bound scene journal".into());
        }
        self.read_head()
    }

    fn read_head(&self) -> Result<Option<Digest>, String> {
        match read(&self.dir.join("HEAD"), 32) {
            Ok(bytes) => Ok(Some(bytes.try_into().map_err(|_| "torn branch head")?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_error(e)),
        }
    }

    /// A content address proves integrity, never publication. Until a
    /// journal intent is reconciled, *all* public reads are barred. A
    /// historical generation also needs its durable acknowledgement.
    pub fn manifest(&self, root: Digest) -> Result<Manifest, String> {
        let head = self.head()?;
        let manifest = self.prepared(root)?;
        if head != Some(root) && self.receipt(manifest.transaction)? != Some(root) {
            return Err("This generation was prepared but has no commit decision".into());
        }
        Ok(manifest)
    }

    fn prepared(&self, root: Digest) -> Result<Manifest, String> {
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
        if change.products.contains_key(&Product::Journal)
            || change
                .parent
                .map(|h| self.manifest(h))
                .transpose()?
                .is_some_and(|m| m.products.contains_key(&Product::Journal))
        {
            return Err("publish joined products through their model journal".into());
        }
        self.commit(change, validate, |_| Ok(()))
    }

    fn retire_join(&self) -> Result<(), String> {
        fs::remove_file(self.dir.join("awaiting-scene")).map_err(io_error)?;
        self.sync()
    }

    /// The scene journal is the only decision maker in this path. The
    /// prepared content and intent are durable before its guarded write.
    pub(crate) fn join<S: lince_journal::Storage, C: lince_journal::model::Chunks>(
        &mut self,
        change: &Proposal,
        store: &mut lince_journal::model::ModelStore<S, C>,
        base: lince_journal::model::Revision,
        edit: &lince_journal::model::Edit,
        validate: impl FnOnce(&Manifest) -> Result<(), String>,
    ) -> Result<Digest, String> {
        if change.products.get(&Product::Journal) != Some(&lince_journal::codec::encode(&edit.ops))
        {
            return Err("scene product disagrees with its native operations".into());
        }
        let root = self.decide(
            change,
            |branch, manifest, root| {
                if store.receipt(&edit.request).is_some() || store.revision() != base {
                    return Err(
                        "scene has changed or request already belongs to another edit".into(),
                    );
                }
                let pending = Pending {
                    root,
                    document: store.document().id.pid().0.to_le_bytes(),
                    request: edit.request.to_string(),
                    edit: edit.digest(),
                    seen: store.seen(),
                };
                branch.write("awaiting-scene", &encode(&pending)?)?;
                if let Err(error) = validate(manifest) {
                    branch.retire_join()?;
                    return Err(error);
                }
                #[cfg(test)]
                if branch.interrupt == Some(Phase::BeforeJournal) {
                    return Err("interrupted before journal decision".into());
                }
                store
                    .accept_detailed(
                        edit,
                        &lince_journal::model::Guard::whole(base),
                        Some(journal_detail(root).into()),
                    )
                    .map_err(|e| e.to_string())?;
                #[cfg(test)]
                if branch.interrupt == Some(Phase::AfterJournal) {
                    return Err("interrupted after journal decision".into());
                }
                Ok(())
            },
            |_| Ok(()),
        )?;
        if self
            .dir
            .join("awaiting-scene")
            .try_exists()
            .map_err(io_error)?
        {
            self.retire_join()?;
        }
        Ok(root)
    }

    fn commit(
        &mut self,
        change: &Proposal,
        validate: impl FnOnce(&Manifest) -> Result<(), String>,
        at: impl FnMut(Phase) -> Result<(), String>,
    ) -> Result<Digest, String> {
        self.decide(change, |_, manifest, _| validate(manifest), at)
    }

    fn decide(
        &mut self,
        change: &Proposal,
        decide: impl FnOnce(&Self, &Manifest, Digest) -> Result<(), String>,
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
        // The content-addressed manifest is also the preparation record.
        // All reservations here are volatile until the prepared-head barrier.
        // No reader can publish an object by guessing its digest. Avoid writing
        // a second copy and flushing an extra directory entry per decision.
        let root = digest(&bytes);
        // This private pointer is not a decision. Prepare and sync it with
        // the objects before the final authority check. Journal recovery
        // never consults it and still requires the native receipt.
        // Only a private publication uses the decision slot. Create the
        // name before the preparation barrier. Do not touch its contents
        // until both the barrier and the last authority check succeed.
        let decision = if manifest.products.contains_key(&Product::Journal) {
            None
        } else {
            Some(self.decision_slot()?)
        };
        self.prepare_files(root, &bytes, &manifest, change, &mut at)?;
        if let Err(e) = decide(self, &manifest, root) {
            self.cleanup()?;
            return Err(e);
        }
        self.awaiting_sync = true;
        if let Some(mut slot) = decision {
            slot.write_all(&Self::decision_record(root)).map_err(io_error)?;
            slot.sync_data().map_err(io_error)?;
            #[cfg(test)]
            at(Phase::Recorded)?;
        }
        fs::rename(self.dir.join("prepared-head"), self.dir.join("HEAD")).map_err(io_error)?;
        #[cfg(test)]
        at(Phase::Renamed)?;
        // The sealed root can rebuild a lost HEAD. A joined edit instead
        // retains its directory barrier and native journal protocol.
        if manifest.products.contains_key(&Product::Journal) {
            self.sync()?;
        }
        self.awaiting_sync = false;
        at(Phase::Head)?;
        self.acknowledge(root, manifest.transaction)?;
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

fn journal_detail(root: Digest) -> String {
    format!("geist-scenario/1/{}", blake3::Hash::from_bytes(root))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recover_on_both_sides_of_the_scene_decision() {
        use lince_journal::{
            codec,
            model::{Edit, Guard, ModelStore},
        };
        use lince_scene::{
            doc::{Definition, DefinitionKind, DocOp, Document},
            ids::{ObjectId, RevisionId},
        };
        for committed in [false, true] {
            let model = tempfile::tempdir().unwrap();
            let site = tempfile::tempdir().unwrap();
            let key = RevisionId::generate();
            let mut store = ModelStore::create_dir(model.path(), Document::new()).unwrap();
            let edit = Edit {
                actor: None,
                request: "project-recovery".into(),
                ops: vec![DocOp::Define {
                    key,
                    definition: Definition {
                        part: ObjectId::generate(),
                        name: "recovered assembly".into(),
                        kind: DefinitionKind::Part,
                        source: None,
                        requires: vec![],
                        local_only: true,
                        slots: BTreeMap::new(),
                    },
                }],
            };
            let proposal = Proposal {
                parent: None,
                actor: [1; 32],
                transaction: [2; 32],
                source: [3; 32],
                products: BTreeMap::from([
                    (Product::Evidence, vec![4]),
                    (Product::Journal, codec::encode(&edit.ops)),
                ]),
                reservations: BTreeMap::new(),
            };
            let mut branch = Branch::open_model(site.path(), &store).unwrap();
            let interrupted = branch.decide(
                &proposal,
                |b, _, root| {
                    let pending = Pending {
                        root,
                        document: store.document().id.pid().0.to_le_bytes(),
                        request: edit.request.to_string(),
                        edit: edit.digest(),
                        seen: store.seen(),
                    };
                    b.write("awaiting-scene", &encode(&pending)?)?;
                    if committed {
                        let guard = Guard::whole(store.revision());
                        store
                            .accept_detailed(&edit, &guard, Some(journal_detail(root).into()))
                            .unwrap();
                    }
                    Err("interrupted before HEAD".into())
                },
                |_| Ok(()),
            );
            assert!(interrupted.is_err());
            assert!(branch.head().is_err());
            drop(branch);
            drop(store);
            assert!(Branch::open(site.path()).is_err());
            let store = ModelStore::open_dir(model.path()).unwrap().0;
            let branch = Branch::open_model(site.path(), &store).unwrap();
            assert_eq!(branch.head().unwrap().is_some(), committed);
            assert_eq!(
                branch.receipt(proposal.transaction).unwrap(),
                branch.head().unwrap()
            );
            assert_eq!(store.document().definitions.contains_key(&key), committed);
        }
    }

    /// Report each phase separately. Preparation includes writing the products.
    /// The acknowledgement here follows durability. Screen latency is measured
    /// by the native harness independently.
    #[test]
    #[ignore = "100 cold and warm filesystem commits per workload in a scratch directory"]
    fn measure_durable_publication() {
        use std::time::Instant;
        // Keep each independent branch until every scale finishes. Removing
        // hundreds of files between scales can queue unrelated filesystem
        // work on the same device as the next adoption.
        let mut branches = Vec::with_capacity(3);
        for count in [1usize, 10, 100] {
            let dir = tempfile::tempdir().unwrap();
            let mut samples = Vec::with_capacity(101);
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
                let submitted = Instant::now();
                let mut b = Branch::open(dir.path()).unwrap();
                let start = Instant::now();
                let mut validated = None;
                let mut durable = None;
                let mut published = None;
                let root = b.commit(
                    &change,
                    |manifest| {
                        assert_eq!(manifest.source, change.source);
                        assert_eq!(manifest.actor, change.actor);
                        assert_eq!(manifest.transaction, change.transaction);
                        assert_eq!(manifest.parent, parent);
                        validated = Some(Instant::now());
                        Ok(())
                    },
                    |phase| {
                        match phase {
                            Phase::Head => durable = Some(Instant::now()),
                            Phase::Published => published = Some(Instant::now()),
                            _ => (),
                        }
                        Ok(())
                    },
                ).unwrap();
                let ack = Instant::now();
                let ready = validated.unwrap();
                let synced = durable.unwrap();
                let visible = published.unwrap();
                drop(b);
                let mut reopened = Branch::open(dir.path()).unwrap();
                assert_eq!(reopened.head().unwrap(), Some(root));
                assert_eq!(reopened.published(change.actor, change.transaction).unwrap(), Some(root));
                let recovered = Instant::now();
                assert_eq!(reopened.publish(&change, |_| panic!("retry revalidated")).unwrap(), root);
                let retried = Instant::now();
                samples.push(serde_json::json!({
                    "open_ns": (start-submitted).as_nanos(),
                    "prepare_ns": (ready-start).as_nanos(),
                    "durable_ns": (synced-ready).as_nanos(),
                    "publish_ns": (visible-synced).as_nanos(),
                    "ack_ns": (ack-ready).as_nanos(),
                    "total_ns": (ack-submitted).as_nanos(),
                    "reopen_ns": (recovered-ack).as_nanos(),
                    "retry_ns": (retried-recovered).as_nanos()
                }));
                parent = Some(root);
            }
            let cold = samples.remove(0);
            println!("GEIST_HOST {}", serde_json::json!({
                "scope":"adoption","pages":count,"bytes":count*4096,"cold":cold,
                "samples":samples,"writer":"exclusive","queue_ns":0,"conflicts":0,
                "validations":101,"recovered_receipts":101,"duplicate_retries":101
            }));
            branches.push(dir);
        }
    }

    #[test]
    fn lost_transaction_index_repairs_before_replacement_without_admitting_staged_data() {
        let dir = tempfile::tempdir().unwrap();
        let mut change = Proposal {
            parent: None,
            actor: [8; 32],
            transaction: [9; 32],
            source: [7; 32],
            reservations: BTreeMap::new(),
            products: [(Product::Evidence,vec![6;4096])].into(),
        };
        let first = {
            let mut branch = Branch::open(dir.path()).unwrap();
            branch.publish(&change, |_|Ok(())).unwrap()
        };
        // The decision already made this root durable. Simulate losing
        // only the secondary name, followed by a failed revalidation.
        let index = dir.path().join(format!("receipt-{}",blake3::Hash::from_bytes(change.transaction)));
        fs::remove_file(&index).unwrap();
        let mut branch = Branch::open(dir.path()).unwrap();
        assert_eq!(branch.published(change.actor,change.transaction).unwrap(),Some(first));
        assert_eq!(branch.publish(&change, |_|panic!("lost reply re-applied an edit")).unwrap(),first);
        let original = change.transaction;
        change.transaction = [10;32];
        change.parent = Some(first);
        change.products.insert(Product::Evidence,vec![7;4096]);
        let prepared = digest(&encode(&change.manifest().unwrap()).unwrap());
        assert!(branch.publish(&change, |_|Err("grant revoked".into())).is_err());
        assert_eq!(branch.head().unwrap(),Some(first));
        assert!(branch.manifest(prepared).is_err());
        assert!(!dir.path().join("prepared-head").exists());
        assert!(branch.published(change.actor,change.transaction).unwrap().is_none());
        let second = branch.publish(&change, |_|Ok(())).unwrap();
        assert_eq!(prepared,second);
        drop(branch);
        let recovered = Branch::open(dir.path()).unwrap();
        assert_eq!(recovered.head().unwrap(),Some(second));
        assert_eq!(recovered.published(change.actor,original).unwrap(),Some(first));
        assert_eq!(recovered.product(first,Product::Evidence).unwrap(),vec![6;4096]);
        assert_eq!(recovered.product(second,Product::Evidence).unwrap(),vec![7;4096]);
    }

    fn private_change(id: u8, parent: Option<Digest>) -> Proposal {
        Proposal {
            parent,
            actor: [1; 32],
            transaction: [id; 32],
            source: [2; 32],
            reservations: BTreeMap::new(),
            products: BTreeMap::from([(Product::Evidence, vec![id; 4096])]),
        }
    }

    #[test]
    fn lost_rename_and_overwritten_preparation_recover_the_one_validated_root() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let mut branch = Branch::open(path).unwrap();
        let first = branch.publish(&private_change(1, None), |_| Ok(())).unwrap();
        let change = private_change(2, Some(first));
        let second = branch.publish(&change, |_| Ok(())).unwrap();
        let unapproved = private_change(3, Some(second));
        let wrong = digest(&encode(&unapproved.manifest().unwrap()).unwrap());
        assert!(branch.commit(&unapproved, |_| panic!("not yet validated"), |phase| {
            if phase == Phase::Prepared { Err("stop before validation".into()) } else { Ok(()) }
        }).is_err());
        drop(branch);
        // Recreate loss of the rename and secondary receipt. Never edit a
        // hard-linked HEAD in place, or this would also change its receipt.
        let receipt = path.join(format!("receipt-{}", blake3::Hash::from_bytes(change.transaction)));
        fs::remove_file(receipt).unwrap();
        fs::remove_file(path.join("HEAD")).unwrap();
        fs::write(path.join("HEAD"), first).unwrap();
        assert_eq!(fs::read(path.join("prepared-head")).unwrap(), wrong);
        let mut branch = Branch::open(path).unwrap();
        assert_eq!(branch.head().unwrap(), Some(second));
        assert_eq!(branch.published(change.actor, change.transaction).unwrap(), Some(second));
        assert_eq!(branch.publish(&change, |_| panic!("repeated validation")).unwrap(), second);
        assert!(branch.manifest(wrong).is_err());
        assert_eq!(branch.product(first, Product::Evidence).unwrap(), vec![1; 4096]);
    }

    #[test]
    fn an_incomplete_decision_never_adopts_staged_products() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let mut branch = Branch::open(path).unwrap();
        let first = branch.publish(&private_change(1, None), |_| Ok(())).unwrap();
        let proposal = private_change(2, Some(first));
        assert!(branch.publish(&proposal, |_| Err("revoked".into())).is_err());
        drop(branch);
        let next = digest(&encode(&proposal.manifest().unwrap()).unwrap());
        let mut candidate = Branch::decision_record(next);
        let slot = path.join("private-decision");
        for bytes in [0, 1, 31, 32, 33, 63] {
            fs::write(&slot, &candidate[..bytes]).unwrap();
            let recovered = Branch::open(path).unwrap();
            assert_eq!(recovered.head().unwrap(), Some(first));
            assert!(recovered.manifest(next).is_err());
        }
        candidate[53] ^= 1;
        fs::write(&slot, candidate).unwrap();
        let recovered = Branch::open(path).unwrap();
        assert_eq!(recovered.head().unwrap(), Some(first));
        assert!(recovered.manifest(next).is_err());
        drop(recovered);
        // A pre-existing branch with only HEAD upgrades on the next commit.
        fs::remove_file(slot).unwrap();
        let mut legacy = Branch::open(path).unwrap();
        assert_eq!(legacy.publish(&proposal, |_| Ok(())).unwrap(), next);
    }

    #[test]
    fn a_stale_slot_cannot_roll_back_a_later_head_or_cross_to_another_parent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let mut branch = Branch::open(path).unwrap();
        let first = branch.publish(&private_change(1, None), |_| Ok(())).unwrap();
        let second = branch.publish(&private_change(2, Some(first)), |_| Ok(())).unwrap();
        let latest = branch.publish(&private_change(3, Some(second)), |_| Ok(())).unwrap();
        drop(branch);
        fs::write(path.join("private-decision"), Branch::decision_record(first)).unwrap();
        assert_eq!(Branch::open(path).unwrap().head().unwrap(), Some(latest));
        let invalid = private_change(4, Some(first)).manifest().unwrap();
        let other = Branch::open(path).unwrap().put(&encode(&invalid).unwrap()).unwrap();
        fs::write(path.join("private-decision"), Branch::decision_record(other)).unwrap();
        assert!(Branch::open(path).is_err());
        assert_eq!(fs::read(path.join("HEAD")).unwrap(), latest);
    }

    #[test]
    fn recovery_has_one_visible_decision() {
        for phase in [
            Phase::Intent,
            Phase::Stored(Product::Scene),
            Phase::Stored(Product::Ledger),
            Phase::Stored(Product::Evidence),
            Phase::Prepared,
            Phase::Recorded,
            Phase::Renamed,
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
            if matches!(phase, Phase::Recorded | Phase::Renamed) {
                assert!(b.head().is_err());
                assert!(b.publish(&p, |_| panic!("uncertain decision revalidated")).is_err());
            }
            drop(b);
            let mut b = Branch::open(dir.path()).unwrap();
            let current = b.head().unwrap().unwrap();
            let committed = matches!(phase, Phase::Recorded | Phase::Renamed | Phase::Head | Phase::Published | Phase::Acknowledged);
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
