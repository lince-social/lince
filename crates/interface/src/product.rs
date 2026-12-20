//! The product's face: what Lince itself (`crates/lince`) starts.
//!
//! The product decides its data directory and opens its Cell, once, as it always did; this
//! module runs the interface on them:
//!
//! - [`run`] with [`Mode::Window`]: Lince's window inside the running desktop, with its tray icon;
//! - [`run`] with [`Mode::ParkNested`]: the desktop session tried inside the running desktop
//!   (`lince --park-nested`), other programs' windows and Xwayland inside Lince's window;
//! - [`run`] with [`Mode::ParkSession`]: the displays themselves as the desktop (`lince --park`),
//!   from a free virtual terminal, until "Log out of Park";
//! - [`drive`]: the Laboratory's cases, each on a temporary Cell of its own, never the product's.
//!
//! **The data.** The interface's data directory is the product's (`Config::product`): the Cell's
//! data is the directory itself, the saved scene is `scene/` in it, and the interface's other
//! files lie beside the Cell's (`interface.lingua`, `park.json`, `custom-castles/`, `assets/`,
//! `file-grants.kept`, `picker-folders.json`, `thread-drafts.json`, `ide-drafts/`). The Cell is
//! the product's, lent for the run ([`Backend::lent`]): nothing here opens or stops it. The
//! refusal of the owner's Lince directory is the `lince-interface` binary's (`development`) and is not
//! on this path: here that directory is the one to work on.
//!
//! **Before any thread.** [`start_of_process`] is the product's first call in `main` in a run
//! that shows the interface: the Stage's driver settings, the capability the session hands the
//! program, and the nice value programs start at can only be dealt with while the process has
//! one thread.
//!
//! **Priorities.** Where the system does not let the frontend be raised, the backend is lowered
//! instead (P-28). The product makes the backend's runtime and opens the Cell, so it asks
//! [`backend_priority`] first: the runtime's threads take the hook as they start, and the Cell
//! is opened inside [`BackendPriority::run`], so the threads the Cell starts are lowered too.

use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::backend::Backend;
use crate::config::{Config, Host, Opens, WindowOptions};

/// The product's first call in `main` when the interface will run, while the process has one
/// thread:
///
/// - the Stage's GPU driver settings go into the environment (render's DR-79), and every program
///   started from here gets the environment the user gave instead: the programs the interface
///   launches (`launch`), and the commands the engine runs for the user (the hook below);
/// - a capability the session's wrapper handed the program stays usable here (the Stage's queue
///   priority, the frontend's nice values) and is never passed on (P-66);
/// - the process's nice value is remembered as the one programs start at (P-67).
pub fn start_of_process() {
    if let Err(e) = lince_stage::gpu::driver_env::set_for_process() {
        eprintln!("lince: the Stage's driver settings were not set: {e:?}");
    }
    engine::commands::set_child_env(lince_stage::gpu::driver_env::remove_from);
    crate::caps::clear_inherited();
    crate::launch::remember_base_nice();
}

/// The nice value the backend's threads take when the frontend cannot be raised (P-28); nothing
/// to do when it can, or when the system refuses to lower them.
#[derive(Clone, Copy, Debug)]
pub struct BackendPriority(Option<i32>);

/// Finds out whether the frontend's threads can be raised on this system; if they cannot, the
/// backend's are to be lowered. Call it on the main thread, before the backend's runtime is made.
pub fn backend_priority() -> BackendPriority {
    let plan = crate::priority::Plan::probe();
    BackendPriority((!plan.raised).then(|| plan.nice(crate::priority::Class::Lowered)))
}

impl BackendPriority {
    /// What each thread of the backend's runtime runs as it starts
    /// (`tokio::runtime::Builder::on_thread_start`).
    pub fn on_thread_start(self) -> impl Fn() + Send + Sync + 'static {
        move || self.lower()
    }

    /// Runs `open` (opening the Cell) on a thread of its own at the backend's priority, so every
    /// thread the Cell starts there inherits it, and returns what it returned. The calling
    /// thread keeps its own priority: the frontend's threads are started from it.
    pub fn run<T: Send>(self, open: impl FnOnce() -> T + Send) -> io::Result<T> {
        std::thread::scope(|scope| {
            let opening = std::thread::Builder::new()
                .name("backend-open".into())
                .spawn_scoped(scope, move || {
                    self.lower();
                    open()
                })?;
            opening
                .join()
                .map_err(|_| io::Error::other("the backend's opening thread panicked"))
        })
    }

    fn lower(self) {
        if let Some(nice) = self.0 {
            let _ = rustix::process::setpriority_process(None, nice);
        }
    }
}

