use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
#[cfg(target_os = "linux")]
use std::os::unix::fs::{DirBuilderExt, FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::admission::Budget;
use crate::child::TOOL_COMMAND;
use crate::closure::{Closure, Limitsx};
use crate::launcher::{
    Cancel, Ending, Input, Launcher, Limit, MAX_CAPTURE, MAX_INPUTS, Outcome, ToolReport,
    ToolRequest,
};
use crate::limits::{Enforcement, Limits, Requirement, Trust};
use crate::protocol::{Job, JobResult, Output, ToolJob};
use crate::staging::{self, Adopt, Adopted};

pub mod cargo;
pub mod elf;
pub mod espflash;
pub mod esptool;
pub mod icarus;
pub mod fpga;
pub mod install;
pub mod kicad;
pub mod ngspice;
pub mod openroad;
pub mod profile;
mod version;

pub use version::prepare_version;

use profile::Provider;

static SERIAL: AtomicU64 = AtomicU64::new(0);

pub const HOLDS: [&str; 6] = [
    "memory",
    "cpu",
    "processes",
    "files",
    "system calls",
    "network",
];

pub const MAX_OUTPUT_BYTES: u64 = 64 * crate::limits::MIB;

pub const LOADER: [&str; 8] = [
    "/lib/ld-linux-x86-64.so.2",
    "/lib64/ld-linux-x86-64.so.2",
    "/lib/ld-linux-aarch64.so.1",
    "/etc/ld.so.cache",
    "/lib",
    "/lib64",
    "/usr/lib",
    "/usr/lib64",
];

pub const STDOUT: &str = "stdout.txt";
pub const STDERR: &str = "stderr.txt";

#[derive(Clone, Copy)]
pub struct Adapter {
    pub id: &'static str,
    pub program: &'static str,
    pub reviewed: &'static [&'static str],
    pub arguments: &'static [Arg],
    pub inputs: &'static [&'static str],
    pub needs: &'static [&'static str],
    pub runtime: &'static [&'static str],
    pub stdout: &'static str,
    pub stderr: &'static str,
    pub from_stdout: Option<&'static str>,
    pub unsupported: fn(&Invocation) -> Option<String>,
    pub outputs: &'static [&'static str],
    pub max_output_bytes: u64,
    pub validate: fn(&str, &[u8]) -> Result<(), String>,
    pub diagnose: fn(&str, &[u8]) -> Vec<String>,
    pub exit_code_violations: bool,
    pub limits: Limits,
    pub requirement: Requirement,
    pub rights: Rights,
    pub note: &'static str,
}

impl fmt::Debug for Adapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Adapter")
            .field("id", &self.id)
            .field("program", &self.program)
            .field("reviewed", &self.reviewed)
            .field("arguments", &self.arguments)
            .field("inputs", &self.inputs)
            .field("runtime", &self.runtime)
            .field("outputs", &self.outputs)
            .field("limits", &self.limits)
            .field("requirement", &self.requirement)
            .field("rights", &self.rights)
            .finish_non_exhaustive()
    }
}

pub const RUNS_WHAT_IT_WRITES: [&str; 2] = [cargo::BUILD.id, cargo::TEST.id];

pub const STAGES_A_TREE: [&str; 4] = [
    cargo::BUILD.id, cargo::TEST.id, cargo::METADATA.id, cargo::VENDOR.id,
];

pub const NEEDS_NETWORK: [&str; 1] = [cargo::VENDOR.id];

pub const PRODUCES_A_DIRECTORY: [(&str, &str); 2] = [
    (cargo::VENDOR.id, cargo::VENDOR_DIR),
    (cargo::BUILD.id, cargo::TARGET_DIR),
];

pub const WRITES_ITS_OWN: [(&str, &str, &str); 3] = [
    (
        cargo::BUILD.id,
        cargo::VENDORED_CONFIG,
        cargo::NEEDS_A_VENDORED_REGISTRY,
    ),
    (
        cargo::METADATA.id,
        cargo::VENDORED_CONFIG,
        cargo::NEEDS_A_VENDORED_REGISTRY,
    ),
    (
        cargo::TEST.id,
        cargo::VENDORED_CONFIG,
        cargo::NEEDS_A_VENDORED_REGISTRY,
    ),
];

impl Adapter {
    pub fn declares(&self, name: &str) -> bool {
        self.outputs.contains(&name)
    }

    pub fn runs_what_it_writes(&self) -> bool {
        RUNS_WHAT_IT_WRITES.contains(&self.id)
    }

    pub fn stages_a_tree(&self) -> bool {
        STAGES_A_TREE.contains(&self.id)
    }

    pub fn needs_network(&self) -> bool {
        NEEDS_NETWORK.contains(&self.id)
    }

    pub fn produces_a_directory(&self) -> Option<&'static str> {
        PRODUCES_A_DIRECTORY
            .iter()
            .find(|(id, _)| *id == self.id)
            .map(|(_, name)| *name)
    }

    pub fn writes_its_own(&self) -> Option<(&'static str, &'static str)> {
        WRITES_ITS_OWN
            .iter()
            .find(|(id, _, _)| *id == self.id)
            .map(|(_, member, why)| (*member, *why))
    }

    pub fn words(&self) -> String {
        format!(
            "{} · {} ({})",
            self.id,
            self.program,
            self.reviewed.join(", ")
        )
    }
}

pub fn environment(adapter: &Adapter) -> &'static [(&'static str, &'static str)] {
    match adapter.id {
        id if id == cargo::BUILD.id || id == cargo::TEST.id || id == cargo::METADATA.id => {
            cargo::ENVIRONMENT
        }
        id if id == cargo::VENDOR.id => cargo::VENDOR_ENVIRONMENT,
        id if id == icarus::COMPILE.id || id == icarus::ELABORATE.id => {
            &[("SHELL", "/bin/sh"), ("PATH", "/bin")]
        }
        id if id == openroad::FLOW.id || id == openroad::TIMING.id => &[("OMP_NUM_THREADS", "2")],
        _ => &[],
    }
}

pub fn staging_environment(adapter: &Adapter) -> &'static [(&'static str, &'static str)] {
    match adapter.id {
        id if id == cargo::BUILD.id || id == cargo::TEST.id || id == cargo::METADATA.id => {
            cargo::STAGING_ENVIRONMENT
        }
        id if id == cargo::VENDOR.id => cargo::VENDOR_STAGING_ENVIRONMENT,
        id if id == espflash::SAVE_IMAGE.id => espflash::STAGING_ENVIRONMENT,
        id if id == icarus::COMPILE.id || id == icarus::ELABORATE.id => &[("TMPDIR", "tmp")],
        id if id == ngspice::BATCH.id || kicad::engine(adapter).is_some() => &[("HOME", "home")],
        id if id == openroad::FLOW.id || id == openroad::TIMING.id
            || id == fpga::SYNTH.id || id == fpga::ROUTE.id => {
            &[("HOME", "home"), ("TMPDIR", "tmp")]
        }
        _ => &[],
    }
}

