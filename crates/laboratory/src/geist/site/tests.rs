use super::*;
use context::{Dependencies, Host, Question, Relation, region};
use earth::{Densities, Volumes, balance, integrate, refine};
use lince_journal::model::{
    Desk, ModelStore,
    context::display_corner,
    delegation::Operation,
    observation::fixture as camera_fixture,
    query::{
        Bounds,
        fixture::{self, HOST, REGION, VISITOR},
    },
};
use lince_scene::doc::{Coordinate, Occurrence, apply_all};
use lince_world::splat::SplatFrame;
use std::collections::{BTreeMap, BTreeSet};
use stock::{Boundary, Change, Component, Location, Lot, Portion, Product, allocate};
use survey::{
    Capture, Landmark, Override, Registration, Scenario, Windows, reconstruct, to_room, to_site,
};

#[test]
fn exact_signed_height_and_density_change() {
    let square = [[0., 0.], [1., 1.]];
    let a = [0., 0., -1.];
    let b = [1., 0., 1.];
    let c = [1., 1., 1.];
    let d = [0., 1., -1.];
    let answer = integrate(&[[a, b, c], [a, c, d]], square).unwrap();
    assert!((answer.cut_m3 - 0.25).abs() < 1e-12);
    assert!((answer.fill_m3 - 0.25).abs() < 1e-12);
    let half = integrate(&[[a, b, c], [a, c, d]], [[0., 0.], [0.5, 1.]]).unwrap();
    assert!(half.cut_m3.abs() < 1e-12);
    assert!((half.fill_m3 - 0.25).abs() < 1e-12);
    let v = refine(square, 1e-9, 5, |x, _| 2. * x - 1.).unwrap();
    assert_eq!(v.cells, 5);
    assert!(v.converged);
    assert!(
        !refine(square, 1e-9, 1, |x, _| 2. * x - 1.)
            .unwrap()
            .converged
    );
    let terrain = Volumes {
        cut_m3: 12.,
        fill_m3: 8.,
    };
    let balance_sheet = balance(terrain, Densities::default(), 4.).unwrap();
    assert_eq!(balance_sheet.bank_g, 19_200_000);
    assert_eq!(balance_sheet.fill_g, 14_400_000);
    assert_eq!(balance_sheet.pile_g, 4_800_000);
    assert_eq!(balance_sheet.pile_m3, 4.);
    assert_eq!(balance_sheet.all_loose_m3, 16.);
    assert!(balance(terrain, Densities::default(), 3.99).is_err());
}

fn place(name: &str, capacity_g: u64) -> Location {
    Location {
        name: name.into(),
        east_north_mm: [0, 0],
        capacity_g,
        custodian: 1,
    }
}

fn mineral() -> (Ledger, Change) {
    let bank = Lot::single(1, "Cut", 1, Component::Mineral, 19_200_000);
    let ledger = Ledger::new(
        1,
        1,
        BTreeMap::from([
            (1, place("Bank", 20_000_000)),
            (2, place("Fill", 15_000_000)),
            (3, place("Pile", 4_800_000)),
        ]),
        vec![bank],
    )
    .unwrap();
    let change = Change {
        transaction: 1,
        holder: 1,
        geometry: 1,
        until_s: 20,
        inputs: vec![Portion {
            lot: 1,
            component: Component::Mineral,
            grams: 19_200_000,
        }],
        outputs: vec![
            Product::split(1, Lot::single(2, "Fill", 2, Component::Mineral, 14_400_000)),
            Product::split(1, Lot::single(3, "Pile", 3, Component::Mineral, 4_800_000)),
        ],
        boundary: Boundary::Internal,
    };
    (ledger, change)
}

#[test]
fn reservations_are_private_and_exactly_once() {
    let (mut ledger, c) = mineral();
    ledger.reserve(0, 2, c.clone()).unwrap();
    assert_eq!(ledger.available(1, Component::Mineral), 0);
    assert_eq!(
        ledger.lot(1).unwrap().grams[&Component::Mineral],
        19_200_000
    );
    let mut branch = ledger.fork(2).unwrap();
    assert_eq!(branch.available(1, Component::Mineral), 19_200_000);
    assert!(branch.pending().next().is_none());
    let mut race = c.clone();
    race.transaction = 2;
    assert!(ledger.reserve(1, 3, race.clone()).is_err());
    branch.reserve(0, 3, race).unwrap();
    branch.abandon(2, 1).unwrap();
    branch.abandon(2, 1).unwrap();
    assert!(ledger.commit(&c, 2, 5).is_err());
    assert!(ledger.commit(&c, 1, 20).is_err());
    let receipt = ledger.commit(&c, 1, 5).unwrap();
    assert_eq!(receipt, ledger.commit(&c, 1, 21).unwrap());
    assert_eq!(ledger.destinations(1), [2, 3]);
    assert_eq!(ledger.origins(3), [1]);
    assert!(ledger.lot(1).is_none());
    assert!(branch.lot(1).is_some());
    ledger.audit().unwrap();
    let bytes = serde_json::to_vec(&ledger).unwrap();
    let restored: Ledger = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(ledger, restored);
    restored.audit().unwrap();
}

#[test]
fn reject_missing_mass_reused_identity_missing_destination_and_overfill() {
    let (mut ledger, c) = mineral();
    let mut wrong = c.clone();
    *wrong.outputs[1]
        .lot
        .grams
        .get_mut(&Component::Mineral)
        .unwrap() -= 1000;
    assert!(ledger.reserve(0, 1, wrong).is_err());
    let mut wrong = c.clone();
    wrong.outputs[1].lot.at = 0;
    assert!(ledger.reserve(0, 1, wrong).is_err());
    let mut wrong = c.clone();
    wrong.outputs[1].lot.id = 1;
    assert!(ledger.reserve(0, 1, wrong).is_err());
    let mut wrong = c.clone();
    wrong.outputs[0].lot.at = 3;
    assert!(ledger.reserve(0, 1, wrong).is_err());
    ledger.reserve(0, 1, c.clone()).unwrap();
    let mut altered = c;
    altered.holder = 2;
    assert!(ledger.reserve(1, 1, altered).is_err());
    ledger.expire(20).unwrap();
    assert_eq!(ledger.available(1, Component::Mineral), 19_200_000);
}

