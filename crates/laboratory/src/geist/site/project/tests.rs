use super::*;
use crate::geist::{
    adoption::{Branch, Product},
    scenarios::portable,
    site::{
        Study,
        earth::Densities,
        stock::{Location, Lot},
        survey::Capture,
    },
};
use lince_journal::model::ModelStore;
use lince_scene::doc::Document;

mod user_sites;
#[cfg(target_os = "linux")]
mod journey;
mod extended;

fn execute_ok(r: &Request) -> Reply {
    execute(r.clone(), || false).unwrap()
}

#[test]
fn editable_drawings_are_independent_of_owner_names() {
    let mut count = 0;
    for d in portable::drawings().unwrap() {
        let mut e = d.resolve().unwrap();
        e.name = "new task from the operation browser".into();
        e.start.schema.identity = "different document".into();
        let report = portable::run(&e, || false).unwrap();
        assert_eq!(report.ordinary.frames.len(), e.steps as usize);
        assert_eq!(report.comparisons.len(), e.variants.len() * 2);
        let mut gap = report.ordinary.frames.clone();
        gap.pop();
        assert!(portable::score(&e, &gap).is_err());
        count += 1;
    }
    assert!(count >= 13);
    let mut wait = portable::Experiment::example();
    let report = portable::run(&wait, || false).unwrap();
    assert!(report.ordinary.feasible);
    assert_eq!(report.ordinary.intervention, vec![0.]);
    assert_eq!(report.ordinary.frames.last().unwrap().after, [7.]);
    let mut forged = report.ordinary.frames.clone();
    forged.last_mut().unwrap().after[0] = 6.;
    assert!(portable::score(&wait, &forged).is_err());
    wait.disturbances.clear();
    let dry = portable::run(&wait, || false).unwrap();
    assert!(!dry.ordinary.feasible);
    assert!(
        dry.comparisons
            .iter()
            .any(|b| b.name == "Reconsider" && b.feasible)
    );
    let denied = wait.variants[0].roles[0].clone();
    wait.variants[0].roles.push(denied);
    assert!(portable::run(&wait, || false).is_err());
}

#[test]
fn denied_keep_cancellation_tamper_and_reopen() {
    let input = Request::example();
    assert!(execute(input.clone(), || true).is_err());
    let reply = execute_ok(&input);
    let mut tampered = reply.clone();
    tampered.world.parts.get_mut(&1).unwrap().name = "outside review".into();
    assert!(tampered.prepare(&input).is_err());
    let dir = tempfile::tempdir().unwrap();
    let actor = [1; 32];
    let tx = [2; 32];
    let mut journal = Branch::open(dir.path()).unwrap();
    assert!(
        reply
            .keep(&input, &mut journal, None, actor, tx, |_| Err(
                "revoked".into()
            ))
            .is_err()
    );
    assert_eq!(journal.head().unwrap(), None);
    let head = reply
        .keep(&input, &mut journal, None, actor, tx, |_| Ok(()))
        .unwrap();
    assert_eq!(
        reply
            .keep(&input, &mut journal, None, actor, tx, |_| panic!())
            .unwrap(),
        head
    );
    let mut changed = input.clone();
    changed.world.grant_epoch += 1;
    assert!(reply.prepare(&changed).is_err());
    drop(journal);
    let mut journal = Branch::open(dir.path()).unwrap();
    let reopened = Reply::load(&journal, head).unwrap();
    assert_eq!(digest(&reopened).unwrap(), digest(&reply).unwrap());
    let revise = Geometry::revise(&reply.world.parts[&1], |p| p.centre_m[0] += 1.).unwrap();
    let next = reply.next(vec![Operation::Edit(revise)]);
    let updated = execute_ok(&next);
    let kept = updated
        .keep(&next, &mut journal, Some(head), actor, [3; 32], |_| Ok(()))
        .unwrap();
    assert!(journal.restore(head, actor, [4; 32], |_| Ok(())).is_err());
    let restored = journal.restore(kept, actor, [5; 32], |_| Ok(())).unwrap();
    assert_eq!(
        digest(&Reply::load(&journal, restored).unwrap()).unwrap(),
        digest(&reply).unwrap()
    );
}

fn observation(at: u64, cloud: &[[f64; 3]]) -> Operation {
    let source = Source::Cloud {
        samples: cloud
            .iter()
            .enumerate()
            .map(|(i, &at_m)| Sample {
                primitive: i as u64 + 1,
                at_m,
            })
            .collect(),
        voxel_m: 0.1,
        sigma_m: 0.01,
        appearance_only: false,
    };
    let pin = Capture {
        digest: source.fingerprint().unwrap(),
        camera: "custom feed".into(),
        domain: "test".into(),
        exposure_ns: [at, at + 1],
        offset_ns: 0,
        sync_error_ns: 0,
        received_ns: at + 2,
        calibration: 7,
        grant: 1,
        coverage_mm: [[0, 0], [10000, 10000]],
    };
    Operation::Observe(Box::new(Observation {
        pin,
        now_ns: at + 2,
        max_age_ns: 10,
        match_radius_m: 0.5,
        source,
    }))
}

