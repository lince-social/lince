//! Capturing a selected simulation interval (stage 143; tasks 20.T01 and 20.T02, D20.1 and
//! D20.3 to D20.5).
//!
//! - **What a recording is** (D20.1). The command log of a domain that replays, plus periodic
//!   snapshots of its state, with its clock, its source and its budget. A command is an input
//!   set at the domain's time; a snapshot ([`Checkpoint`]) is the domain's state as bytes
//!   ([`StateBytes`]) every [`Plan::stride`] steps, with its state hash and how many commands
//!   came before it. Replaying the commands from the first snapshot gives the recorded final
//!   hash ([`Recording::replay`]).
//! - **Observations are a cache.** Selected outputs sampled every [`Plan::observe_stride`] steps,
//!   for fast scrubbing only; nothing replays from them, and the inspection says so.
//! - **Nothing by default.** A capture records only the domain and the outputs its [`Plan`]
//!   names, only between [`Capture::start`] and [`Capture::stop`], and stops at its byte or
//!   time budget ([`Status::Truncated`]).
//! - **Storage** (D20.3). Records are gathered into chunks of at most about [`CHUNK_BYTES`],
//!   written under their BLAKE3 hash (content addressed), and a manifest lists them in order;
//!   the manifest is rewritten (atomically) whenever a chunk is written, so an interrupted
//!   capture reopens as a partial recording whose coverage ends at its last snapshot. The
//!   chunks the manifest lists are the recording's pins. Placing the directory in the one
//!   store as a document is left to the store's recording adapter.
//! - **Budgets** (D20.5): the snapshot stride, the cache's bytes per body-second and the seek
//!   bound (the stride, in steps) are stated by [`Recording::lines`].

mod seek;
pub use seek::Seek;

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use lince_wire::stepping::{Causality, PortId, StateBytes, StepError, Stepping, Time, Value};

/// The manifest's first line.
pub const FORMAT: &str = "lince-recording 1";
/// A chunk is written once its records reach this many bytes, and at every snapshot.
pub const CHUNK_BYTES: usize = 16 * 1024;
const MANIFEST: &str = "manifest";
const MANIFEST_TEMP: &str = "manifest.writing";
const CHUNKS: &str = "chunks";
/// The longest snapshot a recording reads back, bytes.
const MAX_SNAPSHOT: usize = 64 * 1024 * 1024;

const COMMAND: u8 = 1;
const CHECKPOINT: u8 = 2;
const OBSERVATION: u8 = 3;

/// What to record and within which bounds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// What is selected, in words: the domain and its parts.
    pub selection: String,
    /// The run or source the inputs come from.
    pub source: String,
    /// Steps between snapshots: the seek bound.
    pub stride: u32,
    /// Outputs sampled into the scrubbing cache; empty: no cache.
    pub observe: Vec<PortId>,
    /// Steps between cache samples.
    pub observe_stride: u32,
    /// How many bodies the selection holds, for the cache's bytes per body-second.
    pub bodies: u32,
    /// The most bytes the recording may take.
    pub max_bytes: u64,
    /// The longest interval it may cover, ns.
    pub max_duration: Time,
}

/// How a recording ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// It was never stopped: the capture was interrupted.
    Interrupted,
    /// Stopped by its owner.
    Complete,
    /// Stopped at a budget, with the reason.
    Truncated(String),
}

/// An input set at the domain's time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Command {
    pub time: Time,
    pub port: PortId,
    pub value: Value,
}

/// A snapshot of the domain's state.
#[derive(Clone, Debug, PartialEq)]
pub struct Checkpoint {
    pub time: Time,
    /// How many commands came before it.
    pub commands: u64,
    pub hash: u64,
    pub bytes: Vec<u8>,
}

/// A cached sample of an output.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observation {
    pub time: Time,
    pub port: PortId,
    pub value: Value,
}

/// One written chunk, as the manifest lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChunkInfo {
    /// Its BLAKE3 hash, hexadecimal: its name.
    pub hash: String,
    pub bytes: u64,
    pub first: Time,
    pub last: Time,
}

