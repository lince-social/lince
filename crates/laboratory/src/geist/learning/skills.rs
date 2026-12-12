//! A language provider may name an offered skill. The host owns targets,
//! deadlines, permissions, ancestry and the local fallback.
use super::karma::{Controller, Sample};
use super::swing::PERIOD_NS;
use crate::geist::runtime::{
    AngularImpulse, Board, Command, Decision, Motion, Policy, Reading, Rights, Welcome,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Skill {
    Wait,
    Welcome,
    Follow,
    Hover,
    Brace,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub skill: Skill,
    pub version: u16,
    pub target: u64,
    pub height_m: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub struct Offer {
    pub target: u64,
    pub rights: Rights,
    pub revision: u64,
    pub until_ns: u64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Invocation {
    pub id: u64,
    pub parent: Option<u64>,
    pub call: Call,
    pub revision: u64,
    pub rights: Rights,
    pub until_ns: u64,
}

/// Local use requires a completed call. An in-flight or cancelled receipt
/// is insufficient even when it contains the same arguments.
pub struct Completed {
    receipt: Invocation,
    arrived_ns: u64,
    // The parent owns the only strong handle. Cancelling or completing it
    // retires even replies that have already left the queue.
    parent: Option<Weak<()>>,
}

impl Completed {
    pub fn receipt(&self) -> &Invocation {
        &self.receipt
    }

    fn available(&self, at_ns: u64) -> Result<(), &'static str> {
        if at_ns < self.arrived_ns
            || at_ns >= self.receipt.until_ns
            || self.parent.as_ref().is_some_and(|p| p.upgrade().is_none())
        {
            return Err("retired parent or stale skill response");
        }
        Ok(())
    }

    /// The native rule remains responsible for cooldown and event gating.
    pub fn welcome(self, reading: Reading) -> Result<Decision<AngularImpulse>, &'static str> {
        self.available(reading.at_ns)?;
        match self.receipt.call.skill {
            Skill::Wait => Ok(Decision::Pass),
            Skill::Welcome if self.receipt.rights.contains(Rights::PUSH) => {
                Welcome.decide(&reading, &mut ())
            }
            _ => Err("unavailable greeting skill"),
        }
    }

    /// Produce one proposal for the ordinary host. The host still validates
    /// target, observation, live grant and actuator limits when applying it.
    pub fn propose(
        self,
        at_ns: u64,
        senses: Senses<'_>,
    ) -> Result<Decision<Command>, &'static str> {
        self.available(at_ns)?;
        let decision = match (self.receipt.call.skill, senses) {
            (Skill::Wait, _) => return Ok(Decision::Pass),
            (Skill::Welcome, Senses::Visit(reading)) if reading.at_ns == at_ns => {
                match Welcome.decide(&reading, &mut ())? {
                    Decision::Apply(j) => Command::Impulse(j.0),
                    _ => return Ok(Decision::Pass),
                }
            }
            (
                Skill::Follow,
                Senses::Pair {
                    controlled,
                    observed,
                },
            ) => {
                let err = observed.angle - controlled.angle;
                let speed = observed.rate - controlled.rate;
                if !err.is_finite() || !speed.is_finite() {
                    return Err("invalid relative hinge state");
                }
                if err.abs() < 0.0001 && speed.abs() < 0.0003 {
                    return Ok(Decision::Pass);
                }
                Command::Torque {
                    nm: (10.0 * err + 4.0 * speed).clamp(-0.5, 0.5),
                    duration_ns: PERIOD_NS,
                }
            }
            (Skill::Hover, Senses::Board(board)) => {
                // The fixture's support is 4 N in world up. Refuse a heavier
                // transfer instead of treating saturation as a hover.
                if !(board.mass_kg > 0.0 && board.mass_kg * 9.81 <= 4.0)
                    || !board.height_m.is_finite()
                    || !board.speed_m_s.is_finite()
                {
                    return Err("board outside hover envelope");
                }
                let height = self.receipt.call.height_m.ok_or("missing hover target")?;
                Command::Lift {
                    newtons: board.hover(height),
                    duration_ns: PERIOD_NS,
                }
            }
            (Skill::Brace, Senses::Hinge { controller, sample }) => {
                match controller.decide(&sample, &mut ())? {
                    Decision::Apply(t) => Command::Torque {
                        nm: t.0,
                        duration_ns: controller.rule().period_ns,
                    },
                    _ => return Ok(Decision::Pass),
                }
            }
            _ => return Err("incompatible skill observations"),
        };
        let duration = decision.interval().unwrap_or(0);
        if !decision.value().is_finite()
            || !self.receipt.rights.permits(decision)
            || duration > self.receipt.until_ns - at_ns
        {
            return Err("skill command exceeds its grant");
        }
        Ok(Decision::Apply(decision))
    }
}

