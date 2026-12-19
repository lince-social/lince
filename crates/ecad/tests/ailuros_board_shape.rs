//! Ailuros 11, "Draw outlines, cutouts and mounting holes. Place parts at arbitrary angles on
//! either face": the board codec draws and removes `Edge.Cuts` graphics, places an unplated
//! mounting hole, and turns a placement to any angle on either face with its pads and texts.
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::edit::{self, Change, EdgeShape, Edit, Target};
use lince_ecad::kicad::footprint::{Drill, DrillHole, Pad, PadKind, PadShape};
use lince_ecad::kicad::sexpr::Source;
use lince_ecad::kicad::{Side, frame, layout};
use std::collections::BTreeMap;

/// A two-part board on a 40 × 25 mm rectangle: J1, three through-hole pads on the front at
/// (10, 5) mm, and R1, two surface pads on the back at (21, 5) mm, joined on VIN.
const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "lince")
  (general (thickness 1.6)) (paper "A4")
  (layers
    (0 "F.Cu" signal) (2 "B.Cu" signal) (13 "F.Paste" user) (15 "B.Paste" user)
    (5 "F.SilkS" user) (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user)
    (25 "Edge.Cuts" user))
  (setup (pad_to_mask_clearance 0))
  (footprint "Ailuros:J1_Test" (layer "F.Cu") (uuid "5e7a0c11-0000-4000-8000-000000000100") (at 10 5)
    (property "Reference" "J1" (at 0 -2 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (attr through_hole)
    (pad "1" thru_hole rect (at 0 0) (size 1.8 1.8) (drill 1) (layers "*.Cu" "*.Mask")
      (net "VIN") (uuid "5e7a0c11-0000-4000-8000-000000000110"))
    (pad "2" thru_hole circle (at 0 2.54) (size 1.8 1.8) (drill 1) (layers "*.Cu" "*.Mask")
      (net "SENSE") (uuid "5e7a0c11-0000-4000-8000-000000000111"))
    (pad "3" thru_hole circle (at 0 5.08) (size 1.8 1.8) (drill 1) (layers "*.Cu" "*.Mask")
      (net "RET") (uuid "5e7a0c11-0000-4000-8000-000000000112")))
  (footprint "Ailuros:R_Test" (layer "B.Cu") (uuid "5e7a0c11-0000-4000-8000-000000000101") (at 21 5)
    (property "Reference" "R1" (at 0 -2 0) (layer "B.SilkS")
      (effects (font (size 1 1) (thickness 0.15)) (justify mirror)))
    (attr smd)
    (pad "1" smd rect (at 0 0) (size 1.2 1.2) (layers "B.Cu" "B.Paste" "B.Mask")
      (net "VIN") (uuid "5e7a0c11-0000-4000-8000-000000000115"))
    (pad "2" smd rect (at 0 2.54) (size 1.2 1.2) (layers "B.Cu" "B.Paste" "B.Mask")
      (net "SENSE") (uuid "5e7a0c11-0000-4000-8000-000000000116")))
  (gr_rect (start 0 0) (end 40 25) (stroke (width 0.05) (type default)) (fill no)
    (layer "Edge.Cuts") (uuid "5e7a0c11-0000-4000-8000-000000000130"))
  (segment (start 10 5) (end 21 5) (width 0.25) (layer "B.Cu")
    (net "VIN") (uuid "5e7a0c11-0000-4000-8000-000000000150")))
"#;

const NAME: &str = "shape.kicad_pcb";
const J1: &str = "5e7a0c11-0000-4000-8000-000000000100";
const RECT: &str = "5e7a0c11-0000-4000-8000-000000000130";

fn mm(text: &str) -> i64 {
    lince_ecad::kicad::mm_to_nm(text, "test").expect("a length")
}

/// `changes`, each with its target, written to `bytes` as one guarded edit and read back.
fn write(bytes: &[u8], changes: Vec<(Target, Change)>) -> Result<Vec<u8>, String> {
    let mut files = BTreeMap::from([(NAME.to_owned(), Source::parse(NAME, bytes)?)]);
    let edits: Vec<Edit> = changes
        .into_iter()
        .map(|(target, change)| Edit {
            file: NAME.to_owned(),
            target,
            change,
        })
        .collect();
    Ok(edit::apply(&mut files, &edits)?.bytes[NAME].clone())
}

fn parse(bytes: &[u8]) -> BoardFile {
    BoardFile::parse(NAME, bytes).unwrap_or_else(|why| panic!("{why}"))
}

/// The outline is redrawn as a five-sided polygon in one edit that removes the rectangle and
/// draws the polygon; a circular cutout and a polygon one are drawn inside it. The frame reads
/// the new outline and both cutouts, the exact design reader refuses the board by naming the
/// first cutout, and the copper reader still reads every part. Removing a cutout by its identity
/// gives the outline back alone; a graphic that is not a board graphic is refused by name.
#[test]
fn an_outline_and_its_cutouts_are_drawn_read_and_removed() {
    let poly = vec![
        [0, 0],
        [mm("40"), 0],
        [mm("40"), mm("20")],
        [mm("35"), mm("25")],
        [0, mm("25")],
    ];
    let redrawn = write(
        BOARD.as_bytes(),
        vec![
            (
                Target::Graphic {
                    uuid: RECT.to_owned(),
                },
                Change::RemoveGraphic,
            ),
            (
                Target::Root,
                Change::AddEdgeCut {
                    shape: EdgeShape::Poly(poly),
                    uuid: "5e7a0c11-0000-4000-8000-000000000201".to_owned(),
                },
            ),
        ],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let text = String::from_utf8(redrawn.clone()).expect("text");
    assert!(!text.contains(RECT), "the rectangle is gone");
    assert!(
        text.contains("(gr_poly (pts (xy 0 0) (xy 40 0) (xy 40 20) (xy 35 25) (xy 0 25))"),
        "{text}"
    );
    let (outline, cutouts) = frame::outline(&parse(&redrawn)).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(outline.points.len(), 5);
    assert!(cutouts.is_empty());
    assert!(!outline.contains([mm("39"), mm("24")]), "the cut corner is off the board");

    let cut = write(
        &redrawn,
        vec![
            (
                Target::Root,
                Change::AddEdgeCut {
                    shape: EdgeShape::Circle {
                        center: [mm("30"), mm("15")],
                        radius: mm("2"),
                    },
                    uuid: "5e7a0c11-0000-4000-8000-000000000202".to_owned(),
                },
            ),
            (
                Target::Root,
                Change::AddEdgeCut {
                    shape: EdgeShape::Rect {
                        start: [mm("5"), mm("18")],
                        end: [mm("9"), mm("22")],
                    },
                    uuid: "5e7a0c11-0000-4000-8000-000000000203".to_owned(),
                },
            ),
        ],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let board = parse(&cut);
    let (_, cutouts) = frame::outline(&board).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(cutouts.len(), 2, "two cutouts inside the outline");
    assert!(cutouts.iter().any(|c| c.contains([mm("30"), mm("15")])));
    assert!(cutouts.iter().any(|c| c.contains([mm("7"), mm("20")])));
    let refused = layout::design(&board).map(|_| ()).expect_err("a cutout is not read exactly");
    assert!(refused.contains("cutout"), "{refused}");
    let copper = layout::copper(&board).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(copper.design.instances.len(), 2, "J1 and R1 are read for routing");

    let removed = write(
        &cut,
        vec![(
            Target::Graphic {
                uuid: "5e7a0c11-0000-4000-8000-000000000202".to_owned(),
            },
            Change::RemoveGraphic,
        )],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let (_, left) = frame::outline(&parse(&removed)).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(left.len(), 1, "the circle is gone, the rectangle stays");

    let pad = write(
        &cut,
        vec![(
            Target::Graphic {
                uuid: "5e7a0c11-0000-4000-8000-000000000110".to_owned(),
            },
            Change::RemoveGraphic,
        )],
    )
    .expect_err("a pad is not a board graphic");
    assert!(pad.contains("not (pad ...)"), "{pad}");
    let flat = write(
        BOARD.as_bytes(),
        vec![(
            Target::Root,
            Change::AddEdgeCut {
                shape: EdgeShape::Poly(vec![[0, 0], [mm("10"), 0], [mm("20"), 0]]),
                uuid: "5e7a0c11-0000-4000-8000-000000000204".to_owned(),
            },
        )],
    )
    .expect_err("three points on one line enclose nothing");
    assert!(flat.contains("encloses no area"), "{flat}");
}

/// A mounting hole is an unplated footprint, as KiCad's own are: one `np_thru_hole` pad without
/// a number, its size its drill. The frame reads its hole, unplated; the exact design reader
/// refuses it by name and the copper reader leaves it out with no copper of its own.
#[test]
fn a_mounting_hole_is_an_unplated_pad_the_frame_reads() {
    let hole = Pad {
        number: String::new(),
        kind: PadKind::NpThruHole,
        shape: PadShape::Circle,
        at: [0, 0],
        rotation_mdeg: 0,
        size: [mm("3.2"), mm("3.2")],
        drill: Some(Drill {
            hole: DrillHole::Circle(mm("3.2")),
            offset: [0, 0],
        }),
        layers: vec!["*.Cu".to_owned(), "*.Mask".to_owned()],
        uuid: None,
        node: 0,
    };
    let holed = write(
        BOARD.as_bytes(),
        vec![(
            Target::Root,
            Change::AddFootprint {
                lib_id: "Lince:MountingHole".to_owned(),
                uuid: "5e7a0c11-0000-4000-8000-000000000301".to_owned(),
                at: [mm("36"), mm("21")],
                rotation_mdeg: 0,
                side: Side::Front,
                path: None,
                reference: "H1".to_owned(),
                value: "MountingHole_3.2mm".to_owned(),
                pads: vec![hole],
            },
        )],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let board = parse(&holed);
    let drawn = frame::frame(&board).unwrap_or_else(|why| panic!("{why}"));
    let unplated: Vec<_> = drawn.holes.iter().filter(|h| !h.plated).collect();
    assert_eq!(unplated.len(), 1, "one unplated hole");
    assert_eq!(unplated[0].at, [mm("36"), mm("21")]);
    assert_eq!(unplated[0].hole, DrillHole::Circle(mm("3.2")));
    let refused = layout::design(&board).map(|_| ()).expect_err("read exactly, it is named");
    assert!(refused.contains("an unplated hole"), "{refused}");
    let copper = layout::copper(&board).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(copper.design.instances.len(), 2, "the hole carries no copper");
    assert!(board.islands().expect("islands").iter().all(|i| i
        .pads
        .iter()
        .all(|p| p.footprint != "5e7a0c11-0000-4000-8000-000000000301")));
}

/// J1 turned to 30° on the front turns its pads and its reference with it, so each pad's angle
/// inside the footprint stays 0 and every pad lands where the turned anchor puts it. Moved onto
/// the back at 30°, the flip mirrors the pad frame and keeps the same board angle; brought back
/// to the front at 0° the pads read as first written.
#[test]
fn a_part_turns_to_any_angle_on_either_face_with_its_pads() {
    let turn = |bytes: &[u8], rotation_mdeg: i32, side: Side| {
        write(
            bytes,
            vec![(
                Target::Placement { uuid: J1.to_owned() },
                Change::MoveFootprint {
                    to: [mm("10"), mm("5")],
                    rotation_mdeg,
                    side,
                },
            )],
        )
        .unwrap_or_else(|why| panic!("{why}"))
    };
    let front = turn(BOARD.as_bytes(), 30_000, Side::Front);
    let text = String::from_utf8(front.clone()).expect("text");
    assert!(text.contains("(property \"Reference\" \"J1\" (at 0 -2 30)"), "{text}");
    let board = parse(&front);
    let j1 = board.placement(J1).expect("J1");
    assert_eq!((j1.rotation_mdeg, j1.side), (30_000, Side::Front));
    for pad in &j1.footprint.pads {
        assert_eq!(pad.rotation_mdeg, 30_000, "pad {} turns with J1", pad.number);
    }
    let two = j1.pad_at(j1.footprint.pad("2").expect("pad 2"));
    // (0, 2.54) turned 30° in KiCad's sense: x = 2.54·sin 30°, y = 2.54·cos 30°.
    assert_eq!(two, [mm("10") + 1_270_000, mm("5") + 2_199_705]);
    layout::copper(&board).unwrap_or_else(|why| panic!("{why}"));

    let back = turn(&front[..], 30_000, Side::Back);
    let board = parse(&back);
    let j1 = board.placement(J1).expect("J1 on the back");
    assert_eq!((j1.rotation_mdeg, j1.side), (30_000, Side::Back));
    let pad = j1.footprint.pad("2").expect("pad 2");
    assert_eq!(pad.at, [0, -mm("2.54")], "the pad frame is mirrored");
    assert_eq!(pad.rotation_mdeg, 30_000, "and keeps the placement's angle");
    let text = String::from_utf8(back.clone()).expect("text");
    assert!(text.contains("(property \"Reference\" \"J1\" (at 0 2 30)"), "{text}");
    layout::copper(&board).unwrap_or_else(|why| panic!("{why}"));

    let home = parse(&turn(&back[..], 0, Side::Front));
    let j1 = home.placement(J1).expect("J1 home");
    let first = parse(BOARD.as_bytes());
    let was = first.placement(J1).expect("J1 first");
    assert_eq!((j1.rotation_mdeg, j1.side, j1.at), (0, Side::Front, was.at));
    for (now, then) in j1.footprint.pads.iter().zip(&was.footprint.pads) {
        assert_eq!((now.at, now.rotation_mdeg), (then.at, then.rotation_mdeg));
    }
}
