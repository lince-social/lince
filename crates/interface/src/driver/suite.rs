//! `lince-interface drive`: cases run one after another, each in a process of its own on a temporary
//! data directory and Cell made for it.
//!
//! **Isolation.** The command's data directory is always a new directory under the system's
//! temporary directory (`lince-drive-<pid>-<time>`), whatever `--data` or `LINCE_INTERFACE_DATA` say: a
//! case never opens the user's Lince data, nor the development directory. The command itself
//! opens no Cell; it starts this program again for each case (`--one DIR`, refused unless DIR is
//! inside such a directory) with HOME and the XDG folders in that directory's `home/` (shared by
//! the run's cases), which fills its Cell with what the case's `record` lines ask for,
//! runs the window on the null host (no GPU) or the headless host (`--host headless`: pictures
//! read back) and writes `result.json` there. The directories are removed when every case passed
//! (kept with `--keep`, and when a case failed: its crops and pictures are in `report/`).
//!
//! **The suite** (`--suite all|protein|edit|input`): the bundled interface cases, the mandatory
//! Protein case first in every selection, after the requirements of `Lince.lingua` were tied to
//! their cases ([`super::requirements`]); any other word selects the bundled cases with that tag
//! (`components`, `showoff`, `stress`, `resources`).
//!
//! **Waits that cannot succeed end early** (`super::run`'s doc): a case's `patience` (5 s by
//! default) without any change in the program, or a control that scrolling leaves off the output,
//! ends a wait at once with the reason it would have given at its timeout. `--patient` turns that
//! off for every case of the run: each wait polls its whole timeout.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::json;

use super::case::{self, Case};
use super::requirements;
use crate::config::{Config, FixtureOptions, WindowOptions};

/// The host a case's Stage runs on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DriveHost {
    /// No GPU: frames complete as they are composed. Every wait and expectation but `painted`.
    #[default]
    Null,
    /// The GPU's headless output: pictures are read back (`painted`, `snapshot`).
    Headless,
}

impl DriveHost {
    fn word(self) -> &'static str {
        match self {
            DriveHost::Null => "null",
            DriveHost::Headless => "headless",
        }
    }
}

/// `lince-interface drive`'s options.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Case files, run in the order given (after the suite's, when one is selected).
    pub cases: Vec<PathBuf>,
    /// A selection of the bundled cases.
    pub suite: Option<String>,
    pub host: DriveHost,
    /// Write the report here as JSON.
    pub report: Option<PathBuf>,
    /// Keep the temporary directories.
    pub keep: bool,
    /// Name the selected cases and what they cover, and run nothing.
    pub list: bool,
    /// Seconds one case's process may take.
    pub limit: u64,
    /// This process runs one case, in this directory the command made for it.
    pub one: Option<PathBuf>,
    /// The command's own temporary directory (made up when the options are read).
    pub root: PathBuf,
    /// The run ends when this file appears (the Laboratory's "Stop"): the case that runs is
    /// stopped, the cases after it are not started, and the report says so.
    pub stop: Option<PathBuf>,
    /// `--pictures DIR`: a case's `snapshot "name"` goes to `DIR/<case>/name.png` instead of its
    /// temporary `report/` (which is removed when it passes); `{case}` in DIR stands for the
    /// case's name, and then no `<case>` is added (`DIR=new/{case}/before`). Absolute once read.
    pub pictures: Option<PathBuf>,
    /// `--patient`: every wait of every case polls its whole timeout (as `patience 0`).
    pub patient: bool,
}

/// The prefix of every directory the command makes.
const PREFIX: &str = "lince-drive-";

fn fresh_root() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("{PREFIX}{}-{nanos}", std::process::id()))
}

/// Whether `dir` is inside a directory the command made: under the system's temporary directory,
/// below a `lince-drive-…` directory.
fn made_here(dir: &Path) -> bool {
    dir.is_absolute()
        && dir.strip_prefix(std::env::temp_dir()).is_ok_and(|rest| {
            rest.components().count() >= 2
                && rest
                    .components()
                    .next()
                    .is_some_and(|c| c.as_os_str().to_string_lossy().starts_with(PREFIX))
                && !rest
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
        })
}

