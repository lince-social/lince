//! The FMI 3 Co-Simulation host: a Lince-built program that runs an FMU's compiled library inside
//! a confined worker and answers one framed message per call (FMI, "Add … a distinct
//! Co-Simulation job to `crates/worker`. Keep the FMU binary and its state handles inside the
//! worker.").
//!
//! **Where it runs.** The launcher starts an ordinary worker
//! ([`Launcher::open_fmi`](crate::launcher::Launcher::open_fmi)) under the same cgroup, Landlock,
//! system-call filter and network namespace as every other one, and sends
//! [`Job::Fmi`](crate::protocol::Job::Fmi) with an [`Open`]. The worker
//! ([`child`](crate::child)) hands that job here instead of running it once. Any program that
//! routes [`CHILD_COMMAND`](crate::CHILD_COMMAND) — the installed Lince, the interface, this
//! crate's `lince-bounded-worker` — is therefore an FMU host, and no second program is shipped.
//! No external `fmusim` is used: it cannot step with the master, return early or capture state.
//!
//! **What stays in here.** The archive is unpacked into the worker's own staging folder, under
//! bounds ([`UnpackLimits`]); the library `binaries/<platform>/<modelIdentifier>.so` is opened
//! with `dlopen` **after** the worker has confined itself, so the model's own initializers already
//! run confined; every `fmi3FMUState` lives in a table in this process and leaves it only as a
//! small number ([`Reply::State`]). A worker whose files or system calls are not held loads no
//! library at all: foreign code has no degraded mode.
//!
//! **One message per call.** After [`Reply::Opened`] the launcher sends one [`Call`] at a time
//! and this answers it with one [`Answer`]: instantiate is part of opening; then enter and exit
//! initialization, set and get Float64, do a step — which may come back early, with the last time
//! the model actually reached and whether it has an event ([`Stepped`]) — get, set, free,
//! serialize and deserialize a state, and terminate. Capturing state is offered only when the
//! description declares `canGetAndSetFMUState`, serializing only with `canSerializeFMUState`
//! ([`StateOffer`]); the opener states both, and this refuses what was not offered. A model that
//! answers `fmi3Error` or `fmi3Fatal` is never called again.
//!
//! **Losing the worker is an error.** If the model crashes the process, the channel closes and the
//! launcher's session says so ([`crate::launcher::CallError::Lost`]); nothing here or there ever
//! turns a lost step into a reached communication point.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::fs;
use std::io::{self, Cursor, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::frame;
use crate::limits::MIB;
use crate::protocol::ConfinementReport;

/// FMI 3.0.2 header version returned by fmi3GetVersion.
pub const FMI_VERSION: &str = "3.0";
/// Host version is distinct from the protocol implemented by the FMU.
pub const HOST_VERSION: &str = env!("CARGO_PKG_VERSION");

/// State handles one session may hold at once. Every checkpoint of a run asks for one, and a
/// session that never frees them is refused before it exhausts the worker's memory.
pub const MAX_STATES: usize = 4096;

/// The most bytes one serialized state may take: it travels in one frame.
pub const MAX_STATE_BYTES: usize = frame::MAX_FRAME - 4096;

/// The most values one get or set may carry.
pub const MAX_VALUES: usize = 16_384;

/// Log lines kept between two answers, and the bytes of one.
const MAX_LOG: usize = 64;
const MAX_LOG_LINE: usize = 1024;

/// The bounds the unpacker holds an archive to. Nothing an archive declares about itself is
/// trusted: the entry count is the central directory's, and each size is counted as it is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnpackLimits {
    /// Entries in the central directory.
    pub max_entries: u32,
    /// Bytes of one unpacked entry.
    pub max_entry_bytes: u64,
    /// Bytes unpacked in all.
    pub max_total_bytes: u64,
}

impl UnpackLimits {
    /// 4096 entries, 256 MiB for one, 512 MiB in all: a reference FMU is a few hundred kilobytes.
    pub const DEFAULT: UnpackLimits = UnpackLimits {
        max_entries: 4096,
        max_entry_bytes: 256 * MIB,
        max_total_bytes: 512 * MIB,
    };
}

impl Default for UnpackLimits {
    fn default() -> UnpackLimits {
        UnpackLimits::DEFAULT
    }
}

/// What the description declares about state capture, which is all this host will offer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateOffer {
    /// `canGetAndSetFMUState`: get, set and free a state inside this process.
    pub get_and_set: bool,
    /// `canSerializeFMUState`: turn a state into bytes and back. Needs `get_and_set`.
    pub serialize: bool,
}

/// The job that opens a session: which input is the archive and what to instantiate from it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Open {
    /// The input holding the `.fmu` archive, read in place.
    pub archive: u32,
    /// `modelIdentifier` of the Co-Simulation interface: the library's file name.
    pub model_identifier: String,
    /// `instantiationToken`, which the model checks against its own build.
    pub instantiation_token: String,
    /// The instance's name in the model's log.
    pub instance_name: String,
    /// What the description declares about state capture.
    pub state: StateOffer,
    /// Whether the importer handles an early return. Only then may `fmi3DoStep` come back early.
    pub early_return_allowed: bool,
    /// The unpacker's bounds.
    pub limits: UnpackLimits,
}