#[test]
fn drying_must_conserve_water_and_wood_independently() {
    let mut beam = Lot::single(1, "Green beam", 1, Component::DryWood, 80_000);
    beam.grams.insert(Component::Water, 20_000);
    let mut ledger = Ledger::new(
        1,
        1,
        BTreeMap::from([
            (1, place("Yard", 100_000)),
            (2, place("Atmosphere", 20_000)),
        ]),
        vec![beam.clone()],
    )
    .unwrap();
    let inputs = Product::split(1, beam.clone()).from;
    beam.id = 2;
    beam.grams.insert(Component::Water, 8_000);
    let change = Change {
        transaction: 5,
        holder: 1,
        geometry: 1,
        until_s: 100,
        inputs,
        outputs: vec![
            Product::split(1, beam),
            Product::split(1, Lot::single(3, "Vapour", 2, Component::Water, 12_000)),
        ],
        boundary: Boundary::Internal,
    };
    let mut wrong = change.clone();
    let mix = &mut wrong.outputs[0].lot.grams;
    mix.insert(Component::Water, 9000);
    mix.insert(Component::DryWood, 79_000);
    assert!(ledger.reserve(0, 0, wrong).is_err());
    ledger.reserve(0, 0, change.clone()).unwrap();
    ledger.commit(&change, 1, 10).unwrap();
    ledger.audit().unwrap();
    let allocation = allocate(5, &[(3, 1), (2, 1), (1, 1)]).unwrap();
    assert_eq!(allocation, BTreeMap::from([(1, 2), (2, 2), (3, 1)]));
}

#[test]
fn independent_registration_and_known_camera_axes() {
    let landmark = |local: [f64; 3]| {
        let [x, y, z] = local;
        Landmark {
            local,
            target_m: [10. - 2. * y, 20. + 2. * x, 3. + 2. * z],
            sigma_m: 0.01,
        }
    };
    let mut registration = Registration {
        frame: "survey".into(),
        vertical_datum: "bench".into(),
        revision: 10,
        controls: [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]
            .map(landmark)
            .to_vec(),
        checks: [[1., 1., 1.], [-1., 2., 0.]].map(landmark).to_vec(),
    };
    let (_, accuracy) = registration.fit().unwrap();
    assert!(accuracy.worst_m < 1e-8);
    assert!((accuracy.scale - 2.).abs() < 1e-8);
    assert_eq!(accuracy.within_3sigma, 2);
    registration.controls = [[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]]
        .map(landmark)
        .to_vec();
    assert!(registration.fit().is_err());
    let origin = [10., 20., 3.];
    let room = [2., 1., -4.];
    assert_eq!(to_site(room, origin), [12., 24., 4.]);
    assert_eq!(to_room(to_site(room, origin), origin), room);
}

#[test]
fn repeat_views_occlusion_and_recalibration_do_not_mint_stock() {
    let mut study = Study::default();
    let mut views = synthetic_views();
    let mut repeat = views[0].clone();
    repeat.id = 9;
    views.push(repeat);
    let answer = reconstruct(&study.registration, &views).unwrap();
    assert!(answer.review.is_empty());
    assert_eq!(answer.subjects.len(), 12);
    assert_eq!(answer.subjects[2].height_m, None);
    for view in &mut views {
        view.detections[3].visible = false;
    }
    assert!(study.observe(&views, &BTreeSet::new()).is_err());
    let mut later = study.capture.clone();
    later.exposure_ns = [1_300_000_000, 1_300_010_000];
    later.received_ns = 1_300_020_000;
    later.digest = survey::fingerprint_views(&views).unwrap();
    study
        .refresh(later, study.now_ns, &views, &BTreeSet::new())
        .unwrap();
    assert_eq!(study.trees.len(), 12);
    assert!(study.trees[3].present);
    assert_eq!(study.trees[3].length_mm, None);

    let mut camera = camera_fixture::camera();
    let generation = camera
        .recalibrate(Some(camera_fixture::calibration()))
        .unwrap();
    let mut windows = Windows::new(&camera, 1, 1_000_000_000);
    let frames = camera_fixture::window();
    let pin = Capture {
        digest: Windows::fingerprint(&frames),
        camera: camera.id.to_string(),
        domain: frames[0].domain.to_string(),
        exposure_ns: [0, 150_000_000],
        offset_ns: 0,
        sync_error_ns: 0,
        received_ns: 200_000_000,
        calibration: generation,
        grant: 1,
        coverage_mm: [[0, 0], [4000, 5000]],
    };
    windows
        .offer(pin.clone(), frames.clone(), 250_000_000)
        .unwrap();
    assert!(windows.offer(pin.clone(), frames, 250_000_000).is_err());
    let (active, _) = windows.take(300_000_000).unwrap();
    windows.reset(generation + 1, 1);
    assert!(!windows.complete(&active, 350_000_000));
    assert!(!pin.current(generation, 1, 1_000_000_001, 1_000_000_000));
    assert!(!pin.current(generation, 2, 200_000_000, 1_000_000_000));
}

#[test]
fn one_mask_controls_pick_contact_and_fallback_without_hiding_neighbours() {
    let capture = Study::default().capture;
    let mut branch = Scenario::new(&capture);
    let chair = Override {
        occurrence: 7,
        at_m: [1., 0., 0.],
        extent_m: [0.4, 0.4, 0.8],
        suppressed: BTreeSet::from([12, 13]),
        removed: false,
    };
    branch.replace(&capture, chair).unwrap();
    assert!(!branch.follows_capture(7));
    assert_eq!(branch.contacts().count(), 1);
    let mut frame = SplatFrame {
        cut: vec![0],
        order: vec![1, 2],
        n: 2,
        pred_fragments: 0.,
        per_tier: Default::default(),
        missing: vec![],
        camera: None,
        depth_ref: 0.,
    };
    assert!(
        branch
            .mask_frame(&capture, &mut frame, |_| Some(&[12, 19]))
            .is_err()
    );
    assert_eq!(frame.n, 2);
    let before = frame.clone();
    branch
        .mask_frame(&capture, &mut frame, |k| {
            if k == 1 { Some(&[12, 13]) } else { Some(&[19]) }
        })
        .unwrap();
    assert_eq!(frame.order, [2]);
    let bytes = serde_json::to_vec(&branch).unwrap();
    let mut reopened: Scenario = serde_json::from_slice(&bytes).unwrap();
    reopened.undo(7).unwrap();
    assert!(reopened.follows_capture(7));
    assert_eq!(reopened.contacts().count(), 0);
    let mut unmasked = before;
    assert_eq!(
        reopened
            .mask_frame(&capture, &mut unmasked, |_| Some(&[12]))
            .unwrap(),
        0
    );
}

