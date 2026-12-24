//! A case carried out in the running program: each step through the Stage's own input lane, each
//! wait and expectation polled against what Content and the Stage say.
//!
//! **A wait that cannot succeed ends early.** A wait polls up to the case's `timeout`, but a wait
//! on a control (`wait for`, `expect`, `wait gone`, and the look for the control a press, a hover,
//! a drag or a wheel acts on) fails at once, with the reason it would have given at the timeout,
//! when one of two rules says that waiting longer cannot change its outcome:
//! - **off the output**: scrolling leaves a control off the output, or a label clipped during
//!   a painted check, at the same place [`OFF_TRIES`] times over at least [`OFF_FOR`];
//! - **no progress**: nothing in the program changed for the case's `patience` (5 s by default):
//!   not the accessible tree (its controls, names, values, states and boxes), not the jobs (none
//!   in flight, none started or landed), not the Stage's transactions from Content, not where the
//!   Stage places the awaited control; and the program is not busy elsewhere: no child process
//!   (a bounded worker), less than half a core spent ([`COMPUTING`]), the Stage's layout asleep.
//!
//! **A case goes on after a failed step.** Each failure is recorded (its line, step and reason,
//! the accessible tree, the output's picture on a host that gives one) and the next step runs, so
//! one run reports every failure a case meets; each later failure is marked as coming after the
//! first (`after_failure`, `first_failure_line`) and whether the screen changed between the two
//! (`screen_changed`), to tell root causes from their consequences ([`Failures`]). The case fails
//! when any step failed. A case-wide time limit ([`Reach::limit`]) ends it, the steps left
//! counted as a failure; each failure is also written to the case's journal as it happens, so a
//! crash loses none ([`Reach::journal`]).
//!
//! The expectations themselves are as strict as ever: a rule only stops a poll whose last look
//! failed, with that look's reason. Waits on a state that is still changing keep their whole
//! timeout: `moving`, `wait rest`, `settle` and the placing of every store kind are not watched,
//! and anything that moves or computes counts as a change. `patience 0` in a case (or
//! `drive --patient`) turns both rules off.
//!
//! **What a journey's steps may and may not touch.** `advance` moves only the clock the program
//! reads ([`Run::advance`]); `wait committed` and every `number` expectation read the program's own
//! labels through the Content thread ([`super::find::ask`]), never the document; `interrupt` is a
//! fault put to the root scope as an event, so the step writes nothing itself ([`Run::interrupt`]);
//! and `relaunch` only *checks* identity — it tells a new process over the project's data
//! directory from a second window of the same process, which proves neither a reopen nor a
//! transfer ([`Run::relaunch`]). Counters stay read-only: a case that wants a different count
//! must make the program produce it.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use lince_content::jobs::Poster;
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, Role};
use lince_content::text::LineInfo;
use lince_content::world::World;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PointerCtl, SnapshotImage, StageStatus};
use serde_json::json;

use super::case::{Case, Line, Payload, State, Step, Target};
use super::find::{self, Found};
use super::input;

/// A rejected composition also has a label. Require the checked document
/// and its own live text, even if a board added other items in the meantime.
fn starter_labels(
    w: &mut World,
    store: &lince_components::composition::CompositionStore,
    item: u32,
) -> Result<usize, String> {
    match store.checked(w, item) {
        Some(Ok(_)) => {}
        Some(Err(reason)) => return Err(format!("document rejected: {reason}")),
        None => return Err(format!(
            "item {item} awaiting document check, demand {:?}, {} Content jobs pending, {:?}",
            w.items[&item].demand, w.jobs.in_flight(), w.jobs.stats
        )),
    }
    let labels = w.rows.semantics.iter().filter(|&(&n, s)| {
        w.rows.is_live(n) && w.rows.item[n as usize] == item && s.role == Role::Label
            && w.rows.text.get(&n).is_some_and(|t| !t.text.is_empty())
    }).count();
    (labels > 0).then_some(labels).ok_or_else(|| format!("item {item} checked but no live text"))
}

/// What the window run lends a case: the Stage's control lane and status, Content's poster, the
/// way onto the Stage thread, and the first output.
pub struct Reach<'a> {
    pub ctl: &'a mut lince_wire::Sender<StageCtl>,
    pub status: &'a StageStatus,
    pub poster: Option<Poster>,
    pub adder: crate::adding::Adder,
    /// The first output: device px and scale.
    pub output: ([u32; 2], f32),
    /// Whether the host gives its picture back (`painted`, `snapshot`).
    pub picture: bool,
    /// Where pictures and crops are written.
    pub out_dir: PathBuf,
    /// Where each failure is written as it happens, a JSON line (the case's journal): the
    /// failures known before a crash, for the `drive` command.
    pub journal: Option<PathBuf>,
    /// The case's time limit from its first step: the steps left then are not run (a failure).
    pub limit: Option<Duration>,
}

/// A control Content has, where the Stage shows it.
#[derive(Clone, Debug)]
struct Seen {
    found: Found,
    /// Its box on the first output, logical px; `None`: no view shows it there.
    at: Option<[f32; 4]>,
    /// The part left for a pointer after clipping to every scroll viewport.
    visible: Option<[f32; 4]>,
    /// Where the Stage places it, logical px, on the output or off it; `None`: hidden, or no view
    /// places it.
    placed: Option<[f32; 4]>,
    hidden: bool,
}

impl Seen {
    fn button_target(&self) -> Option<(u32, lince_wire::NodeRef, u32)> {
        self.found.button_binding.map(|binding| {
            (
                self.found.item,
                lince_wire::NodeRef(self.found.node),
                binding,
            )
        })
    }

    /// Rebuilding a row at the same position can replace the handler.
    fn same_target(&self, other: &Self) -> bool {
        self.found.item == other.found.item
            && self.found.node == other.found.node
            && self.found.button_binding == other.found.button_binding
            && self.visible.zip(other.visible).is_some_and(|(a, b)| {
                a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= 0.5)
            })
    }

    fn fully_visible(&self) -> bool {
        self.placed.zip(self.visible).is_some_and(|(full, clip)| {
            (0..2).all(|i| {
                (full[i] - clip[i]).abs() <= 0.5
                    && (full[i] + full[i + 2] - clip[i] - clip[i + 2]).abs() <= 0.5
            })
        })
    }

    /// A scroll intent uses logical coordinates, but the Stage snaps the viewport edges to
    /// pixels. Leave a little room at the fold without making a tall label exceed its panel.
    fn label_margin(&self) -> f32 {
        self.found
            .viewports
            .iter()
            .fold(3.0_f32, |margin, (_, bounds)| {
                margin.min(((bounds[3] - self.found.rect[3]) * 0.5).max(0.0))
            })
    }
}

/// How many tries to scroll a control into view, at least, before the off-output rule ends its
/// wait.
const OFF_TRIES: u32 = 3;
/// How long, at least, a control stays at one place off the output before that rule ends its wait.
const OFF_FOR: Duration = Duration::from_millis(500);
/// How often the no-progress rule looks at the program.
const SAMPLE: Duration = Duration::from_millis(250);
/// The share of one core the program spends, between two looks of the no-progress rule, from
/// which it counts as computing (a change): a solve on a thread of its own that shows nothing
/// until it ends.
const COMPUTING: f64 = 0.5;

/// Whether this process has a child process (a bounded worker, a converter): the program waits
/// on work done elsewhere, which counts as a change for the no-progress rule.
fn children_running() -> bool {
    std::fs::read_dir("/proc/self/task").is_ok_and(|tasks| {
        tasks.flatten().any(|task| {
            std::fs::read_to_string(task.path().join("children"))
                .is_ok_and(|children| !children.trim().is_empty())
        })
    })
}

/// Whether the program spent at least [`COMPUTING`] of a core since the last look (`last`: when,
/// and its CPU time then, ms), which this look replaces.
fn computing(last: &mut Option<(Instant, f64)>, now: Instant, cpu_ms: f64) -> bool {
    let busy = last.is_some_and(|(then, cpu)| {
        let wall = now.duration_since(then).as_secs_f64() * 1e3;
        wall > 0.0 && (cpu_ms - cpu) / wall >= COMPUTING
    });
    *last = Some((now, cpu_ms));
    busy
}

/// The off-output rule: a control that is there, off the output, and stays at the same place
/// through the tries to scroll it into view.
#[derive(Clone, Copy, Debug, Default)]
struct OffOutput {
    node: Option<NodeIdx>,
    at: [f32; 4],
    first: Option<Instant>,
    tries: u32,
}

impl OffOutput {
    /// A moving clip or a new label at the same position is progress too.
    fn stuck_label(&mut self, last: Option<&Seen>, seen: &Seen, now: Instant) -> bool {
        if last.is_none_or(|s| !s.same_target(seen) || s.found.value != seen.found.value) {
            *self = Self::default();
        }
        seen.placed
            .is_some_and(|at| self.stuck(seen.found.node, at, now))
    }

    /// Notes a try at `now` to scroll control `node`, placed at `at` off the output, into view:
    /// whether it has stayed at that place through [`OFF_TRIES`] tries over [`OFF_FOR`]. Another
    /// control or another place starts the count again.
    fn stuck(&mut self, node: NodeIdx, at: [f32; 4], now: Instant) -> bool {
        let same =
            self.node == Some(node) && self.at.iter().zip(&at).all(|(a, b)| (a - b).abs() <= 0.5);
        if !same {
            *self = OffOutput {
                node: Some(node),
                at,
                first: Some(now),
                tries: 1,
            };
            return false;
        }
        self.tries += 1;
        self.tries >= OFF_TRIES
            && self
                .first
                .is_some_and(|first| now.duration_since(first) >= OFF_FOR)
    }
}

/// The no-progress rule: what the program showed at each look, and since when it is the same.
#[derive(Clone, Copy, Debug)]
struct Stillness {
    patience: Duration,
    last: Option<u64>,
    since: Instant,
}

impl Stillness {
    fn new(patience: Duration, now: Instant) -> Self {
        Stillness {
            patience,
            last: None,
            since: now,
        }
    }

    /// Notes a look at `now` (`None`: the program is busy or could not be asked, which counts as
    /// a change): whether it has shown the same for the whole patience.
    fn still(&mut self, sample: Option<u64>, now: Instant) -> bool {
        if sample.is_none() || sample != self.last {
            self.last = sample;
            self.since = now;
            return false;
        }
        now.duration_since(self.since) >= self.patience
    }
}

/// What a step says about itself in the record.
type Told = Result<Option<serde_json::Value>, String>;

/// Read both boundaries without posting a request to Content or waking Stage.
/// Image landings count textures committed to a frame. Presentation callbacks
/// count whole frames and can arrive later than their submissions.
struct Sample {
    started: Instant,
    deadlines: lince_stage::stage::presentation_meter::Deadlines,
    counters: [u64; 8],
    #[cfg(feature = "measure")]
    process: crate::window::measure::ProcSample,
}

impl Sample {
    fn counters(s: &StageStatus) -> [u64; 8] {
        [
            &s.frames[0],
            &s.shown[0],
            &s.skipped,
            &s.spin_writes,
            &s.txns,
            &s.images_prepared,
            &s.images_landed,
            &s.images_landing_ns_total,
        ]
        .map(|v| v.load(Ordering::Relaxed))
    }

    fn start(s: &StageStatus) -> Self {
        Self {
            #[cfg(feature = "measure")]
            process: crate::window::measure::ProcSample::take(),
            counters: Self::counters(s),
            deadlines: lince_stage::stage::presentation_meter::Deadlines::now(),
            started: Instant::now(),
        }
    }

    fn finish(self, s: &StageStatus) -> serde_json::Value {
        let seconds = self.started.elapsed().as_secs_f64();
        let d = self.deadlines.elapsed();
        let after = Self::counters(s);
        let [
            submitted,
            shown,
            skipped,
            spins,
            transactions,
            prepared,
            landed,
            landing_ns,
        ] = std::array::from_fn(|i| after[i].wrapping_sub(self.counters[i]));
        #[allow(unused_mut)]
        let mut result = json!({
            "seconds": seconds,
            "submitted": submitted, "shown": shown, "skipped": skipped,
            "spin_writes": spins, "content_transactions": transactions,
            "images_prepared": prepared, "images_landed": landed,
            "mean_image_landing_ms": (landed > 0).then(|| landing_ns as f64 / landed as f64 / 1e6),
            "stage_presentations": {"on_time":d.on_time, "late":d.late, "unknown":d.unknown},
        });
        #[cfg(feature = "measure")]
        {
            result["process"] = crate::window::measure::ProcSample::take().since(&self.process);
        }
        result
    }
}

/// Equal time for each segment, including the exact last point.
fn along(points: &[[f64; 2]], fraction: f64) -> [f64; 2] {
    let step = fraction * (points.len() - 1) as f64;
    let i = step as usize;
    let Some(next) = points.get(i + 1) else {
        return points[i];
    };
    std::array::from_fn(|k| points[i][k] + (next[k] - points[i][k]) * (step - i as f64))
}

struct Run<'a> {
    r: Reach<'a>,
    timeout: Duration,
    /// The no-progress rule's patience; `None`: every wait polls its whole timeout (both rules
    /// off).
    patience: Option<Duration>,
    /// The step being carried out, as the case writes it: what a wait that ends early names.
    awaited: String,
    /// The off-output rule's count in the poll under way.
    off: OffOutput,
    /// The no-progress rule's last look at the program's CPU time: when, and the time then (ms).
    cpu_seen: Option<(Instant, f64)>,
    /// Why the poll under way gives up now (the off-output rule).
    give_up: Option<String>,
    /// The usable rectangle the case set, logical px.
    usable: Option<[f32; 4]>,
    /// An immediately following snapshot keeps the exact frame checked for readable text.
    painted_frame: Option<SnapshotImage>,
    /// The case's time limit: no wait polls past it.
    case_deadline: Option<Instant>,
    /// The clock `advance` moves, installed on this thread and on the Content thread; `None`
    /// without `clock virtual`, when the program reads the real clock and `advance` is refused.
    clock: Option<Arc<lince_wire::time::test_clock::VirtualClock>>,
    clock_ready: bool,
    /// What the process before left over this case's project ([`LAUNCH`]); `None`: this is the
    /// first process over it, or the case keeps no `data "…"` folder.
    launch: Option<serde_json::Value>,
    /// What the project's folder held before this process prepared it ([`ORIGIN`]): the
    /// originating journal a reopen in the same installation recovers from, and a transfer must
    /// not have.
    origin: Option<serde_json::Value>,
    /// `recipient`: the case runs on a clean installation of its own.
    recipient: bool,
    /// The places `revoke` withdrew write permission from, with what they had.
    revoked: Revoked,
    /// The mixed trial placed a separate Castle before the first foreground action.
    mixed: bool,
    /// The Ailuros workloads begun and not yet ended, by identifier.
    remembered: std::collections::BTreeMap<String, String>,
    workloads: std::collections::BTreeMap<String, crate::driver::ailuros_project::workload::Begun>,
    /// The places `detach` moved out of reach, to be put back.
    detached: Detached,
    /// Inputs the case expects at relaunch, resolved inside the run's scratch HOME.
    grants: Vec<(super::case::GrantMode, PathBuf)>,
}

/// The file in a case's project folder naming the process that last opened it: how `relaunch`
/// tells a new process over the same data directory from a second window of the same process.
pub(super) const LAUNCH: &str = "launch.json";

/// The file in a case's project folder recording what the folder held before this process
/// prepared it: the originating journal, the Cell and scene a case before it wrote there. Written
/// by `suite` before the case's Cell is opened, so this process's own writes are never counted.
pub(super) const ORIGIN: &str = "origin.json";

/// Places a case's `revoke` steps made read-only, with the permissions each had: restored when
/// the case ends ([`Revoked::restore`], and on drop), last revoked first.
#[derive(Default)]
struct Revoked(Vec<(PathBuf, std::fs::Permissions)>);

impl Revoked {
    fn restore(&mut self) {
        while let Some((path, permissions)) = self.0.pop() {
            let _ = std::fs::set_permissions(&path, permissions);
        }
    }
}

impl Drop for Revoked {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Places a case's `detach` steps moved out of reach, each with where it went: put back when the
/// case ends ([`Detached::restore`], and on drop), last detached first.
#[derive(Default)]
struct Detached(Vec<(PathBuf, PathBuf)>);

impl Detached {
    fn restore(&mut self) {
        while let Some((place, away)) = self.0.pop() {
            let _ = std::fs::rename(&away, &place);
        }
    }
}

impl Drop for Detached {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Moves `path` out of reach, as an unplugged device takes its files: renamed to a hidden sibling
/// on the same file system, so nothing is copied or lost. The place must be there, must not be a
/// link, and its hidden sibling must not exist yet. Where it went.
fn detach_at(path: &Path, detached: &mut Detached) -> Result<PathBuf, String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("{} is not there to detach ({e})", path.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{} is a link; detach names the place itself",
            path.display()
        ));
    }
    let name = path
        .file_name()
        .ok_or_else(|| format!("{} names no place", path.display()))?;
    let mut hidden = std::ffi::OsString::from(".");
    hidden.push(name);
    hidden.push(".detached");
    let away = path.with_file_name(hidden);
    if std::fs::symlink_metadata(&away).is_ok() {
        return Err(format!("{} is already there", away.display()));
    }
    std::fs::rename(path, &away).map_err(|e| format!("{}: {e}", path.display()))?;
    detached.0.push((path.to_path_buf(), away.clone()));
    Ok(away)
}