#[test]
fn unseen_class_mask_ambiguous_recapture_and_manual_override() {
    let r = Request::new(
        World::empty("desk", "metres", 1),
        vec![observation(10, &[[1., 1., 1.], [1.05, 1., 1.]])],
    );
    let first = execute_ok(&r);
    let layer = &first.world.observations["custom feed"];
    let id = *layer.tracks.keys().next().unwrap();
    let promoted = execute_ok(&first.next(vec![Operation::Promote(Promotion {
        camera: "custom feed".into(),
        capture: layer.pin.digest,
        subject: id,
        part: 88,
    })]));
    assert!(
        promoted.world.parts[&88]
            .inertia(&promoted.world)
            .unwrap()
            .is_none()
    );
    let move_it =
        Geometry::revise(&promoted.world.parts[&88], |p| p.centre_m = [4., 5., 6.]).unwrap();
    let edited = execute_ok(&promoted.next(vec![
        Operation::Edit(move_it),
        observation(20, &[[1.1, 1., 1.]]),
    ]));
    assert_eq!(edited.world.parts[&88].centre_m, [4., 5., 6.]);
    assert_eq!(edited.world.contacts([[0.; 3], [2.; 3]]).count(), 0);
    assert_eq!(edited.world.contacts([[3.; 3], [7.; 3]]).count(), 1);
    assert!(
        !edited
            .world
            .mask("custom feed")
            .unwrap()
            .follows_capture(id)
    );
    let ambiguous =
        execute_ok(&edited.next(vec![observation(30, &[[0.75, 1., 1.], [1.4, 1., 1.]])]));
    assert!(matches!(&ambiguous.receipts[0].outcome,Outcome::Observed(r) if !r.accepted));
    assert_eq!(ambiguous.world.revision, edited.world.revision);
    let mut revoked = edited.next(vec![observation(40, &[[1., 1., 1.]])]);
    revoked.world.grant_epoch += 1;
    assert!(execute(revoked, || false).is_err());
    let undo = execute_ok(&edited.next(vec![Operation::Revert {
        camera: "custom feed".into(),
        subject: id,
    }]));
    assert!(undo.world.mask("custom feed").unwrap().follows_capture(id));
    assert!(undo.world.parts.is_empty());
}

fn terrain() -> Terrain {
    Terrain {
        size: [10, 10],
        origin_m: [0., 0.],
        cell_m: 1.,
        heights_m: vec![0.; 100],
        protected: BTreeSet::new(),
        drainage: BTreeSet::new(),
        max_extra_drain_cells: 0,
        max_ponding_m: 20.,
    }
}

#[test]
fn catchment_pages_cross_edges_and_expire_with_the_grant() {
    let mut ground = terrain();
    for (cell, h) in ground.heights_m.iter_mut().enumerate() {
        *h = (cell % 10 + cell / 10) as f64;
    }
    let mut world = World::empty("watershed", "metres", 1);
    world.terrain = Some(ground);
    let index = world.drainage_index().unwrap();
    let task = [42; 32];
    let mut walk = index.start("operator", task, 0).unwrap();
    let p = index
        .page(&mut walk, "operator", task, |e, _| e == 1, |_| true)
        .unwrap();
    assert!(!p.complete && p.inspected_edges <= 256 && p.area_m2.is_none());
    assert!(
        index
            .page(&mut walk, "operator", task, |_, _| false, |_| true)
            .is_err()
    );
    assert!(
        index
            .page(&mut walk, "operator", task, |_, _| true, |_| true)
            .is_err()
    );
    let reply = execute_ok(&Request::new(
        world,
        vec![Operation::Upstream {
            outlet: 0,
            slices: 4,
        }],
    ));
    let Outcome::Upstream(p) = &reply.receipts[0].outcome else {
        panic!("missing drainage report");
    };
    assert_eq!(p.contributors.len(), 100);
    assert_eq!(p.area_m2, Some(100.));
}

fn world_with_stock(component: Component, grams: u64) -> World {
    let mut world = World::empty("private test", "east north up metres", 1);
    let loc = |name: &str, xy| Location {
        name: name.into(),
        east_north_mm: xy,
        capacity_g: 50_000_000,
        custodian: 7,
    };
    world.ledger = Some(
        Ledger::new(
            1,
            2,
            BTreeMap::from([
                (1, loc("stock", [500, 500])),
                (2, loc("destination", [4000, 3000])),
                (3, loc("residue", [8500, 8500])),
            ]),
            vec![Lot::single(42, "measured", 1, component, grams)],
        )
        .unwrap(),
    );
    world.terrain = Some(terrain());
    world
}

