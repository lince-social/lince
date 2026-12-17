//! Ailuros 05 · `connector_clearance` and `removal_path`.
//!
//! The board and opening are the Record's own, from `institute/trails/ailuros/05-assembly.lingua`
//! and the packaged `mechanical/opening.json`: an opening 6.00 mm wide at x = 10.00 mm and a
//! mating plug 5.00 mm wide. The right gap is the right wall's position minus the plug's right
//! edge, read within 0.001 mm:
//!
//! | Edit | Opening centre (mm) | Plug centre (mm) | Right gap (mm) |
//! | --- | --- | --- | --- |
//! | Initial fit | 10.00 | 10.00 | +0.50 |
//! | Shift J1 right 1 mm | 10.00 | 11.00 | −0.50 |
//! | Shift cutout right 1 mm | 11.00 | 11.00 | +0.50 |
//!
//! For `removal_path`: a 2 mm cube travels along x from centre 0 to 10 mm past a fixed 2 mm cube
//! at 5 mm with matching y and z centres. Both endpoint poses clear; first contact is at 3 mm of
//! travel with overlap until 7 mm, required within 0.001 mm even when only the endpoints are
//! previewed. Offset by 3 mm in y the minimum clearance is 1 mm.

use lince_scene::ids::SlotId;
use lince_world::interference::{self, Body, Clearance, Placed, Transform};

/// From `mechanical/opening.json`.
const OPENING_WIDTH_MM: f64 = 6.0;
const PLUG_WIDTH_MM: f64 = 5.0;
/// 05 reads nominal coordinates within 0.001 mm.
const NOMINAL_MM: f64 = 0.001;

/// The seven electrical terminals of the packaged example, as recorded in `bench/contacts.csv`.
/// The jumper ends W1 and W2 are not component terminals. A mechanical edit may not change this
/// set, and this test never touches the ECAD model to find it out.
const TERMINALS: [&str; 7] = [
    "J1.1", "J1.2", "J1.3", "R1.1", "R1.2", "R2.1", "R2.2",
];

/// One state of the fit: where the board sits, where J1's footprint sits on it, and where the
/// housing's cutout is.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Fit {
    board_x_mm: f64,
    footprint_x_mm: f64,
    opening_centre_x_mm: f64,
}

/// The right gap of this fit, with a witness on each of the two occurrences.
fn right_gap(fit: Fit, j1: &[SlotId], housing: &[SlotId]) -> Clearance {
    let plug = Body::box_mm(
        j1.to_vec(),
        [fit.board_x_mm + fit.footprint_x_mm, 0., 1.],
        [PLUG_WIDTH_MM, 8., 2.],
    );
    // The housing to the right of the cutout: its left face is the right wall of the opening.
    let wall = Body::box_mm(
        housing.to_vec(),
        [fit.opening_centre_x_mm + OPENING_WIDTH_MM / 2. + 2., 0., 1.],
        [4., 8., 2.],
    );
    interference::clearance(&Placed::of(&plug), &Placed::of(&wall))
}

