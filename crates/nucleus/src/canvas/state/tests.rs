use std::{collections::BTreeMap, sync::Arc};

use super::{MAX_PLACEMENTS, MAX_UNDO_RECEIPTS, Mutation, Request, Response, Snapshot, State};
use crate::{
    canvas::{Component, Descriptor, Geometry, Placement, Workspace},
    component::ComponentState,
};
fn state() -> State {
    State::new(
        Snapshot {
            revision: 0,
            active_workspace: 1,
            workspaces: vec![Workspace {
                id: 1,
                name: "Main".into(),
                center: [0.0, 0.0],
                zoom: 1.0,
                tiling: None,
                dynamics: Default::default(), environment: Default::default(),
                style: Default::default(),
                view: None,
            }],
            placements: vec![],
            next_offset: None,
        },
        vec![],
    )
    .unwrap()
}
fn mutate(state: &State, mutation: Mutation) -> Request {
    Request::Mutate {
        request_id: crate::new_uid("request"),
        expected_revision: state.snapshot.revision,
        mutation,
    }
}
#[test]
fn registry_refresh_preserves_receipts_and_rejects_invalid_replacements_atomically() {
    let mut state = state();
    let request = mutate(
        &state,
        Mutation::RenameWorkspace {
            workspace: 1,
            name: "Camera".into(),
        },
    );
    let receipt = state.handle(&request).unwrap();
    let descriptor = Descriptor {
        kind: "video".into(),
        name: "Video Castle".into(),
        description: String::new(),
        settings: BTreeMap::new(),
        max_bindings: 0,
        placeable: true,
        configurable: true,
        composable: true,
        unavailable_reason: None,
    };
    state.refresh_registry(vec![descriptor.clone()]).unwrap();
    assert_eq!(state.handle(&request).unwrap(), receipt);
    let before = serde_json::to_value(&state).unwrap();
    assert!(
        state
            .refresh_registry(vec![descriptor.clone(), descriptor])
            .is_err()
    );
    assert_eq!(serde_json::to_value(&state).unwrap(), before);
    let Response::Receipt { receipt } = receipt else {
        panic!("expected a receipt, got {receipt:?}");
    };
    let undo = mutate(
        &state,
        Mutation::Undo {
            receipt: receipt.request_id,
        },
    );
    state.handle(&undo).unwrap();
    assert_eq!(state.snapshot.workspaces[0].name, "Main");
}