fn question() -> Question<'static> {
    Question {
        task: [3; 32],
        objectives: "Keep the spring unobstructed",
        tools: b"Inspect",
        images: &[],
        cap: 2048,
        token_limit: 4096,
        reply_tokens: 256,
    }
}

#[test]
fn bounded_projections_have_no_hidden_rows_or_cached_access_after_revocation() {
    let f = fixture::b34();
    let mut server = fixture::server(&f, &f.doc);
    let selected = display_corner(&f);
    let mut host = Host::new(HOST);
    let mut guest = Host::new(VISITOR);
    let a = host
        .page(&server, &f.doc, &selected, question(), |b| Some(b.len()))
        .unwrap();
    let b = guest
        .page(&server, &f.doc, &selected, question(), |b| Some(b.len()))
        .unwrap();
    assert_eq!(a.total, 16);
    assert_eq!(b.total, 8);
    let before = region(&server, VISITOR, REGION, 2).unwrap();
    assert!(before.complete);
    let mut expanded = f.doc.clone();
    let ops = fixture::hidden(&expanded, 10_000).unwrap();
    apply_all(&mut expanded, &ops).unwrap();
    server.note(&expanded, &ops);
    let after = region(&server, VISITOR, REGION, 2).unwrap();
    assert_eq!(before.candidates, after.candidates);
    assert_eq!(before.read, after.read);
    assert!(b.current(&server, VISITOR, question().task));
    guest.lookup(&server, question().task, REGION, 2).unwrap();
    guest.lookup(&server, question().task, REGION, 2).unwrap();
    assert_eq!(guest.stats.cache_hits, 1);
    server.grant(&expanded, VISITOR, fixture::narrowed(&f, VISITOR).unwrap());
    assert!(!b.current(&server, VISITOR, question().task));
    assert!(!before.current(&server, VISITOR));
    let small = Question {
        token_limit: 255,
        ..question()
    };
    assert!(
        guest
            .page(&server, &expanded, &selected, small, |_| Some(1))
            .is_err()
    );
    assert!(
        guest
            .page(&server, &expanded, &selected, question(), |_| Some(
                usize::MAX
            ))
            .is_err()
    );
    server.revoke(VISITOR);
    assert!(guest.lookup(&server, question().task, REGION, 2).is_err());
}

#[test]
fn incomplete_absence_and_inaccessible_dependencies_are_unresolved() {
    let f = fixture::b34();
    let server = fixture::server(&f, &f.doc);
    let region = region(
        &server,
        HOST,
        Bounds {
            min: [-100.; 3],
            max: [100.; 3],
        },
        1,
    )
    .unwrap();
    assert!(!region.complete);
    assert_eq!(region.cells, 256);
    assert!(region.nearest(&server, [0.; 3]).is_err());
    let root = display_corner(&f).remove(0);
    let mut edges = Dependencies::start(&server, HOST, root, Relation::Upstream).unwrap();
    assert!(
        edges
            .advance(&server, |_, _, i| (i == 0).then_some(None))
            .unwrap()
    );
    assert!(edges.finish(&server).is_err());
}

#[test]
fn desk_accepts_only_the_current_scoped_page() {
    let f = fixture::b34();
    let mut server = fixture::server(&f, &f.doc);
    let mut desk = Desk::default();
    let tmp = tempfile::tempdir().unwrap();
    let mut store = ModelStore::create_dir(tmp.path(), f.doc.clone()).unwrap();
    let slot = *f.doc.placements.keys().next().unwrap();
    let selected = [Occurrence::top(slot)];
    let d = desk.delegate(&store, HOST, "Fiote", vec![slot], 3).unwrap();
    let mut host = Host::new(HOST);
    let p = host
        .queue(
            &mut desk,
            &store,
            &server,
            &d.id,
            &selected,
            question(),
            |b| Some(b.len()),
        )
        .unwrap();
    let move_it = Operation::Move {
        target: slot,
        to: [1.25, 2., 3.].map(Coordinate::binary),
    };
    host.answer(
        &mut desk,
        &mut store,
        &mut server,
        &p,
        question().task,
        &move_it,
    )
    .unwrap();
    assert!(!p.current(&server, HOST, question().task));
    let q = host
        .queue(
            &mut desk,
            &store,
            &server,
            &d.id,
            &selected,
            question(),
            |b| Some(b.len()),
        )
        .unwrap();
    server.revoke(HOST);
    assert!(
        host.answer(
            &mut desk,
            &mut store,
            &mut server,
            &q,
            question().task,
            &move_it
        )
        .is_err()
    );
    assert_eq!(desk.history().len(), 1);
}

