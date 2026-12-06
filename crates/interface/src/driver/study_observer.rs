//! Opt-in loopback observation for the native study. Only the host placement can launch,
//! cancel and spend its worker allowance. Guests receive a revocable read capability.
//! [`Participant`] is the lightweight observer on the same host, as `observe_study` is: it polls
//! the endpoint with the grant, one request line per connection, and reconnects with it alone.
use lince_content::{
    jobs::Poster,
    reactive::{RtExt, Signal},
    world::World,
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
#[derive(Clone)]
pub(super) struct Feed(Arc<Mutex<String>>);
impl Feed {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new("{}".into())))
    }
    pub fn publish(&self, placement: u128, run: u64, state: &str, result: &str) {
        if let Ok(mut snapshot) = self.0.lock() {
            *snapshot=serde_json::json!({"authority":format!("placement-{placement}"),"payer":format!("local-worker-{placement}"),"run":run,"state":state,"result":result}).to_string()
        }
    }
}
pub(super) struct Sharing {
    pub address: SocketAddr,
    pub token: String,
    closed: Arc<AtomicBool>,
}
impl Drop for Sharing {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
    }
}
impl Sharing {
    pub fn open(feed: Feed) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let address = listener.local_addr().map_err(|e| e.to_string())?;
        let mut secret = [0; 24];
        getrandom::fill(&mut secret).map_err(|e| e.to_string())?;
        let token = secret
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join("");
        let closed = Arc::new(AtomicBool::new(false));
        let stopping = closed.clone();
        let grant = token.clone();
        thread::Builder::new()
            .name("study-observer".into())
            .spawn(move || {
                while !stopping.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((socket, _)) => {
                            let _ = respond(socket, &grant, &feed, &stopping);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(40))
                        }
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            address,
            token,
            closed,
        })
    }
}
fn respond(
    mut stream: TcpStream,
    token: &str,
    feed: &Feed,
    closed: &AtomicBool,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(350)))?;
    stream.set_write_timeout(Some(Duration::from_millis(350)))?;
    let mut line = String::new();
    BufReader::new((&stream).take(128)).read_line(&mut line)?;
    let allowed =
        line.trim_end().strip_prefix("observe ") == Some(token) && !closed.load(Ordering::Acquire);
    if allowed {
        let snapshot = feed.0.lock().map(|s| s.clone()).unwrap_or_default();
        writeln!(stream, "{snapshot}")
    } else {
        writeln!(stream, "denied")
    }
}

/// One request line sent to the endpoint as a participant sends it, and the line answered (a
/// snapshot, or `denied`).
pub(super) fn ask(address: SocketAddr, line: &str) -> Result<String, String> {
    let mut stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(2)).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .map_err(|e| e.to_string())?;
    writeln!(stream, "{line}").map_err(|e| e.to_string())?;
    let mut reply = String::new();
    BufReader::new(stream)
        .read_line(&mut reply)
        .map_err(|e| e.to_string())?;
    Ok(reply.trim().to_owned())
}

/// A reply as the participant reads it: the run, its state, whether the placement that holds the
/// run is the one paying its worker, and the attributed result.
pub(super) fn describe(reply: &str) -> String {
    if reply.is_empty() || reply == "denied" {
        return "denied".into();
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(reply) else {
        return "an unreadable snapshot".into();
    };
    let Some(run) = v.get("run").and_then(|r| r.as_u64()) else {
        return "no run yet".into();
    };
    let authority = field(&v, "authority");
    let payer = field(&v, "payer");
    let paid = match authority.strip_prefix("placement-") {
        Some(id) if payer.strip_prefix("local-worker-") == Some(id) => {
            format!("{authority} pays its own worker")
        }
        _ => format!("{authority} is paid for by {payer}"),
    };
    format!(
        "run {run} · {} · {paid} · {}",
        field(&v, "state"),
        field(&v, "result")
    )
}

fn field<'a>(v: &'a serde_json::Value, key: &str) -> &'a str {
    v.get(key).and_then(|t| t.as_str()).unwrap_or_default()
}

/// The observer polling the endpoint until it is dropped, denied or loses the endpoint; each
/// changed reading is posted to `shown`.
pub(super) struct Participant(Arc<AtomicBool>);
impl Drop for Participant {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
impl Participant {
    pub fn connect(
        address: SocketAddr,
        grant: String,
        poster: Poster,
        shown: Signal<Arc<str>>,
    ) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let show = move |text: String| {
            poster.post(move |w: &mut World| {
                if w.peek(shown).is_some() {
                    w.set(shown, Arc::from(text));
                }
            })
        };
        thread::Builder::new()
            .name("study-participant".into())
            .spawn(move || {
                let mut previous = String::new();
                while !stopping.load(Ordering::Acquire) {
                    let (text, end) = match ask(address, &format!("observe {grant}")) {
                        Ok(reply) => {
                            let read = describe(&reply);
                            let denied = read == "denied";
                            (format!("Observer: {read}"), denied)
                        }
                        Err(e) => (format!("Observer lost the endpoint: {e}"), true),
                    };
                    if stopping.load(Ordering::Acquire) {
                        break;
                    }
                    if text != previous {
                        previous = text.clone();
                        show(text);
                    }
                    if end {
                        break;
                    }
                    thread::sleep(Duration::from_millis(200));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self(stop))
    }
}