/// Replaces the first `old` in the file `path` with `new`, as another program editing it would.
/// The file must be there, must be a file and must not be a link, and must hold `old`.
fn rewrite_at(path: &Path, old: &str, new: &str) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("{} is not there to rewrite ({e})", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!("{} is not a file; rewrite names one file", path.display()));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if old.is_empty() || !text.contains(old) {
        return Err(format!("{} holds no “{old}” to replace", path.display()));
    }
    std::fs::write(path, text.replacen(old, new, 1))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Appends one line to the file `path`, as another program saving there would. The file must be
/// there, must be a file and must not be a link. Its size before and after.
fn alter_at(path: &Path) -> Result<(u64, u64), String> {
    use std::io::Write;
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("{} is not there to alter ({e})", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!(
            "{} is not a file; alter names one file",
            path.display()
        ));
    }
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(b"\nedited by another program\n")
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let after = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    Ok((meta.len(), after))
}

/// Withdraws write permission from `path`: a folder becomes `0o555`, a file `0o444`. The place
/// must be there and must not be a link; its permissions are kept in `revoked` to be restored.
/// The mode set.
fn revoke_at(path: &Path, revoked: &mut Revoked) -> Result<u32, String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("{} is not there to revoke ({e})", path.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{} is a link; revoke names the place itself",
            path.display()
        ));
    }
    let mode = if meta.is_dir() { 0o555 } else { 0o444 };
    let original = meta.permissions();
    #[allow(unused_mut)]
    let mut read_only = original.clone();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        read_only.set_mode(mode);
    }
    #[cfg(not(unix))]
    read_only.set_readonly(true);
    std::fs::set_permissions(path, read_only).map_err(|e| format!("{}: {e}", path.display()))?;
    revoked.0.push((path.to_path_buf(), original));
    Ok(mode)
}

/// What the folder held before this process ([`ORIGIN`]); `None` for a case without a `data "…"`
/// folder.
fn read_origin(case: &Case) -> Option<serde_json::Value> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let text = std::fs::read_to_string(home.join(case.data.as_ref()?).join(ORIGIN)).ok()?;
    serde_json::from_str(&text).ok()
}

/// The event a case's `interrupt` puts to the root scope: a fault the Castle's writer honours at
/// the named point. The step itself writes nothing of the document.
pub(super) const INTERRUPT_EVENT: &str = "drive-interrupt";

/// The number a readable value states: its first figure, its thousands' commas removed and its
/// unit and the words around it ignored, so `30,720 changes`, `2.500 V` and `−1.667 V` all read as
/// the figure the specification states. No exponent is read: a case asks for the figure a person
/// sees. `None` when the value states none (`unsaved draft`).
pub(super) fn reading(text: &str) -> Option<f64> {
    let chars: Vec<char> = text
        .chars()
        .map(|c| if c == '\u{2212}' { '-' } else { c })
        .collect();
    let digit = |i: usize| chars.get(i).is_some_and(char::is_ascii_digit);
    let mut i = 0;
    while i < chars.len() {
        let mut figure = String::new();
        let mut at = i;
        if matches!(chars.get(at), Some('-' | '+')) && digit(at + 1) {
            figure.push(chars[at]);
            at += 1;
        }
        let mut seen = false;
        while at < chars.len() {
            let c = chars[at];
            if c.is_ascii_digit() {
                seen = true;
                figure.push(c);
                at += 1;
            } else if c == ',' && seen && digit(at + 1) {
                at += 1;
            } else if c == '.' && seen && !figure.contains('.') && digit(at + 1) {
                figure.push(c);
                at += 1;
            } else {
                break;
            }
        }
        if seen {
            return figure.parse().ok();
        }
        i += 1;
    }
    None
}

/// The mark this process leaves over a case's project, and the one it found there: the project
/// folder is the case's `data "…"` folder of the run's scratch HOME, the one a later process
/// reopens. A case without such a folder leaves no mark and finds none.
fn mark_launch(case: &Case) -> Option<serde_json::Value> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let path = home.join(case.data.as_ref()?).join(LAUNCH);
    let found = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(
        &path,
        json!({ "pid": std::process::id(), "case": case.name, "by": "the case's own program" })
            .to_string(),
    );
    found
}