/// Why a capture or a recording failed.
#[derive(Debug)]
pub enum CaptureError {
    Io(std::io::Error),
    /// The manifest or a chunk does not read: what is wrong.
    Format(String),
    Domain(StepError),
    /// The plan is not usable: what is wrong.
    Plan(&'static str),
    /// The directory holds a recording already.
    Exists,
    /// The recording has no snapshot to replay from.
    NoCheckpoint,
    /// A replay did not reach the recorded state.
    Mismatch {
        at: Time,
        recorded: u64,
        replayed: u64,
    },
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CaptureError::Io(e) => write!(f, "The recording could not be written or read: {e}"),
            CaptureError::Format(what) => write!(f, "The recording does not read: {what}"),
            CaptureError::Domain(e) => write!(f, "The domain refused: {e}"),
            CaptureError::Plan(what) => write!(f, "The capture plan is not usable: {what}"),
            CaptureError::Exists => f.write_str("The folder holds a recording already."),
            CaptureError::NoCheckpoint => f.write_str("The recording has no snapshot."),
            CaptureError::Mismatch {
                at,
                recorded,
                replayed,
            } => write!(
                f,
                "At {:.3} s the replay reached {replayed:016x}, not the recorded {recorded:016x}.",
                seconds(*at)
            ),
        }
    }
}

impl std::error::Error for CaptureError {}

impl From<std::io::Error> for CaptureError {
    fn from(e: std::io::Error) -> Self {
        CaptureError::Io(e)
    }
}

impl From<StepError> for CaptureError {
    fn from(e: StepError) -> Self {
        CaptureError::Domain(e)
    }
}

fn seconds(t: Time) -> f64 {
    t as f64 * 1e-9
}

fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn put_value(out: &mut Vec<u8>, value: Value) {
    match value {
        Value::Bool(b) => {
            out.push(0);
            out.extend_from_slice(&u64::from(b).to_le_bytes());
        }
        Value::Int(i) => {
            out.push(1);
            out.extend_from_slice(&i.to_le_bytes());
        }
        Value::Real(r) => {
            out.push(2);
            out.extend_from_slice(&r.to_le_bytes());
        }
    }
}

/// Reads records back out of a chunk.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], CaptureError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| CaptureError::Format("a chunk ends inside a record".into()))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, CaptureError> {
        Ok(self.take(1)?[0])
    }

    fn u64(&mut self) -> Result<u64, CaptureError> {
        let mut a = [0u8; 8];
        a.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(a))
    }

    fn u16(&mut self) -> Result<u16, CaptureError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, CaptureError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn value(&mut self) -> Result<Value, CaptureError> {
        let tag = self.u8()?;
        let raw = self.u64()?;
        match tag {
            0 => Ok(Value::Bool(raw != 0)),
            1 => Ok(Value::Int(i64::from_le_bytes(raw.to_le_bytes()))),
            2 => Ok(Value::Real(f64::from_bits(raw))),
            _ => Err(CaptureError::Format("a value of no known type".into())),
        }
    }
}

/// A capture in progress: the caller routes the domain's inputs and advances through it.
#[derive(Debug)]
pub struct Capture {
    dir: PathBuf,
    plan: Plan,
    domain: String,
    period: Time,
    start: Time,
    chunks: Vec<ChunkInfo>,
    pending: Vec<u8>,
    pending_first: Option<Time>,
    pending_last: Time,
    commands: u64,
    since_snapshot: u32,
    since_observe: u32,
    written: u64,
    snapshot_bytes: u64,
    /// Set once it stops recording at a budget.
    truncated: Option<(String, Time, u64)>,
    last_checkpoint: Time,
}

