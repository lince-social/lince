use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::backend::Backend;
use crate::config::{Config, Host, Opens, WindowOptions};

pub fn start_of_process() {
    if let Err(e) = lince_stage::gpu::driver_env::set_for_process() {
        eprintln!("lince: the Stage's driver settings were not set: {e:?}");
    }
    engine::commands::set_child_env(lince_stage::gpu::driver_env::remove_from);
    crate::caps::clear_inherited();
    crate::launch::remember_base_nice();
}

#[derive(Clone, Copy, Debug)]
pub struct BackendPriority(Option<i32>);

pub fn backend_priority() -> BackendPriority {
    let plan = crate::priority::Plan::probe();
    BackendPriority((!plan.raised).then(|| plan.nice(crate::priority::Class::Lowered)))
}

impl BackendPriority {
    pub fn on_thread_start(self) -> impl Fn() + Send + Sync + 'static {
        move || self.lower()
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Window { tray: bool },
    ParkNested {
        outputs: usize,
        seconds: Option<u64>,
    },
    ParkSession,
}

pub struct Interface<'a> {
    pub data_dir: PathBuf,
    pub runtime: tokio::runtime::Handle,
    pub cell: cell::CellRuntime,
    pub instance: Option<&'a utils::instance::Instance>,
    pub mode: Mode,
    pub applications: Vec<Vec<String>>,
    pub showoff: bool,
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

#[derive(Default)]
pub struct Ended {
    pub backup: Option<cell::owner_backup::BackupRequest>,
    pub exchange: Option<cell::module_transfer::Request>,
}

impl std::fmt::Debug for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ended")
            .field("backup", &self.backup.is_some())
            .finish()
    }
}

pub fn run(interface: Interface<'_>) -> io::Result<Ended> {
    run_inner(
        interface,
        #[cfg(feature = "measure")]
        None,
    )
}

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

pub fn drive(arguments: Vec<String>) -> ExitCode {
    let mut all = vec!["drive".to_string()];
    all.extend(arguments);
    crate::development(all)
}

pub fn bounded_worker() -> ExitCode {
    let mut methods = lince_laboratory::METHODS.to_vec();
    methods.extend_from_slice(crate::WORKER_METHODS);
    methods.push(crate::photo_reconstruction::METHOD);
    methods.push(crate::depth_changes::METHOD);
    lince_worker::child::main_with(&methods)
}

pub fn bounded_tool() -> ExitCode {
    lince_worker::child::exec_tool()
}

pub fn restart(program: &Path) -> io::Error {
    use std::os::unix::process::CommandExt;
    let mut command = std::process::Command::new(program);
    command.args(std::env::args_os().skip(1));
    lince_stage::gpu::driver_env::remove_from(&mut command);
    command.exec()
}