#[test]
fn crud_persists_receipts_rejects_stale_edits_and_preserves_binding() {
    let mut state = state();
    let placement = crate::new_uid("placement");
    let record = crate::new_uid("r");
    let add = mutate(
        &state,
        Mutation::Add {
            placement: placement.clone(),
            workspace: 1,
            component: Component::Builtin {
                state: ComponentState::Record {
                    record: record.clone(),
                    mode: Default::default(),
                    start_call: None,
                },
            },
            geometry: Geometry {
                position: [1.0, 2.0],
                size: [100.0, 100.0],
            },
        },
    );
    let first = state.handle(&add).unwrap();
    assert_eq!(state.handle(&add).unwrap(), first);
    assert_eq!(state.snapshot.placements.len(), 1);
    let mut restored: State = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored.handle(&add).unwrap(), first);
    let stale = Request::Mutate {
        request_id: crate::new_uid("request"),
        expected_revision: 0,
        mutation: Mutation::Remove {
            placement: placement.clone(),
        },
    };
    assert!(restored.handle(&stale).is_err());
    let request = mutate(
        &restored,
        Mutation::Move {
            placement: placement.clone(),
            workspace: 1,
            position: [9.0, 9.0],
        },
    );
    restored.handle(&request).unwrap();
    assert_eq!(
        restored.snapshot.placements[0].component.records(),
        vec![record.as_str()]
    );
    let request = mutate(
        &restored,
        Mutation::Remove {
            placement: placement.clone(),
        },
    );
    let response = restored.handle(&request).unwrap();
    let Response::Receipt { receipt } = response else {
        panic!("expected a receipt, got {response:?}");
    };
    assert!(restored.snapshot.placements.is_empty());
    let undo = mutate(
        &restored,
        Mutation::Undo {
            receipt: receipt.request_id,
        },
    );
    restored.handle(&undo).unwrap();
    assert_eq!(restored.snapshot.placements[0].id, placement);
}
#[test]
fn removing_a_workspace_removes_contents_and_keeps_last_workspace() {
    let mut state = state();
    let create = mutate(
        &state,
        Mutation::CreateWorkspace {
            name: "Second".into(),
        },
    );
    state.handle(&create).unwrap();
    let rename = mutate(
        &state,
        Mutation::RenameWorkspace {
            workspace: 1,
            name: "Renamed inactive".into(),
        },
    );
    state.handle(&rename).unwrap();
    assert_eq!(state.snapshot.workspaces[0].name, "Renamed inactive");
    let remove = mutate(&state, Mutation::RemoveWorkspace { workspace: 2 });
    state.handle(&remove).unwrap();
    assert_eq!(state.snapshot.active_workspace, 1);
    let remove = mutate(&state, Mutation::RemoveWorkspace { workspace: 1 });
    assert!(state.handle(&remove).is_err());
}
#[test]
fn generated_compositions_cannot_be_reconfigured_to_drop_protection() {
    let mut state = state();
    let id = crate::new_uid("placement");
    let component = Component::Builtin {
        state: ComponentState::Composition {
            composition: crate::component::Composition {
                name: "Protected".into(),
                origin: Some(crate::component::composition::Origin {
                    agent: crate::new_uid("r"),
                    thread: crate::new_uid("r"),
                }),
                parts: vec![crate::component::Part {
                    settings: Default::default(),
                    id: "text".into(),
                    position: [0, 0],
                    size: [100, 100],
                    component: ComponentState::Text {
                        text: "Inside".into(),
                    },
                    events: vec![],
                }],
            },
        },
    };
    state
        .handle(&mutate(
            &state,
            Mutation::Add {
                placement: id.clone(),
                workspace: 1,
                component,
                geometry: Geometry {
                    position: [0.0, 0.0],
                    size: [100.0, 100.0],
                },
            },
        ))
        .unwrap();
    let change = mutate(
        &state,
        Mutation::Configure {
            placement: id,
            component: Component::Builtin {
                state: ComponentState::Text {
                    text: "Unprotected".into(),
                },
            },
        },
    );
    assert!(state.handle(&change).is_err());
}
#[test]
fn populated_canvas_has_bounded_cost_and_never_replays_evicted_requests() {
    let mut state = state();
    let mut first = None;
    for index in 0..MAX_PLACEMENTS {
        let request = mutate(
            &state,
            Mutation::Add {
                placement: crate::new_uid("placement"),
                workspace: 1,
                component: Component::Builtin {
                    state: ComponentState::Text {
                        text: format!("Panel {index}"),
                    },
                },
                geometry: Geometry {
                    position: [f64::from(u32::try_from(index).unwrap()), 0.0],
                    size: [100.0, 100.0],
                },
            },
        );
        if first.is_none() {
            first = Some(request.clone());
        }
        state.handle(&request).unwrap();
    }
    assert_eq!(state.receipts.len(), MAX_UNDO_RECEIPTS);
    state.validate().unwrap();
    assert!(state.handle(&first.unwrap()).is_err());
    let before = state.snapshot.clone();
    let request = mutate(
        &state,
        Mutation::Add {
            placement: state.snapshot.placements[0].id.clone(),
            workspace: 1,
            component: Component::Builtin {
                state: ComponentState::Text {
                    text: "Duplicate".into(),
                },
            },
            geometry: Geometry {
                position: [0.0, 0.0],
                size: [100.0, 100.0],
            },
        },
    );
    assert!(state.handle(&request).is_err());
    assert_eq!(state.snapshot, before);
}
#[test]
fn inspection_pages_do_not_limit_the_whole_canvas_to_one_page() {
    let mut state = state();
    for _ in 0..300 {
        let snapshot = Arc::make_mut(&mut state.snapshot);
        snapshot.placements.push(Placement {
            id: crate::new_uid("placement"),
            workspace: 1,
            component: Component::Builtin {
                state: ComponentState::Text {
                    text: "Existing panel".into(),
                },
            },
            geometry: Geometry {
                position: [0.0, 0.0],
                size: [100.0, 100.0],
            },
            selected: false,
            group: None,
            metadata: Default::default(),
        });
    }
    state.validate().unwrap();
    let response = state
        .handle(&Request::Inspect {
            workspace: None,
            selected_only: false,
            offset: 0,
            limit: 256,
        })
        .unwrap();
    let Response::Snapshot { snapshot } = response else {
        panic!("expected a snapshot, got {response:?}");
    };
    assert_eq!(snapshot.placements.len(), 256);
    assert_eq!(snapshot.next_offset, Some(256));
    let remove = mutate(
        &state,
        Mutation::Remove {
            placement: state
                .snapshot
                .placements
                .last()
                .expect("the canvas has 300 placements")
                .id
                .clone(),
        },
    );
    state.handle(&remove).unwrap();
    assert_eq!(state.snapshot.placements.len(), 299);
    state
        .handle(&mutate(
            &state,
            Mutation::CreateWorkspace {
                name: "Destination".into(),
            },
        ))
        .unwrap();
    let response = state
        .handle(&mutate(&state, Mutation::RemoveWorkspace { workspace: 1 }))
        .unwrap();
    let Response::Receipt { receipt } = response else {
        panic!("expected a receipt, got {response:?}");
    };
    assert_eq!(receipt.affected_count, 299);
    assert_eq!(receipt.affected_placements.len(), 256);
    assert!(state.snapshot.placements.is_empty());
}
#[test]
fn deleted_workspace_identifiers_are_never_reassigned() {
    let mut state = state();
    state
        .handle(&mutate(
            &state,
            Mutation::CreateWorkspace { name: "Old".into() },
        ))
        .unwrap();
    state
        .handle(&mutate(&state, Mutation::RemoveWorkspace { workspace: 2 }))
        .unwrap();
    let mut restored: State = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    restored.validate().unwrap();
    restored
        .handle(&mutate(
            &restored,
            Mutation::CreateWorkspace { name: "New".into() },
        ))
        .unwrap();
    assert_eq!(restored.snapshot.active_workspace, 3);
    assert!(
        restored
            .handle(&mutate(
                &restored,
                Mutation::SwitchWorkspace { workspace: 2 }
            ))
            .is_err()
    );
}

