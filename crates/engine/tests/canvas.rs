#![cfg(test)]

use engine::{Engine, actions::Action};
use nucleus::canvas::{
    Component, Geometry, Mutation, Placement, Request, Response, Snapshot, State, Workspace,
};
use std::sync::Arc;
use tokio::sync::Mutex;

fn initial() -> State {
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
                dynamics: Default::default(),
                environment: Default::default(),
                style: Default::default(),
                view: None,
            }],
            placements: Vec::<Placement>::new(),
            next_offset: None,
        },
        vec![],
    )
    .unwrap()
}

#[tokio::test]
async fn canvas_actions_require_a_host_and_exact_acknowledgements() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    assert!(
        engine
            .act(
                Action::Canvas {
                    canvas: None,
                    request: Request::Registry
                },
                None
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("No local canvas")
    );
    let canvas = nucleus::new_uid("canvas");
    let mut receiver = engine
        .register_canvas(canvas.clone(), "Desktop".into(), vec![])
        .unwrap();
    assert!(
        engine
            .register_canvas(canvas.clone(), "Duplicate".into(), vec![])
            .is_err()
    );
    let request_id = nucleus::new_uid("request");
    let action = Action::Canvas {
        canvas: Some(canvas),
        request: Request::Mutate {
            request_id: request_id.clone(),
            expected_revision: 0,
            mutation: Mutation::CreateWorkspace {
                name: "Second".into(),
            },
        },
    };
    let task = tokio::spawn({
        let engine = engine.clone();
        let action = action.clone();
        async move { engine.act(action, None).await }
    });
    let call = receiver.recv().await.unwrap();
    assert!(!task.is_finished());
    call.complete(Ok(Response::Receipt {
        receipt: nucleus::canvas::Receipt {
            request_id: "wrong".into(),
            revision: 1,
            persistence: nucleus::canvas::Persistence::Saved,
            affected_placements: vec![],
            affected_count: 0,
            workspace: Some(2),
        },
    }))
    .unwrap();
    assert!(
        task.await
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("invalid mutation acknowledgement")
    );
    drop(receiver);
    assert!(engine.connected_canvases().is_empty());
}

#[tokio::test]
async fn canvas_crud_runs_through_actions_and_deduplicates_without_deleting_records() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let record = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: "Habits".into(),
                body: String::new(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let state = Arc::new(Mutex::new(initial()));
    let mut receiver = engine
        .register_canvas(nucleus::new_uid("canvas"), "Desktop".into(), vec![])
        .unwrap();
    let worker = tokio::spawn({
        let state = state.clone();
        async move {
            while let Some(call) = receiver.recv().await {
                if call.is_cancelled() {
                    continue;
                }
                let mut state = state.lock().await;
                let result = state.handle(&call.request);
                call.complete(result).unwrap();
            }
        }
    });
    let placement = nucleus::new_uid("placement");
    let request_id = nucleus::new_uid("request");
    let add = Action::Canvas {
        canvas: None,
        request: Request::Mutate {
            request_id: request_id.clone(),
            expected_revision: 0,
            mutation: Mutation::Add {
                placement: placement.clone(),
                workspace: 1,
                component: Component::Builtin {
                    state: nucleus::component::ComponentState::Record {
                        record: record.clone(),
                        mode: Default::default(),
                        start_call: None,
                    },
                },
                geometry: Geometry {
                    position: [0.0, 0.0],
                    size: [200.0, 150.0],
                },
            },
        },
    };
    let first = engine.act(add.clone(), None).await.unwrap().data;
    assert_eq!(engine.act(add, None).await.unwrap().data, first);
    assert_eq!(state.lock().await.snapshot.placements.len(), 1);
    let wrong = Action::Canvas {
        canvas: None,
        request: Request::Mutate {
            request_id,
            expected_revision: 0,
            mutation: Mutation::Remove {
                placement: placement.clone(),
            },
        },
    };
    assert!(
        engine
            .act(wrong, None)
            .await
            .unwrap_err()
            .to_string()
            .contains("different parameters")
    );
    let remove = Action::Canvas {
        canvas: None,
        request: Request::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: 1,
            mutation: Mutation::Remove { placement },
        },
    };
    engine.act(remove, None).await.unwrap();
    assert!(state.lock().await.snapshot.placements.is_empty());
    assert!(
        store::records::get(&engine.store.pool, &record)
            .await
            .unwrap()
            .is_some()
    );
    worker.abort();
}