pub fn declared_readable(adapter: &Adapter) -> Vec<&'static str> {
    let mut paths: Vec<&'static str> = Vec::with_capacity(LOADER.len() + adapter.runtime.len());
    for path in LOADER.iter().chain(adapter.runtime.iter()) {
        if !paths.contains(path) {
            paths.push(*path);
        }
    }
    paths
}

pub fn readable_here(adapter: &Adapter) -> Vec<PathBuf> {
    declared_readable(adapter)
        .into_iter()
        .map(PathBuf::from)
        .filter(|path| path.exists())
        .collect()
}

pub fn loaded_readable(adapter: &Adapter, program: &Path) -> Vec<PathBuf> {
    let covered: Vec<PathBuf> = readable_here(adapter)
        .into_iter()
        .filter_map(|path| fs::canonicalize(path).ok())
        .collect();
    let engines = kicad::engines(adapter);
    let loaded = if adapter.id == openroad::FLOW.id || !engines.is_empty() {
        elf::loaded_with(program, engines.iter().copied())
    } else {
        elf::loaded_by(program)
    };
    loaded
        .unwrap_or_default()
        .into_iter()
        .filter(|path| !covered.iter().any(|declared| path.starts_with(declared)))
        .collect()
}

pub fn supported(_inv: &Invocation) -> Option<String> {
    None
}

