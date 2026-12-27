use super::*;
use api::declaration::Definition;
use lince_scene::{NewPlacement, NewWorkspace, Workspace, WorldPos, ZAt};

fn desk() -> (Scene, Pid) {
    let mut s = Scene::new();
    let ws = Pid::generate();
    s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
        workspace: Workspace::new(ws, "Owner check", 0),
        settings: vec![],
    })))
    .unwrap();
    (s, ws)
}

fn add(scene: &mut Scene, ws: Pid, mut item: NewItem) {
    item.placement.workspace = ws;
    scene
        .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: item.placement,
            area: item.area,
            settings: item.settings,
            at: ZAt::Top,
        })))
        .unwrap();
}

fn place(scene: &mut Scene, ws: Pid, kind: &str, settings: Vec<(Text, Value)>) {
    let item = NewItem {
        placement: Placement::new(
            Pid::generate(),
            ws,
            Content::Native { kind: kind.into() },
            WorldPos::from_units([16., 40., 0.]),
            [400., 320.],
        ),
        settings,
        area: None,
    };
    add(scene, ws, item)
}

fn checked(scene: &Scene, ws: Pid) -> Definition {
    let (_, d) = super::super::checkpoint::record_for_test(scene, ws).unwrap();
    let source = d.render().unwrap();
    assert!(!source.contains("private-string"));
    assert!(!source.contains("file:0123456789abcdef0123456789abcdef"));
    d.check_transfer().unwrap();
    let parsed = Definition::parse(&source).unwrap();
    assert_eq!(parsed, d);
    parsed
}

fn copy_component(d: &Definition) -> api::Component {
    let batch = d.copy(&nucleus::new_uid("request")).unwrap();
    batch
        .operations()
        .iter()
        .find_map(|op| match op {
            api::Mutation::AddWithMetadata { component, .. } => Some(component.clone()),
            _ => None,
        })
        .unwrap()
}

fn remount(component: &api::Component) -> Definition {
    let (mut s, ws) = desk();
    component.validate(&registry(), false).unwrap();
    let geometry = api::Geometry {
        position: [16., 40.],
        size: [400., 320.],
    };
    let new_item = build(component, Pid::generate(), ws, &geometry).unwrap();
    add(&mut s, ws, new_item);
    checked(&s, ws)
}

#[test]
fn every_catalogue_owner_has_one_bounded_contract_with_no_unclassified_settings() {
    let descriptors = registry();
    api::validate_registry(&descriptors).unwrap();
    let reply = api::Response::registry(&descriptors).unwrap();
    let body = serde_json::to_string(&reply).unwrap();
    assert!(body.len() <= api::MAX_BYTES);
    assert!(!body.contains("todo.new-task") && !body.contains("ide.tools"));
    let api::Response::Registry { contracts, .. } = reply else {
        panic!()
    };
    assert_eq!(contracts.len(), descriptors.len());
    for entry in crate::store::KINDS
        .iter()
        .filter(|e| e.kind != crate::records::RELATION)
    {
        let name = slug(entry.kind);
        let contract = &contracts[&name];
        assert_eq!(contract.version, fields::version());
        assert!(contract.owner_only_by_default);
        assert_eq!(contract.fields.len(), keys(entry.kind).len(), "{name}");
        for key in keys(entry.kind) {
            let field = &contract.fields[fields::field(key)];
            assert_eq!(field.setting, schema(entry.kind)[*key]);
            assert_eq!(field.section, fields::section(key));
            assert_eq!(
                field.file_write,
                fields::automatic(&name, fields::field(key)).is_some()
            );
        }
    }
    assert!(!contracts["unavailable"].configure);
    assert_eq!(contracts["unavailable"].adapter, fields::Adapter::Missing);
}