impl Options {
    /// The data directory of this process: the case's own, or the command's new one.
    pub fn data_dir(&self) -> PathBuf {
        self.one.clone().unwrap_or_else(|| self.root.clone())
    }

    /// Whether the run was asked to stop (`--stop FILE`, and the file is there).
    fn stopped(&self) -> bool {
        self.stop.as_deref().is_some_and(Path::exists)
    }
}

/// Reads the options after `drive`.
pub fn parse_options(args: &mut impl Iterator<Item = String>) -> Result<Options, String> {
    let mut o = Options {
        cases: Vec::new(),
        suite: None,
        host: DriveHost::Null,
        report: None,
        keep: false,
        list: false,
        limit: 300,
        one: None,
        root: fresh_root(),
        stop: None,
        pictures: None,
        patient: false,
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--suite" => o.suite = Some(args.next().ok_or("--suite needs all, protein, edit, input or a tag")?),
            "--host" => {
                o.host = match args.next().as_deref() {
                    Some("null") => DriveHost::Null,
                    Some("headless") => DriveHost::Headless,
                    _ => return Err("drive: --host needs null or headless (a case never runs in a window or on the displays)".into()),
                }
            }
            "--report" => o.report = Some(PathBuf::from(args.next().ok_or("--report needs a file")?)),
            "--stop" => o.stop = Some(PathBuf::from(args.next().ok_or("--stop needs a file")?)),
            "--pictures" => {
                let dir = PathBuf::from(args.next().ok_or("--pictures needs a directory")?);
                o.pictures = Some(std::path::absolute(&dir).map_err(|e| format!("--pictures {}: {e}", dir.display()))?);
            }
            "--keep" => o.keep = true,
            "--list" => o.list = true,
            "--patient" => o.patient = true,
            "--limit" => o.limit = args.next().and_then(|v| v.parse().ok()).filter(|s| (1..=86_400).contains(s)).ok_or("--limit needs seconds")?,
            "--one" => {
                let dir = PathBuf::from(args.next().ok_or("--one needs the case's directory")?);
                if !made_here(&dir) {
                    return Err(format!("drive: {} is not a directory the driver made: a case runs only in its own temporary directory", dir.display()));
                }
                o.one = Some(dir);
            }
            other if other.starts_with("--") => return Err(format!("drive: unknown option {other}")),
            file => o.cases.push(PathBuf::from(file)),
        }
    }
    if o.cases.is_empty() && o.suite.is_none() {
        return Err("drive needs a case file or --suite".into());
    }
    if o.one.is_some() && (o.cases.len() != 1 || o.suite.is_some()) {
        return Err("drive --one runs exactly one case file".into());
    }
    Ok(o)
}

