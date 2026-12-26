use nucleus::canvas::declaration::{Definition, PartCache, Project};
use std::time::Instant;

fn fixture(n: usize) -> Definition {
    let mut definition = Definition::parse(include_str!("../examples/Workspace.lingua")).unwrap();
    let base = definition.layout.items[1].clone();
    definition.layout.items = (0..n)
        .map(|i| {
            let mut item = base.clone();
            item.id = format!("note-{i}");
            item.group = None;
            item.center = [(i % 100) as f64 * 210., (i / 100) as f64 * 180.];
            item
        })
        .collect();
    definition
}

#[test]
fn reuse_only_verified_generated_parts_and_still_validate_the_entire_project() {
    let mut definition = fixture(300);
    let mut cache = PartCache::default();
    let initial = cache.render(&definition, true).unwrap();
    assert_eq!(cache.reused(), 0);
    assert_eq!(initial.parts.len(), 3);
    definition.layout.items[144].center[0] += 1.;
    let mut edited = cache.render(&definition, true).unwrap();
    assert_eq!(cache.reused(), 2);
    assert_eq!(edited.definition().unwrap(), definition);
    assert_eq!(edited, Project::render(&definition, true).unwrap());
    edited
        .parts
        .values_mut()
        .next()
        .unwrap()
        .push_str("malformed");
    assert!(edited.definition().is_err());
    assert_ne!(cache.render(&definition, true).unwrap(), edited);
    assert_eq!(cache.reused(), 3);
    let old = definition.layout.items[144].id.clone();
    definition.layout.items[144].id = definition.layout.items[0].id.clone();
    assert!(cache.render(&definition, true).is_err());
    definition.layout.items[144].id = old;
    definition.uid = nucleus::new_uid("r");
    let next = cache.render(&definition, true).unwrap();
    assert_eq!(cache.reused(), 0);
    assert_eq!(next.definition().unwrap(), definition);
    let single = cache.render(&definition, false).unwrap();
    assert_eq!(single.definition().unwrap(), definition);
    assert!(single.parts.is_empty());
}

#[test]
fn a_custom_filename_cannot_claim_reserved_paths_or_another_namespace() {
    for name in ["Desk 2.lingua", "São Paulo.lingua", "Research.v2.lingua"] {
        assert!(Project::renamed(name));
    }
    for name in [
        ".base",
        ".hidden.lingua",
        "../desk.lingua",
        "/file.lingua",
        "Part-a.lingua",
        "Workspace-a.lingua",
        "x\\name.lingua",
        "case.json",
        "y:stream.lingua",
    ] {
        assert!(!Project::renamed(name));
    }
    let source = include_str!("../examples/Workspace.lingua");
    assert_eq!(Project::root_uid(source).unwrap(), fixture(2).uid);
    assert!(Project::root_uid(&source.replace("lince.workspace", "lince.other")).is_err());
}

#[test]
#[ignore = "optimized cold and warm Lingua checkpoints"]
fn workspace_file_timings() {
    assert!(!cfg!(debug_assertions));
    for count in [10, 100, 1000, 10000] {
        let initial = fixture(count);
        for split in [false, true] {
            if !split && Project::requires_split(&initial).unwrap() {
                continue;
            }
            let mut definition = initial.clone();
            let mut cache = PartCache::default();
            let start = Instant::now();
            let mut previous = cache.render(&definition, split).unwrap();
            let cold = start.elapsed().as_micros();
            let start = Instant::now();
            assert_eq!(previous.definition().unwrap(), definition);
            let restore = start.elapsed().as_micros();
            let mut timings = Vec::new();
            let mut bytes = 0;
            for _ in 0..12 {
                definition.layout.items[count / 2].center[0] += 1.;
                let start = Instant::now();
                let current = cache.render(&definition, split).unwrap();
                timings.push(start.elapsed().as_micros());
                bytes = current.root.len();
                for (file, source) in &current.parts {
                    if previous.parts.get(file) != Some(source) {
                        bytes += source.len();
                    }
                }
                if split {
                    assert_eq!(cache.reused() + 1, current.parts.len());
                }
                previous = current;
            }
            assert_eq!(previous.definition().unwrap(), definition);
            timings.sort_unstable();
            println!(
                "PROJECT {count} split={split} cold_us={cold} restore_us={restore} warm_median_us={} changed_source_bytes={bytes}",
                timings[6]
            );
        }
    }
}

#[test]
fn a_catalog_entry_keeps_the_description_and_an_empty_layout() {
    use nucleus::canvas::declaration::Template;
    let source = Definition {
        uid: nucleus::new_uid("r"),
        slug: "study-template".into(),
        name: "Study".into(),
        description: "Private template contents".into(),
        layout: serde_json::from_value(serde_json::json!({"version":1,"physics":false,"items":[]}))
            .unwrap(),
    };
    let project = Project::render(&source, false).unwrap();
    assert_eq!(project.definition().unwrap(), source);
    let template = Template::export(&source).unwrap();
    let project = template.render(false).unwrap();
    assert_eq!(
        project.definition().unwrap().description,
        source.description
    );
}

#[test]
fn updating_a_split_part_keeps_the_other_sources_and_handwritten_fields() {
    let mut definition = fixture(8);
    let mut project = Project::render(&definition, true).unwrap();
    for text in project.parts.values_mut() {
        *text = text.replace("kind ", "kind       ");
    }
    assert_eq!(project.definition().unwrap(), definition);
    definition.layout.items[1].center[0] += 50.;
    let mut next = Project::render(&definition, true).unwrap();
    assert!(next.preserve_layout(&project).unwrap());
    assert_eq!(next.definition().unwrap(), definition);
    assert!(next.parts.values().all(|text| text.contains("kind       ")));
    assert_eq!(
        next.parts
            .iter()
            .filter(|(k, v)| project.parts.get(*k) == Some(*v))
            .count(),
        1
    );
    let mut combined = Project::render(&definition, false).unwrap();
    combined.preserve_layout(&next).unwrap();
    assert_eq!(combined.definition().unwrap(), definition);
}