pub fn declared_facts(inv: &Invocation) -> Vec<String> {
    let mut facts = Vec::new();
    if (inv.adapter.id == cargo::BUILD.id || inv.adapter.id == cargo::TEST.id)
        && let Some(what) = cargo::build_script(inv)
    {
        facts.push(format!(
            "a build script is part of this graph and ran inside the staging folder: {what}"
        ));
    }
    facts
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arg {
    Word(&'static str),
    Input(&'static str),
    Output(&'static str),
    Choice {
        name: &'static str,
        allowed: &'static [&'static str],
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rights {
    pub licence: &'static str,
    pub redistribute: Redistribute,
    pub notes: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redistribute {
    Permitted,
    NotBundled,
    Unverified,
}

impl Redistribute {
    pub fn word(self) -> &'static str {
        match self {
            Redistribute::Permitted => "permitted",
            Redistribute::NotBundled => "not bundled",
            Redistribute::Unverified => "unverified",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    Argument { name: String, value: String },
    MissingInput(&'static str),
    TooManyInputs { limit: usize, found: usize },
    UnreviewedVersion(String),
    NoIsolation(Vec<&'static str>),
    Unsupported { what: String, alternative: String },
    OversizedOutput { name: String, len: u64 },
    MalformedOutput { name: String, reason: String },
    Revoked,
}

impl Refused {
    pub fn words(&self) -> String {
        match self {
            Refused::Argument { name, value } => {
                format!("the argument {name} does not accept {value:?}")
            }
            Refused::MissingInput(name) => format!("the input {name} was not supplied"),
            Refused::TooManyInputs { limit, found } => {
                format!("{found} input handles, past the limit of {limit}")
            }
            Refused::UnreviewedVersion(version) => {
                format!("the installation reports {version:?}, which was not reviewed")
            }
            Refused::NoIsolation(missing) => {
                format!("these limits are not held: {}", missing.join(", "))
            }
            Refused::Unsupported { what, alternative } => format!("{what}; {alternative}"),
            Refused::OversizedOutput { name, len } => {
                format!("the output {name} is {len} bytes, past its reviewed size")
            }
            Refused::MalformedOutput { name, reason } => {
                format!("the output {name} did not validate: {reason}")
            }
            Refused::Revoked => "the grant was withdrawn before anything was adopted".into(),
        }
    }
}

#[allow(
    clippy::large_enum_variant,
    reason = "a completed run carries its enforcement report by value: that report is the one \
              thing this layer exists to check, and boxing it would hide it behind an \
              indirection a caller has no reason to follow"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome2 {
    Completed {
        outputs: Vec<Adopted>,
        diagnostics: Vec<String>,
        version: Option<String>,
        enforcement: Enforcement,
        ending: Option<Ending>,
    },
    Unavailable(String),
    Refused(Refused),
    Stopped(Limit),
    Cancelled,
    Failed(String),
}

impl Outcome2 {
    pub fn adopted(&self) -> &[Adopted] {
        match self {
            Outcome2::Completed { outputs, .. } => outputs,
            _ => &[],
        }
    }

    pub fn words(&self) -> String {
        match self {
            Outcome2::Completed { outputs, .. } => {
                format!("completed with {} adopted output(s)", outputs.len())
            }
            Outcome2::Unavailable(why) => format!("unavailable: {why}"),
            Outcome2::Refused(refused) => format!("refused: {}", refused.words()),
            Outcome2::Stopped(limit) => format!("stopped at its {}", limit.words()),
            Outcome2::Cancelled => "cancelled".into(),
            Outcome2::Failed(why) => format!("failed: {why}"),
        }
    }
}

static ADAPTERS: [Adapter; 19] = [
    kicad::ERC,
    kicad::NETLIST,
    kicad::DRC,
    kicad::IPC2581,
    ngspice::BATCH,
    icarus::ELABORATE,
    icarus::COMPILE,
    icarus::SIMULATE,
    fpga::SYNTH,
    fpga::ROUTE,
    fpga::PACK,
    openroad::FLOW,
    openroad::TIMING,
    cargo::BUILD,
    cargo::TEST,
    cargo::METADATA,
    cargo::VENDOR,
    esptool::ELF2IMAGE,
    espflash::SAVE_IMAGE,
];

pub fn adapters() -> &'static [Adapter] {
    &ADAPTERS
}

pub fn adapter(id: &str) -> Option<&'static Adapter> {
    ADAPTERS.iter().find(|a| a.id == id)
}

#[derive(Debug)]
pub struct Invocation {
    adapter: &'static Adapter,
    version_probe: bool,
    dir: PathBuf,
    input_dir: PathBuf,
    output_dir: PathBuf,
    hold_dir: PathBuf,
    argv: Vec<OsString>,
    names: Vec<&'static str>,
    handles: Vec<Input>,
    chosen: Vec<(&'static str, &'static str)>,
    reads: Option<PathBuf>,
    produces: Option<PathBuf>,
    provider: Option<Provider>,
    shim: Option<PathBuf>,
}

impl Invocation {
    pub fn adapter(&self) -> &'static Adapter {
        self.adapter
    }

    pub fn argv(&self) -> &[OsString] {
        &self.argv
    }

    pub fn names(&self) -> &[&'static str] {
        &self.names
    }

    pub fn input_dir(&self) -> &Path {
        &self.input_dir
    }

    pub fn output_dir(&self) -> &Path {
        &self.output_dir
    }

    pub fn chosen(&self) -> &[(&'static str, &'static str)] {
        &self.chosen
    }

    pub fn reads(&self) -> Option<&Path> {
        self.reads.as_deref()
    }

    pub fn produces_into(mut self, directory: impl Into<PathBuf>) -> Invocation {
        self.produces = Some(directory.into());
        self
    }

    pub fn produces(&self) -> Option<&Path> {
        self.produces.as_deref()
    }

    pub fn provided_by(mut self, provider: &Provider) -> Invocation {
        self.provider = Some(provider.clone());
        self
    }

    pub fn confined_by(mut self, shim: impl Into<PathBuf>) -> Invocation {
        self.shim = Some(shim.into());
        self
    }

    pub fn only_fixed_parts(&self) -> bool {
        self.argv.iter().all(|word| {
            Path::new(word).starts_with(&self.dir)
                || self.adapter.arguments.iter().any(|arg| match arg {
                    Arg::Word(fixed) => word == fixed,
                    Arg::Choice { allowed, .. } => allowed.iter().any(|a| word == a),
                    Arg::Output(name) => word == name,
                    Arg::Input(_) => false,
                })
        })
    }
}

impl Drop for Invocation {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(target_os = "linux")]
fn bytes_of(input: &Input) -> io::Result<Vec<u8>> {
    let len = usize::try_from(input.len())
        .map_err(|_| io::Error::other("the input is larger than this host can address"))?;
    let file: fs::File = match input {
        Input::File { file, .. } => file.try_clone()?,
        Input::Sealed(blob) => {
            use std::os::fd::AsFd;
            fs::File::from(blob.as_fd().try_clone_to_owned()?)
        }
    };
    let mut bytes = vec![0u8; len];
    let mut done = 0usize;
    while done < len {
        match file.read_at(&mut bytes[done..], done as u64)? {
            0 => break,
            n => done += n,
        }
    }
    bytes.truncate(done);
    Ok(bytes)
}

#[cfg(not(target_os = "linux"))]
fn bytes_of(_: &Input) -> io::Result<Vec<u8>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        crate::unsupported::REASON,
    ))
}

fn scratch_refusal(what: &Path, e: &io::Error) -> Refused {
    Refused::Argument {
        name: "scratch".into(),
        value: format!("{}: {e}", what.display()),
    }
}

pub fn prepare(
    adapter: &'static Adapter,
    inputs: BTreeMap<&'static str, Input>,
    choices: BTreeMap<&'static str, &str>,
    scratch: &Path,
) -> Result<Invocation, Refused> {
    for name in inputs.keys() {
        if !adapter.inputs.contains(name) {
            return Err(Refused::Argument {
                name: "input".into(),
                value: (*name).into(),
            });
        }
    }
    if adapter.stages_a_tree() {
        let mut tree = Closure::new();
        let mut supplied = inputs;
        for name in adapter.inputs {
            let handle = supplied.remove(name).ok_or(Refused::MissingInput(*name))?;
            let bytes = bytes_of(&handle).map_err(|e| Refused::Argument {
                name: (*name).into(),
                value: e.to_string(),
            })?;
            tree.add_at(name, bytes).map_err(|e| Refused::Argument {
                name: "tree".into(),
                value: e.words(),
            })?;
        }
        return prepare_tree(adapter, &tree, choices, None, scratch);
    }
    let chosen = fixed_parts(adapter, &choices)?;
    let mut handles: Vec<Input> = Vec::with_capacity(adapter.inputs.len());
    let mut supplied = inputs;
    for name in adapter.inputs {
        let handle = supplied.remove(name).ok_or(Refused::MissingInput(*name))?;
        handles.push(handle);
    }
    if handles.len() > MAX_INPUTS {
        return Err(Refused::TooManyInputs {
            limit: MAX_INPUTS,
            found: handles.len(),
        });
    }
    let made = folders(adapter, chosen, scratch, None)?;
    for (name, handle) in made.names.iter().zip(&handles) {
        if !staging::plain_name(name) {
            return Err(Refused::Argument {
                name: "input".into(),
                value: (*name).into(),
            });
        }
        let path = made.input_dir.join(staged_input(adapter, name));
        #[cfg(target_os = "linux")]
        let written = bytes_of(handle)
            .and_then(|bytes| fs::write(&path, bytes))
            .and_then(|()| fs::set_permissions(&path, fs::Permissions::from_mode(0o400)));
        #[cfg(not(target_os = "linux"))]
        let written = bytes_of(handle).and_then(|bytes| fs::write(&path, bytes));
        if let Err(e) = written {
            return Err(scratch_refusal(&path, &e));
        }
    }
    let mut made = made;
    made.handles = handles;
    made.argv = argv_of(adapter, &made.input_dir, &made.chosen);
    Ok(made)
}

pub fn prepare_tree(
    adapter: &'static Adapter,
    tree: &Closure,
    choices: BTreeMap<&'static str, &str>,
    reads: Option<&Path>,
    scratch: &Path,
) -> Result<Invocation, Refused> {
    prepare_tree_within(adapter, tree, choices, reads, scratch, &Limitsx::DEFAULT)
}

pub fn prepare_tree_within(
    adapter: &'static Adapter,
    tree: &Closure,
    choices: BTreeMap<&'static str, &str>,
    reads: Option<&Path>,
    scratch: &Path,
    limits: &Limitsx,
) -> Result<Invocation, Refused> {
    if !adapter.stages_a_tree() {
        return Err(Refused::Argument {
            name: "tree".into(),
            value: adapter.id.into(),
        });
    }
    let chosen = fixed_parts(adapter, &choices)?;
    for name in adapter.inputs {
        if tree.tree_get(name).is_none() {
            return Err(Refused::MissingInput(*name));
        }
    }
    let own = adapter.writes_its_own();
    if let Some((member, _)) = own
        && tree.tree_get(member).is_some()
    {
        return Err(Refused::Argument {
            name: "tree".into(),
            value: member.to_string(),
        });
    }
    let made = folders(adapter, chosen, scratch, reads)?;
    let refuse_tree = |e: crate::closure::Excess| Refused::Argument {
        name: "tree".into(),
        value: e.words(),
    };
    tree.stage_into(&made.input_dir, limits)
        .map_err(refuse_tree)?;
    if let Some((member, _)) = own
        && let Some(directory) = reads
    {
        let bytes = own_member(adapter, directory).map_err(|why| Refused::Argument {
            name: member.into(),
            value: why,
        })?;
        let mut mine = Closure::new();
        mine.add_at(member, bytes).map_err(refuse_tree)?;
        mine.stage_into(&made.input_dir, &Limitsx::DEFAULT)
            .map_err(refuse_tree)?;
    }
    let mut made = made;
    made.argv = argv_of(adapter, &made.input_dir, &made.chosen);
    Ok(made)
}

fn fixed_parts(
    adapter: &'static Adapter,
    choices: &BTreeMap<&'static str, &str>,
) -> Result<Vec<(&'static str, &'static str)>, Refused> {
    let own = adapter.writes_its_own().map(|(member, _)| member);
    let mut chosen: Vec<(&'static str, &'static str)> = Vec::new();
    for arg in adapter.arguments {
        match arg {
            Arg::Word(_) => {}
            Arg::Input(name) => {
                if !adapter.inputs.contains(name) && own != Some(*name) {
                    return Err(Refused::Argument {
                        name: "input".into(),
                        value: (*name).into(),
                    });
                }
            }
            Arg::Output(name) => {
                if !adapter.declares(name) {
                    return Err(Refused::Argument {
                        name: "output".into(),
                        value: (*name).into(),
                    });
                }
            }
            Arg::Choice { name, allowed } => {
                let given: &str = *choices.get(name).ok_or_else(|| Refused::Argument {
                    name: (*name).into(),
                    value: "(not given)".into(),
                })?;
                let word: &'static str = allowed
                    .iter()
                    .copied()
                    .find(|a| *a == given)
                    .ok_or_else(|| Refused::Argument {
                        name: (*name).into(),
                        value: given.into(),
                    })?;
                chosen.push((*name, word));
            }
        }
    }
    for name in choices.keys() {
        if !adapter.arguments.iter().any(
            |arg| matches!(arg, Arg::Choice { name: declared, .. } if declared == name),
        ) {
            return Err(Refused::Argument {
                name: "choice".into(),
                value: (*name).into(),
            });
        }
    }
    Ok(chosen)
}

fn make_private_directory(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    return fs::DirBuilder::new().mode(0o700).create(path);
    #[cfg(not(target_os = "linux"))]
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{}: {}", path.display(), crate::unsupported::REASON),
    ))
}

fn folders(
    adapter: &'static Adapter,
    chosen: Vec<(&'static str, &'static str)>,
    scratch: &Path,
    reads: Option<&Path>,
) -> Result<Invocation, Refused> {
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    let plain: String = adapter
        .id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let dir = scratch.join(format!("lince-tool-{}-{serial}-{plain}", std::process::id()));
    if let Err(e) = fs::create_dir_all(scratch) {
        return Err(scratch_refusal(scratch, &e));
    }
    if let Err(e) = make_private_directory(&dir) {
        return Err(scratch_refusal(&dir, &e));
    }
    let made = Invocation {
        adapter,
        version_probe: false,
        input_dir: dir.join("in"),
        output_dir: dir.join("out"),
        hold_dir: dir.join("hold"),
        dir,
        argv: Vec::new(),
        names: adapter.inputs.to_vec(),
        handles: Vec::new(),
        chosen,
        reads: reads.map(Path::to_path_buf),
        produces: None,
        provider: None,
        shim: None,
    };
    for folder in [&made.input_dir, &made.output_dir] {
        if let Err(e) = make_private_directory(folder) {
            return Err(scratch_refusal(folder, &e));
        }
    }
    Ok(made)
}

pub fn staged_input<'a>(adapter: &Adapter, role: &'a str) -> &'a str {
    match (adapter.program, role) {
        ("kicad-cli", "sheet") => "project.kicad_sch",
        ("kicad-cli", "board") => "project.kicad_pcb",
        ("kicad-cli", "project") => "project.kicad_pro",
        _ => role,
    }
}

