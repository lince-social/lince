use std::collections::VecDeque;
use std::io::{ErrorKind, Read};
use std::sync::{Arc, Mutex};

use super::Encoding;
use super::decode::Synthetic;

pub const HEADER_BYTES: usize = 5;
pub const MAX_CONTROL: usize = 4096;
pub const MAX_DATA: usize = 512 * 1024;
pub const READ_CHUNK: usize = 64 * 1024;
pub const MAX_BATCH: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoded {
    pub epoch: String,
    pub sequence: u64,
    pub capture_ns: Option<u64>,
    pub encoding: Encoding,
    pub size: Option<[u32; 2]>,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Describe,
    Open,
    Request,
    Subscribe,
    Update,
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub provider: String,
    pub encodings: Vec<Encoding>,
    pub still: bool,
    pub video: bool,
    pub max_size: [u32; 2],
    pub max_rate: u32,
    pub operations: Vec<Operation>,
}

pub trait Provider: Send + std::fmt::Debug {
    fn offer(&self) -> Offer;
    fn open(&mut self) -> Result<(), String>;
    fn poll(&mut self, now_ns: u64) -> Result<Vec<Encoded>, String>;
    fn close(&mut self);
    fn is_open(&self) -> bool;
}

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

pub struct EspWire {
    connect: Box<dyn FnMut() -> Result<Box<dyn Read + Send>, String> + Send>,
    connection: Option<Box<dyn Read + Send>>,
    buffer: Vec<u8>,
    pending: Option<Meta>,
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

pub const LIGHTS: [u8; 4] = [16, 200, 96, 200];
pub const LIGHT_FRAMES: u64 = 30;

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

#[derive(Clone, Debug)]
pub struct RoomControl {
    state: Arc<Mutex<RoomState>>,
}

impl RoomControl {
    pub fn set_size(&self, size: [u32; 2]) {
        if let Ok(mut s) = self.state.lock() {
            s.size = size;
        }
    }

    pub fn stall(&self, stalled: bool) {
        if let Ok(mut s) = self.state.lock() {
            s.stalled = stalled;
            if !stalled {
                s.next_ns = None;
            }
        }
    }

    pub fn is_open(&self) -> bool {
        self.state.lock().is_ok_and(|s| s.open)
    }

    pub fn sequence(&self) -> u64 {
        self.state.lock().map_or(0, |s| s.sequence)
    }
}

#[derive(Debug)]
pub struct SyntheticRoom {
    state: Arc<Mutex<RoomState>>,
}

impl SyntheticRoom {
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
