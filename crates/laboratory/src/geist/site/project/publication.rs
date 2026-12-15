//! A project keeps sealed products and durable material postings in one
//! generation. The optional journal bridge stores exact editable placements
//! in the user's model. The journal receipt decides both owners' recovery.
use super::{
    Candidate, Digest, Origin, Part, Reply, Request, Selection, World, digest, execute, run,
};
use crate::geist::site::survey::to_room;
use crate::geist::{
    adoption::{Branch, Manifest, Product, Proposal},
    encode,
};
use lince_journal::{
    Storage, codec,
    model::{Chunks, Edit, ModelStore, Revision},
};
use lince_scene::{
    Pid,
    doc::{
        self, Coordinate, Definition, DefinitionKind, DocOp, Document, Occurrence, Placement, Pose,
        finish::{Feature, Shape},
    },
    ids::{DocumentId, ObjectId, RevisionId, SlotId},
};
use lince_worker::{Cancel, Launcher};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
mod author;
mod occupied;
pub use occupied::OccupiedReview;
pub use author::{DesignCommand, Finish};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    version: u16,
    source: Digest,
    world: Digest,
    receipts: Digest,
    starting_world: Digest,
    grant_epoch: u64,
}

/// Process-local proof that a sealed worker produced these exact bytes.
/// Reopening serialized evidence requires dispatching a fresh replay.
pub struct Verified(Candidate);

impl Candidate {
    pub fn verify(self, launcher: &Launcher, cancel: &Cancel) -> Result<Verified, String> {
        let replay = run(launcher, &self.input, cancel)?;
        if digest(&replay)? != digest(&self.reply)? {
            return Err("project differs from worker replay".into());
        }
        Ok(Verified(self))
    }
}

impl Verified {
    pub fn preview(
        launcher: &Launcher,
        cancel: &Cancel,
        branch: String,
        parent: Option<Digest>,
        input: Request,
    ) -> Result<Self, String> {
        let reply = run(launcher, &input, cancel)?;
        Ok(Self(Candidate {
            branch,
            parent,
            input,
            reply,
        }))
    }

    pub fn candidate(&self) -> &Candidate {
        &self.0
    }

    fn proposal(
        &self,
        branch: &Branch<'_>,
        actor: Digest,
        transaction: Digest,
    ) -> Result<Proposal, String> {
        self.0.reply.proposal(
            &self.0.input,
            branch,
            self.0.parent,
            actor,
            transaction,
            encode(&self.0.reply)?,
        )
    }

    pub fn keep(
        &self,
        branch: &mut Branch<'_>,
        actor: Digest,
        transaction: Digest,
        validate: impl FnOnce(&Manifest) -> Result<(), String>,
    ) -> Result<Digest, String> {
        let proposal = self.proposal(branch, actor, transaction)?;
        branch.publish(&proposal, validate)
    }
    pub fn review<S: Storage, C: Chunks>(
        &self,
        branch: &Branch<'_>,
        store: &ModelStore<S, C>,
        selection: Option<&Selection>,
        actor: Digest,
        transaction: Digest,
    ) -> Result<NativeReview, String> {
        self.0.reply.review_native(
            &self.0.input,
            branch,
            store,
            selection,
            self.proposal(branch, actor, transaction)?,
        )
    }
}

impl Reply {
    /// Close the worker trust boundary before enabling Keep. Raw camera
    /// frames, provider credentials and pending network work are not saved.
    pub fn prepare(&self, original: &Request) -> Result<Vec<u8>, String> {
        if self.source != digest(original)? {
            return Err("project input changed".into());
        }
        let replay = execute(original.clone(), || false)?;
        if digest(&replay)? != digest(self)? {
            return Err("project differs from its replay".into());
        }
        encode(self)
    }

