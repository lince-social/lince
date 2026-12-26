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
