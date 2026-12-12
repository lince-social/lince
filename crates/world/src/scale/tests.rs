//! Fixture B48's proofs: units rounded once, render units from root frames, relative poses
//! within 16 levels, measurements in their own frames, both routes travelled both ways without a
//! break and with stable selection, features drawn within a thousandth of their size, a second
//! view that changes nothing of the first, and no cost from empty extent.

use super::fixture::{self, NODE_HALF, NODE_LEVELS};
use super::frame::{Decimal, ElementKey, FrameKey, FramePose, Frames, PathError, Unit};
use super::route::{Report, ScaleRoute, WIDEN};
use super::unit::{FAR_UNITS, RenderUnit, far_factor};
use super::view::{self, patch_bounds, patch_code, patch_parts, surface};
use crate::coords;
use crate::math::{DVec3, Rng};
use crate::population::Pace;

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} against {b} (tolerance {tol})");
}

/// Whether `want` appears in `got` in order (other names may lie between).
fn in_order(got: &[&str], want: &[&str]) -> bool {
    let mut it = got.iter();
    want.iter().all(|w| it.any(|g| g == w))
}

fn names(r: &Report) -> Vec<&str> {
    r.views[0].units.iter().map(|(n, _)| n.as_str()).collect()
}

/// What every travelled step must show.
fn travelled_well(r: &Report) {
    let v = &r.views[0];
    assert_eq!(r.limits, 0, "{}", r.text());
    assert!(r.max_step < 0.5, "a break: {}", r.text());
    assert_eq!(v.selection_wrong, 0, "{}", r.text());
    assert!(v.worst_ratio < 1e-3, "M3.R5: {}", r.text());
    assert!(
        v.shift_px < 0.05,
        "a root change moved the picture: {}",
        r.text()
    );
    assert!(v.max_rows < 4_000, "{}", r.text());
    assert_eq!(v.frames, r.frames);
}

#[test]
fn units_are_exact_decimals_rounded_once() {
    assert_eq!(Decimal::new(1, -5).to_f64(), 1e-5);
    assert_eq!(Decimal::new(78_125, -11).to_f64(), 7.8125e-7);
    assert_eq!(Decimal::new(1, 3).to_f64(), 1_000.0);
    assert_eq!(fixture::node_unit(0).metres, 1_000.0);
    assert_eq!(fixture::node_unit(1).metres, 50.0);
    assert_eq!(fixture::node_unit(2).authored, Decimal::new(25, -1));
    assert_eq!(fixture::node_unit(2).metres, 2.5);
    assert_eq!(fixture::node_unit(NODE_LEVELS).metres, 7.8125e-7);
}

#[test]
fn a_views_unit_cell_and_near_plane_come_from_its_root_frame() {
    let (frames, fx) = fixture::build(1.0);
    for (_, f) in frames.iter() {
        let u = RenderUnit::of(f);
        assert_eq!(u.frame, f.key);
        assert_eq!(u.metres, f.unit.metres);
        assert_eq!(u.near_metres(), 0.5 * f.unit.metres);
        assert_eq!(u.cell_metres(), 64.0 * f.unit.metres);
    }
    let ball = RenderUnit::of(frames.get(fx.ball));
    close(ball.near_metres(), 5e-6, 1e-18);
    close(ball.cell_metres(), 6.4e-4, 1e-16);
    close(ball.units_per_metre(), 100_000.0, 1e-6);
    let fixed = RenderUnit::FIXED;
    close(fixed.near_metres(), 5e-3, 1e-15);
    close(fixed.units_per_metre(), 100.0, 1e-9);
    // Today's fixed unit reaches about 1.4·10⁹ m from its origin; the far structure is 4·10¹⁰ m
    // away. A root frame's own unit keeps every feature of the route above its smallest.
    assert!(fixed.cell_reach_metres() < 4.0e10);
    let leaf = RenderUnit::of(frames.get(fx.leaf));
    assert!(leaf.smallest_feature() < 2.0 * NODE_HALF * leaf.metres / 1_000.0);
    assert!(fixed.smallest_feature() > 2.0 * NODE_HALF * leaf.metres / 10.0);
    let die = RenderUnit::of(frames.get(fx.house));
    assert!(die.smallest_feature() < 7e-3);
    assert!(
        ball.text()
            .starts_with("10 µm (100,000 per metre), GPU cell 640 µm, near plane 5 µm")
    );
}

