use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::codec::{Writer, put_entry};
use crate::frame;
use crate::storage::SnapshotWriter;
use crate::testkit::{MemDisk, MemStorage, Rng, random_batch};
use lince_scene::op::{NewWorkspace, SceneOp};
use lince_scene::pid::Pid;

const MS: u64 = 1_000_000;

struct Sim {
    core: JournalCore<MemStorage>,
    disk: Arc<Mutex<MemDisk>>,
    writer: Box<dyn SnapshotWriter>,
    syncs: VecDeque<(Nanos, Nanos, SyncTask)>,
    snapshot: Option<SnapshotJob>,
    now: Nanos,
    max_sync_ms: u64,
}

impl Sim {
    fn open(disk: MemDisk, config: Config, now: Nanos, max_sync_ms: u64) -> (Sim, Recovered) {
        let storage = MemStorage::new(disk);
        let shared = Arc::clone(&storage.disk);
        let (core, recovered) = JournalCore::open(storage, config, now).expect("open");
        let writer = core.storage().snapshot_writer();
        (
            Sim {
                core,
                disk: shared,
                writer,
                syncs: VecDeque::new(),
                snapshot: None,
                now,
                max_sync_ms,
            },
            recovered,
        )
    }

    fn take(&mut self, tick: Tick, at: Nanos, rng: &mut Rng) {
        for task in tick.syncs {
            let ends = self
                .syncs
                .back()
                .map_or(0, |(e, _, _)| *e)
                .max(at + rng.below(self.max_sync_ms.max(1)) * MS);
            self.syncs.push_back((ends, at, task));
        }
        if let Some(job) = tick.snapshot {
            assert!(
                self.snapshot.is_none(),
                "a second snapshot while one is being written"
            );
            self.snapshot = Some(job);
        }
    }

    fn advance(&mut self, to: Nanos, rng: &mut Rng) {
        loop {
            let due = self.core.due();
            let sync = self.syncs.front().map(|(e, _, _)| *e);
            let Some(next) = [due, sync].into_iter().flatten().min().filter(|t| *t <= to) else {
                break;
            };
            let at = next.max(self.now);
            self.now = at;
            if sync == Some(next) {
                let (ends, started, task) = self.syncs.pop_front().expect("sync");
                let result = task.run.run();
                self.core
                    .finish_sync(task.id, result, Duration::from_nanos(ends - started), at)
                    .expect("sync ends");
            } else {
                let tick = self.core.tick(at, at / MS).expect("tick");
                self.take(tick, at, rng);
            }
        }
        self.now = self.now.max(to);
        if let Some(job) = self.snapshot.take() {
            if rng.chance(0.5) {
                self.finish(job);
            } else {
                self.snapshot = Some(job);
            }
        }
    }

    fn settle(&mut self, rng: &mut Rng) {
        while !self.syncs.is_empty()
            || self.snapshot.is_some()
            || self.core.due().is_some_and(|d| d <= self.now + 100 * MS)
        {
            let to = self.now + 10 * MS;
            self.advance(to, rng);
            if let Some(job) = self.snapshot.take() {
                self.finish(job);
            }
        }
        let now = self.now;
        self.core.sync_now(&|| now).expect("sync");
    }

    fn finish(&mut self, job: SnapshotJob) {
        self.writer
            .write(job.seq, &job.encode())
            .expect("write snapshot");
        let cleanup = self
            .core
            .finish_snapshot(job.seq, Ok(()), self.now)
            .expect("finish");
        self.writer
            .remove(&cleanup.snapshots, &cleanup.segments)
            .expect("remove");
    }

    fn image(&self) -> MemDisk {
        self.disk.lock().expect("disk").clone()
    }
}

fn first_batch(live: &mut Scene) -> Batch {
    let pid = Pid(live.workspaces.len() as u128 + 1);
    let op = SceneOp::AddWorkspace(Box::new(NewWorkspace {
        workspace: lince_scene::model::Workspace::new(pid, "w", 0),
        settings: vec![],
    }));
    live.apply(&op).expect("a new workspace applies");
    Batch::one(op)
}