/// How the interface runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Lince's window inside the running desktop. With `tray`, a tray icon, and closing the
    /// window keeps Lince running while the icon shows; without, closing the window ends Lince.
    Window { tray: bool },
    /// The desktop session inside the running desktop: other programs' windows and Xwayland
    /// inside Lince's window, the session's own commands bound. `outputs` windows, one output
    /// each; `seconds`, when given, ends it by itself.
    ParkNested {
        outputs: usize,
        seconds: Option<u64>,
    },
    /// The displays themselves as the desktop, with other programs' windows and Xwayland, until
    /// "Log out of Park". From a free virtual terminal only.
    ParkSession,
}

/// What the product hands the interface.
pub struct Interface<'a> {
    /// The product's data directory, as the product resolved it.
    pub data_dir: PathBuf,
    /// The runtime the product's Cell runs on.
    pub runtime: tokio::runtime::Handle,
    /// The product's open Cell: its shared state. Opened and stopped by the product.
    pub cell: cell::CellRuntime,
    /// The product's claim of the data directory (`utils::instance`): a second launch reaches
    /// this run through it and shows Lince.
    pub instance: Option<&'a utils::instance::Instance>,
    pub mode: Mode,
    /// Programs opened inside the session (`-- PROGRAM ARGUMENTS`): each an executable and its
    /// literal arguments.
    pub applications: Vec<Vec<String>>,
    /// Open the Showoff workspace (`--showoff`).
    pub showoff: bool,
    /// Open the Laboratory's panel (`--laboratory-fiote`: the real Fiote conversation test is
    /// started there).
    pub laboratory: bool,
}

impl std::fmt::Debug for Interface<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Interface")
            .field("data_dir", &self.data_dir)
            .field("mode", &self.mode)
            .field("applications", &self.applications)
            .finish_non_exhaustive()
    }
}

/// What the interface left for the product to do once it has stopped its Cell.
#[derive(Default)]
pub struct Ended {
    /// The owner backup the user asked for in the Sync components: to be captured with the Cell
    /// stopped (`cell::owner_backup::capture_stopped`), then Lince starts again.
    pub backup: Option<cell::owner_backup::BackupRequest>,
    /// A local hardware transfer starts only when the Cell is drained.
    pub exchange: Option<cell::module_transfer::Request>,
}

impl std::fmt::Debug for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ended")
            .field("backup", &self.backup.is_some())
            .finish()
    }
}

/// Runs the interface on the product's data directory and Cell until it ends: the window closed
/// without a tray icon, "Quit Lince", "Log out of Park", a restart or an owner backup asked for.
/// Everything of the interface has stopped and saved when it returns; the Cell is still open.
///
/// # Errors
///
/// The saved scene could not be opened, the Stage did not start (no Wayland compositor for a
/// window, no free virtual terminal or seat for the session), or one of the interface's threads
/// failed.
pub fn run(interface: Interface<'_>) -> io::Result<Ended> {
    run_inner(
        interface,
        #[cfg(feature = "measure")]
        None,
    )
}

/// Record just the display timings and accepted workflow intervals of a Park
/// session. Keep the regular workspace restore, camera and application paths.
#[cfg(feature = "measure")]
pub fn run_with_trace(interface: Interface<'_>, path: &Path) -> io::Result<Ended> {
    use std::os::unix::fs::OpenOptionsExt;
    if matches!(interface.mode, Mode::Window { .. }) {
        return Err(io::Error::other("A display trace requires a Park session"));
    }
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    run_inner(interface, Some(file))
}

