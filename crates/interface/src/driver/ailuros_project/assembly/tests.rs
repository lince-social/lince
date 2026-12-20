//! The assembly's model against numbers worked by hand.
//!
//! The assembly used throughout, millimetres:
//!   - A, a plate 80 × 40 × 8 centred on its own (0, 0, 4): x −40 to 40, y −20 to 20, z 0 to 8.
//!   - B, a block 20 × 10 × 5 centred on its own (0, 0, 2.5), authored at (100, 50, 0) turned 30°.
//!   - Mating A's top (first) to B's bottom (second) seats B's bottom centre on A's top centre,
//!     both frames square, so B stands at (0, 0, 8): x −10 to 10, y −5 to 5, z 8 to 13.
//!   - A prismatic joint pulls B straight off A: travel 30 mm puts B at z 38.
//!   - C, a cube of 10 centred on its own (0, 0, 5), at (35, 0, 8): x 30 to 40, z 8 to 18.
//!     B carried along +x first touches it when its right face, x = 10, reaches x = 30: after
//!     20 mm, both witnesses at x = 30. B lies on A all the way, touching, which is no collision.
//!   - C turned 45° about z instead: its nearest corner is at x = 35 − 5√2 = 27.9289, on y = 0,
//!     inside B's y span, so B touches it after 17.9289 mm.

use std::collections::BTreeMap;

use lince_ailuros_project::scene::parse_decimal;
use lince_scene::doc::mount::MateKind;
use lince_scene::doc::{Decimal, DocOp, Document, Occurrence};
use lince_scene::ids::SlotId;
use lince_world::cad::history::plate;

use super::model::{self, Block, Design, Face, MateSpec, PickMode, Travel, V3};
use super::picture::{self, Camera, H, Marks, W};

const A: &str = "mechanical/a.json";
const B: &str = "mechanical/b.json";
const C: &str = "mechanical/c.json";

fn d(text: &str) -> Decimal {
    parse_decimal(text).expect("a decimal")
}

fn near(a: f64, b: f64, within: f64) -> bool {
    (a - b).abs() <= within
}

fn block(size: V3) -> Block {
    Block::upright("body", [0.0, 0.0, size[2] / 2.0], size.map(|s| s / 2.0), 0.0)
}

fn designs() -> BTreeMap<String, Design> {
    [(A, [80.0, 40.0, 8.0]), (B, [20.0, 10.0, 5.0]), (C, [10.0, 10.0, 10.0])]
        .into_iter()
        .map(|(key, size)| {
            (
                key.to_owned(),
                Design {
                    key: key.to_owned(),
                    blocks: vec![block(size)],
                    holes: Vec::new(),
                    assumed: Vec::new(),
                },
            )
        })
        .collect()
}

fn apply(doc: &mut Document, ops: &[DocOp]) {
    for op in ops {
        op.apply(doc).unwrap_or_else(|e| panic!("{op:?} applies: {e}"));
    }
}

fn add(doc: &mut Document, design: &str, at: [&str; 3], turn: &str) -> SlotId {
    let (ops, slot) =
        model::add_occurrence(doc, design, at.map(d), d(turn)).expect("the occurrence is added");
    apply(doc, &ops);
    slot
}

fn placement(doc: &Document) -> SlotId {
    model::assembly(doc).expect("one assembly").expect("an assembly")
}

fn boxes(doc: &Document, travel: &Travel) -> Vec<model::WorldBox> {
    let p = placement(doc);
    let poses = model::poses(doc, p, travel).expect("the assembly is placed");
    model::world_boxes(&model::members(doc, p), &poses, &designs())
}

fn root_mm(doc: &Document, slot: SlotId) -> V3 {
    let pose = doc
        .resolve(&Occurrence {
            placement: placement(doc),
            path: vec![slot],
        })
        .expect("it resolves")
        .pose;
    pose.metres().map(|m| m * 1e3)
}

/// The A-and-B assembly with A's top mated to B's bottom as `kind`.
fn mated(kind: MateKind, limits: Option<(&str, &str)>) -> (Document, SlotId) {
    let mut doc = Document::new();
    add(&mut doc, A, ["0", "0", "0"], "0");
    let b = add(&mut doc, B, ["100", "50", "0"], "30");
    let all = boxes(&doc, &Travel::new());
    let top = model::pick(&all, [10.0, 5.0, 1000.0], [0.0, 0.0, -1.0], PickMode::Face).expect("A's top");
    let bottom = model::pick(&all, [100.0, 50.0, -1000.0], [0.0, 0.0, 1.0], PickMode::Face).expect("B's bottom");
    let spec = MateSpec {
        kind,
        limits: limits.map(|(lo, hi)| (d(lo), d(hi))),
        play_mm: d("0"),
    };
    let ops = model::mate(
        &doc,
        placement(&doc),
        &top,
        &block([80.0, 40.0, 8.0]),
        &bottom,
        &block([20.0, 10.0, 5.0]),
        &spec,
    )
    .expect("the mate is made");
    apply(&mut doc, &ops);
    (doc, b)
}

/// Each `Add occurrence` is one assembly: one placement whose design's slots are the
/// occurrences, numbered in the order they were added, each where it was typed. A design used
/// twice is defined once, and the assembly's earlier revision is not left behind.
#[test]
fn occurrences_make_one_assembly_numbered_in_order() {
    let mut doc = Document::new();
    let a = add(&mut doc, A, ["0", "0", "0"], "0");
    let b = add(&mut doc, B, ["100", "50", "0"], "30");
    let again = add(&mut doc, A, ["-200", "0", "0"], "0");
    let p = placement(&doc);
    let members = model::members(&doc, p);
    assert_eq!(
        members
            .iter()
            .map(|m| (m.number, m.slot, m.design.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, a, A), (2, b, B), (3, again, A)]
    );
    let at = root_mm(&doc, b);
    assert!(near(at[0], 100.0, 1e-9) && near(at[1], 50.0, 1e-9) && near(at[2], 0.0, 1e-9));
    // A, B and one revision of the assembly.
    assert_eq!(doc.definitions.len(), 3, "{:?}", doc.definitions.keys());
    assert!(model::add_occurrence(&doc, A, ["1000000", "0", "0"].map(d), d("0")).is_err());
}

/// A part is boxed by its closed form's extent in its assembly frame (its left face, the datum,
/// at x = 0). The contact solver refines it using the saved bore.
#[test]
fn a_part_is_boxed_by_its_extent_and_refined_at_its_bore() {
    let bytes = plate(80.0, 40.0, 8.0, 10.0).expect("the plate").to_json();
    let design = model::part_design_with("mechanical/plate.json", &bytes, None).expect("a design");
    let [one] = design.blocks.as_slice() else {
        panic!("one block: {:?}", design.blocks);
    };
    assert!(near(one.half[0], 40.0, 1e-9) && near(one.half[1], 20.0, 1e-9));
    assert!(near(one.half[2], 4.0, 1e-9));
    assert!(matches!(one.geometry, lince_world::interference::spatial::Geometry::Cells { .. }));
    assert!(near(one.centre[0] - one.half[0], 0.0, 1e-9), "{one:?}");
    assert!(
        design.assumed.iter().any(|a| a.contains("holes")),
        "{:?}",
        design.assumed
    );
}