#[test]
fn the_error_bound_and_far_placement() {
    let house = RenderUnit {
        frame: FrameKey(1),
        authored: Decimal::new(1, -2),
        metres: 0.01,
    };
    // A 7 mm feature 6 m away in a 1 cm unit: within a thousandth of its size.
    assert!(house.error_metres(600.0, 0.61) < 7e-6);
    assert_eq!(far_factor(10.0), 1.0);
    assert_eq!(far_factor(FAR_UNITS), 1.0);
    assert_eq!(far_factor(FAR_UNITS * 8.0), 0.125);
}

#[test]
fn relative_poses_go_through_the_nearest_common_ancestor_within_sixteen_levels() {
    let (frames, fx) = fixture::build(1.0);
    assert_eq!(frames.path_len(fx.ball, fx.leaf), Some(13));
    assert!(frames.rel(fx.ball, fx.leaf).is_ok());
    // The die's frame is turned 0.4 rad in the table's and its unit is a hundredth of it.
    let r = frames.rel(fx.feature, fx.table).unwrap();
    let x = r.apply_vector(DVec3::X);
    close(x.length(), 0.01, 1e-15);
    close(x.y.atan2(x.x), 0.4, 1e-12);
    // There and back between neighbours.
    let back = frames.rel(fx.table, fx.feature).unwrap();
    let p = DVec3::new(123.0, -45.0, 6.0);
    assert!((back.apply(r.apply(p)) - p).length() < 1e-9);

    let mut f = Frames::new();
    let root = f.add(
        FrameKey(1),
        "0",
        None,
        Unit::metre(),
        FramePose::at(DVec3::ZERO),
        1.0,
    );
    let mut tip = root;
    for k in 1..=17u64 {
        tip = f.add(
            FrameKey(1 + k),
            "link",
            Some(tip),
            Unit::metre(),
            FramePose::at(DVec3::new(1.0, 0.0, 0.0)),
            1.0,
        );
    }
    assert_eq!(f.rel(tip, root), Err(PathError::TooDeep(17)));
    let sixteen = f.id(FrameKey(17)).unwrap();
    close(
        f.rel(sixteen, root).unwrap().apply(DVec3::ZERO).x,
        16.0,
        0.0,
    );
    let other = f.add(
        FrameKey(100),
        "other root",
        None,
        Unit::metre(),
        FramePose::at(DVec3::ZERO),
        1.0,
    );
    assert_eq!(f.rel(other, root), Err(PathError::Unrelated));
}

#[test]
fn the_ball_and_the_feature_measure_in_their_own_frames() {
    let r = ScaleRoute::open();
    let m = r.measures();
    close(m.ball_own, 0.04, 1e-6);
    close(m.ball_house, 0.04, 1e-6);
    close(m.die_own, 0.007, 1e-7);
    close(m.die_table, 0.007, 1e-7);
    let leaf_unit = fixture::node_unit(NODE_LEVELS).metres;
    close(m.leaf_own, 2.0 * NODE_HALF * leaf_unit, 1e-10);
    assert!(
        r.measures_text()
            .starts_with("Measured in their own frames")
    );
}

#[test]
fn ellipsoid_patches_bound_their_surface() {
    let radii = DVec3::new(fixture::A, fixture::A, fixture::B);
    let mut rng = Rng::new(0x019a);
    for code in [
        patch_code(0, 0, 0, 0),
        patch_code(4, 3, 5, 2),
        patch_code(5, 12, 4000, 17),
        patch_code(2, 22, (1 << 22) - 1, 9),
    ] {
        let (face, level, i, j) = patch_parts(code);
        assert_eq!(patch_code(face, level, i, j), code);
        let (c, r, e) = patch_bounds(radii, code);
        assert!(e >= 0.0 && r > e);
        let size = 2.0 / (1u64 << level) as f64;
        for _ in 0..200 {
            let s = -1.0 + size * (i as f64 + rng.f32() as f64);
            let t = -1.0 + size * (j as f64 + rng.f32() as f64);
            let p = surface(radii, face as usize, s, t);
            assert!(
                (p - c).length() <= r,
                "patch {code:x}: a point outside its sphere"
            );
        }
    }
}