#[tokio::test]
async fn fiote_scope_can_be_revoked_before_canvas_application() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let mut receiver = engine
        .register_canvas(nucleus::new_uid("canvas"), "Desktop".into(), vec![])
        .unwrap();
    let agent = nucleus::new_uid("r");
    let thread = nucleus::new_uid("r");
    let task = tokio::spawn({
        let engine = engine.clone();
        let agent = agent.clone();
        let thread = thread.clone();
        async move {
            engine::operation_origin::fiote(
                &agent,
                &thread,
                engine.act(
                    Action::Canvas {
                        canvas: None,
                        request: Request::Mutate {
                            request_id: nucleus::new_uid("request"),
                            expected_revision: 0,
                            mutation: Mutation::CreateWorkspace {
                                name: "Second".into(),
                            },
                        },
                    },
                    None,
                ),
            )
            .await
        }
    });
    let call = receiver.recv().await.unwrap();
    assert!(call.context.origin.is_some());
    engine.revoke_canvas_requests(&agent, &thread);
    assert!(call.is_cancelled());
    assert!(call.complete(Err("Revoked".into())).is_err());
    assert!(task.await.unwrap().is_err());
}

#[tokio::test]
async fn configuring_an_existing_user_placement_preserves_its_container() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let state = Arc::new(Mutex::new(initial()));
    let mut receiver = engine
        .register_canvas(nucleus::new_uid("canvas"), "Desktop".into(), vec![])
        .unwrap();
    let worker = tokio::spawn({
        let state = state.clone();
        async move {
            while let Some(call) = receiver.recv().await {
                let result = state.lock().await.handle(&call.request);
                call.complete(result).unwrap();
            }
        }
    });
    let placement = nucleus::new_uid("placement");
    let component = Component::Builtin {
        state: nucleus::component::ComponentState::Text {
            text: "My panel".into(),
        },
    };
    engine
        .act(
            Action::Canvas {
                canvas: None,
                request: Request::Mutate {
                    request_id: nucleus::new_uid("request"),
                    expected_revision: 0,
                    mutation: Mutation::Add {
                        placement: placement.clone(),
                        workspace: 1,
                        component: component.clone(),
                        geometry: Geometry {
                            position: [0.0, 0.0],
                            size: [200.0, 150.0],
                        },
                    },
                },
            },
            None,
        )
        .await
        .unwrap();
    let agent = nucleus::new_uid("r");
    let thread = nucleus::new_uid("r");
    engine::operation_origin::fiote(
        &agent,
        &thread,
        engine.act(
            Action::Canvas {
                canvas: None,
                request: Request::Mutate {
                    request_id: nucleus::new_uid("request"),
                    expected_revision: 1,
                    mutation: Mutation::Configure {
                        placement,
                        component,
                    },
                },
            },
            None,
        ),
    )
    .await
    .unwrap();
    assert!(
        state.lock().await.snapshot.placements[0]
            .component
            .origin()
            .is_none()
    );
    worker.abort();
}