#[test]
fn restarted_fiote_refreshes_only_its_selection_and_retires_the_old_answer() {
    use lince_journal::model::{
        Edit,
        context::Served,
        query::{Fields, Grant, Server, Source},
    };
    use lince_scene::doc::{DocOp, Pose, grid};

    let tmp = tempfile::tempdir().unwrap();
    let mut store = ModelStore::create_dir(tmp.path(), grid(10_000, 16)).unwrap();
    let mut server = Server::new(1.);
    let grant = Grant::new([Source::Local], Fields::ALL);
    server.grant(store.document(), HOST, grant.clone());
    let mut desk = Desk::default();
    let slot = *store.document().placements.keys().next().unwrap();
    let selected = [Occurrence::top(slot)];
    let d = desk.delegate(&store, HOST, "Fiote", vec![slot], 2).unwrap();
    let count = |bytes: &[u8]| Some(bytes.len());
    let old = Host::new(HOST)
        .queue(
            &mut desk,
            &store,
            &server,
            &d.id,
            &selected,
            question(),
            count,
        )
        .unwrap();
    let op = DocOp::Move {
        slot,
        from: store.document().placements[&slot].pose,
        to: Pose::at([1.125, 0., 2.].map(Coordinate::binary)),
    };
    store
        .accept(&Edit {
            request: "manual-correction".into(),
            actor: None,
            ops: vec![op.clone()],
        })
        .unwrap();
    server.note(store.document(), &[op]);
    assert!(!old.current(&server, HOST, question().task));

    let mut fresh = Host::new(HOST);
    assert!(
        Host::new(VISITOR)
            .restart(
                &mut desk,
                &store,
                &server,
                &old,
                &selected,
                question(),
                count
            )
            .is_err()
    );
    assert!(
        fresh
            .restart(&mut desk, &store, &server, &old, &[], question(), count)
            .is_err()
    );
    assert_eq!(desk.pending().len(), 1);
    let current = fresh
        .restart(
            &mut desk,
            &store,
            &server,
            &old,
            &selected,
            question(),
            count,
        )
        .unwrap();
    assert_eq!(current.total, 1);
    assert!(current.encoded.len() <= question().cap);
    assert_ne!(current.revision, old.revision);
    assert!(current.current(&server, HOST, question().task));
    let [pending] = desk.pending() else {
        panic!("one fresh request required")
    };
    let Some(Served::Whole(page)) = &pending.context else {
        panic!("fresh aliases required")
    };
    assert!(page.identities.iter().any(|(_, key)| key == &selected[0]));
    assert_eq!(pending.offer.targets.len(), 1);
    let action = Operation::Move {
        target: slot,
        to: [4., 1., 3.].map(Coordinate::binary),
    };
    assert!(
        fresh
            .answer(
                &mut desk,
                &mut store,
                &mut server,
                &old,
                question().task,
                &action
            )
            .is_err()
    );
    fresh
        .answer(
            &mut desk,
            &mut store,
            &mut server,
            &current,
            question().task,
            &action,
        )
        .unwrap();
    assert_eq!(desk.delegation(&d.id).unwrap().left(), 1);
    let waiting = fresh
        .queue(
            &mut desk,
            &store,
            &server,
            &d.id,
            &selected,
            question(),
            count,
        )
        .unwrap();
    server.grant(store.document(), HOST, grant);
    assert!(
        fresh
            .restart(
                &mut desk,
                &store,
                &server,
                &waiting,
                &selected,
                question(),
                count
            )
            .is_err()
    );
    assert!(desk.pending().is_empty());
    assert_eq!(desk.history().len(), 1);
}

#[test]
fn full_grove_is_replayable_and_independent_alternatives_share_no_stock() {
    let study = Study::default();
    assert_eq!(study.trees.len(), 12);
    assert_eq!(study.trees.iter().filter(|t| t.protected).count(), 2);
    assert_eq!(study.trees[3].length_mm, Some(4500));
    let report = homestead(&study).unwrap();
    assert!(report.alternatives.len() >= 2, "{:?}", report.rejected);
    assert!(!report.frontier.is_empty());
    let plan = &report.alternatives[0];
    let member = &plan.members[0];
    assert_eq!(
        (member.tree, member.length_mm, member.offcut_mm),
        (4, 4200, 192)
    );
    assert_eq!((member.kerf_g, member.trim_g), (40, 500));
    assert_eq!(
        plan.ledger.lot(member.lot).unwrap().grams[&Component::DryWood],
        21_000
    );
    assert_eq!(plan.ledger.origins(member.lot), [4]);
    assert!(plan.ledger.destinations(4).contains(&member.lot));
    assert!(plan.affected_by(4).contains(&"Ridge".to_owned()));
    assert_eq!(plan.earth.bank_g, 19_200_000);
    assert_eq!(plan.earth.fill_g, 14_400_000);
    assert_eq!(plan.earth.pile_g, 4_800_000);
    assert_eq!(plan.through(plan.duration_s).count(), plan.steps.len());
    assert_eq!(plan.ledgers_checked, plan.ledger.postings().len());
    assert!(plan.ledger.pending().next().is_none());
    assert_eq!(plan.panels.len(), 9);
    let bytes = report.prepare(&study, 0).unwrap();
    let (_, reopened) = Report::reopen(&bytes).unwrap();
    assert_eq!(plan.ledger, reopened.ledger);
    let mut changed = study.clone();
    changed.trees[3].present = false;
    assert!(report.prepare(&changed, 0).is_err());
    let unavailable = homestead(&changed).unwrap();
    assert!(unavailable.alternatives.is_empty());
    assert!(
        unavailable
            .rejected
            .iter()
            .any(|r| r.reason.contains("continuous"))
    );
    changed.trees[3].present = true;
    assert_eq!(report.prepare(&changed, 0).unwrap(), bytes);
}

#[test]
fn site_failures_identify_the_limiting_resource_and_do_not_certify_partial_search() {
    assert_eq!(remainder_mm(4308, &[4200], 4, 2, 100), Some(0));
    assert_eq!(remainder_mm(2500, &[4200], 4, 2, 100), None);
    assert_eq!(remainder_mm(4500, &[4200], u64::MAX, 2, 100), None);
    let mut s = Study::default();
    s.trees[3].protected = true;
    let rejected = homestead(&s).unwrap();
    assert!(
        rejected
            .rejected
            .iter()
            .any(|r| r.reason.contains("protected"))
    );
    s.trees[3].protected = false;
    s.brief.stockpile_m3 = 0.5;
    let rejected = homestead(&s).unwrap();
    assert!(rejected.alternatives.is_empty());
    assert!(
        rejected
            .rejected
            .iter()
            .any(|r| r.reason.contains("stockpile"))
    );
    s.brief.stockpile_m3 = 8.;
    s.brief.max_nodes = 1;
    assert!(
        homestead(&s)
            .unwrap()
            .rejected
            .iter()
            .any(|r| !r.exhaustive)
    );
    s.calibration += 1;
    assert!(homestead(&s).is_err());
    let mut s = Study {
        mode: Mode::Sequential,
        ..Study::default()
    };
    let report = homestead(&s).unwrap();
    assert!(report.alternatives[0].haul_kg_m > 0.);
    s.brief.carry_g = 5000;
    assert!(homestead(&s).unwrap().alternatives.is_empty());
    s.mode = Mode::Supernatural;
    let plan = &homestead(&s).unwrap().alternatives[0];
    plan.ledger.audit().unwrap();
    assert_eq!(plan.haul_kg_m, 0.);
}

