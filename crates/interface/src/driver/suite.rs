use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::json;

use super::case::{self, Case};
use super::requirements;
use crate::config::{Config, FixtureOptions, WindowOptions};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DriveHost {
    #[default]
    Null,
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

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub cases: Vec<PathBuf>,
    pub suite: Option<String>,
    pub host: DriveHost,
    pub report: Option<PathBuf>,
    pub keep: bool,
    pub list: bool,
    pub limit: u64,
    pub one: Option<PathBuf>,
    pub root: PathBuf,
    pub stop: Option<PathBuf>,
    pub pictures: Option<PathBuf>,
    pub patient: bool,
    pub reference: Option<PathBuf>,
    pub temperature: Temperature,
    pub baseline: Option<PathBuf>,
    pub trials: usize,
    pub instrumented: bool,
    pub tests: Option<PathBuf>,
    pub revision: Option<String>,
    pub needs: Vec<String>,
}

const B43: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../ecad/tests/fixtures/b43.json"
));

const PREFIX: &str = "lince-drive-";

fn fresh_root() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("{PREFIX}{}-{nanos}", std::process::id()))
}

const CASE_BACKEND_THREADS: usize = 2;

fn frozen(
    cases: &[(PathBuf, Case)],
    results: &[serde_json::Value],
    root: &Path,
    temperature: Temperature,
) -> super::cost::Frozen {
    use sha2::{Digest, Sha256};
    let hex = |bytes: &[u8]| -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let mut frozen = super::cost::Frozen {
        backend_threads: CASE_BACKEND_THREADS,
        scratch_profile: made_here(&root.join("x")),
        temperature: temperature.word(),
        ..Default::default()
    };
    let mut seen: Vec<(String, String)> = Vec::new();
    for (_, case) in cases {
        if !measured(case) {
            continue;
        }
        let state = results
            .iter()
            .find(|r| r["case"] == json!(case.name))
            .and_then(|r| r["cache_state"].as_str())
            .unwrap_or("not observed: the case did not start")
            .to_owned();
        seen.push((case.name.clone(), state));
        frozen.cases.push((
            case.name.clone(),
            case.source_sha256.clone(),
            case.size,
            case.scale,
            case.providers.clone(),
        ));
    }
    let states: std::collections::BTreeSet<&str> =
        seen.iter().map(|(_, state)| state.as_str()).collect();
    frozen.cache_state = match states.into_iter().collect::<Vec<_>>().as_slice() {
        [one] => (*one).to_owned(),
        _ => seen
            .iter()
            .map(|(case, state)| format!("{case}: {state}"))
            .collect::<Vec<_>>()
            .join("; "),
    };
    frozen.assets.push((
        "Divider.ailuros".to_owned(),
        hex(super::ailuros_project::example_bytes()),
    ));
    frozen
}

fn measured(case: &Case) -> bool {
    case.steps
        .iter()
        .any(|l| matches!(l.step, case::Step::Cost(_)))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Temperature {
    #[default]
    Cold,
    Warm,
    Mixed,
}

impl Temperature {
    pub fn word(self) -> &'static str {
        match self {
            Temperature::Cold => "cold",
            Temperature::Warm => "warm",
            Temperature::Mixed => "mixed",
        }
    }

    fn parse(word: Option<&str>) -> Result<Temperature, String> {
        match word {
            Some("cold") => Ok(Temperature::Cold),
            Some("warm") => Ok(Temperature::Warm),
            Some("mixed") => Ok(Temperature::Mixed),
            _ => Err("--temperature needs cold, warm or mixed".to_owned()),
        }
    }
}

const BACKGROUND_PRELUDE: &str = r#"case background_room
timeout 60
background room
wait for group "Ailuros Background Room"
wait for field "Project name" in "Ailuros Background Room"
click field "Project name" in "Ailuros Background Room"
type "Background room"
click button "New project" in "Ailuros Background Room"
wait for label "Project revision" in "Ailuros Background Room" value "Background room · unsaved draft"
emit "ailuros-background-room" number 256
wait for label "Room placements" in "Ailuros Background Room" value "256 copy(ies) of *"
click button "Use simpler behavior" in "Ailuros Background Room"
wait for label "Simulation detail" in "Ailuros Background Room" value "all 256 copy(ies) run the timed light *"
wait for label "Edge count" in "Ailuros Background Room" other ""
"#;

fn profile_root(case: &Case, dir: &Path, o: &Options) -> PathBuf {
    if case.recipient {
        installation(dir)
    } else if measured(case) && case.after.is_empty() {
        o.root.join(format!("profile-{}", case.name))
    } else {
        o.root.clone()
    }
}

pub(super) fn mesh_cache() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| made_here(&h.join("x")))
        .ok_or("meshes can only be cached in a drive scratch profile")?;
    Ok(home.join(".cache/ailuros/meshes"))
}

fn cache_state(home: &Path) -> &'static str {
    fn inspect(root: PathBuf) -> std::io::Result<bool> {
        match root.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(std::io::ErrorKind::InvalidData.into()),
            Err(e) => return Err(e),
        }
        let mut dirs = vec![root];
        let mut populated = false;
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let meta = entry.metadata()?;
                if meta.is_dir() {
                    dirs.push(entry.path());
                } else if meta.is_file() {
                    populated |= meta.len() > 0;
                } else {
                    return Err(std::io::ErrorKind::InvalidData.into());
                }
            }
        }
        Ok(populated)
    }
    match inspect(home.join(".cache")) {
        Ok(true) => "populated",
        Ok(false) => "empty",
        Err(_) => "unavailable",
    }
}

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
    pub fn data_dir(&self) -> PathBuf {
        self.one.clone().unwrap_or_else(|| self.root.clone())
    }

    fn stopped(&self) -> bool {
        self.stop.as_deref().is_some_and(Path::exists)
    }

    fn write_report(&self, report: &serde_json::Value) -> Result<(), String> {
        if let Some(path) = &self.report {
            std::fs::write(path, format!("{report:#}"))
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        }
        Ok(())
    }
}

