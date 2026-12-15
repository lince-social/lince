use super::*;
use crate::geist::control::{Controller, Decision, Deployment, Mode, model::Model};
use doc::{relation, wall};
use lince_world::exact_finish;

fn store(doc: Document) -> (tempfile::TempDir, ModelStore) {
    let tmp = tempfile::tempdir().unwrap();
    let store = ModelStore::create_dir(tmp.path(), doc).unwrap();
    (tmp, store)
}

fn port(scene: &Scene, suffix: &str) -> usize {
    scene
        .channels()
        .outputs
        .iter()
        .position(|p| p.name.ends_with(suffix))
        .unwrap()
}

#[test]
fn shadow_live_lease_renewal_durable_inverse_and_stale_preview() {
    let (doc, parts) = relation::arm_mechanism();
    let (dir, mut store) = store(doc.clone());
    let targets = [
        Selection::control(Occurrence::top(parts.arm)),
        Selection::observe(Occurrence::top(parts.base)),
    ];
    let mut selection = Scene::new(&store, &targets).unwrap();
    let schema = selection.schema().unwrap();
    assert_eq!(schema.outputs.len(), 1);
    let model = Model::rule("x0 + 0.125", schema.inputs.len(), 1).unwrap();
    let policy = Deployment::direct(schema.clone(), model, 10_000_000).unwrap();
    let mut shadow = Controller::new(&policy, &selection, Mode::Shadow).unwrap();
    assert_eq!(shadow.tick(&mut selection, 0).unwrap(), Decision::Proposed);
    assert_eq!(selection.preview(), &doc);
    let mut live = Controller::new(&policy, &selection, Mode::Live).unwrap();
    for i in 0..2 {
        assert_eq!(
            live.tick(&mut selection, i * 10_000_000).unwrap(),
            Decision::Applied
        );
    }
    live.release(&mut selection).unwrap();
    assert_eq!(selection.read(0), Some(0.25));
    let hash = policy.digest().unwrap();
    assert!(
        selection
            .keep(&mut store, dir.path(), hash, 2, || false)
            .is_err()
    );
    assert_eq!(store.document(), &doc);
    selection
        .keep(&mut store, dir.path(), hash, 2, || true)
        .unwrap();
    assert_eq!(store.document(), selection.preview());
    assert_eq!(
        Scene::new(&store, &targets).unwrap().schema().unwrap(),
        schema
    );
    assert_eq!(store.seen(), 1);
    drop(store);
    let mut store = ModelStore::open_dir(dir.path()).unwrap().0;
    undo(&mut store, dir.path(), || true).unwrap();
    assert_eq!(store.document(), &doc);
    assert!(undo(&mut store, dir.path(), || true).is_err());
    assert!(
        selection
            .keep(&mut store, dir.path(), hash, 2, || true)
            .is_err()
    );
}

#[test]
fn inadmissible_exact_geometry_cannot_partially_move_the_arm() {
    let (doc, parts) = exact_finish::finished_mechanism();
    let (dir, mut store) = store(doc.clone());
    let mut scene = Scene::new(&store, &[Selection::control(Occurrence::top(parts.arm))]).unwrap();
    let radius = port(&scene, "radius");
    let mut changes = [
        Command {
            port: 0,
            value: 0.1,
        },
        Command {
            port: radius,
            value: 0.03,
        },
    ];
    assert!(scene.apply(&changes).is_err());
    assert_eq!(scene.preview(), &doc);
    changes[1].value = 0.008;
    scene.apply(&changes).unwrap();
    assert_eq!(scene.targets()[radius], 0.008);
    scene
        .keep(&mut store, dir.path(), [8; 32], 1, || true)
        .unwrap();
    assert_eq!(store.document(), scene.preview());
    undo(&mut store, dir.path(), || true).unwrap();
    assert_eq!(store.document(), &doc);
}

#[test]
fn child_overrides_and_hiding_do_not_change_the_sibling_or_definition() {
    let (doc, parts) = doc::bracket_assembly();
    let (dir, mut store) = store(doc.clone());
    let child = Occurrence::top(parts.first).child(parts.bolt);
    let other = Occurrence::top(parts.second).child(parts.bolt);
    let mut scene = Scene::new(
        &store,
        &[
            Selection::control(child.clone()),
            Selection::observe(other.clone()),
        ],
    )
    .unwrap();
    let hidden = port(&scene, ".hidden");
    let pos = port(&scene, ".local.z");
    scene
        .apply(&[
            Command {
                port: hidden,
                value: 1.,
            },
            Command {
                port: pos,
                value: 0.08,
            },
        ])
        .unwrap();
    scene
        .keep(&mut store, dir.path(), [1; 32], 1, || true)
        .unwrap();
    assert!(store.document().hidden(&child));
    assert_eq!(store.document().resolve(&other), doc.resolve(&other));
    assert_eq!(store.document().definitions, doc.definitions);
    undo(&mut store, dir.path(), || true).unwrap();
    assert_eq!(store.document(), &doc);
}