#[tokio::test]
async fn canvas_targets_are_explicit_and_nonlocal_actors_are_refused() {
    let engine = Engine::open_memory().await.unwrap();
    let _first = engine
        .register_canvas(nucleus::new_uid("canvas"), "First".into(), vec![])
        .unwrap();
    let _second = engine
        .register_canvas(nucleus::new_uid("canvas"), "Second".into(), vec![])
        .unwrap();
    assert!(
        engine
            .act(
                Action::Canvas {
                    canvas: None,
                    request: Request::Registry
                },
                None
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("more than one")
    );
    let action = Action::InspectCanvases;
    let result = engine.act(action, Some(nucleus::new_uid("r"))).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn registered_native_compositions_save_with_platform_owned_provenance() {
    let engine = Engine::open_memory().await.unwrap();
    store::organs::ensure_local(&engine.store.pool, "http://canvas.test")
        .await
        .unwrap();
    let descriptor = nucleus::canvas::Descriptor {
        kind: "clock".into(),
        name: "Clock".into(),
        description: "Existing native clock".into(),
        settings: std::collections::BTreeMap::new(),
        max_bindings: 1,
        placeable: true,
        configurable: true,
        composable: true,
        unavailable_reason: None,
    };
    let _receiver = engine
        .register_canvas(
            nucleus::new_uid("canvas"),
            "Desktop".into(),
            vec![descriptor],
        )
        .unwrap();
    let missing = nucleus::canvas::Document::encode(
        "Missing".into(),
        Component::Native {
            kind: "clock".into(),
            settings: std::collections::BTreeMap::new(),
            bindings: vec![nucleus::new_uid("r")],
        },
    )
    .unwrap();
    assert!(
        engine
            .act(
                Action::CreateCustomComponent {
                    head: "Missing".into(),
                    body: missing,
                },
                None
            )
            .await
            .is_err()
    );
    let component = Component::Composition {
        composition: nucleus::canvas::Composition {
            name: "Daily".into(),
            origin: None,
            parts: vec![nucleus::canvas::Part {
                id: "clock".into(),
                geometry: Geometry {
                    position: [0.0, 0.0],
                    size: [100.0, 100.0],
                },
                component: Component::Native {
                    kind: "clock".into(),
                    settings: std::collections::BTreeMap::new(),
                    bindings: vec![],
                },
                events: vec![],
            }],
        },
    };
    let agent = nucleus::new_uid("r");
    let thread = nucleus::new_uid("r");
    let body = nucleus::canvas::Document::encode("Daily".into(), component).unwrap();
    let result = engine::operation_origin::fiote(
        &agent,
        &thread,
        engine.act(
            Action::CreateCustomComponent {
                head: "Daily".into(),
                body,
            },
            None,
        ),
    )
    .await
    .unwrap();
    let uid = result.created.unwrap();
    let row = store::records::get(&engine.store.pool, &uid)
        .await
        .unwrap()
        .unwrap();
    let document = nucleus::canvas::Document::decode(&row.body).unwrap();
    assert_eq!(document.component.origin().unwrap().agent, agent);
    assert_eq!(document.component.origin().unwrap().thread, thread);
    let mut unprotected = document.component;
    if let Component::Composition { composition } = &mut unprotected {
        composition.origin = None;
    }
    let body = nucleus::canvas::Document::encode("Daily".into(), unprotected).unwrap();
    let result = engine
        .act(
            Action::EditRecordText {
                target: uid,
                head: None,
                body: Some(body),
            },
            None,
        )
        .await;
    assert!(result.is_err());
}

#[tokio::test]
async fn scoped_workspace_action_keeps_its_origin_and_revocation_cancels_delivery() {
    use std::sync::atomic::AtomicBool;
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let canvas = nucleus::new_uid("canvas");
    let mut receiver = engine
        .register_canvas(canvas.clone(), "Local".into(), vec![])
        .unwrap();
    let mut desk = engine.attach_workspace();
    let request = Request::Mutate {
        request_id: nucleus::new_uid("request"),
        expected_revision: 0,
        mutation: Mutation::Batch {
            mutations: vec![Mutation::RenameWorkspace {
                workspace: 1,
                name: "Test".into(),
            }],
        },
    };
    assert!(
        engine
            .act_workspace_edit(
                Arc::new(AtomicBool::new(true)),
                canvas.clone(),
                request.clone()
            )
            .await
            .is_err()
    );
    let tool = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .ask_workspace(
                    "agent",
                    "record",
                    "Author",
                    "thread",
                    serde_json::json!({"op":"edit"}),
                )
                .await
        }
    });
    let work = desk.recv().await.unwrap();
    let submit = tokio::spawn({
        let engine = engine.clone();
        let live = work.live.clone();
        async move { engine.act_workspace_edit(live, canvas, request).await }
    });
    let call = receiver.recv().await.unwrap();
    assert!(call.from_workspace(&work));
    let origin = call.context.origin.as_ref().unwrap();
    assert_eq!((&*origin.agent, &*origin.thread), ("agent", "thread"));
    engine.revoke_canvas_requests("agent", "thread");
    assert!(call.is_cancelled());
    assert!(!call.from_workspace(&work));
    drop(call);
    drop(work);
    assert!(submit.await.unwrap().is_err());
    assert!(tool.await.unwrap().is_err());
}

#[test]
fn reads_and_writes_have_separate_canvas_review_and_authorization_classes() {
    let read = Action::Canvas {
        canvas: None,
        request: Request::Registry,
    };
    assert!(read.is_read_only());
    let mutating = Action::Canvas {
        canvas: None,
        request: Request::Mutate {
            expected_revision: 0,
            request_id: nucleus::new_uid("request"),
            mutation: Mutation::Batch {
                mutations: vec![
                    Mutation::Move {
                        workspace: 1,
                        placement: nucleus::new_uid("placement"),
                        position: [1., 1.],
                    },
                    Mutation::SetTheme {
                        workspace: 1,
                        value: Some("night".into()),
                    },
                ],
            },
        },
    };
    assert!(!mutating.is_read_only());
    assert!(mutating.requires_behavior_review());
}

