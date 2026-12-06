//! Stage 038's completion checks on the fixture arm: a weight edited, the joint posed and the
//! deformed region inspected; the bind read back; a changed topology (an edge loop; a bridge
//! with an ambiguous vertex) detected and offered for repair, never remapped on its own; bytes
//! per skinned vertex; and bounds that hold every pose of the fixture clip.

use super::bind::{Influence, one, same_influences, weight_of};
use super::bounds::{Aabb, JointSpheres, Sphere};
use super::fixture::{self, BEND_AXIS, ELBOW, FINGER, SHOULDER, Shape, THUMB, Tube};
use super::gpu::{self, Budget, SkinVertex};
use super::topology::{self, Match, RepairError, State};
use super::*;
use crate::math::{Quat, Vec3};

fn setup() -> (Rig, fixture::Arm, Bind) {
    let rig = fixture::rig();
    let arm = fixture::arm();
    let bind = fixture::bind(&rig, &arm).expect("the fixture binds");
    (rig, arm, bind)
}

/// The vertices of the arm's ring at `x`.
fn ring(arm: &fixture::Arm, tube: Tube, x: f32) -> Vec<u32> {
    arm.rings
        .iter()
        .find(|r| r.tube == tube && (r.x - x).abs() < 1e-6)
        .map(|r| r.vertices.clone())
        .expect("a ring there")
}

fn close(a: Vec3, b: Vec3, tol: f32) -> bool {
    (a - b).length() <= tol
}

fn elbow_at(rig: &Rig, degrees: f32) -> Pose {
    let mut pose = Pose::rest(rig.len());
    pose.set_bend(usize::from(ELBOW), BEND_AXIS, degrees);
    pose
}

#[test]
fn the_fixture_binds_and_its_text_reads_back_with_the_same_revisions() {
    let (rig, arm, bind) = setup();
    assert_eq!(rig.validate(), Ok(()));
    assert_eq!(rig.len(), 5);
    assert_eq!(arm.surface.positions.len(), 13 * 8 + 2 * 4 * 6);
    assert_eq!(bind.morphs.len(), 1);
    assert_eq!(bind.attachments.len(), 1);
    assert_eq!(topology::check(&bind, &rig, &arm.surface), State::Current);

    let rig_text = text::rig(&rig);
    let read = text::read_rig(&rig_text).expect("the rig reads back");
    assert_eq!(read, rig);
    assert_eq!(read.revision(), rig.revision());

    let bind_text = text::bind(&bind);
    let read = text::read_bind(&bind_text).expect("the bind reads back");
    assert_eq!(read, bind);
    assert_eq!(read.revision(), bind.revision());
    assert_eq!(
        Revision::parse(&bind.revision().to_string()),
        Some(bind.revision())
    );
    assert_eq!(Shape::of(&arm.surface), Shape::default());
}

