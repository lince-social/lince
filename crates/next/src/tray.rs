//! The tray icon, the window closed to the tray, and one running Lince per data directory.
//!
//! What the user gets:
//!
//! - **A tray icon** ("Show Lince", "Quit Lince"; a click on it shows Lince) in a run with a
//!   window of its own inside another desktop. The icon is a `StatusNotifierItem` on the session
//!   bus, served by a thread of its own that sleeps in D-Bus.
//! - **Closing the window keeps Lince running** while the tray shows its icon: the window goes
//!   away and "Show Lince" brings it back. Without a tray (none on this desktop, or its watcher
//!   left) closing the window ends Lince, as it does for any program.
//! - **A second launch on the same data directory shows the running one** and ends: a lock file
//!   and a socket named after the directory, in the user's runtime directory. The names and the
//!   five bytes of the request are those of the interface this one replaces, so either finds
//!   the other.
//! - **The physical session's exit chord** (Ctrl+Alt+Backspace) and a lost window end the run:
//!   the host's request reaches the Program here (`Stage::take_close_request`), where before it
//!   only set a flag nothing read.
//!
//! Where each part runs: the decision ([`Window`]) lives on the Stage thread, inside the
//! Program's extension, because hiding and showing are the host's (`Stage::set_host_shown`). The
//! tray's thread and the instance's listener only send it a [`Message`] through the `Adder`;
//! "Quit" and a close without a tray end the wait of the main thread, the way "Log out" does.
//!
//! How a window is hidden is the host's affair (stage DS-124). The nested host unmaps it only
//! behind the gate of unvalidated GPU paths; in a normal start it asks the parent desktop to
//! minimise it, which a desktop without minimised windows ignores: Lince then keeps running
//! with its window where it was, and "Show Lince" asks for the user's attention.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use lince_stage::host::{Host, Shown};
use lince_stage::stage::Stage;

use crate::adding::Adder;

/// What reaches the window's decision on the Stage thread.
#[derive(Debug)]
pub enum Message {
    /// The run's own facts, once the Stage runs: the sender that ends the main thread's wait, and
    /// whether this run keeps a tray icon (a window of its own, not a measured or driven run).
    Start { end: mpsc::Sender<()>, tray: bool },
    /// The host asked the session to end: its window was closed, or the session's exit chord.
    Close,
    /// "Show Lince", a click on the icon, or a second launch; with the activation token the
    /// desktop gave for the click, when it gave one.
    Show(Option<String>),
    /// "Quit Lince".
    Quit,
    /// The tray shows the icon, or no longer does.
    Available(bool),
}

/// What a message asks of the Stage thread.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    /// Take the window off the desktop.
    Hide,
    /// Bring the window to the user.
    Show(Option<String>),
    /// End the run.
    End,
}

/// The window's state for closing to the tray, kept by the Program's Stage extension.
#[derive(Debug, Default)]
pub struct Window {
    /// Ends the main thread's wait. `None` until [`Message::Start`]: a close is then ignored, as
    /// it was before this existed.
    end: Option<mpsc::Sender<()>>,
    /// This run keeps a tray icon.
    tray: bool,
    /// The tray shows the icon now.
    available: bool,
    /// The window was closed to the tray and not shown since.
    hidden: bool,
}

impl Window {
    /// What `message` asks, with the state it leaves.
    fn decide(&mut self, message: Message) -> Step {
        match message {
            Message::Start { end, tray } => {
                self.end = Some(end);
                self.tray = tray;
                Step::Nothing
            }
            Message::Close if self.tray && self.available => {
                self.hidden = true;
                Step::Hide
            }
            Message::Close | Message::Quit => Step::End,
            Message::Show(token) => {
                self.hidden = false;
                Step::Show(token)
            }
            Message::Available(available) => {
                self.available = available;
                // The icon left while the window is hidden: nothing but a second launch could
                // show it, so it comes back. (The interface this replaces ended the program
                // here; nothing is lost by showing it instead.)
                if !available && self.hidden {
                    self.hidden = false;
                    Step::Show(None)
                } else {
                    Step::Nothing
                }
            }
        }
    }

    /// Carries a message out on the Stage thread.
    pub fn take<H: Host>(&mut self, stage: &mut Stage<H>, message: Message) {
        match self.decide(message) {
            Step::Nothing => {}
            Step::Hide => {
                // A host with no window to hide (the displays themselves, a window that is
                // gone): the close ends the run.
                if stage.set_host_shown(false, None) == Shown::Unsupported {
                    self.hidden = false;
                    self.end();
                }
            }
            Step::Show(token) => {
                let _ = stage.set_host_shown(true, token.as_deref());
            }
            Step::End => self.end(),
        }
    }

