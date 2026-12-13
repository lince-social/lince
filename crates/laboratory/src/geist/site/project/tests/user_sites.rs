//! Exercises the public wire operations from a blank scene, a selected
//! native model and registered metric samples. All inputs are synthetic.
use super::*;

fn pin(source: &Source, camera: &str, t: u64) -> Capture {
    Capture {
        digest: source.fingerprint().unwrap(),
        camera: camera.into(),
        domain: "field clock".into(),
        exposure_ns: [t, t + 1],
        offset_ns: 0,
        sync_error_ns: 0,
        received_ns: t + 2,
        calibration: 19,
        grant: 1,
        coverage_mm: [[0, 0], [10_000, 10_000]],
    }
}

fn ground(points: Vec<Sample>, appearance_only: bool) -> Operation {
    let source = Source::Cloud {
        samples: points,
        voxel_m: 0.04,
        sigma_m: 0.001,
        appearance_only,
    };
    let mut surface = terrain();
    surface.heights_m.clear();
    Operation::SurveyTerrain(Box::new(SiteSurvey {
        frame: "orchard".into(),
        terrain: surface,
        elevations: Elevations::Ground {
            pin: pin(&source, "ground", 4),
            source: Box::new(source),
            now_ns: 6,
            max_age_ns: 4,
            max_spread_m: 0.03,
        },
    }))
}

fn inventory() -> Inventory {
    let loc = |name: &str, xy| Location {
        name: name.into(),
        east_north_mm: xy,
        capacity_g: 50_000,
        custodian: 7,
    };
    Inventory {
        branch: 41,
        geometry: 27,
        materials: BTreeMap::from([(
            17,
            Material {
                name: "pressed reed".into(),
                density_kg_m3: [495., 505.],
                evidence: [14; 32],
                tolerance_g: 1,
            },
        )]),
        locations: BTreeMap::from([
            (1, loc("shelf", [2300, 1000])),
            (2, loc("assembly", [4500, 1000])),
            (3, loc("recovery", [9500, 9500])),
        ]),
        items: vec![],
        loose: vec![Lot::single(
            42,
            "weighed reed",
            1,
            Component::Custom(17),
            22_500,
        )],
    }
}

fn harvest(scene: &World) -> PartBrief {
    let mut brief = frame_brief(scene);
    brief.stock.clear();
    brief.candidate_sites = vec![[0, 0]];
    brief.rotate = false;
    PartBrief {
        brief,
        donors: vec![PartBillet {
            part: 71,
            revision: 2,
            axis: 0,
            allowance_mm: 20,
            defects_mm: vec![],
            grade: 1,
        }],
    }
}

fn choose(scene: &Reply, brief: &mut PartBrief) {
    let offered = execute_ok(&scene.next(vec![Operation::PlanFromParts(Box::new(brief.clone()))]));
    assert_eq!(
        digest(&offered.world).unwrap(),
        digest(&scene.world).unwrap()
    );
    let Outcome::Plan(layouts) = &offered.receipts[0].outcome else {
        panic!("missing plans")
    };
    assert_eq!(layouts.candidates.len(), 1);
    let layout = &layouts.candidates[0];
    assert_eq!(
        layout.edit.remove,
        BTreeMap::from([(71, scene.world.parts[&71].revision)])
    );
    assert_eq!(layout.cuts[0].from, 42);
    brief.brief.select = Some(layout.choice);
}

