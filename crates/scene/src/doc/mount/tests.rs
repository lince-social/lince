//! Stage 022's completion checks on the document: a Sand placed against the plane chart of a
//! wall's face, the wall turned, removed and repaired from the retained pose, and triangulated
//! again with the mount kept at its place on the face.

use super::super::surface::{BACK, FRONT, Fate, same_faces, split_face};
use super::super::{DocOp, apply_all, inverses, to_degrees};
use super::*;

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// The fixture with the Sand mounted on the wall's front face from where it stands.
fn mounted() -> (Document, WallAndSand, Mount) {
    let (mut doc, ids) = wall_and_sand();
    let surface = wall_surface(1);
    let pose = doc.frame(ids.sand).expect("placed");
    let mount = mount_at(&doc, &pose, ids.wall, &surface, FRONT).expect("on the front");
    DocOp::Mount {
        slot: ids.sand,
        from: None,
        to: Some(mount),
    }
    .apply(&mut doc)
    .expect("mounted");
    (doc, ids, mount)
}

/// The Sand placed against the wall's front face keeps where it stood, as two coordinates on
/// the face's plane, an offset along its normal and a side.
#[test]
fn a_sand_is_placed_against_the_local_frame_of_a_face() {
    let (doc, ids, mount) = mounted();
    assert_eq!(mount.face, FRONT);
    assert!(
        near(mount.at[0], 0.3) && near(mount.at[1], 0.2),
        "{:?}",
        mount.at
    );
    assert!(near(mount.offset, 0.01));
    assert_eq!(mount.side, Side::Front);
    assert!(near(mount.turn, 0.0));
    assert_eq!(mount.revision, 1);
    assert!(mount.attached);
    assert!(close(
        doc.frame(ids.sand).expect("framed").metres(),
        SAND_AT
    ));
    assert_eq!(doc.mounted_on(ids.wall), vec![ids.sand]);
    assert!(doc.validate().is_ok());

    // An item turned about the face's normal keeps its turn.
    let (doc, ids) = wall_and_sand();
    let turned = doc
        .frame(ids.sand)
        .expect("placed")
        .turned_to(from_degrees([0.0, 0.0, 30.0]));
    let m = mount_at(&doc, &turned, ids.wall, &wall_surface(1), FRONT).expect("on the front");
    assert!(near(m.turn, 30.0), "{}", m.turn);
    assert!(close(to_degrees(m.local().rotation), [0.0, 0.0, 30.0]));

    // Behind the front face it is on the back side, at the same point.
    let behind = Pose::at([0.3, 1.2, -2.2].map(Coordinate::binary));
    let m = mount_at(&doc, &behind, ids.wall, &wall_surface(1), FRONT).expect("its foot");
    assert_eq!(m.side, Side::Back);
    assert!(near(m.offset, 0.25), "{}", m.offset);
    let at = doc.frame(ids.wall).expect("placed").compose(&m.local());
    assert!(close(at.metres(), [0.3, 1.2, -2.2]));

    // Beyond the face's edge there is no foot on it.
    let beside = Pose::at([3.0, 1.2, -1.94].map(Coordinate::binary));
    assert_eq!(
        mount_at(&doc, &beside, ids.wall, &wall_surface(1), FRONT),
        Err(MountError::Unresolved(Unresolved::NotOnFace))
    );
}

