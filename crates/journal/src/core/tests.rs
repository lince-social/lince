//! The journal against a disk that crashes, in simulated time.

use std::sync::{Arc, Mutex};

use super::*;
use crate::codec::{Writer, put_entry};
use crate::frame;
use crate::op::{NewWorkspace, SceneOp};
use crate::pid::Pid;
use crate::storage::SnapshotWriter;
use crate::testkit::{MemDisk, MemStorage, Rng, random_batch};

const MS: u64 = 1_000_000;

/// Runs every tick that falls due up to `to`, as the journal thread would, and sometimes lets
/// the snapshot being written finish.
fn advance(core: &mut JournalCore<MemStorage>, job: &mut Option<SnapshotJob>, writer: &mut Box<dyn SnapshotWriter>, from: Nanos, to: Nanos, rng: &mut Rng) {
    while let Some(due) = core.due().filter(|d| *d <= to) {
        let at = due.max(from);
        let tick = core.tick(at, at / MS).expect("tick");
        if let Some(j) = tick.snapshot {
            assert!(job.is_none(), "a second snapshot while one is being written");
            *job = Some(j);
        }
    }
    if let Some(j) = job.take() {
        if rng.chance(0.5) {
            writer.write(j.seq, &j.bytes).expect("write snapshot");
            core.finish_snapshot(j.seq, Ok(()), to).expect("finish");
        } else {
            *job = Some(j);
        }
    }
}

/// A batch that always writes something: a new workspace, applied to `live`.
fn first_batch(live: &mut Scene) -> Batch {
    let pid = Pid(live.workspaces.len() as u128 + 1);
    let op = SceneOp::AddWorkspace(Box::new(NewWorkspace { workspace: crate::model::Workspace::new(pid, "w", 0), settings: vec![] }));
    live.apply(&op).expect("a new workspace applies");
    Batch::one(op)
}

fn config() -> Config {
    Config { autosave: std::time::Duration::from_secs(2), ..Config::default() }
}

/// The main crash-injection test: crashes at random moments, across three lives of the journal
/// per trial, with snapshots written, half-written and pruned. Every recovered scene must be the
/// scene after some prefix of the batches, must include every batch handed over at least 50 ms
/// before the crash, and an ordinary crash must not raise a notice.
#[test]
fn a_crash_loses_at_most_50ms_and_recovers_a_prefix() {
    let mut worst_loss_ms = 0.0f64;
    let (mut crashes, mut torn, mut snapshots_used) = (0, 0, 0);
    for trial in 0..250u64 {
        let mut rng = Rng::new(1_000 + trial);
        let mut disk = MemDisk::default();
        let mut live = Scene::new();
        let mut history: Vec<(Nanos, Scene)> = vec![(0, Scene::new())];
        let mut now: Nanos = 0;
        let mut group = 0;
        for life in 0..3 {
            let storage = MemStorage::new(disk.clone());
            let shared = Arc::clone(&storage.disk);
            let (mut core, recovered) = JournalCore::open(storage, config(), now).expect("open");
            assert_eq!(recovered.scene, live, "trial {trial} life {life}: reopening changed the scene");
            let mut writer = core.storage().snapshot_writer();
            let mut job = None;
            for _ in 0..50 + rng.below(400) {
                let dt = rng.below(40) * MS + rng.below(MS);
                advance(&mut core, &mut job, &mut writer, now, now + dt, &mut rng);
                now += dt;
                group += 1;
                let undo_group = if rng.chance(0.5) { group } else { 0 };
                let batch = random_batch(&mut rng, &mut live, undo_group);
                if batch.ops.is_empty() {
                    continue;
                }
                let (pushed, result) = core.push(now, now / MS, &batch);
                result.expect("append");
                assert!(pushed.rejected.is_empty(), "the shadow refused what the live scene took: {:?}", pushed.rejected);
                assert_eq!(core.scene(), &live);
                history.push((now, live.clone()));
            }
            let crash_at = now + rng.below(80) * MS;
            advance(&mut core, &mut job, &mut writer, now, crash_at, &mut rng);
            now = crash_at;
            let image = shared.lock().expect("disk").clone();
            drop(core);
            disk = image.crash(&mut rng);
            crashes += 1;

            let recovered = recover(&MemStorage::new(disk.clone())).expect("recover");
            assert!(recovered.notices.is_empty(), "trial {trial} life {life}: an ordinary crash raised {:?}", recovered.notices);
            torn += usize::from(recovered.torn_tail);
            snapshots_used += usize::from(recovered.snapshot_seq.is_some());
            let k = history
                .iter()
                .rposition(|(_, s)| *s == recovered.scene)
                .unwrap_or_else(|| panic!("trial {trial} life {life}: the recovered scene is no prefix of what was saved"));
            let required = history.iter().rposition(|(t, _)| *t + 50 * MS <= crash_at).unwrap_or(0);
            assert!(k >= required, "trial {trial} life {life}: a batch older than 50 ms was lost ({k} < {required})");
            if k + 1 < history.len() {
                let lost_from = history[k + 1].0;
                worst_loss_ms = worst_loss_ms.max((crash_at - lost_from) as f64 / MS as f64);
            }
            history.truncate(k + 1);
            recovered.scene_check_ok();
            live = recovered.scene;
        }
    }
    assert!(worst_loss_ms <= 50.0, "lost an edit {worst_loss_ms} ms old");
    assert!(torn > crashes / 10, "the test rarely tore a write ({torn} of {crashes})");
    assert!(snapshots_used > crashes / 4, "recovery rarely started from a snapshot ({snapshots_used} of {crashes})");
}