#[test]
fn measured_selection_becomes_a_cut_with_a_mask_and_a_bidirectional_audit() {
    let mut points: Vec<_> = (0..100)
        .map(|i| Sample {
            primitive: i + 1,
            at_m: [(i % 10) as f64 + 0.5, (i / 10) as f64 + 0.5, 0.],
        })
        .collect();
    points.push(Sample {
        primitive: 101,
        at_m: [9.55, 9.55, 0.02],
    });
    let world = World::empty("one-off installation", "orchard", 1);
    let denied = |op| assert!(execute(Request::new(world.clone(), vec![op]), || false).is_err());
    denied(ground(points[1..].to_vec(), false));
    denied(ground(points.clone(), true));
    let mut walls = points.clone();
    walls.last_mut().unwrap().at_m[2] = 2.;
    denied(ground(walls, false));
    let survey = ground(points, false);
    // Disconnected returns and one unselected background point. The
    // operation derives extents directly from the selected memberships.
    let source = Source::Masked {
        source: Box::new(Source::Cloud {
            samples: vec![
                Sample {
                    primitive: 9001,
                    at_m: [0.05, 0.95, 0.],
                },
                Sample {
                    primitive: 9107,
                    at_m: [4.55, 1.05, 0.1],
                },
                Sample {
                    primitive: 111,
                    at_m: [2.3, 1., 0.05],
                },
                Sample {
                    primitive: 404,
                    at_m: [8., 9., 8.],
                },
            ],
            voxel_m: 0.002,
            sigma_m: 0.001,
            appearance_only: false,
        }),
        masks: vec![Membership {
            name: "pressed reed billet".into(),
            primitives: BTreeSet::from([9001, 9107, 111]),
        }],
    };
    let mut overlap = source.clone();
    if let Source::Masked { masks, .. } = &mut overlap {
        masks.push(Membership {
            name: "second item".into(),
            primitives: BTreeSet::from([111]),
        });
    }
    denied(Operation::Observe(Box::new(Observation {
        pin: pin(&overlap, "rack", 9),
        source: overlap,
        now_ns: 11,
        max_age_ns: 4,
        match_radius_m: 0.1,
    })));
    let identified = execute_ok(&Request::new(
        world,
        vec![Operation::IdentifySource(Box::new(source.clone()))],
    ));
    let Outcome::Identified(capture) = &identified.receipts[0].outcome else {
        panic!("missing capture identity")
    };
    assert_eq!(identified.world.revision, 1);
    let later = Operation::Observe(Box::new(Observation {
        pin: pin(&source, "rack", 16),
        source: source.clone(),
        now_ns: 18,
        max_age_ns: 4,
        match_radius_m: 0.1,
    }));
    let observed = execute_ok(&identified.next(vec![
        survey.clone(),
        Operation::Observe(Box::new(Observation {
            pin: pin(&source, "rack", 9),
            source,
            now_ns: 11,
            max_age_ns: 4,
            match_radius_m: 0.1,
        })),
    ]));
    assert_eq!(observed.world.terrain.as_ref().unwrap().heights_m[99], 0.01);
    assert_eq!(observed.world.site_source.as_ref().unwrap().samples, 101);
    assert!(execute(observed.next(vec![survey]), || false).is_err());
    let layer = &observed.world.observations["rack"];
    let subject = *layer.tracks.keys().next().unwrap();
    let mut stock = inventory();
    stock.items.push(MeasuredItem {
        part: 71,
        revision: 1,
        capture: *capture,
        evidence: [26; 32],
        lot: stock.loose.pop().unwrap(),
    });
    let opening = execute_ok(&observed.next(vec![
        Operation::Promote(Promotion {
            camera: "rack".into(),
            capture: *capture,
            subject,
            part: 71,
        }),
        Operation::SurveyInventory(Box::new(stock)),
    ]));
    // Naming the stock alone never authorizes demolition.
    assert!(
        execute(
            opening.next(vec![Operation::Plan(Box::new(frame_brief(&opening.world)))]),
            || false
        )
        .is_err()
    );
    let mut brief = harvest(&opening.world);
    choose(&opening, &mut brief);
    // A repeated image may have identical bytes but a new clock ticket.
    // Its inventory cannot be counted twice or silently change mass.
    let recaptured = execute_ok(&opening.next(vec![later]));
    assert!(
        execute(
            recaptured.next(vec![Operation::PlanFromParts(Box::new(harvest(
                &recaptured.world
            )))]),
            || false
        )
        .is_err()
    );
    let mut updated = opening.world.measured[&42].item.clone();
    updated.revision = 2;
    updated.evidence = [33; 32];
    let mut changed_mass = updated.clone();
    *changed_mass
        .lot
        .grams
        .get_mut(&Component::Custom(17))
        .unwrap() += 1;
    assert!(
        execute(
            recaptured.next(vec![Operation::Reweigh(Box::new(changed_mass))]),
            || false
        )
        .is_err()
    );
    let confirmed = execute_ok(&recaptured.next(vec![Operation::Reweigh(Box::new(updated))]));
    assert_eq!(confirmed.world.ledger, opening.world.ledger);
    let mut fresh = harvest(&confirmed.world);
    fresh.donors[0].revision = 3;
    choose(&confirmed, &mut fresh);
    assert_ne!(fresh.brief.select, brief.brief.select);
    let mut stale = brief.clone();
    stale.donors[0].revision = 1;
    assert!(
        execute(
            opening.next(vec![Operation::PlanFromParts(Box::new(stale))]),
            || false
        )
        .is_err()
    );
    let mut changed = brief.clone();
    changed.donors[0].grade = 2;
    assert!(
        execute(
            opening.next(vec![Operation::PlanFromParts(Box::new(changed))]),
            || false
        )
        .is_err()
    );
    let input = opening.next(vec![
        Operation::PlanFromParts(Box::new(brief)),
        Operation::InspectLot { lot: 42 },
    ]);
    let bytes = serde_json::to_vec(&input).unwrap();
    let installed = execute(serde_json::from_slice(&bytes).unwrap(), || false).unwrap();
    assert!(installed.world.retired.contains(&71));
    assert!(
        !installed
            .world
            .mask("rack")
            .unwrap()
            .follows_capture(subject)
    );
    let product = installed.world.parts[&14].stock.unwrap().lot;
    let Outcome::Traced(family) = &installed.receipts[1].outcome else {
        panic!("missing trace")
    };
    assert_eq!(family.records[&product].installed, Some((14, 1)));
    assert!(family.records[&42].current.is_none());
    assert!(family.destinations.contains(&product));
    assert_eq!(
        family
            .records
            .values()
            .filter_map(|r| r.current.as_ref())
            .map(|l| l.mass().unwrap())
            .sum::<u64>(),
        22500
    );
    let from_part = installed.world.inspect_lot(product, &|| false).unwrap();
    assert_eq!(from_part.origins, vec![42]);
    assert_eq!(
        from_part.records[&42].source.as_ref().unwrap().subject,
        subject
    );
    assert!(from_part.records.values().any(|r| r.issued.name == "kerf"));
    assert_eq!(family.events.len(), 1);
    assert!(
        execute(
            installed.next(vec![Operation::Revert {
                camera: "rack".into(),
                subject
            }]),
            || false
        )
        .is_err()
    );
}