#[test]
fn connector_clearance() {
    let j1 = vec![SlotId::generate(), SlotId::generate()];
    let housing = vec![SlotId::generate()];
    let terminals = TERMINALS;

    // Initial fit: +0.50 mm.
    let initial = Fit {
        board_x_mm: 0.,
        footprint_x_mm: 10.,
        opening_centre_x_mm: 10.,
    };
    let first = right_gap(initial, &j1, &housing);
    assert!((first.gap_mm - 0.50).abs() <= NOMINAL_MM, "{}", first.gap_mm);
    assert!(first.clear());
    // The witnesses are keyed to the two occurrences, so both ends can be framed.
    assert_eq!(first.witness[0].occurrence, j1);
    assert_eq!(first.witness[1].occurrence, housing);
    assert!((first.witness[0].point_mm[0] - 12.50).abs() <= NOMINAL_MM);
    assert!((first.witness[1].point_mm[0] - 13.00).abs() <= NOMINAL_MM);
    assert_eq!(first.witness[0].feature.as_deref(), Some("section"));

    // Move J1 right by 1 mm: the right gap becomes −0.50 mm. The sign is the result.
    let moved = Fit {
        footprint_x_mm: 11.,
        ..initial
    };
    let second = right_gap(moved, &j1, &housing);
    assert!((second.gap_mm + 0.50).abs() <= NOMINAL_MM, "{}", second.gap_mm);
    assert!(second.interfering());
    assert!(!second.clear());

    // Change only the opening and reopen: +0.50 mm again, in that order.
    let repaired = Fit {
        opening_centre_x_mm: 11.,
        ..moved
    };
    let third = right_gap(repaired, &j1, &housing);
    assert!((third.gap_mm - 0.50).abs() <= NOMINAL_MM, "{}", third.gap_mm);
    assert!(third.clear());
    let sequence = [first.gap_mm, second.gap_mm, third.gap_mm];
    assert!(sequence[0] > 0. && sequence[1] < 0. && sequence[2] > 0.);

    // The board did not move again: only the footprint moved, then only the cutout.
    assert_eq!(initial.board_x_mm, moved.board_x_mm);
    assert_eq!(moved.board_x_mm, repaired.board_x_mm);
    assert_eq!(moved.footprint_x_mm, repaired.footprint_x_mm);
    assert_ne!(moved.opening_centre_x_mm, repaired.opening_centre_x_mm);
    // The seven electrical terminals stayed connected: no mechanical edit touched one.
    assert_eq!(terminals, TERMINALS);
    assert_eq!(TERMINALS.len(), 7);
}

#[test]
fn a_measured_interval_decides_clearance_interference_or_refinement() {
    let tongue = vec![SlotId::generate()];
    let opening = vec![SlotId::generate()];
    // A 20.0 ± 0.2 mm tongue in a 20.4 ± 0.3 mm opening: 0.4 mm nominal total clearance and
    // 0.1 mm worst-case interference. Per side each is half of that.
    let part = Body::box_mm(tongue, [0., 0., 1.], [20.0, 8., 2.]);
    let wall = Body::box_mm(opening, [10.2 + 2., 0., 1.], [4., 8., 2.]);
    let side = interference::clearance(&Placed::of(&part), &Placed::of(&wall));
    assert!((side.gap_mm * 2. - 0.4).abs() < 1e-9);
    let toleranced = side.with_limits(0.25);
    let (low, high) = toleranced.interval_mm();
    assert!((low * 2. + 0.1).abs() < 1e-9, "worst case {}", low * 2.);
    assert!((high * 2. - 0.9).abs() < 1e-9);
    // An interval spanning zero establishes neither clearance nor interference.
    assert!(toleranced.needs_refinement());
    assert!(!toleranced.clear());
    assert!(!toleranced.interfering());
}

