use nucleus::canvas::{Mutation, Request, declaration::Definition};

fn desk() -> Definition {
    Definition::parse(
        r##"Project desk (@project-desk: 0) { r_8C7KHNCDGDCPJB0B0M9WXCX1RM
A workspace for Tuesday.
} r_8C7KHNCDGDCPJB0B0M9WXCX1RM

Extension @project-desk "lince.workspace" {
    version 1
    physics false
    themes { day { scheme "Light" } night { scheme "Moss" tokens { Accent "#FF8080" } } }
    theme "day"
    items [{
        id "placement_8C7KHNCDGDCPJB0B0M9WXCX1RM"
        kind "todo"
        center [20 40]
        size [500 600]
        config { show-ids false }
    }]
}
"##,
    )
    .unwrap()
}

#[test]
fn workspace_definition_is_inert_bounded_and_round_trips() {
    let mut a = desk();
    a.layout.items[0].parts =
        Some(serde_json::json!({"root/0":{"text":"a \"word\"\n中文"},"_key_abc":42}));
    let source = a.render().unwrap();
    assert_eq!(Definition::parse(&source).unwrap(), a);
    for invalid in [
        source.replace("lince.workspace", "lince.vocabulary"),
        source.replace("version 1", "version 2"),
        source.replace("version 1", "command \"run\""),
        source.replace("physics false", "physics true physics false"),
        source.replace("@project-desk \"", "@another \""),
        format!("{source}\n{source}"),
    ] {
        assert!(Definition::parse(&invalid).is_err());
    }
}

#[test]
fn disjoint_updates_are_one_request_conflicts_and_wiring_are_inert() {
    let a = desk();
    let mut live = a.clone();
    live.layout.items[0].size = [90., 100.];
    let mut file = a.clone();
    file.layout.theme = Some("night".into());
    file.layout.items[0].center = [105., 102.];
    file.layout.items[0]
        .config
        .insert("show-ids".into(), true.into());
    let Some(Request::Mutate {
        mutation: Mutation::Batch { mutations },
        expected_revision: 12,
        ..
    }) = a.external_edit(&live, &file, 43, 12).unwrap()
    else {
        panic!()
    };
    assert_eq!(mutations.len(), 3);
    assert!(matches!(&mutations[2],Mutation::SetSetting{key,..} if key == "todo.show-ids"));
    assert!(a.external_edit(&file, &file, 43, 12).unwrap().is_none());
    live.layout.items[0].center[0] = 999.;
    assert!(a.external_edit(&live, &file, 43, 12).is_err());
    file.layout.items[0]
        .config
        .insert("protein".into(), "new".into());
    assert!(a.external_edit(&a, &file, 43, 12).is_err());
    file.layout.items.clear();
    assert!(a.external_edit(&a, &file, 43, 12).is_err());
}

#[test]
fn copy_remaps_local_links_is_paused_replays_and_undoes_once() {
    use nucleus::canvas::{Descriptor, Response, Snapshot, State, Workspace};
    let mut definition = desk();
    let switch = &mut definition.layout.items[0];
    switch.kind = "square".into();
    switch.id = "toggle".into();
    switch.config.clear();
    switch.group = Some("pair".into());
    let mut note = switch.clone();
    note.id = "message".into();
    note.kind = "editable-sand".into();
    note.visibility = Some(nucleus::canvas::declaration::Visibility::Reveal {
        trigger: switch.id.clone(),
        hide_ms: 500,
    });
    switch.target = Some(note.id.clone());
    let ids = vec![switch.id.clone(), note.id.clone()];
    definition.layout.items.push(note);
    definition.layout.tiling=Some(serde_json::from_value(serde_json::json!({
        "mode":"columns","gap":16,"columns":[{"width":"half","tiles":[{"height":{"auto":1},"members":ids}]}]
    })).unwrap());
    let mut invalid = definition.clone();
    let members = &mut invalid.layout.tiling.as_mut().unwrap().columns[0].tiles[0].members;
    members.push(members[0].clone());
    assert!(invalid.validate().is_err());
    definition.layout.physics = true;
    let registry = ["square", "editable-sand"]
        .map(|kind| Descriptor {
            kind: kind.into(),
            name: kind.into(),
            description: String::new(),
            settings: Default::default(),
            max_bindings: 0,
            placeable: true,
            configurable: true,
            composable: false,
            unavailable_reason: None,
        })
        .to_vec();
    let mut state = State::new(
        Snapshot {
            revision: 0,
            active_workspace: 1,
            workspaces: vec![Workspace {
                id: 1,
                name: "Main".into(),
                center: [0., 0.],
                zoom: 1.,
                style: Default::default(),
                tiling: None,
                dynamics: Default::default(), environment: Default::default(),
                view: None,
            }],
            placements: vec![],
            next_offset: None,
        },
        registry,
    )
    .unwrap();
    let request_id = nucleus::new_uid("request");
    let request = Request::Mutate {
        request_id: request_id.clone(),
        expected_revision: 0,
        mutation: Mutation::CreateFrom {
            source: definition.render().unwrap(),
        },
    };
    let response = state.handle(&request).unwrap();
    assert!(matches!(&response,Response::Receipt{receipt} if receipt.revision==1));
    assert_eq!(state.handle(&request).unwrap(), response);
    assert_eq!(state.snapshot.workspaces.len(), 2);
    assert!(state.snapshot.workspaces[1].dynamics.rules.paused);
    assert!(!state.snapshot.workspaces[1].dynamics.physics);
    assert_eq!(
        state.snapshot.workspaces[1].style.theme.as_deref(),
        Some("day")
    );
    assert_eq!(state.next_workspace_id(), 3);
    let items = &state.snapshot.placements;
    assert_eq!(items.len(), 2);
    assert_eq!(
        state.snapshot.workspaces[1]
            .tiling
            .as_ref()
            .unwrap()
            .members()
            .collect::<Vec<_>>(),
        vec![&items[0].id, &items[1].id]
    );
    assert_eq!(items[0].metadata.target.as_ref(), Some(&items[1].id));
    assert_eq!(
        items[1].metadata.visibility,
        Some(nucleus::canvas::declaration::Visibility::Reveal {
            trigger: items[0].id.clone(),
            hide_ms: 500
        })
    );
    assert!(items[0].group.is_some());
    assert_eq!(items[0].group, items[1].group);
    assert!(
        items
            .iter()
            .all(|i| i.workspace == 2 && nucleus::valid_uid(&i.id, "placement"))
    );
    let mut invalid = definition.copy(&request_id).unwrap();
    invalid.operations_mut()[1] = Mutation::RenameWorkspace {
        workspace: 1,
        name: "Tampered".into(),
    };
    assert!(
        state
            .handle(&Request::Mutate {
                request_id: nucleus::new_uid("request"),
                expected_revision: 1,
                mutation: invalid
            })
            .is_err()
    );
    state
        .handle(&Request::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: 1,
            mutation: Mutation::Undo {
                receipt: request_id,
            },
        })
        .unwrap();
    assert_eq!(state.snapshot.workspaces.len(), 1);
    assert!(state.snapshot.placements.is_empty());
}

