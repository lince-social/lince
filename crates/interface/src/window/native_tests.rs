use super::*;
use lince_scene::{NewPlacement, NewWorkspace, Placement, Workspace, WorldPos};
use lince_stage::shell::BoxEdit;

fn placement_op(ws: Pid, pid: Pid, kind: &str) -> SceneOp {
    let item = Placement::new(
        pid,
        ws,
        Content::Native { kind: kind.into() },
        WorldPos::ORIGIN,
        [240., 120.],
    );
    SceneOp::AddPlacement(Box::new(NewPlacement {
        placement: item,
        at: ZAt::Top,
        area: None,
        settings: vec![(
            SAVED_ID.into(),
            Value::Text(nucleus::new_uid("placement").into()),
        )],
    }))
}

fn seed(ws: Pid, pid: Pid, kind: &str) -> Vec<SceneOp> {
    vec![
        SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(ws, "Workshop", 0),
            settings: Vec::new(),
        })),
        placement_op(ws, pid, kind),
    ]
}

fn setup(kind: &str) -> (Scene, View, Pid, Pid) {
    let mut scene = Scene::new();
    let (ws, pid) = (Pid::generate(), Pid::generate());
    for op in seed(ws, pid, kind) {
        scene.apply(&op).unwrap();
    }
    (
        scene,
        View {
            active: Some(ws),
            selected: Default::default(),
            locked: false,
        },
        ws,
        pid,
    )
}

fn drag(ws: Pid, pid: Pid, x: f64, serial: u64) -> Edit {
    Edit::Layout(Gesture {
        serial,
        edit: LayoutEdit::Boxes(vec![BoxEdit {
            pid,
            workspace: ws,
            row: 1,
            record: None,
            start: [0.; 2],
            position: [x, 12.],
            resize: Some(([240., 120.], [300., 150.])),
            pin: None,
            dynamic: false,
        }]),
    })
}

fn setting(
    pid: Pid,
    mounted: &Arc<AtomicBool>,
    key: &str,
    old: Option<Value>,
    new: Option<Value>,
) -> SettingEdit {
    SettingEdit {
        pid,
        mounted: mounted.clone(),
        fields: BTreeMap::from([(key.into(), (old, new))]),
    }
}

#[test]
fn typing_coalesces_to_one_delta_and_lock_or_unmount_revokes_queued_work() {
    let queue = Queue::default();
    let mounted = Arc::new(AtomicBool::new(true));
    let lock = Arc::new(AtomicBool::new(false));
    queue.set_lock(lock.clone());
    let submit = |from, to| {
        queue.settings(setting(
            Pid(1),
            &mounted,
            "calendar.month",
            Some(Value::Int(from)),
            Some(Value::Int(to)),
        ))
    };
    assert!(submit(1, 2));
    assert!(submit(2, 3));
    assert_eq!(queue.flow().edits.len(), 1);
    assert!(!queue.layout_pending());
    queue.push(drag(Pid(2), Pid(1), 5., 1));
    assert!(queue.layout_pending());
    let work = queue.take().unwrap().unwrap();
    let Edit::Settings(s) = &work.edit else {
        panic!()
    };
    assert_eq!(
        s.fields["calendar.month"],
        (Some(Value::Int(1)), Some(Value::Int(3)))
    );
    assert!(work.valid(&queue));
    mounted.store(false, Ordering::Release);
    assert!(!work.valid(&queue));
    queue.done();
    lock.store(true, Ordering::Release);
    queue.check_lock();
    lock.store(false, Ordering::Release);
    let queued = queue.take().unwrap().unwrap();
    assert!(!queued.valid(&queue));
    assert!(queue.layout_pending());
    queue.done();
    assert!(!queue.layout_pending());
    assert!(!queue.busy());
}

#[test]
fn capacity_rejects_unaccepted_gestures_and_keeps_settings_dirty() {
    let queue = Queue::default();
    let mounted = Arc::new(AtomicBool::new(true));
    for serial in 1..=CAPACITY as u64 + 10 {
        assert!(queue.push(drag(Pid(1), Pid(2), 50., serial)));
    }
    let flow = queue.flow();
    assert_eq!(flow.edits.len(), CAPACITY);
    assert_eq!(flow.overload.through, CAPACITY as u64 + 10);
    assert_eq!(flow.overload.boxes, BTreeSet::from([Pid(2)]));
    drop(flow);
    assert!(!queue.settings(setting(
        Pid(2),
        &mounted,
        "todo.show-ids",
        None,
        Some(Value::Bool(true))
    )));
}