#[test]
fn authored_native_capture_uses_current_values_and_excludes_drafts_commands_and_grants() {
    let (mut s, ws) = desk();
    let old = api::Component::Authored {
        base: Box::new(native(
            "todo",
            BTreeMap::from([("todo.show-ids".into(), json!(false))]),
            vec![],
        )),
        edits: Default::default(),
    };
    place(
        &mut s,
        ws,
        "todo",
        vec![
            (
                COMPONENT.into(),
                Value::Text(serde_json::to_string(&old).unwrap().into()),
            ),
            (
                "todo.protein".into(),
                Value::Text(crate::component_settings::kanban_query()),
            ),
            ("todo.show-ids".into(), Value::Bool(true)),
            ("todo.new-task".into(), Value::Text("private-string".into())),
        ],
    );
    place(
        &mut s,
        ws,
        "ide.castle",
        vec![
            (
                "ide.tools".into(),
                Value::Text("external-command-private-string".into()),
            ),
            (
                "ide.root".into(),
                Value::Text("file:0123456789abcdef0123456789abcdef".into()),
            ),
            ("ide.sidebar".into(), Value::Int(240)),
            ("ide.autosave".into(), Value::Int(2)),
        ],
    );
    let mut d = checked(&s, ws);
    let ide = d.layout.items.iter().find(|i| i.kind == "ide").unwrap();
    assert_eq!(ide.config["sidebar"], 240);
    assert_eq!(ide.config["autosave"], 2);
    assert_eq!(ide.config.len(), 2);
    d.layout.items.retain(|i| i.kind == "todo");
    let todo = &d.layout.items[0];
    assert_eq!(todo.config["protein"]["source"], "record");
    assert_eq!(todo.config["show-ids"], true);
    assert!(todo.parts.is_some());
    assert_eq!(todo.config.len(), 2);
    let mounted = remount(&copy_component(&d));
    assert_eq!(mounted.layout.items[0].config, todo.config);
    assert_eq!(mounted.layout.items[0].parts, todo.parts);
}

#[test]
fn calendar_navigation_round_trips_as_typed_state_and_invalid_fields_need_the_owner() {
    let (mut s, ws) = desk();
    place(
        &mut s,
        ws,
        "boards.calendar",
        vec![
            ("calendar.year".into(), Value::Int(2027)),
            ("calendar.month".into(), Value::Int(11)),
            ("calendar.start".into(), Value::Int(20000)),
            ("calendar.end".into(), Value::Int(20010)),
            ("calendar.setting-end".into(), Value::Bool(true)),
            (
                "calendar.area".into(),
                Value::List(Arc::from([
                    Value::Text("Garden".into()),
                    Value::Text(json!({"source":"record"}).to_string().into()),
                ])),
            ),
            ("calendar.zone".into(), Value::Text("Europe/Paris".into())),
        ],
    );
    let d = checked(&s, ws);
    let calendar = &d.layout.items[0];
    assert_eq!(calendar.state["month"], 11);
    assert_eq!(calendar.state["year"], 2027);
    assert_eq!(calendar.config["zone"], "Europe/Paris");
    assert_eq!(
        calendar.config["area"],
        json!({"name":"Garden","query":{"source":"record"}})
    );
    assert_eq!(calendar.state["start"], 20000);
    assert_eq!(calendar.state["end"], 20010);
    assert_eq!(calendar.state["setting-end"], true);
    let restored = remount(&copy_component(&d));
    assert_eq!(restored.layout.items[0].state, calendar.state);
    assert_eq!(restored.layout.items[0].config, calendar.config);
    place(
        &mut s,
        ws,
        "boards.calendar",
        vec![
            ("calendar.month".into(), Value::Int(13)),
            ("calendar.zone".into(), Value::Text("private-string".into())),
        ],
    );
    let d = checked(&s, ws);
    assert!(
        d.layout
            .items
            .iter()
            .any(|i| i.requires_owner && i.config.is_empty() && i.state.is_empty())
    );
    assert!(d.copy(&nucleus::new_uid("request")).is_err());
}

