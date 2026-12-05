//! Stage 028's walls: a measured opening seen from both sides, a length change that keeps the
//! untouched faces and re-triangulates inside the frame, exact typed lengths, the solid blocks
//! and appearance.

use super::*;
use crate::doc::surface::{Chart, Fate, same_faces};

/// The east part of stage 023's dividing wall: 3.4 m long, 2.6 m high, 0.3 m thick.
fn dividing() -> Wall {
    Wall::new(Length::mm(3_400), Length::mm(2_600), Length::mm(300)).expect("wall")
}

/// The dividing wall with a 1.2 × 1.2 m opening 1 m from its start, its sill 0.9 m up.
fn with_window() -> (Wall, FeatureId) {
    dividing()
        .with_opening(
            Length::mm(1_000),
            Length::mm(900),
            Length::mm(1_200),
            Length::mm(1_200),
        )
        .expect("opening")
}

fn corners(s: &Surface, t: &Triangle) -> [[f64; 3]; 3] {
    t.corners.map(|i| s.vertices[i as usize])
}

/// The area of face `face`'s triangles and their summed normal (area-weighted).
fn area(s: &Surface, face: FaceId) -> (f64, [f64; 3]) {
    let mut sum = [0.0; 3];
    let mut total = 0.0;
    for t in s.triangles.iter().filter(|t| t.face == face) {
        let [a, b, c] = corners(s, t);
        let n = cross(sub(b, a), sub(c, a));
        total += dot(n, n).sqrt() / 2.0;
        for k in 0..3 {
            sum[k] += n[k];
        }
    }
    (total, sum)
}

/// The corners of face `face`'s triangles, in order.
fn face_triangles(s: &Surface, face: FaceId) -> Vec<[[f64; 3]; 3]> {
    s.triangles
        .iter()
        .filter(|t| t.face == face)
        .map(|t| corners(s, t))
        .collect()
}

const FRONT: Role = Role::Front;

/// Two charts within a picometre: a chart does not depend on the triangulation.
fn same_chart(a: Chart, b: Chart) -> bool {
    let a = a.origin.into_iter().chain(a.u).chain(a.v);
    let b = b.origin.into_iter().chain(b.u).chain(b.v);
    a.zip(b).all(|(x, y)| (x - y).abs() < 1e-12)
}

