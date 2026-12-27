use nucleus::canvas::{
    Descriptor, Mutation, Request, Response, Snapshot, State, Workspace, declaration::Definition,
    style::Paint,
};

const FILL: &str = "SandBackground";

fn declaration() -> Paint {
    Paint {
        input: "overdue".into(),
        choices: vec!["#BC4434".into(), "#118833".into()],
        ttl_ms: 10000,
        paused: false,
    }
}

fn mutate(state: &mut State, mutation: Mutation) -> Result<String, String> {
    let request = Request::Mutate {
        request_id: nucleus::new_uid("request"),
        expected_revision: state.snapshot.revision,
        mutation,
    };
    let reply = state.handle(&request)?;
    assert_eq!(state.handle(&request).unwrap(), reply);
    let Response::Receipt { receipt } = reply else {
        panic!()
    };
    Ok(receipt.request_id)
}

fn project() -> Definition {
    Definition::parse(
        r##"Project desk (@project-desk: 0) { r_8C7KHNCDGDCPJB0B0M9WXCX1RM
A workspace for Tuesday.
} r_8C7KHNCDGDCPJB0B0M9WXCX1RM

Extension @project-desk "lince.workspace" {
    version 1
    physics false
    items [{
        id "card"
        kind "square"
        center [20 40]
        size [240 160]
        tokens { SandBackground "#913838" }
    }]
}
"##,
    )
    .unwrap()
}

fn state() -> (State, String) {
    let mut project = project();
    let original = project.clone();
    project.layout.items[0]
        .metadata
        .paint
        .insert(FILL.into(), declaration());
    assert!(original.external_edit(&original, &project, 1, 0).is_err());
    let source = project.render().unwrap();
    assert_eq!(Definition::parse(&source).unwrap(), project);
    let mut state = State::new(
        Snapshot {
            revision: 0,
            active_workspace: 1,
            next_offset: None,
            placements: vec![],
            workspaces: vec![Workspace {
                id: 1,
                name: "Main".into(),
                center: [0.; 2],
                zoom: 1.,
                view: None,
                tiling: None,
                dynamics: Default::default(),
                environment: Default::default(),
                style: Default::default(),
            }],
        },
        vec![Descriptor {
            kind: "square".into(),
            name: "Square".into(),
            description: String::new(),
            settings: Default::default(),
            max_bindings: 0,
            placeable: true,
            configurable: true,
            composable: false,
            unavailable_reason: None,
        }],
    )
    .unwrap();
    mutate(&mut state, Mutation::CreateFrom { source }).unwrap();
    let item = &state.snapshot.placements[0];
    assert!(item.metadata.paint[FILL].paused);
    assert_eq!(item.metadata.tokens[FILL], "#913838");
    let id = item.id.clone();
    (state, id)
}

#[test]
fn declaration_copies_paused_manual_override_pauses_one_property_and_undo_is_guarded() {
    let (mut state, id) = state();
    let bind = |token: &str| Mutation::SetPaint {
        workspace: 2,
        placement: id.clone(),
        token: token.into(),
        binding: Some(declaration()),
    };
    for token in [FILL, "SandBorder"] {
        mutate(&mut state, bind(token)).unwrap();
    }
    let set = |value: &str| Mutation::SetToken {
        workspace: 2,
        placement: Some(id.clone()),
        theme: None,
        token: FILL.into(),
        value: Some(value.into()),
    };
    let first = mutate(&mut state, set("#334455")).unwrap();
    let paint = &state.snapshot.placements[0].metadata.paint;
    assert!(paint[FILL].paused);
    assert!(!paint["SandBorder"].paused);
    mutate(&mut state, Mutation::UndoChanges { receipt: first }).unwrap();
    assert!(!state.snapshot.placements[0].metadata.paint[FILL].paused);
    let copy = nucleus::new_uid("placement");
    mutate(
        &mut state,
        Mutation::Duplicate {
            placement: id.clone(),
            copy,
            workspace: 2,
            position: [512., 0.],
        },
    )
    .unwrap();
    assert!(
        state.snapshot.placements[1]
            .metadata
            .paint
            .values()
            .all(|p| p.paused)
    );
    let receipt = mutate(&mut state, set("#334455")).unwrap();
    mutate(&mut state, bind(FILL)).unwrap();
    let previous = state.snapshot.clone();
    assert!(mutate(&mut state, Mutation::UndoChanges { receipt }).is_err());
    assert_eq!(state.snapshot, previous);
}

#[test]
fn invalid_palettes_wrong_workspaces_and_non_paint_properties_are_atomic_refusals() {
    let (mut state, id) = state();
    let before = state.snapshot.clone();
    for (workspace, token, color, ttl_ms) in [
        (2, FILL, "#00000000", 1000),
        (2, FILL, "#000000", 0),
        (2, FILL, "#000000", 300001),
        (2, "Padding", "#000000", 1000),
        (1, FILL, "#000000", 1000),
    ] {
        let binding = Paint {
            choices: vec![color.into()],
            ttl_ms,
            ..declaration()
        };
        assert!(
            mutate(
                &mut state,
                Mutation::SetPaint {
                    workspace,
                    placement: id.clone(),
                    token: token.into(),
                    binding: Some(binding)
                }
            )
            .is_err()
        );
    }
    let mut metadata = before.placements[0].metadata.clone();
    metadata.paint.clear();
    assert!(
        mutate(
            &mut state,
            Mutation::SetMetadata {
                placement: id,
                metadata
            }
        )
        .is_err()
    );
    assert_eq!(state.snapshot, before);
}

