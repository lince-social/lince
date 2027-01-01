mod appearance;

use super::super::{api, apply, factories};
use super::*;
use crate::adding::new_placement;
use lince_scene::{NewPlacement, NewWorkspace, PlacementValue, Value as Setting, Workspace, ZAt};

struct Desktop {
    scene: Scene,
    state: Option<api::State>,
    view: View,
    version: u64,
    interrupt: Option<Arc<AtomicBool>>,
}
impl edits::Canvas for Desktop {
    fn read(&mut self) -> Result<(View, u64, Scene), String> {
        Ok((self.view.clone(), self.version, self.scene.clone()))
    }
}
fn setup() -> (Desktop, Session) {
    let mut scene = Scene::new();
    let ws = Pid::generate();
    scene
        .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(ws, "Daily", 0),
            settings: vec![],
        })))
        .unwrap();
    let mut organ = new_placement(
        Content::Native {
            kind: crate::sync::SYNC.kind.into(),
        },
        [0., 0.],
        [520., 540.],
        "Sync Castle",
    );
    organ.workspace = ws;
    let subject = organ.pid;
    scene
        .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: organ,
            at: ZAt::Top,
            area: None,
            settings: vec![],
        })))
        .unwrap();
    let view = View {
        output: 0,
        active: Some(ws),
        selected: BTreeSet::from([subject]),
        locked: false,
    };
    let grant = Grant {
        ws,
        subject: Some(subject),
        pairing: None,
        existing: Default::default(),
        label: "Sync Castle".into(),
        editable: false,
        relation: false,
        parts: None,
        live: Arc::new(AtomicBool::new(true)),
        images: Default::default(),
        generation: Default::default(),
    };
    let mut pieces = Pieces::default();
    pieces.ids.insert("subject".into(), subject);
    let session = Session {
        grant,
        origin: edits::free(&scene, ws, Some(subject), [360., 480.]),
        pieces,
        files: Default::default(),
        inspection: None,
        inspected_generation: Some(0),
        receipts: Default::default(),
    };
    (
        Desktop {
            scene,
            view,
            version: 1,
            state: None,
            interrupt: None,
        },
        session,
    )
}
fn change(d: &mut Desktop, s: &mut Session, lib: &castles::Library, r: Value) -> Answer {
    change_with_placement(d, s, lib, r, None)
}
fn change_with_placement(
    d: &mut Desktop,
    s: &mut Session,
    lib: &castles::Library,
    mut r: Value,
    placement: Option<(Option<Pid>, crate::store::Entry)>,
) -> Answer {
    if r.get("revision").is_none() {
        r["revision"] = json!(s.inspect(&d.scene)?["revision"]);
    }
    let (reply, _rx) = tokio::sync::oneshot::channel();
    let call = WorkspaceCall {
        record: "fiote".into(),
        who: "Design".into(),
        thread: "here".into(),
        request: r,
        live: Arc::new(AtomicBool::new(true)),
        reply,
    };
    let work = Work {
        placement,
        call,
        grant: s.grant.clone(),
        generation: s.grant.generation.load(Ordering::Acquire),
    };
    let scene = d.scene.clone();
    if !s.needs_action(&work.call.request) {
        return s.save_or_replay(d, &work, &scene, lib);
    }
    let mut index = snapshot::Index::new(&scene)?;
    let before = snapshot::capture(&scene, &index, &d.view)?;
    let mut state = match d.state.clone() {
        Some(mut state) => {
            state.synchronize(before)?;
            state
        }
        None => api::State::new(before, factories::registry())?,
    };
    let before = state.snapshot.clone();
    let plan = s.prepare(&scene, &d.view, &work, &before, lib)?;
    index.items.extend(plan.created.clone());
    let request = api::Request::Mutate {
        request_id: nucleus::new_uid("request"),
        expected_revision: before.revision,
        mutation: plan.mutation.clone(),
    };
    request.validate()?;
    let api::Response::Receipt { mut receipt } = state.handle(&request)? else {
        panic!("missing receipt")
    };
    let changes = apply::plan(&scene, &mut index, &before, &state.snapshot)?;
    let mut next = scene;
    for op in changes.ops {
        next.apply(&op).map_err(|e| e.to_string())?;
    }
    next.check().unwrap();
    let index = snapshot::Index::new(&next)?;
    state.normalize_applied_snapshot(snapshot::capture(&next, &index, &d.view)?)?;
    if let Some(stop) = d.interrupt.take() {
        stop.store(false, Ordering::Release);
    }
    if !work.guard()() {
        return Err("interrupted".into());
    }
    d.scene = next;
    d.version += 1;
    state.mark_saved(&receipt.request_id)?;
    receipt.persistence = api::Persistence::Saved;
    d.state = Some(state);
    s.accept(&d.scene, &index, plan, &work, receipt, true)
}

fn add_fiote(d: &mut Desktop, at: [f64; 2]) -> Pid {
    let (items, group) = crate::fiote::placed("Xeno", vec![]);
    let id = items
        .iter()
        .find(|n| kind(&n.placement) == Some(crate::fiote::KIND))
        .unwrap()
        .placement
        .pid;
    d.scene
        .apply(&SceneOp::AddGroup {
            group: Box::new(group),
            settings: vec![],
        })
        .unwrap();
    for mut item in items {
        item.placement.workspace = d.view.active.unwrap();
        item.placement.pos = lince_scene::WorldPos::from_units([at[0], at[1], 0.]);
        d.scene
            .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: item.placement,
                at: ZAt::Top,
                area: item.area,
                settings: item.settings,
            })))
            .unwrap();
    }
    id
}

#[test]
fn background_graph_leaves_room_for_sketches_and_store_placements() {
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let ws = s.grant.ws;
    let anchor = add_fiote(&mut d, [1400., 80.]);
    let before = edits::free(&d.scene, ws, None, [360., 480.]);
    let mut background = crate::fixtures::scene_batches(&[], 1)
        .into_iter()
        .flat_map(|batch| batch.ops)
        .find_map(|op| match op {
            SceneOp::AddPlacement(item)
                if item.settings.iter().any(|(k, v)| {
                    k.as_ref() == "area.layout"
                        && matches!(v, Setting::Text(text) if text.as_ref() == "relation")
                }) =>
            {
                Some(item)
            }
            _ => None,
        })
        .unwrap();
    background.placement.workspace = ws;
    d.scene.apply(&SceneOp::AddPlacement(background)).unwrap();
    assert_eq!(edits::free(&d.scene, ws, None, [360., 480.]), before);
    let request = json!({"op":"place","name":"Demeter","request_id":"beside"});
    let entry = edits::store_entry(&request).unwrap();
    let placed =
        change_with_placement(&mut d, &mut s, &lib, request, Some((Some(anchor), entry))).unwrap();
    assert_eq!(placed["placed"]["x"], 2232.);
    assert_eq!(placed["placed"]["y"], 80.);
}

#[test]
fn store_sands_follow_the_requested_direction_even_when_blocked() {
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    for (side, axis, sign) in [
        ("left", 0, -1.),
        ("right", 0, 1.),
        ("above", 1, -1.),
        ("below", 1, 1.),
    ] {
        let (mut d, mut s) = setup();
        let origin = [5000., -5000.];
        let anchor = add_fiote(&mut d, origin);
        let mut previous = 0.;
        for id in ["first", "second"] {
            let request = json!({"op":"place","name":"Square Sand","side":side,"request_id":id});
            let entry = edits::store_entry(&request).unwrap();
            let result =
                change_with_placement(&mut d, &mut s, &lib, request, Some((Some(anchor), entry)))
                    .unwrap();
            assert_eq!(result["verified"], true);
            assert_eq!(result["placed"]["side"], side);
            let point = [
                result["placed"]["x"].as_f64().unwrap(),
                result["placed"]["y"].as_f64().unwrap(),
            ];
            assert_eq!(point[1 - axis], origin[1 - axis]);
            let distance = sign * (point[axis] - origin[axis]);
            assert!(distance >= previous + entry.size[axis] as f64);
            previous = distance;
        }
    }
}

#[test]
fn nearby_layout_then_a_scoped_protein_change_preserves_the_existing_graph() {
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let anchor = add_fiote(&mut d, [100., 200.]);
    let ws = s.grant.ws;
    let entry = edits::store_entry(&json!({"name":"Relation Sand"})).unwrap();
    let mut graph = crate::store::single_item(&entry);
    graph.placement.workspace = ws;
    graph.placement.pos = lince_scene::WorldPos::from_units([1200., 200., 0.]);
    graph.placement.natural = [800., 700.];
    let id = graph.placement.pid;
    graph.settings.push((
        "area.layout-choice".into(),
        Setting::Text("preserved".into()),
    ));
    d.scene
        .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: graph.placement,
            at: ZAt::Top,
            area: graph.area,
            settings: graph.settings,
        })))
        .unwrap();
    let before = d.scene.placements[&id].clone();
    let count = d.scene.placements.len();
    let graph_id = placement_id(&d.scene, id);
    let layout = nearby(&d.scene, ws, Some(anchor)).unwrap();
    assert_eq!(layout["relative_to"], "conversation");
    let row = layout["nearby"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["placement"] == graph_id)
        .unwrap();
    assert_eq!(row["x"], 1100.);
    assert_eq!(row["y"], 0.);
    assert_eq!(row["kind"], entry.kind);
    assert!(!layout.to_string().contains("preserved"));
    let choice = candidates(&d.scene, &d.view, ws, Some(&graph_id))
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(choice.pid, id);
    assert!(choice.relation);
    assert_eq!(
        candidates(&d.scene, &d.view, ws, Some("Relation Sand")).unwrap()[0].pid,
        id
    );
    let query = json!({"source":"record","where":[{"slug_eq":"personal"}],"fields":["uid","head"],"limit":12});
    let edit =
        json!({"op":"edit","protein":"personal","resolved_query":query,"request_id":"graph"});
    assert!(change(&mut d, &mut s, &lib, edit.clone()).is_err());
    s.grant.subject = Some(id);
    s.grant.relation = choice.relation;
    assert!(s.grant.permits(&edit));
    assert!(s.grant.permits(&json!({"op":"undo"})));
    for request in [
        json!({"op":"edit","pieces":[{"id":"extra","kind":"note"}]}),
        json!({"op":"edit","protein":"personal","pieces":[]}),
        json!({"op":"view"}),
        json!({"op":"place"}),
        json!({"op":"add"}),
        json!({"op":"save"}),
    ] {
        assert!(!s.grant.permits(&request));
    }
    s.pieces.ids.insert("subject".into(), id);
    let old = super::super::setting(&d.scene, id, crate::records::AREA_PROTEIN)
        .unwrap()
        .to_owned();
    let mut stale = edit.clone();
    stale["revision"] = s.inspect(&d.scene).unwrap()["revision"].clone();
    d.scene
        .apply(&SceneOp::Setting {
            pid: id,
            key: "area.layout-choice".into(),
            value: Some(Setting::Text("updated".into())),
        })
        .unwrap();
    assert!(change(&mut d, &mut s, &lib, stale).is_err());
    let answer = change(&mut d, &mut s, &lib, edit).unwrap();
    assert_eq!(answer["verified"], true);
    assert_eq!(answer["protein"], "personal");
    assert_eq!(d.scene.placements.len(), count);
    assert_eq!(d.scene.placements[&id], before);
    assert_eq!(
        super::super::setting(&d.scene, id, "area.layout-choice"),
        Some("updated")
    );
    let raw = super::super::setting(&d.scene, id, crate::records::AREA_PROTEIN).unwrap();
    assert_eq!(serde_json::from_str::<Value>(raw).unwrap(), query);
    change(
        &mut d,
        &mut s,
        &lib,
        json!({"op":"undo","receipt":"graph","request_id":"revert"}),
    )
    .unwrap();
    assert_eq!(
        super::super::setting(&d.scene, id, crate::records::AREA_PROTEIN),
        Some(old.as_str())
    );
    d.scene
        .apply(&SceneOp::Setting {
            pid: id,
            key: "backend.area".into(),
            value: Some(Setting::Bool(true)),
        })
        .unwrap();
    assert!(
        !nearby(&d.scene, ws, Some(anchor))
            .unwrap()
            .to_string()
            .contains(&graph_id)
    );
    assert!(candidates(&d.scene, &d.view, ws, Some(&graph_id)).is_err());
}

