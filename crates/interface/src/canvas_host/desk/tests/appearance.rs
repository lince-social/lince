use super::*;
use crate::canvas_host::checkpoint::record_for_test;
use api::{Mutation, Request, declaration::Definition, style::Paint};

const FILL: &str = "SandBackground";

fn authored(d: &Desktop, ws: Pid) -> (u64, Definition) {
    let (workspace, record) = record_for_test(&d.scene, ws).unwrap();
    let text = record.render().unwrap();
    let parsed = Definition::parse(&text).unwrap();
    assert_eq!(parsed, record);
    (workspace, parsed)
}

fn set(workspace: u64, placement: &str, name: &str, color: &str) -> Mutation {
    Mutation::SetToken {
        workspace,
        placement: Some(placement.into()),
        theme: None,
        token: name.into(),
        value: Some(color.into()),
    }
}

fn commit(d: &mut Desktop, mutation: Mutation) -> Result<String, String> {
    let mut state = d.state.clone().unwrap();
    let mut index = snapshot::Index::new(&d.scene)?;
    state.synchronize(snapshot::capture(&d.scene, &index, &d.view)?)?;
    let before = state.snapshot.clone();
    let id = nucleus::new_uid("request");
    let request = Request::Mutate {
        request_id: id.clone(),
        expected_revision: before.revision,
        mutation,
    };
    let response = state.handle(&request)?;
    assert_eq!(state.handle(&request)?, response);
    let changes = apply::plan(&d.scene, &mut index, &before, &state.snapshot)?;
    let mut next = d.scene.clone();
    for op in changes.ops {
        next.apply(&op).map_err(|e| e.to_string())?;
    }
    let index = snapshot::Index::new(&next)?;
    state.normalize_applied_snapshot(snapshot::capture(&next, &index, &d.view)?)?;
    state.mark_saved(&id)?;
    d.scene = next;
    d.version += 1;
    d.state = Some(state);
    Ok(id)
}

fn seeded(lib: &castles::Library) -> (Desktop, Session, String) {
    let (mut d, mut s) = setup();
    change(
        &mut d,
        &mut s,
        lib,
        json!({"op":"edit","request_id":"seed","pieces":[
            {"id":"note","kind":"note","text":"Leave the house"},
            {"id":"button","kind":"square","target":"note","text":"Toggle",
             "tokens":{"SandBackground":"#C18361","Padding":"12"}}
        ]}),
    )
    .unwrap();
    let id = placement_id(&d.scene, s.pieces.ids["button"]);
    (d, s, id)
}

fn fiote_plan(d: &Desktop, s: &Session, lib: &castles::Library, req: Value) -> Mutation {
    let (reply, _response) = tokio::sync::oneshot::channel();
    let work = Work {
        placement: None,
        call: WorkspaceCall {
            record: "fiote".into(),
            who: "Design".into(),
            thread: "here".into(),
            request: req,
            live: Arc::new(AtomicBool::new(true)),
            reply,
        },
        grant: s.grant.clone(),
        generation: s.grant.generation.load(Ordering::Acquire),
    };
    s.prepare(
        &d.scene,
        &d.view,
        &work,
        &d.state.as_ref().unwrap().snapshot,
        lib,
    )
    .unwrap()
    .mutation
}

#[test]
fn fiote_file_and_inspector_address_the_same_single_placement_change() {
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    let (mut d, mut s, id) = seeded(&lib);
    let ws = s.grant.ws;
    let (workspace, base) = authored(&d, ws);
    let find = |record: &Definition| record.layout.items.iter().position(|p| p.id == id).unwrap();
    let index = find(&base);
    let mut file = base.clone();
    file.layout.items[index]
        .tokens
        .insert(FILL.into(), "#132C41".into());
    let revision = d.state.as_ref().unwrap().snapshot.revision;
    let Request::Mutate {
        mutation: imported, ..
    } = base
        .external_edit(&base, &file, workspace, revision)
        .unwrap()
        .unwrap()
    else {
        panic!()
    };
    let req = json!({"op":"edit","request_id":"blue","revision":s.revision(&d.scene),
        "pieces":[{"id":"button","tokens":{"SandBackground":"#132C41"}}]});
    let planned = fiote_plan(&d, &s, &lib, req.clone());
    let manual = set(workspace, &id, FILL, "#132C41");
    assert_eq!(planned.operations(), std::slice::from_ref(&manual));
    assert_eq!(imported.operations(), std::slice::from_ref(&manual));
    let answer = change(&mut d, &mut s, &lib, req.clone()).unwrap();
    let first = d.state.as_ref().unwrap().snapshot.revision;
    assert_eq!(first, revision + 1);
    assert_eq!(
        change(&mut d, &mut s, &lib, req).unwrap()["receipt"],
        answer["receipt"]
    );
    assert_eq!(d.state.as_ref().unwrap().snapshot.revision, first);
    let (_, updated) = authored(&d, ws);
    assert_eq!(
        updated.layout.items[find(&updated)],
        file.layout.items[index]
    );
    assert_eq!(
        updated.layout.items[find(&updated)].target,
        base.layout.items[index].target
    );
    assert_eq!(
        d.scene.settings[&(s.pieces.ids["button"], sands::key::LOCAL_TARGET.into())],
        Setting::Pid(s.pieces.ids["note"])
    );
    let stale = s.revision(&d.scene);
    commit(&mut d, set(workspace, &id, "SandBorder", "#565656")).unwrap();
    assert!(
        change(
            &mut d,
            &mut s,
            &lib,
            json!({"op":"edit","request_id":"stale","revision":stale,
        "pieces":[{"id":"button","tokens":{"SandBackground":"#090909"}}]})
        )
        .is_err()
    );
    change(
        &mut d,
        &mut s,
        &lib,
        json!({"op":"undo","request_id":"undo-blue","receipt":"blue"}),
    )
    .unwrap();
    let (_, after) = authored(&d, ws);
    let tokens = &after.layout.items[find(&after)].tokens;
    assert_eq!(tokens[FILL], "#C18361");
    assert_eq!(tokens["SandBorder"], "#565656");
    assert_eq!(
        tokens["Padding"],
        base.layout.items[index].tokens["Padding"]
    );
}