/// One call after opening.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Call {
    /// `fmi3EnterInitializationMode` at `start` seconds, with an optional stop time and tolerance.
    EnterInitialization {
        start: f64,
        stop: Option<f64>,
        tolerance: Option<f64>,
    },
    /// `fmi3ExitInitializationMode`.
    ExitInitialization,
    /// `fmi3SetFloat64`, one value per reference.
    SetFloat64 {
        references: Vec<u32>,
        values: Vec<f64>,
    },
    /// `fmi3GetFloat64`, one value per reference.
    GetFloat64 { references: Vec<u32> },
    /// `fmi3DoStep` from `at` seconds over `step` seconds.
    DoStep { at: f64, step: f64 },
    /// `fmi3GetFMUState`: a new handle.
    GetState,
    /// `fmi3SetFMUState` from a handle this session holds.
    SetState { handle: u32 },
    /// `fmi3FreeFMUState`.
    FreeState { handle: u32 },
    /// `fmi3SerializedFMUStateSize` and `fmi3SerializeFMUState`.
    SerializeState { handle: u32 },
    /// `fmi3DeserializeFMUState`: a new handle.
    DeserializeState { bytes: Vec<u8> },
    /// `fmi3Terminate`; the session ends after the answer.
    Terminate,
}

/// What opening found: the binary and platform actually used.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opened {
    /// The platform tuple whose binary was loaded, such as `x86_64-linux`.
    pub platform: String,
    /// The library's path inside the archive.
    pub library: String,
    /// Lowercase hexadecimal BLAKE3 of the library's bytes, as loaded.
    pub library_blake3: String,
    /// What `fmi3GetVersion` answered.
    pub fmi_version: String,
    /// The state capture this session serves: the offer, kept only where the library exports
    /// every function it needs.
    pub state: StateOffer,
}

/// What one step did.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stepped {
    /// The time the model reports it reached, in seconds (`lastSuccessfulTime` when it returned
    /// early; otherwise the end of the step).
    pub last_successful: f64,
    /// `earlyReturn`: it stopped before the end of the step.
    pub early: bool,
    /// `eventHandlingNeeded`: it stopped at, or passed, an event of its own.
    pub event: bool,
    /// `terminateSimulation`: it asks for the run to end.
    pub terminate: bool,
}

/// The answer to one call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Reply {
    Opened(Opened),
    /// The call succeeded and has nothing to return.
    Done,
    Values(Vec<f64>),
    Stepped(Stepped),
    State { handle: u32 },
    Bytes(Vec<u8>),
    /// The call was refused, by this host or by the model, with why.
    Refused(String),
    /// `fmi3Terminate` was called; the worker ends.
    Terminated,
}

/// One frame from the host: the reply and what the model logged while answering.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub reply: Reply,
    pub log: Vec<String>,
}

/// The FMI 3 platform tuple of this build, or `None` where no binary could be loaded.
pub fn platform() -> Option<&'static str> {
    if cfg!(all(target_arch = "x86_64", target_os = "linux")) {
        Some("x86_64-linux")
    } else if cfg!(all(target_arch = "aarch64", target_os = "linux")) {
        Some("aarch64-linux")
    } else {
        None
    }
}

/// The library's path inside the archive for this platform.
pub fn library_member(platform: &str, model_identifier: &str) -> String {
    format!("binaries/{platform}/{model_identifier}.so")
}

/// What a confined host must be able to read besides its inputs: the directories of the shared
/// libraries this very program has mapped, and the loader's cache. A model's library links
/// against the C library and its mathematics; the loader opens what is not already mapped, and a
/// Landlock domain without these would refuse it. Nothing here is writable.
pub fn library_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Ok(maps) = fs::read_to_string("/proc/self/maps") {
        for line in maps.lines() {
            let Some(path) = line.split_whitespace().nth(5) else {
                continue;
            };
            let path = Path::new(path);
            let is_library = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".so") || name.contains(".so."));
            if !is_library || !path.is_absolute() {
                continue;
            }
            if let Some(dir) = path.parent()
                && !paths.iter().any(|known| known == dir)
            {
                paths.push(dir.to_path_buf());
            }
        }
    }
    let cache = PathBuf::from("/etc/ld.so.cache");
    if cache.is_file() {
        paths.push(cache);
    }
    paths
}

/// The host's whole session: unpack, load, instantiate, then answer one call at a time until
/// [`Call::Terminate`] or the channel closes. `report` is what the worker could hold; without
/// files and system calls held, nothing is loaded.
pub fn serve(
    channel: &UnixStream,
    open: &Open,
    archive: Option<&[u8]>,
    staging: &Path,
    report: &ConfinementReport,
) -> io::Result<()> {
    let opened = match archive {
        None => Err(format!("there is no input {}", open.archive)),
        Some(_) if !report.files.is_held() || !report.system_calls.is_held() => Err(
            "an FMU is foreign code and has no degraded mode: its files and system calls must be \
             held before its library is loaded"
                .to_string(),
        ),
        Some(bytes) => Model::open(open, bytes, staging),
    };
    let mut model = match opened {
        Ok((model, opened)) => {
            answer(channel, Reply::Opened(opened))?;
            model
        }
        Err(why) => return answer(channel, Reply::Refused(why)),
    };
    loop {
        let call: io::Result<(Call, u64)> = frame::read(channel);
        let call = match call {
            Ok((call, _)) => call,
            // The launcher closed the session without terminating: the model is freed on drop.
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e),
        };
        let terminate = matches!(call, Call::Terminate);
        let reply = model.call(call);
        answer(channel, reply)?;
        if terminate {
            return Ok(());
        }
    }
}

fn answer(channel: &UnixStream, reply: Reply) -> io::Result<()> {
    frame::write(channel, &response(reply, take_log())).map(|_| ())
}

