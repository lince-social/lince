use nucleus::canvas::{
    Component, Mutation,
    declaration::{Definition, Input, Template},
};
use std::collections::BTreeMap;

const SOURCE: &str = r#"Team desk (@team-desk: 0) { r_8C7KHNCDGDCPJB0B0M9WXCX1RM
} r_8C7KHNCDGDCPJB0B0M9WXCX1RM

Extension @team-desk "lince.workspace" {
    version 1
    physics true
    inputs {
        tasks { type "protein" }
        brief { type "record" }
        reader { type "application" }
    }
    items [
        { id "queue" kind "todo" center [0 0] size [220 160] bindings { protein { input "tasks" } } }
        { id "copy" kind "todo" center [230 0] size [220 160] bindings { protein { input "tasks" } } }
        { id "card" kind "record" center [460 0] size [220 160] bindings { record { input "brief" } } }
        { id "browser" kind "program" center [690 0] size [220 160] bindings { application { input "reader" } } }
    ]
}
"#;

fn read(source: &str) -> Result<Template, String> {
    Template::read(source.into(), |_| Err("No parts".into())).map(|(_, t)| t)
}

fn values() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("tasks".into(), nucleus::new_uid("r")),
        ("brief".into(), nucleus::new_uid("r")),
        ("reader".into(), "org.example.Reader".into()),
    ])
}

#[test]
fn unresolved_inputs_are_inert_in_single_and_split_sources() {
    let template = read(SOURCE).unwrap();
    assert!(Definition::parse(SOURCE).is_err());
    assert_eq!(template.inputs()["tasks"], Input::Protein);
    assert_eq!(
        template.destinations("tasks").collect::<Vec<_>>(),
        ["copy", "queue"]
    );
    for split in [false, true] {
        let project = template.render(split).unwrap();
        assert_eq!(project.parts.is_empty(), !split);
        assert!(project.definition().is_err());
        let (_, loaded) =
            Template::read(project.root, |name| Ok(project.parts[name].clone())).unwrap();
        assert_eq!(loaded, template);
    }
    let values = values();
    let bound = template.bind(&values).unwrap();
    let key = template.setup_request("device-one").unwrap();
    let activation = bound.copy(&key).unwrap();
    assert_eq!(
        activation,
        template
            .bind(&values)
            .unwrap()
            .copy(&template.setup_request("device-one").unwrap())
            .unwrap()
    );
    assert_ne!(
        activation,
        bound
            .copy(&template.setup_request("device-two").unwrap())
            .unwrap()
    );
    let mut tasks = 0;
    for operation in activation.operations() {
        match operation {
            Mutation::SetDynamics { value, .. } => assert!(value.rules.paused && !value.physics),
            Mutation::AddWithMetadata {
                component:
                    Component::Native {
                        kind,
                        bindings,
                        settings,
                    },
                ..
            } if kind == "todo" => {
                assert_eq!(bindings, std::slice::from_ref(&values["tasks"]));
                assert_eq!(settings["todo.protein"], values["tasks"]);
                tasks += 1;
            }
            _ => (),
        }
    }
    assert_eq!(tasks, 2);
}

#[test]
fn exported_inputs_replace_local_references_and_preserve_reuse() {
    let template = read(SOURCE).unwrap();
    let bindings = values();
    let definition = template.bind(&bindings).unwrap();
    let exported = Template::export(&definition).unwrap();
    let project = exported.render(false).unwrap();
    assert_eq!(exported.inputs().len(), 3);
    assert!(!project.root.contains(&definition.uid));
    for value in bindings.values() {
        assert!(!project.root.contains(value));
    }
    let recipients = values();
    let resolved = exported
        .inputs()
        .iter()
        .map(|(key, input)| {
            let source = match input {
                Input::Record => "brief",
                Input::Protein => "tasks",
                Input::Application => "reader",
            };
            (key.clone(), recipients[source].clone())
        })
        .collect();
    let copy = read(&project.root).unwrap().bind(&resolved).unwrap();
    assert!(!copy.layout.physics && copy.layout.rules.paused);
    assert_eq!(copy.layout.items[0].bindings, [recipients["tasks"].clone()]);
    assert_eq!(copy.layout.items[0].bindings, copy.layout.items[1].bindings);
    assert_eq!(copy.layout.items[2].bindings, [recipients["brief"].clone()]);
}

#[test]
fn reject_undeclared_wrong_ambiguous_and_executable_inputs() {
    for invalid in [
        SOURCE.replace("type \"protein\"", "type \"geist\""),
        SOURCE.replace("input \"brief\"", "input \"tasks\""),
        SOURCE.replace("type \"record\"", "type \"record\" default \"unapproved\""),
        SOURCE.replace("input \"tasks\"", "input \"other\""),
        SOURCE.replace("input \"tasks\"", "input \"tasks\" grant \"automatic\""),
        SOURCE.replace("inputs {", "inputs { unused { type \"record\" }"),
        SOURCE.replace("physics true", "physics true setup_bindings {}"),
        SOURCE.replace(
            "kind \"todo\"",
            "kind \"todo\" metadata { setup \"trusted\" }",
        ),
        SOURCE.replace(
            "bindings { application",
            "config { app_id \"bad\" } bindings { application",
        ),
        SOURCE.replace(
            "bindings { record",
            "bindings { protein { input \"tasks\" } record",
        ),
    ] {
        assert!(read(&invalid).is_err(), "{invalid}");
    }
    let template = read(SOURCE).unwrap();
    for (key, raw) in [
        ("tasks", "https://example.invalid"),
        ("reader", "sh -c something"),
        ("reader", "/tmp/app"),
        ("brief", "file:12345"),
        ("extra", "anything"),
    ] {
        let mut values = values();
        values.insert(key.into(), raw.into());
        assert!(template.bind(&values).is_err());
    }
    let mut incomplete = values();
    incomplete.remove("reader");
    assert!(template.bind(&incomplete).is_err());
    let script = SOURCE.replace(
        "kind \"program\"",
        "kind \"program\" config { command \"launch\" }",
    );
    assert!(read(&script).is_err());
    let mut selected = read(SOURCE).unwrap().bind(&values()).unwrap();
    selected.layout.items[3]
        .config
        .insert("command".into(), "launch".into());
    assert!(selected.copy(&nucleus::new_uid("request")).is_err());
    assert!(Template::export(&selected).is_err());
    let mut notes = Definition::parse(include_str!("../examples/Workspace.lingua")).unwrap();
    notes.layout.items[1].state.insert(
        "text".into(),
        "file:0123456789abcdef0123456789abcdef".into(),
    );
    assert!(Template::export(&notes).is_err());
}