const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "lince")
  (general (thickness 1.6)) (paper "A4")
  (layers
    (0 "F.Cu" signal) (2 "B.Cu" signal) (13 "F.Paste" user) (1 "F.Mask" user)
    (5 "F.SilkS" user) (25 "Edge.Cuts" user))
  (setup (pad_to_mask_clearance 0))
  (footprint "Ailuros:Pair" (layer "F.Cu") (uuid "3c1f0e22-0000-4000-8000-000000000500") (at 10 10)
    (property "Reference" "U1" (at 0 -2 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (attr smd)
    (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (net "A") (pintype "passive") (uuid "3c1f0e22-0000-4000-8000-000000000510"))
    (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (net "B") (pintype "passive") (uuid "3c1f0e22-0000-4000-8000-000000000511")))
  (gr_rect (start 0 0) (end 40 20) (stroke (width 0.05) (type default)) (fill no)
    (layer "Edge.Cuts") (uuid "3c1f0e22-0000-4000-8000-000000000530")))
"#;

/// A board is its outline, 1.6 mm assumed thick below its top face, and a body over each
/// placement's pads. The file's y runs down the page; the assembly's runs up. U1's pads at
/// (9, 10) and (11, 10) mm, 1 mm square, span x 8.5 to 11.5 and file y 9.5 to 10.5.
#[test]
fn a_board_is_its_outline_and_a_body_over_each_placement() {
    let design =
        model::board_design("electronics/pair.kicad_pcb", BOARD.as_bytes()).expect("a design");
    let [board, u1] = design.blocks.as_slice() else {
        panic!("the board and U1: {:?}", design.blocks);
    };
    assert_eq!((board.name.as_str(), u1.name.as_str()), ("board", "U1"));
    let close = |a: V3, b: V3| (0..3).all(|k| near(a[k], b[k], 1e-9));
    assert!(close(board.centre, [20.0, -10.0, -0.8]), "{board:?}");
    assert!(close(board.half, [20.0, 10.0, 0.8]), "{board:?}");
    assert!(close(u1.centre, [10.0, -10.0, 1.25]), "{u1:?}");
    assert!(close(u1.half, [1.5, 0.5, 1.25]), "{u1:?}");
    assert!(design.assumed.iter().any(|a| a.contains("1.6 mm thick")));
    assert!(design.assumed.iter().any(|a| a.starts_with("U1: 2.5 mm high")));
}

#[test]
fn rotated_board_slot_keeps_its_axis_and_rounded_ends() {
    let source = DRAWN.replace("@LEFT@", LEFT).replace(
        "circle (at 0 0) (size 3.2 3.2) (drill 3.2)",
        "oval (at 0 0 90) (size 6 2) (drill oval 6 2)",
    );
    let board = model::board_design("electronics/slot.kicad_pcb", source.as_bytes()).unwrap();
    let slot = &board.holes[0];
    assert!(slot.holds([25., -12.1]));
    assert!(!slot.holds([25.9, -12.1]));
    assert!(!slot.holds([26.1, -15.]));
    let tip = slot.rim(0.);
    assert!((tip[0] - 25.).abs() < 1e-9 && (tip[1] + 12.).abs() < 1e-9);
}

/// A board drawn as 11's accepted frame reads it (Electronics 11#7): a 30 × 20 mm outline with
/// one corner rounded by an arc, a round cutout at (6, 14), the mounting hole H1 at (25, 15), a
/// via left inside the cutout, and U1 turned 90° at (12, 6). `@LEFT@` is the left side.
const DRAWN: &str = r#"(kicad_pcb (version 20260206) (generator "lince")
  (general (thickness 1.6)) (paper "A4")
  (layers
    (0 "F.Cu" signal) (2 "B.Cu" signal) (13 "F.Paste" user) (1 "F.Mask" user) (3 "B.Mask" user)
    (5 "F.SilkS" user) (25 "Edge.Cuts" user))
  (setup (pad_to_mask_clearance 0))
  (footprint "Ailuros:Pair" (layer "F.Cu") (uuid "7d4e1a50-0000-4000-8000-000000000100") (at 12 6 90)
    (property "Reference" "U1" (at 0 -2 90) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (attr smd)
    (pad "1" smd rect (at -1 0 90) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (net "A") (pintype "passive") (uuid "7d4e1a50-0000-4000-8000-000000000101"))
    (pad "2" smd rect (at 1 0 90) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (net "B") (pintype "passive") (uuid "7d4e1a50-0000-4000-8000-000000000102")))
  (footprint "Ailuros:MountingHole" (layer "F.Cu") (uuid "7d4e1a50-0000-4000-8000-000000000200") (at 25 15)
    (property "Reference" "H1" (at 0 -3 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (pad "" np_thru_hole circle (at 0 0) (size 3.2 3.2) (drill 3.2) (layers "*.Cu" "*.Mask")
      (uuid "7d4e1a50-0000-4000-8000-000000000201")))
  (gr_line (start 30 20) (end 30 2) (stroke (width 0.05) (type default)) (layer "Edge.Cuts")
    (uuid "7d4e1a50-0000-4000-8000-000000000401"))
  (gr_line (start 0 0) (end 28 0) (stroke (width 0.05) (type default)) (layer "Edge.Cuts")
    (uuid "7d4e1a50-0000-4000-8000-000000000402"))
  (gr_line (start 0 20) (end 30 20) (stroke (width 0.05) (type default)) (layer "Edge.Cuts")
    (uuid "7d4e1a50-0000-4000-8000-000000000403"))
  (gr_arc (start 28 0) (mid 29.414214 0.585786) (end 30 2) (stroke (width 0.05) (type default))
    (layer "Edge.Cuts") (uuid "7d4e1a50-0000-4000-8000-000000000404"))
  @LEFT@
  (gr_circle (center 6 14) (end 8 14) (stroke (width 0.05) (type default)) (fill no)
    (layer "Edge.Cuts") (uuid "7d4e1a50-0000-4000-8000-000000000406"))
  (via (at 6 14) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net "A")
    (uuid "7d4e1a50-0000-4000-8000-000000000500")))
"#;
const LEFT: &str = r#"(gr_line (start 0 0) (end 0 20) (stroke (width 0.05) (type default)) (layer "Edge.Cuts")
    (uuid "7d4e1a50-0000-4000-8000-000000000405"))"#;

/// Electronics 11#7: a board is boxed over the frame 11 accepts, not over its raw `Edge.Cuts`
/// points. By hand, in the assembly frame (the file's y turned up):
/// - the outline spans x 0 to 30 and y −20 to 0, the rounded corner inside it: the board block is
///   centred on (15, −10, −0.8) with half sizes (15, 10, 0.8);
/// - U1 is turned 90°: its pads at file (−1, 0) and (1, 0) land at file (12, 7) and (12, 5), so
///   its body is centred on (12, −6, 1.25), 3 × 1 mm in its own turned frame, turned 90° about z;
/// - H1 has no body (its one hole is unplated) and is an axis at (25, −15), Ø3.2 mm;
/// - the via sits inside the cutout, so it is named and is no axis;
/// - an outline left open is refused as 11 refuses it.
/// A second board stacked by a fixed mate of H1's axis, taken on its bottom face, to the first's
/// H1 axis on its top face stands 1.6 mm up, its holes over the first's: its block centre moves
/// from (115, −10, −0.8) to (15, −10, 0.8).
#[test]
fn a_board_is_boxed_over_its_accepted_frame_and_its_holes_are_axes() {
    let key = "electronics/drawn.kicad_pcb";
    let design = model::board_design(key, DRAWN.replace("@LEFT@", LEFT).as_bytes())
        .expect("the drawn board is a design");
    let [board, u1] = design.blocks.as_slice() else {
        panic!("the board and U1 only: {:?}", design.blocks);
    };
    let close3 = |a: V3, b: V3| (0..3).all(|k| near(a[k], b[k], 1e-9));
    assert_eq!((board.name.as_str(), u1.name.as_str()), ("board", "U1"));
    assert!(close3(board.centre, [15.0, -10.0, -0.8]), "{board:?}");
    assert!(close3(board.half, [15.0, 10.0, 0.8]), "{board:?}");
    assert!(close3(u1.centre, [12.0, -6.0, 1.25]), "{u1:?}");
    assert!(close3(u1.half, [1.5, 0.5, 1.25]), "{u1:?}");
    let s = std::f64::consts::FRAC_1_SQRT_2;
    assert!(
        (0..4).all(|k| near(u1.rotation[k], [0.0, 0.0, s, s][k], 1e-9)),
        "{u1:?}"
    );
    let [h1] = design.holes.as_slice() else {
        panic!("H1 only: {:?}", design.holes);
    };
    assert_eq!(h1.name, "H1 hole");
    assert!(near(h1.at[0], 25.0, 1e-9) && near(h1.at[1], -15.0, 1e-9), "{h1:?}");
    assert!(near(h1.diameter_mm, 3.2, 1e-9) && !h1.plated && h1.slot_mm.is_none());
    assert!(design.assumed.iter().any(|a| a.contains("1 cutout(s)")), "{:?}", design.assumed);
    assert!(
        design
            .assumed
            .iter()
            .any(|a| a.starts_with("board: via ") && a.ends_with("so it is no axis")),
        "{:?}",
        design.assumed
    );
    let open = model::board_design(key, DRAWN.replace("@LEFT@", "").as_bytes())
        .expect_err("an open outline is refused");
    assert!(open.contains("has no accepted outline"), "{open}");

    // Two of it, the second 100 mm along x.
    let mut doc = Document::new();
    add(&mut doc, key, ["0", "0", "0"], "0");
    add(&mut doc, key, ["100", "0", "0"], "0");
    let p = placement(&doc);
    let designs = BTreeMap::from([(key.to_owned(), design.clone())]);
    let all = model::world_boxes(
        &model::members(&doc, p),
        &model::poses(&doc, p, &Travel::new()).expect("placed"),
        &designs,
    );
    // An axis picked over H1 is H1's; beside it, the face's nearest edge as before.
    let top = model::pick(&all, [25.5, -15.0, 1000.0], [0.0, 0.0, -1.0], PickMode::Axis)
        .map(|pick| model::bored(pick, &designs))
        .expect("the first board's top");
    assert_eq!(top.kind, model::PickKind::Bore);
    assert!(
        top.text().contains("board hole H1 hole Ø3.2 mm axis on the top face"),
        "{}",
        top.text()
    );
    let beside = model::pick(&all, [20.0, -15.0, 1000.0], [0.0, 0.0, -1.0], PickMode::Axis)
        .map(|pick| model::bored(pick, &designs))
        .expect("the first board's top");
    assert!(matches!(beside.kind, model::PickKind::Axis { .. }), "{:?}", beside.kind);
    // A face pick over the hole stays a face.
    let face = model::pick(&all, [25.5, -15.0, 1000.0], [0.0, 0.0, -1.0], PickMode::Face)
        .map(|pick| model::bored(pick, &designs))
        .expect("the first board's top");
    assert_eq!(face.kind, model::PickKind::Face);
    let bottom = model::pick(&all, [125.5, -15.0, -1000.0], [0.0, 0.0, 1.0], PickMode::Axis)
        .map(|pick| model::bored(pick, &designs))
        .expect("the second board's bottom");
    assert_eq!(bottom.kind, model::PickKind::Bore);
    assert_eq!(bottom.number, 2);
    let spec = MateSpec {
        kind: MateKind::Fixed,
        limits: None,
        play_mm: d("0"),
    };
    let ops = model::mate(&doc, p, &top, board, &bottom, board, &spec).expect("fixed on H1");
    apply(&mut doc, &ops);
    let after = model::world_boxes(
        &model::members(&doc, p),
        &model::poses(&doc, p, &Travel::new()).expect("placed"),
        &designs,
    );
    assert!(close3(after[2].centre, [15.0, -10.0, 0.8]), "{:?}", after[2]);
    assert!(close3(after[2].axes[0], [1.0, 0.0, 0.0]), "{:?}", after[2]);
}

/// A ray meets the nearest face: straight down onto A's top, straight up onto B's bottom.
#[test]
fn a_ray_picks_the_nearest_face_where_it_meets_it() {
    let mut doc = Document::new();
    add(&mut doc, A, ["0", "0", "0"], "0");
    add(&mut doc, B, ["100", "50", "0"], "30");
    let all = boxes(&doc, &Travel::new());
    let top = model::pick(&all, [10.0, 5.0, 1000.0], [0.0, 0.0, -1.0], PickMode::Face).expect("a face");
    assert_eq!((top.number, top.face), (1, Face { axis: 2, positive: true }));
    assert!(near(top.point_mm[2], 8.0, 1e-9));
    let bottom = model::pick(&all, [100.0, 50.0, -1000.0], [0.0, 0.0, 1.0], PickMode::Face).expect("a face");
    assert_eq!((bottom.number, bottom.face), (2, Face { axis: 2, positive: false }));
    // From the side, along +x at A's height: A's −x face at x = −40.
    let side = model::pick(&all, [-1000.0, 0.0, 4.0], [1.0, 0.0, 0.0], PickMode::Face).expect("a face");
    assert_eq!((side.number, side.face), (1, Face { axis: 0, positive: false }));
    assert!(near(side.point_mm[0], -40.0, 1e-9));
    assert!(model::pick(&all, [500.0, 500.0, 1000.0], [0.0, 0.0, -1.0], PickMode::Face).is_none());
}

/// The point under the 3D camera's pixel is where its ray meets: A's top centre projected and
/// picked back is A's top at (0, 0, 8).
#[test]
fn the_3d_view_picks_the_face_under_the_pixel_it_drew() {
    let mut doc = Document::new();
    add(&mut doc, A, ["0", "0", "0"], "0");
    let all = boxes(&doc, &Travel::new());
    let camera = Camera::spatial();
    let (x, y, _) = camera.project([0.0, 0.0, 8.0]);
    let (from, dir) = camera.ray([x, y]);
    let pick = model::pick(&all, from, dir, PickMode::Face).expect("a face");
    assert_eq!(pick.face, Face { axis: 2, positive: true });
    assert!((0..3).all(|k| near(pick.point_mm[k], [0.0, 0.0, 8.0][k], 1e-6)), "{pick:?}");
    let drawn = picture::render(&all, &camera, &Marks::default());
    assert_eq!(drawn.len(), (W * H * 4) as usize);
    let i = 4 * ((y as usize) * W as usize + x as usize);
    assert_ne!(&drawn[i..i + 3], &[24, 27, 31], "A's top is drawn there");
}

/// Mating A's top to B's bottom seats B on A, square, and writes where it stands; the prismatic
/// joint then travels within its limits only.
#[test]
fn a_mate_seats_the_second_face_on_the_first_and_its_joint_holds_its_limits() {
    let (doc, b) = mated(MateKind::Prismatic, Some(("0", "30")));
    let at = root_mm(&doc, b);
    assert!((0..3).all(|k| near(at[k], [0.0, 0.0, 8.0][k], 1e-9)), "{at:?}");
    let p = placement(&doc);
    let turned = doc
        .resolve(&Occurrence {
            placement: p,
            path: vec![b],
        })
        .expect("it resolves")
        .pose
        .rotation;
    assert!(near(turned[3].abs(), 1.0, 1e-9), "B stands square on A: {turned:?}");

    let joint = model::joint(&doc, p, 1).expect("a joint");
    assert_eq!(joint.kind, MateKind::Prismatic);
    assert!(near(joint.lower, 0.0, 1e-12) && near(joint.upper, 0.03, 1e-12));
    let held = |v: f64, at: f64, limit: Option<&str>| {
        let (value, by) = joint.held(v);
        near(value, at, 1e-12) && by == limit
    };
    assert!(held(0.04, 0.03, Some("upper")));
    assert!(held(-0.01, 0.0, Some("lower")));
    assert!(held(0.01, 0.01, None));

    let travel = Travel::from([(joint.key.clone(), 0.03)]);
    let poses = model::poses(&doc, p, &travel).expect("placed");
    let lifted = poses[&b].metres().map(|m| m * 1e3);
    assert!(near(lifted[2], 38.0, 1e-9), "{lifted:?}");
    assert!(model::poses(&doc, p, &Travel::from([(joint.key, 0.04)])).is_err());
}

/// What a mate cannot be is refused by name: one occurrence on both sides, a joint without its
/// limits, limits on a mate that does not travel, limits that leave out where it is mated.
#[test]
fn a_mate_that_cannot_be_is_refused() {
    let mut doc = Document::new();
    add(&mut doc, A, ["0", "0", "0"], "0");
    add(&mut doc, B, ["100", "50", "0"], "0");
    let all = boxes(&doc, &Travel::new());
    let top = model::pick(&all, [10.0, 5.0, 1000.0], [0.0, 0.0, -1.0], PickMode::Face).expect("A's top");
    let side = model::pick(&all, [-1000.0, 0.0, 4.0], [1.0, 0.0, 0.0], PickMode::Face).expect("A's side");
    let bottom = model::pick(&all, [100.0, 50.0, -1000.0], [0.0, 0.0, 1.0], PickMode::Face).expect("B's bottom");
    let p = placement(&doc);
    let (ba, bb) = (block([80.0, 40.0, 8.0]), block([20.0, 10.0, 5.0]));
    let spec = |kind, limits: Option<(&str, &str)>| MateSpec {
        kind,
        limits: limits.map(|(lo, hi)| (d(lo), d(hi))),
        play_mm: d("0"),
    };
    let same = model::mate(&doc, p, &top, &ba, &side, &ba, &spec(MateKind::Fixed, None));
    assert!(same.unwrap_err().contains("both faces are on occurrence 1"));
    let open = model::mate(&doc, p, &top, &ba, &bottom, &bb, &spec(MateKind::Revolute, None));
    assert!(open.unwrap_err().contains("give its lower and upper limits"));
    let fixed = model::mate(
        &doc,
        p,
        &top,
        &ba,
        &bottom,
        &bb,
        &spec(MateKind::Fixed, Some(("0", "1"))),
    );
    assert!(fixed.unwrap_err().contains("leave the joint limits empty"));
    let away = model::mate(
        &doc,
        p,
        &top,
        &ba,
        &bottom,
        &bb,
        &spec(MateKind::Prismatic, Some(("5", "10"))),
    );
    assert!(away.unwrap_err().contains("stands at 0"));
}

/// The first collision along a removal path, exact for a block turned about z, with a witness on
/// each occurrence; sliding along a face it rests on is not a collision.
#[test]
fn removal_finds_the_first_collision_with_witnesses_on_both_occurrences() {
    for (turn, contact) in [("0", 20.0), ("45", 10.0 + (35.0 - 5.0 * 2f64.sqrt()) - 20.0)] {
        let (mut doc, _) = mated(MateKind::Fixed, None);
        add(&mut doc, C, ["35", "0", "8"], turn);
        let all = boxes(&doc, &Travel::new());
        let r = model::removal(&all, 2, &[([1.0, 0.0, 0.0], 60.0)]).expect("checked");
        let hit = r.first.as_ref().expect("a collision");
        assert!(near(hit.travel_mm, contact, 1e-3), "{turn}°: {hit:?}");
        assert_eq!((hit.against, hit.against_design.as_str()), (3, C));
        let x = 10.0 + contact;
        assert!(near(hit.witness_mm[0][0], x, 1e-3), "{turn}°: {hit:?}");
        assert!(near(hit.witness_mm[1][0], x, 1e-3), "{turn}°: {hit:?}");
        assert!(r.minimum_mm < 0.0, "B passes through C: {r:?}");
        assert!(model::removal_text(&r).contains("first collision after"));

        let up = model::removal(&all, 2, &[([0.0, 0.0, 1.0], 50.0)]).expect("checked");
        assert!(up.first.is_none(), "{turn}°: straight up clears C: {up:?}");
        assert!(near(up.minimum_mm, 0.0, 1e-9), "B starts touching A: {up:?}");
    }
}

#[test]
fn removal_distinguishes_unknown_extent_from_a_bounded_gap() {
    use lince_world::interference::spatial::Geometry;
    let (doc, _) = mated(MateKind::Fixed, None);
    let mut all = boxes(&doc, &Travel::new());
    let up = [([0., 0., 1.], 50.)];
    all[0].geometry = Geometry::Preview;
    let result = model::removal(&all, 2, &up).unwrap();
    assert!(model::removal_text(&result).contains("physical dimensions unverified"));
    all[0].geometry = Geometry::Box;
    all[0].limit_mm = 0.15;
    all[1].limit_mm = 0.10;
    let result = model::removal(&all, 2, &up).unwrap();
    assert!(result.first.is_none());
    assert!(result.unresolved.is_some());
    assert!(near(result.minimum_bound_mm, 0.25, 1e-8));
}

#[test]
fn a_tilted_block_is_checked_in_its_own_frame() {
    let (mut doc, _) = mated(MateKind::Fixed, None);
    add(&mut doc, C, ["35", "0", "8"], "0");
    let mut all = boxes(&doc, &Travel::new());
    let q = std::f64::consts::FRAC_1_SQRT_2;
    let b = all.iter_mut().find(|b| b.number == 3).unwrap();
    b.axes = [[1., 0., 0.], [0., q, q], [0., -q, q]];
    b.square = None;
    let r = model::removal(&all, 2, &[([1.0, 0.0, 0.0], 60.0)]).unwrap();
    assert!(near(r.first.unwrap().travel_mm, 20., 0.001));
}

/// Removal steps are taken in order: lifted 10 mm clear of C's top (z 18) first, B then passes
/// over C touching nothing; travel and contact count along the whole path.
#[test]
fn removal_steps_are_taken_in_order() {
    let (mut doc, _) = mated(MateKind::Fixed, None);
    add(&mut doc, C, ["35", "0", "8"], "0");
    let all = boxes(&doc, &Travel::new());
    let over = model::removal(&all, 2, &[([0.0, 0.0, 2.0], 10.0), ([1.0, 0.0, 0.0], 60.0)])
        .expect("checked");
    assert!(over.first.is_none(), "{over:?}");
    assert!(near(over.minimum_mm, 0.0, 1e-9), "B rests on A, then touches C's top: {over:?}");
    assert!(model::removal_text(&over).starts_with(
        "occurrence 2 along (0, 0, 1) for 10 mm, then (1, 0, 0) for 60 mm: no collision"
    ));
    // Lifted only 5 mm, B's right face meets C after 5 + 20 = 25 mm of travel, 5 mm up.
    let low = model::removal(&all, 2, &[([0.0, 0.0, 1.0], 5.0), ([1.0, 0.0, 0.0], 60.0)])
        .expect("checked");
    let hit = low.first.as_ref().expect("a collision");
    assert!(near(hit.travel_mm, 25.0, 1e-3), "{hit:?}");
    let shift = low.shift_at(hit.travel_mm);
    assert!((0..3).all(|k| near(shift[k], [20.0, 0.0, 5.0][k], 1e-3)), "{shift:?}");
    assert!(model::removal(&all, 2, &[]).is_err());
    assert!(model::removal(&all, 2, &[([0.0, 0.0, 0.0], 5.0)]).is_err());
}

// ---- 05 "Build the assembly", first checkbox: nesting, picks, freedoms, conflicts, STEP. ----

/// Every design of `doc`: the three parts and each subassembly expanded from them.
fn with_subassemblies(doc: &Document) -> BTreeMap<String, Design> {
    let mut all = designs();
    let keys: Vec<String> = doc
        .definitions
        .values()
        .filter(|d| d.name.starts_with(model::SUBASSEMBLY))
        .map(|d| d.name.to_string())
        .collect();
    for key in keys {
        let leaves = designs();
        let mut leaf = |k: &str| leaves.get(k).cloned().ok_or_else(|| format!("no {k}"));
        let made =
            model::subassembly_design(doc, &key, &mut leaf, 0).expect("the subassembly expands");
        all.insert(key, made);
    }
    all
}

fn nested_boxes(doc: &Document, travel: &Travel) -> Vec<model::WorldBox> {
    let p = placement(doc);
    let poses = model::poses(doc, p, travel).expect("the assembly is placed");
    model::world_boxes(&model::members(doc, p), &poses, &with_subassemblies(doc))
}

fn named<'a>(all: &'a [model::WorldBox], number: usize, name: &str) -> &'a model::WorldBox {
    all.iter()
        .find(|b| b.number == number && b.name == name)
        .unwrap_or_else(|| panic!("occurrence {number} has no block {name}: {all:?}"))
}