#[test]
fn a_state_restored_from_kept_receipts_finds_retries_and_refuses_their_undo() {
    let mut state = state();
    let request = mutate(
        &state,
        Mutation::RenameWorkspace {
            workspace: 1,
            name: "Camera".into(),
        },
    );
    let Response::Receipt { receipt } = state.handle(&request).unwrap() else {
        panic!("expected a receipt");
    };
    let kept = state.kept_receipts();
    assert_eq!(kept.len(), 1);
    let encoded = serde_json::to_vec(&kept).unwrap();
    assert!(encoded.len() < 1024, "a kept receipt holds no snapshot");
    let head = state.head();
    let mut restored = State::restore(
        state.snapshot.as_ref().clone(),
        vec![],
        head,
        serde_json::from_slice(&encoded).unwrap(),
    )
    .unwrap();
    assert_eq!(restored.snapshot.revision, head.revision + 1);
    assert_eq!(
        restored.handle(&request).unwrap(),
        Response::Receipt {
            receipt: receipt.clone()
        },
        "a retry returns the recorded receipt"
    );
    let undo = mutate(
        &restored,
        Mutation::Undo {
            receipt: receipt.request_id,
        },
    );
    assert!(restored.handle(&undo).is_err());
    assert_eq!(restored.snapshot.workspaces[0].name, "Camera");
}

#[test]
fn batch_is_atomic_validated_and_has_one_undo_receipt() {
    use crate::canvas::style::Theme;
    let mut state = state();
    let define = Mutation::DefineTheme {
        workspace: 1,
        name: "night".into(),
        theme: Some(Theme {
            scheme: "Moss".into(),
            tokens: Default::default(),
        }),
    };
    let select = Mutation::SetTheme {
        workspace: 1,
        value: Some("night".into()),
    };
    let accent = Mutation::SetToken {
        workspace: 1,
        placement: None,
        theme: Some("night".into()),
        token: "Accent".into(),
        value: Some("#00FF00".into()),
    };
    let batch = |mutations| Mutation::Batch { mutations };
    let before = state.snapshot.clone();
    for invalid in [
        batch(vec![]),
        batch(vec![define.clone(), batch(vec![select.clone()])]),
        batch(vec![define.clone(); 257]),
        batch(vec![select.clone()]),
        batch(vec![
            define.clone(),
            Mutation::RemoveWorkspace { workspace: 1 },
        ]),
        batch(vec![
            define.clone(),
            Mutation::Resize {
                placement: crate::new_uid("placement"),
                size: [1., 1.],
            },
        ]),
    ] {
        assert!(state.handle(&mutate(&state, invalid)).is_err());
        assert_eq!(state.snapshot, before);
    }
    let request = mutate(&state, batch(vec![define, select, accent]));
    let Response::Receipt { receipt } = state.handle(&request).unwrap() else {
        panic!()
    };
    assert_eq!(receipt.revision, 1);
    assert_eq!(
        state.snapshot.workspaces[0].style.themes["night"].tokens["Accent"],
        "#00FF00"
    );
    state.handle(&request).unwrap();
    let undo = mutate(
        &state,
        Mutation::Undo {
            receipt: receipt.request_id,
        },
    );
    state.handle(&undo).unwrap();
    assert_eq!(state.snapshot.workspaces, before.workspaces);
}