#[test]
fn an_upstream_fill_outside_the_crop_increases_the_outlet_load() {
    let mut world = world_with_stock(Component::Mineral, 32_400_000);
    let ground = world.terrain.as_mut().unwrap();
    for (cell, height) in ground.heights_m.iter_mut().enumerate() {
        *height = (cell % 10 + cell / 10) as f64;
    }
    // The visible crop covers only the drain and its immediate neighbours.
    // The opposite corner initially drains off the far edge of the plot.
    ground.heights_m[99] = 0.;
    ground.drainage.insert(0);
    let grade = |t: &Terrain| {
        Operation::Terrain(Box::new(Grade {
            to_m: BTreeMap::from([(99, 18.)]),
            expected_terrain: digest(t).unwrap(),
            material: Component::Mineral,
            density: Densities::default(),
            bank: 42,
            supplemental: Some(42),
            fill_location: 2,
            pile_location: 3,
            pile_capacity_m3: 0.,
            holder: 7,
            expected_ledger: 0,
            transaction: 1,
            at_s: 1,
        }))
    };
    let denied = Request::new(world.clone(), vec![grade(world.terrain.as_ref().unwrap())]);
    assert!(
        execute(denied, || false)
            .unwrap_err()
            .contains("drainage load exceeded at 0")
    );

    // Compare in a permissive private branch, leaving the constrained site intact.
    world.terrain.as_mut().unwrap().max_extra_drain_cells = 100;
    let before = world.drainage_index().unwrap();
    let mut walk = before.start("planner", [8; 32], 0).unwrap();
    let first = before
        .page(&mut walk, "planner", [8; 32], |_, _| true, |_| true)
        .unwrap();
    assert!(first.route(0).is_err());
    let query = Operation::Upstream {
        outlet: 0,
        slices: 4,
    };
    let operations = vec![query.clone(), grade(world.terrain.as_ref().unwrap()), query];
    let result = execute_ok(&Request::new(world, operations));
    let Outcome::Upstream(old) = &result.receipts[0].outcome else {
        unreachable!()
    };
    let Outcome::Terrain(edit) = &result.receipts[1].outcome else {
        unreachable!()
    };
    let Outcome::Upstream(new) = &result.receipts[2].outcome else {
        unreachable!()
    };
    assert!(old.complete && old.route(99).is_err());
    assert!(edit.affected_cells.contains(&0));
    assert_eq!(new.terrain, edit.terrain);
    assert_ne!(new.terrain, old.terrain);
    assert!(
        before
            .page(
                &mut walk,
                "planner",
                [8; 32],
                |_, pin| pin == new.terrain,
                |_| true
            )
            .is_err()
    );
    assert_eq!(new.area_m2, Some(100.));
    assert!(new.area_m2 > old.area_m2);
    assert_eq!(
        new.route(99).unwrap(),
        vec![99, 88, 77, 66, 55, 44, 33, 22, 11, 0]
    );
    result.world.ledger.as_ref().unwrap().audit().unwrap();
}

#[test]
fn arbitrary_terrain_update_preserves_components_and_flow_state() {
    let mut world = world_with_stock(Component::Mineral, 19_200_000);
    let ground = world.terrain.as_mut().unwrap();
    ground.heights_m[2] = 12.;
    let refined = ground.resample(true).unwrap();
    assert_eq!(refined.resample(false).unwrap().heights_m, ground.heights_m);
    let mut grade = Grade {
        to_m: BTreeMap::from([(2, 0.), (3, 8.)]),
        expected_terrain: digest(ground).unwrap(),
        material: Component::Mineral,
        density: Densities::default(),
        bank: 42,
        supplemental: None,
        fill_location: 2,
        pile_location: 3,
        pile_capacity_m3: 4.,
        holder: 7,
        expected_ledger: 0,
        transaction: 20,
        at_s: 3,
    };
    let r = Request::new(
        world.clone(),
        vec![
            Operation::Terrain(Box::new(grade.clone())),
            Operation::Audit,
        ],
    );
    let result = execute_ok(&r);
    let Outcome::Terrain(g) = &result.receipts[0].outcome else {
        panic!("missing grade")
    };
    assert_eq!(
        (g.bank_g, g.fill_g, g.pile_g),
        (19_200_000, 14_400_000, 4_800_000)
    );
    assert!(!g.affected_cells.is_empty());
    let ledger = result.world.ledger.as_ref().unwrap();
    assert_eq!(ledger.destinations(42).len(), 2);
    assert_eq!(
        ledger.balances().unwrap()[&Component::Mineral].closing_g,
        19_200_000
    );
    grade.pile_capacity_m3 = 3.99;
    assert!(
        execute(
            Request::new(world, vec![Operation::Terrain(Box::new(grade))]),
            || false
        )
        .is_err()
    );
}