/// Timings are deliberately emitted separately from replay data. The local byte
/// tokenizer is one byte per token. A provider must meter its final wire encoding.
#[test]
#[ignore = "opt-in regional profile including the million-placement case"]
fn measure_context_cold_warm_and_one_visible_delta() {
    use lince_journal::model::query::{Fields, Grant, Server, Source};
    use lince_scene::doc::{DocOp, Pose, grid};
    use std::time::Instant;

    for count in [10_000, 100_000, 1_000_000] {
        let mut doc = grid(count, 16);
        let mut server = Server::new(1.);
        let t = Instant::now();
        server.grant(&doc, HOST, Grant::new([Source::Local], Fields::ALL));
        let index = t.elapsed();
        let mut host = Host::new(HOST);
        let q = Question {
            cap: 32_768,
            token_limit: 33_024,
            ..question()
        };
        let bounds = Bounds {
            min: [0., 0., 0.],
            max: [3.5, 0., 3.5],
        };
        let t = Instant::now();
        let area = host.lookup(&server, q.task, bounds, 1).unwrap();
        assert!(area.complete);
        let selected: Vec<_> = area
            .read
            .members
            .iter()
            .map(|(key, _)| key.clone())
            .collect();
        let (cells, candidates) = (area.cells, area.candidates);
        assert_eq!(selected.len(), 64);
        assert!(cells <= 256 && candidates <= 4096);
        let cold = t.elapsed();
        let t = Instant::now();
        let original = host
            .page(&server, &doc, &selected, q, |b| Some(b.len()))
            .unwrap();
        assert_eq!(original.smallest_axis_gap_m, Some(0.5));
        let encode = t.elapsed();
        let mut warm = Vec::new();
        for _ in 0..100 {
            let t = Instant::now();
            let page = host.lookup(&server, q.task, bounds, 1).unwrap();
            assert_eq!(page.read.members.len(), 64);
            // A fresh conversation must receive all identities. Do not time a
            // zero-change delta and call it a first-page latency.
            let mut fresh = Host::new(HOST);
            let first = fresh
                .page(&server, &doc, &selected, q, |b| Some(b.len()))
                .unwrap();
            warm.push(t.elapsed().as_nanos());
            assert_eq!(first.encoded, original.encoded);
        }
        let ordered = warm.clone();
        warm.sort_unstable();
        assert_eq!(host.stats.cache_hits, 100);
        let slot = selected[0].placement;
        let op = DocOp::Move {
            slot,
            from: doc.placements[&slot].pose,
            to: Pose::at([0.125, 0., 0.125].map(Coordinate::binary)),
        };
        let t = Instant::now();
        apply_all(&mut doc, std::slice::from_ref(&op)).unwrap();
        server.note(&doc, &[op]);
        let update = t.elapsed();
        assert!(!original.current(&server, HOST, q.task));
        let t = Instant::now();
        host.lookup(&server, q.task, bounds, 1).unwrap();
        let delta = host
            .page(&server, &doc, &selected, q, |b| Some(b.len()))
            .unwrap();
        let changed = t.elapsed();
        assert!(delta.encoded.len() < original.encoded.len());
        assert!(original.encoded.len() <= 32_768 && delta.tokens <= 32_768);
        assert_eq!(host.stats.cache_hits, 100);
        assert_eq!(original.tokens, original.encoded.len());
        assert!(original.tokens + q.reply_tokens <= q.token_limit);
        println!(
            "GEIST_HOST {}",
            serde_json::json!({
                "scope":"context","samples_ns":ordered,
                "reply_tokens":q.reply_tokens,"token_limit":q.token_limit,
                "placements":count, "build_ns":index.as_nanos(), "cold_ns":cold.as_nanos(),
                "warm_p50_ns":warm[49], "warm_p95_ns":warm[94], "warm_p99_ns":warm[98],
                "warm_worst_ns":warm[99], "warm_target_met":warm[94]<=50_000_000,
                "encode_ns":encode.as_nanos(), "edit_ns":update.as_nanos(), "changed_ns":changed.as_nanos(),
                "cells":cells, "candidates":candidates, "hits":host.stats.cache_hits,
                "first_bytes":original.encoded.len(), "delta_bytes":delta.encoded.len(),
                "first_tokens":original.tokens, "delta_tokens":delta.tokens,
                "smallest_delivered_axis_gap_m":original.smallest_axis_gap_m,
                "omitted":original.omitted
            })
        );
    }
}

#[test]
fn rain_is_checked_beyond_the_edited_pad() {
    let mut s = Study::default();
    for [x, y] in s.sites.clone() {
        s.elevations_m[(y + 1) * s.size[0] + x + 5] -= 2.;
    }
    let report = homestead(&s).unwrap();
    assert!(report.alternatives.is_empty());
    assert!(
        report
            .rejected
            .iter()
            .any(|r| r.reason.contains("drainage"))
    );
}

#[test]
fn a_dense_region_continues_with_no_duplicate_authorized_row() {
    let f = fixture::b34();
    let mut server = fixture::server(&f, &f.doc);
    let mut doc = f.doc.clone();
    let mut ops = fixture::hidden(&doc, 5000).unwrap();
    for op in &mut ops {
        if let lince_scene::doc::DocOp::Place { placement, .. } = op {
            placement.pose =
                lince_scene::doc::Pose::at([0.125, 1.75, 0.125].map(Coordinate::binary));
        }
    }
    apply_all(&mut doc, &ops).unwrap();
    server.note(&doc, &ops);
    let bounds = Bounds::around([0.125, 1.75, 0.125]);
    let mut read = region(&server, HOST, bounds, 1).unwrap();
    assert!(!read.complete);
    assert_eq!(read.candidates, 4096);
    read.resume(&server, 1).unwrap();
    assert!(read.complete);
    assert_eq!(read.read.members.len(), 5000);
    assert!(read.read.members.windows(2).all(|w| w[0].0 < w[1].0));
}

#[test]
fn moving_a_frame_updates_its_descendants_and_the_empty_region_stamp() {
    use lince_journal::model::query::{Fields, Grant, Server, Source};
    use lince_scene::doc::{DocOp, Pose};
    let (mut doc, ids) = camera_fixture::observed_room();
    let mut server = Server::new(1.);
    server.grant(&doc, HOST, Grant::new([Source::Local], Fields::ALL));
    let bounds = Bounds {
        min: [5.7, -0.1, 1.7],
        max: [5.9, 0.1, 1.8],
    };
    let empty = region(&server, HOST, bounds, 1).unwrap();
    assert!(empty.complete && empty.read.members.is_empty());
    let op = DocOp::Move {
        slot: ids.room,
        from: doc.placements[&ids.room].pose,
        to: Pose::at([5., 0., 0.].map(Coordinate::binary)),
    };
    apply_all(&mut doc, std::slice::from_ref(&op)).unwrap();
    server.note(&doc, &[op]);
    assert!(!empty.current(&server, HOST));
    let populated = region(&server, HOST, bounds, 1).unwrap();
    assert_eq!(populated.read.members[0].0, Occurrence::top(ids.table));
}