pub fn parse_options(args: &mut impl Iterator<Item = String>) -> Result<Options, String> {
    let mut host_explicit = false;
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
        reference: None,
        temperature: Temperature::Cold,
        baseline: None,
        trials: super::trials::TRIALS,
        instrumented: true,
        tests: None,
        revision: None,
        needs: Vec::new(),
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--suite" => {
                o.suite =
                    Some(args.next().ok_or(
                        "--suite needs all, protein, edit, 2d, 3d, input, ailuros or a tag",
                    )?)
            }
            "--host" => {
                host_explicit = true;
                o.host = match args.next().as_deref() {
                    Some("null") => DriveHost::Null,
                    Some("headless") => DriveHost::Headless,
                    _ => return Err("drive: --host needs null or headless (a case never runs in a window or on the displays)".into()),
                }
            }
            "--report" => {
                let file = PathBuf::from(args.next().ok_or("--report needs a file")?);
                if file
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("ailuros"))
                {
                    return Err("--report names a project file: a test-run report is kept outside the design".into());
                }
                o.report = Some(file);
            }
            "--stop" => o.stop = Some(PathBuf::from(args.next().ok_or("--stop needs a file")?)),
            "--pictures" => {
                let dir = PathBuf::from(args.next().ok_or("--pictures needs a directory")?);
                o.pictures = Some(
                    std::path::absolute(&dir)
                        .map_err(|e| format!("--pictures {}: {e}", dir.display()))?,
                );
            }
            "--keep" => o.keep = true,
            "--list" => o.list = true,
            "--patient" => o.patient = true,
            "--reference" => {
                let file = PathBuf::from(
                    args.next()
                        .ok_or("--reference needs the recorded installation's file")?,
                );
                o.reference = Some(
                    std::path::absolute(&file)
                        .map_err(|e| format!("--reference {}: {e}", file.display()))?,
                );
            }
            "--temperature" => o.temperature = Temperature::parse(args.next().as_deref())?,
            "--baseline" => {
                let program = PathBuf::from(
                    args.next()
                        .ok_or("--baseline needs the other version's lince-interface")?,
                );
                o.baseline = Some(
                    std::path::absolute(&program)
                        .map_err(|e| format!("--baseline {}: {e}", program.display()))?,
                );
            }
            "--instrumentation" => {
                o.instrumented = match args.next().as_deref() {
                    Some("on") => true,
                    Some("off") => false,
                    _ => return Err("--instrumentation needs on or off".into()),
                }
            }
            "--tests" => {
                let file = PathBuf::from(args.next().ok_or("--tests needs a cargo test log")?);
                o.tests = Some(
                    std::path::absolute(&file)
                        .map_err(|e| format!("--tests {}: {e}", file.display()))?,
                );
            }
            "--revision" => {
                o.revision = Some(
                    args.next()
                        .filter(|r| !r.trim().is_empty())
                        .ok_or("--revision needs the revision this run verifies")?,
                )
            }
            "--needs" => {
                let names = args
                    .next()
                    .ok_or("Give --needs a group or checklist key.")?;
                for item in names.split(',').map(str::trim) {
                    if item.is_empty() {
                        return Err(
                            "Give one group or checklist key between commas in --needs.".into()
                        );
                    }
                    o.needs.push(item.to_owned());
                }
            }
            "--trials" => {
                o.trials = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|n| (1..=50).contains(n))
                    .ok_or("--trials needs a count from 1 to 50")?
            }
            "--limit" => {
                o.limit = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|s| (1..=86_400).contains(s))
                    .ok_or("--limit needs seconds")?
            }
            "--one" => {
                let dir = PathBuf::from(args.next().ok_or("--one needs the case's directory")?);
                if !made_here(&dir) {
                    return Err(format!(
                        "drive: {} is not a directory the driver made: a case runs only in its own temporary directory",
                        dir.display()
                    ));
                }
                o.one = Some(dir);
            }
            other if other.starts_with("--") => {
                return Err(format!("drive: unknown option {other}"));
            }
            file => o.cases.push(PathBuf::from(file)),
        }
    }
    if o.suite
        .as_deref()
        .is_some_and(|s| s.split(',').any(|t| matches!(t.trim(), "2d" | "3d")))
    {
        if host_explicit && o.host == DriveHost::Null {
            return Err("2D and 3D checks require --host headless".into());
        }
        o.host = DriveHost::Headless;
    }
    if o.cases.is_empty() && o.suite.is_none() {
        return Err("drive needs a case file or --suite".into());
    }
    if o.one.is_some() && (o.cases.len() != 1 || o.suite.is_some()) {
        return Err("drive --one runs exactly one case file".into());
    }
    Ok(o)
}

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
        "workspace-gestures.case",
        include_str!("../../cases/workspace-gestures.case"),
    ),
    (
        "workspace-gestures-reopen.case",
        include_str!("../../cases/workspace-gestures-reopen.case"),
    ),
    (
        "workspace-2d.case",
        include_str!("../../cases/workspace-2d.case"),
    ),
    (
        "workspace-3d.case",
        include_str!("../../cases/workspace-3d.case"),
    ),
    (
        "lingua-command.case",
        include_str!("../../cases/lingua-command.case"),
    ),
    (
        "lingua-command-reopen.case",
        include_str!("../../cases/lingua-command-reopen.case"),
    ),
    (
        "lingua-record.case",
        include_str!("../../cases/lingua-record.case"),
    ),
    (
        "lingua-documentation.case",
        include_str!("../../cases/lingua-documentation.case"),
    ),
    (
        "lingua-ide.case",
        include_str!("../../cases/lingua-ide.case"),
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
    (
        "design-system-catalogue.case",
        include_str!("../../cases/design-system-catalogue.case"),
    ),
    (
        "design-system-dropdown.case",
        include_str!("../../cases/design-system-dropdown.case"),
    ),
    (
        "design-system-fields.case",
        include_str!("../../cases/design-system-fields.case"),
    ),
    (
        "design-system-actions.case",
        include_str!("../../cases/design-system-actions.case"),
    ),
    (
        "design-system-text.case",
        include_str!("../../cases/design-system-text.case"),
    ),
    (
        "design-system-slider.case",
        include_str!("../../cases/design-system-slider.case"),
    ),
    (
        "design-system-color.case",
        include_str!("../../cases/design-system-color.case"),
    ),
    (
        "design-system-dates.case",
        include_str!("../../cases/design-system-dates.case"),
    ),
    (
        "design-system-rows.case",
        include_str!("../../cases/design-system-rows.case"),
    ),
    (
        "design-system-popups.case",
        include_str!("../../cases/design-system-popups.case"),
    ),
    (
        "design-system-progress.case",
        include_str!("../../cases/design-system-progress.case"),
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
        "protein-saved.case",
        include_str!("../../cases/protein-saved.case"),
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
        "ailuros-sandbox.case",
        include_str!("../../cases/ailuros-sandbox.case"),
    ),
    (
        "ailuros-sandbox-reopen.case",
        include_str!("../../cases/ailuros-sandbox-reopen.case"),
    ),
    (
        "commons-workspace.case",
        include_str!("../../cases/commons-workspace.case"),
    ),
    (
        "commons-workspace-reopen.case",
        include_str!("../../cases/commons-workspace-reopen.case"),
    ),
    (
        "village-workspace.case",
        include_str!("../../cases/village-workspace.case"),
    ),
    (
        "village-workspace-reopen.case",
        include_str!("../../cases/village-workspace-reopen.case"),
    ),
    (
        "matter-workspace.case",
        include_str!("../../cases/matter-workspace.case"),
    ),
    (
        "motion-workspace.case",
        include_str!("../../cases/motion-workspace.case"),
    ),
    (
        "motion-workspace-reopen.case",
        include_str!("../../cases/motion-workspace-reopen.case"),
    ),
    (
        "studio-workspace.case",
        include_str!("../../cases/studio-workspace.case"),
    ),
    (
        "studio-workspace-reopen.case",
        include_str!("../../cases/studio-workspace-reopen.case"),
    ),
    (
        "desk-workspace.case",
        include_str!("../../cases/desk-workspace.case"),
    ),
    (
        "desk-workspace-reopen.case",
        include_str!("../../cases/desk-workspace-reopen.case"),
    ),
    (
        "showoff-workspace.case",
        include_str!("../../cases/showoff-workspace.case"),
    ),
    (
        "showoff-workspace-reopen.case",
        include_str!("../../cases/showoff-workspace-reopen.case"),
    ),
    (
        "matter-workspace-reopen.case",
        include_str!("../../cases/matter-workspace-reopen.case"),
    ),
    (
        "scale-workspace.case",
        include_str!("../../cases/scale-workspace.case"),
    ),
    (
        "scale-workspace-reopen.case",
        include_str!("../../cases/scale-workspace-reopen.case"),
    ),
    (
        "showoff-index.case",
        include_str!("../../cases/showoff-index.case"),
    ),
    (
        "showoff-directions.case",
        include_str!("../../cases/showoff-directions.case"),
    ),
    (
        "geist-workspace.case",
        include_str!("../../cases/geist-workspace.case"),
    ),
    (
        "geist-workspace-reopen.case",
        include_str!("../../cases/geist-workspace-reopen.case"),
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
        "fiote-drafts.case",
        include_str!("../../cases/fiote-drafts.case"),
    ),
    (
        "fiote-retry.case",
        include_str!("../../cases/fiote-retry.case"),
    ),
    (
        "fiote-settings.case",
        include_str!("../../cases/fiote-settings.case"),
    ),
    (
        "fiote-access.case",
        include_str!("../../cases/fiote-access.case"),
    ),
    (
        "fiote-quiet.case",
        include_str!("../../cases/fiote-quiet.case"),
    ),
    (
        "fiote-protein.case",
        include_str!("../../cases/fiote-protein.case"),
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
    #[cfg(unix)]
    ("fiote-mcp.case", include_str!("../../cases/fiote-mcp.case")),
    (
        "fiote-sand.case",
        include_str!("../../cases/fiote-sand.case"),
    ),
    (
        "fiote-tour.case",
        include_str!("../../cases/fiote-tour.case"),
    ),
    (
        "fiote-accounts.case",
        include_str!("../../cases/fiote-accounts.case"),
    ),
    (
        "fiote-repair.case",
        include_str!("../../cases/fiote-repair.case"),
    ),
    (
        "fiote-repair-reopen.case",
        include_str!("../../cases/fiote-repair-reopen.case"),
    ),
    (
        "fiote-cross-account.case",
        include_str!("../../cases/fiote-cross-account.case"),
    ),
    (
        "fiote-cross-account-reopen.case",
        include_str!("../../cases/fiote-cross-account-reopen.case"),
    ),
    (
        "fiote-catalog.case",
        include_str!("../../cases/fiote-catalog.case"),
    ),
    (
        "fiote-catalog-reopen.case",
        include_str!("../../cases/fiote-catalog-reopen.case"),
    ),
    (
        "fiote-services.case",
        include_str!("../../cases/fiote-services.case"),
    ),
    (
        "fiote-ollama.case",
        include_str!("../../cases/fiote-ollama.case"),
    ),
    (
        "fiote-ollama-reopen.case",
        include_str!("../../cases/fiote-ollama-reopen.case"),
    ),
    (
        "fiote-organ.case",
        include_str!("../../cases/fiote-organ.case"),
    ),
    (
        "fiote-organ-reopen.case",
        include_str!("../../cases/fiote-organ-reopen.case"),
    ),
    (
        "fiote-demeter.case",
        include_str!("../../cases/fiote-demeter.case"),
    ),
    (
        "fiote-relation.case",
        include_str!("../../cases/fiote-relation.case"),
    ),
    (
        "fiote-chat.case",
        include_str!("../../cases/fiote-chat.case"),
    ),
    (
        "fiote-chat-reopen.case",
        include_str!("../../cases/fiote-chat-reopen.case"),
    ),
    (
        "fiote-workspace.case",
        include_str!("../../cases/fiote-workspace.case"),
    ),
    (
        "fiote-workspace-reopen.case",
        include_str!("../../cases/fiote-workspace-reopen.case"),
    ),
    (
        "fiote-packing.case",
        include_str!("../../cases/fiote-packing.case"),
    ),
    (
        "fiote-packing-reopen.case",
        include_str!("../../cases/fiote-packing-reopen.case"),
    ),
    (
        "fiote-shopping.case",
        include_str!("../../cases/fiote-shopping.case"),
    ),
    (
        "fiote-shopping-reopen.case",
        include_str!("../../cases/fiote-shopping-reopen.case"),
    ),
    (
        "ailuros-project-round-trip.case",
        include_str!("../../cases/ailuros-project-round-trip.case"),
    ),
    (
        "ailuros-project-reopen.case",
        include_str!("../../cases/ailuros-project-reopen.case"),
    ),
    (
        "ailuros-native-bench.case",
        include_str!("../../cases/ailuros-native-bench.case"),
    ),
    (
        "ailuros-native-bench-reopen.case",
        include_str!("../../cases/ailuros-native-bench-reopen.case"),
    ),
    (
        "ailuros-bench-rewire.case",
        include_str!("../../cases/ailuros-bench-rewire.case"),
    ),
    (
        "ailuros-bench-clock.case",
        include_str!("../../cases/ailuros-bench-clock.case"),
    ),
    (
        "ailuros-bench-timing.case",
        include_str!("../../cases/ailuros-bench-timing.case"),
    ),
    (
        "ailuros-authoring-cost.case",
        include_str!("../../cases/ailuros-authoring-cost.case"),
    ),
    (
        "ailuros-workspace.case",
        include_str!("../../cases/ailuros-workspace.case"),
    ),
    (
        "ailuros-bench-staging.case",
        include_str!("../../cases/ailuros-bench-staging.case"),
    ),
    (
        "ailuros-board-edit.case",
        include_str!("../../cases/ailuros-board-edit.case"),
    ),
    (
        "ailuros-narrow.case",
        include_str!("../../cases/ailuros-narrow.case"),
    ),
    (
        "ailuros-component-behavior.case",
        include_str!("../../cases/ailuros-component-behavior.case"),
    ),
    (
        "ailuros-component-behavior-reopen.case",
        include_str!("../../cases/ailuros-component-behavior-reopen.case"),
    ),
    (
        "ailuros-simulation-detail.case",
        include_str!("../../cases/ailuros-simulation-detail.case"),
    ),
    (
        "ailuros-simulation-detail-reopen.case",
        include_str!("../../cases/ailuros-simulation-detail-reopen.case"),
    ),
    (
        "ailuros-independent-build.case",
        include_str!("../../cases/ailuros-independent-build.case"),
    ),
    (
        "ailuros-independent-build-reopen.case",
        include_str!("../../cases/ailuros-independent-build-reopen.case"),
    ),
    (
        "ailuros-recovery.case",
        include_str!("../../cases/ailuros-recovery.case"),
    ),
    (
        "ailuros-castle-views.case",
        include_str!("../../cases/ailuros-castle-views.case"),
    ),
    (
        "ailuros-project-views.case",
        include_str!("../../cases/ailuros-project-views.case"),
    ),
    (
        "ailuros-new-part.case",
        include_str!("../../cases/ailuros-new-part.case"),
    ),
    (
        "ailuros-new-part-reopen.case",
        include_str!("../../cases/ailuros-new-part-reopen.case"),
    ),
    (
        "ailuros-new-component.case",
        include_str!("../../cases/ailuros-new-component.case"),
    ),
    (
        "ailuros-new-component-reopen.case",
        include_str!("../../cases/ailuros-new-component-reopen.case"),
    ),
    (
        "ailuros-keys.case",
        include_str!("../../cases/ailuros-keys.case"),
    ),
    (
        "ailuros-units.case",
        include_str!("../../cases/ailuros-units.case"),
    ),
    (
        "ailuros-edit-in-ide.case",
        include_str!("../../cases/ailuros-edit-in-ide.case"),
    ),
    (
        "ailuros-bracket-part.case",
        include_str!("../../cases/ailuros-bracket-part.case"),
    ),
    (
        "ailuros-sketch.case",
        include_str!("../../cases/ailuros-sketch.case"),
    ),
    (
        "ailuros-solids.case",
        include_str!("../../cases/ailuros-solids.case"),
    ),
    (
        "ailuros-solid-evaluator.case",
        include_str!("../../cases/ailuros-solid-evaluator.case"),
    ),
    (
        "ailuros-solid-features.case",
        include_str!("../../cases/ailuros-solid-features.case"),
    ),
    (
        "ailuros-solid-exchange.case",
        include_str!("../../cases/ailuros-solid-exchange.case"),
    ),
    (
        "ailuros-finished-plate.case",
        include_str!("../../cases/ailuros-finished-plate.case"),
    ),
    (
        "ailuros-mount-study.case",
        include_str!("../../cases/ailuros-mount-study.case"),
    ),
    (
        "ailuros-material-assign.case",
        include_str!("../../cases/ailuros-material-assign.case"),
    ),
    (
        "ailuros-material-evidence.case",
        include_str!("../../cases/ailuros-material-evidence.case"),
    ),
    (
        "ailuros-coupon-assignment.case",
        include_str!("../../cases/ailuros-coupon-assignment.case"),
    ),
    (
        "ailuros-coupon-assignment-reopen.case",
        include_str!("../../cases/ailuros-coupon-assignment-reopen.case"),
    ),
    (
        "ailuros-design-authority.case",
        include_str!("../../cases/ailuros-design-authority.case"),
    ),
    (
        "ailuros-material-grade.case",
        include_str!("../../cases/ailuros-material-grade.case"),
    ),
    (
        "ailuros-material-grade-reopen.case",
        include_str!("../../cases/ailuros-material-grade-reopen.case"),
    ),
    (
        "ailuros-assembly.case",
        include_str!("../../cases/ailuros-assembly.case"),
    ),
    (
        "ailuros-assembly-nested.case",
        include_str!("../../cases/ailuros-assembly-nested.case"),
    ),
    (
        "ailuros-measured-board.case",
        include_str!("../../cases/ailuros-measured-board.case"),
    ),
    (
        "ailuros-connector-clearance.case",
        include_str!("../../cases/ailuros-connector-clearance.case"),
    ),
    (
        "ailuros-connector-clearance-reopen.case",
        include_str!("../../cases/ailuros-connector-clearance-reopen.case"),
    ),
    (
        "ailuros-parts-library.case",
        include_str!("../../cases/ailuros-parts-library.case"),
    ),
    (
        "ailuros-parts-library-reopen.case",
        include_str!("../../cases/ailuros-parts-library-reopen.case"),
    ),
    (
        "ailuros-unpack-conflict.case",
        include_str!("../../cases/ailuros-unpack-conflict.case"),
    ),
    (
        "ailuros-schema1-conversion.case",
        include_str!("../../cases/ailuros-schema1-conversion.case"),
    ),
    (
        "ailuros-kicad-capture.case",
        include_str!("../../cases/ailuros-kicad-capture.case"),
    ),
    (
        "ailuros-dependencies.case",
        include_str!("../../cases/ailuros-dependencies.case"),
    ),
    (
        "ailuros-kept-result.case",
        include_str!("../../cases/ailuros-kept-result.case"),
    ),
    (
        "ailuros-kept-result-reopen.case",
        include_str!("../../cases/ailuros-kept-result-reopen.case"),
    ),
    (
        "ailuros-independent-handoff.case",
        include_str!("../../cases/ailuros-independent-handoff.case"),
    ),
    (
        "ailuros-independent-handoff-reopen.case",
        include_str!("../../cases/ailuros-independent-handoff-reopen.case"),
    ),
    (
        "ailuros-delivery.case",
        include_str!("../../cases/ailuros-delivery.case"),
    ),
    (
        "ailuros-workshop-delivery.case",
        include_str!("../../cases/ailuros-workshop-delivery.case"),
    ),
    (
        "ailuros-unpack.case",
        include_str!("../../cases/ailuros-unpack.case"),
    ),
    (
        "ailuros-unpack-reopen.case",
        include_str!("../../cases/ailuros-unpack-reopen.case"),
    ),
    (
        "ailuros-draft-crash.case",
        include_str!("../../cases/ailuros-draft-crash.case"),
    ),
    (
        "ailuros-draft-recover.case",
        include_str!("../../cases/ailuros-draft-recover.case"),
    ),
    (
        "ailuros-open-example.case",
        include_str!("../../cases/ailuros-open-example.case"),
    ),
    (
        "ailuros-packaged-study.case",
        include_str!("../../cases/ailuros-packaged-study.case"),
    ),
    (
        "ailuros-package-repeat.case",
        include_str!("../../cases/ailuros-package-repeat.case"),
    ),
    (
        "ailuros-connectors.case",
        include_str!("../../cases/ailuros-connectors.case"),
    ),
    (
        "ailuros-swap-polarity.case",
        include_str!("../../cases/ailuros-swap-polarity.case"),
    ),
    (
        "ailuros-replacement.case",
        include_str!("../../cases/ailuros-replacement.case"),
    ),
    (
        "ailuros-release.case",
        include_str!("../../cases/ailuros-release.case"),
    ),
    (
        "ailuros-release-reopen.case",
        include_str!("../../cases/ailuros-release-reopen.case"),
    ),
    (
        "ailuros-loaded-probe.case",
        include_str!("../../cases/ailuros-loaded-probe.case"),
    ),
    (
        "ailuros-loaded-probe-reopen.case",
        include_str!("../../cases/ailuros-loaded-probe-reopen.case"),
    ),
    (
        "ailuros-blank-project.case",
        include_str!("../../cases/ailuros-blank-project.case"),
    ),
    (
        "ailuros-blank-project-reopen.case",
        include_str!("../../cases/ailuros-blank-project-reopen.case"),
    ),
    (
        "ailuros-blank-project-recovered.case",
        include_str!("../../cases/ailuros-blank-project-recovered.case"),
    ),
    (
        "ailuros-protoboard.case",
        include_str!("../../cases/ailuros-protoboard.case"),
    ),
    (
        "ailuros-access.case",
        include_str!("../../cases/ailuros-access.case"),
    ),
    (
        "ailuros-bench-views.case",
        include_str!("../../cases/ailuros-bench-views.case"),
    ),
    (
        "ailuros-requirements.case",
        include_str!("../../cases/ailuros-requirements.case"),
    ),
    (
        "ailuros-laboratory-offers.case",
        include_str!("../../cases/ailuros-laboratory-offers.case"),
    ),
    (
        "ailuros-energy-balance.case",
        include_str!("../../cases/ailuros-energy-balance.case"),
    ),
    (
        "ailuros-tools-provider.case",
        include_str!("../../cases/ailuros-tools-provider.case"),
    ),
    (
        "ailuros-physical-provider.case",
        include_str!("../../cases/ailuros-physical-provider.case"),
    ),
    (
        "ailuros-fmu.case",
        include_str!("../../cases/ailuros-fmu.case"),
    ),
    (
        "ailuros-fmu-reopen.case",
        include_str!("../../cases/ailuros-fmu-reopen.case"),
    ),
    (
        "ailuros-kicad-check.case",
        include_str!("../../cases/ailuros-kicad-check.case"),
    ),
    (
        "ailuros-commodity.case",
        include_str!("../../cases/ailuros-commodity.case"),
    ),
    (
        "ailuros-commodity-reopen.case",
        include_str!("../../cases/ailuros-commodity-reopen.case"),
    ),
    (
        "ailuros-commodity-sheet.case",
        include_str!("../../cases/ailuros-commodity-sheet.case"),
    ),
    (
        "ailuros-commodity-lamp.case",
        include_str!("../../cases/ailuros-commodity-lamp.case"),
    ),
    (
        "ailuros-commodity-lamp-reopen.case",
        include_str!("../../cases/ailuros-commodity-lamp-reopen.case"),
    ),
    (
        "ailuros-custom.case",
        include_str!("../../cases/ailuros-custom.case"),
    ),
    (
        "ailuros-custom-reopen.case",
        include_str!("../../cases/ailuros-custom-reopen.case"),
    ),
    (
        "ailuros-logic-workbench.case",
        include_str!("../../cases/ailuros-logic-workbench.case"),
    ),
    (
        "ailuros-room-copy.case",
        include_str!("../../cases/ailuros-room-copy.case"),
    ),
    (
        "ailuros-room-copy-reopen.case",
        include_str!("../../cases/ailuros-room-copy-reopen.case"),
    ),
    (
        "ailuros-observation.case",
        include_str!("../../cases/ailuros-observation.case"),
    ),
    (
        "ailuros-observation-reopen.case",
        include_str!("../../cases/ailuros-observation-reopen.case"),
    ),
    (
        "ailuros-archive.case",
        include_str!("../../cases/ailuros-archive.case"),
    ),
    (
        "ailuros-system.case",
        include_str!("../../cases/ailuros-system.case"),
    ),
    (
        "ailuros-housing.case",
        include_str!("../../cases/ailuros-housing.case"),
    ),
    (
        "ailuros-operating-point.case",
        include_str!("../../cases/ailuros-operating-point.case"),
    ),
    (
        "ailuros-operating-point-reopen.case",
        include_str!("../../cases/ailuros-operating-point-reopen.case"),
    ),
    (
        "ailuros-bench-firmware.case",
        include_str!("../../cases/ailuros-bench-firmware.case"),
    ),
    (
        "ailuros-power-path.case",
        include_str!("../../cases/ailuros-power-path.case"),
    ),
    (
        "ailuros-base-motion.case",
        include_str!("../../cases/ailuros-base-motion.case"),
    ),
    (
        "ailuros-control-boundaries.case",
        include_str!("../../cases/ailuros-control-boundaries.case"),
    ),
    (
        "ailuros-board-routing.case",
        include_str!("../../cases/ailuros-board-routing.case"),
    ),
    (
        "ailuros-coupled.case",
        include_str!("../../cases/ailuros-coupled.case"),
    ),
    (
        "ailuros-coupled-reopen.case",
        include_str!("../../cases/ailuros-coupled-reopen.case"),
    ),
    (
        "ailuros-thermal-support.case",
        include_str!("../../cases/ailuros-thermal-support.case"),
    ),
    (
        "ailuros-thermal-support-reopen.case",
        include_str!("../../cases/ailuros-thermal-support-reopen.case"),
    ),
    (
        "ailuros-lamp-scope.case",
        include_str!("../../cases/ailuros-lamp-scope.case"),
    ),
    (
        "ailuros-sheet-pods.case",
        include_str!("../../cases/ailuros-sheet-pods.case"),
    ),
    (
        "ailuros-sheet-pods-reopen.case",
        include_str!("../../cases/ailuros-sheet-pods-reopen.case"),
    ),
    (
        "ailuros-parts-review.case",
        include_str!("../../cases/ailuros-parts-review.case"),
    ),
    (
        "ailuros-parts-review-reopen.case",
        include_str!("../../cases/ailuros-parts-review-reopen.case"),
    ),
    (
        "ailuros-coupon-review.case",
        include_str!("../../cases/ailuros-coupon-review.case"),
    ),
    (
        "ailuros-coupon-review-reopen.case",
        include_str!("../../cases/ailuros-coupon-review-reopen.case"),
    ),
    (
        "ailuros-elastic-evidence.case",
        include_str!("../../cases/ailuros-elastic-evidence.case"),
    ),
    (
        "ailuros-elastic-evidence-reopen.case",
        include_str!("../../cases/ailuros-elastic-evidence-reopen.case"),
    ),
    (
        "ailuros-measured-logic.case",
        include_str!("../../cases/ailuros-measured-logic.case"),
    ),
    (
        "ailuros-package-body.case",
        include_str!("../../cases/ailuros-package-body.case"),
    ),
    (
        "ailuros-component-orders.case",
        include_str!("../../cases/ailuros-component-orders.case"),
    ),
    (
        "ailuros-member-inventory.case",
        include_str!("../../cases/ailuros-member-inventory.case"),
    ),
    (
        "ailuros-member-inventory-reopen.case",
        include_str!("../../cases/ailuros-member-inventory-reopen.case"),
    ),
    (
        "ailuros-service-options.case",
        include_str!("../../cases/ailuros-service-options.case"),
    ),
    (
        "ailuros-module-reassignment.case",
        include_str!("../../cases/ailuros-module-reassignment.case"),
    ),
    (
        "ailuros-firmware-pins.case",
        include_str!("../../cases/ailuros-firmware-pins.case"),
    ),
    (
        "ailuros-blink-room.case",
        include_str!("../../cases/ailuros-blink-room.case"),
    ),
];

const INTERFACE: [&str; 6] = ["all", "protein", "edit", "input", "transfers", "maps"];

pub const AILUROS: &str = "ailuros";
const AILUROS_PAINTED: &str = "ailuros-painted";
const AILUROS_FAST: &str = "ailuros";
const AILUROS_JOURNEY: &str = "ailuros-journey";

pub(crate) fn bundled() -> Result<Vec<Case>, String> {
    let all: Vec<Case> = BUNDLED
        .iter()
        .map(|(name, source)| case::parse(&format!("cases/{name}"), source))
        .collect::<Result<_, _>>()?;
    unique_names(&all)?;
    Ok(all)
}

fn unique_names(all: &[Case]) -> Result<(), String> {
    for (i, case) in all.iter().enumerate() {
        if let Some(first) = all[..i].iter().find(|c| c.name == case.name) {
            return Err(format!(
                "{} and {} are both named {}: a bundled case's name is its own",
                first.path, case.path, case.name
            ));
        }
    }
    Ok(())
}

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
    if !INTERFACE.contains(&selection) && !matches!(selection, AILUROS | AILUROS_PAINTED) {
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
    if matches!(selection, AILUROS | AILUROS_PAINTED) {
        let names: std::collections::BTreeSet<String> =
            all.iter().map(|c| c.name.clone()).collect();
        super::verification::embedded(&names).map_err(|problems| {
            format!(
                "The Ailuros verification record does not match the inventory:\n{}",
                problems.join("\n")
            )
        })?;
        if selection == AILUROS_PAINTED {
            let mut names = std::collections::BTreeSet::from([requirements::MANDATORY]);
            for c in all.iter().filter(|c| {
                tagged(c, "interface") || tagged(c, "lifecycle") || tagged(c, AILUROS_JOURNEY)
            }) {
                if c.steps.iter().any(|s| {
                    matches!(
                        s.step,
                        case::Step::Snapshot(_) | case::Step::Expect(_, case::State::Painted)
                    )
                }) {
                    names.insert(c.name.as_str());
                }
            }
            for (name, ties) in &rules {
                if names.contains(name.as_str()) {
                    for rule in ties {
                        if let Some(journey) = rule["journey"].as_array() {
                            names.extend(journey.iter().filter_map(serde_json::Value::as_str));
                        }
                    }
                }
            }
            let mut chosen = vec![mandatory.clone()];
            chosen.extend(
                all.iter()
                    .filter(|c| {
                        c.name != requirements::MANDATORY && names.contains(c.name.as_str())
                    })
                    .cloned(),
            );
            return Ok((chosen, rules));
        }
        let mut chosen: Vec<Case> = vec![mandatory.clone()];
        for tag in [AILUROS_FAST, AILUROS_JOURNEY] {
            for case in all.iter().filter(|c| tagged(c, tag)) {
                if !chosen.iter().any(|c| c.name == case.name) {
                    chosen.push(case.clone());
                }
            }
        }
        return Ok((chosen, rules));
    }
    let chosen: Vec<Case> = interface
        .into_iter()
        .filter(|c| c.name == requirements::MANDATORY || selection == "all" || tagged(c, selection))
        .collect();
    Ok((chosen, rules))
}

fn check_recipes(cases: &[(PathBuf, Case)], results: &mut [serde_json::Value], bundled: &[Case]) {
    for ((_, case), row) in cases.iter().zip(results) {
        if let Some(known) = bundled.iter().find(|c| c.name == case.name)
            && case.source_sha256 != known.source_sha256
        {
            row["uncredited"] = json!("the supplied case differs from the bundled recipe");
            row["rules"] = json!(null);
        }
    }
}

fn reproduced(cases: &[(PathBuf, Case)], results: &[serde_json::Value]) -> Vec<serde_json::Value> {
    results
        .iter()
        .enumerate()
        .filter_map(|(order, result)| {
            let (_, case) = cases.get(order)?;
            let read: Vec<(String, String)> = result["staged"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|input| Some((input[0].as_str()?.into(), input[1].as_str()?.into())))
                .collect();
            Some(super::verification::reproduce(
                order,
                &case.name,
                &case.source_sha256,
                &read,
                &case.providers,
                result,
            ))
        })
        .collect()
}

fn verification_report(
    o: &Options,
    results: &[serde_json::Value],
) -> Result<Option<serde_json::Value>, String> {
    let selected = o.suite.as_deref().is_some_and(|s| {
        s.split(',')
            .map(str::trim)
            .any(|tag| tag == AILUROS || tag.starts_with("ailuros-"))
    });
    if !selected && o.tests.is_none() {
        return Ok(None);
    }
    let names: std::collections::BTreeSet<String> =
        bundled()?.into_iter().map(|c| c.name).collect();
    let (record, inventory, unmapped) =
        super::verification::embedded(&names).map_err(|problems| problems.join("\n"))?;
    let log = match &o.tests {
        Some(file) => Some(super::verification::tests(
            &std::fs::read_to_string(file)
                .map_err(|e| format!("--tests {}: {e}", file.display()))?,
            &record,
        )),
        None => None,
    };
    let needs: std::collections::BTreeSet<String> = o.needs.iter().cloned().collect();
    let mut report = super::verification::summary(&record, &inventory);
    report["tally"] = super::verification::tally(
        &record,
        &unmapped,
        &super::verification::Evidence {
            cases: results,
            tests: log.as_ref(),
            revision: o.revision.as_deref(),
            needs: &needs,
        },
    );
    Ok(Some(report))
}

fn notes(cases: &[(PathBuf, Case)]) -> Vec<&'static str> {
    let any = |f: &dyn Fn(&Case) -> bool| cases.iter().any(|(_, c)| f(c));
    let mut notes = Vec::new();
    if any(&|c| c.clock == case::Clock::Virtual) {
        notes.push(
            "A case with `clock virtual` moves simulated time with `advance`, which needs a build \
             carrying the driver's virtual clock: `cargo run -p lince-interface --features \
             test-clock -- drive --suite ailuros-scale --limit 900`. `lince-wire`'s own \
             `test-clock` is never enabled in the product, so without this crate's `test-clock` \
             feature every `advance` step refuses by name rather than reporting edges that never \
             happened.",
        );
    }
    if any(&|c| c.tags.iter().any(|t| t == "ailuros-scale")) {
        notes.push(
            "Cost: the room of lamps takes `cost` marks around the transition, the timed minute \
             and the idle interval, reading CPU time, memory and each phase's own peak. The \
             report's `cost` is `measured` only when `drive --reference FILE` names the recorded \
             reference installation, a release build matches it field by field and every peak was \
             isolated; otherwise it is `open` and lists each reason. A passing `blink_room` \
             establishes the deterministic change and solver counts; its cost is credited only by \
             `cost.state`. The heap audit of the `resources` step needs `--features measure`, and \
             the five detailed and timed pairs report simulation thread CPU separately from the \
             phase containing the interface work.",
        );
    }
    notes
}