fn config() -> Config {
    Config {
        autosave: Duration::from_secs(2),
        ..Config::default()
    }
}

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
            let (mut sim, recovered) = Sim::open(disk.clone(), config(), now, 20);
            assert_eq!(
                recovered.scene, live,
                "trial {trial} life {life}: reopening changed the scene"
            );
            for _ in 0..50 + rng.below(400) {
                let dt = rng.below(40) * MS + rng.below(MS);
                sim.advance(now + dt, &mut rng);
                now += dt;
                group += 1;
                let undo_group = if rng.chance(0.5) { group } else { 0 };
                let batch = random_batch(&mut rng, &mut live, undo_group);
                if batch.ops.is_empty() {
                    continue;
                }
                let (pushed, result) = sim.core.push(now, now / MS, &batch);
                result.expect("append");
                assert!(
                    pushed.rejected.is_empty(),
                    "the shadow refused what the live scene took: {:?}",
                    pushed.rejected
                );
                assert_eq!(sim.core.scene(), &live);
                history.push((now, live.clone()));
            }
            let crash_at = now + rng.below(80) * MS;
            sim.advance(crash_at, &mut rng);
            now = crash_at;
            let image = sim.image();
            drop(sim);
            let after_kill = recover(&MemStorage::new(image.process_crash())).expect("recover");
            assert_eq!(
                &after_kill.scene,
                &history.last().expect("history").1,
                "trial {trial} life {life}: a process crash lost a batch"
            );
            disk = image.crash(&mut rng);
            crashes += 1;
            let recovered = recover(&MemStorage::new(disk.clone())).expect("recover");
            assert!(
                recovered.notices.is_empty(),
                "trial {trial} life {life}: an ordinary crash raised {:?}",
                recovered.notices
            );
            torn += usize::from(recovered.torn_tail);
            snapshots_used += usize::from(recovered.snapshot_seq.is_some());
            let k = history
                .iter()
                .rposition(|(_, s)| *s == recovered.scene)
                .unwrap_or_else(|| panic!("trial {trial} life {life}: the recovered scene is no prefix of what was saved"));
            let required = history
                .iter()
                .rposition(|(t, _)| *t + 50 * MS <= crash_at)
                .unwrap_or(0);
            assert!(
                k >= required,
                "trial {trial} life {life}: a batch older than 50 ms was lost ({k} < {required})"
            );
            if k + 1 < history.len() {
                let lost_from = history[k + 1].0;
                worst_loss_ms = worst_loss_ms.max((crash_at - lost_from) as f64 / MS as f64);
            }
            history.truncate(k + 1);
            recovered
                .scene
                .check()
                .expect("recovered scene is consistent");
            live = recovered.scene;
        }
    }
    assert!(worst_loss_ms <= 50.0, "lost an edit {worst_loss_ms} ms old");
    assert!(
        torn > crashes / 10,
        "the test rarely tore a write ({torn} of {crashes})"
    );
    assert!(
        snapshots_used > crashes / 4,
        "recovery rarely started from a snapshot ({snapshots_used} of {crashes})"
    );
}

#[test]
fn replay_equals_the_live_scene() {
    let mut rng = Rng::new(42);
    let (mut sim, _) = Sim::open(MemDisk::default(), config(), 0, 5);
    let mut live = Scene::new();
    let mut now = 0;
    for g in 1..=5_000u64 {
        now += rng.below(20) * MS;
        sim.advance(now, &mut rng);
        let batch = random_batch(&mut rng, &mut live, g);
        sim.core.push(now, 0, &batch).1.expect("append");
    }
    sim.settle(&mut rng);
    assert!(
        sim.core.stats().snapshots >= 10,
        "only {} snapshots",
        sim.core.stats().snapshots
    );
    let disk = sim.image();
    let listing = MemStorage::new(disk.clone()).list().expect("list");
    assert!(listing.snapshots.len() <= 2, "{listing:?}");
    assert!(listing.segments.len() <= 4, "{listing:?}");
    let recovered = recover(&MemStorage::new(disk)).expect("recover");
    assert!(recovered.notices.is_empty(), "{:?}", recovered.notices);
    assert_eq!(recovered.scene, live);
    assert_eq!(sim.core.scene(), &live);
}