fn close(a: V3, b: V3, within: f64) -> bool {
    (0..3).all(|k| near(a[k], b[k], within))
}

fn group(doc: &mut Document, name: &str, numbers: &[usize]) -> SlotId {
    let (ops, slot) = model::make_subassembly(doc, placement(doc), name, numbers)
        .expect("the subassembly is made");
    apply(doc, &ops);
    slot
}

/// Making a subassembly moves nothing: B and C stand where they stood, now inside occurrence 2,
/// and a second occurrence of it at (0, −100, 0) holds them 100 mm down y. B keeps its 30° turn.
/// A repeated name, a missing occurrence and an empty list are refused.
#[test]
fn a_subassembly_holds_its_occurrences_where_they_stood_and_is_placed_again() {
    let mut doc = Document::new();
    add(&mut doc, A, ["0", "0", "0"], "0");
    add(&mut doc, B, ["100", "50", "0"], "30");
    add(&mut doc, C, ["35", "0", "8"], "0");
    group(&mut doc, "pair", &[2, 3]);
    let members = model::members(&doc, placement(&doc));
    assert_eq!(
        members.iter().map(|m| (m.number, m.design.as_str())).collect::<Vec<_>>(),
        vec![(1, A), (2, "subassembly:pair")]
    );
    let all = nested_boxes(&doc, &Travel::new());
    let b = named(&all, 2, "mechanical/b.json body");
    assert!(close(b.centre, [100.0, 50.0, 2.5], 1e-9), "{b:?}");
    let (s30, c30) = 30f64.to_radians().sin_cos();
    assert!(close(b.axes[0], [c30, s30, 0.0], 1e-9), "{b:?}");
    assert!(close(named(&all, 2, "mechanical/c.json body").centre, [35.0, 0.0, 13.0], 1e-9));
    assert!(close(named(&all, 1, "body").centre, [0.0, 0.0, 4.0], 1e-9));

    add(&mut doc, "subassembly:pair", ["0", "-100", "0"], "0");
    let all = nested_boxes(&doc, &Travel::new());
    assert!(close(named(&all, 3, "mechanical/b.json body").centre, [100.0, -50.0, 2.5], 1e-9));
    assert!(close(named(&all, 3, "mechanical/c.json body").centre, [35.0, -100.0, 13.0], 1e-9));
    // One design for the subassembly, placed twice.
    assert_eq!(
        doc.definitions
            .values()
            .filter(|d| &*d.name == "subassembly:pair")
            .count(),
        1
    );

    let p = placement(&doc);
    assert!(model::make_subassembly(&doc, p, "pair", &[1]).is_err());
    assert!(model::make_subassembly(&doc, p, "other", &[9]).is_err());
    assert!(model::make_subassembly(&doc, p, "other", &[]).is_err());
    assert!(model::make_subassembly(&doc, p, "", &[1]).is_err());
    assert!(model::add_occurrence(&doc, "subassembly:none", ["0", "0", "0"].map(d), d("0")).is_err());
    // A subassembly inside a subassembly: occurrences 1 and 2 (A and the pair) as "all".
    group(&mut doc, "all", &[1, 2]);
    let all = nested_boxes(&doc, &Travel::new());
    let numbers: Vec<usize> = model::members(&doc, placement(&doc)).iter().map(|m| m.number).collect();
    assert_eq!(numbers, vec![1, 2], "the second pair, then the new subassembly");
    assert!(close(
        named(&all, 2, "subassembly:pair mechanical/b.json body").centre,
        [100.0, 50.0, 2.5],
        1e-9
    ));
}

