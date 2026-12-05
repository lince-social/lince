//! Providers of camera frames (CFE.T02, CV.R01): one interface for a network camera and for an
//! independently supplied plugin producer.
//!
//! - [`EspWire`]: the ESP camera demo's actual protocol, recovered from its firmware
//!   (`crates/ailuros/firmware/iroh/src/client.rs`) and its codec (`crates/ailuros/protocol`):
//!   frames of a kind byte (0 control, 1 metadata, 2 data) and a big-endian `u32` length, at most
//!   4,096 bytes for control and metadata and 512 KiB for data; each picture is a metadata frame
//!   `{"epoch","sequence","captured_at","content_type"}` followed by its data frame. It reads the
//!   bytes of any connection (`std::io::Read`): the device's iroh stream in the program, a
//!   [`Loopback`] in tests, so no test opens a network or a camera.
//! - [`SyntheticRoom`]: an in-process plugin producer (`plugin:lince.synthetic-room`) generating
//!   the canonical fixture's room deterministically: a light level that follows a sequence and a
//!   square that moves, at a set cadence, with a control to change its format or stall it.
//!
//! Both give [`Encoded`] frames; nothing here decodes.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read};
use std::sync::{Arc, Mutex};

use super::Encoding;
use super::decode::Synthetic;

/// The ESP wire's frame header: a kind byte and a big-endian length.
pub const HEADER_BYTES: usize = 5;
/// The ESP wire's largest control or metadata payload.
pub const MAX_CONTROL: usize = 4096;
/// The ESP wire's largest data payload.
pub const MAX_DATA: usize = 512 * 1024;
/// The most bytes a turn reads from a connection.
pub const READ_CHUNK: usize = 64 * 1024;
/// The most frames a provider gives in one turn; older ones are dropped at the source.
pub const MAX_BATCH: usize = 8;

/// An encoded frame as a provider gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoded {
    /// The stream's epoch: sequences are compared within one epoch only.
    pub epoch: String,
    pub sequence: u64,
    /// On the source's clock, when it stamps frames.
    pub capture_ns: Option<u64>,
    pub encoding: Encoding,
    /// The size, when the provider knows it before decoding.
    pub size: Option<[u32; 2]>,
    pub bytes: Vec<u8>,
}

/// What a provider can do (CV.R01): discovery and the operations it supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Describe,
    Open,
    /// One still picture on request.
    Request,
    Subscribe,
    /// Change the format or the rate of an open stream.
    Update,
    Close,
}

/// A provider's advertisement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// Namespaced: `ailuros.wire`, `plugin:<name>`.
    pub provider: String,
    pub encodings: Vec<Encoding>,
    pub still: bool,
    pub video: bool,
    pub max_size: [u32; 2],
    pub max_rate: u32,
    pub operations: Vec<Operation>,
}

/// A source of encoded frames.
pub trait Provider: Send + std::fmt::Debug {
    fn offer(&self) -> Offer;
    /// Starts acquiring. Called with the first consumer allowed pixels, never at registration.
    fn open(&mut self) -> Result<(), String>;
    /// The frames that came since the last turn (at most [`MAX_BATCH`]). An error is a broken or
    /// hostile stream: the provider is closed and reopened only by a new grant.
    fn poll(&mut self, now_ns: u64) -> Result<Vec<Encoded>, String>;
    fn close(&mut self);
    fn is_open(&self) -> bool;
}