#[test]
fn compromised_indexes_and_rewritten_provenance_fail_even_when_mass_closes() {
    let (mut ledger, change) = mineral();
    ledger.reserve(0, 1, change.clone()).unwrap();
    assert!(ledger.commit(&change, 1, 0).is_err());
    ledger.commit(&change, 1, 6).unwrap();
    assert!(ledger.stock_at(5).unwrap().contains_key(&1));
    let after = ledger.stock_at(6).unwrap();
    assert!(!after.contains_key(&1));
    assert_eq!(after[&2].grams[&Component::Mineral], 14_400_000);
    let saved = serde_json::to_value(&ledger).unwrap();
    for path in [
        "/book/parents/2/0",
        "/book/postings/0/change/outputs/1/from/0/lot",
        "/book/transactions/1",
        "/book/lots/3/at",
        "/book/postings/0/branch",
    ] {
        let mut changed = saved.clone();
        *changed.pointer_mut(path).unwrap() = serde_json::json!(77);
        assert!(serde_json::from_value::<Ledger>(changed).is_err(), "{path}");
    }
}

#[test]
fn imports_never_relocate_an_existing_identity_or_cross_a_fork_grant() {
    let (mut ledger, _) = mineral();
    ledger.authorize(true, false, None).unwrap();
    let mut moved = ledger.lot(1).unwrap().clone();
    moved.at = 2;
    let mut shipment = Change {
        transaction: 3,
        holder: 1,
        geometry: 1,
        until_s: 20,
        inputs: Vec::new(),
        outputs: vec![Product {
            lot: moved,
            from: Vec::new(),
        }],
        boundary: Boundary::Import { shipment: 10 },
    };
    assert!(ledger.reserve(0, 0, shipment.clone()).is_err());
    shipment.outputs[0].lot = Lot::single(8, "Imported kit", 2, Component::Metal, 300);
    ledger.reserve(0, 1, shipment.clone()).unwrap();
    ledger.commit(&shipment, 1, 5).unwrap();
    let mut branch = ledger.fork(7).unwrap();
    assert!(branch.commit(&shipment, 1, 6).is_err());
    shipment.transaction += 1;
    shipment.outputs[0].lot.id += 1;
    assert!(branch.reserve(0, 6, shipment).is_err());
    branch.audit().unwrap();
    let bytes = serde_json::to_vec(&branch).unwrap();
    assert_eq!(branch, serde_json::from_slice::<Ledger>(&bytes).unwrap());
}

#[test]
fn fictional_changes_need_the_named_permit_and_close_their_boundary() {
    let (mut ledger, _) = mineral();
    ledger.authorize(false, false, Some(81)).unwrap();
    let mut gain = Change {
        transaction: 5,
        holder: 1,
        geometry: 1,
        until_s: 50,
        inputs: vec![],
        outputs: vec![Product {
            lot: Lot::single(12, "Fictional stone", 2, Component::Stone, 2_000),
            from: vec![],
        }],
        boundary: Boundary::Create { permit: 9 },
    };
    assert!(ledger.reserve(0, 0, gain.clone()).is_err());
    gain.boundary = Boundary::Create { permit: 81 };
    ledger.reserve(0, 1, gain.clone()).unwrap();
    ledger.commit(&gain, 1, 3).unwrap();
    let loss = Change {
        transaction: 6,
        holder: 1,
        geometry: 1,
        until_s: 50,
        inputs: vec![Portion {
            lot: 12,
            component: Component::Stone,
            grams: 500,
        }],
        outputs: vec![],
        boundary: Boundary::Remove { permit: 81 },
    };
    ledger.reserve(ledger.revision(), 4, loss.clone()).unwrap();
    ledger.commit(&loss, 1, 5).unwrap();
    assert_eq!(ledger.drawn_g().unwrap(), 2000);
    assert_eq!(ledger.available(12, Component::Stone), 1500);
    ledger.audit().unwrap();
}

#[test]
fn uncertainty_limits_usable_stock_and_identifies_unaffected_work() {
    let mut s = Study::default();
    let report = homestead(&s).unwrap();
    let plan = &report.alternatives[0];
    let impact = plan.impact(4);
    let ridge = plan.members[0].lot;
    assert!(impact.invalid_steps.contains(&1));
    assert!(impact.derived_lots.contains(&ridge));
    assert!(impact.independent_steps.contains(&4));
    assert!(plan.ledger.lot(ridge).unwrap().uncertainty_g > 0);
    assert!(
        plan.panels
            .iter()
            .all(|p| plan.ledger.lot(p.lot).unwrap().uncertainty_g > 0)
    );
    let soil = plan.soil.unwrap();
    assert!(soil.pile_m3[0] < 4. && soil.pile_m3[1] > 4.);
    s.trees[3].length_mm = Some(4308);
    assert!(homestead(&s).unwrap().alternatives.is_empty());
    let density = Densities::default();
    let diffs = [2., 2., 2., 2., 2., 2., -2., -2., -2., -2.];
    let errors = s.soil_errors.unwrap();
    assert!(earth::envelope(diffs, density, errors, 4.).is_err());
    let exact = earth::ErrorBounds {
        elevation_m: 0.,
        density_kg_m3: Densities {
            bank_kg_m3: 0.,
            compacted_kg_m3: 0.,
            loose_kg_m3: 0.,
        },
    };
    assert_eq!(
        earth::envelope(diffs, density, exact, 4.).unwrap().pile_m3,
        [4., 4.]
    );
}