    fn end(&self) {
        if let Some(end) = &self.end {
            let _ = end.send(());
        }
    }
}

// ── the tray icon ───────────────────────────────────────────────────────────────────────────

/// The logo as the tray's 32 × 32 pixmap: ARGB32, network byte order.
fn icon() -> Result<ksni::Icon, image::ImageError> {
    let logo = image::load_from_memory(include_bytes!("../../../institute/assets/logo/black_in_white.png"))?;
    let logo = logo.resize(32, 32, image::imageops::FilterType::Lanczos3).into_rgba8();
    let data = logo.pixels().flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
    Ok(ksni::Icon { width: logo.width() as i32, height: logo.height() as i32, data })
}

/// The `StatusNotifierItem`.
struct Item {
    adder: Adder,
    icon: ksni::Icon,
}

impl Item {
    /// Shows Lince, with the activation token of the click that asked when the tray gave one.
    fn show(&self) {
        let _ = self.adder.window(Message::Show(ksni::current_xdg_activation_token()));
    }
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "lince".into()
    }

    fn title(&self) -> String {
        "Lince".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.show();
    }

    fn watcher_online(&self) {
        let _ = self.adder.window(Message::Available(true));
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        let _ = self.adder.window(Message::Available(false));
        // Keep the service: the watcher may come back (a restarted bar).
        true
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            ksni::menu::StandardItem { label: "Show Lince".into(), activate: Box::new(|item: &mut Self| item.show()), ..Default::default() }.into(),
            ksni::menu::StandardItem {
                label: "Quit Lince".into(),
                activate: Box::new(|item: &mut Self| {
                    let _ = item.adder.window(Message::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// The tray's service while the run lasts; dropping it takes the icon away.
#[derive(Debug)]
pub struct Tray {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

/// Starts the tray icon on a thread of its own; `adder` reaches the window's decision. The
/// decision hears [`Message::Available`] once the tray shows the icon, or that it never will.
pub fn start(adder: Adder) -> Option<Tray> {
    let unavailable = |adder: &Adder, why: &dyn std::fmt::Display| {
        eprintln!("lince-next: no tray icon, closing the window ends Lince: {why}");
        let _ = adder.window(Message::Available(false));
    };
    let icon = match icon() {
        Ok(icon) => icon,
        Err(e) => {
            unavailable(&adder, &e);
            return None;
        }
    };
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let thread_adder = adder.clone();
    let spawned = std::thread::Builder::new().name("tray".into()).stack_size(1 << 20).spawn(move || {
        let adder = thread_adder;
        // The bus connection's own runtime: one thread, asleep in the bus's socket.
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime,
            Err(e) => return unavailable(&adder, &e),
        };
        runtime.block_on(async move {
            use ksni::TrayMethods;
            match (Item { adder: adder.clone(), icon }).spawn().await {
                Ok(handle) => {
                    let _ = adder.window(Message::Available(true));
                    // Until the run ends (or the handle is dropped with it).
                    let _ = stopped.await;
                    let _ = tokio::time::timeout(Duration::from_secs(1), handle.shutdown()).await;
                }
                Err(e) => unavailable(&adder, &format_args!("{e:?}")),
            }
        });
    });
    match spawned {
        Ok(join) => Some(Tray { stop: Some(stop), join: Some(join) }),
        Err(e) => {
            unavailable(&adder, &e);
            None
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

// ── one running Lince per data directory ────────────────────────────────────────────────────

/// The request a second launch sends, and the answer.
const SHOW: &[u8; 5] = b"show\n";
const SHOWN: &[u8; 2] = b"ok";
/// How long a second launch waits for the answer, and the listener for a request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const CLIENT_TIMEOUT: Duration = Duration::from_millis(500);
/// A second launch tries this often, this far apart: the owner may still be starting.
const ACTIVATION_ATTEMPTS: usize = 40;
const ACTIVATION_RETRY_DELAY: Duration = Duration::from_millis(25);

/// Where the listener's requests go: the Stage thread's `Adder` once there is one; a request
/// that came before it waits.
#[derive(Default)]
struct Link {
    adder: Option<Adder>,
    pending: bool,
}

/// The data directory's lock and the socket a second launch asks through, while this run lasts.
pub struct Instance {
    _lock: File,
    endpoint: PathBuf,
    link: Arc<Mutex<Link>>,
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for Instance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("tray::Instance").field("endpoint", &self.endpoint).finish_non_exhaustive()
    }
}

/// What claiming a data directory found.
#[derive(Debug)]
pub enum Claim {
    /// This run owns the directory.
    Owned(Instance),
    /// Another Lince owns it, and was asked to show its window.
    Shown,
}

impl Instance {
    /// Gives the listener the way to the Stage thread; a request that came before goes now.
    pub fn attach(&self, adder: Adder) {
        let mut link = self.link.lock().unwrap_or_else(PoisonError::into_inner);
        if std::mem::take(&mut link.pending) {
            let _ = adder.window(Message::Show(None));
        }
        link.adder = Some(adder);
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // The listener sleeps in `accept`: a connection of our own wakes it to see the flag.
        self.stop.store(true, Ordering::Relaxed);
        let _ = UnixStream::connect(&self.endpoint);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        let _ = fs::remove_file(&self.endpoint);
    }
}

/// Claims `data_dir` for this run, or asks the Lince that owns it to show its window.
///
/// # Errors
///
/// The lock or the socket could not be made, or the owner did not answer.
pub fn claim(data_dir: &Path) -> io::Result<Claim> {
    let (lock, endpoint) = instance_lock(data_dir)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            request_existing_owner(&endpoint)?;
            return Ok(Claim::Shown);
        }
        Err(TryLockError::Error(e)) => return Err(e),
    }
    let listener = listen(&endpoint).map_err(|e| path_error(e, "listen for a second launch", &endpoint))?;
    let link = Arc::new(Mutex::new(Link::default()));
    let stop = Arc::new(AtomicBool::new(false));
    let (thread_link, thread_stop) = (Arc::clone(&link), Arc::clone(&stop));
    let join = std::thread::Builder::new().name("instance".into()).stack_size(256 << 10).spawn(move || serve(&listener, &thread_link, &thread_stop))?;
    Ok(Claim::Owned(Instance { _lock: lock, endpoint, link, stop, join: Some(join) }))
}

/// The listener's thread: each connection that sends the request is answered and shows Lince.
fn serve(listener: &UnixListener, link: &Mutex<Link>, stop: &AtomicBool) {
    for stream in listener.incoming() {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let Ok(mut stream) = stream else { continue };
        let _ = stream.set_read_timeout(Some(CLIENT_TIMEOUT));
        let _ = stream.set_write_timeout(Some(CLIENT_TIMEOUT));
        let mut request = [0u8; SHOW.len()];
        if stream.read_exact(&mut request).is_err() || &request != SHOW {
            continue;
        }
        {
            let mut link = link.lock().unwrap_or_else(PoisonError::into_inner);
            match link.adder.clone() {
                Some(adder) => drop(adder.window(Message::Show(None))),
                None => link.pending = true,
            }
        }
        let _ = stream.write_all(SHOWN);
    }
}

/// The socket at `path`. A socket left there by a run that ended without removing it goes
/// first: this run holds the directory's lock, so nobody listens on it.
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
    if &answer == SHOWN { Ok(()) } else { Err(io::Error::other("Invalid Lince control reply")) }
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

/// The lock file and the socket's path for `data_dir`: named by a hash of the directory's real
/// path, in a directory only this user can enter.
fn instance_lock(data_dir: &Path) -> io::Result<(File, PathBuf)> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::create_dir_all(data_dir).map_err(|e| path_error(e, "create the data directory", data_dir))?;
    let canonical = data_dir.canonicalize().map_err(|e| path_error(e, "resolve the data directory", data_dir))?;
    let mut hash = DefaultHasher::new();
    canonical.hash(&mut hash);
    let directory = control_directory()?;
    let stem = format!("{:016x}", hash.finish());
    let lock_path = directory.join(format!("{stem}.lock"));
    let endpoint = directory.join(format!("{stem}.sock"));
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(&lock_path)
        .map_err(|e| path_error(e, "open the instance lock", &lock_path))?;
    Ok((lock, endpoint))
}

/// `lince-ui-<uid>` in the user's runtime directory (else the temporary directory): made
/// private, and refused when it is not this user's alone.
fn control_directory() -> io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let uid = rustix::process::geteuid().as_raw();
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let path = base.join(format!("lince-ui-{uid}"));
    match fs::DirBuilder::new().mode(0o700).create(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(path_error(e, "create the private control directory", &path)),
    }
    let metadata = fs::symlink_metadata(&path).map_err(|e| path_error(e, "inspect the private control directory", &path))?;
    if !metadata.is_dir() || metadata.uid() != uid || metadata.mode() & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Lince control directory must be private and owned by this user"));
    }
    Ok(path)
}

fn path_error(error: io::Error, operation: &'static str, path: &Path) -> io::Error {
    io::Error::new(error.kind(), format!("Cannot {operation} at {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started(tray: bool) -> (Window, mpsc::Receiver<()>) {
        let (end, ended) = mpsc::channel();
        let mut window = Window::default();
        assert_eq!(window.decide(Message::Start { end, tray }), Step::Nothing);
        (window, ended)
    }

    #[test]
    fn a_close_hides_the_window_only_while_the_tray_shows_the_icon() {
        // No tray in this run: a close ends it.
        let (mut window, _ended) = started(false);
        assert_eq!(window.decide(Message::Available(true)), Step::Nothing);
        assert_eq!(window.decide(Message::Close), Step::End);
        // A tray that never came: the same.
        let (mut window, _ended) = started(true);
        assert_eq!(window.decide(Message::Close), Step::End);
        assert_eq!(window.decide(Message::Available(false)), Step::Nothing);
        assert_eq!(window.decide(Message::Close), Step::End);
        // With the icon shown, the window goes to the tray and comes back.
        assert_eq!(window.decide(Message::Available(true)), Step::Nothing);
        assert_eq!(window.decide(Message::Close), Step::Hide);
        assert!(window.hidden);
        assert_eq!(window.decide(Message::Show(Some("token".into()))), Step::Show(Some("token".into())));
        assert!(!window.hidden);
        assert_eq!(window.decide(Message::Quit), Step::End);
    }

    #[test]
    fn a_tray_that_leaves_brings_a_hidden_window_back() {
        let (mut window, _ended) = started(true);
        window.decide(Message::Available(true));
        assert_eq!(window.decide(Message::Close), Step::Hide);
        assert_eq!(window.decide(Message::Available(false)), Step::Show(None));
        // Shown again, and with no tray the next close ends the run.
        assert_eq!(window.decide(Message::Available(false)), Step::Nothing);
        assert_eq!(window.decide(Message::Close), Step::End);
        // The tray came back: closing hides again.
        window.decide(Message::Available(true));
        assert_eq!(window.decide(Message::Close), Step::Hide);
    }

    #[test]
    fn the_end_reaches_the_main_threads_wait_and_nothing_does_before_the_start() {
        let window = Window::default();
        window.end();
        let (window, ended) = started(false);
        window.end();
        assert!(ended.try_recv().is_ok());
    }

    #[test]
    fn a_second_claim_shows_the_owner_and_the_directory_is_free_once_it_ends() {
        let directory = tempfile::tempdir().expect("a directory");
        let Claim::Owned(first) = claim(directory.path()).expect("claimed") else { panic!("a fresh directory has no owner") };
        // The request is answered before the Stage runs, and kept for it.
        assert!(matches!(claim(directory.path()).expect("asked"), Claim::Shown));
        assert!(first.link.lock().expect("the link").pending);
        // Another directory has its own owner.
        let other = tempfile::tempdir().expect("a directory");
        assert!(matches!(claim(other.path()).expect("claimed"), Claim::Owned(_)));
        let endpoint = first.endpoint.clone();
        drop(first);
        assert!(!endpoint.exists());
        assert!(matches!(claim(directory.path()).expect("claimed again"), Claim::Owned(_)));
    }

    #[test]
    fn a_request_that_is_not_show_is_not_answered() {
        let directory = tempfile::tempdir().expect("a directory");
        let Claim::Owned(first) = claim(directory.path()).expect("claimed") else { panic!("a fresh directory has no owner") };
        let mut stream = UnixStream::connect(&first.endpoint).expect("connected");
        stream.write_all(b"quit\n").expect("sent");
        let mut byte = [0u8; 1];
        assert_eq!(stream.read(&mut byte).expect("closed"), 0);
        assert!(!first.link.lock().expect("the link").pending);
    }

    #[test]
    fn the_logo_is_a_pixmap_of_at_most_32_by_32() {
        let icon = icon().expect("the logo decodes");
        assert!(icon.width > 0 && icon.width <= 32 && icon.height > 0 && icon.height <= 32);
        assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
    }
}