    fn proposal(
        &self,
        original: &Request,
        branch: &Branch<'_>,
        parent: Option<Digest>,
        actor: Digest,
        transaction: Digest,
        state: Vec<u8>,
    ) -> Result<Proposal, String> {
        if actor == [0; 32] || transaction == [0; 32] {
            return Err("missing owner or operation identity".into());
        }
        let starting_world = digest(&original.world)?;
        if let Some(root) = parent {
            let m = branch.manifest(root)?;
            if m.actor != actor {
                return Err("scenario owner changed".into());
            }
            if !m.products.contains_key(&Product::Empty) {
                let previous = Self::load(branch, root)?;
                if digest(&previous.world)? != starting_world {
                    return Err("project no longer starts at the selected state".into());
                }
            }
        }
        let evidence = Evidence {
            version: 1,
            source: self.source,
            world: digest(&self.world)?,
            receipts: digest(&self.receipts)?,
            starting_world,
            grant_epoch: self.world.grant_epoch,
        };
        let mut products = BTreeMap::from([
            (Product::Evidence, encode(&evidence)?),
            (Product::State, state),
            (Product::Scene, encode(&self.world.parts)?),
        ]);
        let mut reservations = BTreeMap::new();
        if let Some(ledger) = &self.world.ledger {
            products.insert(Product::Ledger, encode(ledger)?);
            for lease in ledger.pending() {
                reservations.insert(lease.transaction, lease.geometry);
            }
        }
        Ok(Proposal {
            parent,
            actor,
            transaction,
            source: self.source,
            reservations,
            products,
        })
    }

    pub fn keep(
        &self,
        original: &Request,
        branch: &mut Branch<'_>,
        parent: Option<Digest>,
        actor: Digest,
        transaction: Digest,
        validate: impl FnOnce(&Manifest) -> Result<(), String>,
    ) -> Result<Digest, String> {
        let proposal = self.proposal(
            original,
            branch,
            parent,
            actor,
            transaction,
            self.prepare(original)?,
        )?;
        branch.publish(&proposal, validate)
    }

    pub fn load(branch: &Branch<'_>, head: Digest) -> Result<Self, String> {
        let manifest = branch.manifest(head)?;
        let evidence: Evidence = serde_json::from_slice(&branch.product(head, Product::Evidence)?)
            .map_err(|e| e.to_string())?;
        if evidence.version != 1 || evidence.source != manifest.source {
            return Err("unsupported scenario evidence".into());
        }
        let bytes = branch.product(head, Product::State)?;
        let reply: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        reply.world.validate()?;
        if reply.source != manifest.source
            || reply.world.grant_epoch != evidence.grant_epoch
            || digest(&reply.world)? != evidence.world
            || digest(&reply.receipts)? != evidence.receipts
            || encode(&reply)? != bytes
            || branch.product(head, Product::Scene)? != encode(&reply.world.parts)?
            || reply.world.ledger.as_ref().map(digest).transpose()?
                != manifest.products.get(&Product::Ledger).copied()
        {
            return Err("scenario products disagree".into());
        }
        if let Some(ledger) = &reply.world.ledger {
            if branch.product(head, Product::Ledger)? != encode(ledger)?
                || ledger
                    .pending()
                    .map(|l| (l.transaction, l.geometry))
                    .collect::<BTreeMap<_, _>>()
                    != manifest.reservations
            {
                return Err("scenario reservations or ledger changed".into());
            }
        } else if !manifest.reservations.is_empty() {
            return Err("reservation without inventory".into());
        }
        Ok(reply)
    }
}

/// Local confirmation object. Model operations and host boundaries are held
/// privately, so editing serialized worker output cannot grant journal access.
pub struct NativeReview {
    base: Revision,
    seen: u64,
    document: DocumentId,
    proposal: Proposal,
    edit: Edit,
}

impl NativeReview {
    pub fn operations(&self) -> &[DocOp] {
        &self.edit.ops
    }
    /// Hash the exact journal payload used for persistence and replay. This
    /// deliberately excludes the future confirmation ticket.
    pub fn operations_digest(&self) -> Digest {
        *blake3::hash(&self.proposal.products[&Product::Journal]).as_bytes()
    }
    pub fn keep<S: Storage, C: Chunks>(
        &self,
        branch: &mut Branch<'_>,
        store: &mut ModelStore<S, C>,
        validate: impl FnOnce(&Manifest, &[DocOp]) -> Result<(), String>,
    ) -> Result<Digest, String> {
        if store.document().id != self.document
            || (store.receipt(&self.edit.request).is_none() && store.seen() != self.seen)
        {
            return Err("native preview is stale".into());
        }
        branch.join(&self.proposal, store, self.base, &self.edit, |manifest| {
            validate(manifest, &self.edit.ops)
        })
    }