/// A mate from an occurrence to one outside is carried into the subassembly: the pair still
/// stands where the mate put B (on A's top, z 8 to 13), and its prismatic joint still pulls it
/// up, 30 mm to z 38. A joint between two occurrences inside is refused: a subassembly is rigid.
#[test]
fn a_mate_is_carried_into_the_subassembly_and_a_joint_inside_is_refused() {
    let (mut doc, _) = mated(MateKind::Prismatic, Some(("0", "30")));
    add(&mut doc, C, ["35", "0", "8"], "0");
    let refused = model::make_subassembly(&doc, placement(&doc), "ab", &[1, 2]).unwrap_err();
    assert!(refused.contains("prismatic joint") && refused.contains("rigid"), "{refused}");
    group(&mut doc, "bc", &[2, 3]);
    let p = placement(&doc);
    let all = nested_boxes(&doc, &Travel::new());
    assert!(close(named(&all, 2, "mechanical/b.json body").centre, [0.0, 0.0, 10.5], 1e-9));
    assert!(close(named(&all, 2, "mechanical/c.json body").centre, [35.0, 0.0, 13.0], 1e-9));
    let joint = model::joint(&doc, p, 1).expect("the joint, now to the subassembly");
    let travel = Travel::from([(joint.key, 0.030)]);
    let all = nested_boxes(&doc, &travel);
    assert!(close(named(&all, 2, "mechanical/b.json body").centre, [0.0, 0.0, 40.5], 1e-9));
    assert_eq!(
        model::freedoms(&doc, p).expect("solved"),
        "occurrence 1: ground of its group · occurrence 2: 1 freedom(s) from occurrence 1 · the \
         mated occurrences keep 1 freedom(s)"
    );
}

