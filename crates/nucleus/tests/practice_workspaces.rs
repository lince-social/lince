use nucleus::canvas::{
    Component, Mutation,
    declaration::{Definition, Template},
};
use std::collections::BTreeMap;

const EXAMPLES: &[(&str, &str)] = &[
    (
        "Commons",
        include_str!("../../../institute/workspaces/Commons.sandbox/Workspace.lingua"),
    ),
    (
        "Village",
        include_str!("../../../institute/workspaces/Village.sandbox/Workspace.lingua"),
    ),
    (
        "Matter",
        include_str!("../../../institute/workspaces/Matter.sandbox/Workspace.lingua"),
    ),
    (
        "Motion",
        include_str!("../../../institute/workspaces/Motion.sandbox/Workspace.lingua"),
    ),
    (
        "Studio",
        include_str!("../../../institute/workspaces/Studio.sandbox/Workspace.lingua"),
    ),
    (
        "Desk",
        include_str!("../../../institute/workspaces/Desk.sandbox/Workspace.lingua"),
    ),
    (
        "Showoff",
        include_str!("../../../institute/workspaces/Showoff.sandbox/Workspace.lingua"),
    ),
];

#[test]
fn each_preset_copies_without_an_installation_or_external_inputs() {
    for (name, source) in EXAMPLES {
        let (_, template) =
            Template::read((*source).into(), |_| Err("unexpected input".into())).unwrap();
        assert!(template.inputs().is_empty());
        let def = template.bind(&BTreeMap::new()).unwrap();
        let def = Definition::parse(&def.render().unwrap()).unwrap();
        for item in &def.layout.items {
            for (axis, extent) in [1280., 800.].into_iter().enumerate() {
                assert!(
                    2. * item.center[axis].abs() + item.size[axis] <= extent,
                    "{name} opens with {} outside the 1280 × 800 canvas",
                    item.id
                );
            }
        }
        let ids = || {
            let plan = def.copy(&nucleus::new_uid("request")).unwrap();
            assert!(plan.operations().len() <= 256);
            let mut ids = BTreeMap::new();
            for op in plan.operations() {
                if let Mutation::AddWithMetadata {
                    placement,
                    component: Component::Native { kind, settings, .. },
                    ..
                } = op
                {
                    if kind == "practice" {
                        assert_eq!(settings["practice.lesson"].as_str(), Some(*name));
                        let data: serde_json::Value =
                            serde_json::from_str(settings["practice.inputs"].as_str().unwrap())
                                .unwrap();
                        assert!(data.is_object());
                    }
                    ids.insert(kind.clone(), placement.clone());
                }
            }
            ids
        };
        let a = ids();
        let b = ids();
        for k in ["practice", "text-sand", "editable-sand"] {
            assert_ne!(a[k], b[k]);
        }
    }
}
#[test]
fn study_must_be_known() {
    assert!(
        Definition::parse(
            &EXAMPLES[0]
                .1
                .replace("lesson \"Commons\"", "lesson \"Another\"")
        )
        .is_err()
    );
}

#[test]
fn desk_includes_a_quiet_unbound_lynx_and_rejects_private_bindings() {
    let source = EXAMPLES.iter().find(|(name, _)| *name == "Desk").unwrap().1;
    let def = Definition::parse(source).unwrap();
    let copy = def.copy(&nucleus::new_uid("request")).unwrap();
    let resident = copy
        .operations()
        .iter()
        .find_map(|op| {
            if let Mutation::AddWithMetadata {
                component: Component::Native { kind, settings, .. },
                ..
            } = op
                && kind == "lynx"
            {
                Some(settings)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(resident["lynx.window"], true);
    assert_eq!(resident["lynx.style"], "white");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(resident["lynx.behavior"].as_str().unwrap())
            .unwrap()["pose"],
        "sit"
    );
    for (field, value) in [
        ("fiote", "\"secret\""),
        ("thread", "\"private\""),
        ("listen", "true"),
        ("style", "\"unrecognised\""),
    ] {
        let invalid = source.replace("style \"white\"", &format!("{field} {value}"));
        assert!(Definition::parse(&invalid).is_err());
    }
}