/// The cases that come with the program.
pub const BUNDLED: &[(&str, &str)] = &[
    (
        "protein-filter.case",
        include_str!("../../cases/protein-filter.case"),
    ),
    (
        "edit-panel.case",
        include_str!("../../cases/edit-panel.case"),
    ),
    (
        "edit-panel-narrow.case",
        include_str!("../../cases/edit-panel-narrow.case"),
    ),
    (
        "design-local.case",
        include_str!("../../cases/design-local.case"),
    ),
    (
        "design-reopen.case",
        include_str!("../../cases/design-reopen.case"),
    ),
    (
        "design-selection.case",
        include_str!("../../cases/design-selection.case"),
    ),
    (
        "design-isolation.case",
        include_str!("../../cases/design-isolation.case"),
    ),
    (
        "design-title-359.case",
        include_str!("../../cases/design-title-359.case"),
    ),
    (
        "design-title-360.case",
        include_str!("../../cases/design-title-360.case"),
    ),
    (
        "design-lamps.case",
        include_str!("../../cases/design-lamps.case"),
    ),
    (
        "design-lamps-reopen.case",
        include_str!("../../cases/design-lamps-reopen.case"),
    ),
    (
        "design-garden.case",
        include_str!("../../cases/design-garden.case"),
    ),
    (
        "design-search.case",
        include_str!("../../cases/design-search.case"),
    ),
    (
        "design-operation.case",
        include_str!("../../cases/design-operation.case"),
    ),
    (
        "design-labels.case",
        include_str!("../../cases/design-labels.case"),
    ),
    (
        "design-heat.case",
        include_str!("../../cases/design-heat.case"),
    ),
    ("map.case", include_str!("../../cases/map.case")),
    ("map-idle.case", include_str!("../../cases/map-idle.case")),
    ("health.case", include_str!("../../cases/health.case")),
    ("transfers.case", include_str!("../../cases/transfers.case")),
    (
        "transfers-reopen.case",
        include_str!("../../cases/transfers-reopen.case"),
    ),
    (
        "protein-lifecycle.case",
        include_str!("../../cases/protein-lifecycle.case"),
    ),
    (
        "components.case",
        include_str!("../../cases/components.case"),
    ),
    ("showoff.case", include_str!("../../cases/showoff.case")),
    ("stress.case", include_str!("../../cases/stress.case")),
    ("resources.case", include_str!("../../cases/resources.case")),
    ("geist.case", include_str!("../../cases/geist.case")),
    (
        "geist-binding.case",
        include_str!("../../cases/geist-binding.case"),
    ),
    (
        "geist-controls.case",
        include_str!("../../cases/geist-controls.case"),
    ),
    (
        "geist-models.case",
        include_str!("../../cases/geist-models.case"),
    ),
    (
        "geist-joint.case",
        include_str!("../../cases/geist-joint.case"),
    ),
    (
        "fiote-request.case",
        include_str!("../../cases/fiote-request.case"),
    ),
    (
        "fiote-frame.case",
        include_str!("../../cases/fiote-frame.case"),
    ),
    (
        "fiote-settings.case",
        include_str!("../../cases/fiote-settings.case"),
    ),
    (
        "fiote-quiet.case",
        include_str!("../../cases/fiote-quiet.case"),
    ),
    (
        "fiote-history.case",
        include_str!("../../cases/fiote-history.case"),
    ),
    (
        "fiote-steps.case",
        include_str!("../../cases/fiote-steps.case"),
    ),
    (
        "fiote-steps-reopen.case",
        include_str!("../../cases/fiote-steps-reopen.case"),
    ),
    (
        "fiote-back.case",
        include_str!("../../cases/fiote-back.case"),
    ),
    (
        "fiote-keys.case",
        include_str!("../../cases/fiote-keys.case"),
    ),
    (
        "fiote-sand.case",
        include_str!("../../cases/fiote-sand.case"),
    ),
];

/// The selections whose cases are the interface suite, tied to the requirements.
const INTERFACE: [&str; 6] = ["all", "protein", "edit", "input", "transfers", "maps"];

fn bundled() -> Result<Vec<Case>, String> {
    BUNDLED
        .iter()
        .map(|(name, source)| case::parse(&format!("cases/{name}"), source))
        .collect()
}

/// The bundled cases a selection names, in the order they run, and each one's requirements.
/// - An interface selection: the mandatory Protein case first, then the interface cases with the
///   selection's tag (`all`: every one); the requirements are tied over the whole interface
///   suite, so a selection cannot hide a requirement without its case.
/// - Any other word: the bundled cases with that tag.
pub fn select(
    all: &[Case],
    selection: &str,
) -> Result<
    (
        Vec<Case>,
        std::collections::BTreeMap<String, Vec<serde_json::Value>>,
    ),
    String,
> {
    let tagged = |c: &Case, tag: &str| c.tags.iter().any(|t| t == tag);
    if !INTERFACE.contains(&selection) {
        let chosen: Vec<Case> = all
            .iter()
            .filter(|c| tagged(c, selection))
            .cloned()
            .collect();
        return if chosen.is_empty() {
            Err(format!("no bundled case is tagged {selection}"))
        } else {
            Ok((chosen, Default::default()))
        };
    }
    let mandatory = all
        .iter()
        .find(|c| c.name == requirements::MANDATORY)
        .ok_or("The mandatory Protein Add filter case must run first")?;
    let mut interface: Vec<Case> = vec![mandatory.clone()];
    interface.extend(
        all.iter()
            .filter(|c| tagged(c, "interface") && c.name != requirements::MANDATORY)
            .cloned(),
    );
    let rules = requirements::tie(&requirements::declared()?, &interface)?;
    let chosen: Vec<Case> = interface
        .into_iter()
        .filter(|c| c.name == requirements::MANDATORY || selection == "all" || tagged(c, selection))
        .collect();
    Ok((chosen, rules))
}

