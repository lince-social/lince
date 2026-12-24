//! Ailuros 05 · `connector_clearance` and `removal_path`.
//!
//! The board and opening are the Record's own, from `institute/trails/final/ailuros/05-assembly.lingua`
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

use std::collections::BTreeMap;
use std::path::Path;

use lince_ecad::prototype::divider_board;
use lince_ecad::{Document as Board, Pin};
use lince_journal::model::{Edit as StoreEdit, ModelStore};
use lince_scene::doc::{
    Coordinate, Definition, DefinitionKind, DocOp, Occurrence, Placement, Pose, Slot,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use lince_world::interference::{self, Body, Placed, Transform};
use lince_world::opening::{self, Opening};

/// 05 reads nominal coordinates within 0.001 mm.
const NOMINAL_MM: f64 = 0.001;

/// The seven electrical terminals of the packaged example, as recorded in `bench/contacts.csv`.
/// The jumper ends W1 and W2 are not component terminals.
const TERMINALS: [&str; 7] = ["J1.1", "J1.2", "J1.3", "R1.1", "R1.2", "R2.1", "R2.2"];

/// `mechanical/opening.json` exactly as the Record prints it.
const OPENING_JSON: &str = r#"{
  "occurrence": "head-test",
  "frame": "board-top",
  "port": "sense",
  "opening_centre_x_mm": 10,
  "opening_width_mm": 6,
  "plug_width_mm": 5
}"#;

/// J1's footprint origin along x, read from the routed board: the plug is centred on it.
fn j1_x_mm(board: &Board) -> f64 {
    let j1 = board
        .design()
        .instances
        .values()
        .find(|i| i.label == "J1")
        .expect("J1 on the board");
    j1.board_at[0] as f64 / 1e6
}

/// Every component terminal of the board and the net it is connected to, by `label.pin`.
fn terminal_nets(board: &Board) -> BTreeMap<String, String> {
    let design = board.design();
    let mut out = BTreeMap::new();
    for (id, instance) in &design.instances {
        for (terminal, t) in &design.parts[&instance.part].terminals {
            let pin = Pin {
                instance: *id,
                terminal: *terminal,
            };
            let net = design
                .select(pin)
                .and_then(|s| s.net)
                .map(|n| design.nets[&n].name.clone())
                .unwrap_or_default();
            out.insert(format!("{}.{}", instance.label, t.pin), net);
        }
    }
    out
}

fn save_board(root: &Path, board: &Board) {
    let dir = root.join("electronics");
    std::fs::create_dir_all(&dir).expect("electronics/");
    std::fs::write(
        dir.join("board.json"),
        board.save().expect("the board saves"),
    )
    .expect("written");
}

fn open_board(root: &Path) -> Board {
    let bytes = std::fs::read(root.join("electronics").join("board.json")).expect("the board file");
    Board::reopen(&bytes).expect("the board reopens")
}

/// The head-test assembly: the housing at the assembly's origin and the board 2 mm up inside
/// it, placed once, journaled in the one store under `model/`.
struct Head {
    placement: SlotId,
    housing: SlotId,
    board: SlotId,
}

impl Head {
    fn create(root: &Path) -> Head {
        let part = |name: &str, slots: BTreeMap<SlotId, Slot>| Definition {
            part: ObjectId::generate(),
            name: Text::from(name),
            kind: DefinitionKind::Part,
            source: None,
            requires: Vec::new(),
            local_only: false,
            slots,
        };
        let (housing, board, placement) =
            (SlotId::generate(), SlotId::generate(), SlotId::generate());
        let (housing_def, board_def, head_def) = (
            RevisionId::generate(),
            RevisionId::generate(),
            RevisionId::generate(),
        );
        let slot = |definition, z_mm: f64| Slot {
            definition,
            pose: Pose::at([0.0, 0.0, z_mm / 1000.0].map(Coordinate::binary)),
            parent: None,
        };
        let ops = vec![
            DocOp::Define {
                key: housing_def,
                definition: part("housing", BTreeMap::new()),
            },
            DocOp::Define {
                key: board_def,
                definition: part("board", BTreeMap::new()),
            },
            DocOp::Define {
                key: head_def,
                definition: part(
                    "head-test",
                    BTreeMap::from([
                        (housing, slot(housing_def, 0.0)),
                        (board, slot(board_def, 2.0)),
                    ]),
                ),
            },
            DocOp::Place {
                slot: placement,
                placement: Placement::new(head_def, Pose::IDENTITY),
            },
        ];
        let mut store =
            ModelStore::create_dir(&root.join("model"), lince_scene::doc::Document::new())
                .expect("a store");
        store
            .accept(&StoreEdit {
                request: Text::from("place the head"),
                actor: None,
                ops,
            })
            .expect("placed");
        store.snapshot().expect("snapshot");
        Head {
            placement,
            housing,
            board,
        }
    }