#[test]
fn a_measured_opening_is_a_hole_seen_from_both_sides() {
    let (wall, id) = with_window();
    assert_eq!(id, FeatureId(1));
    assert_eq!(wall.next, FeatureId(2));
    let o = wall.opening(id).expect("opening");
    assert_eq!(o.width.to_string(), "1.2 m");
    let s = wall.surface(1).expect("surface");
    let faces: Vec<u32> = s.faces().into_iter().map(|f| f.0).collect();
    assert_eq!(faces, vec![1, 2, 3, 4, 5, 6, 23, 24, 25, 26]);
    assert_eq!(s.name(face_id(id, Role::LeftJamb)), "Opening 1 left jamb");
    // The front and back are the profile less the hole, each wound about its outward normal.
    let wall_face = |r: Role| face_id(FeatureId(0), r);
    for (role, sign) in [(Role::Front, 1.0), (Role::Back, -1.0)] {
        let (a, n) = area(&s, wall_face(role));
        assert!((a - (3.4 * 2.6 - 1.2 * 1.2)).abs() < 1e-9, "{role:?}: {a}");
        assert!(n[2] * sign > 0.0 && n[0].abs() < 1e-9 && n[1].abs() < 1e-9);
        for t in s.triangles.iter().filter(|t| t.face == wall_face(role)) {
            let [a, b, c] = corners(&s, t);
            let centre = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0];
            assert!(!inside(&o.rect(), centre), "no triangle in the hole");
            let own = cross(sub(b, a), sub(c, a));
            assert!(own[2] * sign > 0.0, "every triangle faces out");
        }
    }
    for (role, normal) in [
        (Role::LeftJamb, [1.0, 0.0, 0.0]),
        (Role::RightJamb, [-1.0, 0.0, 0.0]),
        (Role::Sill, [0.0, 1.0, 0.0]),
        (Role::Head, [0.0, -1.0, 0.0]),
    ] {
        let (a, n) = area(&s, face_id(id, role));
        assert!((a - 1.2 * 0.3).abs() < 1e-9, "{role:?}: {a}");
        assert!(dot(n, normal) > 0.0, "{role:?} faces into the hole");
    }

    // From the first room (in front) and from the second (behind): through the opening nothing
    // of the wall is met; beside it, the front from the front and the back from behind; aimed
    // at the opening's edge from in front, its left jamb.
    let through_front = hit(&s, [1.6, 1.5, 2.0], [0.0, 0.0, -1.0]);
    assert_eq!(through_front, None);
    assert_eq!(hit(&s, [1.6, 1.5, -2.0], [0.0, 0.0, 1.0]), None);
    let (d, face) = hit(&s, [0.5, 1.5, 2.0], [0.0, 0.0, -1.0]).expect("the front");
    assert_eq!(face, wall_face(FRONT));
    assert!((d - 1.85).abs() < 1e-9);
    let (d, face) = hit(&s, [0.5, 1.5, -2.0], [0.0, 0.0, 1.0]).expect("the back");
    assert_eq!(face, wall_face(Role::Back));
    assert!((d - 1.85).abs() < 1e-9);
    let dir = {
        let d = [-0.6f64, 0.0, -2.0];
        let l = dot(d, d).sqrt();
        d.map(|v| v / l)
    };
    let (_, face) = hit(&s, [1.6, 1.5, 2.0], dir).expect("the jamb");
    assert_eq!(face, face_id(id, Role::LeftJamb));
    // Before the opening the same sight line meets the front.
    let plain = dividing().surface(1).expect("surface");
    assert_eq!(
        hit(&plain, [1.6, 1.5, 2.0], [0.0, 0.0, -1.0]).map(|h| h.1),
        Some(wall_face(FRONT))
    );
    // Removing the opening gives the plain wall back, its next id kept.
    let back = wall.without_opening(id).expect("removed");
    assert!(back.openings.is_empty());
    assert_eq!(back.next, FeatureId(2));
    assert_eq!(
        wall.without_opening(FeatureId(9)),
        Err(WallError::NoOpening(FeatureId(9)))
    );
}

#[test]
fn lengthening_keeps_untouched_faces_and_retriangulates_inside_the_frame() {
    let (wall, id) = with_window();
    let before = wall.surface(1).expect("surface");
    let longer = wall.with_length(Length::mm(4_000)).expect("longer");
    assert_eq!(
        longer.openings, wall.openings,
        "the opening stays where it was"
    );
    let after = longer.surface(2).expect("surface");
    assert_eq!(after.faces(), before.faces(), "every face keeps its id");
    assert_eq!(after.names, before.names);
    assert!(
        same_faces(&before, &after)
            .values()
            .all(|f| *f == Fate::Unchanged)
    );
    // The faces the edit did not touch keep their very triangles: the reveals and the start.
    for role in [Role::LeftJamb, Role::RightJamb, Role::Sill, Role::Head] {
        let f = face_id(id, role);
        assert_eq!(
            face_triangles(&after, f),
            face_triangles(&before, f),
            "{role:?}"
        );
    }
    let start = face_id(FeatureId(0), Role::Start);
    assert_eq!(
        face_triangles(&after, start),
        face_triangles(&before, start)
    );
    // The end moved with the length.
    let end = face_id(FeatureId(0), Role::End);
    assert!(
        face_triangles(&after, end)
            .iter()
            .flatten()
            .all(|p| (p[0] - 4.0).abs() < 1e-12)
    );
    // The wall re-triangulated inside its frame: every vertex in the profile's box, the front
    // the new profile less the hole, its chart unchanged, the new part on the front.
    for p in &after.vertices {
        assert!(
            (-1e-12..=4.0 + 1e-12).contains(&p[0])
                && (-1e-12..=2.6 + 1e-12).contains(&p[1])
                && (-0.15 - 1e-12..=0.15 + 1e-12).contains(&p[2]),
            "{p:?}"
        );
    }
    let front = face_id(FeatureId(0), FRONT);
    let (a, _) = area(&after, front);
    assert!((a - (4.0 * 2.6 - 1.44)).abs() < 1e-9, "{a}");
    assert!(same_chart(
        after.chart(front).expect("flat"),
        before.chart(front).expect("flat")
    ));
    assert!(after.contains(front, [3.8, 1.0, 0.15]));
    assert!(!before.contains(front, [3.8, 1.0, 0.15]));
    assert!(!after.contains(front, [1.6, 1.5, 0.15]), "the hole");

    // A length that would cut the opening is refused; nothing changes.
    assert_eq!(
        wall.with_length(Length::mm(2_000)),
        Err(WallError::OutOfFrame(id))
    );
    assert_eq!(
        wall.with_opening(
            Length::mm(2_000),
            Length::mm(900),
            Length::mm(500),
            Length::mm(500)
        ),
        Err(WallError::Overlap(id, FeatureId(2)))
    );
    assert_eq!(
        wall.with_opening(
            Length::mm(5),
            Length::mm(900),
            Length::mm(500),
            Length::mm(500)
        ),
        Err(WallError::OutOfFrame(FeatureId(2)))
    );
    assert_eq!(
        Wall::new(Length(0), Length::mm(2_600), Length::mm(300)),
        Err(WallError::Dimension)
    );
}