/// The Records a case asks for, made in its Cell before the program starts; with the fixture
/// scene the window opens on.
fn prepare(config: &Config, case: &Case) -> Result<(), String> {
    if !case.folders.is_empty() {
        // Only in the run's scratch HOME (set by `spawn`), never the user's.
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let home = home
            .filter(|h| made_here(&h.join("x")))
            .ok_or("a case's folders are made only in the driver's scratch HOME")?;
        for folder in &case.folders {
            let dir = home.join(folder);
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
    }
    let backend = crate::backend::Backend::open(&config.cell_dir(), config.backend_threads)
        .map_err(|e| format!("cannot open the case's Cell: {e}"))?;
    let made = (|| -> Result<(), String> {
        crate::fixtures::generate(
            &backend,
            &config.scene_dir(),
            &FixtureOptions {
                records: 0,
                links: 0,
                daily_records: 0,
                ..FixtureOptions::default()
            },
        )
        .map_err(|e| format!("the case's scene: {e}"))?;
        for record in &case.records {
            let kind: nucleus::RecordKind = serde_json::from_value(json!(record.kind))
                .map_err(|_| format!("{}: {} is not a kind of Record", case.path, record.kind))?;
            let action = engine::actions::Action::CreateRecord {
                slug: record.slug.clone(),
                kind,
                head: record.title.clone(),
                body: record.body.clone(),
                quantity: record.quantity,
            };
            backend
                .block_on(backend.cell().engine.act(action, None))
                .map_err(|e| {
                    format!(
                        "{}: the Record “{}” was not made: {e}",
                        case.path, record.title
                    )
                })?;
        }
        for karma in &case.karma {
            let (action, what) = karma_action(karma)?;
            backend
                .block_on(backend.cell().engine.act(action, None))
                .map_err(|e| format!("{}: {what} was not made: {e}", case.path))?;
        }
        Ok(())
    })();
    backend.shutdown();
    made
}

/// The engine's save of a case's rule or frequency, as the Karma and Frequency Castles' own saves
/// make it; with what it is, for a refusal.
fn karma_action(karma: &case::KarmaFixture) -> Result<(engine::actions::Action, String), String> {
    use engine::actions::Action;
    use nucleus::karma::rule_field::{RuleFieldInput, RuleIdentity};
    Ok(match karma {
        case::KarmaFixture::Rule { slug, name, fields } => (
            Action::SaveKarmaRule {
                identity: Some(RuleIdentity {
                    name: name.clone(),
                    slug: slug.clone(),
                }),
                rule: None,
                expected_revision: None,
                fields: fields.clone().map(|source| RuleFieldInput::Text { source }),
                request_id: nucleus::new_uid("op"),
            },
            format!("the rule “{name}”"),
        ),
        case::KarmaFixture::Frequency {
            slug,
            name,
            cadence,
        } => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64);
            let mut draft = lince_life::frequency::new_draft(now);
            draft["fields"][0] = json!(slug);
            draft["fields"][1] = json!(name);
            draft["fields"][2] = json!(cadence);
            let draft: lince_presentation_models::frequency::Draft = serde_json::from_value(draft)
                .map_err(|e| format!("the frequency “{name}”: {e}"))?;
            let frequency = draft
                .definition()
                .map_err(|e| format!("the frequency “{name}”: {e}"))?;
            (
                Action::SaveKarmaFrequency {
                    request_id: nucleus::new_uid("frequency-edit"),
                    frequency_uid: None,
                    expected_handle_revision: None,
                    frequency,
                    restart: true,
                },
                format!("the frequency “{name}”"),
            )
        }
    })
}