    fn create<S: Storage, C: Chunks>(
        mut proposal: Proposal,
        store: &ModelStore<S, C>,
        ops: Vec<DocOp>,
    ) -> Result<Self, String> {
        let mut doc = store.document().clone();
        doc::apply_all(&mut doc, &ops).map_err(|(_, e)| e.to_string())?;
        doc.validate().map_err(|e| e.to_string())?;
        let edit = Edit {
            actor: None,
            ops,
            request: format!("project-{}", blake3::Hash::from_bytes(proposal.transaction)).into(),
        };
        proposal
            .products
            .insert(Product::Journal, codec::encode(&edit.ops));
        Ok(Self {
            base: store.revision(),
            seen: store.seen(),
            document: doc.id,
            proposal,
            edit,
        })
    }

    /// Layer edits join the normal design journal and use the normal undo
    /// protocol. No private simulation is silently republished after a change
    /// to the geometry on which it was based.
    pub fn layer<S: Storage, C: Chunks>(
        branch: &Branch<'_>, store: &ModelStore<S, C>, parent: Option<Digest>,
        actor: Digest, transaction: Digest, pin: Digest, ops: Vec<DocOp>,
    ) -> Result<Self, String> {
        if actor == [0;32] || transaction == [0;32] || ops.is_empty() || branch.head()? != parent {
            return Err("The layer or design changed".into());
        }
        if let Some(head) = parent {
            let prior = branch.manifest(head)?;
            if prior.actor != actor || !prior.products.contains_key(&Product::Empty)
                || !prior.reservations.is_empty() {
                return Err("Edit a separate layer or undo its dependent site study first".into());
            }
        }
        let products = BTreeMap::from([
            (Product::Evidence, encode(&("imported-layer/1", pin, store.revision().0))?),
            (Product::Empty, vec![1]),
        ]);
        Self::create(Proposal {
            parent, actor, transaction, products, source: pin, reservations: BTreeMap::new(),
        }, store, ops)
    }

    /// Undo is also a new two-owner decision. The exact current native
    /// receipt guards against an intervening edit, including an ABA change.
    pub fn undo<S: Storage, C: Chunks>(
        branch: &Branch<'_>,
        store: &ModelStore<S, C>,
        expected: Digest,
        actor: Digest,
        transaction: Digest,
    ) -> Result<Self, String> {
        let current = branch.manifest(expected)?;
        let request = format!("project-{}", blake3::Hash::from_bytes(current.transaction));
        let receipt = store.receipt(&request).ok_or("missing native receipt")?;
        if current.actor != actor
            || actor == [0; 32]
            || transaction == [0; 32]
            || store.seen() != receipt.seq
            || store.revision() != receipt.revision
            || branch.head()? != Some(expected)
        {
            return Err("cannot undo across a changed scene, owner or inventory".into());
        }
        let ops: Vec<DocOp> = codec::decode(&branch.product(expected, Product::Journal)?)
            .map_err(|_| "invalid inverse source")?;
        let edit = Edit {
            request: request.into(),
            actor: None,
            ops,
        };
        if edit.digest() != receipt.digest {
            return Err("native operation digest mismatch".into());
        }
        let mut products = BTreeMap::new();
        let (source, reservations) = if let Some(parent) = current.parent {
            let old = branch.manifest(parent)?;
            if old.actor != actor {
                return Err("different scenario owner".into());
            }
            for key in old.products.keys().filter(|&&k| k != Product::Journal) {
                products.insert(*key, branch.product(parent, *key)?);
            }
            (old.source, old.reservations)
        } else {
            products.insert(Product::Evidence, encode(&("empty", 1))?);
            products.insert(Product::Empty, vec![1]);
            (current.source, BTreeMap::new())
        };
        Self::create(
            Proposal {
                parent: Some(expected),
                actor,
                transaction,
                source,
                reservations,
                products,
            },
            store,
            doc::inverses(&edit.ops),
        )
    }
}

