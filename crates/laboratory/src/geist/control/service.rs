//! Opt-in local service for models that run outside Laboratory. Creating an
//! endpoint performs no I/O. Only explicit calls transmit data, and they are
//! blocking operations for a background thread. No executable, endpoint or
//! callback is ever loaded from a policy, a scene or a service reply.
//!
//! Each frame is a big-endian u32 length followed by UTF-8 JSON:
//! `{"version":1,"nonce":[32 bytes],"message":{"Decide":{...}}}`.
//! Echo version and nonce. A decision also echoes the Router ticket. Fit and
//! Predict each use a fresh connection. Sequential decisions can reuse one
//! connection. A cancelled or failed exchange discards its connection.
//! See `examples/geist_service.py` for a standalone implementation.

use super::model::{MAX_PARAMETERS, MAX_WIDTH, Model};
use super::train::{Config, Example, Split};
use super::{
    Binding, Command, Decision, Digest, Feature, Mode, Reply, Request, Response, Router, Schema,
};
use serde::{Deserialize, Serialize};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

mod transport;
use transport::Deadline;

#[cfg(test)]
mod tests;

const SMALL: usize = 256 << 10;
const LARGE: usize = 32 << 20;
const MAX_ROWS: usize = 1 << 18;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame<T> {
    version: u16,
    nonce: Digest,
    message: T,
}

#[derive(Serialize)]
struct Observation<'a> {
    episode: u64,
    input: &'a [f64],
}