impl Capture {
    /// Starts recording `domain` into `dir` (made if absent, refused if it holds a recording):
    /// its first snapshot is written at once.
    pub fn start<D: StateBytes>(
        dir: &Path,
        plan: Plan,
        domain: &D,
    ) -> Result<Capture, CaptureError> {
        if plan.stride == 0 || plan.observe_stride == 0 {
            return Err(CaptureError::Plan("strides are at least one step"));
        }
        if plan.max_bytes == 0 || plan.max_duration == 0 {
            return Err(CaptureError::Plan(
                "a capture needs a byte and a time budget",
            ));
        }
        if plan.observe.iter().any(|p| {
            domain
                .ports()
                .get(usize::from(*p))
                .is_none_or(|port| port.causality != Causality::Output)
        }) {
            return Err(CaptureError::Plan("only the domain's outputs are observed"));
        }
        let period = domain.clock().period;
        if period == 0 {
            return Err(CaptureError::Plan(
                "only a domain on a fixed clock is captured",
            ));
        }
        if dir.join(MANIFEST).exists() {
            return Err(CaptureError::Exists);
        }
        fs::create_dir_all(dir.join(CHUNKS))?;
        let mut capture = Capture {
            dir: dir.to_path_buf(),
            plan,
            domain: domain.name().to_string(),
            period,
            start: domain.now(),
            chunks: Vec::new(),
            pending: Vec::new(),
            pending_first: None,
            pending_last: domain.now(),
            commands: 0,
            since_snapshot: 0,
            since_observe: 0,
            written: 0,
            snapshot_bytes: 0,
            truncated: None,
            last_checkpoint: domain.now(),
        };
        capture.snapshot(domain)?;
        capture.snapshot_bytes = capture.pending.len() as u64;
        capture.flush(None)?;
        Ok(capture)
    }

    /// Whether it still records.
    pub fn recording(&self) -> bool {
        self.truncated.is_none()
    }

    /// The bytes written and gathered so far.
    pub fn bytes(&self) -> u64 {
        self.written.saturating_add(self.pending.len() as u64)
    }

    /// What `duration` of capture will take: a snapshot per stride and the cache's samples
    /// (commands come on top, as the caller sends them).
    pub fn estimate(&self, duration: Time) -> u64 {
        let steps = duration / self.period;
        let snapshots = steps / u64::from(self.plan.stride) + 1;
        let samples = steps / u64::from(self.plan.observe_stride) * self.plan.observe.len() as u64;
        snapshots
            .saturating_mul(self.snapshot_bytes)
            .saturating_add(samples.saturating_mul(OBSERVATION_BYTES))
    }

    /// The interval covered so far.
    pub fn covered(&self) -> (Time, Time) {
        match &self.truncated {
            Some((_, end, _)) => (self.start, *end),
            None => (self.start, self.pending_last),
        }
    }

    /// Sets an input of `domain` and, while recording, logs it at the domain's time.
    pub fn input<D: StateBytes>(
        &mut self,
        domain: &mut D,
        port: PortId,
        value: Value,
    ) -> Result<(), CaptureError> {
        domain.set_input(port, value)?;
        if !self.recording() {
            return Ok(());
        }
        let time = domain.now();
        self.begin(time);
        self.pending.push(COMMAND);
        self.pending.extend_from_slice(&time.to_le_bytes());
        self.pending.extend_from_slice(&port.to_le_bytes());
        put_value(&mut self.pending, value);
        self.commands = self.commands.saturating_add(1);
        if self.pending.len() >= CHUNK_BYTES {
            self.flush(None)?;
        }
        self.check_budget(domain)
    }

    /// Advances `domain` to `t` one step at a time, taking the cache's samples and the snapshots
    /// as they fall due.
    pub fn advance<D: StateBytes>(&mut self, domain: &mut D, t: Time) -> Result<(), CaptureError> {
        while let Some(next) = domain.clock().next_after(domain.now()) {
            if next > t {
                break;
            }
            let reached = domain.advance_to(next).reached;
            if reached < next {
                break;
            }
            if !self.recording() {
                continue;
            }
            self.since_observe = self.since_observe.saturating_add(1);
            if self.since_observe >= self.plan.observe_stride {
                self.since_observe = 0;
                let time = domain.now();
                for port in self.plan.observe.clone() {
                    if let Some(value) = domain.output(port) {
                        self.begin(time);
                        self.pending.push(OBSERVATION);
                        self.pending.extend_from_slice(&time.to_le_bytes());
                        self.pending.extend_from_slice(&port.to_le_bytes());
                        put_value(&mut self.pending, value);
                    }
                }
            }
            self.since_snapshot = self.since_snapshot.saturating_add(1);
            if self.since_snapshot >= self.plan.stride {
                self.snapshot(domain)?;
                self.flush(None)?;
            } else if self.pending.len() >= CHUNK_BYTES {
                self.flush(None)?;
            }
            self.check_budget(domain)?;
        }
        domain.advance_to(t);
        Ok(())
    }

