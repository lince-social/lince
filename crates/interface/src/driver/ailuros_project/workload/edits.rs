//! Authoring costs on the two Divider revisions. Prepare fixtures before
//! granting access. Time only the reader, guarded edit and verified save.
//! The cache-free oracle runs after each interval.
use super::super::{circuit, example_bytes, sheet};
use crate::driver::verification::file_sha256;
use crate::heap_audit;
use lince_ailuros_package::{
    Limits, PackagePath,
    manifest::Role,
    read::{Archive, Package},
    write::{Member, Snapshot, write_snapshot},
};
use lince_ailuros_project::{
    bench::{self, CONTACTS_PATH, Command, Contacts, JumperDoc, LAYOUT_PATH, LayoutDoc},
    objects::{Discipline, ObjectKey, ObjectRef},
    scene,
    session::{Applied, Edit, Expectation, Session},
};
use lince_scene::{
    Pid,
    doc::{Coordinate, Definition, DefinitionKind, Document, Placement, Pose},
    ids::{DocumentId, ObjectId, OccurrenceId, RevisionId, SlotId},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Cursor,
    path::Path,
    time::Instant,
};

pub(crate) mod boards;

type Measured<T> = Result<T, Box<dyn std::error::Error>>;
const OWNER: &str = "ailuros-edit";
const SHEET: &str = "electronics/divider.kicad_sch";
const BOARD: &str = "electronics/divider.kicad_pcb";

/// These measurements own a Session directly, outside the Castle's
/// Shared::changed hook. Count each successful publication here, including
/// Undo. A preview or rejection must not publish anything.
fn publish(
    session: &mut Session,
    change: impl FnOnce(&mut Session) -> Result<Applied, lince_ailuros_project::Error>,
) -> Measured<Applied> {
    let before = session.generation().0;
    let applied = change(session)?;
    if Some(applied.generation.0) != before.checked_add(1)
        || applied.generation != session.generation()
    {
        return Err(format!(
            "Expected one edit after generation {before}, found {} at generation {}",
            applied.generation.0,
            session.generation().0,
        ).into());
    }
    super::event();
    Ok(applied)
}

/// The direct measurements each make two separate changes, W1 then
/// undo, or J1 then the housing repair. Check the counter independently
/// of the generation checks, without synthesizing events from either.
fn publications(before: Option<(u64, u64)>, after: Option<(u64, u64)>) -> Measured<Option<u64>> {
    match (before, after) {
        (None, None) => Ok(None),
        (Some((start, _)), Some((end, _))) => {
            let delta = end.wrapping_sub(start);
            if delta == 2 {
                Ok(Some(delta))
            } else {
                Err(format!("Expected two session publications, observed {delta}").into())
            }
        }
        _ => Err("Instrumentation changed during a pair of edits".into()),
    }
}

fn board_layout() -> Measured<Vec<u8>> {
    let mut layout = LayoutDoc::strips("divider", 7, "ABCDE", 2_540_000)?;
    for (id, part) in [(1, "W1"), (2, "W2")] {
        layout.define_jumper(
            id,
            JumperDoc {
                part: part.into(),
                bends: Vec::new(),
                rgb: [190, 10, 50],
            },
        )?;
    }
    Ok(layout.write()?)
}

/// Reconstruct the exact member set specified by Divider for the
/// protoboard-only revision. The board and mechanical sources belong to
/// card-2, along with the three board-specific fields on its binding.
fn divider(card: bool) -> Measured<Snapshot> {
    let mut archive = Archive::new(Cursor::new(example_bytes()))?;
    let package = Package::validate(&mut archive, Limits::DEFAULT)?;
    let mut snapshot = Snapshot::from_package(&package, &mut archive)?;
    if snapshot.revision != "card-2" {
        return Err("The measured Divider package must start at card-2".into());
    }
    if !card {
        snapshot.revision = "bench-1".into();
        for name in [BOARD, "mechanical/opening.json", "mechanical/plate.json"] {
            snapshot
                .members
                .remove(&PackagePath::new(name)?)
                .ok_or("Missing card member")?;
        }
        let binding = snapshot
            .members
            .get_mut(&PackagePath::new("assembly/bindings.json")?)
            .ok_or("Missing Divider binding")?;
        let mut fields: BTreeMap<String, Value> = serde_json::from_slice(&binding.bytes)?;
        for key in ["board", "footprint_uuid", "pad_uuids"] {
            fields.remove(key).ok_or("Incomplete Divider binding")?;
        }
        binding.bytes = serde_json::to_vec_pretty(&fields)?;
        binding.bytes.push(b'\n');
    }
    Ok(snapshot)
}

