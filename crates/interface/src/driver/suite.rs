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
//! (`components`, `showoff`, `stress`, `resources`, `workspace`).
//!
//! **Shards** (`--shard I/N`): the I-th of N groups of the selected cases, for runs side by side
//! (CI's `cases.yml`). A stage's cases (the names that share `workspace_NNN` and its letter,
//! [`stage_of`]) always go together, since a later case of a stage may open what an earlier one
//! saved in the run's scratch HOME; the stages are spread so that the shards' step counts are as
//! even as they can be ([`shards`]). A shard runs its cases in the suite's order, in a run of its
//! own (its own temporary directory and scratch HOME). `--list` names each case's shard.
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
    /// `--shard I/N`: only the I-th (from 1) of N groups of the selected cases ([`shards`]).
    pub shard: Option<(usize, usize)>,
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
        shard: None,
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
            "--shard" => {
                let text = args.next().unwrap_or_default();
                o.shard = Some(shard_of(&text).ok_or_else(|| {
                    format!("drive: --shard needs I/N, 1 ≤ I ≤ N ≤ 1000 (not “{text}”)")
                })?);
            }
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

/// `I/N` of `--shard`: I from 1 to N, N from 1 to 1000.
fn shard_of(text: &str) -> Option<(usize, usize)> {
    let (i, n) = text.split_once('/')?;
    let i: usize = i.trim().parse().ok()?;
    let n: usize = n.trim().parse().ok()?;
    ((1..=n).contains(&i) && n <= 1_000).then_some((i, n))
}

/// The stage a case belongs to, for `--shard`: `workspace_` with the stage's number and its
/// letter (`workspace_005b_one_store`: `workspace_005b`; `workspace_003_004_bracket_example`:
/// `workspace_003`). A case named otherwise is a stage of its own.
pub fn stage_of(name: &str) -> &str {
    const WORKSPACE: &str = "workspace_";
    let Some(rest) = name.strip_prefix(WORKSPACE) else {
        return name;
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return name;
    }
    let mut end = WORKSPACE.len() + digits;
    let bytes = name.as_bytes();
    if bytes.get(end).is_some_and(u8::is_ascii_lowercase)
        && bytes.get(end + 1).is_none_or(|&b| b == b'_')
    {
        end += 1;
    }
    &name[..end]
}