#[test]
fn a_reviewed_orbit_without_a_sender_preserves_its_position_and_query() {
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let query = json!({
        "source":"record","where":[{"all":[{"under":{"record":"workspace-examples","kind":"c_01JA0000000000000000000101","include_self":true}}]}],
        "fields":["uid","slug","head","quantity","kind","links"],
        "include":{"links":{"kinds":["*"],"direction":"both","depth":1},"trail_root":"workspace-examples"},
        "limit":1000
    });
    let request = json!({
        "op":"place","name":"Relation Sand","x":-2400.5,"y":-125.25,
        "protein":"workspace-lince","resolved_query":query,
        "request_id":"orbit","revision":s.revision(&d.scene)
    });
    let entry = edits::store_entry(&request).unwrap();
    let result =
        change_with_placement(&mut d, &mut s, &lib, request.clone(), Some((None, entry))).unwrap();
    assert_eq!(result["verified"], true);
    assert_eq!(result["placed"]["protein"], "workspace-lince");
    assert!(result["placed"].get("side").is_none());
    let id = *s.pieces.placed.first().unwrap();
    let graph = &d.scene.placements[&id];
    assert_eq!(graph.pos.to_units(), [-2400.5, -125.25, 0.]);
    assert!(crate::store::store_relation(&d.scene, id));
    assert!(matches!(graph.content, Content::Area));
    assert_eq!(d.scene.areas[&id].shape, lince_scene::Shape::Ellipse);
    assert!(
        d.scene
            .settings
            .contains_key(&(id, crate::areas::ORBIT.into()))
    );
    let raw = super::super::setting(&d.scene, id, crate::records::AREA_PROTEIN).unwrap();
    assert_eq!(serde_json::from_str::<Value>(raw).unwrap(), query);
    let replay = change(&mut d, &mut s, &lib, request).unwrap();
    assert_eq!(replay["placement_current"], true);
    assert_eq!(replay["placed"], result["placed"]);
    assert_eq!(s.pieces.placed.len(), 1);
    assert_eq!(
        change(
            &mut d,
            &mut s,
            &lib,
            json!({"op":"undo","receipt":"orbit","request_id":"remove"})
        )
        .unwrap()["verified"],
        true
    );
    assert!(!d.scene.placements.contains_key(&id));
}

#[test]
fn demeter_uses_the_sender_not_the_selected_castle_and_only_after_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let selected = s.grant.subject.unwrap();
    let anchor = add_fiote(&mut d, [-1100., 80.]);
    let turn = access::TurnContext {
        ws: s.grant.ws,
        selected: d.scene.placements.keys().copied().collect(),
        conversation: Some(anchor),
    };
    assert_eq!(
        selected_subjects(&d.scene, turn),
        BTreeSet::from([selected])
    );
    let request = json!({"op":"place","name":"Demeter sand","request_id":"place1",
        "revision":s.revision(&d.scene)});
    let entry = edits::store_entry(&request).unwrap();
    assert_eq!(entry, crate::demeter::ENTRY);
    let before = d.scene.placements.clone();
    assert!(change(&mut d, &mut s, &lib, request.clone()).is_err());
    assert!(
        change_with_placement(
            &mut d,
            &mut s,
            &lib,
            request.clone(),
            Some((Some(selected), entry))
        )
        .is_err()
    );
    assert!(
        change_with_placement(
            &mut d,
            &mut s,
            &lib,
            request.clone(),
            Some((Some(anchor), crate::fiote::ENTRY))
        )
        .is_err()
    );
    assert_eq!(before, d.scene.placements);
    let result = change_with_placement(
        &mut d,
        &mut s,
        &lib,
        request.clone(),
        Some((Some(anchor), entry)),
    )
    .unwrap();
    assert_eq!(result["verified"], true);
    assert_eq!(result["placed"]["name"], "Demeter Castle");
    assert_eq!(s.pieces.placed.len(), 1);
    let id = *s.pieces.placed.first().unwrap();
    let placed = &d.scene.placements[&id];
    assert_eq!(kind(placed), Some(crate::demeter::KIND));
    assert_eq!(placed.natural, entry.size);
    assert_eq!(placed.pos.to_units(), [636., 80., 0.]);
    assert!(!s.pieces.ids.values().any(|p| *p == id));
    assert_eq!(
        change(&mut d, &mut s, &lib, request.clone()).unwrap()["placement_current"],
        true
    );
    assert_eq!(d.scene.placements.len(), before.len() + 1);
    let (_, Setting::Text(raw)) = d
        .scene
        .settings_of(id)
        .find(|(key, _)| key.as_ref() == crate::demeter::STATE_KEY)
        .unwrap()
    else {
        panic!("missing Demeter editor");
    };
    let mut editor: Value = serde_json::from_str(raw).unwrap();
    editor["tab"] = json!("Foods");
    d.scene
        .apply(&SceneOp::Setting {
            pid: id,
            key: crate::demeter::STATE_KEY.into(),
            value: Some(Setting::Text(editor.to_string().into())),
        })
        .unwrap();
    assert_eq!(
        change(&mut d, &mut s, &lib, request.clone()).unwrap()["placement_current"],
        true
    );
    let undo = json!({"op":"undo","receipt":"place1","request_id":"remove1"});
    assert_eq!(
        change(&mut d, &mut s, &lib, undo).unwrap()["verified"],
        true
    );
    assert!(s.pieces.placed.is_empty());
    assert!(change(&mut d, &mut s, &lib, request).is_err());
    assert_eq!(before, d.scene.placements);
}

#[test]
fn native_placement_is_exact_and_undo_preserves_manual_changes() {
    for name in ["Dem", "Xeno", "nonexistent Castle", "kanban"] {
        assert!(edits::store_entry(&json!({"name":name})).is_err());
    }
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let anchor = add_fiote(&mut d, [1400., 80.]);
    let request = json!({"op":"place","name":"Demeter","request_id":"place1"});
    let entry = edits::store_entry(&request).unwrap();
    change_with_placement(&mut d, &mut s, &lib, request, Some((Some(anchor), entry))).unwrap();
    let id = *s.pieces.placed.first().unwrap();
    let item = d.scene.placements.get_mut(&id).unwrap();
    assert_eq!(item.pos.to_units(), [2232., 80., 0.]);
    item.natural[0] += 100.;
    let undo = json!({"op":"undo","receipt":"place1","request_id":"remove1"});
    assert!(change(&mut d, &mut s, &lib, undo).is_err());
    assert_eq!(d.scene.placements[&id].natural[0], entry.size[0] + 100.);

    d.scene.placements.get_mut(&id).unwrap().natural = entry.size;
    let (_, Setting::Text(raw)) = d
        .scene
        .settings_of(id)
        .find(|(key, _)| key.as_ref() == crate::demeter::STATE_KEY)
        .unwrap()
    else {
        panic!("missing initial editor");
    };
    let mut editor: Value = serde_json::from_str(raw).unwrap();
    editor["tab"] = json!("Foods");
    let navigation = Setting::Text(editor.to_string().into());
    editor["search"] = json!("oats");
    let edit = Setting::Text(editor.to_string().into());
    d.scene
        .apply(&SceneOp::Setting {
            pid: id,
            key: crate::demeter::STATE_KEY.into(),
            value: Some(edit.clone()),
        })
        .unwrap();
    let undo = json!({"op":"undo","receipt":"place1","request_id":"remove2"});
    let error = change(&mut d, &mut s, &lib, undo).unwrap_err();
    assert!(error.contains("Keep their edits"));
    assert!(d.scene.settings_of(id).any(|(_, v)| v == &edit));

    d.scene
        .apply(&SceneOp::Setting {
            pid: id,
            key: crate::demeter::STATE_KEY.into(),
            value: Some(navigation),
        })
        .unwrap();
    let undo = json!({"op":"undo","receipt":"place1","request_id":"remove3"});
    change(&mut d, &mut s, &lib, undo).unwrap();
    assert!(!d.scene.placements.contains_key(&id));
    assert!(d.scene.placements.contains_key(&anchor));
}

#[test]
fn a_new_sketch_stays_beside_the_centre_castle_and_copies_use_free_space() {
    let (mut d, s) = setup();
    let ws = s.grant.ws;
    let centre = s.grant.subject.unwrap();
    d.scene.placements.get_mut(&centre).unwrap().natural = [880., 660.];
    let size = [360., 480.];
    assert_eq!(edits::free(&d.scene, ws, None, size), [636., 0.]);
    assert_eq!(edits::free(&d.scene, ws, Some(centre), size), [652., 0.]);
    let mut card = new_placement(
        Content::Native {
            kind: sands::EDITABLE.into(),
        },
        [636., 0.],
        [280., 112.],
        "Note",
    );
    card.workspace = ws;
    d.scene
        .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: card,
            at: ZAt::Top,
            area: None,
            settings: vec![],
        })))
        .unwrap();
    assert_eq!(edits::free(&d.scene, ws, None, size), [-636., 0.]);
    let camera = &mut d.scene.workspaces.get_mut(&ws).unwrap().cameras.flat;
    camera.centre = lince_scene::WorldPos::from_units([2100., 500., 0.]);
    assert_eq!(edits::free(&d.scene, ws, None, size), [2100., 500.]);
}

