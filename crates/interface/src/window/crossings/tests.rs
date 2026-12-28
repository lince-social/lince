use super::*;
use crate::bus::{Body, Patch, Receipt, Request};
use engine::actions::Action;
use lince_content::harness::{StageDouble, headless_content};
use lince_journal::{Journal, Options};
use lince_scene::{Batch, NewPlacement, NewWorkspace, PlacementValue, Workspace, WorldPos, ZAt};
use lince_stage::stage::{PointerCtl, proto::StageCtl};
use lince_wire::{DynCmd, DynContentEvent, Pose, UiEvent};
use lince_workspace::areas::{Outline, Spec};
use std::{rc::Rc, sync::Mutex};

const WAIT: Duration = Duration::from_secs(12);
const SIZE: [f32; 2] = [220., 220.];

fn fixture(ws: Pid, card: Pid, area: Pid, uid: &str, spec: &Spec) -> Vec<SceneOp> {
    vec![
        SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(ws, "Area tests", 0),
            settings: vec![],
        })),
        SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: Placement::new(
                area,
                ws,
                Content::Area,
                WorldPos::from_units([150., 0., 0.]),
                SIZE,
            ),
            at: ZAt::Top,
            area: Some(crate::areas::record_of(area, spec, SIZE)),
            settings: crate::areas::settings_of(spec),
        })),
        SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: Placement::new(
                card,
                ws,
                Content::Record {
                    record: uid.into(),
                    owner: None,
                },
                WorldPos::from_units([-150., 0., 0.]),
                [112., 86.],
            ),
            at: ZAt::Top,
            area: None,
            settings: vec![],
        })),
    ]
}

fn recipe() -> Spec {
    let mut spec = Spec::new(Outline::Square);
    spec.changes.enter.quantity = "+=1".into();
    spec.filter = "records".into();
    spec
}

#[test]
fn an_unreviewed_card_or_area_cannot_cross_an_armed_boundary_even_in_a_batch() {
    let (ws, card, area) = (Pid::generate(), Pid::generate(), Pid::generate());
    let mut scene = Scene::new();
    for op in fixture(ws, card, area, &nucleus::new_uid("r"), &recipe()) {
        scene.apply(&op).unwrap();
    }
    let position = |pid, x| SceneOp::SetPlacement {
        pid,
        value: PlacementValue::Pos(WorldPos::from_units([x, 0., 0.])),
    };
    let project = |ops: &[SceneOp], held: &[Pid]| {
        let mut next = scene.clone();
        for op in ops {
            next.apply(op).unwrap();
        }
        candidates(&scene, &next, &held.iter().copied().collect(), ops)
    };
    assert!(project(&[position(card, 150.)], &[]).is_err());
    assert!(project(&[position(area, -150.)], &[]).is_err());
    assert!(
        project(&[position(card, 150.)], &[card])
            .unwrap()
            .contains_key(&card)
    );
    assert!(
        project(&[position(card, 150.), position(card, 0.)], &[])
            .unwrap()
            .is_empty()
    );
    assert!(project(&[position(area, 90.), position(card, 150.)], &[card]).is_err());
    assert!(project(&[position(area, 110.)], &[]).unwrap().is_empty());
    let rotate = |q| SceneOp::SetPlacement {
        pid: area,
        value: PlacementValue::Orientation(Some(q)),
    };
    assert!(
        project(&[rotate(Pose::IDENTITY_ROT), position(card, -10.)], &[])
            .unwrap()
            .is_empty()
    );
    let flat = [rotate(Pose::IDENTITY_ROT), position(card, 150.)];
    assert!(project(&flat, &[]).is_err());
    assert_eq!(project(&flat, &[card]).unwrap()[&card], [area]);
    assert!(project(&[rotate([0., 0., 1., 0.]), position(card, 150.)], &[card]).is_err());
    scene
        .settings
        .insert((area, crate::areas::CHANGES_OFF.into()), Value::Bool(true));
    let mut next = scene.clone();
    let op = position(card, 150.);
    next.apply(&op).unwrap();
    assert!(
        candidates(&scene, &next, &Default::default(), &[op])
            .unwrap()
            .is_empty()
    );
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Approved,
    Unresolved,
    Denied,
    Stale,
    Revoked,
}

#[tokio::test]
async fn held_record_release_requires_an_authorized_preview_and_a_matching_journal_receipt() {
    for case in [
        Case::Approved,
        Case::Unresolved,
        Case::Denied,
        Case::Stale,
        Case::Revoked,
    ] {
        exercise(case).await;
    }
}