#[test]
fn editing_a_weight_posing_the_joint_and_inspecting_the_deformed_region() {
    let (rig, arm, mut bind) = setup();
    let elbow_ring = ring(&arm, Tube::Arm, 0.30);
    let first = bind.influences[elbow_ring[0] as usize];
    assert!((weight_of(&first, SHOULDER) - 0.5).abs() < 1e-5);
    assert!((weight_of(&first, ELBOW) - 0.5).abs() < 1e-5);
    let before = bind.clone();
    let revision = bind.revision();

    // Edit the elbow's weight on the elbow ring: the shoulder takes the rest.
    let changed = bind
        .set_weight(&rig, &elbow_ring, ELBOW, 0.8)
        .expect("the weight is set");
    assert_eq!(changed, elbow_ring.len());
    for &v in &elbow_ring {
        let inf = bind.influences[v as usize];
        assert!((weight_of(&inf, ELBOW) - 0.8).abs() < 1e-5);
        assert!((weight_of(&inf, SHOULDER) - 0.2).abs() < 1e-5);
    }
    assert_eq!(bind.validate(&rig), Ok(()));
    assert_ne!(bind.revision(), revision);
    // Out of range joints and non-finite weights are refused.
    assert!(bind.set_weight(&rig, &elbow_ring, 9, 0.5).is_err());
    assert!(bind.set_weight(&rig, &elbow_ring, ELBOW, f32::NAN).is_err());
    // A vertex with one influence gives the rest to the joint's parent.
    let forearm = ring(&arm, Tube::Arm, 0.45);
    let mut lone = bind.clone();
    lone.set_weight(&rig, &forearm[..1], ELBOW, 0.7)
        .expect("the weight is set");
    let inf = lone.influences[forearm[0] as usize];
    assert!((weight_of(&inf, ELBOW) - 0.7).abs() < 1e-5);
    assert!((weight_of(&inf, SHOULDER) - 0.3).abs() < 1e-5);

    // Pose the elbow 90° about z and inspect the region, without the corrective first.
    let pose = elbow_at(&rig, 90.0);
    assert!((pose.bend(usize::from(ELBOW), BEND_AXIS) - 90.0).abs() < 1e-3);
    let plain = bind
        .deform(&rig, &arm.surface, &pose, &[0.0])
        .expect("the bind is current");
    let elbow = Vec3::new(0.30, 0.0, 0.0);
    let turn = Quat::from_axis_angle(BEND_AXIS, 90f32.to_radians());
    let turned = |p: Vec3| elbow + turn.rotate(p - elbow);
    for r in &arm.rings {
        for &v in &r.vertices {
            let p = arm.surface.positions[v as usize];
            let q = plain.positions[v as usize];
            if r.tube == Tube::Arm && r.x <= 0.25 {
                assert!(close(q, p, 1e-6), "the upper arm stays");
            } else if r.tube == Tube::Arm && (0.35..=0.50).contains(&r.x) {
                assert!(
                    close(q, turned(p), 1e-5),
                    "the forearm turns with the elbow"
                );
            } else if r.tube == Tube::Arm && (r.x - 0.30).abs() < 1e-6 {
                let blended = p * 0.2 + turned(p) * 0.8;
                assert!(close(q, blended, 1e-5), "the edited ring blends 0.2 / 0.8");
            }
        }
    }
    // Everything moves except the six shoulder-only rings (x ≤ 0.25 m) and the elbow ring's two
    // vertices on the bend axis itself, (0.30, 0, ±0.04): a turn about z through the elbow leaves
    // them where they are.
    let on_axis = arm
        .surface
        .positions
        .iter()
        .filter(|p| (p.x - 0.30).abs() < 1e-6 && p.y.abs() < 1e-6)
        .count();
    assert_eq!(on_axis, 2);
    let (moved, most, distance) = plain.moved(&arm.surface.positions, 1e-6);
    assert_eq!(moved, arm.surface.positions.len() - 6 * 8 - on_axis);
    assert!(most.is_some() && distance > 0.3);
    // The edit shows in the deformed region: the elbow ring sits elsewhere than before it.
    let old = before
        .deform(&rig, &arm.surface, &pose, &[0.0])
        .expect("the old bind is current");
    let shift =
        (plain.positions[elbow_ring[0] as usize] - old.positions[elbow_ring[0] as usize]).length();
    assert!(shift > 0.01, "the edited weights moved the ring by {shift}");
    // The corrective, full at 90°, pushes only its outer-side vertices.
    let full = bind
        .deform(&rig, &arm.surface, &pose, &[1.0])
        .expect("the bind is current");
    assert!((full.morph_weights[0] - 1.0).abs() < 1e-4);
    let pushed: Vec<u32> = bind.morphs[0].deltas.iter().map(|d| d.0).collect();
    assert_eq!(pushed.len(), 3);
    for (v, (a, b)) in full.positions.iter().zip(&plain.positions).enumerate() {
        let moved = (*a - *b).length() > 1e-6;
        assert_eq!(moved, pushed.contains(&(v as u32)), "vertex {v}");
    }
    // The bracelet follows the wrist.
    let wrist = full.joints[usize::from(fixture::WRIST)];
    assert!(close(
        full.attachments[0].translation,
        wrist.apply(Vec3::new(-0.03, 0.0, 0.0)),
        1e-6
    ));
}