fn frame_brief(world: &World) -> Brief {
    Brief {
        name: "custom footbridge support".into(),
        footprint: [5, 2],
        candidate_sites: vec![],
        rotate: true,
        elements: vec![Element {
            id: 14,
            name: "spine".into(),
            offset_mm: [0, 0, 0],
            size_mm: [4200, 100, 100],
            axis: 0,
            component: Component::Custom(17),
            grade: 1,
            after: BTreeSet::new(),
        }],
        bed: None,
        stock: vec![Billet {
            lot: 42,
            revision: digest(world.ledger.as_ref().unwrap().lot(42).unwrap()).unwrap(),
            section_mm: [100, 100],
            length_mm: 4500,
            allowance_mm: 0,
            defects_mm: vec![],
            grade: 1,
        }],
        max_rise_m: 0.1,
        max_ponding_m: 0.1,
        max_nodes: 100,
        max_alternatives: 3,
        kerf_mm: 4,
        trim_mm: 100,
        holder: 7,
        destination: 2,
        residue: 3,
        at_s: 1,
        transaction: 10,
        access_from: None,
        carry_g: None,
        select: None,
    }
}

fn measured_billet() -> World {
    let mut world = world_with_stock(Component::Custom(17), 22_500);
    world.materials.insert(
        17,
        Material {
            name: "test stock".into(),
            density_kg_m3: [500., 500.],
            evidence: [1; 32],
            tolerance_g: 0,
        },
    );
    world
}

#[test]
fn interrupted_cut_recovers_one_native_edit_and_one_inventory_posting() {
    use crate::geist::adoption::Phase;

    let initial = Request::new(
        measured_billet(),
        vec![Operation::Edit(Geometry::place(Part::proxy(
            22,
            "bench",
            [9., 9., 1.],
            [0.5; 3],
        )))],
    );
    let old = execute_ok(&initial);
    let mut brief = frame_brief(&old.world);
    let preview = execute_ok(&old.next(vec![Operation::Plan(Box::new(brief.clone()))]));
    let Outcome::Plan(options) = &preview.receipts[0].outcome else {
        unreachable!()
    };
    brief.select = Some(options.candidates[0].choice);
    let input = old.next(vec![Operation::Plan(Box::new(brief)), Operation::Audit]);
    let next = execute_ok(&input);
    let beam = next.world.parts[&14].stock.unwrap().lot;
    let actor = [8; 32];
    let cut = [9; 32];
    for phase in [Phase::BeforeJournal, Phase::AfterJournal] {
        let committed = phase == Phase::AfterJournal;
        let site = tempfile::tempdir().unwrap();
        let model = tempfile::tempdir().unwrap();
        let mut store = ModelStore::create_dir(model.path(), Document::new()).unwrap();
        let mut branch = Branch::open_model(site.path(), &store).unwrap();
        let parent = old
            .review_model(&initial, &branch, &store, None, actor, [1; 32])
            .unwrap()
            .keep(&mut branch, &mut store, |_, _| Ok(()))
            .unwrap();
        let before = store.seen();
        let review = next
            .review_model(&input, &branch, &store, Some(parent), actor, cut)
            .unwrap();
        branch.interrupt_at(phase);
        let failure = review
            .keep(&mut branch, &mut store, |manifest, ops| {
                assert!(manifest.products.contains_key(&Product::Ledger));
                assert!(manifest.products.contains_key(&Product::Journal));
                assert!(!ops.is_empty());
                Ok(())
            })
            .unwrap_err();
        assert!(failure.starts_with("interrupted"), "{failure}");
        assert!(branch.head().is_err());
        drop(branch);
        drop(store);
        assert!(Branch::open(site.path()).is_err());
        let mut store = ModelStore::open_dir(model.path()).unwrap().0;
        let mut branch = Branch::open_model(site.path(), &store).unwrap();
        let head = branch.head().unwrap().unwrap();
        let current = Reply::load(&branch, head).unwrap();
        let expected = if committed { &next } else { &old };
        assert_eq!(digest(&current).unwrap(), digest(expected).unwrap());
        assert_eq!(
            store.document().placements.len(),
            expected.world.parts.len()
        );
        assert_eq!(
            branch.published(actor, cut).unwrap(),
            committed.then_some(head)
        );
        assert_eq!(store.seen(), before + u64::from(committed));
        // Retry the exact operation twice even when its first acknowledgement
        // was lost. The native and scenario receipts must stay in agreement.
        let root = review.keep(&mut branch, &mut store, |_, _| Ok(())).unwrap();
        assert_eq!(
            review
                .keep(&mut branch, &mut store, |_, _| panic!("duplicate"))
                .unwrap(),
            root
        );
        assert_eq!(store.seen(), before + 1);
        assert_eq!(store.document().placements.len(), 2);
        assert_eq!(branch.published(actor, cut).unwrap(), Some(root));
        let final_state = Reply::load(&branch, root).unwrap();
        let ledger = final_state.world.ledger.unwrap();
        assert_eq!(ledger.postings().len(), 1);
        assert!(ledger.pending().next().is_none());
        assert_eq!(ledger.origins(beam), [42]);
        assert!(ledger.lot(42).is_none());
        assert_eq!(ledger.lot(beam).unwrap().mass().unwrap(), 21_000);
        ledger.audit().unwrap();
    }
}