#[test]
fn paired_buttons_are_ordinary_pieces_and_do_not_steal_another_id() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let before = s.inspect(&d.scene).unwrap();
    let note = json!({"id":"tea","kind":"note","text":"Tea","button":"Buy tea"});
    for pieces in [
        json!([{"id":"tea","kind":"note","button":" "}]),
        json!([{"id":"tea","kind":"square","button":"Buy tea"}]),
        json!([note,{"id":"duplicate","kind":"square","target":"tea","text":"Done"}]),
        json!([note,{"id":"extra","kind":"text","x":20}]),
        json!(
            (0..25)
                .map(|i| json!({"id":format!("i{i}"),"kind":"note","button":"Hide"}))
                .collect::<Vec<_>>()
        ),
    ] {
        assert!(
            change(
                &mut d,
                &mut s,
                &library,
                json!({"op":"edit","request_id":"try","pieces":pieces})
            )
            .is_err()
        );
        assert_eq!(s.inspect(&d.scene).unwrap(), before);
    }
    let made = change(
        &mut d,
        &mut s,
        &library,
        json!({
            "op":"edit","request_id":"card","pieces":[
                note, {"id":"tea_button","kind":"text","text":"Friday","button":"Details"}
            ]
        }),
    )
    .unwrap();
    let pieces = made["pieces"].as_array().unwrap();
    assert_eq!(s.sketch().len(), 4);
    for (label, target, editable) in [("Buy tea", "tea", true), ("Details", "tea_button", false)] {
        let button = pieces.iter().find(|p| p["text"] == label).unwrap();
        let item = pieces.iter().find(|p| p["id"] == target).unwrap();
        assert_eq!(button["kind"], "square");
        assert_eq!(button["target"], target);
        assert_eq!(button["group"], item["group"]);
        assert_eq!(item["user_can_type"], editable);
    }
}

#[test]
fn a_second_inspection_does_not_authorize_restoring_old_note_text() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let original = change(
        &mut d,
        &mut s,
        &library,
        json!({
            "op":"edit","request_id":"list","pieces":[
                {"id":"milk","kind":"note","text":"Milk"},
                {"id":"fruit","kind":"note","text":"Apples"},
                {"id":"buy","kind":"square","target":"fruit","text":"Buy apples"}
            ]
        }),
    )
    .unwrap();
    let pid = s.pieces.ids["milk"];
    let mut note = sands::sand_def(sands::EDITABLE, &saved(&d.scene, pid).unwrap().settings);
    note.areas[0].text = "Oat milk".into();
    let (key, value) = sands::sand_settings(&note)
        .into_iter()
        .find(|(k, _)| &**k == sands::key::AREAS)
        .unwrap();
    d.scene
        .apply(&SceneOp::Setting {
            pid,
            key,
            value: Some(value),
        })
        .unwrap();
    let current = s.inspect(&d.scene).unwrap();
    assert_ne!(current["revision"], original["revision"]);
    let piece = |v: &Value, id: &str| {
        v["pieces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(piece(&current, "milk")["edited_since_write"], true);
    let mut edit = json!({"op":"edit","request_id":"rename","revision":current["revision"],"pieces":[
        {"id":"fruit","text":"Pears"},
        {"id":"buy","text":"Buy pears"},
        {"id":"milk","text":"Milk"}
    ]});
    let why = change(&mut d, &mut s, &library, edit.clone()).unwrap_err();
    assert!(why.contains("edited_since_write") && !why.contains("Oat milk"));
    assert_eq!(s.inspect(&d.scene).unwrap(), current);
    edit["pieces"].as_array_mut().unwrap().pop();
    let renamed = change(&mut d, &mut s, &library, edit).unwrap();
    assert_eq!(piece(&renamed, "fruit")["text"], "Pears");
    assert_eq!(piece(&renamed, "buy")["text"], "Buy pears");
    assert_eq!(piece(&renamed, "buy")["target"], "fruit");
    assert_eq!(piece(&renamed, "milk")["text"], "Oat milk");
    assert_eq!(piece(&renamed, "milk")["edited_since_write"], true);
    let mut replace = json!({"op":"edit","request_id":"replace","pieces":[
        {"id":"milk","text":"Tea","from_text":"Milk"}
    ]});
    assert!(change(&mut d, &mut s, &library, replace.clone()).is_err());
    replace["pieces"][0]["from_text"] = "Oat milk".into();
    let done = change(&mut d, &mut s, &library, replace).unwrap();
    assert_eq!(piece(&done, "milk")["text"], "Tea");
    assert!(piece(&done, "milk").get("edited_since_write").is_none());
}

#[test]
fn a_missing_toggle_target_can_be_fixed_in_one_retry_without_partial_edits() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let before = s.inspect(&d.scene).unwrap();
    let mut request = json!({
        "op": "edit", "request_id": "make", "revision": before["revision"],
        "pieces": [
            {"kind":"note","id":"message","text":"Call Nora"},
            {"kind":"square","id":"button","text":"Details","target":"detail"}
        ]
    });
    let error = change(&mut d, &mut s, &library, request.clone()).unwrap_err();
    assert!(error.contains("Retry the whole edit") && error.contains("id matches the target"));
    assert_eq!(s.inspect(&d.scene).unwrap(), before);
    assert!(s.receipts.is_empty() && d.scene.groups.is_empty());
    assert_eq!(d.scene.placements.len(), 1);

    request["pieces"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"text","id":"detail","text":"Friday"}));
    let made = change(&mut d, &mut s, &library, request).unwrap();
    assert_eq!(made["verified"], true);
    assert_eq!(s.sketch().len(), 3);
    assert_eq!(s.receipts.len(), 1);
    assert!(
        made["pieces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|piece| { piece["id"] == "button" && piece["target"] == "detail" })
    );
}

#[test]
fn the_words_on_a_label_may_contain_spaces_even_when_its_id_cannot() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let before = s.inspect(&d.scene).unwrap();
    let error = change(
        &mut d,
        &mut s,
        &library,
        json!({
            "op":"edit","request_id":"travel","pieces":[
                {"id":"flight","kind":"square","text":"Flight","target":"Gate 12"},
                {"id":"Gate 12","kind":"text","text":"Gate 12"}
            ]
        }),
    )
    .unwrap_err();
    assert!(error.contains("without spaces in target") && error.contains("spaces in text"));
    assert_eq!(s.inspect(&d.scene).unwrap(), before);
    assert!(s.receipts.is_empty() && d.scene.groups.is_empty());
}

#[test]
fn two_new_buttons_can_name_their_own_fixed_labels_by_the_exact_words() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let made = change(
        &mut d,
        &mut s,
        &library,
        json!({
            "op":"edit","request_id":"travel","pieces":[
                {"id":"note","kind":"note","text":"Lisbon"},
                {"id":"flight","kind":"square","text":"Flight","target":"Gate 12"},
                {"id":"gate12","kind":"text","text":"Gate 12"},
                {"id":"hotel","kind":"square","text":"Hotel","target":"Room 4"},
                {"id":"room4","kind":"text","text":"Room 4"}
            ]
        }),
    )
    .unwrap();
    assert_eq!(made["verified"], true);
    assert_eq!(s.receipts.len(), 1);
    let pieces = made["pieces"].as_array().unwrap();
    for (button, target) in [("flight", "gate12"), ("hotel", "room4")] {
        let linked = pieces.iter().find(|p| p["id"] == button).unwrap();
        assert_eq!(linked["target"], target);
    }
}

#[test]
fn a_button_cannot_guess_between_labels_or_use_another_group_or_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let before = s.inspect(&d.scene).unwrap();
    for (target, labels) in [
        (
            "Gate 12",
            json!([
                {"id":"a","kind":"text","text":"Gate 12","group":"g"},
                {"id":"b","kind":"text","text":"Gate 12","group":"g"}
            ]),
        ),
        (
            "Gate 12",
            json!([{"id":"a","kind":"text","text":"Gate 12","group":"other"}]),
        ),
        (
            "Gate 12",
            json!([{"id":"a","kind":"note","text":"Gate 12","group":"g"}]),
        ),
        (
            "Gate 12",
            json!([{"id":"a","kind":"text","text":"Gate 123","group":"g"}]),
        ),
        (
            "missing",
            json!([{"id":"a","kind":"text","text":"missing","group":"g"}]),
        ),
    ] {
        let mut pieces = labels.as_array().unwrap().clone();
        pieces.push(json!({
            "id":"flight","kind":"square","group":"g","text":"Flight","target":target
        }));
        let request = json!({"op":"edit","request_id":"travel","pieces":pieces});
        let error = change(&mut d, &mut s, &library, request).unwrap_err();
        assert!(error.contains("id matches the target"), "{error}");
        assert_eq!(s.inspect(&d.scene).unwrap(), before);
        assert!(s.receipts.is_empty() && d.scene.groups.is_empty());
    }
}

#[test]
fn linked_squares_need_a_visible_label_before_the_card_reaches_the_canvas() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let before = s.inspect(&d.scene).unwrap();
    let mut request = json!({
        "op":"edit", "request_id":"card", "revision":before["revision"],
        "pieces":[
            {"kind":"note","id":"note_call_nora","text":"Call Nora"},
            {"kind":"text","id":"detail","text":"Next review on Friday"},
            {"kind":"square","id":"button","target":"detail"}
        ]
    });
    for label in [None, Some("   ")] {
        if let Some(label) = label {
            request["pieces"][2]["text"] = json!(label);
        }
        let error = change(&mut d, &mut s, &library, request.clone()).unwrap_err();
        assert!(error.contains("visible label") && error.contains("square's text"));
        assert_eq!(s.inspect(&d.scene).unwrap(), before);
        assert!(s.receipts.is_empty() && d.scene.groups.is_empty());
    }
    request["pieces"][2]["text"] = json!("Details");
    let made = change(&mut d, &mut s, &library, request).unwrap();
    assert_eq!(made["verified"], true);
    assert_eq!(s.sketch().len(), 3);
    let labelled = s.inspect(&d.scene).unwrap();
    let mut clear = json!({
        "op":"edit", "request_id":"clear", "revision":made["revision"],
        "pieces":[{"id":"button","text":""}]
    });
    let error = change(&mut d, &mut s, &library, clear.clone()).unwrap_err();
    assert!(error.contains("visible label"));
    assert_eq!(s.inspect(&d.scene).unwrap(), labelled);
    clear["pieces"][0]["target"] = json!("");
    let plain = change(&mut d, &mut s, &library, clear).unwrap();
    let relink = json!({
        "op":"edit", "request_id":"relink", "revision":plain["revision"],
        "pieces":[{"id":"button","target":"detail"}]
    });
    let error = change(&mut d, &mut s, &library, relink).unwrap_err();
    assert!(error.contains("visible label"));
}