#[test]
fn coupled_rotation_bounds_and_sensor_parameters() {
    let (doc, parts) = doc::sensor_devices();
    let (dir, mut store) = store(doc.clone());
    let mut scene =
        Scene::new(&store, &[Selection::control(Occurrence::top(parts.first))]).unwrap();
    let x = port(&scene, "rotation_vector.x");
    let y = port(&scene, "rotation_vector.y");
    let range = port(&scene, ".range");
    let mut cmd = [
        Command {
            port: range,
            value: 3.5,
        },
        Command { port: x, value: 3. },
        Command { port: y, value: 3. },
    ];
    assert!(scene.apply(&cmd).is_err());
    assert_eq!(scene.preview(), &doc);
    cmd[1].value = 0.;
    scene.apply(&cmd).unwrap();
    assert_eq!(scene.targets()[range], 3.5);
    scene
        .keep(&mut store, dir.path(), [2; 32], 1, || true)
        .unwrap();
    assert_eq!(
        store.document().placements[&parts.second],
        doc.placements[&parts.second]
    );
    undo(&mut store, dir.path(), || true).unwrap();
    assert_eq!(store.document(), &doc);
}

#[test]
fn wall_opening_limits_and_colour_are_one_owner_edit() {
    let (mut doc, ids) = wall::room_wall();
    let original = doc.placements.get_mut(&ids.wall).unwrap();
    let mm = wall::Length::mm;
    original.wall = Some(
        original
            .wall
            .as_ref()
            .unwrap()
            .with_opening(mm(100), mm(100), mm(500), mm(600))
            .unwrap()
            .0,
    );
    let (dir, mut store) = store(doc.clone());
    let mut scene = Scene::new(&store, &[Selection::control(Occurrence::top(ids.wall))]).unwrap();
    let width = port(&scene, ".width");
    let red = port(&scene, ".red");
    let mut cmd = [
        Command {
            port: width,
            value: 3.4,
        },
        Command {
            port: red,
            value: 42.,
        },
    ];
    assert!(scene.apply(&cmd).is_err());
    assert_eq!(scene.preview(), &doc);
    cmd[0].value = 0.35000034;
    scene.apply(&cmd).unwrap();
    assert_eq!(scene.targets()[width], 0.35);
    assert_eq!(scene.targets()[red], 42.);
    scene
        .keep(&mut store, dir.path(), [3; 32], 1, || true)
        .unwrap();
    undo(&mut store, dir.path(), || true).unwrap();
    assert_eq!(store.document(), &doc);
}

#[test]
fn mounted_offsets_are_native_and_the_final_foot_must_still_be_on_the_wall() {
    use doc::{Coordinate, Placement, Pose, surface};
    let (mut doc, ids) = wall::room_wall();
    let panel = lince_scene::ids::SlotId::generate();
    let local = Pose::at([0.8, 1.1, 0.2].map(Coordinate::binary));
    let pose = doc.frame(ids.wall).unwrap().compose(&local);
    let mesh = doc.placements[&ids.wall]
        .wall
        .as_ref()
        .unwrap()
        .surface(1)
        .unwrap();
    let mount = doc::mount_at(&doc, &pose, ids.wall, &mesh, surface::FRONT).unwrap();
    doc.placements.insert(
        panel,
        Placement {
            mount: Some(mount),
            ..Placement::new(ids.part, pose)
        },
    );
    let (dir, mut store) = store(doc.clone());
    let targets = [
        Selection::control(Occurrence::top(panel)),
        Selection::control(Occurrence::top(ids.wall)),
    ];
    let mut scene = Scene::new(&store, &targets).unwrap();
    let command = |p: &str, value| Command {
        port: port(&scene, p),
        value,
    };
    let invalid = command("mount.u", 300.);
    let valid = [
        command("mount.offset", 0.02),
        command("mount.turn", 45.),
        command("wall.length", 4.),
    ];
    assert!(scene.apply(&[invalid]).is_err());
    assert_eq!(scene.preview(), &doc);
    scene.apply(&valid).unwrap();
    let m = scene.preview().placements[&panel].mount.unwrap();
    assert_eq!(m.offset, 0.02);
    assert_eq!(m.turn, 45.);
    assert_eq!(m.last, scene.preview().mounted_pose(&m).unwrap());
    scene
        .keep(&mut store, dir.path(), [5; 32], 1, || true)
        .unwrap();
    assert_eq!(store.document(), scene.preview());
    undo(&mut store, dir.path(), || true).unwrap();
    assert_eq!(store.document(), &doc);
}