/// A hinge on two picked edges. A's top-left edge (x −40, z 8, along y) and B's bottom-right edge
/// (B's own x 10, z 0, along y) meet with B's bottom against the plane of A's top: B lies out to
/// the left, x −60 to −40, z 8 to 13, centre (−50, 0, 10.5). Turned 90° about the hinge, B stands
/// up over the edge: centre (−40 + 2.5, 0, 8 + 10) = (−37.5, 0, 18).
#[test]
fn a_hinge_on_two_picked_edges_turns_about_them() {
    let mut doc = Document::new();
    add(&mut doc, A, ["0", "0", "0"], "0");
    add(&mut doc, B, ["100", "50", "0"], "0");
    add(&mut doc, C, ["0", "200", "0"], "0");
    let all = boxes(&doc, &Travel::new());
    let edge_a = model::pick(&all, [-39.0, 0.0, 1000.0], [0.0, 0.0, -1.0], PickMode::Axis)
        .expect("A's top");
    assert_eq!(
        edge_a.kind,
        model::PickKind::Axis {
            along: 1,
            side: 0,
            positive: false
        }
    );
    assert!(edge_a.text().contains("top edge along y at -x"), "{}", edge_a.text());
    let edge_b = model::pick(&all, [109.0, 50.0, -1000.0], [0.0, 0.0, 1.0], PickMode::Axis)
        .expect("B's bottom");
    assert_eq!(
        edge_b.kind,
        model::PickKind::Axis {
            along: 1,
            side: 0,
            positive: true
        }
    );
    let spec = MateSpec {
        kind: model::kind("hinge").expect("a hinge is revolute"),
        limits: Some((d("0"), d("180"))),
        play_mm: d("0"),
    };
    assert_eq!(spec.kind, MateKind::Revolute);
    let ops = model::mate(
        &doc,
        placement(&doc),
        &edge_a,
        &block([80.0, 40.0, 8.0]),
        &edge_b,
        &block([20.0, 10.0, 5.0]),
        &spec,
    )
    .expect("hinged");
    apply(&mut doc, &ops);
    let flat = boxes(&doc, &Travel::new());
    assert!(close(flat[1].centre, [-50.0, 0.0, 10.5], 1e-9), "{:?}", flat[1]);
    let p = placement(&doc);
    let joint = model::joint(&doc, p, 1).expect("the hinge");
    let up = boxes(&doc, &Travel::from([(joint.key, 90.0)]));
    assert!(close(up[1].centre, [-37.5, 0.0, 18.0], 1e-9), "{:?}", up[1]);
    assert_eq!(
        model::freedoms(&doc, p).expect("solved"),
        "occurrence 1: ground of its group · occurrence 2: 1 freedom(s) from occurrence 1 · \
         occurrence 3: unmated, held where it was placed · the mated occurrences keep 1 \
         freedom(s)"
    );
    assert!(model::kind("slide").is_ok_and(|k| k == MateKind::Prismatic));
}

