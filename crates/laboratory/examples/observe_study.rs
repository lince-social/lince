//! Print changed study snapshots until disconnected. Reconnecting needs only the grant.
use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpStream},
    thread,
    time::Duration,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [address, grant] = args.as_slice() else {
        return Err("expected loopback address and observation grant".into());
    };
    let addr: SocketAddr = address.parse()?;
    if !addr.ip().is_loopback() {
        return Err("local observation endpoint required".into());
    }
    let mut previous = String::new();
    loop {
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        writeln!(stream, "observe {grant}")?;
        let mut reply = String::new();
        BufReader::new(stream).read_line(&mut reply)?;
        if reply.trim() == "denied" || reply.is_empty() {
            return Err("grant denied or closed".into());
        }
        if reply != previous {
            print!("{reply}");
            previous = reply
        }
        thread::sleep(Duration::from_millis(500));
    }
}