trait CheckOk {
    fn scene_check_ok(&self);
}

impl CheckOk for Recovered {
    fn scene_check_ok(&self) {
        self.scene.check().expect("recovered scene is consistent");
    }
}

/// Without a crash, a replayed copy equals the live scene, however many snapshots were taken,
/// and old files are pruned.
#[test]
fn replay_equals_the_live_scene() {
    let mut rng = Rng::new(42);
    let storage = MemStorage::new(MemDisk::default());
    let shared = Arc::clone(&storage.disk);
    let (mut core, _) = JournalCore::open(storage, config(), 0).expect("open");
    let mut writer = core.storage().snapshot_writer();
    let mut job = None;
    let mut live = Scene::new();
    let mut now = 0;
    for g in 1..=5_000u64 {
        now += rng.below(20) * MS;
        advance(&mut core, &mut job, &mut writer, now, now, &mut rng);
        let batch = random_batch(&mut rng, &mut live, g);
        core.push(now, 0, &batch).1.expect("append");
    }
    if let Some(j) = job.take() {
        writer.write(j.seq, &j.bytes).expect("write");
        core.finish_snapshot(j.seq, Ok(()), now).expect("finish");
    }
    core.close().expect("close");
    assert!(core.stats().snapshots >= 10, "only {} snapshots", core.stats().snapshots);
    let disk = shared.lock().expect("disk").clone();
    let listing = MemStorage::new(disk.clone()).list().expect("list");
    assert!(listing.snapshots.len() <= 2, "{listing:?}");
    assert!(listing.segments.len() <= 4, "{listing:?}");
    let recovered = recover(&MemStorage::new(disk)).expect("recover");
    assert!(recovered.notices.is_empty(), "{:?}", recovered.notices);
    assert_eq!(recovered.scene, live);
    assert_eq!(core.scene(), &live);
}

/// Damaged bytes anywhere: recovery never panics, always yields a consistent scene, and names
/// what it skipped.
#[test]
fn damage_is_survived_and_reported() {
    let mut reported = 0;
    for trial in 0..150u64 {
        let mut rng = Rng::new(77 + trial);
        let storage = MemStorage::new(MemDisk::default());
        let shared = Arc::clone(&storage.disk);
        let (mut core, _) = JournalCore::open(storage, config(), 0).expect("open");
        let mut writer = core.storage().snapshot_writer();
        let mut job = None;
        let mut live = Scene::new();
        let mut now = 0;
        for g in 1..=300u64 {
            now += rng.below(30) * MS;
            advance(&mut core, &mut job, &mut writer, now, now, &mut rng);
            let batch = random_batch(&mut rng, &mut live, g);
            core.push(now, 0, &batch).1.expect("append");
        }
        core.close().expect("close");
        let mut disk = shared.lock().expect("disk").clone();
        let prefix = if rng.chance(0.5) { "journal-" } else { "snapshot-" };
        for _ in 0..1 + rng.below(3) {
            disk.rot(&mut rng, prefix);
        }
        let recovered = recover(&MemStorage::new(disk)).expect("recover");
        recovered.scene.check().unwrap_or_else(|e| panic!("trial {trial}: {e}"));
        reported += usize::from(!recovered.notices.is_empty());
    }
    assert!(reported > 100, "damage went unreported in {} of 150 trials", 150 - reported);
}