#[test]
fn token_patch_only_changes_the_named_value() {
    use crate::canvas::authoring::{Change, Edits, TokenValue};
    let mut edits = Edits::default();
    let part = "root/0".to_string();
    edits.parts.entry(part.clone()).or_default().text = Some("Corrected".into());
    let before = edits.clone();
    let set = |value| Change::SetToken {
        part: part.clone(),
        token: "background".into(),
        value,
    };
    edits
        .apply(&set(Some(TokenValue::Color([1, 2, 3, 255]))))
        .unwrap();
    assert_eq!(edits.parts[&part].text.as_deref(), Some("Corrected"));
    edits.apply(&set(None)).unwrap();
    assert_eq!(edits, before);
}

#[test]
fn guarded_token_undo_keeps_later_overrides_and_refuses_a_conflict() {
    let mut state = state();
    let id = crate::new_uid("placement");
    let add = mutate(
        &state,
        Mutation::Add {
            placement: id.clone(),
            workspace: 1,
            component: Component::Builtin {
                state: ComponentState::Text {
                    text: "Note".into(),
                },
            },
            geometry: Geometry {
                position: [1., 1.],
                size: [80., 80.],
            },
        },
    );
    state.handle(&add).unwrap();
    let paint = |state: &mut State, token: &str, value: &str| {
        let request = mutate(
            state,
            Mutation::SetToken {
                workspace: 1,
                placement: Some(id.clone()),
                theme: None,
                token: token.into(),
                value: Some(value.into()),
            },
        );
        let Response::Receipt { receipt } = state.handle(&request).unwrap() else {
            panic!()
        };
        receipt.request_id
    };
    let blue = paint(&mut state, "SandBackground", "#1155AA");
    let ink = paint(&mut state, "SandInk", "#101010");
    let undo = mutate(&state, Mutation::UndoChanges { receipt: blue });
    state.handle(&undo).unwrap();
    let tokens = &state.snapshot.placements[0].metadata.tokens;
    assert!(!tokens.contains_key("SandBackground"));
    assert_eq!(tokens["SandInk"], "#101010");
    paint(&mut state, "SandInk", "#333333");
    let undo = mutate(&state, Mutation::UndoChanges { receipt: ink });
    assert!(state.handle(&undo).is_err());
    assert_eq!(
        state.snapshot.placements[0].metadata.tokens["SandInk"],
        "#333333"
    );
}

#[test]
fn delta_measurements_match_full_validation_and_expire_on_snapshot_replacement() {
    let mut state = state();
    let id = crate::new_uid("placement");
    let add = mutate(
        &state,
        Mutation::Add {
            placement: id.clone(),
            workspace: 1,
            component: Component::Builtin {
                state: ComponentState::Text {
                    text: "Snow 雪".into(),
                },
            },
            geometry: Geometry {
                position: [1., 1.],
                size: [80., 80.],
            },
        },
    );
    state.handle(&add).unwrap();
    for i in 1..105 {
        let x = f64::from(i);
        let request = mutate(
            &state,
            Mutation::Batch {
                mutations: vec![
                    Mutation::Move {
                        placement: id.clone(),
                        workspace: 1,
                        position: [-x * 1.25, 1. / x],
                    },
                    Mutation::Resize {
                        placement: id.clone(),
                        size: [x + 80., 100.],
                    },
                    Mutation::SetToken {
                        workspace: 1,
                        placement: (i % 2 == 0).then(|| id.clone()),
                        theme: None,
                        token: "SandInk".into(),
                        value: ((i - 1) % 4 < 2).then(|| "#112233".into()),
                    },
                ],
            },
        );
        state.handle(&request).unwrap();
        let bytes = state.current_measure().unwrap().bytes;
        assert_eq!(bytes, state.snapshot.measure_full().unwrap());
        let receipt = state.receipts.last().unwrap();
        assert_eq!(
            receipt.encoded_bytes,
            Some(super::encoded_len(&(&receipt.before, &receipt.after)).unwrap())
        );
        if i == 38 {
            state = serde_json::from_value(serde_json::to_value(&state).unwrap()).unwrap();
            assert!(state.current_measure().is_none());
        }
    }
    let request = mutate(
        &state,
        Mutation::Move {
            placement: id,
            workspace: 1,
            position: [30., 20.],
        },
    );
    Arc::make_mut(&mut state.snapshot).active_workspace = 999;
    assert!(state.current_measure().is_none());
    assert!(state.handle(&request).is_err());
    assert_eq!(state.snapshot.revision, 105);
}
