//! The host can explicitly authorize a redesign at the same Desk. A normal placement
//! delegation alone never exposes a relation writer. The worker only proposes Changes.
//! Preview, Keep and the inverse all use the document owner's operations.
use super::*;
use crate::model::Read;
use lince_scene::doc::relation::{self, Relation};

#[derive(Clone, Debug)]
pub enum Change {
    Move(SlotId, Box<Pose>),
    Drive(SlotId, Text, f64),
    /// Native adoption of the coordinate of a locally simulated branch.
    /// A delegate cannot claim to be the document's dynamics owner.
    KeepPose(SlotId, Text, f64),
    AddJoint(SlotId, Box<Relation>),
    RemoveJoint(SlotId, Text),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Placement,
    Coordinate,
    Topology,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boundary {
    pub branch: [u8; 32],
    pub epoch: u64,
    pub step: u64,
    pub grant: u64,
}

/// Host-held. A provider cannot replace the captured read position, author or slot set.
pub struct DesignOffer {
    base: Revision,
    seen: u64,
    request: Text,
    actor: Option<Pid>,
    targets: Vec<SlotId>,
    allowed: Vec<Permission>,
    at: Boundary,
}

pub struct Prepared {
    at: Boundary,
    edit: Edit,
    guard: Guard,
    detail: Text,
    changed: Vec<SlotId>,
    preview: doc::Document,
}

impl Prepared {
    pub fn preview(&self) -> &doc::Document {
        &self.preview
    }

    pub fn request(&self) -> &str {
        &self.edit.request
    }

    pub fn operations(&self) -> &[DocOp] {
        &self.edit.ops
    }

    /// Let the native host retain an inverse in the very same durable record.
    /// Keep the branch and read-set fingerprint for retry validation.
    pub fn with_local_note(mut self, note: &str) -> Result<Self, Refused> {
        if self.edit.actor.is_some()
            || note.is_empty()
            || self.detail.contains('#')
            || self.detail.len() + 1 + note.len() > crate::model::store::MAX_DETAIL
        {
            return Err(Refused::Unavailable);
        }
        self.detail = format!("{}#{note}", self.detail).into();
        Ok(self)
    }
}

impl Desk {
    /// Minted by the host before asking for work. Use the ID of an outstanding Desk request
    /// for delegated work. Native interaction has no outstanding network request.
    pub fn offer_design<S: Storage, C: Chunks>(
        &self,
        store: &ModelStore<S, C>,
        pending: Option<&str>,
        targets: Vec<SlotId>,
        allowed: Vec<Permission>,
        at: Boundary,
    ) -> Result<DesignOffer, Refused> {
        if at.grant == 0
            || targets.is_empty()
            || targets.len() > MAX_SCOPE
            || allowed.len() > 3
            || targets
                .iter()
                .any(|slot| !store.document().placements.contains_key(slot))
        {
            return Err(Refused::Unavailable);
        }
        let (request, actor) = match pending {
            None => (new_request(), None),
            Some(key) => {
                let ask = self
                    .pending
                    .iter()
                    .find(|a| &*a.request == key)
                    .ok_or(Refused::Expired)?;
                let d = self
                    .delegation(&ask.delegation)
                    .ok_or(Refused::NoDelegation)?;
                if d.revoked || d.actor != ask.actor {
                    return Err(Refused::Revoked);
                }
                if d.left() == 0 {
                    return Err(Refused::Spent);
                }
                if ask.offer.revision != store.revision()
                    || ask.offer.seen != store.seen()
                    || targets
                        .iter()
                        .any(|s| !ask.offer.targets.iter().any(|t| t.slot == *s))
                    || self.room_of(&ask.delegation).is_some()
                {
                    return Err(Refused::Unavailable);
                }
                (ask.request.clone(), Some(ask.actor))
            }
        };
        Ok(DesignOffer {
            request,
            actor,
            targets,
            allowed,
            at,
            base: store.revision(),
            seen: store.seen(),
        })
    }