#[test]
fn physical_policy_and_manual_impulse_settle_the_same_native_joint() {
    use crate::geist::control::{store as offers, trial};
    let (doc, parts) = relation::arm_mechanism();
    let (dir, mut store) = store(doc.clone());
    let mut scene = Scene::new(&store, &[Selection::control(Occurrence::top(parts.arm))]).unwrap();
    let plant = scene.physical(motion::Settings::default()).unwrap();
    assert_eq!(plant.dimensions(), 1);
    offers::offer_motion(dir.path(), &plant, 20_000_000, 10).unwrap();
    let (recording, project) = offers::recording_with_motion(dir.path()).unwrap();
    let p = project.unwrap().problem;
    assert_eq!(p.validate().unwrap(), recording.snapshot);
    let model = Model::rule("m0=m0+1;0,if(m0==1,0.2,0)", p.binding.senses.len(), 2).unwrap();
    let run = trial::rollout(&p, &model, None, true, |_, _, _| Ok(()), || false).unwrap();
    let manual = trial::constant(
        &p,
        &[Command {
            port: 1,
            value: 0.2,
        }],
        || false,
    )
    .unwrap();
    assert_eq!(run.motion.as_ref().unwrap().steps, 200);
    assert_eq!(run.motion, manual.motion);
    assert_eq!(run.frames[0].action, vec![0., 0.2]);
    assert_eq!(run.frames[1].action, vec![0., 0.]);
    let final_frame = run.frames.last().unwrap();
    assert_eq!(final_frame.state, manual.frames.last().unwrap().state);
    assert!((final_frame.state[0] - 0.04).abs() < 1e-10);
    assert_eq!(final_frame.state[1], 0.2);
    assert_eq!(final_frame.ordinary[0], 0.);
    scene.settle_motion(&plant, &final_frame.state).unwrap();
    assert!(scene.settle_motion(&plant, &final_frame.state).is_err());
    assert_eq!(store.document(), &doc);
    scene
        .keep(&mut store, dir.path(), plant.digest().unwrap(), 200, || {
            true
        })
        .unwrap();
    assert_eq!(store.document(), scene.preview());
    undo(&mut store, dir.path(), || true).unwrap();
    assert_eq!(store.document(), &doc);
}

#[test]
fn crossed_area_does_not_replay_a_masked_pulse_and_release_removes_continuous_force() {
    use crate::geist::control::trial;
    let (doc, parts) = relation::arm_mechanism();
    let (_dir, store) = store(doc);
    let scene = Scene::new(&store, &[Selection::control(Occurrence::top(parts.base))]).unwrap();
    let mut settings = motion::Settings::default();
    settings.area = Some(motion::Area {
        centre_m: [-2., 0., 0.],
        velocity_m_s: [4000., 0., 0.],
        ..Default::default()
    });
    let plant = scene.physical(settings).unwrap();
    let p = plant.project(1_000_000, 2).unwrap().problem;
    let result = trial::constant(&p, &[Command { port: 6, value: 1. }], || false).unwrap();
    let stats = result.motion.unwrap();
    assert_eq!(
        (stats.masked, stats.swept_visits, stats.entries, stats.exits),
        (1, 1, 1, 1)
    );
    assert_eq!(result.frames.last().unwrap().state[0], 0.);
    let plant = scene.physical(motion::Settings::default()).unwrap();
    let p = plant.project(1_000_000, 2).unwrap().problem;
    let mut sim = trial::Simulation::new(&p, None).unwrap();
    sim.apply(&[
        Command { port: 0, value: 1. },
        Command {
            port: 6,
            value: 0.5,
        },
    ])
    .unwrap();
    sim.advance().unwrap();
    sim.advance().unwrap();
    assert!((sim.state()[6] - 0.502).abs() < 1e-12);
    assert_eq!(sim.levels()[6], 0.);
    sim.release().unwrap();
    sim.advance().unwrap();
    assert!((sim.state()[6] - 0.502).abs() < 1e-12);
}

