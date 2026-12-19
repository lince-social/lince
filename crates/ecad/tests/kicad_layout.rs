//! A `.kicad_pcb` read as the design every Lince exporter writes from, and a footprint's drill
//! offset read as KiCad applies it.
//!
//! Every expected number below is what `kicad-cli` 10.0.3 delivered for
//! `tests/fixtures/turned.kicad_pcb` (`pcb export gerbers`, `drill`), carried back from the
//! delivery's y-up frame to the board's y-down frame: a flash at `X…Y-…` is a land at (x, y), a
//! `RotRect` or `HorizOval` at `a` degrees is a land turned `-a` degrees in the board frame.
//! `tests/kicad_reference.rs` repeats the whole comparison against the tool itself; this file
//! keeps the measured numbers so the default run checks them without KiCad.
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::layout::{Layout, design};
use lince_ecad::library::{Manifest, Mapping, import};
use lince_ecad::prototype::divider_board;
use lince_ecad::{Design, Hole, Instance, Pin, Role};

const TURNED: &str = include_str!("fixtures/turned.kicad_pcb");

/// Two nanometres: KiCad states its artwork to the nanometre and both sides round once.
const NM: f64 = 2.;

fn layout() -> Layout {
    let file = BoardFile::parse("turned.kicad_pcb", TURNED.as_bytes()).expect("the board parses");
    design(&file).expect("the board reads as a design")
}

/// The design pin of `reference`.`pad`.
fn pin(d: &Design, reference: &str, pad: &str) -> Pin {
    let (&instance, i) = d
        .instances
        .iter()
        .find(|(_, i)| i.label == reference)
        .unwrap_or_else(|| panic!("{reference} is placed"));
    let (&terminal, _) = d.parts[&i.part]
        .terminals
        .iter()
        .find(|(_, t)| t.pad == pad)
        .unwrap_or_else(|| panic!("{reference} has pad {pad}"));
    Pin { instance, terminal }
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() <= NM && (a[1] - b[1]).abs() <= NM
}

/// The corners of a `w` by `h` mm rectangle at board point `at` mm, which the y-up artwork turns
/// `artwork_deg` counter-clockwise: in the board frame it is turned the other way.
fn corners(at: [f64; 2], [w, h]: [f64; 2], artwork_deg: f64) -> Vec<[f64; 2]> {
    let (s, c) = (-artwork_deg).to_radians().sin_cos();
    [[-w, -h], [w, -h], [w, h], [-w, h]]
        .into_iter()
        .map(|[x, y]| {
            let (x, y) = (x / 2., y / 2.);
            [(at[0] + x * c - y * s) * 1e6, (at[1] + x * s + y * c) * 1e6]
        })
        .collect()
}

/// `reference`.`pad`'s land in `d`: its centre and its corners are KiCad's.
fn land_is(d: &Design, reference: &str, pad: &str, at: [f64; 2], size: [f64; 2], artwork_deg: f64) {
    let p = pin(d, reference, pad);
    let centre = d.select(p).expect("a selectable pin").board_at;
    let centre = [centre[0] as f64, centre[1] as f64];
    assert!(
        near(centre, [at[0] * 1e6, at[1] * 1e6]),
        "{reference}.{pad}: KiCad flashes the land at {at:?} mm, Lince puts it at {centre:?} nm"
    );
    let outline: Vec<[f64; 2]> = d
        .pad_outline(p)
        .expect("the land on the board")
        .into_iter()
        .map(|[x, y]| [x as f64, y as f64])
        .collect();
    let expected = corners(at, size, artwork_deg);
    assert!(
        outline.len() == 4
            && expected
                .iter()
                .all(|c| outline.iter().any(|o| near(*c, *o))),
        "{reference}.{pad}: KiCad's land has corners {expected:?}, Lince's {outline:?}"
    );
}

fn round_land_is(d: &Design, reference: &str, pad: &str, at: [f64; 2]) {
    let centre = d
        .select(pin(d, reference, pad))
        .expect("a selectable pin")
        .board_at;
    assert!(
        near(
            [centre[0] as f64, centre[1] as f64],
            [at[0] * 1e6, at[1] * 1e6]
        ),
        "{reference}.{pad}: KiCad flashes the land at {at:?} mm, Lince at {centre:?} nm"
    );
}

