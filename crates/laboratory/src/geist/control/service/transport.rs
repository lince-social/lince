use super::{Frame, Incoming, LARGE, MAX_PARAMETERS, Outgoing, SMALL, nonce};
#[cfg(target_os = "linux")]
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, socket_with};
use std::io::{self, ErrorKind, Read, Write};
#[cfg(unix)]
pub(super) use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};
#[cfg(windows)]
pub(super) use uds_windows::UnixStream;

#[cfg(not(target_os = "linux"))]
pub(super) fn address(path: &Path) -> Result<(), String> {
    if path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err("invalid Unix socket address".into());
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn connect(path: &Path) -> Result<UnixStream, String> {
    UnixStream::connect(path).map_err(|e| format!("policy connection failed: {e}"))
}

#[cfg(target_os = "linux")]
pub(super) fn address(path: &Path) -> Result<SocketAddrUnix, String> {
    SocketAddrUnix::new(path).map_err(|e| format!("invalid Unix socket address: {e}"))
}

#[cfg(target_os = "linux")]
pub(super) fn connect(path: &Path) -> Result<UnixStream, String> {
    let fd = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )
    .map_err(|e| e.to_string())?;
    rustix::net::connect(&fd, &address(path)?)
        .map_err(|e| format!("policy connection failed: {e}"))?;
    #[cfg(target_os = "linux")]
    {
        let peer = rustix::net::sockopt::socket_peercred(&fd).map_err(|e| e.to_string())?;
        if peer.uid != rustix::process::geteuid() {
            return Err("the policy process must run under the current user's account".into());
        }
    }
    let stream = UnixStream::from(fd);
    stream.set_nonblocking(false).map_err(|e| e.to_string())?;
    Ok(stream)
}

pub(super) struct Deadline<'a> {
    end: Instant,
    stop: &'a dyn Fn() -> bool,
}

impl<'a> Deadline<'a> {
    pub fn new(timeout: Duration, stop: &'a dyn Fn() -> bool) -> Result<Self, String> {
        let timer = Self {
            end: Instant::now() + timeout,
            stop,
        };
        timer.check()?;
        Ok(timer)
    }

    pub fn check(&self) -> Result<Duration, String> {
        if (self.stop)() {
            return Err("external policy call cancelled".into());
        }
        let remaining = self.end.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("external policy deadline expired".into());
        }
        Ok(remaining.min(Duration::from_millis(10)))
    }
}

struct Buffer<'a> {
    bytes: Vec<u8>,
    limit: usize,
    timer: &'a Deadline<'a>,
}

impl Write for Buffer<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit - self.bytes.len() {
            return Err(io::Error::other(
                "external policy request exceeds the frame limit",
            ));
        }
        if self.bytes.len() / 16384 != (self.bytes.len() + bytes.len()) / 16384 {
            self.timer.check().map_err(io::Error::other)?;
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn transfer(
    size: usize,
    timer: &Deadline<'_>,
    mut op: impl FnMut(usize, Duration) -> io::Result<usize>,
) -> Result<(), String> {
    let mut offset = 0;
    while offset < size {
        match op(offset, timer.check()?) {
            Ok(0) => return Err("external policy closed an incomplete exchange".into()),
            Ok(n) => offset += n,
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(format!("external policy I/O failed: {e}")),
        }
    }
    Ok(())
}

fn read(stream: &mut UnixStream, timer: &Deadline<'_>, bytes: &mut [u8]) -> Result<(), String> {
    transfer(bytes.len(), timer, |offset, timeout| {
        stream.set_read_timeout(Some(timeout))?;
        stream.read(&mut bytes[offset..])
    })
}

pub(super) fn exchange(
    stream: &mut UnixStream,
    message: Outgoing<'_>,
    timer: &Deadline<'_>,
) -> Result<Incoming, String> {
    let (limit, arrays, items) = match &message {
        Outgoing::Describe {} => (SMALL, 8, 256),
        Outgoing::Train { .. } => (LARGE, 4096, MAX_PARAMETERS * 8 + 8192),
        Outgoing::Decide(r) => (SMALL, 8, r.outputs + 128),
        Outgoing::Fit { .. } => (LARGE, 64, MAX_PARAMETERS + 256),
        Outgoing::Predict { rows, outputs } => {
            (LARGE, rows.len() + 8, rows.len() * (outputs + 1) + 128)
        }
    };
    let nonce = nonce()?;
    let mut payload = Buffer {
        bytes: Vec::new(),
        limit,
        timer,
    };
    serde_json::to_writer(
        &mut payload,
        &Frame {
            version: 1,
            nonce,
            message,
        },
    )
    .map_err(|e| e.to_string())?;
    let header = (payload.bytes.len() as u32).to_be_bytes();
    for data in [&header[..], &payload.bytes[..]] {
        transfer(data.len(), timer, |offset, timeout| {
            stream.set_write_timeout(Some(timeout))?;
            stream.write(&data[offset..])
        })?;
    }
    drop(payload);
    let mut header = [0; 4];
    read(stream, timer, &mut header)?;
    let n = u32::from_be_bytes(header) as usize;
    if !(1..=limit).contains(&n) {
        return Err("invalid external policy frame length".into());
    }
    let mut response = vec![0; n];
    read(stream, timer, &mut response)?;
    let (mut lists, mut separators) = (0, 0);
    let (mut quoted, mut escaped) = (false, false);
    for block in response.chunks(64 << 10) {
        timer.check()?;
        for &byte in block {
            if escaped {
                escaped = false;
                continue;
            }
            if byte == b'"' {
                quoted = !quoted;
                continue;
            }
            if quoted {
                escaped = byte == b'\\';
                continue;
            }
            lists += usize::from(byte == b'[');
            separators += usize::from(byte == b',');
        }
        if lists > arrays || separators > items {
            return Err("external policy reply exceeds the requested shape".into());
        }
    }
    let frame: Frame<Incoming> = serde_json::from_slice(&response).map_err(|e| {
        format!(
            "invalid external policy response at line {}, column {}",
            e.line(),
            e.column()
        )
    })?;
    timer.check()?;
    if frame.version != 1 || frame.nonce != nonce {
        return Err("stale or incompatible external policy reply".into());
    }
    match frame.message {
        Incoming::Error(reason) => {
            let safe: String = reason
                .chars()
                .filter(|c| !c.is_control())
                .take(512)
                .collect();
            Err(format!("external policy declined: {safe}"))
        }
        message => Ok(message),
    }
}
