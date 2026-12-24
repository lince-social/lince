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
    pub identity: String,
    pub revision: u64,
    pub inputs: Vec<Channel>,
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

pub trait Feature {
    fn schema(&self) -> Result<Schema, String>;
    fn identity(&self) -> Option<&str> {
        None
    }
    fn stamp(&self) -> Option<u64> {
        None
    }
    fn read(&self, index: usize) -> Option<f64>;
    fn apply(&mut self, commands: &[Command]) -> Result<(), String>;
    fn release(&mut self) -> Result<(), String>;
}
