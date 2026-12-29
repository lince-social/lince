use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

use super::*;
use crate::recover::recover;
use crate::storage::DirStorage;
use crate::testkit::{MemDisk, MemStorage, Rng, random_batch};
use lince_scene::model::{Scene, Value};
use lince_scene::op::{SceneOp, WorkspaceValue};
use lince_scene::pid::Pid;

fn recover_dir(dir: &Path) -> Recovered {
    let storage = DirStorage::open(dir).expect("open directory");
    recover(&storage).expect("recover")
}

fn quick() -> Options {
    Options {
        config: Config {
            autosave: Duration::from_millis(150),
            ..Config::default()
        },
        queue: 256,
        senders: 2,
    }
}

#[test]
fn the_thread_saves_what_it_is_given() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (journal, recovered, mut senders) = Journal::open(dir.path(), quick()).expect("open");
    assert_eq!(recovered.scene, Scene::new());
    let mut rng = Rng::new(1);
    let mut live = Scene::new();
    for g in 1..=3_000u64 {
        let batch = random_batch(&mut rng, &mut live, g);
        senders[0].push(batch);
        if g % 500 == 0 {
            std::thread::sleep(Duration::from_millis(60));
        }
    }
    while !senders[0].pump() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let stats = journal.close();
    assert!(stats.entries > 3_000, "{stats:?}");
    assert!(stats.snapshots >= 1, "{stats:?}");
    let recovered = recover_dir(dir.path());
    assert!(recovered.notices.is_empty(), "{:?}", recovered.notices);
    assert_eq!(recovered.scene, live);
    let (journal, recovered, mut senders) = Journal::open(dir.path(), quick()).expect("reopen");
    assert_eq!(recovered.scene, live);
    for g in 1..=200u64 {
        senders[1].push(random_batch(&mut rng, &mut live, g));
    }
    drop(senders);
    journal.close();
    assert_eq!(recover_dir(dir.path()).scene, live);
}

fn journal_with_edit() -> JournalCore<MemStorage> {
    let storage = MemStorage::new(MemDisk::default());
    let (mut core, _) = JournalCore::open(storage, Config::default(), 0).expect("open");
    let batch = Batch::one(SceneOp::Setting {
        pid: Pid(1),
        key: "k".into(),
        value: Some(Value::Int(1)),
    });
    core.push(0, 0, &batch).1.expect("append");
    core
}

fn failed_sync_at_shutdown() -> (Shared, Stats) {
    let mut core = journal_with_edit();
    let task = core.begin_sync().expect("prepare").expect("pending sync");
    let (tx, rx) = mpsc::channel();
    tx.send(Synced {
        id: task.id,
        result: Err(io::Error::other("last sync failed")),
        took: Duration::from_nanos(1),
        ended: 1,
    })
    .expect("completion");
    drop(tx);

    let shared = Shared::default();
    let (mut events, mut received) = rtrb::RingBuffer::new(1);
    drain_syncs(&mut core, rx, &|| 2, &shared, &mut events);
    assert!(core.is_synced());
    assert_eq!(core.stats().syncs, 1);
    let disk = core.storage().snapshot_of_disk();
    assert_eq!(disk.durable_bytes(), disk.total_bytes());
    assert!(matches!(
        received.pop(),
        Ok(Event::SaveFailed(message)) if message == "last sync failed"
    ));
    (shared, core.stats().clone())
}

#[test]
fn shutdown_reports_a_failed_sync_even_when_the_retry_succeeds() {
    let (shared, _) = failed_sync_at_shutdown();
    assert!(shared.failed.load(Ordering::Acquire));
}