#[tokio::test]
async fn only_local_authorized_workspace_sources_reach_canvas_as_checked_operations() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let mut receiver = engine
        .register_canvas(nucleus::new_uid("canvas"), "Local".into(), vec![])
        .unwrap();
    let source = r#"Desk (@desk: 0) { r_8C7KHNCDGDCPJB0B0M9WXCX1RM
} r_8C7KHNCDGDCPJB0B0M9WXCX1RM

Extension @desk "lince.workspace" {
    version 1
    physics true
    items [{ id "message" kind "text" center [20 40] size [180 90] state {text "Welcome"} }]
}
"#;
    let build = |source: &str| Action::Canvas {
        canvas: None,
        request: Request::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: 0,
            mutation: Mutation::CreateFrom {
                source: source.into(),
            },
        },
    };
    assert!(
        engine
            .act(build(source), Some("guest".into()))
            .await
            .is_err()
    );
    assert!(
        engine
            .act(build(&source.replace("version 1", "version 2")), None)
            .await
            .is_err()
    );
    assert!(
        engine
            .act(
                build(&source.replace("kind \"text\"", "kind \"unknown-owner\"")),
                None
            )
            .await
            .is_err()
    );
    assert!(!receiver.has_pending());
    let action = build(source);
    let worker = tokio::spawn(async move {
        let mut state = initial();
        let call = receiver.recv().await.unwrap();
        assert!(
            matches!(&call.request,Request::Mutate{mutation:Mutation::Batch{mutations},..} if matches!(mutations.first(),Some(Mutation::CreateWorkspace{..})))
        );
        let reply = state.handle(&call.request);
        call.complete(reply).unwrap();
        state
    });
    engine.act(action, None).await.unwrap();
    let state = worker.await.unwrap();
    assert_eq!(state.snapshot.active_workspace, 2);
    assert!(state.snapshot.workspaces[1].dynamics.rules.paused);
    assert!(!state.snapshot.workspaces[1].dynamics.physics);
    assert_eq!(state.snapshot.placements.len(), 1);
}

#[tokio::test]
async fn registry_exposes_public_contracts_without_opening_live_components() {
    let engine = Engine::open_memory().await.unwrap();
    let descriptor = nucleus::canvas::Descriptor {
        kind: "todo".into(),
        name: "Tasks".into(),
        description: "Task queue".into(),
        settings: nucleus::canvas::declaration::fields::schema("todo"),
        max_bindings: 32,
        placeable: true,
        configurable: true,
        composable: false,
        unavailable_reason: None,
    };
    let _host = engine
        .register_canvas(
            nucleus::new_uid("canvas"),
            "Desktop".into(),
            vec![descriptor.clone()],
        )
        .unwrap();
    let result = engine
        .act(
            Action::Canvas {
                canvas: None,
                request: Request::Registry,
            },
            None,
        )
        .await
        .unwrap()
        .data
        .unwrap();
    let Response::Registry {
        components,
        contracts,
    } = serde_json::from_value(result).unwrap()
    else {
        panic!()
    };
    assert_eq!(contracts["todo"], descriptor.contract());
    assert_eq!(components, [descriptor]);
    assert!(contracts["todo"].fields["show-ids"].file_write);
    assert!(!contracts["todo"].fields["protein"].file_write);
    assert!(!contracts["todo"].fields.contains_key("new-task"));
}