#[test]
fn an_absent_native_owner_stays_inactive_and_keeps_its_identity_across_remounts() {
    let (mut s, ws) = desk();
    place(
        &mut s,
        ws,
        "foreign.panel",
        vec![
            (
                "secret.command".into(),
                Value::Text("private-string".into()),
            ),
            (COMPONENT.into(), Value::Text("private-string".into())),
        ],
    );
    let mut d = checked(&s, ws);
    let slot = &mut d.layout.items[0];
    assert_eq!(slot.kind, "foreign--panel");
    assert!(slot.requires_owner && slot.config.is_empty() && slot.state.is_empty());
    slot.schema = 6;
    let restored = remount(&copy_component(&d));
    let item = &restored.layout.items[0];
    assert_eq!(item.kind, "foreign--panel");
    assert_eq!(item.schema, 6);
    assert!(item.requires_owner && item.config.is_empty() && item.bindings.is_empty());
}

#[test]
fn store_kanban_serializes_structured_regions_and_disarms_a_private_copy() {
    let (mut s, ws) = desk();
    let (items, group) = kanban::store_board();
    s.apply(&SceneOp::AddGroup {
        group: Box::new(group),
        settings: Vec::new(),
    })
    .unwrap();
    for item in items {
        add(&mut s, ws, item);
    }
    let d = checked(&s, ws);
    assert_eq!(d.layout.items.len(), 1);
    let board = &d.layout.items[0];
    assert_eq!(board.kind, "kanban");
    assert_eq!(board.config["query"]["source"], "record");
    let areas = board.state["data"]["areas"].as_array().unwrap();
    assert_eq!(areas.len(), 8);
    let configuration = &areas[1]["settings"]["configuration"];
    assert_eq!(configuration["filter"]["source"], "record");
    assert!(configuration.get("area.name").is_none());
    let template = api::declaration::Template::export(&d).unwrap();
    assert_eq!(template.inputs().len(), 1);
    let (name, input) = template.inputs().first_key_value().unwrap();
    assert_eq!(*input, api::declaration::Input::Protein);
    let project = template.render(false).unwrap();
    let (_, portable) =
        api::declaration::Template::read(project.root, |_| Err("Unexpected part.".into())).unwrap();
    let protein = nucleus::new_uid("r");
    let bound = portable
        .bind(&BTreeMap::from([(name.clone(), protein.clone())]))
        .unwrap();
    let renewed = remount(&copy_component(&bound));
    let board = &renewed.layout.items[0];
    assert_eq!(board.config["query"], protein);
    assert_eq!(board.bindings, [protein]);
    let areas_after = board.state["data"]["areas"].as_array().unwrap();
    assert_eq!(areas_after.len(), areas.len());
    assert!(
        areas_after[0]["settings"]["configuration"]["protein"]
            .get("draft")
            .is_none()
    );
    assert_eq!(
        areas_after[1]["settings"]["configuration"]["changes_enabled"],
        false
    );
    assert_eq!(
        areas_after[1]["settings"]["configuration"]["filter"],
        configuration["filter"]
    );
    let restored = remount(&copy_component(&d));
    let restored_areas = restored.layout.items[0].state["data"]["areas"]
        .as_array()
        .unwrap();
    assert_eq!(restored_areas.len(), 8);
    for (before, after) in areas.iter().zip(restored_areas) {
        assert_eq!(after["settings"]["activate"], false);
        let mut expected = before["settings"]["configuration"].clone();
        if expected.get("changes").is_some() {
            expected["changes_enabled"] = json!(false);
        }
        assert_eq!(expected, after["settings"]["configuration"]);
    }
}