#[test]
fn choose_cut_schedule_and_publish_stock_with_native_model() {
    let world = measured_billet();
    let mut brief = frame_brief(&world);
    let preview = execute_ok(&Request::new(
        world.clone(),
        vec![Operation::Plan(Box::new(brief.clone()))],
    ));
    let Outcome::Plan(alternatives) = &preview.receipts[0].outcome else {
        panic!("expected alternatives")
    };
    assert_eq!(alternatives.candidates.len(), 3);
    assert_eq!(alternatives.candidates[0].residue_g, 1500);
    brief.select = Some(alternatives.candidates[0].choice);
    let request = preview.next(vec![Operation::Plan(Box::new(brief.clone()))]);
    let result = execute_ok(&request);
    let ledger = result.world.ledger.as_ref().unwrap();
    let part = &result.world.parts[&14];
    let id = part.stock.unwrap().lot;
    assert_eq!(ledger.origins(id), vec![42]);
    assert_eq!(ledger.lot(id).unwrap().mass().unwrap(), 21000);
    assert!(part.inertia(&result.world).unwrap().is_some());
    let owner = [8; 32];
    let path = tempfile::tempdir().unwrap();
    let scene = tempfile::tempdir().unwrap();
    let doc = Document::new();
    let mut store = ModelStore::create_dir(scene.path(), doc.clone()).unwrap();
    let mut branch = Branch::open_model(path.path(), &store).unwrap();
    let review = result
        .review_model(&request, &branch, &store, None, owner, [1; 32])
        .unwrap();
    assert!(
        review
            .keep(&mut branch, &mut store, |_, _| Err("revoked".into()))
            .is_err()
    );
    assert_eq!(store.document(), &doc);
    let next = review
        .keep(&mut branch, &mut store, |_, ops| {
            assert_eq!(ops.len(), 2);
            Ok(())
        })
        .unwrap();
    assert_eq!(store.document().placements.len(), 1);
    assert_eq!(
        review
            .keep(&mut branch, &mut store, |_, _| panic!())
            .unwrap(),
        next
    );
    assert!(branch.restore(next, owner, [7; 32], |_| Ok(())).is_err());
    drop(branch);
    drop(store);
    let mut store = ModelStore::open_dir(scene.path()).unwrap().0;
    let mut branch = Branch::open_model(path.path(), &store).unwrap();
    let loaded = Reply::load(&branch, next).unwrap();
    assert_eq!(loaded.world.ledger.as_ref().unwrap(), ledger);
    let undo = NativeReview::undo(&branch, &store, next, owner, [9; 32]).unwrap();
    let head = undo.keep(&mut branch, &mut store, |_, _| Ok(())).unwrap();
    assert_eq!(store.document(), &doc);
    assert!(
        branch
            .manifest(head)
            .unwrap()
            .products
            .contains_key(&Product::Empty)
    );

    brief.stock[0].length_mm = 2500;
    assert!(
        execute(
            Request::new(world, vec![Operation::Plan(Box::new(brief))]),
            || false
        )
        .is_err()
    );
}

