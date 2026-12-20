//! Checkpoints for a compatible, independently opened worker. The only
//! worker datum on disk is the result of fmi3SerializeFMUState. The
//! envelope binds it to the approved model, schedule and exposed values.
use super::{
    Arc, FmuDomain, PoisonError, Saved, Snapshot, Stepping, Time, boundary_hash, clock,
    verification::MAX_STATE,
};
use crate::session::sha256_hex;

const MAGIC: &[u8; 8] = b"LFMI\x01\0\0\0";
const DIGEST: usize = 64;
const LIMIT: usize = 2 * 1024 * 1024;

fn take<'a>(src: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
    let (prefix, rest) = src.split_at_checked(n).ok_or("Incomplete FMU checkpoint")?;
    *src = rest;
    Ok(prefix)
}

fn number(src: &mut &[u8]) -> Result<u64, String> {
    Ok(u64::from_le_bytes(
        take(src, 8)?
            .try_into()
            .map_err(|_| "Invalid FMU checkpoint word")?,
    ))
}

impl FmuDomain {
    /// Save the externally visible boundary and serialized solver state.
    /// Pending inputs and provisional early returns are never committed.
    pub fn portable_checkpoint(&self) -> Result<Vec<u8>, String> {
        let state = self.portable_state()?;
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(self.runtime_key.as_bytes());
        out.extend_from_slice(&self.now.to_le_bytes());
        for values in [&self.input_values, &self.output_values] {
            out.extend_from_slice(&(values.len() as u64).to_le_bytes());
            for value in values {
                out.extend_from_slice(&value.to_le_bytes());
            }
        }
        out.extend_from_slice(&(state.len() as u64).to_le_bytes());
        if out.len() + state.len() + DIGEST > LIMIT {
            return Err("FMU checkpoint exceeds 2 MiB".into());
        }
        out.extend_from_slice(&state);
        let digest = sha256_hex(&out);
        out.extend_from_slice(digest.as_bytes());
        Ok(out)
    }

    /// Import into a fresh authorized worker. A checksum detects damage
    /// only. The model must still be explicitly selected and authorized.
    pub fn restore_checkpoint(&mut self, bytes: &[u8]) -> Result<(), String> {
        if self.capture != super::Capture::Durable
            || self.failed()
            || self.now != self.origin
            || self.unsent
            || self.early.is_some()
        {
            return Err("Open a fresh worker with verified portable state before resuming".into());
        }
        if !(DIGEST..=LIMIT).contains(&bytes.len()) {
            return Err("Invalid FMU checkpoint length".into());
        }
        let (mut src, digest) = bytes.split_at(bytes.len() - DIGEST);
        if sha256_hex(src).as_bytes() != digest || take(&mut src, MAGIC.len())? != MAGIC {
            return Err("Damaged or unknown FMU checkpoint".into());
        }
        if take(&mut src, DIGEST)? != self.runtime_key.as_bytes() {
            return Err("Checkpoint from another model, runtime, configuration or schedule".into());
        }
        let time: Time = number(&mut src)?;
        clock::seconds(time, self.origin)?;
        if time < self.origin
            || self.schedule.last().is_none_or(|end| time > *end)
            || (!self.variable_step && self.schedule.binary_search(&time).is_err())
            || self
                .internal_step_ns
                .is_some_and(|tick| tick == 0 || (time - self.origin) % tick != 0)
        {
            return Err("The checkpoint clock is outside this communication grid".into());
        }
        let mut values = |bounds: &[super::Bound]| -> Result<Vec<f64>, String> {
            if number(&mut src)? != bounds.len() as u64 {
                return Err("Invalid checkpoint port map".into());
            }
            bounds
                .iter()
                .map(|bound| {
                    let value = f64::from_bits(number(&mut src)?);
                    bound.admits(value).then_some(value).ok_or_else(|| {
                        format!("Checkpoint value outside the range of {}", bound.name)
                    })
                })
                .collect()
        };
        let inputs = values(&self.inputs)?;
        let outputs = values(&self.outputs)?;
        let len = number(&mut src)?;
        if src.is_empty() || src.len() > MAX_STATE || len != src.len() as u64 {
            return Err("Invalid serialized FMU state".into());
        }

        // Only now may model code see the supplied bytes. The worker
        // returns a fresh handle owned by this instance alone.
        let result = self
            .host
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .deserialize_state(src);
        let handle = match result {
            Ok(handle) => handle,
            Err(error) => {
                let reason = format!("The worker could not deserialize its checkpoint · {error}");
                self.fail(reason.clone());
                return Err(reason);
            }
        };
        let snapshot = Snapshot {
            time,
            hash: boundary_hash(time, false, &inputs, &inputs, &outputs),
            state: Box::new(Saved {
                handle: Some(handle),
                time,
                applied: inputs.clone(),
                inputs,
                pending: false,
                outputs,
                freed: Arc::clone(&self.freed),
            }),
        };
        self.set_state(&snapshot)
            .map_err(|error| self.advance_failure().unwrap_or_else(|| error.to_string()))
    }
}