#[test]
fn refreshed_capture_checks_time_source_and_material_before_reuse() {
    let mut study = Study::default();
    let prior = study.capture.clone();
    let mut views = synthetic_views();
    let mut next = prior.clone();
    next.exposure_ns = [1_400_000_000, 1_400_010_000];
    next.received_ns = 1_400_020_000;
    let mask = Scenario::new(&prior);
    assert!(!mask.pinned_to(&next));
    for v in &mut views {
        v.detections[3].profile[1][0] *= 0.99;
    }
    assert!(
        study
            .refresh(next.clone(), study.now_ns, &views, &BTreeSet::new())
            .is_err()
    );
    assert_eq!(study.capture, prior);
    next.digest = super::digest(&views).unwrap();
    study
        .refresh(next.clone(), study.now_ns, &views, &BTreeSet::new())
        .unwrap();
    assert_eq!(study.trees[3].grade, 0);
    assert_eq!(study.trees[3].revision, 2);
    assert_eq!(study.trees[4].revision, 1);
    assert!(
        study
            .refresh(next, study.now_ns, &views, &BTreeSet::new())
            .is_err()
    );
    let mut mixed = synthetic_views();
    mixed[0].detections[1].primitives = mixed[0].detections[0].primitives.clone();
    assert!(
        !reconstruct(&study.registration, &mixed)
            .unwrap()
            .review
            .is_empty()
    );
}

#[test]
fn unfinished_regions_resume_and_modified_context_bytes_cannot_authorize() {
    let f = fixture::b34();
    let server = fixture::server(&f, &f.doc);
    let mut host = Host::new(HOST);
    let bounds = Bounds {
        min: [-100.; 3],
        max: [100.; 3],
    };
    assert_eq!(
        host.lookup(&server, question().task, bounds, 1)
            .unwrap()
            .slices,
        1
    );
    assert_eq!(
        host.lookup(&server, question().task, bounds, 1)
            .unwrap()
            .slices,
        2
    );
    assert_eq!(host.stats.continuations, 1);
    let selected = display_corner(&f);
    let mut page = host
        .page(&server, &f.doc, &selected, question(), |b| Some(b.len()))
        .unwrap();
    assert!(page.current(&server, HOST, question().task));
    page.encoded[0] ^= 1;
    assert!(!page.current(&server, HOST, question().task));
}

#[test]
fn sequential_routes_respect_live_obstructions_while_exceptions_preserve_mass() {
    let mut s = Study {
        mode: Mode::Sequential,
        ..Study::default()
    };
    let sequential = homestead(&s).unwrap().alternatives.remove(0);
    let mut standing: BTreeSet<_> = s
        .trees
        .iter()
        .map(|t| [t.base_m[0].floor() as usize, t.base_m[1].floor() as usize])
        .collect();
    for step in &sequential.steps {
        if step.label.starts_with("Fell ") {
            let from = step.route[0];
            assert!(standing.remove(&from));
            assert!(step.route.iter().all(|c| !standing.contains(c)));
        }
    }
    s.mode = Mode::Supernatural;
    let other = homestead(&s).unwrap().alternatives.remove(0);
    assert!(other.steps.iter().all(|s| s.trips == 0));
    assert_eq!(
        sequential.ledger.stock().collect::<Vec<_>>(),
        other.ledger.stock().collect::<Vec<_>>()
    );
    assert!(sequential.duration_s > other.duration_s);
}

#[test]
fn capped_work_stops_at_first_drawing_without_renumbering_alternatives() {
    let s = Study::default();
    let baseline = homestead(&s).unwrap();
    let peak = baseline
        .alternatives
        .iter()
        .map(|p| p.ledger.drawn_g().unwrap())
        .max()
        .unwrap();
    assert!(peak > 0);
    assert_eq!(
        run_budgeted(&s, || false, peak - 1).unwrap_err(),
        stock::MATERIAL_LIMIT
    );
    let replay = run_budgeted(&s, || false, u64::MAX).unwrap();
    assert_eq!(
        super::digest(&baseline).unwrap(),
        super::digest(&replay).unwrap()
    );
    // The same charge code runs on the very first attempted receipt, in the
    // planner and in whole-ledger replay. Failed reservations consume nothing.
    let ledger = &baseline.alternatives[0].ledger;
    let mut draw = stock::Draw::default();
    let used = ledger.drawn_g().unwrap();
    let first = ledger.postings().first().unwrap();
    assert!(draw.charge(&first.change, 0).is_err());
    for row in ledger.postings() {
        draw.charge(&row.change, used).unwrap();
    }
}

#[test]
fn captured_study_records_both_search_work_and_final_wire_size() {
    let mut study = Study::default();
    let task = super::digest(&study).unwrap();
    let evidence = context::measure(&study, task).unwrap();
    assert_eq!(evidence.visible_trees, 12);
    assert_eq!(evidence.task, task);
    assert_eq!(evidence.slices, 1);
    assert!(evidence.complete && evidence.current && evidence.cache_hits == 1);
    assert!(evidence.cells <= 256 && evidence.candidates <= 4096);
    assert!(evidence.nearby_cells <= 256 && evidence.nearby_candidates <= 4096);
    assert!(evidence.page_bytes <= 32768 && evidence.byte_tokens == evidence.page_bytes);
    assert_eq!(evidence, context::measure(&study, task).unwrap());
    study.trees[0].base_m[0] += 0.01;
    study.trees[0].revision += 1;
    let updated = context::measure(&study, super::digest(&study).unwrap()).unwrap();
    assert_ne!(updated.read_digest, evidence.read_digest);
    assert_ne!(updated.page_digest, evidence.page_digest);
}

#[test]
fn capture_of_an_existing_model_tracks_grant_branch_and_two_accepted_edits() {
    use lince_journal::model::query::{Fields, Grant, Server, Source};
    let (doc, ids) = camera_fixture::observed_room();
    let temp = tempfile::tempdir().unwrap();
    let mut store = ModelStore::create_dir(temp.path(), doc).unwrap();
    let mut server = Server::new(1.);
    server.grant(
        store.document(),
        HOST,
        Grant::new([Source::Local], Fields::ALL),
    );
    let bounds = Bounds {
        min: [-1., -1., -1.],
        max: [5., 1., 6.],
    };
    let mut reader = Host::new(HOST);
    let mut editor = Host::new(HOST);
    let q = question();
    let count = |bytes: &[u8]| Some(bytes.len());
    let scene = reader
        .capture_store(&server, &store, bounds, 1, q, count)
        .unwrap();
    let points = scene.centres(&store, &server, HOST, q.task).unwrap();
    assert!(points.iter().any(|(key, _)| key.placement == ids.table));
    assert!(!scene.current_for(&store, &server.clone(), HOST, q.task));
    assert!(!scene.current_for(&store, &server, HOST, [0; 32]));
    let mut desk = Desk::default();
    let d = desk
        .delegate(&store, HOST, "Fiote", vec![ids.table], 2)
        .unwrap();
    let selected = [Occurrence::top(ids.table)];
    let mut prior = scene;
    for x in [1., 2.] {
        let page = editor
            .queue(&mut desk, &store, &server, &d.id, &selected, q, count)
            .unwrap();
        let op = Operation::Move {
            target: ids.table,
            to: [x, 0., 2.].map(Coordinate::binary),
        };
        editor
            .answer(&mut desk, &mut store, &mut server, &page, q.task, &op)
            .unwrap();
        assert!(prior.centres(&store, &server, HOST, q.task).is_err());
        let next = reader
            .capture_store(&server, &store, bounds, 1, q, count)
            .unwrap();
        assert_ne!(next.read.revision(), prior.read.revision());
        let points = next.centres(&store, &server, HOST, q.task).unwrap();
        assert!(points.contains(&(Occurrence::top(ids.table), [x, 0., 2.])));
        prior = next;
    }
    assert_eq!(desk.history().len(), 2);
    server.revoke(HOST);
    assert!(!prior.current_for(&store, &server, HOST, q.task));
    assert!(
        reader
            .capture_store(&server, &store, bounds, 1, q, count)
            .is_err()
    );
}