fn prepare(config: &Config, case: &Case) -> Result<Vec<(String, String)>, String> {
    use super::verification::sha256;
    let mut read = vec![(
        "Divider.ailuros".to_owned(),
        sha256(super::ailuros_project::example_bytes()),
    )];
    if case.name == "ailuros_packaged_study" || case.name == "ailuros_package_repeat" {
        read.push((
            "Divider-study.ailuros".to_owned(),
            sha256(super::ailuros_project::STUDY_EXAMPLE),
        ));
    }
    if let Some((folder, upstream)) = &case.library {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|h| made_here(&h.join("x")))
            .ok_or("a case's library is placed only in the driver's scratch HOME")?;
        let dir = home.join(folder);
        super::parts::samples::place(&dir, *upstream)?;
        read.extend(super::parts::samples::manifest(&dir, *upstream)?);
    }
    if let Some(kind) = case.synthetic_campaign {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|h| made_here(&h.join("x")))
            .ok_or("the synthetic campaign requires the driver's scratch HOME")?;
        use super::ailuros_project::sample_archive;
        let archive = match kind {
            case::InstrumentArchive::Inventory => sample_archive::inventory(&home)?,
            case::InstrumentArchive::Campaign => sample_archive::place(&home)?,
            case::InstrumentArchive::Pixels => sample_archive::pixels::place(&home)?,
            case::InstrumentArchive::PixelsWithProcess => {
                sample_archive::pixels::with_process(&home)?
            }
        };
        let bytes = std::fs::read(&archive).map_err(|e| format!("{}: {e}", archive.display()))?;
        let relative = archive.strip_prefix(&home).map_err(|e| e.to_string())?;
        read.push((relative.to_string_lossy().into_owned(), sha256(&bytes)));
    }
    if let Some(file) = &case.schema1 {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|h| made_here(&h.join("x")))
            .ok_or("a case's schema 1 design is placed only in the driver's scratch HOME")?;
        let path = home.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&path, B43).map_err(|e| format!("{}: {e}", path.display()))?;
        read.push(("b43.json".into(), sha256(B43)));
    }
    if let Some(folder) = &case.kicad {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|h| made_here(&h.join("x")))
            .ok_or("a case's KiCad project is placed only in the driver's scratch HOME")?;
        read.extend(super::ailuros_project::kicad::place_sample(
            &home.join(folder),
        )?);
    }
    if !case.folders.is_empty() {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let home = home
            .filter(|h| made_here(&h.join("x")))
            .ok_or("a case's folders are made only in the driver's scratch HOME")?;
        for folder in &case.folders {
            let dir = home.join(folder);
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
    }
    place_providers(case, &mut read)?;
    if case.fiote_workspace {
        use std::io::Write;
        let data = config.cell_dir();
        if !made_here(&data) || utils::config::lince_data_dir() != Some(data.clone()) {
            return Err("Fiote workspace fixtures require a scratch Cell.".into());
        }
        let path = data.join("fiote/context");
        std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let fixture = br#"{"lince_tools":true,"workspace":true}"#;
        std::fs::File::create_new(path.join("default.json"))
            .and_then(|mut file| file.write_all(fixture))
            .map_err(|e| format!("Cannot install Fiote workspace fixture: {e}"))?;
        read.push(("fiote/context/default.json".into(), sha256(fixture)));
    }
    let backend = crate::backend::Backend::open(&config.cell_dir(), config.backend_threads)
        .map_err(|e| format!("cannot open the case's Cell: {e}"))?;
    let made = (|| -> Result<(), String> {
        mint_grants(&backend, case, &config.data_dir)?;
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
    made.map(|()| read)
}

fn place_providers(case: &Case, read: &mut Vec<(String, String)>) -> Result<(), String> {
    if case.providers.is_empty() {
        return Ok(());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let home = home
        .filter(|h| made_here(&h.join("x")))
        .ok_or("a case's providers are placed only in the driver's scratch HOME")?;
    let folder = home.join(case::PROVIDERS);
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    for program in &case.providers {
        let found = std::env::split_paths(&path)
            .map(|dir| dir.join(program))
            .find(|candidate| candidate.is_file())
            .ok_or_else(|| {
                format!(
                    "{}: provider \"{program}\" is not installed on this machine's PATH; install \
                     it outside Lince before running this case",
                    case.path
                )
            })?;
        if program == "kicad-cli" {
            use lince_worker::tool::kicad;
            let real = found
                .canonicalize()
                .map_err(|e| format!("{}: {e}", found.display()))?;
            for engine in kicad::engines(&kicad::NETLIST) {
                let source = real.with_file_name(engine);
                if source.is_file() {
                    let file = folder.join(engine);
                    std::fs::copy(&source, &file)
                        .map_err(|e| format!("{}: {e}", source.display()))?;
                    read.push((
                        format!("provider/{engine}"),
                        super::verification::file_sha256(&file)?,
                    ));
                }
            }
        }
        let to = if matches!(program.as_str(), "iverilog" | "vvp") {
            let bin = folder.join("bin");
            std::fs::create_dir_all(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
            let helpers = lince_worker::tool::icarus::helpers(&found)?;
            let layout = lince_worker::tool::icarus::HELPERS
                .iter()
                .find(|layout| helpers.ends_with(layout))
                .ok_or_else(|| format!("unknown Icarus layout at {}", helpers.display()))?;
            let dest = folder.join(layout);
            if !dest.exists() {
                std::fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
                let mut entries = std::fs::read_dir(&helpers)
                    .and_then(|entries| entries.collect::<Result<Vec<_>, _>>())
                    .map_err(|e| format!("{}: {e}", helpers.display()))?;
                entries.sort_by_key(|entry| entry.file_name());
                for entry in entries {
                    if entry.path().is_file() {
                        let file = dest.join(entry.file_name());
                        std::fs::copy(entry.path(), &file)
                            .map_err(|e| format!("{}: {e}", entry.path().display()))?;
                        read.push((
                            format!("provider/{layout}/{}", entry.file_name().to_string_lossy()),
                            super::verification::file_sha256(&file)?,
                        ));
                    }
                }
            }
            bin.join(program)
        } else {
            folder.join(program)
        };
        std::fs::copy(&found, &to)
            .map_err(|e| format!("{}: provider \"{program}\": {e}", case.path))?;
        read.push((
            format!("provider/{program}"),
            super::verification::file_sha256(&to)?,
        ));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("{}: {e}", to.display()))?;
        }
    }
    Ok(())
}

fn supplied(all: &[Case], chosen: &[Case]) -> Result<Vec<(Case, Vec<String>)>, String> {
    let mut out: Vec<(Case, Vec<String>)> = Vec::new();
    for case in chosen {
        place(all, chosen, case, None, &mut Vec::new(), &mut out)?;
    }
    Ok(out)
}

fn place(
    all: &[Case],
    chosen: &[Case],
    case: &Case,
    dependent: Option<&str>,
    path: &mut Vec<String>,
    out: &mut Vec<(Case, Vec<String>)>,
) -> Result<(), String> {
    if let Some((_, supplies)) = out.iter_mut().find(|(c, _)| c.name == case.name) {
        if let Some(d) = dependent
            && !supplies.is_empty()
            && !supplies.iter().any(|s| s == d)
        {
            supplies.push(d.to_owned());
        }
        return Ok(());
    }
    if path.contains(&case.name) {
        return Err(format!(
            "{}: its producers lead back to it ({} then {}): a case cannot supply its own input",
            case.path,
            path.join(" then "),
            case.name
        ));
    }
    path.push(case.name.clone());
    for producer in &case.after {
        let found = chosen
            .iter()
            .chain(all)
            .find(|c| c.name == *producer)
            .ok_or_else(|| format!("{}: after \"{producer}\" names no bundled case", case.path))?;
        let selected = chosen.iter().any(|c| c.name == *producer);
        let named = case.name.clone();
        place(
            all,
            chosen,
            found,
            (!selected).then_some(named.as_str()),
            path,
            out,
        )?;
    }
    path.pop();
    out.push((
        case.clone(),
        dependent.map(|d| vec![d.to_owned()]).unwrap_or_default(),
    ));
    Ok(())
}

fn unverified<'a>(case: &'a Case, results: &[serde_json::Value]) -> Option<&'a str> {
    case.after
        .iter()
        .find(|producer| {
            !results.iter().any(|r| {
                r["case"].as_str() == Some(producer.as_str()) && r["passed"].as_bool() == Some(true)
            })
        })
        .map(String::as_str)
}