fn key(doc: DocumentId, owner: &str, id: u64, role: &str) -> Result<Pid, String> {
    let hash = digest(&("scenario/1", doc.pid().0.to_le_bytes(), owner, id, role))?;
    Ok(Pid(u128::from_le_bytes(
        hash[..16].try_into().map_err(|_| "invalid identity")?,
    )
    .max(1)))
}

fn block(
    doc: DocumentId,
    world: &World,
    p: &Part,
) -> Result<(SlotId, Definition, Placement), String> {
    let slot = SlotId(key(doc, &world.owner, p.id, "placement")?);
    let id = RevisionId(key(doc, &world.owner, p.id, "revision")?);
    let part = ObjectId(key(doc, &world.owner, p.id, "object")?);
    let definition = Definition {
        part,
        name: p.name.clone().into(),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: true,
        slots: BTreeMap::new(),
    };
    let [e, n, h] = p.centre_m;
    let origin = [e, n, h - 0.5 * p.extent_m[2]];
    let mut placement = Placement::new(id, Pose::IDENTITY);
    if let Some(parent) = p.parent {
        let base = world.parts.get(&parent).ok_or("missing parent")?;
        if matches!(base.origin, Origin::Document { .. }) {
            return Err(
                "use the native mount editor to attach to an existing document part".into(),
            );
        }
        let mut at = base.centre_m;
        at[2] -= 0.5 * base.extent_m[2];
        placement.parent = Some(SlotId(key(doc, &world.owner, parent, "placement")?));
        placement.pose = Pose::at([0, 1, 2].map(|i| Coordinate::binary(origin[i] - at[i])));
    } else {
        let [x, y, z] = origin;
        let r = std::f64::consts::FRAC_1_SQRT_2;
        placement.pose = Pose::at([x, z, -y].map(Coordinate::binary)).turned_to([-r, 0., 0., r]);
    }
    placement.shape = Some(Shape {
        features: vec![Feature::Block { size: p.extent_m }],
        anchors: vec![],
    });
    Ok((slot, definition, placement))
}

fn depth(w: &World, p: &Part) -> usize {
    let mut n = 0;
    let mut next = p.parent;
    while let Some(k) = next {
        n += 1;
        next = w.parts[&k].parent;
    }
    n
}

impl Reply {
    /// Turn the validated private parts into editable, named block histories,
    /// retaining stable slot identities through replacement. Existing native
    /// selections remain with their original document owners.
    pub fn review_model<S: Storage, C: Chunks>(
        &self,
        original: &Request,
        branch: &Branch<'_>,
        store: &ModelStore<S, C>,
        parent: Option<Digest>,
        actor: Digest,
        transaction: Digest,
    ) -> Result<NativeReview, String> {
        self.review_native(
            original,
            branch,
            store,
            None,
            self.proposal(
                original,
                branch,
                parent,
                actor,
                transaction,
                self.prepare(original)?,
            )?,
        )
    }

    /// Include translations of the selected existing placements or nested
    /// occurrences. The host retains the keys and verifies its current write
    /// scope, including any dependent parts, in NativeReview::keep.
    pub fn review_selection<S: Storage, C: Chunks>(
        &self,
        original: &Request,
        branch: &Branch<'_>,
        store: &ModelStore<S, C>,
        selection: &Selection,
        parent: Option<Digest>,
        actor: Digest,
        transaction: Digest,
    ) -> Result<NativeReview, String> {
        self.review_native(
            original,
            branch,
            store,
            Some(selection),
            self.proposal(
                original,
                branch,
                parent,
                actor,
                transaction,
                self.prepare(original)?,
            )?,
        )
    }