#[test]
fn notes_use_registered_configuration_and_private_drafts_never_enter_actions() {
    let (scene, view, _, pid) = setup(crate::sands::EDITABLE);
    let mounted = Arc::new(AtomicBool::new(true));
    let edit = setting(
        pid,
        &mounted,
        "sand.areas",
        None,
        Some(Value::Text(r#"[{"text":"Correction"}]"#.into())),
    );
    let index = snapshot::Index::new(&scene).unwrap();
    let snapshot = snapshot::capture(&scene, &index, &view).unwrap();
    let mut recovery = Vec::new();
    let fields = split_fields(&scene, &edit, &mut recovery).unwrap();
    assert!(recovery.is_empty());
    let edits = configure(&scene, &snapshot, pid, fields).unwrap();
    assert!(matches!(edits.as_slice(), [Mutation::Configure { .. }]));
    let (scene, view, _, pid) = setup("todo");
    let mut edit = setting(
        pid,
        &mounted,
        "todo.show-ids",
        None,
        Some(Value::Bool(true)),
    );
    edit.fields.insert(
        "todo.new-task".into(),
        (None, Some(Value::Text("personal".into()))),
    );
    let index = snapshot::Index::new(&scene).unwrap();
    let snapshot = snapshot::capture(&scene, &index, &view).unwrap();
    let fields = split_fields(&scene, &edit, &mut recovery).unwrap();
    let edits = configure(&scene, &snapshot, pid, fields).unwrap();
    assert!(
        matches!(edits.as_slice(), [Mutation::SetSetting { key, .. }] if key == "todo.show-ids")
    );
    assert!(!serde_json::to_string(&edits).unwrap().contains("personal"));
    assert_eq!(recovery.len(), 1);
    edit.fields.get_mut("todo.show-ids").unwrap().0 = Some(Value::Bool(false));
    assert!(split_fields(&scene, &edit, &mut Vec::new()).is_err());
}

#[test]
fn a_pin_offset_survives_the_typed_mutation_and_native_projection() {
    let (scene, view, ws, pid) = setup("todo");
    let mut index = snapshot::Index::new(&scene).unwrap();
    let before = snapshot::capture(&scene, &index, &view).unwrap();
    let mut state = api::State::new(before, factories::registry()).unwrap();
    let pin = lince_scene::Pin {
        anchor: [1., 0.],
        offset: [-25., 30.],
        scale: 1.,
    };
    let changes = layout(
        &scene,
        &index,
        &state.snapshot,
        &LayoutEdit::Pins(vec![(pid, Some(pin), None)]),
    )
    .unwrap();
    let before = state.snapshot.clone();
    state
        .handle(&Request::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: before.revision,
            mutation: changes.into_iter().next().unwrap(),
        })
        .unwrap();
    assert_eq!(
        state.snapshot.active_workspace,
        snapshot::workspace_id(&scene, ws)
    );
    let ops = apply::plan(&scene, &mut index, &before, &state.snapshot)
        .unwrap()
        .ops;
    assert!(ops.contains(&SceneOp::SetPlacement {
        pid,
        value: PlacementValue::Pin(Some(pin))
    }));
}

async fn settled(queue: &Queue) {
    tokio::time::timeout(Duration::from_secs(15), async {
        while queue.busy() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn native_edits_use_the_engine_host_and_real_journal_receipts() {
    exercise_host(None).await;
}

#[cfg(not(debug_assertions))]
#[tokio::test]
#[ignore = "optimized native gesture to journal timing"]
async fn accepted_native_gesture_timing() {
    for items in [10, 100, 1000, 10_000] {
        exercise_host(Some(items)).await;
    }
}

fn journal_size(path: &std::path::Path) -> u64 {
    std::fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("journal-"))
        .map(|entry| entry.metadata().unwrap().len())
        .sum()
}

async fn timed_drags(
    queue: Queue,
    reader: &mut Sender,
    ws: Pid,
    pid: Pid,
    count: usize,
    path: &std::path::Path,
) {
    let initial = journal_size(path);
    let copies = lince_journal::service::scene_copies();
    let mut timing = tokio::task::spawn_blocking(move || {
        let mut ns = Vec::with_capacity(120);
        for n in 0..136u64 {
            let edit = Edit::Layout(Gesture {
                serial: n + 1,
                edit: LayoutEdit::Boxes(vec![BoxEdit {
                    pid,
                    workspace: ws,
                    row: 1,
                    record: None,
                    start: [n as f64, 0.],
                    position: [(n + 1) as f64, 0.],
                    resize: None,
                    pin: None,
                    dynamic: false,
                }]),
            });
            let start = Instant::now();
            assert!(queue.push(edit));
            let (guard, _) = queue
                .0
                .idle
                .wait_timeout_while(queue.flow(), Duration::from_secs(15), |f| Queue::pending(f))
                .unwrap();
            assert!(!Queue::pending(&guard));
            let elapsed = start.elapsed().as_nanos();
            if n >= 16 {
                ns.push(elapsed);
            }
        }
        ns
    })
    .await
    .unwrap();
    reader.flush_blocking(Duration::from_secs(5)).unwrap();
    let bytes = journal_size(path).checked_sub(initial).unwrap();
    let read_copies = lince_journal::service::scene_copies() - copies;
    let scene = reader
        .read_scene()
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!(scene.placements.len(), count);
    assert_eq!(scene.placements[&pid].pos.to_units(), [136., 0., 0.]);
    for item in scene.placements.values().filter(|p| p.pid != pid) {
        assert_eq!(item.pos, WorldPos::ORIGIN);
        assert_eq!(scene.settings_of(item.pid).count(), 1);
    }
    let saved = scene
        .settings_of(Pid::NIL)
        .filter(|(k, _)| k.starts_with(history::RECEIPT))
        .count();
    assert!(saved > 0);
    timing.sort_unstable();
    println!(
        "NATIVE accepted {count} p95_ns={} p99_ns={} journal_bytes={} copies={read_copies}",
        timing[113], timing[118], bytes
    );
    assert!(bytes > 0 && bytes < 136 * 1024);
}

async fn exercise_host(profile: Option<usize>) {
    use lince_journal::{Journal, Options};
    let dir = tempfile::tempdir().unwrap();
    let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
    let cell = cell::CellRuntime {
        speech: None,
        commands: Default::default(),
        engine: engine.clone(),
        store: engine.store.clone(),
        lanes: Default::default(),
        wire: Default::default(),
        information: None,
        fiote: None,
    };
    let path = dir.path().join("scene");
    let mut options = Options {
        senders: 3,
        ..Default::default()
    };
    if profile.is_some() {
        options.config.autosave = Duration::from_secs(3600);
    }
    let (journal, _, mut senders) = Journal::open(&path, options).unwrap();
    let mut writer = senders.pop().unwrap();
    let mut reader = senders.pop().unwrap();
    let lane = crate::adding::SharedSink::new(Box::new(senders.pop().unwrap()));
    let (stage, _content, _dynamics) = lince_wire::channels().unwrap();
    let (ws, pid) = (Pid::generate(), Pid::generate());
    writer.push(Batch {
        group: 0,
        ops: seed(ws, pid, "todo"),
    });
    if let Some(count) = profile {
        for offset in (1..count).step_by(256) {
            writer.push(Batch {
                group: 0,
                ops: (offset..(offset + 256).min(count))
                    .map(|_| placement_op(ws, Pid::generate(), "todo"))
                    .collect(),
            });
        }
    }
    writer.flush_blocking(Duration::from_secs(10)).unwrap();
    let (runner, _, adder) =
        lince_stage::harness::spawn_null_with(Default::default(), stage, move |stage| {
            let canvas = stage.add_workspace();
            let view = stage.add_view(0, canvas);
            stage.set_camera(view, [0., 0.], 1.);
            stage.set_workspace_pid(canvas, ws);
            let (mut ext, adder) = crate::adding::Ext::new(None, canvas, ws, Some(lane)).unwrap();
            ext.spaces_mut()
                .placed(ws, canvas, lince_scene::Cameras::default());
            ext.spaces_mut().set_order(stage, &[ws]);
            adder.native.attach(stage);
            (adder, ext)
        })
        .unwrap();
    let queue = adder.native.clone();
    let (_send, rx) = tokio::sync::mpsc::channel(16);
    let service = super::super::start(
        &Handle::current(),
        cell,
        adder,
        ws,
        writer,
        rx,
        None,
        dir.path().into(),
        dir.path().join("assets"),
        None,
    )
    .unwrap();
    if let Some(count) = profile {
        timed_drags(queue, &mut reader, ws, pid, count, &path).await;
        drop(reader);
        service.abort();
        let _ = service.await;
        runner.stop().unwrap();
        journal.close();
        return;
    }
    queue.push(drag(ws, pid, 30., 1));
    let mounted = Arc::new(AtomicBool::new(true));
    assert!(queue.settings(setting(
        pid,
        &mounted,
        "todo.show-ids",
        None,
        Some(Value::Bool(true))
    )));
    settled(&queue).await;
    queue.push(drag(ws, pid, 80., 2));
    settled(&queue).await;
    let lock = Arc::new(AtomicBool::new(true));
    queue.set_lock(lock);
    let change = setting(
        pid,
        &mounted,
        "todo.show-ids",
        Some(Value::Bool(true)),
        None,
    );
    assert!(queue.settings(change));
    settled(&queue).await;
    let scene = reader
        .read_scene()
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!(scene.placements[&pid].pos.to_units(), [30., 12., 0.]);
    assert_eq!(scene.placements[&pid].natural, [300., 150.]);
    assert_eq!(
        scene.settings[&(pid, "todo.show-ids".into())],
        Value::Bool(true)
    );
    assert_eq!(
        scene
            .settings_of(Pid::NIL)
            .filter(|(k, _)| k.starts_with(history::RECEIPT))
            .count(),
        2
    );
    let undo = reader
        .undo(false)
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert!(undo.conflicts.is_empty());
    assert!(undo.applied.iter().any(|op| matches!(op, SceneOp::Setting { key, value: None, .. } if key.as_ref() == "todo.show-ids")));
    let undo = reader
        .undo(false)
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert!(undo.conflicts.is_empty());
    assert_eq!(
        undo.applied
            .iter()
            .filter(|op| matches!(
                op,
                SceneOp::SetPlacement {
                    value: PlacementValue::Pos(_) | PlacementValue::Natural(_),
                    ..
                }
            ))
            .count(),
        2
    );
    drop(reader);
    service.abort();
    let _ = service.await;
    runner.stop().unwrap();
    journal.close();
    let (journal, recovered, senders) = Journal::open(&path, Options::default()).unwrap();
    assert_eq!(recovered.scene.placements[&pid].pos, WorldPos::ORIGIN);
    assert_eq!(recovered.scene.placements[&pid].natural, [240., 120.]);
    assert_eq!(
        recovered
            .scene
            .settings_of(Pid::NIL)
            .filter(|(k, _)| k.starts_with(history::RECEIPT))
            .count(),
        2
    );
    drop(senders);
    journal.close();
}

#[path = "native_roundtrips.rs"]
mod roundtrips;

#[test]
fn exact_native_boxes_change_only_geometry_and_round_trip_without_projection_drift() {
    let (mut scene, view, ws, pid) = setup("todo");
    let other = Pid::generate();
    scene.apply(&placement_op(ws, other, "todo")).unwrap();
    let index = snapshot::Index::new(&scene).unwrap();
    let before = snapshot::capture(&scene, &index, &view).unwrap();
    let mut state = api::State::new(before, factories::registry()).unwrap();
    let edit = drag(ws, pid, 20., 1);
    let Edit::Layout(g) = &edit else {
        unreachable!()
    };
    let operations = layout(&scene, &index, &state.snapshot, &g.edit).unwrap();
    let request = Request::Mutate {
        request_id: nucleus::new_uid("request"),
        expected_revision: state.snapshot.revision,
        mutation: Mutation::Batch {
            mutations: operations,
        },
    };
    let queue = Queue::default();
    assert!(queue.push(edit));
    let plan = Plan {
        previews: None,
        request,
        work: queue.take().unwrap().unwrap(),
        prepared: None,
        recovery: Vec::new(),
        reuse: None,
    };
    let before = state.snapshot.clone();
    state.handle(&plan.request).unwrap();
    let mut changes = plan
        .geometry(&scene, &index, &before, &state.snapshot)
        .unwrap();
    plan.adjust(&scene, &mut changes).unwrap();
    assert_eq!(changes.ops.len(), 2);
    assert!(changes.refresh.is_empty());
    for op in changes.ops {
        assert!(matches!(op, SceneOp::SetPlacement { pid: id, .. } if id == pid));
        scene.apply(&op).unwrap();
    }
    let mut projected = snapshot::capture(&scene, &index, &view).unwrap();
    projected.revision = state.snapshot.revision;
    assert_eq!(projected, *state.snapshot);
    assert_eq!(scene.settings_of(pid).count(), 1);
    assert_eq!(scene.placements[&other].pos, WorldPos::ORIGIN);
}