fn write_bundled(dir: &Path, case: &Case) -> Result<PathBuf, String> {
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
    Ok(file)
}

fn mint_grants(
    backend: &crate::backend::Backend,
    case: &Case,
    data_dir: &Path,
) -> Result<(), String> {
    use engine::file_grants::{Mode, Origin, Scope};
    if case.grants.is_empty() {
        return Ok(());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let home = home
        .filter(|h| made_here(&h.join("x")))
        .ok_or("a case's grants are made only in the driver's scratch HOME")?;
    let mut granted = Vec::new();
    for grant in &case.grants {
        let path = home.join(&grant.path);
        let mode = match grant.mode {
            case::GrantMode::Read => Mode::Read,
            case::GrantMode::Write | case::GrantMode::Unpacked => Mode::ReadWrite,
            case::GrantMode::Create => Mode::Create,
        };
        match grant.mode {
            case::GrantMode::Read | case::GrantMode::Write if !path.exists() => {
                return Err(format!(
                    "{}: grant {} \"{}\" has nothing to open: the case needs its own copy of that input, prepared before it runs",
                    case.path,
                    grant.mode.word(),
                    grant.path
                ));
            }
            case::GrantMode::Create if path.exists() => {
                return Err(format!(
                    "{}: grant create \"{}\" already exists: a create grant names one new file",
                    case.path, grant.path
                ));
            }
            _ => {}
        }
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        if grant.mode == case::GrantMode::Unpacked {
            std::fs::create_dir(&path)
                .map_err(|e| format!("Cannot prepare {} · {e}", grant.path))?;
        }
        let scope = if path.is_dir() {
            Scope::Folder
        } else {
            Scope::File
        };
        let token = backend
            .cell()
            .engine
            .file_grants
            .mint(&path, mode, scope, Origin::Picked, true)
            .map_err(|e| {
                format!(
                    "{}: grant {} \"{}\": {e}",
                    case.path,
                    grant.mode.word(),
                    grant.path
                )
            })?;
        let covers = if scope == Scope::Folder {
            "folder"
        } else {
            "file"
        };
        granted.push(json!({
            "mode": grant.mode.word(),
            "path": grant.path,
            "source": token.source(""),
            "scope": covers,
        }));
    }
    let manifest = data_dir.join("grants.json");
    std::fs::write(&manifest, format!("{:#}", json!(granted)))
        .map_err(|e| format!("{}: {e}", manifest.display()))?;
    Ok(())
}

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

pub fn data_cell(o: &Options) -> Option<PathBuf> {
    o.one.as_ref()?;
    let case = case::read(o.cases.first()?).ok()?;
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    Some(home.join(case.data?).join("cell"))
}

fn data_config(config: &Config, case: &Case) -> Result<Config, String> {
    let Some(folder) = &case.data else {
        return Ok(config.clone());
    };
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

fn survey_origin(config: &Config, case: &Case) -> Result<(), String> {
    if case.data.is_none() {
        return Ok(());
    }
    fn count(dir: &Path, files: &mut u64, bytes: &mut u64) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                count(&entry.path(), files, bytes);
            } else if kind.is_file() {
                *files += 1;
                *bytes += entry.metadata().map_or(0, |m| m.len());
            }
        }
    }
    let (mut files, mut bytes) = (0, 0);
    for root in [config.cell_dir(), config.scene_dir()] {
        count(&root, &mut files, &mut bytes);
    }
    let path = config.data_dir.join(super::run::ORIGIN);
    std::fs::write(
        &path,
        json!({
            "pid": std::process::id(),
            "case": case.name,
            "journal": { "files": files, "bytes": bytes },
        })
        .to_string(),
    )
    .map_err(|e| format!("{}: {e}", path.display()))
}