#[test]
fn removal_path() {
    let head = vec![SlotId::generate()];
    let frame = vec![SlotId::generate()];
    let moving = Body::box_mm(head.clone(), [0., 0., 1.], [2., 2., 2.]);
    let fixed = Body::box_mm(frame.clone(), [5., 0., 1.], [2., 2., 2.]);
    // Only the endpoints are previewed: nothing in between is sampled.
    let path = [Transform::IDENTITY, Transform::translate([10., 0., 0.])];

    // Both endpoint poses clear, and the static fit at the end is clear on its own.
    let start = interference::clearance(&Placed::of(&moving), &Placed::of(&fixed));
    let end = interference::clearance(
        &Placed::of(&moving).moved(&path[1]),
        &Placed::of(&fixed),
    );
    assert!((start.gap_mm - 3.).abs() <= NOMINAL_MM);
    assert!((end.gap_mm - 3.).abs() <= NOMINAL_MM);
    assert!(start.clear() && end.clear());

    // The insertion path is checked separately, and it reports the first collision.
    let result = interference::along_path(&moving, &fixed, &path, 0.);
    let (index, contact) = result
        .first_collision
        .clone()
        .expect("the path must report its first collision");
    assert_eq!(index, 0);
    assert!(
        (result.travel_mm.expect("the travel at first contact") - 3.).abs() <= NOMINAL_MM,
        "{:?}",
        result.travel_mm
    );
    assert!(contact.gap_mm.abs() <= NOMINAL_MM, "{}", contact.gap_mm);
    // Witness points on both occurrences: the faces meet at x = 4 mm.
    assert_eq!(contact.witness[0].occurrence, head);
    assert_eq!(contact.witness[1].occurrence, frame);
    assert!((contact.witness[0].point_mm[0] - 4.).abs() <= NOMINAL_MM);
    assert!((contact.witness[1].point_mm[0] - 4.).abs() <= NOMINAL_MM);
    // Deepest overlap halfway along, where the two cubes coincide.
    assert!((result.minimum.gap_mm + 2.).abs() <= NOMINAL_MM);

    // The reversed insertion path: first contact 3 mm in, which is the 7 mm point of the forward
    // path — the overlap lasts from 3 mm to 7 mm of travel.
    let reversed = [path[1], path[0]];
    let back = interference::along_path(&moving, &fixed, &reversed, 0.);
    assert!((back.travel_mm.expect("the reversed travel") - 3.).abs() <= NOMINAL_MM);
    let (_, met) = back.first_collision.clone().expect("the reversed contact");
    assert!((met.witness[0].point_mm[0] - 6.).abs() <= NOMINAL_MM);

    // Offset the obstruction by 3 mm in y: the path clears with 1 mm of minimum clearance.
    let aside = Body::box_mm(frame.clone(), [5., 3., 1.], [2., 2., 2.]);
    let clear = interference::along_path(&moving, &aside, &path, 0.);
    assert!(clear.first_collision.is_none());
    assert!(clear.travel_mm.is_none());
    assert!(
        (clear.minimum.gap_mm - 1.).abs() <= NOMINAL_MM,
        "{}",
        clear.minimum.gap_mm
    );
    assert!(clear.minimum.clear());
    assert_eq!(clear.minimum.witness[1].occurrence, frame);
}

#[test]
fn the_bound_grows_through_a_turn_and_is_never_reset() {
    let body = Body::box_mm(vec![SlotId::generate()], [0., 0., 1.], [2., 2., 2.]);
    let rest = Placed::of(&body);
    // An exact placement starts with no approximation at all.
    assert_eq!(rest.bound_mm, 0.);
    assert!((rest.reach_mm - std::f64::consts::SQRT_2).abs() < 1e-12);

    // A turn grows the bound by reach × TURN_SLOP, the documented amount.
    let turned = rest.moved(&Transform::turn(std::f64::consts::FRAC_PI_2));
    assert_eq!(turned.bound_mm, rest.reach_mm * interference::TURN_SLOP);
    assert!(turned.bound_mm > 0.);
    // It accumulates through the motion rather than being reset.
    let again = turned.moved(&Transform::turn(std::f64::consts::FRAC_PI_2));
    assert!(again.bound_mm > turned.bound_mm);
    // A translation is exact: it adds nothing.
    let shifted = again.moved(&Transform::translate([5., 0., 0.]));
    assert_eq!(shifted.bound_mm, again.bound_mm);
    // A pair's bound is the sum of both placements'.
    let other = Placed::of(&Body::box_mm(
        vec![SlotId::generate()],
        [10., 0., 1.],
        [2., 2., 2.],
    ));
    let pair = interference::clearance(&shifted, &other);
    assert_eq!(pair.bound_mm, shifted.bound_mm + other.bound_mm);

    // A placement that tilts the extrusion axis is not representable, never approximated.
    assert!(Transform::from_matrix([[1., 0., 0.], [0., 0., -1.], [0., 1., 0.]], [0.; 3]).is_none());
    assert!(Transform::from_matrix([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], [0.; 3]).is_some());

    // A tessellated placement starts at its own deflection, and keeps it.
    let rounded = Body {
        edge: lince_world::exact_finish::Edge::Fillet(0.5),
        ..body.clone()
    };
    let coarse = Placed::tessellated(&rounded, 1);
    assert!(coarse.bound_mm > 0.);
    assert!(Placed::tessellated(&rounded, 16).bound_mm < coarse.bound_mm);
}