/// Whether a `relaunch` step is satisfied, and what it records ([`Run::relaunch`] for why):
/// `mark` is what the project's folder holds, `me` this process's id, `recipient` whether the case
/// is a clean installation, and `missing` the granted places that are not there.
fn relaunched(
    mark: Option<&serde_json::Value>,
    origin: Option<&serde_json::Value>,
    me: u32,
    recipient: bool,
    missing: &[String],
    granted: usize,
) -> Result<serde_json::Value, String> {
    // The originating journal: the Cell and scene files a process before this one left in the
    // project's folder.
    let journal = origin
        .and_then(|o| o.pointer("/journal/files"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    if recipient {
        if journal > 0 {
            return Err(format!(
                "this installation already holds an originating journal ({journal} Cell and scene file(s) written before it started): a transfer must open the archive alone, never recover from the sender's journal"
            ));
        }
        if let Some(mark) = mark {
            return Err(format!(
                "this installation is not clean: {} opened the project before it, so a transfer would be proved by the sender's own leftovers ({mark})",
                mark.get("case")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("another process")
            ));
        }
        if granted == 0 {
            return Err("A transfer needs a verified input to reopen.".into());
        }
        if !missing.is_empty() {
            return Err(format!(
                "the recipient was given nothing to open: {} is not there",
                missing.join(", ")
            ));
        }
        return Ok(json!({
            "recipient": true,
            "shape": "transfer",
            "pid": me,
            "granted": granted,
            "originating_journal": 0
        }));
    }
    let Some(mark) = mark else {
        return Err(
            "this is the first process over the project: a relaunch needs the `data \"…\"` folder a preceding case saved into, so the reopen happens in a process of its own"
                .into(),
        );
    };
    if mark.get("pid").and_then(serde_json::Value::as_u64) == Some(u64::from(me)) {
        return Err(format!(
            "the project was last opened by this same process ({me}): a second window in the same process is not a relaunch"
        ));
    }
    if !missing.is_empty() {
        return Err(format!(
            "the relaunched process was not given {}",
            missing.join(", ")
        ));
    }
    // A reopen in the same installation is a recovery: the journal the case before it wrote is
    // there to recover from. Without it this proves neither a recovery nor a transfer.
    if journal == 0 {
        return Err(
            "the project's folder holds no originating journal (no Cell or scene written before this process): a recovery reopens over the journal of the case before it"
                .into(),
        );
    }
    Ok(json!({
        "shape": "recovery",
        "pid": me,
        "was_opened_by": mark,
        "originating_journal": origin.and_then(|o| o.get("journal")),
    }))
}

/// The case's granted places, resolved inside the run's scratch HOME (the only HOME a case has).
fn granted(case: &Case) -> Vec<(super::case::GrantMode, PathBuf)> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    case.input_grants()
        .map(|g| (g.mode, home.join(&g.path)))
        .collect()
}

fn meets(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = (
        (a[0] + a[2]).min(b[0] + b[2]),
        (a[1] + a[3]).min(b[1] + b[3]),
    );
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// Of every control the target names, the one on the output: the last of several unless `#N`
/// chose.
fn pick(t: &Target, all: &[Seen]) -> Result<Seen, String> {
    // A newly opened view can have a label below its fold while a copy
    // restored on relaunch still shows that label. Scroll the new view
    // instead of reading the copy underneath it. Explicit #N is already
    // resolved by find::look. Counts and absence still inspect every row.
    let owner = t.within.as_ref().and_then(|_| {
        all.iter().rev().find(|s| !s.hidden).map(|s| s.found.item)
    });
    if let Some(s) = all.iter().rev().find(|s| {
        s.at.is_some() && owner.is_none_or(|item| item == s.found.item)
    }) {
        return Ok(s.clone());
    }
    Err(match all.last() {
        None => format!("no {t}"),
        Some(s) if s.hidden => format!("{t} is hidden"),
        Some(_) => format!("{t} is not on the output"),
    })
}

/// Whether item `item`'s page has finished rebuilding: no reactive work waits for a flush
/// (a press's handler set a signal whose effects rebuild the page), and the item neither waits
/// for its build nor for its layout.
fn page_settled(w: &World, item: u32) -> bool {
    !w.rt.pending() && !w.layout_dirty.contains(&item) && !w.wants_build.contains(&item)
}

fn boxed(b: [f32; 4]) -> String {
    format!("[{:.1} {:.1} {:.1} {:.1}]", b[0], b[1], b[2], b[3])
}

/// Relative luminance of an sRGB colour (WCAG).
fn luminance(rgb: [u8; 3]) -> f64 {
    let lin = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
}

/// The contrast ratio of two colours (1 to 21).
pub(super) fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Of a crop's pixels (RGB): its background (the most frequent colour, in steps of 8 a channel)
/// and how many pixels stand out from it with a contrast of at least 3 (`05am` §4, §5).
pub(super) fn ink(pixels: &[[u8; 3]]) -> ([u8; 3], usize) {
    let mut counts: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
    for p in pixels {
        *counts
            .entry([p[0] & 0xF8, p[1] & 0xF8, p[2] & 0xF8])
            .or_default() += 1;
    }
    let background = counts
        .into_iter()
        .max_by_key(|(colour, n)| (*n, *colour))
        .map_or([0, 0, 0], |(c, _)| c);
    (
        background,
        pixels
            .iter()
            .filter(|p| contrast(**p, background) >= 3.0)
            .count(),
    )
}

/// A long first line cannot supply the contrast evidence for a missing last line.
/// Use the actual wrapped lines from Content, including the label's top padding.
fn line_ink(
    crop: &[[u8; 3]],
    width: usize,
    background: [u8; 3],
    lines: &[LineInfo],
    offset: f32,
    scale: f32,
) -> Result<Vec<usize>, String> {
    if width == 0 || !scale.is_finite() || scale <= 0.0 {
        return Err("invalid label geometry".into());
    }
    let mut counts = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let glyphs = line.glyphs.1 - line.glyphs.0;
        if glyphs == 0 {
            continue;
        }
        let start = (offset + line.top * scale).round();
        let end = (offset + (line.top + line.height) * scale).round();
        if start < 0.0 || end <= start || end > (crop.len() / width) as f32 {
            return Err(format!("line {} extends beyond the picture", index + 1));
        }
        let pixels = crop[start as usize * width..end as usize * width]
            .iter()
            .filter(|p| contrast(**p, background) >= 3.0)
            .count();
        let needed = glyphs as usize * 3;
        if pixels < needed {
            return Err(format!(
                "line {} has {pixels} contrasting pixels, needs {needed}",
                index + 1
            ));
        }
        counts.push(pixels);
    }
    Ok(counts)
}

impl Run<'_> {
    fn poster(&self) -> Result<&Poster, String> {
        self.r
            .poster
            .as_ref()
            .ok_or_else(|| "the Content thread gave no poster".to_string())
    }

    fn send(&mut self, m: StageCtl) {
        self.r.ctl.flush();
        self.r.ctl.send(m);
        self.r.ctl.flush();
    }

    fn frames(&self) -> u64 {
        self.r.status.frames[0].load(Ordering::Relaxed)
    }

    /// The first output in logical px.
    fn output(&self) -> [f32; 4] {
        let s = self.r.output.1.max(1e-3);
        [
            0.0,
            0.0,
            self.r.output.0[0] as f32 / s,
            self.r.output.0[1] as f32 / s,
        ]
    }

    /// Polls `f` until it succeeds or the case's timeout passes; the last reason then. For a
    /// state that may still be changing: neither rule of the module's doc ends it early.
    fn until<T>(&mut self, f: impl FnMut(&mut Self) -> Result<T, String>) -> Result<T, String> {
        self.poll(None, f)
    }

    /// [`Run::until`] for a wait on control `t`: it also ends, failed with the last reason, when
    /// the off-output or the no-progress rule says waiting longer cannot change its outcome.
    fn watched<T>(
        &mut self,
        t: &Target,
        f: impl FnMut(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        self.poll(Some(t), f)
    }

    fn poll<T>(
        &mut self,
        watch: Option<&Target>,
        mut f: impl FnMut(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let start = Instant::now();
        let deadline = self
            .case_deadline
            .map_or(start + self.timeout, |d| d.min(start + self.timeout));
        let patience = self.patience;
        let watch = watch.filter(|_| patience.is_some());
        let mut still = patience
            .filter(|_| watch.is_some())
            .map(|patience| Stillness::new(patience, start));
        let mut next_look = start;
        self.off = OffOutput::default();
        self.give_up = None;
        self.cpu_seen = None;
        loop {
            let tried = f(self);
            let give_up = self.give_up.take();
            let e = match tried {
                Ok(v) => return Ok(v),
                Err(e) => e,
            };
            let now = Instant::now();
            if now >= deadline {
                return Err(format!("{e} (waited {:.1} s)", self.timeout.as_secs_f64()));
            }
            let Some(t) = watch else {
                thread::sleep(Duration::from_millis(15));
                continue;
            };
            if let Some(why) = give_up {
                return Err(format!(
                    "{e} ({why}: the wait ended after {:.1} s of its {:.1} s)",
                    start.elapsed().as_secs_f64(),
                    self.timeout.as_secs_f64()
                ));
            }
            if let Some(still) = still.as_mut()
                && now >= next_look
            {
                next_look = now + SAMPLE;
                let sample = self.sample(t);
                if still.still(sample, Instant::now()) {
                    return Err(format!(
                        "{e} (nothing changed for {:.1} s while waiting for {t} at `{}`: the accessible tree, the labels' values, the jobs, the Stage's transactions and frames, and where {t} is placed all stayed the same, so the wait ended after {:.1} s of its {:.1} s)",
                        still.patience.as_secs_f64(),
                        self.awaited,
                        start.elapsed().as_secs_f64(),
                        self.timeout.as_secs_f64()
                    ));
                }
            }
            thread::sleep(Duration::from_millis(15));
        }
    }

    /// What the program shows now, as one number, for the no-progress rule: the accessible tree
    /// (controls, names, values, states, boxes), the jobs' counts, the Stage's transactions, the
    /// frames it drew other than a clock hand's steps, and where it places the controls `t` names. `None` when the program is busy (a job in flight,
    /// a child process, a bench's thread at work, half a core or more spent since the last look,
    /// the Stage's layout awake)
    /// or the Content thread did not answer: each counts as a change.
    fn sample(&mut self, t: &Target) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let busy = computing(&mut self.cpu_seen, Instant::now(), cpu_ms());
        if busy
            || children_running()
            || super::background_work()
            || self.r.status.dyn_awake.load(Ordering::Relaxed)
        {
            return None;
        }
        let txns = self.r.status.txns.load(Ordering::Relaxed);
        // The frames the Stage drew for anything but a clock hand's step (a camera flight, a
        // glide, a refinement drawing in): a Stage-side animation is progress although the tree
        // and the transactions stay the same.
        let drawn = self
            .frames()
            .saturating_sub(self.r.status.spin_writes.load(Ordering::Relaxed));
        let content = find::ask(self.poster().ok()?, |w: &mut World| {
            (w.jobs.in_flight() == 0).then(|| {
                let mut h = std::hash::DefaultHasher::new();
                find::hash_tree(w, &mut h);
                let jobs = w.jobs.stats;
                (jobs.started, jobs.finished, jobs.cancelled).hash(&mut h);
                h.finish()
            })
        })
        .ok()??;
        let placed: Vec<Option<[u32; 4]>> = self
            .see(t)
            .ok()?
            .iter()
            .map(|s| s.placed.map(|b| b.map(f32::to_bits)))
            .collect();
        let mut h = std::hash::DefaultHasher::new();
        (content, txns, drawn, placed).hash(&mut h);
        Some(h.finish())
    }

    /// Every control the target names, each with where the Stage shows it.
    fn see(&mut self, t: &Target) -> Result<Vec<Seen>, String> {
        let target = t.clone();
        let found = find::ask(self.poster()?, move |w: &mut World| find::look(w, &target))?;
        let out = self.output();
        Ok(found
            .into_iter()
            .map(|found| {
                let located = self.r.adder.locate(0, found.item, found.slot, found.rect);
                let hidden = located.is_some_and(|(_, hidden)| hidden);
                let placed = located.map(|(b, _)| b).filter(|_| !hidden);
                // A scrolled child may intersect the output while lying entirely beyond
                // the panel's fold. Preserve its full geometry for reveal and layout checks.
                let visible = placed.and_then(|b| {
                    let visible = meets(b, out)?;
                    found
                        .viewports
                        .iter()
                        .try_fold(visible, |region, &(slot, bounds)| {
                            let (clip, _) = self.r.adder.locate(0, found.item, slot, bounds)?;
                            meets(region, clip)
                        })
                });
                Seen {
                    found,
                    at: placed.filter(|_| visible.is_some()),
                    visible,
                    placed,
                    hidden,
                }
            })
            .collect())
    }

    /// The control the target names, on the output: the last of several unless `#N` chose.
    fn one(&mut self, t: &Target) -> Result<Seen, String> {
        let all = self.see(t)?;
        pick(t, &all)
    }

    /// [`Run::one`] for a step that looks for a control as a person does: one that is there but
    /// off the output (below a panel's fold, scrolled away in its list) is scrolled to before the
    /// next look ([`Run::reveal`]). The presses and the waits and expectations that a control
    /// shows go through it; the ones that it does not show (`gone`, `showing N`) do not, so they
    /// never scroll a panel to find what they test is away. A control the Stage places off the
    /// output that the scrolling leaves where it was is the off-output rule's (the module's doc).
    fn sought(&mut self, t: &Target) -> Result<Seen, String> {
        let all = self.see(t)?;
        match pick(t, &all) {
            Err(e) => {
                // Present but off the output: it may be scrolled away in its panel.
                if let Some(s) = all.iter().rev().find(|s| !s.hidden) {
                    // Fiote's message can grow and scroll to its caret between reading
                    // the field's box and locating it on the Stage. Check the focused
                    // control again before a stale box scrolls it back to the first line.
                    if s.found.focused && s.found.role == Role::TextInput {
                        let next = self.see(t)?;
                        if let Ok(visible) = pick(t, &next) {
                            return Ok(visible);
                        }
                        if !next.iter().any(|x| {
                            !x.hidden
                                && x.found.item == s.found.item
                                && x.found.node == s.found.node
                                && x.placed == s.placed
                        }) {
                            return Err(e);
                        }
                    }
                    let (node, placed) = (s.found.node, s.placed);
                    self.reveal(node)?;
                    if let Some(at) = placed
                        && self.off.stuck(node, at, Instant::now())
                    {
                        self.give_up = Some(format!(
                            "it stays off the output at {} after {} tries to scroll it into view",
                            boxed(at),
                            self.off.tries
                        ));
                    }
                }
                Err(e)
            }
            found => found,
        }
    }

    /// Scrolls the containers that hold control `node` until it shows, as a person scrolls to a
    /// control before pressing it (`World::scroll_into_view`: nothing moves when it shows
    /// already), then has the Stage draw a frame with the move: a control below a panel's fold is
    /// otherwise pressed where the panel clips it, on nothing.
    fn reveal(&mut self, node: NodeIdx) -> Result<(), String> {
        self.reveal_with_margin(node, 0.0)
    }

    fn reveal_with_margin(&mut self, node: NodeIdx, margin: f32) -> Result<(), String> {
        find::ask(self.poster()?, move |w: &mut World| {
            w.scroll_into_view(node, margin)
        })?;
        // A turn later, the transaction that carries the move has gone to the Stage.
        find::ask(self.poster()?, |_: &mut World| ())?;
        let (before, t) = (self.frames(), Instant::now());
        self.send(StageCtl::Redraw { output: 0 });
        while self.frames() == before && t.elapsed() < Duration::from_secs(1) {
            thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    /// The middle of what shows of a control, device px.
    fn middle(&self, s: &Seen) -> [f64; 2] {
        let b = s.visible.unwrap_or([0.0; 4]);
        let scale = f64::from(self.r.output.1);
        [
            f64::from(b[0] + b[2] / 2.0) * scale,
            f64::from(b[1] + b[3] / 2.0) * scale,
        ]
    }

    fn pointer(&mut self, pos: [f64; 2], kind: PointerCtl) {
        if matches!(kind, PointerCtl::Press { .. }) {
            for interval in self.workloads.values_mut() {
                interval.pressed();
            }
        }
        self.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind,
        });
    }

    /// The pointer over the control, once it stands still: a control that moved since it was
    /// found is found again, so a press never lands where the control was.
    fn point_at(&mut self, t: &Target) -> Result<(Seen, [f64; 2]), String> {
        // Input sent before (the step before's press) reaches the Content thread ahead of what
        // is asked next: the Stage takes control messages in order and routes a press as it takes
        // it, and the Content thread handles routed input before what is posted to it.
        self.stage_caught_up()?;
        let mut missed = None;
        for _ in 0..4 {
            // The control's page has finished rebuilding: no reactive work waits, its item is
            // neither waiting for a build nor laid out stale. A press now lands on the page that
            // will answer it, not on the rows a rebuild is about to replace.
            let sought = self.watched(t, |r| {
                let s = r.sought(t)?;
                let item = s.found.item;
                if find::ask(r.poster()?, move |w: &mut World| page_settled(w, item))? {
                    Ok(s)
                } else {
                    Err(format!("{t}'s page is still being rebuilt"))
                }
            })?;
            self.reveal(sought.found.node)?;
            let mut seen = self.watched(t, |r| r.one(t))?;
            // A page rebuilt by the step before (a press the Content thread took only now) has
            // the control again as a new row: the old one was revealed, or nothing was when it
            // had gone, and the new one may still sit below its panel's fold. Reveal that one.
            if seen.found.node != sought.found.node {
                self.reveal(seen.found.node)?;
                seen = self.watched(t, |r| r.one(t))?;
            }
            // A reveal may have observed the presentation of an older
            // frame. The control can already have its final coordinates in
            // Content while the Stage still routes to the old hit regions.
            // Hover consists of one motion, so it too must wait for the map.
            let item = seen.found.item;
            let (turn, shown) = self.hit_turn(item)?;
            if let Some(turn) = turn.filter(|t| *t > shown) {
                self.send(StageCtl::Redraw { output: 0 });
                self.watched(t, |r| {
                    let (_, shown) = r.hit_turn(item)?;
                    if shown < turn {
                        Err(format!("{t} needs layout {turn}, the output still shows {shown}"))
                    } else {
                        Ok(())
                    }
                })?;
                let displayed = self.one(t)?;
                if !seen.same_target(&displayed) {
                    continue;
                }
                seen = displayed;
            }
            let p = self.middle(&seen);
            self.pointer(p, PointerCtl::Motion);
            thread::sleep(Duration::from_millis(40));
            let again = self.one(t)?;
            if !seen.same_target(&again) {
                continue;
            }
            // Scrolling can change the point under the pointer without a new
            // Content map. Check the last flip before sending a single press.
            if let Some(expected) = again.button_target() {
                let (reply, rx) = std::sync::mpsc::channel();
                self.send(StageCtl::DisplayedControl {
                    output: 0,
                    pos: p,
                    reply,
                });
                let actual = rx
                    .recv_timeout(Duration::from_secs(5))
                    .map_err(|_| "the Stage did not answer the displayed control probe")?;
                if actual != Some(expected) {
                    missed = Some(format!(
                        "{t} at {p:?} needs {expected:?}, the output shows {actual:?}"
                    ));
                    self.send(StageCtl::Redraw { output: 0 });
                    continue;
                }
            }
            return Ok((again, p));
        }
        Err(missed.unwrap_or_else(|| format!("{t} kept moving")))
    }

    fn hit_turn(&mut self, item: u32) -> Result<(Option<u64>, u64), String> {
        let (reply, rx) = std::sync::mpsc::channel();
        self.send(StageCtl::HitProbe { item, reply });
        let probe = rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| "the Stage did not answer the hit map probe")?;
        let shown = probe.flipped_turn.first().copied().ok_or("no primary output")?;
        Ok((probe.maps.first().map(|(turn, _)| *turn), shown))
    }

    /// Keys go to the focused control: before they are sent, the input before them (the press
    /// that focused it) has reached the Content thread and the reactive work it started has run,
    /// so the focus and the page it rebuilt are in place.
    fn keys_ready(&mut self) -> Result<(), String> {
        self.stage_caught_up()?;
        self.until(|r| {
            if find::ask(r.poster()?, |w: &mut World| !w.rt.pending())? {
                Ok(())
            } else {
                Err("the page is still being rebuilt".to_string())
            }
        })
    }

    /// Waits for the Stage to answer a probe of view 0: everything sent to it before is taken.
    fn stage_caught_up(&mut self) -> Result<(), String> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.send(StageCtl::Probe { view: 0, reply: tx });
        rx.recv_timeout(Duration::from_secs(5))
            .map(|_| ())
            .map_err(|_| "the Stage did not answer a probe".to_string())
    }

    fn click(&mut self, t: &Target, right: bool) -> Told {
        let (seen, p) = self.point_at(t)?;
        if seen.found.disabled {
            return Err(format!("{t} is disabled"));
        }
        let button = if right {
            lince_wire::button::RIGHT
        } else {
            lince_wire::button::LEFT
        };
        self.pointer(p, PointerCtl::Press { button });
        self.pointer(p, PointerCtl::Release { button });
        Ok(Some(json!({ "at": [p[0], p[1]] })))
    }

    /// `drag`: the left button pressed at `from` (the control's centre by default), the pointer
    /// moved through `path` about every 8 device px, a frame's time apart, then released at the
    /// last point. Points are logical px from the control's top-left corner.
    fn drag(
        &mut self,
        t: &Target,
        from: Option<[f32; 2]>,
        path: &[[f32; 2]],
        right: bool,
        seconds: Option<f64>,
    ) -> Told {
        let (seen, centre) = self.point_at(t)?;
        if seen.found.disabled {
            return Err(format!("{t} is disabled"));
        }
        let b = seen.at.unwrap_or([0.0; 4]);
        let scale = f64::from(self.r.output.1);
        let at = |p: [f32; 2]| {
            [
                f64::from(b[0] + p[0]) * scale,
                f64::from(b[1] + p[1]) * scale,
            ]
        };
        let start = from.map_or(centre, at);
        let button = if right {
            lince_wire::button::RIGHT
        } else {
            lince_wire::button::LEFT
        };
        let frame = Duration::from_millis(16);
        if let Some(seconds) = seconds {
            self.check_duration(Duration::from_secs_f64(seconds) + frame * 3)?;
        }
        self.pointer(start, PointerCtl::Motion);
        thread::sleep(frame);
        self.pointer(start, PointerCtl::Press { button });
        thread::sleep(frame);
        if let Some(seconds) = seconds {
            let points: Vec<_> = std::iter::once(start)
                .chain(path.iter().copied().map(at))
                .collect();
            let duration = Duration::from_secs_f64(seconds);
            let sample = Sample::start(self.r.status);
            // Deliver at 120 Hz on absolute deadlines. Skip missed samples
            // instead of replaying a burst of stale positions after a delay.
            let ticks = (seconds * 120.).ceil() as u32;
            let (mut tick, mut sent) = (0, 0);
            while tick < ticks {
                let due = duration.mul_f64(f64::from(tick + 1) / f64::from(ticks));
                thread::sleep(due.saturating_sub(sample.started.elapsed()));
                let elapsed = sample.started.elapsed().min(duration).as_secs_f64();
                tick = (tick + 1)
                    .max((elapsed / seconds * f64::from(ticks)) as u32)
                    .min(ticks);
                let point = along(&points, f64::from(tick) / f64::from(ticks));
                self.pointer(point, PointerCtl::Motion);
                sent += 1;
            }
            let mut detail = sample.finish(self.r.status);
            let last = *points.last().unwrap();
            thread::sleep(frame);
            self.pointer(last, PointerCtl::Release { button });
            detail["from"] = json!(start);
            detail["to"] = json!(last);
            detail["motions"] = json!(sent);
            detail["skipped_motions"] = json!(ticks - sent);
            return Ok(Some(detail));
        }
        let mut last = start;
        for p in path {
            let end = at(*p);
            let steps = ((end[0] - last[0]).hypot(end[1] - last[1]) / 8.0)
                .ceil()
                .clamp(1.0, 256.0) as usize;
            for i in 1..=steps {
                let f = i as f64 / steps as f64;
                self.pointer(
                    [
                        last[0] + (end[0] - last[0]) * f,
                        last[1] + (end[1] - last[1]) * f,
                    ],
                    PointerCtl::Motion,
                );
                thread::sleep(frame);
            }
            thread::sleep(frame * 4);
            last = end;
        }
        self.pointer(last, PointerCtl::Release { button });
        Ok(Some(
            json!({ "from": [start[0], start[1]], "to": [last[0], last[1]] }),
        ))
    }

    fn key(&mut self, chord: &str) -> Told {
        self.key_edges(chord, &[true, false])
    }

    /// The key's edges in this order: pressed (`true`), released (`false`).
    fn key_edges(&mut self, chord: &str, edges: &[bool]) -> Told {
        let key = input::chord(chord)?;
        self.keys_ready()?;
        for &pressed in edges {
            self.send(StageCtl::KeyEvent {
                keysym: key.keysym,
                code: key.code,
                pressed,
                repeat: false,
                mods: lince_wire::Mods(key.mods),
                text: if pressed { key.text.clone() } else { None },
                t_dev: lince_wire::now_ns(),
            });
        }
        Ok(None)
    }

    fn type_text(&mut self, text: &str) -> Told {
        self.keys_ready()?;
        for ch in home_typed(text).chars() {
            match input::typed(ch) {
                Some(key) => {
                    for pressed in [true, false] {
                        self.send(StageCtl::KeyEvent {
                            keysym: key.keysym,
                            code: key.code,
                            pressed,
                            repeat: false,
                            mods: lince_wire::Mods(key.mods),
                            text: if pressed { key.text.clone() } else { None },
                            t_dev: lince_wire::now_ns(),
                        });
                    }
                }
                None => self.send(StageCtl::Ime {
                    ev: lince_wire::ImeEvent::Commit {
                        text: ch.to_string().into(),
                    },
                    t_dev: lince_wire::now_ns(),
                }),
            }
        }
        Ok(None)
    }

    /// `settle`: `rest` for at most `seconds`; whether it came to rest goes into the record.
    fn settle(&mut self, seconds: f64) -> Told {
        Ok(Some(
            match self.rest_within(Duration::from_secs_f64(seconds)) {
                Ok(_) => json!({ "rest": true }),
                Err(e) => json!({ "rest": false, "why": e }),
            },
        ))
    }

    fn rest(&mut self) -> Told {
        self.rest_within(self.timeout.max(Duration::from_secs(40)))
    }

    /// At rest: the output idle, no raster work, the Dynamics world asleep, and no frame for
    /// 250 ms but those that only moved a clock's hand. A clock that turns (the Time Castle's dial
    /// and cursor, `lince_life::castle`) writes its node as often as its hand travels its step and
    /// draws a frame each time, about ten a second for an hour's face on the Showoff, by design;
    /// those frames are the Stage's spin writes, and a turn whose frames number no more than its
    /// spin writes moved nothing else. Anything else that draws (a Content change, a glide, a
    /// camera flight, a body moving) adds frames beyond them and restarts the 250 ms.
    fn rest_within(&mut self, limit: Duration) -> Told {
        let deadline = Instant::now() + limit;
        let mut last = (self.frames(), Instant::now());
        let mut seen_spins = self.r.status.spin_writes.load(Ordering::Relaxed);
        // Spin writes not yet matched by a frame (a write is counted before its frame is); at
        // most two are carried, so a write that drew nothing cannot hide a later frame.
        let mut owed = 0u64;
        loop {
            let frames = self.frames();
            let spun = self.r.status.spin_writes.load(Ordering::Relaxed);
            owed = (owed + spun.saturating_sub(seen_spins)).min(2);
            seen_spins = spun;
            if frames != last.0 {
                let drawn = frames.saturating_sub(last.0);
                if drawn > owed {
                    last = (frames, Instant::now());
                    owed = 0;
                } else {
                    last.0 = frames;
                    owed -= drawn;
                }
            }
            let s = self.r.status;
            let quiet = s.idle[0].load(Ordering::Relaxed)
                && s.text_quiet.load(Ordering::Relaxed)
                && !s.dyn_awake.load(Ordering::Relaxed);
            if quiet && last.1.elapsed() >= Duration::from_millis(250) {
                return Ok(None);
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "the program did not come to rest: output idle {}, text quiet {}, layout awake {}, last frame {:.0} ms ago",
                    s.idle[0].load(Ordering::Relaxed),
                    s.text_quiet.load(Ordering::Relaxed),
                    s.dyn_awake.load(Ordering::Relaxed),
                    last.1.elapsed().as_secs_f64() * 1e3
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// The first output's picture as the Stage composes it now.
    fn picture(&mut self) -> Result<lince_stage::stage::SnapshotImage, String> {
        if !self.r.picture {
            return Err("this host gives no picture".into());
        }
        let before = self.r.status.snapshot_count.load(Ordering::Relaxed);
        self.send(StageCtl::Snapshot { output: 0 });
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.r.status.snapshot_count.load(Ordering::Relaxed) == before
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(5));
        }
        self.r
            .status
            .snapshots
            .lock()
            .map_err(|_| "the snapshots' lock is poisoned".to_string())?
            .pop()
            .ok_or_else(|| "the host gave no picture".to_string())
    }

    fn write_png(
        &self,
        name: &str,
        width: u32,
        height: u32,
        rgb: &[[u8; 3]],
    ) -> Result<PathBuf, String> {
        std::fs::create_dir_all(&self.r.out_dir)
            .map_err(|e| format!("{}: {e}", self.r.out_dir.display()))?;
        let path = self.r.out_dir.join(format!("{name}.png"));
        let bytes: Vec<u8> = rgb.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let image = image::RgbImage::from_raw(width, height, bytes)
            .ok_or_else(|| "a picture's size and its bytes differ".to_string())?;
        image
            .save(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path)
    }

    /// A value can appear while its label is still growing or partially below the fold.
    /// Reveal the whole row, wait for the displayed layout, then check the same label again
    /// after readback. A replaced row or a moving scroll offset needs another frame.
    fn label_frame(&mut self, t: &Target) -> Result<(Seen, SnapshotImage, Vec<LineInfo>), String> {
        let mut previous: Option<Seen> = None;
        let mut clipped = OffOutput::default();
        self.watched(t, |r| {
            let last = previous.take();
            let seen = r.sought(t)?;
            let (item, node) = (seen.found.item, seen.found.node);
            if !seen.fully_visible() {
                // Our own redraws count as frames. Track the label and its clip directly so
                // they cannot keep an impossible capture alive for the whole case timeout.
                r.reveal_with_margin(node, seen.label_margin())?;
                if clipped.stuck_label(last.as_ref(), &seen, Instant::now()) {
                    r.give_up = Some(format!(
                        "the label stays clipped after {} tries to scroll it into view",
                        clipped.tries
                    ));
                }
                let reason = format!(
                    "{t} is clipped at {:?} within {:?}",
                    seen.placed, seen.visible
                );
                previous = Some(seen);
                return Err(reason);
            }
            let lines = find::ask(r.poster()?, move |w: &mut World| {
                if !page_settled(w, item)
                    || !w.rows.is_live(node)
                    || w.rows.item[node as usize] != item
                {
                    return None;
                }
                let Some(text) = w.rows.text.get(&node) else {
                    // A semantic label on a container has no text layout of its own.
                    return Some(Vec::new());
                };
                let mut lines = text.layout.as_ref()?.lines.clone();
                let padding = w.layout_of(node).padding[1];
                for line in &mut lines {
                    line.top += padding;
                }
                Some(lines)
            })?
            .ok_or_else(|| format!("{t} is still being laid out"))?;
            let (turn, shown) = r.hit_turn(item)?;
            if turn.is_some_and(|turn| turn > shown) {
                r.send(StageCtl::Redraw { output: 0 });
                return Err(format!("{t}'s new layout has not reached the output"));
            }
            // A label can change without changing its bounds or hit map.
            // The host reads back its last completed frame, so the first
            // picture after an edit may still contain the previous text.
            // Present the settled layout and let any new glyphs finish
            // rasterizing before testing the actual pixels.
            r.frame_ms(1)?;
            if !r.r.status.text_quiet.load(Ordering::Relaxed) {
                return Err(format!("{t}'s text is still being drawn"));
            }
            let image = r.picture()?;
            let after = r.one(t)?;
            if !after.fully_visible()
                || !seen.same_target(&after)
                || seen.found.value != after.found.value
            {
                return Err(format!("{t} changed during capture"));
            }
            Ok((seen, image, lines))
        })
    }

    /// A control's text on the frame (`05am` §5): inside its box, pixels that stand out from the
    /// box's background with a contrast of 3, three for each character of its name at least. A
    /// failed check keeps the crop.
    fn painted(&mut self, t: &Target) -> Told {
        if !self.r.picture {
            self.watched(t, |r| r.sought(t))?;
            return Ok(Some(
                json!({ "skipped": "this host gives no picture; run with --host headless" }),
            ));
        }
        let (seen, image, lines) = if t.role == Some(Role::Label) {
            self.label_frame(t)?
        } else {
            let seen = self.watched(t, |r| r.sought(t))?;
            thread::sleep(Duration::from_millis(60));
            (seen, self.picture()?, Vec::new())
        };
        let scale = self.r.output.1;
        let b = seen.visible.ok_or_else(|| format!("{t} is not on the output"))?;
        let (x0, y0) = (
            (b[0] * scale).floor().max(0.0) as u32,
            (b[1] * scale).floor().max(0.0) as u32,
        );
        let (x1, y1) = (
            (((b[0] + b[2]) * scale).ceil() as u32).min(image.width),
            (((b[1] + b[3]) * scale).ceil() as u32).min(image.height),
        );
        if x1 <= x0 || y1 <= y0 {
            return Err(format!("{t} has no pixels on the picture"));
        }
        let mut crop = Vec::with_capacity(((x1 - x0) * (y1 - y0)) as usize);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * image.width + x) * 4) as usize;
                match image.bgra.get(i..i + 3) {
                    Some(px) => crop.push([px[2], px[1], px[0]]),
                    None => return Err("the picture is smaller than its size says".into()),
                }
            }
        }
        let (background, standing_out) = ink(&crop);
        let needed = (seen
            .found
            .name
            .chars()
            .filter(|c| !c.is_whitespace())
            .count()
            * 3)
        .max(12);
        let unpainted = |why: String| {
            let path = self.write_png(
                &format!("unpainted-{}", seen.found.node),
                x1 - x0,
                y1 - y0,
                &crop,
            );
            let kept = path
                .map(|p| format!("; its crop is {}", p.display()))
                .unwrap_or_default();
            format!("{t} is not painted: {why}{kept}")
        };
        if standing_out < needed {
            return Err(unpainted(format!(
                "{standing_out} of the {needed} pixels needed stand out from its background"
            )));
        }
        let mut detail = json!({ "pixels": standing_out, "background": background });
        if t.role == Some(Role::Label) {
            let counts = line_ink(
                &crop,
                (x1 - x0) as usize,
                background,
                &lines,
                b[1] * scale - y0 as f32,
                scale * b[3] / seen.found.rect[3],
            )
            .map_err(unpainted)?;
            detail["box"] = json!(seen.placed);
            detail["visible"] = json!(b);
            detail["line_pixels"] = json!(counts);
            self.painted_frame = Some(image);
        }
        Ok(Some(detail))
    }

    fn expect(&mut self, t: &Target, state: &State) -> Told {
        match state {
            State::Absent => {
                return self.watched(t, |r| match r.see(t)?.iter().find_map(|s| s.at) {
                    Some(at) => Err(format!("{t} is on the output at {}", boxed(at))),
                    None => Ok(None),
                });
            }
            State::Showing(n) => {
                return self.watched(t, |r| {
                    let found = r.see(t)?.iter().filter(|s| s.at.is_some()).count();
                    if found == *n {
                        Ok(None)
                    } else {
                        Err(format!("{found} of {t} on the output, not {n}"))
                    }
                });
            }
            State::Still(seconds) => {
                let before = self.one(t)?.at.unwrap_or_default();
                thread::sleep(Duration::from_secs_f64(*seconds));
                let after = self.one(t)?.at.unwrap_or_default();
                return if before.iter().zip(after).all(|(a, b)| (a - b).abs() <= 0.5) {
                    Ok(Some(json!({ "box": after })))
                } else {
                    Err(format!(
                        "{t} moved from {} to {} in {seconds} s",
                        boxed(before),
                        boxed(after)
                    ))
                };
            }
            State::Moving => {
                return self.until(|r| {
                    let before = r.one(t)?.at.unwrap_or_default();
                    thread::sleep(Duration::from_millis(100));
                    let after = r.one(t)?.at.unwrap_or_default();
                    if before.iter().zip(after).any(|(a, b)| (a - b).abs() > 0.5) {
                        Ok(Some(json!({ "from": before, "to": after })))
                    } else {
                        Err(format!("{t} stays at {}", boxed(after)))
                    }
                });
            }
            State::Count(n) => {
                return self.watched(t, |r| {
                    let found = r.see(t)?.len();
                    if found == *n {
                        Ok(None)
                    } else {
                        Err(format!("{found} of {t}, not {n}"))
                    }
                });
            }
            State::Painted => return self.painted(t),
            _ => {}
        }
        self.watched(t, |r| {
            let s = r.sought(t)?;
            let at = s.at.unwrap_or([0.0; 4]);
            let is = |ok: bool, otherwise: String| {
                if ok {
                    Ok(Some(json!({ "box": at })))
                } else {
                    Err(otherwise)
                }
            };
            match state {
                State::Shown => is(true, String::new()),
                State::Value(v) => {
                    let shown = s.found.value.as_deref();
                    if !shown.is_some_and(|value| find::names(v, value)) {
                        return Err(format!("{t} shows “{}”, not “{v}”", shown.unwrap_or("")));
                    }
                    // A wildcard can cover a grant or private input. Keep
                    // only literal checks on labels in the public evidence.
                    if s.found.role == Role::Label && !v.contains('*') {
                        Ok(Some(json!({ "box": at, "comparison": { "expected": v, "observed": shown } })))
                    } else {
                        is(true, String::new())
                    }
                }
                State::Remember(key) | State::Same(key) => {
                    let value = s.found.value.as_deref()
                        .filter(|text| !text.trim().is_empty())
                        .ok_or_else(|| format!("{t} has no value to compare"))?;
                    if matches!(state, State::Remember(_)) {
                        if r.remembered.contains_key(key) {
                            return Err(format!("a value is already remembered as {key}"));
                        }
                        r.remembered.insert(key.clone(), value.to_owned());
                    } else {
                        let before = r.remembered.get(key)
                            .ok_or_else(|| format!("no value remembered as {key}"))?;
                        if before != value {
                            return Err(format!("{t} changed from “{before}” to “{value}”"));
                        }
                    }
                    Ok(Some(json!({ "box": at, "shows": value, "name": key })))
                }
                State::Other(v) => match s
                    .found
                    .value
                    .as_deref()
                    .map(str::trim)
                    .filter(|shown| !shown.is_empty() && *shown != v.as_str())
                {
                    Some(shown) => Ok(Some(json!({ "box": at, "shows": shown }))),
                    None => Err(format!(
                        "{t} still shows “{}”",
                        s.found.value.as_deref().unwrap_or("")
                    )),
                },
                State::Focused => is(s.found.focused, format!("{t} does not have the keyboard")),
                State::Ringed => is(
                    s.found.ringed,
                    if s.found.focused {
                        format!("{t} has the keyboard but no visible focus ring")
                    } else {
                        format!("{t} does not have the keyboard")
                    },
                ),
                State::Checked(on) => is(
                    s.found.checked == Some(*on),
                    format!("{t} is {}", if *on { "not checked" } else { "checked" }),
                ),
                State::Expanded(on) => is(
                    s.found.expanded == Some(*on),
                    format!("{t} is {}", if *on { "not expanded" } else { "expanded" }),
                ),
                State::Selected(on) => is(
                    s.found.selected == Some(*on),
                    format!("{t} is {}", if *on { "not selected" } else { "selected" }),
                ),
                State::Enabled(on) => is(
                    s.found.disabled != *on,
                    format!("{t} is {}", if *on { "disabled" } else { "enabled" }),
                ),
                State::Box(b, within) => is(
                    at.iter().zip(b).all(|(x, y)| (x - y).abs() <= *within),
                    format!("{t} is at {}, not {}", boxed(at), boxed(*b)),
                ),
                State::Measure(which, value, within) => {
                    let name = ["left edge", "top", "width", "height"]
                        .get(*which)
                        .copied()
                        .unwrap_or("box");
                    let found = at.get(*which).copied().unwrap_or(0.0);
                    is(
                        (found - value).abs() <= *within,
                        format!("the {name} of {t} is {found:.1}, not {value}"),
                    )
                }
                State::LeftOf(other) => {
                    let o = r.one(other)?.at.unwrap_or([0.0; 4]);
                    is(
                        at[2] > 0.0 && o[2] > 0.0 && at[0] + at[2] <= o[0]
                            && at[1] < o[1] + o[3] && o[1] < at[1] + at[3],
                        format!("{t} should be to the left of {other} on the same row"),
                    )
                }
                State::Above(other, gap, within) => {
                    let o = r.one(other)?.at.unwrap_or([0.0; 4]);
                    let found = o[1] - (at[1] + at[3]);
                    is(
                        (found - gap).abs() <= *within,
                        format!("{t} ends {found:.1} px above {other}, not {gap}"),
                    )
                }
                State::ClearOf(other) => {
                    let o = r.one(other)?.at.unwrap_or([0.0; 4]);
                    if [at, o].iter().any(|b| b[2] <= 0.0 || b[3] <= 0.0)
                        || meets(at, o).is_some()
                    {
                        Err(format!(
                            "expected distinct boxes for {t} at {} and {other} at {}",
                            boxed(at),
                            boxed(o)
                        ))
                    } else {
                        Ok(Some(json!({ "box": at, "other_box": o })))
                    }
                }
                State::Inside => {
                    let u = r.usable.unwrap_or_else(|| r.output());
                    let inside = at[0] >= u[0] - 0.1
                        && at[1] >= u[1] - 0.1
                        && at[0] + at[2] <= u[0] + u[2] + 0.1
                        && at[1] + at[3] <= u[1] + u[3] + 0.1;
                    is(
                        inside,
                        format!("{t} at {} is not inside {}", boxed(at), boxed(u)),
                    )
                }
                State::Number(value, within) => {
                    let shown = s.found.value.as_deref().unwrap_or("");
                    match reading(shown) {
                        Some(found) if (found - value).abs() <= *within => Ok(Some(json!({
                            "box": at,
                            "comparison": { "expected": value, "observed": found, "within": within },
                        }))),
                        Some(found) => Err(format!(
                            "{t} reads “{shown}” — {found}, not {value}{}",
                            if *within > 0.0 {
                                format!(" within {within}")
                            } else {
                                String::new()
                            }
                        )),
                        None => Err(format!("{t} shows “{shown}”, which states no number")),
                    }
                }
                State::Absent
                | State::Count(_)
                | State::Showing(_)
                | State::Still(_)
                | State::Moving
                | State::Painted => is(true, String::new()),
            }
        })
    }

    /// `advance SECONDS`: the virtual clock moved forward, then the program given its whole
    /// timeout to deliver the edges that fell due.
    ///
    /// Only the clock moves. A timer armed under a virtual clock keeps its distance from the real
    /// one (`lince_wire::time::timer_ns`), so while the clock stands still a timer fires, finds
    /// nothing due and is armed again; once the clock jumps past its deadline the same timer finds
    /// it due at once, and each edge it delivers schedules the next inside the interval already
    /// passed. A minute of a lamp's schedule is therefore drained here, in order, without a minute
    /// of waiting and without the driver touching a single event.
    ///
    /// The step refuses rather than pretending: if the program's own time is not this clock, the
    /// case is told so by name instead of passing on edges that never happened. `lince-wire`'s own
    /// `test-clock` is never enabled in the product, so the driver's clock is an off-by-default
    /// feature of this crate (`test-clock`, which passes it through) and a case that advances
    /// simulated time names the build it needs. Refusing is the contract, not a workaround.
    fn advance(&mut self, seconds: f64) -> Told {
        use lince_wire::time::test_clock;
        let Some(clock) = self.clock.clone() else {
            return Err(
                "advance needs `clock virtual` in the case's head: the real clock is not the driver's to move"
                    .into(),
            );
        };
        let before = clock.now();
        let installed = {
            let theirs = Arc::clone(&clock);
            find::ask(self.poster()?, move |_: &mut World| {
                test_clock::install(Some(theirs));
                lince_wire::now_ns()
            })?
        };
        if installed != before {
            return Err(format!(
                "the program does not read the virtual clock (it is at {installed} ns, the clock at {before} ns): run this case in a build that has the driver's virtual clock, `cargo run -p lince-interface --features test-clock -- drive --suite ailuros-scale --limit 900`. `lince-wire`'s own `test-clock` is never enabled in the product, so a build without this crate's `test-clock` feature refuses here instead of reporting edges that never happened"
            ));
        }
        let nanos = (seconds * 1e9).round().max(0.0) as u64;
        clock.advance(nanos);
        // Everything due in the interval just passed is now due at once; let it all land before
        // the next step looks at a counter.
        self.send(StageCtl::Redraw { output: 0 });
        let drained = self.rest_within(self.timeout.max(Duration::from_secs(10)));
        Ok(Some(json!({
            "seconds": seconds,
            "from_ns": before,
            "to_ns": clock.now(),
            "drained": drained.is_ok(),
            "why": drained.err(),
        })))
    }

    /// `wait committed "Name"`: the named live counter or status commits once more.
    ///
    /// The step reads the control's value, then polls until it reads something else *and* the
    /// program has nothing left in flight — no job and no reactive work pending — so what the case
    /// reached is the committed event and not the first frame on the way to it. It replaces a
    /// `sleep` of about the length the event should take, which passes whether or not the event
    /// happened.
    fn committed(&mut self, name: &str, expected: Option<(f64, f64)>) -> Told {
        let t = Target {
            role: None,
            name: name.to_string(),
            nth: None,
            within: None,
        };
        // The control may be below a panel's fold: it is scrolled to, and looked for again, before
        // the value it starts from is read.
        let was = self.watched(&t, |r| {
            Ok(r.sought(&t)?
                .found
                .value
                .as_deref()
                .map(str::to_string)
                .unwrap_or_default())
        })?;
        let now = self.watched(&t, |r| {
            let shown = r
                .sought(&t)?
                .found
                .value
                .as_deref()
                .map(str::to_string)
                .unwrap_or_default();
            // A completed synchronous change can precede the very first
            // read. For a known destination, require exactly that result
            // plus the same idle check as for a spontaneous next event.
            if let Some((value, within)) = expected {
                if !reading(&shown).is_some_and(|n| (n - value).abs() <= within) {
                    return Err(format!(
                        "{t} reads “{shown}”, waiting for {value} within {within} to commit"
                    ));
                }
            } else if shown == was {
                return Err(format!(
                    "{t} still reads “{was}”: nothing has been committed"
                ));
            }
            if !find::ask(r.poster()?, |w: &mut World| {
                w.jobs.in_flight() == 0 && !w.rt.pending()
            })? {
                return Err(format!(
                    "{t} reads “{shown}” but the program is still working: the event is not committed yet"
                ));
            }
            Ok(shown)
        })?;
        Ok(Some(json!({ "was": was, "committed": now })))
    }

    /// `interrupt "point"`: the fault put to the root scope as an event the Castle's package
    /// writer honours at that point ([`INTERRUPT_EVENT`]).
    ///
    /// Injection stays outside the edit path on purpose: the step writes no source, stages no
    /// bytes and moves no revision, so an interrupted save can never be mistaken for an edit the
    /// case made. What the writer then does — keep the whole old snapshot or the whole new one —
    /// is the case's next expectation to check, not this step's business.
    /// `revoke "place"`: write permission withdrawn from one place of the run's scratch HOME
    /// ([`revoke_at`]); restored when the case ends.
    fn revoke(&mut self, place: &str) -> Told {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or("revoke: the case has no HOME")?;
        let mode = revoke_at(&home.join(place), &mut self.revoked)
            .map_err(|why| format!("revoke \"{place}\": {why}"))?;
        Ok(Some(json!({ "place": place, "mode": format!("{mode:o}") })))
    }

    /// `alter "file"`: a concurrent external edit of one file of the run's scratch HOME
    /// ([`alter_at`]). It stays: another program's save is not undone.
    fn alter(&mut self, file: &str) -> Told {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or("alter: the case has no HOME")?;
        let (before, after) =
            alter_at(&home.join(file)).map_err(|why| format!("alter \"{file}\": {why}"))?;
        Ok(Some(json!({ "file": file, "bytes_before": before, "bytes_after": after })))
    }

    /// `rewrite "file" replace "old" with "new"`: the outside edit [`rewrite_at`] makes. It stays.
    fn rewrite(&mut self, file: &str, old: &str, new: &str) -> Told {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or("rewrite: the case has no HOME")?;
        rewrite_at(&home.join(file), old, new)
            .map_err(|why| format!("rewrite \"{file}\": {why}"))?;
        Ok(Some(json!({ "file": file, "replaced": old, "with": new })))
    }

    /// `archive "file" [holds "member" value "…"]`: the archive read by the driver's own reader
    /// ([`super::archive::read`]), outside the edit path.
    fn archive(&mut self, file: &str, member: Option<&(String, String)>, absent: Option<&str>) -> Told {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or("archive: the case has no HOME")?;
        let bytes =
            std::fs::read(home.join(file)).map_err(|e| format!("archive \"{file}\": {e}"))?;
        let read = super::archive::read(&bytes)
            .map_err(|why| format!("archive \"{file}\": {why}"))?;
        if let Some(path) = absent && read.members.contains_key(path) {
            return Err(format!("Archive {file} unexpectedly includes {path}"));
        }
        if let Some((path, value)) = member {
            let held = read
                .members
                .get(path)
                .ok_or_else(|| format!("archive \"{file}\" holds no {path}"))?;
            let text = String::from_utf8_lossy(held);
            if !super::find::names(value, &text) {
                return Err(format!(
                    "archive \"{file}\": {path} reads “{text}”, not “{value}”"
                ));
            }
        }
        Ok(Some(json!({
            "file": file,
            "project": read.project,
            "revision": read.revision,
            "members": read.members.keys().collect::<Vec<_>>(),
        })))
    }

    /// `detach "place"`: one place of the run's scratch HOME moved out of reach ([`detach_at`]);
    /// put back when the case ends.
    fn detach(&mut self, place: &str) -> Told {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or("detach: the case has no HOME")?;
        detach_at(&home.join(place), &mut self.detached)
            .map_err(|why| format!("detach \"{place}\": {why}"))?;
        Ok(Some(json!({ "place": place, "detached": true })))
    }

    /// `digest "path"`: the BLAKE3 digest of a file of the run's scratch HOME, typed into the
    /// focused field as a builder types the reference they were given.
    fn digest(&mut self, file: &str) -> Told {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or("digest: the case has no HOME")?;
        let path = home.join(file);
        let bytes = std::fs::read(&path).map_err(|e| format!("digest \"{file}\": {e}"))?;
        let hex = blake3::hash(&bytes).to_hex().to_string();
        self.type_text(&hex)?;
        Ok(Some(json!({ "file": file, "digest": hex })))
    }

    fn interrupt(&mut self, point: &str) -> Told {
        self.emit(INTERRUPT_EVENT, &Payload::Text(point.to_string()))?;
        Ok(Some(json!({ "event": INTERRUPT_EVENT, "point": point })))
    }

    /// `relaunch`: this program must be a new process over the project's data directory.
    ///
    /// **A second window is not a relaunch.** The mark in the project's folder ([`LAUNCH`]) names
    /// the process that opened it before this one: the case before it over the same `data "…"`
    /// folder, or the `drive` command that started this program. A second window of *this*
    /// process would find its own process id there, and the step fails — reopening in another
    /// window shares the session, the caches and the journal, so it proves neither a reopen from
    /// the archive nor a transfer to another installation.
    ///
    /// **A recipient is the other shape.** A `recipient` case is a clean installation: its HOME
    /// and XDG folders are its own and empty, so there is no mark to find and no journal of the
    /// sender to recover from. The step then requires exactly that — nothing left over — and that
    /// every place the case was granted is there, which is all it was given.
    ///
    /// **Transfer and recovery are told apart by the originating journal** ([`ORIGIN`]): the Cell
    /// and scene files a process before this one wrote into the project's folder, surveyed before
    /// this process opened its own Cell. A recovery (a relaunch in the same installation) requires
    /// that journal to be there; a transfer (a recipient) requires that there is none. The record
    /// names which of the two this was.
    fn relaunch(&mut self) -> Told {
        let missing: Vec<String> = self
            .grants
            .iter()
            .filter(|(_, path)| !path.exists())
            .map(|(mode, path)| format!("{} {}", mode.word(), path.display()))
            .collect();
        relaunched(
            self.launch.as_ref(),
            self.origin.as_ref(),
            std::process::id(),
            self.recipient,
            &missing,
            self.grants.len(),
        )
        .map(Some)
    }

    /// The store's kind a name stands for: its store name or its kind.
    fn kind(name: &str) -> Result<&'static crate::store::Entry, String> {
        crate::store::KINDS
            .iter()
            .find(|e| e.name == name || e.kind == name)
            .ok_or_else(|| format!("the store offers no “{name}”"))
    }

    /// Places the background Castle of a mixed measurement under its own title.
    fn background_room(&mut self) -> Told {
        match find::ask(self.poster()?, |w: &mut World| {
            crate::driver::ailuros_project::place_background(w)
        })? {
            true => Ok(None),
            false => Err("the background room was not placed: the Stage has stopped or the \
                          store is not installed"
                .into()),
        }
    }

    fn place(&mut self, name: &str) -> Told {
        let kind = Self::kind(name)?.kind;
        match find::ask(self.poster()?, move |w: &mut World| {
            crate::store::add_item(w, kind)
        })? {
            true => Ok(None),
            false => Err(format!(
                "“{name}” was not placed: the Stage has stopped or the store is not installed"
            )),
        }
    }

    fn emit(&mut self, event: &str, payload: &Payload) -> Told {
        let (event, payload) = (event.to_string(), payload.clone());
        find::ask(self.poster()?, move |w: &mut World| -> Result<(), String> {
            let carried: Rc<dyn std::any::Any> = match payload {
                Payload::None => Rc::new(()) as Rc<dyn std::any::Any>,
                Payload::Item(title) => Rc::new(
                    find::item_named(w, &title)
                        .ok_or_else(|| format!("no item titled “{title}”"))?,
                ) as Rc<dyn std::any::Any>,
                Payload::Text(text) => {
                    Rc::new(Arc::<str>::from(text.as_str())) as Rc<dyn std::any::Any>
                }
                Payload::Number(n) => Rc::new(n) as Rc<dyn std::any::Any>,
            };
            let name = w.rt.event_name(&event);
            let root = w.rt.root();
            w.emit(root, name, carried);
            Ok(())
        })??;
        Ok(None)
    }

    /// The Record some live result shows under the title `from` gets the title `to`: an edit of
    /// its title's text, as a field bound to it makes one. Every view of the Record follows it;
    /// the backend gets it as it gets typing.
    fn retitle(&mut self, from: &str, to: &str) -> Told {
        let (from, to) = (from.to_string(), to.to_string());
        find::ask(self.poster()?, move |w: &mut World| -> Result<(), String> {
            let head = w
                .schema
                .id("head")
                .ok_or_else(|| "the catalogue has no title field".to_string())?;
            let shown: Vec<u64> = w
                .store
                .subs
                .values()
                .flat_map(|s| {
                    s.keys
                        .iter()
                        .map(|k| s.records.get(k).copied().unwrap_or(*k))
                })
                .collect();
            let record = shown
                .into_iter()
                .find(|r| *w.store.peek(*r, head).display() == *from)
                .ok_or_else(|| format!("no live result shows a Record titled “{from}”"))?;
            if w.edit_text(record, head, 0, from.len(), &to) {
                Ok(())
            } else {
                Err(format!("the title of “{from}” did not take the edit"))
            }
        })??;
        Ok(None)
    }

    /// A plain Record made now, through Content's store as any component's creation goes.
    fn create(&mut self, title: &str, body: &str, quantity: Option<f64>) -> Told {
        let (title, body) = (title.to_string(), body.to_string());
        find::ask(self.poster()?, move |w: &mut World| -> Result<(), String> {
            use lince_content::bus::Value;
            let field = |w: &World, name: &str| {
                w.schema
                    .id(name)
                    .ok_or_else(|| format!("the catalogue has no {name} field"))
            };
            let mut values = vec![(field(w, "head")?, Value::Text(Arc::from(title.as_str())))];
            if !body.is_empty() {
                values.push((field(w, "body")?, Value::Text(Arc::from(body.as_str()))));
            }
            if let Some(q) = quantity {
                values.push((
                    field(w, "quantity")?,
                    if q.fract() == 0.0 && q.abs() < 1e15 {
                        Value::Int(q as i64)
                    } else {
                        Value::Float(q)
                    },
                ));
            }
            w.create_record(values);
            Ok(())
        })??;
        Ok(None)
    }

    fn command(&mut self, path: &str) -> Told {
        if crate::commands::id_of(path).is_none() {
            return Err(format!("{path} is not a command of the table"));
        }
        let op = lince_workspace::model::Op::RunCommand(Arc::from(path));
        match find::ask(self.poster()?, move |w: &mut World| {
            w.ext::<crate::store::Placing>()
                .map(|p| p.workspace.model().push(op))
                .is_some()
        })? {
            true => Ok(None),
            false => Err("the workspace components are not installed".into()),
        }
    }

    /// Data dropped on the bare canvas from another program, as the Stage's side posts it.
    fn drop_data(&mut self, mime: &str, data: &str) -> Told {
        let (mime, data) = (mime.to_string(), data.to_string());
        find::ask(self.poster()?, move |w: &mut World| {
            crate::files::canvas_drop(w, &mime, data.as_bytes())
        })?;
        Ok(None)
    }

    fn check_duration(&self, duration: Duration) -> Result<(), String> {
        if self
            .case_deadline
            .is_some_and(|d| d.saturating_duration_since(Instant::now()) < duration)
        {
            return Err("the sample would exceed the case time limit".into());
        }
        Ok(())
    }

    /// The time a whole redraw of the first output takes, over `samples` forced frames: the mean
    /// and the longest, ms.
    fn frame_ms(&mut self, samples: usize) -> Result<(f64, f64), String> {
        let (mut total, mut worst) = (0.0, 0.0f64);
        for _ in 0..samples {
            let (before, t) = (self.frames(), Instant::now());
            self.send(StageCtl::Redraw { output: 0 });
            while self.frames() == before {
                if t.elapsed() > Duration::from_secs(5) {
                    return Err("the Stage drew no frame in 5 s".into());
                }
                thread::sleep(Duration::from_micros(200));
            }
            let ms = t.elapsed().as_secs_f64() * 1e3;
            total += ms;
            worst = worst.max(ms);
        }
        Ok((total / samples.max(1) as f64, worst))
    }

    /// Items of one kind added, doubling, until a frame takes longer than the budget or the limit
    /// is reached: how many the program held within the budget.
    fn stress(&mut self, name: &str, budget_ms: f64, limit: usize) -> Told {
        let kind = Self::kind(name)?.kind;
        let (mut placed, mut batch, mut within) = (0usize, 1usize, 0usize);
        let mut measurements = Vec::new();
        let (base, _) = self.frame_ms(10)?;
        while placed < limit {
            let n = batch.min(limit - placed);
            let added = find::ask(self.poster()?, move |w: &mut World| {
                (0..n).filter(|_| crate::store::add_item(w, kind)).count()
            })?;
            if added == 0 {
                return Err(format!("“{name}” was not placed"));
            }
            placed += added;
            thread::sleep(Duration::from_millis(300));
            let (mean, worst) = self.frame_ms(10)?;
            measurements.push(json!({ "items": placed, "frame_ms": mean, "worst_ms": worst }));
            if mean > budget_ms {
                break;
            }
            within = placed;
            batch = batch.saturating_mul(2);
        }
        Ok(Some(
            json!({ "kind": kind, "budget_ms": budget_ms, "limit": limit, "empty_frame_ms": base, "items_within_budget": within, "items_placed": placed, "measurements": measurements }),
        ))
    }

    /// Every kind of the store placed in turn; each must come up as an item that shows controls
    /// or text.
    fn components(&mut self) -> Told {
        let mut silent = Vec::new();
        let mut shown = Vec::new();
        for entry in crate::store::KINDS {
            let before: Vec<u32> = find::ask(self.poster()?, |w: &mut World| {
                w.items.keys().copied().collect()
            })?;
            let kind = entry.kind;
            if !find::ask(self.poster()?, move |w: &mut World| {
                crate::store::add_item(w, kind)
            })? {
                silent.push(format!("{} (not placed)", entry.name));
                continue;
            }
            let came = self.until(|r| {
                let known = before.clone();
                find::ask(r.poster()?, move |w: &mut World| {
                    let new: Vec<u32> = w
                        .items
                        .values()
                        .filter(|it| !it.presentational && !known.contains(&it.id))
                        .map(|it| it.id)
                        .collect();
                    if kind == crate::store::COMPOSITION.kind {
                        let placing = w.ext::<crate::store::Placing>().ok_or("store not installed")?;
                        let item = placing.sands.borrow().iter()
                            .find(|s| s.entry.kind == kind && new.contains(&s.item))
                            .map(|s| s.item)
                            .ok_or("no new Composition placement")?;
                        return starter_labels(w, &placing.components.compositions, item);
                    }
                    let rows = w.rows
                        .semantics
                        .keys()
                        .filter(|&&n| w.rows.is_live(n) && new.contains(&w.rows.item[n as usize]))
                        .count();
                    (rows > 0).then_some(rows).ok_or_else(|| format!("no live controls on {new:?}"))
                })?
            });
            match came {
                Ok(rows) => {
                    shown.push(json!({ "kind": entry.kind, "name": entry.name, "controls": rows }))
                }
                Err(why) => silent.push(format!("{} ({why})", entry.name)),
            }
        }
        if silent.is_empty() {
            Ok(Some(json!({ "shown": shown })))
        } else {
            Err(format!(
                "these kinds of the store showed nothing: {}",
                silent.join(", ")
            ))
        }
    }

    fn step(&mut self, step: &Step) -> Told {
        if !matches!(step, Step::Snapshot(_)) {
            self.painted_frame = None;
        }
        // Install before placing anything. Otherwise the program integrates
        // real time until the first advance and then jumps backwards.
        if !self.clock_ready && let Some(clock) = self.clock.clone() {
            let expected = clock.now();
            let installed = find::ask(self.poster()?, move |_: &mut World| {
                lince_wire::time::test_clock::install(Some(clock));
                lince_wire::now_ns()
            })?;
            if installed != expected {
                return Err("clock virtual needs a build with --features test-clock".into());
            }
            self.clock_ready = true;
        }
        match step {
            Step::Click(t, right) => self.click(t, *right),
            Step::Hover(t) => self
                .point_at(t)
                .map(|(_, p)| Some(json!({ "at": [p[0], p[1]] }))),
            Step::Drag(t, from, path, right) => self.drag(t, *from, path, *right, None),
            Step::TimedDrag(t, from, path, right, seconds) => {
                self.drag(t, *from, path, *right, Some(*seconds))
            }
            Step::Wheel(t, point, steps) => {
                let (seen, centre) = self.point_at(t)?;
                let b = seen.at.unwrap_or([0.0; 4]);
                let scale = f64::from(self.r.output.1);
                let p = point.map_or(centre, |q| {
                    [
                        f64::from(b[0] + q[0]) * scale,
                        f64::from(b[1] + q[1]) * scale,
                    ]
                });
                self.pointer(p, PointerCtl::Motion);
                let mut remaining = *steps;
                while remaining != 0.0 {
                    let notch = remaining.clamp(-1.0, 1.0);
                    remaining -= notch;
                    self.pointer(
                        p,
                        PointerCtl::Wheel {
                            steps: [0.0, notch],
                        },
                    );
                    thread::sleep(Duration::from_millis(8));
                }
                Ok(Some(json!({ "at": [p[0], p[1]], "steps": steps })))
            }
            Step::Key(chord) => self.key(chord),
            Step::Hold(chord, pressed) => self.key_edges(chord, &[*pressed]),
            Step::Type(text) => self.type_text(text),
            Step::Choose(t, choice) => {
                self.click(t, false)?;
                self.click(
                    &Target {
                        role: Some(Role::Button),
                        name: choice.clone(),
                        nth: None,
                        within: None,
                    },
                    false,
                )
            }
            Step::Expect(t, state) => self.expect(t, state),
            Step::Gone(t) => self.expect(t, &State::Absent),
            Step::Rest => self.rest(),
            Step::Settle(seconds) => self.settle(*seconds),
            Step::Sample(seconds) => {
                let duration = Duration::from_secs_f64(*seconds);
                self.check_duration(duration)?;
                let sample = Sample::start(self.r.status);
                thread::sleep(duration);
                Ok(Some(sample.finish(self.r.status)))
            }
            Step::Idle(seconds) => {
                let duration = Duration::from_secs_f64(*seconds);
                self.check_duration(duration)?;
                let runs = crate::adapter::runs::activity();
                let sample = Sample::start(self.r.status);
                thread::sleep(duration);
                let mut detail = sample.finish(self.r.status);
                let now = crate::adapter::runs::activity();
                let (asked, progressed) = (now.0 - runs.0, now.1 - runs.1);
                detail["runs_asked"] = json!(asked);
                detail["runs_progressed"] = json!(progressed);
                let count = |key: &str| detail[key].as_u64().unwrap_or(0);
                let drawn = count("submitted").saturating_sub(count("spin_writes"));
                if drawn + asked + progressed > 0 {
                    return Err(format!(
                        "not idle for {seconds} s: {drawn} frames beyond a clock hand's steps, {asked} asks of the Cell by runs, {progressed} progress reports"
                    ));
                }
                Ok(Some(detail))
            }
            Step::SampleFrames(count) => {
                let sample = Sample::start(self.r.status);
                let (mean, worst) = self.frame_ms(*count)?;
                let mut detail = sample.finish(self.r.status);
                detail["requested_redraws"] = json!(count);
                detail["mean_redraw_ms"] = json!(mean);
                detail["worst_redraw_ms"] = json!(worst);
                Ok(Some(detail))
            }
            Step::Sleep(seconds) => {
                #[cfg(feature = "measure")]
                let before = (*seconds >= 1.0).then(crate::window::measure::ProcSample::take);
                thread::sleep(Duration::from_secs_f64(*seconds));
                #[cfg(feature = "measure")]
                let detail = before.map(|b| json!({ "process": crate::window::measure::ProcSample::take().since(&b), "rss_kib": crate::memory::rss_kib() }));
                #[cfg(not(feature = "measure"))]
                let detail = None;
                Ok(detail)
            }
            Step::Place(name) => self.place(name),
            Step::Front(t) => {
                let target = t.clone();
                let item = find::ask(self.poster()?, move |w: &mut World| {
                    let matches = find::look(w, &target);
                    let [found] = matches.as_slice() else {
                        return Err(format!("front needs one placement for {target}, found {}", matches.len()));
                    };
                    let item = found.item;
                    w.select(vec![item]);
                    w.stage_command(lince_wire::screen::command::BRING_TO_FRONT);
                    Ok(item)
                })??;
                self.stage_caught_up()?;
                Ok(Some(json!({"item": item})))
            }
            Step::Emit(event, payload) => self.emit(event, payload),
            Step::Retitle(from, to) => self.retitle(from, to),
            Step::Create(title, body, quantity) => self.create(title, body, *quantity),
            Step::Command(path) => self.command(path),
            Step::Drop(mime, data) => self.drop_data(mime, data),
            Step::Usable(rect) => {
                self.usable = *rect;
                self.send(StageCtl::Usable {
                    output: 0,
                    rect: *rect,
                });
                Ok(None)
            }
            Step::Edit(on) => {
                self.send(StageCtl::EditMode { on: *on });
                Ok(None)
            }
            Step::Camera(centre, zoom) => {
                self.send(StageCtl::Camera {
                    view: 0,
                    centre: *centre,
                    zoom: *zoom,
                });
                Ok(None)
            }
            Step::Snapshot(name) => {
                if !self.r.picture {
                    return Ok(Some(
                        json!({ "skipped": "this host gives no picture; run with --host headless" }),
                    ));
                }
                let image = match self.painted_frame.take() {
                    Some(frame) => frame,
                    None => self.picture()?,
                };
                let rgb: Vec<[u8; 3]> = image
                    .bgra
                    .chunks_exact(4)
                    .map(|px| [px[2], px[1], px[0]])
                    .collect();
                let path = self.write_png(name, image.width, image.height, &rgb)?;
                Ok(Some(json!({ "picture": path })))
            }
            Step::Tree => Ok(Some(
                json!({ "tree": find::ask(self.poster()?, |w: &mut World| find::tree(w))? }),
            )),
            #[cfg(feature = "measure")]
            Step::Resources => Ok(Some(crate::memory::audit(self.r.poster.as_ref()))),
            #[cfg(not(feature = "measure"))]
            Step::Resources => Ok(Some(
                json!({ "skipped": "the memory audit is in a build with --features measure" }),
            )),
            Step::Cost(phase) => Ok(Some(super::cost::mark(
                phase,
                self.clock.as_ref().map(|clock| clock.now()),
            ))),
            Step::CompareEdits => {
                let samples = crate::driver::ailuros_project::workload::edits::projects()?;
                Ok(Some(json!({"sample_for":"ailuros.open-and-edit","observation":samples})))
            }
            Step::CompareBoards { warm } => {
                let root = super::suite::mesh_cache()?;
                let samples = crate::driver::ailuros_project::workload::edits::boards::compare(&root, *warm)?;
                Ok(Some(json!({"sample_for":"ailuros.board-and-assembly","observation":samples})))
            }
            Step::ObserveRoom(count, paused) => {
                use crate::driver::ailuros_project::lamps::budget;
                let (count, paused) = (*count, *paused);
                let mut record = self.until(|r| {
                    find::ask(r.poster()?, move |w| budget::observe(w, count, paused))?
                })?;
                record["host_painted"] = json!(self.r.picture);
                #[cfg(feature = "measure")]
                if paused && self.r.picture {
                    let (reply, rx) = std::sync::mpsc::channel();
                    self.send(StageCtl::FrameEvidence { reply });
                    let trace = rx.recv_timeout(Duration::from_secs(5))
                        .map_err(|_| "Missing quiescent room trace")?
                        .ok_or("Stage has no primary output")?;
                    if trace.continuous {
                        return Err("Paused room still keeps the Stage awake".into());
                    }
                    record["continuous"] = json!(trace.continuous);
                }
                Ok(Some(json!({"sample_for":"ailuros.room", "observation":record})))
            }
            Step::CompareRoom => {
                use crate::driver::ailuros_project::lamps::budget;
                let circuit = find::ask(self.poster()?, budget::source)??;
                let samples = budget::compare(circuit)?;
                Ok(Some(json!({"sample_for":"ailuros.room","observation":samples})))
            }
            Step::BackgroundRoom => {
                let placed = self.background_room()?;
                self.mixed = true;
                Ok(placed)
            }
            Step::Workload(id, true) => {
                if self.workloads.contains_key(id) {
                    return Err(format!("workload {id} had already begun"));
                }
                use crate::driver::ailuros_project::workload;
                // These are two reads of the existing, observable lamp state,
                // both outside the interval. Even an uninstrumented comparison
                // must actually run the mixed workload.
                let background = if self.mixed {
                    find::ask(self.poster()?, workload::background)?
                } else {
                    None
                };
                // A quiet session can publish no edits while its scheduler
                // delivers thousands of events. Inspect the latter directly,
                // outside the timed interval, in both release builds.
                let room_origin = if id == "ailuros.room" {
                    use crate::driver::ailuros_project::lamps::budget;
                    let initial = find::ask(self.poster()?, |w| budget::observe(w, 0, false))??;
                    Some(initial["start_ns"].as_u64().ok_or("missing room origin")?)
                } else {
                    None
                };
                let simulation_ns = if id == "ailuros.meter-response" {
                    Some(find::ask(self.poster()?, workload::meter::simulation_ns)?
                        .ok_or("the measured foreground bench is unavailable or ambiguous")?)
                } else {
                    self.clock.as_ref().map(|clock| clock.now())
                };
                let mut begun = workload::begin(id)?;
                begun.room_origin = room_origin;
                begun.background = background;
                begun.simulation_ns = simulation_ns;
                self.workloads.insert(id.clone(), begun);
                Ok(None)
            }
            Step::Workload(id, false) => {
                use crate::driver::ailuros_project::workload;
                let begun = self.workloads.remove(id)
                    .ok_or_else(|| format!("workload {id} was not begun"))?;
                let mut row = workload::end(id, begun);
                if let Some(origin) = begun.room_origin {
                    use crate::driver::ailuros_project::lamps::budget;
                    let room = find::ask(self.poster()?, |w| budget::observe(w, 120, false))??;
                    if room["start_ns"] != origin {
                        return Err("the measured room was replaced during the minute".into());
                    }
                    row["room"] = room;
                }
                let simulation_end = if id == "ailuros.meter-response" {
                    let (time, readings, refusal) = find::ask(self.poster()?, workload::meter::displayed)?
                        .ok_or("the measured foreground bench is unavailable or ambiguous")?;
                    workload::meter::compare_display(&mut row, &readings, refusal);
                    Some(time)
                } else {
                    self.clock.as_ref().map(|clock| clock.now())
                };
                row["sim_start_ns"] = json!(begun.simulation_ns);
                row["sim_end_ns"] = json!(simulation_end);
                row["sim_ns"] = json!(begun.simulation_ns.zip(simulation_end)
                    .and_then(|(start, end)| end.checked_sub(start)));
                if self.mixed {
                    let after = find::ask(self.poster()?, workload::background)?;
                    row["background"] = workload::mixed(begun.background, after);
                }
                #[cfg(feature = "measure")]
                if matches!(id.as_str(), "ailuros.workspace-interaction" | "ailuros.room")
                    && row["instrumentation"] == "on"
                {
                    let (reply, rx) = std::sync::mpsc::channel();
                    self.send(StageCtl::FrameEvidence { reply });
                    let trace = rx.recv_timeout(Duration::from_secs(5))
                        .map_err(|_| "Stage did not return its workload trace")?
                        .ok_or("Stage has no primary output")?;
                    row["render"] = workload::frames::render(&row, &trace, self.r.picture);
                    if id == "ailuros.workspace-interaction" {
                        row["frames"] = workload::frames::report(&row, &trace, self.r.picture);
                    }
                }
                Ok(Some(row))
            }
            Step::Stress(name, budget, limit) => self.stress(name, *budget, *limit),
            Step::Components => self.components(),
            Step::Advance(seconds) => self.advance(*seconds),
            Step::Committed(name, expected) => self.committed(name, *expected),
            Step::Interrupt(point) => self.interrupt(point),
            Step::Relaunch => self.relaunch(),
            Step::Digest(file) => self.digest(file),
            Step::Revoke(place) => self.revoke(place),
            Step::Alter(file) => self.alter(file),
            Step::Rewrite(file, old, new) => self.rewrite(file, old, new),
            Step::Detach(place) => self.detach(place),
            Step::Archive(file, member) => self.archive(file, member.as_ref(), None),
            Step::ArchiveOmits(file, path) => self.archive(file, None, Some(path)),
        }
    }
}