/// For `drive --one` on a case with `data "…"`: the Cell in that folder of HOME, the one
/// [`data_config`] gives. The process sets its data directory override from its configuration
/// before the case runs, and a Cell opened later must use the same directory.
pub fn data_cell(o: &Options) -> Option<PathBuf> {
    o.one.as_ref()?;
    let case = case::read(o.cases.first()?).ok()?;
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    Some(home.join(case.data?).join("cell"))
}

/// The configuration the case's program runs on: its own directory's, or for `data "…"` that
/// folder of the run's scratch HOME, whose Cell and saved scene a later case reopens.
fn data_config(config: &Config, case: &Case) -> Result<Config, String> {
    let Some(folder) = &case.data else {
        return Ok(config.clone());
    };
    // Only in the run's scratch HOME (set by `spawn`), never the user's.
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let home = home
        .filter(|h| made_here(&h.join("x")))
        .ok_or("a case's data folder is only in the driver's scratch HOME")?;
    let dir = home.join(folder);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(Config {
        data_dir: dir,
        cell: None,
        ..config.clone()
    })
}

/// One case in this process, on its own directory: its record, written as `result.json` too.
fn one(config: &Config, o: &Options) -> Result<(serde_json::Value, bool), String> {
    let file = o
        .cases
        .first()
        .ok_or("drive --one runs exactly one case file")?;
    let mut case = case::read(file)?;
    if o.patient {
        case.patience = 0.0;
    }
    let program = data_config(config, &case)?;
    prepare(&program, &case)?;
    let picture = o.host == DriveHost::Headless;
    let out_dir = o.pictures.as_deref().map_or_else(
        || config.data_dir.join("report"),
        |dir| pictures_dir(dir, &case.name),
    );
    let drive = super::Drive {
        case: case.clone(),
        picture,
        out_dir,
        journal: Some(config.data_dir.join(JOURNAL)),
        limit: Some(case_limit(o.limit)),
    };
    let options = WindowOptions {
        #[cfg(feature = "measure")]
        script: false,
        priorities: false,
        access: false,
        width: case.size[0],
        height: case.size[1],
        drive: Some(drive),
        ..WindowOptions::default()
    };
    let ran = crate::window::run(&program, &options);
    let result = match ran {
        Ok(mut record) => record.get_mut("drive").map(serde_json::Value::take).filter(|d| !d.is_null()).unwrap_or_else(|| json!({ "case": case.name, "file": case.path, "passed": false, "failure": { "file": case.path, "reason": "the window run gave no record of the case" } })),
        Err(e) => json!({ "case": case.name, "file": case.path, "passed": false, "failure": { "file": case.path, "reason": format!("the program did not run: {e}") } }),
    };
    let passed = result
        .get("passed")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    std::fs::write(config.data_dir.join("result.json"), format!("{result:#}"))
        .map_err(|e| format!("cannot write the case's result: {e}"))?;
    Ok((result, passed))
}

/// The file in a case's directory where its run writes each failure as it happens, a JSON line.
const JOURNAL: &str = "journal.jsonl";

/// The time a case's steps may take, of the `limit` seconds its process may: what the program's
/// start and end need is left over, so the case records that it ran out of time (and every
/// failure before) before its process is stopped.
fn case_limit(limit: u64) -> Duration {
    Duration::from_secs(limit.saturating_sub(20).max(10))
}

/// The record of a case whose process left none (it crashed, or was stopped at its limit): the
/// failures its journal holds, then `reason`, marked as coming after the first of them when
/// there was one.
fn without_result(name: &str, file: &Path, journal: &str, reason: String) -> serde_json::Value {
    let mut failures: Vec<serde_json::Value> = journal
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let first_line = failures.first().and_then(|f| f.get("line").cloned());
    let mut last = json!({ "step": serde_json::Value::Null, "reason": reason, "after_failure": first_line.is_some() });
    if let Some(line) = &first_line {
        last["first_failure_line"] = line.clone();
    }
    failures.push(last);
    let first = failures.first().cloned().unwrap_or_default();
    json!({
        "case": name,
        "file": file,
        "passed": false,
        "failed_steps": failures.len(),
        "failure": { "file": file, "line": first.get("line"), "step": first.get("step"), "reason": first.get("reason") },
        "failures": failures,
    })
}