fn slot(index: usize) -> SlotId {
    SlotId(Pid(index as u128 + 10))
}

// The edited copy uses the normal workbench. Each other placement has
// its own contact state but reads the very same sheet and board layout.
fn contacts(index: usize) -> String {
    if index == 0 {
        CONTACTS_PATH.into()
    } else {
        format!("bench/{}/contacts.csv", slot(index))
    }
}

fn populated(snapshot: &Snapshot, copies: usize) -> Measured<Snapshot> {
    let mut result = snapshot.clone();
    let mut document = Document::new();
    document.id = DocumentId(Pid(1));
    document.root = OccurrenceId(Pid(2));
    let definition = RevisionId(Pid(3));
    document.definitions.insert(
        definition,
        Definition {
            part: ObjectId(Pid(4)),
            name: "Divider".into(),
            kind: DefinitionKind::Part,
            source: None,
            requires: Vec::new(),
            local_only: false,
            slots: BTreeMap::new(),
        },
    );
    let baseline = snapshot
        .members
        .get(&PackagePath::new(CONTACTS_PATH)?)
        .ok_or("Missing contacts")?;
    for i in 0..copies {
        let point = [i % 10, i / 10, 0].map(|k| Coordinate::binary(k as f64 * 0.5));
        document
            .placements
            .insert(slot(i), Placement::new(definition, Pose::at(point)));
        if i != 0 {
            result
                .members
                .insert(PackagePath::new(&contacts(i))?, baseline.clone());
        }
    }
    result.members.insert(
        PackagePath::new(scene::PATH)?,
        Member::plain(Role::Source, scene::write(&document)?),
    );
    result.members.insert(
        PackagePath::new(LAYOUT_PATH)?,
        Member::plain(Role::Source, board_layout()?),
    );
    result.revision = format!("{}-isolated-{copies}", snapshot.revision);
    Ok(result)
}

fn select(session: &Session, copies: usize) -> Measured<ObjectRef> {
    let sheet = circuit::sheet(session)?;
    let pin = sheet.terminal("J1.2")?;
    let path = if copies > 0 {
        vec![slot(0)]
    } else {
        Vec::new()
    };
    let reference = ObjectRef::new(
        session.project().clone(),
        path,
        Discipline::Electronics,
        ObjectKey::SheetPin {
            sheet_path: pin.path.clone(),
            symbol: pin.symbol.clone(),
            pin: pin.number.clone(),
        },
    )?;
    session.resolve(&reference)?;
    if sheet::terminal_of(session, &reference)? != *pin {
        return Err("J1.2 does not resolve back to the selected terminal".into());
    }
    Ok(reference)
}

fn move_wire() -> Edit {
    Edit::Batch(vec![
        Edit::Bench(Command::Vacate {
            part: "W1".into(),
            pin: "2".into(),
        }),
        Edit::Bench(Command::Occupy {
            part: "W1".into(),
            pin: "2".into(),
            socket: "E3".into(),
        }),
    ])
}

fn groups(session: &Session, layout: &LayoutDoc, i: usize) -> Measured<Vec<BTreeSet<String>>> {
    let raw = session
        .bytes_of(&contacts(i))
        .ok_or("Missing occurrence contact state")?;
    let mut sets = bench::groups(layout, &Contacts::read(raw)?);
    sets.sort();
    Ok(sets)
}