#[test]
fn adding_a_copy_preserves_the_original_piece_and_group_names() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    change(
        &mut d,
        &mut s,
        &library,
        json!({"op":"edit","request_id":"make","pieces":[
            {"kind":"note","id":"copy_3","group":"copy_group_1","text":"Buy apples"},
            {"kind":"square","id":"toggle","text":"Toggle note","group":"copy_group_1","target":"copy_3"}
        ]}),
    )
    .unwrap();
    let note = s.pieces.ids["copy_3"];
    let group = s.pieces.groups["copy_group_1"];
    change(
        &mut d,
        &mut s,
        &library,
        json!({"op":"save","request_id":"save","name":"Shopping","group":"copy_group_1"}),
    )
    .unwrap();
    change(
        &mut d,
        &mut s,
        &library,
        json!({"op":"add","request_id":"add","name":"Shopping"}),
    )
    .unwrap();
    assert_eq!(s.sketch().len(), 4);
    assert_eq!(s.pieces.ids["copy_3"], note);
    assert_eq!(s.pieces.groups.len(), 2);
    assert_eq!(s.pieces.groups["copy_group_1"], group);
}

#[test]
fn fiote_checks_the_saved_source_when_a_copy_repeats_the_group() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    change(
        &mut d,
        &mut s,
        &library,
        json!({"op":"edit","request_id":"make","pieces":[
            {"kind":"note","id":"note","group":"sketch","text":"Call Nora on Monday"},
            {"kind":"note","id":"second","group":"other","text":"Unrelated"}
        ]}),
    )
    .unwrap();
    let saved = change(
        &mut d,
        &mut s,
        &library,
        json!({"op":"save","request_id":"save","name":"Nora plan","group":"sketch"}),
    )
    .unwrap();
    let before = d.version;
    let mut copy = saved["if_copy_requested"].clone();
    copy["request_id"] = "copy".into();
    for group in [json!("other"), json!("missing"), Value::Null] {
        copy["group"] = group;
        let error = change(&mut d, &mut s, &library, copy.clone()).unwrap_err();
        assert!(error.contains("does not match the saved Castle"), "{error}");
        assert_eq!(d.version, before);
        assert_eq!(s.sketch().len(), 2);
    }
    copy["group"] = "sketch".into();
    let copied = change(&mut d, &mut s, &library, copy.clone()).unwrap();
    assert_eq!(copied["verified"], true);
    assert_eq!(s.sketch().len(), 3);
    let after = d.version;
    let replay = change(&mut d, &mut s, &library, copy).unwrap();
    assert_eq!(replay["replayed"], true);
    assert_eq!(d.version, after);
}

#[test]
fn a_card_without_coordinates_has_real_rows_and_a_reusable_group() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    assert!(s.sketch().is_empty());
    let revision = s.inspect(&d.scene).unwrap()["revision"].clone();
    let request = json!({"op":"edit","request_id":"make","revision":revision,"pieces":[
        {"kind":"note","id":"call","text":"Call Nora"},
        {"kind":"text","id":"when","text":"Next review on Friday"},
        {"kind":"square","id":"toggle","text":"Details","target":"when"}
    ]});
    let made = change(&mut d, &mut s, &library, request.clone()).unwrap();
    assert_eq!(made["verified"], true);
    let pieces = made["pieces"].as_array().unwrap();
    let find = |id: &str| pieces.iter().find(|p| p["id"] == id).unwrap();
    assert_eq!(find("subject")["fiote_can_edit"], false);
    for (id, kind) in [("call", "note"), ("when", "text"), ("toggle", "square")] {
        let piece = find(id);
        assert_eq!(piece["kind"], kind);
        assert_eq!(piece["fiote_can_edit"], true);
        assert_eq!(piece["user_can_type"], kind == "note");
    }
    assert_eq!(find("toggle")["target"], "when");
    let style =
        super::super::setting(&d.scene, s.pieces.ids["toggle"], crate::theme::ITEM_KEY).unwrap();
    assert!(
        crate::theme::tokens_of(style)
            .unwrap()
            .0
            .contains_key(&lince_controls::theme::Token::SandBackground)
    );
    assert!(find("subject")["group"].is_null());
    assert_eq!(s.sketch().len(), 3);
    assert!(!s.sketch().contains(&s.pieces.ids["subject"]));
    for (id, y) in [("call", -72.), ("when", 28.), ("toggle", 100.)] {
        assert_eq!(find(id)["x"], 0.);
        assert_eq!(find(id)["y"], y);
        assert_eq!(find(id)["group"], "sketch");
    }
    let again = change(&mut d, &mut s, &library, request).unwrap();
    assert_eq!(again["replayed"], true);
    assert_eq!(again["pieces"], made["pieces"]);
    let saved = change(
        &mut d,
        &mut s,
        &library,
        json!({"op":"save","request_id":"save","group":"sketch","name":"Weekly review"}),
    )
    .unwrap();
    assert_eq!(saved["count"], 3);
    assert_eq!(saved["name"], "Weekly review");
    assert!(saved.get("file").is_none());
    let before = d.version;
    let error = change(
        &mut d,
        &mut s,
        &library,
        json!({"op":"add","request_id":"wrong","name":"Weekly review copy"}),
    )
    .unwrap_err();
    assert!(error.contains(r#""Weekly review""#));
    assert_eq!(d.version, before);
    let mut copy = saved["if_copy_requested"].clone();
    assert_eq!(
        copy,
        json!({"op":"add","name":"Weekly review","revision":saved["revision"]})
    );
    copy["request_id"] = "copy".into();
    change(&mut d, &mut s, &library, copy).unwrap();
    let reopened =
        lince_journal::snapshot::decode(&lince_journal::snapshot::encode(&d.scene, 0, 0))
            .unwrap()
            .scene;
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for p in reopened.placements.values() {
        if let Some(group) = p.group {
            groups.entry(group).or_default().push(p.pos.to_units()[1]);
        }
    }
    assert_eq!(groups.len(), 2);
    assert_eq!(s.sketch().len(), 6);
    for ys in groups.values_mut() {
        ys.sort_by(f64::total_cmp);
        assert_eq!(ys.len(), 3);
        assert_eq!(ys[1] - ys[0], 100.);
        assert_eq!(ys[2] - ys[1], 72.);
    }
    change(
        &mut d,
        &mut s,
        &library,
        json!({"op":"undo","request_id":"remove-copy","receipt":"copy"}),
    )
    .unwrap();
    assert_eq!(
        s.sketch(),
        ["call", "toggle", "when"].map(|id| s.pieces.ids[id])
    );
}

#[test]
fn an_automatic_list_keeps_each_button_with_its_note_even_across_columns() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    for (title, wraps) in [(56, false), (100, true)] {
        let (mut d, mut s) = setup();
        change(
            &mut d,
            &mut s,
            &library,
            json!({
                "op":"edit","request_id":"shopping","pieces":[
                    {"kind":"text","id":"title","text":"Shopping","height":title},
                    {"kind":"note","id":"milk","text":"Milk"},
                    {"kind":"note","id":"apples","text":"Apples"},
                    {"kind":"square","id":"second","text":"Buy","target":"apples"},
                    {"kind":"square","id":"first","text":"Buy","target":"milk"}
                ]
            }),
        )
        .unwrap();
        let at = |id: &str| d.scene.placements[&s.pieces.ids[id]].pos.to_units();
        for (note, button) in [("milk", "first"), ("apples", "second")] {
            assert_eq!(at(note)[0], at(button)[0]);
            assert_eq!(at(button)[1] - at(note)[1], 112. / 2. + 16. + 56. / 2.);
        }
        assert_eq!(at("milk")[0] < at("apples")[0], wraps);
        if !wraps {
            assert_eq!(at("milk")[0], at("apples")[0]);
            assert!(at("first")[1] < at("apples")[1]);
        }
    }
}

#[test]
fn a_list_with_explicit_positions_keeps_its_requested_order_and_spacing() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    change(&mut d, &mut s, &library, json!({
        "op":"edit","request_id":"positioned","pieces":[
            {"kind":"note","group":"list","id":"milk","x":0,"y":-90,"text":"Milk"},
            {"kind":"note","group":"list","id":"apples","x":0,"y":90,"text":"Apples"},
            {"kind":"square","group":"list","id":"first","x":240,"y":-90,"text":"Buy","target":"milk"},
            {"kind":"square","group":"list","id":"second","x":240,"y":90,"text":"Buy","target":"apples"}
        ]
    })).unwrap();
    let at = |id: &str| d.scene.placements[&s.pieces.ids[id]].pos.to_units();
    for (note, button) in [("milk", "first"), ("apples", "second")] {
        assert_eq!(at(note)[1], at(button)[1]);
        assert_eq!(at(button)[0] - at(note)[0], 240.);
    }
}

#[test]
fn automatic_rows_wrap_and_leave_earlier_components_and_explicit_coordinates_alone() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    for id in ["first", "second"] {
        change(
            &mut d,
            &mut s,
            &library,
            json!({"op":"edit","request_id":id,"pieces":[
                {"kind":"note","id":format!("{id}_a"),"width":160,"height":256},
                {"kind":"text","id":format!("{id}_b"),"width":120,"height":256}
            ]}),
        )
        .unwrap();
    }
    assert_ne!(s.pieces.groups["sketch"], s.pieces.groups["sketch-2"]);
    let mut positions: Vec<[f64; 3]> = Vec::new();
    for id in ["first_a", "first_b", "second_a", "second_b"] {
        let p = &d.scene.placements[&s.pieces.ids[id]];
        let [x, y, _] = p.pos.to_units();
        let width = f64::from(p.natural[0]);
        for &[left, top, other] in &positions {
            assert!((x - left).abs() >= (width + other) / 2. + 16. || (y - top).abs() >= 272.);
        }
        positions.push([x, y, width]);
    }
    let pin = change(
        &mut d,
        &mut s,
        &library,
        json!({"op":"edit","request_id":"pin","pieces":[
            {"kind":"text","id":"placed","x":13,"y":340},
            {"id":"first_a","text":"Edited"}
        ]}),
    )
    .unwrap();
    let placed = pin["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "placed")
        .unwrap();
    assert!(placed["group"].is_null());
    assert_eq!(placed["x"], 13.);
    assert_eq!(placed["y"], 340.);
    assert_eq!(
        d.scene.placements[&s.pieces.ids["first_a"]].pos.to_units()[1],
        positions[0][1]
    );
}

