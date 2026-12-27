use std::fs::{self, File, OpenOptions, TryLockError};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
pub use listening::{Claim, Instance, claim, claim_session, park_status};

pub fn claim_headless(data_dir: &Path) -> io::Result<File> {
    let (file, _) = instance_lock(data_dir)?;
    file.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => ownership_error(data_dir),
        TryLockError::Error(error) => error,
    })?;
    Ok(file)
}

fn ownership_error(data_dir: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        format!(
            "Another Lince instance owns {}. Save and stop it first, or select a separate directory with --directory.",
            data_dir.display()
        ),
    )
}

fn instance_lock(data_dir: &Path) -> io::Result<(File, PathBuf)> {
    fs::create_dir_all(data_dir)
        .map_err(|e| path_error(e, "create the data directory", data_dir))?;
    let endpoint = instance_endpoint(data_dir)?;
    let lock_path = endpoint.with_extension("lock");
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    }
    let lock = options
        .open(&lock_path)
        .map_err(|e| path_error(e, "open the instance lock", &lock_path))?;
    Ok((lock, endpoint))
}

fn instance_endpoint(data_dir: &Path) -> io::Result<PathBuf> {
    let canonical = data_dir
        .canonicalize()
        .map_err(|e| path_error(e, "resolve the data directory", data_dir))?;
    let mut hash = DefaultHasher::new();
    canonical.hash(&mut hash);
    #[cfg(unix)]
    let directory = control_directory()?;
    #[cfg(not(unix))]
    let directory = control_directory(&canonical)?;
    let stem = format!("{:016x}", hash.finish());
    Ok(directory.join(format!("{stem}.sock")))
}

#[cfg(unix)]
pub fn control_directory() -> io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let uid = rustix::process::geteuid().as_raw();
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = base.join(format!("lince-ui-{uid}"));
    match fs::DirBuilder::new().mode(0o700).create(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(path_error(e, "create the private control directory", &path)),
    }
    let metadata = fs::symlink_metadata(&path)
        .map_err(|e| path_error(e, "inspect the private control directory", &path))?;
    if !metadata.is_dir() || metadata.uid() != uid || metadata.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Lince control directory must be private and owned by this user",
        ));
    }
    Ok(path)
}

#[cfg(not(unix))]
fn control_directory(data_dir: &Path) -> io::Result<PathBuf> {
    Ok(data_dir.to_path_buf())
}

fn path_error(error: io::Error, operation: &'static str, path: &Path) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("Cannot {operation} at {}: {error}", path.display()),
    )
}

#[cfg(unix)]
mod listening {
    use std::fs::{self, File, TryLockError};
    use std::io::{self, Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, PoisonError, mpsc};
    use std::time::Duration;

    use super::{instance_lock, ownership_error, path_error};

    const SHOW: &[u8; 5] = b"show\n";
    const STATUS: &[u8; 5] = b"stat\n";
    const SHOWN: &[u8; 2] = b"ok";
    const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
    const CLIENT_TIMEOUT: Duration = Duration::from_millis(500);
    const ACTIVATION_ATTEMPTS: usize = 40;
    const ACTIVATION_RETRY_DELAY: Duration = Duration::from_millis(25);

    #[derive(Default)]
    struct Link {
        show: Option<Box<dyn Fn() + Send>>,
        status: Option<Box<dyn Fn(mpsc::Sender<serde_json::Value>) + Send>>,
        pending: bool,
    }

    pub struct Instance {
        _lock: File,
        endpoint: PathBuf,
        link: Arc<Mutex<Link>>,
        stop: Arc<AtomicBool>,
        join: Option<std::thread::JoinHandle<()>>,
    }