fn expected(moved: bool) -> Vec<BTreeSet<String>> {
    let set = |s: &str| s.split(' ').map(String::from).collect();
    let mut sets = if moved {
        vec![set("J1.1 R1.1"), set("J1.2 J1.3 R2.1 R2.2"), set("R1.2")]
    } else {
        vec![set("J1.1 R1.1"), set("J1.2 R1.2 R2.1"), set("J1.3 R2.2")]
    };
    sets.sort();
    sets
}

fn verify(
    session: &Session,
    copies: usize,
    baseline: &BTreeMap<ObjectRef, String>,
    changed: &ObjectRef,
    moved: bool,
) -> Measured<()> {
    let (layout, _) = circuit::bench(session)?.ok_or("Missing Divider bench")?;
    for i in 0..copies.max(1) {
        if groups(session, &layout, i)? != expected(moved && i == 0) {
            return Err(format!("Wrong partition on occurrence {}", i + 1).into());
        }
    }
    for (key, digest) in baseline {
        let rebuilt = session
            .reconstruct(key)
            .ok_or("Missing tracked dependency")?;
        if (rebuilt != *digest) != (moved && key == changed) {
            return Err(format!("A full rebuild disagrees at {key}").into());
        }
    }
    Ok(())
}

// Only a separate diagnostic replay runs under strace. Its realtime timestamps
// identify the calling thread's syncs. Elapsed time always uses Instant.
struct WaitStart {
    thread: i32,
    runnable: Option<u64>,
    realtime: u64,
}

impl WaitStart {
    fn runnable() -> Option<u64> {
        std::fs::read_to_string("/proc/thread-self/schedstat")
            .ok()?
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()
    }

    fn realtime() -> u64 {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::Realtime);
        (t.tv_sec as u64) * 1_000_000_000 + t.tv_nsec as u64
    }

    fn start() -> Option<Self> {
        static TRACE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
            std::env::var("LINCE_AUTHORING_WAITS").as_deref() == Ok("1")
        });
        TRACE.then(|| Self {
            thread: rustix::thread::gettid().as_raw_nonzero().get(),
            runnable: Self::runnable(),
            realtime: Self::realtime(),
        })
    }
}

struct Clock(Instant, u64, Option<WaitStart>);

impl Clock {
    fn cpu() -> u64 {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
        (t.tv_sec as u64) * 1_000_000_000 + t.tv_nsec as u64
    }

    fn start() -> Self {
        let waits = WaitStart::start();
        Self(Instant::now(), Self::cpu(), waits)
    }

    fn end(self) -> Value {
        let cpu = Self::cpu() - self.1;
        let wall = self.0.elapsed().as_nanos() as u64;
        let payload = heap_audit::scope_interval(OWNER);
        let mut mark = json!({"elapsed_ns":wall, "cpu_ns":cpu,
            "live_bytes":payload.map(|m| m.0), "peak_bytes":payload.map(|m| m.1)});
        if let Some(start) = self.2 {
            let end = WaitStart::realtime();
            let delay = start.runnable.and_then(|before| WaitStart::runnable()?.checked_sub(before));
            mark["waits"] = json!({
                "tid": start.thread, "start_ns": start.realtime, "end_ns": end,
                "runnable_ns": delay
            });
        }
        mark
    }
}

fn input(session: &Session, i: usize) -> Measured<BTreeMap<String, String>> {
    let mut read = BTreeMap::new();
    for path in [SHEET.to_owned(), LAYOUT_PATH.to_owned(), contacts(i)] {
        let digest = &session
            .sources()
            .get(&path)
            .ok_or("Missing contact input")?
            .digest;
        read.insert(path, digest.clone());
    }
    Ok(read)
}