#[test]
fn conversation_edits_notes_saves_and_adds_an_independent_castle() {
    use lince_controls::theme::{Token, TokenValue};

    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let selection = d.view.selected.clone();
    let original = d.scene.placements.clone();
    let make = json!({"op":"edit","request_id":"make","pieces":[
        {"kind":"note","id":"first","text":"Two routes","x":0,"y":-180},
        {"kind":"note","id":"second","text":"Label the next step","x":0,"y":-40},
        {"kind":"text","id":"title","text":"Add contact","x":0,"y":80,"tone":"paper","group":"entry"},
        {"kind":"square","id":"scan","text":"Scan","x":0,"y":144,"target":"camera","tone":"accent","group":"entry"},
        {"kind":"text","id":"camera","text":"Camera number","x":0,"y":216,"group":"entry"}]});
    let r = change(&mut d, &mut s, &library, make).unwrap();
    assert_eq!(r["verified"], true);
    assert_eq!(d.scene.placements.len(), 6);
    assert_eq!(r["pieces"].as_array().unwrap().len(), 6);
    let mut selection_view = d.view.clone();
    selection_view.selected = ["title", "scan", "camera"]
        .map(|name| s.pieces.ids[name])
        .into();
    let options = candidates(&d.scene, &selection_view, s.grant.ws, None).unwrap();
    assert_eq!(options.len(), 1);
    assert_eq!(options[0].existing.as_ref().unwrap().ids.len(), 3);
    selection_view.selected.remove(&s.pieces.ids["camera"]);
    let partial = candidates(&d.scene, &selection_view, s.grant.ws, None).unwrap();
    assert!(partial.iter().all(|c| c.existing.is_none()));
    let scan = s.pieces.ids["scan"];
    let title = s.pieces.ids["title"];
    let note = s.pieces.ids["first"];
    let mine = PlacementValue::Pos(lince_scene::WorldPos::from_units([354., 117., 0.]));
    d.scene
        .apply(&SceneOp::SetPlacement {
            pid: title,
            value: mine,
        })
        .unwrap();
    let mut corrected = sands::sand_def(sands::EDITABLE, &saved(&d.scene, note).unwrap().settings);
    corrected.areas[0].text = "Human correction".into();
    let text = sands::sand_settings(&corrected)
        .into_iter()
        .find(|(k, _)| &**k == sands::key::AREAS)
        .unwrap();
    d.scene
        .apply(&SceneOp::Setting {
            pid: note,
            key: text.0,
            value: Some(text.1),
        })
        .unwrap();
    let mut up = json!({"op":"edit","request_id":"up","revision":r["revision"],"pieces":[{"id":"scan","y":130}]});
    assert!(change(&mut d, &mut s, &library, up.clone()).is_err());
    up["revision"] = json!(s.revision(&d.scene));
    let before = d.scene.placements[&scan].pos;
    change(&mut d, &mut s, &library, up.clone()).unwrap();
    assert_ne!(before, d.scene.placements[&scan].pos);
    assert_eq!(
        change(&mut d, &mut s, &library, up).unwrap()["replayed"],
        true
    );
    d.view.selected = BTreeSet::from([note]);
    let save = json!({"op":"save","request_id":"save","group":"entry","name":"Contact entry"});
    assert_eq!(
        change(&mut d, &mut s, &library, save.clone()).unwrap()["count"],
        3
    );
    assert_eq!(
        change(&mut d, &mut s, &library, save).unwrap()["replayed"],
        true
    );
    assert_eq!(library.list().unwrap().len(), 1);
    assert_eq!(d.view.selected, BTreeSet::from([note]));
    d.view.selected = selection.clone();
    change(
        &mut d,
        &mut s,
        &library,
        json!({"op":"add","request_id":"copy","name":"Contact entry"}),
    )
    .unwrap();
    assert_eq!(d.scene.placements.len(), 9);
    let reopened =
        lince_journal::snapshot::decode(&lince_journal::snapshot::encode(&d.scene, 0, 0))
            .unwrap()
            .scene;
    let mut links = BTreeSet::new();
    for p in reopened
        .placements
        .values()
        .filter(|p| kind(p) == Some(sands::SQUARE))
    {
        let Setting::Pid(t) = reopened.settings[&(p.pid, sands::key::LOCAL_TARGET.into())] else {
            panic!()
        };
        assert_eq!(reopened.placements[&t].group, p.group);
        for item in [p.pid, t] {
            let json = super::super::setting(&reopened, item, crate::theme::ITEM_KEY).unwrap();
            let style = crate::theme::tokens_of(json).unwrap();
            if item == p.pid {
                assert!(style.0.contains_key(&Token::SandBackground));
            }
            let TokenValue::Number(padding) = style.0[&Token::Padding] else {
                panic!("Missing sketch padding");
            };
            assert!(reopened.placements[&item].natural[1] - 4. * padding >= 24.);
        }
        links.insert(t);
    }
    assert_eq!(links.len(), 2);
    let undo = json!({
        "op": "undo", "request_id": "revert", "receipt": "up",
        "revision": s.revision(&d.scene)
    });
    change(&mut d, &mut s, &library, undo.clone()).unwrap();
    let after_undo = d.version;
    assert_eq!(
        change(&mut d, &mut s, &library, undo).unwrap()["replayed"],
        true
    );
    assert_eq!(d.version, after_undo);
    assert_eq!(d.scene.placements[&scan].pos, before);
    assert_eq!(d.scene.placements[&title].pos.to_units(), [354., 117., 0.]);
    assert_eq!(
        sands::sand_def(sands::EDITABLE, &saved(&d.scene, note).unwrap().settings),
        corrected
    );
    for (id, p) in original {
        assert_eq!(d.scene.placements[&id], p);
    }
    assert_eq!(d.view.selected, selection);
}

#[test]
fn refused_edits_leave_the_desktop_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let library = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let initial = s.revision(&d.scene);
    for piece in [
        json!({"id":"subject","x":1}),
        json!({"id":"arm","kind":"square","target":"subject"}),
        json!({"id":"arm","kind":"square","target":"missing"}),
        json!({"id":"arm","kind":"square","action":"send"}),
    ] {
        assert!(
            change(
                &mut d,
                &mut s,
                &library,
                json!({"op":"edit","request_id":"bad","pieces":[piece]})
            )
            .is_err()
        );
    }
    d.interrupt = Some(s.grant.live.clone());
    assert!(change(&mut d,&mut s,&library,json!({"op":"edit","request_id":"race","pieces":[{"id":"note","kind":"note","text":"late"}]})).is_err());
    assert_eq!(s.revision(&d.scene), initial);
    assert_eq!(d.scene.placements.len(), 1);
    assert!(s.receipts.is_empty());
}

#[test]
fn verified_organ_tabs_reacquire_the_draft_without_pairing() {
    use crate::geist::control::pairing_controls as workspace_controls;
    use lince_content::{
        harness::{StageDouble, headless_content},
        reactive::RtExt,
        vocab::Lod,
    };
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1024., 768.]);
    let w = stage.w();
    crate::geist::install(w);
    let scope = w.kept_scope(1);
    let panel = w.within(scope, |w| {
        lince_sync::Panel::new(w, 1, lince_sync::Page::Organs)
    });
    w.add_item(1, "Xeno", std::rc::Rc::new(move |w, _, root| {
        let defaults = w.signal(serde_json::Value::Null);
        let nav = lince_sync::organ::Nav::new(w, defaults);
        nav.pairing(w);
        lince_sync::organ::general(&panel, w, root, nav, lince_sync::organ::Actors::default());
    }));
    stage.place(1, [0., 0.], [520., 540.], Lod::Live);
    stage.pump();
    stage.attach();
    stage.pump();
    let list = workspace_controls(stage.w(), 1, None).unwrap();
    let tabs = list
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["navigate"].is_string())
        .collect::<Vec<_>>();
    assert_eq!(tabs.len(), 3);
    for tab in &tabs {
        assert!(tab["generation"].is_string());
        assert_eq!(tab["style"]["padding"].as_array().unwrap().len(), 4);
        for axis in [2, 3] {
            let extent = tab["clipped_bounds"][axis].as_f64().unwrap();
            assert!((0. ..=tab["bounds"][axis].as_f64().unwrap() + 0.001).contains(&extent));
        }
        assert!(tab.get("events").is_none() && tab.get("members").is_none());
    }
    assert!(!list.to_string().contains("Prepare next action"));
    assert!(
        !crate::geist::control::list(stage.w(), 1)
            .unwrap()
            .to_string()
            .contains("Add contact")
    );
    assert!(
        tabs.iter()
            .all(|t| t["persistent"] == true && t["canvas_part"].is_string())
    );
    for unsafe_action in ["Reconnect", "Add known contact", "Scan"] {
        assert!(workspace_controls(stage.w(), 1, Some(unsafe_action)).is_err());
    }
    workspace_controls(stage.w(), 1, Some("Add contact")).unwrap();
    stage.pump();
    let w = stage.w();
    let name = *w
        .fields
        .keys()
        .find(|n| {
            w.rows.semantics.get(*n).and_then(|s| s.name.as_deref()) == Some("Local contact name")
        })
        .unwrap();
    w.set_field_text(name, "Luna");
    let code = w
        .rows
        .part_keys
        .iter()
        .find_map(|(&n, k)| (&**k == "organ-pairing-code").then_some(n))
        .unwrap();
    w.set_field_text(code, "lince1|private");
    for page in ["Nearby", "Add contact"] {
        workspace_controls(stage.w(), 1, Some(page)).unwrap();
        stage.pump();
    }
    let list = workspace_controls(stage.w(), 1, None).unwrap();
    assert!(!list.to_string().contains("lince1|private"));
    workspace_controls(stage.w(), 1, Some("Organs")).unwrap();
    stage.pump();
    assert!(workspace_controls(stage.w(), 1, None).is_err());
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .any(|v| v["name"] == "Local contact name" && v["value"] == "Luna")
    );
}

struct Sketch(tokio::sync::mpsc::UnboundedSender<Value>);