#[test]
fn copies_cannot_launch_commands_and_file_edits_only_restrict_rules() {
    let mut file = desk();
    file.layout.items[0].kind = "program".into();
    file.layout.items[0].config =
        std::collections::BTreeMap::from([("app_id".into(), "org.example.Reader".into())]);
    let key = nucleus::new_uid("request");
    file.copy(&key).unwrap();
    file.layout.items[0]
        .config
        .insert("command".into(), "run".into());
    assert!(file.copy(&key).is_err());
    let mut paused = desk();
    paused.layout.rules.paused = true;
    assert!(
        desk()
            .external_edit(&desk(), &paused, 1, 0)
            .unwrap()
            .is_some()
    );
    assert!(paused.external_edit(&paused, &desk(), 1, 0).is_err());
}

#[test]
fn split_projects_resolve_once_preserve_order_and_never_follow_user_paths() {
    use nucleus::canvas::declaration::Project;
    let mut full = desk();
    let mut second = full.layout.items[0].clone();
    second.id = "other".into();
    full.layout.items.push(second);
    let project = Project::render(&full, true).unwrap();
    assert_eq!(project.parts.len(), 2);
    assert_eq!(project.definition().unwrap(), full);
    assert!(Definition::parse(&project.root).is_err());
    let first = project.parts.keys().next().unwrap();
    assert!(
        Project::read(
            project.root.replace(first, "../outside.lingua"),
            |_| panic!("path followed")
        )
        .is_err()
    );
    let mut missing = project.clone();
    missing.parts.remove(first);
    assert!(missing.definition().is_err());
    let mut newer = full.clone();
    newer.layout.items[0].center[0] += 200.;
    let updated = Project::render(&newer, true).unwrap();
    assert_eq!(
        updated
            .parts
            .keys()
            .filter(|k| project.parts.contains_key(*k))
            .count(),
        1
    );
    assert_eq!(
        Project::render(&newer, false).unwrap().root,
        newer.render().unwrap()
    );
    let mut wrong = project.clone();
    let value = wrong.parts.get_mut(first).unwrap();
    *value = value.replace("lince.workspace.part", "lince.workspace");
    assert!(wrong.definition().is_err());
}

#[test]
fn composition_import_keeps_nested_layout_and_rechecks_all_links() {
    let mut d = desk();
    let item = &mut d.layout.items[0];
    item.kind = "composition".into();
    item.config.clear();
    let uid = nucleus::new_uid("r");
    item.state.insert("data".into(),serde_json::json!({
        "kind":"composition","composition":{
            "name":"Reading","parts":[
                {"id":"caption","position":[17,21],"size":[120,40],"component":{"kind":"text","text":"Today"}},
                {"id":"card","position":[0,90],"size":[200,100],"component":{"kind":"record","record":uid}}
            ]
        }
    }));
    let request = nucleus::new_uid("request");
    assert!(d.copy(&request).is_err());
    d.layout.items[0].bindings.push(uid);
    let restored = Definition::parse(&d.render().unwrap()).unwrap();
    let Mutation::Batch { mutations } = restored.copy(&request).unwrap() else {
        panic!()
    };
    let state = mutations
        .into_iter()
        .find_map(|m| match m {
            Mutation::AddWithMetadata {
                component: nucleus::canvas::Component::Builtin { state },
                ..
            } => Some(state),
            _ => None,
        })
        .unwrap();
    let nucleus::component::ComponentState::Composition { composition } = state else {
        panic!()
    };
    assert_eq!(composition.parts[0].position, [17, 21]);
    assert_eq!(composition.parts[1].id, "card");
    let body = d.layout.items[0].state.get_mut("data").unwrap();
    body["composition"]["parts"][0]["events"] =
        serde_json::json!([{"event":"click","action":{"action":"delete-record"}}]);
    assert!(d.copy(&request).is_err());
}

