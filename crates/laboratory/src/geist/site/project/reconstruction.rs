//! Synthetic annotated views. Exercise actual branch persistence, camera
//! projection, sorted splat keys and source suppression without a GPU.
use super::*;
use crate::geist::{adoption::Branch, site::survey::Capture};
use lince_world::{
    camera::Camera,
    math::{DVec3, Quat, Vec3},
    splat::{
        Gaussian, ShCoeffs, build, cut::CutParams, format::SplatCloud, sort::SortScratch,
        splat_frame,
    },
    world::Pose,
};

const CAMERA: &str = "workshop";

#[test]
fn seeded_registration_keeps_checkpoints_out_of_the_fit_and_reports_coverage() {
    use crate::geist::site::survey::{Landmark, Registration};
    let mut seed = 7_u32;
    let mut observe = |[x, y, z]: [f64; 3]| {
        let target_m = [10. - 2. * y, 20. + 2. * x, 3. + 2. * z].map(|metres| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            metres + 0.01 * (f64::from(seed) / f64::from(u32::MAX) - 0.5)
        });
        Landmark { local: [x, y, z], target_m, sigma_m: 0.01 }
    };
    let mut survey = Registration {
        frame: "independent survey".into(),
        vertical_datum: "bench".into(),
        revision: 1,
        controls: [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]
            .map(&mut observe).to_vec(),
        checks: [[1., 1., 1.], [-1., 2., 0.]].map(observe).to_vec(),
    };
    let (fit, accuracy) = survey.fit().unwrap();
    let [a, b] = std::array::from_fn(|i| {
        let check = &survey.checks[i];
        let p = fit.apply(check.local.into());
        (0..3).map(|axis| (p[axis] - check.target_m[axis]).powi(2)).sum::<f64>().sqrt()
    });
    let rms = a.hypot(b) / 2_f64.sqrt();
    assert!((accuracy.rms_m - rms).abs() < 1e-12 && rms > 0.);
    assert!((accuracy.worst_m - a.max(b)).abs() < 1e-12 && accuracy.worst_m < 0.03);
    assert_eq!(accuracy.within_3sigma, 2);
    // A bad check must lower confidence without pulling the fitted frame
    // towards the bad measurement or concealing its metre-scale error.
    survey.checks[1].target_m[2] += 1.;
    let (same, outlier) = survey.fit().unwrap();
    assert_eq!(fit.apply([1., 1., 1.].into()), same.apply([1., 1., 1.].into()));
    assert_eq!(outlier.within_3sigma, 1);
    assert!(outlier.worst_m > 0.97);
    println!("GEIST_REGISTRATION {}", serde_json::json!({
        "seed":7,"noisy":accuracy,"failed_control":outlier
    }));
}

fn view(t: u64, chair: bool) -> Operation {
    let mut regions = vec![Region {
        name: "sealed motor".into(),
        at_m: [4., 1., 1.],
        extent_m: [0.2; 3],
        sigma_m: 0.01,
        primitives: BTreeSet::from([2]),
        fidelity: Fidelity::Appearance,
    }];
    if chair {
        regions.push(Region {
            name: "chair".into(),
            at_m: [2., 1., 1.],
            extent_m: [0.5, 0.5, 0.9],
            sigma_m: 0.01,
            primitives: BTreeSet::from([1]),
            fidelity: Fidelity::Surveyed,
        });
    }
    let source = Source::Regions(regions);
    let pin = Capture {
        digest: source.fingerprint().unwrap(),
        camera: CAMERA.into(),
        domain: "reference".into(),
        exposure_ns: [t, t + 1],
        received_ns: t + 2,
        offset_ns: 0,
        sync_error_ns: 0,
        calibration: 7,
        grant: 1,
        coverage_mm: [[0, 0], [8000, 8000]],
    };
    Operation::Observe(Box::new(Observation {
        pin,
        now_ns: t + 2,
        max_age_ns: 10,
        match_radius_m: 0.25,
        source,
    }))
}