fn one(config: &Config, o: &Options) -> Result<(serde_json::Value, bool), String> {
    let file = o
        .cases
        .first()
        .ok_or("drive --one runs exactly one case file")?;
    let mut case = case::read(file)?;
    if let Ok(expected) = std::env::var("LINCE_DRIVER_RECIPE_SHA256")
        && expected != case.source_sha256
    {
        return Err("The case changed after it was selected.".into());
    }
    let installation = if case.offline {
        match offline::begin(&mut case) {
            Ok(image) => Some(image),
            Err(reason) => {
                let refused = json!({"case":case.name,"passed":false,"refused":true,"failure":{"reason":reason}});
                std::fs::write(config.data_dir.join("result.json"), format!("{refused:#}"))
                    .map_err(|e| format!("cannot write the offline refusal · {e}"))?;
                return Ok((refused, false));
            }
        }
    } else {
        None
    };
    if o.patient {
        case.patience = 0.0;
    }
    super::ailuros_project::workload::instrument(o.instrumented);
    for line in &mut case.steps {
        if let case::Step::CompareBoards { warm } = &mut line.step {
            *warm = o.temperature != Temperature::Cold;
        }
    }
    if o.temperature == Temperature::Mixed && measured(&case) {
        let prelude = case::parse("cases/background-room", BACKGROUND_PRELUDE)?;
        let own = std::mem::take(&mut case.steps);
        case.steps = prelude.steps.into_iter().chain(own).collect();
    }
    let program = data_config(config, &case)?;
    survey_origin(&program, &case)?;
    let mut staged = prepare(&program, &case)?;
    if o.temperature == Temperature::Mixed && measured(&case) {
        staged.push((
            "background-room".into(),
            super::verification::sha256(BACKGROUND_PRELUDE.as_bytes()),
        ));
    }
    let provider = if case.scripted_provider {
        let provider = super::provider::Scripted::start()?;
        provider.fill(&mut case);
        Some(provider)
    } else {
        None
    };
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
    drop(provider);
    let mut result = match ran {
        Ok(mut record) => record.get_mut("drive").map(serde_json::Value::take).filter(|d| !d.is_null()).unwrap_or_else(|| json!({ "case": case.name, "file": case.path, "passed": false, "failure": { "file": case.path, "reason": "the window run gave no record of the case" } })),
        Err(e) => json!({ "case": case.name, "file": case.path, "passed": false, "failure": { "file": case.path, "reason": format!("the program did not run: {e}") } }),
    };
    if measured(&case) {
        result["measurement"] = json!({
            "optimized": !cfg!(debug_assertions),
            "measure": cfg!(feature = "measure"),
            "heap_audit": cfg!(feature = "heap-audit"),
            "test_clock": cfg!(feature = "test-clock"),
            "host": o.host.word(),
            "period_ns": crate::window::DRIVE_PERIOD_NS,
            "threads": CASE_BACKEND_THREADS,
            "worker_limits": super::cost::worker_limits(),
            "instrumented": o.instrumented,
            "jemalloc": cfg!(feature = "jemalloc"),
            "placement_test": cfg!(feature = "placement-test"),
            "recipe": case.source_sha256,
            "divider": super::verification::sha256(super::ailuros_project::example_bytes()),
            "staged": staged,
        });
    }
    result["staged"] = json!(staged);
    if let Some(image) = installation {
        result["installation"] = image;
    }
    let passed = result
        .get("passed")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    std::fs::write(config.data_dir.join("result.json"), format!("{result:#}"))
        .map_err(|e| format!("cannot write the case's result: {e}"))?;
    Ok((result, passed))
}

const JOURNAL: &str = "journal.jsonl";

fn case_limit(limit: u64) -> Duration {
    Duration::from_secs(limit.saturating_sub(20).max(10))
}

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

fn pictures_dir(dir: &Path, case: &str) -> PathBuf {
    let text = dir.to_string_lossy();
    if text.contains("{case}") {
        PathBuf::from(text.replace("{case}", case))
    } else {
        dir.join(case)
    }
}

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

fn installation(dir: &Path) -> PathBuf {
    let mut name = dir.file_name().unwrap_or_default().to_os_string();
    name.push("-installation");
    dir.with_file_name(name)
}

mod inputs;
mod offline;

fn spawn(
    file: &Path,
    dir: &Path,
    case: &Case,
    o: &Options,
    temperature: Temperature,
) -> serde_json::Value {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            let reason = format!("cannot find this program to start the case: {e}");
            return json!({ "case": case.name, "file": file, "passed": false, "failure": { "file": file, "reason": reason } });
        }
    };
    spawn_as(&exe, None, file, dir, case, o, temperature)
}

fn spawn_as(
    exe: &Path,
    profile_at: Option<&Path>,
    file: &Path,
    dir: &Path,
    case: &Case,
    o: &Options,
    temperature: Temperature,
) -> serde_json::Value {
    let limit = case.limit.map_or(o.limit, |own| own.max(o.limit));
    let name = &case.name;
    let failed = |reason: String| json!({ "case": name, "file": file, "passed": false, "failure": { "file": file, "reason": reason } });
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
    command.arg("--limit").arg(limit.to_string());
    command.arg("--temperature").arg(temperature.word());
    if !o.instrumented {
        command.arg("--instrumentation").arg("off");
    }
    command.env("LINCE_DRIVER_RECIPE_SHA256", &case.source_sha256);
    command.arg(file).stdout(std::process::Stdio::null());
    let own = profile_at.map_or_else(|| profile_root(case, dir, o), Path::to_path_buf);
    let env = profile(&own);
    let bank = o.root.join("verified-inputs");
    let home = own.join("home");
    let received = if case.recipient {
        match inputs::supply(case, &bank, &home) {
            Ok(inputs) => inputs,
            Err(why) => return failed(why),
        }
    } else {
        Vec::new()
    };
    for (name, value) in env {
        command.env(name, value);
    }
    for var in ["NO_PROXY", "no_proxy"] {
        let mut hosts = std::env::var(var).unwrap_or_default();
        if !hosts.is_empty() {
            hosts.push(',');
        }
        hosts.push_str("127.0.0.1,localhost");
        command.env(var, hosts);
    }
    lince_stage::gpu::driver_env::remove_from(&mut command);
    if measured(case) {
        command.env_remove("LINCE_STAGE_PIPELINE_CACHE");
        command.env("LINCE_STAGE_CACHE_DIR", home.join(".cache/stage"));
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return failed(format!("the case's process did not start: {e}")),
    };
    let deadline = Instant::now() + Duration::from_secs(limit);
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
        (Some(mut result), status) if case.recipient => {
            result["received"] = json!(received);
            if result["passed"] == json!(true) {
                if !status.is_some_and(|code| code.success()) {
                    return failed(
                        "A recipient must finish successfully to supply its outputs.".into(),
                    );
                }
                let image = if case.offline {
                    match offline::compare(&result["installation"], &received) {
                        Ok(digest) => Some(digest),
                        Err(reason) => {
                            result["passed"] = json!(false);
                            result["failure"] = json!({"reason":reason});
                            return result;
                        }
                    }
                } else {
                    None
                };
                match inputs::collect(case, &home, &bank, image) {
                    Ok(delivered) => result["delivered"] = json!(delivered),
                    Err(why) => return failed(why),
                }
            }
            result
        }
        (Some(mut result), status) => {
            if result["passed"] == true && !status.is_some_and(|s| s.success()) {
                let reason = status.map_or_else(
                    || {
                        format!(
                            "the case took longer than {limit} s and was stopped after reporting"
                        )
                    },
                    |s| format!("the case failed after reporting ({s})"),
                );
                result["passed"] = json!(false);
                result["failure"] = json!({"file":file, "reason":reason});
            }
            result
        }
        (None, None) => without_result(
            name,
            file,
            &journal,
            format!("the case took longer than {limit} s and was stopped"),
        ),
        (None, Some(status)) => without_result(
            name,
            file,
            &journal,
            format!("the case's process ended without a result ({status})"),
        ),
    }
}

