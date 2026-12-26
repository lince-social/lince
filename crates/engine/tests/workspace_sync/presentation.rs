use super::*;
use engine::workspace_sync::{Layout, Listing, ListingTarget, Presentation, PresentationEdit};
use nucleus::canvas::Pinned;

fn note(text: &str, x: f64) -> Element {
    element(
        ComponentState::Text { text: text.into() },
        [x, 5.],
        [160., 54.],
    )
}

fn pin() -> Pinned {
    Pinned {
        anchor: [1., 0.],
        offset: [-20., 25.],
        scale: 1.5,
    }
}

fn grouped() -> Layout {
    let group = nucleus::new_uid("group");
    let mut layout = Layout {
        elements: vec![note("one", -100.), note("two", 100.), note("pin", 0.)],
        ..Default::default()
    };
    for e in &layout.elements[..2] {
        layout.presentation.insert(
            e.id.clone(),
            Presentation {
                group: Some(group.clone()),
                ..Default::default()
            },
        );
    }
    layout.presentation.insert(
        layout.elements[2].id.clone(),
        Presentation {
            pinned: Some(pin()),
            ..Default::default()
        },
    );
    layout
}

async fn publish(engine: &Engine, layout: &Layout) -> String {
    act(
        engine,
        Command::Publish {
            name: "Shared notes".into(),
            policy: policy(false),
            layout: json!(layout),
        },
        None,
    )
    .await
    .unwrap()
    .created
    .unwrap()
}