/// Process CPU across all threads, in ms. A /proc tick (10 ms) can
/// cover several edits, so take the process clock at interval boundaries.
pub(super) fn cpu_ms() -> f64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
    t.tv_sec as f64 * 1e3 + t.tv_nsec as f64 / 1e6
}

/// What a case's run is shown of the program where a step failed: the accessible tree (`None`:
/// the Content thread did not answer) and the picture of the output it kept (`None`: a host
/// without pictures).
#[derive(Clone, Debug, Default)]
struct Look {
    tree: Option<String>,
    picture: Option<PathBuf>,
}

/// What carries a case's steps out: the running program ([`Run`]), or a test's stand-in.
trait Carrier {
    /// Carries out one step: what it told, and its record so far (its line, its text, the
    /// frames meanwhile).
    fn carry(&mut self, line: &Line, deadline: Option<Instant>) -> (Told, serde_json::Value);
    /// The program where step `line` failed.
    fn look(&mut self, line: usize) -> Look;
    /// A failure as soon as it is known, kept outside the process (the case's journal): what
    /// the run leaves when the program crashes before its record is written.
    fn note(&mut self, failure: &serde_json::Value);
}

/// Every failure of a case, each marked against the case's first: a later one may only follow
/// from it (`after_failure`, `first_failure_line`), more likely when the screen did not change
/// between the two (`screen_changed: false`).
#[derive(Debug, Default)]
pub(super) struct Failures {
    /// The first failure's line and the screen then (a hash of the accessible tree).
    first: Option<(usize, Option<u64>)>,
    /// The last failure that carried the tree, and that tree's hash: a later one with the same
    /// tree names it instead of repeating it.
    tree_at: Option<(usize, u64)>,
    pub(super) list: Vec<serde_json::Value>,
}