#[test]
fn later_manual_background_survives_fiote_undo_and_an_obsolete_file_edit() {
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    let (mut d, mut s, id) = seeded(&lib);
    let ws = s.grant.ws;
    let (workspace, base) = authored(&d, ws);
    let mut from_file = base.clone();
    from_file
        .layout
        .items
        .iter_mut()
        .find(|p| p.id == id)
        .unwrap()
        .tokens
        .insert(FILL.into(), "#888888".into());
    change(
        &mut d,
        &mut s,
        &lib,
        json!({"op":"edit","request_id":"change","pieces":[
        {"id":"button","tokens":{"SandBackground":"#111111"}}]}),
    )
    .unwrap();
    commit(&mut d, set(workspace, &id, FILL, "#224466")).unwrap();
    let (_, human) = authored(&d, ws);
    let revision = d.state.as_ref().unwrap().snapshot.revision;
    assert!(
        base.external_edit(&human, &from_file, workspace, revision)
            .is_err()
    );
    assert!(
        change(
            &mut d,
            &mut s,
            &lib,
            json!({"op":"undo","request_id":"undo","receipt":"change"})
        )
        .is_err()
    );
    assert_eq!(authored(&d, ws).1, human);
    assert_eq!(d.state.as_ref().unwrap().snapshot.revision, revision);
    assert_eq!(
        human
            .layout
            .items
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .tokens[FILL],
        "#224466"
    );
}

#[test]
fn authoring_keeps_input_private_and_revoking_the_grant_interrupts_a_palette_edit() {
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    let (mut d, mut s, id) = seeded(&lib);
    let ws = s.grant.ws;
    let (workspace, _) = authored(&d, ws);
    let binding = Paint {
        input: "private_condition".into(),
        choices: vec!["#EB0000".into()],
        ttl_ms: 12000,
        paused: false,
    };
    commit(
        &mut d,
        Mutation::SetPaint {
            workspace,
            placement: id.clone(),
            token: FILL.into(),
            binding: Some(binding.clone()),
        },
    )
    .unwrap();
    let (_, record) = authored(&d, ws);
    let item = record.layout.items.iter().find(|p| p.id == id).unwrap();
    assert_eq!(item.metadata.paint[FILL], binding);
    let view = s.inspect(&d.scene).unwrap().to_string();
    assert!(!view.contains("private_condition") && !view.contains("#EB0000"));
    for bad in [
        json!({"id":"subject","tokens":{"SandBackground":"#123456"}}),
        json!({"id":"button","tokens":{"CanvasBackground":"#123456"}}),
        json!({"id":"button","tokens":{"SandBackground":"#12345600"}}),
        json!({"id":"button","paint":{"SandBackground":binding}}),
    ] {
        assert!(
            change(
                &mut d,
                &mut s,
                &lib,
                json!({"op":"edit","request_id":"bad","pieces":[bad]})
            )
            .is_err()
        );
        assert_eq!(authored(&d, ws).1, record);
    }
    let revision = d.state.as_ref().unwrap().snapshot.revision;
    d.interrupt = Some(s.grant.live.clone());
    assert!(
        change(
            &mut d,
            &mut s,
            &lib,
            json!({"op":"edit","request_id":"withdrawn","pieces":[
        {"id":"button","tokens":{"SandBackground":"#ABCDEF"}}]})
        )
        .is_err()
    );
    assert!(!s.grant.live.load(Ordering::Acquire));
    assert_eq!(authored(&d, ws).1, record);
    assert_eq!(d.state.as_ref().unwrap().snapshot.revision, revision);
}

#[test]
fn paint_and_undo_preserve_the_original_optional_placement_orientation() {
    let dir = tempfile::tempdir().unwrap();
    let lib = castles::Library::new(dir.path());
    for orientation in [
        None,
        Some(lince_scene::IDENTITY),
        Some([0.0, 0.0, 0.6, 0.8]),
    ] {
        let (mut d, s, id) = seeded(&lib);
        let pid = s.pieces.ids["button"];
        d.scene.placements.get_mut(&pid).unwrap().orientation = orientation;
        let original = d.scene.placements[&pid].clone();
        let workspace = crate::canvas_host::workspace_id(&d.scene, s.grant.ws);
        let receipt = commit(&mut d, set(workspace, &id, FILL, "#132C41")).unwrap();
        assert_eq!(d.scene.placements[&pid], original);
        commit(&mut d, Mutation::UndoChanges { receipt }).unwrap();
        assert_eq!(d.scene.placements[&pid], original);
    }
}