#[test]
fn a_new_edge_loop_makes_the_bind_stale_and_its_repair_is_only_an_offer() {
    let (rig, _arm, bind) = setup();
    let looped = fixture::arm_shaped(Shape {
        looped: true,
        bridged: false,
    });
    assert!(Shape::of(&looped.surface).looped);
    let surface = &looped.surface;
    let pose = elbow_at(&rig, 60.0);
    assert!(matches!(
        bind.deform(&rig, surface, &pose, &[]),
        Err(Refused::Topology { .. })
    ));
    let State::StaleTopology { bound, now, offer } = topology::check(&bind, &rig, surface) else {
        panic!("the bind is stale");
    };
    assert_eq!(bound, bind.topology);
    assert_eq!(now, surface.topology());
    // Every old vertex is found again (reordered past the loop); the loop's ring lies between.
    assert_eq!(offer.same(), bind.reference.positions.len());
    assert_eq!(offer.between(), 8);
    assert!(offer.complete());
    assert!(!offer.reorder_only());
    let loop_ring = ring(&looped, Tube::Arm, fixture::LOOP_AT);
    for &v in &loop_ring {
        let Match::Between { triangle, at } = offer.matches[v as usize] else {
            panic!("the loop's vertex {v} lies between old vertices");
        };
        let inf = topology::influences_at(&bind, topology::Place::On { triangle, at });
        let want = fixture::ring_weights(Tube::Arm, fixture::LOOP_AT);
        assert!(same_influences(&inf, &want, 1e-3), "{inf:?}");
    }

    // Nothing changed until the repair is accepted.
    assert!(matches!(
        topology::check(&bind, &rig, surface),
        State::StaleTopology { .. }
    ));
    let repaired = topology::repair(&bind, &rig, surface, &offer, &[]).expect("a complete offer");
    assert_eq!(topology::check(&repaired, &rig, surface), State::Current);
    assert_eq!(repaired.rig, bind.rig);
    assert_eq!(repaired.inverse_bind, bind.inverse_bind);
    for (i, m) in offer.matches.iter().enumerate() {
        if let Match::Same(v) = m {
            assert_eq!(repaired.influences[i], bind.influences[*v as usize]);
        }
    }
    // The old vertices deform as before.
    let old = bind
        .deform(&rig, &fixture::arm().surface, &pose, &[1.0])
        .expect("the old bind on its own surface");
    let new = repaired
        .deform(&rig, surface, &pose, &[1.0])
        .expect("the repaired bind");
    for (i, m) in offer.matches.iter().enumerate() {
        if let Match::Same(v) = m {
            assert!(close(new.positions[i], old.positions[*v as usize], 1e-5));
        }
    }
    // The repaired bind reads back from its text with the same revision.
    let read = text::read_bind(&text::bind(&repaired)).expect("reads back");
    assert_eq!(read.revision(), repaired.revision());
}

#[test]
fn an_ambiguous_vertex_needs_a_choice_before_the_repair() {
    let (rig, arm, bind) = setup();
    let bridged = fixture::arm_shaped(Shape {
        looped: false,
        bridged: true,
    });
    let surface = &bridged.surface;
    let State::StaleTopology { offer, .. } = topology::check(&bind, &rig, surface) else {
        panic!("the bind is stale");
    };
    let bridge = arm.surface.positions.len() as u32;
    assert_eq!(offer.ambiguous(), vec![bridge]);
    assert!(!offer.complete());
    let Match::Ambiguous(candidates) = &offer.matches[bridge as usize] else {
        panic!("the bridge is ambiguous");
    };
    assert_eq!(candidates.len(), 2);
    let heaviest = |k: usize| candidates[k].influences[0].joint;
    assert_eq!(heaviest(0), THUMB);
    assert_eq!(heaviest(1), FINGER);

    assert_eq!(
        topology::repair(&bind, &rig, surface, &offer, &[]),
        Err(RepairError::Ambiguous(vec![bridge]))
    );
    assert_eq!(
        topology::repair(&bind, &rig, surface, &offer, &[(bridge, 5)]),
        Err(RepairError::Choice(bridge))
    );
    let repaired = topology::repair(&bind, &rig, surface, &offer, &[(bridge, 1)])
        .expect("the choice resolves it");
    assert_eq!(repaired.influences[bridge as usize], one(FINGER));
    assert_eq!(topology::check(&repaired, &rig, surface), State::Current);

    // A vertex far from the bound surface gets no offer at all.
    let mut far = arm.surface.clone();
    far.positions.push(Vec3::new(2.0, 2.0, 2.0));
    let State::StaleTopology { offer, .. } = topology::check(&bind, &rig, &far) else {
        panic!("the bind is stale");
    };
    assert_eq!(offer.far(), vec![bridge]);
    assert_eq!(
        topology::repair(&bind, &rig, &far, &offer, &[]),
        Err(RepairError::Far(vec![bridge]))
    );
}

