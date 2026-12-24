use lince_ecad::kicad::Identities;
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::edit;
use lince_ecad::kicad::tracks::{self, Rules};
use std::collections::BTreeMap;

const NAME: &str = "vias.kicad_pcb";

const RULES: Rules = Rules {
    clearance: 200_000,
    edge: 300_000,
};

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

const H3: &str = r#"(footprint "Ailuros:Hole" (layer "F.Cu") (uuid "7a2b9d40-0000-4000-8000-000000000600") (at 17 6)
    (property "Reference" "H3" (at 0 -3 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (pad "" np_thru_hole circle (at 0 0) (size 1 1) (drill 1) (layers "*.Cu" "*.Mask")
      (uuid "7a2b9d40-0000-4000-8000-000000000601")))"#;

fn drawn(h3: &str) -> BoardFile {
    BoardFile::parse(NAME, BOARD.replace("@H3@", h3).as_bytes()).unwrap_or_else(|why| panic!("{why}"))
}

#[test]
fn rounded_and_square_pads_catch_exactly_their_outline() {
    let board = drawn("");
    let snap = |at: [i64; 2], layer: &str| {
        let s = tracks::snap(&board, at, Some(layer), 20_000).unwrap_or_else(|why| panic!("{why}"));
        (s.at, s.by)
    };
    assert_eq!(snap([5_700_000, 6_400_000], "F.Cu"), ([5_000_000, 6_000_000], "U1.1".to_owned()));
    assert_eq!(
        snap([5_780_000, 6_480_000], "F.Cu"),
        ([5_780_000, 6_480_000], "the 0.02 mm grid".to_owned())
    );
    assert_eq!(snap([25_590_000, 14_590_000], "B.Cu"), ([25_000_000, 14_000_000], "U2.1".to_owned()));
    assert_eq!(tracks::remaining_text(&board), "1 left · A U1.1 – U2.1 21.540659 mm");
}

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