fn measure(from: &Path, to: &Path, copies: usize) -> Measured<Value> {
    let _ = heap_audit::scope_interval(OWNER);
    let read = Clock::start();
    let (mut session, opened) = heap_audit::scope(OWNER, || -> Measured<_> {
        let mut archive = Archive::open_path(from)?;
        let (session, opened) = Session::open(&mut archive, Limits::DEFAULT)?;
        select(&session, copies)?;
        Ok((session, opened))
    })?;
    let grant_to_selection = read.end();
    let bytes_read = from.metadata()?.len();
    let input_sha = file_sha256(from)?;
    let base = opened
        .base
        .ok_or("The saved divider had no base revision")?;
    if copies > 0 {
        let doc = session.scene();
        if doc.placements.len() != copies
            || doc.definitions.len() != 1
            || (0..copies).any(|i| {
                doc.placements
                    .get(&slot(i))
                    .is_none_or(|p| !doc.definitions.contains_key(&p.definition))
            })
        {
            return Err("The shared divider definition or one of its placements was lost".into());
        }
    }
    session.install_writer(Discipline::Bench, bench::writer);
    // The portable contact table is independent of any particular physical
    // board. Install the stated seven strips when opening the original files.
    if session.bytes_of(LAYOUT_PATH).is_none() {
        session.stage_source(LAYOUT_PATH, board_layout()?, Role::Source)?;
    }
    let mut targets = Vec::new();
    for i in 0..copies.max(1) {
        let read = input(&session, i)?;
        targets.push(session.track_result(&format!("as-wired-{i}"), read)?);
    }
    // The ideal sheet comparison is independent even in the single-copy case.
    session.track_result(
        "as-drawn",
        BTreeMap::from([(SHEET.to_owned(), session.sources()[SHEET].digest.clone())]),
    )?;
    let original = session.read_set();
    if !session.refresh().is_empty() || !circuit::bind(&session)?.divergences.is_empty() {
        return Err("The saved divider disagrees with its contact table".into());
    }
    let baseline = session
        .tracked_results()
        .into_iter()
        .map(|k| {
            let digest = session.reconstruct(k).ok_or("An input query is missing")?;
            Ok((k.clone(), digest))
        })
        .collect::<Measured<BTreeMap<_, _>>>()?;
    let target = targets.first().ok_or("No placement under test")?;
    verify(&session, copies, &baseline, target, false)?;
    let generation = session.generation().0;
    let _ = session.take_stats();
    let _ = heap_audit::scope_interval(OWNER);
    let counts = super::counts();
    let started = Clock::start();
    let (change, stale, finding) = heap_audit::scope(OWNER, || -> Measured<_> {
        let preview = session.preview(&move_wire())?;
        let applied = publish(&mut session, |s| s.apply(preview))?;
        let stale = session.refresh();
        Ok((applied, stale, circuit::bind(&session)?))
    })?;
    let change_to_finding = started.end();
    let stats = session.take_stats();
    let jobs = super::counts()
        .zip(counts)
        .map(|(end, start)| end.1.wrapping_sub(start.1));
    if change.generation.0 != generation + 1
        || change.stale != [target.clone()]
        || stale != [target.clone()]
        || stats.ran != 1
        || jobs.is_some_and(|n| n > 0)
        || finding.divergences.is_empty()
    {
        return Err(format!("W1 must invalidate only its own comparison: {} publications, {} evaluations, {} stale, {} findings, {jobs:?} jobs",
            change.generation.0 - generation, stats.ran, stale.len(), finding.divergences.len()).into());
    }
    verify(&session, copies, &baseline, target, true)?;
    let _ = heap_audit::scope_interval(OWNER);
    let started = Clock::start();
    let undo = heap_audit::scope(OWNER, || publish(&mut session, Session::undo))?;
    let undo_time = started.end();
    let events = publications(counts, super::counts())?;
    if undo.generation.0 != generation + 2
        || undo.changed != change.changed
        || session.read_set() != original
        || !session.refresh().is_empty()
        || !circuit::bind(&session)?.divergences.is_empty()
    {
        return Err("Undo did not restore the saved terminal graph and every source".into());
    }
    verify(&session, copies, &baseline, target, false)?;
    let _ = heap_audit::scope_interval(OWNER);
    let started = Clock::start();
    let saved = heap_audit::scope(OWNER, || -> Measured<_> {
        let saved = session.save_revision(to, Expectation::absent())?;
        let receipt = saved.receipt().ok_or("No save receipt")?;
        if receipt.sha256 != file_sha256(to)? || receipt.project != session.project().0 {
            return Err("The archive disagrees with its receipt".into());
        }
        Ok(saved)
    })?;
    let save_to_receipt = started.end();
    let bytes_written = to.metadata()?.len();
    let receipt = saved.receipt().ok_or("Missing saved receipt")?;
    let (again, head) = Session::open(&mut Archive::open_path(to)?, Limits::DEFAULT)?;
    if head.base.as_ref().is_none_or(|r| r.0 != receipt.revision)
        || again.scene().placements.len() != copies
        || !circuit::bind(&again)?.divergences.is_empty()
    {
        return Err("The verified output could not reproduce this divider".into());
    }
    select(&again, copies)?;
    Ok(json!({
        "revision":base.0, "input_sha256":input_sha, "isolated_occurrences":copies,
        "bytes_read":bytes_read, "bytes_written":bytes_written, "receipt_sha256":receipt.sha256,
        "grant_to_selection":grant_to_selection, "change_to_finding":change_to_finding,
        "undo":undo_time, "save_to_receipt":save_to_receipt, "jobs":jobs,
        "events":events, "published_edits":change.generation.0-generation, "recomputed":stats.ran,
        "hits":stats.hits, "reused":stats.reused, "recalled":stats.recalled,
        "checked_against_rebuild":baseline.len(), "findings":finding.divergences.len(),
    }))
}