#[tokio::test]
async fn only_the_live_local_editor_can_apply_its_proposal_once_without_queue_reentry() {
    use nucleus::canvas::Editor;
    let engine = Engine::open_memory().await.unwrap();
    let canvas = nucleus::new_uid("canvas");
    let host = engine
        .register_canvas(canvas.clone(), "Desktop".into(), vec![])
        .unwrap();
    let editor = host.editor();
    let mut state = initial();
    let mutation = Mutation::OwnerEdit {
        workspace: 1,
        owner: Editor::Topology,
        digest: [7; 32],
    };
    let id = nucleus::new_uid("request");
    let request = Request::Mutate {
        request_id: id.clone(),
        expected_revision: 0,
        mutation: mutation.clone(),
    };
    assert!(state.handle(&request).is_err());
    let forged = Action::Canvas {
        canvas: Some(canvas.clone()),
        request: request.clone(),
    };
    assert!(engine.act(forged.clone(), None).await.is_err());
    assert!(!host.has_pending());
    let batch = Request::Mutate {
        request_id: id.clone(),
        expected_revision: 0,
        mutation: Mutation::Batch {
            mutations: vec![mutation],
        },
    };
    assert!(batch.validate().is_err());
    let receipt = editor
        .act(&engine, request.clone(), |call| {
            let mut changed = (*state.snapshot).clone();
            changed.active_workspace = 2;
            assert!(state.accept_owner_edit(&call.request, changed).is_err());
            assert_eq!(state.snapshot.revision, 0);
            state.accept_owner_edit(&call.request, (*state.snapshot).clone())
        })
        .await
        .unwrap();
    assert_eq!(receipt.request_id, id);
    assert_eq!(receipt.revision, 1);
    assert!(engine.act(forged, None).await.is_err());
    assert!(!host.has_pending());
    assert!(matches!(
        state.handle(&Request::Receipt {request_id: id.clone()}).unwrap(),
        Response::Receipt {receipt: saved} if saved == receipt
    ));
    assert!(
        state
            .handle(&Request::Mutate {
                request_id: nucleus::new_uid("request"),
                expected_revision: 1,
                mutation: Mutation::UndoChanges { receipt: id },
            })
            .is_err()
    );
    drop(host);
    let _new_host = engine
        .register_canvas(canvas, "New".into(), vec![])
        .unwrap();
    assert!(
        editor
            .act(&engine, request, |_| panic!("obsolete editor"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn completed_canvas_requests_cannot_cross_an_origin_revocation_or_host_replacement() {
    let engine = Engine::open_memory().await.unwrap();
    let id = nucleus::new_uid("canvas");
    let mut host = engine
        .register_canvas(id.clone(), "Owner".into(), vec![])
        .unwrap();
    let agent = nucleus::new_uid("r");
    let thread = nucleus::new_uid("r");
    let request_id = nucleus::new_uid("request");
    let action = Action::Canvas {
        canvas: Some(id.clone()),
        request: Request::Mutate {
            request_id: request_id.clone(),
            expected_revision: 0,
            mutation: Mutation::RenameWorkspace {
                workspace: 1,
                name: "Edited".into(),
            },
        },
    };
    let undo = |guarded: bool| Action::Canvas {
        canvas: Some(id.clone()),
        request: Request::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: 1,
            mutation: if guarded {
                Mutation::UndoChanges {
                    receipt: request_id.clone(),
                }
            } else {
                Mutation::Undo {
                    receipt: request_id.clone(),
                }
            },
        },
    };
    let receipt = Action::Canvas {
        canvas: Some(id.clone()),
        request: Request::Receipt {
            request_id: request_id.clone(),
        },
    };
    let submit = |thread: &str, request: Action| {
        let session = thread.to_owned();
        let agent = agent.clone();
        let engine = &engine;
        async move { engine::operation_origin::fiote(&agent, &session, engine.act(request, None)).await }
    };
    let mut state = initial();
    let (first, ()) = tokio::join!(submit(&thread, action.clone()), async {
        let call = tokio::time::timeout(std::time::Duration::from_secs(5), host.recv())
            .await
            .expect("The request must reach the authorized host")
            .unwrap();
        let answer = state.handle(&call.request);
        call.complete(answer).unwrap();
    });
    first.unwrap();
    assert!(submit("another-thread", action.clone()).await.is_err());
    assert!(submit("another-thread", receipt.clone()).await.is_err());
    for guarded in [false, true] {
        assert!(submit("another-thread", undo(guarded)).await.is_err());
    }
    assert!(!host.has_pending());
    let (locked, ()) = tokio::join!(submit(&thread, action.clone()), async {
        let call = tokio::time::timeout(std::time::Duration::from_secs(5), host.recv())
            .await
            .expect("The request must reach the authorized host")
            .unwrap();
        assert!(matches!(call.request, Request::Receipt { .. }));
        call.complete(Err("Canvas locked".into())).unwrap();
    });
    assert!(locked.is_err());
    let (permitted, ()) = tokio::join!(submit(&thread, undo(true)), async {
        let call = tokio::time::timeout(std::time::Duration::from_secs(5), host.recv())
            .await
            .expect("Only this session may request reversal")
            .unwrap();
        assert!(matches!(
            call.request,
            Request::Mutate {
                mutation: Mutation::UndoChanges { .. },
                ..
            }
        ));
        call.complete(Err("The owner detected a later change.".into()))
            .unwrap();
    });
    assert!(permitted.is_err());
    engine.revoke_canvas_requests(&agent, &thread);
    for request in [action.clone(), receipt.clone(), undo(false), undo(true)] {
        assert!(submit(&thread, request).await.is_err());
    }
    assert!(!host.has_pending());
    drop(host);
    let replacement = engine
        .register_canvas(id, "Replacement".into(), vec![])
        .unwrap();
    assert!(submit(&thread, action).await.is_err());
    assert!(submit(&thread, receipt).await.is_err());
    assert!(!replacement.has_pending());
}