#[async_trait::async_trait]
impl fiote::provider::Provider for Sketch {
    async fn complete(
        &self,
        _: &str,
        messages: &[fiote::provider::Message],
        tools: &[fiote::provider::ToolDefinition],
    ) -> Result<fiote::provider::Reply, String> {
        use fiote::provider::{Message, Reply, ToolCall};
        assert!(tools.iter().any(|tool| tool.name == "lince_describe"));
        assert!(tools.iter().any(|tool| tool.name == "lince_workspace"));
        let request = match messages.last().unwrap() {
            Message::User(text) if text.contains("Check the copy") => {
                json!({"op":"inspect","request_id":"verify","pieces":[],"subject":null,"name":""})
            }
            Message::User(_) => json!({"op":"inspect"}),
            Message::Tool { id, name, result } => {
                assert_eq!(name, "lince_workspace");
                self.0.send(result.clone()).unwrap();
                if result["ok"] != true {
                    return Err(result.to_string());
                }
                let revision = &result["result"]["revision"];
                match id.as_str() {
                    "inspect" => json!({"op":"edit","revision":revision,"request_id":"notes",
                    "pieces":[
                        {"kind":"note","text":"Real journal","id":"note","y":-150},
                        {"kind":"note","text":"Label the next step","id":"second","y":0}
                    ]}),
                    "notes" => json!({"op":"edit","revision":revision,"request_id":"group",
                    "pieces":[
                        {"kind":"square","id":"scan","text":"Scan","group":"entry","y":150,"target":"detail"},
                        {"kind":"text","id":"detail","text":"Camera","group":"entry","y":210,"tone":"ink"}
                    ]}),
                    "group" => json!({"op":"save","revision":revision,"request_id":"publish",
                        "group":"entry","name":"Contact entry"}),
                    "publish" => json!({"op":"add","revision":revision,"request_id":"instance",
                        "name":"Contact entry"}),
                    "verify" => json!({"op":"place","name":"Demeter sand","revision":revision,
                        "request_id":"demeter"}),
                    "demeter" => {
                        return Ok(Reply {
                            text: "The copy is here and Demeter is beside the conversation.".into(),
                            ..Default::default()
                        });
                    }
                    "instance" => {
                        return Ok(Reply {
                            text: "Saved and copied the sketch.".into(),
                            ..Default::default()
                        });
                    }
                    _ => panic!("unexpected tool receipt {id}"),
                }
            }
            _ => panic!("unexpected provider input"),
        };
        Ok(Reply {
            calls: vec![ToolCall {
                id: request["request_id"].as_str().unwrap_or("inspect").into(),
                name: "lince_workspace".into(),
                arguments: request,
                signatures: None,
            }],
            ..Default::default()
        })
    }
}

#[tokio::test]
async fn fiote_workspace_grant_is_scoped_to_one_conversation_and_survives_the_next_turn() {
    use lince_content::{
        harness::{StageDouble, headless_content},
        rows::Role,
        vocab::Lod,
    };
    use lince_journal::{Journal, Options};
    use std::{rc::Rc, time::Duration};
    let dir = tempfile::tempdir().unwrap();
    let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
    use cell::{FioteRequest, FioteService};
    let (tx, mut receipts) = tokio::sync::mpsc::unbounded_channel();
    let host = cell::fiote::Host::open(engine.clone(), dir.path().join("fiote"))
        .await
        .unwrap()
        .with_provider(Arc::new(Sketch(tx)));
    host.handle(FioteRequest::Directory).await.unwrap();
    let mut list = host
        .handle(FioteRequest::ThreadList {
            query: Default::default(),
        })
        .await
        .unwrap()
        .thread_list
        .unwrap();
    let row = list.rows.remove(0);
    let record = row.source.unwrap();
    let thread = row.thread;
    host.handle(FioteRequest::Configure {
        record: record.clone(),
        settings: cell::FioteSettings {
            enabled: true,
            provider: fiote::config::ProviderKind("openai".into()),
            auth_method: "none".into(),
            endpoint: "http://127.0.0.1:1/v1/".into(),
            model: "sketch".into(),
            ..Default::default()
        },
        api_key: None,
    })
    .await
    .unwrap();
    let defaults = host
        .handle(FioteRequest::Inspect {
            record: record.clone(),
        })
        .await
        .unwrap()
        .context_settings;
    assert_eq!(defaults["settings"]["lince_tools"], false);
    assert_eq!(defaults["settings"]["workspace"], false);
    host.handle(FioteRequest::ContextSettings {
        record: record.clone(),
        settings: json!({"lince_tools":true,"workspace":true}),
    })
    .await
    .unwrap();
    let target = thread.clone();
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
    let (journal, _, mut senders) =
        Journal::open(&dir.path().join("journal"), Options::default()).unwrap();
    let mut writer = senders.remove(0);
    let lane = crate::adding::SharedSink::new(Box::new(senders.remove(0)));
    let (send, _content, _dynamics) = lince_wire::channels().unwrap();
    let ws = Pid::generate();
    let (runner, _, adder) =
        lince_stage::harness::spawn_null_with(Default::default(), send, move |s| {
            let canvas = s.add_workspace();
            let view = s.add_view(0, canvas);
            s.set_camera(view, [0., 0.], 1.);
            s.set_workspace_pid(canvas, ws);
            let (mut ext, adder) = crate::adding::Ext::new(None, canvas, ws, Some(lane)).unwrap();
            ext.spaces_mut()
                .placed(ws, canvas, lince_scene::Cameras::default());
            ext.spaces_mut().set_order(s, &[ws]);
            (adder, ext)
        })
        .unwrap();
    let mut scene = Scene::new();
    let op = SceneOp::AddWorkspace(Box::new(NewWorkspace {
        workspace: Workspace::new(ws, "Studio", 0),
        settings: vec![],
    }));
    scene.apply(&op).unwrap();
    let mut sender = new_placement(
        Content::Native {
            kind: crate::fiote::KIND.into(),
        },
        [2400., 90.],
        [880., 660.],
        "Xeno",
    );
    sender.workspace = ws;
    let anchor = sender.pid;
    let source = SceneOp::AddPlacement(Box::new(NewPlacement {
        placement: sender,
        at: ZAt::Top,
        area: None,
        settings: vec![],
    }));
    scene.apply(&source).unwrap();
    writer.push(lince_scene::Batch {
        group: 0,
        ops: vec![op, source],
    });
    writer.flush_blocking(Duration::from_secs(5)).unwrap();
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1200., 700.]);
    let w = stage.w();
    crate::geist::install(w);
    let workspace = lince_workspace::Workspace::install(w, Default::default());
    let feed = crate::workspace::Feed::from_scene(
        &scene,
        ws,
        crate::commands::table(),
        dir.path().join("interface.lingua"),
    );
    let _command = crate::workspace::install(w, &workspace, feed, adder.clone());
    let (_send, rx) = tokio::sync::mpsc::channel(16);
    let service = super::super::start(
        &tokio::runtime::Handle::current(),
        cell,
        adder,
        ws,
        writer,
        rx,
        Some(w.poster()),
        dir.path().into(),
        dir.path().join("assets"),
        None,
    )
    .unwrap();
    w.add_item(
        1,
        "Conversation",
        Rc::new(move |w, _, root| {
            w.set_layout(root, lince_controls::look::column_layout());
            controls(w, root, target.clone(), Controls::All);
        }),
    );
    stage.place(1, [0., 0.], [1100., 260.], Lod::Live);
    stage.attach();
    stage.pump();
    host.send(
        &thread,
        "Make two editable notes and a contact sketch. Save it and add a copy.",
    )
    .await
    .unwrap()
    .unwrap();
    let mut clicks = 0;
    let result=tokio::time::timeout(Duration::from_secs(12),async{
        loop{
            tokio::select!{
                reply=receipts.recv()=>break reply,
                _=tokio::time::sleep(Duration::from_millis(2))=>{
                    stage.pump();
                    if stage.find(Role::Button,"Allow here").is_some(){
                        let exposed=crate::geist::control::workspace_controls(stage.w(),1,None).unwrap();
                        assert!(!exposed.to_string().contains("Allow here"));
                        stage.click(Role::Button,"Allow here").unwrap();
                        stage.pump();
                        clicks+=1;
                    }
                }
            }
        }
    }).await.unwrap().unwrap();
    assert_eq!(clicks, 1);
    assert_eq!(result["ok"], true, "{result}");
    let result = &result["result"];
    let edit = json!({"op":"edit","revision":result["revision"],"request_id":"first","pieces":[{"kind":"note","text":"Real journal","id":"note"}]});
    assert!(
        engine
            .ask_workspace(&record, &record, "Design", "other", edit.clone())
            .await
            .is_err()
    );
    let mut results = Vec::new();
    for _ in 0..4 {
        let response = tokio::time::timeout(Duration::from_secs(12), receipts.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(response["ok"], true, "{response}");
        results.push(response["result"].clone());
    }
    let done = &results[0];
    assert_eq!(done["verified"], true);
    assert_eq!(done["pieces"].as_array().unwrap().len(), 2);
    assert!(
        done["pieces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["text"] == "Real journal")
    );
    assert_eq!(results[1]["verified"], true);
    assert_eq!(results[2]["count"], 2);
    assert_eq!(results[3]["verified"], true);
    assert_eq!(results[3]["pieces"].as_array().unwrap().len(), 6);
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let state = host
                .handle(FioteRequest::InspectThread {
                    thread: thread.clone(),
                })
                .await
                .unwrap();
            if state.running.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    crate::areas::placed(stage.w(), 1, anchor);
    turn(stage.w(), (record.clone(), thread.clone()), false, Some(1));
    let refused_placement = engine.ask_workspace(
        &record, &record, "Design", &thread,
        json!({"op":"place","name":"Demeter","request_id":"cancel","revision":results[3]["revision"]}),
    );
    tokio::pin!(refused_placement);
    let declined = tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            tokio::select! {
                result = &mut refused_placement => break result,
                _ = tokio::time::sleep(Duration::from_millis(2)) => {
                    stage.pump();
                    if stage.find(Role::Button, "Place Demeter Castle").is_some() {
                        let visible = crate::geist::control::workspace_controls(stage.w(), 1, None).unwrap();
                        assert!(!visible.to_string().contains("Place Demeter Castle"));
                        stage.click(Role::Button, "Decline").unwrap();
                    }
                }
            }
        }
    }).await.unwrap();
    assert_eq!(declined.unwrap_err(), WorkspaceCall::DECLINED);
    stage.pump();
    assert_eq!(grants(stage.w(), 1).len(), 1);
    turn(stage.w(), (record.clone(), thread.clone()), false, Some(1));
    let stale = engine.ask_workspace(
        &record, &record, "Design", &thread,
        json!({"op":"edit","request_id":"stale-turn","revision":results[3]["revision"],
            "pieces":[{"id":"note","x":17}]}),
    );
    tokio::pin!(stale);
    let refused = tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            tokio::select! {
                result = &mut stale => break result.unwrap_err(),
                _ = tokio::time::sleep(Duration::from_millis(2)) => { stage.pump(); }
            }
        }
    }).await.unwrap();
    assert!(refused.contains("Inspect the subject again in this turn"), "{refused}");
    host.send(
        &thread,
        "Check the copy and place the Demeter sand to the right of this Fiote sand",
    )
    .await
    .unwrap()
    .unwrap();
    let checked = tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            tokio::select! {
                reply = receipts.recv() => break reply.unwrap(),
                _ = tokio::time::sleep(Duration::from_millis(2)) => {
                    stage.pump();
                    assert!(stage.find(Role::Button, "Allow here").is_none());
                }
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(checked["ok"], true, "{checked}");
    let latest = &checked["result"];
    assert_eq!(latest["pieces"], results[3]["pieces"]);
    assert_ne!(latest["revision"], results[3]["revision"]);
    let mut confirmations = 0;
    let placed = tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            tokio::select! {
                reply = receipts.recv() => break reply.unwrap(),
                _ = tokio::time::sleep(Duration::from_millis(2)) => {
                    stage.pump();
                    if stage.find(Role::Button, "Place Demeter Castle").is_some() {
                        stage.click(Role::Button, "Place Demeter Castle").unwrap();
                        confirmations += 1;
                        stage.pump();
                    }
                }
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(confirmations, 1);
    assert_eq!(placed["ok"], true, "{placed}");
    assert_eq!(placed["result"]["placed"]["name"], "Demeter Castle");
    assert_eq!(placed["result"]["verified"], true);
    assert_eq!(placed["result"]["pieces"], latest["pieces"]);
    let mut edit = edit;
    edit["revision"] = latest["revision"].clone();
    assert!(
        engine
            .ask_workspace("research", "research", "Research", &thread, edit.clone())
            .await
            .is_err()
    );
    let ask = engine.ask_workspace(
        "research",
        "research",
        "Research",
        &thread,
        json!({"op":"inspect"}),
    );
    tokio::pin!(ask);
    let mut stopped = false;
    let refused = tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            tokio::select! {
                result = &mut ask => break result,
                _ = tokio::time::sleep(Duration::from_millis(2)) => {
                    stage.pump();
                    if stage.find(Role::Button, "Allow here").is_some() {
                        assert!(stage.find(Role::Label, "Research asks to create, edit and save sketches · Studio · Start here").is_some());
                        stop(stage.w(), Some(("research", &thread)));
                        stopped = true;
                    }
                }
            }
        }
    }).await.unwrap();
    assert!(stopped && refused.is_err());
    stage.pump();
    assert!(stage.find(Role::Button, "Allow here").is_none());
    let remaining = grants(stage.w(), 1);
    assert_eq!(remaining.len(), 1);
    assert!(remaining[0].has_sketch);
    assert!(!remaining[0].shares_view);
    stage.click(Role::Button, "Revoke access").unwrap();
    stage.pump();
    assert!(
        engine
            .ask_workspace(&record, &record, "Design", &thread, edit)
            .await
            .is_err()
    );
    service.abort();
    let _ = service.await;
    runner.stop().unwrap();
    drop(senders);
    journal.close();
    let (journal, read, senders) =
        Journal::open(&dir.path().join("journal"), Options::default()).unwrap();
    assert_eq!(read.scene.placements.len(), 8);
    let demeter = read
        .scene
        .placements
        .values()
        .filter(|p| kind(p) == Some(crate::demeter::KIND))
        .collect::<Vec<_>>();
    assert_eq!(demeter.len(), 1);
    assert_eq!(demeter[0].pos.to_units(), [3232., 90., 0.]);
    assert_eq!(read.scene.groups.len(), 2);
    for p in read
        .scene
        .placements
        .values()
        .filter(|p| kind(p) == Some(sands::SQUARE))
    {
        let Setting::Pid(target) = read.scene.settings[&(p.pid, sands::key::LOCAL_TARGET.into())]
        else {
            panic!("missing local detail")
        };
        assert_eq!(p.group, read.scene.placements[&target].group);
    }
    drop(senders);
    journal.close();
}