fn argv_of(
    adapter: &'static Adapter,
    input_dir: &Path,
    chosen: &[(&'static str, &'static str)],
) -> Vec<OsString> {
    let mut argv: Vec<OsString> = Vec::with_capacity(adapter.arguments.len());
    for arg in adapter.arguments {
        match arg {
            Arg::Word(word) => argv.push(OsString::from(*word)),
            Arg::Input(name) => argv.push(input_dir.join(staged_input(adapter, name)).into_os_string()),
            Arg::Output(name) => argv.push(OsString::from(*name)),
            Arg::Choice { name, .. } => {
                let word = chosen
                    .iter()
                    .find(|(declared, _)| declared == name)
                    .map(|(_, word)| *word)
                    .unwrap_or_default();
                argv.push(OsString::from(word));
            }
        }
    }
    argv
}

fn own_member(adapter: &'static Adapter, directory: &Path) -> Result<Vec<u8>, String> {
    if adapter.id == cargo::BUILD.id || adapter.id == cargo::TEST.id
        || adapter.id == cargo::METADATA.id
    {
        return cargo::vendored_config(directory).map(String::into_bytes);
    }
    Err(format!("{} writes no member of its own", adapter.id))
}

pub fn isolation(
    enforcement: Option<&Enforcement>,
    requirement: Requirement,
) -> Result<(), Refused> {
    match (requirement, enforcement) {
        (Requirement::LabelTrusted, _) => Ok(()),
        (Requirement::Confined, None) => Err(Refused::NoIsolation(HOLDS.to_vec())),
        (Requirement::Confined, Some(held)) => match held.trust() {
            Trust::Confined
            | Trust::ConfinedExecutableStaging { .. }
            | Trust::ConfinedWithNetwork { .. } => Ok(()),
            Trust::Trusted { missing } => Err(Refused::NoIsolation(missing)),
        },
    }
}