/// The newest snapshot unreadable: recovery takes the one before it and the journal since,
/// and loses nothing.
#[test]
fn an_unreadable_snapshot_falls_back_to_the_previous_one() {
    let mut rng = Rng::new(5);
    let storage = MemStorage::new(MemDisk::default());
    let shared = Arc::clone(&storage.disk);
    let (mut core, _) = JournalCore::open(storage, config(), 0).expect("open");
    let mut writer = core.storage().snapshot_writer();
    let mut live = Scene::new();
    for round in 0..3u64 {
        for g in 0..50 {
            let batch = random_batch(&mut rng, &mut live, round * 100 + g + 1);
            core.push(round * 10 * MS, 0, &batch).1.expect("append");
        }
        let job = core.start_snapshot(round * 10 * MS, 0).expect("snapshot").expect("a job");
        writer.write(job.seq, &job.bytes).expect("write");
        core.finish_snapshot(job.seq, Ok(()), 0).expect("finish");
    }
    for g in 0..20 {
        let batch = random_batch(&mut rng, &mut live, 900 + g);
        core.push(40 * MS, 0, &batch).1.expect("append");
    }
    core.close().expect("close");
    let mut disk = shared.lock().expect("disk").clone();
    let storage = MemStorage::new(disk.clone());
    let newest = *storage.list().expect("list").snapshots.last().expect("snapshots");
    let name = format!("snapshot-{newest:020}.scene");
    {
        let files = disk.names();
        assert!(files.contains(&name));
    }
    // Damage the header of the newest snapshot.
    let mut storage = MemStorage::new(disk.clone());
    let mut bytes = storage.read_snapshot(newest).expect("read");
    bytes[20] ^= 0xFF;
    storage.remove_snapshot(newest).expect("remove");
    storage.snapshot_writer().write(newest, &bytes).expect("write back");
    disk = storage.snapshot_of_disk();
    let recovered = recover(&MemStorage::new(disk)).expect("recover");
    assert_eq!(recovered.scene, live);
    assert!(recovered.snapshot_seq.is_some_and(|s| s < newest));
    assert!(recovered.notices.iter().any(|n| n.contains("unreadable")), "{:?}", recovered.notices);
}

/// A snapshot whose write fails costs nothing: the journal keeps everything and tries again.
#[test]
fn a_failed_snapshot_is_retried_and_loses_nothing() {
    let storage = MemStorage::new(MemDisk::default());
    let shared = Arc::clone(&storage.disk);
    let (mut core, _) = JournalCore::open(storage, config(), 0).expect("open");
    let mut live = Scene::new();
    let batch = first_batch(&mut live);
    core.push(0, 0, &batch).1.expect("append");
    let tick = core.tick(3_000 * MS, 0).expect("tick");
    let job = tick.snapshot.expect("autosave after 2 s");
    assert!(core.finish_snapshot(job.seq, Err(std::io::Error::other("disk full")), 3_000 * MS).is_err());
    assert_eq!(core.due(), Some(3_000 * MS + 2_000 * MS), "retried one autosave interval later");
    let disk = shared.lock().expect("disk").clone();
    assert_eq!(recover(&MemStorage::new(disk)).expect("recover").scene, live);
}

/// A snapshot that takes longer than its deadline is reported once.
#[test]
fn a_slow_snapshot_is_reported_once() {
    let (mut core, _) = JournalCore::open(MemStorage::new(MemDisk::default()), config(), 0).expect("open");
    let mut live = Scene::new();
    core.push(0, 0, &first_batch(&mut live)).1.expect("append");
    let job = core.start_snapshot(0, 0).expect("start").expect("job");
    assert!(!core.tick(4_999 * MS, 0).expect("tick").overrun);
    assert!(core.tick(5_000 * MS, 0).expect("tick").overrun);
    assert!(!core.tick(6_000 * MS, 0).expect("tick").overrun);
    core.finish_snapshot(job.seq, Ok(()), 7_000 * MS).expect("finish");
}