#[cfg(target_os = "linux")]
#[test]
fn emfile_recovers_on_all_lanes_without_reopening() {
    const CHILD: &str = "LINCE_TEST_JOURNAL_EMFILE";
    if std::env::var_os(CHILD).is_none() {
        let status = Command::new("sh")
            .args(["-c", r#"ulimit -n 64 && exec "$@""#, "journal-test"])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "service::tests::emfile_recovers_on_all_lanes_without_reopening",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("scene");
    let (journal, _, mut senders) = Journal::open(&dir, Options::default()).unwrap();
    let timeout = Duration::from_secs(5);
    senders[0].flush_blocking(timeout).unwrap();
    let mut files = Vec::new();
    loop {
        assert!(files.len() < 64);
        match std::fs::File::open("/dev/null") {
            Ok(file) => files.push(file),
            Err(e) if e.raw_os_error() == Some(24) => break,
            Err(e) => panic!("{e}"),
        }
    }
    senders[0].push(canvas_with_card(Pid(100)));
    assert_eq!(
        senders[0].flush_blocking(timeout),
        Err(FlushError::SaveFailed)
    );
    let (first, _) = senders[1].read_version().recv_timeout(timeout).unwrap();
    assert!(senders[1].save_failed());
    assert!(!senders[1].durable(first));
    senders[0].push(moved(Pid(100), 55., 1));
    let (version, live) = senders[0].read_version().recv_timeout(timeout).unwrap();
    assert!(version > first);
    drop(files);
    let deadline = Instant::now() + timeout;
    while !senders[1].durable(version) {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!journal.has_failed());
    senders[1].flush_blocking(timeout).unwrap();
    drop(senders);
    journal.close_for_exchange().unwrap();
    assert_eq!(recover_dir(&dir).scene, live);
}

#[test]
fn syncing_a_new_segment_cannot_clear_a_failed_older_segment() {
    let mut core = journal_with_edit();
    let shared = Shared::default();
    let (mut events, _) = rtrb::RingBuffer::new(2);
    let (sync, job) = core.start_snapshot(1, 0).unwrap();
    let error = core
        .finish_sync(
            sync.unwrap().id,
            Err(io::Error::from_raw_os_error(24)),
            Duration::ZERO,
            2,
        )
        .unwrap_err();
    shared.fail(&mut events, &error);
    let job = job.unwrap();
    core.finish_snapshot(job.seq, Err(io::Error::other("offline")), 3)
        .unwrap_err();
    core.push(4, 0, &canvas_with_card(Pid(100))).1.unwrap();
    core.sync_now(&|| 5).unwrap();
    shared.confirm(&core);
    assert!(shared.failed.load(Ordering::Acquire));
    let (_, job) = core.start_snapshot(6, 0).unwrap();
    let job = job.unwrap();
    let result = core
        .storage()
        .snapshot_writer()
        .write(job.seq, &job.encode());
    core.finish_snapshot(job.seq, result, 7).unwrap();
    shared.confirm(&core);
    assert!(!shared.failed.load(Ordering::Acquire));
    assert_eq!(shared.durable.load(Ordering::Acquire), core.version());
    assert_eq!(recover(core.storage()).unwrap().scene, *core.scene());
}

#[cfg(feature = "measure")]
#[test]
#[should_panic(expected = "journal I/O failed")]
fn a_failed_shutdown_sync_invalidates_the_durability_measurement() {
    let (shared, stats) = failed_sync_at_shutdown();
    assert_durability(&shared, &stats, Config::default().durable_within);
}

#[test]
fn shutdown_reports_both_cleanup_and_snapshot_failures() {
    let mut core = journal_with_edit();
    core.sync_now(&|| 1).expect("sync");
    let (_, job) = core.start_snapshot(2, 0).expect("prepare");
    let (tx, rx) = mpsc::channel();
    tx.send(Written::Removed(Err(io::Error::other("cleanup failed"))))
        .expect("cleanup result");
    tx.send(Written::Snapshot {
        seq: job.expect("snapshot").seq,
        bytes: 0,
        #[cfg(feature = "measure")]
        encode: Duration::ZERO,
        #[cfg(feature = "measure")]
        write: Duration::ZERO,
        result: Err(io::Error::other("snapshot failed")),
    })
    .expect("snapshot result");
    drop(tx);

    let shared = Shared::default();
    let (mut events, mut received) = rtrb::RingBuffer::new(2);
    drain_writes(&mut core, rx, &|| 3, &shared, &mut events);
    assert!(shared.failed.load(Ordering::Acquire));
    assert!(!core.snapshot_pending());
    assert_eq!(core.stats().snapshots, 0);
    for expected in ["cleanup failed", "snapshot failed"] {
        assert!(matches!(
            received.pop(),
            Ok(Event::SaveFailed(message)) if message == expected
        ));
    }
}

#[test]
fn a_due_sync_reaches_disk_while_a_query_in_the_same_drain_is_blocked() {
    check_sync_before_blocking_work(BlockingWork::Query);
}

#[test]
fn a_due_sync_reaches_disk_before_a_later_edit_checks_its_authority() {
    check_sync_before_blocking_work(BlockingWork::Authority);
}

#[test]
fn a_flush_starts_before_a_later_authority_check_in_the_same_drain() {
    check_sync_before_blocking_work(BlockingWork::FlushThenAuthority);
}

#[test]
fn a_sync_due_during_one_query_starts_before_the_next_query() {
    check_sync_before_blocking_work(BlockingWork::SecondQuery);
}

#[test]
fn a_due_sync_reaches_disk_while_the_undo_labels_are_locked() {
    let storage = MemStorage::new(MemDisk::default());
    let mut options = Options::default();
    options.config.commit_delay = Duration::ZERO;
    let (journal, _, mut senders) = Journal::open_with(storage.clone(), options).expect("open");
    let header = storage.snapshot_of_disk().total_bytes();
    let mut edit = Batch::one(SceneOp::Setting {
        pid: Pid(1),
        key: "k".into(),
        value: Some(Value::Int(1)),
    });
    edit.group = 1;

    let labels = journal.shared.labels.lock().expect("undo labels");
    senders[0].push(edit);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut disk = storage.snapshot_of_disk();
    while disk.durable_bytes() <= header && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(1));
        disk = storage.snapshot_of_disk();
    }
    drop(labels);
    let stats = journal.close();

    assert_eq!(stats.entries, 1);
    assert!(disk.total_bytes() > header, "the edit was never appended");
    assert_eq!(
        disk.durable_bytes(),
        disk.total_bytes(),
        "sync waited for undo labels"
    );
}

enum BlockingWork {
    Query,
    Authority,
    FlushThenAuthority,
    SecondQuery,
}

fn check_sync_before_blocking_work(work: BlockingWork) {
    let storage = MemStorage::new(MemDisk::default());
    let mut options = Options::default();
    let delay = match work {
        BlockingWork::Query | BlockingWork::Authority => Duration::ZERO,
        BlockingWork::FlushThenAuthority => Duration::from_secs(60),
        BlockingWork::SecondQuery => Duration::from_millis(20),
    };
    options.config.commit_delay = delay;
    options.config.durable_within = Duration::from_secs(60);
    let (journal, opened, mut senders) =
        Journal::open_with(storage.clone(), options).expect("open");
    let timeout = Duration::from_secs(5);
    let (entered, ready) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    senders[0].query(Box::new(move |_| {
        let _ = entered.send(());
        let _ = gate.recv_timeout(timeout);
    }));
    ready.recv_timeout(timeout).expect("first query");
    senders[0].push(Batch::one(SceneOp::Setting {
        pid: Pid(1),
        key: "k".into(),
        value: Some(Value::Int(1)),
    }));
    let (tx, rx) = mpsc::channel();
    let check = move || {
        let start = Instant::now();
        while storage.snapshot_of_disk().durable_bytes() == 0 && start.elapsed() < timeout {
            thread::sleep(Duration::from_millis(1));
        }
        let disk = storage.snapshot_of_disk();
        let _ = tx.send((disk.durable_bytes(), disk.total_bytes()));
    };
    let flush = match work {
        BlockingWork::FlushThenAuthority => Some(senders[0].flush()),
        BlockingWork::SecondQuery => {
            senders[0].query(Box::new(move |_| thread::sleep(delay)));
            None
        }
        _ => None,
    };
    let reply = if matches!(
        work,
        BlockingWork::Authority | BlockingWork::FlushThenAuthority
    ) {
        let next = Batch::one(SceneOp::Setting {
            pid: Pid(1),
            key: "k".into(),
            value: Some(Value::Int(2)),
        });
        Some(senders[0].commit(
            opened.next_seq + 1,
            Box::new(move || {
                check();
                false
            }),
            next,
        ))
    } else {
        senders[0].query(Box::new(move |_| check()));
        None
    };
    release.send(()).expect("release");
    let (durable, total) = rx.recv_timeout(timeout * 2).expect("blocking callback");
    if let Some(reply) = reply {
        assert!(
            reply
                .recv_timeout(timeout)
                .expect("authority check")
                .is_err()
        );
    }
    let stats = journal.close();
    if let Some(token) = flush {
        assert!(senders[0].is_flushed(token));
    }
    assert_eq!(stats.entries, 1);
    assert_eq!(stats.syncs, 1);
    assert!(total > 0);
    assert_eq!(durable, total);
}

#[test]
fn two_senders_from_two_threads() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (journal, _, mut senders) = Journal::open(dir.path(), quick()).expect("open");
    let mut second = senders.pop().expect("second sender");
    let mut first = senders.pop().expect("first sender");
    let owner = Pid(0xC0FFEE);
    let settings = std::thread::spawn(move || {
        for i in 0..2_000i64 {
            second.push(Batch::one(SceneOp::Setting {
                pid: owner,
                key: format!("k{}", i % 50).into(),
                value: Some(Value::Int(i)),
            }));
        }
        second
            .flush_blocking(Duration::from_secs(5))
            .expect("flush");
    });
    let mut rng = Rng::new(2);
    let mut live = Scene::new();
    for g in 1..=2_000u64 {
        first.push(random_batch(&mut rng, &mut live, g));
    }
    first.flush_blocking(Duration::from_secs(5)).expect("flush");
    settings.join().expect("settings thread");
    journal.close();
    for i in 1_950..2_000i64 {
        live.settings
            .insert((owner, format!("k{}", i % 50).into()), Value::Int(i));
    }
    assert_eq!(recover_dir(dir.path()).scene, live);
}