#[test]
fn large_projects_round_trip_in_parts_but_never_partially_activate() {
    use nucleus::canvas::declaration::Project;
    let mut definition = read(SOURCE).unwrap().bind(&values()).unwrap();
    let original = definition.layout.items[0].clone();
    definition.layout.items = (0..10_000)
        .map(|i| {
            let mut item = original.clone();
            item.id = format!("queue-{i}");
            item
        })
        .collect();
    assert!(Project::requires_split(&definition).unwrap());
    let rendered = Project::render(&definition, false).unwrap();
    assert!(!rendered.parts.is_empty());
    assert_eq!(rendered.definition().unwrap(), definition);
    assert!(definition.copy(&nucleus::new_uid("request")).is_err());
}

#[test]
fn setup_expressions_only_select_from_reviewed_ids_and_do_not_execute_on_read() {
    let source = |expression: &str| {
        SOURCE.replace(
            "type \"record\"",
            &format!(
                "type \"record\" select {}",
                serde_json::to_string(expression).unwrap()
            ),
        )
    };
    let template = read(&source(r#"get(query("tasks"), 0)"#)).unwrap();
    let uid = nucleus::new_uid("r");
    let rows = BTreeMap::from([("tasks".into(), vec![uid.clone()])]);
    assert_eq!(template.select(&rows).unwrap()["brief"], uid);
    assert_eq!(
        read(&template.render(false).unwrap().root).unwrap(),
        template
    );
    for expression in [
        r#"get(query("other"), 0)"#,
        r#"print(query("tasks"))"#,
        r#"get(query("tasks"), 99)"#,
        r#"shell("do not run")"#,
        r#""r_8C7KHNCDGDCPJB0B0M9WXCX1RM""#,
    ] {
        let inert = read(&source(expression)).unwrap();
        assert!(inert.select(&rows).is_err(), "{expression}");
    }
}

#[test]
fn a_board_template_detaches_its_local_source_and_preserves_disabled_column_layouts() {
    use serde_json::json;
    let inputs = values();
    let mut d = read(SOURCE).unwrap().bind(&inputs).unwrap();
    d.layout.items.truncate(1);
    let item = &mut d.layout.items[0];
    item.kind = "kanban".into();
    item.config.remove("protein");
    item.config.insert("query".into(), json!(inputs["tasks"]));
    let ids = (1..=8).map(|n| format!("{n:032x}")).collect::<Vec<_>>();
    let areas=ids.iter().enumerate().map(|(index,id)| {
        let cfg=if index==0 {
            json!({"name":"Source","protein":{"source":"Local","draft":{"query":{"source":"record","where":[{"uid_eq":inputs["brief"]}]}}}})
        } else {
            json!({"name":"Review", "filter":{"source":"record","limit":10},"changes":{"enter":{"assert":["review"],"retract":[]}}})
        };
        json!({"id":id,"geometry":{"position":[index*300,400],"size":[300,300]},"spatial":{},"settings":{"activate":true,"configuration":cfg}})
    }).collect::<Vec<_>>();
    item.state.insert("data".into(),json!({"board":{"source":ids[0],"columns":ids[1..].iter().map(|id|json!({"area":id})).collect::<Vec<_>>()},"areas":areas}));
    let exported = Template::export(&d).unwrap();
    let project = exported.render(false).unwrap();
    assert!(!project.root.contains(&inputs["tasks"]));
    assert!(!project.root.contains(&inputs["brief"]));
    let name = exported.inputs().first_key_value().unwrap().0.clone();
    let saved = nucleus::new_uid("r");
    let bound = read(&project.root)
        .unwrap()
        .bind(&BTreeMap::from([(name, saved.clone())]))
        .unwrap();
    let after = &bound.layout.items[0];
    assert_eq!(after.config["query"], saved);
    assert_eq!(after.bindings, [saved]);
    let areas = &after.state["data"]["areas"];
    assert_eq!(areas[2]["geometry"]["position"], json!([600, 400]));
    assert_eq!(areas[2]["settings"]["activate"], false);
    assert_eq!(
        areas[2]["settings"]["configuration"]["changes_enabled"],
        false
    );
    let state = d.layout.items[0].state.get_mut("data").unwrap();
    state["areas"][2]["settings"]["configuration"]["filter"]["where"] =
        json!([{"uid_eq":inputs["brief"]}]);
    assert!(Template::export(&d).is_err());
}