#[test]
fn area_import_keeps_the_shape_and_never_arms_it() {
    let mut d = desk();
    let item = &mut d.layout.items[0];
    item.kind = "area".into();
    item.config.clear();
    item.config.insert("activate".into(), true.into());
    item.config.insert(
        "configuration".into(),
        serde_json::json!({"shape":"ellipse"}),
    );
    let Mutation::Batch { mutations } = d.copy(&nucleus::new_uid("request")).unwrap() else {
        panic!()
    };
    assert!(mutations.iter().any(|m|matches!(m,Mutation::AddWithMetadata {
        component:nucleus::canvas::Component::Native {kind,settings,..},..
    } if kind=="area" && settings["activate"]==false && settings["configuration"]=="{\"shape\":\"ellipse\"}")));
}

#[test]
fn reading_desk_is_a_valid_private_copy_with_one_relinked_control() {
    let source = include_str!("../examples/Workspace.lingua");
    let definition = Definition::parse(source).unwrap();
    let Mutation::Batch { mutations } = definition.copy(&nucleus::new_uid("request")).unwrap()
    else {
        panic!()
    };
    let items = mutations
        .iter()
        .filter_map(|m| match m {
            Mutation::AddWithMetadata {
                placement,
                metadata,
                ..
            } => Some((placement, metadata)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].1.target.as_ref(), Some(items[1].0));
    assert_ne!(items[1].0, "notes");
    assert_eq!(items[0].1.tokens["SandBackground"], "#25508C");
    assert_eq!(
        Definition::parse(&definition.render().unwrap()).unwrap(),
        definition
    );
}

#[test]
fn a_copy_cannot_quietly_drop_its_owners_private_behavior() {
    let mut definition = desk();
    definition.layout.items[0].requires_owner = true;
    let recovered = Definition::parse(&definition.render().unwrap()).unwrap();
    let err = recovered.copy(&nucleus::new_uid("request")).unwrap_err();
    assert!(err.contains("in its owner"));
}

#[test]
fn file_token_edits_merge_with_other_edits_to_the_same_inactive_theme() {
    let base = desk();
    let mut live = base.clone();
    let mut file = base.clone();
    live.layout
        .themes
        .get_mut("night")
        .unwrap()
        .tokens
        .insert("Padding".into(), "12".into());
    file.layout
        .themes
        .get_mut("night")
        .unwrap()
        .tokens
        .remove("Accent");
    let Some(Request::Mutate {
        mutation: Mutation::Batch { mutations },
        ..
    }) = base.external_edit(&live, &file, 7, 4).unwrap()
    else {
        panic!()
    };
    assert!(
        matches!(mutations.as_slice(), [Mutation::SetToken { workspace:7,theme:Some(theme),placement:None,token,value:None }] if theme=="night" && token=="Accent")
    );
    file.layout.themes.get_mut("night").unwrap().scheme = "Light".into();
    let Some(Request::Mutate {
        mutation: Mutation::Batch { mutations },
        ..
    }) = base.external_edit(&live, &file, 7, 4).unwrap()
    else {
        panic!()
    };
    assert!(
        matches!(&mutations[0], Mutation::DefineTheme { theme:Some(theme),.. } if theme.scheme=="Light" && theme.tokens["Padding"]=="12")
    );
    live.layout
        .themes
        .get_mut("night")
        .unwrap()
        .tokens
        .insert("Accent".into(), "#204081".into());
    assert!(base.external_edit(&live, &file, 7, 4).is_err());
}

#[test]
fn a_saved_protein_reference_is_explicitly_bound_before_copy() {
    let mut file = desk();
    let protein = nucleus::new_uid("r");
    file.layout.items[0]
        .config
        .insert("protein".into(), protein.clone().into());
    assert!(file.copy(&nucleus::new_uid("request")).is_err());
    file.layout.items[0].bindings.push(protein.clone());
    let Mutation::Batch { mutations } = file.copy(&nucleus::new_uid("request")).unwrap() else {
        panic!()
    };
    assert!(
        mutations
            .iter()
            .any(|m| matches!(m,Mutation::AddWithMetadata {
        component:nucleus::canvas::Component::Native{settings,bindings,..},..
    } if settings["todo.protein"]==protein && bindings==std::slice::from_ref(&protein)))
    );
}