impl Failures {
    /// Records a failure at `line` of step `step`, for `reason`, with the program as it was then;
    /// returns the record.
    pub(super) fn add(
        &mut self,
        line: usize,
        step: &str,
        reason: &str,
        tree: Option<&str>,
        picture: Option<&Path>,
    ) -> serde_json::Value {
        use std::hash::{Hash, Hasher};
        let screen = tree.map(|t| {
            let mut h = std::hash::DefaultHasher::new();
            t.hash(&mut h);
            h.finish()
        });
        let mut record = json!({ "line": line, "step": step, "reason": reason });
        match self.first {
            None => {
                self.first = Some((line, screen));
                record["after_failure"] = json!(false);
            }
            Some((first, then)) => {
                record["after_failure"] = json!(true);
                record["first_failure_line"] = json!(first);
                record["screen_changed"] = json!(then.zip(screen).map(|(a, b)| a != b));
            }
        }
        match (tree, screen, self.tree_at) {
            (Some(_), Some(hash), Some((at, same))) if hash == same => {
                record["tree_same_as_line"] = json!(at);
            }
            (Some(tree), Some(hash), _) => {
                record["tree"] = json!(tree);
                self.tree_at = Some((line, hash));
            }
            _ => {}
        }
        if let Some(picture) = picture {
            record["picture"] = json!(picture);
        }
        self.list.push(record.clone());
        record
    }
}