/// `--shard`'s groups: for cases given by name and step count, in the suite's order, the shard
/// (from 0) of each, out of `n`. Every case of a stage ([`stage_of`]) is in the same shard; the
/// stages, heaviest first (the sum of their cases' steps, a case at least 1; of two as heavy, the
/// one first in the suite), each go to the shard with the fewest steps so far (of two, the first).
/// The same cases always give the same shards.
pub fn shards(cases: &[(&str, usize)], n: usize) -> Vec<usize> {
    // Each stage: its name, its steps, its first case.
    let mut stages: Vec<(&str, usize, usize)> = Vec::new();
    let mut stage_of_case = Vec::with_capacity(cases.len());
    for (i, (name, steps)) in cases.iter().enumerate() {
        let stage = stage_of(name);
        let at = match stages.iter().position(|s| s.0 == stage) {
            Some(at) => at,
            None => {
                stages.push((stage, 0, i));
                stages.len() - 1
            }
        };
        stages[at].1 += (*steps).max(1);
        stage_of_case.push(at);
    }
    let mut order: Vec<usize> = (0..stages.len()).collect();
    order.sort_by_key(|&s| (std::cmp::Reverse(stages[s].1), stages[s].2));
    let mut load = vec![0usize; n.max(1)];
    let mut shard_of_stage = vec![0usize; stages.len()];
    for s in order {
        let lightest = (0..load.len()).min_by_key(|&k| (load[k], k)).unwrap_or(0);
        load[lightest] += stages[s].1;
        shard_of_stage[s] = lightest;
    }
    stage_of_case
        .into_iter()
        .map(|s| shard_of_stage[s])
        .collect()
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
    (
        "fiote-request.case",
        include_str!("../../cases/fiote-request.case"),
    ),
    // The Workspace plan's cumulative replay of stages 001 to 005 (`--suite workspace`, stage
    // 005a), in this order: the reopened scene is the one the saved case wrote.
    (
        "workspace-showoff.case",
        include_str!("../../cases/workspace-showoff.case"),
    ),
    (
        "workspace-domains.case",
        include_str!("../../cases/workspace-domains.case"),
    ),
    (
        "workspace-physics-toggle.case",
        include_str!("../../cases/workspace-physics-toggle.case"),
    ),
    (
        "workspace-sand-customize.case",
        include_str!("../../cases/workspace-sand-customize.case"),
    ),
    (
        "workspace-scene-saved.case",
        include_str!("../../cases/workspace-scene-saved.case"),
    ),
    (
        "workspace-scene-reopened.case",
        include_str!("../../cases/workspace-scene-reopened.case"),
    ),
    (
        "workspace-bracket-example.case",
        include_str!("../../cases/workspace-bracket-example.case"),
    ),
    (
        "workspace-definition-import.case",
        include_str!("../../cases/workspace-definition-import.case"),
    ),
    // Stage 018: a coarse scene refined on demand (the Representation tree section).
    (
        "workspace-018-coarse-scene-refine.case",
        include_str!("../../cases/workspace-018-coarse-scene-refine.case"),
    ),
    // Stage 058a: the Laboratory's Workers page, two of B53's jobs as bounded workers.
    (
        "workspace-058a-bounded-workers.case",
        include_str!("../../cases/workspace-058a-bounded-workers.case"),
    ),
    // Stage 005b, in this order: the reopened store is the one the first case interrupted.
    (
        "workspace-005b-one-store.case",
        include_str!("../../cases/workspace-005b-one-store.case"),
    ),
    (
        "workspace-005b-one-store-reopened.case",
        include_str!("../../cases/workspace-005b-one-store-reopened.case"),
    ),
    (
        "workspace-068-board-rules.case",
        include_str!("../../cases/workspace-068-board-rules.case"),
    ),
    // Stage 044a: the time and event kernel on the Laboratory's events bench.
    (
        "workspace-044a-events-bench.case",
        include_str!("../../cases/workspace-044a-events-bench.case"),
    ),
    // Stage 032a's showcase: the Laboratory shelf's Block of clay.
    (
        "workspace-032a-block-of-clay.case",
        include_str!("../../cases/workspace-032a-block-of-clay.case"),
    ),
    // Stage 032: a collision proxy replaced under the Resting stone.
    (
        "workspace-032-collision-proxy.case",
        include_str!("../../cases/workspace-032-collision-proxy.case"),
    ),
    // Stage 034: two parts assembled around a constrained joint on the one store.
    (
        "workspace-034-constrained-joint.case",
        include_str!("../../cases/workspace-034-constrained-joint.case"),
    ),
    // Stage 062: a jointed part's finish edited and reopened, a failed finish named, and the
    // 200-part interference check by intervals.
    (
        "workspace-062-exact-finish.case",
        include_str!("../../cases/workspace-062-exact-finish.case"),
    ),
    // Stage 037: a character's arm and a crane posed by their end effectors, refused and undone.
    (
        "workspace-037-articulated-pose.case",
        include_str!("../../cases/workspace-037-articulated-pose.case"),
    ),
    // Stage 064: a structure from reusable parts; a door moved in plan and section, reopened.
    (
        "workspace-064-structure.case",
        include_str!("../../cases/workspace-064-structure.case"),
    ),
    // Stage 126: a rigid arm on a limited joint run, stepped, reset and replayed.
    (
        "workspace-126-jointed-body.case",
        include_str!("../../cases/workspace-126-jointed-body.case"),
    ),
    // Stage 033: a cave overhang and a protected passage carved in a field of bricks.
    (
        "workspace-033-cave-overhang.case",
        include_str!("../../cases/workspace-033-cave-overhang.case"),
    ),
    (
        "workspace-125-materials.case",
        include_str!("../../cases/workspace-125-materials.case"),
    ),
    (
        "workspace-128-clocks.case",
        include_str!("../../cases/workspace-128-clocks.case"),
    ),
    (
        "workspace-131-bus_trace.case",
        include_str!("../../cases/workspace-131-bus_trace.case"),
    ),
    (
        "workspace-132-device_ports.case",
        include_str!("../../cases/workspace-132-device_ports.case"),
    ),
    (
        "workspace-140-shared_area.case",
        include_str!("../../cases/workspace-140-shared_area.case"),
    ),
    (
        "workspace-141-mechanism.case",
        include_str!("../../cases/workspace-141-mechanism.case"),
    ),
    (
        "workspace-144-motion_replay.case",
        include_str!("../../cases/workspace-144-motion_replay.case"),
    ),
    // Stage 030a: counts by definition and mesh-measured quantities on the Quantities page.
    (
        "workspace-030a-quantities.case",
        include_str!("../../cases/workspace-030a-quantities.case"),
    ),
    // Stage 142: physical joints driving the B41 mechanism rig, switched between controllers.
    (
        "workspace-142-physical-rig.case",
        include_str!("../../cases/workspace-142-physical-rig.case"),
    ),
    // Stage 143: a selected interval captured, interrupted, reopened and replayed.
    (
        "workspace-143-capture.case",
        include_str!("../../cases/workspace-143-capture.case"),
    ),
    // Stage 063: a revisioned takeoff measured exactly by the kernel on the Exact takeoff page.
    (
        "workspace-063-exact-takeoff.case",
        include_str!("../../cases/workspace-063-exact-takeoff.case"),
    ),
    // Stage 067: B43's output net routed through a via from its schematic on Board routing.
    (
        "workspace-067-board-routing.case",
        include_str!("../../cases/workspace-067-board-routing.case"),
    ),
    (
        "workspace-183-ac_sweep.case",
        include_str!("../../cases/workspace-183-ac_sweep.case"),
    ),
    (
        "workspace-184-noise_band.case",
        include_str!("../../cases/workspace-184-noise_band.case"),
    ),
    (
        "workspace-185-capture_fft.case",
        include_str!("../../cases/workspace-185-capture_fft.case"),
    ),
    (
        "workspace-186-offline_circuit.case",
        include_str!("../../cases/workspace-186-offline_circuit.case"),
    ),
    (
        "workspace-187-live_circuit.case",
        include_str!("../../cases/workspace-187-live_circuit.case"),
    ),
    (
        "workspace-188-avr_gpio.case",
        include_str!("../../cases/workspace-188-avr_gpio.case"),
    ),
    (
        "workspace-189-hdl_part.case",
        include_str!("../../cases/workspace-189-hdl_part.case"),
    ),
    (
        "workspace-190-rf_ports.case",
        include_str!("../../cases/workspace-190-rf_ports.case"),
    ),
    (
        "workspace-069-fabrication.case",
        include_str!("../../cases/workspace-069-fabrication.case"),
    ),
    (
        "workspace-070-movement_module.case",
        include_str!("../../cases/workspace-070-movement_module.case"),
    ),
    (
        "workspace-072-powered_lamp.case",
        include_str!("../../cases/workspace-072-powered_lamp.case"),
    ),
    (
        "workspace-073-lamp_equivalent.case",
        include_str!("../../cases/workspace-073-lamp_equivalent.case"),
    ),
    (
        "workspace-075-adaptation.case",
        include_str!("../../cases/workspace-075-adaptation.case"),
    ),
    // Stage 056: two trail occurrences on one captured sequence, the shared budget exhausted,
    // every object released after the final expiry; ten trails at capacity inside the frame.
    (
        "workspace-056-trail-effect.case",
        include_str!("../../cases/workspace-056-trail-effect.case"),
    ),
    // Stage 057: one lamp action from the inspector, the sensor area, Fiote and a remapped key;
    // focus lost while the key is held replays nothing.
    (
        "workspace-057-action-binding.case",
        include_str!("../../cases/workspace-057-action-binding.case"),
    ),
    // Stage 058: two lamp behaviors on one capture; a trial discarded, a broken link repaired and
    // one variant adopted.
    (
        "workspace-058-compare-behaviors.case",
        include_str!("../../cases/workspace-058-compare-behaviors.case"),
    ),
    // Stage 059: the bracket against its independent volume, overconstrained and recovered, the
    // extrusion dragged, a sub-tolerance feature refused and the STEP fixture healed.
    (
        "workspace-059-dimensioned-solid.case",
        include_str!("../../cases/workspace-059-dimensioned-solid.case"),
    ),
    // Stage 060: a face reference followed through a resize, a split one repaired, the last of
    // ten features evaluated alone.
    (
        "workspace-060-face-references.case",
        include_str!("../../cases/workspace-060-face-references.case"),
    ),
    // Stage 061: a hatch's travel and detector driven from its CAD width, operated repeatedly, a
    // deleted parameter diagnosed and undone.
    (
        "workspace-061-bound-hatch.case",
        include_str!("../../cases/workspace-061-bound-hatch.case"),
    ),
    // Stage 065: a bounded IFC fixture read, compared with a cut list, reopened byte-identical,
    // its BCF issue located and its unsupported entities named.
    (
        "workspace-065-building-exchange.case",
        include_str!("../../cases/workspace-065-building-exchange.case"),
    ),
    // Stage 066: B43's saved net graph against an independent circuit, a crossing without a
    // junction, a terminal followed through the reopen.
    (
        "workspace-066-named-nets.case",
        include_str!("../../cases/workspace-066-named-nets.case"),
    ),
    // Stage 071: the divider and RC references on the native solver, cancel, stale, settled and
    // restored.
    (
        "workspace-071-small-circuit.case",
        include_str!("../../cases/workspace-071-small-circuit.case"),
    ),
    // Stage 074: an RC timer switched detailed → reduced → detailed in its pulse; a PWM drive
    // averaged.
    (
        "workspace-074-fidelity-handoff.case",
        include_str!("../../cases/workspace-074-fidelity-handoff.case"),
    ),
    // Stage 077: a model with wrong axes registered to measured points, a withheld check, missing
    // scale and collinear controls.
    (
        "workspace-077-measured-registration.case",
        include_str!("../../cases/workspace-077-measured-registration.case"),
    ),
    // Stage 078: a renamed and a deleted source element reviewed, repaired and adopted.
    (
        "workspace-078-model-refresh.case",
        include_str!("../../cases/workspace-078-model-refresh.case"),
    ),
    // Stage 078's reopen: the adopted revision on a canvas kept in the scratch HOME, then
    // reopened by a new process with the arch bound and the post fixed.
    (
        "workspace-078-model-refresh-saved.case",
        include_str!("../../cases/workspace-078-model-refresh-saved.case"),
    ),
    (
        "workspace-078-model-refresh-reopened.case",
        include_str!("../../cases/workspace-078-model-refresh-reopened.case"),
    ),
    // Stage 079: the bundled yard composed from attributed sources, inspected, accepted to a
    // fresh glTF and reopened.
    (
        "workspace-079-compose-local-place.case",
        include_str!("../../cases/workspace-079-compose-local-place.case"),
    ),
    // Stage 080: a capsule walked under a bridge and through an opening, stopped where only
    // imagery is, and the stacked spans inspected.
    (
        "workspace-080-composed-walk.case",
        include_str!("../../cases/workspace-080-composed-walk.case"),
    ),
    // Stage 081: a curated place's revision compared, adopted, undone, repaired and rejected.
    (
        "workspace-081-curated-revision.case",
        include_str!("../../cases/workspace-081-curated-revision.case"),
    ),
    // Stage 081's reopen: revision B adopted and a refresh to C left pending on a canvas kept in
    // the scratch HOME, then reopened by a new process, C adopted offline and undone.
    (
        "workspace-081-curated-revision-saved.case",
        include_str!("../../cases/workspace-081-curated-revision-saved.case"),
    ),
    (
        "workspace-081-curated-revision-reopened.case",
        include_str!("../../cases/workspace-081-curated-revision-reopened.case"),
    ),
    // Stage 082: a region's replacement previewed, cancelled, committed at both detail levels and
    // undone.
    (
        "workspace-082-region-replace.case",
        include_str!("../../cases/workspace-082-region-replace.case"),
    ),
    // Stage 083: a fragment cut across a source boundary, reopened offline and placed in a
    // fictional world as a shared instance and an editable copy.
    (
        "workspace-083-place-fragment.case",
        include_str!("../../cases/workspace-083-place-fragment.case"),
    ),
    (
        "workspace-116-wiring.case",
        include_str!("../../cases/workspace-116-wiring.case"),
    ),
    (
        "workspace-145-elasticity.case",
        include_str!("../../cases/workspace-145-elasticity.case"),
    ),
    // Stage 146: steady heat flow through the bounded slab against the analytic slab, the mesh
    // refined, radiation on the same face and two insulated faces refused.
    (
        "workspace-146-steady-heat.case",
        include_str!("../../cases/workspace-146-steady-heat.case"),
    ),
    // Stage 147: a cooling history against the lumped closed form, the step halved, a stale
    // source and a cancel refused, an insulated source heating by Q / (m cp).
    (
        "workspace-147-heat-history.case",
        include_str!("../../cases/workspace-147-heat-history.case"),
    ),
    // Stage 148: the slab switched to M6's lumped R–C during heating with its energy kept,
    // against the fine reference, refined back; a tight tolerance and Bi 0.2 refused.
    (
        "workspace-148-lumped-switch.case",
        include_str!("../../cases/workspace-148-lumped-switch.case"),
    ),
    // Stage 149: the argon dimer minimized by FIRE against 2^(1/6) σ and −1 ε, helium refused,
    // the iteration quota and a stop.
    (
        "workspace-149-argon-minimum.case",
        include_str!("../../cases/workspace-149-argon-minimum.case"),
    ),
    // Stage 149's reopen: the argon study run on a canvas kept in the scratch HOME, then
    // reopened by a new process with its last accepted report, input hash and limits.
    (
        "workspace-149-argon-minimum-saved.case",
        include_str!("../../cases/workspace-149-argon-minimum-saved.case"),
    ),
    (
        "workspace-149-argon-minimum-reopened.case",
        include_str!("../../cases/workspace-149-argon-minimum-reopened.case"),
    ),
    // Stage 150: Langevin argon's kinetic temperature at two steps against equipartition, the
    // represented amount independent of the sample, an unknown element and a small cube refused.
    (
        "workspace-150-argon-motion.case",
        include_str!("../../cases/workspace-150-argon-motion.case"),
    ),
    // Stage 151: an imported H₂⁺ result beside the two-orbital model and the published energy,
    // with its lineage; helium, 3 bohr and an unconverged import refused.
    (
        "workspace-151-h2plus-structure.case",
        include_str!("../../cases/workspace-151-h2plus-structure.case"),
    ),
    // Stage 152: the diabatic crossing and its input-uncertainty bounds against the Marcus
    // barrier; identical states, no reorganization and the inverted region refused.
    (
        "workspace-152-reaction-crossing.case",
        include_str!("../../cases/workspace-152-reaction-crossing.case"),
    ),
    // Stage 153: imported C-alpha positions scored on held-out 1UBQ residues, one sample and an
    // ensemble of two with its spread; an empty ensemble and a mismatched residue refused.
    (
        "workspace-153-conformation-score.case",
        include_str!("../../cases/workspace-153-conformation-score.case"),
    ),
    // Stage 154: the NSM-154/1 law held and unloaded against its analytic hold at three
    // steps, restarted from its printed history; out-of-law, quota and a cancel.
    (
        "workspace-154-relaxation-cycle.case",
        include_str!("../../cases/workspace-154-relaxation-cycle.case"),
    ),
    // Stage 154's reopen: the relaxation study run at 64 subdivisions and a run cancelled,
    // then reopened by a new process with the accepted result on coupon@1.
    (
        "workspace-154-relaxation-cycle-saved.case",
        include_str!("../../cases/workspace-154-relaxation-cycle-saved.case"),
    ),
    (
        "workspace-154-relaxation-cycle-reopened.case",
        include_str!("../../cases/workspace-154-relaxation-cycle-reopened.case"),
    ),
    // Stage 155: the bilinear cohesive law opened to separation against the fracture energy
    // under refinement, reloaded from its history; a discarded history refused.
    (
        "workspace-155-cohesive-opening.case",
        include_str!("../../cases/workspace-155-cohesive-opening.case"),
    ),
    // Stage 156: a blank pressed and released against PRESS-156/1, then pressed along the
    // drawing's accepted edge under two revisions; a feature without a revision refused.
    (
        "workspace-156-coupon-press.case",
        include_str!("../../cases/workspace-156-coupon-press.case"),
    ),
    // Stage 156's reopen: the drawing's plate-edge@2 pressed through the linked study, then
    // reopened by a new process with the result on its originating revision.
    (
        "workspace-156-coupon-press-saved.case",
        include_str!("../../cases/workspace-156-coupon-press-saved.case"),
    ),
    (
        "workspace-156-coupon-press-reopened.case",
        include_str!("../../cases/workspace-156-coupon-press-reopened.case"),
    ),
    // Stage 157: consolidation settlement against the series solution, then the
    // accepted corridor section with its survey; the survey gap and unknown soil refused.
    (
        "workspace-157-corridor-settlement.case",
        include_str!("../../cases/workspace-157-corridor-settlement.case"),
    ),
    // Stage 157's reopen, in this order: the corridor's section at 80 m studied with a 3 m soil
    // layer and saved, then reopened by a new process with its result and its fields.
    (
        "workspace-157-corridor-settlement-saved.case",
        include_str!("../../cases/workspace-157-corridor-settlement-saved.case"),
    ),
    (
        "workspace-157-corridor-settlement-reopened.case",
        include_str!("../../cases/workspace-157-corridor-settlement-reopened.case"),
    ),
    // Stage 158: stage 146's temperature field expanding a bar against α L ΔT at three
    // meshes; an incompatible structural extent refused before solving.
    (
        "workspace-158-thermal-expansion.case",
        include_str!("../../cases/workspace-158-thermal-expansion.case"),
    ),
    // Stage 159: the two-way thermoelastic ramp against the adiabatic strain, a forced
    // failed step retried from both solvers' last state; a terminal failure.
    (
        "workspace-159-thermoelastic-bar.case",
        include_str!("../../cases/workspace-159-thermoelastic-bar.case"),
    ),
    // Stage 160: channel flow against Poiseuille on two grids with its mass balance; a
    // failed convergence, a slip wall and the laminar range refused.
    (
        "workspace-160-laminar-channel.case",
        include_str!("../../cases/workspace-160-laminar-channel.case"),
    ),
    // Stage 161: the duct's receiver pressure against the standing mode at three
    // resolutions with its cost, and elsewhere in the duct; a receiver outside refused.
    (
        "workspace-161-acoustic-duct.case",
        include_str!("../../cases/workspace-161-acoustic-duct.case"),
    ),
    // Stage 106: draft Needs and tasks derived from the takeoff on the Draft work page.
    (
        "workspace-106-draft-work.case",
        include_str!("../../cases/workspace-106-draft-work.case"),
    ),
    (
        "workspace-115-prototype.case",
        include_str!("../../cases/workspace-115-prototype.case"),
    ),
    // Stage 014: typed ports in the Laboratory's native connection editor (fixture B42).
    (
        "workspace-014-typed-ports.case",
        include_str!("../../cases/workspace-014-typed-ports.case"),
    ),
    // Stage 019: geometry shared within a bounded working set (the Shared geometry section).
    (
        "workspace-019-shared-geometry.case",
        include_str!("../../cases/workspace-019-shared-geometry.case"),
    ),
    // Stage 046a: the Laboratory shelf's Cell garden.
    (
        "workspace-046a-cell-garden.case",
        include_str!("../../cases/workspace-046a-cell-garden.case"),
    ),
    // Stage 005c: the bracket assembly placed twice, a local override, its undo and reopening,
    // and a link to the canvas that selects both ways and copies no desktop scene.
    (
        "workspace-005c-assembly-pose-and-parent.case",
        include_str!("../../cases/workspace-005c-assembly-pose-and-parent.case"),
    ),
    // Stage 005d: two writers of the bracket assembly, moves that do not touch both landing, a
    // kept conflict, and a draft that waits while its authority cannot be reached.
    (
        "workspace-005d-second-writer.case",
        include_str!("../../cases/workspace-005d-second-writer.case"),
    ),
    // Stage 006: a device placed twice, each occurrence choosing its own inert behavior model;
    // a switch undone, one binding edited, an offline reopen and a stale selection.
    (
        "workspace-006-behavior-choice.case",
        include_str!("../../cases/workspace-006-behavior-choice.case"),
    ),
    // Stage 010: the bracket assembly hosted for an identified editor and, once allowed, a
    // restricted visitor; reconnecting to only what changed; delayed requests after revocation.
    (
        "workspace-010-invite.case",
        include_str!("../../cases/workspace-010-invite.case"),
    ),
    // Stage 011: the guest editor's cost shown before joining, decided under declared budgets;
    // the bytes moved agree with it; a move whose receipt is lost is applied once.
    (
        "workspace-011-join-cost.case",
        include_str!("../../cases/workspace-011-join-cost.case"),
    ),
    // Stage 015: an editor's pointer and a visitor's avatar, each seen from the other's own
    // view; a pointer that follows its frame and glides continuously over a lossy link; presence
    // ended by opting out, disconnecting and a lease, the scene unchanged.
    (
        "workspace-015-shared-presence.case",
        include_str!("../../cases/workspace-015-shared-presence.case"),
    ),
    // Stage 012: one placement of the bracket assembly delegated to Fiote (a scripted Actor),
    // which edits through the native operations; cancelled, out-of-scope, superseded, absent and
    // revoked requests change nothing, and the operator undoes, edits and reopens by hand.
    (
        "workspace-012-delegated-edit.case",
        include_str!("../../cases/workspace-012-delegated-edit.case"),
    ),
    // Stage 017: the context of a selection Fiote is given, read as the host and the visitor:
    // omitted coverage, an expired continuation, deltas, a delegated request carrying it, and
    // 10,000 selected items under the byte cap.
    (
        "workspace-017-fiote-context.case",
        include_str!("../../cases/workspace-017-fiote-context.case"),
    ),
    // Stage 019a: a thin scale route, each view in its root frame's render unit (Scale route).
    (
        "workspace-019a-scale-route.case",
        include_str!("../../cases/workspace-019a-scale-route.case"),
    ),
    // Stage 007: two distant close-ups whose frames each declare a unit, read from two cameras
    // through a move of their parent; the canvas calibration; sixteen nested frames and the limit.
    (
        "workspace-007-distant-frames.case",
        include_str!("../../cases/workspace-007-distant-frames.case"),
    ),
    // Stage 008: one microscopic specimen in an orthographic and a perspective view, each with
    // its root frame's render unit; the same occurrence picked in both; exact sub-nanometre values
    // through a unit display, a typed edit, a unit change, undo and a reopen.
    (
        "workspace-008-flat-and-spatial.case",
        include_str!("../../cases/workspace-008-flat-and-spatial.case"),
    ),
    // Stage 009: one parts board on a surface anchored in the model and on a HUD pinned to the
    // view, each with its own anchor, layout and focus; an edit on the surface read on the HUD;
    // closing one, then both, and the leases; a second view of 10,000 occurrences.
    (
        "workspace-009-second-presentation.case",
        include_str!("../../cases/workspace-009-second-presentation.case"),
    ),
    // Stage 013: a picked face named by its stable id on a panel's source, the same selection
    // after a harmless reorder (only that source and its selections recompute), an ambiguous
    // split kept unresolved with its last pose, a repair chosen from it, and a reopen.
    (
        "workspace-013-named-selection.case",
        include_str!("../../cases/workspace-013-named-selection.case"),
    ),
    // Stage 135: the Laboratory shelf's Protein study, run, cancelled, reopened and exported.
    (
        "workspace-135-protein-study.case",
        include_str!("../../cases/workspace-135-protein-study.case"),
    ),
    // Stage 113: the Laboratory's parts catalogue, a typed search, a part placed and its
    // locally permitted closure reopened offline.
    (
        "workspace-113-parts-catalogue.case",
        include_str!("../../cases/workspace-113-parts-catalogue.case"),
    ),
    // Stage 117: probes, a meter and a triggered capture on the Laboratory's scope bench.
    (
        "workspace-117-scope-bench.case",
        include_str!("../../cases/workspace-117-scope-bench.case"),
    ),
    // Stage 020: a scene's profile carried offline in a Workspace package, its header-first pack
    // located by one range read, reopened with the network off, a transfer resumed.
    (
        "workspace-020-offline-package.case",
        include_str!("../../cases/workspace-020-offline-package.case"),
    ),
    // Stage 022: a Sand mounted on a wall's face, carried by the turned wall, kept on its face
    // through a re-triangulation and a reopen, and repaired from its retained pose.
    (
        "workspace-022-surface-mount.case",
        include_str!("../../cases/workspace-022-surface-mount.case"),
    ),
    // Stage 114: the Laboratory's library part update, a pinned part forked locally and
    // refreshed three-way against an upstream revision, accepted and undone.
    (
        "workspace-114-update-a-library-part.case",
        include_str!("../../cases/workspace-114-update-a-library-part.case"),
    ),
    // Stage 016: a room of three overlapping sources queried under grants, a grant narrowed
    // during paging, 10,000 hidden objects leaving the visitor's reply byte-identical.
    (
        "workspace-016-authorized-query.case",
        include_str!("../../cases/workspace-016-authorized-query.case"),
    ),
    // Stage 119: an RC's resistor swept, one value adopted, the experiment reopened and reproduced.
    (
        "workspace-119-circuit-experiment.case",
        include_str!("../../cases/workspace-119-circuit-experiment.case"),
    ),
    // Stage 041: Fiote furnishes a bounded room through the native command path, a request is
    // cancelled, the operator moves a piece by hand and the room reopens with its receipts.
    (
        "workspace-041-furnish-a-room.case",
        include_str!("../../cases/workspace-041-furnish-a-room.case"),
    ),
    // Stage 092: a Fiote worker's scene recipe refused, repaired, laid out around a kept
    // landmark, previewed, adopted through the delegation desk and edited by hand.
    (
        "workspace-092-scene-candidate.case",
        include_str!("../../cases/workspace-092-scene-candidate.case"),
    ),
    // Stage 097: Model once over a camera window, an old calibration generation rejected, the
    // observed layer adopted and reopened with its attribution and no frames.
    (
        "workspace-097-model-once.case",
        include_str!("../../cases/workspace-097-model-once.case"),
    ),
    // Stage 021: an Area's influence applied to selected objects in the Showoff's playground (an
    // object made immune, the target moved and bound to the camera, all saved), and the Area
    // influence section's measured comparison and idle check.
    (
        "workspace-021-area-influence.case",
        include_str!("../../cases/workspace-021-area-influence.case"),
    ),
    // Stage 118: wiring, model, solver and rating faults told apart on the Laboratory's fault bench.
    (
        "workspace-118-fault-bench.case",
        include_str!("../../cases/workspace-118-fault-bench.case"),
    ),
    // Stage 036: one copy of a supplied character takes a declared garment change as a variant,
    // saved, reopened and compared, with the shared definition unchanged (Supplied character).
    (
        "workspace-036-character-appearance.case",
        include_str!("../../cases/workspace-036-character-appearance.case"),
    ),
    // Stage 035: the supplied character walked through the starter room by its owner while a
    // second participant observes; camera, movement owner and presence stay apart.
    (
        "workspace-035-character-walk.case",
        include_str!("../../cases/workspace-035-character-walk.case"),
    ),
    // Stage 038: the Laboratory shelf's Rigged arm, a weight edited, the elbow posed, the pair
    // accepted and reloaded, a stale and an ambiguous bind repaired, the clip's bounds checked.
    (
        "workspace-038-rig-bind.case",
        include_str!("../../cases/workspace-038-rig-bind.case"),
    ),
    // Stage 039: the Laboratory shelf's Movement clip, the idle-to-walk transition on two
    // occurrences at different times, a joint curve, the lower rate far away, retargets.
    (
        "workspace-039-movement-clip.case",
        include_str!("../../cases/workspace-039-movement-clip.case"),
    ),
    // Stage 076: the Laboratory's editable import, a supplied model imported in a bounded worker
    // as a pinned source, placed twice, one copy edited, reopened and inspected apart.
    (
        "workspace-076-editable-import.case",
        include_str!("../../cases/workspace-076-editable-import.case"),
    ),
    // Stage 023: Orbit, Fly and Walk switched in a standalone room, the item kept selected, Walk
    // on the room's support with focus loss, absent support and the previous viewpoint.
    (
        "workspace-023-orbit-fly-walk.case",
        include_str!("../../cases/workspace-023-orbit-fly-walk.case"),
    ),
    // Stage 024: the Showoff's Content inside the room section, a wall panel pressed from afar
    // and near, typed into, hidden by a partition and walked away from.
    (
        "workspace-024-room-content.case",
        include_str!("../../cases/workspace-024-room-content.case"),
    ),
    // Stage 028: the Showoff's Room wall section, a measured opening saved on the one store,
    // inspected from both rooms, reopened, undone and redone, then the wall lengthened.
    (
        "workspace-028-room-wall.case",
        include_str!("../../cases/workspace-028-room-wall.case"),
    ),
    // Stage 043: the Showoff's Observe and Follow section, a moving box followed and released
    // with its source unchanged, a lamp and the box observed, and the subject or access lost.
    (
        "workspace-043-observe-follow.case",
        include_str!("../../cases/workspace-043-observe-follow.case"),
    ),
    // Stage 025: the Sand mounted on the wall used as a panel: typed into, its focus given back to
    // the canvas, resized, carried by the turned wall, reopened with one content identity.
    (
        "workspace-025-mounted-panel.case",
        include_str!("../../cases/workspace-025-mounted-panel.case"),
    ),
    // Stage 047: one of two copies of a shared definition possessed, moved and turned as it,
    // cancelled, committed, undone and reopened.
    (
        "workspace-047-possess-to-place.case",
        include_str!("../../cases/workspace-047-possess-to-place.case"),
    ),
    // Stage 012a: the Laboratory's What recomputed bench: one of 10,000 placements moved (3
    // queries ran) and moved back (recalled), a closed inspector marking nothing, a named
    // selection following a reorder and a split.
    (
        "workspace-012a-what-recomputed.case",
        include_str!("../../cases/workspace-012a-what-recomputed.case"),
    ),
    // Stage 027: two Kamalie Castles, one board focused and played through its seeded room to the
    // exit, restarted and released while the other keeps its own actor and focus; one dragged, the
    // other closed.
    (
        "workspace-027-kamalie-room.case",
        include_str!("../../cases/workspace-027-kamalie-room.case"),
    ),
    // Stage 029: the Topology Castle's doorway on a new room wall: jambs and lintel dragged
    // through intermediate previews, refused past the wall's edge, cancelled, set and committed as
    // one edit; a stale commit refused, undo and redo.
    (
        "workspace-029-opening-preview.case",
        include_str!("../../cases/workspace-029-opening-preview.case"),
    ),
    // Stage 029 in a new workspace: the Topology Castle at its centre makes a room whose card goes
    // beneath it, so its controls answer the pointer; a wall added, its opening previewed and
    // committed.
    (
        "workspace-029-room-in-a-new-workspace.case",
        include_str!("../../cases/workspace-029-room-in-a-new-workspace.case"),
    ),
    // Stage 030: three copies of one model package, two resized through the Topology Castle's
    // Selected objects scope while the third keeps the source, the same edit on the third sharing
    // one variant, an undo and a restore.
    (
        "workspace-030-mesh-copies.case",
        include_str!("../../cases/workspace-030-mesh-copies.case"),
    ),
    // Stage 031: the Laboratory's doorway bake bench: the Bake protected mesh detail form's
    // operations on a room wall made in code, previewed, cancelled, refused unreviewed, baked,
    // reopened, its doorway, edge and mount kept within the certified bound.
    (
        "workspace-031-doorway-bake.case",
        include_str!("../../cases/workspace-031-doorway-bake.case"),
    ),
    // Stage 044: the Laboratory's scale entry bench: Enter and Back through the Showoff room's
    // assembly and screw with their framing, a subject with no interior, private, offline and
    // editing refusals, prefetch, a revoked source recovered.
    (
        "workspace-044-enter-and-return.case",
        include_str!("../../cases/workspace-044-enter-and-return.case"),
    ),
    // Stage 045: a sensor wired to a lamp drives one lamp housing while the other keeps its
    // constant glow; the light sensor reads the lamp's lumens, nothing wakes when idle, the
    // connection and the controller removed.
    (
        "workspace-045-sensor-lamp.case",
        include_str!("../../cases/workspace-045-sensor-lamp.case"),
    ),
    // Stage 046: two timer-backed lamp occurrences, one turned functional during its timer while
    // the other stays pinned, the same events at 1 s, the mesh simplified apart and the image
    // demand admitted to its cap.
    (
        "workspace-046-behavior-detail.case",
        include_str!("../../cases/workspace-046-behavior-detail.case"),
    ),
    // Stage 048: the Laboratory's object trial bench: a placement driven in a temporary trial,
    // released and discarded with nothing written, another kept as one guarded move and undone, a
    // trial revoked mid-way.
    (
        "workspace-048-object-trial.case",
        include_str!("../../cases/workspace-048-object-trial.case"),
    ),
    // Stage 049: the Laboratory's molecule bench: a bond of the V2000 fixture edited and exported,
    // reopened with its rows reordered and the selected atoms matched, a symmetric record
    // repaired, stereo reported, a query bond and V3000 refused.
    (
        "workspace-049-molecule-structure.case",
        include_str!("../../cases/workspace-049-molecule-structure.case"),
    ),
    // Stage 050: the nonorthogonal crystal cell fixture expanded with its exact operators to the
    // stated formula and density, a site edited and a 2 × 3 × 1 supercell of 18 images listed, an
    // invalid occupancy and an overlap refused, a lattice edit.
    (
        "workspace-050-crystal-cell.case",
        include_str!("../../cases/workspace-050-crystal-cell.case"),
    ),
    // Stage 051: the bundled hairpin opened as a Macromolecular specimen, a residue picked from
    // the sequence with its alternate sites, annotated, the ion picked in the 3D view and the view
    // turned.
    (
        "workspace-051-protein-workspace.case",
        include_str!("../../cases/workspace-051-protein-workspace.case"),
    ),
    // Stage 051's reopen, first half: the specimen on a canvas kept in the run's HOME, residue 9
    // picked and annotated.
    (
        "workspace-051-protein-workspace-saved.case",
        include_str!("../../cases/workspace-051-protein-workspace-saved.case"),
    ),
    // Stage 051's reopen, second half: opened offline by a new process, the note and the selected
    // residue with its alternates are back.
    (
        "workspace-051-protein-workspace-reopened.case",
        include_str!("../../cases/workspace-051-protein-workspace-reopened.case"),
    ),
    // Stage 052: two Editable hatch placements on one template, one published with new dimensions
    // and the other made unique, a broken parameter and an invalid profile refused with the last
    // shape kept, the Open/Close action.
    (
        "workspace-052-editable-hatch.case",
        include_str!("../../cases/workspace-052-editable-hatch.case"),
    ),
    // Stage 052's reopen, first half: two hatches of one template, one published, the other made
    // unique, on a kept canvas.
    (
        "workspace-052-editable-hatch-saved.case",
        include_str!("../../cases/workspace-052-editable-hatch-saved.case"),
    ),
    // Stage 052's reopen, second half: each hatch back with its own source and dimensions; a
    // broken parameter keeps the last shape.
    (
        "workspace-052-editable-hatch-reopened.case",
        include_str!("../../cases/workspace-052-editable-hatch-reopened.case"),
    ),
    // Stage 053: the hatch's hold fragment on two occurrences, a retrigger extending the hold,
    // retrigger off, a hold of its own on the second, and an immediate feedback wire refused with
    // the loop named.
    (
        "workspace-053-hold-fragment.case",
        include_str!("../../cases/workspace-053-hold-fragment.case"),
    ),
    // Stage 054: the Laboratory's lamp trial stepped through two equal-time triggers, each lamp
    // input naming its trigger and cause, reproduced after reset, played on the clock and
    // discarded back to its source.
    (
        "workspace-054-lamp-trace.case",
        include_str!("../../cases/workspace-054-lamp-trace.case"),
    ),
    // Stage 055: the hatch's visual pulse edited, previewed, cancelled and saved, an invalid value
    // refused, a captured time replayed in the shader and the animation handed back to the Stage.
    (
        "workspace-055-pulse-appearance.case",
        include_str!("../../cases/workspace-055-pulse-appearance.case"),
    ),
    // Stage 055's reopen, first half: a pulse edit cancelled and another saved on a kept canvas.
    (
        "workspace-055-pulse-appearance-saved.case",
        include_str!("../../cases/workspace-055-pulse-appearance-saved.case"),
    ),
    // Stage 055's reopen, second half: the saved pulse back in a new process, replayed at a
    // captured time.
    (
        "workspace-055-pulse-appearance-reopened.case",
        include_str!("../../cases/workspace-055-pulse-appearance-reopened.case"),
    ),
    // Stage 105: a shipment delayed in an isolated operational scenario, its consequences beside
    // the accepted plan, and the accepted ledger unchanged after discarding it.
    (
        "workspace-105-delay-preview.case",
        include_str!("../../cases/workspace-105-delay-preview.case"),
    ),
    // Stage 108: a corridor issue from source evidence to a reviewed proposal, the reviewer's
    // view beside a visitor's, the accepted quantities unchanged.
    (
        "workspace-108-site-issue.case",
        include_str!("../../cases/workspace-108-site-issue.case"),
    ),
    // Stage 040: a structure of an anatomical reference generated in code found in two views,
    // annotated, hidden, reopened and recovered; the uncovered hand shown as missing.
    (
        "workspace-040-anatomy-reference.case",
        include_str!("../../cases/workspace-040-anatomy-reference.case"),
    ),
    // Stage 042: a low-detail walker while another viewer inspects its anatomy, the detailed
    // view closed and its release measured, the edited pose and annotation recovered.
    (
        "workspace-042-character-detail.case",
        include_str!("../../cases/workspace-042-character-detail.case"),
    ),
    // Stage 094: two camera providers attached to a room, a 1080p feed on shared surfaces, the
    // frustum following the moved room, a format change, a stall, revocations and a frameless save.
    (
        "workspace-094-camera-feeds.case",
        include_str!("../../cases/workspace-094-camera-feeds.case"),
    ),
    // Stage 095: Fiote and the native control inspect a live frame through one expiring
    // reference, compared with the fixture; a request revoked before inference is refused.
    (
        "workspace-095-frame-inspection.case",
        include_str!("../../cases/workspace-095-frame-inspection.case"),
    ),
    // Stage 109: two independently governed sources in one desktop: furnishing and a repair
    // through one path, a source disconnected, a grant revoked, a late event merged once, pages
    // with their version vector.
    (
        "workspace-109-two-sources.case",
        include_str!("../../cases/workspace-109-two-sources.case"),
    ),
    // Stage 162: the circuit heat bench, the B44 device's losses on its thermal ladder in the
    // circuit's own group, against the exact piecewise-exponential reference.
    (
        "workspace-162-circuit-heat.case",
        include_str!("../../cases/workspace-162-circuit-heat.case"),
    ),
    // Stage 163: the B44 load's temperature fed back into its circuit in one M6 group, against
    // the exponential and the quadratic root; a changed input, a cancel and a refused step.
    (
        "workspace-163-thermistor-feedback.case",
        include_str!("../../cases/workspace-163-thermistor-feedback.case"),
    ),
    // Stage 164: a routed trace's resistance against its drawing, refused at a via, reopened.
    (
        "workspace-164-trace-parasitics.case",
        include_str!("../../cases/workspace-164-trace-parasitics.case"),
    ),
    // Stage 165: the coaxial field against the logarithmic solution, its cross-section kept.
    (
        "workspace-165-coax-field.case",
        include_str!("../../cases/workspace-165-coax-field.case"),
    ),
    // Stage 166: the LED characteristic on D1's resolved terminals against its checkpoints.
    (
        "workspace-166-led-characteristic.case",
        include_str!("../../cases/workspace-166-led-characteristic.case"),
    ),
    // Stage 167: Deal-Grove oxide growth against the closed form, its cross-section kept.
    (
        "workspace-167-oxide-growth.case",
        include_str!("../../cases/workspace-167-oxide-growth.case"),
    ),
    // Stage 168: oxygen dissociation by Gibbs minimization against mass action.
    (
        "workspace-168-chemical-equilibrium.case",
        include_str!("../../cases/workspace-168-chemical-equilibrium.case"),
    ),
    // Stage 169: the Robertson time course against the CVODE reference.
    (
        "workspace-169-chemical-time-course.case",
        include_str!("../../cases/workspace-169-chemical-time-course.case"),
    ),
    // Stage 170: two-phase tracer exchange against the exponential solution, reversed.
    (
        "workspace-170-multiphase-transport.case",
        include_str!("../../cases/workspace-170-multiphase-transport.case"),
    ),
    // Stage 171: spruce growth on held-out trees against the empirical band.
    (
        "workspace-171-spruce-growth.case",
        include_str!("../../cases/workspace-171-spruce-growth.case"),
    ),
    // Stage 172: photon transmission in water against Beer-Lambert.
    (
        "workspace-172-photon-transmission.case",
        include_str!("../../cases/workspace-172-photon-transmission.case"),
    ),
    // Stage 173: the I-131 inventory against its half-life checkpoints.
    (
        "workspace-173-decay-inventory.case",
        include_str!("../../cases/workspace-173-decay-inventory.case"),
    ),
    // Stage 174: coupled power and heat against the analytic convolution.
    (
        "workspace-174-power-heat.case",
        include_str!("../../cases/workspace-174-power-heat.case"),
    ),
    // Stage 175: the ephemeris study's refusals without its external kernel, reopened.
    (
        "workspace-175-planetary-ephemeris.case",
        include_str!("../../cases/workspace-175-planetary-ephemeris.case"),
    ),
    // Stage 176: a Kepler orbit's apocentre against the tabulated reference.
    (
        "workspace-176-orbital-dynamics.case",
        include_str!("../../cases/workspace-176-orbital-dynamics.case"),
    ),
    // Stage 105a: a scenario's shed ghosted on its delivery dates beside the accepted scene, a
    // visitor without the grant, one part kept with one receipt and the rest discarded.
    (
        "workspace-105a-scenario-in-the-scene.case",
        include_str!("../../cases/workspace-105a-scenario-in-the-scene.case"),
    ),
    // Stage 107: a design revised after its work was accepted, the delta reviewed and one
    // whole occurrence's cancellation proposed with a stable retry identity.
    (
        "workspace-107-design-reconciliation.case",
        include_str!("../../cases/workspace-107-design-reconciliation.case"),
    ),
    // Stage 110: the desktop as one workspace, editor and visitor, the scale route, the room's
    // mounted panel, the offline package and one model edited and saved in one session; then
    // reopened in a new process from the local folder with the edit kept (the pair runs in order).
    (
        "workspace-110-one-workspace-saved.case",
        include_str!("../../cases/workspace-110-one-workspace-saved.case"),
    ),
    (
        "workspace-110-one-workspace-reopened.case",
        include_str!("../../cases/workspace-110-one-workspace-reopened.case"),
    ),
    // Stage 111: an opt-in tour interrupted during a scale transition, resumed on request and
    // returned to its start with its demand released.
    (
        "workspace-111-tour-and-takeover.case",
        include_str!("../../cases/workspace-111-tour-and-takeover.case"),
    ),
    // Stage 112: a Kamalie run inside the physics playground Area, a member bumped as an
    // obstacle and pinned as the HUD, released with the Area as it was.
    (
        "workspace-112-area-trial.case",
        include_str!("../../cases/workspace-112-area-trial.case"),
    ),
    // Stage 120: an open-drain line, contention and a threshold crossing on one clock against
    // their references, the crossing and two edges in one order, replayed from a snapshot.
    (
        "workspace-120-mixed-signal.case",
        include_str!("../../cases/workspace-120-mixed-signal.case"),
    ),
    // Stage 121: a reusable filter placed twice on one PWM stimulus against the integrated
    // exponential, warmer and lit, and out-of-range parameters refused before a run.
    (
        "workspace-121-reusable-subcircuit.case",
        include_str!("../../cases/workspace-121-reusable-subcircuit.case"),
    ),
    // Stage 122: one pinned RV32I image on two confined ESP32-C3 devices, GPIO edges and UART
    // bytes, a power cycle, and refused images.
    (
        "workspace-122-firmware-devices.case",
        include_str!("../../cases/workspace-122-firmware-devices.case"),
    ),
    // Stage 123: a firmware program edited and built in the IDE, loaded into the simulated
    // devices and seen on UART, a bad build keeping the last image, and a changed program.
    (
        "workspace-123-firmware-reload.case",
        include_str!("../../cases/workspace-123-firmware-reload.case"),
    ),
    // Stage 124: steel then wood assigned to one occurrence in Topology, refreshed from the store
    // with its visual material kept, and two readings compatible, then conflicting and accepted.
    (
        "workspace-124-direct-material.case",
        include_str!("../../cases/workspace-124-direct-material.case"),
    ),
    // Stage 127: an Area's uniform acceleration applied to the body inside and not the one
    // outside, turned with the Area and unbound.
    (
        "workspace-127-area-force-law.case",
        include_str!("../../cases/workspace-127-area-force-law.case"),
    ),
    // Stage 129: a DC winding driving a rigid load against the closed-form motor at three
    // mechanical steps, a load step and the restrained shaft.
    (
        "workspace-129-motor-load.case",
        include_str!("../../cases/workspace-129-motor-load.case"),
    ),
    // Stage 130: the OPA2 model run out of process, its terminals swapped and the discrepancy
    // shown, then validated against the expected DC outputs.
    (
        "workspace-130-imported-model.case",
        include_str!("../../cases/workspace-130-imported-model.case"),
    ),
    // Stage 133: a synthetic crystal cell's density against the analytic value, recomputed with
    // another occupancy, and an invalid occupancy and cell blocked from publication.
    (
        "workspace-133-crystal-density.case",
        include_str!("../../cases/workspace-133-crystal-density.case"),
    ),
    // Stage 134: the isotropic control and silicon rotated 45 degrees, against the closed-form
    // moduli, and a nonfinite orientation and an unknown unit refused.
    (
        "workspace-134-oriented-elastic.case",
        include_str!("../../cases/workspace-134-oriented-elastic.case"),
    ),
    // Stage 136: an edited specimen's density applied to the selected rod, and a pending, an
    // invalid and an out-of-date candidate kept from superseding it.
    (
        "workspace-136-derived-property.case",
        include_str!("../../cases/workspace-136-derived-property.case"),
    ),
    // Stage 137: the represented amount scaled with the same sample and metered work, a replica
    // requested and run, and both undone.
    (
        "workspace-137-represented-amount.case",
        include_str!("../../cases/workspace-137-represented-amount.case"),
    ),
    // Stage 138: a study run observed through a read grant, the observer reconnected, its start
    // and cancel denied, and the grant revoked.
    (
        "workspace-138-observe-experiment.case",
        include_str!("../../cases/workspace-138-observe-experiment.case"),
    ),
    // Stage 139: a running body's material revised and adopted by each policy, and an obsolete
    // replacement rejected with the run's epoch and state kept.
    (
        "workspace-139-running-material.case",
        include_str!("../../cases/workspace-139-running-material.case"),
    ),
    // Stage 088: the street, house and ball hosted for an editor's desktop and a visitor's phone,
    // an edit, a revoked grant and a reconnect.
    (
        "workspace-088-two-devices.case",
        include_str!("../../cases/workspace-088-two-devices.case"),
    ),
    // Stage 084: the globe to room castle, the 40 mm ball measured, the dateline and pole crossed,
    // the epoch's day side and the flat and outer views.
    (
        "workspace-084-globe-to-room.case",
        include_str!("../../cases/workspace-084-globe-to-room.case"),
    ),
    // Stage 085: the scale route's paired traversal, the globe's die and an invented world's 7 mm
    // feature with a thousand times wider empty extent and identical draw lists.
    (
        "workspace-085-invented-world-route.case",
        include_str!("../../cases/workspace-085-invented-world-route.case"),
    ),
    // Stage 086: the Laboratory's city region download, interrupted, resumed on its verified
    // checkpoints, published and pinned with its cube cover and cost card.
    (
        "workspace-086-city-region-download.case",
        include_str!("../../cases/workspace-086-city-region-download.case"),
    ),
    // Stage 087: the 100 000-feature city index built, searched by name and box, a bookmark
    // revisited and a moved one reported, the missing fine tile's fallback read offline.
    (
        "workspace-087-city-revisit.case",
        include_str!("../../cases/workspace-087-city-revisit.case"),
    ),
    // Stage 089: a public visitor copy published from the host's authorized package and reopened
    // offline without its private documents, a denied payload and a missing chunk refused.
    (
        "workspace-089-visitor-copy.case",
        include_str!("../../cases/workspace-089-visitor-copy.case"),
    ),
    // Stage 090: the supplied photographs reconstructed in the bounded worker, reviewed, accepted,
    // reopened, cancelled, and a pair without parallax refused with its evidence.
    (
        "workspace-090-photo-mesh.case",
        include_str!("../../cases/workspace-090-photo-mesh.case"),
    ),
    // Stage 091: a registered orthophoto draped on a height grid with holes, previewed, saved,
    // reopened, and registered again from control ties.
    (
        "workspace-091-terrain-drape.case",
        include_str!("../../cases/workspace-091-terrain-drape.case"),
    ),
    // Stage 091a: the Laboratory's sun and water bench, a wall's noon shadow, a moved building's
    // partial recompute, a valley's drainage, the poles and the worker budget.
    (
        "workspace-091a-sun-and-water.case",
        include_str!("../../cases/workspace-091a-sun-and-water.case"),
    ),
    // Stage 093: a regenerated scene reviewed against the hand-edited one, its pose conflict
    // resolved, adopted, opened offline and undone.
    (
        "workspace-093-regenerated-scene.case",
        include_str!("../../cases/workspace-093-regenerated-scene.case"),
    ),
    // Stage 096: a recorded loading bay watched for a named event, replayed, confirmed by a
    // recorded model only on its candidates, a skewed view and another clock told apart.
    (
        "workspace-096-named-feed-event.case",
        include_str!("../../cases/workspace-096-named-feed-event.case"),
    ),
    // Stage 098: an observed layer on a one-second schedule over captures that change twice and
    // lose a view, manual cells kept, stopped, pinned, restarted, a day compacted.
    (
        "workspace-098-observed-layer-refresh.case",
        include_str!("../../cases/workspace-098-observed-layer-refresh.case"),
    ),
    // Stage 099: the replayed depth windows, the static one adding no brick and two changes
    // recovered, accepted and reopened, a misaligned window rejected, a stopped run released.
    (
        "workspace-099-changing-geometry.case",
        include_str!("../../cases/workspace-099-changing-geometry.case"),
    ),
    // Stage 100: the sheet-metal strip unfolded to its 125.07964 mm blank, refolded to its flanges,
    // a hem refused with the accepted pattern kept.
    (
        "workspace-100-sheet-metal-pattern.case",
        include_str!("../../cases/workspace-100-sheet-metal-pattern.case"),
    ),
    // Stage 101: the laminate layup regenerated with a thicker core and a third repeat, each ply
    // keeping its source and material, a malformed ply refused.
    (
        "workspace-101-laminate-layup.case",
        include_str!("../../cases/workspace-101-laminate-layup.case"),
    ),
    // Stage 102: the toleranced drawing published as SVG, pasted back and reopened to its source
    // edge with the same limits, a moved coordinate refused.
    (
        "workspace-102-manufacturing-drawing.case",
        include_str!("../../cases/workspace-102-manufacturing-drawing.case"),
    ),
    // Stage 103: the surveyed corridor's alignment edited and its section inspected, the review's
    // 480 m³ surveyed cut with 40 m of unknown coverage.
    (
        "workspace-103-surveyed-corridor.case",
        include_str!("../../cases/workspace-103-surveyed-corridor.case"),
    ),
    // Stage 104: the Laboratory's inventory ledger, racing reservations, a 4/5 yield with its
    // rounding posting, a retried delivery and an offline Cell's share.
    (
        "workspace-104-inventory-ledger.case",
        include_str!("../../cases/workspace-104-inventory-ledger.case"),
    ),
    // Stage 179: joint loads from a measured motion, the fixture arm's elbow and shoulder moments
    // by inverse dynamics against the closed-form Lagrangian.
    (
        "workspace-179-joint-loads.case",
        include_str!("../../cases/workspace-179-joint-loads.case"),
    ),
    // Stage 177: the attached garment, a knit panel on the mechanism's upper link, interactive
    // then validated, against the closed-form drape.
    (
        "workspace-177-attached-garment.case",
        include_str!("../../cases/workspace-177-attached-garment.case"),
    ),
    // Stage 178: an attached strand against the string fundamental at 32, 64 and 128 edges.
    (
        "workspace-178-strand-vibration.case",
        include_str!("../../cases/workspace-178-strand-vibration.case"),
    ),
    // Stage 180: a forward hinge against its analytic motion at 32 and 64 subdivisions.
    (
        "workspace-180-forward-hinge.case",
        include_str!("../../cases/workspace-180-forward-hinge.case"),
    ),
    // Stage 181: feasible isometric forces, reopened and shared as a revocable projection.
    (
        "workspace-181-isometric-force.case",
        include_str!("../../cases/workspace-181-isometric-force.case"),
    ),
    // Stage 182: synthetic tissue creep against the independent reference under refinement.
    (
        "workspace-182-tissue-relaxation.case",
        include_str!("../../cases/workspace-182-tissue-relaxation.case"),
    ),
];