#[test]
fn a_read_sees_what_was_pushed_before_it_on_any_queue() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (journal, _, mut senders) = Journal::open(dir.path(), quick()).expect("open");
    let mut rng = Rng::new(7);
    let mut live = Scene::new();
    for g in 1..=50u64 {
        senders[1].push(random_batch(&mut rng, &mut live, g));
    }
    while !senders[1].pump() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let seen = senders[0]
        .read_scene()
        .recv_timeout(Duration::from_secs(5))
        .expect("the scene");
    assert_eq!(seen, live);
    for g in 51..=60u64 {
        senders[1].push(random_batch(&mut rng, &mut live, g));
    }
    while !senders[1].pump() {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        senders[1]
            .read_scene()
            .recv_timeout(Duration::from_secs(5))
            .expect("the scene"),
        live
    );
    drop(senders);
    journal.close();
}

#[test]
fn queries_make_no_copy_and_copies_count_on_the_asking_lane() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (journal, _, mut senders) = Journal::open(dir.path(), quick()).expect("open");
    let mut rng = Rng::new(11);
    let mut live = Scene::new();
    for g in 1..=20u64 {
        senders[0].push(random_batch(&mut rng, &mut live, g));
        let (tx, rx) = std::sync::mpsc::channel();
        senders[0].query(Box::new(move |scene: &Scene| {
            let _ = tx.send(scene.placements.len());
        }));
        while !senders[0].pump() {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5))
                .expect("the query ran"),
            live.placements.len(),
            "a query sees what was pushed before it"
        );
    }
    assert_eq!(senders[0].scene_copies(), 0, "twenty queries, no copy");
    senders[1]
        .read_scene()
        .recv_timeout(Duration::from_secs(5))
        .expect("the scene");
    assert_eq!(senders[1].scene_copies(), 1);
    assert_eq!(
        senders[0].scene_copies(),
        0,
        "another lane's copy is not this one's"
    );
    drop(senders);
    journal.close();
}

