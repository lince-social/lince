use nucleus::canvas::{
    Component, Descriptor, Mutation,
    declaration::{Definition, Template, fields},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn desk(kind: &str) -> Definition {
    let mut d = Definition::parse(
        r#"Owner tests (@owners: 0) { r_8C7KHNCDGDCPJB0B0M9WXCX1RM
} r_8C7KHNCDGDCPJB0B0M9WXCX1RM

Extension @owners "lince.workspace" {
    version 1
    physics false
    items [{ id "placement_8C7KHNCDGDCPJB0B0M9WXCX1RM" kind "todo" center [28 10] size [300 250] }]
}
"#,
    )
    .unwrap();
    d.layout.items[0].kind = kind.into();
    d
}

fn component(d: &Definition) -> Component {
    d.copy(&nucleus::new_uid("request"))
        .unwrap()
        .operations()
        .iter()
        .find_map(|m| match m {
            Mutation::AddWithMetadata { component, .. } => Some(component.clone()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn owner_contract_describes_config_state_and_the_restricted_file_write_set() {
    let mut d = Descriptor {
        kind: "boards--calendar".into(),
        name: "Calendar".into(),
        description: "".into(),
        settings: fields::schema("boards.calendar"),
        max_bindings: 0,
        placeable: true,
        configurable: true,
        composable: false,
        unavailable_reason: None,
    };
    let c = d.contract();
    assert_eq!(c.version, 1);
    assert_eq!(c.fields["month"].section, fields::Section::State);
    assert!(c.fields["year"].file_write && !c.fields["zone"].file_write);
    assert!(c.owner_only_by_default);
    assert_eq!(c.fields["start"].setting_key, "calendar.start");
    assert_eq!(c.fields["start"].reset, fields::Reset::OmitWhenConfiguring);
    assert_eq!(c.fields["area"].effect, fields::Effect::ReadRecords);
    assert_eq!(c.fields["area"].section, fields::Section::Binding);
    assert_eq!(c.fields["area"].template, fields::Export::Excluded);
    assert!(!c.fields["area"].file_write);
    assert_eq!(c.fields["zone"].reset, fields::Reset::SettingDefault);
    assert_eq!(
        serde_json::from_value::<fields::Contract>(serde_json::to_value(&c).unwrap()).unwrap(),
        c
    );
    d.kind = "unknown-without-an-adapter".into();
    let unknown = d.contract();
    assert!(unknown.fields.values().all(|field| {
        field.canvas_write == fields::Write::OwnerOnly
            && field.reset == fields::Reset::OwnerOnly
            && field.template == fields::Export::Excluded
            && field.effect == fields::Effect::OwnerManaged
            && !field.file_write
            && !field.reviewed_copy
    }));
    d.settings.clear();
    assert_eq!(d.contract().adapter, fields::Adapter::OwnerManaged);
    assert!(d.contract().fields.is_empty());
}

#[test]
fn calendar_state_checks_owner_ranges_and_preserves_disjoint_file_changes() {
    let mut d = desk("boards--calendar");
    let item = &mut d.layout.items[0];
    item.state = BTreeMap::from([("year".into(), json!(2026)), ("month".into(), json!(6))]);
    item.config.insert("zone".into(), json!("Etc/UTC"));
    let saved = Definition::parse(&d.render().unwrap()).unwrap();
    assert_eq!(saved, d);
    let Component::Native { settings, .. } = component(&saved) else {
        panic!()
    };
    assert_eq!(settings["calendar.year"], 2026);
    assert_eq!(settings["calendar.month"], 6);
    let mut local = d.clone();
    local.layout.items[0]
        .state
        .insert("year".into(), json!(2027));
    let mut incoming = d.clone();
    incoming.layout.items[0]
        .state
        .insert("month".into(), json!(7));
    let nucleus::canvas::Request::Mutate { mutation, .. } =
        d.external_edit(&local, &incoming, 12, 88).unwrap().unwrap()
    else {
        panic!()
    };
    assert!(
        matches!(mutation.operations(),[Mutation::SetSetting{key,value,..}] if key=="calendar.month" && value==7)
    );
    for bad in [json!(0), json!(13), json!(2.5), json!("1")] {
        incoming.layout.items[0].state.insert("month".into(), bad);
        let message = incoming.validate().unwrap_err();
        assert!(message.contains("placement_") && message.contains("month"));
    }
}

#[test]
fn protein_queries_are_structured_and_bounded_and_retain_their_field_types() {
    let mut d = desk("todo");
    let query = json!({"source":"record","where":[{"quantity_eq":"8007199254740993"}],"limit":20});
    d.layout.items[0]
        .config
        .insert("protein".into(), query.clone());
    let source = d.render().unwrap();
    assert!(!source.contains("todo.protein") && !source.contains("\\\"source\\\""));
    let parsed = Definition::parse(&source).unwrap();
    assert_eq!(parsed, d);
    let Component::Native { settings, .. } = component(&parsed) else {
        panic!()
    };
    assert_eq!(
        serde_json::from_str::<Value>(settings["todo.protein"].as_str().unwrap()).unwrap(),
        query
    );
    for invalid in [
        json!(query.to_string()),
        json!({"source":"record","organ":"remote"}),
        json!({"source":"record","where":["x".repeat(1024)]}),
        json!("x".repeat(1025)),
    ] {
        d.layout.items[0].config.insert("protein".into(), invalid);
        assert!(d.copy(&nucleus::new_uid("request")).is_err());
    }
}

#[test]
fn kanban_projects_nested_area_filters_as_fields_and_disarms_imported_effects() {
    let query = json!({"source":"record","limit":10});
    let mut configuration = json!({"area.filter":query.to_string(),"area.name":"One","shape":"box","changes":{"enter":{"quantity":"5"}}});
    let state = json!({"areas":[{"id":"test","settings":{"configuration":configuration.to_string(),"activate":true}}]});
    let file = fields::board_fields(&state, true).unwrap();
    assert_eq!(
        file["areas"][0]["settings"]["configuration"]["filter"],
        query
    );
    assert!(!file.to_string().contains("area."));
    let copy = fields::board_fields(&file, false).unwrap();
    assert_eq!(copy["areas"][0]["settings"]["activate"], false);
    configuration["changes_enabled"] = json!(false);
    assert_eq!(
        serde_json::from_str::<Value>(
            copy["areas"][0]["settings"]["configuration"]
                .as_str()
                .unwrap()
        )
        .unwrap(),
        configuration
    );
}

#[test]
fn unsupported_owners_or_versions_retain_an_inactive_slot_without_a_live_binding() {
    for (kind, version) in [("foreign-panel", 1), ("todo", 200)] {
        let mut d = desk(kind);
        d.layout.items[0].schema = version;
        let parsed = Definition::parse(&d.render().unwrap()).unwrap();
        assert_eq!(parsed, d);
        let Component::Native {
            kind: slot,
            settings,
            bindings,
        } = component(&parsed)
        else {
            panic!()
        };
        assert!(slot == "unavailable" && bindings.is_empty());
        assert_eq!(settings["owner"], kind);
        assert_eq!(settings["version"], version);
        assert!(Template::export(&parsed).is_err());
        d.layout.items[0].bindings.push(nucleus::new_uid("r"));
        assert!(d.copy(&nucleus::new_uid("request")).is_err());
    }
}

#[test]
fn unclassified_settings_credentials_and_secret_links_do_not_become_file_fields() {
    for value in [
        json!({"grant":"abc"}),
        json!({"nested":[{"access_token":"abc"}]}),
        json!({"path":"file:0123456789abcdef0123456789abcdef"}),
    ] {
        assert!(fields::for_file("state", &json!(value.to_string())).is_err());
    }
    assert!(fields::safe_link("https://example.invalid/docs"));
    assert!(!fields::safe_link(
        "https://user:private@example.invalid/docs"
    ));
    assert!(!fields::safe_link("https://example.invalid/?auth=private"));
    let mut d = desk("todo");
    d.layout.items[0]
        .config
        .insert("new-task".into(), json!("private"));
    assert!(d.validate().is_err());
    assert!(d.check_transfer().is_err());
}

#[test]
fn unsupported_or_malformed_sand_text_fields_cannot_be_serialized_or_mounted() {
    let mut d = desk("editable-sand");
    let good = json!([{"text":"one","editable":true,"wrap":false,"overflow":"scroll","rect":[0,4,220,140],"size":22}]);
    d.layout.items[0].state.insert("areas".into(), good.clone());
    assert_eq!(Definition::parse(&d.render().unwrap()).unwrap(), d);
    assert!(d.copy(&nucleus::new_uid("request")).is_ok());
    for invalid in [
        json!([{"text":"one","secret":"private"}]),
        json!([{"text":"one","editable":"yes"}]),
        json!([{"text":"one","rect":[1,2,0,4]}]),
        json!([{"text":"one","overflow":"ignore"}]),
        json!([{"text":"one","size":1}]),
        json!([{"text":"one","wrap":1}]),
        json!([{"text":"é".repeat(4097)}]),
        json!(vec![json!({"text":"one"}); 129]),
    ] {
        let wire = json!(invalid.to_string());
        assert!(fields::for_file("sand.areas", &wire).is_err());
        assert!(!fields::accepts(
            "sand.areas",
            &fields::schema("sands.editable")["sand.areas"],
            &wire
        ));
        d.layout.items[0].state.insert("areas".into(), invalid);
        assert!(d.copy(&nucleus::new_uid("request")).is_err());
    }
}

#[test]
fn advanced_kanban_areas_preserve_projected_overrides_and_reject_hidden_private_sources() {
    let board = |cfg: Value| json!({"areas":[{"settings":{"configuration":cfg.to_string(),"activate":true}}]});
    let query = json!({"source":"record","limit":5});
    let configuration = json!({
        "area.name":"Raw",
        "name":"Column",
        "area.filter":query.to_string(),
        "filter":{"source":"Local","draft":{"query":query}},
        "scene_area":{"area.filter":query.to_string(),"area.changes.off":true,"area.scale":0.5}
    });
    let file = fields::board_fields(&board(configuration.clone()), true).unwrap();
    let cfg = &file["areas"][0]["settings"]["configuration"];
    assert_eq!(cfg["name"], "Raw");
    assert_eq!(cfg["column_name"], "Column");
    assert_eq!(cfg["overrides"]["changes_off"], true);
    assert_eq!(cfg["overrides"]["filter"], query);
    assert_eq!(cfg["column_filter"]["draft"]["query"], query);
    assert!(!file.to_string().contains("area."));
    let restored = fields::board_fields(&file, false).unwrap();
    let restored: Value = serde_json::from_str(
        restored["areas"][0]["settings"]["configuration"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(restored, configuration);
    for invalid in [
        json!({"filter":{"source":{"Organ":"private"}}}),
        json!({"change_filter":{"source":{"Organ":"private"}}}),
        json!({"area.filter":json!({"command":"run"}).to_string()}),
        json!({"scene_area":{"area.creation.origin":"file:///home/private"}}),
        json!({"scene_area":{"unknown":true}}),
        json!({"plugin":"unclassified"}),
    ] {
        assert!(fields::board_fields(&board(invalid), true).is_err());
    }
}

#[test]
fn calendar_date_ranges_and_local_query_references_are_checked_before_copy_or_export() {
    let mut d = desk("boards--calendar");
    let item = &mut d.layout.items[0];
    item.state = BTreeMap::from([
        ("start".into(), json!(20000)),
        ("end".into(), json!(20012)),
        ("setting-end".into(), json!(true)),
    ]);
    let area = json!({"name":"Garden","query":{"source":"record"}});
    item.config.insert("area".into(), area.clone());
    assert_eq!(Definition::parse(&d.render().unwrap()).unwrap(), d);
    let Component::Native { settings, .. } = component(&d) else {
        panic!()
    };
    assert_eq!(settings["calendar.start"], 20000);
    assert_eq!(settings["calendar.end"], 20012);
    assert_eq!(settings["calendar.setting-end"], true);
    assert_eq!(
        serde_json::from_str::<Value>(settings["calendar.area"].as_str().unwrap()).unwrap(),
        area
    );
    assert!(Template::export(&d).is_err());
    for invalid in [
        json!({"name":"hidden","query":{"source":"record","organ":"remote"}}),
        json!({"name":"hidden","query":{"source":"record","access_token":"private"}}),
        json!({"name":"A","query":"raw"}),
        json!({"name":"A","query":{"source":"record"},"private":true}),
    ] {
        d.layout.items[0].config.insert("area".into(), invalid);
        assert!(d.validate().is_err());
    }
    d.layout.items[0].config.remove("area");
    assert!(Template::export(&d).is_ok());
    for day in [json!(-719_163), json!(2_932_897), json!(19999)] {
        d.layout.items[0].state.insert("end".into(), day);
        assert!(d.validate().is_err());
    }
}

#[test]
fn simulation_rejects_private_or_unclassified_inputs_and_unarmed_files_are_portable() {
    let mut d = desk("simulation");
    let public = json!({"scenario":"Review","count":"3","through":"2030-01-03"});
    d.layout.items[0].state.insert("data".into(), public);
    assert!(d.validate().is_ok());
    assert!(Template::export(&d).is_ok());
    for invalid in [
        json!({"assumptions":[{"private":"value"}]}),
        json!({"current_database":true}),
        json!({"record":"private-uid"}),
        json!({"saved_set":{"private":true}}),
        json!({"source":{"Grant":"opaque"}}),
        json!({"run":"Private"}),
        json!({"unknown":false}),
    ] {
        d.layout.items[0].state.insert("data".into(), invalid);
        assert!(d.validate().is_err());
        assert!(d.copy(&nucleus::new_uid("request")).is_err());
    }
}

#[test]
fn all_creation_paths_reject_grants_and_unclassified_or_active_saved_fields() {
    let request = nucleus::new_uid("request");
    for (kind, key, value) in [
        (
            "text",
            "text",
            json!("file:0123456789abcdef0123456789abcdef"),
        ),
        ("foreign-owner", "data", json!({"path":"/private/local"})),
        (
            "builtin",
            "data",
            json!({"kind":"button","label":"Run","action":{"action":"edit"}}),
        ),
        ("recorder", "data", json!({"selected":"../private.wav"})),
        ("recorder", "data", json!({"unregistered":"secret"})),
    ] {
        let mut d = desk(kind);
        d.layout.items[0].state.insert(key.into(), value);
        assert!(d.check_transfer().is_err());
        assert!(d.copy(&request).is_err());
        let mut from = nucleus::canvas::Request::Mutate {
            request_id: request.clone(),
            expected_revision: 0,
            mutation: Mutation::CreateFrom {
                source: d.render().unwrap(),
            },
        };
        assert!(from.expand_workspace().is_err());
    }
}