/// Two picked frames, fixed: B's origin and axes on A's, so B turned 30° at (100, 50, 0) stands
/// unturned at the origin, its box centred on (0, 0, 2.5).
#[test]
fn two_picked_frames_fix_the_origins_together() {
    let mut doc = Document::new();
    add(&mut doc, A, ["0", "0", "0"], "0");
    add(&mut doc, B, ["100", "50", "0"], "30");
    let all = boxes(&doc, &Travel::new());
    let a = model::pick(&all, [10.0, 5.0, 1000.0], [0.0, 0.0, -1.0], PickMode::Frame).expect("A");
    let b = model::pick(&all, [100.0, 50.0, 1000.0], [0.0, 0.0, -1.0], PickMode::Frame).expect("B");
    assert_eq!(a.kind, model::PickKind::Frame);
    assert!(b.text().contains("origin frame"), "{}", b.text());
    let spec = MateSpec {
        kind: MateKind::Fixed,
        limits: None,
        play_mm: d("0"),
    };
    let ops = model::mate(
        &doc,
        placement(&doc),
        &a,
        &block([80.0, 40.0, 8.0]),
        &b,
        &block([20.0, 10.0, 5.0]),
        &spec,
    )
    .expect("fixed");
    apply(&mut doc, &ops);
    let after = boxes(&doc, &Travel::new());
    assert!(close(after[1].centre, [0.0, 0.0, 2.5], 1e-9), "{:?}", after[1]);
    assert!(close(after[1].axes[0], [1.0, 0.0, 0.0], 1e-9), "{:?}", after[1]);
    assert!(model::PickMode::of("edge").is_ok_and(|m| m == PickMode::Axis));
    assert!(model::PickMode::of("vertex").is_err());
}

/// A conflict is traced to its mates. B and C are both fixed at A's origin by their frames
/// (mates 1 and 2); seating C's bottom on B's top (z 5) would put C 5 mm from where mate 2 holds
/// it, so the new mate is refused, naming all three.
#[test]
fn a_conflict_is_traced_to_every_mate_of_its_loop() {
    let mut doc = Document::new();
    add(&mut doc, A, ["0", "0", "0"], "0");
    add(&mut doc, B, ["100", "50", "0"], "0");
    add(&mut doc, C, ["0", "200", "0"], "0");
    let fixed = MateSpec {
        kind: MateKind::Fixed,
        limits: None,
        play_mm: d("0"),
    };
    let sizes = [[80.0, 40.0, 8.0], [20.0, 10.0, 5.0], [10.0, 10.0, 10.0]];
    let only = |doc: &Document, number: usize| {
        boxes(doc, &Travel::new())
            .into_iter()
            .filter(|b| b.number == number)
            .collect::<Vec<_>>()
    };
    for other in [2, 3] {
        let a = model::pick(&only(&doc, 1), [0.0, 0.0, 1000.0], [0.0, 0.0, -1.0], PickMode::Frame)
            .expect("A");
        let at = only(&doc, other)[0].centre;
        let b = model::pick(
            &only(&doc, other),
            [at[0], at[1], 1000.0],
            [0.0, 0.0, -1.0],
            PickMode::Frame,
        )
        .expect("the other");
        let ops = model::mate(
            &doc,
            placement(&doc),
            &a,
            &block(sizes[0]),
            &b,
            &block(sizes[other - 1]),
            &fixed,
        )
        .expect("fixed at the origin");
        apply(&mut doc, &ops);
    }
    let top = model::pick(&only(&doc, 2), [0.0, 0.0, 1000.0], [0.0, 0.0, -1.0], PickMode::Face)
        .expect("B's top");
    let bottom = model::pick(&only(&doc, 3), [0.0, 0.0, -1000.0], [0.0, 0.0, 1.0], PickMode::Face)
        .expect("C's bottom");
    let refused = model::mate(
        &doc,
        placement(&doc),
        &top,
        &block(sizes[1]),
        &bottom,
        &block(sizes[2]),
        &fixed,
    )
    .unwrap_err();
    for named in [
        "conflict:",
        "mate 1 (occurrence 1–occurrence 2)",
        "mate 2 (occurrence 1–occurrence 3)",
        "the new mate (occurrence 2–occurrence 3)",
        " 5 mm and 0.0000° apart",
    ] {
        assert!(refused.contains(named), "{named}: {refused}");
    }
}