#[test]
fn retained_site_beam_is_editable_and_references_the_measured_tree() {
    use lince_journal::model::{
        Edit,
        query::{Fields, Grant, Server, Source},
    };
    use lince_scene::doc::{DocOp, Occurrence, Pose};

    let request = Request::homestead("selected grove", Study::default()).unwrap();
    let preview = execute_ok(&request);
    let Outcome::Construction(report) = &preview.receipts[0].outcome else {
        panic!("missing construction options")
    };
    let choice = report.alternatives[0].choice;
    let mut adopt = request;
    let Operation::Build { select, .. } = &mut adopt.steps[0].operation else {
        panic!("missing brief")
    };
    *select = Some(choice);
    let result = execute_ok(&adopt);
    let ridge = result
        .world
        .parts
        .values()
        .find(|p| p.name == "Ridge")
        .unwrap();
    let lot = ridge.stock.unwrap().lot;
    let ledger = result.world.ledger.as_ref().unwrap();
    assert_eq!(ledger.origins(lot), vec![4]);
    let camera = adopt.world.observations.keys().next().unwrap();
    let pin = &adopt.world.observations[camera].pin;
    let mask = result.world.mask(camera).unwrap();
    assert!(mask.pinned_to(pin));
    assert!(!mask.follows_capture(4));
    assert!(mask.follows_capture(1));
    // T04 has become timber. Unmasking just the source would duplicate it.
    let restore_tree = Operation::Revert {
        camera: camera.clone(),
        subject: 4,
    };
    assert!(execute(result.next(vec![restore_tree]), || false).is_err());
    let mut withdrawn = adopt.clone();
    let Operation::Build { study, .. } = &mut withdrawn.steps[0].operation else {
        unreachable!()
    };
    study.trees[3].length_mm = None;
    assert!(execute(withdrawn, || false).is_err());

    for conflict in [true, false] {
        let scene = tempfile::tempdir().unwrap();
        let site = tempfile::tempdir().unwrap();
        let doc = Document::new();
        let mut store = ModelStore::create_dir(scene.path(), doc.clone()).unwrap();
        let mut branch = Branch::open_model(site.path(), &store).unwrap();
        let owner = [6; 32];
        let review = result
            .review_model(&adopt, &branch, &store, None, owner, [7; 32])
            .unwrap();
        assert!(
            review
                .keep(&mut branch, &mut store, |_, _| Err("role revoked".into()))
                .is_err()
        );
        assert_eq!(branch.head().unwrap(), None);
        assert_eq!(store.document(), &doc);
        let head = review.keep(&mut branch, &mut store, |_, _| Ok(())).unwrap();
        let seen = store.seen();
        drop(branch);
        drop(store);
        let mut store = ModelStore::open_dir(scene.path()).unwrap().0;
        let mut branch = Branch::open_model(site.path(), &store).unwrap();
        assert_eq!(
            review
                .keep(&mut branch, &mut store, |_, _| panic!("duplicate approval"))
                .unwrap(),
            head
        );
        assert_eq!(store.seen(), seen);
        let reopened = Reply::load(&branch, head).unwrap();
        assert_eq!(digest(&reopened).unwrap(), digest(&result).unwrap());
        let inventory = reopened.world.ledger.as_ref().unwrap();
        assert_eq!(inventory, ledger);
        assert!(inventory.pending().next().is_none());
        assert!(inventory.destinations(4).contains(&lot));
        assert!(!reopened.world.mask(camera).unwrap().follows_capture(4));
        assert_eq!(
            store.document().placements.len(),
            reopened.world.parts.len()
        );

        // The restricted projection never receives the owner's source bundle.
        let mut server = Server::new(1.);
        server.grant(
            store.document(),
            "owner",
            Grant::new([Source::Local], Fields::ALL),
        );
        server.grant(
            store.document(),
            "visitor",
            Grant::new([Source::Local], Fields::POSE),
        );
        let mut installed = None;
        for (&slot, placement) in &store.document().placements {
            let key = Occurrence::top(slot);
            let full = server.item("owner", &key).unwrap().unwrap();
            let public = server.item("visitor", &key).unwrap().unwrap();
            assert_eq!(full.placed, public.placed);
            assert!(
                public.name.is_none() && public.definition.is_none() && public.source.is_none()
            );
            if full.name.as_deref() == Some("Ridge") {
                installed = Some((slot, placement.pose));
            }
        }
        let (slot, from) = installed.unwrap();
        server.revoke("visitor");
        assert!(server.item("visitor", &Occurrence::top(slot)).is_err());
        let undo = NativeReview::undo(&branch, &store, head, owner, [8; 32]).unwrap();
        if conflict {
            store
                .accept(&Edit {
                    actor: None,
                    request: "move-ridge".into(),
                    ops: vec![DocOp::Move {
                        slot,
                        from,
                        to: Pose::IDENTITY,
                    }],
                })
                .unwrap();
            assert!(
                undo.keep(&mut branch, &mut store, |_, _| panic!("stale undo"))
                    .is_err()
            );
            assert!(NativeReview::undo(&branch, &store, head, owner, [9; 32]).is_err());
            assert_eq!(branch.head().unwrap(), Some(head));
            assert_eq!(store.document().placements[&slot].pose, Pose::IDENTITY);
        } else {
            let restored = undo.keep(&mut branch, &mut store, |_, _| Ok(())).unwrap();
            assert!(
                branch
                    .manifest(restored)
                    .unwrap()
                    .products
                    .contains_key(&Product::Empty)
            );
            assert_eq!(store.document(), &doc);
        }
    }
}

#[test]
fn role_controls_only_selected_fields_and_releases_before_keep() {
    use crate::geist::control::{Command, Deployment, Feature, model::Model};
    let mut scene = world_with_stock(Component::Glass, 2000);
    scene
        .parts
        .insert(12, Part::proxy(12, "holder", [1.; 3], [0.25; 3]));
    let fields = vec![
        Field {
            quantity: Quantity::Mass { lot: 42 },
            name: "tray".into(),
            write: None,
        },
        Field {
            quantity: Quantity::Centre { part: 12, axis: 2 },
            name: "rise".into(),
            write: Some([0., 10.]),
        },
    ];
    let offer = execute_ok(&Request::new(
        scene.clone(),
        vec![Operation::Offer(fields.clone())],
    ));
    let Outcome::Offered(snapshot) = &offer.receipts[0].outcome else {
        panic!("missing offer")
    };
    assert_eq!(snapshot.values, [Some(2.), Some(1.)]);
    assert_eq!(offer.world.revision, scene.revision);
    let mut feature = scene.feature(&fields).unwrap();
    assert!(
        feature
            .apply(&[
                Command { port: 0, value: 9. },
                Command { port: 1, value: 9. }
            ])
            .is_err()
    );
    assert_eq!(feature.read(1), Some(1.));
    feature.apply(&[Command { port: 0, value: 7. }]).unwrap();
    let model = Model::rule("x0 + x1", 2, 1).unwrap();
    let deployment = Deployment::direct(snapshot.schema.clone(), model, 1_000_000_000).unwrap();
    let program = Operation::Drive(Box::new(Drive {
        fields: fields.clone(),
        deployment,
        ticks: 3,
    }));
    let result = execute_ok(&offer.next(vec![program.clone()]));
    assert_eq!(result.world.parts[&12].centre_m, [1., 1., 7.]);
    assert_eq!(result.world.parts[&12].revision, 2);
    assert_eq!(result.world.ledger, scene.ledger);
    let mut illicit = fields;
    illicit[0].write = Some([0., 10.]);
    assert!(scene.feature(&illicit).is_err());
    scene.grant_epoch += 1;
    assert!(feature.review(&scene).is_err());
    assert!(execute(Request::new(scene, vec![program]), || false).is_err());
}