/// A failure's record without its tree: what the journal keeps (a line each, small).
fn without_tree(failure: &serde_json::Value) -> serde_json::Value {
    let mut lean = failure.clone();
    if let Some(record) = lean.as_object_mut() {
        record.remove("tree");
    }
    lean
}

/// Carries out every step of a case in order. A failed step is recorded (its line, its reason,
/// the tree and the picture then, how it stands to the first failure) and the next step runs:
/// a case reports every failure it meets, and fails when any step failed. Once `deadline` (the
/// case's time limit) passes, the steps left are not run and that is a failure too.
fn carry_out(case: &Case, deadline: Option<Instant>, c: &mut impl Carrier) -> serde_json::Value {
    let started = Instant::now();
    let mut steps = Vec::new();
    let mut failures = Failures::default();
    let mut first = None;
    let mut ran = 0usize;
    for (i, line) in case.steps.iter().enumerate() {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            let left = case.steps.len() - i;
            let limit = deadline.map_or(0.0, |d| d.duration_since(started).as_secs_f64());
            let reason = format!(
                "the case ran past its time limit of {limit:.0} s: this step and the {} after it were not run",
                left - 1
            );
            let look = c.look(line.line);
            let failed = failures.add(
                line.line,
                &line.text,
                &reason,
                look.tree.as_deref(),
                look.picture.as_deref(),
            );
            c.note(&without_tree(&failed));
            first.get_or_insert_with(|| json!({ "file": case.path, "line": line.line, "step": line.text, "reason": reason, "tree": look.tree }));
            for rest in &case.steps[i..] {
                steps.push(json!({ "line": rest.line, "step": rest.text, "skipped": "the case's time limit passed" }));
            }
            break;
        }
        ran += 1;
        let (told, mut record) = c.carry(line, deadline);
        match told {
            Ok(detail) => {
                if let Some(detail) = detail {
                    record["detail"] = detail;
                }
            }
            Err(reason) => {
                record["failed"] = json!(reason);
                let look = c.look(line.line);
                let failed = failures.add(
                    line.line,
                    &line.text,
                    &reason,
                    look.tree.as_deref(),
                    look.picture.as_deref(),
                );
                record["after_failure"] = failed["after_failure"].clone();
                c.note(&without_tree(&failed));
                first.get_or_insert_with(|| json!({ "file": case.path, "line": line.line, "step": line.text, "reason": reason, "tree": look.tree }));
            }
        }
        steps.push(record);
    }
    json!({
        "case": case.name,
        "file": case.path,
        "covers": case.covers,
        "open": case.open,
        "passed": failures.list.is_empty(),
        "failed_steps": failures.list.len(),
        "failures": failures.list,
        "ms": started.elapsed().as_secs_f64() * 1e3,
        "steps_run": ran,
        "steps_total": case.steps.len(),
        "steps": steps,
        "failure": first,
    })
}