#[test]
fn lengths_are_typed_exactly() {
    assert_eq!(Length::parse("2.4"), Some(Length(2_400_000)));
    assert_eq!(Length::parse("0.035"), Some(Length(35_000)));
    assert_eq!(Length::parse(".5"), Some(Length(500_000)));
    assert_eq!(Length::parse("3."), Some(Length(3_000_000)));
    assert_eq!(Length::parse(" 1.000001 "), Some(Length(1_000_001)));
    for bad in ["", ".", "1.2345678", "-1", "1,2", "2 m", "1e3"] {
        assert_eq!(Length::parse(bad), None, "{bad:?}");
    }
    assert_eq!(Length(2_400_000).to_string(), "2.4 m");
    assert_eq!(Length(35_000).to_string(), "0.035 m");
    assert_eq!(Length::mm(3_000).to_string(), "3 m");
    assert_eq!(
        role_of(face_id(FeatureId(3), Role::Sill)),
        Some((FeatureId(3), Role::Sill))
    );
    assert_eq!(role_of(FaceId(0)), None);
}

#[test]
fn the_solid_blocks_cover_the_wall_less_its_openings() {
    let (wall, _) = with_window();
    let blocks = wall.blocks();
    assert_eq!(blocks.len(), 4, "{blocks:?}");
    let volume: f64 = blocks.iter().map(|(_, h)| 8.0 * h[0] * h[1] * h[2]).sum();
    assert!((volume - (3.4 * 2.6 - 1.44) * 0.3).abs() < 1e-9, "{volume}");
    let hole = [1.0, 0.9, 2.2, 2.1];
    for (c, h) in &blocks {
        let r = [c[0] - h[0], c[1] - h[1], c[0] + h[0], c[1] + h[1]];
        let overlaps = r[0] < hole[2] - 1e-12
            && hole[0] < r[2] - 1e-12
            && r[1] < hole[3] - 1e-12
            && hole[1] < r[3] - 1e-12;
        assert!(!overlaps, "{r:?}");
    }
    assert_eq!(dividing().blocks().len(), 1);
}

#[test]
fn appearance_is_kept_beside_the_geometry() {
    let (wall, _) = with_window();
    let smooth = wall.with_appearance(Appearance {
        shading: Shading::Smooth,
        colour: [90, 120, 160, 255],
    });
    assert_eq!(smooth.surface(1), wall.surface(1));
    assert_eq!(smooth.appearance.shading.name(), "smooth");
    assert_ne!(smooth, wall);
}