fn canvas_with_card(card: Pid) -> Batch {
    use lince_scene::model::{Content, Placement, Workspace, WorldPos};
    use lince_scene::op::{NewPlacement, NewWorkspace, ZAt};
    let ws = Pid(1);
    let mut p = Placement::new(
        card,
        ws,
        Content::Native {
            kind: "kanban".into(),
        },
        WorldPos::ORIGIN,
        [320.0, 96.0],
    );
    p.summary.title = "Kanban".into();
    Batch {
        group: 0,
        ops: vec![
            SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: Workspace::new(ws, "Canvas", 0),
                settings: vec![],
            })),
            SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: p,
                at: ZAt::Top,
                area: None,
                settings: vec![],
            })),
        ],
    }
}

fn moved(card: Pid, x: f64, group: u64) -> Batch {
    use lince_scene::model::WorldPos;
    use lince_scene::op::PlacementValue;
    Batch {
        group,
        ops: vec![SceneOp::SetPlacement {
            pid: card,
            value: PlacementValue::Pos(WorldPos::from_units([x, 0.0, 0.0])),
        }],
    }
}

fn x_of(scene: &Scene, card: Pid) -> f64 {
    scene.placements[&card].pos.to_units()[0]
}

#[test]
fn reviewed_undo_refuses_an_intervening_change_or_expired_decision_on_the_writer() {
    let dir=tempfile::tempdir().unwrap();
    let (journal,_,mut senders)=Journal::open(dir.path(),quick()).unwrap();
    let card=Pid(100);
    let tx=&mut senders[0];
    let wait=Duration::from_secs(5);
    tx.push(canvas_with_card(card));
    tx.push(moved(card,10.,1));
    let (before,_)=tx.read_version().recv_timeout(wait).unwrap();
    tx.push(moved(card,20.,2));
    assert!(tx.undo_at(false,before,Box::new(||true)).recv_timeout(wait).unwrap().is_none());
    let (current,scene)=tx.read_version().recv_timeout(wait).unwrap();
    assert_eq!(x_of(&scene,card),20.);
    assert!(tx.undo_at(false,current,Box::new(||false)).recv_timeout(wait).unwrap().is_none());
    let undone=tx.undo_at(false,current,Box::new(||true)).recv_timeout(wait).unwrap().unwrap();
    assert_eq!(undone.group,2);
    let (next,scene)=tx.read_version().recv_timeout(wait).unwrap();
    assert_eq!(x_of(&scene,card),10.);
    assert!(tx.undo_at(true,current,Box::new(||true)).recv_timeout(wait).unwrap().is_none());
    assert!(tx.undo_at(true,next,Box::new(||true)).recv_timeout(wait).unwrap().is_some());
    assert_eq!(x_of(&tx.read_scene().recv_timeout(wait).unwrap(),card),20.);
    drop(senders);
    journal.close();
}