#[cfg(target_os = "linux")]
pub fn preflight(adapter: &Adapter, launcher: &Launcher) -> Result<(), Refused> {
    if adapter.requirement == Requirement::Confined && launcher.cgroups().is_err() {
        return Err(Refused::NoIsolation(vec!["memory", "cpu", "processes"]));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn preflight(_: &Adapter, _: &Launcher) -> Result<(), Refused> {
    Err(Refused::NoIsolation(HOLDS.to_vec()))
}

pub fn preflight_invocation(inv: &Invocation, launcher: &Launcher) -> Result<(), Refused> {
    if let Some(what) = (inv.adapter.unsupported)(inv) {
        return Err(Refused::Unsupported {
            what,
            alternative: inv.adapter.note.to_string(),
        });
    }
    preflight(inv.adapter, launcher)
}

#[derive(Debug)]
pub struct Staged {
    adapter: &'static Adapter,
    items: Vec<Item>,
    discarded: Vec<String>,
}

#[derive(Debug)]
struct Item {
    name: String,
    hash: blake3::Hash,
    bytes: Vec<u8>,
}

impl Staged {
    pub fn collect(adapter: &'static Adapter, produced: &Path) -> Result<Staged, Refused> {
        let mut discarded = Vec::new();
        if let Ok(entries) = fs::read_dir(produced) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !adapter.declares(&name) {
                    let path = entry.path();
                    let removed = if entry.file_type().is_ok_and(|t| t.is_dir()) {
                        fs::remove_dir_all(&path)
                    } else {
                        fs::remove_file(&path)
                    };
                    let _ = removed;
                    discarded.push(name);
                }
            }
        }
        discarded.sort();
        let mut items = Vec::with_capacity(adapter.outputs.len());
        for name in adapter.outputs {
            if adapter.produces_a_directory() == Some(*name) {
                continue;
            }
            let path = produced.join(name);
            let meta = fs::symlink_metadata(&path).map_err(|e| Refused::MalformedOutput {
                name: (*name).into(),
                reason: format!("it was not produced: {e}"),
            })?;
            if !meta.is_file() {
                return Err(Refused::MalformedOutput {
                    name: (*name).into(),
                    reason: "it is not a regular file".into(),
                });
            }
            let cap = adapter.max_output_bytes.min(MAX_OUTPUT_BYTES);
            if meta.len() > cap {
                return Err(Refused::OversizedOutput {
                    name: (*name).into(),
                    len: meta.len(),
                });
            }
            let bytes = fs::read(&path).map_err(|e| Refused::MalformedOutput {
                name: (*name).into(),
                reason: format!("it could not be read: {e}"),
            })?;
            if bytes.len() as u64 > cap {
                return Err(Refused::OversizedOutput {
                    name: (*name).into(),
                    len: bytes.len() as u64,
                });
            }
            items.push(Item {
                name: (*name).into(),
                hash: blake3::hash(&bytes),
                bytes,
            });
        }
        Ok(Staged {
            adapter,
            items,
            discarded,
        })
    }

    pub fn names(&self) -> Vec<&str> {
        self.items.iter().map(|item| item.name.as_str()).collect()
    }

    pub fn discarded(&self) -> &[String] {
        &self.discarded
    }

    pub fn diagnostics(&self) -> Vec<String> {
        self.items
            .iter()
            .flat_map(|item| (self.adapter.diagnose)(&item.name, &item.bytes))
            .collect()
    }

    pub fn validate(&self) -> Result<(), Refused> {
        for item in &self.items {
            (self.adapter.validate)(&item.name, &item.bytes).map_err(|reason| {
                Refused::MalformedOutput {
                    name: item.name.clone(),
                    reason,
                }
            })?;
        }
        Ok(())
    }

    pub fn adopt_into(
        &self,
        hold: &Path,
        revoked: &dyn Fn() -> bool,
        store: &mut dyn Adopt,
    ) -> Result<Vec<Adopted>, Refused> {
        self.validate()?;
        if revoked() {
            return Err(Refused::Revoked);
        }
        let outcome = self.write_and_adopt(hold, revoked, store);
        let _ = fs::remove_dir_all(hold);
        outcome
    }

    fn write_and_adopt(
        &self,
        hold: &Path,
        revoked: &dyn Fn() -> bool,
        store: &mut dyn Adopt,
    ) -> Result<Vec<Adopted>, Refused> {
        if let Err(e) = fs::create_dir_all(hold) {
            return Err(Refused::MalformedOutput {
                name: "(all)".into(),
                reason: format!("{} could not be made: {e}", hold.display()),
            });
        }
        let mut outputs = Vec::with_capacity(self.items.len());
        for item in &self.items {
            let path = hold.join(&item.name);
            use std::io::Write;
            let failed = |e| Refused::MalformedOutput {
                name: item.name.clone(),
                reason: format!("it could not be held: {e}"),
            };
            let mut file = fs::File::create_new(&path).map_err(failed)?;
            for chunk in item.bytes.chunks(32 * 1024) {
                if revoked() {
                    return Err(Refused::Revoked);
                }
                file.write_all(chunk).map_err(failed)?;
            }
            outputs.push(Output {
                name: item.name.clone(),
                hash: *item.hash.as_bytes(),
                len: item.bytes.len() as u64,
            });
        }
        staging::adopt_unless(hold, &outputs, store, revoked)
            .map_err(|reason| Refused::MalformedOutput { name: "(all)".into(), reason })?
            .ok_or(Refused::Revoked)
    }
}

struct Holding {
    dir: PathBuf,
}

impl Adopt for Holding {
    fn adopt(&mut self, name: &str, _hash: &blake3::Hash, staged: &Path) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.dir)?;
        let to = self.dir.join(name);
        if fs::rename(staged, &to).is_err() {
            fs::copy(staged, &to)?;
            fs::remove_file(staged)?;
        }
        Ok(to)
    }
}