    /// Stops the capture: the recording ends at the domain's time with its state hash (or where
    /// a budget stopped it).
    pub fn stop<D: StateBytes>(mut self, domain: &D) -> Result<Recording, CaptureError> {
        let end = match self.truncated.clone() {
            Some((reason, end, hash)) => (Status::Truncated(reason), end, hash),
            None => (Status::Complete, domain.now(), domain.state_hash()),
        };
        self.flush(Some(end))?;
        Recording::open(&self.dir)
    }

    fn begin(&mut self, time: Time) {
        if self.pending_first.is_none() {
            self.pending_first = Some(time);
        }
        self.pending_last = time;
    }

    fn snapshot<D: StateBytes>(&mut self, domain: &D) -> Result<(), CaptureError> {
        let bytes = domain.state_bytes();
        let len = u32::try_from(bytes.len())
            .map_err(|_| CaptureError::Plan("a snapshot is under 4 GiB"))?;
        let time = domain.now();
        self.begin(time);
        self.pending.push(CHECKPOINT);
        self.pending.extend_from_slice(&time.to_le_bytes());
        self.pending.extend_from_slice(&self.commands.to_le_bytes());
        self.pending
            .extend_from_slice(&domain.state_hash().to_le_bytes());
        self.pending.extend_from_slice(&len.to_le_bytes());
        self.pending.extend_from_slice(&bytes);
        self.since_snapshot = 0;
        self.last_checkpoint = time;
        Ok(())
    }

    fn check_budget<D: StateBytes>(&mut self, domain: &D) -> Result<(), CaptureError> {
        let reason = if domain.now().saturating_sub(self.start) >= self.plan.max_duration {
            "time budget"
        } else if self.bytes() >= self.plan.max_bytes {
            "byte budget"
        } else {
            return Ok(());
        };
        let end = (domain.now(), domain.state_hash());
        self.truncated = Some((reason.to_string(), end.0, end.1));
        self.flush(Some((Status::Truncated(reason.to_string()), end.0, end.1)))
    }

    /// Writes the gathered records as a chunk, if any, then the manifest; `end` when the
    /// recording ends here.
    fn flush(&mut self, end: Option<(Status, Time, u64)>) -> Result<(), CaptureError> {
        if !self.pending.is_empty() {
            let hash = blake3::hash(&self.pending).to_hex().to_string();
            fs::write(self.dir.join(CHUNKS).join(&hash), &self.pending)?;
            self.chunks.push(ChunkInfo {
                hash,
                bytes: self.pending.len() as u64,
                first: self.pending_first.unwrap_or(self.pending_last),
                last: self.pending_last,
            });
            self.written = self.written.saturating_add(self.pending.len() as u64);
            self.pending.clear();
            self.pending_first = None;
        }
        let p = &self.plan;
        let mut m = String::new();
        m.push_str(FORMAT);
        m.push('\n');
        m.push_str(&format!("domain {}\n", one_line(&self.domain)));
        m.push_str(&format!("selection {}\n", one_line(&p.selection)));
        m.push_str(&format!("source {}\n", one_line(&p.source)));
        m.push_str(&format!("clock {}\n", self.period));
        m.push_str(&format!("stride {}\n", p.stride));
        let observe: Vec<String> = p.observe.iter().map(|o| o.to_string()).collect();
        m.push_str(&format!("observe {}\n", observe.join(" ")));
        m.push_str(&format!("observe-stride {}\n", p.observe_stride));
        m.push_str(&format!("bodies {}\n", p.bodies));
        m.push_str(&format!("budget {} {}\n", p.max_bytes, p.max_duration));
        m.push_str(&format!("start {}\n", self.start));
        match &end {
            None => m.push_str("status recording\n"),
            Some((Status::Interrupted, ..)) => m.push_str("status recording\n"),
            Some((Status::Complete, t, hash)) => {
                m.push_str(&format!(
                    "status complete\nend {t}\nfinal-hash {hash:016x}\n"
                ));
            }
            Some((Status::Truncated(reason), t, hash)) => m.push_str(&format!(
                "status truncated {}\nend {t}\nfinal-hash {hash:016x}\n",
                one_line(reason)
            )),
        }
        for c in &self.chunks {
            m.push_str(&format!(
                "chunk {} {} {} {}\n",
                c.hash, c.bytes, c.first, c.last
            ));
        }
        let temp = self.dir.join(MANIFEST_TEMP);
        fs::write(&temp, m.as_bytes())?;
        fs::rename(&temp, self.dir.join(MANIFEST))?;
        Ok(())
    }
}