#[test]
fn an_action_is_undone_redone_and_journaled() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (journal, _, mut senders) = Journal::open(dir.path(), quick()).expect("open");
    let labels = journal.undo_labels();
    let card = Pid(100);
    let tx = &mut senders[0];
    tx.push(canvas_with_card(card));
    let wait = Duration::from_secs(5);
    assert_eq!(
        tx.undo(false).recv_timeout(wait).expect("an answer"),
        None,
        "group 0 is never undone"
    );
    tx.push(moved(card, 100.0, 10));
    let undone = tx
        .undo(false)
        .recv_timeout(wait)
        .expect("an answer")
        .expect("the move is undone");
    assert_eq!(undone.label.as_deref(), Some("move of 'Kanban'"));
    assert_eq!(
        undone.applied,
        moved(card, 0.0, 10).ops,
        "the card back at the origin"
    );
    assert!(undone.conflicts.is_empty());
    assert_eq!(
        x_of(
            &tx.read_scene().recv_timeout(wait).expect("the scene"),
            card
        ),
        0.0
    );
    assert_eq!(labels.get(), (None, Some("move of 'Kanban'".into())));
    let redone = tx
        .undo(true)
        .recv_timeout(wait)
        .expect("an answer")
        .expect("the move is redone");
    assert_eq!(redone.applied, moved(card, 100.0, 10).ops);
    assert_eq!(labels.get(), (Some("move of 'Kanban'".into()), None));
    tx.undo(false)
        .recv_timeout(wait)
        .expect("an answer")
        .expect("undone again");
    tx.push(moved(card, 50.0, 11));
    assert_eq!(
        tx.undo(true).recv_timeout(wait).expect("an answer"),
        None,
        "a new action clears the redo"
    );
    assert_eq!(labels.get(), (Some("move of 'Kanban'".into()), None));
    let live = tx.read_scene().recv_timeout(wait).expect("the scene");
    assert_eq!(x_of(&live, card), 50.0);
    drop(senders);
    journal.close();
    assert_eq!(
        recover_dir(dir.path()).scene,
        live,
        "the undone and redone batches were journaled"
    );
}

#[test]
fn a_flush_is_acknowledged() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (journal, _, mut senders) = Journal::open(dir.path(), quick()).expect("open");
    let mut rng = Rng::new(3);
    let mut live = Scene::new();
    senders[0].push(random_batch(&mut rng, &mut live, 1));
    let token = senders[0].flush();
    let t0 = Instant::now();
    while !senders[0].is_flushed(token) {
        assert!(t0.elapsed() < Duration::from_secs(5), "no acknowledgement");
        std::thread::sleep(Duration::from_millis(1));
    }
    senders[0]
        .flush_blocking(Duration::from_secs(5))
        .expect("blocking flush");
    assert!(!journal.has_failed());
    journal.close();
}

#[test]
fn snapshots_are_written_on_their_own_and_reported() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (mut journal, _, mut senders) = Journal::open(dir.path(), quick()).expect("open");
    let mut rng = Rng::new(4);
    let mut live = Scene::new();
    let first = SceneOp::AddWorkspace(Box::new(lince_scene::op::NewWorkspace {
        workspace: lince_scene::model::Workspace::new(Pid(7), "w", 0),
        settings: vec![],
    }));
    live.apply(&first).expect("apply");
    senders[0].push(Batch::one(first));
    for g in 1..=50u64 {
        senders[0].push(random_batch(&mut rng, &mut live, g));
    }
    let t0 = Instant::now();
    let mut seen = None;
    while seen.is_none() && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
        while let Some(e) = journal.poll_event() {
            if let Event::Snapshot { seq, .. } = e {
                seen = Some(seq);
            }
        }
    }
    let seq = seen.expect("a snapshot within the autosave interval");
    assert!(
        dir.path()
            .join(format!("snapshot-{seq:020}.scene"))
            .exists()
    );
    journal.close();
    assert_eq!(recover_dir(dir.path()).scene, live);
}