/// The completion check's first part: both routes, inward and outward, with stable selection;
/// the render unit follows the frame the camera is in; features within a thousandth of their size.
#[test]
fn both_routes_both_ways_keep_selection_precision_and_continuity() {
    let mut r = ScaleRoute::open();
    let before = r.measures();
    let fx = r.fixture.clone();

    let mut heard: Vec<String> = Vec::new();
    let legs = r.inward_legs();
    let inward = r.travel("Inward", &legs, Pace::Unpaced, &mut |t: &str| {
        heard.push(t.to_string())
    });
    travelled_well(&inward);
    assert!(
        in_order(
            &names(&inward),
            &["space", "ellipsoid", "site", "house", "table", "ball"]
        ),
        "{:?}",
        names(&inward)
    );
    assert_eq!(heard.len() as u32, inward.views[0].switches);
    assert!(
        heard
            .last()
            .is_some_and(|t| t.starts_with("ball frame: 10 µm"))
    );
    assert!(
        inward.views[0].selected > 0,
        "the ball and the die were drawn"
    );
    assert!(inward.views[0].probed > 0);
    let (root, unit) = r.unit(0);
    assert_eq!(root, fx.ball);
    close(unit.near_metres(), 5e-6, 1e-18);

    let legs = r.far_legs();
    let far = r.travel("Far", &legs, Pace::Unpaced, &mut |_: &str| {});
    travelled_well(&far);
    let mut want = vec!["ball", "table", "house", "site", "ellipsoid", "space"];
    let levels: Vec<String> = (0..=NODE_LEVELS).map(|l| format!("node {l}")).collect();
    want.extend(levels.iter().map(String::as_str));
    assert!(in_order(&names(&far), &want), "{:?}", names(&far));
    assert_eq!(r.unit(0).0, fx.leaf);
    close(
        r.unit(0).1.near_metres(),
        0.5 * fixture::node_unit(NODE_LEVELS).metres,
        1e-20,
    );
    assert!(
        r.picture(0).entry(fx.leaf_element).is_some(),
        "the far cube is drawn"
    );

    let legs = r.return_legs();
    let back = r.travel("Back", &legs, Pace::Unpaced, &mut |_: &str| {});
    travelled_well(&back);
    assert!(in_order(&names(&back), &["node 7", "space", "ball"]));
    assert_eq!(r.unit(0).0, fx.ball);

    let legs = r.outward_legs();
    let out = r.travel("Outward", &legs, Pace::Unpaced, &mut |_: &str| {});
    travelled_well(&out);
    assert!(in_order(
        &names(&out),
        &["ball", "table", "house", "site", "ellipsoid", "space"]
    ));
    assert_eq!(r.unit(0).0, fx.space);

    // The selection never changed and measures as before.
    assert_eq!(r.selection, vec![fx.ball_element, fx.die]);
    assert_eq!(r.measures(), before);
    assert!(out.text().starts_with("Outward: 180 frames"));
}

/// The completion check's second part (its timing is the showcase's): widening the empty outer
/// extent a thousand times changes no active row, byte or draw list in any frame.
#[test]
fn widening_the_empty_extent_a_thousand_times_changes_no_row_byte_or_draw() {
    let c = ScaleRoute::compare_extents();
    assert_eq!(c.frames, 1_140);
    assert!(c.rows_equal && c.bytes_equal && c.lists_equal);
    assert_eq!(c.narrow.views[0].per_frame, c.wide.views[0].per_frame);
    let wide = ScaleRoute::open_with(WIDEN);
    close(
        wide.frames.get(wide.fixture.space).reach,
        fixture::SPACE_REACH * WIDEN,
        0.0,
    );
}