#[test]
fn damage_is_survived_and_reported() {
    let mut reported = 0;
    for trial in 0..150u64 {
        let mut rng = Rng::new(77 + trial);
        let (mut sim, _) = Sim::open(MemDisk::default(), config(), 0, 5);
        let mut live = Scene::new();
        let mut now = 0;
        for g in 1..=300u64 {
            now += rng.below(30) * MS;
            sim.advance(now, &mut rng);
            let batch = random_batch(&mut rng, &mut live, g);
            sim.core.push(now, 0, &batch).1.expect("append");
        }
        sim.settle(&mut rng);
        let mut disk = sim.image();
        let prefix = if rng.chance(0.5) {
            "journal-"
        } else {
            "snapshot-"
        };
        for _ in 0..1 + rng.below(3) {
            disk.rot(&mut rng, prefix);
        }
        let recovered = recover(&MemStorage::new(disk)).expect("recover");
        recovered
            .scene
            .check()
            .unwrap_or_else(|e| panic!("trial {trial}: {e}"));
        reported += usize::from(!recovered.notices.is_empty());
    }
    assert!(
        reported > 100,
        "damage went unreported in {} of 150 trials",
        150 - reported
    );
}

#[test]
fn an_unreadable_snapshot_falls_back_to_the_previous_one() {
    let mut rng = Rng::new(5);
    let (mut sim, _) = Sim::open(MemDisk::default(), config(), 0, 1);
    let mut live = Scene::new();
    for round in 0..3u64 {
        for g in 0..50 {
            let batch = random_batch(&mut rng, &mut live, round * 100 + g + 1);
            sim.core.push(round * 10 * MS, 0, &batch).1.expect("append");
        }
        let (sync, job) = sim
            .core
            .start_snapshot(round * 10 * MS, 0)
            .expect("snapshot");
        if let Some(task) = sync {
            let result = task.run.run();
            sim.core
                .finish_sync(task.id, result, Duration::ZERO, round * 10 * MS)
                .expect("sync");
        }
        sim.finish(job.expect("a job"));
    }
    for g in 0..20 {
        let batch = random_batch(&mut rng, &mut live, 900 + g);
        sim.core.push(40 * MS, 0, &batch).1.expect("append");
    }
    sim.core.sync_now(&|| 40 * MS).expect("sync");
    let disk = sim.image();
    let mut storage = MemStorage::new(disk);
    let newest = *storage
        .list()
        .expect("list")
        .snapshots
        .last()
        .expect("snapshots");
    let mut bytes = storage.read_snapshot(newest).expect("read");
    bytes[20] ^= 0xFF;
    storage.remove_snapshot(newest).expect("remove");
    storage
        .snapshot_writer()
        .write(newest, &bytes)
        .expect("write back");
    let recovered = recover(&MemStorage::new(storage.snapshot_of_disk())).expect("recover");
    assert_eq!(recovered.scene, live);
    assert!(recovered.snapshot_seq.is_some_and(|s| s < newest));
    assert!(
        recovered.notices.iter().any(|n| n.contains("unreadable")),
        "{:?}",
        recovered.notices
    );
}

#[test]
fn failed_segment_rotation_keeps_the_old_segment_due_for_sync() {
    use crate::storage::DirStorage;

    for autosave in [false, true] {
        let dir = tempfile::tempdir().expect("scratch directory");
        let storage = DirStorage::open(dir.path()).expect("storage");
        let (mut core, _) = JournalCore::open(storage, config(), 0).expect("open");
        let mut live = Scene::new();
        core.push(0, 0, &first_batch(&mut live)).1.expect("append");
        let previous = if autosave {
            None
        } else {
            let task = core.begin_sync().expect("sync").expect("first append");
            core.push(MS, 1, &first_batch(&mut live)).1.expect("append");
            Some(task)
        };
        let blocked = dir
            .path()
            .join(format!("journal-{:020}.log", core.next_seq()));
        std::fs::create_dir(&blocked).expect("block creation of the next segment");
        let at = if autosave { 2_000 * MS } else { 2 * MS };
        if autosave {
            assert!(core.tick(at, 0).is_err());
        } else {
            assert!(core.start_snapshot(at, 0).is_err());
        }
        assert!(!core.snapshot_pending());
        assert_eq!(
            core.last_sync_in_flight(),
            previous.as_ref().map(|task| task.id)
        );
        if let Some(task) = previous {
            core.finish_sync(task.id, task.run.run(), Duration::from_millis(2), at)
                .expect("previous sync");
        }
        assert!(!core.is_synced());
        let retry = at + ns(RETRY);
        assert_eq!(core.due(), Some(retry));
        assert!(core.begin_due_sync(retry - 1).expect("backoff").is_none());
        let task = core
            .begin_due_sync(retry)
            .expect("retry")
            .expect("old segment");
        core.finish_sync(task.id, task.run.run(), Duration::ZERO, retry)
            .expect("old segment durable");
        assert!(core.is_synced());
        std::fs::remove_dir(&blocked).expect("unblock rotation");
        let (sync, job) = core.start_snapshot(retry, 0).expect("retry rotation");
        assert!(sync.is_none());
        assert!(job.is_some());
        assert_eq!(
            recover(core.storage())
                .expect("recover original segment")
                .scene,
            live
        );
    }
}