/// Entries of a kind this version does not know are skipped with a notice; the rest applies.
#[test]
fn an_unknown_op_is_skipped_with_a_notice() {
    let mut storage = MemStorage::new(MemDisk::default());
    let w = Pid(5);
    storage.begin_segment(1, &frame::segment_header(1)).expect("segment");
    let mut bytes = Vec::new();
    let add = SceneOp::AddWorkspace(Box::new(NewWorkspace { workspace: crate::model::Workspace::new(w, "w", 0), settings: vec![] }));
    let start = frame::begin(&mut bytes);
    put_entry(&mut Writer { buf: &mut bytes }, 1, 0, 0, true, &add);
    frame::end(&mut bytes, start);
    let start = frame::begin(&mut bytes);
    {
        let mut w = Writer { buf: &mut bytes };
        w.var(2);
        w.var(0);
        w.var(0);
        w.u8(1);
        w.u8(250);
        w.text("from a newer version");
    }
    frame::end(&mut bytes, start);
    let rename = SceneOp::SetWorkspace { pid: w, value: crate::op::WorkspaceValue::Name("renamed".into()) };
    let start = frame::begin(&mut bytes);
    put_entry(&mut Writer { buf: &mut bytes }, 3, 0, 0, true, &rename);
    frame::end(&mut bytes, start);
    storage.append(&bytes).expect("append");
    let recovered = recover(&storage).expect("recover");
    assert_eq!(&*recovered.scene.workspaces[&w].name, "renamed");
    assert_eq!(recovered.notices.len(), 1, "{:?}", recovered.notices);
    assert!(recovered.notices[0].contains("entry 2"));
    assert_eq!(recovered.next_seq, 4);
}

/// Syncs that take long shorten the wait before the next one, so entries stay within 50 ms.
#[test]
fn slow_syncs_shorten_the_commit_delay() {
    struct Slow(MemStorage);
    impl Storage for Slow {
        fn list(&self) -> std::io::Result<crate::storage::Listing> {
            self.0.list()
        }
        fn read_snapshot(&self, seq: u64) -> std::io::Result<Vec<u8>> {
            self.0.read_snapshot(seq)
        }
        fn read_segment(&self, base: u64) -> std::io::Result<Vec<u8>> {
            self.0.read_segment(base)
        }
        fn begin_segment(&mut self, base: u64, header: &[u8]) -> std::io::Result<()> {
            self.0.begin_segment(base, header)
        }
        fn append(&mut self, bytes: &[u8]) -> std::io::Result<()> {
            self.0.append(bytes)
        }
        fn sync(&mut self) -> std::io::Result<()> {
            std::thread::sleep(std::time::Duration::from_millis(25));
            self.0.sync()
        }
        fn remove_segment(&mut self, base: u64) -> std::io::Result<()> {
            self.0.remove_segment(base)
        }
        fn remove_snapshot(&mut self, seq: u64) -> std::io::Result<()> {
            self.0.remove_snapshot(seq)
        }
        fn snapshot_writer(&self) -> Box<dyn SnapshotWriter> {
            self.0.snapshot_writer()
        }
    }
    let (mut core, _) = JournalCore::open(Slow(MemStorage::new(MemDisk::default())), config(), 0).expect("open");
    assert_eq!(core.commit_delay(), std::time::Duration::from_millis(20));
    let mut live = Scene::new();
    core.push(0, 0, &first_batch(&mut live)).1.expect("append");
    core.sync().expect("sync");
    let delay = core.commit_delay();
    assert!(delay <= std::time::Duration::from_millis(13), "{delay:?} after a 25 ms sync");
}

#[test]
fn shared_disk_is_used() {
    // The simulated disk is shared between the storage and the test, as the crash test assumes.
    let storage = MemStorage::new(MemDisk::default());
    let shared: Arc<Mutex<MemDisk>> = Arc::clone(&storage.disk);
    let (_core, _) = JournalCore::open(storage, config(), 0).expect("open");
    assert!(shared.lock().expect("disk").total_bytes() > 0, "the first segment's header is on the shared disk");
}