#[test]
fn split_merge_and_reconnect_keep_the_selected_override() {
    let first = execute_ok(&Request::new(
        World::empty("bench", "metres", 1),
        vec![observation(10, &[[1., 1., 1.]])],
    ));
    let layer = &first.world.observations["custom feed"];
    let id = *layer.tracks.keys().next().unwrap();
    let scene = execute_ok(&first.next(vec![Operation::Promote(Promotion {
        camera: "custom feed".into(),
        subject: id,
        part: 78,
        capture: layer.pin.digest,
    })]));
    let split = observation(20, &[[0.75, 1., 1.], [1.4, 1., 1.]]);
    let unresolved = execute_ok(&scene.next(vec![split.clone()]));
    let Outcome::Observed(review) = &unresolved.receipts[0].outcome else {
        unreachable!()
    };
    assert!(!review.accepted);
    assert_eq!(review.unresolved.len(), 2);
    let Operation::Observe(obs) = split else {
        unreachable!()
    };
    let mut resolve = Reconciliation {
        previous: layer.pin.clone(),
        incoming: *obs,
        by_primitive: BTreeMap::from([(1, Some(id)), (2, Some(id))]),
    };
    assert!(
        execute(
            scene.next(vec![Operation::ReconcileCapture(Box::new(resolve.clone()))]),
            || false
        )
        .is_err()
    );
    resolve.by_primitive.insert(2, None);
    let split =
        execute_ok(&scene.next(vec![Operation::ReconcileCapture(Box::new(resolve.clone()))]));
    assert_eq!(split.world.observations["custom feed"].tracks.len(), 2);
    assert!(
        execute(
            split.next(vec![Operation::ReconcileCapture(Box::new(resolve))]),
            || false
        )
        .is_err()
    );
    let Operation::Observe(obs) = observation(30, &[[1., 1., 1.]]) else {
        unreachable!()
    };
    let result = execute_ok(&split.next(vec![Operation::ReconcileCapture(Box::new(
        Reconciliation {
            previous: split.world.observations["custom feed"].pin.clone(),
            incoming: *obs,
            by_primitive: BTreeMap::from([(1, Some(id))]),
        },
    ))]));
    let tracks = &result.world.observations["custom feed"].tracks;
    assert_eq!(tracks.values().filter(|t| t.visible).count(), 1);
    assert!(tracks[&id].promoted && tracks[&id].visible);
    assert_eq!(
        digest(&result.world.parts[&78]).unwrap(),
        digest(&scene.world.parts[&78]).unwrap()
    );
}