// A full serialized checkpoint can leave less room than one line
// of diagnostics. Keep the state intact and report any omitted lines.
fn response(reply: Reply, mut log: Vec<String>) -> Answer {
    if let Reply::Bytes(bytes) = &reply {
        let mut remaining = frame::MAX_FRAME.saturating_sub(bytes.len() + 128);
        for (i, line) in log.iter().enumerate() {
            // Reserve enough for a length prefix even on a 64-bit host.
            let Some(left) = remaining.checked_sub(line.len() + 10) else {
                log.truncate(i);
                log.push("Additional FMU messages omitted to fit the checkpoint".into());
                break;
            };
            remaining = left;
        }
    }
    Answer { reply, log }
}

/// Unpacks the entries a run needs — the library for `platform` and everything under
/// `resources/` — into `into`, under `limits`. Returns the library's path on disk.
///
/// Refused: more entries than admitted, a duplicate name, a name that would leave `into`, a link,
/// a compression other than stored or deflated, an entry or a total past its bound as actually
/// read (a declared size is not trusted), and an archive with no library for this platform.
pub fn unpack(
    archive: &[u8],
    platform: &str,
    model_identifier: &str,
    into: &Path,
    limits: UnpackLimits,
) -> Result<PathBuf, String> {
    if archive.len() > 64*1024*1024 || limits.max_entries > UnpackLimits::DEFAULT.max_entries
        || limits.max_entry_bytes > UnpackLimits::DEFAULT.max_entry_bytes
        || limits.max_total_bytes > UnpackLimits::DEFAULT.max_total_bytes {
        return Err("An FMU must fit the worker's archive and unpacking limits".into());
    }
    let library = library_member(platform, model_identifier);
    let mut zip = zip::ZipArchive::new(Cursor::new(archive))
        .map_err(|e| format!("the FMU is not a readable archive: {e}"))?;
    if zip.len() > limits.max_entries as usize {
        return Err(format!(
            "the FMU holds {} entries and at most {} are admitted",
            zip.len(),
            limits.max_entries
        ));
    }
    if zip.has_duplicate_names() {
        return Err("the FMU names one entry twice".to_string());
    }
    let mut total = 0u64;
    let mut found = None;
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|e| format!("entry {index} of the FMU: {e}"))?;
        let name = entry
            .name()
            .map_err(|e| format!("entry {index} of the FMU has no readable name: {e}"))?
            .into_owned();
        let wanted = name == library || name.starts_with("resources/");
        if !wanted || entry.is_dir() {
            continue;
        }
        if name.len()>1024 || name.chars().any(char::is_control) || name.contains(['\\',':'])
            || name.split('/').any(|part|matches!(part,""|"."|"..")){
            return Err(format!("{name} in the FMU would be written outside its member path"));
        }
        if entry.is_symlink() {
            return Err(format!("{name} in the FMU is a link"));
        }
        match entry.compression() {
            zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated => {}
            other => {
                return Err(format!(
                    "{name} in the FMU is compressed with {other:?}, which is not read"
                ));
            }
        }
        let Some(relative) = entry.enclosed_name() else {
            return Err(format!("{name} in the FMU would be written outside it"));
        };
        let room = limits
            .max_entry_bytes
            .min(limits.max_total_bytes.saturating_sub(total));
        let mut bytes = Vec::new();
        (&mut entry)
            .take(room.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| format!("{name} in the FMU could not be read: {e}"))?;
        if bytes.len() as u64 > room {
            return Err(format!(
                "{name} in the FMU unpacks past its bound: at most {} bytes for one entry and {} \
                 in all",
                limits.max_entry_bytes, limits.max_total_bytes
            ));
        }
        total += bytes.len() as u64;
        let path = into.join(&relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("{} could not be made: {e}", parent.display()))?;
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| file.write_all(&bytes))
            .map_err(|e| format!("{} could not be written: {e}", path.display()))?;
        if name == library {
            found = Some(path);
        }
    }
    found.ok_or_else(|| {
        format!("the FMU carries no {library}: it has no binary for this platform ({platform})")
    })
}

// The C types of the FMI 3 headers this host uses. `fmi3Boolean` is C's `bool`, `fmi3Status` an
// `enum` (an `int`), `fmi3ValueReference` a `uint32_t`, `fmi3Byte` an `unsigned char`.
type Instance = *mut c_void;
type FmuState = *mut c_void;
type Status = c_int;
type LogMessage = extern "C" fn(*mut c_void, Status, *const c_char, *const c_char);
type GetVersion = unsafe extern "C" fn() -> *const c_char;
type InstantiateCoSimulation = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    *const c_char,
    bool,
    bool,
    bool,
    bool,
    *const u32,
    usize,
    *mut c_void,
    Option<LogMessage>,
    *const c_void,
) -> Instance;
type FreeInstance = unsafe extern "C" fn(Instance);
type EnterInitializationMode = unsafe extern "C" fn(Instance, bool, f64, f64, bool, f64) -> Status;
type InstanceOnly = unsafe extern "C" fn(Instance) -> Status;
type GetFloat64 = unsafe extern "C" fn(Instance, *const u32, usize, *mut f64, usize) -> Status;
type SetFloat64 = unsafe extern "C" fn(Instance, *const u32, usize, *const f64, usize) -> Status;
type DoStep = unsafe extern "C" fn(
    Instance,
    f64,
    f64,
    bool,
    *mut u8,
    *mut u8,
    *mut u8,
    *mut f64,
) -> Status;
type GetFmuState = unsafe extern "C" fn(Instance, *mut FmuState) -> Status;
type SetFmuState = unsafe extern "C" fn(Instance, FmuState) -> Status;
type FreeFmuState = unsafe extern "C" fn(Instance, *mut FmuState) -> Status;
type SerializedSize = unsafe extern "C" fn(Instance, FmuState, *mut usize) -> Status;
type SerializeFn = unsafe extern "C" fn(Instance, FmuState, *mut u8, usize) -> Status;
type DeserializeFn = unsafe extern "C" fn(Instance, *const u8, usize, *mut FmuState) -> Status;

