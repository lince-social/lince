//! A headless Area trial. Membership is resolved on committed geometry and
//! determines which per-member hosts can accept work. The board controller
//! remains subject to the current grant, even on re-entry.

use super::{
    Access, Board, Command, Decision, Effect, Host, Limits, MS, Reason, Receipt, Rights, Window,
    membership,
};
use crate::geist::digest;
use lince_dynamics::geom::Frame;
use lince_kernel::{
    Advanced, Clock, Dim, Master, Port, PortId, SECOND, Snapshot, StepError, Stepping, Time, Ty,
    Value,
};
use lince_wire::stepping::StateHasher;
use membership::{
    Arbiter, Candidate, Change, Channel, Claim, Group, Permission, Revisions, Selection, Subject,
    Tracker, Transition, Volume, Wave,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retention {
    Forget,
    RememberFor(u64),
}

struct Member {
    generation: u64,
    visits: u32,
    host: Host,
}

/// Retention concerns memory only. Action leases and pending replies never
/// survive exit. A removed subject cannot transfer memory to a replacement.
pub struct Cohort {
    access: Access,
    retention: Retention,
    tracker: Tracker,
    live: BTreeMap<Subject, Member>,
    memory: BTreeMap<Subject, (u64, u32)>,
    entries: u32,
    first: Option<Subject>,
}

impl Cohort {
    pub fn new(access: Access, retention: Retention) -> Result<Self, Reason> {
        Host::new(access, Limits::default())?;
        Ok(Self {
            access,
            retention,
            tracker: Tracker::default(),
            live: BTreeMap::new(),
            memory: BTreeMap::new(),
            entries: 0,
            first: None,
        })
    }

    /// Use the same activation for its entry and exit, even after the
    /// member has gone. A group controller uses the original binding instead.
    pub fn member_binding(&self, subject: Subject, generation: u64) -> u64 {
        let mut key = blake3::Hasher::new();
        key.update(b"area/member/v1");
        key.update(&self.access.trial.to_le_bytes());
        key.update(&self.access.branch.to_le_bytes());
        key.update(&self.access.reset.to_le_bytes());
        key.update(&self.access.binding.to_le_bytes());
        key.update(&subject.id.to_le_bytes());
        key.update(&subject.incarnation.to_le_bytes());
        key.update(&generation.to_le_bytes());
        let mut id = [0; 8];
        id.copy_from_slice(&key.finalize().as_bytes()[..8]);
        u64::from_le_bytes(id).max(1)
    }

    pub fn host(&mut self, subject: Subject) -> Option<&mut Host> {
        self.live.get_mut(&subject).map(|member| &mut member.host)
    }

    pub fn visits(&self, subject: Subject) -> Option<u32> {
        self.live.get(&subject).map(|m| m.visits)
    }

    pub fn entries(&self) -> u32 {
        self.entries
    }

    /// Place memory survives the last occupant leaving.
    pub fn first_visitor(&self) -> Option<Subject> {
        self.first
    }

    /// Candidates have already been restricted to the delegated occurrence
    /// set. Every exit is returned to the owner for immediate cancellation.
    pub fn update(
        &mut self,
        now: u64,
        revisions: Revisions,
        area: Volume,
        mode: Selection,
        candidates: &[Candidate],
    ) -> Result<Vec<Change>, &'static str> {
        if candidates.len() > 256 {
            return Err("per-member host capacity");
        }
        let changes = self
            .tracker
            .update(now, revisions, area, mode, candidates)?;
        let available: BTreeSet<_> = candidates.iter().map(|c| c.subject).collect();
        self.memory
            .retain(|who, (until, _)| now < *until && available.contains(who));
        for c in &changes {
            if c.transient {
                continue;
            }
            match c.transition {
                Transition::Enter => {
                    let mut hash = blake3::Hasher::new();
                    hash.update(&self.access.reads);
                    hash.update(&revisions.role.to_le_bytes());
                    hash.update(&revisions.permission.to_le_bytes());
                    hash.update(&c.subject.id.to_le_bytes());
                    hash.update(&c.subject.incarnation.to_le_bytes());
                    let access = Access {
                        binding: self.member_binding(c.subject, c.generation),
                        membership: c.generation,
                        reads: *hash.finalize().as_bytes(),
                        ..self.access
                    };
                    let visits = self
                        .memory
                        .remove(&c.subject)
                        .map_or(1, |(_, n)| n.saturating_add(1));
                    let host = Host::new(access, Limits::default()).map_err(|_| "invalid grant")?;
                    self.live.insert(
                        c.subject,
                        Member {
                            generation: c.generation,
                            visits,
                            host,
                        },
                    );
                    self.entries = self.entries.saturating_add(1);
                    self.first.get_or_insert(c.subject);
                }
                Transition::Exit => {
                    if let Some(mut member) = self.live.remove(&c.subject) {
                        member.host.release(now);
                        if let Retention::RememberFor(ttl) = self.retention
                            && available.contains(&c.subject)
                        {
                            self.memory
                                .insert(c.subject, (now.saturating_add(ttl), member.visits));
                        }
                    }
                }
                Transition::Stay => {}
            }
        }
        Ok(changes)
    }

    pub fn owns(&self, id: Subject, generation: u64) -> bool {
        self.live
            .get(&id)
            .is_some_and(|m| m.generation == generation && m.host.active())
    }

    /// Verify ownership against the committed member list. The caller also
    /// checks whether the role has access to the particular receiver port.
    pub fn owns_claim(&self, id: Subject, claim: Claim) -> bool {
        self.live.get(&id).is_some_and(|m| {
            m.host.active()
                && claim.generation == m.generation
                && claim.binding == m.host.access().binding
        })
    }
}