    fn review_native<S: Storage, C: Chunks>(
        &self,
        original: &Request,
        branch: &Branch<'_>,
        store: &ModelStore<S, C>,
        selection: Option<&Selection>,
        mut proposal: Proposal,
    ) -> Result<NativeReview, String> {
        let parent = proposal.parent;
        let document = store.document();
        let mut ops = match selection {
            Some(s) => {
                // Only an accepted cutting schedule can retire a native
                // donor. An ordinary edit or a preview has no such grant.
                let mut donors = BTreeMap::new();
                for receipt in &self.receipts {
                    let super::Outcome::Plan(options) = &receipt.outcome else {
                        continue;
                    };
                    let Some(id) = options.installed else {
                        continue;
                    };
                    let layout = options
                        .candidates
                        .iter()
                        .find(|c| c.choice == id)
                        .ok_or("missing accepted cut plan")?;
                    for &part in layout.edit.remove.keys() {
                        donors.insert(part, &layout.cuts[..]);
                    }
                }
                s.changes(store, &original.world, &self.world, &donors)?
            }
            None => vec![],
        };
        let mut remove = Vec::new();
        let mut put = Vec::new();
        let old = &original.world;
        let joined = parent
            .map(|p| branch.manifest(p))
            .transpose()?
            .is_some_and(|m| {
                m.products.contains_key(&Product::Native)
                    && !m.products.contains_key(&Product::Empty)
            });
        if joined
            && branch.product(parent.ok_or("missing native parent")?, Product::Native)?
                != document.id.pid().0.to_le_bytes()
        {
            return Err("different native document".into());
        }
        for p in old.parts.values() {
            if let Origin::Document { revision, .. } = &p.origin {
                if selection.is_none() {
                    return Err(
                        "apply changes to captured occurrences through the scene owner".into(),
                    );
                }
                if !joined && *revision != store.revision().0 {
                    return Err("recapture the changed source scene before first adoption".into());
                }
            } else if joined {
                let (slot, definition, placed) = block(document.id, old, p)?;
                if document.placements.get(&slot) != Some(&placed)
                    || document.definitions.get(&placed.definition) != Some(&definition)
                {
                    return Err(format!("{} changed in the native document", p.name));
                }
                if self.world.parts.get(&p.id).map(digest).transpose()? != Some(digest(p)?) {
                    remove.push(p);
                }
            }
        }
        for p in self.world.parts.values() {
            if matches!(p.origin, Origin::Document { .. })
                && old
                    .parts
                    .get(&p.id)
                    .is_none_or(|part| !matches!(part.origin, Origin::Document { .. }))
            {
                return Err("captured occurrence absent from starting state".into());
            }
            if !matches!(p.origin, Origin::Document { .. })
                && (!joined || old.parts.get(&p.id).map(digest).transpose()? != Some(digest(p)?))
            {
                put.push(p);
            }
        }
        // Rebuild children when their parent's frame was replaced, so no
        // dangling frame is observable even inside the native journal edit.
        let mut changed: std::collections::BTreeSet<_> = remove.iter().map(|p| p.id).collect();
        if joined {
            let mut items: Vec<_> = old.parts.values().collect();
            items.sort_by_key(|p| depth(old, p));
            for p in items {
                if p.parent.is_some_and(|id| changed.contains(&id)) && changed.insert(p.id) {
                    remove.push(p);
                    if let Some(new) = self.world.parts.get(&p.id) {
                        put.push(new);
                    }
                }
            }
        }
        remove.sort_by_key(|p| std::cmp::Reverse(depth(old, p)));
        put.sort_by_key(|p| depth(&self.world, p));
        for p in remove {
            let (slot, definition, was) = block(document.id, old, p)?;
            let key = was.definition;
            ops.push(DocOp::Remove { slot, was });
            ops.push(DocOp::Undefine {
                key,
                was: definition,
            });
        }
        for p in put {
            let (slot, definition, placement) = block(document.id, &self.world, p)?;
            ops.push(DocOp::Define {
                key: placement.definition,
                definition,
            });
            ops.push(DocOp::Place { slot, placement });
        }
        proposal.products.insert(
            Product::Native,
            store.document().id.pid().0.to_le_bytes().to_vec(),
        );
        NativeReview::create(proposal, store, ops)
    }
}

