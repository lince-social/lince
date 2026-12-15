//! Experiments over existing Lince subjects. Only the host owns grants, the clock and Keep.
//! A worker receives an immutable, bounded specimen and can only return a candidate.
use std::io::{self, Write};

pub mod adoption;
pub mod archive;
pub mod control;
pub mod engineering;
pub mod goals;
pub mod learning;
pub mod logic;
pub mod matrix;
pub mod runtime;
pub mod scenarios;
pub mod site;
pub mod study;
pub mod wind;
pub mod worker;

pub type Digest = [u8; 32];

// Trace bytes cross process and build-profile boundaries. A folded powi
// can round differently from its runtime implementation. Keep the same
// multiplication order for section properties and volume conversions.
fn cube(x: f64) -> f64 {
    (x * x) * x
}

fn fourth_power(x: f64) -> f64 {
    let square = x * x;
    square * square
}

pub fn digest(bytes: &[u8]) -> Digest {
    *blake3::hash(bytes).as_bytes()
}

pub fn short(hash: Digest) -> String {
    blake3::Hash::from_bytes(hash).to_hex()[..12].to_owned()
}

fn encode<T: serde::Serialize>(value: &T) -> Result<Vec<u8>, String> {
    serde_json::to_vec(value).map_err(|error| error.to_string())
}

// Hash large captures in chunks instead of buffering entire simulations a second time.
struct Fingerprint {
    hash: blake3::Hasher,
    limit: u64,
    size: u64,
}

impl Write for Fingerprint {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.limit - self.size {
            return Err(io::Error::other("Capture exceeds the worker limit"));
        }
        self.hash.update(bytes);
        self.size += bytes.len() as u64;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn fingerprint(data: &impl serde::Serialize, limit: u64) -> Result<(Digest, u64), String> {
    let mut out = Fingerprint {
        hash: blake3::Hasher::new(),
        limit,
        size: 0,
    };
    {
        let mut writer = io::BufWriter::new(&mut out);
        serde_json::to_writer(&mut writer, data).map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
    }
    Ok((*out.hash.finalize().as_bytes(), out.size))
}