#[test]
fn simulation_folders_and_untrusted_recorder_paths_stay_with_the_owner() {
    let (mut s, ws) = desk();
    let draft = json!({
        "scenario":"Check",
        "source":{"Grant":"private-string"},
        "output":{"Grant":"file:0123456789abcdef0123456789abcdef"},
        "run":{"WithinOutput":"private-string"},
        "record":"private-string",
        "saved_set":{"private":"private-string"},
        "assumptions":[{"label":"private-string"}],
        "current_database":true,
        "unknown":"private-string"
    });
    place(
        &mut s,
        ws,
        "spaces.simulation",
        vec![(
            "simulation.castle".into(),
            Value::Text(draft.to_string().into()),
        )],
    );
    place(
        &mut s,
        ws,
        "media.recorder",
        vec![(
            "media.recorder".into(),
            Value::Text(
                json!({"selected":"../../private-string.wav"})
                    .to_string()
                    .into(),
            ),
        )],
    );
    let d = checked(&s, ws);
    let data = &d
        .layout
        .items
        .iter()
        .find(|i| i.kind == "simulation")
        .unwrap()
        .state["data"];
    assert_eq!(data["scenario"], "Check");
    assert_eq!(data["source"], "Private");
    assert_eq!(data["output"], "Private");
    assert!(data["run"].is_null());
    assert!(data["saved_set"].is_null());
    assert_eq!(data["assumptions"], json!([]));
    assert_eq!(data["record"], "");
    assert_eq!(data["current_database"], false);
    let recorder = d
        .layout
        .items
        .iter()
        .find(|i| i.kind == "recorder")
        .unwrap();
    assert!(recorder.requires_owner && recorder.state.is_empty());
}

fn area_with_crossing(assignee: &str) -> Definition {
    let (mut s, ws) = desk();
    let id = Pid::generate();
    let mut area = lince_scene::Area::new(id);
    area.enabled = true;
    let spec = NewItem {
        placement: Placement::new(id, ws, Content::Area, WorldPos::ORIGIN, [300., 260.]),
        area: Some(area),
        settings: vec![
            (crate::areas::DRAWN.into(), Value::Bool(true)),
            (crate::areas::NAME.into(), Value::Text("Waiting".into())),
            (
                crate::areas::ENTER.into(),
                Value::List(
                    ["+=0.125", "waiting", "done", assignee, ""]
                        .map(|s| Value::Text(s.into()))
                        .into(),
                ),
            ),
            (
                crate::areas::LEAVE.into(),
                Value::List(
                    ["0", "done", "waiting", "", ""]
                        .map(|s| Value::Text(s.into()))
                        .into(),
                ),
            ),
        ],
    };
    add(&mut s, ws, spec);
    let snapshot = capture(&s, &s.placements[&id]).unwrap();
    assert!(!serde_json::to_string(&snapshot).unwrap().contains("0.125"));
    checked(&s, ws)
}

#[test]
fn private_area_declarations_round_trip_disabled_and_require_owner_review_to_enable() {
    let original = area_with_crossing("");
    let area = &original.layout.items[0];
    let config = &area.config["configuration"];
    assert_eq!(config["enter"]["quantity"], "+=0.125");
    assert_eq!(config["leave"]["assert"], json!(["done"]));
    assert_eq!(area.config["activate"], true);
    assert!(!original.render().unwrap().contains("area.changes"));
    let mut component = copy_component(&original);
    let restored = remount(&component);
    let restored_area = &restored.layout.items[0];
    let after = &restored_area.config["configuration"];
    assert_eq!(after["enter"], config["enter"]);
    assert_eq!(after["leave"], config["leave"]);
    assert_eq!(after["changes_off"], true);
    assert_eq!(restored_area.config["activate"], false);
    let mut edited = restored.clone();
    edited.layout.items[0]
        .config
        .get_mut("configuration")
        .unwrap()["changes_off"] = json!(false);
    assert!(restored.external_edit(&restored, &edited, 1, 7).is_err());
    assert!(api::declaration::Template::export(&original).is_err());
    let api::Component::Native { settings, .. } = &mut component else {
        panic!()
    };
    settings.insert("activate".into(), json!(true));
    let geometry = api::Geometry {
        position: [0., 0.],
        size: [300., 260.],
    };
    assert!(build(&component, Pid::generate(), Pid::generate(), &geometry).is_err());
}

#[test]
fn private_area_assignments_are_neither_exported_nor_silently_dropped_from_a_copy() {
    let original = area_with_crossing("private-string");
    let area = &original.layout.items[0];
    assert!(area.requires_owner);
    assert!(area.config["configuration"].get("enter").is_none());
    assert!(original.copy(&nucleus::new_uid("request")).is_err());
    assert!(api::declaration::Template::export(&original).is_err());
}