#[test]
fn native_model_weighing_recovery_and_undo_share_one_publication() {
    use lince_scene::doc::{DocOp, Occurrence};
    let model = tempfile::tempdir().unwrap();
    let mut store = ModelStore::create_dir(model.path(), Document::new()).unwrap();
    let initial = tempfile::tempdir().unwrap();
    let start = Request::new(
        World::empty("prior owner", "orchard", 1),
        vec![Operation::Edit(Geometry::place(Part::proxy(
            1,
            "previous stock",
            [2.3, 1., 0.05],
            [4.5, 0.1, 0.1],
        )))],
    );
    let actor = [18; 32];
    {
        let mut branch = Branch::open_model(initial.path(), &store).unwrap();
        execute_ok(&start)
            .review_model(&start, &branch, &store, None, actor, [1; 32])
            .unwrap()
            .keep(&mut branch, &mut store, |_, _| Ok(()))
            .unwrap();
    }
    let before = store.document().clone();
    let slot = *before.placements.keys().next().unwrap();
    let mut world = World::empty("site choice", "orchard", 1);
    let mut p = Part::proxy(71, "selected member", [0.; 3], [1.; 3]);
    p.origin = Origin::Document {
        revision: store.revision().0,
        occurrence: [3; 32],
    };
    world.parts.insert(71, p);
    let mut selection = Selection {
        world,
        seen: store.seen(),
        occurrences: BTreeMap::from([(71, Occurrence::top(slot))]),
    };
    selection.measure(&before).unwrap();
    let mut stock = ModelInventory {
        inventory: inventory(),
        bindings: vec![ModelReading {
            part: 71,
            revision: 1,
            lot: 42,
            evidence: [0; 32],
        }],
    };
    let open = |stock| Operation::StockModel(Box::new(stock));
    assert!(
        execute(
            Request::new(selection.world.clone(), vec![open(stock.clone())]),
            || false
        )
        .is_err()
    );
    stock.bindings[0].evidence = [51; 32];
    let mut ops = vec![
        Operation::SurveyTerrain(Box::new(SiteSurvey {
            frame: "orchard".into(),
            terrain: terrain(),
            elevations: Elevations::Raster {
                report: [29; 32],
                sigma_m: 0.01,
            },
        })),
        open(stock),
    ];
    let opening = execute_ok(&Request::new(selection.world.clone(), ops.clone()));
    let mut brief = harvest(&opening.world);
    choose(&opening, &mut brief);
    ops.push(Operation::PlanFromParts(Box::new(brief)));
    let input = Request::new(selection.world.clone(), ops);
    let reply = execute_ok(&input);
    let output = reply.world.parts[&14].stock.unwrap().lot;
    let history = reply.world.inspect_lot(output, &|| false).unwrap();
    assert_eq!(
        history.records[&42]
            .model
            .as_ref()
            .unwrap()
            .reading
            .evidence,
        [51; 32]
    );
    let site = tempfile::tempdir().unwrap();
    let mut branch = Branch::open_model(site.path(), &store).unwrap();
    let review = reply
        .review_selection(&input, &branch, &store, &selection, None, actor, [2; 32])
        .unwrap();
    let head = review
        .keep(&mut branch, &mut store, |_, ops| {
            assert!(
                ops.iter()
                    .any(|op| matches!(op,DocOp::Remove {slot:s,..} if *s == slot))
            );
            assert!(ops.iter().any(|op| matches!(op, DocOp::Place { .. })));
            Ok(())
        })
        .unwrap();
    assert!(!store.document().placements.contains_key(&slot));
    let kept = Reply::load(&branch, head).unwrap();
    assert_eq!(kept.world.ledger.unwrap().postings().len(), 1);
    NativeReview::undo(&branch, &store, head, actor, [3; 32])
        .unwrap()
        .keep(&mut branch, &mut store, |_, _| Ok(()))
        .unwrap();
    assert_eq!(store.document(), &before);
}

