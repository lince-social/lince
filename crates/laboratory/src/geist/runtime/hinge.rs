//! A branch of an authored revolute relation. The teaching dynamics are an
//! explicit idealization. The placement, joint axis, stops and starting angle
//! come from the selected relation. No attachment is added to the document.

use super::{
    Access, Command, Decision, Effect, Host, Limits, MS, Motion, Pendulum, Policy, Reading, Reason,
    Receipt, Reply, Request, Rights, SwingClock, Welcome, Window, decode, encode,
};
use crate::geist::Digest;
use lince_scene::{
    Pid,
    doc::{DocOp, Document, Occurrence, Pose, Relation, Writer, relation},
    ids::SlotId,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Freedom {
    Observe,
    Impulse,
    Torque,
    Both,
}

impl Freedom {
    // The ticket includes the unique trial id. Keep these role ids stable
    // across a saved trial and its fork under a new grant.
    fn binding(self) -> u64 {
        match self {
            Self::Observe => 1,
            Self::Impulse => 2,
            Self::Torque => 3,
            Self::Both => 4,
        }
    }

    pub fn rights(self) -> Rights {
        Rights::READ.with(match self {
            Self::Observe => Rights::NONE,
            Self::Impulse => Rights::PUSH,
            Self::Torque => Rights::TORQUE,
            Self::Both => Rights::PUSH.with(Rights::TORQUE),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preview {
    pub at_ns: u64,
    pub motion: Motion,
    pub last_push_ns: Option<u64>,
    pub freedom: Freedom,
    pub model: Pendulum,
    pub limits: Option<[f64; 2]>,
    pub torque_nm: Option<f64>,
    pub until_ns: Option<u64>,
    pub absolute_work_j: f64,
    pub active: bool,
}

#[derive(Debug)]
pub struct Hinge {
    placement: SlotId,
    joint: String,
    model: Pendulum,
    freedom: Freedom,
    limits: Option<[f64; 2]>,
    host: Host,
    clock: SwingClock,
    hold: Option<(f64, u64)>,
    absolute_work_j: f64,
}

fn pose_bytes(hash: &mut blake3::Hasher, pose: Pose) {
    for value in pose.typed {
        hash.update(&[u8::from(value.is_some())]);
        if let Some(value) = value {
            hash.update(&value.mantissa.to_le_bytes());
            hash.update(&[value.scale]);
        }
    }
    for cell in pose.at.cell {
        hash.update(&cell.to_le_bytes());
    }
    for x in pose
        .at
        .offset
        .into_iter()
        .chain(pose.rotation)
        .chain([pose.scale])
    {
        hash.update(&x.to_le_bytes());
    }
}

fn resolve<'a>(
    doc: &'a Document,
    slot: SlotId,
    joint: &str,
) -> Result<(&'a Relation, Digest), &'static str> {
    let p = doc.placements.get(&slot).ok_or("placement unavailable")?;
    let mut matches = p.relations.iter().filter(|r| &*r.name == joint);
    let r = matches.next().ok_or("joint unavailable")?;
    if matches.next().is_some()
        || r.motion != relation::Motion::Revolute
        || p.parent != Some(r.with)
        || !doc.definitions.contains_key(&p.definition)
    {
        return Err("expected one revolute joint in the placement frame");
    }
    let parent = doc.placements.get(&r.with).ok_or("parent unavailable")?;
    if !doc.definitions.contains_key(&parent.definition) || r.with == slot {
        return Err("joint parent definition unavailable");
    }
    let mut hash = blake3::Hasher::new();
    for id in [
        doc.id.pid(),
        doc.root.pid(),
        slot.pid(),
        p.definition.pid(),
        r.with.pid(),
        parent.definition.pid(),
    ] {
        hash.update(&id.0.to_le_bytes());
    }
    for unit in [p.unit, parent.unit] {
        hash.update(&[u8::from(unit.is_some())]);
        if let Some(unit) = unit {
            if !unit.valid() {
                return Err("invalid hinge frame unit");
            }
            hash.update(&unit.metres.mantissa.to_le_bytes());
            hash.update(&[unit.metres.scale]);
        }
    }
    for pose in [p.pose, parent.pose, r.port, r.base] {
        pose_bytes(&mut hash, pose);
    }
    hash.update(&r.value.to_le_bytes());
    hash.update(&[r.writer as u8, u8::from(r.limits.is_some())]);
    if let Some(stops) = r.limits {
        hash.update(&stops.lower.to_le_bytes());
        hash.update(&stops.upper.to_le_bytes());
    }
    hash.update(joint.as_bytes());
    Ok((r, *hash.finalize().as_bytes()))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    placement: u128,
    joint: String,
    preview: Preview,
    host: Host,
}

impl Hinge {
    /// The host supplies the grant revision and authorized freedoms from the
    /// current selection. Nested paths need their own physical adapter.
    pub fn bind(
        doc: &Document,
        target: &Occurrence,
        joint: &str,
        model: Pendulum,
        freedom: Freedom,
        grant: u64,
    ) -> Result<Self, &'static str> {
        if !target.path.is_empty() {
            return Err("nested hinge requires its own adapter");
        }
        let placement = target.placement;
        let (r, reads) = resolve(doc, placement, joint)?;
        let limits = r.limits.map(|l| [l.lower, l.upper]);
        let clock = SwingClock::at(
            model,
            Motion {
                angle: r.value,
                rate: 0.0,
            },
            MS,
            0,
            limits,
        )?;
        let access = Access {
            trial: Pid::generate().0,
            branch: 1,
            reset: 1,
            binding: freedom.binding(),
            grant,
            membership: 1,
            actor: Pid::generate().0,
            delegator: doc.id.pid().0,
            reads,
            rights: freedom.rights(),
        };
        let host = Host::new(access, Limits::default()).map_err(|_| "no current grant")?;
        Ok(Self {
            placement,
            joint: joint.to_owned(),
            model,
            freedom,
            limits,
            host,
            clock,
            hold: None,
            absolute_work_j: 0.0,
        })
    }

    pub fn preview(&self) -> Preview {
        Preview {
            at_ns: self.clock.now(),
            motion: self.clock.motion(),
            last_push_ns: self.host.last_push_ns(),
            freedom: self.freedom,
            model: self.model,
            limits: self.limits,
            torque_nm: self.hold.map(|h| h.0),
            until_ns: self.hold.map(|h| h.1),
            absolute_work_j: self.absolute_work_j,
            active: self.host.active(),
        }
    }

    pub fn access(&self) -> Access {
        self.host.access()
    }

    fn validate(&mut self, doc: &Document, grant: u64) -> Result<Access, &'static str> {
        let current = self.access();
        if current.grant != grant
            || resolve(doc, self.placement, &self.joint).map(|(_, digest)| digest)
                != Ok(current.reads)
        {
            self.release();
            return Err("hinge changed or grant expired");
        }
        Ok(current)
    }

    /// Local reauthorization of the selected, unchanged relation. Switching
    /// roles cancels the old controller's pending torque, preserving the pose,
    /// velocity, spent work and cooldown. Reset is a separate operation.
    pub fn switch(
        &mut self,
        doc: &Document,
        grant: u64,
        freedom: Freedom,
    ) -> Result<(), &'static str> {
        let current = self.validate(doc, self.access().grant)?;
        let access = Access {
            trial: Pid::generate().0,
            actor: Pid::generate().0,
            binding: freedom.binding(),
            grant,
            rights: freedom.rights(),
            ..current
        };
        self.host
            .change_role(access, self.clock.now())
            .map_err(|_| "expected a fresh grant")?;
        self.hold = None;
        self.freedom = freedom;
        Ok(())
    }

    pub fn ask(
        &mut self,
        doc: &Document,
        grant: u64,
        event: u64,
        window: Window,
    ) -> Result<Request, &'static str> {
        let current = self.validate(doc, grant)?;
        let preview = self.preview();
        if window.observed_ns != preview.at_ns {
            return Err("wrong observation boundary");
        }
        let mut hash = blake3::Hasher::new();
        hash.update(&current.reads);
        hash.update(&preview.at_ns.to_le_bytes());
        hash.update(&preview.motion.angle.to_le_bytes());
        hash.update(&preview.motion.rate.to_le_bytes());
        for value in [
            preview.model.mass_kg,
            preview.model.length_m,
            preview.model.damping,
            preview.model.gravity,
            preview.torque_nm.unwrap_or_default(),
            preview.absolute_work_j,
        ] {
            hash.update(&value.to_le_bytes());
        }
        hash.update(&preview.until_ns.unwrap_or_default().to_le_bytes());
        hash.update(&preview.last_push_ns.unwrap_or(u64::MAX).to_le_bytes());
        hash.update(&event.to_le_bytes());
        self.host
            .ask(event, *hash.finalize().as_bytes(), window, current)
            .map_err(|_| "offer unavailable, retired event or request budget")
    }

    pub fn answer(
        &mut self,
        doc: &Document,
        grant: u64,
        sender: u128,
        reply: Reply,
        elapsed_ns: u64,
    ) -> Result<Receipt, &'static str> {
        let owner = self.access();
        if sender != owner.actor || reply.ticket.trial != owner.trial {
            return Err("reply belongs to another hinge activation");
        }
        let current = self.validate(doc, grant)?;
        let now = self.clock.now();
        let receipt = self
            .host
            .answer(reply, sender, current, now, elapsed_ns, |decision| {
                let mut effect = Effect::default();
                match decision {
                    Decision::Apply(Command::Impulse(j)) => {
                        effect.natural = self.clock.motion().rate;
                        effect.work_j = self.clock.impulse(j).map_err(|_| Reason::Invalid)?;
                        effect.effective = j;
                        effect.measurement = Some(self.clock.motion().rate);
                        self.absolute_work_j += effect.work_j.abs();
                    }
                    Decision::Apply(Command::Torque { nm, duration_ns }) => {
                        effect.natural = self.hold.map_or(0.0, |h| h.0);
                        self.hold = Some((nm, now + duration_ns));
                        effect.effective = nm;
                    }
                    Decision::Apply(_) => return Err(Reason::Unsupported),
                    Decision::Release => self.hold = None,
                    Decision::Pass => {}
                }
                Ok(effect)
            })
            .map_err(|_| "unauthorized, stale or conflicting reply")?;
        if !self.host.active() {
            self.hold = None;
        }
        Ok(receipt)
    }

    pub fn act(
        &mut self,
        doc: &Document,
        grant: u64,
        decision: Decision<Command>,
    ) -> Result<Receipt, &'static str> {
        let event = self
            .host
            .next_event()
            .map_err(|_| "event counter exhausted")?;
        let window = Window::local(self.clock.now()).map_err(|_| "clock exhausted")?;
        let request = self.ask(doc, grant, event, window)?;
        self.answer(doc, grant, self.access().actor, request.reply(decision), 0)
    }

    pub fn welcome(
        &mut self,
        doc: &Document,
        grant: u64,
        entered: bool,
    ) -> Result<Receipt, &'static str> {
        let r = Reading {
            entered,
            at_ns: self.clock.now(),
            last_push_ns: self.host.last_push_ns(),
        };
        let decision = match Welcome.decide(&r, &mut ())? {
            Decision::Apply(j) => Decision::Apply(Command::Impulse(j.0)),
            Decision::Pass => Decision::Pass,
            Decision::Release => Decision::Release,
        };
        self.act(doc, grant, decision)
    }

    /// Wall expiration is available even with the simulation paused.
    pub fn expire(&mut self, elapsed_ns: u64) -> Option<Receipt> {
        let result = self.host.expire(self.clock.now(), elapsed_ns);
        if !self.host.active() {
            self.hold = None;
        }
        result
    }

    pub fn advance(&mut self, duration_ns: u64) -> Result<(), &'static str> {
        let end = self
            .clock
            .now()
            .checked_add(duration_ns)
            .ok_or("clock exhausted")?;
        if !end.is_multiple_of(MS) || duration_ns / MS > 1_000_000 {
            return Err("hinge interval must use bounded 1 ms steps");
        }
        if self
            .host
            .pending()
            .is_some_and(|pending| pending.window.offline && end > pending.window.apply_ns)
        {
            return Err("offline decision must settle first");
        }
        let before = self.clock.point()?;
        let hold = self.hold;
        let work = self.absolute_work_j;
        let host = self.host.pending().map(|_| self.host.clone());
        if let Err(error) = self.run_to(end) {
            self.clock.restore(before)?;
            self.hold = hold;
            self.absolute_work_j = work;
            if let Some(host) = host {
                self.host = host;
            }
            return Err(error);
        }
        Ok(())
    }

    fn run_to(&mut self, end: u64) -> Result<(), &'static str> {
        while self.clock.now() < end {
            let (nm, expiry) = self.hold.unwrap_or((0.0, end));
            let mut next = end.min(expiry);
            if let Some(pending) = self.host.pending() {
                let until = pending.window.until_ns;
                if let Some(point) = until.checked_next_multiple_of(MS) {
                    next = next.min(point);
                }
            }
            self.absolute_work_j += self.clock.advance(nm, next - self.clock.now())?;
            if !self.absolute_work_j.is_finite() {
                return Err("hinge work overflow");
            }
            if next >= expiry {
                self.hold = None;
            }
            self.expire(0);
        }
        Ok(())
    }

    pub fn release(&mut self) {
        self.host.release(self.clock.now());
        self.hold = None;
    }

    /// Re-resolve the local coordinate at the native adoption boundary.
    pub fn checked_angle(&self, doc: &Document) -> Result<f64, &'static str> {
        if self.freedom == Freedom::Observe
            || resolve(doc, self.placement, &self.joint)?.1 != self.access().reads
        {
            return Err("hinge changed or read-only");
        }
        Ok(self.clock.motion().angle)
    }

    /// Prepare a guarded edit. It does not publish the branch or grant an edit.
    pub fn pose(&self, doc: &Document) -> Result<Vec<DocOp>, &'static str> {
        relation::pose(
            doc,
            self.placement,
            &self.joint,
            self.checked_angle(doc)?,
            Writer::Dynamics,
        )
        .map_err(|_| "pose refused by joint owner")
    }

    pub fn save(&self) -> Result<Vec<u8>, &'static str> {
        encode(
            b"HINGE001",
            &Saved {
                placement: self.placement.pid().0,
                joint: self.joint.clone(),
                preview: self.preview(),
                host: self.host.clone(),
            },
        )
    }

    /// Resume a trusted local capture under the same grant revision. An import
    /// must call reopen_authorized with an independently checked ceiling.
    pub fn reopen(doc: &Document, grant: u64, bytes: &[u8]) -> Result<Self, &'static str> {
        let saved: Saved = decode(b"HINGE001", bytes)?;
        if grant != saved.host.access().grant {
            return Err("grant changed");
        }
        Self::resume(doc, grant, saved.preview.freedom, saved)
    }

    pub fn reopen_authorized(
        doc: &Document,
        grant: u64,
        allowed: Freedom,
        bytes: &[u8],
    ) -> Result<Self, &'static str> {
        Self::resume(doc, grant, allowed, decode(b"HINGE001", bytes)?)
    }

    fn resume(
        doc: &Document,
        grant: u64,
        allowed: Freedom,
        saved: Saved,
    ) -> Result<Self, &'static str> {
        let p = saved.preview;
        if !allowed.rights().contains(p.freedom.rights())
            || !p.at_ns.is_multiple_of(MS)
            || !p.absolute_work_j.is_finite()
            || p.absolute_work_j < 0.0
            || p.last_push_ns != saved.host.last_push_ns()
            || p.active != saved.host.active()
            || p.last_push_ns
                .is_some_and(|last| last > p.at_ns || !last.is_multiple_of(MS))
        {
            return Err("invalid saved action or authority");
        }
        let target = Occurrence::top(SlotId(Pid(saved.placement)));
        let mut live = Self::bind(doc, &target, &saved.joint, p.model, p.freedom, grant)?;
        if live.limits != p.limits || !saved.host.valid_for_restore(Limits::default(), p.at_ns) {
            return Err("limits or budget changed");
        }
        let access = live.host.access();
        live.host = saved.host;
        live.host
            .reissue(access, p.at_ns)
            .map_err(|_| "source changed")?;
        live.clock = SwingClock::at(p.model, p.motion, MS, p.at_ns, p.limits)?;
        live.hold = match (p.torque_nm, p.until_ns) {
            (None, None) => None,
            (Some(nm), Some(end))
                if p.freedom.rights().contains(Rights::TORQUE)
                    && live.host.active()
                    && nm.abs() <= Limits::default().torque_nm
                    && end > p.at_ns
                    && end.is_multiple_of(MS)
                    && end - p.at_ns <= Limits::default().max_duration_ns =>
            {
                Some((nm, end))
            }
            _ => return Err("invalid saved torque"),
        };
        live.absolute_work_j = p.absolute_work_j;
        Ok(live)
    }
}