#[test]
fn semantic_part_reset_releases_only_that_property_and_requires_deliberate_resume() {
    use nucleus::canvas::authoring::{Change, PartEdit, TokenValue, edits};
    let (mut state, id) = state();
    let bind = |name: &str| Mutation::SetPaint {
        workspace: 2,
        placement: id.clone(),
        token: name.into(),
        binding: Some(declaration()),
    };
    for token in [FILL, "SandBorder"] {
        mutate(&mut state, bind(token)).unwrap();
    }
    let patch = |change| Mutation::Patch {
        placement: id.clone(),
        changes: vec![change],
    };
    let mut edit = PartEdit::default();
    edit.tokens.insert("radius".into(), TokenValue::Number(8.));
    edit.token_uses.insert("background".into(), "Accent".into());
    let set = |edit| {
        patch(Change::SetPart {
            part: "face".into(),
            edit,
        })
    };
    mutate(&mut state, set(edit.clone())).unwrap();
    let item = &state.snapshot.placements[0];
    assert!(item.metadata.paint[FILL].paused);
    assert!(!item.metadata.paint["SandBorder"].paused);
    assert_eq!(edits(&item.component).parts["face"], edit);
    let before = state.snapshot.clone();
    assert!(mutate(&mut state, bind(FILL)).is_err());
    for reference in ["undefined", "Padding", "CanvasGrid", "SandBackground"] {
        let mut incompatible = edit.clone();
        incompatible
            .token_uses
            .insert("background".into(), reference.into());
        assert!(mutate(&mut state, set(incompatible)).is_err());
    }
    for reference in ["background", "border"] {
        let mut conflicting = edit.clone();
        conflicting
            .token_uses
            .insert("background".into(), reference.into());
        conflicting
            .token_uses
            .insert("border".into(), "background".into());
        assert!(mutate(&mut state, set(conflicting)).is_err());
    }
    let mut conflicting = edit.clone();
    conflicting
        .tokens
        .insert("background".into(), TokenValue::Color([1, 2, 3, 255]));
    assert!(mutate(&mut state, set(conflicting)).is_err());
    assert_eq!(state.snapshot, before);
    let color = |value| {
        patch(Change::SetToken {
            part: "face".into(),
            token: "background".into(),
            value,
        })
    };
    let receipt = mutate(&mut state, color(Some(TokenValue::Color([1, 2, 3, 255])))).unwrap();
    let current = edits(&state.snapshot.placements[0].component);
    assert!(current.parts["face"].token_uses.is_empty());
    mutate(&mut state, Mutation::UndoChanges { receipt }).unwrap();
    assert_eq!(
        edits(&state.snapshot.placements[0].component).parts["face"],
        edit
    );
    mutate(&mut state, color(None)).unwrap();
    let item = &state.snapshot.placements[0];
    let reset = edits(&item.component);
    assert!(reset.parts["face"].token_uses.is_empty());
    assert_eq!(reset.parts["face"].tokens, edit.tokens);
    assert!(item.metadata.paint[FILL].paused);
    mutate(&mut state, bind(FILL)).unwrap();
    assert!(!state.snapshot.placements[0].metadata.paint[FILL].paused);
}

#[test]
fn workspace_copy_keeps_direct_semantic_assignments_and_rejects_unresolved_inputs() {
    use nucleus::canvas::authoring::{Edits, edits};
    let mut doc = project();
    let mut parts = Edits::default();
    let face = parts.parts.entry("face".into()).or_default();
    face.token_uses.insert("background".into(), "Accent".into());
    face.token_uses.insert("padding".into(), "Padding".into());
    doc.layout.items[0].parts = Some(serde_json::to_value(&parts).unwrap());
    let source = doc.render().unwrap();
    assert_eq!(Definition::parse(&source).unwrap(), doc);
    let (mut state, _) = state();
    mutate(&mut state, Mutation::CreateFrom { source }).unwrap();
    let copied = state
        .snapshot
        .placements
        .iter()
        .find(|item| item.workspace == 3)
        .unwrap();
    assert_eq!(edits(&copied.component), parts);
    let before = state.snapshot.clone();
    for name in ["Unknown", "FontSize", "SandBorder"] {
        parts
            .parts
            .get_mut("face")
            .unwrap()
            .token_uses
            .insert("background".into(), name.into());
        doc.layout.items[0].parts = Some(serde_json::to_value(&parts).unwrap());
        if let Ok(source) = doc.render() {
            assert!(mutate(&mut state, Mutation::CreateFrom { source }).is_err());
        }
        assert_eq!(state.snapshot, before);
    }
}

#[test]
fn configuring_a_face_cannot_bypass_the_manual_override_pause() {
    use nucleus::canvas::{Component, authoring};
    let (mut state, id) = state();
    for token in [FILL, "SandBorder"] {
        mutate(
            &mut state,
            Mutation::SetPaint {
                workspace: 2,
                placement: id.clone(),
                token: token.into(),
                binding: Some(declaration()),
            },
        )
        .unwrap();
    }
    let base = authoring::base(&state.snapshot.placements[0].component).clone();
    let mut edits = authoring::Edits::default();
    edits
        .parts
        .entry("face".into())
        .or_default()
        .token_uses
        .insert("background".into(), "Accent".into());
    let receipt = mutate(
        &mut state,
        Mutation::Configure {
            placement: id,
            component: Component::Authored {
                base: Box::new(base),
                edits,
            },
        },
    )
    .unwrap();
    let bindings = &state.snapshot.placements[0].metadata.paint;
    assert!(bindings[FILL].paused);
    assert!(!bindings["SandBorder"].paused);
    mutate(&mut state, Mutation::UndoChanges { receipt }).unwrap();
    assert!(!state.snapshot.placements[0].metadata.paint[FILL].paused);
}