/// One ESP wire frame: `kind` and its payload.
pub fn esp_frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_BYTES + payload.len());
    out.push(kind);
    out.extend_from_slice(
        &u32::try_from(payload.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    out.extend_from_slice(payload);
    out
}

/// One picture as the ESP firmware publishes it: the metadata frame, then the data frame.
pub fn esp_picture(
    epoch: &str,
    sequence: u64,
    captured_ms: i64,
    mime: &str,
    bytes: &[u8],
) -> Vec<u8> {
    let meta = serde_json::json!({
        "epoch": epoch,
        "sequence": sequence,
        "captured_at": captured_ms,
        "content_type": mime,
    })
    .to_string();
    let mut out = esp_frame(1, meta.as_bytes());
    out.extend_from_slice(&esp_frame(2, bytes));
    out
}

#[derive(Debug)]
struct Meta {
    epoch: String,
    sequence: u64,
    captured_ms: i64,
    encoding: Encoding,
}

fn parse_meta(payload: &[u8]) -> Result<Meta, String> {
    let v: serde_json::Value =
        serde_json::from_slice(payload).map_err(|_| "the metadata is not JSON".to_string())?;
    let o = v.as_object().ok_or("the metadata is not an object")?;
    if o.keys()
        .any(|k| !["epoch", "sequence", "captured_at", "content_type"].contains(&k.as_str()))
    {
        return Err("the metadata has an unknown field".into());
    }
    let epoch = o
        .get("epoch")
        .and_then(|e| e.as_str())
        .filter(|e| !e.is_empty() && e.len() <= 64)
        .ok_or("the metadata has no epoch")?;
    let sequence = o
        .get("sequence")
        .and_then(serde_json::Value::as_u64)
        .ok_or("the metadata has no sequence")?;
    let captured_ms = o
        .get("captured_at")
        .and_then(serde_json::Value::as_i64)
        .ok_or("the metadata has no capture time")?;
    let mime = o
        .get("content_type")
        .and_then(|c| c.as_str())
        .ok_or("the metadata has no content type")?;
    let encoding = Encoding::from_mime(mime)
        .ok_or_else(|| format!("the content type {mime} is not supported"))?;
    Ok(Meta {
        epoch: epoch.to_string(),
        sequence,
        captured_ms,
        encoding,
    })
}

/// The ESP camera's wire over any connection.
pub struct EspWire {
    connect: Box<dyn FnMut() -> Result<Box<dyn Read + Send>, String> + Send>,
    connection: Option<Box<dyn Read + Send>>,
    buffer: Vec<u8>,
    pending: Option<Meta>,
    /// Bytes read from the connection, all turns.
    pub bytes_read: u64,
}

impl std::fmt::Debug for EspWire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EspWire")
            .field("open", &self.connection.is_some())
            .field("buffered", &self.buffer.len())
            .field("bytes_read", &self.bytes_read)
            .finish_non_exhaustive()
    }
}

impl EspWire {
    /// A wire that connects, when opened, through `connect` (the program's iroh stream to the
    /// device, a [`Loopback`] in tests).
    pub fn new(
        connect: impl FnMut() -> Result<Box<dyn Read + Send>, String> + Send + 'static,
    ) -> EspWire {
        EspWire {
            connect: Box::new(connect),
            connection: None,
            buffer: Vec::new(),
            pending: None,
            bytes_read: 0,
        }
    }

    fn frames(&mut self, out: &mut VecDeque<Encoded>) -> Result<(), String> {
        loop {
            if self.buffer.len() < HEADER_BYTES {
                return Ok(());
            }
            let kind = self.buffer[0];
            let mut len = [0u8; 4];
            len.copy_from_slice(&self.buffer[1..5]);
            let len = usize::try_from(u32::from_be_bytes(len)).map_err(|_| "a frame too long")?;
            let limit = match kind {
                0 | 1 => MAX_CONTROL,
                2 => MAX_DATA,
                _ => return Err(format!("unknown frame kind {kind}")),
            };
            if len == 0 || len > limit {
                return Err(format!("a frame of {len} bytes exceeds its kind's limit"));
            }
            let total = HEADER_BYTES.checked_add(len).ok_or("a frame too long")?;
            if self.buffer.len() < total {
                return Ok(());
            }
            let payload: Vec<u8> = self.buffer[HEADER_BYTES..total].to_vec();
            self.buffer.drain(..total);
            match kind {
                0 => {}
                1 => {
                    if self.pending.is_some() {
                        return Err("two metadata frames without data".into());
                    }
                    self.pending = Some(parse_meta(&payload)?);
                }
                _ => {
                    let meta = self.pending.take().ok_or("a data frame without metadata")?;
                    let size = (meta.encoding == Encoding::Synthetic)
                        .then(|| Synthetic::decode(&payload).ok().map(|s| s.size))
                        .flatten();
                    let capture_ns = u64::try_from(meta.captured_ms)
                        .ok()
                        .and_then(|ms| ms.checked_mul(1_000_000));
                    out.push_back(Encoded {
                        epoch: meta.epoch,
                        sequence: meta.sequence,
                        capture_ns,
                        encoding: meta.encoding,
                        size,
                        bytes: payload,
                    });
                    while out.len() > MAX_BATCH {
                        out.pop_front();
                    }
                }
            }
        }
    }
}