#[test]
fn redesign_recomputes_solid_mass_and_attached_constraints_from_private_geometry() {
    use verify::Requirement;
    let (doc, parts) = exact_finish::finished_mechanism();
    let (_dir, store) = store(doc);
    let mut scene = Scene::new(&store, &[Selection::control(Occurrence::top(parts.arm))]).unwrap();
    let mass = Requirement::Mass {
        selection: 0,
        density_kg_m3: 720.,
        limit_kg: 1e-12,
    };
    let report = scene.verify(std::slice::from_ref(&mass)).unwrap();
    assert!(!report.accepted());
    assert!(report.parts[0].relation_residual.is_some());
    let radius = port(&scene, "radius");
    scene
        .apply(&[Command {
            port: radius,
            value: 0.008,
        }])
        .unwrap();
    let revised = scene.verify(&[mass]).unwrap();
    assert_ne!(report.checks[0].value, revised.checks[0].value);
    assert!(
        scene
            .verify(&[Requirement::Reading {
                port: radius,
                unit: "rad".into(),
                min: 0.,
                max: 1.
            }])
            .is_err()
    );
}

fn contact_scene(
    centres: &[[f64; 3]],
) -> (tempfile::TempDir, ModelStore, Scene, motion::Mechanism) {
    let (mut doc, parts) = relation::arm_mechanism();
    let definition = doc.placements[&parts.base].definition;
    doc.placements.clear();
    let mut selected = Vec::new();
    let mut spec = motion::Mechanism::default();
    for (i, &centre) in centres.iter().enumerate() {
        let id = lince_scene::ids::SlotId::generate();
        let at = doc::Pose::at(centre.map(doc::Coordinate::binary));
        doc.placements
            .insert(id, doc::Placement::new(definition, at));
        selected.push(Selection {
            occurrence: Occurrence::top(id),
            writable: i != 0,
        });
        spec.boxes.insert(i, motion::Collider::default());
    }
    let (dir, store) = store(doc);
    let scene = Scene::new(&store, &selected).unwrap();
    (dir, store, scene, spec)
}

#[test]
fn contact_reaction_supports_a_selected_part_and_masks_are_solver_inputs() {
    use crate::geist::control::trial;
    let (_dir, _store, scene, mut spec) = contact_scene(&[[0.; 3], [0., 0., 0.3]]);
    let run = |mechanism| {
        let p = scene
            .physical(motion::Settings {
                gravity_m_s2: [0., 0., -9.81],
                mechanism: Some(mechanism),
                ..Default::default()
            })
            .unwrap()
            .project(10_000_000, 30)
            .unwrap();
        trial::constant(&p.problem, &[], || false).unwrap()
    };
    let contact = run(spec.clone());
    let z = contact.frames.last().unwrap().state[2];
    assert!((0.19..0.21).contains(&z), "{z}");
    let report = contact.motion.unwrap().linkage.unwrap();
    assert!(report.contacts > 0 && report.normal_impulse_ns > 0.);
    spec.boxes.get_mut(&1).unwrap().filter = 0;
    let falling = run(spec);
    assert!(falling.frames.last().unwrap().state[2] < 0.);
    assert_eq!(falling.motion.unwrap().linkage.unwrap().contacts, 0);
}