/// The solved poses as shown, and an exploded view that leaves them alone. A at the origin and
/// C at (35, 0, 8): their middles (0, 0, 4) and (35, 0, 13) average (17.5, 0, 8.5), so exploded
/// 10 mm A goes (−17.5, 0, −4.5) / 18.0693 × 10 = (−9.68493, 0, −2.49041) from where it was.
#[test]
fn solved_poses_are_shown_and_an_exploded_view_leaves_them_alone() {
    let mut doc = Document::new();
    add(&mut doc, A, ["0", "0", "0"], "0");
    add(&mut doc, B, ["100", "50", "0"], "30");
    let p = placement(&doc);
    assert_eq!(
        model::solved_text(&doc, p).expect("solved"),
        "occurrence 1 at (0, 0, 0) mm, x (1, 0, 0), z (0, 0, 1) · occurrence 2 at (100, 50, 0) \
         mm, x (0.866, 0.5, 0), z (0, 0, 1)"
    );
    let mut doc = Document::new();
    add(&mut doc, A, ["0", "0", "0"], "0");
    add(&mut doc, C, ["35", "0", "8"], "0");
    let before = doc.clone();
    let all = boxes(&doc, &Travel::new());
    let apart = model::exploded(&all, 10.0);
    assert!(close(apart[0].centre, [-9.68493, 0.0, 4.0 - 2.49041], 1e-4), "{:?}", apart[0]);
    assert!(close(all[0].centre, [0.0, 0.0, 4.0], 1e-9));
    assert_eq!(doc, before);
}

/// The STEP AP242 placements, read back by following the file's own references from each
/// usage to its placement: A at the origin, the pair at the origin and at (0, −100, 0), and
/// inside the pair B at (100, 50, 0) turned 30° and C at (35, 0, 8). Five products (the
/// assembly, A, the pair, B, C) and five usages, every reference resolving, the same bytes twice.
#[test]
fn the_step_placements_are_the_definitions() {
    let mut doc = Document::new();
    add(&mut doc, A, ["0", "0", "0"], "0");
    add(&mut doc, B, ["100", "50", "0"], "30");
    add(&mut doc, C, ["35", "0", "8"], "0");
    group(&mut doc, "pair", &[2, 3]);
    add(&mut doc, "subassembly:pair", ["0", "-100", "0"], "0");
    let p = placement(&doc);
    let written = super::step::write(&doc, p, "Fit").expect("written");
    assert_eq!((written.products, written.occurrences), (5, 5));
    assert_eq!(super::step::write(&doc, p, "Fit").expect("again").bytes, written.bytes);
    let text = String::from_utf8(written.bytes).expect("ASCII");
    assert!(text.starts_with("ISO-10303-21;\nHEADER;\n"));
    assert!(text.contains("FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF"));
    assert!(text.ends_with("ENDSEC;\nEND-ISO-10303-21;\n"));

    // The data section as id -> body.
    let entities: BTreeMap<usize, String> = text
        .lines()
        .filter_map(|l| {
            let rest = l.strip_prefix('#')?;
            let (id, body) = rest.split_once('=')?;
            Some((id.parse().ok()?, body.strip_suffix(';')?.to_owned()))
        })
        .collect();
    let refs = |body: &str| -> Vec<usize> {
        let mut out = Vec::new();
        let b = body.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'#' {
                let start = i + 1;
                let mut end = start;
                while end < b.len() && b[end].is_ascii_digit() {
                    end += 1;
                }
                out.push(body[start..end].parse().expect("a reference"));
                i = end;
            } else {
                i += 1;
            }
        }
        out
    };
    for body in entities.values() {
        for r in refs(body) {
            assert!(entities.contains_key(&r), "#{r} in {body}");
        }
    }
    let numbers = |body: &str| -> V3 {
        let inner = &body[body.find(",(").expect("a list") + 2..body.rfind("))").expect("end")];
        let v: Vec<f64> = inner.split(',').map(|t| t.parse().expect("a real")).collect();
        [v[0], v[1], v[2]]
    };
    let placement_of = |name: &str| -> Vec<(V3, V3, V3)> {
        let mut found = Vec::new();
        for (id, body) in &entities {
            if !body.starts_with("NEXT_ASSEMBLY_USAGE_OCCURRENCE(")
                || !body.contains(&format!(",'{name}',"))
            {
                continue;
            }
            let shape = entities
                .iter()
                .find(|(_, b)| *b == &format!("PRODUCT_DEFINITION_SHAPE('','',#{id})"))
                .map(|(k, _)| *k)
                .expect("its shape");
            let cdsr = entities
                .values()
                .find(|b| {
                    b.starts_with("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(")
                        && refs(b).get(1) == Some(&shape)
                })
                .expect("its representation");
            let relation = &entities[&refs(cdsr)[0]];
            let idt = refs(relation)[2];
            let at = &entities[&refs(&entities[&idt])[1]];
            assert!(at.starts_with("AXIS2_PLACEMENT_3D("), "{at}");
            let [point, z, x] = refs(at)[..] else {
                panic!("{at}");
            };
            found.push((
                numbers(&entities[&point]),
                numbers(&entities[&z]),
                numbers(&entities[&x]),
            ));
        }
        found
    };
    let up = [0.0, 0.0, 1.0];
    let (s30, c30) = 30f64.to_radians().sin_cos();
    let expect = |name: &str, wanted: &[(V3, V3)]| {
        let got = placement_of(name);
        assert_eq!(got.len(), wanted.len(), "{name}: {got:?}");
        for (g, (at, x)) in got.iter().zip(wanted) {
            assert!(close(g.0, *at, 1e-6) && close(g.1, up, 1e-9) && close(g.2, *x, 1e-8), "{name}: {g:?}");
        }
    };
    expect("occurrence 1", &[([0.0; 3], [1.0, 0.0, 0.0])]);
    expect("occurrence 2", &[([0.0; 3], [1.0, 0.0, 0.0])]);
    expect("occurrence 3", &[([0.0, -100.0, 0.0], [1.0, 0.0, 0.0])]);
    expect("slot 1", &[([100.0, 50.0, 0.0], [c30, s30, 0.0])]);
    expect("slot 2", &[([35.0, 0.0, 8.0], [1.0, 0.0, 0.0])]);
    assert_eq!(text.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count(), 5);
    assert_eq!(text.matches("=PRODUCT(").count(), 5);
}

// ---- 05 "Build the assembly", second checkbox: the connection and the ordered release. ----
//
// Millimetres, each part centred on its own origin with its base on z = 0:
//   - base 80 × 40 × 8 at the origin: z 0 to 8;
//   - pod 20 × 10 × 5 at (0, 0, 8): x −10 to 10, y −5 to 5, z 8 to 13 — the leaving part,
//     inserted along −z;
//   - plug 4 × 4 × 4 at (12, 0, 8): x 10 to 14, z 8 to 12, against the pod's right face;
//   - bridge 30 × 10 × 4 at (5, 0, 40): x −10 to 20, y −5 to 5, z 40 to 44 (a blocked screw).
// Step 1: the t10 driver, 6 × 6 × 80, its tip reaching screw-1 at (−5, 0, 13) along −z over
// 50 mm: it ends at z 13 to 93 and starts at z 63 to 143, x −8 to −2. Past the base alone its
// least clearance is the 13 − 8 = 5 mm to the base's top; under the bridge its tip meets the
// bridge's top, z 44, after 63 − 44 = 19 mm. Step 2: fingers 20 × 15 × 4 reaching the latch at
// (−10, 0, 10.5) along +x over 30 mm, then 2 mm of latch travel: z 8.5 to 12.5, 0.5 mm over the
// base all the way. Step 3: the plug pulled 15 mm along +x, resting on the base and leaving the
// pod: least clearance 0. Step 4: the pod lifted 60 mm, back along its insertion, resting on the
// base: least clearance 0; under the bridge its top, z 13, meets it at z 40 after 27 mm.