impl Provider for EspWire {
    fn offer(&self) -> Offer {
        Offer {
            provider: "ailuros.wire".into(),
            encodings: vec![Encoding::Jpeg, Encoding::Synthetic],
            still: false,
            video: true,
            max_size: [1920, 1080],
            max_rate: 30,
            operations: vec![
                Operation::Describe,
                Operation::Open,
                Operation::Subscribe,
                Operation::Close,
            ],
        }
    }

    fn open(&mut self) -> Result<(), String> {
        self.connection = Some((self.connect)()?);
        self.buffer.clear();
        self.pending = None;
        Ok(())
    }

    fn poll(&mut self, _now_ns: u64) -> Result<Vec<Encoded>, String> {
        let Some(mut connection) = self.connection.take() else {
            return Ok(Vec::new());
        };
        let mut out = VecDeque::new();
        let mut chunk = vec![0u8; READ_CHUNK];
        // Read while there is room for one more frame and the connection has bytes, parsing as
        // it comes, so the buffer never holds more than a frame and a chunk. On an error the
        // connection is dropped: the wire is closed.
        loop {
            if self.buffer.len() >= HEADER_BYTES + MAX_DATA {
                break;
            }
            match connection.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    self.buffer.extend_from_slice(&chunk[..n]);
                    self.bytes_read = self
                        .bytes_read
                        .saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("the connection failed: {e}")),
            }
            self.frames(&mut out)?;
        }
        self.frames(&mut out)?;
        self.connection = Some(connection);
        Ok(out.into())
    }

    fn close(&mut self) {
        self.connection = None;
        self.buffer.clear();
        self.pending = None;
    }

    fn is_open(&self) -> bool {
        self.connection.is_some()
    }
}

/// An in-memory connection: what a writer puts in, a reader takes out; an empty one would block
/// (`WouldBlock`), as a quiet socket does. It stands for the device's network stream in tests and
/// in the Laboratory, so nothing opens a network.
#[derive(Clone, Debug, Default)]
pub struct Loopback {
    bytes: Arc<Mutex<VecDeque<u8>>>,
}

impl Loopback {
    pub fn new() -> Loopback {
        Loopback::default()
    }

    pub fn write(&self, bytes: &[u8]) {
        if let Ok(mut b) = self.bytes.lock() {
            b.extend(bytes.iter().copied());
        }
    }

    /// Bytes written and not yet read.
    pub fn waiting(&self) -> usize {
        self.bytes.lock().map_or(0, |b| b.len())
    }
}

impl Read for Loopback {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let mut b = self
            .bytes
            .lock()
            .map_err(|_| std::io::Error::other("poisoned"))?;
        if b.is_empty() {
            return Err(std::io::Error::from(ErrorKind::WouldBlock));
        }
        let n = out.len().min(b.len());
        for (slot, byte) in out.iter_mut().zip(b.drain(..n)) {
            *slot = byte;
        }
        Ok(n)
    }
}

/// The synthetic room's controls, shared with the producer once it is attached.
#[derive(Debug)]
struct RoomState {
    size: [u32; 2],
    period_ns: u64,
    stalled: bool,
    next_ns: Option<u64>,
    sequence: u64,
    epoch: u32,
    open: bool,
}

/// The light levels of the fixture's sequence: off, on, dim, on.
pub const LIGHTS: [u8; 4] = [16, 200, 96, 200];
/// Frames a light level holds for.
pub const LIGHT_FRAMES: u64 = 30;