// Order by actual frame dependencies. Definition nesting and frame parents
// are separate, so sorting by occurrence path length alone is insufficient.
fn frame_depth(doc: &Document, key: &Occurrence) -> Result<usize, String> {
    let mut depth = 0;
    let mut parent = Some(key.placement);
    while let Some(id) = parent {
        let p = doc.placements.get(&id).ok_or("missing placement")?;
        parent = p
            .mount
            .as_ref()
            .map_or(p.parent, |m| m.attached.then_some(m.support));
        depth += 1;
        if depth > doc::MAX_DEPTH + 1 {
            return Err("invalid frame depth".into());
        }
    }
    let mut definition = doc.placements[&key.placement].definition;
    for &slot in &key.path {
        let slots = &doc
            .definitions
            .get(&definition)
            .ok_or("missing selected definition")?
            .slots;
        let mut link = Some(slot);
        let mut count = 0;
        while let Some(id) = link {
            link = slots.get(&id).ok_or("missing sibling frame")?.parent;
            count += 1;
            if count > doc::MAX_DEPTH + 1 {
                return Err("invalid sibling depth".into());
            }
        }
        depth += count;
        definition = slots[&slot].definition;
    }
    Ok(depth)
}

fn same_point(a: [f64; 3], b: [f64; 3]) -> bool {
    a.into_iter()
        .zip(b)
        .all(|(x, y)| (x - y).abs() <= 1e-9 + 8. * f64::EPSILON * x.abs().max(y.abs()))
}

impl Selection {
    fn moves<S: Storage, C: Chunks>(
        &self,
        store: &ModelStore<S, C>,
        old: &World,
        new: &World,
    ) -> Result<Vec<DocOp>, String> {
        self.changes(store, old, new, &BTreeMap::new())
    }