    fn occurrence(&self, slot: SlotId) -> Vec<SlotId> {
        vec![self.placement, slot]
    }

    /// The board's pose in the assembly's root frame, read from the reopened store.
    fn board_pose(&self, root: &Path) -> Pose {
        let (store, opened) = ModelStore::open_dir(&root.join("model")).expect("the store reopens");
        assert!(opened.notices.is_empty(), "{:?}", opened.notices);
        store
            .document()
            .resolve(&Occurrence {
                placement: self.placement,
                path: vec![self.board],
            })
            .expect("the board occurrence")
            .pose
    }
}

/// Ailuros 05 `connector_clearance`, end to end through the files: J1's position is read from
/// the routed board each time, the opening from `mechanical/opening.json`, and the board's place
/// in the assembly from the journal.
#[test]
fn connector_clearance() {
    let root = tempfile::tempdir().expect("a scratch package");
    let root = root.path();
    let head = Head::create(root);
    let (plug, housing) = (head.occurrence(head.board), head.occurrence(head.housing));
    let mut board = divider_board().expect("the routed divider");
    save_board(root, &board);
    std::fs::create_dir_all(root.join("mechanical")).expect("mechanical/");
    std::fs::write(Opening::path(root), OPENING_JSON).expect("the Record's opening.json");
    let nets = terminal_nets(&board);
    assert_eq!(
        nets.keys().map(String::as_str).collect::<Vec<_>>(),
        TERMINALS,
        "the seven component terminals of the example"
    );
    assert!(
        nets.values().all(|n| !n.is_empty()),
        "every terminal is on a net: {nets:?}"
    );
    let board_pose = head.board_pose(root);

    // Initial fit: +0.50 mm, read from the files.
    let opening = Opening::open(root).expect("the opening");
    let x = j1_x_mm(&open_board(root));
    assert!((x - 10.).abs() <= NOMINAL_MM, "J1 stands at x = {x} mm");
    let first = opening.right_gap(x, &plug, &housing);
    assert!(
        (first.gap_mm - 0.50).abs() <= NOMINAL_MM,
        "{}",
        first.gap_mm
    );
    assert!(first.clear());
    // The witnesses are keyed to the two occurrences, so both ends can be framed.
    assert_eq!(first.witness[0].occurrence, plug);
    assert_eq!(first.witness[1].occurrence, housing);
    assert!((first.witness[0].point_mm[0] - 12.50).abs() <= NOMINAL_MM);
    assert!((first.witness[1].point_mm[0] - 13.00).abs() <= NOMINAL_MM);
    assert_eq!(first.witness[0].feature.as_deref(), Some("section"));
    // The left side has the other half of the 1 mm of play.
    assert!((opening.left_gap(x, &plug, &housing).gap_mm - 0.50).abs() <= NOMINAL_MM);

    // Move J1 right by 1 mm on the board and save it: the right gap becomes −0.50 mm.
    let revision = board.revision();
    board
        .edit(revision, |d| {
            let j1 = d
                .instances
                .values_mut()
                .find(|i| i.label == "J1")
                .ok_or("no J1")?;
            j1.board_at[0] += 1_000_000;
            Ok(())
        })
        .expect("J1 moves");
    save_board(root, &board);
    let moved = open_board(root);
    let x = j1_x_mm(&moved);
    assert!((x - 11.).abs() <= NOMINAL_MM, "J1 stands at x = {x} mm");
    let second = Opening::open(root)
        .expect("the opening")
        .right_gap(x, &plug, &housing);
    assert!(
        (second.gap_mm + 0.50).abs() <= NOMINAL_MM,
        "{}",
        second.gap_mm
    );
    assert!(second.interfering() && !second.clear());
    let board_bytes = std::fs::read(root.join("electronics").join("board.json")).expect("bytes");

    // Change only the opening, then reopen everything from the files: +0.50 mm again.
    let mut repaired = Opening::open(root).expect("the opening");
    repaired.opening_centre_x_mm = 11.;
    repaired.save(root).expect("the opening saved");
    let reopened_board = open_board(root);
    let x = j1_x_mm(&reopened_board);
    let third = Opening::open(root)
        .expect("the reopened opening")
        .right_gap(x, &plug, &housing);
    assert!(
        (third.gap_mm - 0.50).abs() <= NOMINAL_MM,
        "{}",
        third.gap_mm
    );
    assert!(third.clear());

    // The board did not move again: the opening edit left the board file byte for byte, J1
    // still stands where it was moved to, and the board's place in the assembly is the one it
    // had before any edit.
    assert_eq!(
        std::fs::read(root.join("electronics").join("board.json")).expect("bytes"),
        board_bytes
    );
    assert!((x - 11.).abs() <= NOMINAL_MM);
    assert_eq!(head.board_pose(root), board_pose);
    // The seven electrical terminals stayed connected: each is on the net it started on.
    assert_eq!(terminal_nets(&reopened_board), nets);

    // A file of another layout is refused, not half read.
    let mut tampered: serde_json::Value = serde_json::from_str(OPENING_JSON).expect("JSON");
    tampered["mystery"] = serde_json::json!(1);
    assert!(matches!(
        Opening::from_json(&serde_json::to_vec(&tampered).expect("JSON")),
        Err(opening::Error::Malformed(_))
    ));
    tampered = serde_json::from_str(OPENING_JSON).expect("JSON");
    tampered["plug_width_mm"] = serde_json::json!(0);
    assert!(Opening::from_json(&serde_json::to_vec(&tampered).expect("JSON")).is_err());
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
    let end = interference::clearance(&Placed::of(&moving).moved(&path[1]), &Placed::of(&fixed));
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

/// The bound is carried through a turning motion, not only at its ends (05, "retain error bounds
/// through orientation and motion"). A bar 4 × 2 mm centred 10 mm out on x turns a quarter turn
/// about the assembly's origin past a 2 mm cube centred at 45°, (7.0711, 7.0711) mm. Both ends
/// clear it by 7.0711 − 1 − 1 = 5.0711 mm, yet at 45° the bar's centre stands on the cube's. No
/// point of the bar moves farther than its reach, |(12, 1)| = 12.0416 mm, times π/2 = 18.9150 mm,
/// so the gap in between is at least (5.0711 + 5.0711 − 18.9150) / 2 = −4.3864 mm: the minimum
/// may not read as clear. The same turn past a cube far away stays clear.
#[test]
fn a_turning_path_carries_its_bound_between_the_ends() {
    use std::f64::consts::FRAC_PI_2;
    let bar = vec![SlotId::generate()];
    let cube = vec![SlotId::generate()];
    let moving = Body::box_mm(bar.clone(), [10., 0., 1.], [4., 2., 2.]);
    let at = 10. * std::f64::consts::FRAC_1_SQRT_2;
    let fixed = Body::box_mm(cube.clone(), [at, at, 1.], [2., 2., 2.]);
    let path = [Transform::IDENTITY, Transform::turn(FRAC_PI_2)];

    let result = interference::along_path(&moving, &fixed, &path, 0.);
    let ends = at - 2.;
    assert!((result.minimum.gap_mm - ends).abs() <= NOMINAL_MM, "{:?}", result.minimum);
    let reach = 12f64.hypot(1.);
    let lowest = (2. * ends - reach * FRAC_PI_2) / 2.;
    let (lower, _) = result.minimum.interval_mm();
    assert!(lower <= lowest + NOMINAL_MM, "{lower} reaches down to {lowest}");
    assert!(!result.minimum.clear(), "{:?}", result.minimum);
    assert!(result.minimum.needs_refinement());
    // Nothing in between was solved, so no contact is claimed either.
    assert!(result.first_collision.is_none());

    let far = Body::box_mm(cube, [50., 50., 1.], [2., 2., 2.]);
    let away = interference::along_path(&moving, &far, &path, 0.);
    assert!(away.minimum.clear(), "{:?}", away.minimum);
}