/// Turning the support carries the mount: the Sand's pose follows through the support's frame
/// while the mount itself, the local attachment, is unchanged.
#[test]
fn turning_the_support_carries_the_mount() {
    let (mut doc, ids, mount) = mounted();
    let from = doc.placements[&ids.wall].pose;
    let to = from.turned_to(from_degrees([0.0, 90.0, 0.0]));
    DocOp::Move {
        slot: ids.wall,
        from,
        to,
    }
    .apply(&mut doc)
    .expect("turned");
    assert_eq!(
        doc.placements[&ids.sand].mount,
        Some(mount),
        "kept as written"
    );
    let pose = doc.frame(ids.sand).expect("framed");
    assert!(
        close(pose.metres(), [0.06, 1.2, -2.3]),
        "{:?}",
        pose.metres()
    );
    // A quarter turn about Y: the Sand now faces along +X, as the wall's front does.
    assert!(close(
        rotate(pose.rotation, [0.0, 0.0, 1.0]),
        [1.0, 0.0, 0.0]
    ));
    assert!(close(
        doc.mounted_pose(&mount).expect("resolved").metres(),
        pose.metres()
    ));
    // Detached there, the mount still knows where its support stood.
    let stood = mount.detached(pose).support_pose();
    assert!(close(stood.metres(), WALL_AT));
    assert!(close(
        rotate(stood.rotation, [0.0, 0.0, 1.0]),
        [1.0, 0.0, 0.0]
    ));
}

/// Completion check 1, on the document: the support cannot be removed under an attached mount.
/// Detached first, keeping its last pose, it is removed; the Sand stays where it was with its
/// content, and a repair onto a new wall's face from that retained pose puts it back on the face
/// where it stood. Each edit undoes.
#[test]
fn removing_the_support_leaves_a_mount_to_repair_from_its_retained_pose() {
    let (mut doc, ids, mount) = mounted();
    let wall = doc.placements[&ids.wall].clone();
    assert_eq!(
        DocOp::Remove {
            slot: ids.wall,
            was: wall.clone(),
        }
        .apply(&mut doc),
        Err(DocError::InUse(ids.wall.pid()))
    );
    let last = doc.frame(ids.sand).expect("framed");
    let remove = vec![
        DocOp::Mount {
            slot: ids.sand,
            from: Some(mount),
            to: Some(mount.detached(last)),
        },
        DocOp::Remove {
            slot: ids.wall,
            was: wall.clone(),
        },
    ];
    let undo = inverses(&remove);
    apply_all(&mut doc, &remove).expect("removed");
    assert!(doc.validate().is_ok());
    assert!(
        close(doc.frame(ids.sand).expect("framed").metres(), last.metres()),
        "its last pose"
    );
    assert_eq!(
        doc.placements[&ids.sand].record,
        Some(ids.content),
        "the same content"
    );
    assert!(doc.mounted_on(ids.wall).is_empty());

    // A new wall where the old one stood; the nearest face is suggested, the repair applied.
    let again = SlotId::generate();
    let place = vec![DocOp::Place {
        slot: again,
        placement: Placement::new(ids.wall_part, wall.pose),
    }];
    let unplace = inverses(&place);
    apply_all(&mut doc, &place).expect("placed again");
    let surface = wall_surface(1);
    let retained = doc.placements[&ids.sand].mount.expect("kept");
    assert!(!retained.attached);
    let (support, face) = nearest_face(&doc, &retained.last, &[(again, &surface)]).expect("a face");
    assert_eq!((support, face), (again, FRONT));
    let repaired = mount_at(&doc, &retained.last, support, &surface, face).expect("repaired");
    assert!(near(repaired.at[0], 0.3) && near(repaired.at[1], 0.2));
    assert!(near(repaired.offset, 0.01));
    assert!(near(repaired.turn, 0.0));
    let repair = vec![DocOp::Mount {
        slot: ids.sand,
        from: Some(retained),
        to: Some(repaired),
    }];
    let unrepair = inverses(&repair);
    apply_all(&mut doc, &repair).expect("repair applies");
    assert!(close(
        doc.frame(ids.sand).expect("framed").metres(),
        last.metres()
    ));
    assert_eq!(doc.mounted_on(again), vec![ids.sand]);
    assert!(doc.validate().is_ok());

    apply_all(&mut doc, &unrepair).expect("repair undone");
    apply_all(&mut doc, &unplace).expect("new wall undone");
    apply_all(&mut doc, &undo).expect("removal undone");
    assert_eq!(doc.placements[&ids.sand].mount, Some(mount));
    assert_eq!(doc.placements[&ids.wall], wall);
}