fn hole_is(d: &Design, reference: &str, pad: &str, at: [f64; 2]) {
    let hole = d.hole_at(pin(d, reference, pad)).expect("a drilled pad");
    assert!(
        near([hole[0] as f64, hole[1] as f64], [at[0] * 1e6, at[1] * 1e6]),
        "{reference}.{pad}: KiCad drills at {at:?} mm, Lince at {hole:?} nm"
    );
}

/// A pad's angle in a board file is its orientation on the board, not inside its footprint, and
/// a back footprint is stored already flipped: both read as KiCad delivers them, at 0°, 30°, 45°,
/// 90° and 270°, on both faces.
#[test]
fn every_land_of_a_board_file_sits_where_kicad_delivers_it() {
    let d = layout().design;
    // A footprint at 30° whose pad states no angle: the land lies unturned on the board.
    land_is(&d, "A1", "1", [10., 5.], [2., 1.], 0.);
    // A pad that states 60° in a footprint at 30°: 60° on the board, not 90°.
    land_is(&d, "G1", "1", [4., 12.], [2., 1.], 60.);
    // A footprint at 90°: its rectangular land 3 by 2, unturned inside it, stands upright.
    land_is(&d, "D1", "1", [10., 19.5], [2., 3.], 0.);
    land_is(&d, "D1", "2", [10., 17.], [2., 1.], 120.);
    // Back footprints at 30°, 90°, 45° and 270°, with lands turned inside them.
    land_is(&d, "C1", "1", [20., 15.], [2., 1.], 30.);
    land_is(&d, "L1", "1", [20., 8.], [1., 2.], 0.);
    land_is(&d, "L1", "2", [21., 5.], [2., 1.], 120.);
    land_is(&d, "E1", "1", [30., 20.], [2., 1.], 60.);
    land_is(&d, "M1", "1", [34., 16.], [1., 2.], 0.);
    land_is(&d, "M1", "2", [32.5, 18.5], [2., 1.], 345.);
    // Lands off the origin of a footprint at 30°, on each face.
    land_is(&d, "P1", "1", [14., 10.], [2., 1.], 30.);
    land_is(&d, "P1", "2", [16.598_076, 8.5], [2., 1.], 60.);
    land_is(&d, "Q1", "1", [5., 20.], [2., 1.], 30.);
    land_is(&d, "Q1", "2", [7.665_064, 19.616_025], [2., 1.], 75.);
    for (reference, back) in [("A1", false), ("D1", false), ("C1", true), ("M1", true)] {
        let i = d.instances.values().find(|i| i.label == reference).unwrap();
        assert_eq!(
            i.mirrored,
            back,
            "{reference} sits on the {} face",
            if back { "back" } else { "front" }
        );
    }
}

/// `(drill d (offset x y))` moves the copper, not the hole: the hole stays on the pad's position
/// and the land is displaced by the offset turned with the pad. KiCad flashes B1.1 0.6 mm right
/// of and 0.3 mm below its hole, D1.1 0.5 mm above its hole (the offset turned 90°), and H1.1 by
/// the offset turned 30°; it drills all three at the pad's own position.
#[test]
fn a_drill_offset_moves_the_copper_and_leaves_the_hole() {
    let d = layout().design;
    round_land_is(&d, "B1", "1", [30.6, 5.3]);
    hole_is(&d, "B1", "1", [30., 5.]);
    land_is(&d, "D1", "1", [10., 19.5], [2., 3.], 0.);
    hole_is(&d, "D1", "1", [10., 20.]);
    round_land_is(&d, "H1", "1", [20.446_410, 20.973_205]);
    hole_is(&d, "H1", "1", [20., 21.]);
    // A round hole moved off its land is not a slot: it is drilled, never routed.
    for (reference, pad) in [("B1", "1"), ("D1", "1"), ("H1", "1")] {
        let p = pin(&d, reference, pad);
        let t = &d.parts[&d.instances[&p.instance].part].terminals[&p.terminal];
        assert!(!t.hole().routed(), "{reference}.{pad}: {:?}", t.hole());
    }
}