    impl std::fmt::Debug for Instance {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Instance")
                .field("endpoint", &self.endpoint)
                .finish_non_exhaustive()
        }
    }

    #[derive(Debug)]
    pub enum Claim {
        Owned(Instance),
        Shown,
    }

    impl Instance {
        pub fn on_park_status(
            &self,
            request: impl Fn(mpsc::Sender<serde_json::Value>) + Send + 'static,
        ) {
            self.link
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .status = Some(Box::new(request));
        }

        pub fn on_show(&self, show: impl Fn() + Send + 'static) {
            let mut link = self.link.lock().unwrap_or_else(PoisonError::into_inner);
            if std::mem::take(&mut link.pending) {
                show();
            }
            link.show = Some(Box::new(show));
        }
    }

    impl Drop for Instance {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let _ = UnixStream::connect(&self.endpoint);
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
            let _ = fs::remove_file(&self.endpoint);
        }
    }

    pub fn claim(data_dir: &Path) -> io::Result<Claim> {
        claim_with(data_dir, true)
    }

    pub fn claim_session(data_dir: &Path) -> io::Result<Instance> {
        match claim_with(data_dir, false)? {
            Claim::Owned(instance) => Ok(instance),
            Claim::Shown => Err(ownership_error(data_dir)),
        }
    }

    fn claim_with(data_dir: &Path, show_owner: bool) -> io::Result<Claim> {
        let (lock, endpoint) = instance_lock(data_dir)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) if show_owner => {
                request_existing_owner(&endpoint)?;
                return Ok(Claim::Shown);
            }
            Err(TryLockError::WouldBlock) => return Err(ownership_error(data_dir)),
            Err(TryLockError::Error(e)) => return Err(e),
        }
        let listener = listen(&endpoint)
            .map_err(|e| path_error(e, "listen for a second launch", &endpoint))?;
        let link = Arc::new(Mutex::new(Link::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (thread_link, thread_stop) = (Arc::clone(&link), Arc::clone(&stop));
        let join = std::thread::Builder::new()
            .name("instance".into())
            .stack_size(256 << 10)
            .spawn(move || serve(&listener, &thread_link, &thread_stop))?;
        Ok(Claim::Owned(Instance {
            _lock: lock,
            endpoint,
            link,
            stop,
            join: Some(join),
        }))
    }

    fn serve(listener: &UnixListener, link: &Mutex<Link>, stop: &AtomicBool) {
        for stream in listener.incoming() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(CLIENT_TIMEOUT));
            let _ = stream.set_write_timeout(Some(CLIENT_TIMEOUT));
            let mut request = [0u8; SHOW.len()];
            if stream.read_exact(&mut request).is_err() {
                continue;
            }
            if &request == STATUS {
                let (reply, answer) = mpsc::channel();
                {
                    let link = link.lock().unwrap_or_else(PoisonError::into_inner);
                    let Some(status) = &link.status else { continue };
                    status(reply);
                }
                if let Ok(status) = answer.recv_timeout(CLIENT_TIMEOUT) {
                    let _ = serde_json::to_writer(&mut stream, &status);
                }
                continue;
            }
            if &request != SHOW {
                continue;
            }
            {
                let mut link = link.lock().unwrap_or_else(PoisonError::into_inner);
                match &link.show {
                    Some(show) => show(),
                    None => link.pending = true,
                }
            }
            let _ = stream.write_all(SHOWN);
        }
    }

    pub fn park_status(data_dir: &Path) -> io::Result<serde_json::Value> {
        let endpoint = super::instance_endpoint(data_dir)?;
        let mut stream = UnixStream::connect(endpoint)?;
        stream.set_read_timeout(Some(REQUEST_TIMEOUT))?;
        stream.set_write_timeout(Some(REQUEST_TIMEOUT))?;
        stream.write_all(STATUS)?;
        let mut response = Vec::new();
        stream.take(65537).read_to_end(&mut response)?;
        if response.is_empty() || response.len() > 65536 {
            return Err(io::Error::other(
                "No valid status from a running Park session",
            ));
        }
        serde_json::from_slice(&response).map_err(io::Error::other)
    }

    fn listen(path: &Path) -> io::Result<UnixListener> {
        use std::os::unix::fs::FileTypeExt;
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_socket() => fs::remove_file(path)?,
            Ok(_) => return Err(io::Error::other("Lince control endpoint is not a socket")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        UnixListener::bind(path)
    }

    fn request_show(endpoint: &Path) -> io::Result<()> {
        let mut stream = UnixStream::connect(endpoint)?;
        stream.set_read_timeout(Some(REQUEST_TIMEOUT))?;
        stream.set_write_timeout(Some(REQUEST_TIMEOUT))?;
        stream.write_all(SHOW)?;
        let mut answer = [0u8; SHOWN.len()];
        stream.read_exact(&mut answer)?;
        if &answer == SHOWN {
            Ok(())
        } else {
            Err(io::Error::other("Invalid Lince control reply"))
        }
    }

    fn request_existing_owner(endpoint: &Path) -> io::Result<()> {
        for _ in 1..ACTIVATION_ATTEMPTS {
            if request_show(endpoint).is_ok() {
                return Ok(());
            }
            std::thread::sleep(ACTIVATION_RETRY_DELAY);
        }
        request_show(endpoint)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_second_claim_shows_the_owner_and_the_directory_is_free_once_it_ends() {
            let directory = tempfile::tempdir().expect("a directory");
            let Claim::Owned(first) = claim(directory.path()).expect("claimed") else {
                panic!("a fresh directory has no owner")
            };
            assert!(matches!(
                claim(directory.path()).expect("asked"),
                Claim::Shown
            ));
            assert!(first.link.lock().expect("the link").pending);
            let shown = Arc::new(AtomicBool::new(false));
            let seen = Arc::clone(&shown);
            first.on_show(move || seen.store(true, Ordering::Relaxed));
            assert!(
                shown.load(Ordering::Relaxed),
                "the request that waited runs"
            );
            assert!(claim_session(directory.path()).is_err());
            assert!(super::super::claim_headless(directory.path()).is_err());
            let other = tempfile::tempdir().expect("a directory");
            assert!(matches!(
                claim(other.path()).expect("claimed"),
                Claim::Owned(_)
            ));
            let endpoint = first.endpoint.clone();
            drop(first);
            assert!(!endpoint.exists());
            assert!(matches!(
                claim(directory.path()).expect("claimed again"),
                Claim::Owned(_)
            ));
        }

        #[test]
        fn park_status_never_activates_or_claims_an_instance() {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("park");
            assert!(park_status(&path).is_err());
            assert!(!path.exists());
            let session = claim_session(&path).unwrap();
            assert!(park_status(&path).is_err());
            session.on_park_status(|reply| {
                reply.send(serde_json::json!({"frames": 42})).unwrap();
            });
            assert_eq!(park_status(&path).unwrap()["frames"], 42);
            assert!(!session.link.lock().unwrap().pending);
            drop(session);
            assert!(park_status(&path).is_err());
        }

        #[test]
        fn unknown_requests_are_not_answered() {
            let directory = tempfile::tempdir().expect("a directory");
            let Claim::Owned(first) = claim(directory.path()).expect("claimed") else {
                panic!("a fresh directory has no owner")
            };
            let mut stream = UnixStream::connect(&first.endpoint).expect("connected");
            stream.write_all(b"quit\n").expect("sent");
            let mut byte = [0u8; 1];
            assert_eq!(stream.read(&mut byte).expect("closed"), 0);
            assert!(!first.link.lock().expect("the link").pending);
        }

        #[test]
        fn a_headless_claim_keeps_others_out_until_it_is_dropped() {
            let directory = tempfile::tempdir().expect("a directory");
            let held = super::super::claim_headless(directory.path()).expect("claimed");
            assert!(super::super::claim_headless(directory.path()).is_err());
            assert!(claim_session(directory.path()).is_err());
            drop(held);
            assert!(claim_session(directory.path()).is_ok());
        }
    }
}