fn run_inner(
    interface: Interface<'_>,
    #[cfg(feature = "measure")] trace: Option<std::fs::File>,
) -> io::Result<Ended> {
    let Interface {
        data_dir,
        runtime,
        cell,
        instance,
        mode,
        applications,
        showoff,
        laboratory,
    } = interface;
    lince_stage::gpu::cache_file::set_cache_dir(
        utils::config::lince_cache_dir()
            .map_or_else(|| data_dir.join("cache"), |cache| cache.join("stage")),
    );
    crate::lesson::use_product_source();
    let mut options = WindowOptions {
        #[cfg(feature = "measure")]
        script: false,
        #[cfg(feature = "measure")]
        park_trace: trace.is_some(),
        until_end: true,
        applications,
        opens: Opens {
            showoff,
            laboratory,
        },
        ..WindowOptions::default()
    };
    let tray = match mode {
        Mode::Window { tray } => tray,
        Mode::ParkNested { outputs, seconds } => {
            options.session = true;
            options.compositor = true;
            options.xwayland = true;
            options.outputs = outputs.max(1);
            options.seconds = seconds.unwrap_or(0);
            (options.width, options.height) = (1_280, 720);
            false
        }
        Mode::ParkSession => {
            options.session = true;
            options.compositor = true;
            options.xwayland = true;
            options.host = Host::Drm;
            false
        }
    };
    let config = Config::product(data_dir);
    let lent = crate::window::Lent {
        backend: Backend::lent(runtime, cell),
        instance,
        tray,
    };
    let (_record, after) = crate::window::run_on(&config, &options, Some(lent))?;
    #[cfg(feature = "measure")]
    if let Some(file) = trace {
        use std::io::Write;
        // Do not export the full development report, which can include programs,
        // environment settings and other details unrelated to these measurements.
        let mut record = _record;
        let mut fields = serde_json::Map::new();
        for key in ["output_traces", "physical_input", "workflow_intervals"] {
            fields.insert(key.into(), record[key].take());
        }
        let mut writer = io::BufWriter::new(file);
        serde_json::to_writer(&mut writer, &fields)?;
        writer.flush()?;
    }
    Ok(Ended {
        backup: after.backup,
        exchange: after.exchange,
    })
}

/// The Laboratory's driver from the product (`lince drive …`, `lince --laboratory-headless`):
/// `arguments` are `drive`'s own (`--suite all`, `--host headless`, `--report FILE`, case files).
/// Each case runs in a process of its own on a temporary data directory and Cell, never the
/// product's; the status says whether every case passed.
///
/// The driver starts the calling program again (once with the network kept to this machine,
/// then once per case) with `drive` as its first argument: the product routes that here.
pub fn drive(arguments: Vec<String>) -> ExitCode {
    let mut all = vec!["drive".to_string()];
    all.extend(arguments);
    crate::development(all)
}

/// A bounded worker (`lince bounded-worker`, Workspace M8): the Laboratory's workers and every
/// foreign job start the calling program again with this first argument; the product routes it
/// here first thing in `main`, while it has one thread.
pub fn bounded_worker() -> ExitCode {
    // The Laboratory's methods (its study, material import, op-amp, bracket and firmware runs),
    // then the interface's own: the element-keeping glTF importer, photograph reconstruction
    // (stage 090) and registered depth changes (stage 099). A worker looks a method up by name
    // and takes the first, so the study listed twice is one.
    let mut methods = lince_laboratory::METHODS.to_vec();
    methods.extend_from_slice(crate::WORKER_METHODS);
    methods.push(crate::photo_reconstruction::METHOD);
    methods.push(crate::depth_changes::METHOD);
    lince_worker::child::main_with(&methods)
}

/// The confining shim of one reviewed external tool (`lince bounded-tool`, Ailuros 14): a
/// tool job — the C3 firmware chain's Cargo and espflash steps — starts the calling program again
/// with this first argument; it confines itself and lets the tool replace it. The product routes
/// it here first thing in `main`, while it has one thread.
pub fn bounded_tool() -> ExitCode {
    lince_worker::child::exec_tool()
}

/// Starts Lince again from `program` with this run's arguments, in this process's place (after
/// an update, or an owner backup), without the Stage's driver settings: the new process sets
/// them itself. Returns only when the program could not be started, with why.
pub fn restart(program: &Path) -> io::Error {
    use std::os::unix::process::CommandExt;
    let mut command = std::process::Command::new(program);
    command.args(std::env::args_os().skip(1));
    lince_stage::gpu::driver_env::remove_from(&mut command);
    command.exec()
}