fn workshop() -> Reply {
    let request = Request::new(World::empty("workshop", "metres", 1), vec![view(10, true)]);
    let first = execute(request, || false).unwrap();
    let layer = &first.world.observations[CAMERA];
    let promote = |name: &str, part| {
        let (&subject, _) = layer.tracks.iter().find(|(_, t)| t.name == name).unwrap();
        Operation::Promote(Promotion {
            camera: CAMERA.into(),
            subject,
            part,
            capture: layer.pin.digest,
        })
    };
    execute(
        first.next(vec![promote("chair", 1), promote("sealed motor", 2)]),
        || false,
    )
    .unwrap()
}

#[test]
fn placement_reserves_unpromoted_and_occluded_subjects_once() {
    let initial = Request::new(World::empty("workshop", "metres", 1), vec![view(10, true)]);
    let first = execute(initial, || false).unwrap();
    let unseen = execute(first.next(vec![view(20, false)]), || false).unwrap();
    let offer = Generation {
        prompt: "Place a desk in this workshop".into(),
        seed: 1,
        bounds_m: [[0.; 3], [8., 8., 4.]],
        assets: BTreeSet::from(["desk".into()]),
        previous_recipe: None,
        guard: None,
        recipe: None,
    };
    let place = |base: &Reply, g: Generation| {
        let op = Operation::Generate { request: Box::new(g) };
        let reply = execute(base.next(vec![op]), || false).unwrap();
        let Outcome::Generated(preview) = reply.receipts[0].outcome.clone() else { panic!() };
        (reply, preview)
    };
    for (base, hidden) in [(first, 0), (unseen, 1), (workshop(), 0)] {
        let (_, preview) = place(&base, offer.clone());
        assert_eq!(preview.landmarks_m.len(), 2);
        assert_eq!(preview.occluded.len(), hidden);
        let (result, applied) = place(&base, Generation {
            guard: Some(preview.guard),
            recipe: Some("place desk as surface size 1 1 1 at 2 1".into()),
            ..offer.clone()
        });
        let desk = &result.world.parts[&applied.handles["surface"]];
        assert!(!desk.intersects([[1.75, 0.75, 0.55], [2.25, 1.25, 1.45]]));
    }
}

#[test]
fn a_measured_shell_cannot_verify_a_hidden_mechanism() {
    let base = workshop();
    let alternatives = Geometry::revise(&base.world.parts[&2], |p| {
        for (model, label) in [(1, "stepper"), (2, "induction motor")] {
            p.hypotheses.push(Hypothesis {
                label: label.into(),
                model: [model; 32],
                distinguishing_measurement: "Measure shaft response to a calibrated drive".into(),
                verified_by: Some([model + 2; 32]),
            });
        }
    })
    .unwrap();
    let request = base.next(vec![
        Operation::Edit(alternatives),
        Operation::InspectPart { part: 2 },
    ]);
    let reply = execute(request, || false).unwrap();
    let Outcome::Inspected(item) = &reply.receipts[1].outcome else {
        panic!("no inspection")
    };
    assert_eq!(item.source.as_ref().unwrap().fidelity, Fidelity::Appearance);
    assert_eq!(item.hypotheses.len(), 2);
    assert_eq!(item.questions.len(), 1);
    assert_eq!(item.inertia_kg_m2, None);
    assert_eq!(item.verified_model(|_, _, _| false).unwrap(), None);
    assert!(item.verified_model(|_, _, _| true).is_err());
    assert_eq!(
        item.verified_model(|i, m, proof| {
            i.part == 2 && i.revision == 2 && m == [2; 32] && proof == [4; 32]
        })
        .unwrap(),
        Some([2; 32])
    );
    assert_eq!(reply.world.revision, base.world.revision + 1);
    assert!(reply.world.parts[&2].behavior.is_none());
}

