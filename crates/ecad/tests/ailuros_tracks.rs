//! Ailuros 11, "Route by selecting a net or pad … Support through vias, plated and unplated holes,
//! slots, rectangular and rounded pads": the router on a board drawn by hand here, where the two
//! pads of net A share no copper layer, so every path runs through a via, and an unplated hole
//! and an unplated slot stand where the shortest paths would go. Every expected answer is worked
//! out by hand from the coordinates below.
use lince_ecad::kicad::Identities;
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::edit;
use lince_ecad::kicad::tracks::{self, Rules};
use std::collections::BTreeMap;

const NAME: &str = "vias.kicad_pcb";

/// The interface's limits: 0.2 mm between nets and to a hole, 0.3 mm from the edge.
const RULES: Rules = Rules {
    clearance: 200_000,
    edge: 300_000,
};

/// A 30 × 20 mm board. U1.1 is a 1.6 × 1 mm rounded pad (corner radius 0.25 × 1 mm) on the
/// front at (5, 6); U2.1 a 1.2 mm square pad on the back at (25, 14); both carry net A. H1 is an
/// unplated 3.2 mm hole at (15, 10), the midpoint of the two pads; H2 an unplated slot 1 mm wide
/// and 3 mm tall at (13, 14). `@H3@` is where a further hole goes.
const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "lince")
  (general (thickness 1.6)) (paper "A4")
  (layers
    (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user)
    (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user))
  (setup (pad_to_mask_clearance 0))
  (footprint "Ailuros:Round" (layer "F.Cu") (uuid "7a2b9d40-0000-4000-8000-000000000100") (at 5 6)
    (property "Reference" "U1" (at 0 -2 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (pad "1" smd roundrect (at 0 0) (size 1.6 1) (layers "F.Cu" "F.Mask") (roundrect_rratio 0.25)
      (net "A") (uuid "7a2b9d40-0000-4000-8000-000000000101")))
  (footprint "Ailuros:Square" (layer "B.Cu") (uuid "7a2b9d40-0000-4000-8000-000000000200") (at 25 14)
    (property "Reference" "U2" (at 0 -2 0) (layer "B.SilkS")
      (effects (font (size 1 1) (thickness 0.15)) (justify mirror)))
    (pad "1" smd rect (at 0 0) (size 1.2 1.2) (layers "B.Cu" "B.Mask")
      (net "A") (uuid "7a2b9d40-0000-4000-8000-000000000201")))
  (footprint "Ailuros:Hole" (layer "F.Cu") (uuid "7a2b9d40-0000-4000-8000-000000000300") (at 15 10)
    (property "Reference" "H1" (at 0 -3 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (pad "" np_thru_hole circle (at 0 0) (size 3.2 3.2) (drill 3.2) (layers "*.Cu" "*.Mask")
      (uuid "7a2b9d40-0000-4000-8000-000000000301")))
  (footprint "Ailuros:Slot" (layer "F.Cu") (uuid "7a2b9d40-0000-4000-8000-000000000400") (at 13 14)
    (property "Reference" "H2" (at 0 -3 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (pad "" np_thru_hole oval (at 0 0) (size 1 3) (drill oval 1 3) (layers "*.Cu" "*.Mask")
      (uuid "7a2b9d40-0000-4000-8000-000000000401")))
  @H3@
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type default)) (fill no)
    (layer "Edge.Cuts") (uuid "7a2b9d40-0000-4000-8000-000000000500")))
"#;

/// An unplated 1 mm hole at (17, 6).
const H3: &str = r#"(footprint "Ailuros:Hole" (layer "F.Cu") (uuid "7a2b9d40-0000-4000-8000-000000000600") (at 17 6)
    (property "Reference" "H3" (at 0 -3 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (pad "" np_thru_hole circle (at 0 0) (size 1 1) (drill 1) (layers "*.Cu" "*.Mask")
      (uuid "7a2b9d40-0000-4000-8000-000000000601")))"#;

fn drawn(h3: &str) -> BoardFile {
    BoardFile::parse(NAME, BOARD.replace("@H3@", h3).as_bytes()).unwrap_or_else(|why| panic!("{why}"))
}

/// A rounded pad catches only what its rounded outline covers, a square pad its full square, and
/// net A, left unrouted, is one remaining connection of √(20² + 8²) mm.
#[test]
fn rounded_and_square_pads_catch_exactly_their_outline() {
    let board = drawn("");
    let snap = |at: [i64; 2], layer: &str| {
        let s = tracks::snap(&board, at, Some(layer), 20_000).unwrap_or_else(|why| panic!("{why}"));
        (s.at, s.by)
    };
    // (0.7, 0.4) from U1.1's centre lies 0.212 mm from the corner disc's centre (0.55, 0.25),
    // inside its 0.25 mm radius; (0.78, 0.48) lies 0.325 mm from it, in the cut-away corner.
    assert_eq!(snap([5_700_000, 6_400_000], "F.Cu"), ([5_000_000, 6_000_000], "U1.1".to_owned()));
    assert_eq!(
        snap([5_780_000, 6_480_000], "F.Cu"),
        ([5_780_000, 6_480_000], "the 0.02 mm grid".to_owned())
    );
    // The square's corner region is copper: (0.59, 0.59) from U2.1's centre is on it.
    assert_eq!(snap([25_590_000, 14_590_000], "B.Cu"), ([25_000_000, 14_000_000], "U2.1".to_owned()));
    assert_eq!(tracks::remaining_text(&board), "1 left · A U1.1 – U2.1 21.540659 mm");
}

/// With no common layer, net A is laid through one via. The via at the midpoint is refused by
/// H1. Of the two equal one-bend paths (11.314 + 12 mm), the one with its via at (13, 14) is
/// tried first and the slot H2 stands on it; the via at (17, 6) is clear: by hand, H1's edge lies
/// 4 − 1.6 = 2.4 mm from the front track along y = 6 and 6/√2 − 1.6 = 2.64 mm from the back track
/// along the diagonal. Applied, the copper joins both pads. With H3 drilled at (17, 6) too, every
/// path is blocked and the refusal names what stands on the shortest one.
#[test]
fn a_net_with_no_common_layer_goes_through_a_via_around_holes_and_slots() {
    let board = drawn("");
    let mut ids = Identities::seeded("ailuros-tracks");
    let (edits, said) = tracks::route_net(&board, NAME, "A", 250_000, RULES, &mut ids)
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(said, vec!["A from U1.1 to U2.1: 2 track(s) on B.Cu and F.Cu through 1 via(s)"]);
    let mut files = BTreeMap::from([(NAME.to_owned(), board.source().clone())]);
    let staged = edit::apply(&mut files, &edits).unwrap_or_else(|why| panic!("{why}"));
    let after = BoardFile::parse(NAME, &staged.bytes[NAME]).unwrap_or_else(|why| panic!("{why}"));
    let mut laid: Vec<(String, [[i64; 2]; 2])> = after
        .segments()
        .iter()
        .map(|s| (s.layer.clone(), [s.start, s.end]))
        .collect();
    laid.sort();
    assert_eq!(
        laid,
        vec![
            ("B.Cu".to_owned(), [[17_000_000, 6_000_000], [25_000_000, 14_000_000]]),
            ("F.Cu".to_owned(), [[5_000_000, 6_000_000], [17_000_000, 6_000_000]]),
        ]
    );
    let vias: Vec<[i64; 2]> = after.vias().iter().map(|v| v.at).collect();
    assert_eq!(vias, vec![[17_000_000, 6_000_000]]);
    assert_eq!(tracks::remaining_text(&after), "none: every net is joined in copper");

    let blocked = drawn(H3);
    let refused = tracks::route_net(&blocked, NAME, "A", 250_000, RULES, &mut ids)
        .expect_err("every path meets a hole or a slot");
    assert_eq!(
        refused,
        "A from U1.1 to U2.1: no clear path; the shortest one is refused because the unplated \
         hole of H1 stands in the way and is not pushed aside"
    );
}