#[test]
fn a_rig_edit_makes_the_bind_stale_until_it_is_rebound() {
    let (rig, arm, bind) = setup();
    let longer = fixture::longer_forearm(&rig);
    assert_ne!(longer.revision(), rig.revision());
    assert!(matches!(
        topology::check(&bind, &longer, &arm.surface),
        State::StaleRig { .. }
    ));
    assert!(matches!(
        bind.deform(&longer, &arm.surface, &Pose::rest(5), &[]),
        Err(Refused::Rig { .. })
    ));
    let rebound = bind.rebound(&longer).expect("the same joints");
    assert_eq!(
        topology::check(&rebound, &longer, &arm.surface),
        State::Current
    );
    let rest = rebound
        .deform(&longer, &arm.surface, &Pose::rest(5), &[0.0])
        .expect("current");
    for (a, b) in rest.positions.iter().zip(&arm.surface.positions) {
        assert!(close(*a, *b, 1e-6));
    }
    let mut fewer = longer.clone();
    fewer.joints.pop();
    assert!(bind.rebound(&fewer).is_err());
}

#[test]
fn invalid_binds_and_texts_are_refused() {
    let (rig, _arm, bind) = setup();
    let with = |f: &dyn Fn(&mut Bind)| {
        let mut b = bind.clone();
        f(&mut b);
        b.validate(&rig)
    };
    assert!(matches!(
        with(&|b: &mut Bind| b.influences[0][0].joint = 9),
        Err(BindError::Joint { .. })
    ));
    assert!(matches!(
        with(&|b: &mut Bind| b.influences[0][0].weight = -1.0),
        Err(BindError::Weight { .. })
    ));
    assert!(matches!(
        with(&|b: &mut Bind| b.influences[0][0].weight = 0.7),
        Err(BindError::Sum { .. })
    ));
    assert!(matches!(
        with(&|b: &mut Bind| {
            b.influences[0] = Default::default();
            b.influences[0][0] = Influence {
                joint: 1,
                weight: 0.5,
            };
            b.influences[0][1] = Influence {
                joint: 1,
                weight: 0.5,
            };
        }),
        Err(BindError::Repeated { .. })
    ));
    assert!(matches!(
        with(&|b: &mut Bind| b.morphs[0].deltas.reverse()),
        Err(BindError::Morph { .. })
    ));
    assert!(matches!(
        with(&|b: &mut Bind| {
            b.inverse_bind.pop();
        }),
        Err(BindError::InverseBind)
    ));
    assert!(matches!(
        with(&|b: &mut Bind| b.attachments[0].joint = 7),
        Err(BindError::Attachment { .. })
    ));
    assert!(text::read_bind("not a bind").is_err());
    assert!(text::read_bind("lince-bind 1\nv 0 0 0\n").is_err());
    let five = text::bind(&bind).replacen("w 0:1", "w 0:0.2 1:0.2 2:0.2 3:0.2 4:0.2", 1);
    assert!(text::read_bind(&five).is_err());
    assert!(text::read_rig("lince-rig 1\njoint A 3 0 0 0 0 0 0 1\n").is_ok());
    assert!(
        text::read_rig("lince-rig 1\njoint A 3 0 0 0 0 0 0 1\n")
            .expect("reads")
            .validate()
            .is_err()
    );
}