const OK: Status = 0;
const WARNING: Status = 1;
const DISCARD: Status = 2;
const ERROR: Status = 3;

/// The name of one `fmi3Status`.
fn status_name(status: Status) -> String {
    match status {
        OK => "fmi3OK".to_string(),
        WARNING => "fmi3Warning".to_string(),
        DISCARD => "fmi3Discard".to_string(),
        ERROR => "fmi3Error".to_string(),
        4 => "fmi3Fatal".to_string(),
        other => format!("an undefined status {other}"),
    }
}

/// What the model logged since the last answer.
static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn take_log() -> Vec<String> {
    std::mem::take(&mut *LOG.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The `fmi3LogMessageCallback` this host gives the model: bounded, never trusted to terminate
/// its strings within a line.
extern "C" fn log_message(
    _environment: *mut c_void,
    status: Status,
    category: *const c_char,
    message: *const c_char,
) {
    let text = |p: *const c_char| -> String {
        if p.is_null() {
            return String::new();
        }
        // SAFETY: the model passes a NUL-terminated string valid for the length of this call, as
        // `fmi3LogMessageCallback` requires; it is copied before the call returns.
        let bytes = unsafe {
            let len = libc::strnlen(p, MAX_LOG_LINE);
            std::slice::from_raw_parts(p.cast::<u8>(), len)
        };
        String::from_utf8_lossy(bytes).into_owned()
    };
    let line = format!("{} [{}] {}", status_name(status), text(category), text(message));
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    if log.len() < MAX_LOG {
        log.push(line);
    } else if let Some(last) = log.last_mut() {
        *last = "Additional model messages omitted at the per-call limit".into();
    }
}

/// One resolved symbol, as the function type it is declared with.
macro_rules! symbol {
    ($library:expr, $name:literal, $ty:ty) => {{
        let name = concat!($name, "\0");
        // SAFETY: `dlsym` on a live handle with a NUL-terminated name; it only looks the name up.
        let found = unsafe { libc::dlsym($library, name.as_ptr().cast::<c_char>()) };
        if found.is_null() {
            None
        } else {
            // SAFETY: the FMI 3 headers declare this exported name with exactly this signature,
            // and a data pointer and a function pointer have one size on every platform this
            // host loads a library on (`platform`).
            Some(unsafe { std::mem::transmute::<*mut c_void, $ty>(found) })
        }
    }};
}

/// The functions of a loaded library this host calls.
struct Functions {
    free_instance: FreeInstance,
    enter_initialization: EnterInitializationMode,
    exit_initialization: InstanceOnly,
    terminate: InstanceOnly,
    get_float64: GetFloat64,
    set_float64: SetFloat64,
    do_step: DoStep,
    get_state: Option<GetFmuState>,
    set_state: Option<SetFmuState>,
    free_state: Option<FreeFmuState>,
    serialized_size: Option<SerializedSize>,
    serialize: Option<SerializeFn>,
    deserialize: Option<DeserializeFn>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase { Instantiated, Initializing, Stepping }

/// One instantiated model and the states it holds. Never leaves this process.
struct Model {
    library: *mut c_void,
    instance: Instance,
    functions: Functions,
    state: StateOffer,
    early_return_allowed: bool,
    states: BTreeMap<u32, FmuState>,
    next: u32,
    phase: Phase,
    /// Set once the model answered `fmi3Error` or `fmi3Fatal`: it is never called again.
    broken: Option<String>,
    terminated: bool,
}

impl Model {
    /// Unpacks, loads and instantiates; says what was used.
    fn open(open: &Open, archive: &[u8], staging: &Path) -> Result<(Model, Opened), String> {
        let platform = platform()
            .ok_or_else(|| "this build has no FMI platform tuple to load a binary for".to_string())?;
        if open.instance_name.trim().is_empty() || open.instantiation_token.trim().is_empty()
            || open.instantiation_token.len()>4096 || open.instance_name.len()>1024
            || open.model_identifier.len()>240
            || !open.model_identifier.as_bytes().first().is_some_and(|c|c.is_ascii_alphabetic() || *c==b'_')
            || open
                .model_identifier
                .contains(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        {
            return Err(format!(
                "{:?} is not a model identifier a library can be named after",
                open.model_identifier
            ));
        }
        let unpacked = staging.join("fmu");
        let library_path = unpack(
            archive,
            platform,
            &open.model_identifier,
            &unpacked,
            open.limits,
        )?;
        let resources=unpacked.join("resources");
        fs::create_dir_all(&resources).map_err(|e|format!("FMU resources · {e}"))?;
        let resources=fs::canonicalize(resources).map_err(|e|e.to_string())?;
        let name = c_string(open.instance_name.as_bytes())?;
        let token = c_string(open.instantiation_token.as_bytes())?;
        let resources = c_string(format!("{}/", resources.to_str().ok_or("FMI needs a UTF-8 resource path")?).as_bytes())?;
        let library_bytes = fs::read(&library_path)
            .map_err(|e| format!("{} could not be read back: {e}", library_path.display()))?;
        let library_blake3 = blake3::hash(&library_bytes).to_hex().to_string();
        drop(library_bytes);
        let path = c_string(library_path.as_os_str().as_encoded_bytes())?;
        // SAFETY: a NUL-terminated path to the library this worker unpacked. Its initializers run
        // here, in a process already confined by Landlock and the system-call filter.
        let library = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if library.is_null() {
            return Err(format!("the library could not be loaded: {}", dl_error()));
        }
        let loaded = (|| -> Result<(Functions, GetVersion, InstantiateCoSimulation), String> {
            let version = required(
                symbol!(library, "fmi3GetVersion", GetVersion),
                "fmi3GetVersion",
            )?;
            let instantiate = required(
                symbol!(
                    library,
                    "fmi3InstantiateCoSimulation",
                    InstantiateCoSimulation
                ),
                "fmi3InstantiateCoSimulation",
            )?;
            let functions = Functions {
                free_instance: required(
                    symbol!(library, "fmi3FreeInstance", FreeInstance),
                    "fmi3FreeInstance",
                )?,
                enter_initialization: required(
                    symbol!(
                        library,
                        "fmi3EnterInitializationMode",
                        EnterInitializationMode
                    ),
                    "fmi3EnterInitializationMode",
                )?,
                exit_initialization: required(
                    symbol!(library, "fmi3ExitInitializationMode", InstanceOnly),
                    "fmi3ExitInitializationMode",
                )?,
                terminate: required(
                    symbol!(library, "fmi3Terminate", InstanceOnly),
                    "fmi3Terminate",
                )?,
                get_float64: required(
                    symbol!(library, "fmi3GetFloat64", GetFloat64),
                    "fmi3GetFloat64",
                )?,
                set_float64: required(
                    symbol!(library, "fmi3SetFloat64", SetFloat64),
                    "fmi3SetFloat64",
                )?,
                do_step: required(symbol!(library, "fmi3DoStep", DoStep), "fmi3DoStep")?,
                get_state: symbol!(library, "fmi3GetFMUState", GetFmuState),
                set_state: symbol!(library, "fmi3SetFMUState", SetFmuState),
                free_state: symbol!(library, "fmi3FreeFMUState", FreeFmuState),
                serialized_size: symbol!(library, "fmi3SerializedFMUStateSize", SerializedSize),
                serialize: symbol!(library, "fmi3SerializeFMUState", SerializeFn),
                deserialize: symbol!(library, "fmi3DeserializeFMUState", DeserializeFn),
            };
            Ok((functions, version, instantiate))
        })();
        let (functions, version, instantiate) = match loaded {
            Ok(loaded) => loaded,
            Err(why) => {
                // SAFETY: the handle `dlopen` returned, closed once; nothing of it is kept.
                unsafe { libc::dlclose(library) };
                return Err(why);
            }
        };
        // SAFETY: `fmi3GetVersion` takes nothing and returns a static NUL-terminated string.
        let fmi_version = unsafe {
            let p = version();
            if p.is_null() {
                String::new()
            } else {
                let len = libc::strnlen(p, 32);
                String::from_utf8_lossy(std::slice::from_raw_parts(p.cast::<u8>(), len)).into_owned()
            }
        };
        if fmi_version != FMI_VERSION {
            // SAFETY: as above.
            unsafe { libc::dlclose(library) };
            return Err(format!(
                "the library reports FMI {fmi_version:?}; this host speaks FMI {FMI_VERSION}"
            ));
        }
        // The state capture served: what the description declares, and only where the library
        // exports every function it needs.
        let get_and_set = open.state.get_and_set
            && functions.get_state.is_some()
            && functions.set_state.is_some()
            && functions.free_state.is_some();
        let serialize = get_and_set
            && open.state.serialize
            && functions.serialized_size.is_some()
            && functions.serialize.is_some()
            && functions.deserialize.is_some();
        // SAFETY: every string is NUL-terminated and lives across the call; no intermediate
        // variables are required (a null array of length 0), event mode is not used, the log
        // callback is this module's and the intermediate-update callback is null, which FMI 3
        // permits when intermediate updates are not used.
        let instance = unsafe {
            instantiate(
                name.as_ptr(),
                token.as_ptr(),
                resources.as_ptr(),
                false,
                true,
                false,
                open.early_return_allowed,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                Some(log_message as LogMessage),
                std::ptr::null(),
            )
        };
        if instance.is_null() {
            // SAFETY: as above.
            unsafe { libc::dlclose(library) };
            let log = LOG.lock().unwrap_or_else(PoisonError::into_inner).join("; ");
            return Err(format!(
                "the model refused to instantiate (a wrong instantiation token, missing \
                 resources or no Co-Simulation interface): {log}"
            ));
        }
        let opened = Opened {
            platform: platform.to_string(),
            library: library_member(platform, &open.model_identifier),
            library_blake3,
            fmi_version,
            state: StateOffer {
                get_and_set,
                serialize,
            },
        };
        let model = Model {
            library,
            instance,
            functions,
            state: opened.state,
            early_return_allowed: open.early_return_allowed,
            states: BTreeMap::new(),
            next: 1,
            phase: Phase::Instantiated,
            broken: None,
            terminated: false,
        };
        Ok((model, opened))
    }

    /// One call, answered.
    fn call(&mut self, call: Call) -> Reply {
        if let Some(why) = &self.broken {
            return Reply::Refused(format!("the model is no longer called: {why}"));
        }
        if self.terminated {
            return Reply::Refused("the model was terminated".to_string());
        }
        let allowed=match &call {
            Call::EnterInitialization { start, stop, tolerance } => self.phase==Phase::Instantiated
                && start.is_finite() && stop.is_none_or(|v|v.is_finite()&&v>*start)
                && tolerance.is_none_or(|v|v.is_finite()&&v>0.),
            Call::ExitInitialization => self.phase==Phase::Initializing,
            Call::SetFloat64{values,..} => values.iter().all(|v|v.is_finite()),
            Call::GetFloat64{..} | Call::Terminate => true,
            Call::DeserializeState{bytes} => self.phase==Phase::Stepping && !bytes.is_empty() && bytes.len()<=MAX_STATE_BYTES,
            _ => self.phase==Phase::Stepping,
        };
        if !allowed {return Reply::Refused(format!("Invalid FMI request in {:?}",self.phase))}
        let instance = self.instance;
        let f = &self.functions;
        match call {
            Call::EnterInitialization {
                start,
                stop,
                tolerance,
            } => {
                // SAFETY: a live instance; plain values.
                let status = unsafe {
                    (f.enter_initialization)(
                        instance,
                        tolerance.is_some(),
                        tolerance.unwrap_or(0.0),
                        start,
                        stop.is_some(),
                        stop.unwrap_or(0.0),
                    )
                };
                if matches!(status, OK | WARNING) {self.phase=Phase::Initializing;}
                self.done(status, "fmi3EnterInitializationMode")
            }
            Call::ExitInitialization => {
                // SAFETY: a live instance.
                let status = unsafe { (f.exit_initialization)(instance) };
                if matches!(status, OK | WARNING) {self.phase=Phase::Stepping;}
                self.done(status, "fmi3ExitInitializationMode")
            }
            Call::SetFloat64 { references, values } => {
                if references.len() != values.len() || references.len() > MAX_VALUES {
                    return Reply::Refused(format!(
                        "{} references and {} values: one value per reference, at most \
                         {MAX_VALUES}",
                        references.len(),
                        values.len()
                    ));
                }
                // SAFETY: both arrays hold `len` elements and outlive the call.
                let status = unsafe {
                    (f.set_float64)(
                        instance,
                        references.as_ptr(),
                        references.len(),
                        values.as_ptr(),
                        values.len(),
                    )
                };
                self.done(status, "fmi3SetFloat64")
            }
            Call::GetFloat64 { references } => {
                if references.len() > MAX_VALUES {
                    return Reply::Refused(format!("at most {MAX_VALUES} values in one get"));
                }
                // Missing writes must never look like measured zeros.
                let mut values = vec![f64::NAN; references.len()];
                // SAFETY: both arrays hold `len` elements; the model writes only `values`.
                let status = unsafe {
                    (f.get_float64)(
                        instance,
                        references.as_ptr(),
                        references.len(),
                        values.as_mut_ptr(),
                        values.len(),
                    )
                };
                match self.status(status, "fmi3GetFloat64") {
                    Ok(()) if values.iter().all(|v|v.is_finite()) => Reply::Values(values),
                    Ok(()) => Reply::Refused("Nonfinite Float64 from model".into()),
                    Err(why) => Reply::Refused(why),
                }
            }
            Call::DoStep { at, step } => {
                if !(at.is_finite() && step.is_finite() && step > 0.0 && (at+step).is_finite() && at+step>at) {
                    return Reply::Refused(format!(
                        "a step from {at} s over {step} s is not a step"
                    ));
                }
                // An untouched out parameter cannot count as a successful step.
                let (mut event,mut terminate,mut early)=(u8::MAX,u8::MAX,u8::MAX);
                let mut last = f64::NAN;
                // SAFETY: a live instance; the four out-parameters are locals of this frame.
                // `noSetFMUStatePriorToCurrentPoint` is true only when no state can be set back,
                // which is the one case it promises nothing it cannot keep.
                let status = unsafe {
                    (f.do_step)(
                        instance,
                        at,
                        step,
                        !self.state.get_and_set,
                        &mut event,
                        &mut terminate,
                        &mut early,
                        &mut last,
                    )
                };
                if status == DISCARD {
                    return Reply::Refused(format!(
                        "the model discarded the step from {at} s over {step} s after reaching \
                         {last} s"
                    ));
                }
                if let Err(why) = self.status(status, "fmi3DoStep") {
                    return Reply::Refused(why);
                }
                if event>1 || terminate>1 || early>1 || !last.is_finite() || event!=0 {
                    let why=if event==1 {"Event mode was not negotiated"} else {"Missing or invalid DoStep result"};
                    self.broken=Some(why.into());
                    return Reply::Refused(why.into())
                }
                let (early,event,terminate)=(early!=0,event!=0,terminate!=0);
                if early && !self.early_return_allowed {
                    self.broken = Some(
                        "it returned early although early return was not allowed".to_string(),
                    );
                    return Reply::Refused(format!(
                        "the model returned early at {last} s although early return was not \
                         allowed"
                    ));
                }
                let end = at + step;
                let epsilon = (2. * f64::EPSILON * end.abs()).max(1e-12);
                if last <= at || (early && last >= end)
                    || (!early && (last - end).abs() > epsilon)
                {
                    let why = format!("DoStep from {at} to {end} s reported {last} s with earlyReturn = {early}");
                    self.broken = Some(why.clone());
                    return Reply::Refused(why);
                }
                Reply::Stepped(Stepped {
                    last_successful: last,
                    early,
                    event,
                    terminate,
                })
            }
            Call::GetState => {
                let (Some(get), true) = (f.get_state, self.state.get_and_set) else {
                    return Reply::Refused(Self::not_offered("capture"));
                };
                if self.states.len() >= MAX_STATES {
                    return Reply::Refused(format!(
                        "this session already holds {MAX_STATES} states; free one first"
                    ));
                }
                let mut state: FmuState = std::ptr::null_mut();
                // SAFETY: a live instance; a null state asks the model for a new one.
                let status = unsafe { get(instance, &mut state) };
                match self.status(status, "fmi3GetFMUState") {
                    Ok(()) => self.keep(state),
                    Err(why) => Reply::Refused(why),
                }
            }
            Call::SetState { handle } => {
                let (Some(set), true) = (f.set_state, self.state.get_and_set) else {
                    return Reply::Refused(Self::not_offered("restoration"));
                };
                let Some(&state) = self.states.get(&handle) else {
                    return Reply::Refused(format!("this session holds no state {handle}"));
                };
                // SAFETY: a live instance and a state this model gave this session.
                let status = unsafe { set(instance, state) };
                self.done(status, "fmi3SetFMUState")
            }
            Call::FreeState { handle } => {
                let Some(free) = f.free_state else {
                    return Reply::Refused(Self::not_offered("release"));
                };
                let Some(mut state) = self.states.remove(&handle) else {
                    return Reply::Refused(format!("this session holds no state {handle}"));
                };
                // SAFETY: a live instance and a state of this model, freed once.
                let status = unsafe { free(instance, &mut state) };
                self.done(status, "fmi3FreeFMUState")
            }
            Call::SerializeState { handle } => {
                let (Some(size_of), Some(serialize), true) =
                    (f.serialized_size, f.serialize, self.state.serialize)
                else {
                    return Reply::Refused(Self::not_offered("serialization"));
                };
                let Some(&state) = self.states.get(&handle) else {
                    return Reply::Refused(format!("this session holds no state {handle}"));
                };
                let mut size = 0usize;
                // SAFETY: a live instance and state; `size` is a local.
                let status = unsafe { size_of(instance, state, &mut size) };
                if let Err(why) = self.status(status, "fmi3SerializedFMUStateSize") {
                    return Reply::Refused(why);
                }
                if size == 0 {
                    return Reply::Refused("The model reported an empty serialized state".into());
                }
                if size > MAX_STATE_BYTES {
                    return Reply::Refused(format!(
                        "a serialized state of {size} bytes is more than the {MAX_STATE_BYTES} a \
                         frame carries"
                    ));
                }
                let mut bytes = vec![0u8; size];
                // SAFETY: `bytes` holds `size` bytes, which the model writes.
                let status = unsafe { serialize(instance, state, bytes.as_mut_ptr(), size) };
                match self.status(status, "fmi3SerializeFMUState") {
                    Ok(()) => Reply::Bytes(bytes),
                    Err(why) => Reply::Refused(why),
                }
            }
            Call::DeserializeState { bytes } => {
                let (Some(deserialize), true) = (f.deserialize, self.state.serialize) else {
                    return Reply::Refused(Self::not_offered("deserialization"));
                };
                if self.states.len() >= MAX_STATES {
                    return Reply::Refused(format!(
                        "this session already holds {MAX_STATES} states; free one first"
                    ));
                }
                let mut state: FmuState = std::ptr::null_mut();
                // SAFETY: `bytes` holds `len` bytes that the model only reads; a null state asks
                // for a new one.
                let status =
                    unsafe { deserialize(instance, bytes.as_ptr(), bytes.len(), &mut state) };
                match self.status(status, "fmi3DeserializeFMUState") {
                    Ok(()) => self.keep(state),
                    Err(why) => Reply::Refused(why),
                }
            }
            Call::Terminate => {
                self.free_states();
                // SAFETY: a live instance, terminated once.
                let status = unsafe { (self.functions.terminate)(instance) };
                self.terminated = true;
                match self.status(status, "fmi3Terminate") {
                    Ok(()) => Reply::Terminated,
                    Err(why) => Reply::Refused(why),
                }
            }
        }
    }

    fn not_offered(what: &str) -> String {
        format!(
            "state {what} was not agreed: the description does not declare it, or the library \
             does not export it"
        )
    }

    fn keep(&mut self, state: FmuState) -> Reply {
        if state.is_null() {
            return Reply::Refused("The model returned no state".into());
        }
        if self.states.values().any(|&live| live == state) {
            let why = "The model reused a live FMU state".to_owned();
            self.broken = Some(why.clone());
            return Reply::Refused(why);
        }
        // Never recycle a previously issued number during a session.
        let Some(next) = self.next.checked_add(1) else {
            let why = "The session exhausted its state handles".to_owned();
            self.broken = Some(why.clone());
            return Reply::Refused(why);
        };
        let handle = self.next;
        self.next = next;
        self.states.insert(handle, state);
        Reply::State { handle }
    }

    /// `Ok` on `fmi3OK` and `fmi3Warning` (whose text is in the log); otherwise why, and an
    /// `fmi3Error` or `fmi3Fatal` ends every further call.
    fn status(&mut self, status: Status, function: &str) -> Result<(), String> {
        match status {
            OK => Ok(()),
            WARNING => {
                let mut log=LOG.lock().unwrap_or_else(PoisonError::into_inner);
                let warning=format!("{function} returned fmi3Warning");
                if log.len()<MAX_LOG {log.push(warning);}
                else if let Some(last)=log.last_mut() {
                    *last=format!("Additional model messages omitted · {warning}");
                }
                Ok(())
            }
            DISCARD => Err(format!("{function} answered fmi3Discard")),
            other => {
                let why = format!("{function} answered {}", status_name(other));
                self.broken = Some(why.clone());
                Err(why)
            }
        }
    }

    fn done(&mut self, status: Status, function: &str) -> Reply {
        match self.status(status, function) {
            Ok(()) => Reply::Done,
            Err(why) => Reply::Refused(why),
        }
    }

    fn free_states(&mut self) {
        if let Some(free) = self.functions.free_state {
            for (_, mut state) in std::mem::take(&mut self.states) {
                // SAFETY: a live instance and a state of this model, freed once.
                unsafe { free(self.instance, &mut state) };
            }
        }
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        if self.broken.is_none() {
            self.free_states();
        }
        // SAFETY: the instance and the handle this model made, each released once and last.
        unsafe {
            (self.functions.free_instance)(self.instance);
            libc::dlclose(self.library);
        }
    }
}

/// A function the host cannot run without, or why not.
fn required<T>(found: Option<T>, name: &str) -> Result<T, String> {
    found.ok_or_else(|| format!("the library exports no {name}"))
}

fn c_string(bytes: &[u8]) -> Result<CString, String> {
    CString::new(bytes).map_err(|_| "a path or name holds a NUL byte".to_string())
}

/// The loader's last error, in words.
fn dl_error() -> String {
    // SAFETY: `dlerror` returns null or a NUL-terminated string valid until the next call.
    unsafe {
        let p = libc::dlerror();
        if p.is_null() {
            "no reason given".to_string()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .expect("an entry");
            writer.write_all(bytes).expect("written");
        }
        writer.finish().expect("finished").into_inner()
    }

    #[test]
    fn a_maximum_checkpoint_keeps_its_state_and_announces_omitted_messages() {
        let state = vec![0xff; MAX_STATE_BYTES];
        let packed = response(Reply::Bytes(state.clone()), vec!["x".repeat(MAX_LOG_LINE); MAX_LOG]);
        let mut frame = Vec::new();
        crate::frame::write(&mut frame, &packed).unwrap();
        let (saved, _) = crate::frame::read::<Answer>(frame.as_slice()).unwrap();
        assert_eq!(saved.reply, Reply::Bytes(state));
        assert!(saved.log.last().unwrap().contains("omitted"));
    }

    #[test]
    fn the_unpacker_takes_the_library_and_resources_and_nothing_else() {
        let dir = tempfile::tempdir().expect("scratch");
        let bytes = archive(&[
            ("modelDescription.xml", b"<fmiModelDescription/>"),
            ("binaries/x86_64-linux/model.so", b"library"),
            ("binaries/aarch64-linux/model.so", b"other"),
            ("resources/table.csv", b"1,2"),
            ("sources/model.c", b"int x;"),
        ]);
        let library = unpack(
            &bytes,
            "x86_64-linux",
            "model",
            dir.path(),
            UnpackLimits::DEFAULT,
        )
        .expect("unpacked");
        assert_eq!(library, dir.path().join("binaries/x86_64-linux/model.so"));
        assert_eq!(fs::read(&library).unwrap(), b"library");
        assert_eq!(fs::read(dir.path().join("resources/table.csv")).unwrap(), b"1,2");
        assert!(!dir.path().join("binaries/aarch64-linux").exists());
        assert!(!dir.path().join("sources").exists());
        assert!(!dir.path().join("modelDescription.xml").exists());
    }

    #[test]
    fn the_unpacker_refuses_what_leaves_its_bounds() {
        let dir = tempfile::tempdir().expect("scratch");
        let library = "binaries/x86_64-linux/model.so";
        let missing = unpack(
            &archive(&[("resources/a", b"a")]),
            "x86_64-linux",
            "model",
            dir.path(),
            UnpackLimits::DEFAULT,
        )
        .unwrap_err();
        assert!(missing.contains("no binary for this platform"), "{missing}");

        let big = vec![0u8; 2048];
        let small = UnpackLimits {
            max_entries: 8,
            max_entry_bytes: 1024,
            max_total_bytes: 4096,
        };
        let past = unpack(
            &archive(&[(library, &big)]),
            "x86_64-linux",
            "model",
            &dir.path().join("past"),
            small,
        )
        .unwrap_err();
        assert!(past.contains("past its bound"), "{past}");

        let many: Vec<(String, Vec<u8>)> =
            (0..9).map(|i| (format!("resources/{i}"), vec![1u8])).collect();
        let many: Vec<(&str, &[u8])> = many
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        let crowded = unpack(
            &archive(&many),
            "x86_64-linux",
            "model",
            &dir.path().join("crowded"),
            small,
        )
        .unwrap_err();
        assert!(crowded.contains("9 entries"), "{crowded}");

        let escaping = unpack(
            &archive(&[(library, b"x"), ("resources/../../outside", b"x")]),
            "x86_64-linux",
            "model",
            &dir.path().join("escaping"),
            UnpackLimits::DEFAULT,
        )
        .unwrap_err();
        assert!(escaping.contains("outside"), "{escaping}");
        assert!(!dir.path().join("outside").exists());
    }
}
