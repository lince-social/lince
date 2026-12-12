//! World-scale studies live in a private branch. Observations and stock carry their
//! own provenance. Keeping a result publishes one immutable product including both.
pub mod context;
mod design;
pub mod earth;
pub mod project;
pub mod stock;
pub mod survey;

pub use context::ContextEvidence;
pub use design::*;
pub use stock::Ledger;

pub type Digest = [u8; 32];

fn digest(value: &impl serde::Serialize) -> Result<Digest, String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    Ok(*blake3::hash(&bytes).as_bytes())
}

#[cfg(test)]
mod tests;