    fn changes<S: Storage, C: Chunks>(
        &self,
        store: &ModelStore<S, C>,
        old: &World,
        new: &World,
        donors: &BTreeMap<u64, &[super::Cut]>,
    ) -> Result<Vec<DocOp>, String> {
        if self.seen != store.seen()
            || self.world.grant_epoch != old.grant_epoch
            || self.world.owner != old.owner
            || self.world.frame != old.frame
        {
            return Err("stale selection or changed authority".into());
        }
        let doc = store.document();
        let mut targets = Vec::new();
        let mut retire = Vec::new();
        for part in old.parts.values() {
            let Origin::Document { occurrence, .. } = &part.origin else {
                continue;
            };
            let key = self
                .occurrence(part.id)
                .ok_or("outside selected projection")?;
            let source = self
                .world
                .parts
                .get(&part.id)
                .ok_or("missing selected part")?;
            let Origin::Document {
                revision,
                occurrence: current,
            } = &source.origin
            else {
                return Err("changed selected origin".into());
            };
            let at = doc.resolve(key).map_err(|e| e.to_string())?.pose.metres();
            if *revision != store.revision().0
                || current != occurrence
                || !same_point(source.centre_m, part.centre_m)
                || doc.hidden(key)
            {
                return Err("selected occurrence changed or unavailable".into());
            }
            let Some(next) = new.parts.get(&part.id) else {
                let cuts = donors
                    .get(&part.id)
                    .ok_or("use the native owner to remove an existing occurrence")?;
                let ledger = new.ledger.as_ref().ok_or("missing donor accounting")?;
                if !same_point(source.extent_m, part.extent_m)
                    || !new.retired.contains(&part.id)
                    || !cuts.iter().any(|c| {
                        ledger.lot(c.from).is_none()
                            && new.weighed_models.get(&c.from).is_some_and(|w| {
                                w.reading.part == part.id && same_point(source.extent_m, w.extent_m)
                            })
                    })
                {
                    return Err("native donor has no matching completed lot transfer".into());
                }
                let definition = doc.resolve(key).map_err(|e| e.to_string())?.definition;
                let shape = doc
                    .definitions
                    .get(&definition)
                    .ok_or("missing donor definition")?;
                let top = &doc.placements[&key.placement];
                if !shape.slots.is_empty()
                    || !matches!(shape.kind, DefinitionKind::Part)
                    || top.mount.is_some()
                    || !top.relations.is_empty()
                    || !top.behaviors.is_empty()
                    || top.record.is_some()
                    || top.support.is_some()
                    || top.wall.is_some()
                {
                    return Err(
                        "Detach the donor from its constraints and bindings before cutting".into(),
                    );
                }
                // The inverse journal edit restores this placement and all
                // its authoring history. Never delete a shared definition.
                retire.push(if key.path.is_empty() {
                    DocOp::Remove {
                        slot: key.placement,
                        was: top.clone(),
                    }
                } else {
                    DocOp::Hide {
                        slot: key.placement,
                        path: key.path.clone(),
                        from: false,
                        to: true,
                    }
                });
                continue;
            };
            let mut allowed = part.clone();
            allowed.centre_m = next.centre_m;
            allowed.revision = next.revision;
            if allowed.stock.is_none()
                && let Some(reference) = next.stock
                && new
                    .weighed_models
                    .get(&reference.lot)
                    .is_some_and(|w| w.reading.part == part.id)
            {
                // An independent weighing attaches to the project ledger.
                // The selected document's shape and history stay native.
                allowed.stock = Some(reference);
            }
            if digest(&allowed)? != digest(next)? {
                return Err(
                    "use the native shape or relation owner for non-translation edits".into(),
                );
            }
            // An exact part's site projection is centred on its enclosing
            // box. The native pivot can be on a face or outside that box.
            let shift = to_room(
                [0, 1, 2].map(|i| next.centre_m[i] - part.centre_m[i]),
                [0.; 3],
            );
            targets.push((
                frame_depth(doc, key)?,
                key,
                [0, 1, 2].map(|i| at[i] + shift[i]),
                next.centre_m != part.centre_m,
            ));
        }
        targets.sort_by_key(|(depth, _, _, _)| *depth);
        let mut scratch = doc.clone();
        let mut ops = Vec::new();
        for (_, key, target, writable) in targets {
            let resolved = scratch.resolve(key).map_err(|e| e.to_string())?;
            if same_point(resolved.pose.metres(), target) {
                continue;
            }
            if !writable {
                return Err("moving a parent also affects an unedited selection".into());
            }
            let slot = key.placement;
            let top = &scratch.placements[&slot];
            if key.path.is_empty() && (top.mount.is_some() || !top.relations.is_empty()) {
                return Err("translate constrained parts through their mount or relation".into());
            }
            // Rotate the desired displacement into the parent frame, then
            // divide by the parent scale and its declared coordinate unit.
            let mut basis = resolved.pose;
            basis.rotation = basis
                .compose(&doc::relation::inverted(&resolved.own))
                .rotation;
            basis.scale /= resolved.own.scale;
            let unit = if key.path.is_empty() {
                scratch.pose_unit(slot).to_metres()
            } else {
                1.
            };
            let delta = doc::mount::unapply(&basis, target);
            let mut coords = resolved.own.coordinates();
            for i in 0..3 {
                if delta[i] != 0. {
                    coords[i] = Coordinate::binary(coords[i].metres + delta[i] / unit);
                }
            }
            let to = resolved.own.moved_to(coords);
            let op = if key.path.is_empty() {
                DocOp::Move {
                    slot,
                    from: resolved.own,
                    to,
                }
            } else {
                DocOp::Override {
                    slot,
                    path: key.path.clone(),
                    from: top.override_of(&key.path).copied(),
                    to: Some(to),
                }
            };
            op.apply(&mut scratch).map_err(|e| e.to_string())?;
            if !same_point(
                scratch
                    .resolve(key)
                    .map_err(|e| e.to_string())?
                    .pose
                    .metres(),
                target,
            ) {
                return Err("the target cannot be represented in its native frame".into());
            }
            ops.push(op);
        }
        ops.extend(retire);
        Ok(ops)
    }
}