impl Carrier for Run<'_> {
    fn carry(&mut self, line: &Line, deadline: Option<Instant>) -> (Told, serde_json::Value) {
        let t = Instant::now();
        #[cfg(feature = "measure")]
        let cpu = cpu_ms();
        let frames = self.frames();
        self.awaited.clone_from(&line.text);
        self.case_deadline = deadline;
        let told = self.step(&line.step);
        let mut record = json!({ "line": line.line, "step": line.text, "frames": self.frames().saturating_sub(frames) });
        record["ms"] = json!(t.elapsed().as_secs_f64() * 1e3);
        #[cfg(feature = "measure")]
        {
            record["cpu_ms"] = json!(cpu_ms() - cpu);
        }
        (told, record)
    }

    fn look(&mut self, line: usize) -> Look {
        let tree = self
            .r
            .poster
            .as_ref()
            .and_then(|p| find::ask(p, |w: &mut World| find::tree(w)).ok());
        let picture = 'picture: {
            if !self.r.picture {
                break 'picture None;
            }
            let Ok(image) = self.picture() else {
                break 'picture None;
            };
            let rgb: Vec<[u8; 3]> = image
                .bgra
                .chunks_exact(4)
                .map(|px| [px[2], px[1], px[0]])
                .collect();
            self.write_png(
                &format!("failed-line-{line}"),
                image.width,
                image.height,
                &rgb,
            )
            .ok()
        };
        Look { tree, picture }
    }

    fn note(&mut self, failure: &serde_json::Value) {
        use std::io::Write;
        let Some(path) = &self.r.journal else {
            return;
        };
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "{failure}");
        }
    }
}

/// Carries out a case's steps in order, every one of them whatever failed before it (until the
/// case's time limit, [`Reach::limit`]); the record names each step with its line, the frames the
/// Stage drew (with `--features measure`, how long it took and the process's CPU time meanwhile),
/// every failure with its line, reason and tree and how it stands to the first failure
/// ([`Failures`]), and the first failure (`failure`) with its file.
pub fn run(case: &Case, reach: Reach<'_>) -> serde_json::Value {
    use lince_wire::time::test_clock;
    let deadline = reach.limit.map(|limit| Instant::now() + limit);
    // `clock virtual`: the driver's thread reads the same clock it moves, so a wait's own
    // bookkeeping and the program's deadlines agree from the first step.
    let previous_clock = test_clock::current();
    let clock = (case.clock == super::case::Clock::Virtual).then(|| {
        let clock = test_clock::VirtualClock::new();
        test_clock::install(Some(Arc::clone(&clock)));
        clock
    });
    // Read what the process before left over this project, and leave this process's mark in its
    // place, before the first step can ask for it.
    let launch = mark_launch(case);
    let mut run = Run {
        r: reach,
        timeout: Duration::from_secs_f64(case.timeout),
        patience: (case.patience > 0.0).then(|| Duration::from_secs_f64(case.patience)),
        awaited: String::new(),
        off: OffOutput::default(),
        cpu_seen: None,
        give_up: None,
        usable: None,
        painted_frame: None,
        case_deadline: None,
        clock,
        clock_ready: false,
        launch,
        origin: read_origin(case),
        recipient: case.recipient,
        revoked: Revoked::default(),
        mixed: false,
        remembered: Default::default(),
        workloads: Default::default(),
        detached: Detached::default(),
        grants: granted(case),
    };
    let record = carry_out(case, deadline, &mut run);
    // Every place a `revoke` step made read-only gets its own permissions back.
    run.revoked.restore();
    // Every place a `detach` step took away is put back where it was.
    run.detached.restore();
    if run.clock.is_some() {
        test_clock::install(previous_clock);
        if run.clock_ready && let Ok(poster) = run.poster() {
            let _ = find::ask(poster, |_: &mut World| test_clock::install(None));
        }
    }
    record
}

