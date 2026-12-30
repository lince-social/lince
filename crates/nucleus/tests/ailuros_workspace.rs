use nucleus::canvas::{
    Component, Mutation,
    declaration::{Definition, Template},
};
use std::collections::BTreeMap;

const SOURCE: &str = include_str!("../../../institute/workspaces/Ailuros.sandbox/Workspace.lingua");

#[test]
fn ailuros_copies_have_independent_placements_and_no_external_inputs() {
    let (_, template) =
        Template::read(SOURCE.into(), |_| Err("unexpected external input".into())).unwrap();
    assert!(template.inputs().is_empty());
    let def = template.bind(&BTreeMap::new()).unwrap();
    let def = Definition::parse(&def.render().unwrap()).unwrap();
    let copy = || {
        let plan = def.copy(&nucleus::new_uid("request")).unwrap();
        let mut ids = BTreeMap::new();
        for op in plan.operations() {
            if let Mutation::AddWithMetadata {
                placement,
                component:
                    Component::Native {
                        kind,
                        settings,
                        bindings,
                    },
                ..
            } = op
            {
                assert!(bindings.is_empty());
                assert!(ids.insert(kind.clone(), placement.clone()).is_none());
                if kind == "ailuros-workbench" {
                    assert_eq!(settings["bench.supply"], true);
                    assert_eq!(settings["bench.jumper"], false);
                    assert_eq!(settings["bench.tracks"], 3);
                    assert_eq!(settings["bench.load"], 100);
                    assert_eq!(settings.len(), 13);
                } else {
                    let areas: serde_json::Value =
                        serde_json::from_str(settings["sand.areas"].as_str().unwrap()).unwrap();
                    assert_eq!(areas[0]["editable"], kind == "editable-sand");
                }
            }
        }
        ids
    };
    let (a, b) = (copy(), copy());
    assert_eq!(a.len(), 3);
    for kind in ["ailuros-workbench", "text-sand", "editable-sand"] {
        assert_ne!(a[kind], b[kind]);
    }
}

#[test]
fn bench_rejects_unsafe_or_unbounded_preset_values() {
    for (field, bad) in [
        ("load 100", "load 0"),
        ("tracks 3", "tracks 4"),
        ("flange 8", "flange 3"),
        ("radius 2", "radius 0"),
        ("delay 0", "delay -1"),
        ("steering 0", "steering 41"),
        ("traction 100", "traction 101"),
        ("cargo false", "path \"unreviewed.ailuros\""),
    ] {
        let invalid = SOURCE.replace(field, bad);
        assert!(
            Definition::parse(&invalid)
                .and_then(|def| def.copy(&nucleus::new_uid("request")))
                .is_err(),
            "{bad}"
        );
    }
}