/// The synthetic frame of `sequence` at `size`: the oracle the tests and the vision fixture
/// compare against.
pub fn room_frame(size: [u32; 2], sequence: u64) -> Synthetic {
    let light = LIGHTS[usize::try_from((sequence / LIGHT_FRAMES) % 4).unwrap_or(0)];
    let span_x = u64::from(size[0].saturating_sub(super::decode::SQUARE)).max(1);
    let span_y = u64::from(size[1].saturating_sub(super::decode::SQUARE)).max(1);
    let x = u32::try_from((sequence.saturating_mul(16)) % span_x).unwrap_or(0);
    let y = u32::try_from(span_y / 2).unwrap_or(0);
    Synthetic {
        size,
        sequence,
        light,
        square: [x, y],
    }
}

/// Controls the synthetic room after it was handed to the feeds.
#[derive(Clone, Debug)]
pub struct RoomControl {
    state: Arc<Mutex<RoomState>>,
}

impl RoomControl {
    /// Changes the delivered size (a new epoch's worth of frames at the new size).
    pub fn set_size(&self, size: [u32; 2]) {
        if let Ok(mut s) = self.state.lock() {
            s.size = size;
        }
    }

    /// Stops (or resumes) sending while staying connected.
    pub fn stall(&self, stalled: bool) {
        if let Ok(mut s) = self.state.lock() {
            s.stalled = stalled;
            if !stalled {
                s.next_ns = None;
            }
        }
    }

    /// Whether the producer is open (someone acquires it).
    pub fn is_open(&self) -> bool {
        self.state.lock().is_ok_and(|s| s.open)
    }

    /// The last sequence produced.
    pub fn sequence(&self) -> u64 {
        self.state.lock().map_or(0, |s| s.sequence)
    }
}

/// The in-process plugin producer of the synthetic room.
#[derive(Debug)]
pub struct SyntheticRoom {
    state: Arc<Mutex<RoomState>>,
}

impl SyntheticRoom {
    /// A room of `size` at `rate` frames a second, and its control.
    pub fn new(size: [u32; 2], rate: u32) -> (SyntheticRoom, RoomControl) {
        let state = Arc::new(Mutex::new(RoomState {
            size,
            period_ns: 1_000_000_000 / u64::from(rate.max(1)),
            stalled: false,
            next_ns: None,
            sequence: 0,
            epoch: 0,
            open: false,
        }));
        (
            SyntheticRoom {
                state: Arc::clone(&state),
            },
            RoomControl { state },
        )
    }
}

impl Provider for SyntheticRoom {
    fn offer(&self) -> Offer {
        Offer {
            provider: "plugin:lince.synthetic-room".into(),
            encodings: vec![Encoding::Synthetic],
            still: true,
            video: true,
            max_size: [3840, 2160],
            max_rate: 60,
            operations: vec![
                Operation::Describe,
                Operation::Open,
                Operation::Request,
                Operation::Subscribe,
                Operation::Update,
                Operation::Close,
            ],
        }
    }

    fn open(&mut self) -> Result<(), String> {
        let mut s = self.state.lock().map_err(|_| "poisoned".to_string())?;
        s.open = true;
        s.epoch = s.epoch.saturating_add(1);
        s.next_ns = None;
        Ok(())
    }

    fn poll(&mut self, now_ns: u64) -> Result<Vec<Encoded>, String> {
        let mut s = self.state.lock().map_err(|_| "poisoned".to_string())?;
        if !s.open || s.stalled {
            return Ok(Vec::new());
        }
        let mut out = VecDeque::new();
        let mut next = s.next_ns.unwrap_or(now_ns);
        while next <= now_ns {
            s.sequence = s.sequence.saturating_add(1);
            let frame = room_frame(s.size, s.sequence);
            out.push_back(Encoded {
                epoch: format!("room-{}", s.epoch),
                sequence: s.sequence,
                capture_ns: Some(next),
                encoding: Encoding::Synthetic,
                size: Some(s.size),
                bytes: frame.encode(),
            });
            while out.len() > MAX_BATCH {
                out.pop_front();
            }
            next = next.saturating_add(s.period_ns.max(1));
        }
        s.next_ns = Some(next);
        Ok(out.into())
    }

    fn close(&mut self) {
        if let Ok(mut s) = self.state.lock() {
            s.open = false;
        }
    }

    fn is_open(&self) -> bool {
        self.state.lock().is_ok_and(|s| s.open)
    }
}