/// An oval drill is a slot along the land's long side, turned with the pad: KiCad routes K1's
/// 2 by 1 mm slot at 30° in its y-up drill file from (35.567, -12.25) to (36.433, -11.75).
#[test]
fn an_oval_drill_is_a_slot_turned_with_its_pad() {
    let d = layout().design;
    let slot = d.slot_at(pin(&d, "K1", "1")).expect("K1.1 is slotted");
    let half = 0.5 * 30f64.to_radians().cos() * 1e6;
    let quarter = 0.25e6;
    let expected = [[36e6 - half, 12e6 + quarter], [36e6 + half, 12e6 - quarter]];
    let ends = slot.ends.map(|[x, y]| [x as f64, y as f64]);
    assert!(
        (near(ends[0], expected[0]) && near(ends[1], expected[1]))
            || (near(ends[0], expected[1]) && near(ends[1], expected[0])),
        "KiCad routes K1.1 along {expected:?} nm, Lince along {ends:?}"
    );
    assert_eq!((slot.width, slot.length), (1_000_000, 2_000_000));
    // B1.2's slot is unturned: a horizontal rout 1 mm long about the pad.
    let slot = d.slot_at(pin(&d, "B1", "2")).expect("B1.2 is slotted");
    let mut ends = slot.ends;
    ends.sort();
    assert_eq!(ends, [[29_500_000, 10_000_000], [30_500_000, 10_000_000]]);
}

/// Every pad keeps the net the board file gives it, and the nets are the board's own.
#[test]
fn every_pad_keeps_its_net() {
    let d = layout().design;
    for (reference, pad, net) in [
        ("A1", "1", "N1"),
        ("B1", "1", "N3"),
        ("B1", "2", "N4"),
        ("H1", "1", "N11"),
        ("M1", "2", "N14"),
    ] {
        let p = pin(&d, reference, pad);
        let named = d
            .nets
            .values()
            .find(|n| n.pins.contains(&p))
            .map(|n| n.name.as_str());
        assert_eq!(named, Some(net), "{reference}.{pad}");
    }
}

/// The library reader applies the same rule to a footprint file: D1's footprint, unplaced, with
/// its offset hole under the first land and its second land turned 30° inside it, placed where
/// the board file places it (KiCad's 90° is the design's 270°), puts both lands and the hole
/// where KiCad delivers them.
#[test]
fn a_library_footprint_with_a_drill_offset_places_as_kicad_places_it() {
    const FOOTPRINT: &str = r#"(footprint "D"
  (version 20260206)
  (generator "lince")
  (layer "F.Cu")
  (attr through_hole)
  (pad "1" thru_hole rect (at 0 0) (size 3 2) (drill 1 (offset 0.5 0)) (layers "*.Cu" "*.Mask"))
  (pad "2" smd rect (at 3 0 30) (size 2 1) (layers "F.Cu" "F.Mask")))"#;
    const SYMBOL: &str = r#"(kicad_symbol_lib (version 20260206) (generator "lince")
  (symbol "D"
    (symbol "D_1_1"
      (pin passive line (at 0 0 0) (length 2.54) (name "A") (number "1"))
      (pin passive line (at 2.54 0 0) (length 2.54) (name "B") (number "2")))))"#;
    let manifest = Manifest {
        library: "T".into(),
        revision: "1".into(),
        symbol: "D".into(),
        footprint: "D".into(),
        license: "CC-BY-4.0".into(),
        mappings: [(1, "1"), (2, "2")]
            .into_iter()
            .map(|(terminal, pad)| {
                Mapping::one_to_one(terminal, pad, pad, Role::Passive, true, None)
            })
            .collect(),
    };
    let part = import(&manifest, SYMBOL, FOOTPRINT).expect("the footprint imports");
    assert!(
        matches!(
            part.terminals[&1].hole(),
            Hole::Slot {
                size: [1_000_000, 1_000_000],
                offset: [-500_000, 0]
            }
        ),
        "the hole sits 0.5 mm back from the land it no longer centres: {:?}",
        part.terminals[&1].hole()
    );
    let mut d = divider_board()
        .expect("a card to place it on")
        .design()
        .clone();
    d.parts.insert(99, part);
    let mut i = Instance::placed(99, 1, "D1".into(), [0, 0], [10_000_000, 20_000_000]);
    i.rotation_mdeg = 270_000;
    d.instances.insert(99, i);
    land_is(&d, "D1", "1", [10., 19.5], [2., 3.], 0.);
    hole_is(&d, "D1", "1", [10., 20.]);
    land_is(&d, "D1", "2", [10., 17.], [2., 1.], 120.);
}
