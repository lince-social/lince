//! A feature offers observations and commands. A policy only sees numbers in
//! an explicit order. The feature retains the last word on every transaction.
//! Deployments are portable data, never authority to edit the source document.
//!
//! A Workspace owner publishes a snapshot on an explicit selection. After
//! the user maps the channels and keeps a controller in Geist, the owner
//! can review the response on its current observations. Run this on an owner
//! job thread. An empty socket selects the saved local model.
//!
//! ```rust
//! use lince_laboratory::geist::control::{Command, Feature, Mode, Policy, store};
//! use std::path::Path;
//!
//! fn offer(dir: &Path, owner: &dyn Feature) -> Result<(), String> {
//!     store::offer(dir, &store::Snapshot::capture(owner)?)
//! }
//!
//! fn review(dir: &Path, owner: &mut dyn Feature, socket: &str)
//!     -> Result<Vec<Command>, String>
//! {
//!     let mut policy = Policy::installed(dir, owner, Mode::Shadow, socket)?;
//!     policy.tick(owner, 0, || false)?;
//!     let proposed = policy.commands().to_vec();
//!     policy.release(owner)?;
//!     Ok(proposed)
//! }
//! ```
//!
//! On approval, recheck the feature revision and the identity returned by
//! [`store::Installed::identity`]. Retain one [`Policy`] in [`Mode::Live`]
//! for the activation. Tick at settled boundaries including lease deadlines,
//! and call [`Policy::release`] on cancellation or a manual takeover.
//! [`ports::Ports::drive_policy`] handles this scheduling for a kernel master.
//! [`project::Project::begin_measurements`] accepts measured transitions
//! before a feature has a simulator or a trained policy.
mod binding;
pub mod forecast;
pub mod jobs;
pub mod model;
mod policy;
pub use policy::Policy;
pub mod ports;
pub mod profile;
pub mod project;
pub mod scene;
pub mod service;
pub mod store;
pub mod train;
pub mod trial;
pub mod worker;
pub use binding::*;

use super::{Digest, fingerprint};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Real,
    Boolean,
    Integer,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Channel {
    pub name: String,
    pub unit: String,
    pub min: f64,
    pub max: f64,
    pub kind: Kind,
}

impl Channel {
    pub fn real(name: impl Into<String>, unit: impl Into<String>, min: f64, max: f64) -> Self {
        Self {
            name: name.into(),
            unit: unit.into(),
            min,
            max,
            kind: Kind::Real,
        }
    }
    pub fn boolean(name: impl Into<String>) -> Self {
        Self {
            kind: Kind::Boolean,
            ..Self::real(name, "bool", 0., 1.)
        }
    }
    pub fn integer(name: impl Into<String>, min: i32, max: i32) -> Self {
        Self {
            kind: Kind::Integer,
            ..Self::real(name, "1", min.into(), max.into())
        }
    }
    pub fn accepts(&self, x: f64) -> bool {
        x.is_finite()
            && x >= self.min
            && x <= self.max
            && match self.kind {
                Kind::Real => true,
                Kind::Integer => x.fract() == 0. && x.abs() <= 9_007_199_254_740_991.,
                Kind::Boolean => x == 0. || x == 1.,
            }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schema {
    /// Exact occurrence, assembly, world, service, or group selected by the host.
    pub identity: String,
    /// Changes on topology, grant, units, ordering, or semantic changes.
    pub revision: u64,
    /// Feature observations in owner order.
    pub inputs: Vec<Channel>,
    /// Commands offered by the owner in owner order.
    pub outputs: Vec<Channel>,
}

impl Schema {
    pub fn validate(&self) -> Result<(), String> {
        if self.identity.trim().is_empty()
            || self.identity.len() > 512
            || self.identity.contains(char::is_control)
        {
            return Err("Invalid feature identity".into());
        }
        for list in [&self.inputs, &self.outputs] {
            if list.len() > 65536 {
                return Err("Select at most 65536 channels per side".into());
            }
            let mut keys = BTreeSet::new();
            for p in list {
                if p.name.trim().is_empty()
                    || p.name.len() > 256
                    || p.unit.len() > 96
                    || p.name.contains(char::is_control)
                    || p.unit.contains(char::is_control)
                    || !keys.insert(p.name.as_str())
                    || !p.accepts(p.min)
                    || !p.accepts(p.max)
                {
                    return Err(format!(
                        "Invalid range, name or duplicate channel {}",
                        p.name
                    ));
                }
            }
        }
        Ok(())
    }
    pub fn digest(&self) -> Result<Digest, String> {
        self.validate()?;
        Ok(fingerprint(self, 32 << 20)?.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub port: usize,
    pub value: f64,
}

/// The caller owns the simulation clock and supplies the same feature for
/// the duration of an activation. Reads belong to one settled boundary.
/// apply() replaces this activation's effect in one transaction, checks
/// current authority and leaves the feature unchanged on any error. release()
/// withdraws the effect without undoing an adopted design or elapsed physics.
pub trait Feature {
    fn schema(&self) -> Result<Schema, String>;
    /// Optional fast path. The identity names the owner across revisions.
    fn identity(&self) -> Option<&str> {
        None
    }
    /// Return the schema revision. Advance it on every change to the
    /// interface, including revoked capabilities. Leave both shortcuts
    /// absent to recheck the entire schema at every boundary.
    fn stamp(&self) -> Option<u64> {
        None
    }
    fn read(&self, index: usize) -> Option<f64>;
    fn apply(&mut self, commands: &[Command]) -> Result<(), String>;
    fn release(&mut self) -> Result<(), String>;
}
