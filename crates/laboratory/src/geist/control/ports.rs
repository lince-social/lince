//! Connect arbitrary kernel domains without inventing a second simulation
//! clock. Every address, ordinary level and safety range comes from the host.
use super::{Channel, Command, Controller, Decision, Feature, Kind, Schema};
use lince_kernel::{Causality, DomainId, Master, Mode, PortId, Ty, Value, master::Input};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Address(pub DomainId, pub PortId);

#[derive(Clone, Copy, Debug)]
pub struct Grant {
    pub address: Address,
    pub min: f64,
    pub max: f64,
    /// None means a one-shot event. Releasing an event must not fire it again.
    pub ordinary: Option<Value>,
}

fn scalar(value: Value) -> Option<f64> {
    match value {
        Value::Real(x) => x.is_finite().then_some(x),
        Value::Int(x) => (x.unsigned_abs() <= 9_007_199_254_740_991).then_some(x as f64),
        Value::Bool(x) => Some(if x { 1. } else { 0. }),
    }
}

fn channel(
    master: &Master,
    Address(id, port): Address,
    flow: Causality,
) -> Result<Channel, String> {
    let d = master.domain(id).ok_or("Unknown domain")?;
    let p = d.ports().get(port as usize).ok_or("Port absent")?;
    if p.causality != flow {
        return Err(format!("Incompatible port direction for {}", p.name));
    }
    let name = format!("{id}.{}.{}", d.name(), p.name);
    Ok(match p.ty {
        Ty::Real { dim, frame } => {
            Channel::real(name, format!("{dim} frame {frame}"), -f64::MAX, f64::MAX)
        }
        Ty::Bool => Channel::boolean(name),
        Ty::Int => Channel {
            kind: Kind::Integer,
            ..Channel::real(name, "1", -9_007_199_254_740_991., 9_007_199_254_740_991.)
        },
    })
}

/// Inspect what exists before granting anything. Parameters remain fixed.
pub fn discover(
    master: &Master,
    id: DomainId,
) -> Result<Vec<(Address, Causality, Channel)>, String> {
    let d = master.domain(id).ok_or("Unknown domain")?;
    d.ports()
        .iter()
        .enumerate()
        .filter(|(_, p)| p.causality != Causality::Parameter)
        .map(|(i, p)| {
            let a = Address(id, i.try_into().map_err(|_| "Port index overflow")?);
            Ok((a, p.causality, channel(master, a, p.causality)?))
        })
        .collect()
}

pub struct Ports<'a> {
    master: lince_kernel::master::PreparedBoundary<'a>,
    schema: Schema,
    sense: Vec<Address>,
    grants: Vec<Grant>,
    held: Vec<usize>,
    batch: Vec<Input>,
}
impl<'a> Ports<'a> {
    pub fn new(
        master: &'a mut Master,
        identity: impl Into<String>,
        revision: u64,
        sense: Vec<Address>,
        grants: Vec<Grant>,
    ) -> Result<Self, String> {
        if grants.len() > 4096 {
            return Err("Too many concurrent port writers".into());
        }
        let inputs = sense
            .iter()
            .map(|&a| channel(master, a, Causality::Output))
            .collect::<Result<Vec<_>, _>>()?;
        let mut outputs = Vec::with_capacity(grants.len());
        let mut addresses = BTreeSet::new();
        for g in &grants {
            let mut c = channel(master, g.address, Causality::Input)?;
            let Address(id, port) = g.address;
            let ty = master.domain(id).ok_or("Domain disappeared")?.ports()[port as usize].ty;
            if !addresses.insert(g.address)
                || !c.accepts(g.min)
                || !c.accepts(g.max)
                || g.ordinary
                    .is_some_and(|x| !x.fits(ty) || scalar(x).is_none())
            {
                return Err(format!("Invalid grant for {}", c.name));
            }
            c.min = g.min;
            c.max = g.max;
            outputs.push(c);
        }
        let schema = Schema {
            identity: identity.into(),
            revision,
            inputs,
            outputs,
        };
        schema.validate()?;
        let master = master.prepare_boundary(addresses.into_iter().map(|Address(d, p)| (d, p)).collect())
            .map_err(|e| format!("Cannot reserve these receivers: {e:?}"))?;
        Ok(Self {
            master,
            schema,
            sense,
            batch: Vec::with_capacity(grants.len()),
            held: Vec::with_capacity(grants.len()),
            grants,
        })
    }
    /// Require this before admitting a controller to a bounded numerical
    /// loop. Unsupported domain state stays on the checked owner path.
    pub fn bounded(&self) -> bool { self.master.bounded() }