#[tokio::test]
async fn exact_selection_edits_merge_independent_work_and_review_overlapping_groups() {
    let (engine, _, _, guest) = fixture().await;
    let layout = grouped();
    let workspace = publish(&engine, &layout).await;
    let view = engine
        .workspace_view(Some(&guest), &workspace, &Client::default(), false)
        .await
        .unwrap();
    assert_eq!(view["layout"], json!(layout));
    let mut selected = layout.clone();
    let omitted = selected.elements.pop().unwrap();
    selected.presentation.remove(&omitted.id);
    selected.elements[0].geometry.position = [-50., 25.];
    selected.elements[1].component = note("updated", 0.).component;
    let change = layout.compare_selection(&selected).unwrap();
    let preview = act(
        &engine,
        Command::Preview {
            workspace: workspace.clone(),
            change: change.clone(),
        },
        Some(&guest),
    )
    .await
    .unwrap()
    .data
    .unwrap();
    assert_eq!(preview["layout_before"], json!(layout));
    assert_eq!(
        preview["layout_after"]["elements"][1]["component"]["state"]["text"],
        "updated"
    );
    assert_eq!(
        preview["layout_after"]["elements"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(preview["consequences"], json!([]));
    propose(
        &engine,
        &workspace,
        Change::Resize {
            element: omitted.id.clone(),
            size: [240., 60.],
        },
        None,
    )
    .await;
    let command = Command::Propose {
        workspace: workspace.clone(),
        base_revision: 1,
        request_id: nucleus::new_uid("request"),
        change,
    };
    let result = act(&engine, command.clone(), Some(&guest))
        .await
        .unwrap()
        .data
        .unwrap();
    assert_eq!(result["state"], "applied");
    assert_eq!(result["revision"], 3);
    assert_eq!(
        act(&engine, command, Some(&guest))
            .await
            .unwrap()
            .data
            .unwrap(),
        result
    );
    let after = engine
        .workspace_view(None, &workspace, &Client::default(), false)
        .await
        .unwrap();
    assert_eq!(
        after["layout"]["elements"][2]["geometry"]["size"],
        json!([240., 60.])
    );
    assert_eq!(
        after["layout"]["presentation"][omitted.id.as_str()]["pinned"],
        json!(pin())
    );
    selected.elements[0].geometry.position = [-18., 32.];
    let reply = act(
        &engine,
        Command::Propose {
            workspace: workspace.clone(),
            base_revision: 1,
            request_id: nucleus::new_uid("request"),
            change: layout.compare_selection(&selected).unwrap(),
        },
        Some(&guest),
    )
    .await
    .unwrap()
    .data
    .unwrap();
    assert_eq!(reply["state"], "pending");
    assert_eq!(revision(&engine, &workspace).await, 3);
    let mut partial = selected.clone();
    partial.elements.truncate(1);
    partial.presentation.clear();
    assert!(layout.compare_selection(&partial).is_err());
    assert!(
        act(
            &engine,
            Command::Preview {
                workspace: workspace.clone(),
                change: Change::Move {
                    element: layout.elements[0].id.clone(),
                    position: [0., 0.]
                }
            },
            Some(&guest)
        )
        .await
        .is_err()
    );
    assert_eq!(revision(&engine, &workspace).await, 3);
}

async fn second_editor(engine: &Engine) -> String {
    let other = store::records::create(
        &engine.store.pool,
        store::records::NewRecord {
            slug: None,
            kind: nucleus::RecordKind::Person,
            head: "Second editor",
            body: "",
            quantity: store::exact::zero(),
        },
    )
    .await
    .unwrap()
    .uid;
    engine
        .act(
            Action::AssignRoles {
                person: other.clone(),
                roles: vec!["Editor".into()],
                expected_revision: 0,
            },
            None,
        )
        .await
        .unwrap();
    other
}

#[tokio::test]
async fn restricted_record_members_cannot_be_inferred_from_filtered_groups_or_pin_colours() {
    let (engine, _, record, guest) = fixture().await;
    let mut layout = grouped();
    let member = layout.elements[0].id.clone();
    let group = layout.presentation[&member].group.clone().unwrap();
    layout.elements[0].component = Component::Builtin {
        state: ComponentState::Record {
            record: record.clone(),
            mode: Default::default(),
            start_call: None,
        },
    };
    let workspace = publish(&engine, &layout).await;
    let other = second_editor(&engine).await;
    let revision = store::auth::person_access(&engine.store.pool, &guest)
        .await
        .unwrap()
        .map_or(0, |a| a.revision);
    store::auth::compare_and_set_read_filter(
        &engine.store.pool,
        &guest,
        Some(r#"{"any":[]}"#),
        revision,
    )
    .await
    .unwrap();
    let full = engine
        .workspace_view(Some(&other), &workspace, &Client::default(), false)
        .await
        .unwrap();
    assert_eq!(full["layout"], json!(layout));
    assert!(
        engine
            .workspace_view(Some(&guest), &workspace, &Client::default(), false)
            .await
            .is_err()
    );
    let view = engine
        .workspace_view(Some(&guest), &workspace, &Client::default(), true)
        .await
        .unwrap();
    let wire = view.to_string();
    for private in [&member, &group, &record] {
        assert!(!wire.contains(private.as_str()));
    }
    assert_eq!(view["can_edit"], false);
    let permitted: Layout = serde_json::from_value(view["layout"].clone()).unwrap();
    assert_eq!(permitted.elements.len(), 2);
    assert_eq!(permitted.presentation.len(), 1);
    permitted.validate().unwrap();
    let mut unsafe_style = layout.clone();
    unsafe_style
        .presentation
        .get_mut(&member)
        .unwrap()
        .tokens
        .insert("SandBackground".into(), "#334455".into());
    assert!(unsafe_style.validate().is_err());
    for key in ["record", "SandBackground", "SandBorder"] {
        let mut bad = layout.clone();
        bad.presentation
            .get_mut(&layout.elements[2].id)
            .unwrap()
            .tokens
            .insert(key.into(), record.clone());
        assert!(bad.validate().is_err());
    }
    let mut invalid = layout;
    let id = invalid.elements[2].id.clone();
    invalid
        .presentation
        .get_mut(&id)
        .unwrap()
        .pinned
        .as_mut()
        .unwrap()
        .anchor[0] = 1.2;
    assert!(invalid.validate().is_err());
}

#[tokio::test]
async fn static_note_colours_need_review_and_receipts_never_restore_revoked_edit_authority() {
    let (engine, _, _, actor) = fixture().await;
    let layout = grouped();
    let workspace = publish(&engine, &layout).await;
    let id = layout.elements[2].id.clone();
    let mut selected = Layout {
        elements: vec![layout.elements[2].clone()],
        ..Default::default()
    };
    selected.presentation.insert(
        id.clone(),
        Presentation {
            pinned: Some(pin()),
            tokens: [("SandBackground".into(), "#334455".into())].into(),
            ..Default::default()
        },
    );
    let change = layout.compare_selection(&selected).unwrap();
    let command = Command::Propose {
        workspace: workspace.clone(),
        base_revision: 1,
        request_id: nucleus::new_uid("request"),
        change,
    };
    let pending = act(&engine, command.clone(), Some(&actor))
        .await
        .unwrap()
        .data
        .unwrap();
    assert_eq!(pending["state"], "pending");
    let proposal = pending["proposal"].as_str().unwrap();
    let review_preview = Command::PreviewProposal {
        workspace: workspace.clone(),
        proposal: proposal.into(),
    };
    let preview = act(&engine, review_preview.clone(), None)
        .await
        .unwrap()
        .data
        .unwrap();
    assert_eq!(
        preview["layout_after"]["presentation"][id.as_str()]["tokens"]["SandBackground"],
        "#334455"
    );
    let mut restricted = policy(false);
    restricted["editors"] = json!({"everyone":false,"actors":[],"roles":[]});
    approve_change(&engine, &workspace, Change::Policy { policy: restricted }).await;
    assert!(act(&engine, command, Some(&actor)).await.is_err());
    assert!(act(&engine, review_preview, None).await.is_err());
    assert!(review(&engine, &workspace, proposal, true).await.is_err());
    let host = engine
        .workspace_view(None, &workspace, &Client::default(), false)
        .await
        .unwrap();
    assert_eq!(host["layout"], json!(layout));
}

#[tokio::test]
async fn presentation_never_reactivates_suspended_controls_or_changes_a_hit_target_without_review()
{
    let (engine, workspace, record, _) = fixture().await;
    let button = element(
        ComponentState::Button {
            label: "Apply".into(),
            action: json!({"action":"workspace-record","record":record,"changes":{"quantity":"+=1"}}),
        },
        [10., 20.],
        [150., 80.],
    );
    let id = button.id.clone();
    approve_change(&engine, &workspace, Change::Add { element: button }).await;
    approve_change(
        &engine,
        &workspace,
        Change::Policy {
            policy: policy(true),
        },
    )
    .await;
    let filtered = engine
        .workspace_view(None, &workspace, &Client::default(), true)
        .await
        .unwrap();
    assert_eq!(filtered["layout"]["disabled_controls"], json!([id]));
    let change = Change::Presentation {
        edits: vec![PresentationEdit {
            element: id.clone(),
            record: None,
            geometry: Some(Geometry {
                position: [0., 0.],
                size: [100., 100.],
            }),
            text: None,
            presentation: None,
        }],
    };
    assert!(
        act(
            &engine,
            Command::Preview {
                workspace: workspace.clone(),
                change
            },
            None
        )
        .await
        .is_err()
    );
    let pending = propose(
        &engine,
        &workspace,
        Change::Move {
            element: id.clone(),
            position: [42., 43.],
        },
        None,
    )
    .await;
    assert_eq!(pending["state"], "pending");
    review(
        &engine,
        &workspace,
        pending["proposal"].as_str().unwrap(),
        true,
    )
    .await
    .unwrap();
    let current = engine
        .workspace_view(None, &workspace, &Client::default(), false)
        .await
        .unwrap();
    assert_eq!(current["layout"]["disabled_controls"], json!([id]));
}

fn listing(target: ListingTarget) -> Listing {
    Listing {
        uid: nucleus::new_uid("r"),
        title: "Design group".into(),
        description: "Shared study".into(),
        tags: vec![],
        target,
    }
}

async fn checked(engine: &Engine, listing: &Listing) -> Command {
    let preview = act(
        engine,
        Command::PreviewListing {
            listing: listing.clone(),
        },
        None,
    )
    .await
    .unwrap()
    .data
    .unwrap();
    Command::PublishListing {
        listing: listing.clone(),
        proof: preview["proof"].as_str().unwrap().into(),
    }
}

#[tokio::test]
async fn catalog_is_an_independent_record_with_review_retry_and_fresh_workspace_authority() {
    let (engine, workspace, _, actor) = fixture().await;
    let listing = listing(ListingTarget::Hosted {
        workspace: workspace.clone(),
    });
    assert!(
        act(
            &engine,
            Command::PreviewListing {
                listing: listing.clone()
            },
            Some(&actor)
        )
        .await
        .is_err()
    );
    let stale = checked(&engine, &listing).await;
    propose(
        &engine,
        &workspace,
        Change::Rename {
            name: "New destination".into(),
        },
        None,
    )
    .await;
    assert!(act(&engine, stale, None).await.is_err());
    assert!(
        store::records::get(&engine.store.pool, &listing.uid)
            .await
            .unwrap()
            .is_none()
    );
    let publish = checked(&engine, &listing).await;
    for _ in 0..2 {
        let reply = act(&engine, publish.clone(), None).await.unwrap();
        assert_eq!(reply.created.as_deref(), Some(listing.uid.as_str()));
    }
    assert_eq!(revision(&engine, &workspace).await, 2);
    let open = Command::OpenListing {
        record: listing.uid.clone(),
    };
    let receipt = act(&engine, open.clone(), Some(&actor))
        .await
        .unwrap()
        .data
        .unwrap();
    assert_eq!(receipt["destination"]["workspace"], workspace);
    assert!(receipt["destination"].get("layout").is_none());
    let mut changed = policy(false);
    changed["viewers"] = json!({"everyone":false,"actors":[],"roles":[]});
    approve_change(&engine, &workspace, Change::Policy { policy: changed }).await;
    assert!(act(&engine, open.clone(), Some(&actor)).await.is_err());
    engine
        .act(
            Action::DeleteRecord {
                target: listing.uid,
            },
            None,
        )
        .await
        .unwrap();
    assert!(act(&engine, open, None).await.is_err());
    assert_eq!(revision(&engine, &workspace).await, 3);
}

#[tokio::test]
async fn template_catalog_checks_both_records_and_never_returns_or_executes_source() {
    use nucleus::canvas::declaration::{Definition, Template};
    let (engine, _, _, actor) = fixture().await;
    let source = Definition {
        uid: nucleus::new_uid("r"),
        slug: "study-template".into(),
        name: "Study".into(),
        description: "Private template contents".into(),
        layout: serde_json::from_value(json!({"version":1,"physics":false,"items":[]})).unwrap(),
    };
    let body = Template::export(&source)
        .unwrap()
        .render(false)
        .unwrap()
        .root;
    let record = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: "Shared template".into(),
                body,
                quantity: 0.,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let listing = listing(ListingTarget::Template {
        record: record.clone(),
    });
    act(&engine, checked(&engine, &listing).await, None)
        .await
        .unwrap();
    let open = Command::OpenListing {
        record: listing.uid.clone(),
    };
    let reply = act(&engine, open.clone(), Some(&actor))
        .await
        .unwrap()
        .data
        .unwrap();
    assert_eq!(reply["destination"]["template"], record);
    assert!(!reply.to_string().contains("Private template contents"));
    let role = store::auth::role_by_name(&engine.store.pool, "Editor")
        .await
        .unwrap()
        .unwrap();
    store::role_policies::set(
        &engine.store.pool,
        role,
        &json!({"read":{"uid_eq":listing.uid},"grants":[]}),
        0,
    )
    .await
    .unwrap();
    assert!(act(&engine, open.clone(), Some(&actor)).await.is_err());
    engine
        .act(
            Action::EditRecordText {
                target: record,
                head: None,
                body: Some("No longer a template".into()),
            },
            None,
        )
        .await
        .unwrap();
    assert!(act(&engine, open, None).await.is_err());
}

#[tokio::test]
async fn detached_card_geometry_and_author_identity_stay_private_on_reconnect() {
    let dir = tempfile::tempdir().unwrap();
    let db = format!("sqlite://{}", dir.path().join("host.sqlite").display());
    let (engine, workspace, record, guest) = fixture_on(Engine::open(&db).await.unwrap()).await;
    let other = second_editor(&engine).await;
    let role = store::auth::role_by_name(&engine.store.pool, "Editor")
        .await
        .unwrap()
        .unwrap();
    let permission =
        store::auth::ensure_permission(&engine.store.pool, "workspace", "access_control")
            .await
            .unwrap();
    store::auth::grant(&engine.store.pool, role, permission)
        .await
        .unwrap();
    let item = element(
        ComponentState::Record {
            record: record.clone(),
            mode: Default::default(),
            start_call: None,
        },
        [0.; 2],
        [100.; 2],
    );
    let id = item.id.clone();
    propose(
        &engine,
        &workspace,
        Change::Add { element: item },
        Some(&other),
    )
    .await;
    let movement = prepared(
        &engine,
        &workspace,
        Change::Move {
            element: id.clone(),
            position: [9999., 8888.],
        },
        Some(&guest),
    )
    .await
    .unwrap();
    let receipt = act(&engine, movement.clone(), Some(&guest))
        .await
        .unwrap()
        .data;
    let pending = propose(
        &engine,
        &workspace,
        Change::Configure {
            element: id.clone(),
            component: note("New label", 0.).component,
        },
        Some(&other),
    )
    .await;
    assert_eq!(pending["state"], "pending");
    let proposal = pending["proposal"].as_str().unwrap();
    propose(
        &engine,
        &workspace,
        Change::Remove {
            element: id.clone(),
        },
        Some(&other),
    )
    .await;
    propose(
        &engine,
        &workspace,
        Change::Rename {
            name: "Current".into(),
        },
        Some(&other),
    )
    .await;
    let history = Command::History {
        workspace: workspace.clone(),
        before: None,
    };
    let all = act(&engine, history.clone(), Some(&guest))
        .await
        .unwrap()
        .data
        .unwrap();
    assert_eq!(all["changes"].as_array().unwrap().len(), 5);
    let initial = engine
        .workspace_view(Some(&guest), &workspace, &Client::default(), false)
        .await
        .unwrap();
    assert!(initial["access"].is_string());
    assert_eq!(
        initial["access"],
        engine
            .workspace_view(Some(&guest), &workspace, &Client::default(), false)
            .await
            .unwrap()["access"]
    );
    assert_eq!(
        act(&engine, movement.clone(), Some(&guest))
            .await
            .unwrap()
            .data,
        receipt
    );
    let revision = store::auth::person_access(&engine.store.pool, &guest)
        .await
        .unwrap()
        .unwrap()
        .revision;
    store::auth::compare_and_set_read_filter(
        &engine.store.pool,
        &guest,
        Some(r#"{"any":[]}"#),
        revision,
    )
    .await
    .unwrap();
    let restricted = engine
        .workspace_view(Some(&guest), &workspace, &Client::default(), false)
        .await
        .unwrap();
    assert_eq!(initial["revision"], restricted["revision"]);
    assert_eq!(initial["layout"], restricted["layout"]);
    assert_ne!(initial["access"], restricted["access"]);
    drop(engine);
    let engine = Engine::open(&db).await.unwrap();
    let limited = act(&engine, history.clone(), Some(&guest))
        .await
        .unwrap()
        .data
        .unwrap();
    assert_eq!(limited["changes"].as_array().unwrap().len(), 1);
    assert_eq!(limited["changes"][0]["change"]["name"], "Current");
    assert!(limited["changes"][0]["actor"].is_null());
    for secret in [&record[..], &id, &other, "[9999.0,8888.0]", proposal] {
        assert!(!limited.to_string().contains(secret));
    }
    assert_eq!(
        act(&engine, history.clone(), Some(&other))
            .await
            .unwrap()
            .data,
        Some(all)
    );
    assert!(act(&engine, movement, Some(&guest)).await.is_err());
    let decline = decision(&engine, &workspace, proposal, false)
        .await
        .unwrap();
    assert!(act(&engine, decline.clone(), Some(&guest)).await.is_err());
    act(&engine, decline, Some(&other)).await.unwrap();
    store::sqlx::query("UPDATE workspace_change SET record_scope=NULL WHERE workspace_uid=?")
        .bind(&workspace)
        .execute(&engine.store.pool)
        .await
        .unwrap();
    let unknown = act(&engine, history.clone(), Some(&other))
        .await
        .unwrap()
        .data
        .unwrap();
    assert!(unknown["changes"].as_array().unwrap().is_empty());
    let local = act(&engine, history.clone(), None)
        .await
        .unwrap()
        .data
        .unwrap();
    assert_eq!(local["changes"].as_array().unwrap().len(), 5);
    store::auth::revoke(&engine.store.pool, role, permission)
        .await
        .unwrap();
    assert!(act(&engine, history, Some(&other)).await.is_err());
}

#[tokio::test]
async fn disjoint_card_crossings_keep_the_reviewed_base_and_target() {
    let (engine, _, first, _) = fixture().await;
    let second = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: "Second".into(),
                body: String::new(),
                quantity: 0.,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let card = |record: &str| {
        element(
            ComponentState::Record {
                record: record.into(),
                mode: Default::default(),
                start_call: None,
            },
            [300., 0.],
            [50.; 2],
        )
    };
    let a = card(&first);
    let b = card(&second);
    let area = element(
        ComponentState::Area {
            immunity: Default::default(),
            strength: 0,
        },
        [0.; 2],
        [200.; 2],
    );
    let layout = Layout {
        elements: vec![a.clone(), b.clone(), area.clone()],
        areas: [(
            area.id,
            engine::area_transition::RecordChanges {
                quantity: Some("+=1".into()),
                ..Default::default()
            },
        )]
        .into(),
        ..Default::default()
    };
    let workspace = act(
        &engine,
        Command::Publish {
            name: "Two cards".into(),
            policy: policy(true),
            layout: json!(layout),
        },
        None,
    )
    .await
    .unwrap()
    .created
    .unwrap();
    let move_to = |card: &Element, x: f64| Change::Move {
        element: card.id.clone(),
        position: [x, 0.],
    };
    let one = prepared(&engine, &workspace, move_to(&a, 0.), None)
        .await
        .unwrap();
    let two = prepared(&engine, &workspace, move_to(&b, 50.), None)
        .await
        .unwrap();
    assert_eq!(
        act(&engine, one, None).await.unwrap().data.unwrap()["state"],
        "applied"
    );
    let mut forged = two.clone();
    let Command::Propose { base_revision, .. } = &mut forged else {
        unreachable!()
    };
    assert_eq!(*base_revision, 1);
    *base_revision = 2;
    assert!(act(&engine, forged, None).await.is_err());
    let result = act(&engine, two.clone(), None).await.unwrap().data.unwrap();
    assert_eq!(result["state"], "applied");
    assert_eq!(result["revision"], 3);
    assert_eq!(act(&engine, two, None).await.unwrap().data.unwrap(), result);
    propose(&engine, &workspace, move_to(&a, 300.), None).await;
    let stale = prepared(&engine, &workspace, move_to(&a, 0.), None)
        .await
        .unwrap();
    propose(&engine, &workspace, move_to(&a, 400.), None).await;
    assert!(act(&engine, stale, None).await.is_err());
    let different = prepared(&engine, &workspace, move_to(&a, 0.), None)
        .await
        .unwrap();
    engine
        .write_record_text(&first, Some("Changed"), None)
        .await
        .unwrap();
    propose(&engine, &workspace, move_to(&b, 500.), None).await;
    assert!(act(&engine, different, None).await.is_err());
    for id in [&first, &second] {
        assert_eq!(
            store::records::get(&engine.store.pool, id)
                .await
                .unwrap()
                .unwrap()
                .quantity,
            store::exact::one()
        );
    }
}

#[tokio::test]
async fn publication_review_and_commit_both_exclude_private_owners_and_unavailable_policy_targets()
{
    let (engine, _, record, guest) = fixture().await;
    let mut private = note("Local", 0.);
    private.component = Component::Composition {
        composition: nucleus::canvas::Composition {
            name: "Conversation".into(),
            parts: vec![nucleus::canvas::Part {
                id: "title".into(),
                geometry: private.geometry.clone(),
                component: private.component,
                events: vec![],
            }],
            origin: Some(nucleus::component::composition::Origin {
                agent: record.clone(),
                thread: guest.clone(),
            }),
        },
    };
    let missing = nucleus::new_uid("r");
    let mut restricted = policy(false);
    restricted["ceiling"]["read"] = json!({"uid_eq":missing});
    for (element, policy) in [(private, policy(false)), (note("Public", 0.), restricted)] {
        let layout = json!({"elements":[element],"areas":{}});
        let report = act(
            &engine,
            Command::ValidateImport {
                name: "Import".into(),
                layout: layout.clone(),
                policy: policy.clone(),
            },
            None,
        )
        .await
        .unwrap()
        .data
        .unwrap();
        assert_eq!(report["ready"], false);
        for secret in [&record, &guest, &missing] {
            assert!(!report.to_string().contains(secret.as_str()));
        }
        assert!(
            act(
                &engine,
                Command::Publish {
                    name: "Import".into(),
                    layout,
                    policy
                },
                None
            )
            .await
            .is_err()
        );
    }
}