#[test]
fn camera_moves_are_coalesced_but_lifetimes_are_respected() {
    let ws = Pid(1);
    let camera = |x: f64| {
        let mut cams = lince_scene::model::Cameras::default();
        cams.flat.centre = lince_scene::model::WorldPos::from_units([x, 0.0, 0.0]);
        Msg::Batch(Batch::one(SceneOp::SetWorkspace {
            pid: ws,
            value: WorkspaceValue::Cameras(cams),
        }))
    };
    let mut drained = vec![(0, camera(1.0)), (0, camera(2.0)), (0, camera(3.0))];
    coalesce(&mut drained);
    assert_eq!(
        drained.len(),
        1,
        "only the newest camera of a workspace is kept"
    );
    let mut drained = vec![
        (0, camera(1.0)),
        (0, Msg::Batch(Batch::one(SceneOp::RemoveWorkspace(ws)))),
        (0, camera(3.0)),
    ];
    coalesce(&mut drained);
    assert_eq!(drained.len(), 3, "never across the workspace's removal");
    let mut undoable = Batch::one(SceneOp::SetWorkspace {
        pid: ws,
        value: WorkspaceValue::Physics(true),
    });
    undoable.group = 5;
    let mut drained = vec![
        (0, camera(1.0)),
        (0, Msg::Batch(undoable)),
        (0, camera(3.0)),
    ];
    coalesce(&mut drained);
    assert_eq!(drained.len(), 2);
}

#[cfg(feature = "measure")]
#[test]
#[ignore = "measurement; build with --features measure and run explicitly"]
fn measure_time_to_durable() {
    let disk = std::env::var_os("LINCE_JOURNAL_MEASURE_DIR")
        .unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into());
    let dir = tempfile::tempdir_in(disk).expect("temp dir on the measured disk");
    let options = Options::default();
    let deadline = options.config.durable_within;
    let mut storage = DirStorage::open(dir.path()).expect("open directory");
    let first_sync = storage.measure_first_sync();
    let (journal, _, mut senders) = Journal::open_with(storage, options).expect("open");
    let mut rng = Rng::new(6);
    let mut live = Scene::new();
    let t0 = Instant::now();
    for g in 1..=1_500u64 {
        senders[0].push(random_batch(&mut rng, &mut live, g));
        std::thread::sleep(Duration::from_micros(rng.below(15_000)));
    }
    let elapsed = t0.elapsed();
    let shared = Arc::clone(&journal.shared);
    let stats = journal.close();
    let mean_sync = stats.sync_ns_total as f64 / stats.syncs.max(1) as f64 / 1e6;
    println!(
        "batches {} in {:.1} s · syncs {} · sync mean {:.2} ms max {:.2} ms · durable max {:.2} ms · durable by 10 ms bucket {:?} · bytes {}",
        stats.batches,
        elapsed.as_secs_f64(),
        stats.syncs,
        mean_sync,
        stats.sync_ns_max as f64 / 1e6,
        stats.durable_ns_max as f64 / 1e6,
        stats.durable_hist_10ms,
        stats.bytes
    );
    let worst = &stats.worst_durability;
    println!(
        "longest durable wait · job {} · before handoff {:.2} ms · helper queue {:.2} ms · sync {:.2} ms · previous sync overlapped the wait before sync by {:.2} ms",
        worst.id,
        worst.before_send as f64 / 1e6,
        worst.queued as f64 / 1e6,
        worst.sync as f64 / 1e6,
        worst.previous_overlap as f64 / 1e6,
    );
    assert_eq!(stats.rejected, 0, "a measured batch was rejected");
    let expected = blake3::hash(&crate::snapshot::encode(&live, stats.entries, 0));
    crate::testkit::measure::check_reopen(dir.path(), "scene", expected);
    let first = first_sync.get().expect("missing first segment sync timing");
    println!(
        "first segment sync · total {:.6} ms · file sync_data {:.6} ms · directory sync_all {:.6} ms",
        first.total.as_nanos() as f64 / 1e6,
        first.file.as_nanos() as f64 / 1e6,
        first.directory.as_nanos() as f64 / 1e6,
    );
    assert_durability(&shared, &stats, deadline);
}

