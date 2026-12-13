//! Decision boundary shared by native, delegated and learned controllers.
//! Time is always kernel nanoseconds. Every change to the durable document
//! remains a separate, guarded operation.

mod area;
mod authority;
mod hinge;
mod motion;
mod room;

pub use area::*;
pub use authority::*;
pub use hinge::*;
pub use lince_dynamics::areas::membership;
pub use motion::*;
pub use room::*;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Decision<A> {
    Pass,
    Apply(A),
    /// Relinquish this activation's current effects. Ordinary decisions
    /// may continue. Host::release separately revokes the activation.
    Release,
}

/// For synchronous decisions. The host owns accepted-action counters and the
/// cooldown. The policy can update private memory even when it chooses Pass.
pub trait Policy<O, A> {
    type Memory;
    type Error;
    fn decide(&self, input: &O, memory: &mut Self::Memory) -> Result<Decision<A>, Self::Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Torque(pub f64);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AngularImpulse(pub f64);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub entered: bool,
    pub at_ns: u64,
    pub last_push_ns: Option<u64>,
}

pub struct Welcome;

impl Policy<Reading, AngularImpulse> for Welcome {
    type Memory = ();
    type Error = &'static str;

    fn decide(&self, r: &Reading, _: &mut ()) -> Result<Decision<AngularImpulse>, Self::Error> {
        if !r.entered {
            return Ok(Decision::Pass);
        }
        if let Some(last) = r.last_push_ns
            && r.at_ns.checked_sub(last).ok_or("clock reset")? < 5_000_000_000
        {
            return Ok(Decision::Pass);
        }
        Ok(Decision::Apply(AngularImpulse(0.20)))
    }
}

const MS: u64 = 1_000_000;
// A full minute can contain 3001 action receipts and several thousand
// observations, including nonaligned firmware edges and operator events.
const MAX_CAPTURE: usize = 8 * 1024 * 1024;

fn encode<T: Serialize>(kind: &[u8; 8], value: &T) -> Result<Vec<u8>, &'static str> {
    let payload = serde_json::to_vec(value).map_err(|_| "capture encoding")?;
    if payload.len() > MAX_CAPTURE {
        return Err("capture capacity");
    }
    let mut bytes = Vec::with_capacity(40 + payload.len());
    bytes.extend_from_slice(kind);
    bytes.extend_from_slice(blake3::hash(&payload).as_bytes());
    bytes.extend_from_slice(&payload);
    Ok(bytes)
}

fn decode<T: serde::de::DeserializeOwned>(kind: &[u8; 8], bytes: &[u8]) -> Result<T, &'static str> {
    if !(40..=40 + MAX_CAPTURE).contains(&bytes.len())
        || &bytes[..8] != kind
        || &bytes[8..40] != blake3::hash(&bytes[40..]).as_bytes()
    {
        return Err("capture length, schema or digest");
    }
    serde_json::from_slice(&bytes[40..]).map_err(|_| "invalid capture")
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod idle;