#[test]
fn experiment_uses_site_material_and_only_keeps_authorized_commands() {
    let opening = execute_ok(&Request::new(
        World::empty("third scene", "orchard", 1),
        vec![
            Operation::SurveyInventory(Box::new(inventory())),
            Operation::Edit(Geometry::place(Part::proxy(
                93,
                "rack",
                [1., 1., 1.],
                [0.2; 3],
            ))),
        ],
    ));
    // An independent environmental estimate deliberately differs from the
    // held stock. Reading order also differs from selection order.
    let drawing = portable::Drawing {
        name: "rack position under load".into(),
        assumptions: "Absolute support command. Observations include a deflection estimate.".into(),
        readings: vec![
            ("load".into(), "kg".into(), 0., 100., 0.),
            ("deck".into(), "m".into(), 0., 10., 0.),
        ],
        actions: vec![
            ("height".into(), "m".into(), 0., 8., 0.),
            ("added load".into(), "kg".into(), 0., 2., 0.),
        ],
        dynamics: "x0+x3,x2+0.5".into(),
        step_ms: 10,
        horizon: 2,
        release: Some(1),
        events: vec![],
        targets: vec![("deck".into(), 1, 2, [3., 4.])],
        variants: BTreeMap::from([(
            "adjust".into(),
            // The solver visits assessor first. Both actors command their
            // own port zero, but only the caretaker has a site write grant.
            vec![
                portable::Rule {
                    actor: "caretaker".into(),
                    read: vec!["load".into()],
                    change: vec!["height".into()],
                    text: "x0/10+0.5".into(),
                    gate: false,
                },
                portable::Rule {
                    actor: "assessor".into(),
                    read: vec!["deck".into()],
                    change: vec!["added load".into()],
                    text: "1".into(),
                    gate: false,
                },
            ],
        )]),
    };
    let mut study = SiteExperiment {
        program: SiteProgram::Drawing(drawing),
        fields: vec![
            Field {
                name: "deck".into(),
                quantity: Quantity::Centre { part: 93, axis: 2 },
                write: Some([0., 8.]),
            },
            Field {
                name: "load".into(),
                quantity: Quantity::Mass { lot: 42 },
                write: None,
            },
        ],
        controls: BTreeMap::from([("deck".into(), "height".into())]),
        select: None,
    };
    let compare = |s: &SiteExperiment| Operation::CompareSite(Box::new(s.clone()));
    let preview = execute_ok(&opening.next(vec![compare(&study)]));
    assert_eq!(preview.world.revision, opening.world.revision);
    let Outcome::ComparedSite(result) = &preview.receipts[0].outcome else {
        panic!("missing comparison")
    };
    assert_eq!(result.report.ordinary.frames[0].before, [22.5, 1.]);
    assert!(!result.report.ordinary.feasible);
    assert_eq!(result.offers.len(), 1);
    assert!(!result.report.comparisons[1].feasible);
    study.select = Some(result.offers[0].choice);
    let changed = execute_ok(&opening.next(vec![compare(&study)]));
    assert_eq!(changed.world.ledger, opening.world.ledger);
    let frame = result.report.comparisons[0].frames.last().unwrap();
    assert_eq!(frame.actions[0].actor, "assessor");
    assert_eq!(frame.levels[1], 1.);
    assert_eq!(changed.world.parts[&93].centre_m[2], frame.levels[0]);
    assert_ne!(changed.world.parts[&93].centre_m[2], frame.after[1]);
    assert!(execute(changed.next(vec![compare(&study)]), || false).is_err());
    study.fields[0].write = Some([0., 4.]);
    assert!(execute(opening.next(vec![compare(&study)]), || false).is_err());
    study.fields[1].write = Some([0., 50.]);
    assert!(execute(opening.next(vec![compare(&study)]), || false).is_err());
}

#[test]
fn a_pending_move_then_a_whole_lot_transfer_keeps_both_locations() {
    use crate::geist::site::stock::{Boundary, Product as MaterialProduct};
    let opening = inventory();
    let mut moved = opening.loose[0].clone();
    moved.at = 2;
    let product = MaterialProduct::split(42, moved);
    let transfer = Change {
        transaction: 209,
        holder: 7,
        geometry: opening.geometry,
        until_s: 9,
        inputs: product.from.clone(),
        outputs: vec![product],
        boundary: Boundary::Internal,
    };
    let held = execute_ok(&Request::new(
        World::empty("yard", "metres", 1),
        vec![
            Operation::SurveyInventory(Box::new(opening)),
            Operation::Reserve {
                expected: 0,
                at_s: 1,
                change: transfer.clone(),
            },
            Operation::InspectLot { lot: 42 },
        ],
    ));
    let Outcome::Traced(before) = &held.receipts[2].outcome else {
        unreachable!()
    };
    let component = Component::Custom(17);
    assert_eq!(before.records[&42].available_g[&component], 0);
    assert_eq!(before.events[0].destinations[&42], 2);
    assert_eq!(before.events[0].posted_s, None);
    assert_eq!(before.records[&42].current.as_ref().unwrap().at, 1);
    let posted = execute_ok(&held.next(vec![
        Operation::Post {
            expected: None,
            at_s: 2,
            change: transfer,
            edit: Geometry::default(),
        },
        Operation::InspectLot { lot: 42 },
    ]));
    let Outcome::Traced(after) = &posted.receipts[1].outcome else {
        unreachable!()
    };
    assert_eq!(after.records[&42].issued.at, 1);
    assert_eq!(after.records[&42].current.as_ref().unwrap().at, 2);
    assert_eq!(after.records[&42].available_g[&component], 22_500);
    assert_eq!(after.events[0].posted_s, Some(2));
    assert_eq!(after.locations.len(), 2);
}