#[test]
fn automatic_landmarks_require_two_distinctly_textured_frames() {
    let mut image = Luma {
        size: [160, 120],
        pixels: vec![0; 160 * 120],
    };
    let pair = |image: Luma| Photos {
        pair: [image.clone(), image],
        baseline_m: 0.3,
        focal_px: 145.,
        principal_px: [80., 60.],
        voxel_m: 0.05,
        sigma_m: 0.005,
        centre_m: [0.; 3],
        axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
    };
    assert!(pair(image.clone()).matches(&|| false).is_err());
    let mut seed = 7u32;
    for p in &mut image.pixels {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        *p = (seed >> 24) as u8;
    }
    let mut input = pair(image);
    assert!(input.matches(&|| true).is_err());
    for row in input.pair[1].pixels.chunks_exact_mut(160) {
        row.copy_within(10.., 0);
        row[150..].fill(0);
    }
    let matches = input.matches(&|| false).unwrap();
    assert!(
        matches
            .iter()
            .filter(|(a, b)| a[0] - b[0] == 10. && a[1] == b[1])
            .count()
            >= 12
    );
}

#[test]
fn captured_occurrence_moves_in_native_coordinates_and_undo_preserves_the_slot() {
    use crate::geist::site::survey::to_site;
    use lince_scene::doc::Occurrence;
    let path = tempfile::tempdir().unwrap();
    let model = tempfile::tempdir().unwrap();
    let mut store = ModelStore::create_dir(model.path(), Document::new()).unwrap();
    let mut branch = Branch::open_model(path.path(), &store).unwrap();
    let first = Request::example();
    let owner = [9; 32];
    execute_ok(&first)
        .review_model(&first, &branch, &store, None, owner, [8; 32])
        .unwrap()
        .keep(&mut branch, &mut store, |_, _| Ok(()))
        .unwrap();
    let before = store.document().clone();
    let key = Occurrence::top(*before.placements.keys().next().unwrap());
    let native = before.resolve(&key).unwrap().pose.metres();
    let mut world = World::empty("selected frame", "east north up metres", 4);
    let mut p = Part::proxy(5, "fixture", to_site(native, [0.; 3]), [1.; 3]);
    p.origin = Origin::Document {
        revision: store.revision().0,
        occurrence: [4; 32],
    };
    world.parts.insert(5, p.clone());
    let selection = Selection {
        seen: store.seen(),
        world: world.clone(),
        occurrences: BTreeMap::from([(5, key.clone())]),
    };
    let revise = Geometry::revise(&p, |part| part.centre_m = [2., 3., 7.]).unwrap();
    let input = Request::new(world, vec![Operation::Edit(revise)]);
    let reply = execute_ok(&input);
    let second = tempfile::tempdir().unwrap();
    let mut branch = Branch::open_model(second.path(), &store).unwrap();
    assert!(
        reply
            .review_model(&input, &branch, &store, None, owner, [7; 32])
            .is_err()
    );
    let review = reply
        .review_selection(&input, &branch, &store, &selection, None, owner, [7; 32])
        .unwrap();
    let head = review
        .keep(&mut branch, &mut store, |_, ops| {
            assert!(matches!(ops, [lince_scene::doc::DocOp::Move { .. }]));
            Ok(())
        })
        .unwrap();
    let actual = store.document().resolve(&key).unwrap().pose.metres();
    assert!(
        actual
            .iter()
            .zip([2., 7., -3.])
            .all(|(v, w)| (v - w).abs() < 1e-9)
    );
    let undo = NativeReview::undo(&branch, &store, head, owner, [6; 32]).unwrap();
    undo.keep(&mut branch, &mut store, |_, _| Ok(())).unwrap();
    assert_eq!(store.document(), &before);
    assert!(
        reply
            .review_selection(&input, &branch, &store, &selection, None, owner, [5; 32])
            .is_err()
    );
}