/// Typed local inputs, never fields accepted from the provider response.
pub enum Senses<'a> {
    None,
    Visit(Reading),
    Pair {
        controlled: Motion,
        observed: Motion,
    },
    Board(Board),
    Hinge {
        controller: &'a Controller,
        sample: Sample,
    },
}

struct Pending {
    receipt: Invocation,
    began_ns: u64,
    active: Arc<()>,
}

pub struct Calls {
    budget: u32,
    next: u64,
    active: BTreeMap<u64, Pending>,
}

impl Calls {
    pub fn new(budget: u32) -> Self {
        Self {
            budget,
            next: 1,
            active: BTreeMap::new(),
        }
    }

    pub fn invoke(
        &mut self,
        parent: Option<u64>,
        offer: Offer,
        bytes: &[u8],
        now_ns: u64,
    ) -> Result<Invocation, &'static str> {
        // A child can never outlive its parent, so one pass purges every
        // descendant of a timed-out invocation, even at queue capacity.
        self.active
            .retain(|_, pending| pending.receipt.until_ns > now_ns);
        if bytes.len() > 1_024 || self.active.len() >= 64 || self.budget == 0 {
            return Err("skill queue, request or cost limit");
        }
        let call: Call = serde_json::from_slice(bytes).map_err(|_| "invalid skill arguments")?;
        if call.version != 1
            || call.target != offer.target
            || offer.target == 0
            || now_ns >= offer.until_ns
            || offer.revision == 0
        {
            return Err("expired skill, unknown version or missing target");
        }
        let needed = match call.skill {
            Skill::Wait => Rights::READ,
            Skill::Welcome => Rights::PUSH,
            Skill::Follow | Skill::Brace => Rights::TORQUE,
            Skill::Hover => Rights::LIFT,
        }
        .with(Rights::READ);
        if match call.skill {
            Skill::Hover => call.height_m.is_none_or(|h| !(0.0..=2.0).contains(&h)),
            _ => call.height_m.is_some(),
        } {
            return Err("invalid skill argument");
        }
        let mut rights = offer.rights;
        let mut until_ns = offer.until_ns;
        let mut ancestor = parent;
        let mut depth = 1;
        while let Some(id) = ancestor {
            let pending = self.active.get(&id).ok_or("missing or cancelled parent")?;
            let caller = &pending.receipt;
            depth += 1;
            if depth > 4
                || caller.call.skill == call.skill
                || caller.call.target != offer.target
                || caller.revision != offer.revision
                || now_ns < pending.began_ns
                || now_ns >= caller.until_ns
            {
                return Err("recursive, stale or out-of-scope skill");
            }
            rights = rights.and(caller.rights);
            until_ns = until_ns.min(caller.until_ns);
            ancestor = caller.parent;
        }
        if !rights.contains(needed) {
            return Err("insufficient skill grant");
        }
        let invocation = Invocation {
            id: self.next,
            parent,
            call,
            revision: offer.revision,
            rights,
            until_ns,
        };
        self.next += 1;
        self.budget -= 1;
        self.active.insert(
            invocation.id,
            Pending {
                receipt: invocation,
                began_ns: now_ns,
                active: Arc::new(()),
            },
        );
        Ok(invocation)
    }

    pub fn cancel(&mut self, id: u64) {
        self.active.remove(&id);
        // Parents always precede children. Four levels bound cleanup even
        // when cancellation happens with the normal queue at capacity.
        for _ in 0..3 {
            let mut missing = [0; 64];
            let mut count = 0;
            for (&key, invocation) in &self.active {
                if invocation
                    .receipt
                    .parent
                    .is_some_and(|p| !self.active.contains_key(&p))
                {
                    missing[count] = key;
                    count += 1;
                }
            }
            for key in &missing[..count] {
                self.active.remove(key);
            }
        }
    }

    pub fn complete(
        &mut self,
        id: u64,
        current: Offer,
        now_ns: u64,
    ) -> Result<Completed, &'static str> {
        let pending = self.active.get(&id).ok_or("retired skill")?;
        if now_ns < pending.began_ns {
            return Err("response precedes request");
        }
        let mut result = pending.receipt;
        let parent = result
            .parent
            .map(|p| {
                self.active
                    .get(&p)
                    .map(|entry| Arc::downgrade(&entry.active))
                    .ok_or("retired parent")
            })
            .transpose()?;
        self.cancel(id);
        if current.target != result.call.target
            || current.revision != result.revision
            || !current.rights.contains(result.rights)
            || now_ns >= current.until_ns.min(result.until_ns)
        {
            return Err("late reply or changed skill grant");
        }
        result.until_ns = result.until_ns.min(current.until_ns);
        Ok(Completed {
            receipt: result,
            arrived_ns: now_ns,
            parent,
        })
    }
}
