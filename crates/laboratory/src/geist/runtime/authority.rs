//! One serial owner and one outstanding offer per activated role. A reply
//! names a decision. It cannot replace the host's reads, grant or budget.

use super::{Decision, MS};
use crate::geist::Digest;
use lince_kernel::{SECOND, Stamp};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub const RECENT: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Command {
    /// Positive about the local joint axis. N·m·s.
    Impulse(f64),
    /// Positive about the local joint axis. N·m on [start, expiry).
    Torque { nm: f64, duration_ns: u64 },
    /// Resolve a four-pulse sequence at the driver.
    Greet,
    /// Vertical force, N, in the trial's world frame.
    Lift { newtons: f64, duration_ns: u64 },
    /// Appearance only. Does not energize a driver.
    Glow { duration_ns: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quantity {
    AngularImpulse,
    Torque,
    VerticalForce,
    Sequence,
    Lens,
}

impl Command {
    pub fn quantity(self) -> Quantity {
        match self {
            Self::Impulse(_) => Quantity::AngularImpulse,
            Self::Torque { .. } => Quantity::Torque,
            Self::Lift { .. } => Quantity::VerticalForce,
            Self::Greet => Quantity::Sequence,
            Self::Glow { .. } => Quantity::Lens,
        }
    }

    pub fn interval(self) -> Option<u64> {
        match self {
            Self::Impulse(_) => None,
            Self::Greet => Some(800 * MS),
            Self::Torque { duration_ns, .. }
            | Self::Lift { duration_ns, .. }
            | Self::Glow { duration_ns } => Some(duration_ns),
        }
    }

    pub fn value(self) -> f64 {
        match self {
            Self::Impulse(j) => j,
            Self::Torque { nm, .. } => nm,
            Self::Lift { newtons, .. } => newtons,
            Self::Greet | Self::Glow { .. } => 1.0,
        }
    }
}

/// Resolve by intersection on activation. State and action permissions are
/// separate. A grant covering an entire actor never widens the current offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rights(u8);

impl Rights {
    pub const NONE: Self = Self(0);
    pub const READ: Self = Self(1);
    pub const PUSH: Self = Self(2);
    pub const TORQUE: Self = Self(4);
    pub const DRIVER: Self = Self(8);
    pub const LIFT: Self = Self(16);
    pub const LENS: Self = Self(32);

    pub const fn and(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    pub const fn contains(self, other: Self) -> bool {
        self.and(other).0 == other.0
    }

    pub fn permits(self, command: Command) -> bool {
        self.contains(match command.quantity() {
            Quantity::AngularImpulse => Self::PUSH,
            Quantity::Torque => Self::TORQUE,
            Quantity::Sequence => Self::DRIVER,
            Quantity::VerticalForce => Self::LIFT,
            Quantity::Lens => Self::LENS,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LimitPolicy {
    Refuse,
    Saturate,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub impulse_nm_s: f64,
    pub torque_nm: f64,
    pub lift_n: f64,
    pub max_duration_ns: u64,
    pub cadence_ns: u64,
    pub cooldown_ns: u64,
    pub max_actions: u32,
    pub max_requests: u32,
    pub excessive: LimitPolicy,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            impulse_nm_s: 0.2,
            torque_nm: 0.5,
            lift_n: 4.0,
            max_duration_ns: SECOND,
            cadence_ns: MS,
            cooldown_ns: 5 * SECOND,
            max_actions: 4096,
            max_requests: 8192,
            excessive: LimitPolicy::Refuse,
        }
    }
}

impl Limits {
    fn valid(self) -> bool {
        self.cadence_ns > 0
            && [self.impulse_nm_s, self.torque_nm, self.lift_n]
                .into_iter()
                .all(|x| x.is_finite() && x >= 0.0)
    }

    fn bound(self, c: Command, now: u64) -> Result<Command, Reason> {
        if let Some(dt) = c.interval()
            && (dt == 0
                || dt > self.max_duration_ns
                || !dt.is_multiple_of(self.cadence_ns)
                || now.checked_add(dt).is_none())
        {
            return Err(Reason::Duration);
        }
        let check = |value: f64, limit: f64| {
            if !value.is_finite() {
                Err(Reason::Invalid)
            } else if value.abs() <= limit {
                Ok(value)
            } else if self.excessive == LimitPolicy::Saturate {
                Ok(value.clamp(-limit, limit))
            } else {
                Err(Reason::Range)
            }
        };
        Ok(match c {
            Command::Impulse(j) => Command::Impulse(check(j, self.impulse_nm_s)?),
            Command::Torque { nm, duration_ns } => Command::Torque {
                nm: check(nm, self.torque_nm)?,
                duration_ns,
            },
            Command::Lift {
                newtons,
                duration_ns,
            } => Command::Lift {
                newtons: check(newtons, self.lift_n)?,
                duration_ns,
            },
            other => other,
        })
    }
}

/// Stable identifiers and the revision closure of the fields actually used.
/// The owner re-resolves them immediately before commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Access {
    pub trial: u128,
    pub branch: u64,
    pub reset: u64,
    pub binding: u64,
    pub grant: u64,
    pub membership: u64,
    pub actor: u128,
    pub delegator: u128,
    pub reads: Digest,
    pub rights: Rights,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub trial: u128,
    pub branch: u64,
    pub reset: u64,
    pub binding: u64,
    pub grant: u64,
    pub membership: u64,
    pub sequence: u64,
}

/// Elapsed wall time belongs to the job host. Simulated expiry is exclusive.
/// Offline trials can wait at a boundary without extending the wall budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub observed_ns: u64,
    pub apply_ns: u64,
    pub until_ns: u64,
    pub wall_deadline_ns: u64,
    pub offline: bool,
    pub release_on_miss: bool,
}

impl Window {
    pub fn local(now: u64) -> Result<Self, Reason> {
        Ok(Self {
            observed_ns: now,
            apply_ns: now,
            until_ns: now.checked_add(1).ok_or(Reason::Clock)?,
            wall_deadline_ns: u64::MAX,
            offline: true,
            release_on_miss: false,
        })
    }

    fn expired(self, now: u64, elapsed: u64) -> bool {
        now >= self.until_ns
            || elapsed >= self.wall_deadline_ns
            || self.offline && now > self.apply_ns
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub ticket: Ticket,
    pub event: u64,
    pub observation: Digest,
    pub offer: Rights,
    pub remaining: u32,
    pub window: Window,
    pub limits: Limits,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub ticket: Ticket,
    pub observation: Digest,
    pub decision: Decision<Command>,
}

impl Reply {
    /// The authenticated transport identifies the sender separately. Never
    /// accept a grant or costs supplied by the responder.
    pub fn from_message(bytes: &[u8]) -> Result<Self, Reason> {
        if bytes.len() > 2048 {
            return Err(Reason::Budget);
        }
        let candidate: Self = super::decode(b"REPLY001", bytes).map_err(|_| Reason::Invalid)?;
        Ok(candidate)
    }

    pub fn message(self) -> Result<Vec<u8>, Reason> {
        if matches!(self.decision, Decision::Apply(c) if !c.value().is_finite()) {
            return Err(Reason::Invalid);
        }
        super::encode(b"REPLY001", &self).map_err(|_| Reason::Invalid)
    }
}

impl Request {
    pub fn reply(self, decision: Decision<Command>) -> Reply {
        Reply {
            ticket: self.ticket,
            observation: self.observation,
            decision,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reason {
    Applied,
    Saturated,
    Passed,
    Released,
    Rejected,
    Retired,
    Changed,
    WrongSender,
    Forbidden,
    Unsupported,
    Superseded,
    Expired,
    Clock,
    Range,
    Invalid,
    Duration,
    Busy,
    Budget,
    Cooldown,
    Conflict,
    Missing,
    Exhausted,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub natural: f64,
    pub effective: f64,
    pub work_j: f64,
    /// A pending physical response is distinct from a measured zero.
    pub measurement: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub ticket: Ticket,
    pub observation: Digest,
    pub actor: u128,
    pub event: u64,
    pub payload: Digest,
    pub at_ns: u64,
    pub accepted: bool,
    pub reason: Reason,
    pub decision: Decision<Command>,
    pub applied: Option<Command>,
    pub expires_ns: Option<u64>,
    pub natural: Option<f64>,
    pub effective: Option<f64>,
    pub work_j: f64,
    pub measured: Option<f64>,
    pub charged: u32,
}

impl Receipt {
    pub fn stamp(&self, source: u32) -> Stamp {
        Stamp::new(self.at_ns, 1, source)
    }
}

fn payload(decision: Decision<Command>) -> Digest {
    let mut hash = blake3::Hasher::new();
    match decision {
        Decision::Pass => {
            hash.update(&[0]);
        }
        Decision::Release => {
            hash.update(&[1]);
        }
        Decision::Apply(command) => {
            hash.update(&[2, command.quantity() as u8]);
            hash.update(&command.value().to_le_bytes());
            hash.update(&command.interval().unwrap_or_default().to_le_bytes());
        }
    }
    *hash.finalize().as_bytes()
}

/// Capacity is reserved when activated, including a lane for cancellation.
/// A pending slot reserves one of the remaining actions. There is no way to
/// spend that reservation through a second outstanding request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Host {
    access: Access,
    limits: Limits,
    requests: u32,
    actions: u32,
    last_event: Option<u64>,
    last_push_ns: Option<u64>,
    pending: Option<Request>,
    recent: VecDeque<Receipt>,
    active: bool,
}

impl Access {
    fn valid(self) -> bool {
        self.rights.contains(Rights::READ)
            && self.rights.0 & !0b11_1111 == 0
            && self.grant != 0
            && self.binding != 0
            && self.actor != 0
            && self.delegator != 0
            && self.trial != 0
    }

    fn ticket(self, sequence: u32) -> Ticket {
        Ticket {
            trial: self.trial,
            branch: self.branch,
            reset: self.reset,
            binding: self.binding,
            grant: self.grant,
            membership: self.membership,
            sequence: u64::from(sequence),
        }
    }
}

impl Host {
    pub fn new(access: Access, limits: Limits) -> Result<Self, Reason> {
        if !access.valid() {
            return Err(Reason::Forbidden);
        }
        if !limits.valid() {
            return Err(Reason::Invalid);
        }
        Ok(Self {
            access,
            limits,
            requests: 0,
            actions: 0,
            last_event: None,
            last_push_ns: None,
            pending: None,
            recent: VecDeque::with_capacity(RECENT),
            active: true,
        })
    }

    pub(super) fn valid_for_restore(&self, limits: Limits, now: u64) -> bool {
        self.access.valid() && self.limits == limits
            && (self.requests == 0) == self.last_event.is_none()
            && self.last_push_ns.is_none_or(|t| self.actions > 0 && t <= now)
            && self.pending.is_none_or(|r| {
                self.active && r.ticket == self.access.ticket(self.requests)
                    && Some(r.event) == self.last_event
                    && r.window.observed_ns <= now
                    && r.window.observed_ns <= r.window.apply_ns
                    && r.window.apply_ns < r.window.until_ns
                    && r.window.apply_ns.is_multiple_of(limits.cadence_ns)
                    && !r.window.expired(now, 0)
                    && r.remaining == self.remaining()
                    && r.limits == limits
                    && r.offer == if r.remaining == 0 { Rights::READ } else { self.access.rights }
            })
            && self.recent.iter().all(|r| {
                r.ticket.sequence > 0 && r.ticket.sequence <= u64::from(self.requests)
                    && r.ticket == self.access.ticket(r.ticket.sequence as u32)
                    && r.actor == self.access.actor && r.at_ns <= now
                    && Some(r.event) <= self.last_event
                    && r.charged == u32::from(r.applied.is_some())
                    && r.applied.is_none_or(|applied| {
                        r.accepted && self.access.rights.permits(applied)
                            && r.expires_ns == applied.interval().and_then(|dt| r.at_ns.checked_add(dt))
                            && matches!(r.decision, Decision::Apply(c) if limits.bound(c, r.at_ns) == Ok(applied))
                    })
            })
            && self.requests <= limits.max_requests
            && self.actions <= limits.max_actions
            && self.actions <= self.requests
            && self.recent.len() <= RECENT
    }

    pub fn access(&self) -> Access {
        self.access
    }
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn last_push_ns(&self) -> Option<u64> {
        self.last_push_ns
    }
    pub fn remaining(&self) -> u32 {
        self.limits.max_actions.saturating_sub(self.actions)
    }
    pub fn pending(&self) -> Option<Request> {
        self.pending
    }
    pub fn recent(&self) -> &VecDeque<Receipt> {
        &self.recent
    }
    pub fn next_event(&self) -> Result<u64, Reason> {
        self.last_event
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(Reason::Exhausted)
    }

    pub fn ask(
        &mut self,
        event: u64,
        observation: Digest,
        window: Window,
        current: Access,
    ) -> Result<Request, Reason> {
        if !self.active || current != self.access {
            return Err(Reason::Changed);
        }
        if self.last_event.is_some_and(|e| event <= e) {
            return Err(Reason::Retired);
        }
        if window.observed_ns > window.apply_ns
            || window.apply_ns >= window.until_ns
            || !window.apply_ns.is_multiple_of(self.limits.cadence_ns)
        {
            return Err(Reason::Clock);
        }
        if self.requests >= self.limits.max_requests {
            return Err(Reason::Budget);
        }
        self.retire(window.observed_ns, Reason::Superseded);
        self.requests += 1;
        self.last_event = Some(event);
        let ticket = current.ticket(self.requests);
        let request = Request {
            ticket,
            event,
            observation,
            limits: self.limits,
            offer: if self.remaining() == 0 {
                Rights::READ
            } else {
                current.rights
            },
            remaining: self.remaining(),
            window,
        };
        self.pending = Some(request);
        Ok(request)
    }

    fn record(&mut self, receipt: Receipt) -> Receipt {
        if self.recent.len() == RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back(receipt);
        receipt
    }

    fn terminal(&self, r: Request, at_ns: u64, reason: Reason) -> Receipt {
        Receipt {
            ticket: r.ticket,
            observation: r.observation,
            actor: self.access.actor,
            event: r.event,
            payload: [0; 32],
            at_ns,
            accepted: false,
            reason,
            decision: Decision::Pass,
            applied: None,
            expires_ns: None,
            natural: None,
            effective: None,
            work_j: 0.0,
            measured: None,
            charged: 0,
        }
    }

    pub(super) fn retire(&mut self, now: u64, reason: Reason) -> Option<Receipt> {
        let pending = self.pending.take()?;
        let receipt = self.terminal(pending, now, reason);
        Some(self.record(receipt))
    }

    pub fn expire(&mut self, now: u64, elapsed: u64) -> Option<Receipt> {
        let pending = self.pending?;
        if !pending.window.expired(now, elapsed) {
            return None;
        }
        if pending.window.release_on_miss {
            self.active = false;
        }
        self.retire(now, Reason::Expired)
    }

    /// Revoke, exit, deletion and explicit unplug all retire the live slot.
    /// The owner also removes the activation's leases at this boundary.
    pub fn release(&mut self, now: u64) -> Option<Receipt> {
        self.active = false;
        self.retire(now, Reason::Released)
    }

    /// Only the local owner can mint a replacement grant. The actor and
    /// ticket namespace rotate. Cooldown and charges belong to this trial,
    /// so changing the selected controller cannot reset either one.
    pub(super) fn change_role(&mut self, access: Access, now: u64) -> Result<(), Reason> {
        if !access.valid()
            || access.trial == self.access.trial
            || access.actor == self.access.actor
            || access.grant <= self.access.grant
            || access.delegator != self.access.delegator
            || access.reads != self.access.reads
            || access.membership != self.access.membership
        {
            return Err(Reason::Changed);
        }
        self.retire(now, Reason::Retired);
        self.access = access;
        self.recent.clear();
        self.active = true;
        Ok(())
    }

    /// A new epoch invalidates even a reply surviving a fork at exactly the
    /// same simulated time. Identity and authority must be re-resolved first.
    pub fn reissue(&mut self, access: Access, now: u64) -> Result<(), Reason> {
        if !access.valid()
            || !self.access.valid()
            || access.delegator != self.access.delegator
            || access.binding != self.access.binding
            || access.membership != self.access.membership
            || access.reads != self.access.reads
            || access.rights != self.access.rights
            || (access.trial == self.access.trial
                && access.branch == self.access.branch
                && access.reset <= self.access.reset)
        {
            return Err(Reason::Changed);
        }
        self.retire(now, Reason::Retired);
        self.access = access;
        self.recent.clear();
        self.recent.reserve(RECENT);
        Ok(())
    }

    /// Consume on the serial owner. sender is supplied by the authenticated
    /// transport. Invalid candidates cannot steal another role's pending slot.
    /// The owner callback commits a checked operation or leaves the world intact.
    pub fn answer(
        &mut self,
        reply: Reply,
        sender: u128,
        current: Access,
        now: u64,
        elapsed: u64,
        apply: impl FnOnce(Decision<Command>) -> Result<Effect, Reason>,
    ) -> Result<Receipt, Reason> {
        if !self.active {
            return Err(Reason::Retired);
        }
        if sender != self.access.actor {
            return Err(Reason::WrongSender);
        }
        if current != self.access {
            if self
                .pending
                .is_some_and(|r| r.ticket == reply.ticket && r.observation == reply.observation)
            {
                self.retire(now, Reason::Changed);
            }
            return Err(Reason::Changed);
        }
        let digest = payload(reply.decision);
        let Some(request) = self.pending.filter(|r| r.ticket == reply.ticket) else {
            let old = self
                .recent
                .iter()
                .rev()
                .find(|r| r.ticket == reply.ticket)
                .ok_or(Reason::Retired)?;
            if old.payload == [0; 32] {
                return Err(Reason::Retired);
            }
            return if digest == old.payload && reply.observation == old.observation {
                Ok(*old)
            } else {
                Err(Reason::Conflict)
            };
        };
        if request.observation != reply.observation || !self.active {
            return Err(Reason::Changed);
        }
        if let Some(receipt) = self.expire(now, elapsed) {
            return Ok(receipt);
        }
        if now < request.window.apply_ns || !now.is_multiple_of(self.limits.cadence_ns) {
            return Err(Reason::Clock);
        }
        self.pending = None;
        let mut receipt = self.terminal(request, now, Reason::Rejected);
        receipt.payload = digest;
        if !matches!(reply.decision, Decision::Apply(c) if !c.value().is_finite()) {
            receipt.decision = reply.decision;
        }
        let accept = || -> Result<Reason, Reason> {
            let Decision::Apply(command) = reply.decision else {
                if reply.decision == Decision::Release {
                    apply(Decision::Release)?;
                    return Ok(Reason::Released);
                }
                return Ok(Reason::Passed);
            };
            if !current.rights.permits(command) {
                return Err(Reason::Forbidden);
            }
            if self.remaining() == 0 {
                return Err(Reason::Budget);
            }
            let applied = self.limits.bound(command, now)?;
            if matches!(applied, Command::Impulse(_))
                && self.last_push_ns.is_some_and(|last| {
                    now.checked_sub(last)
                        .is_none_or(|dt| dt < self.limits.cooldown_ns)
                })
            {
                return Err(Reason::Cooldown);
            }
            let effect = apply(Decision::Apply(applied))?;
            if matches!(applied, Command::Impulse(_)) {
                self.last_push_ns = Some(now);
            }
            self.actions += 1;
            receipt.charged = 1;
            receipt.applied = Some(applied);
            receipt.expires_ns = applied.interval().map(|dt| now + dt);
            receipt.natural = Some(effect.natural);
            receipt.effective = Some(effect.effective);
            receipt.measured = effect.measurement;
            receipt.work_j = effect.work_j;
            Ok(if command == applied {
                Reason::Applied
            } else {
                Reason::Saturated
            })
        };
        match accept() {
            Ok(reason) => {
                receipt.reason = reason;
                receipt.accepted = true;
            }
            Err(reason) => receipt.reason = reason,
        }
        Ok(self.record(receipt))
    }
}