#[test]
fn small_wire_budget_cannot_hide_a_dense_nearby_scan() {
    use lince_journal::model::query::{Fields, Grant, Server, Source};
    use lince_scene::doc::{Pose, grid};
    let mut doc = grid(5000, 16);
    for p in doc.placements.values_mut() {
        p.pose = Pose::at([0.; 3].map(Coordinate::binary));
    }
    let mut server = Server::new(1.);
    server.grant(&doc, HOST, Grant::new([Source::Local], Fields::ALL));
    let key = Occurrence::top(*doc.placements.keys().next().unwrap());
    let mut host = Host::new(HOST);
    assert!(
        host.page(&server, &doc, &[key], question(), |_| panic!(
            "must refuse before encoding"
        ))
        .is_err()
    );
    assert_eq!(host.stats.pages, 0);
}

#[test]
fn labelled_bases_are_scored_after_association_and_missing_returns_stay_unknown() {
    let mut study = Study::default();
    let exact = score_grove(&study).unwrap();
    assert_eq!(
        (exact.matched, exact.within_3sigma, exact.unknown_heights),
        (12, 12, 1)
    );
    assert_eq!(
        (
            exact.misses,
            exact.duplicates,
            exact.switches,
            exact.unmatched
        ),
        (0, 0, 0, 0)
    );
    assert!(exact.worst_m.unwrap() < 1e-8);
    let mut views = synthetic_views();
    let mut state = 89u64;
    for view in &mut views {
        for d in &mut view.detections {
            for px in &mut d.pixel {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                *px += ((state >> 32) as f64 / u32::MAX as f64 - 0.5) * 0.2;
            }
        }
        view.detections.reverse();
    }
    let mut later = study.capture.clone();
    later.exposure_ns = [1_300_000_000, 1_300_010_000];
    later.received_ns = 1_300_020_000;
    later.digest = survey::fingerprint_views(&views).unwrap();
    study
        .refresh(later, study.now_ns, &views, &BTreeSet::new())
        .unwrap();
    let noisy = score_grove(&study).unwrap();
    assert_eq!(
        (noisy.matched, noisy.within_3sigma, noisy.switches),
        (12, 12, 0)
    );
    assert!(noisy.worst_m.unwrap() < 0.01 && noisy.rms_m.unwrap() > 0.);
    let mut duplicate = study.trees[0].clone();
    duplicate.id = 50;
    duplicate.base_m[2] += 0.01;
    study.trees.push(duplicate);
    study.trees[1].primitives.clear();
    study.trees[2].id = 15;
    let changed = score_grove(&study).unwrap();
    assert_eq!(
        (changed.misses, changed.duplicates, changed.switches),
        (1, 1, 1)
    );
    for tree in &mut study.trees {
        tree.primitives.clear();
    }
    let none = score_grove(&study).unwrap();
    assert_eq!((none.misses, none.rms_m, none.worst_m), (12, None, None));
}

#[test]
fn changing_frame_units_invalidates_descendants_and_grants_do_not_cross_documents() {
    use lince_journal::model::query::{Fields, Grant, Server, Source};
    use lince_scene::doc::{DocOp, FrameUnit};
    let (mut doc, ids) = camera_fixture::observed_room();
    let mut server = Server::new(1.);
    let grant = || Grant::new([Source::Local], Fields::POSE);
    server.grant(&doc, HOST, grant());
    let key = Occurrence::top(ids.table);
    let point = |server: &Server| server.item(HOST, &key).unwrap().unwrap().placed.unwrap().at;
    let before = point(&server);
    let read = region(&server, HOST, Bounds::around(before), 1).unwrap();
    let op = DocOp::Declare {
        slot: ids.room,
        from: doc.placements[&ids.room].unit,
        to: Some(FrameUnit::power_of_ten(-2)),
    };
    apply_all(&mut doc, std::slice::from_ref(&op)).unwrap();
    server.note(&doc, &[op]);
    assert!(!read.current(&server, HOST));
    let after = point(&server);
    assert!((before[0] * 0.01 - after[0]).abs() < 1e-10);
    let (second, _) = camera_fixture::observed_room();
    server.grant(&second, VISITOR, grant());
    assert!(server.epoch(HOST).is_none());
    assert!(!server.serves_document(VISITOR, &doc));
}

#[test]
fn holdout_coverage_uses_distinct_points_and_survives_seeded_measurement_noise() {
    let mut registration = Study::default().registration;
    let mut seed = 217u64;
    for control in &mut registration.controls {
        for axis in &mut control.target_m {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            *axis += control.sigma_m * ((seed >> 32) as f64 / u32::MAX as f64 - 0.5);
        }
    }
    let (_, accuracy) = registration.fit().unwrap();
    assert!(accuracy.rms_m > 0. && accuracy.rms_m <= accuracy.worst_m);
    assert!(accuracy.worst_m < 0.003);
    assert_eq!(accuracy.within_3sigma, registration.checks.len());
    assert_eq!(accuracy.residuals_m.len(), registration.controls.len());
    let mut duplicate = registration.checks[0].clone();
    duplicate.target_m[0] += 0.01;
    registration.checks.push(duplicate);
    assert!(registration.fit().is_err());
}