#[test]
fn blocked_snapshot_rotation_does_not_delay_new_edits_to_the_open_segment() {
    let dir = tempfile::tempdir().unwrap();
    let storage = crate::storage::DirStorage::open(dir.path()).unwrap();
    let (mut core, _) = JournalCore::open(storage, config(), 0).unwrap();
    let mut scene = Scene::new();
    core.push(0, 0, &first_batch(&mut scene)).1.unwrap();
    core.sync_now(&|| 1).unwrap();
    let blocked = dir
        .path()
        .join(format!("journal-{:020}.log", core.next_seq()));
    std::fs::create_dir(&blocked).unwrap();
    let at = 2_000 * MS;
    assert!(core.tick(at, 0).is_err());
    assert!(core.is_synced());
    assert_eq!(core.due(), Some(at + ns(RETRY)));
    std::fs::remove_dir(&blocked).unwrap();
    core.push(at + MS, 0, &first_batch(&mut scene)).1.unwrap();
    assert_eq!(core.due(), Some(at + 21 * MS));
    core.sync_now(&|| at + 21 * MS).unwrap();
    assert_eq!(recover(core.storage()).unwrap().scene, scene);
}

#[test]
fn a_failed_snapshot_is_retried_and_loses_nothing() {
    let mut rng = Rng::new(9);
    let (mut sim, _) = Sim::open(MemDisk::default(), config(), 0, 1);
    let mut live = Scene::new();
    sim.core
        .push(0, 0, &first_batch(&mut live))
        .1
        .expect("append");
    sim.advance(1_000 * MS, &mut rng);
    let tick = sim.core.tick(3_000 * MS, 0).expect("tick");
    let job = tick.snapshot.expect("autosave after 2 s");
    assert!(
        sim.core
            .finish_snapshot(job.seq, Err(std::io::Error::other("disk full")), 3_000 * MS)
            .is_err()
    );
    assert_eq!(
        sim.core.due(),
        Some(3_000 * MS + 2_000 * MS),
        "retried one autosave interval later"
    );
    assert_eq!(
        recover(&MemStorage::new(sim.image()))
            .expect("recover")
            .scene,
        live
    );
}

#[test]
fn a_slow_snapshot_is_reported_once() {
    let (mut sim, _) = Sim::open(MemDisk::default(), config(), 0, 1);
    let mut live = Scene::new();
    sim.core
        .push(0, 0, &first_batch(&mut live))
        .1
        .expect("append");
    let (_, job) = sim.core.start_snapshot(0, 0).expect("start");
    let job = job.expect("job");
    assert!(!sim.core.tick(4_999 * MS, 0).expect("tick").overrun);
    assert!(sim.core.tick(5_000 * MS, 0).expect("tick").overrun);
    assert!(!sim.core.tick(6_000 * MS, 0).expect("tick").overrun);
    sim.now = 7_000 * MS;
    sim.finish(job);
}

#[test]
fn appends_go_on_while_a_sync_runs() {
    let (mut sim, _) = Sim::open(MemDisk::default(), config(), 0, 1);
    let mut live = Scene::new();
    sim.core
        .push(0, 0, &first_batch(&mut live))
        .1
        .expect("append");
    let tick = sim.core.tick(20 * MS, 0).expect("tick");
    assert_eq!(tick.syncs.len(), 1);
    let before = sim.image().total_bytes();
    sim.core
        .push(25 * MS, 0, &first_batch(&mut live))
        .1
        .expect("append");
    assert!(
        sim.image().total_bytes() > before,
        "written while the sync is in flight"
    );
    assert!(
        sim.core.due().is_none_or(|d| d >= 1_000 * MS),
        "no second sync while one is in flight"
    );
    let task = tick.syncs.into_iter().next().expect("task");
    let result = task.run.run();
    sim.core
        .finish_sync(task.id, result, Duration::from_millis(30), 50 * MS)
        .expect("ends");
    assert!(
        sim.core.due().is_some_and(|d| d <= 50 * MS),
        "the next sync is due at once: its entry is 25 ms old"
    );
}

