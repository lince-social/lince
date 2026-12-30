use nucleus::canvas::{
    Component, Mutation,
    declaration::{Definition, Template},
};
use std::collections::BTreeMap;

const SOURCE: &str = include_str!("../../../institute/workspaces/Geist.sandbox/Workspace.lingua");

#[test]
fn geist_workspace_copies_an_editable_private_studio_without_inputs() {
    let (_, template) =
        Template::read(SOURCE.into(), |_| Err("unexpected external input".into())).unwrap();
    assert!(template.inputs().is_empty());
    let def = template.bind(&BTreeMap::new()).unwrap();
    let reopened = Definition::parse(&def.render().unwrap()).unwrap();
    let copy = || {
        let plan = reopened.copy(&nucleus::new_uid("request")).unwrap();
        let mut placements = vec![];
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
                if kind == "geist" {
                    assert_eq!(settings["geist.study"], "pendulum");
                    assert_eq!(settings["geist.angle"], 45);
                    assert_eq!(settings.len(), 2);
                }
                placements.push((kind.clone(), placement.clone()));
            }
        }
        assert_eq!(placements.len(), 3);
        assert!(placements.iter().any(|p| p.0 == "geist"));
        placements
    };
    assert!(
        copy()
            .iter()
            .zip(copy())
            .all(|(a, b)| a.0 == b.0 && a.1 != b.1)
    );
}

#[test]
fn geist_presets_only_accept_supported_studies_and_angles() {
    for (from, to) in [("pendulum", "unknown"), ("angle 45", "angle 181")] {
        let invalid = SOURCE.replace(from, to);
        assert!(
            Definition::parse(&invalid)
                .and_then(|def| def.copy(&nucleus::new_uid("request")))
                .is_err()
        );
    }
}