#[cfg(feature = "measure")]
fn assert_durability(shared: &Shared, stats: &Stats, deadline: Duration) {
    assert!(!shared.failed.load(Ordering::Acquire), "journal I/O failed");
    assert!(stats.syncs > 0, "no durable writes were observed");
    let longest = Duration::from_nanos(stats.durable_ns_max);
    assert!(
        longest <= deadline,
        "longest durable wait {longest:?} exceeded {deadline:?} across {} syncs",
        stats.syncs
    );
}

const CHILD_ENV: &str = "LINCE_JOURNAL_KILL_CHILD";

fn mono_ns() -> u64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

fn child_history(start: &Scene, seed: u64, count: usize) -> Vec<Scene> {
    let mut rng = Rng::new(seed);
    let mut live = start.clone();
    (0..count)
        .map(|i| {
            let _ = random_batch(&mut rng, &mut live, i as u64 + 1);
            live.clone()
        })
        .collect()
}

#[test]
fn kill_child() {
    let Ok(spec) = std::env::var(CHILD_ENV) else {
        return;
    };
    let (dir, seed) = spec.split_once('|').expect("dir|seed");
    let seed: u64 = seed.parse().expect("seed");
    let options = Options {
        config: Config {
            autosave: Duration::from_millis(120),
            ..Config::default()
        },
        queue: 4_096,
        senders: 1,
    };
    let (journal, recovered, mut senders) = Journal::open(Path::new(dir), options).expect("open");
    let mut rng = Rng::new(seed);
    let mut live = recovered.scene;
    let mut out = std::io::stdout().lock();
    writeln!(out, "READY").expect("stdout");
    out.flush().expect("stdout");
    let mut last_pushed: Option<u64> = None;
    let mut flushing: Option<(FlushToken, u64)> = None;
    let mut i = 0u64;
    loop {
        let batch = random_batch(&mut rng, &mut live, i + 1);
        if !batch.ops.is_empty() {
            senders[0].push(batch);
            last_pushed = Some(i);
            writeln!(out, "PUSHED {i} {}", mono_ns()).expect("stdout");
            out.flush().expect("stdout");
        }
        senders[0].pump();
        if let Some((token, covered)) = flushing
            && senders[0].is_flushed(token)
        {
            flushing = None;
            if journal.has_failed() {
                writeln!(out, "FAILED").expect("stdout");
            } else {
                writeln!(out, "DURABLE {covered} {}", mono_ns()).expect("stdout");
            }
            out.flush().expect("stdout");
        }
        if flushing.is_none()
            && let Some(covered) = last_pushed
        {
            flushing = Some((senders[0].flush(), covered));
        }
        if i.is_multiple_of(7) {
            std::thread::sleep(Duration::from_micros(500 + i % 1_500));
        }
        i += 1;
    }
}

#[derive(Default)]
struct ChildLog {
    pushed: Vec<(usize, u64)>,
    durable: Vec<(usize, u64)>,
    failed: bool,
}

fn index_and_time(rest: &str) -> Option<(usize, u64)> {
    let mut parts = rest.split(' ');
    let i = parts.next()?.parse().ok()?;
    let t = parts.next()?.parse().ok()?;
    Some((i, t))
}