fn release_designs() -> BTreeMap<String, Design> {
    [
        ("mechanical/base.json", [80.0, 40.0, 8.0]),
        ("mechanical/pod.json", [20.0, 10.0, 5.0]),
        ("mechanical/plug.json", [4.0, 4.0, 4.0]),
        ("mechanical/bridge.json", [30.0, 10.0, 4.0]),
    ]
    .into_iter()
    .map(|(key, size)| {
        (
            key.to_owned(),
            Design {
                key: key.to_owned(),
                blocks: vec![block(size)],
                holes: Vec::new(),
                assumed: Vec::new(),
            },
        )
    })
    .collect()
}

fn released() -> lince_ailuros_project::removals::Release {
    use lince_ailuros_project::removals::{Act, Fastener, Latch, Release, Tool};
    let p = |x: &str, y: &str, z: &str| [d(x), d(y), d(z)];
    Release {
        insertion: p("0", "0", "-1"),
        play_mm: d("0.2"),
        fasteners: vec![Fastener {
            name: "screw-1".into(),
            kind: "M3 × 8 socket cap screw".into(),
            tool: "t10".into(),
        }],
        latches: vec![Latch {
            name: "tab".into(),
            travel_mm: d("2"),
        }],
        keys: vec!["offset tab, one way in".into()],
        contacts: vec!["pod foot on base top".into()],
        tools: vec![Tool {
            name: "t10".into(),
            size_mm: p("6", "6", "80"),
        }],
        steps: vec![
            Act::Tool {
                fastener: "screw-1".into(),
                at: p("-5", "0", "13"),
                along: p("0", "0", "-1"),
                distance_mm: d("50"),
            },
            Act::Fingers {
                latch: Some("tab".into()),
                at: p("-10", "0", "10.5"),
                along: p("1", "0", "0"),
                distance_mm: d("30"),
                size_mm: p("20", "15", "4"),
            },
            Act::Plug {
                plug: Vec::new(),
                along: p("1", "0", "0"),
                distance_mm: d("15"),
            },
            Act::Part,
        ],
    }
}

/// The release's tool, fingers, plug and leaving part are each carried along their own path past
/// what still stands: clear with the bridge away, blocked at the screw under it.
#[test]
fn release_checks_the_tool_fingers_plug_and_leaving_part_at_each_step() {
    use lince_ailuros_project::removals::Act;
    let mut doc = Document::new();
    add(&mut doc, "mechanical/base.json", ["0", "0", "0"], "0");
    add(&mut doc, "mechanical/pod.json", ["0", "0", "8"], "0");
    let plug = add(&mut doc, "mechanical/plug.json", ["12", "0", "8"], "0");
    let mut release = released();
    release.steps[2] = Act::Plug {
        plug: vec![plug],
        along: [d("1"), d("0"), d("0")],
        distance_mm: d("15"),
    };
    let number_of = |p: &[SlotId]| (p == [plug]).then_some(3);
    let all = |doc: &Document| {
        let at = placement(doc);
        let poses = model::poses(doc, at, &Travel::new()).expect("placed");
        model::world_boxes(&model::members(doc, at), &poses, &release_designs())
    };
    let up = [([0.0, 0.0, 1.0], 60.0)];

    let clear = model::release(&all(&doc), 2, &up, &release, &number_of).expect("checked");
    assert_eq!(clear.len(), 4);
    let least: Vec<f64> = clear
        .iter()
        .map(|s| s.found.as_ref().expect("something stands").minimum_mm)
        .collect();
    for (got, want) in least.iter().zip([5.0, 0.5, 0.0, 0.0]) {
        assert!(near(*got, want, 1e-3), "{least:?}");
    }
    assert_eq!(
        model::release_text(&clear, 0.2),
        "releasable in 4 step(s), play 0.2 mm · step 1 t10 undoing screw-1: clear, least \
         clearance 5 mm · step 2 fingers pressing tab 2 mm: clear, least clearance 0.5 mm · step 3 \
         plug, occurrence 3: clear, least clearance 0 mm · step 4 the part, occurrence 2: clear, \
         least clearance 0 mm"
    );

    // The bridge over the screw: the driver meets it after 19 mm, the pod after 27 mm.
    add(&mut doc, "mechanical/bridge.json", ["5", "0", "40"], "0");
    let blocked = model::release(&all(&doc), 2, &up, &release, &number_of).expect("checked");
    let tool = blocked[0].found.as_ref().and_then(|r| r.first.clone()).expect("the driver hits");
    assert!(near(tool.travel_mm, 19.0, 1e-3), "{tool:?}");
    assert_eq!((tool.against, tool.against_design.as_str()), (4, "mechanical/bridge.json"));
    assert!(near(tool.witness_mm[0][2], 44.0, 1e-3) && near(tool.witness_mm[1][2], 44.0, 1e-3));
    let pod = blocked[3].found.as_ref().and_then(|r| r.first.clone()).expect("the pod hits");
    assert!(near(pod.travel_mm, 27.0, 1e-3), "{pod:?}");
    assert!(model::release_text(&blocked, 0.2).starts_with("blocked at step 1 · step 1 t10 undoing screw-1: first collision after 19 mm"));

    // Leaving sideways instead of back along its insertion is a finding of its own.
    let sideways = model::release(&all(&doc), 2, &[([1.0, 0.0, 0.0], 5.0)], &release, &number_of)
        .expect("checked");
    assert_eq!(
        sideways[3].finding.as_deref(),
        Some("it leaves along (1, 0, 0), not back along its insertion (0, 0, 1)")
    );
    // An order that leaves the screw holding is refused before any path is swept.
    let mut early = release.clone();
    early.steps.remove(0);
    let refused = model::release(&all(&doc), 2, &up, &early, &number_of).unwrap_err();
    assert!(refused.contains("screw-1"), "{refused}");
}

#[test]
fn motion_receives_the_solved_joint_and_contact_pair() {
    let (doc, _) = mated(MateKind::Prismatic, Some(("0", "30")));
    let placement = placement(&doc);
    let travel = Travel::new();
    let scene = super::Scene {
        placement,
        designs: designs(),
        members: model::members(&doc, placement),
        boxes: boxes(&doc, &travel),
    };
    let (s, _) = lince_ailuros_project::session::Session::new_project(
        "Contact",
        lince_ailuros_project::session::Seed::Sheet,
    )
    .unwrap();
    let mut plan = super::routing::read(&s).unwrap();
    for (m, d) in scene.members.iter().zip([0.2, 0.3]) {
        plan.limits.insert(m.slot.to_string(), d);
    }
    let (report, k) = super::handoff::inspect(&doc, &scene, &travel, &plan).unwrap();
    assert!(report[0].contains("unresolved contact"));
    assert_eq!(k.constraints.len(), 1);
    let joint = &k.constraints[0];
    assert_eq!(joint.limits, Some((0., 0.03)));
    assert!(near(joint.anchor_a.origin_m[2], 0.008, 1e-9));
    assert!(near(joint.anchor_b.origin_m[2], 0.008, 1e-9));
    assert_eq!(k.contacts.len(), 1);
    assert!(near(k.contacts[0].bound_m, 0.0005, 1e-8));
    assert!(near(k.contacts[0].points_m[0][2], 0.008, 1e-8));

    plan.limits.clear();
    let (lines, _) = super::handoff::inspect(&doc, &scene, &travel, &plan).unwrap();
    assert!(lines[0].contains("nominal mate contact"));
    let mut doc = doc;
    doc.placements.get_mut(&placement).unwrap().mates[0].tolerance.linear = d("0.0004");
    let (lines, k) = super::handoff::inspect(&doc, &scene, &travel, &plan).unwrap();
    assert!(lines[0].contains("unresolved contact") && lines[0].contains("mate 1"));
    assert!(near(k.contacts[0].bound_m, 0.0004, 1e-8));
}