async fn inspect(engine: &engine::Engine, ws: Pid) -> api::Snapshot {
    let result = engine
        .act(
            Action::Canvas {
                canvas: Some(uid("canvas", ws)),
                request: api::Request::Inspect {
                    workspace: None,
                    selected_only: false,
                    offset: 0,
                    limit: 8,
                },
            },
            None,
        )
        .await
        .unwrap();
    let api::Response::Snapshot { snapshot } =
        serde_json::from_value(result.data.unwrap()).unwrap()
    else {
        panic!()
    };
    snapshot
}

async fn mutate(
    engine: &engine::Engine,
    ws: Pid,
    expected_revision: u64,
    mutation: api::Mutation,
) -> Result<(), String> {
    engine
        .act(
            Action::Canvas {
                canvas: Some(uid("canvas", ws)),
                request: api::Request::Mutate {
                    request_id: nucleus::new_uid("request"),
                    expected_revision,
                    mutation,
                },
            },
            None,
        )
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

async fn exercise(case: Case) {
    let refused = matches!(case, Case::Denied | Case::Unresolved);
    let dir = tempfile::tempdir().unwrap();
    let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
    let uid = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: "Area test".into(),
                body: String::new(),
                quantity: 0.,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let ids = Arc::new(Mutex::new(crate::adapter::rows::Interner::default()));
    let record = ids.lock().unwrap().id(&uid);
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
    let (ws, card, area) = (Pid::generate(), Pid::generate(), Pid::generate());
    let mut spec = recipe();
    if case == Case::Unresolved {
        spec.changes
            .enter
            .assert
            .push("unavailable-assertion".into());
    }
    let (journal, _, mut lanes) = Journal::open(
        dir.path(),
        Options {
            senders: 4,
            ..Default::default()
        },
    )
    .unwrap();
    let mut reader = lanes.pop().unwrap();
    let sink = crate::adding::SharedSink::new(Box::new(lanes.pop().unwrap()));
    reader.push(Batch {
        group: 0,
        ops: fixture(ws, card, area, &uid, &spec),
    });
    reader.flush_blocking(WAIT).unwrap();
    let scene = reader.read_scene().recv_timeout(WAIT).unwrap();
    let (stage, mut ends, dynamics) = lince_wire::channels().unwrap();
    let def = crate::areas::def(&spec, SIZE, None);
    let (mut runner, _, (adder, owner, item, row)) =
        lince_stage::harness::spawn_null_with(Default::default(), stage, move |s| {
            use lince_stage::shell::placements::Authority;
            let canvas = s.add_workspace();
            let view = s.add_view(0, canvas);
            s.set_camera(view, [0., 0.], 1.);
            s.set_workspace_pid(canvas, ws);
            let owner = s
                .add_item(
                    canvas,
                    Pose::flat(150., 0.),
                    [110., 110., 5.],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            s.set_item_pid(owner, area);
            s.set_owner_areas(owner, &[def]);
            let item = s
                .add_item(
                    canvas,
                    Pose::flat(-150., 0.),
                    [56., 43., 5.],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            s.set_item_pid(item, card);
            s.set_item_record(item, Some(record));
            s.set_batch_sink(Box::new(sink.clone()));
            let (mut ext, adder) = crate::adding::Ext::new(None, canvas, ws, Some(sink)).unwrap();
            ext.spaces_mut().placed(ws, canvas, Default::default());
            ext.spaces_mut().set_order(s, &[ws]);
            adder.native.attach(s);
            ((adder, owner, item, s.item_row(item).unwrap()), ext)
        })
        .unwrap();
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut ui = StageDouble::new(content, block, [800., 480.]);
    let w = ui.w();
    w.schema = crate::bus::FieldCatalogue::new(&[("quantity", crate::fields::QUANTITY)]);
    w.add_item(item, "Card", Rc::new(|_, _, _| {}));
    w.add_item(owner, "Area", Rc::new(|_, _, _| {}));
    w.items.get_mut(&item).unwrap().record = Some(record);
    w.store_patch(&Patch {
        record,
        rev: 1,
        field: crate::fields::QUANTITY,
        value: crate::bus::Value::Int(0),
    });
    w.set_ext(Rc::new(balloon::LocalIds(ids.clone())));
    crate::areas::placed(w, owner, area);
    let mut feed = crate::workspace::Feed::from_scene(
        &scene,
        ws,
        crate::commands::table(),
        dir.path().join("workspace.lingua"),
    );
    feed.placed(ws, 0, Default::default());
    let workspace = lince_workspace::Workspace::install(w, Default::default());
    let _run = crate::workspace::install(w, &workspace, feed, adder.clone());
    if case == Case::Denied {
        w.set_crossing_scope(|_| true);
    }
    assert!(adder.content(w.poster()));
    let (world, zone) = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(UiEvent::AreaOf {
                item,
                key,
                world,
                area,
            }) = ends.ui_rx.recv()
            {
                w.area_of(item, key, world, area);
                break (world, area);
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    let rules = lince_workspace::areas::changes::rules(&spec, None);
    assert!(w.set_area_rules(owner, 0, rules.clone()));
    ends.dyn_tx.send(DynCmd::SetRules {
        world,
        area: zone,
        rules: rules.map(Box::new),
    });
    let physics = lince_dynamics::spawn(
        lince_dynamics::Config {
            record_log: true,
            ..Default::default()
        },
        lince_dynamics::Links::from_wire(dynamics),
    );
    let (_keep, rx) = tokio::sync::mpsc::channel(16);
    let service = super::super::start(
        &Handle::current(),
        cell.clone(),
        adder.clone(),
        ws,
        lanes.pop().unwrap(),
        rx,
        Some(w.poster()),
        dir.path().into(),
        dir.path().join("assets"),
        None,
    )
    .unwrap();
    let (out, mut replies) = lince_wire::mailbox(64, None);
    let adapter = crate::adapter::start_with_journal(
        &Handle::current(),
        cell,
        Box::new(out),
        ids,
        None,
        lanes.pop(),
    );
    ui.pump();
    let mut txn = Box::new(lince_wire::Txn {
        turn: 1,
        ..Default::default()
    });
    txn.items.push(lince_wire::ItemUpdate {
        item,
        hit: Some(Arc::new(lince_wire::HitMap::new(vec![
            lince_wire::HitRegion::rect(
                [0., 0., 112., 86.],
                lince_wire::NodeRef(1),
                1,
                lince_wire::hit_flags::DRAG,
                lince_wire::CursorShape::Default,
            ),
        ]))),
        ..Default::default()
    });
    ends.txn_tx.send(txn);
    ends.txn_tx.flush();
    let mut enrolled = false;
    ends.dyn_tx.send(DynCmd::Explain { row, query: 1 });
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        if let Some(event) = ends.dyn_rx.recv() {
            let DynContentEvent::Influence { lines, .. } = event else {
                panic!("{case:?} unexpected event before pickup: {event:?}");
            };
            enrolled = lines.iter().any(|line| line.area == zone && !line.inside);
            if !enrolled {
                ends.dyn_tx.send(DynCmd::Explain { row, query: 1 });
            }
        }
        runner.send(StageCtl::Redraw { output: 0 });
        let (reply, answer) = mpsc::channel();
        runner.send(StageCtl::DisplayedControl {
            output: 0,
            pos: [250., 240.],
            reply,
        });
        let displayed = answer.recv_timeout(WAIT).unwrap();
        if enrolled && displayed == Some((item, lince_wire::NodeRef(1), 1)) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "The card was not ready for dragging (enrolled={enrolled}): {:?}",
            runner.probe(0)
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    if case == Case::Approved {
        let initial = inspect(&engine, ws).await;
        let denied = mutate(
            &engine,
            ws,
            initial.revision,
            api::Mutation::Move {
                placement: placement_id(&scene, card),
                workspace: initial.active_workspace,
                position: [150., 0.],
            },
        )
        .await
        .unwrap_err();
        assert!(denied.contains("Move the Record directly"), "{denied}");
        assert_eq!(reader.read_scene().recv_timeout(WAIT).unwrap(), scene);
    }
    let right = lince_wire::button::RIGHT;
    for (x, kind) in [
        (250., PointerCtl::Motion),
        (250., PointerCtl::Press { button: right }),
        (270., PointerCtl::Motion),
        (550., PointerCtl::Motion),
        (550., PointerCtl::Release { button: right }),
    ] {
        runner.send(StageCtl::Pointer {
            output: 0,
            pos: [x, 240.],
            kind,
        });
    }
    let (reply, answer) = mpsc::channel();
    runner.send(StageCtl::ItemBox { item, reply });
    let dropped = answer.recv_timeout(WAIT).unwrap();
    let mut seen = 0;
    let mut events = Vec::new();
    let mut released = None;
    let mut receipt = None;
    let check_card = |pos: WorldPos, expected_x: f64| {
        let [x, y, z] = pos.to_units();
        assert!(
            (x - expected_x).abs() <= f64::EPSILON * expected_x.abs(),
            "{case:?} expected x={expected_x}, got {x}"
        );
        assert_eq!([y, z], [0., 0.]);
    };
    let deadline = std::time::Instant::now() + WAIT;
    while std::time::Instant::now() < deadline {
        while let Some(event) = ends.dyn_rx.recv() {
            if events.len() < 8 {
                events.push(format!("{event:?}"));
            }
            if let DynContentEvent::ReviewedWrite { review, .. } = &event {
                seen += 1;
                let scene = reader.read_scene().recv_timeout(WAIT).unwrap();
                check_card(scene.placements[&card].pos, 150.);
                assert!(
                    scene
                        .settings_of(Pid::NIL)
                        .any(|(k, v)| k.starts_with("workspace.pending-crossing.")
                            && matches!(v, Value::Text(s) if s.contains(review.digest().unwrap())))
                );
                if case == Case::Revoked {
                    ui.w().invalidate_crossings();
                }
                if case == Case::Stale {
                    let data = engine
                        .act(
                            Action::PreviewAreaTransition {
                                target: uid.clone(),
                                changes: engine::area_transition::RecordChanges {
                                    quantity: Some("+=2".into()),
                                    ..Default::default()
                                },
                                constraints: Default::default(),
                            },
                            None,
                        )
                        .await
                        .unwrap()
                        .data
                        .unwrap();
                    engine
                        .act(
                            Action::ApplyAreaTransition {
                                request_id: nucleus::new_uid("area"),
                                preview: serde_json::from_value(data).unwrap(),
                            },
                            None,
                        )
                        .await
                        .unwrap();
                }
            }
            if let DynContentEvent::ReviewedRelease { emitted, .. } = &event {
                released = Some(*emitted);
            }
            ui.c.dynamics(event);
        }
        for request in std::mem::take(&mut ui.w().store.out) {
            if matches!(request, Request::Change { .. } | Request::Released { .. }) {
                adapter.requests.send(request).unwrap();
            }
        }
        ui.pump();
        while let Some(env) = replies.recv() {
            if let Body::Receipt(Receipt::Mutation { result, .. }) = env.body {
                receipt = Some(result);
            }
        }
        if let Some(emitted) = released
            && (!emitted || case == Case::Revoked || receipt.is_some())
            && !reader
                .read_scene()
                .recv_timeout(WAIT)
                .unwrap()
                .settings_of(Pid::NIL)
                .any(|(k, _)| k.starts_with("workspace.pending-"))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let saved = reader.read_scene().recv_timeout(WAIT).unwrap();
    if case == Case::Approved && seen == 1 && receipt.as_ref().is_some_and(|r| r.is_ok()) {
        let current = inspect(&engine, ws).await;
        let receipt = saved
            .settings_of(Pid::NIL)
            .find_map(|(k, _)| k.strip_prefix(history::RECEIPT))
            .unwrap()
            .to_owned();
        mutate(
            &engine,
            ws,
            current.revision,
            api::Mutation::UndoChanges { receipt },
        )
        .await
        .unwrap();
        let undo = reader.read_scene().recv_timeout(WAIT).unwrap();
        assert_eq!(undo.placements[&card].pos, scene.placements[&card].pos);
        tokio::time::sleep(Duration::from_millis(80)).await;
        while let Some(event) = ends.dyn_rx.recv() {
            assert!(!matches!(
                event,
                DynContentEvent::ReviewedWrite { .. } | DynContentEvent::Write { .. }
            ));
        }
    }
    service.abort();
    let _ = service.await;
    let report = runner.stop().unwrap();
    ends.dyn_tx.send(DynCmd::Stop);
    let physical = physics.join().unwrap();
    let commands = physical
        .logs
        .iter()
        .flat_map(|world| world.log.iter().map(|(_, cmd)| cmd.kind()))
        .collect::<Vec<_>>();
    drop(adapter);
    drop(reader);
    journal.close();
    assert_eq!(
        released,
        Some(!refused),
        "case={case:?} commands={commands:?} events={events:?} dropped={dropped:?} done={} busy={} notices={:?} saved={:?} writes={seen} receipt={receipt:?}",
        report.counters.gestures_ended,
        adder.native.busy(),
        ui.w().notices,
        saved.placements[&card].pos.to_units()
    );
    check_card(
        saved.placements[&card].pos,
        if refused { -150. } else { 150. },
    );
    assert_eq!(seen, usize::from(!refused), "{case:?}");
    assert_eq!(
        commands
            .iter()
            .filter(|&&cmd| cmd == "review" || cmd == "release")
            .copied()
            .collect::<Vec<_>>(),
        ["review", "release"],
        "{commands:?}"
    );
    assert!(
        !saved
            .settings_of(Pid::NIL)
            .any(|(k, _)| k.starts_with("workspace.pending-"))
    );
    assert_eq!(
        receipt.as_ref().is_some_and(|r| r.is_ok()),
        case == Case::Approved,
        "{receipt:?}"
    );
    let quantity = store::records::quantity(&engine.store.pool, &uid)
        .await
        .unwrap()
        .unwrap()
        .to_string();
    assert_eq!(
        quantity,
        match case {
            Case::Approved => "1",
            Case::Stale => "2",
            _ => "0",
        },
        "{case:?}"
    );
}