pub(crate) fn projects() -> Result<Value, String> {
    compare().map_err(|e| format!("Divider open and edit: {e}"))
}

fn compare() -> Measured<Value> {
    let scratch = tempfile::tempdir()?;
    let mut samples = Vec::new();
    for card in [false, true] {
        let original = divider(card)?;
        for n in [0, 1, 10, 100] {
            let snapshot = if n == 0 {
                original.clone()
            } else {
                populated(&original, n)?
            };
            let from = scratch
                .path()
                .join(format!("{}.ailuros", snapshot.revision));
            let to = scratch
                .path()
                .join(format!("{}.saved.ailuros", snapshot.revision));
            if n == 0 && card {
                std::fs::write(&from, example_bytes())?;
            } else {
                write_snapshot(&snapshot, &from, &Expectation::absent(), Limits::DEFAULT)?;
            }
            let row = measure(&from, &to, n).map_err(|e| format!("{}: {e}", snapshot.revision))?;
            samples.push(row);
        }
    }
    Ok(json!({"selection":"J1.2", "change":"W1.2 C6 to E3", "samples":samples}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::Seed;

    #[test]
    fn a_direct_session_counts_only_published_edits_and_rejects_counter_gaps() {
        let home = tempfile::tempdir().unwrap();
        let (mut s, _) = Session::new_project_in(home.path(), "Contacts", Seed::Protoboard).unwrap();
        let original = s.read_set();
        let before = s.generation().0;
        let edit = Edit::Source {
            path: CONTACTS_PATH.to_owned(),
            bytes: b"part,pin,socket\nR1,1,A1\n".to_vec(),
        };
        let preview = s.preview(&edit).unwrap();
        assert_eq!(s.generation().0, before);
        let change = publish(&mut s, |s| s.apply(preview)).unwrap();
        assert_eq!(change.generation.0, before + 1);
        assert!(s.preview(&edit).is_err());
        assert_eq!(s.generation().0, before + 1);
        let undo = publish(&mut s, Session::undo).unwrap();
        assert_eq!(undo.generation.0, before + 2);
        assert_eq!(s.read_set(), original);
        assert!(publish(&mut s, Session::undo).is_err());
        assert_eq!(s.generation().0, before + 2);

        let sample = |n| Some((n, 0));
        assert_eq!(publications(sample(17), sample(19)).unwrap(), Some(2));
        assert_eq!(publications(sample(u64::MAX), sample(1)).unwrap(), Some(2));
        assert_eq!(publications(None, None).unwrap(), None);
        for end in [None, sample(17), sample(18), sample(20)] {
            assert!(publications(sample(17), end).is_err());
        }
        assert!(publications(None, sample(2)).is_err());
    }
}