/// The bytes of one cached sample: tag, time, port, value.
const OBSERVATION_BYTES: u64 = 1 + 8 + 2 + 9;

/// A recording read back from its folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub dir: PathBuf,
    pub domain: String,
    pub selection: String,
    pub source: String,
    /// The domain's step, ns.
    pub clock: Time,
    pub stride: u32,
    pub observe: Vec<PortId>,
    pub observe_stride: u32,
    pub bodies: u32,
    pub max_bytes: u64,
    pub max_duration: Time,
    pub start: Time,
    pub status: Status,
    /// Where a stopped recording ends.
    pub end: Option<Time>,
    pub final_hash: Option<u64>,
    pub chunks: Vec<ChunkInfo>,
    /// Chunks the manifest lists whose bytes are missing or do not match their hash: the
    /// recording reads up to the first of them.
    pub missing: Vec<String>,
    pub commands: Vec<Command>,
    pub checkpoints: Vec<Checkpoint>,
    pub observations: Vec<Observation>,
}

fn field<'a>(lines: &'a [&'a str], key: &str) -> Result<&'a str, CaptureError> {
    lines
        .iter()
        .copied()
        .find_map(|l: &'a str| {
            l.strip_prefix(key)
                .and_then(|rest| rest.strip_prefix(' ').or(rest.is_empty().then_some("")))
        })
        .ok_or_else(|| CaptureError::Format(format!("the manifest has no {key}")))
}

fn number<T: std::str::FromStr>(text: &str, what: &str) -> Result<T, CaptureError> {
    text.trim()
        .parse()
        .map_err(|_| CaptureError::Format(format!("the manifest's {what} is not a number")))
}