#[test]
fn promoted_stock_requires_an_independent_weighing() {
    let input = Request::new(
        World::empty("survey", "metres", 1),
        vec![observation(10, &[[1., 1., 1.], [1.05, 1., 1.]])],
    );
    let observed = execute_ok(&input);
    let layer = &observed.world.observations["custom feed"];
    let subject = *layer.tracks.keys().next().unwrap();
    let promotion = Operation::Promote(Promotion {
        camera: "custom feed".into(),
        subject,
        part: 7,
        capture: layer.pin.digest,
    });
    let inventory = |evidence| {
        Operation::SurveyInventory(Box::new(Inventory {
            branch: 1,
            geometry: 2,
            materials: BTreeMap::new(),
            loose: vec![],
            locations: BTreeMap::from([(
                1,
                Location {
                    name: "depot".into(),
                    east_north_mm: [1000, 1000],
                    capacity_g: 2_000,
                    custodian: 1,
                },
            )]),
            items: vec![MeasuredItem {
                part: 7,
                revision: 1,
                capture: layer.pin.digest,
                evidence,
                lot: Lot::single(23, "weighed part", 1, Component::Stone, 1000),
            }],
        }))
    };
    let invalid = observed.next(vec![promotion.clone(), inventory([0; 32])]);
    assert!(execute(invalid, || false).is_err());
    let world = execute_ok(&observed.next(vec![promotion, inventory([8; 32])])).world;
    assert_eq!(world.trace_mass(23).unwrap()[0].subject, subject);
    assert!(world.parts[&7].inertia(&world).unwrap().is_some());
    survey_cut_and_remeasurement(world);
}

fn survey_cut_and_remeasurement(world: World) {
    use crate::geist::site::stock::{Boundary, Portion, Product as Output};
    let cut = |transaction, lot| Change {
        transaction,
        holder: 1,
        geometry: 2,
        until_s: 50,
        inputs: vec![Portion {
            lot,
            component: Component::Stone,
            grams: 1000,
        }],
        outputs: vec![Output::split(
            lot,
            Lot::single(lot + 1, "loose stone", 1, Component::Stone, 1000),
        )],
        boundary: Boundary::Internal,
    };
    let reserve = Operation::Reserve {
        expected: 0,
        at_s: 1,
        change: cut(1, 23),
    };
    let bench = Operation::Edit(Geometry::place(Part::proxy(
        9,
        "workbench",
        [3.; 3],
        [1.; 3],
    )));
    let held = execute_ok(&Request::new(world, vec![reserve, bench]));
    assert!(held.world.reservations.contains_key(&1));
    let detach = Geometry::revise(&held.world.parts[&7], |p| p.origin = Origin::Authored).unwrap();
    assert!(execute(held.next(vec![Operation::Edit(detach)]), || false).is_err());
    let post = Operation::Post {
        expected: None,
        at_s: 2,
        change: cut(1, 23),
        edit: Geometry {
            remove: BTreeMap::from([(7, 2)]),
            put: vec![],
        },
    };

    // Identical point data but a new calibration must retire its pending
    // cut. Unrelated geometry survives and the private stock is available.
    let mut recapture = observation(20, &[[1., 1., 1.], [1.05, 1., 1.]]);
    let Operation::Observe(image) = &mut recapture else {
        unreachable!()
    };
    image.pin.calibration += 1;
    let refreshed = execute_ok(&held.next(vec![recapture]));
    assert!(refreshed.world.reservations.is_empty());
    assert_eq!(refreshed.world.parts[&9].name, "workbench");
    let ledger = refreshed.world.ledger.as_ref().unwrap();
    assert_eq!(ledger.available(23, Component::Stone), 1000);
    assert!(execute(refreshed.next(vec![post.clone()]), || false).is_err());

    let loose = execute_ok(&held.next(vec![post]));
    let mut duplicate = held.world.parts[&7].clone();
    duplicate.id = 10;
    duplicate.revision = 1;
    duplicate.stock = None;
    let forged = Operation::Edit(Geometry::place(duplicate));
    assert!(execute(loose.next(vec![forged]), || false).is_err());
    let ledger = loose.world.ledger.as_ref().unwrap();
    assert_eq!(ledger.origins(24), [23]);
    let next = execute_ok(&loose.next(vec![Operation::Reserve {
        expected: ledger.revision(),
        at_s: 3,
        change: cut(2, 24),
    }]));
    let issue = Operation::Post {
        expected: None,
        at_s: 4,
        change: cut(2, 24),
        edit: Geometry::default(),
    };
    let mut stale = next.next(vec![issue.clone()]);
    stale.world.measured.get_mut(&23).unwrap().item.evidence = [9; 32];
    assert!(execute(stale, || false).is_err());
    let kept = execute_ok(&next.next(vec![issue, Operation::Audit]));
    assert_eq!(kept.world.trace_mass(25).unwrap()[0].item.evidence, [8; 32]);
    assert_eq!(kept.world.ledger.as_ref().unwrap().destinations(23), [25]);
}