/// The completion check's third part: a second view at the far structure keeps its own render
/// unit and near plane, and neither changes the other's picture.
#[test]
fn a_second_view_keeps_its_own_unit_and_changes_nothing_of_the_first() {
    let mut r = ScaleRoute::open();
    let legs = r.inward_legs();
    r.travel("Inward", &legs, Pace::Unpaced, &mut |_: &str| {});
    let rep = r.second_view("Opened a second view", 10, Pace::Unpaced);
    let (r1, u1) = r.unit(0);
    let (r2, u2) = r.unit(1);
    assert_eq!(r1, r.fixture.ball);
    assert_eq!(r2, r.fixture.leaf);
    assert!(u1.near_metres() > 6.0 * u2.near_metres());
    let note = &rep.notes[0];
    assert!(note.contains("identical to 10 frames alone"), "{note}");
    assert!(note.contains("identical to the one drawn alone"), "{note}");
    assert!(rep.text().starts_with("Opened a second view"));
    assert!(rep.views[1].worst_ratio < 1e-3);

    // Check what crosses the Stage boundary as well as the route's own digest.
    let submit = |route: &ScaleRoute, k| {
        super::render::Layer::default().snapshot(
            route.picture(k),
            &route.frames,
            route.lens,
            |key| route.selection.contains(&key),
        )
    };
    let first = submit(&r, 0);
    let second = submit(&r, 1);
    for (image, unit) in [(&first, u1), (&second, u2)] {
        assert!(!image.instances.is_empty());
        assert_eq!(image.metres_per_unit, unit.metres);
        assert_eq!(
            f64::from(image.near) * image.metres_per_unit,
            unit.near_metres()
        );
    }
    r.orbit_second("Orbited the distant structure");
    assert!(submit(&r, 0) == first);
    let moved = submit(&r, 1);
    assert_ne!(moved.projection, second.projection);
    assert_eq!(
        (moved.metres_per_unit, moved.near),
        (second.metres_per_unit, second.near)
    );
}

/// A view whose camera relates to no frame of its root draws nothing rather than guessing.
#[test]
fn a_root_unrelated_to_the_camera_draws_nothing() {
    let (mut frames, fx) = fixture::build(1.0);
    let lone = frames.add(
        FrameKey(7),
        "lone",
        None,
        Unit::metre(),
        FramePose::at(DVec3::ZERO),
        10.0,
    );
    let cam = view::CameraPose {
        frame: fx.ball,
        pos: DVec3::new(0.0, 0.0, 2_200.0),
        forward: -DVec3::Z,
        up: DVec3::Y,
    };
    let mut pic = view::Picture::new(lone);
    let mut scratch = view::Scratch::default();
    view::draw(
        &frames,
        &cam,
        lone,
        view::Lens::default(),
        &mut scratch,
        &mut pic,
    );
    assert!(!pic.ok && pic.drawn.is_empty());
    assert_eq!(view::choose_root(&frames, lone, &cam), fx.ball);
}

/// Seen from the far cube, the structure's root cube is about 10¹² render units away: it is drawn
/// at the far distance, in its own direction and with its own angular size.
#[test]
fn far_content_keeps_its_direction_and_angular_size() {
    let (frames, fx) = fixture::build(1.0);
    let lens = view::Lens::default();
    let to_leaf = frames.rel(fx.structure, fx.leaf).unwrap();
    let target = to_leaf.apply(DVec3::ZERO);
    let pos = DVec3::new(-0.4, 0.6, 0.7).normalize_or_zero() * 1_200.0;
    let cam = view::CameraPose {
        frame: fx.leaf,
        pos,
        forward: (target - pos).normalize_or_zero(),
        up: DVec3::Z,
    };
    let mut pic = view::Picture::new(fx.leaf);
    let mut scratch = view::Scratch::default();
    view::draw(&frames, &cam, fx.leaf, lens, &mut scratch, &mut pic);
    assert!(pic.ok);
    let key = ElementKey {
        frame: frames.get(fx.structure).key,
        index: 0,
    };
    let d = pic.entry(key).expect("the root cube is drawn");
    assert!(d.far && pic.stats.far > 0);
    let px = pic.pixel(d, lens).expect("in front of the camera");
    assert!(px[0].abs() < 0.5 && px[1].abs() < 0.5, "{px:?}");
    let rel = coords::rel(d.cell, d.off, pic.view.0, pic.view.1).as_dvec3();
    let truth = NODE_HALF * to_leaf.scale / (target - pos).length();
    let drawn = NODE_HALF * d.scale as f64 / rel.length();
    close(drawn, truth, 1e-6 * truth);
}