#[test]
fn handing_off_a_due_sync_preserves_the_age_of_the_rest_of_the_drain() {
    let (mut sim, _) = Sim::open(MemDisk::default(), config(), 0, 1);
    let mut live = Scene::new();
    let drain = 4 * MS;
    sim.core
        .push(drain, 0, &first_batch(&mut live))
        .1
        .expect("first");
    let first = sim.core.begin_due_sync(25 * MS).unwrap().unwrap();
    sim.core
        .push(drain, 0, &first_batch(&mut live))
        .1
        .expect("second");
    sim.core
        .finish_sync(first.id, first.run.run(), Duration::from_millis(3), 28 * MS)
        .expect("sync");
    assert!(sim.core.begin_due_sync(28 * MS).unwrap().is_some());
}

#[test]
fn a_batch_waiting_for_a_slow_sync_is_handed_off_as_soon_as_it_ends() {
    let (mut sim, _) = Sim::open(MemDisk::default(), config(), 0, 1);
    let mut live = Scene::new();
    sim.core
        .push(0, 0, &first_batch(&mut live))
        .1
        .expect("append");
    assert!(sim.core.begin_due_sync(19 * MS).expect("early").is_none());
    let first = sim
        .core
        .begin_due_sync(20 * MS)
        .expect("due")
        .expect("first");
    sim.core
        .push(25 * MS, 0, &first_batch(&mut live))
        .1
        .expect("append");
    assert!(sim.core.begin_due_sync(50 * MS).expect("busy").is_none());
    sim.core
        .finish_sync(
            first.id,
            first.run.run(),
            Duration::from_millis(140),
            160 * MS,
        )
        .expect("ends");
    let second = sim
        .core
        .begin_due_sync(160 * MS)
        .expect("due")
        .expect("second");
    #[cfg(feature = "measure")]
    sim.core.note_sync_sent(second.id, 161 * MS);
    sim.core
        .finish_sync(
            second.id,
            second.run.run(),
            Duration::from_millis(45),
            210 * MS,
        )
        .expect("ends");
    assert!(sim.core.is_synced());
    assert!(sim.core.begin_due_sync(211 * MS).expect("clean").is_none());
    #[cfg(feature = "measure")]
    {
        let stats = sim.core.stats();
        assert_eq!(stats.sync_ns_max, 140 * MS);
        assert_eq!(stats.durable_ns_max, 185 * MS);
        let worst = &stats.worst_durability;
        assert_eq!(worst.id, second.id);
        assert_eq!(worst.before_send, 136 * MS);
        assert_eq!(worst.queued, 4 * MS);
        assert_eq!(worst.sync, 45 * MS);
        assert_eq!(worst.previous_overlap, 135 * MS);
    }
}

#[test]
fn an_unknown_op_is_skipped_with_a_notice() {
    let mut storage = MemStorage::new(MemDisk::default());
    let w = Pid(5);
    storage
        .begin_segment(1, &frame::segment_header(1))
        .expect("segment");
    let mut bytes = Vec::new();
    let add = SceneOp::AddWorkspace(Box::new(NewWorkspace {
        workspace: lince_scene::model::Workspace::new(w, "w", 0),
        settings: vec![],
    }));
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
    let rename = SceneOp::SetWorkspace {
        pid: w,
        value: lince_scene::op::WorkspaceValue::Name("renamed".into()),
    };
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

#[test]
fn slow_syncs_shorten_the_commit_delay() {
    let (mut sim, _) = Sim::open(MemDisk::default(), config(), 0, 1);
    assert_eq!(sim.core.commit_delay(), Duration::from_millis(20));
    let mut live = Scene::new();
    sim.core
        .push(0, 0, &first_batch(&mut live))
        .1
        .expect("append");
    let task = sim.core.begin_sync().expect("sync").expect("task");
    let result = task.run.run();
    sim.core
        .finish_sync(task.id, result, Duration::from_millis(25), 25 * MS)
        .expect("ends");
    let delay = sim.core.commit_delay();
    assert!(
        delay <= Duration::from_millis(13),
        "{delay:?} after a 25 ms sync"
    );
}

#[test]
fn shared_disk_is_used() {
    let (sim, _) = Sim::open(MemDisk::default(), config(), 0, 1);
    assert!(
        sim.image().total_bytes() > 0,
        "the first segment's header is on the shared disk"
    );
}