pub fn run(inv: Invocation, budget: &Budget, cancel: &Cancel, store: &mut dyn Adopt) -> Outcome2 {
    let adapter = inv.adapter;
    if cancel.is_cancelled() {
        return Outcome2::Cancelled;
    }
    let Some(provider) = inv.provider.clone() else {
        return Outcome2::Unavailable(format!(
            "no local installation of {} is selected for {}",
            adapter.program, adapter.id
        ));
    };
    let Provider { path: program, version, pins, .. } = provider;
    if !program.is_file() {
        return Outcome2::Unavailable(format!(
            "the selected {} is not present at {}",
            adapter.program,
            program.display()
        ));
    }
    match version.as_deref() {
        None => {
            return Outcome2::Refused(Refused::UnreviewedVersion(
                "no version reported; it has not been verified".into(),
            ));
        }
        Some(v) if !adapter.reviewed.contains(&v) => {
            return Outcome2::Refused(Refused::UnreviewedVersion(v.into()));
        }
        Some(_) => {}
    }
    if let Some(pins) = pins
        && let Err(why) = pins.verify(&program)
    {
        return Outcome2::Unavailable(why);
    }
    if inv.handles.len() > MAX_INPUTS {
        return Outcome2::Refused(Refused::TooManyInputs {
            limit: MAX_INPUTS,
            found: inv.handles.len(),
        });
    }
    if let Some((_, why)) = adapter.writes_its_own() {
        match inv.reads.as_deref() {
            None => return Outcome2::Unavailable(format!("{}: {why}", adapter.id)),
            Some(directory) if !directory.is_dir() => {
                return Outcome2::Unavailable(format!(
                    "{}: {} is not a directory on this host; {why}",
                    adapter.id,
                    directory.display()
                ));
            }
            Some(_) => {}
        }
    }
    if let Some(name) = adapter.produces_a_directory() {
        match inv.produces.as_deref() {
            None => {
                return Outcome2::Unavailable(format!(
                    "{}: this job writes the directory {name:?}, which is moved out of its \
                     staging folder when the tool completes and is never adopted by hash. Name \
                     the destination with `Invocation::produces_into`; it must be an absolute \
                     path that does not exist yet, because such a directory is written whole and \
                     merged into nothing",
                    adapter.id
                ));
            }
            Some(to) if !to.is_absolute() => {
                return Outcome2::Unavailable(format!(
                    "{}: the destination {} of {name:?} is not an absolute path",
                    adapter.id,
                    to.display()
                ));
            }
            Some(to) if to.exists() => {
                return Outcome2::Unavailable(format!(
                    "{}: {} already exists; {name:?} is written whole and merged into nothing, so \
                     remove it or name another destination",
                    adapter.id,
                    to.display()
                ));
            }
            Some(_) => {}
        }
    }
    let mut argv: Vec<String> = Vec::with_capacity(inv.argv.len());
    for word in &inv.argv {
        match word.to_str() {
            Some(word) => argv.push(word.to_string()),
            None => {
                return Outcome2::Refused(Refused::Argument {
                    name: "argv".into(),
                    value: word.to_string_lossy().into_owned(),
                });
            }
        }
    }
    let shim = match inv.shim.clone().map_or_else(std::env::current_exe, Ok) {
        Ok(shim) => shim,
        Err(e) => {
            return Outcome2::Unavailable(format!(
                "the confining shim is this program, whose own path could not be read: {e}"
            ));
        }
    };
    let launcher = Launcher::new(
        &shim,
        vec![OsString::from(TOOL_COMMAND)],
        inv.dir.join("workers"),
    )
    .with_shim(&shim);
    if let Err(refused) = preflight_invocation(&inv, &launcher) {
        return Outcome2::Unavailable(refused.words());
    }
    let icarus_files = if adapter.id == icarus::COMPILE.id
        || (adapter.id == icarus::SIMULATE.id && !inv.version_probe)
        || adapter.id == icarus::ELABORATE.id
    {
        match icarus::bind(adapter, &program, &inv.input_dir, &mut argv) {
            Ok(files) => files,
            Err(why) => return Outcome2::Unavailable(why),
        }
    } else {
        Vec::new()
    };
    let lease = match budget.reserve(&adapter.limits) {
        Ok(lease) => lease,
        Err(saturated) => return Outcome2::Unavailable(saturated.to_string()),
    };
    let mut inv = inv;
    let handles = std::mem::take(&mut inv.handles);
    let mut readable = readable_here(adapter);
    for path in loaded_readable(adapter, &program).into_iter().chain(icarus_files) {
        if !readable.contains(&path) {
            readable.push(path);
        }
    }
    if adapter.id == fpga::SYNTH.id
        && let Ok(binary) = fs::canonicalize(&program)
        && let Some(root) = binary.parent().and_then(Path::parent)
        && root.starts_with("/nix/store")
    {
        let data = root.join("share/yosys");
        if data.join("ice40/cells_sim.v").is_file()
            && fs::canonicalize(&data).is_ok_and(|p| p == data)
        {
            readable.push(data);
        }
    }
    readable.push(inv.input_dir.clone());
    if let Some(directory) = inv.reads.clone() {
        readable.push(directory);
    }
    let mut env: Vec<(String, String)> = environment(adapter)
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect();
    if (adapter.id == openroad::FLOW.id || adapter.id == openroad::TIMING.id
        || adapter.id == fpga::SYNTH.id)
        && let Some(tcl) = openroad::tcl_runtime(&readable)
    {
        env.push(("TCL_LIBRARY".into(), tcl.display().to_string()));
        readable.push(tcl);
    }
    if matches!(adapter.id, "yosys.synthesize" | "nextpnr.ice40")
        && let Some((root, scripts)) = fpga::python_runtime(&readable)
    {
        env.extend([
            ("PYTHONHOME".into(), root.display().to_string()),
            ("PYTHONNOUSERSITE".into(), "1".into()),
            ("PYTHONDONTWRITEBYTECODE".into(), "1".into()),
            ("PYTHONSAFEPATH".into(), "1".into()),
        ]);
        readable.push(scripts);
    }
    if (adapter.id == cargo::BUILD.id
        || adapter.id == cargo::TEST.id
        || adapter.id == cargo::METADATA.id
        || adapter.id == cargo::VENDOR.id)
        && let Some(own) = cargo::toolchain(&program)
    {
        for path in [&own.rustc, &own.lib] {
            if !readable.contains(path) {
                readable.push(path.clone());
            }
        }
        env.push(("RUSTC".to_string(), own.rustc.display().to_string()));
    }
    let request = ToolRequest {
        name: adapter.id.into(),
        job: Job::Tool(ToolJob {
            program: program.clone(),
            argv,
            work: PathBuf::from("/nonexistent/replaced-by-the-launcher"),
            stdout: adapter.stdout.into(),
            stderr: adapter.stderr.into(),
            env,
        }),
        inputs: handles,
        limits: adapter.limits,
        readable,
        requirement: adapter.requirement,
        staging_env: staging_environment(adapter)
            .iter()
            .map(|(name, folder)| ((*name).to_string(), (*folder).to_string()))
            .collect(),
        runs_what_it_writes: adapter.runs_what_it_writes(),
        needs_network: adapter.needs_network(),
        produces: adapter
            .produces_a_directory()
            .zip(inv.produces.clone())
            .map(|(name, to)| (name.to_string(), to)),
        outputs: adapter
            .outputs
            .iter()
            .filter(|name| {
                adapter.from_stdout != Some(**name)
                    && adapter.produces_a_directory() != Some(**name)
            })
            .map(|name| (*name).to_string())
            .collect(),
    };
    let mut holding = Holding {
        dir: inv.output_dir.clone(),
    };
    let report = if adapter.id == cargo::METADATA.id {
        launcher.run_tool_captured(request, lease, cancel, &mut holding, cargo::MAX_METADATA)
    } else {
        launcher.run_tool(request, lease, cancel, &mut holding)
    };
    interpret(&inv, version, report, cancel, store)
}