    pub fn drive_shared(
        &mut self,
        controllers: &mut super::ControllerSet,
        until: u64,
        budget: usize,
        mut receipt: impl FnMut(u64, &[super::Receipt], &[Command]),
    ) -> Result<(), String> {
        self.advance(until, budget, |owner, now| {
            controllers.tick(owner, now)?;
            receipt(now, controllers.receipts(), controllers.effective());
            Ok(controllers.next_deadline().unwrap_or(until))
        })
    }

    pub fn now(&self) -> u64 {
        self.master.now()
    }
    /// Apply exactly at communication points, never once per render frame.
    /// Run with a finite decision budget even when a caller requests a very
    /// long interval. An owner may resume at now() after a budget stop.
    pub fn drive(
        &mut self,
        c: &mut Controller,
        until: u64,
        budget: usize,
        mut receipt: impl FnMut(u64, Decision, &[Command]),
    ) -> Result<(), String> {
        self.advance(until, budget, |owner, now| {
            let decision = c.tick(owner, now)?;
            receipt(now, decision, c.commands());
            Ok(c.next_deadline())
        })
    }
    /// Run an installed local or service policy on the owning job thread.
    pub fn drive_policy(
        &mut self,
        policy: &mut super::Policy,
        until: u64,
        budget: usize,
        mut receipt: impl FnMut(u64, Decision, &[Command]),
        stop: impl Fn() -> bool,
    ) -> Result<(), String> {
        self.advance(until, budget, |owner, now| {
            let decision = policy.tick(owner, now, &stop)?;
            receipt(now, decision, policy.commands());
            Ok(policy.next_deadline())
        })
    }
    fn advance(
        &mut self,
        until: u64,
        budget: usize,
        mut decide: impl FnMut(&mut Self, u64) -> Result<u64, String>,
    ) -> Result<(), String> {
        if until < self.now() {
            return Err("Cannot run a port controller into the past".into());
        }
        for _ in 0..budget {
            let now = self.now();
            let due = decide(self, now)?;
            if now == until {
                return Ok(());
            }
            let next = due.min(until);
            if next <= now {
                return Err("Controller failed to advance".into());
            }
            self.master
                .try_advance_to(next)
                .map_err(|e| format!("Kernel refused advance: {e:?}"))?;
            if self.now() == until && next < due {
                return Ok(());
            }
        }
        Err("Decision budget reached".into())
    }
}
impl Feature for Ports<'_> {
    fn schema(&self) -> Result<Schema, String> {
        Ok(self.schema.clone())
    }
    fn identity(&self) -> Option<&str> {
        Some(&self.schema.identity)
    }
    fn stamp(&self) -> Option<u64> {
        Some(self.schema.revision)
    }
    fn read(&self, i: usize) -> Option<f64> {
        let &Address(id, p) = self.sense.get(i)?;
        if self.master.mode(id) != Some(Mode::Running) {
            return None;
        }
        scalar(self.master.domain(id)?.output(p)?)
    }
    fn apply(&mut self, commands: &[Command]) -> Result<(), String> {
        self.batch.clear();
        if commands.windows(2).any(|w| w[0].port >= w[1].port) {
            return Err("Expected unique ordered writes".into());
        }
        for &i in &self.held {
            if commands.binary_search_by_key(&i, |c| c.port).is_err()
                && let Some(value) = self.grants[i].ordinary
            {
                let Address(domain, port) = self.grants[i].address;
                self.batch.push(Input {
                    domain,
                    port,
                    value,
                });
            }
        }
        for &Command { port: i, value: x } in commands {
            let ch = self.schema.outputs.get(i).ok_or("Port has no grant")?;
            let Address(domain, port) = self.grants[i].address;
            if self.master.mode(domain) != Some(Mode::Running) || !ch.accepts(x) {
                return Err(format!("Unavailable port {}", ch.name));
            }
            let value = match ch.kind {
                Kind::Boolean => Value::Bool(x == 1.),
                Kind::Integer => Value::Int(x as i64),
                Kind::Real => Value::Real(x),
            };
            self.batch.push(Input {
                domain,
                port,
                value,
            });
        }
        if !self.batch.is_empty() {
            self.master
                .batch(&self.batch)
                .map_err(|e| format!("Port transaction refused: {e:?}"))?;
        }
        self.held.clear();
        self.held.extend(
            commands
                .iter()
                .map(|c| c.port)
                .filter(|&i| self.grants[i].ordinary.is_some()),
        );
        Ok(())
    }
    fn release(&mut self) -> Result<(), String> {
        self.apply(&[])
    }
}
impl Drop for Ports<'_> {
    fn drop(&mut self) {
        // Explicit release reports owner errors. Unwinding should also
        // withdraw held levels when the master still accepts a transaction.
        if !self.held.is_empty() {
            let _ = self.release();
        }
    }
}