impl Recording {
    /// Reads the recording in `dir`: its manifest, then every chunk it lists, checking each
    /// against its hash.
    pub fn open(dir: &Path) -> Result<Recording, CaptureError> {
        let text = fs::read_to_string(dir.join(MANIFEST))?;
        let lines: Vec<&str> = text.lines().collect();
        if lines.first() != Some(&FORMAT) {
            return Err(CaptureError::Format(
                "not a recording of this format".into(),
            ));
        }
        let budget: Vec<&str> = field(&lines, "budget")?.split(' ').collect();
        let (max_bytes, max_duration) = match budget.as_slice() {
            [b, t] => (number(b, "byte budget")?, number(t, "time budget")?),
            _ => return Err(CaptureError::Format("the budget is two numbers".into())),
        };
        let status_text = field(&lines, "status")?;
        let status = match status_text.split_once(' ') {
            Some(("truncated", reason)) => Status::Truncated(reason.to_string()),
            _ if status_text == "complete" => Status::Complete,
            _ if status_text == "recording" => Status::Interrupted,
            _ => return Err(CaptureError::Format("an unknown status".into())),
        };
        let (end, final_hash) = if status == Status::Interrupted {
            (None, None)
        } else {
            let hash = u64::from_str_radix(field(&lines, "final-hash")?.trim(), 16)
                .map_err(|_| CaptureError::Format("the final hash is not hexadecimal".into()))?;
            (Some(number(field(&lines, "end")?, "end")?), Some(hash))
        };
        let observe_text = field(&lines, "observe")?;
        let observe = observe_text
            .split_whitespace()
            .map(|p| number(p, "observed port"))
            .collect::<Result<Vec<PortId>, _>>()?;
        let mut chunks = Vec::new();
        for l in &lines {
            let Some(rest) = l.strip_prefix("chunk ") else {
                continue;
            };
            let parts: Vec<&str> = rest.split(' ').collect();
            let [hash, bytes, first, last] = parts.as_slice() else {
                return Err(CaptureError::Format("a chunk line has four fields".into()));
            };
            if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(CaptureError::Format(
                    "a chunk is not named by its hash".into(),
                ));
            }
            chunks.push(ChunkInfo {
                hash: (*hash).to_string(),
                bytes: number(bytes, "chunk size")?,
                first: number(first, "chunk start")?,
                last: number(last, "chunk end")?,
            });
        }
        let mut recording = Recording {
            dir: dir.to_path_buf(),
            domain: field(&lines, "domain")?.to_string(),
            selection: field(&lines, "selection")?.to_string(),
            source: field(&lines, "source")?.to_string(),
            clock: number(field(&lines, "clock")?, "clock")?,
            stride: number(field(&lines, "stride")?, "stride")?,
            observe,
            observe_stride: number(field(&lines, "observe-stride")?, "cache stride")?,
            bodies: number(field(&lines, "bodies")?, "body count")?,
            max_bytes,
            max_duration,
            start: number(field(&lines, "start")?, "start")?,
            status,
            end,
            final_hash,
            chunks: Vec::new(),
            missing: Vec::new(),
            commands: Vec::new(),
            checkpoints: Vec::new(),
            observations: Vec::new(),
        };
        let mut readable = true;
        for chunk in chunks {
            if readable {
                match fs::read(dir.join(CHUNKS).join(&chunk.hash)) {
                    Ok(bytes)
                        if bytes.len() as u64 == chunk.bytes
                            && blake3::hash(&bytes).to_hex().as_str() == chunk.hash =>
                    {
                        recording.decode(&bytes)?;
                    }
                    _ => readable = false,
                }
            }
            if !readable {
                recording.missing.push(chunk.hash.clone());
            }
            recording.chunks.push(chunk);
        }
        Ok(recording)
    }

    fn decode(&mut self, bytes: &[u8]) -> Result<(), CaptureError> {
        let mut c = Cursor { bytes, at: 0 };
        while c.at < bytes.len() {
            match c.u8()? {
                COMMAND => {
                    let time = c.u64()?;
                    let port = c.u16()?;
                    let value = c.value()?;
                    self.commands.push(Command { time, port, value });
                }
                CHECKPOINT => {
                    let time = c.u64()?;
                    let commands = c.u64()?;
                    let hash = c.u64()?;
                    let len = usize::try_from(c.u32()?).unwrap_or(usize::MAX);
                    if len > MAX_SNAPSHOT {
                        return Err(CaptureError::Format("a snapshot is too large".into()));
                    }
                    let bytes = c.take(len)?.to_vec();
                    self.checkpoints.push(Checkpoint {
                        time,
                        commands,
                        hash,
                        bytes,
                    });
                }
                OBSERVATION => {
                    let time = c.u64()?;
                    let port = c.u16()?;
                    let value = c.value()?;
                    self.observations.push(Observation { time, port, value });
                }
                _ => return Err(CaptureError::Format("a record of no known kind".into())),
            }
        }
        Ok(())
    }

    /// The bytes its chunks take.
    pub fn bytes(&self) -> u64 {
        self.chunks.iter().map(|c| c.bytes).sum()
    }

    /// The interval it can re-execute: to its end when stopped; to its last snapshot read when
    /// interrupted or when a chunk is missing.
    pub fn coverage(&self) -> (Time, Time) {
        let last_checkpoint = self.checkpoints.last().map_or(self.start, |c| c.time);
        match self.end {
            Some(end) if self.missing.is_empty() => (self.start, end),
            _ => (self.start, last_checkpoint),
        }
    }

    /// Replays the recorded commands from the first snapshot in `domain` (an inert copy of the
    /// recorded domain) to the end of the coverage; returns the state hash reached, and checks
    /// it against the recorded final hash when the recording has one.
    pub fn replay<D: StateBytes>(&self, domain: &mut D) -> Result<u64, CaptureError> {
        let (_, until) = self.coverage();
        let complete = self.end.is_some() && self.missing.is_empty();
        let upto = if complete {
            self.commands.len()
        } else {
            self.checkpoints
                .last()
                .map_or(0, |c| usize::try_from(c.commands).unwrap_or(usize::MAX))
        };
        let hash = self.run(domain, upto, until)?;
        let recorded = if complete {
            self.final_hash
        } else {
            self.checkpoints.last().map(|c| c.hash)
        };
        match recorded {
            Some(recorded) if recorded != hash => Err(CaptureError::Mismatch {
                at: until,
                recorded,
                replayed: hash,
            }),
            _ => Ok(hash),
        }
    }

    /// Replays from the first snapshot past every later one and checks each one's hash; returns
    /// how many were checked.
    pub fn verify<D: StateBytes>(&self, domain: &mut D) -> Result<usize, CaptureError> {
        for c in self.checkpoints.iter().skip(1) {
            let hash = self.run(
                domain,
                usize::try_from(c.commands).unwrap_or(usize::MAX),
                c.time,
            )?;
            if hash != c.hash {
                return Err(CaptureError::Mismatch {
                    at: c.time,
                    recorded: c.hash,
                    replayed: hash,
                });
            }
        }
        Ok(self.checkpoints.len().saturating_sub(1))
    }

    /// Restores the first snapshot, applies the commands before index `upto` at their times and
    /// advances to `until`.
    fn run<D: StateBytes>(
        &self,
        domain: &mut D,
        upto: usize,
        until: Time,
    ) -> Result<u64, CaptureError> {
        let first = self.checkpoints.first().ok_or(CaptureError::NoCheckpoint)?;
        domain.set_state_bytes(&first.bytes)?;
        if domain.state_hash() != first.hash {
            return Err(CaptureError::Mismatch {
                at: first.time,
                recorded: first.hash,
                replayed: domain.state_hash(),
            });
        }
        let from = usize::try_from(first.commands).unwrap_or(usize::MAX);
        for command in self
            .commands
            .iter()
            .take(upto.min(self.commands.len()))
            .skip(from)
        {
            reach(domain, command.time);
            domain.set_input(command.port, command.value)?;
        }
        reach(domain, until);
        Ok(domain.state_hash())
    }

    /// What it holds, for inspection: its status, coverage, size and budgets, then which
    /// observations exist with their counts and time bounds.
    pub fn lines(&self) -> Vec<String> {
        let (from, to) = self.coverage();
        let status = match &self.status {
            Status::Interrupted => "Interrupted (partial)".to_string(),
            Status::Complete => "Complete".to_string(),
            Status::Truncated(reason) => format!("Truncated at its {reason}"),
        };
        let mut out = vec![
            format!(
                "Recording {status} · {:.3}–{:.3} s · {} bytes in {} chunks",
                seconds(from),
                seconds(to),
                self.bytes(),
                self.chunks.len()
            ),
            format!(
                "{} · source {} · clock {:.3} ms",
                self.selection,
                self.source,
                self.clock as f64 * 1e-6
            ),
            format!(
                "Commands {} · snapshots {} every {} steps (seek bound {} steps, {:.1} ms)",
                self.commands.len(),
                self.checkpoints.len(),
                self.stride,
                self.stride,
                (u64::from(self.stride) * self.clock) as f64 * 1e-6
            ),
            format!(
                "Budget {} bytes · {:.1} s",
                self.max_bytes,
                seconds(self.max_duration)
            ),
        ];
        if let (Ok(bytes), Ok(rate)) = (self.stored_bytes(), self.bytes_per_body_second()) {
            out.push(format!(
                "Stored {bytes} bytes including manifest · {rate:.1} bytes per body-second"
            ));
        }
        if !self.missing.is_empty() {
            out.push(format!(
                "Missing {} chunks: nothing after them is read",
                self.missing.len()
            ));
        }
        if self.observe.is_empty() {
            out.push("Cache · none".to_string());
        } else {
            let span = seconds(to.saturating_sub(from)).max(1e-9);
            let cache = self.observations.len() as u64 * OBSERVATION_BYTES;
            out.push(format!(
                "Cache · {:.0} bytes per body-second · scrubbing only, never replayed",
                cache as f64 / span / f64::from(self.bodies.max(1))
            ));
            for port in &self.observe {
                let times: Vec<Time> = self
                    .observations
                    .iter()
                    .filter(|o| o.port == *port)
                    .map(|o| o.time)
                    .collect();
                match (times.first(), times.last()) {
                    (Some(a), Some(b)) => out.push(format!(
                        "Observed port {port} · {} samples · {:.3}–{:.3} s",
                        times.len(),
                        seconds(*a),
                        seconds(*b)
                    )),
                    _ => out.push(format!("Observed port {port} · no samples")),
                }
            }
        }
        out
    }
}

/// Advances `domain` until its time reaches `t` or it stops making progress.
fn reach<D: Stepping>(domain: &mut D, t: Time) {
    while domain.now() < t {
        let before = domain.now();
        let advanced = domain.advance_to(t);
        if advanced.reached <= before && advanced.work == 0 {
            break;
        }
    }
}

#[cfg(test)]
mod tests;