#[derive(Serialize)]
enum Outgoing<'a> {
    Decide(&'a Request),
    Predict {
        rows: Vec<Observation<'a>>,
        outputs: usize,
    },
    Fit {
        rows: Vec<&'a Example>,
        config: Box<Config>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Incoming {
    Decision(Reply),
    Predictions(Vec<Vec<f64>>),
    Weights {
        widths: Vec<usize>,
        weights: Vec<Vec<f64>>,
        biases: Vec<Vec<f64>>,
    },
    Rule {
        text: String,
    },
    Error(String),
}

fn nonce() -> Result<Digest, String> {
    use rustix::rand::{GetRandomFlags, getrandom};
    let mut data = [0; 32];
    match getrandom(&mut data[..], GetRandomFlags::NONBLOCK) {
        Ok(32) => Ok(data),
        _ => Err("could not initialize a fresh policy session".into()),
    }
}

/// One attachment generation. Its state, deadlines, decoder, authority and
/// pending tickets all remain on the host. Keep it between decision ticks.
/// Send only a Request to the service thread and deliver its Reply back on
/// the owning thread with the *current* clock, never the sampling time.
pub struct Session {
    router: Router,
    generation: Digest,
}

impl Session {
    pub fn new(
        schema: Schema,
        binding: Binding,
        feature: &(impl Feature + ?Sized),
        mode: Mode,
    ) -> Result<Self, String> {
        Ok(Self {
            router: Router::new(schema, binding, feature, mode)?,
            generation: nonce()?,
        })
    }

    pub fn request(
        &mut self,
        feature: &mut (impl Feature + ?Sized),
        now_ns: u64,
    ) -> Result<Option<Request>, String> {
        self.router.request(feature, now_ns, self.generation)
    }

    pub fn reply(
        &mut self,
        feature: &mut (impl Feature + ?Sized),
        now_ns: u64,
        reply: Reply,
    ) -> Result<Decision, String> {
        self.router.reply(feature, now_ns, reply)
    }

    /// Discard a pending ticket after a cancelled or failed transport. Leave
    /// already-issued leases to expire normally. Release ends all influence.
    pub fn cancel(
        &mut self,
        feature: &mut (impl Feature + ?Sized),
        now_ns: u64,
        ticket: Digest,
    ) -> Result<Decision, String> {
        self.reply(
            feature,
            now_ns,
            Reply {
                ticket,
                action: Response::Pass,
            },
        )
    }

    pub fn next_deadline(&self) -> u64 {
        self.router.next_deadline()
    }
    pub fn input(&self) -> &[f64] {
        self.router.input()
    }
    pub fn commands(&self) -> &[Command] {
        self.router.commands()
    }

    pub fn release(&mut self, feature: &mut (impl Feature + ?Sized)) -> Result<(), String> {
        self.router.release(feature)
    }
}

/// Construct one endpoint per activation. Clones share a single outstanding
/// decision slot. Dropping the last clone closes the connection.
#[derive(Clone, Debug)]
pub struct Endpoint {
    path: PathBuf,
    timeout: Duration,
    policy: Arc<Mutex<Option<UnixStream>>>,
}

impl Endpoint {
    pub fn new(path: impl Into<PathBuf>, timeout_ms: u64) -> Result<Self, String> {
        let path = path.into();
        if !path.is_absolute() || !(1..=3_600_000).contains(&timeout_ms) {
            return Err(
                "choose an absolute Unix socket path and a timeout from 1 ms to 1 h".into(),
            );
        }
        transport::address(&path)?;
        Ok(Self {
            path,
            timeout: Duration::from_millis(timeout_ms),
            policy: Arc::default(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Transmit only the selected numerical observation, shape, timing and
    /// opaque identifiers in the ticket. Never retry a lost request implicitly.
    pub fn decide(&self, request: &Request, stop: impl Fn() -> bool) -> Result<Reply, String> {
        let deadline = Deadline::new(self.timeout, &stop)?;
        if !(1..=MAX_WIDTH).contains(&request.input.len())
            || !(1..=MAX_WIDTH).contains(&request.outputs)
            || request.input.iter().any(|x| !x.is_finite())
            || request.at_ns >= request.deadline_ns
        {
            return Err("invalid external decision request".into());
        }
        let mut slot = self
            .policy
            .try_lock()
            .map_err(|_| "another policy exchange is pending")?;
        let mut stream = match slot.take() {
            Some(stream) => stream,
            None => transport::connect(&self.path)?,
        };
        let reply = transport::exchange(&mut stream, Outgoing::Decide(request), &deadline)?;
        let Incoming::Decision(reply) = reply else {
            return Err("expected a policy decision".into());
        };
        if reply.ticket != request.ticket
            || matches!(&reply.action, Response::Values(v)
            if v.len() != request.outputs || v.iter().any(|n| !n.is_finite()))
        {
            return Err("service returned a stale ticket or invalid decision".into());
        }
        deadline.check()?;
        *slot = Some(stream);
        Ok(reply)
    }

    /// Ask an external teacher for raw vectors in the requested output order.
    /// Send neither labels nor masks. Preserve local episode IDs and row order.
    pub fn predict(
        &self,
        rows: &[Example],
        outputs: usize,
        stop: impl Fn() -> bool,
    ) -> Result<Vec<Example>, String> {
        let deadline = Deadline::new(self.timeout, &stop)?;
        let inputs = rows
            .first()
            .ok_or("provide input rows for the external teacher")?
            .input
            .len();
        if rows.len() > MAX_ROWS
            || !(1..=MAX_WIDTH).contains(&inputs)
            || !(1..=MAX_WIDTH).contains(&outputs)
            || rows.len().saturating_mul(inputs + outputs) > 4 << 20
            || rows
                .iter()
                .any(|r| r.input.len() != inputs || r.input.iter().any(|x| !x.is_finite()))
        {
            return Err("invalid or oversized external prediction data".into());
        }
        let samples = rows
            .iter()
            .map(|r| Observation {
                episode: r.episode,
                input: &r.input,
            })
            .collect();
        deadline.check()?;
        let response = transport::exchange(
            &mut transport::connect(&self.path)?,
            Outgoing::Predict {
                rows: samples,
                outputs,
            },
            &deadline,
        )?;
        let Incoming::Predictions(predictions) = response else {
            return Err("expected teacher predictions".into());
        };
        if predictions.len() != rows.len()
            || predictions
                .iter()
                .any(|v| v.len() != outputs || v.iter().any(|n| !n.is_finite()))
        {
            return Err("external teacher returned invalid predictions".into());
        }
        let labeled = rows
            .iter()
            .zip(predictions)
            .map(|(row, target)| Example {
                episode: row.episode,
                input: row.input.clone(),
                target,
            })
            .collect();
        deadline.check()?;
        Ok(labeled)
    }

    /// Send training rows and their aligned masks only. Validation, test and
    /// stress observations, labels and episode IDs remain local. Returned
    /// weights or rule source are inert candidates for the same review and
    /// comparison as a local fit. There is no implied activation.
    pub fn fit(
        &self,
        rows: &[Example],
        config: &Config,
        stop: impl Fn() -> bool,
    ) -> Result<Model, String> {
        let deadline = Deadline::new(self.timeout, &stop)?;
        if rows.len() > MAX_ROWS {
            return Err("external fit exceeds 262144 rows".into());
        }
        config.validate_examples(rows)?;
        let shape = (rows[0].input.len(), rows[0].target.len());
        let splits = config.partitions(rows)?;
        let mut training = Vec::new();
        let mut settings = config.clone();
        settings.masks.clear();
        settings.splits.clear();
        for (i, row) in rows.iter().enumerate() {
            if splits.get(&row.episode) == Some(&Split::Train) {
                training.push(row);
                if let Some(mask) = config.masks.get(i) {
                    settings.masks.push(mask.clone());
                }
                settings.splits.insert(row.episode, Split::Train);
            }
        }
        deadline.check()?;
        let response = transport::exchange(
            &mut transport::connect(&self.path)?,
            Outgoing::Fit {
                rows: training,
                config: Box::new(settings),
            },
            &deadline,
        )?;
        let model = match response {
            Incoming::Weights {
                widths,
                weights,
                biases,
            } => Model::dense(widths, weights, biases)?,
            Incoming::Rule { text } => Model::rule(&text, shape.0, shape.1)?,
            _ => return Err("expected fitted weights or rule source".into()),
        };
        if model.shape()? != shape {
            return Err("fitted model does not match the training shape".into());
        }
        deadline.check()?;
        Ok(model)
    }
}