/// The selections whose cases are the interface suite, tied to the requirements.
const INTERFACE: [&str; 4] = ["all", "protein", "edit", "input"];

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
    let shard_of_case = o.shard.map(|(_, n)| {
        let named: Vec<(&str, usize)> = cases
            .iter()
            .map(|(_, c)| (c.name.as_str(), c.steps.len()))
            .collect();
        shards(&named, n)
    });
    if o.list {
        let listed: Vec<serde_json::Value> = cases.iter().enumerate().map(|(i, (_, c))| json!({ "case": c.name, "file": c.path, "covers": c.covers, "tags": c.tags, "steps": c.steps.len(), "rules": rules.get(&c.name), "stage": stage_of(&c.name), "shard": shard_of_case.as_ref().map(|s| s[i] + 1) })).collect();
        let _ = std::fs::remove_dir_all(root);
        let mut listing = json!({ "cases": listed });
        if let (Some((_, n)), Some(of)) = (o.shard, &shard_of_case) {
            listing["shards"] = (0..n)
                .map(|k| {
                    let members = || cases.iter().enumerate().filter(|(i, _)| of[*i] == k);
                    json!({ "shard": k + 1, "cases": members().count(), "steps": members().map(|(_, (_, c))| c.steps.len()).sum::<usize>() })
                })
                .collect();
        }
        return Ok((listing, true));
    }
    if let (Some((i, _)), Some(of)) = (o.shard, &shard_of_case) {
        let mut k = 0;
        cases.retain(|_| {
            k += 1;
            of[k - 1] == i - 1
        });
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
        "shard": o.shard.map(|(i, n)| format!("{i}/{n}")),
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
        let o = args(&["--suite", "workspace", "--shard", "3/8", "--patient"]).expect("a shard");
        assert_eq!((o.shard, o.patient), (Some((3, 8)), true));
        for wrong in ["0/8", "9/8", "8", "a/b", "1/0", "1/1001", ""] {
            assert!(
                args(&["--suite", "workspace", "--shard", wrong]).is_err(),
                "{wrong}"
            );
        }
        assert!(args(&["--suite", "workspace", "--shard"]).is_err());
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
    fn a_stage_is_the_workspace_number_and_its_letter() {
        assert_eq!(stage_of("workspace_002_scene_saved"), "workspace_002");
        assert_eq!(stage_of("workspace_002_scene_reopened"), "workspace_002");
        assert_eq!(stage_of("workspace_005b_one_store"), "workspace_005b");
        assert_eq!(
            stage_of("workspace_005b_one_store_reopened"),
            "workspace_005b"
        );
        assert_eq!(stage_of("workspace_005_definition_import"), "workspace_005");
        assert_eq!(
            stage_of("workspace_003_004_bracket_example"),
            "workspace_003"
        );
        assert_eq!(
            stage_of("workspace_105a_scenario_in_the_scene"),
            "workspace_105a"
        );
        assert_eq!(stage_of("workspace_131_bus_trace"), "workspace_131");
        assert_eq!(stage_of("workspace_7"), "workspace_7");
        assert_eq!(stage_of("workspace_showoff"), "workspace_showoff");
        assert_eq!(stage_of("showoff"), "showoff");
        assert_eq!(
            stage_of("protein_area_filter_visible_and_selectable"),
            "protein_area_filter_visible_and_selectable"
        );
    }

    #[test]
    fn shards_keep_each_stage_together_in_the_suite_order_and_even_out_the_steps() {
        let all = bundled().expect("every bundled case reads");
        let (workspace, _) = select(&all, "workspace").expect("the workspace suite");
        let named: Vec<(&str, usize)> = workspace
            .iter()
            .map(|c| (c.name.as_str(), c.steps.len()))
            .collect();
        assert!(named.len() > 50, "the workspace suite has its cases");
        for n in [1, 2, 3, 8, 16, 200] {
            let of = shards(&named, n);
            assert_eq!(of.len(), named.len(), "every case is in a shard");
            assert!(of.iter().all(|&k| k < n), "shards are 0 to N-1");
            assert_eq!(of, shards(&named, n), "the same cases give the same shards");
            for (i, (name, _)) in named.iter().enumerate() {
                for (j, (other, _)) in named.iter().enumerate() {
                    if stage_of(name) == stage_of(other) {
                        assert_eq!(of[i], of[j], "{name} and {other} are one stage");
                    }
                }
            }
            // Each case in exactly one shard: the shards' cases, together, are the suite once,
            // and each shard keeps the suite's order.
            let mut seen = Vec::new();
            for k in 0..n {
                let members: Vec<usize> = (0..named.len()).filter(|&i| of[i] == k).collect();
                assert!(members.windows(2).all(|w| w[0] < w[1]));
                seen.extend(members);
            }
            seen.sort_unstable();
            assert_eq!(seen, (0..named.len()).collect::<Vec<_>>());
            // As even as the stages allow: no shard is heavier than the lightest one by more than
            // the heaviest stage.
            let mut stage_steps: std::collections::BTreeMap<&str, usize> = Default::default();
            for (name, steps) in &named {
                *stage_steps.entry(stage_of(name)).or_default() += (*steps).max(1);
            }
            let heaviest = stage_steps.values().copied().max().unwrap_or(0);
            let load: Vec<usize> = (0..n)
                .map(|k| {
                    named
                        .iter()
                        .zip(&of)
                        .filter(|(_, s)| **s == k)
                        .map(|((_, steps), _)| (*steps).max(1))
                        .sum()
                })
                .collect();
            if n <= stage_steps.len() {
                let (lo, hi) = (load.iter().min().copied(), load.iter().max().copied());
                assert!(
                    hi.unwrap_or(0) - lo.unwrap_or(0) <= heaviest,
                    "{n} shards: {load:?}"
                );
            }
        }
        // The stages that hand a folder on stay together, in their order.
        let of = shards(&named, 8);
        let at = |name: &str| {
            named
                .iter()
                .position(|(n, _)| *n == name)
                .unwrap_or_else(|| panic!("{name} is a workspace case"))
        };
        for (first, then) in [
            ("workspace_002_scene_saved", "workspace_002_scene_reopened"),
            (
                "workspace_005b_one_store",
                "workspace_005b_one_store_reopened",
            ),
        ] {
            assert_eq!(of[at(first)], of[at(then)]);
            assert!(at(first) < at(then));
        }
        // Small hand-made suites.
        assert_eq!(shards(&[], 4), Vec::<usize>::new());
        assert_eq!(
            shards(
                &[
                    ("workspace_001_a", 10),
                    ("workspace_001_b", 10),
                    ("workspace_002_a", 15),
                    ("x", 5)
                ],
                2
            ),
            [0, 0, 1, 1]
        );
        assert_eq!(shards(&[("a", 1), ("b", 1), ("c", 1)], 5), [0, 1, 2]);
    }

    #[test]
    fn the_bundled_cases_read_and_every_selection_starts_with_the_mandatory_case() {
        let all = bundled().expect("every bundled case reads");
        for selection in INTERFACE {
            let (chosen, rules) = select(&all, selection).expect("the suite may start");
            assert_eq!(chosen[0].name, requirements::MANDATORY, "{selection}");
            assert_eq!(rules[requirements::MANDATORY].len(), 2);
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