#[test]
fn bytes_per_skinned_vertex_are_reported_and_the_packed_streams_skin_alike() {
    let (rig, arm, bind) = setup();
    let budget = Budget::of(&bind, &arm.surface);
    assert_eq!(std::mem::size_of::<SkinVertex>(), 12);
    assert_eq!(budget.gpu_per_vertex(), 44);
    assert_eq!(budget.joints, 5);
    assert_eq!(budget.morph_offsets, 3);
    let vertices = arm.surface.positions.len();
    let want = (44 * vertices + 16 * 3 + 64 * 5) as f64 / vertices as f64;
    assert!((budget.all_per_vertex() - want).abs() < 1e-9);

    for inf in &bind.influences {
        let v = gpu::pack(inf).expect("packs");
        let total = (v.w01 & 0xffff) + (v.w01 >> 16) + (v.w23 & 0xffff) + (v.w23 >> 16);
        assert_eq!(total, 65_535);
    }
    for pose in fixture::clip(&rig) {
        let reference = bind
            .deform(&rig, &arm.surface, &pose, &[1.0])
            .expect("current");
        let rest = bind.morphed(&arm.surface, &reference.morph_weights);
        let packed = gpu::packed(&bind, &rest).expect("packs");
        let palette = gpu::palette(&reference.joints, &bind.inverse_bind);
        let skinned = gpu::skin_packed(&packed, &palette);
        for (a, b) in skinned.iter().zip(&reference.positions) {
            assert!(close(*a, *b, 1e-4), "{a:?} {b:?}");
        }
    }

    let module = naga::front::wgsl::parse_str(gpu::SKIN_WGSL).expect("the shader parses");
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .expect("the shader validates");
    assert!(module.entry_points.iter().any(|e| e.name == "skin"));
}

#[test]
fn the_bounds_hold_every_pose_of_the_fixture_clip() {
    let (rig, arm, bind) = setup();
    let clip = fixture::clip(&rig);
    assert_eq!(clip.len(), fixture::CLIP_FRAMES);
    let spheres = JointSpheres::of(&bind, &rig, &arm.surface);
    assert!(spheres.spheres.iter().all(Option::is_some));
    let rest_box = Aabb::around(arm.surface.positions.iter().copied()).expect("a box");
    let mut left_rest_box = 0;
    for pose in &clip {
        for gains in [[0.0f32], [1.0]] {
            let d = bind
                .deform(&rig, &arm.surface, pose, &gains)
                .expect("current");
            let b = spheres.bounds(&d.joints).expect("bounds");
            for p in &d.positions {
                assert!(b.contains(*p), "{p:?} outside {b:?}");
            }
            for (a, x) in bind.attachments.iter().zip(&d.attachments) {
                assert!(b.holds(&Sphere {
                    centre: x.translation,
                    radius: a.radius,
                }));
            }
            if d.positions.iter().any(|p| !rest_box.contains(*p)) {
                left_rest_box += 1;
            }
        }
    }
    // The clip really moves the arm out of where it rests: the check is not empty.
    assert!(left_rest_box > 0);

    // The same holds for a repaired bind on the looped surface.
    let looped = fixture::arm_shaped(Shape {
        looped: true,
        bridged: false,
    });
    let State::StaleTopology { offer, .. } = topology::check(&bind, &rig, &looped.surface) else {
        panic!("stale");
    };
    let repaired = topology::repair(&bind, &rig, &looped.surface, &offer, &[]).expect("repairs");
    let spheres = JointSpheres::of(&repaired, &rig, &looped.surface);
    for pose in &clip {
        let d = repaired
            .deform(&rig, &looped.surface, pose, &[1.0])
            .expect("current");
        let b = spheres.bounds(&d.joints).expect("bounds");
        assert!(d.positions.iter().all(|p| b.contains(*p)));
    }
}