#[test]
fn driven_four_bar_has_one_degree_of_freedom_and_refuses_a_conflicting_pin() {
    use crate::geist::control::trial;
    let centres = [[0., 0., 0.], [0., 0.5, 0.], [0.5, 1., 0.], [1., 0.5, 0.]];
    let (dir, mut store, mut scene, mut spec) = contact_scene(&centres);
    let pin = |name: &str, parts, anchors_m| motion::Pin {
        name: name.into(),
        parts,
        anchors_m,
        axis: [0., 0., 1.],
        limits_rad: None,
    };
    spec.hinges = vec![
        pin("crank", [0, 1], [[0.; 3], [0., -0.5, 0.]]),
        pin("left", [1, 2], [[0., 0.5, 0.], [-0.5, 0., 0.]]),
        pin("right", [2, 3], [[0.5, 0., 0.], [0., 0.5, 0.]]),
        pin("rocker", [0, 3], [[1., 0., 0.], [0., -0.5, 0.]]),
    ];
    let mut bad = spec.clone();
    bad.hinges[2].anchors_m[0][0] += 0.01;
    assert!(
        scene
            .physical(motion::Settings {
                mechanism: Some(bad),
                ..Default::default()
            })
            .is_err()
    );
    let plant = scene
        .physical(motion::Settings {
            mechanism: Some(spec),
            ..Default::default()
        })
        .unwrap();
    let project = plant.project(10_000_000, 10).unwrap();
    let snap = project.snapshot().unwrap();
    let port = snap
        .schema
        .outputs
        .iter()
        .position(|c| c.name == "actuator.crank")
        .unwrap();
    let result =
        trial::constant(&project.problem, &[Command { port, value: 0.5 }], || false).unwrap();
    let report = result.motion.unwrap().linkage.unwrap();
    assert_eq!(report.initial_freedom, 1);
    assert!(!report.singular);
    assert!(report.joints[0].angle_rad > 0.);
    assert!(report.joints.iter().all(|p| p.peak_gap_m <= 0.001));
    assert!(report.joints.iter().any(|p| p.peak_force_n > 0.));
    let original = store.document().clone();
    scene
        .settle_motion(&plant, &result.frames.last().unwrap().state)
        .unwrap();
    scene
        .keep(&mut store, dir.path(), plant.digest().unwrap(), 100, || {
            true
        })
        .unwrap();
    assert_ne!(store.document(), &original);
    undo(&mut store, dir.path(), || true).unwrap();
    assert_eq!(store.document(), &original);
}

#[test]
fn authored_revolute_uses_its_real_parent_as_a_contact_support() {
    use crate::geist::control::trial;
    let (doc, ids) = relation::arm_mechanism();
    let (_dir, store) = store(doc);
    let mut scene = Scene::new(
        &store,
        &[
            Selection::control(Occurrence::top(ids.arm)),
            Selection::observe(Occurrence::top(ids.base)),
        ],
    )
    .unwrap();
    let spec = motion::Mechanism {
        boxes: [
            (0, motion::Collider::default()),
            (1, motion::Collider::default()),
        ]
        .into(),
        ..Default::default()
    };
    let plant = scene
        .physical(motion::Settings {
            mechanism: Some(spec),
            gravity_m_s2: [0., 0., -9.81],
            ..Default::default()
        })
        .unwrap();
    let p = plant.project(10_000_000, 10).unwrap();
    let model = Model::rule("0.5,0", p.binding().senses.len(), 2).unwrap();
    let result =
        trial::rollout(&p.problem, &model, None, true, |_, _, _| Ok(()), || false).unwrap();
    let report = result.motion.unwrap().linkage.unwrap();
    assert_eq!(report.initial_freedom, 1);
    assert!(report.joints[0].peak_force_n > 0.);
    scene
        .settle_motion(&plant, &result.frames.last().unwrap().state)
        .unwrap();
    assert!(scene.targets()[0] > 0.);
}

mod dynamic_motion;

