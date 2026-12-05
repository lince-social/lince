//! Opt-in loopback observation for the native study. Only the host placement can launch,
//! cancel and spend its worker allowance. Guests receive a revocable read capability.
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