/// Completion check 2: the wall triangulated again keeps the mount at its place on the face,
/// through the face's identity, not a triangle's index; a split face gives it to the half that
/// holds its point; a removed face leaves it unresolved.
#[test]
fn a_retriangulated_wall_keeps_the_mount_where_it_was_on_the_face() {
    let (doc, ids, mount) = mounted();
    let (coarse, fine) = (wall_surface(1), wall_surface(2));
    assert_eq!((coarse.triangles.len(), fine.triangles.len()), (12, 192));
    let before = doc.frame(ids.sand).expect("framed");
    let moved = remap(&mount, &fine, &same_faces(&coarse, &fine)).expect("followed");
    assert_eq!(moved.face, FRONT);
    assert_eq!(moved.revision, 2);
    assert!(near(moved.at[0], mount.at[0]) && near(moved.at[1], mount.at[1]));
    assert!(near(moved.turn, mount.turn));
    let after = doc.mounted_pose(&moved).expect("resolved");
    assert!(close(after.metres(), before.metres()));
    assert!(close(
        to_degrees(after.rotation),
        to_degrees(before.rotation)
    ));

    // The same triangle index and weights in the new triangulation are elsewhere.
    let point = mount.chart.point(mount.at, 0.0);
    let (index, w) = coarse.barycentric(point).expect("on the face");
    let by_index = fine.at_barycentric(index, w).expect("an index");
    assert!(!close(by_index, point), "a triangle index is not durable");

    let (split, correspondence) =
        split_face(&fine, FRONT, [FaceId(7), FaceId(8)], 3).expect("split");
    let half = remap(&moved, &split, &correspondence).expect("the right half");
    assert_eq!(half.face, FaceId(8));
    assert!(close(
        doc.mounted_pose(&half).expect("resolved").metres(),
        before.metres()
    ));

    let mut gone = same_faces(&fine, &fine);
    gone.insert(FRONT, Fate::Removed);
    assert_eq!(remap(&moved, &fine, &gone), Err(Unresolved::FaceRemoved));
    let mut unclear = same_faces(&fine, &fine);
    unclear.insert(FRONT, Fate::Ambiguous);
    assert_eq!(remap(&moved, &fine, &unclear), Err(Unresolved::Ambiguous));
    let mut wrong = same_faces(&fine, &fine);
    wrong.insert(FRONT, Fate::Merged(BACK));
    assert_eq!(
        remap(&moved, &fine, &wrong),
        Err(Unresolved::NotOnFace),
        "a face that does not hold its point is never taken"
    );
}

#[test]
fn a_mount_refuses_a_frame_parent_a_cycle_and_a_stale_edit() {
    let (mut doc, ids, mount) = mounted();
    assert_eq!(
        DocOp::Reparent {
            slot: ids.sand,
            from: None,
            to: Some(ids.wall),
        }
        .apply(&mut doc),
        Err(DocError::Invalid("a mounted placement has no frame parent"))
    );
    let on_the_sand = Mount {
        support: ids.sand,
        last: doc.frame(ids.wall).expect("placed"),
        ..mount
    };
    assert_eq!(
        DocOp::Mount {
            slot: ids.wall,
            from: None,
            to: Some(on_the_sand),
        }
        .apply(&mut doc),
        Err(DocError::Cycle(ids.wall.pid()))
    );
    assert_eq!(
        DocOp::Mount {
            slot: ids.sand,
            from: None,
            to: None,
        }
        .apply(&mut doc),
        Err(DocError::Changed(ids.sand.pid()))
    );
    let mut below = mount;
    below.offset = -1.0;
    assert!(matches!(
        DocOp::Mount {
            slot: ids.sand,
            from: Some(mount),
            to: Some(below),
        }
        .apply(&mut doc),
        Err(DocError::Invalid(_))
    ));
    let unmount = DocOp::Mount {
        slot: ids.sand,
        from: Some(mount),
        to: None,
    };
    let inverse = unmount.apply(&mut doc).expect("unmounted");
    assert_eq!(inverse, unmount.inverse());
    assert!(close(
        doc.frame(ids.sand).expect("framed").metres(),
        SAND_AT
    ));
}