#[test]
fn three_straight_legs_keep_positive_turn_and_stop_at_rest_across_cycles() {
    use crate::geist::control::trial::Simulation;
    let (doc, parts) = relation::arm_mechanism();
    let (_dir, store) = store(doc);
    let mut scene = Scene::new(&store, &[Selection::control(Occurrence::top(parts.base))]).unwrap();
    scene.apply(&[Command { port: 2, value: 1. }]).unwrap();
    let mut settings = motion::Settings::default();
    for (i, xyz) in [[2., 0., 1.], [0., 2., 1.], [0., 0., 1.]].into_iter().enumerate() {
        settings.program.cues.push(motion::Cue {
            id: i as u64 + 1,
            at_ns: i as u64 * 4_000_000_000,
            selection: 0,
            operation: motion::Operation::MoveObject {
                coordinates_m: xyz, space: motion::Space::World, relative: false,
                axis: [0., 0., 1.], angle_rad: 120_f64.to_radians(),
                duration_ns: 4_000_000_000, release: motion::Release::Rest,
                interpolation: motion::Interpolation::Linear,
            },
        });
    }
    settings.program.repeat(3, 12_000_000_000).unwrap();
    let plant = scene.physical(settings.clone()).unwrap();
    let problem = plant.project(100_000_000, 360).unwrap().problem;
    let mut sim = Simulation::new(&problem, None).unwrap();
    for step in 1..=360 {
        sim.advance().unwrap();
        let target = match step % 120 {
            20 => [1.,0.,1.],
            40 => [2.,0.,1.],
            60 => [1.,1.,1.],
            80 => [0.,2.,1.],
            100 => [0.,1.,1.],
            0 => [0.,0.,1.],
            _ => continue,
        };
        let sample = plant.sample(0, sim.now(), sim.state()).unwrap();
        assert!(target.into_iter().zip(sample.xyz_m).all(|(a,b)| (a-b).abs() < 1e-6));
        let report = sim.motion_report(0).unwrap();
        assert!((report.accumulated_turn_rad.to_degrees() - f64::from(step * 3)).abs() < 1e-6);
        if step % 120 == 0 {
            assert_eq!(&sim.state()[6..12], &[0.; 6]);
        }
    }
    assert_eq!(sim.motion_report(0).unwrap().accepted, 9);
    settings.program.obstacles.push(motion::Bounds {
        min_m: [0.95, -0.01, 0.9], max_m: [1.05, 0.01, 1.1],
    });
    let p = scene.physical(settings).unwrap().project(100_000_000, 100).unwrap().problem;
    let mut blocked = Simulation::new(&p, None).unwrap();
    let original = blocked.state().to_vec();
    assert!(blocked.advance().is_err());
    assert_eq!(blocked.now(), 0);
    assert_eq!(blocked.state(), original.as_slice());
    assert_eq!(blocked.motion_report(0).unwrap().accepted, 0);
}

#[test]
fn takeover_retires_future_ids_without_delaying_the_next_authorized_action() {
    use crate::geist::control::trial::Simulation;
    let (doc, parts) = relation::arm_mechanism();
    let (_dir, store) = store(doc);
    let scene = Scene::new(&store, &[Selection::control(Occurrence::top(parts.base))]).unwrap();
    let mut settings = motion::Settings::default();
    settings.program.minimum_interval_ns = 2_000_000;
    settings.program.cues.push(motion::Cue {
        id: 1,
        at_ns: 0,
        selection: 0,
        operation: motion::Operation::MoveObject {
            coordinates_m: [1., 0., 0.],
            space: motion::Space::World,
            relative: true,
            axis: [0., 0., 1.],
            angle_rad: 0.,
            duration_ns: 1_000_000_000,
            release: motion::Release::Rest,
            interpolation: motion::Interpolation::Linear,
        },
    });
    settings.program.repeat(2, 1_000_000_000).unwrap();
    let plant = scene.physical(settings).unwrap();
    let problem = plant.project(1_000_000, 5).unwrap().problem;
    let mut sim = Simulation::new(&problem, None).unwrap();
    let revision = sim.stamp().unwrap();
    let cue = |id, at_ns| motion::Cue {
        id,
        at_ns,
        selection: 0,
        operation: motion::Operation::AddMomentum {
            impulse_ns: [0., 0.1, 0.],
            offset_m: [0.; 3],
            space: motion::Space::World,
        },
    };
    sim.advance().unwrap();
    sim.release_motion(0).unwrap();
    sim.release_motion(0).unwrap();
    assert_eq!(sim.motion_report(0).unwrap().cancelled, 2);
    assert_eq!(sim.state()[6], 1.);
    // One millisecond is too early even after takeover.
    assert!(sim.submit_motion(sim.now(), revision, cue(3, sim.now())).is_err());
    sim.advance().unwrap();
    // The never-started second leg has consumed its id, not its time slot.
    assert!(sim.submit_motion(sim.now(), revision, cue(2, sim.now())).is_err());
    sim.submit_motion(sim.now(), revision, cue(3, sim.now())).unwrap();
    sim.advance().unwrap();
    assert_eq!(sim.state()[6], 1.);
    assert!(sim.state()[7] > 0.);
    let report = sim.motion_report(0).unwrap();
    assert_eq!((report.accepted, report.cancelled, report.last_id), (2, 2, 3));
}