#[derive(Clone, Copy)]
struct Body {
    at: Time,
    board: Board,
    force: f64,
    expires: Time,
    failed: bool,
}

struct Vertical {
    body: Body,
    ports: [Port; 4],
}

impl Vertical {
    fn new(board: Board) -> Self {
        Self {
            body: Body {
                at: 0,
                board,
                force: 0.0,
                expires: 0,
                failed: false,
            },
            ports: [
                Port::input(
                    "vertical force N",
                    Ty::real(Dim::MASS.times(Dim::LENGTH).per(Dim::TIME.times(Dim::TIME))),
                ),
                Port::output("height m", Ty::real(Dim::LENGTH)),
                Port::output("speed m/s", Ty::real(Dim::LENGTH.per(Dim::TIME))),
                Port::output(
                    "effective lift N",
                    Ty::real(Dim::MASS.times(Dim::LENGTH).per(Dim::TIME.times(Dim::TIME))),
                ),
            ],
        }
    }
}

impl Stepping for Vertical {
    fn name(&self) -> &str {
        "floating board"
    }
    fn clock(&self) -> Clock {
        Clock::fixed(MS)
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        Vec::new()
    }
    fn now(&self) -> Time {
        self.body.at
    }
    fn next_due(&self) -> Option<Time> {
        if self.body.failed {
            None
        } else {
            self.body.at.checked_add(MS)
        }
    }
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        if port != 0 {
            return Err(StepError::NotAnInput(port));
        }
        let invalid = StepError::WrongType {
            port,
            expected: self.ports[0].ty,
        };
        let force = value
            .as_real()
            .filter(|n| (0.0..=4.0).contains(n))
            .ok_or_else(|| invalid.clone())?;
        self.body.expires = self.body.at.checked_add(20 * MS).ok_or(invalid)?;
        self.body.force = force;
        Ok(())
    }
    fn output(&self, port: PortId) -> Option<Value> {
        if self.body.failed {
            return None;
        }
        match port {
            1 => Some(Value::Real(self.body.board.height_m)),
            2 => Some(Value::Real(self.body.board.speed_m_s)),
            3 => Some(Value::Real(self.body.force)),
            _ => None,
        }
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        let mut work = 0;
        let b = &mut self.body;
        while !b.failed && work < 4096 && t.saturating_sub(b.at) >= MS {
            if b.at >= b.expires {
                b.force = 0.0;
            }
            if b.board.step(b.force, MS).is_err() {
                b.failed = true;
                break;
            }
            if b.board.height_m < 0.0 {
                b.board.height_m = 0.0;
                b.board.speed_m_s = b.board.speed_m_s.max(0.0);
            }
            b.at += MS;
            if b.at >= b.expires {
                b.force = 0.0;
            }
            work += 1;
        }
        Advanced {
            reached: b.at,
            work,
        }
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now(),
            hash: self.state_hash(),
            state: Box::new(self.body),
        }
    }
    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let b = snapshot
            .state
            .downcast_ref::<Body>()
            .ok_or(StepError::ForeignSnapshot)?;
        if self.body.board.mass_kg != b.board.mass_kg {
            return Err(StepError::ForeignSnapshot);
        }
        self.body = *b;
        Ok(())
    }
    fn state_hash(&self) -> u64 {
        let b = self.body;
        let mut h = StateHasher::new();
        h.u64(b.at);
        h.u64(b.expires);
        h.f64(b.board.mass_kg);
        h.f64(b.board.height_m);
        h.f64(b.board.speed_m_s);
        h.f64(b.force);
        h.bytes(&[u8::from(b.failed)]);
        h.finish()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AreaEvidence {
    pub summary: String,
    pub feasible: bool,
    pub simulated_steps: u64,
    /// Listed, inside, both, either, in this order.
    pub members: [Vec<u128>; 4],
    pub member_visits: u32,
    pub room_entries: u32,
    pub delayed_reply_refused: bool,
    pub order_independent: bool,
    pub hover_error_m: f64,
    pub brake_distance_m: f64,
    pub force_n: [f64; 3],
    pub buoyancy_n: [f64; 2],
    pub drag_reaction_n: f64,
    pub transferred_kg: f64,
    pub lift_actions: Vec<Receipt>,
    pub first_visitor: u128,
    pub released_force_n: f64,
}

/// Distance needed after a sensing and actuation delay. Assumes a constant
/// approach speed during the delay and the given net braking acceleration.
pub fn stop_distance(speed_m_s: f64, acceleration: f64, delay_ns: u64) -> Option<f64> {
    let distance = speed_m_s * delay_ns as f64 * 1e-9 + speed_m_s.powi(2) / (2.0 * acceleration);
    (speed_m_s >= 0.0 && acceleration > 0.0 && acceleration.is_finite() && distance.is_finite())
        .then_some(distance)
}

pub fn area_trial() -> Result<AreaEvidence, &'static str> {
    let board = |id, x| Candidate {
        subject: Subject { id, incarnation: 1 },
        point_m: [x, 0.0, 0.9],
        listed: id != 2,
        excluded: id == 3,
        permission: Permission::Granted,
    };
    let boards = [board(1, -2.0), board(2, 0.0), board(3, 0.5)];
    let volume = |x| Volume {
        frame: Frame::new([x, 0.0], 0.0),
        z_m: 1.0,
        half_m: [1.0; 3],
        margin_m: 0.02,
    };
    let rev = |geometry| Revisions {
        geometry,
        filter: 1,
        role: 1,
        permission: 1,
    };
    let mut members: [Vec<u128>; 4] = Default::default();
    let mut order_independent = true;
    for (i, mode) in [
        Selection::Listed,
        Selection::Inside,
        Selection::Both,
        Selection::Either,
    ]
    .into_iter()
    .enumerate()
    {
        let normal = Tracker::default().update(0, rev(1), volume(0.0), mode, &boards)?;
        let mut indexed = membership::Index::default();
        for candidate in boards.into_iter().rev() {
            indexed.upsert(candidate)?;
        }
        order_independent &= normal == indexed.update(0, rev(1), volume(0.0), mode)?;
        members[i] = normal.iter().map(|c| c.subject.id).collect();
    }
    let access = Access {
        trial: 1,
        branch: 1,
        reset: 1,
        binding: 1,
        grant: 1,
        membership: 1,
        actor: 1,
        delegator: 2,
        reads: digest(b"board/v1:height,speed"),
        rights: Rights::READ.with(Rights::LIFT),
    };
    let b = boards[1].subject;
    let mut cohort =
        Cohort::new(access, Retention::RememberFor(SECOND)).map_err(|_| "admission")?;
    cohort.update(0, rev(1), volume(0.0), Selection::Inside, &boards)?;
    let host = cohort.host(b).ok_or("board unavailable")?;
    let pending = host
        .ask(
            1,
            [1; 32],
            Window {
                observed_ns: 0,
                apply_ns: 0,
                until_ns: SECOND,
                wall_deadline_ns: SECOND,
                offline: false,
                release_on_miss: false,
            },
            host.access(),
        )
        .map_err(|_| "offer failed")?;
    cohort.update(20 * MS, rev(2), volume(-2.0), Selection::Inside, &boards)?;
    cohort.update(40 * MS, rev(3), volume(0.0), Selection::Inside, &boards)?;
    let member_visits = cohort.visits(b).ok_or("reentry failed")?;
    let host = cohort.host(b).ok_or("board unavailable")?;
    let old = pending.reply(Decision::Apply(Command::Lift {
        newtons: 4.0,
        duration_ns: 20 * MS,
    }));
    let delayed_reply_refused = host
        .answer(old, 1, host.access(), 40 * MS, 0, |_| Ok(Effect::default()))
        .is_err();

    let mut clock = Master::at(40 * MS);
    let id = clock.add(Box::new(Vertical::new(Board {
        mass_kg: 0.2,
        height_m: 0.9,
        speed_m_s: 0.0,
    })));
    let read = |m: &Master, port| {
        m.domain(id)
            .and_then(|d| d.output(port))
            .and_then(Value::as_real)
            .ok_or("missing body")
    };
    let mut simulated_steps = 0;
    let mut arbiter = Arbiter::default();
    let mut lift_actions = Vec::with_capacity(100);
    let mut remaining = 100;
    let channel = Channel {
        subject: b,
        port: 0,
    };
    for event in 1..=100_u64 {
        let now = clock.now();
        let state = Board {
            mass_kg: 0.2,
            height_m: read(&clock, 1)?,
            speed_m_s: read(&clock, 2)?,
        };
        // Resolve the live centre, including the previous force interval's
        // displacement, before offering the next hold. A stale grant cannot
        // keep lifting a body which has left the active volume.
        let mut current = boards;
        current[1].point_m[2] = state.height_m;
        cohort.update(
            now,
            rev(event + 3),
            volume(0.0),
            Selection::Inside,
            &current,
        )?;
        let host = cohort.host(b).ok_or("board left its authorized volume")?;
        let mut observation = blake3::Hasher::new();
        observation.update(&now.to_le_bytes());
        observation.update(&state.height_m.to_le_bytes());
        observation.update(&state.speed_m_s.to_le_bytes());
        let r = host
            .ask(
                event,
                *observation.finalize().as_bytes(),
                Window::local(now).map_err(|_| "clock")?,
                host.access(),
            )
            .map_err(|_| "offer")?;
        let request = Command::Lift {
            newtons: state.hover(1.0),
            duration_ns: 20 * MS,
        };
        let owner = host.access();
        let result = host
            .answer(
                r.reply(Decision::Apply(request)),
                1,
                host.access(),
                now,
                0,
                |choice| {
                    let Decision::Apply(Command::Lift {
                        newtons,
                        duration_ns,
                    }) = choice
                    else {
                        return Err(Reason::Forbidden);
                    };
                    let claim = Claim {
                        binding: owner.binding,
                        generation: owner.membership,
                        priority: 1,
                        until_ns: now + duration_ns,
                        preemptible: true,
                    };
                    // Commit the exclusive lease, charge and owner input
                    // together. A rejected batch leaves no partial claim.
                    let mut leases = arbiter.clone();
                    let mut left = remaining;
                    let mut groups = [Group {
                        claim,
                        channels: vec![channel],
                    }];
                    let won = leases
                        .resolve(
                            now,
                            |receiver, old| {
                                receiver == channel
                                    && old.binding == owner.binding
                                    && old.generation == owner.membership
                            },
                            &mut groups,
                            &mut left,
                        )
                        .map_err(|_| Reason::Conflict)?;
                    if won != [(owner.binding, true)] || leases.owner(channel) != Some(claim) {
                        return Err(Reason::Busy);
                    }
                    let natural = read(&clock, 3).map_err(|_| Reason::Missing)?;
                    clock
                        .batch(&[lince_kernel::master::Input {
                            domain: id,
                            port: channel.port,
                            value: Value::Real(newtons),
                        }])
                        .map_err(|_| Reason::Rejected)?;
                    let effective = read(&clock, 3).map_err(|_| Reason::Missing)?;
                    arbiter = leases;
                    remaining = left;
                    Ok(Effect {
                        natural,
                        effective,
                        measurement: Some(effective),
                        ..Effect::default()
                    })
                },
            )
            .map_err(|_| "controller failed")?;
        if !result.accepted {
            return Err("lift refused");
        }
        lift_actions.push(result);
        simulated_steps += u64::from(clock.advance_to(now + 20 * MS).work);
        if read(&clock, 3)? != 0.0 {
            return Err("expired lift still active");
        }
    }
    let hover_error_m = (1.0 - read(&clock, 1)?).abs();
    let owner = cohort.host(b).ok_or("missing board grant")?;
    owner.release(clock.now());
    arbiter.release(owner.access().binding);
    let released_force_n = read(&clock, 3)?;
    let first_visitor = cohort.first_visitor().ok_or("missing first entry")?.id;
    let mut field = volume(0.0);
    field.frame = Frame::new([0.0; 2], std::f64::consts::FRAC_PI_2);
    let wave = |magnitude_n| Wave {
        width_m: 0.5,
        metres_per_s: 0.2,
        magnitude_n,
    };
    let point = [0.0, 0.2, 1.0];
    let mut fields = [
        (1, field.field(point, SECOND, wave(4.0))?, 5.0),
        (2, field.field(point, SECOND, wave(-3.0))?, 5.0),
    ];
    let (_, force_n) = membership::combine(&mut fields, 2.0)?;
    fields.reverse();
    order_independent &= force_n == membership::combine(&mut fields, 2.0)?.1;
    let buoyancy_n = [
        membership::buoyancy(&[(1000.0, 0.002)])?,
        membership::buoyancy(&[(1000.0, 0.001), (1200.0, 0.001)])?,
    ];
    let mut drag_reaction_n = 0.0;
    let drag = membership::drag(4.0, 0.5, 1.0, true, Some(&mut drag_reaction_n))?;
    let (mut density, mut reservoir) = (1000.0, 1.0);
    let transferred_kg = membership::exchange_mass(0.005, &mut density, 1200.0, &mut reservoir)?;
    let brake_distance_m = stop_distance(2.0, 4.0, 0).ok_or("braking model")?;
    let room_entries = cohort.entries();
    let feasible = order_independent
        && members == [vec![1], vec![2], vec![], vec![1, 2]]
        && member_visits == 2
        && room_entries == 3
        && first_visitor == b.id
        && remaining == 0
        && arbiter.owner(channel).is_none()
        && released_force_n == 0.0
        && lift_actions
            .iter()
            .all(|r| r.natural == Some(0.0) && r.measured == r.effective && r.charged == 1)
        && delayed_reply_refused
        && hover_error_m < 0.001
        && (force_n[1] - 1.0).abs() < 1e-12
        && (drag + drag_reaction_n).abs() < 1e-12
        && (buoyancy_n[1] - 21.582).abs() < 1e-12
        && (density * 0.005 + reservoir - 6.0).abs() < 1e-9;
    Ok(AreaEvidence {
        summary: format!(
            "Area · {room_entries} entries, {member_visits} visits by B · {:.2} mm hover error · {:.2} N combined",
            hover_error_m * 1000.0,
            force_n[1],
        ),
        feasible,
        simulated_steps,
        members,
        member_visits,
        room_entries,
        delayed_reply_refused,
        order_independent,
        hover_error_m,
        brake_distance_m,
        force_n,
        buoyancy_n,
        drag_reaction_n,
        transferred_kg,
        first_visitor,
        released_force_n,
        lift_actions,
    })
}
