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

use super::model::{self, Block, Design, Face, MateSpec, Travel, V3};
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
    Block {
        name: "body".to_owned(),
        centre: [0.0, 0.0, size[2] / 2.0],
        half: size.map(|s| s / 2.0),
        yaw: 0.0,
    }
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
    let top = model::pick(&all, [10.0, 5.0, 1000.0], [0.0, 0.0, -1.0]).expect("A's top");
    let bottom = model::pick(&all, [100.0, 50.0, -1000.0], [0.0, 0.0, 1.0]).expect("B's bottom");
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
/// at x = 0), and the bore it does not subtract is said.
#[test]
fn a_part_is_boxed_by_its_extent_and_its_unsubtracted_bore_is_said() {
    let bytes = plate(80.0, 40.0, 8.0, 10.0).expect("the plate").to_json();
    let design = model::part_design("mechanical/plate.json", &bytes).expect("a design");
    let [one] = design.blocks.as_slice() else {
        panic!("one block: {:?}", design.blocks);
    };
    assert!(near(one.half[0], 40.0, 1e-9) && near(one.half[1], 20.0, 1e-9));
    assert!(near(one.half[2], 4.0, 1e-9));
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

/// A ray meets the nearest face: straight down onto A's top, straight up onto B's bottom.
#[test]
fn a_ray_picks_the_nearest_face_where_it_meets_it() {
    let mut doc = Document::new();
    add(&mut doc, A, ["0", "0", "0"], "0");
    add(&mut doc, B, ["100", "50", "0"], "30");
    let all = boxes(&doc, &Travel::new());
    let top = model::pick(&all, [10.0, 5.0, 1000.0], [0.0, 0.0, -1.0]).expect("a face");
    assert_eq!((top.number, top.face), (1, Face { axis: 2, positive: true }));
    assert!(near(top.point_mm[2], 8.0, 1e-9));
    let bottom = model::pick(&all, [100.0, 50.0, -1000.0], [0.0, 0.0, 1.0]).expect("a face");
    assert_eq!((bottom.number, bottom.face), (2, Face { axis: 2, positive: false }));
    // From the side, along +x at A's height: A's −x face at x = −40.
    let side = model::pick(&all, [-1000.0, 0.0, 4.0], [1.0, 0.0, 0.0]).expect("a face");
    assert_eq!((side.number, side.face), (1, Face { axis: 0, positive: false }));
    assert!(near(side.point_mm[0], -40.0, 1e-9));
    assert!(model::pick(&all, [500.0, 500.0, 1000.0], [0.0, 0.0, -1.0]).is_none());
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
    let pick = model::pick(&all, from, dir).expect("a face");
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
    let top = model::pick(&all, [10.0, 5.0, 1000.0], [0.0, 0.0, -1.0]).expect("A's top");
    let side = model::pick(&all, [-1000.0, 0.0, 4.0], [1.0, 0.0, 0.0]).expect("A's side");
    let bottom = model::pick(&all, [100.0, 50.0, -1000.0], [0.0, 0.0, 1.0]).expect("B's bottom");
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

/// A tilted block is refused by name rather than checked as if upright.
#[test]
fn a_tilted_block_is_refused_by_the_removal_check() {
    let (doc, _) = mated(MateKind::Fixed, None);
    let mut all = boxes(&doc, &Travel::new());
    all[0].square = None;
    let refused = model::removal(&all, 2, &[([1.0, 0.0, 0.0], 60.0)]).unwrap_err();
    assert!(refused.contains("tilted"), "{refused}");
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