#[test]
fn a_workspace_switch_or_stop_invalidates_even_a_dispatched_write() {
    let (_, s) = setup();
    let (reply, _answer) = tokio::sync::oneshot::channel();
    let work = Work {
        placement: None,
        call: WorkspaceCall {
            record: "fiote".into(),
            who: "Design".into(),
            thread: "here".into(),
            request: json!({"op":"edit"}),
            live: Arc::new(AtomicBool::new(true)),
            reply,
        },
        grant: s.grant.clone(),
        generation: 0,
    };
    assert!(work.live());
    let at_writer = work.guard();
    s.grant.interrupt();
    assert!(!at_writer());
    assert!(!work.live());
    assert!(s.grant.live.load(Ordering::Acquire));
}

#[test]
fn xeno_pairing_is_separate_from_general_workspace_access() {
    let (mut d, s) = setup();
    let id = add_fiote(&mut d, [1400., 80.]);
    let ws = s.grant.ws;
    assert!(candidates(&d.scene, &d.view, ws, Some("Xeno")).is_err());
    assert!(pairing_candidates(&d.scene, ws, Vec::new()).is_err());
    let choices = pairing_candidates(&d.scene, ws, vec![id, s.grant.subject.unwrap()]).unwrap();
    assert_eq!(choices.len(), 1);
    let choice = &choices[0];
    assert_eq!(choice.pid, id);
    assert!(choice.pairing && !choice.editable && choice.parts.is_none());
    assert!(snapshot::protected(&d.scene, &d.scene.placements[&id]));
}

#[test]
fn explicit_selection_disambiguates_two_castles_without_revealing_a_neighbor() {
    let (mut d, s) = setup();
    let first = s.grant.subject.unwrap();
    let mut second = d.scene.placements[&first].clone();
    second.pid = Pid::generate();
    d.scene
        .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: second,
            at: ZAt::Top,
            area: None,
            settings: vec![],
        })))
        .unwrap();
    let ws = s.grant.ws;
    let selected = candidates(&d.scene, &d.view, ws, Some("Sync Castle")).unwrap();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].pid, first);
    assert!(!selected[0].editable);
    d.view.selected.clear();
    assert_eq!(
        candidates(&d.scene, &d.view, ws, Some("Sync Castle"))
            .unwrap()
            .len(),
        2
    );
    assert!(candidates(&d.scene, &d.view, ws, Some("Wrong subject")).is_err());
}

#[test]
fn approved_sketch_becomes_one_durable_canvas_batch_with_native_targets_and_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    let (mut d, s) = setup();
    let (reply, _rx) = tokio::sync::oneshot::channel();
    let work = Work {
        call: WorkspaceCall {
            record: "fiote".into(),
            who: "Design".into(),
            thread: "here".into(),
            request: json!({"op":"edit","request_id":"one","revision":s.revision(&d.scene),"pieces":[
                {"id":"note","kind":"note","text":"Milk"},
                {"id":"toggle","kind":"square","text":"Details","target":"note","tone":"accent"}
            ]}),
            live: Arc::new(AtomicBool::new(true)),
            reply,
        },
        placement: None,
        grant: s.grant.clone(),
        generation: 0,
    };
    let mut index = snapshot::Index::new(&d.scene).unwrap();
    let before = snapshot::capture(&d.scene, &index, &d.view).unwrap();
    let plan = s.prepare(&d.scene, &d.view, &work, &before, &lib).unwrap();
    assert!(matches!(plan.mutation, api::Mutation::Batch { .. }));
    let mut state = api::State::new(before.clone(), factories::registry()).unwrap();
    let id = nucleus::new_uid("request");
    let request = api::Request::Mutate {
        request_id: id.clone(),
        expected_revision: 0,
        mutation: plan.mutation,
    };
    let first = state.handle(&request).unwrap();
    assert_eq!(first, state.handle(&request).unwrap());
    let changes = apply::plan(&d.scene, &mut index, &before, &state.snapshot).unwrap();
    for op in changes.ops {
        d.scene.apply(&op).unwrap();
    }
    let button = state
        .snapshot
        .placements
        .iter()
        .find(|p| p.metadata.target.is_some())
        .unwrap();
    let target = &index.items[button.metadata.target.as_ref().unwrap()];
    let button_pid = index.items[&button.id];
    assert_eq!(
        d.scene.settings[&(button_pid, crate::sands::key::LOCAL_TARGET.into())],
        Setting::Pid(*target)
    );
    assert!(button.metadata.tokens.contains_key("SandBackground"));
    assert!(
        super::super::setting(&d.scene, *target, crate::sands::key::AREAS)
            .unwrap()
            .contains("Milk")
    );
    state
        .handle(&api::Request::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: 1,
            mutation: api::Mutation::UndoChanges { receipt: id },
        })
        .unwrap();
    assert_eq!(state.snapshot.placements, before.placements);
}

#[test]
fn a_shared_button_can_move_out_of_a_group_and_change_its_own_colour_without_rebinding() {
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    change(
        &mut d,
        &mut s,
        &lib,
        json!({"op":"edit","request_id":"create","pieces":[
            {"id":"detail","kind":"note","text":"One","group":"details"},
            {"id":"toggle","kind":"square","text":"Open","target":"detail","group":"details"}
        ]}),
    )
    .unwrap();
    let pid = s.pieces.ids["toggle"];
    let target = s.pieces.ids["detail"];
    let group = d.scene.placements[&pid].group.unwrap();
    let rev = s.revision(&d.scene);
    for bad in [
        json!({"CanvasBackground":"#112233"}),
        json!({"SandBackground":"#11223300"}),
        json!({"Padding":"not a number"}),
    ] {
        assert!(change(&mut d,&mut s,&lib,json!({"op":"edit","request_id":"bad","pieces":[{"id":"toggle","x":300,"tokens":bad}]})).is_err());
        assert_eq!(s.revision(&d.scene), rev);
    }
    let answer = change(
        &mut d,
        &mut s,
        &lib,
        json!({"op":"edit","request_id":"button","pieces":[
            {"id":"toggle","group":"","x":300,"tokens":{"SandBackground":"#102030"}}
        ]}),
    )
    .unwrap();
    let button = answer["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "toggle")
        .unwrap();
    assert_eq!(button["tokens"]["SandBackground"], "#102030");
    assert_eq!(button["target"], "detail");
    assert_eq!(button["x"], 300.);
    assert_eq!(d.scene.placements[&pid].group, None);
    assert_eq!(
        d.scene.settings[&(pid, sands::key::LOCAL_TARGET.into())],
        Setting::Pid(target)
    );
    change(
        &mut d,
        &mut s,
        &lib,
        json!({"op":"undo","request_id":"revert","receipt":"button"}),
    )
    .unwrap();
    assert_eq!(d.scene.placements[&pid].group, Some(group));
    assert_eq!(
        d.scene.settings[&(pid, sands::key::LOCAL_TARGET.into())],
        Setting::Pid(target)
    );
}

fn mount_authoring(
    d: &mut Desktop,
    s: &mut Session,
    c: api::Component,
) -> lince_content::harness::StageDouble {
    use super::super::native_parts;
    use lince_components::composition::{CompositionDef, CompositionStore, composition_in};
    use lince_content::{
        harness::{StageDouble, headless_content},
        vocab::Lod,
    };
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1024., 768.]);
    let pid = Pid::generate();
    let mut item = factories::build(
        &c,
        pid,
        s.grant.ws,
        &api::Geometry {
            position: [0.; 2],
            size: [400., 300.],
        },
    )
    .unwrap();
    if let Some(body) = item.settings.iter().find_map(|(key, value)| match value {
        Setting::Text(text) if key.as_ref() == crate::store::COMPOSITION_BODY => Some(text.clone()),
        _ => None,
    }) {
        item.placement.content = Content::Native {
            kind: "composition".into(),
        };
        item.settings
            .retain(|(key, _)| key.as_ref() != super::super::COMPONENT);
        stage.w().add_item(
            1,
            "Portable",
            composition_in(
                CompositionDef { body },
                std::rc::Rc::new(CompositionStore::default()),
            ),
        );
    } else {
        stage
            .w()
            .add_item(1, "Native", std::rc::Rc::new(|_, _, _| {}));
    }
    item.settings
        .push(("local.owner".into(), Setting::Text("never expose".into())));
    native_parts::decorate(stage.w(), 1, &item);
    d.scene
        .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: item.placement,
            settings: item.settings,
            at: ZAt::Top,
            area: None,
        })))
        .unwrap();
    d.view.selected = BTreeSet::from([pid]);
    stage.place(1, [0., 0.], [400., 300.], Lod::Live);
    stage.pump();
    stage.pump();
    stage.attach();
    let mut choices = candidates(&d.scene, &d.view, s.grant.ws, None).unwrap();
    assert_eq!(choices.len(), 1);
    let choice = choices.pop().unwrap();
    assert!(!choice.editable);
    s.grant.subject = Some(pid);
    s.grant.parts = choice.parts;
    s.pieces.ids.insert("subject".into(), pid);
    s.inspection =
        Some(parts::Inspection::mounted(stage.w(), 1, s.grant.parts.as_ref().unwrap(), 0).unwrap());
    stage
}