/// What a `type` step types: each `{home}` in the text is the case's scratch HOME (the folder a
/// person would type the path of), so a case can name a new file there.
fn home_typed(text: &str) -> std::borrow::Cow<'_, str> {
    match std::env::var("HOME") {
        Ok(home) if text.contains("{home}") => text.replace("{home}", &home).into(),
        _ => text.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rejected_composition_and_another_items_label_cannot_pass_the_store_check() {
        use lince_components::composition::{CompositionDef, CompositionStore, composition_in};
        use lince_content::harness::{StageDouble, headless_content};
        use lince_content::vocab::Lod;
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(c, block, [1000.0, 900.0]);
        let store = Rc::new(CompositionStore::default());
        for (id, body) in [(1, crate::store::starter_composition()), (2, Arc::from("{}"))] {
            let builder = composition_in(CompositionDef { body }, store.clone());
            d.w().add_item(id, "Composition", builder);
            d.place(id, [0., 0.], [1000., 900.], Lod::Live);
            d.pump();
            d.pump();
        }
        assert_eq!(starter_labels(d.w(), &store, 1), Ok(1));
        assert!(starter_labels(d.w(), &store, 2).unwrap_err().contains("rejected"));
    }

    #[test]
    fn timed_drag_interpolates_each_leg_and_ends_at_the_last_waypoint() {
        let points = [[10., 11.], [14., 9.], [-6., 5.]];
        for (fraction, expected) in [
            (0., points[0]),
            (0.25, [12., 10.]),
            (0.5, points[1]),
            (0.75, [4., 7.]),
            (1., points[2]),
        ] {
            assert_eq!(along(&points, fraction), expected);
        }
    }

    #[test]
    fn sample_subtracts_existing_frames_and_separates_landings_from_presentations() {
        let s = StageStatus::default();
        s.frames[0].store(17, Ordering::Relaxed);
        s.images_landing_ns_total
            .store(20_000_000, Ordering::Relaxed);
        let before = Sample::start(&s);
        s.frames[0].store(20, Ordering::Relaxed);
        s.shown[0].store(1, Ordering::Relaxed);
        s.images_landed.store(2, Ordering::Relaxed);
        s.images_landing_ns_total
            .store(25_000_000, Ordering::Relaxed);
        let report = before.finish(&s);
        assert_eq!(report["submitted"], 3);
        assert_eq!(report["shown"], 1);
        assert_eq!(report["images_landed"], 2);
        assert_eq!(report["mean_image_landing_ms"], 2.5);
        assert!(Sample::start(&s).finish(&s)["mean_image_landing_ms"].is_null());
    }

    #[test]
    fn a_button_rebound_at_the_same_place_waits_for_its_displayed_generation() {
        use lince_content::harness::{StageDouble, headless_content};
        use lince_controls::look;
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(c, block, [800., 480.]);
        stage.w().add_item(
            1,
            "Bench",
            Rc::new(|w: &mut World, _, root| {
                look::button(w, root, "Change part value", |_| {});
            }),
        );
        stage.place(1, [0., 0.], [320., 96.], lince_wire::Lod::Live);
        stage.pump();
        let read = |w: &World| {
            let found = find::look(
                w,
                &Target {
                    role: Some(Role::Button),
                    name: "Change part value".into(),
                    nth: None,
                    within: Some("Bench".into()),
                },
            )
            .pop()
            .unwrap();
            let at = Some(found.rect);
            Seen {
                found,
                at,
                visible: at,
                placed: at,
                hidden: false,
            }
        };
        let before = read(stage.w());
        let [x, y, width, height] = before.at.unwrap();
        let shown = |s: &StageDouble| {
            s.hit([x + width / 2., y + height / 2.])
                .map(|(item, node, binding, ..)| (item, node, binding))
        };
        assert!(before.button_target().is_some());
        assert_eq!(shown(&stage), before.button_target());
        look::make_button(
            stage.w(),
            before.found.node,
            Some("Change part value".into()),
            |_| {},
        );
        let rebound = read(stage.w());
        assert_eq!(rebound.at, before.at);
        assert!(!before.same_target(&rebound));
        assert_ne!(shown(&stage), rebound.button_target());
        stage.pump();
        assert!(rebound.same_target(&read(stage.w())));
        assert_eq!(shown(&stage), rebound.button_target());
    }

    /// A press handled and not yet answered: its handler set a signal whose effect rebuilds the
    /// page, and the rebuilt item waits for its layout. Until the Content thread's turn has run
    /// both, the page is not settled, and a press issued then would land on rows about to go.
    #[test]
    fn a_page_mid_rebuild_is_not_settled_until_its_turn_has_run() {
        use lince_content::harness::{StageDouble, headless_content};
        use std::cell::Cell;
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().expect("fonts"))
            .expect("content");
        let mut d = StageDouble::new(c, block, [800.0, 480.0]);
        d.w().add_item(1, "Page", Rc::new(|_: &mut World, _, _| {}));
        d.place(
            1,
            [0.0, 0.0],
            [320.0, 96.0],
            lince_content::vocab::Lod::Live,
        );
        let page = d.w().signal(0u64);
        let rebuilt = Rc::new(Cell::new(0u64));
        let seen = rebuilt.clone();
        d.w().effect(move |w| {
            seen.set(w.get(page));
            w.layout_dirty.insert(1);
        });
        d.pump();
        assert!(page_settled(d.w(), 1), "a page at rest is settled");
        // The press's handler runs: the rebuild waits for the turn's flush.
        d.w().set(page, 1);
        assert!(!page_settled(d.w(), 1), "a rebuild waits for its flush");
        // The flush rebuilds it; its layout is still to come in the same turn.
        d.w().flush();
        assert_eq!(rebuilt.get(), 1);
        assert!(
            !page_settled(d.w(), 1),
            "the rebuilt page waits for its layout"
        );
        d.pump();
        assert!(page_settled(d.w(), 1), "after the turn the page is settled");
        // An item that waits for its build is not settled either.
        d.w().wants_build.push(1);
        assert!(!page_settled(d.w(), 1));
        assert!(page_settled(d.w(), 2), "another item's page is");
    }

    // Measure the chosen row as painted, with and without pointer hover.
    #[test]
    fn selected_option_contrast_does_not_regress_in_the_preset_themes() {
        use lince_controls::{
            look,
            theme::{self, ColorScheme, ThemeSettings},
        };
        for scheme in ColorScheme::ALL {
            let table = theme::table(
                &ThemeSettings {
                    scheme,
                    ..Default::default()
                },
                None,
                &Default::default(),
            );
            let rgb = |colour| {
                let [r, g, b, alpha] = table.colour(colour).to_le_bytes();
                assert_eq!(alpha, 255);
                [r, g, b]
            };
            for hovered in [false, true] {
                let fill = look::choice_fill(true, hovered);
                let ratio = contrast(rgb(table.readable_on(look::INK, fill)), rgb(fill));
                assert!(
                    ratio >= 3.0,
                    "{scheme:?} selected contrast {ratio}, hover {hovered}"
                );
            }
        }
    }

    #[test]
    fn a_partly_visible_status_needs_a_second_look_after_scrolling() {
        use lince_content::harness::{StageDouble, headless_content};
        use lince_content::rows::NodeKind;
        use lince_content::style::{LayoutStyle, Sizing, Visual};

        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(c, block, [800., 480.]);
        stage.w().add_item(
            1,
            "Results",
            Rc::new(|w: &mut World, _, root| {
                let panel = w.owner_node(
                    root,
                    NodeKind::Scroll,
                    LayoutStyle::column().fixed(320., 100.).scroll_y(),
                    Visual::NONE,
                );
                w.node(
                    panel,
                    NodeKind::Box,
                    LayoutStyle::default().h(Sizing::Fixed(80.)),
                    Visual::NONE,
                );
                lince_controls::look::status(w, panel, "Decision", |_| {
                    Arc::from("Procedure\nPrediction\nInputs current")
                });
                w.node(
                    panel,
                    NodeKind::Box,
                    LayoutStyle::default().h(Sizing::Fixed(20.)),
                    Visual::NONE,
                );
            }),
        );
        stage.place(1, [0., 0.], [320., 100.], lince_wire::Lod::Live);
        stage.pump();
        let found = find::look(
            stage.w(),
            &Target {
                role: Some(Role::Label),
                name: "Decision".into(),
                nth: None,
                within: Some("Results".into()),
            },
        )
        .pop()
        .unwrap();
        let panel = stage.w().rows.parent[found.node as usize];
        let slot = stage.w().rows.inner[panel as usize];
        let read = |stage: &StageDouble| {
            let mut rect = found.rect;
            rect[1] -= stage.scroll_offset(1, slot).unwrap();
            Seen {
                found: found.clone(),
                at: Some(rect),
                visible: meets(rect, [0., 0., 320., 100.]),
                placed: Some(rect),
                hidden: false,
            }
        };
        let before = read(&stage);
        assert!(before.visible.is_some());
        assert!(!before.fully_visible());
        stage.w().scroll_into_view(found.node, 0.);
        stage.pump();
        stage.pump();
        let after = read(&stage);
        assert!(after.fully_visible());
        assert!(!before.same_target(&after));

        // The reopened observation and sheet panels leave 0.61 px below the fold when
        // the snapped viewport and the label's logical box disagree.
        let clipped = |stage: &StageDouble| {
            let mut seen = read(stage);
            seen.visible = meets(seen.placed.unwrap(), [0., 0., 320., 99.39]);
            seen
        };
        let edge = clipped(&stage);
        assert!(!edge.fully_visible());
        stage.w().scroll_into_view(found.node, edge.label_margin());
        stage.pump();
        stage.pump();
        assert!(clipped(&stage).fully_visible());

        let mut attempts = OffOutput::default();
        let now = Instant::now();
        assert!(!attempts.stuck_label(None, &edge, now));
        assert!(!attempts.stuck_label(Some(&edge), &edge, now));
        assert!(attempts.stuck_label(Some(&edge), &edge, now + OFF_FOR));
        let mut changed = edge.clone();
        changed.visible.as_mut().unwrap()[3] -= 2.;
        assert!(!attempts.stuck_label(Some(&edge), &changed, now + OFF_FOR));
        let mut replaced = changed.clone();
        replaced.found.value = Some(Arc::from("New result"));
        assert!(!attempts.stuck_label(Some(&changed), &replaced, now + OFF_FOR * 2));
        assert!(!attempts.stuck_label(Some(&replaced), &replaced, now + OFF_FOR * 2));
    }

    #[test]
    fn a_bright_first_line_does_not_validate_a_blank_or_clipped_last_line() {
        let lines = [
            LineInfo {
                top: 0.,
                height: 5.,
                glyphs: (0, 4),
                ..LineInfo::default()
            },
            LineInfo {
                top: 5.,
                height: 5.,
                glyphs: (4, 6),
                ..LineInfo::default()
            },
        ];
        let mut crop = vec![[0; 3]; 200];
        crop[20..60].fill([255; 3]);
        let check = |pixels: &[[u8; 3]]| line_ink(pixels, 10, [0; 3], &lines, 0., 2.);
        assert!(check(&crop).unwrap_err().contains("line 2"));
        crop[140..146].fill([255; 3]);
        assert_eq!(check(&crop).unwrap(), [40, 6]);
        assert!(check(&crop[..150]).unwrap_err().contains("line 2"));
    }

    #[test]
    fn text_stands_out_from_its_background_and_an_empty_box_does_not() {
        assert!(contrast([255, 255, 255], [0, 0, 0]) > 20.9);
        assert!(contrast([120, 120, 120], [128, 128, 128]) < 1.2);
        let mut crop = vec![[30u8, 30, 34]; 400];
        for p in crop.iter_mut().take(40) {
            *p = [230, 230, 235];
        }
        let (background, standing_out) = ink(&crop);
        assert_eq!((background, standing_out), ([24, 24, 32], 40));
        let mut faint = vec![[30u8, 30, 34]; 400];
        for p in faint.iter_mut().take(40) {
            *p = [44, 44, 48];
        }
        assert_eq!(ink(&faint).1, 0);
        assert_eq!(ink(&[]), ([0, 0, 0], 0));
    }

    #[test]
    fn a_control_off_the_output_that_scrolling_leaves_in_place_is_stuck() {
        let t0 = Instant::now();
        let at = [10.0, 2_400.0, 80.0, 24.0];
        let mut off = OffOutput::default();
        assert!(!off.stuck(7, at, t0), "the first try only starts the count");
        assert!(!off.stuck(7, at, t0 + OFF_FOR), "two tries are not enough");
        assert!(
            off.stuck(7, at, t0 + OFF_FOR),
            "three tries over OFF_FOR are"
        );
        let mut quick = OffOutput::default();
        for _ in 0..OFF_TRIES * 4 {
            assert!(
                !quick.stuck(7, at, t0),
                "many tries in less than OFF_FOR are not stuck"
            );
        }
        assert!(quick.stuck(7, at, t0 + OFF_FOR));
        // A control that moves between the tries (a panel sliding in, a list scrolling) starts
        // the count again, and so does another control.
        let mut moving = OffOutput::default();
        for i in 0..10 {
            let at = [10.0, 2_400.0 - 40.0 * i as f32, 80.0, 24.0];
            assert!(!moving.stuck(7, at, t0 + OFF_FOR * i));
        }
        let mut other = OffOutput::default();
        assert!(!other.stuck(7, at, t0));
        assert!(!other.stuck(7, at, t0 + OFF_FOR));
        assert!(!other.stuck(8, at, t0 + OFF_FOR * 2));
        assert!(!other.stuck(8, at, t0 + OFF_FOR * 3));
        assert!(other.stuck(8, at, t0 + OFF_FOR * 3));
        // Half a pixel is the same place; more is a move.
        let mut jitter = OffOutput::default();
        assert!(!jitter.stuck(7, at, t0));
        assert!(!jitter.stuck(7, [10.4, 2_400.0, 80.0, 24.0], t0 + OFF_FOR));
        assert!(jitter.stuck(7, [10.0, 2_400.4, 80.0, 24.0], t0 + OFF_FOR));
        let mut moved = OffOutput::default();
        assert!(!moved.stuck(7, at, t0));
        assert!(!moved.stuck(7, at, t0 + OFF_FOR));
        assert!(!moved.stuck(7, [10.0, 2_401.0, 80.0, 24.0], t0 + OFF_FOR));
    }

    #[test]
    fn a_wait_ends_only_after_the_whole_patience_without_a_change() {
        let t0 = Instant::now();
        let patience = Duration::from_secs(5);
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut s = Stillness::new(patience, t0);
        assert!(!s.still(Some(1), at(0)));
        assert!(!s.still(Some(1), at(4_999)));
        assert!(s.still(Some(1), at(5_000)), "five seconds the same");
        // Any change starts the patience again: a new tree, a busy program, no answer.
        let mut s = Stillness::new(patience, t0);
        assert!(!s.still(Some(1), at(0)));
        assert!(!s.still(Some(2), at(4_000)));
        assert!(!s.still(Some(2), at(8_999)));
        assert!(s.still(Some(2), at(9_000)));
        let mut busy = Stillness::new(patience, t0);
        for ms in (0..60_000).step_by(250) {
            assert!(
                !busy.still(None, at(ms)),
                "a busy program never ends a wait"
            );
        }
        assert!(!busy.still(Some(3), at(60_000)));
        assert!(!busy.still(Some(3), at(64_999)));
        assert!(busy.still(Some(3), at(65_000)));
        // Changing back and forth is changing (a value that ticks, a body that settles).
        let mut ticking = Stillness::new(patience, t0);
        for (i, ms) in (0..60_000).step_by(1_000).enumerate() {
            assert!(!ticking.still(Some(i as u64 % 2), at(ms)));
        }
    }

    #[test]
    fn a_program_that_computes_or_waits_on_a_child_is_busy() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut last = None;
        assert!(
            !computing(&mut last, at(0), 1_000.0),
            "the first look has nothing to compare"
        );
        assert!(
            !computing(&mut last, at(250), 1_020.0),
            "8 % of a core is idle"
        );
        assert!(
            computing(&mut last, at(500), 1_270.0),
            "a whole core is computing"
        );
        assert!(
            computing(&mut last, at(750), 1_395.0),
            "half a core is computing"
        );
        assert!(!computing(&mut last, at(1_000), 1_405.0));
        assert!(!computing(&mut last, at(1_000), 1_505.0), "no time passed");
        assert_eq!(
            last,
            Some((at(1_000), 1_505.0)),
            "each look replaces the last"
        );
    }

    /// A stand-in for the running program: steps that fail at given lines, and the screen (the
    /// tree) as it is from given lines on.
    struct Fake {
        fail: Vec<(usize, &'static str)>,
        screens: Vec<(usize, &'static str)>,
        carried: Vec<usize>,
        noted: Vec<serde_json::Value>,
    }

    impl Fake {
        fn new(fail: &[(usize, &'static str)], screens: &[(usize, &'static str)]) -> Self {
            Fake {
                fail: fail.to_vec(),
                screens: screens.to_vec(),
                carried: Vec::new(),
                noted: Vec::new(),
            }
        }
    }

    impl Carrier for Fake {
        fn carry(&mut self, line: &Line, _: Option<Instant>) -> (Told, serde_json::Value) {
            self.carried.push(line.line);
            let told = match self.fail.iter().find(|(l, _)| *l == line.line) {
                Some((_, reason)) => Err(reason.to_string()),
                None => Ok(None),
            };
            (told, json!({ "line": line.line, "step": line.text }))
        }

        fn look(&mut self, line: usize) -> Look {
            let tree = self
                .screens
                .iter()
                .rev()
                .find(|(from, _)| *from <= line)
                .map(|(_, tree)| tree.to_string());
            Look {
                tree,
                picture: None,
            }
        }

        fn note(&mut self, failure: &serde_json::Value) {
            self.noted.push(failure.clone());
        }
    }

    fn six_steps() -> Case {
        super::super::case::parse(
            "x.case",
            "key Tab\nkey Tab\nkey Tab\nkey Tab\nkey Tab\nkey Tab\n",
        )
        .expect("a case")
    }

    #[test]
    fn a_case_with_several_independent_failures_reports_every_one() {
        let case = six_steps();
        let mut fake = Fake::new(
            &[
                (2, "no button “A”"),
                (4, "no field “B”"),
                (5, "label “C” shows “x”, not “y”"),
            ],
            &[(1, "tree one"), (5, "tree two")],
        );
        let record = carry_out(&case, None, &mut fake);
        assert_eq!(fake.carried, [1, 2, 3, 4, 5, 6], "every step ran");
        assert_eq!(record["passed"], json!(false));
        assert_eq!(record["failed_steps"], json!(3));
        assert_eq!(record["steps_run"], json!(6));
        let failures = record["failures"].as_array().expect("the failures");
        let lines: Vec<u64> = failures.iter().filter_map(|f| f["line"].as_u64()).collect();
        assert_eq!(lines, [2, 4, 5]);
        assert_eq!(failures[1]["reason"], json!("no field “B”"));
        // The first failure, kept as before, names its file and carries the tree.
        assert_eq!(record["failure"]["line"], json!(2));
        assert_eq!(record["failure"]["file"], json!("x.case"));
        assert_eq!(record["failure"]["tree"], json!("tree one"));
        // The steps that failed say so in their own records; the others do not.
        let steps = record["steps"].as_array().expect("the steps");
        assert_eq!(steps.len(), 6);
        assert!(steps[1].get("failed").is_some() && steps[2].get("failed").is_none());
        // Each failure was written to the journal as it happened, without the tree.
        assert_eq!(fake.noted.len(), 3);
        assert!(fake.noted.iter().all(|f| f.get("tree").is_none()));
        assert_eq!(fake.noted[2]["line"], json!(5));
    }

    #[test]
    fn a_failure_after_the_first_is_marked_with_whether_the_screen_changed() {
        let case = six_steps();
        let mut fake = Fake::new(
            &[(2, "first"), (4, "same screen"), (5, "new screen")],
            &[(1, "tree one"), (5, "tree two")],
        );
        let record = carry_out(&case, None, &mut fake);
        let f = record["failures"].as_array().expect("the failures");
        assert_eq!(f[0]["after_failure"], json!(false));
        assert!(f[0].get("first_failure_line").is_none() && f[0].get("screen_changed").is_none());
        assert_eq!(f[0]["tree"], json!("tree one"));
        assert_eq!(f[1]["after_failure"], json!(true));
        assert_eq!(f[1]["first_failure_line"], json!(2));
        assert_eq!(
            f[1]["screen_changed"],
            json!(false),
            "the screen as at the first"
        );
        assert_eq!(
            f[1]["tree_same_as_line"],
            json!(2),
            "the same tree is not repeated"
        );
        assert!(f[1].get("tree").is_none());
        assert_eq!(f[2]["after_failure"], json!(true));
        assert_eq!(f[2]["first_failure_line"], json!(2));
        assert_eq!(f[2]["screen_changed"], json!(true));
        assert_eq!(f[2]["tree"], json!("tree two"));
        let steps = record["steps"].as_array().expect("the steps");
        assert_eq!(steps[1]["after_failure"], json!(false));
        assert_eq!(steps[3]["after_failure"], json!(true));
        // A screen that could not be read says nothing about a change.
        let mut unread = Failures::default();
        unread.add(3, "wait for button “A”", "no button “A”", None, None);
        let later = unread.add(7, "click button “B”", "no button “B”", Some("tree"), None);
        assert_eq!(later["screen_changed"], json!(null));
        assert_eq!(later["first_failure_line"], json!(3));
    }

    #[test]
    fn a_case_that_passes_reports_no_failure_and_one_past_its_limit_stops() {
        let case = six_steps();
        let mut fake = Fake::new(&[], &[(1, "tree")]);
        let record = carry_out(
            &case,
            Some(Instant::now() + Duration::from_secs(3_600)),
            &mut fake,
        );
        assert_eq!(record["passed"], json!(true));
        assert_eq!(record["failures"], json!([]));
        assert_eq!(record["failure"], json!(null));
        assert!(fake.noted.is_empty());
        // Past its limit, the steps left are not run, and that is a failure.
        let mut late = Fake::new(&[], &[(1, "tree")]);
        let record = carry_out(&case, Some(Instant::now()), &mut late);
        assert!(late.carried.is_empty());
        assert_eq!(record["passed"], json!(false));
        assert_eq!(record["steps_run"], json!(0));
        let reason = record["failures"][0]["reason"].as_str().unwrap_or("");
        assert!(
            reason.contains("time limit") && reason.contains("the 5 after it"),
            "{reason}"
        );
        assert_eq!(record["steps"].as_array().map(Vec::len), Some(6));
        assert_eq!(late.noted.len(), 1);
    }

    #[test]
    fn a_readable_value_states_the_figure_the_specification_names() {
        for (text, figure) in [
            ("2.500 V", Some(2.5)),
            ("1.667 V", Some(1.667)),
            ("1.984127 V", Some(1.984127)),
            ("30,720 changes", Some(30_720.0)),
            ("120", Some(120.0)),
            ("0", Some(0.0)),
            ("\u{2212}1.250 V", Some(-1.25)),
            ("-0.526316 mA", Some(-0.526316)),
            ("Active solvers: 1", Some(1.0)),
            ("unsaved draft", None),
            ("", None),
            ("V", None),
        ] {
            assert_eq!(reading(text), figure, "{text}");
        }
        // A tolerance of zero is exact: a count may not drift.
        assert!((reading("30,720").expect("a count") - 30_720.0).abs() < f64::EPSILON);
    }

    #[cfg(unix)]
    #[test]
    fn a_revoke_withdraws_write_permission_and_the_end_of_the_case_restores_it() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().expect("a HOME");
        let site = home.path().join("site");
        std::fs::create_dir(&site).expect("a folder");
        let file = site.join("Head.ailuros");
        std::fs::write(&file, b"bytes").expect("a file");
        let mode = |p: &Path| std::fs::metadata(p).expect("there").permissions().mode() & 0o777;
        let (folder_was, file_was) = (mode(&site), mode(&file));
        let mut revoked = Revoked::default();
        assert_eq!(revoke_at(&file, &mut revoked), Ok(0o444));
        assert_eq!(revoke_at(&site, &mut revoked), Ok(0o555));
        assert_eq!((mode(&site), mode(&file)), (0o555, 0o444));
        let missing = revoke_at(&home.path().join("absent"), &mut revoked).expect_err("missing");
        assert!(missing.contains("not there to revoke"), "{missing}");
        revoked.restore();
        assert_eq!((mode(&site), mode(&file)), (folder_was, file_was));
        // Dropped unrestored, it restores too.
        {
            let mut dropped = Revoked::default();
            revoke_at(&site, &mut dropped).expect("revoked");
            assert_eq!(mode(&site), 0o555);
        }
        assert_eq!(mode(&site), folder_was);
    }

    #[test]
    fn an_alter_edits_a_file_from_outside_and_a_detach_comes_back_when_the_case_ends() {
        let home = tempfile::tempdir().expect("a HOME");
        let site = home.path().join("other");
        std::fs::create_dir(&site).expect("a folder");
        let file = site.join("Head.ailuros");
        std::fs::write(&file, b"bytes").expect("a file");

        // Another program's save: the file grows and is not the bytes it was.
        assert_eq!(alter_at(&file), Ok((5, 32)));
        assert_ne!(std::fs::read(&file).expect("there"), b"bytes");
        assert!(alter_at(&site).expect_err("a folder").contains("not a file"));
        assert!(alter_at(&home.path().join("absent")).is_err());

        // The device is gone: nothing at the place, nothing copied, the bytes kept aside.
        let mut detached = Detached::default();
        let away = detach_at(&site, &mut detached).expect("detached");
        assert!(std::fs::symlink_metadata(&site).is_err());
        assert_eq!(away, home.path().join(".other.detached"));
        assert!(away.join("Head.ailuros").is_file());
        let twice = detach_at(&site, &mut detached).expect_err("gone already");
        assert!(twice.contains("not there to detach"), "{twice}");
        detached.restore();
        assert!(file.is_file() && std::fs::symlink_metadata(&away).is_err());
        // Dropped unrestored, it comes back too.
        {
            let mut dropped = Detached::default();
            detach_at(&site, &mut dropped).expect("detached");
            assert!(!site.exists());
        }
        assert!(file.is_file());
    }

    #[test]
    fn relaunch_requires_inputs_and_leaves_future_destinations_empty() {
        use crate::driver::case::{GrantMode, parse};
        let case = parse(
            "next.case",
            concat!(
                "case next\nafter \"first\"\nrecipient\n",
                "grant read \"first/Input.ailuros\"\n",
                "grant write \"first/Edit.ailuros\"\n",
                "grant create \"next/Delivery.ailuros\"\nrelaunch\n",
            ),
        ).unwrap();
        let inputs: Vec<_> = case.input_grants().map(|g| (g.mode, g.path.as_str())).collect();
        assert_eq!(inputs, [
            (GrantMode::Read, "first/Input.ailuros"),
            (GrantMode::Write, "first/Edit.ailuros"),
        ]);
        let received = relaunched(None, None, 42, true, &[], inputs.len()).unwrap();
        assert_eq!(received["granted"], 2);
        assert!(relaunched(None, None, 42, true, &[], 0).is_err());
        assert!(relaunched(None, None, 42, true, &["missing".into()], inputs.len()).is_err());
    }

    #[test]
    fn a_second_window_in_the_same_process_is_not_a_relaunch() {
        let mark = |pid: u32, case: &str| json!({ "pid": pid, "case": case });
        let journal = json!({ "pid": 42, "journal": { "files": 3, "bytes": 4096 } });
        let none = json!({ "pid": 42, "journal": { "files": 0, "bytes": 0 } });
        let (journal, none) = (Some(&journal), Some(&none));
        // A new process over the project: the mark names the one before it.
        let ok = relaunched(
            Some(&mark(41, "ailuros_project_round_trip")),
            journal,
            42,
            false,
            &[],
            1,
        )
        .expect("a relaunch");
        assert_eq!(ok["pid"], json!(42));
        assert_eq!(ok["shape"], json!("recovery"));
        assert_eq!(ok["originating_journal"]["files"], json!(3));
        // A new process, but nothing of the case before it to recover from: not a recovery.
        let e = relaunched(Some(&mark(41, "x")), none, 42, false, &[], 0)
            .expect_err("no originating journal");
        assert!(e.contains("no originating journal"), "{e}");
        // The same process, however many windows it opens.
        let e = relaunched(Some(&mark(42, "ailuros_project_reopen")), journal, 42, false, &[], 0)
            .expect_err("a second window");
        assert!(
            e.contains("a second window in the same process is not a relaunch"),
            "{e}"
        );
        // Nothing before it at all: the case was written without the project folder.
        let e = relaunched(None, none, 42, false, &[], 0).expect_err("the first process");
        assert!(e.contains("the first process over the project"), "{e}");
        // A granted place that is not there is named.
        let e = relaunched(
            Some(&mark(41, "x")),
            journal,
            42,
            false,
            &["read /home/run/handoff/Head.ailuros".into()],
            1,
        )
        .expect_err("nothing to open");
        assert!(e.contains("Head.ailuros"), "{e}");
        // A recipient is clean: no mark, and only what it was granted.
        let clean = relaunched(None, none, 42, true, &[], 1).expect("a clean installation");
        assert_eq!(
            (clean["recipient"].clone(), clean["granted"].clone()),
            (json!(true), json!(1))
        );
        assert_eq!(clean["shape"], json!("transfer"));
        // A recipient that finds a journal written before it would be recovering, not receiving.
        let e = relaunched(None, journal, 42, true, &[], 1).expect_err("the sender's journal");
        assert!(e.contains("already holds an originating journal"), "{e}");
        let e = relaunched(Some(&mark(41, "ailuros_commodity")), none, 42, true, &[], 1)
            .expect_err("the sender's leftovers");
        assert!(
            e.contains("ailuros_commodity") && e.contains("not clean"),
            "{e}"
        );
        let e = relaunched(None, none, 42, true, &["read /home/run/x.ailuros".into()], 1)
            .expect_err("given nothing");
        assert!(e.contains("was given nothing to open"), "{e}");
    }

    #[test]
    fn boxes_meet_where_they_overlap() {
        assert_eq!(
            meets([0.0, 0.0, 10.0, 10.0], [5.0, 5.0, 10.0, 10.0]),
            Some([5.0, 5.0, 5.0, 5.0])
        );
        assert_eq!(meets([0.0, 0.0, 10.0, 10.0], [10.0, 0.0, 5.0, 5.0]), None);
    }
}