pub fn interpret(
    inv: &Invocation,
    version: Option<String>,
    report: ToolReport,
    cancel: &Cancel,
    store: &mut dyn Adopt,
) -> Outcome2 {
    let adapter = inv.adapter;
    if matches!(report.outcome, Outcome::Cancelled) {
        return Outcome2::Cancelled;
    }
    if let Err(Refused::NoIsolation(missing)) =
        isolation(report.enforcement.as_ref(), adapter.requirement)
    {
        return Outcome2::Unavailable(match &report.outcome {
            Outcome::Refused(why) => format!("{} was not run: {why}", adapter.id),
            Outcome::Failed(why) if report.enforcement.is_none() => {
                format!("{} was not run: {why}", adapter.id)
            }
            _ => format!(
                "{} requires every limit held; these are not: {}",
                adapter.id,
                missing.join(", ")
            ),
        });
    }
    let Some(enforcement) = report.enforcement.clone() else {
        return Outcome2::Failed("the worker never reported what the kernel held".into());
    };
    let mut lines = report.lines();
    lines.extend(declared_facts(inv));
    if let Some(name) = adapter.produces_a_directory()
        && let Some(to) = inv.produces.as_deref()
    {
        lines.push(format!(
            "the directory {name:?} this job produces was handed to {}",
            to.display()
        ));
    }
    let launcher_made: Vec<&str> = staging_environment(adapter)
        .iter()
        .map(|(_, folder)| *folder)
        .collect();
    for name in &report.staged {
        if !adapter.declares(name) && !launcher_made.contains(&name.as_str()) {
            lines.push(format!("discarded undeclared staged file {name:?}"));
        }
    }
    let ending = report.ending;
    let completed = |outputs, diagnostics| Outcome2::Completed {
        outputs,
        diagnostics,
        version: version.clone(),
        enforcement: enforcement.clone(),
        ending,
    };
    match report.outcome {
        Outcome::Stopped(limit) => Outcome2::Stopped(limit),
        Outcome::Cancelled => Outcome2::Cancelled,
        Outcome::Refused(why) if why.contains("could not be started") => Outcome2::Unavailable(why),
        Outcome::Refused(why) => Outcome2::Failed(why),
        Outcome::Failed(why) => Outcome2::Failed(why),
        Outcome::Completed(JobResult::Failed(why)) => Outcome2::Failed(why),
        Outcome::Completed(JobResult::Tool { status, .. }) => {
            lines.push(format!("{} exited {status}", adapter.program));
            if adapter
                .outputs
                .iter()
                .all(|name| adapter.produces_a_directory() == Some(*name))
            {
                lines.extend(captured(
                    "standard output",
                    &report.stdout,
                    report.stdout_truncated,
                ));
                lines.extend(captured(
                    "error output",
                    &report.stderr,
                    report.stderr_truncated,
                ));
            }
            if status != 0
                && (!adapter.exit_code_violations || (adapter.id == kicad::ERC.id && status != 5))
            {
                return Outcome2::Failed(format!(
                    "{} exited {status}, and this invocation does not signal its findings that \
                     way{}{}",
                    adapter.program,
                    last_words("error output", &report.stderr, report.stderr_truncated),
                    if matches!(adapter.id, "openroad.flow" | "opensta.timing" | "yosys.synthesize" | "nextpnr.ice40") {
                        last_words("standard output", &report.stdout, report.stdout_truncated)
                    } else {
                        String::new()
                    }
                ));
            }
            if inv.version_probe {
                if report.stdout_truncated || report.stderr_truncated {
                    return Outcome2::Failed(format!("{} version output was truncated", adapter.program));
                }
                return match version::check(
                    adapter.program,
                    version.as_deref().unwrap_or_default(),
                    &report.stdout,
                    &report.stderr,
                ) {
                    Ok(()) => completed(Vec::new(), lines),
                    Err(why) => Outcome2::Failed(why),
                };
            }
            if let Some(name) = adapter.from_stdout {
                if report.stdout_truncated {
                    let limit = if adapter.id == cargo::METADATA.id {
                        cargo::MAX_METADATA
                    } else {
                        MAX_CAPTURE
                    };
                    return Outcome2::Refused(Refused::MalformedOutput {
                        name: name.into(),
                        reason: format!(
                            "its captured standard output was cut ({} bytes retained, limit \
                             {limit} bytes), so it is not a complete report and is not read as one",
                            report.stdout.len()
                        ),
                    });
                }
                if let Err(e) = fs::write(inv.output_dir.join(name), &report.stdout) {
                    return Outcome2::Refused(Refused::MalformedOutput {
                        name: name.into(),
                        reason: format!("the captured standard output could not be held: {e}"),
                    });
                }
            }
            match adopt_validated(inv, &lines, status != 0, cancel, store) {
                Ok((outputs, diagnostics)) => completed(outputs, diagnostics),
                Err(refused) if status != 0 => Outcome2::Failed(format!(
                    "{} exited {status} and left no readable report: {}",
                    adapter.program,
                    refused.words()
                )),
                Err(refused) => Outcome2::Refused(refused),
            }
        }
        Outcome::Completed(other) => Outcome2::Failed(format!(
            "a tool run was answered with {}, which no foreign program can send",
            other.words()
        )),
    }
}

pub const CAPTURE_LINES: usize = 64;

pub const FAILURE_LINES: usize = 24;

fn last_words(stream: &str, bytes: &[u8], truncated: bool) -> String {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    if lines.is_empty() {
        return String::new();
    }
    let shown = &lines[lines.len().saturating_sub(FAILURE_LINES)..];
    format!(
        "; its {stream}{} ends:\n{}",
        if truncated {
            format!(" (cut at {MAX_CAPTURE} bytes)")
        } else {
            String::new()
        },
        shown.join("\n")
    )
}

fn captured(what: &str, bytes: &[u8], truncated: bool) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    if bytes.is_empty() {
        return lines;
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            let all = text.lines().count();
            lines.extend(
                text.lines()
                    .take(CAPTURE_LINES)
                    .map(|line| format!("{what}: {line}")),
            );
            if all > CAPTURE_LINES {
                lines.push(format!(
                    "{what}: {} further line(s) are not shown",
                    all - CAPTURE_LINES
                ));
            }
        }
        Err(e) => lines.push(format!("{what}: {} bytes of unreadable text: {e}", bytes.len())),
    }
    if truncated {
        lines.push(format!(
            "{what} was cut at {MAX_CAPTURE} bytes: what is above is not all of it"
        ));
    }
    lines
}

fn adopt_validated(
    inv: &Invocation,
    lines: &[String],
    violation_exit: bool,
    cancel: &Cancel,
    store: &mut dyn Adopt,
) -> Result<(Vec<Adopted>, Vec<String>), Refused> {
    let staged = Staged::collect(inv.adapter, &inv.output_dir)?;
    staged.validate()?;
    let findings = staged.diagnostics();
    if inv.adapter.id == kicad::ERC.id && violation_exit && findings.is_empty() {
        return Err(Refused::MalformedOutput {
            name: "erc.json".into(),
            reason: "KiCad signalled violations but its report lists none".into(),
        });
    }
    let revoked = || cancel.is_cancelled();
    let outputs = staged.adopt_into(&inv.hold_dir, &revoked, store)?;
    let mut diagnostics = lines.to_vec();
    diagnostics.extend(findings);
    for name in staged.discarded() {
        diagnostics.push(format!("discarded undeclared staged file {name:?}"));
    }
    Ok((outputs, diagnostics))
}

pub fn text(name: &str, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Err(format!("{name} is empty"));
    }
    let text = std::str::from_utf8(bytes).map_err(|e| format!("{name} is not UTF-8: {e}"))?;
    if text.contains('\0') {
        return Err(format!("{name} holds a NUL byte"));
    }
    if text.lines().any(|line| line.len() > 64 * 1024) {
        return Err(format!("{name} holds a line past 64 KiB"));
    }
    Ok(())
}