fn portable_counter() -> api::Component {
    let composition = serde_json::from_value(json!({
        "name":"Counter","parts":[{"id":"private-source","size":[360,250],
        "component":{"kind":"composition","composition":{"name":"Panel","parts":[
           {"id":"label","size":[200,30],"component":{"kind":"text","text":"never expose"},
             "settings":{"text":"=str(num(counter))"},"events":[{"event":"bump","action":{"action":"composition.set","value":"counter","to":"=num(counter)+1"}}]},
           {"id":"first","position":[0,50],"size":[100,36],"component":{"kind":"button","label":"Same","action":{"action":"composition.emit","event":"bump"}}},
           {"id":"second","position":[120,50],"size":[100,36],"component":{"kind":"button","label":"Same","action":{"action":"composition.set","value":"counter","to":7}}}
        ]}}}]
    })).unwrap();
    api::Component::Builtin {
        state: nucleus::component::ComponentState::Composition { composition },
    }
}

#[test]
fn approved_nested_edits_preserve_local_values_and_handlers_across_reorder_and_undo() {
    use super::super::native_parts;
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let mut stage = mount_authoring(&mut d, &mut s, portable_counter());
    let pid = s.grant.subject.unwrap();
    let before = s.inspect(&d.scene).unwrap();
    for private in [
        "never expose",
        "private-source",
        "Same",
        "composition.set",
        "counter",
        "bump",
    ] {
        assert!(!before.to_string().contains(private));
    }
    let rows = &before["pieces"][0]["parts"];
    let button = &rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "button" && r["order"] == 1)
        .unwrap()["id"];
    let label = &rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "text")
        .unwrap()["id"];
    let nodes = native_parts::public_rows(stage.w(), 1).unwrap();
    let trigger = nodes["private-source/first"];
    let count = nodes["private-source/label"];
    let click = stage.w().rows.handlers[&trigger].click.clone().unwrap();
    assert!(stage.w().perform_action(&click, trigger));
    stage.pump();
    assert_eq!(&*stage.w().rows.text[&count].text, "1");
    let edit = json!({"op":"edit","request_id":"parts","pieces":[{"id":"subject","parts":[
        {"id":button,"x":20,"order":0,"tokens":{"background":"#123456"},"group":"pair"},
        {"id":label,"group":"pair"}]}]});
    let mutation = s.patch_parts(&d.scene, &edit["pieces"]).unwrap().unwrap();
    assert!(matches!(mutation, api::Mutation::Patch { .. }));
    let result = change(&mut d, &mut s, &lib, edit.clone()).unwrap();
    assert_eq!(result["verified"], true);
    assert!(!result.to_string().contains("never expose"));
    let item = saved(&d.scene, pid).unwrap();
    assert_eq!(kind(&item.placement), Some("composition"));
    assert!(
        item.settings
            .iter()
            .any(|(key, _)| key.as_ref() == "local.owner")
    );
    assert!(native_parts::refresh(stage.w(), 1, &item));
    stage.pump();
    assert_eq!(native_parts::public_rows(stage.w(), 1).unwrap(), nodes);
    assert_eq!(stage.w().layout_of(trigger).free_pos, [20., 50.]);
    let style = stage.w().rows.vstyle[trigger as usize];
    assert_eq!(
        stage.w().styles.v(style).fill.to_le_bytes(),
        [18, 52, 86, 255]
    );
    let body = native_parts::portable_body(stage.w(), 1).unwrap();
    let doc = nucleus::component::Document::decode(&body)
        .unwrap()
        .composition;
    let nested = super::super::authoring::portable_parts(&doc);
    assert_eq!(nested[1].0, "private-source/first");
    assert_eq!(nested[2].2.events.len(), 1);
    assert_eq!(nested[2].2.settings["text"], "=str(num(counter))");
    assert!(stage.w().perform_action(&click, trigger));
    stage.pump();
    assert_eq!(&*stage.w().rows.text[&count].text, "2");
    let committed =
        parts::Inspection::mounted(stage.w(), 1, s.grant.parts.as_ref().unwrap(), 0).unwrap();
    assert!(s.inspection.as_ref().unwrap().same_mount(&committed));
    s.inspection = Some(committed);
    change(
        &mut d,
        &mut s,
        &lib,
        json!({"op":"undo","request_id":"reverse","receipt":"parts"}),
    )
    .unwrap();
    assert!(native_parts::refresh(
        stage.w(),
        1,
        &saved(&d.scene, pid).unwrap()
    ));
    stage.pump();
    assert_eq!(stage.w().layout_of(trigger).free_pos, [0., 50.]);
    assert_eq!(&*stage.w().rows.text[&count].text, "2");
    assert!(stage.w().perform_action(&click, trigger));
    stage.pump();
    assert_eq!(&*stage.w().rows.text[&count].text, "3");
    stage.w().part_key(trigger, "geist-authority");
    assert!(native_parts::public_rows(stage.w(), 1).is_none());
    s.grant.revoke();
    assert!(change(&mut d, &mut s, &lib, edit).is_err());
}

#[test]
fn native_authored_parts_keep_links_and_geometry_on_group_detach_and_color_reset() {
    use super::super::native_parts;
    use api::authoring::{AddedPart, Edits, Link};
    let mut edits = Edits::default();
    for (key, parent) in [
        ("user/panel", "root"),
        ("user/a", "user/panel"),
        ("user/b", "user/panel"),
    ] {
        edits.added.insert(
            key.into(),
            AddedPart {
                parent: parent.into(),
                component: None,
                size: if parent == "root" {
                    [300., 220.]
                } else {
                    [80., 36.]
                },
            },
        );
        edits
            .parts
            .entry(key.into())
            .or_default()
            .style
            .choices
            .insert("position".into(), "absolute".into());
    }
    edits.links.insert(
        "private-link".into(),
        Link {
            from: "user/a".into(),
            to: "user/b".into(),
            event: "click".into(),
            receive: "accepted".into(),
            enabled: true,
        },
    );
    let base = api::Component::Native {
        kind: "square".into(),
        settings: Default::default(),
        bindings: vec![],
    };
    let c = api::Component::Authored {
        base: Box::new(base),
        edits: edits.clone(),
    };
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    let (mut d, mut s) = setup();
    let mut stage = mount_authoring(&mut d, &mut s, c);
    let pid = s.grant.subject.unwrap();
    let before = s.inspect(&d.scene).unwrap();
    assert!(!before.to_string().contains("private-link"));
    let rows = before["pieces"][0]["parts"].as_array().unwrap();
    let members: Vec<_> = rows
        .iter()
        .filter(|r| r["parent"].is_string())
        .map(|r| r["id"].clone())
        .collect();
    let panel = &rows.iter().find(|r| r["parent"].is_null()).unwrap()["id"];
    for forbidden in [
        json!({"id":members[0],"text":"replace"}),
        json!({"id":members[0],"action":"send"}),
        json!({"id":members[0],"tokens":{"background":"#01020300"}}),
        json!({"id":members[0],"order":99}),
        json!({"id":panel,"parent":members[0]}),
        json!({"id":"root/0","x":20}),
    ] {
        let pieces = json!([{"id":"subject","parts":[forbidden]}]);
        assert!(s.patch_parts(&d.scene, &pieces).is_err());
    }
    let nodes = native_parts::public_rows(stage.w(), 1).unwrap();
    let click = nodes["user/a"];
    assert!(stage.w().rows.handlers[&click].click.is_some());
    let mounted_version = stage.w().rows.ver[click as usize];
    change(
        &mut d,
        &mut s,
        &lib,
        json!({"op":"edit","request_id":"pair","pieces":[{"id":"subject","parts":[
            {"id":members[0],"group":"pair","x":40,"tokens":{"border":"#102030"}},
            {"id":members[1],"group":"pair","x":130}
        ]}]}),
    )
    .unwrap();
    assert!(native_parts::refresh(
        stage.w(),
        1,
        &saved(&d.scene, pid).unwrap()
    ));
    stage.pump();
    assert_eq!(stage.w().layout_of(click).free_pos, [40., 0.]);
    s.inspection = parts::Inspection::mounted(stage.w(), 1, s.grant.parts.as_ref().unwrap(), 0);
    change(
        &mut d,
        &mut s,
        &lib,
        json!({"op":"edit","request_id":"detach","pieces":[{"id":"subject","parts":[
            {"id":members[0],"group":"","tokens":{"border":null}},{"id":members[1],"group":""}
        ]}]}),
    )
    .unwrap();
    assert!(native_parts::refresh(
        stage.w(),
        1,
        &saved(&d.scene, pid).unwrap()
    ));
    let component = factories::capture(&d.scene, &d.scene.placements[&pid]).unwrap();
    let after = api::authoring::edits(&component);
    assert!(after.groups.is_empty());
    assert_eq!(after.links, edits.links);
    assert_eq!(
        after.parts["user/a"].geometry.as_ref().unwrap().position,
        [40., 0.]
    );
    assert!(after.parts["user/a"].tokens.is_empty());
    assert_eq!(native_parts::public_rows(stage.w(), 1).unwrap(), nodes);
    assert!(stage.w().rows.handlers[&click].click.is_some());
    assert_eq!(stage.w().rows.ver[click as usize], mounted_version);
    stage.w().rows.rebind(click);
    assert!(native_parts::public_rows(stage.w(), 1).is_none());
    s.grant.interrupt();
    assert!(s.inspect(&d.scene).is_err());
}