#[test]
fn impulse_at_com_is_once_even_when_the_default_lever_is_offset() {
    use crate::geist::control::trial::Simulation;
    let (doc, parts) = relation::arm_mechanism();
    let (_dir, store) = store(doc);
    let scene = Scene::new(&store, &[Selection::control(Occurrence::top(parts.base))]).unwrap();
    let mut s = motion::Settings::default();
    s.body.mass_kg = 12.;
    s.body.lever_m = [0.2, 0., 0.];
    s.gravity_m_s2 = [0.,0.,-9.81];
    s.max_impulse_ns = 12.;
    s.program.floor_z_m = Some(0.);
    let p = scene.physical(s).unwrap().project(1_000_000, 500).unwrap().problem;
    let mut sim = Simulation::new(&p, None).unwrap();
    let revision = sim.stamp().unwrap();
    let mut cue = motion::Cue {
        id: 1, at_ns: 0, selection: 0,
        operation: motion::Operation::AddMomentum {
            impulse_ns: [0.,0.,12.], offset_m: [0.;3], space: motion::Space::World,
        },
    };
    sim.submit_motion(0, revision, cue).unwrap();
    assert!(sim.submit_motion(0, revision, cue).is_err());
    for _ in 0..210 { sim.advance().unwrap(); }
    let r = sim.motion_report(0).unwrap();
    assert_eq!(r.launch_velocity_m_s, [0.,0.,1.]);
    assert_eq!(r.angular_impulse_nms, [0.;3]);
    assert!((r.peak_z_m - 0.05097).abs() < 0.001);
    assert!(r.landed_at_ns.unwrap().abs_diff(203_870_000) <= 2_000_000);
    assert_eq!(sim.state()[2], 0.);
    cue.at_ns = sim.now();
    assert!(sim.submit_motion(sim.now(), revision, cue).is_err());
    cue.id += 1;
    sim.submit_motion(sim.now(), revision, cue).unwrap();
    sim.advance().unwrap();
    assert_eq!(sim.motion_report(0).unwrap().accepted, 2);
}

#[test]
fn explicit_feedback_drive_reaches_the_target_without_a_pose_write() {
    use crate::geist::control::trial;
    let (doc, parts) = relation::arm_mechanism();
    let (_dir, store) = store(doc);
    let scene = Scene::new(&store, &[Selection::control(Occurrence::top(parts.arm))]).unwrap();
    let mut settings = motion::Settings::default();
    settings.program.cues.push(motion::Cue {
        id: 1, selection: 0, at_ns: 0,
        operation: motion::Operation::Target {
            position: Some(0.2), velocity: 0., duration_ns: 2_000_000_000,
        },
    });
    assert!(scene.physical(settings.clone()).is_err());
    settings.max_torque_nm = 10.;
    settings.program.drives.insert(0, motion::Drive {
        axis: 0, stiffness: 100., damping: 20., max_effort: 10.,
    });
    let p = scene.physical(settings).unwrap().project(20_000_000, 100).unwrap().problem;
    let trace = trial::constant(&p, &[], || false).unwrap();
    for frame in &trace.frames[90..] {
        assert!((frame.state[0] - 0.2).abs() < 0.005);
        assert_eq!(frame.ordinary[0], 0.);
    }
    assert!(trace.motion.unwrap().motions[0].saturated_steps > 0);
}

#[test]
fn final_utterance_score_requires_identity_grant_and_deadline() {
    let mut gate = motion::UtteranceGate::new(7, 0.90, 500_000_000).unwrap();
    let mut u = motion::Utterance { id: 5, source_epoch: 7, ended_ns: 0, score: 0.89, is_final: true };
    assert!(!gate.accept(1, u, true));
    u.score = 0.90;
    assert!(!gate.accept(2, u, true));
    u.id += 1;
    assert!(!gate.accept(4, motion::Utterance { is_final: false, ..u }, true));
    assert!(gate.accept(500_000_000, u, true));
    assert!(!gate.accept(500_000_000, u, true));
    u.id += 1;
    assert!(!gate.accept(500_000_001, u, true));
    u.id += 1;
    assert!(!gate.accept(10, u, false));
    assert!(!gate.accept(20, u, true));
    assert!(!gate.accept(20, motion::Utterance { source_epoch: 8, id: 10, ..u }, true));
}

#[test]
fn two_way_field_books_opposite_bounded_impulse() {
    use crate::geist::control::trial;
    let (doc, parts) = relation::arm_mechanism();
    let (_dir, store) = store(doc);
    let scene = Scene::new(&store, &[Selection::control(Occurrence::top(parts.base))]).unwrap();
    let mut s = motion::Settings::default();
    s.max_force_n = 2.;
    s.fields.insert("pool".into(), motion::Field { force_n: [4., 0., 0.], ..Default::default() });
    s.medium_kg.insert("pool".into(), 10.);
    let p = scene.physical(s).unwrap().project(10_000_000, 10).unwrap().problem;
    let trace = trial::constant(&p, &[], || false).unwrap();
    let state = &trace.frames.last().unwrap().state;
    let medium = &trace.motion.as_ref().unwrap().media[0];
    assert!((state[6] + medium.reaction_ns[0]).abs() < 1e-10);
    assert!((medium.velocity_m_s[0] + 0.02).abs() < 1e-10);
}