pub fn command(config: &Config, o: &Options) -> Result<(serde_json::Value, bool), String> {
    #[cfg(target_os = "linux")]
    let _ = rustix::thread::set_name(super::cost::DRIVER);
    if o.one.is_some() {
        return one(config, o);
    }
    if let (Some(expected), Some(actual)) =
        (o.revision.as_deref(), utils::build_info::stamped_revision())
        && expected != actual
    {
        return Err(format!(
            "the driver was built at {actual}, the report requested {expected}"
        ));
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
            let file = write_bundled(&dir, &case)?;
            cases.push((file, case));
        }
    }
    for file in &o.cases {
        let file = std::path::absolute(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let case = case::read(&file)?;
        cases.push((file, case));
    }
    let mut supplying: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    if cases.iter().any(|(_, c)| !c.after.is_empty()) {
        let chosen: Vec<Case> = cases.iter().map(|(_, c)| c.clone()).collect();
        let planned = supplied(&bundled()?, &chosen)?;
        let dir = root.join("cases");
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut ordered: Vec<(PathBuf, Case)> = Vec::with_capacity(planned.len());
        for (case, supplies) in planned {
            let file = match cases.iter().find(|(_, c)| c.name == case.name) {
                Some((file, _)) => file.clone(),
                None => write_bundled(&dir, &case)?,
            };
            if !supplies.is_empty() {
                supplying.insert(case.name.clone(), supplies);
            }
            ordered.push((file, case));
        }
        cases = ordered;
    }
    if o.list {
        let listed: Vec<serde_json::Value> = cases.iter().map(|(_, c)| json!({ "case": c.name, "file": c.path, "covers": c.covers, "tags": c.tags, "steps": c.steps.len(), "rules": rules.get(&c.name), "after": c.after, "supplies": supplying.get(&c.name) })).collect();
        let open = notes(&cases);
        let _ = std::fs::remove_dir_all(root);
        let report = json!({
            "cases": listed,
            "requirements": requirements::report(&rules, &[]),
            "notes": open,
            "verification": verification_report(o, &[])?,
        });
        o.write_report(&report)?;
        return Ok((report, true));
    }
    let binaries = if cases.iter().any(|(_, c)| measured(c)) {
        let candidate = offline::digest(Path::new("/proc/self/exe"))?;
        let baseline = o.baseline.as_deref().map(offline::digest).transpose()?;
        json!({"candidate_sha256": candidate, "baseline_sha256": baseline})
    } else {
        serde_json::Value::Null
    };
    let mut competing = super::cost::competing_jobs();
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
        if let Some(producer) = unverified(case, &results) {
            let reason = format!(
                "its input was not verified: {producer}, which supplies it, did not pass in this \
                 run"
            );
            eprintln!("lince-interface: {} refused: {reason}", case.name);
            results.push(json!({ "case": case.name, "file": file, "passed": false, "refused": true, "failure": { "file": file, "reason": reason } }));
            continue;
        }
        let dir = root.join(format!("case-{i}"));
        if let Err(e) = std::fs::create_dir_all(&dir) {
            results.push(json!({ "case": case.name, "file": file, "passed": false, "failure": { "file": file, "reason": format!("{}: {e}", dir.display()) } }));
            continue;
        }
        let measuring = measured(case);
        if measuring && let Some(baseline) = &o.baseline {
            let exe = std::env::current_exe().map_err(|e| e.to_string());
            let mut first: Option<serde_json::Value> = None;
            let report = super::trials::paired(o.trials, |version, trial, attempt| {
                let program = match (version, &exe) {
                    (super::trials::Version::Baseline, _) => baseline.clone(),
                    (super::trials::Version::Candidate, Ok(exe)) => exe.clone(),
                    (super::trials::Version::Candidate, Err(e)) => {
                        return json!({ "case": case.name, "passed": false, "failure": { "reason": format!("cannot find this program: {e}") } });
                    }
                };
                let word = version.word();
                let run = root.join(format!("case-{i}-a{attempt}-t{trial}-{word}"));
                let own = o
                    .root
                    .join(format!("profile-{}-{word}-a{attempt}-t{trial}", case.name));
                let own = (case.after.is_empty() && !case.recipient).then_some(own);
                if let Err(e) = std::fs::create_dir_all(&run) {
                    return json!({ "case": case.name, "passed": false, "failure": { "reason": format!("{}: {e}", run.display()) } });
                }
                if o.temperature != Temperature::Cold {
                    let priming = root.join(format!("case-{i}-a{attempt}-t{trial}-{word}-priming"));
                    let primed = std::fs::create_dir_all(&priming).map(|()| {
                        spawn_as(
                            &program,
                            own.as_deref(),
                            file,
                            &priming,
                            case,
                            o,
                            Temperature::Cold,
                        )
                    });
                    if !primed.as_ref().is_ok_and(|r| r["passed"] == json!(true)) {
                        return json!({ "case": case.name, "passed": false, "failure": { "reason": format!("the {} run's priming run failed", o.temperature.word()) } });
                    }
                }
                let home = own
                    .clone()
                    .unwrap_or_else(|| profile_root(case, &run, o))
                    .join("home");
                let started_with = cache_state(&home);
                competing.extend(super::cost::competing_jobs());
                let mut result =
                    spawn_as(&program, own.as_deref(), file, &run, case, o, o.temperature);
                competing.extend(super::cost::competing_jobs());
                result["cache_state"] = json!(started_with);
                result["temperature"] = json!(o.temperature.word());
                super::ailuros_project::workload::check_version(
                    case,
                    &mut result,
                    o.instrumented,
                    o.host == DriveHost::Headless,
                    version,
                );
                result["directory"] = json!(run);
                if version == super::trials::Version::Candidate && first.is_none() {
                    first = Some(result.clone());
                }
                result
            });
            let mut result = first.unwrap_or_else(|| json!({ "case": case.name, "file": file }));
            super::trials::finish(&mut result, report, file);
            result["rules"] = json!(rules.get(&case.name));
            results.push(result);
            continue;
        }
        if measuring && o.temperature != Temperature::Cold {
            let priming = root.join(format!("case-{i}-priming"));
            let primed = std::fs::create_dir_all(&priming)
                .map_err(|e| format!("{}: {e}", priming.display()))
                .map(|()| spawn(file, &priming, case, o, Temperature::Cold));
            let passed = primed.as_ref().is_ok_and(|r| r["passed"] == json!(true));
            if !passed {
                let why = match &primed {
                    Ok(r) => r
                        .pointer("/failure/reason")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("it did not pass")
                        .to_owned(),
                    Err(e) => e.clone(),
                };
                let reason = format!(
                    "the {} run's priming run failed: {why}",
                    o.temperature.word()
                );
                results.push(json!({ "case": case.name, "file": file, "passed": false, "failure": { "file": file, "reason": reason } }));
                continue;
            }
        }
        let started_with = cache_state(&profile_root(case, &dir, o).join("home"));
        let mut result = spawn(file, &dir, case, o, o.temperature);
        if measuring {
            result["cache_state"] = json!(started_with);
            result["temperature"] = json!(o.temperature.word());
        }
        super::ailuros_project::workload::check(
            case,
            &mut result,
            o.instrumented,
            o.host == DriveHost::Headless,
        );
        if o.stopped() {
            stopped = true;
            break;
        }
        result["rules"] = json!(rules.get(&case.name));
        result["directory"] = json!(dir);
        if let Some(dependents) = supplying.get(&case.name) {
            result["supplies"] = json!(dependents);
        }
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
    if !rules.is_empty() && !o.cases.is_empty() {
        check_recipes(&cases, &mut results, &bundled()?);
    }
    let tied = requirements::report(&rules, &results);
    let reproduce = reproduced(&cases, &results);
    let phases = super::cost::phases(&results);
    let cost = (!phases.is_empty() || o.reference.is_some()).then(|| {
        let frozen = frozen(&cases, &results, &o.root, o.temperature);
        competing.extend(super::cost::competing_jobs());
        competing.sort();
        competing.dedup();
        let mut here = super::cost::installation(&frozen);
        here["host"] = json!(o.host.word());
        here["instrumented"] = json!(o.instrumented);
        here["binaries"] = binaries.clone();
        let mut record = super::cost::verdict(&here, o.reference.as_deref(), &phases, &competing);
        record["binaries"] = binaries;
        if stopped || failed != 0 || results.len() != cases.len() {
            record["state"] = json!("open");
            if let Some(reasons) = record["open"].as_array_mut() {
                reasons.push(json!("a case failed or did not complete"));
            }
        }
        record
    });
    let report = json!({
        "suite": o.suite,
        "patient": o.patient,
        "host": o.host.word(),
        "passed": results.len() - failed,
        "failed": failed,
        "total": cases.len(),
        "stopped": stopped,
        "cases": results,
        "requirements": tied,
        "cost": cost,
        "workloads": super::ailuros_project::workload::gathered(&results),
        "instrumentation": if o.instrumented { "on" } else { "off" },
        "verification": verification_report(o, &results)?,
        "reproduce": reproduce,
        "notes": notes(&cases),
        "ms": started.elapsed().as_secs_f64() * 1e3,
        "kept": keep.then(|| root.clone()),
    });
    o.write_report(&report)?;
    if !keep {
        let _ = std::fs::remove_dir_all(root);
    }
    Ok((report, failed == 0 && !stopped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_performance_suites_report_their_own_evidence() {
        let scratch = tempfile::tempdir().unwrap();
        let revision = option_env!("LINCE_REVISION").unwrap_or("r2");
        for tag in [
            "ailuros-timing",
            "ailuros-workspace",
            "ailuros-scale",
            "ailuros-authoring-cost",
        ] {
            let path = scratch.path().join(format!("{tag}.json"));
            let args = [
                "--list",
                "--suite",
                tag,
                "--revision",
                revision,
                "--report",
                path.to_str().unwrap(),
            ];
            let options = parse_options(&mut args.into_iter().map(str::to_owned)).unwrap();
            let (report, ok) = command(&Config::product(options.data_dir()), &options).unwrap();
            assert!(ok);
            let saved: serde_json::Value =
                serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            assert_eq!(saved, report);
            let tally = &saved["verification"]["tally"];
            assert_eq!(tally["revision"], revision);
            assert_eq!(tally["items"].as_object().unwrap().len(), 365);
            assert_eq!(
                tally["items"]["Workbench.lingua#dffa8452f3d9"]["required"],
                7
            );
            assert_eq!(
                tally["items"]["Workbench.lingua#dffa8452f3d9"]["complete"],
                false
            );
        }
    }

    #[test]
    fn reproduction_pins_the_selected_recipe_and_the_staged_bytes() {
        use crate::driver::{ailuros_project::kicad, parts::samples, verification::sha256};
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("parts.case");
        let source = "case parts\nlibrary \"parts\" upstream\nkey Tab\n";
        std::fs::write(&file, source).unwrap();
        let case = case::read(&file).unwrap();
        let dir = root.path().join("parts");
        samples::place(&dir, true).unwrap();
        let mut staged = samples::manifest(&dir, true).unwrap();
        let pcb = root.path().join("pcb");
        staged.extend(kicad::place_sample(&pcb).unwrap());
        let result = json!({"case":"parts","passed":true,"staged":staged});

        let sql = std::fs::read(dir.join("parts.sqlite")).unwrap();
        std::fs::write(dir.join("parts.sqlite"), b"later").unwrap();
        std::fs::write(&file, "case changed\nkey Tab\n").unwrap();
        assert_ne!(case::read(&file).unwrap().source_sha256, case.source_sha256);
        let rows = reproduced(&[(file, case)], &[result]);
        let row = &rows[0];
        assert_eq!(row["recipe"]["sha256"], json!(sha256(source.as_bytes())));
        let reads = row["read"].as_array().unwrap();
        let recorded =
            |key: &str| reads.iter().find(|r| r["input"] == key).unwrap()["sha256"].clone();
        assert_eq!(recorded("parts/parts.sqlite"), json!(sha256(&sql)));
        assert_ne!(recorded("parts/parts.sqlite"), json!(sha256(b"later")));
        let symbol = "symbols/Lince_Passive.kicad_sym";
        assert_eq!(
            recorded(&format!("parts/{symbol}")),
            json!(sha256(&std::fs::read(dir.join(symbol)).unwrap()))
        );
        for name in [
            "divider.kicad_prl",
            "_autosave-divider.kicad_sch",
            "divider.kicad_sch",
        ] {
            assert_eq!(
                recorded(&format!("KiCad/{name}")),
                json!(sha256(&std::fs::read(pcb.join(name)).unwrap()))
            );
        }
        assert!(
            reads
                .iter()
                .all(|r| r["sha256"].as_str().unwrap().len() == 64)
        );
    }

    #[test]
    fn a_recipient_installation_lies_beside_its_case_and_outside_the_data_directory() {
        let run = std::env::temp_dir().join("lince-drive-1-2");
        let dir = run.join("case-9");
        let own = installation(&dir);
        assert_eq!(own, run.join("case-9-installation"));
        assert!(made_here(&own.join("home")));
        let owner = own.join("home").join(".config").join("lince");
        crate::config::check_separate(&dir, Some(&owner)).expect("the installation is separate");
        assert!(
            crate::config::check_separate(&dir, Some(&dir.join("home/.config/lince"))).is_err(),
            "a HOME inside the case directory overlaps the program's data"
        );
    }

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
        for suite in ["2d", "3d", "2d,3d"] {
            assert_eq!(args(&["--suite", suite]).unwrap().host, DriveHost::Headless);
            assert!(args(&["--suite", suite, "--host", "null"]).is_err());
        }
        assert_eq!(
            args(&["--suite", "workspace"]).unwrap().host,
            DriveHost::Null
        );
        assert_eq!(args(&["--suite", "edit"]).unwrap().host, DriveHost::Null);
        let o =
            args(&["--suite", "edit", "--host", "headless", "--keep", "a.case"]).expect("options");
        assert_eq!(
            (o.suite.as_deref(), o.host, o.keep, o.cases.len()),
            (Some("edit"), DriveHost::Headless, true, 1)
        );
        assert!(o.data_dir().starts_with(&tmp) && made_here(&o.data_dir().join("case-0")));
        let o = args(&[
            "--suite",
            "ailuros",
            "--tests",
            "t.log",
            "--revision",
            "r2",
            "--needs",
            "logic, fmi",
        ])
        .expect("verification options");
        assert!(
            o.tests
                .as_deref()
                .is_some_and(|t| t.is_absolute() && t.ends_with("t.log"))
        );
        assert_eq!(
            (o.revision.as_deref(), o.needs.as_slice()),
            (Some("r2"), &["logic".to_owned(), "fmi".to_owned()][..])
        );
        assert!(args(&["--revision", " ", "a.case"]).is_err() && args(&["--tests"]).is_err());
        let grouped = args(&[
            "--suite", "ailuros", "--needs", "logic", "--needs", "silicon",
        ])
        .unwrap();
        assert_eq!(
            grouped.needs,
            vec!["logic".to_owned(), "silicon".to_owned()]
        );
        assert!(args(&["--suite", "ailuros", "--needs", "logic, "]).is_err());
        assert!(
            args(&["--report", "run.ailuros", "a.case"]).is_err(),
            "a report is never a project"
        );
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
        assert_eq!(o.reference, None);
        assert_eq!(
            (o.baseline.as_deref(), o.trials),
            (None, super::super::trials::TRIALS)
        );
        let o = args(&[
            "--suite",
            "ailuros-scale",
            "--baseline",
            "/b/lince-interface",
            "--trials",
            "7",
        ])
        .expect("a baseline");
        assert_eq!(
            (o.baseline.as_deref(), o.trials),
            (Some(Path::new("/b/lince-interface")), 7)
        );
        assert!(args(&["--suite", "ailuros-scale", "--trials", "0"]).is_err());
        assert!(args(&["--suite", "ailuros-scale", "--baseline"]).is_err());
        assert!(o.instrumented);
        let off = args(&["--suite", "ailuros-scale", "--instrumentation", "off"]).expect("off");
        assert!(!off.instrumented);
        assert!(args(&["--suite", "ailuros-scale", "--instrumentation", "maybe"]).is_err());
        let o = args(&[
            "--suite",
            "ailuros-scale",
            "--reference",
            "/r/reference.json",
        ])
        .expect("a reference");
        assert_eq!(o.reference.as_deref(), Some(Path::new("/r/reference.json")));
        assert!(args(&["--suite", "ailuros-scale", "--reference"]).is_err());
        assert_eq!(
            args(&["--suite", "ailuros-scale"])
                .expect("cold")
                .temperature,
            Temperature::Cold
        );
        let o = args(&["--suite", "ailuros-scale", "--temperature", "mixed"]).expect("mixed");
        assert_eq!(o.temperature, Temperature::Mixed);
        assert!(args(&["--suite", "ailuros-scale", "--temperature", "tepid"]).is_err());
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
        let r = without_result("x", file, "", "stopped".into());
        assert_eq!(r["failures"].as_array().map(Vec::len), Some(1));
        assert_eq!(r["failures"][0]["after_failure"], json!(false));
        assert_eq!(r["failure"]["reason"], json!("stopped"));
        assert!(
            case_limit(300) < Duration::from_secs(300) && case_limit(5) >= Duration::from_secs(10)
        );
    }

    #[test]
    fn the_gpu_selection_uses_the_bundled_pictures_and_completes_the_bench_journey() {
        let all = bundled().unwrap();
        let (chosen, rules) = select(&all, AILUROS_PAINTED).unwrap();
        unique_names(&chosen).unwrap();
        let names: Vec<_> = chosen.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names[0], requirements::MANDATORY);
        for name in [
            "protein_preview_spawn_update_remove",
            "edit_panel_usable_bounds",
            "edit_panel_usable_bounds_narrow",
            "ailuros_keys",
            "ailuros_narrow_layout",
            "ailuros_bench_views",
            "ailuros_native_bench",
            "ailuros_native_bench_reopen",
            "ailuros_firmware_pins",
            "ailuros_module_reassignment",
            "ailuros_component_behavior",
            "ailuros_component_behavior_reopen",
            "ailuros_service_options",
            "ailuros_member_inventory",
            "ailuros_member_inventory_reopen",
            "ailuros_component_orders",
            "ailuros_package_body",
            "ailuros_measured_logic",
            "ailuros_elastic_evidence",
            "ailuros_elastic_evidence_reopen",
            "ailuros_coupon_review",
            "ailuros_coupon_review_reopen",
            "ailuros_parts_review",
            "ailuros_parts_review_reopen",
            "ailuros_sheet_pods",
            "ailuros_sheet_pods_reopen",
            "ailuros_lamp_scope",
            "ailuros_thermal_support",
            "ailuros_thermal_support_reopen",
            "ailuros_coupled",
            "ailuros_coupled_reopen",
            "ailuros_board_routing",
            "ailuros_control_boundaries",
            "ailuros_power_path",
            "ailuros_base_motion",
            "ailuros_bench_firmware",
            "ailuros_operating_point",
            "ailuros_operating_point_reopen",
            "ailuros_housing",
            "ailuros_system",
            "ailuros_room_copy",
            "ailuros_room_copy_reopen",
            "ailuros_observation",
            "ailuros_observation_reopen",
            "ailuros_archive",
            "ailuros_logic_workbench",
        ] {
            assert!(names.contains(&name), "{name} missing from {names:?}");
        }
        assert!(
            !chosen.iter().any(measured),
            "timing needs its own selection"
        );
        let mut results: Vec<_> = names
            .iter()
            .map(|case| json!({"case": case, "passed": true}))
            .collect();
        let credited = |ran: &[serde_json::Value]| {
            requirements::report(&rules, ran)
                .as_array()
                .unwrap()
                .iter()
                .any(|rule| rule["id"] == "ailuros-native-bench" && rule["credited"] == true)
        };
        assert!(credited(&results));
        let i = names
            .iter()
            .position(|n| *n == "ailuros_native_bench")
            .unwrap();
        results[i]["steps"] = json!([{"detail":{"skipped":"requires a picture"}}]);
        assert!(!credited(&results));
        results[i]["steps"] = json!([]);
        results.retain(|r| r["case"] != "ailuros_native_bench_reopen");
        assert!(!credited(&results));
    }

    #[test]
    fn a_shortened_recipient_case_cannot_stand_in_for_the_bundled_one() {
        let all = bundled().unwrap();
        let (chosen, rules) = select(&all, AILUROS_PAINTED).unwrap();
        let mut cases: Vec<_> = chosen
            .into_iter()
            .filter(|c| c.name.starts_with("ailuros_native_bench"))
            .map(|c| (PathBuf::from(&c.path), c))
            .collect();
        assert_eq!(cases.len(), 2);
        let mut rows: Vec<_> = cases
            .iter()
            .map(|(_, c)| json!({"case": c.name, "passed": true}))
            .collect();
        check_recipes(&cases, &mut rows, &all);
        assert!(rows.iter().all(|r| r.get("uncredited").is_none()));
        cases[1].1 = case::parse(
            "short.case",
            "case ailuros_native_bench_reopen\nplace \"Ailuros Project\"\n",
        )
        .unwrap();
        check_recipes(&cases, &mut rows, &all);
        assert_eq!(rows[1]["passed"], true);
        assert!(rows[1]["uncredited"].is_string());
        let report = requirements::report(&rules, &rows);
        assert!(
            report
                .as_array()
                .unwrap()
                .iter()
                .any(|rule| rule["id"] == "ailuros-native-bench" && rule["credited"] == false)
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
        let (park, _) = select(&all, "park").expect("park");
        assert_eq!(
            park.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            [
                requirements::MANDATORY,
                "edit_panel_usable_bounds_narrow",
                "geist_visit_replay_and_keep",
                "geist_scene_author_install_and_undo",
            ]
        );
        let (edit, _) = select(&all, "edit").expect("edit");
        assert!(edit.iter().any(|c| c.name == "edit_panel_usable_bounds"));
        let (workspace, _) = select(&all, "workspace").expect("workspace");
        for name in ["workspace_gestures", "workspace_gestures_reopen"] {
            assert!(workspace.iter().any(|c| c.name == name));
            assert!(edit.iter().any(|c| c.name == name));
        }
        assert!(select(&all, "nothing-tagged-so").is_err());
        let (_, rules) = select(&all, "all").expect("the whole suite");
        for tied in rules.values().flatten() {
            let stated_in = if tied["record_uid"] == json!("r_3GWVNS7CR7DSMGT4NQ26GKJ8D3") {
                requirements::AILUROS_RECORDS
            } else {
                lingua::LINCE_RECORDS
            };
            assert_eq!(tied["source"], json!(stated_in), "{tied}");
        }
        for tag in [
            "2d",
            "3d",
            "lifecycle",
            "components",
            "showoff",
            "stress",
            "resources",
            "geist",
            "fiote",
            "ailuros-scale",
            "ailuros-workspace",
            "ailuros-authoring-cost",
            "ailuros-timing",
            "ailuros-provider",
            "ailuros-kicad",
            "ailuros-installed",
        ] {
            assert!(
                select(&all, tag)
                    .is_ok_and(|(chosen, rules)| !chosen.is_empty() && rules.is_empty()),
                "{tag}"
            );
        }
    }

    #[test]
    fn the_ailuros_selection_ties_the_fast_suite_then_runs_the_journeys_last() {
        let all = bundled().expect("every bundled case reads");
        let (chosen, rules) = select(&all, AILUROS).expect("the Ailuros selection may start");
        assert_eq!(rules[requirements::MANDATORY].len(), 2);
        assert!(rules.contains_key("edit_panel_usable_bounds"));
        let names: Vec<&str> = chosen.iter().map(|c| c.name.as_str()).collect();
        assert!(!names.contains(&"ailuros_tools_provider"), "{names:?}");
        assert!(!names.contains(&"ailuros_physical_provider"), "{names:?}");
        assert!(!names.contains(&"ailuros_fmu"), "{names:?}");
        assert!(!names.contains(&"ailuros_fmu_reopen"), "{names:?}");
        assert!(!names.contains(&"ailuros_package_repeat"), "{names:?}");
        assert!(!names.contains(&"ailuros_kicad_check"), "{names:?}");
        let (whole, _) = select(&all, "all").expect("the whole suite");
        assert!(
            whole.iter().all(|c| c.providers.is_empty()),
            "no provider case in all"
        );
        assert_eq!(
            names[0],
            requirements::MANDATORY,
            "the Protein case runs first"
        );
        let fast = [
            "ailuros_sandbox",
            "ailuros_sandbox_reopen",
            "ailuros_project_round_trip",
            "ailuros_project_reopen",
            "ailuros_native_bench",
            "ailuros_native_bench_reopen",
            "ailuros_bench_rewire",
            "ailuros_bench_clock",
            "ailuros_bench_staging",
            "ailuros_board_edit",
            "ailuros_narrow_layout",
            "ailuros_component_behavior",
            "ailuros_component_behavior_reopen",
            "ailuros_simulation_detail",
            "ailuros_simulation_detail_reopen",
            "ailuros_independent_build",
            "ailuros_independent_build_reopen",
            "ailuros_recovery",
            "ailuros_castle_views",
            "ailuros_project_views",
            "ailuros_new_part",
            "ailuros_new_part_reopen",
            "ailuros_new_component",
            "ailuros_new_component_reopen",
            "ailuros_keys",
            "ailuros_units",
            "ailuros_edit_in_ide",
            "ailuros_bracket_part",
            "ailuros_sketch",
            "ailuros_solids",
            "ailuros_mount_study",
            "ailuros_material_assign",
            "ailuros_material_evidence",
            "ailuros_coupon_assignment",
            "ailuros_coupon_assignment_reopen",
            "ailuros_material_grade",
            "ailuros_material_grade_reopen",
            "ailuros_assembly",
            "ailuros_assembly_nested",
            "ailuros_measured_board",
            "ailuros_connector_clearance",
            "ailuros_connector_clearance_reopen",
            "ailuros_parts_library",
            "ailuros_parts_library_reopen",
            "ailuros_unpack_conflict",
            "ailuros_schema1_conversion",
            "ailuros_kicad_capture",
            "ailuros_dependencies",
            "ailuros_kept_result",
            "ailuros_kept_result_reopen",
            "ailuros_independent_handoff",
            "ailuros_independent_handoff_reopen",
            "ailuros_delivery",
            "ailuros_workshop_delivery",
            "ailuros_unpack",
            "ailuros_unpack_reopen",
            "ailuros_draft_crash",
            "ailuros_draft_recover",
            "ailuros_open_example",
            "ailuros_packaged_study",
            "ailuros_connectors",
            "ailuros_swap_polarity",
            "ailuros_replacement",
            "ailuros_release",
            "ailuros_release_reopen",
            "ailuros_loaded_probe",
            "ailuros_loaded_probe_reopen",
            "ailuros_blank_project",
            "ailuros_blank_project_reopen",
            "ailuros_blank_project_recovered",
            "ailuros_protoboard",
            "ailuros_access",
            "ailuros_bench_views",
            "ailuros_requirements",
            "ailuros_laboratory_offers",
            "ailuros_energy_balance",
        ];
        assert_eq!(
            &names[1..=fast.len()],
            &fast,
            "the fast cases in bundled order"
        );
        assert_eq!(
            &names[fast.len() + 1..],
            &[
                "ailuros_solid_exchange",
                "ailuros_finished_plate",
                "ailuros_commodity",
                "ailuros_commodity_reopen",
                "ailuros_commodity_sheet",
                "ailuros_commodity_lamp",
                "ailuros_commodity_lamp_reopen",
                "ailuros_custom",
                "ailuros_custom_reopen",
                "ailuros_logic_workbench",
                "ailuros_room_copy",
                "ailuros_room_copy_reopen",
                "ailuros_observation",
                "ailuros_observation_reopen",
                "ailuros_archive",
                "ailuros_system",
                "ailuros_housing",
                "ailuros_operating_point",
                "ailuros_operating_point_reopen",
                "ailuros_bench_firmware",
                "ailuros_power_path",
                "ailuros_base_motion",
                "ailuros_control_boundaries",
                "ailuros_board_routing",
                "ailuros_coupled",
                "ailuros_coupled_reopen",
                "ailuros_thermal_support",
                "ailuros_thermal_support_reopen",
                "ailuros_lamp_scope",
                "ailuros_sheet_pods",
                "ailuros_sheet_pods_reopen",
                "ailuros_parts_review",
                "ailuros_parts_review_reopen",
                "ailuros_coupon_review",
                "ailuros_coupon_review_reopen",
                "ailuros_elastic_evidence",
                "ailuros_elastic_evidence_reopen",
                "ailuros_measured_logic",
                "ailuros_package_body",
                "ailuros_component_orders",
                "ailuros_member_inventory",
                "ailuros_member_inventory_reopen",
                "ailuros_service_options",
                "ailuros_module_reassignment",
                "ailuros_firmware_pins"
            ],
            "the phase journeys and installed studies come last"
        );
        let mut once = names.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), names.len(), "no case runs twice");
        assert!(
            !names.contains(&"blink_room"),
            "the room is measured on its own"
        );
        let (everything, _) = select(&all, "all").expect("the whole suite");
        let run: Vec<&str> = everything.iter().map(|c| c.name.as_str()).collect();
        for case in fast {
            assert!(run.contains(&case), "{case} is in the fast interface run");
        }
        for apart in [
            "ailuros_solid_exchange",
            "ailuros_finished_plate",
            "ailuros_commodity",
            "ailuros_commodity_reopen",
            "ailuros_commodity_sheet",
            "ailuros_commodity_lamp",
            "ailuros_commodity_lamp_reopen",
            "ailuros_custom",
            "ailuros_custom_reopen",
            "ailuros_logic_workbench",
            "ailuros_room_copy",
            "ailuros_room_copy_reopen",
            "ailuros_observation",
            "ailuros_observation_reopen",
            "ailuros_archive",
            "ailuros_system",
            "ailuros_housing",
            "ailuros_operating_point",
            "ailuros_operating_point_reopen",
            "ailuros_bench_firmware",
            "ailuros_power_path",
            "ailuros_base_motion",
            "ailuros_control_boundaries",
            "ailuros_board_routing",
            "ailuros_coupled",
            "ailuros_coupled_reopen",
            "ailuros_thermal_support",
            "ailuros_thermal_support_reopen",
            "ailuros_lamp_scope",
            "ailuros_sheet_pods",
            "ailuros_sheet_pods_reopen",
            "ailuros_parts_review",
            "ailuros_parts_review_reopen",
            "ailuros_coupon_review",
            "ailuros_coupon_review_reopen",
            "ailuros_elastic_evidence",
            "ailuros_elastic_evidence_reopen",
            "ailuros_measured_logic",
            "ailuros_package_body",
            "ailuros_component_orders",
            "ailuros_member_inventory",
            "ailuros_member_inventory_reopen",
            "ailuros_service_options",
            "ailuros_module_reassignment",
            "ailuros_firmware_pins",
            "blink_room",
        ] {
            assert!(!run.contains(&apart), "{apart} stays out of the fast run");
        }
        let interface: Vec<&str> = all
            .iter()
            .filter(|c| c.tags.iter().any(|t| t == "interface"))
            .map(|c| c.name.as_str())
            .filter(|n| *n != requirements::MANDATORY)
            .collect();
        assert_eq!(run[0], requirements::MANDATORY);
        assert_eq!(
            &run[1..],
            &interface[..],
            "all runs the interface cases in order"
        );
        let (journeys, untied) = select(&all, AILUROS_JOURNEY).expect("the journeys' tag");
        assert!(untied.is_empty(), "a tag ties nothing");
        assert_ne!(journeys[0].name, requirements::MANDATORY);
        let tied = [
            ("ailuros_project_round_trip", "ailuros-project-format"),
            ("ailuros_native_bench", "ailuros-native-bench"),
            ("ailuros_component_behavior", "ailuros-component-behavior"),
            ("ailuros_simulation_detail", "ailuros-simulation-detail"),
            ("ailuros_independent_build", "ailuros-independence"),
        ];
        for case in all
            .iter()
            .filter(|c| c.name.starts_with("ailuros_") || c.name == "blink_room")
        {
            let expected: Vec<String> = tied
                .iter()
                .filter(|(name, _)| *name == case.name)
                .map(|(_, id)| (*id).to_string())
                .collect();
            assert_eq!(case.covers, expected, "{} covers", case.name);
        }
        for (case, id) in tied {
            let tie = rules
                .get(case)
                .and_then(|r| r.iter().find(|t| t["id"] == json!(id)))
                .unwrap_or_else(|| panic!("{case} is tied to {id}"));
            assert_eq!(tie["source"], json!(requirements::AILUROS_RECORDS), "{tie}");
            assert_eq!(
                tie["record_uid"],
                json!("r_3GWVNS7CR7DSMGT4NQ26GKJ8D3"),
                "{tie}"
            );
        }
        assert!(requirements::proposed().is_empty());
        requirements::activate_proposed().expect("every tie has its Record UID");
    }

    #[test]
    fn each_ailuros_workload_has_a_balanced_interval_in_an_executable_case() {
        let cases = bundled().expect("every case parses and closes its intervals");
        for id in super::super::ailuros_project::workload::WORKLOADS {
            assert!(
                cases.iter().any(|case| {
                    case.path.starts_with("cases/ailuros-")
                        && case.steps.iter().any(
                            |l| matches!(&l.step, case::Step::Workload(name, true) if name == id),
                        )
                }),
                "missing {id}"
            );
        }
    }

    #[test]
    fn each_accepted_knob_change_checks_the_painted_voltage_in_order() {
        use case::{State, Step};

        let cases = bundled().expect("every case parses");
        let bench = cases
            .iter()
            .find(|c| c.name == "ailuros_bench_timing")
            .unwrap();
        let mut readings = 0;
        for pair in bench.steps.windows(2) {
            let Step::Expect(target, State::Number(volts, tolerance)) = &pair[0].step else {
                continue;
            };
            if target.name != "Control reading" || !pair[0].text.starts_with("wait for ") {
                continue;
            }
            let expected = if readings % 2 == 0 {
                20.0 / 19.0
            } else {
                60.0 / 19.0
            };
            assert!(*tolerance <= 0.001 && (*volts - expected).abs() <= *tolerance);
            assert_eq!(pair[1].step, Step::Expect(target.clone(), State::Painted));
            readings += 1;
        }
        assert_eq!(readings, 100);
    }

    #[test]
    fn the_report_says_how_to_run_the_scale_case_and_what_it_leaves_open() {
        let all = bundled().expect("every bundled case reads");
        let with = |selection: &str| -> Vec<&'static str> {
            let (chosen, _) = select(&all, selection).expect("the selection may start");
            let listed: Vec<(PathBuf, Case)> = chosen
                .into_iter()
                .map(|c| (PathBuf::from(&c.path), c))
                .collect();
            notes(&listed)
        };
        let scale = with("ailuros-scale");
        assert_eq!(
            scale.len(),
            2,
            "the build it needs and the cost it leaves open"
        );
        assert!(
            scale[0].contains("--features test-clock") && scale[0].contains("--limit 900"),
            "{:?}",
            scale[0]
        );
        assert!(
            scale[1].starts_with("Cost:") && scale[1].contains("drive --reference FILE"),
            "{:?}",
            scale[1]
        );
        assert!(with(AILUROS).is_empty(), "no virtual clock, no open cost");
        assert!(with("all").is_empty());
    }

    #[test]
    fn ailuros_reopens_have_an_input_from_one_declared_producer_or_a_recovery_journal() {
        let all = bundled().unwrap();
        for case in all.iter().filter(|c| {
            c.path.starts_with("cases/ailuros-")
                && c.steps
                    .iter()
                    .any(|s| matches!(s.step, case::Step::Relaunch))
        }) {
            let previous: Vec<_> = all
                .iter()
                .filter(|c| case.after.contains(&c.name))
                .collect();
            if !case.recipient {
                assert!(case.data.is_some(), "{} needs a journal", case.name);
                assert_eq!(previous.len(), 1, "{}", case.name);
                assert!(!previous[0].recipient);
                assert_eq!(previous[0].data, case.data, "{}", case.name);
                continue;
            }
            assert!(case.input_grants().next().is_some(), "{}", case.name);
            for input in case.input_grants() {
                let providers: Vec<_> = previous
                    .iter()
                    .filter(|p| {
                        p.recipient
                            && p.grants
                                .iter()
                                .any(|g| g.mode != case::GrantMode::Read && g.path == input.path)
                    })
                    .collect();
                assert_eq!(providers.len(), 1, "{} needs {}", case.name, input.path);
                assert!(!case.offline || providers[0].offline, "{}", case.name);
            }
        }
    }

    #[test]
    fn a_case_runs_on_its_own_because_its_producers_run_first_in_the_same_run() {
        let all = bundled().expect("every bundled case reads");
        let named = |name: &str| -> Case {
            all.iter()
                .find(|c| c.name == name)
                .cloned()
                .unwrap_or_else(|| panic!("{name} is bundled"))
        };
        let producers = [
            (
                "ailuros_independent_handoff_reopen",
                "ailuros_independent_handoff",
            ),
            ("ailuros_kept_result_reopen", "ailuros_kept_result"),
            ("ailuros_blank_project_reopen", "ailuros_blank_project"),
            (
                "ailuros_blank_project_recovered",
                "ailuros_blank_project_reopen",
            ),
            ("ailuros_new_component_reopen", "ailuros_new_component"),
            ("ailuros_loaded_probe_reopen", "ailuros_loaded_probe"),
            ("ailuros_new_part_reopen", "ailuros_new_part"),
            (
                "ailuros_coupon_assignment_reopen",
                "ailuros_coupon_assignment",
            ),
            ("ailuros_sandbox_reopen", "ailuros_sandbox"),
            ("ailuros_project_reopen", "ailuros_project_round_trip"),
            ("ailuros_native_bench_reopen", "ailuros_native_bench"),
            (
                "ailuros_component_behavior_reopen",
                "ailuros_component_behavior",
            ),
            (
                "ailuros_independent_build_reopen",
                "ailuros_independent_build",
            ),
            ("ailuros_commodity_reopen", "ailuros_commodity"),
            ("ailuros_material_grade_reopen", "ailuros_material_grade"),
            ("ailuros_release_reopen", "ailuros_release"),
            (
                "ailuros_simulation_detail_reopen",
                "ailuros_simulation_detail",
            ),
            ("ailuros_commodity_lamp", "ailuros_simulation_detail"),
            ("ailuros_commodity_lamp_reopen", "ailuros_commodity_lamp"),
            ("ailuros_package_repeat", "ailuros_packaged_study"),
            ("ailuros_custom", "ailuros_commodity"),
            ("ailuros_custom_reopen", "ailuros_custom"),
            ("ailuros_room_copy_reopen", "ailuros_room_copy"),
            ("ailuros_observation_reopen", "ailuros_observation"),
            ("ailuros_fmu_reopen", "ailuros_fmu"),
            ("ailuros_operating_point_reopen", "ailuros_operating_point"),
            ("ailuros_coupled_reopen", "ailuros_coupled"),
            ("ailuros_thermal_support_reopen", "ailuros_thermal_support"),
            ("ailuros_coupon_review_reopen", "ailuros_coupon_review"),
            ("ailuros_parts_review", "ailuros_parts_library"),
            ("ailuros_parts_review_reopen", "ailuros_parts_review"),
            ("ailuros_sheet_pods_reopen", "ailuros_sheet_pods"),
            ("ailuros_parts_library_reopen", "ailuros_parts_library"),
            ("ailuros_draft_recover", "ailuros_draft_crash"),
            ("ailuros_unpack_reopen", "ailuros_unpack"),
            (
                "ailuros_connector_clearance_reopen",
                "ailuros_connector_clearance",
            ),
        ];
        for (dependent, producer) in producers {
            assert_eq!(named(dependent).after, [producer], "{dependent}");
        }
        for (i, case) in all.iter().enumerate() {
            for producer in &case.after {
                let at = all.iter().position(|c| c.name == *producer);
                assert!(at.is_some_and(|p| p < i), "{} after {producer}", case.name);
            }
        }
        for selection in ["all", AILUROS] {
            let (chosen, _) = select(&all, selection).expect("the selection may start");
            let planned = supplied(&all, &chosen).expect("the plan");
            let order: Vec<&str> = planned.iter().map(|(c, _)| c.name.as_str()).collect();
            let asked: Vec<&str> = chosen.iter().map(|c| c.name.as_str()).collect();
            assert_eq!(order, asked, "{selection} is unchanged");
            assert!(
                planned.iter().all(|(_, s)| s.is_empty()),
                "{selection} supplies nothing"
            );
        }

        let plan = |names: &[&str]| -> Vec<(String, Vec<String>)> {
            let chosen: Vec<Case> = names.iter().map(|n| named(*n)).collect();
            supplied(&all, &chosen)
                .expect("the plan")
                .into_iter()
                .map(|(c, s)| (c.name, s))
                .collect()
        };
        let owned = |name: &str, supplies: &[&str]| -> (String, Vec<String>) {
            (
                name.into(),
                supplies.iter().map(|s| s.to_string()).collect(),
            )
        };
        assert_eq!(
            plan(&["ailuros_custom"]),
            [
                owned("ailuros_commodity", &["ailuros_custom"]),
                owned("ailuros_custom", &[])
            ]
        );
        assert_eq!(
            plan(&["ailuros_blank_project_recovered"]),
            [
                owned("ailuros_blank_project", &["ailuros_blank_project_reopen"]),
                owned(
                    "ailuros_blank_project_reopen",
                    &["ailuros_blank_project_recovered"]
                ),
                owned("ailuros_blank_project_recovered", &[]),
            ]
        );
        assert_eq!(
            plan(&["ailuros_commodity_reopen", "ailuros_custom"]),
            [
                owned(
                    "ailuros_commodity",
                    &["ailuros_commodity_reopen", "ailuros_custom"]
                ),
                owned("ailuros_commodity_reopen", &[]),
                owned("ailuros_custom", &[]),
            ]
        );
        assert_eq!(
            plan(&["ailuros_project_reopen", "ailuros_project_round_trip"]),
            [
                owned("ailuros_project_round_trip", &[]),
                owned("ailuros_project_reopen", &[])
            ]
        );

        let read = |name: &str, source: &str| {
            case::parse(&format!("cases/{name}"), source).expect("the case reads")
        };
        let stray = read("x.case", "case x\nafter \"nowhere\"\nkey Tab\n");
        let e = supplied(&all, &[stray]).expect_err("an unknown producer");
        assert!(e.contains("after \"nowhere\" names no bundled case"), "{e}");
        let (a, b) = (
            read("a.case", "case a\nafter \"b\"\nkey Tab\n"),
            read("b.case", "case b\nafter \"a\"\nkey Tab\n"),
        );
        let e = supplied(&all, &[a, b]).expect_err("a cycle");
        assert!(e.contains("a case cannot supply its own input"), "{e}");

        let custom = named("ailuros_custom");
        let ran = |passed: bool| [json!({ "case": "ailuros_commodity", "passed": passed })];
        assert_eq!(unverified(&custom, &ran(true)), None);
        assert_eq!(unverified(&custom, &ran(false)), Some("ailuros_commodity"));
        assert_eq!(unverified(&custom, &[]), Some("ailuros_commodity"));
        assert_eq!(unverified(&named("ailuros_commodity"), &[]), None);
    }

    #[test]
    fn a_mixed_run_places_its_room_apart_and_each_temperature_names_its_caches() {
        let prelude = case::parse("cases/background-room", BACKGROUND_PRELUDE).expect("it reads");
        assert_eq!(prelude.steps[0].step, case::Step::BackgroundRoom);
        for line in prelude.steps.iter().skip(1) {
            assert!(
                line.text.contains("\"Ailuros Background Room\"")
                    || line.text.starts_with("type ")
                    || line.text.starts_with("emit \"ailuros-background-room\""),
                "{}",
                line.text
            );
        }
        let all = bundled().expect("every bundled case reads");
        let blink = all
            .iter()
            .find(|c| c.name == "blink_room")
            .expect("the room");
        let plain = all
            .iter()
            .find(|c| !measured(c) && !c.recipient)
            .expect("a plain case");
        let o = parse_options(&mut ["x.case"].iter().map(|s| s.to_string())).expect("options");
        let dir = o.root.join("case-0");
        assert_eq!(
            profile_root(blink, &dir, &o),
            o.root.join("profile-blink_room")
        );
        assert_eq!(profile_root(plain, &dir, &o), o.root);
        let cases = vec![(PathBuf::from(&blink.path), blink.clone())];
        let seen = |state: &str| vec![json!({ "case": "blink_room", "cache_state": state })];
        let warm = frozen(&cases, &seen("populated"), &o.root, Temperature::Warm);
        assert_eq!(warm.cases[0].1, blink.source_sha256);
        assert_eq!(
            (warm.cache_state.as_str(), warm.temperature),
            ("populated", "warm")
        );
        let cold = frozen(&cases, &seen("empty"), &o.root, Temperature::Cold);
        assert_eq!(
            (cold.cache_state.as_str(), cold.temperature),
            ("empty", "cold")
        );
        let unseen = frozen(&cases, &[], &o.root, Temperature::Cold);
        assert!(
            unseen.cache_state.starts_with("not observed"),
            "{}",
            unseen.cache_state
        );
    }

    #[test]
    fn only_cache_data_can_prime_a_warm_run() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        assert_eq!(cache_state(&home), "empty");
        let file = home.join(".cache/ailuros/meshes/product");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        assert_eq!(cache_state(&home), "empty");
        std::fs::write(&file, []).unwrap();
        assert_eq!(cache_state(&home), "empty");
        std::fs::write(&file, b"mesh").unwrap();
        assert_eq!(cache_state(&home), "populated");
    }

    #[test]
    fn an_unreadable_cache_is_neither_warm_nor_cold() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let cache = home.join(".cache");
        std::fs::write(&cache, b"not a directory").unwrap();
        assert_eq!(cache_state(&home), "unavailable");
        #[cfg(unix)]
        {
            std::fs::remove_file(&cache).unwrap();
            std::fs::create_dir(&cache).unwrap();
            std::os::unix::fs::symlink(&cache, cache.join("cycle")).unwrap();
            assert_eq!(cache_state(&home), "unavailable");
        }
    }

    #[test]
    fn two_bundled_cases_may_not_share_a_name() {
        let read = |name: &str, source: &str| {
            case::parse(&format!("cases/{name}"), source).expect("the case reads")
        };
        let doubled = [
            read("a.case", "case only_one\nkey Tab\n"),
            read("b.case", "case only_one\nkey Tab\n"),
        ];
        let e = unique_names(&doubled).expect_err("a duplicate name");
        assert!(
            e.contains("cases/a.case and cases/b.case are both named only_one"),
            "{e}"
        );
        assert!(unique_names(&doubled[..1]).is_ok());
        assert!(bundled().is_ok());
    }
}
