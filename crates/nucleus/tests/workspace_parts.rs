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
fn native_stacking_and_appearance_survive_automatic_checkpoint_splitting() {
    let mut definition = fixture(1000);
    for item in &mut definition.layout.items {
        item.id = nucleus::new_uid("placement");
        item.kind = "square".into();
        item.state.clear();
        item.metadata.order = 1;
        item.metadata
            .layout_flags
            .insert(nucleus::canvas::LayoutFlag::Floating);
    }
    let mut cache = PartCache::default();
    let first = cache.render(&definition, false).unwrap();
    assert_eq!(first.definition().unwrap(), definition);
    assert!(!first.parts.is_empty());
    assert!(
        first
            .parts
            .values()
            .all(|part| part.contains("order 1") && !part.contains("attachment null"))
    );
    definition.layout.items[0]
        .tokens
        .insert("SandBackground".into(), "#132C41".into());
    let last = cache.render(&definition, false).unwrap();
    assert_eq!(cache.reused() + 1, last.parts.len());
    assert_eq!(last.definition().unwrap(), definition);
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
fn rereading_a_split_project_checks_bytes_ownership_and_cross_part_references() {
    let definition = fixture(12);
    let mut cache = PartCache::default();
    let original = cache.render(&definition, true).unwrap();
    let mut reads = 0;
    let (_, restored) = cache
        .read(original.root.clone(), |name| {
            reads += 1;
            Ok(original.parts[name].clone())
        })
        .unwrap();
    assert_eq!(reads, 2);
    assert_eq!(cache.reused(), 2);
    assert_eq!(restored, definition);
    assert!(
        cache
            .read(original.root.clone(), |_| Err("Missing part".into()))
            .is_err()
    );
    let name = original
        .parts
        .iter()
        .find(|(_, text)| text.contains("note-0"))
        .unwrap()
        .0;
    let previous = &original.parts[name];
    let mut external = original.clone();
    external
        .parts
        .insert(name.clone(), previous.replace("note-0", "manual-note"));
    let mut expected = definition.clone();
    expected.layout.items[0].id = "manual-note".into();
    assert_eq!(cache.definition(&external).unwrap(), expected);
    assert_eq!(cache.reused(), 1);
    assert_eq!(cache.render(&definition, true).unwrap(), original);
    assert_eq!(cache.reused(), 1);
    for altered in [
        previous.replace("note-0", "note-9"),
        previous.replace(&definition.uid, &nucleus::new_uid("r")),
        format!("{previous}\ninvalid"),
    ] {
        external.parts.insert(name.clone(), altered);
        assert!(cache.definition(&external).is_err());
    }
    assert_eq!(cache.definition(&original).unwrap(), definition);
    assert_eq!(cache.reused(), 2);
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

#[cfg(not(debug_assertions))]
#[test]
#[ignore = "optimized cold and warm Lingua checkpoints"]
fn workspace_file_timings() {
    for count in [10, 100, 1000, 10000] {
        style_workload(count, 136);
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
            let mut reader = PartCache::default();
            assert_eq!(reader.definition(&previous).unwrap(), definition);
            let mut timings = Vec::new();
            let mut reread = Vec::new();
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
                let start = Instant::now();
                let restored = reader.definition(&current).unwrap();
                reread.push(start.elapsed().as_micros());
                assert_eq!(restored, definition);
                if split {
                    assert_eq!(cache.reused() + 1, current.parts.len());
                    assert_eq!(reader.reused() + 1, current.parts.len());
                }
                previous = current;
            }
            assert_eq!(previous.definition().unwrap(), definition);
            timings.sort_unstable();
            reread.sort_unstable();
            println!(
                "PROJECT {count} split={split} cold_us={cold} restore_us={restore} warm_median_us={} reread_median_us={} changed_source_bytes={bytes}",
                timings[6], reread[6]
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

fn style_workload(count: usize, iterations: u64) {
    use nucleus::canvas::{
        Component, Geometry, Mutation, Placement, Request, Response, Snapshot, State, Workspace,
        authoring::{AddedPart, Change, edits},
        style::Style,
    };
    use nucleus::component::ComponentState;
    let initial = fixture(1);
    let snapshot = Snapshot {
        revision: 0,
        active_workspace: 1,
        workspaces: vec![Workspace {
            id: 1,
            name: "Color desk".into(),
            center: [0.; 2],
            zoom: 1.,
            view: None,
            tiling: None,
            dynamics: Default::default(),
            environment: Default::default(),
            style: Style {
                themes: initial.layout.themes,
                theme: Some("night".into()),
                ..Default::default()
            },
        }],
        next_offset: None,
        placements: (0..count)
            .map(|i| Placement {
                id: nucleus::new_uid("placement"),
                workspace: 1,
                component: Component::Builtin {
                    state: ComponentState::Text {
                        text: format!("Private note {i}"),
                    },
                },
                geometry: Geometry {
                    position: [(i % 100) as f64 * 160., (i / 100) as f64 * 80.],
                    size: [160., 80.],
                },
                selected: false,
                group: None,
                metadata: Default::default(),
            })
            .collect(),
    };
    let selected = count / 2;
    let placement = snapshot.placements[selected].id.clone();
    let mut state = State::new(snapshot, vec![]).unwrap();
    let part = |id: &str, parent: &str| Change::InsertPart {
        part: id.into(),
        definition: AddedPart {
            parent: parent.into(),
            component: None,
            size: [40., 20.],
        },
    };
    let patch = |changes| Mutation::Patch {
        placement: placement.clone(),
        changes,
    };
    let run = |state: &mut State, mutation| {
        let revision = state.snapshot.revision;
        let request = Request::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: revision,
            mutation,
        };
        let start = Instant::now();
        let response = state.handle(&request).unwrap();
        let elapsed = start.elapsed().as_nanos();
        assert!(
            matches!(response, Response::Receipt {receipt} if receipt.revision==revision+1 && receipt.workspace==Some(1))
        );
        elapsed
    };
    run(
        &mut state,
        patch(vec![
            part("user/tools", "root"),
            part("user/toggle", "user/tools"),
        ]),
    );
    let mut samples = [Vec::new(), Vec::new(), Vec::new()];
    for step in 0..iterations {
        let light = step % 2 == 0;
        let name = if light { "day" } else { "night" };
        let color = if light { "#113355" } else { "#331155" };
        let geometry = Geometry {
            position: [step as f64, 2.],
            size: [35., 17.],
        };
        let ops = [
            Mutation::SetTheme {
                workspace: 1,
                value: Some(name.into()),
            },
            Mutation::SetToken {
                workspace: 1,
                placement: None,
                theme: None,
                token: "Accent".into(),
                value: Some(color.into()),
            },
            patch(vec![Change::ArrangePart {
                part: "user/toggle".into(),
                geometry: Some(geometry.clone()),
                order: None,
                parent: None,
            }]),
        ];
        for (times, op) in samples.iter_mut().zip(ops) {
            let ns = run(&mut state, op);
            if step >= iterations / 8 {
                times.push(ns);
            }
        }
        let style = &state.snapshot.workspaces[0].style;
        assert_eq!(style.theme.as_deref(), Some(name));
        assert_eq!(style.tokens["Accent"], color);
        let parts = edits(&state.snapshot.placements[selected].component);
        assert_eq!(parts.parts["user/toggle"].geometry, Some(geometry));
        assert_eq!(parts.added["user/toggle"].parent, "user/tools");
    }
    state.validate().unwrap();
    if iterations >= 100 {
        for (metric, mut samples) in ["theme", "token", "nested"].into_iter().zip(samples) {
            samples.sort_unstable();
            let p = |percent: usize| samples[(percent * samples.len()).div_ceil(100) - 1];
            println!("STYLE {count} {metric} p95_ns={} p99_ns={}", p(95), p(99));
        }
    }
}

#[test]
fn repeated_style_and_nested_geometry_edits_keep_the_same_owner_and_validate() {
    style_workload(10, 5);
}