/// Where a case's pictures go under `--pictures DIR`: `{case}` in DIR replaced by its name, else
/// `DIR/<name>`.
fn pictures_dir(dir: &Path, case: &str) -> PathBuf {
    let text = dir.to_string_lossy();
    if text.contains("{case}") {
        PathBuf::from(text.replace("{case}", case))
    } else {
        dir.join(case)
    }
}

/// The scratch profile every case of a run shares: HOME and the XDG folders inside the command's
/// own directory, so a case's file picker, settings and caches never reach the user's, and a
/// folder one case saves is there for the next case to open (a reopen in a new process).
fn profile(root: &Path) -> Vec<(&'static str, PathBuf)> {
    let home = root.join("home");
    let vars = vec![
        ("XDG_CONFIG_HOME", home.join(".config")),
        ("XDG_DATA_HOME", home.join(".local/share")),
        ("XDG_STATE_HOME", home.join(".local/state")),
        ("XDG_CACHE_HOME", home.join(".cache")),
        ("XDG_DOCUMENTS_DIR", home.join("Documents")),
    ];
    for (_, dir) in &vars {
        let _ = std::fs::create_dir_all(dir);
    }
    std::iter::once(("HOME", home)).chain(vars).collect()
}

/// Starts this program again for one case and waits for it, at most `limit`: the case's record.
fn spawn(file: &Path, dir: &Path, name: &str, o: &Options) -> serde_json::Value {
    let failed = |reason: String| json!({ "case": name, "file": file, "passed": false, "failure": { "file": file, "reason": reason } });
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return failed(format!("cannot find this program to start the case: {e}")),
    };
    let mut command = std::process::Command::new(exe);
    command
        .arg("drive")
        .arg("--one")
        .arg(dir)
        .arg("--host")
        .arg(o.host.word());
    if let Some(pictures) = &o.pictures {
        command.arg("--pictures").arg(pictures);
    }
    if o.patient {
        command.arg("--patient");
    }
    command.arg("--limit").arg(o.limit.to_string());
    command.arg(file).stdout(std::process::Stdio::null());
    for (name, value) in profile(&o.root) {
        command.env(name, value);
    }
    lince_stage::gpu::driver_env::remove_from(&mut command);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return failed(format!("the case's process did not start: {e}")),
    };
    let deadline = Instant::now() + Duration::from_secs(o.limit);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if o.stopped() => {
                let _ = child.kill();
                let _ = child.wait();
                return failed("the run was stopped".into());
            }
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return failed(format!("the case's process could not be waited for: {e}")),
        }
    };
    let result = std::fs::read_to_string(dir.join("result.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let journal = std::fs::read_to_string(dir.join(JOURNAL)).unwrap_or_default();
    match (result, status) {
        (Some(result), _) => result,
        (None, None) => without_result(
            name,
            file,
            &journal,
            format!("the case took longer than {} s and was stopped", o.limit),
        ),
        (None, Some(status)) => without_result(
            name,
            file,
            &journal,
            format!("the case's process ended without a result ({status})"),
        ),
    }
}

/// `lince-interface drive`: the report, and whether every case passed.
pub fn command(config: &Config, o: &Options) -> Result<(serde_json::Value, bool), String> {
    if o.one.is_some() {
        return one(config, o);
    }
    let root = &config.data_dir;
    if !made_here(&root.join("case")) {
        return Err(format!(
            "{} is not a directory the driver made",
            root.display()
        ));
    }
    let mut cases: Vec<(PathBuf, Case)> = Vec::new();
    let mut rules = std::collections::BTreeMap::new();
    if let Some(selections) = &o.suite {
        let all = bundled()?;
        let mut chosen: Vec<Case> = Vec::new();
        for selection in selections
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let (picked, tied) = select(&all, selection)?;
            rules.extend(tied);
            for case in picked {
                if !chosen.iter().any(|c| c.name == case.name) {
                    chosen.push(case);
                }
            }
        }
        let dir = root.join("cases");
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for case in chosen {
            let name = Path::new(&case.path)
                .file_name()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(format!("{}.case", case.name)));
            let source = BUNDLED
                .iter()
                .find(|(n, _)| Path::new(n) == name)
                .map(|(_, s)| *s)
                .ok_or_else(|| format!("{} is not a bundled case", case.path))?;
            let file = dir.join(&name);
            std::fs::write(&file, source).map_err(|e| format!("{}: {e}", file.display()))?;
            cases.push((file, case));
        }
    }
    for file in &o.cases {
        let file = std::path::absolute(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let case = case::read(&file)?;
        cases.push((file, case));
    }
    if o.list {
        let listed: Vec<serde_json::Value> = cases.iter().map(|(_, c)| json!({ "case": c.name, "file": c.path, "covers": c.covers, "tags": c.tags, "steps": c.steps.len(), "rules": rules.get(&c.name) })).collect();
        let _ = std::fs::remove_dir_all(root);
        return Ok((json!({ "cases": listed }), true));
    }
    let started = Instant::now();
    let mut results = Vec::new();
    let mut stopped = false;
    for (i, (file, case)) in cases.iter().enumerate() {
        if o.stopped() {
            stopped = true;
            break;
        }
        eprintln!(
            "lince-interface: case {} of {}: {}",
            i + 1,
            cases.len(),
            case.name
        );
        let dir = root.join(format!("case-{i}"));
        if let Err(e) = std::fs::create_dir_all(&dir) {
            results.push(json!({ "case": case.name, "file": file, "passed": false, "failure": { "file": file, "reason": format!("{}: {e}", dir.display()) } }));
            continue;
        }
        let mut result = spawn(file, &dir, &case.name, o);
        if o.stopped() {
            stopped = true;
            break;
        }
        result["rules"] = json!(rules.get(&case.name));
        result["directory"] = json!(dir);
        if let Some(reason) = result
            .pointer("/failure/reason")
            .and_then(serde_json::Value::as_str)
        {
            let line = result
                .pointer("/failure/line")
                .and_then(serde_json::Value::as_u64)
                .map(|l| format!(":{l}"))
                .unwrap_or_default();
            eprintln!(
                "lince-interface: {} failed: {}{line}: {reason}",
                case.name,
                file.display()
            );
        }
        // The case's other failures (the first is said above, as the Laboratory reads it).
        for later in result
            .get("failures")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .skip(1)
        {
            let line = later
                .get("line")
                .and_then(serde_json::Value::as_u64)
                .map(|l| format!(":{l}"))
                .unwrap_or_default();
            let mark = match later
                .get("screen_changed")
                .and_then(serde_json::Value::as_bool)
            {
                Some(false) => " (after the first failure, the screen unchanged)",
                Some(true) => " (after the first failure, the screen changed)",
                None => " (after the first failure)",
            };
            eprintln!(
                "lince-interface: {} also at {}{line}: {}{mark}",
                case.name,
                file.display(),
                later
                    .get("reason")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
            );
        }
        results.push(result);
    }
    let failed = results
        .iter()
        .filter(|r| r.get("passed").and_then(serde_json::Value::as_bool) != Some(true))
        .count();
    let keep = o.keep || failed > 0;
    let report = json!({
        "suite": o.suite,
        "patient": o.patient,
        "host": o.host.word(),
        "passed": results.len() - failed,
        "failed": failed,
        "total": cases.len(),
        "stopped": stopped,
        "cases": results,
        "ms": started.elapsed().as_secs_f64() * 1e3,
        "kept": keep.then(|| root.clone()),
    });
    if let Some(path) = &o.report {
        std::fs::write(path, format!("{report:#}"))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    if !keep {
        let _ = std::fs::remove_dir_all(root);
    }
    Ok((report, failed == 0 && !stopped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_case_runs_only_in_a_directory_the_driver_made() {
        let tmp = std::env::temp_dir();
        assert!(made_here(&tmp.join("lince-drive-1-2").join("case-0")));
        assert!(
            !made_here(&tmp.join("lince-drive-1-2")),
            "the command's own directory holds the cases', it is not one"
        );
        assert!(!made_here(&tmp.join("elsewhere").join("case-0")));
        assert!(!made_here(
            &tmp.join("lince-drive-1-2").join("..").join("x")
        ));
        assert!(!made_here(Path::new(
            "/home/someone/.local/share/lince-interface/dev"
        )));
        assert!(!made_here(Path::new("lince-drive-1-2/case-0")));
        let args = |a: &[&str]| parse_options(&mut a.iter().map(|s| s.to_string()));
        assert!(args(&["--one", "/home/someone/.config/lince", "x.case"]).is_err());
        assert!(args(&[]).is_err() && args(&["--host", "window", "x.case"]).is_err());
        let o =
            args(&["--suite", "edit", "--host", "headless", "--keep", "a.case"]).expect("options");
        assert_eq!(
            (o.suite.as_deref(), o.host, o.keep, o.cases.len()),
            (Some("edit"), DriveHost::Headless, true, 1)
        );
        assert!(o.data_dir().starts_with(&tmp) && made_here(&o.data_dir().join("case-0")));
        let o = args(&["--pictures", "/p/new/{case}/before", "a.case"]).expect("pictures");
        assert_eq!(
            pictures_dir(o.pictures.as_deref().expect("a directory"), "todo"),
            Path::new("/p/new/todo/before")
        );
        assert_eq!(
            pictures_dir(Path::new("/p/new"), "todo"),
            Path::new("/p/new/todo")
        );
        let o = args(&["--suite", "showoff", "--patient"]).expect("patient");
        assert!(o.patient);
    }

    #[test]
    fn a_case_without_a_result_keeps_the_failures_of_its_journal() {
        let file = Path::new("/tmp/x.case");
        let journal = "{\"line\":4,\"step\":\"click button “A”\",\"reason\":\"no button “A”\",\"after_failure\":false}\n{\"line\":9,\"step\":\"wait for label “B”\",\"reason\":\"no label “B”\",\"after_failure\":true,\"first_failure_line\":4}\n";
        let r = without_result(
            "x",
            file,
            journal,
            "the case's process ended without a result (signal 11)".into(),
        );
        assert_eq!(r["passed"], json!(false));
        let failures = r["failures"].as_array().expect("the failures");
        assert_eq!(failures.len(), 3);
        assert_eq!(failures[2]["after_failure"], json!(true));
        assert_eq!(failures[2]["first_failure_line"], json!(4));
        assert_eq!(r["failure"]["line"], json!(4));
        assert_eq!(r["failure"]["reason"], json!("no button “A”"));
        // A crash before any failure is the case's one failure.
        let r = without_result("x", file, "", "stopped".into());
        assert_eq!(r["failures"].as_array().map(Vec::len), Some(1));
        assert_eq!(r["failures"][0]["after_failure"], json!(false));
        assert_eq!(r["failure"]["reason"], json!("stopped"));
        assert!(
            case_limit(300) < Duration::from_secs(300) && case_limit(5) >= Duration::from_secs(10)
        );
    }

    #[test]
    fn the_bundled_cases_read_and_every_selection_starts_with_the_mandatory_case() {
        let all = bundled().expect("every bundled case reads");
        for selection in INTERFACE {
            let (chosen, rules) = select(&all, selection).expect("the suite may start");
            assert_eq!(chosen[0].name, requirements::MANDATORY, "{selection}");
            assert_eq!(rules[requirements::MANDATORY].len(), 2);
        }
        for selection in ["all", "transfers"] {
            let (cases, _) = select(&all, selection).expect("transfer suite");
            assert!(
                cases
                    .iter()
                    .any(|case| case.name == "transfer_search_survives_refresh")
            );
        }
        let (edit, _) = select(&all, "edit").expect("edit");
        assert!(edit.iter().any(|c| c.name == "edit_panel_usable_bounds"));
        assert!(select(&all, "nothing-tagged-so").is_err());
        for tag in [
            "lifecycle",
            "components",
            "showoff",
            "stress",
            "resources",
            "geist",
            "fiote",
        ] {
            assert!(
                select(&all, tag)
                    .is_ok_and(|(chosen, rules)| !chosen.is_empty() && rules.is_empty()),
                "{tag}"
            );
        }
    }
}