#[test]
fn rotated_prismatic_rail_tracks_one_occurrence_and_reports_blocked_travel() {
    use crate::geist::control::trial;
    use relation::{Limits, Motion, joint_pose};
    let (mut doc, parts) = relation::arm_mechanism();
    let pivot = doc.placements.get_mut(&parts.arm).unwrap();
    let angle = std::f64::consts::FRAC_PI_2;
    pivot.relations[0].value = angle;
    pivot.pose = joint_pose(&pivot.relations[0], angle);
    let moving = doc.placements.get_mut(&parts.carriage).unwrap();
    let mut rail = relation::relation("Travel", parts.arm, Motion::Prismatic,
        doc::Pose::IDENTITY, relation::rail_frame());
    rail.limits = Some(Limits { lower: 0., upper: 1. });
    rail.value = 0.79;
    moving.pose = joint_pose(&rail, rail.value);
    moving.relations = vec![rail];
    let other = moving.clone();
    let second = lince_scene::ids::SlotId::generate();
    doc.placements.insert(second, other.clone());
    let (_dir, store) = store(doc);
    let mut scene = Scene::new(&store, &[Selection::control(Occurrence::top(parts.carriage))]).unwrap();
    let rail = scene.rail(0).unwrap();
    assert!((rail.axis_world[1] - 1.).abs() < 1e-10);
    assert_eq!(rail.limits_m, [0., 1.]);
    assert_eq!(rail.position_m, 0.79);
    let mut settings = motion::Settings::default();
    settings.body.velocity_m_s[0] = 0.1;
    settings.program.drives.insert(0, motion::Drive {
        axis: 0, stiffness: 100., damping: 20., max_effort: 10.,
    });
    settings.program.cues.push(motion::Cue {
        id: 1, selection: 0, at_ns: 100_000_000,
        operation: motion::Operation::Target { position: Some(0.2), velocity: 0., duration_ns: 2_000_000_000 },
    });
    let plant = scene.physical(settings.clone()).unwrap();
    let trace = trial::constant(&plant.project(20_000_000, 105).unwrap().problem, &[], || false).unwrap();
    assert!((trace.frames[4].state[0] - 0.8).abs() < 1e-10);
    assert_eq!(trace.frames[4].action[0], 0.);
    assert!(trace.frames[5].action[0] < 0.);
    for frame in trace.frames.iter().filter(|f| f.at >= 1_900_000_000) {
        assert!((frame.state[0] - 0.2).abs() <= 0.005);
        let sample = plant.sample(0, frame.at, &frame.state).unwrap();
        assert!((sample.xyz_m[1] - frame.state[0]).abs() < 1e-9);
    }
    let last = &trace.frames.last().unwrap().state;
    // The same request against a rail already resting on its lower stop
    // draws full effort but produces no travel or mechanical work.
    let mut jammed = settings.clone();
    jammed.body.velocity_m_s = [0.; 3];
    jammed.program.stops_m.insert(0, [0.79, 1.]);
    let fixed = scene.physical(jammed).unwrap().project(20_000_000, 105).unwrap();
    let jam = trial::constant(&fixed.problem, &[], || false).unwrap();
    assert!(jam.frames.iter().all(|frame| frame.state[0] == 0.79));
    let report = jam.motion.unwrap();
    assert_eq!(report.motions[0].applied_effort, -10.);
    assert_eq!(report.absolute_work_j, 0.);
    settings.program.stops_m.insert(0, [0.5, 1.]);
    let blocked = scene.physical(settings).unwrap().project(20_000_000, 105).unwrap();
    let result = trial::constant(&blocked.problem, &[], || false).unwrap();
    let motion = result.motion.unwrap();
    assert_eq!(motion.motions[0].accepted, 1);
    assert!(motion.bounded > 0);
    assert!((motion.motions[0].position_error.unwrap() + 0.3).abs() < 1e-9);
    scene.settle_motion(&plant, last).unwrap();
    assert_eq!(scene.preview().placements[&second], other);
    assert_eq!(store.document().placements[&parts.carriage].relations[0].value, 0.79);
}