    /// Publish once. Even a joint edit followed by its solved pose is a single guarded edit.
    /// Losing the boundary requires another preview. An acknowledged retry is read-only.
    pub fn keep_design<S: Storage, C: Chunks>(
        &mut self,
        store: &mut ModelStore<S, C>,
        prepared: &Prepared,
        now: Boundary,
    ) -> Result<Done, Refused> {
        let edit = &prepared.edit;
        if let Some(done) = self
            .history
            .iter()
            .find(|d| d.receipt.request == edit.request)
        {
            if edit.digest() != done.receipt.digest
                || done.receipt.detail.as_ref() != Some(&prepared.detail)
                || store.receipt(&edit.request) != Some(&done.receipt)
            {
                return Err(Refused::Invalid("the design request changed"));
            }
            return Ok(done.clone());
        }
        if prepared.at != now {
            return Err(Refused::Expired);
        }
        let agent = if let Some(actor) = edit.actor {
            let index = self
                .delegations
                .iter()
                .position(|d| d.actor == actor)
                .ok_or(Refused::NoDelegation)?;
            let d = &self.delegations[index];
            if d.revoked {
                return Err(Refused::Revoked);
            }
            if d.left() == 0 {
                return Err(Refused::Spent);
            }
            if !self
                .pending
                .iter()
                .any(|a| a.request == edit.request && a.delegation == d.id && a.actor == actor)
            {
                return Err(Refused::Expired);
            }
            for slot in &prepared.changed {
                if !d.covers(store.document(), *slot) {
                    return Err(Refused::OutOfScope(*slot));
                }
            }
            Some(index)
        } else {
            None
        };
        if let Some(receipt) = store.receipt(&edit.request)
            && receipt.detail.as_ref() != Some(&prepared.detail)
        {
            return Err(Refused::Invalid("the design request changed"));
        }
        let started = Instant::now();
        let accepted = store
            .accept_detailed(edit, &prepared.guard, Some(prepared.detail.clone()))
            .map_err(Refused::Store)?;
        if accepted.receipt.detail.as_ref() != Some(&prepared.detail) {
            return Err(Refused::Invalid("the design request changed"));
        }
        let done = Done {
            receipt: accepted.receipt,
            delegation: agent.map(|i| self.delegations[i].id.clone()),
            created: Vec::new(),
            changed: prepared.changed.clone(),
            ops: edit.ops.clone(),
            undone_by: None,
            undoes: None,
            commit_us: started.elapsed().as_micros().try_into().unwrap_or(u64::MAX),
        };
        self.pending.retain(|a| a.request != edit.request);
        self.record(agent, done)
    }
}

impl DesignOffer {
    /// Rebuild off the live path. Keep the whole base pin for topology, negative spatial
    /// reads and other dependencies without field coverage. Preserve older explicit reads.
    pub fn prepare<S: Storage, C: Chunks>(
        self,
        store: &ModelStore<S, C>,
        changes: &[Change],
        dependencies: &[Read],
    ) -> Result<Prepared, Refused> {
        if self.base != store.revision()
            || self.seen != store.seen()
            || changes.is_empty()
            || changes.len() > 256
            || dependencies.len() > 4096
        {
            return Err(Refused::Unavailable);
        }
        let mut preview = store.document().clone();
        let mut ops = Vec::new();
        let mut changed = Vec::new();
        for change in changes {
            let (target, permission) = match change {
                Change::Move(s, _) => (*s, Permission::Placement),
                Change::Drive(s, _, _) | Change::KeepPose(s, _, _) => (*s, Permission::Coordinate),
                Change::AddJoint(s, _) | Change::RemoveJoint(s, _) => (*s, Permission::Topology),
            };
            if !self.targets.contains(&target) || !self.allowed.contains(&permission) {
                return Err(Refused::OutOfScope(target));
            }
            let existing = preview
                .placements
                .get(&target)
                .ok_or(Refused::Unavailable)?;
            let next = match change {
                Change::Move(_, to)
                    if to.valid() && existing.relations.is_empty() && existing.mount.is_none() =>
                {
                    vec![DocOp::Move {
                        slot: target,
                        from: existing.pose,
                        to: **to,
                    }]
                }
                Change::Drive(_, name, value) if value.is_finite() => {
                    relation::pose(&preview, target, name, *value, relation::Writer::Author)
                        .map_err(|_| Refused::Unavailable)?
                }
                Change::KeepPose(_, name, value)
                    if self.actor.is_none() && changes.len() == 1 && value.is_finite() =>
                {
                    relation::pose(&preview, target, name, *value, relation::Writer::Dynamics)
                        .map_err(|_| Refused::Unavailable)?
                }
                Change::AddJoint(_, joint)
                    if joint.port.valid()
                        && joint.base.valid()
                        && joint.value.is_finite()
                        && joint.motion.is_joint()
                        && joint.writer == relation::Writer::Author =>
                {
                    if !self.targets.contains(&joint.with) {
                        return Err(Refused::OutOfScope(joint.with));
                    }
                    relation::add(&preview, target, joint.as_ref().clone())
                        .map_err(|_| Refused::Unavailable)?
                }
                Change::RemoveJoint(_, name) => {
                    let mut joints = existing.relations.clone();
                    let i = joints
                        .iter()
                        .position(|j| j.name == *name && j.motion.is_joint())
                        .ok_or(Refused::Unavailable)?;
                    let other = joints[i].with;
                    if !self.targets.contains(&other) {
                        return Err(Refused::OutOfScope(other));
                    }
                    joints.remove(i);
                    relation::edit(&preview, target, joints, None)
                        .map_err(|_| Refused::Unavailable)?
                }
                _ => return Err(Refused::Unavailable),
            };
            doc::apply_all(&mut preview, &next).map_err(|_| Refused::Unavailable)?;
            ops.extend(next);
            if !changed.contains(&target) {
                changed.push(target);
            }
        }
        preview.validate().map_err(|_| Refused::Unavailable)?;
        let edit = Edit {
            request: self.request,
            actor: self.actor,
            ops,
        };
        let mut guard = Guard::of(&edit, self.seen);
        guard.revision = Some(self.base);
        for read in dependencies {
            if read.seen > self.seen {
                return Err(Refused::Invalid("a dependency was read after dispatch"));
            }
            if let Some(r) = guard.reads.iter_mut().find(|r| r.field == read.field) {
                r.seen = r.seen.min(read.seen);
            } else {
                guard.reads.push(read.clone());
            }
        }
        store.check(&guard).map_err(Refused::Store)?;

        // The store authenticates the edit itself. Bind its receipt to the rest of the
        // proposal too, so a plain move or a preview for another branch cannot claim it.
        let mut bytes = b"design/1".to_vec();
        let mut w = Writer { buf: &mut bytes };
        put_hash(&mut w, &self.base.0);
        w.var(self.seen);
        w.bytes(&self.at.branch);
        w.var(self.at.epoch);
        w.var(self.at.step);
        w.var(self.at.grant);
        w.put(&guard.reads);
        let detail = Text::from(format!("design/1/{}", blake3::hash(&bytes)));
        Ok(Prepared {
            at: self.at,
            edit,
            guard,
            detail,
            changed,
            preview,
        })
    }
}