pub fn nothing(name: &str, _bytes: &[u8]) -> Result<(), String> {
    Err(format!("{name} is not a declared output of this adapter"))
}

pub fn no_diagnostics(_name: &str, _bytes: &[u8]) -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registered_adapter_declares_a_closed_contract() {
        for a in adapters() {
            assert!(!a.id.is_empty() && !a.program.is_empty(), "{}", a.id);
            assert!(!a.reviewed.is_empty(), "{} names no reviewed version", a.id);
            assert_eq!(
                a.requirement,
                Requirement::Confined,
                "{} must have no degraded mode",
                a.id
            );
            assert!(a.max_output_bytes <= MAX_OUTPUT_BYTES, "{}", a.id);
            for arg in a.arguments {
                match arg {
                    Arg::Input(name) => assert!(
                        a.inputs.contains(name)
                            || a.writes_its_own().map(|(member, _)| member) == Some(*name),
                        "{}: {name}",
                        a.id
                    ),
                    Arg::Output(name) => assert!(a.declares(name), "{}: {name}", a.id),
                    Arg::Choice { allowed, .. } => assert!(!allowed.is_empty(), "{}", a.id),
                    Arg::Word(word) => assert!(!word.is_empty(), "{}", a.id),
                }
            }
            for name in a.outputs {
                assert!(staging::plain_name(name), "{}: {name}", a.id);
                assert!(
                    *name != a.stdout && *name != a.stderr,
                    "{}: a declared output may not be a capture file",
                    a.id
                );
            }
            if let Some(name) = a.from_stdout {
                assert!(a.declares(name), "{}: {name}", a.id);
            }
            assert_eq!((a.stdout, a.stderr), (STDOUT, STDERR), "{}", a.id);
            let readable = declared_readable(a);
            assert!(!readable.is_empty(), "{}", a.id);
            for path in &readable {
                assert!(path.starts_with('/'), "{}: {path}", a.id);
                assert!(
                    !path.contains('*') && !path.contains('?') && *path != "/",
                    "{}: {path} is a wildcard, not a reviewed path",
                    a.id
                );
            }
            assert_eq!(adapter(a.id).map(|found| found.id), Some(a.id));
        }
        assert!(adapter("kicad.sch.anything").is_none());
        for id in STAGES_A_TREE
            .iter()
            .chain(RUNS_WHAT_IT_WRITES.iter())
            .chain(NEEDS_NETWORK.iter())
            .chain(PRODUCES_A_DIRECTORY.iter().map(|(id, _)| id))
        {
            assert!(adapter(id).is_some(), "{id}");
        }
        for id in NEEDS_NETWORK {
            assert!(
                !RUNS_WHAT_IT_WRITES.contains(&id),
                "{id} may not hold both grants"
            );
        }
        for (id, name) in PRODUCES_A_DIRECTORY {
            let a = adapter(id).unwrap_or_else(|| panic!("{id}"));
            assert!(a.declares(name), "{id}: {name}");
            assert_eq!(a.outputs.len(), 1, "{id}");
            assert_eq!(a.outputs[0], name, "{id}");
            assert_eq!(a.produces_a_directory(), Some(name));
        }
        for (id, member, why) in WRITES_ITS_OWN {
            let a = adapter(id).unwrap_or_else(|| panic!("{id}"));
            assert!(a.stages_a_tree(), "{id} writes a member of a tree it is not given");
            assert!(!member.is_empty() && !why.is_empty(), "{id}");
            assert!(
                !a.inputs.contains(&member),
                "{id}: a caller does not supply the member the adapter writes"
            );
        }
    }

    #[test]
    fn a_capture_is_shown_bounded_and_a_cut_one_says_it_was_cut() {
        assert!(captured("standard output", b"", false).is_empty());
        let said = captured("standard output", b"v(sense) = 2.5\n", false);
        assert_eq!(said, ["standard output: v(sense) = 2.5"]);
        let many: String = (0..CAPTURE_LINES + 5).map(|i| format!("line {i}\n")).collect();
        let tail = last_words("standard output", many.as_bytes(), true);
        assert!(tail.contains("standard output (cut at"));
        assert!(tail.contains(&format!("line {}", CAPTURE_LINES + 4)));
        assert_eq!(tail.lines().count(), 1 + FAILURE_LINES.min(CAPTURE_LINES + 5));
        assert_eq!(last_words("error output", b"", false), "");
        let shown = captured("error output", many.as_bytes(), true);
        assert_eq!(shown.len(), CAPTURE_LINES + 2, "the lines, a count, a cut");
        assert!(shown[CAPTURE_LINES].contains("5 further line(s)"));
        assert!(
            shown[CAPTURE_LINES + 1].contains("was cut at"),
            "a cut capture says so: {:?}",
            shown[CAPTURE_LINES + 1]
        );
    }

    #[test]
    fn a_missing_hold_is_an_unavailable_job_and_never_a_degraded_run() {
        use crate::limits::Hold;
        let held = |hold: Hold| Enforcement {
            memory: hold.clone(),
            cpu: hold.clone(),
            processes: hold.clone(),
            files: hold.clone(),
            system_calls: hold.clone(),
            network: hold,
            staging: crate::limits::Staging::NoExecute,
            interfaces: crate::limits::Interfaces::None,
        };
        let all = held(Hold::Kernel("k".into()));
        assert_eq!(isolation(Some(&all), Requirement::Confined), Ok(()));
        let mut fetch = held(Hold::Kernel("k".into()));
        fetch.network = Hold::Missing("no namespace was made for it".into());
        fetch.interfaces = crate::limits::Interfaces::Declared {
            declared_by: cargo::VENDOR.id.into(),
        };
        assert_eq!(isolation(Some(&fetch), Requirement::Confined), Ok(()));
        fetch.memory = Hold::Missing("no cgroup".into());
        assert_eq!(
            isolation(Some(&fetch), Requirement::Confined),
            Err(Refused::NoIsolation(vec!["memory"]))
        );
        let mut declared = held(Hold::Kernel("k".into()));
        declared.staging = crate::limits::Staging::Executable {
            declared_by: cargo::BUILD.id.into(),
        };
        assert_eq!(isolation(Some(&declared), Requirement::Confined), Ok(()));
        declared.network = Hold::Missing("no namespace".into());
        assert_eq!(
            isolation(Some(&declared), Requirement::Confined),
            Err(Refused::NoIsolation(vec!["network"]))
        );
        let mut some = all;
        some.system_calls = Hold::Missing("no seccomp".into());
        assert_eq!(
            isolation(Some(&some), Requirement::Confined),
            Err(Refused::NoIsolation(vec!["system calls"]))
        );
        assert_eq!(
            isolation(None, Requirement::Confined),
            Err(Refused::NoIsolation(HOLDS.to_vec()))
        );
        assert_eq!(isolation(None, Requirement::LabelTrusted), Ok(()));
    }
}