fn check_views(world: &World) {
    // One primitive per object and an independent background marker.
    let samples = [2., 4., 5.].map(|x| Gaussian {
        pos: Vec3::new(x, 1., 1.),
        rot: Quat::IDENTITY,
        scale: Vec3::splat(0.1),
        colour: [0.5; 3],
        opacity: 0.9,
        sh: ShCoeffs::NONE,
    });
    let cloud =
        SplatCloud::from_bytes(&build::build(samples.to_vec(), &Default::default())).unwrap();
    let layer = &world.observations[CAMERA];
    let mask = world.mask(CAMERA).unwrap();
    let mut displacement = None;
    for (x, zoom) in [(2., 1.2), (2., 0.8), (2.5, 0.8)] {
        let camera = Camera::from_yaw_pitch(DVec3::new(x, 8., 1.), 0., 0., zoom, 0.1, 1.6);
        let mut frame = splat_frame(
            &cloud,
            &Pose::IDENTITY,
            &CutParams::new(camera, 1080., 8192, 0),
            |_| true,
            |chunk| chunk,
            &mut SortScratch::default(),
        );
        assert_eq!(frame.n, 3);
        let membership = |key: u32| -> Option<&'static [u64]> {
            let sample = cloud.decode(key >> 16, key & 0xffff);
            match sample.pos.x.round() as u32 {
                2 => Some(&[1]),
                4 => Some(&[2]),
                5 => Some(&[3]),
                _ => None,
            }
        };
        assert_eq!(
            mask.mask_frame(&layer.pin, &mut frame, membership).unwrap(),
            2
        );
        assert_eq!(frame.n, 1);
        assert_eq!(membership(frame.order[0]).unwrap(), &[3]);
        let project = |p| {
            camera
                .project((DVec3::from_array(p) - camera.pos).as_vec3())
                .unwrap()
        };
        let original = project([2., 1., 1.]);
        let moved = project(world.parts[&1].centre_m);
        assert!((0.0..1.).contains(&moved[2]));
        assert_eq!(original[2], moved[2]);
        let pixels = ((original[0] - moved[0]) * 0.5 * 1080. * camera.aspect).abs();
        assert!(pixels > 1.);
        if x == 2. {
            if let Some(previous) = displacement {
                assert!(pixels > previous);
            }
            displacement = Some(pixels);
        }
    }
}

#[test]
fn independent_overrides_survive_occlusion_reopen_and_another_live_frame() {
    let base = workshop();
    let mut branches = Vec::new();
    for (name, x) in [("left", 1.), ("right", 3.)] {
        let private = base.world.fork(name, 1).unwrap();
        let edit = Geometry::revise(&private.parts[&1], |p| p.centre_m[0] = x).unwrap();
        let input = Request::new(private, vec![Operation::Edit(edit), view(20, false)]);
        let reply = execute(input.clone(), || false).unwrap();
        let hidden = reply.world.inspect_part(1).unwrap().source.unwrap();
        assert!(!hidden.visible && hidden.background_unknown);
        assert_ne!(hidden.last_seen, hidden.capture);
        let folder = tempfile::tempdir().unwrap();
        let head = reply
            .keep(
                &input,
                &mut Branch::open(folder.path()).unwrap(),
                None,
                [1; 32],
                [2; 32],
                |_| Ok(()),
            )
            .unwrap();
        branches.push((folder, head, x));
    }
    let live = execute(base.next(vec![view(20, false), view(30, true)]), || false).unwrap();
    assert_eq!(live.world.parts[&1].centre_m[0], 2.);
    for (folder, head, x) in branches {
        let saved = Reply::load(&Branch::open(folder.path()).unwrap(), head).unwrap();
        let update = execute(saved.next(vec![view(30, true)]), || false).unwrap();
        let scene = &update.world;
        let source = scene.inspect_part(1).unwrap().source.unwrap();
        assert!(source.visible && source.masked && source.background_unknown);
        assert_eq!(source.capture, live.world.observations[CAMERA].pin.digest);
        assert_eq!(scene.parts[&1].centre_m[0], x);
        assert_eq!(scene.contacts([[1.7, 0., 0.], [2.3, 2., 2.]]).count(), 0);
        assert_eq!(scene.contacts(scene.parts[&1].bounds()).count(), 1);
        check_views(scene);
        let restore = Operation::Revert {
            camera: CAMERA.into(),
            subject: source.subject,
        };
        let restored = execute(update.next(vec![restore]), || false).unwrap();
        assert!(
            restored
                .world
                .mask(CAMERA)
                .unwrap()
                .follows_capture(source.subject)
        );
        assert!(!restored.world.parts.contains_key(&1));
    }
}