#[test]
fn a_killed_process_loses_nothing_acknowledged() {
    if std::env::var(CHILD_ENV).is_ok() {
        return;
    }
    let exe = std::env::current_exe().expect("test binary");
    let mut rng = Rng::new(0xDEAD);
    let (mut worst_lost_ms, mut worst_ack_ms) = (0.0f64, 0.0f64);
    let mut kills = 0;
    for _ in 0..3 {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut start = Scene::new();
        for _ in 0..3 {
            let seed = rng.next_u64();
            let mut child = Command::new(&exe)
                .args([
                    "--exact",
                    "service::tests::kill_child",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(CHILD_ENV, format!("{}|{seed}", dir.path().display()))
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn child");
            let stdout = child.stdout.take().expect("child stdout");
            let (ready_tx, ready_rx) = mpsc::channel();
            let (durable_tx, durable_rx) = mpsc::channel();
            let reader = std::thread::spawn(move || {
                let mut log = ChildLog::default();
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if line.ends_with("READY") {
                        let _ = ready_tx.send(());
                    } else if line.ends_with("FAILED") {
                        log.failed = true;
                    } else if let Some(rest) = line.strip_prefix("PUSHED ") {
                        log.pushed.extend(index_and_time(rest));
                    } else if let Some(rest) = line.strip_prefix("DURABLE ")
                        && let Some(acked) = index_and_time(rest)
                    {
                        if log.durable.is_empty() {
                            let _ = durable_tx.send(());
                        }
                        log.durable.push(acked);
                    }
                }
                log
            });
            ready_rx
                .recv_timeout(Duration::from_secs(20))
                .expect("child ready");
            durable_rx
                .recv_timeout(Duration::from_secs(20))
                .expect("the child's journal acknowledged a flush");
            std::thread::sleep(Duration::from_millis(150 + rng.below(450)));
            let crash_ns = mono_ns();
            child.kill().expect("kill");
            child.wait().expect("wait");
            let log = reader.join().expect("reader");
            assert!(!log.failed, "the journal reported a failed write or sync");
            assert!(
                log.pushed.len() > 50,
                "the child pushed only {} batches",
                log.pushed.len()
            );
            let (acked, acked_ns) = *log.durable.last().expect("an acknowledged flush");
            kills += 1;

            let recovered = recover_dir(dir.path());
            assert!(
                recovered.notices.is_empty(),
                "a kill raised {:?}",
                recovered.notices
            );
            let last = log.pushed.last().map_or(0, |(i, _)| *i);
            let history = child_history(&start, seed, last + 64);
            let k = std::iter::once(&start)
                .chain(&history)
                .collect::<Vec<_>>()
                .iter()
                .rposition(|s| **s == recovered.scene)
                .expect("the recovered scene is a prefix of what the child pushed");
            let lost_ms = log
                .pushed
                .iter()
                .find(|(i, _)| i + 1 > k)
                .map_or(0.0, |(_, t)| crash_ns.saturating_sub(*t) as f64 / 1e6);
            let ack_ms = crash_ns.saturating_sub(acked_ns) as f64 / 1e6;
            worst_lost_ms = worst_lost_ms.max(lost_ms);
            worst_ack_ms = worst_ack_ms.max(ack_ms);
            assert!(
                acked < k,
                "batch {acked}, covered by a flush acknowledged {ack_ms:.1} ms before the kill, \
                 was lost: recovery holds {k} batches (the oldest lost one was pushed \
                 {lost_ms:.1} ms before the kill)"
            );
            start = recovered.scene;
        }
    }
    assert_eq!(kills, 9);
    println!(
        "a kill lost batches pushed at most {worst_lost_ms:.2} ms before it; the newest \
         acknowledgement was at most {worst_ack_ms:.2} ms old"
    );
}

#[test]
fn camera_motion_skips_workspace_capture_but_edits_and_undo_wake_it() {
    let dir = tempfile::tempdir().unwrap();
    let (journal, _, mut senders) = Journal::open(dir.path(), quick()).unwrap();
    let card = Pid(100);
    let tx = &mut senders[0];
    let wait = Duration::from_secs(5);
    tx.push(canvas_with_card(card));
    let (first, scene) = tx.read_version().recv_timeout(wait).unwrap();
    assert_eq!(first, tx.workspace_sequence());
    let pid = scene.placements[&card].workspace;
    let other = Pid(pid.0 ^ 1);
    assert!(tx.workspace_changed_since(other, 0));
    let mut cameras = scene.workspaces[&pid].cameras;
    cameras.flat.zoom = 3.;
    tx.push(Batch {
        group: 0,
        ops: vec![SceneOp::SetWorkspace { pid, value: WorkspaceValue::Cameras(cameras) }],
    });
    let (moved_view, _) = tx.read_version().recv_timeout(wait).unwrap();
    assert!(moved_view > first);
    assert_eq!(tx.sequence(), moved_view);
    assert_eq!(tx.workspace_sequence(), first);
    assert!(!tx.workspace_changed_since(pid, first));
    tx.push(moved(card, 10., 1));
    let (edited, _) = tx.read_version().recv_timeout(wait).unwrap();
    assert_eq!(tx.workspace_sequence(), edited);
    assert!(tx.workspace_changed_since(pid, first));
    assert!(!tx.workspace_changed_since(other, first));
    assert!(!tx.workspace_changed_since(pid, edited));
    tx.undo_at(false, edited, Box::new(|| true)).recv_timeout(wait).unwrap().unwrap();
    let (undone, _) = tx.read_version().recv_timeout(wait).unwrap();
    assert!(undone > edited);
    assert_eq!(tx.workspace_sequence(), undone);
    assert!(tx.workspace_changed_since(pid, edited));
    assert!(!tx.workspace_changed_since(other, edited));
    drop(senders);
    journal.close();
}
