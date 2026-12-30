use nucleus::canvas::{
    Mutation,
    declaration::{Definition, Template, space::Space},
};
use std::collections::BTreeMap;

const SOURCE: &str = include_str!("../../../institute/workspaces/Scale.sandbox/Workspace.lingua");

fn copy(def: &Definition, id: &str) -> Space {
    def.copy(id)
        .unwrap()
        .operations()
        .iter()
        .find_map(|op| {
            if let Mutation::SetEnvironment { value, .. } = op {
                value.space.as_deref().cloned()
            } else {
                None
            }
        })
        .unwrap()
}

#[test]
fn review_copy_edit_and_reopen() {
    let (_, template) =
        Template::read(SOURCE.into(), |_| Err("External dependency".into())).unwrap();
    let source = template.bind(&BTreeMap::new()).unwrap();
    let mut opened = Definition::parse(&source.render().unwrap()).unwrap();
    let first = nucleus::new_uid("request");
    let mut a = copy(&opened, &first);
    let b = copy(&opened, &nucleus::new_uid("request"));
    assert_eq!(a, copy(&opened, &first));
    assert_eq!(a.destinations, b.destinations);
    assert!(
        a.nodes
            .iter()
            .zip(&b.nodes)
            .all(|(x, y)| x.uid != y.uid && x.parent == y.parent)
    );
    assert_ne!(a.records[0].uid, b.records[0].uid);
    assert_eq!(a.nodes.iter().filter(|n| n.record == Some(0)).count(), 2);
    a.records[0].quantity = 4;
    a.nodes.last_mut().unwrap().position[1] = 0.001;
    a.camera = Some(a.destinations[22].view.clone());
    opened.layout.environment.space = Some(Box::new(a.clone()));
    let bytes = opened.render().unwrap();
    let reopened = Definition::parse(&bytes).unwrap();
    assert_eq!(reopened.layout.environment.space.as_deref(), Some(&a));
    assert_eq!(b.records[0].quantity, 0);
}

#[test]
fn reject_bad_frames_and_bindings() {
    let mut def = Definition::parse(SOURCE).unwrap();
    let s = def.layout.environment.space.as_mut().unwrap();
    s.nodes[1].parent = 1;
    assert!(s.validate().is_err());
    s.nodes[1].parent = 0;
    s.nodes[1].record = Some(100);
    assert!(s.validate().is_err());
    s.nodes[1].record = None;
    s.destinations[0].view.distance = 0.;
    assert!(s.validate().is_err());
}
