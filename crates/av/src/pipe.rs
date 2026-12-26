use std::io::{self, Read};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread;

pub(crate) struct Pipe {
    rx: mpsc::Receiver<io::Result<Vec<u8>>>,
    current: io::Cursor<Vec<u8>>,
    reader: Arc<OnceLock<thread::Thread>>,
}

impl Pipe {
    pub fn start(mut stream: impl Read + Send + 'static) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(4);
        let reader = Arc::new(OnceLock::<thread::Thread>::new());
        let owner = reader.clone();
        thread::Builder::new()
            .name("decoder-pipe".into())
            .spawn(move || {
                loop {
                    let mut bytes = vec![0; 65536];
                    let result = match stream.read(&mut bytes) {
                        Ok(0) => break,
                        Ok(n) => {
                            bytes.truncate(n);
                            Ok(bytes)
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => Err(e),
                    };
                    let failed = result.is_err();
                    if tx.send(result).is_err() {
                        return;
                    }
                    if let Some(t) = owner.get() {
                        t.unpark();
                    }
                    if failed {
                        break;
                    }
                }
                drop(tx);
                if let Some(t) = owner.get() {
                    t.unpark();
                }
            })?;
        Ok(Self {
            rx,
            current: io::Cursor::default(),
            reader,
        })
    }
}

impl Read for Pipe {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.reader.get_or_init(thread::current);
        if self.current.position() == self.current.get_ref().len() as u64 {
            match self.rx.try_recv() {
                Ok(chunk) => self.current = io::Cursor::new(chunk?),
                Err(mpsc::TryRecvError::Empty) => return Err(io::ErrorKind::WouldBlock.into()),
                Err(mpsc::TryRecvError::Disconnected) => return Ok(0),
            }
        }
        self.current.read(out)
    }
}
