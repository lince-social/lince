//! Ailuros 11 and 12: physical islands across layer spans, shorts across differently named nets,
//! the assembly frame and measured path compilation.
use lince_ecad::{
    Copper, Document, Pin, Point, Shape, Side,
    prototype::divider_board,
    routing::{
        AssemblyFrame, Estimate, Layers, Measured, PathSegment, ROUTED_BASE, Route, Stackup, Step,
        compile_document_paths, compile_paths, connectivity, connectivity_on, copper_frames,
        elements, inspect_selected, islands, losses, pad_frames, replace_estimate, route,
    },
    rules::{Limits, Rule, check, cross_net_shorts},
};
use std::collections::BTreeSet;

fn pin(instance: u64, terminal: u64) -> Pin {
    Pin { instance, terminal }
}
fn limits() -> Limits {
    Limits {
        clearance: 200_000,
        min_width: 200_000,
        min_drill: 250_000,
        min_ring: 100_000,
        edge: 300_000,
    }
}
/// The pin sets of each island that holds terminals, in island order.
fn island_pins(design: &lince_ecad::Design, layers: &Layers) -> Vec<BTreeSet<Pin>> {
    islands(design, layers)
        .into_iter()
        .filter_map(|i| {
            let pins: BTreeSet<Pin> = i
                .objects
                .iter()
                .filter_map(|o| match o {
                    lince_ecad::rules::Object::Pin(p) => Some(*p),
                    lince_ecad::rules::Object::Copper(_) => None,
                })
                .collect();
            (!pins.is_empty()).then_some(pins)
        })
        .collect()
}

/// `board_from_sheet`: the three terminal groups are reconstructed from copper contact alone;
/// deleting the SENSE via isolates a contact and restoring it joins the two faces again.
#[test]
fn board_from_sheet_islands() {
    let mut doc = divider_board().expect("the routed divider");
    let layers = Layers::two_sided();
    let groups = island_pins(doc.design(), &layers);
    let expected: Vec<BTreeSet<Pin>> = vec![
        [pin(1, 1), pin(2, 1)].into_iter().collect(),
        [pin(1, 2), pin(2, 2), pin(3, 1)].into_iter().collect(),
        [pin(1, 3), pin(3, 2)].into_iter().collect(),
    ];
    assert_eq!(
        groups, expected,
        "three terminal groups from touching copper, before any net attribute"
    );
    for island in islands(doc.design(), &layers) {
        assert_eq!(island.nets.len(), 1, "no island carries two nets: {island:?}");
    }
    let report = check(&doc, limits(), &[]).expect("checked");
    assert!(report.passes(&doc, limits()), "{:?}", report.findings);

    // Delete the SENSE via: the front contact is isolated from the back copper.
    let revision = doc.revision();
    let restored = doc
        .edit(revision, |d| {
            d.board.copper.remove(&3).ok_or("the via")?;
            Ok(())
        })
        .expect("the via is removed");
    let open = connectivity(doc.design(), 2).expect("SENSE connectivity");
    assert_eq!(open.unrouted(), 1, "one connection is left to route");
    assert_eq!(
        open.pins_by_island(),
        vec![vec![pin(1, 2)], vec![pin(2, 2), pin(3, 1)]],
        "a same-point crossing on two faces is not a connection"
    );
    assert!(
        check(&doc, limits(), &[])
            .unwrap()
            .findings
            .iter()
            .any(|f| f.rule == Rule::Open),
        "and the check names the open"
    );

    let revision = doc.revision();
    doc.edit(revision, |d| {
        *d = restored;
        Ok(())
    })
    .expect("restore the via");
    assert!(
        connectivity(doc.design(), 2).unwrap().connected(),
        "the via's span joins the copper of both faces again"
    );
}

/// A short across differently named nets is a fact about copper: one island carrying two nets,
/// reported with both names and the touching objects.
#[test]
fn bridging_sense_to_ret_is_a_cross_net_short() {
    let mut doc = divider_board().unwrap();
    let revision = doc.revision();
    doc.edit(revision, |d| {
        d.board.copper.insert(
            7,
            Copper::new(
                2,
                [25_000_000, 7_540_000],
                Shape::Track {
                    end: [25_000_000, 10_080_000],
                    width: 250_000,
                    side: Side::Bottom,
                },
            ),
        );
        Ok(())
    })
    .expect("the bridge is authored");
    let found = islands(doc.design(), &Layers::two_sided());
    let shorted = found
        .iter()
        .find(|i| i.nets.len() > 1)
        .expect("one island now carries two nets");
    assert_eq!(shorted.nets.len(), 2);
    let findings = cross_net_shorts(&found, doc.design());
    assert_eq!(findings.len(), 1);
    let names: BTreeSet<&str> = findings[0].nets.iter().map(String::as_str).collect();
    assert_eq!(
        names,
        ["RET", "SENSE"].into_iter().collect::<BTreeSet<&str>>(),
        "the finding names both nets"
    );
    assert!(
        findings[0]
            .objects
            .contains(&lince_ecad::rules::Object::Copper(7)),
        "and the touching objects"
    );
    let report = check(&doc, limits(), &[]).expect("checked");
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.rule == Rule::CrossNetShort),
        "the synchronous check reports it too"
    );
    assert!(!report.passes(&doc, limits()));
}

/// Beyond two layers: a declared span decides what a via reaches. The same board on a four-layer
/// stack, with the via spanning only the two upper layers, leaves the bottom copper separate.
#[test]
fn layer_spans_decide_what_a_via_reaches() {
    let doc = divider_board().unwrap();
    let mut four = Layers::stack(
        ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
    )
    .expect("a four-layer stack");
    assert_eq!(four.bottom(), 3);
    assert!(
        connectivity_on(doc.design(), 2, &four).unwrap().connected(),
        "a through via spans the whole stack by default"
    );
    four.spans.insert(3, (0, 1));
    let blind = connectivity_on(doc.design(), 2, &four).expect("SENSE on the deeper stack");
    assert_eq!(
        blind.unrouted(),
        1,
        "a via that stops at In1.Cu does not reach B.Cu"
    );
    assert!(Layers::stack(vec!["F.Cu".into()]).is_err(), "one layer is not a stack");
    assert!(
        Layers::stack(vec!["F.Cu".into(), "F.Cu".into()]).is_err(),
        "a layer is named once"
    );
}

/// `board_frames`: the PCB top view maps into the right-handed assembly frame exactly once, for
/// all seven pads, the square first pad, the via and the attachment frame.
#[test]
fn board_frames() {
    let mut doc = divider_board().unwrap();
    let frame = AssemblyFrame::FR4;
    let pads = pad_frames(doc.design(), &frame).expect("pad frames");
    assert_eq!(pads.len(), 7, "all seven terminals");
    assert_eq!(
        pads[&pin(1, 1)],
        [10_000_000, -5_000_000, 0],
        "the square first pad of J1, on the top face"
    );
    assert_eq!(pads[&pin(1, 2)], [10_000_000, -7_540_000, 0]);
    assert_eq!(pads[&pin(1, 3)], [10_000_000, -10_080_000, 0]);
    assert_eq!(
        pads[&pin(2, 1)],
        [21_000_000, -5_000_000, -1_600_000],
        "R1 is on the back, at negative stack thickness"
    );
    assert_eq!(pads[&pin(2, 2)], [21_000_000, -7_540_000, -1_600_000]);
    assert_eq!(pads[&pin(3, 1)], [30_000_000, -7_540_000, -1_600_000]);
    assert_eq!(pads[&pin(3, 2)], [30_000_000, -10_080_000, -1_600_000]);
    let copper = copper_frames(doc.design(), &frame, &Layers::two_sided());
    assert_eq!(copper[&3].0, [16_000_000, -7_540_000, 0], "the via");
    assert_eq!(copper[&3].1, (0, 1), "spanning both copper layers");

    // Round trip: back to the board frame, within 0.001 mm.
    for (p, assembly) in &pads {
        let back = [assembly[0] + frame.origin_nm[0], -assembly[1] + frame.origin_nm[1]];
        let source = doc.design().select(*p).unwrap().board_at;
        for k in 0..2 {
            assert!(
                (back[k] - source[k]).abs() <= 1_000,
                "{p:?} returned {back:?} nm from {source:?} nm"
            );
        }
    }

    // A non-right-angle part and a shifted export origin: the sides and spans are unchanged and
    // the transform still applies the placement exactly once.
    let revision = doc.revision();
    doc.edit(revision, |d| {
        lince_ecad::routing::place_rotated(d, 3, [30_000_000, 7_540_000], 30_000, true)
    })
    .expect("30 degrees on the back");
    let shifted = AssemblyFrame {
        stack_nm: 1_600_000,
        origin_nm: [1_000_000, 2_000_000],
    };
    let moved = pad_frames(doc.design(), &shifted).expect("pad frames at the shifted origin");
    assert_eq!(
        moved[&pin(3, 1)],
        [29_000_000, -5_540_000, -1_600_000],
        "the origin shifts, the face does not"
    );
    let turned = moved[&pin(3, 2)];
    assert!(
        (turned[0] - 31_199_705).abs() <= 2 && (turned[1] + 6_810_000).abs() <= 2,
        "the rotated lead is at {turned:?} nm"
    );
    assert_eq!(turned[2], -1_600_000, "still on the back, turned once");
    assert_eq!(
        pads[&pin(3, 2)][2],
        moved[&pin(3, 2)][2],
        "the same layer span and side"
    );
}

/// A copper object keeps the identity the writer stores while it is edited, and a newly authored
/// object takes a fresh one.
#[test]
fn copper_identities_survive_an_edit() {
    let mut doc = divider_board().unwrap();
    let kept = doc.design().board.copper[&2].uuid.clone();
    assert_eq!(
        kept.as_deref(),
        Some("44d2b429-3273-4095-97bc-96f064971140"),
        "the worked example's SENSE segment"
    );
    assert_eq!(
        doc.design().board.copper[&3].uuid.as_deref(),
        Some("81140804-fca9-47b0-9d1b-18d864c4baf9")
    );
    let revision = doc.revision();
    doc.edit(revision, |d| {
        if let Some(Shape::Track { end, .. }) = d.board.copper.get_mut(&2).map(|c| &mut c.shape) {
            end[0] = 15_000_000;
        }
        Ok(())
    })
    .expect("shorten the segment");
    assert_eq!(
        doc.design().board.copper[&2].uuid, kept,
        "editing the same object keeps its identity"
    );
    let revision = doc.revision();
    doc.edit(revision, |d| {
        route(
            d,
            &Route {
                net: 3,
                from: [30_000_000, 10_080_000],
                steps: vec![Step::Track {
                    to: [31_000_000, 10_080_000],
                    side: Side::Bottom,
                    width: 250_000,
                }],
            },
        )
        .map(|_| ())
    })
    .expect("author a new segment");
    let fresh = doc
        .design()
        .board
        .copper
        .values()
        .next_back()
        .and_then(|c| c.uuid.clone())
        .expect("the new object has an identity");
    assert_eq!(fresh.len(), 36, "{fresh}");
    assert_ne!(Some(fresh), kept, "a newly authored object gets a fresh one");
}

/// `power_path`: measured contacts and cables compile first, each modeled segment supplies one
/// resistance, replacing an estimate reports its removal from both calculations, and the losses
/// land by location.
#[test]
fn power_path() {
    let sheet = lince_ecad::prototype::divider_sheet().unwrap();
    let total = |s: &[PathSegment]| s.iter().map(|x| x.ohms).sum::<f64>();
    let watts = |s: &[PathSegment], amps: f64| {
        losses(s, amps).into_iter().map(|(_, w)| w).sum::<f64>()
    };
    let at = [10_000_000, 5_000_000];
    let mut segments = compile_paths(
        sheet.design(),
        2,
        &Stackup::FR4,
        &[Measured {
            at,
            ohms: 0.20,
            what: Estimate::MeasuredCable,
        }],
    )
    .expect("the measured loop");
    assert_eq!(segments.len(), 1, "one resistance per modeled segment");
    assert_eq!(segments[0].source, Estimate::MeasuredCable);
    assert_eq!(segments[0].at, at, "with its location");
    assert!((5.0 - 2.0 * total(&segments) - 4.60).abs() < 1e-9, "4.60 V at the load");
    assert!((watts(&segments, 2.0) - 0.80).abs() < 1e-9, "0.80 W in the loop");

    let replaced = replace_estimate(
        &mut segments,
        1,
        PathSegment {
            id: 1,
            at,
            revision: sheet.revision(),
            ohms: 0.10,
            source: Estimate::Extracted,
            length_m: 0.1,
        },
    );
    assert_eq!(replaced.from_voltage, 0.20, "removed from the voltage drop");
    assert_eq!(replaced.from_heat, 0.20, "and from the heat");
    assert!((5.0 - 2.0 * total(&segments) - 4.80).abs() < 1e-9, "4.80 V");
    assert!((watts(&segments, 2.0) - 0.40).abs() < 1e-9, "0.40 W");
    let unchanged = segments[0];
    assert_eq!(
        replace_estimate(&mut segments, 909, unchanged),
        Default::default(),
        "an unknown segment removes nothing"
    );
    assert_eq!(losses(&segments, 2.0)[0].0, at, "losses are placed by location");

    // The routed copper of stage 11 follows the measurements, with its own revision and source.
    let board = divider_board().unwrap();
    let measured = [
        Measured {
            at,
            ohms: 0.05,
            what: Estimate::MeasuredContact,
        },
        Measured {
            at: [30_000_000, 10_080_000],
            ohms: 0.05,
            what: Estimate::MeasuredContact,
        },
    ];
    let path = compile_document_paths(&board, 2, &Stackup::FR4, &measured).expect("compiled");
    assert_eq!(path.len(), 6, "two measured contacts and four copper segments");
    assert!(
        path[..2]
            .iter()
            .all(|s| s.source == Estimate::MeasuredContact),
        "the measured path compiles first"
    );
    assert!(
        path[2..]
            .iter()
            .all(|s| s.source == Estimate::Routed { net: 2 }),
        "then the layer and via data"
    );
    assert!(
        path.iter().all(|s| s.revision == board.revision()),
        "every element names its source revision"
    );
    let ids: BTreeSet<u64> = path.iter().map(|s| s.id).collect();
    assert_eq!(ids.len(), 6, "ids are distinct");
    assert!(ids.contains(&(ROUTED_BASE + 3)), "the via keeps its copper id");
    let parts = elements(&path, &|id| (id, 0));
    assert_eq!(parts.len(), 6, "one solver element per modeled segment");
    assert!(parts.iter().all(|e| matches!(
        e.model,
        lince_network_solver::Model::Resistor { ohms } if ohms > 0.
    )));

    // A selectable path calculation: one named segment instead of the whole net.
    let one = inspect_selected(board.design(), 2, &Stackup::FR4, &[2]).expect("one track");
    assert_eq!(one.tracks.len(), 1);
    assert!(one.vias.is_empty());
    let whole = inspect_selected(board.design(), 2, &Stackup::FR4, &[]).expect("the whole net");
    assert_eq!(whole.tracks.len(), 3);
    assert_eq!(whole.vias.len(), 1);
    assert!(whole.resistance > one.resistance);
    assert!(
        inspect_selected(board.design(), 2, &Stackup::FR4, &[6]).is_err(),
        "a segment of another net is not part of this path"
    );
}

/// Reopening the card keeps every identity: the saved revision carries the typed geometry, the
/// free transforms and the copper identities.
#[test]
fn the_card_reopens_unchanged() {
    let doc = divider_board().unwrap();
    let again = Document::reopen(&doc.save().unwrap()).expect("reopens");
    assert_eq!(again.schema(), 2);
    for (&id, c) in &doc.design().board.copper {
        assert_eq!(again.design().board.copper[&id].uuid, c.uuid);
    }
    assert_eq!(
        island_pins(again.design(), &Layers::two_sided()),
        island_pins(doc.design(), &Layers::two_sided())
    );
    assert_eq!(
        again.design().instances[&2].rotation_mdeg,
        90_000,
        "the free rotation survives the round trip"
    );
    assert!(again.design().instances[&2].mirrored);
}

// ------------------------------------------------- flipping a placement between the faces

/// The reference package of the worked example.
fn divider_package() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/trails/ailuros/examples/Divider.ailuros")
}
/// `electronics/divider.kicad_pcb` straight out of the reference zip.
fn reference_board() -> Vec<u8> {
    use std::io::Read;
    let path = divider_package();
    let file =
        std::fs::File::open(&path).unwrap_or_else(|why| panic!("open {}: {why}", path.display()));
    let mut archive = zip::ZipArchive::new(file)
        .unwrap_or_else(|why| panic!("read {} as a zip: {why}", path.display()));
    let mut entry = archive
        .by_name("electronics/divider.kicad_pcb")
        .unwrap_or_else(|why| panic!("{why}"));
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).expect("read the board");
    bytes
}
/// The placement UUID of a reference designator on the reference board.
fn placement_uuid(board: &lince_ecad::kicad::board::BoardFile, reference: &str) -> String {
    board
        .placements()
        .iter()
        .find(|p| p.reference() == Some(reference))
        .unwrap_or_else(|| panic!("no placement {reference}"))
        .uuid
        .clone()
}
/// Apply one change to the board bytes and return the new bytes.
fn write_board(
    bytes: &[u8],
    uuid: &str,
    change: lince_ecad::kicad::edit::Change,
) -> std::result::Result<Vec<u8>, String> {
    use lince_ecad::kicad::edit::{self, Edit, Target};
    use lince_ecad::kicad::sexpr::Source;
    let mut files = std::collections::BTreeMap::from([(
        "divider.kicad_pcb".to_string(),
        Source::parse("divider.kicad_pcb", bytes)?,
    )]);
    let staged = edit::apply(
        &mut files,
        &[Edit {
            file: "divider.kicad_pcb".into(),
            target: Target::Placement {
                uuid: uuid.to_string(),
            },
            change,
        }],
    )?;
    Ok(staged.bytes["divider.kicad_pcb"].clone())
}
/// Net name to the `Reference.Pad` names the board declares on its pads.
fn declared_groups(
    board: &lince_ecad::kicad::board::BoardFile,
) -> std::collections::BTreeMap<String, BTreeSet<String>> {
    let mut groups: std::collections::BTreeMap<String, BTreeSet<String>> = Default::default();
    for placement in board.placements() {
        let reference = placement.reference().unwrap_or_default().to_string();
        for (pad, net) in &placement.nets {
            groups
                .entry(net.clone())
                .or_default()
                .insert(format!("{reference}.{pad}"));
        }
    }
    groups
}

/// Flipping a placement is a transform of what KiCad already stores, not a guess: every local
/// y changes sign, every layer becomes the one facing the other way, the placement angle is
/// negated and the drill is untouched. Flipping twice returns the reference board byte for
/// byte, and the three terminal groups the board declares survive a single flip.
#[test]
fn flipping_r1_mirrors_the_stored_placement_and_returns() {
    use lince_ecad::kicad::Side as KiSide;
    use lince_ecad::kicad::board::BoardFile;
    use lince_ecad::kicad::edit::Change;
    use lince_ecad::kicad::footprint::{Drill, DrillHole};

    let original = reference_board();
    let board = BoardFile::parse("divider.kicad_pcb", &original).expect("the reference board");
    let r1 = placement_uuid(&board, "R1");
    let j1 = placement_uuid(&board, "J1");
    let groups = declared_groups(&board);
    assert_eq!(groups.len(), 3, "three terminal groups on the accepted card");

    // R1 is on the back, which is where the reference verifies the convention: the library
    // footprint draws pad 2 at (0, -2.54) on F.Cu, F.Paste and F.Mask, and the placed R1 on
    // B.Cu carries it at (0, 2.54) on B.Cu, B.Paste and B.Mask.
    let before = board.placement(&r1).expect("R1");
    assert_eq!(before.side, KiSide::Back);
    assert_eq!(before.rotation_mdeg, 0);
    let pad = before.footprint.pad("2").expect("R1 pad 2");
    assert_eq!(pad.at, [0, 2_540_000]);
    assert_eq!(pad.layers, ["B.Cu", "B.Paste", "B.Mask"]);
    let anchor = before.at;

    // One flip to the front.
    let front_bytes = write_board(&original, &r1, Change::flip(anchor, 0, KiSide::Front))
        .unwrap_or_else(|why| panic!("{why}"));
    let front = BoardFile::parse("divider.kicad_pcb", &front_bytes).expect("the flipped board");
    let flipped = front.placement(&r1).expect("R1 after the flip");
    assert_eq!(flipped.side, KiSide::Front, "it changed face");
    assert_eq!(flipped.at, anchor, "and stayed where it was");
    let pad = flipped.footprint.pad("2").expect("R1 pad 2 after the flip");
    assert_eq!(pad.at, [0, -2_540_000], "the pad's local y is mirrored");
    assert_eq!(
        pad.layers,
        ["F.Cu", "F.Paste", "F.Mask"],
        "and its copper, paste and mask are the facing ones"
    );
    assert_eq!(
        front.pad_position(&lince_ecad::kicad::board::PadRef {
            footprint: r1.clone(),
            pad: "2".into()
        }),
        Some([21_000_000, 2_460_000]),
        "which puts the pad on the other side of the anchor"
    );
    assert_eq!(
        declared_groups(&front),
        groups,
        "the three terminal groups the board declares survive the flip"
    );

    // And back again: the bytes are the ones the reference ships.
    let returned = write_board(&front_bytes, &r1, Change::flip(anchor, 0, KiSide::Back))
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        returned,
        original,
        "flipping a placement twice returns the file byte for byte"
    );

    // A through-hole placement keeps its drill: the hole passes through the board and is the
    // same hole from either face.
    let drilled = write_board(&original, &j1, Change::flip([10_000_000, 5_000_000], 0, KiSide::Back))
        .unwrap_or_else(|why| panic!("{why}"));
    let back = BoardFile::parse("divider.kicad_pcb", &drilled).expect("J1 on the back");
    let moved = back.placement(&j1).expect("J1 after the flip");
    assert_eq!(moved.side, KiSide::Back);
    for (number, y) in [("1", 0), ("2", -2_540_000i64), ("3", -5_080_000)] {
        let pad = moved.footprint.pad(number).expect("a J1 pad");
        assert_eq!(pad.at, [0, y], "pad {number} is mirrored");
        assert_eq!(
            pad.drill,
            Some(Drill {
                hole: DrillHole::Circle(1_000_000),
                offset: [0, 0]
            }),
            "pad {number} keeps its drill"
        );
        assert_eq!(
            pad.layers,
            ["*.Cu", "*.Mask"],
            "a layer set that names no side is the same on both"
        );
    }

    // The placement angle is negated by the flip, because mirroring the pad frame and turning
    // it commute only that way.
    let turned = write_board(
        &original,
        &r1,
        Change::MoveFootprint {
            to: anchor,
            rotation_mdeg: 90_000,
            side: KiSide::Back,
        },
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let spun = write_board(&turned, &r1, Change::flip(anchor, 90_000, KiSide::Front))
        .unwrap_or_else(|why| panic!("{why}"));
    let spun = BoardFile::parse("divider.kicad_pcb", &spun).expect("the turned flip");
    assert_eq!(
        spun.placement(&r1).expect("R1").rotation_mdeg,
        270_000,
        "90 degrees on the back is 270 degrees on the front"
    );
}

// ------------------------------------------------- a custom pad's real copper

/// A board whose one surface placement carries a custom pad: a 1 mm square anchor at (10, 10) mm
/// with a finger drawn as a primitive polygon that reaches 2.5 mm past the anchor's right edge,
/// and a track of another net starting exactly where that finger ends. This is how KiCad writes a
/// custom pad: `(size ...)` describes the anchor alone and the copper is the anchor together with
/// its `(primitives ...)`. `@PRIMITIVES@` is filled in by each case below.
const FINGER_BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "lince")
  (general (thickness 1.6)) (paper "A4")
  (layers
    (0 "F.Cu" signal) (2 "B.Cu" signal) (13 "F.Paste" user) (1 "F.Mask" user)
    (5 "F.SilkS" user) (25 "Edge.Cuts" user))
  (setup (pad_to_mask_clearance 0))
  (footprint "Ailuros:Finger" (layer "F.Cu") (uuid "3c1f0e22-0000-4000-8000-000000000300") (at 10 10)
    (property "Reference" "U1" (at 0 -2 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (attr smd)
    (pad "1" smd custom (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (options (clearance outline) (anchor rect)) @PRIMITIVES@
      (net "SIG") (pintype "passive") (uuid "3c1f0e22-0000-4000-8000-000000000310")))
  (segment (start 13 10) (end 16 10) (width 0.25) (layer "F.Cu") (net "GND")
    (uuid "3c1f0e22-0000-4000-8000-000000000320"))
  (gr_rect (start 0 0) (end 20 20) (stroke (width 0.05) (type default)) (fill no)
    (layer "Edge.Cuts") (uuid "3c1f0e22-0000-4000-8000-000000000330")))
"#;

/// The finger: a filled polygon from 0.5 mm to 3 mm along the pad's own x axis, 0.5 mm tall.
const FINGER: &str = r#"(primitives (gr_poly (pts (xy 0.5 -0.25) (xy 3 -0.25) (xy 3 0.25) (xy 0.5 0.25)) (width 0) (fill yes)))"#;

/// The copper partition of that board, with `primitives` written into the custom pad.
fn finger_islands(primitives: &str) -> Vec<lince_ecad::kicad::board::Island> {
    use lince_ecad::kicad::board::BoardFile;
    let bytes = FINGER_BOARD.replace("@PRIMITIVES@", primitives);
    BoardFile::parse("finger.kicad_pcb", bytes.as_bytes())
        .unwrap_or_else(|why| panic!("the finger board reads: {why}"))
        .islands()
        .unwrap_or_else(|why| panic!("the copper partitions: {why}"))
}

/// A custom pad's copper is its anchor shape together with the primitives it draws. Modelling it
/// as the anchor rectangle alone understates it, and an understatement is the direction that
/// misses a short: here a track of another net touches the pad's finger 2.5 mm beyond the anchor,
/// so the two are one island carrying two net names. With the primitives dropped — which is the
/// anchor-only model — the same board shows two islands, each with one name, and the short is
/// invisible. That silence is the defect; the short is the correct report.
#[test]
fn a_custom_pad_carries_its_primitives_as_well_as_its_anchor() {
    use lince_ecad::kicad::board::{ItemRef, PadRef};
    let pad = PadRef {
        footprint: "3c1f0e22-0000-4000-8000-000000000300".into(),
        pad: "1".into(),
    };
    let track = ItemRef::Segment("3c1f0e22-0000-4000-8000-000000000320".into());
    let both: BTreeSet<String> = ["GND".to_string(), "SIG".to_string()].into_iter().collect();

    let islands = finger_islands(FINGER);
    assert_eq!(
        islands.len(),
        1,
        "the finger reaches the track, so all of this copper is one island: {islands:?}"
    );
    assert!(
        islands[0].pads.contains(&pad),
        "the island holds the custom pad: {islands:?}"
    );
    assert!(
        islands[0].items.contains(&track),
        "and the track that only ever touched its finger: {islands:?}"
    );
    assert_eq!(
        islands[0].nets, both,
        "one island carrying two net names is the short this pad really has"
    );

    // The same pad with nothing but its anchor rectangle: the finger is gone, the track reaches
    // nothing, and no island carries two names at all.
    let islands = finger_islands("");
    assert_eq!(
        islands.len(),
        2,
        "the anchor alone leaves the pad and the track apart: {islands:?}"
    );
    assert!(
        islands.iter().all(|i| i.nets.len() == 1),
        "which is the short gone missing: {islands:?}"
    );
    assert!(
        islands
            .iter()
            .any(|i| i.pads.contains(&pad) && !i.items.contains(&track)),
        "the pad's own island no longer reaches the track: {islands:?}"
    );
}

// ------------------------------- a custom pad's curved primitives and its anchor shape

/// The curve the finger board can be built from instead of its polygon: a cubic Bézier in the
/// pad's own frame, from the pad origin out to (3, 0) mm with both control points a millimetre
/// below the chord, so it bulges to (1.5, -0.75) mm at its midpoint and comes back to meet the
/// track exactly where the finger did. KiCad writes a `gr_curve` as four `(xy ...)` points —
/// start, first control, second control, end — which is the order this codec reads them in.
const CURVE: &str = r#"(primitives (gr_curve (pts (xy 0 0) (xy 1 -1) (xy 2 -1) (xy 3 0)) (width 0.25)))"#;

/// A point of a cubic Bézier at parameter `t`, in nanometres, from its four control points.
fn bezier_at(control: &[Point; 4], t: f64) -> [f64; 2] {
    let u = 1. - t;
    std::array::from_fn(|k| {
        u * u * u * control[0][k] as f64
            + 3. * u * u * t * control[1][k] as f64
            + 3. * u * t * t * control[2][k] as f64
            + t * t * t * control[3][k] as f64
    })
}

/// The distance from `p` to the nearest point of a polyline, in nanometres.
fn gap_to_polyline(polyline: &[Point], p: [f64; 2]) -> f64 {
    polyline
        .windows(2)
        .map(|pair| {
            let (a, b) = (pair[0], pair[1]);
            let (dx, dy) = ((b[0] - a[0]) as f64, (b[1] - a[1]) as f64);
            let (px, py) = (p[0] - a[0] as f64, p[1] - a[1] as f64);
            let length = dx * dx + dy * dy;
            let t = if length == 0. {
                0.
            } else {
                ((px * dx + py * dy) / length).clamp(0., 1.)
            };
            (px - t * dx).hypot(py - t * dy)
        })
        .fold(f64::INFINITY, f64::min)
}

/// A custom pad built from a `gr_curve` is flattened, not refused. The flattening is recursive
/// subdivision against the exact `(3/4) max(|A|, |C|)` bound on how far a cubic strays from its
/// own chord, so every chord of the polyline is within `CURVE_TOLERANCE` of the curve — checked
/// here at the curve's midpoint, which is where this curve strays furthest, and along its whole
/// length. The pad is then swept chord by chord with each capsule inflated by half that chord's
/// length, exactly as an arc's polyline is, so the modelled copper contains the curve and the
/// track that meets only the curve's far end is the short it is. What this codec still cannot
/// interpret is still refused by name rather than guessed at.
#[test]
fn a_custom_pad_built_from_a_gr_curve_reconstructs_within_its_stated_tolerance() {
    use lince_ecad::kicad::board::{
        BoardFile, CURVE_TOLERANCE, ItemRef, MAX_CURVE_DEPTH, PadRef, flatten_bezier,
    };
    let control: [Point; 4] = [
        [0, 0],
        [1_000_000, -1_000_000],
        [2_000_000, -1_000_000],
        [3_000_000, 0],
    ];
    let polyline = flatten_bezier(control).expect("the cubic flattens");
    assert_eq!(
        polyline.first(),
        Some(&control[0]),
        "the polyline starts on the curve's own start"
    );
    assert_eq!(
        polyline.last(),
        Some(&control[3]),
        "and ends on its own end: {polyline:?}"
    );
    assert!(
        polyline.len() >= 2 && polyline.len() <= (1usize << MAX_CURVE_DEPTH) + 1,
        "{} chords, inside the subdivision ceiling",
        polyline.len() - 1
    );

    // The midpoint of a cubic is (P0 + 3 P1 + 3 P2 + P3) / 8, here (1.5, -0.75) mm.
    let middle = bezier_at(&control, 0.5);
    assert!(
        (middle[0] - 1_500_000.).abs() < 1. && (middle[1] + 750_000.).abs() < 1.,
        "the true midpoint of this curve: {middle:?}"
    );
    let gap = gap_to_polyline(&polyline, middle);
    assert!(
        gap <= CURVE_TOLERANCE as f64,
        "the flattened outline is {gap} nm from the curve at its midpoint, past {CURVE_TOLERANCE}"
    );
    // And nowhere along the curve is it further than that.
    for step in 0..=200 {
        let t = f64::from(step) / 200.;
        let gap = gap_to_polyline(&polyline, bezier_at(&control, t));
        assert!(
            gap <= CURVE_TOLERANCE as f64,
            "t = {t}: the outline is {gap} nm from the curve, past {CURVE_TOLERANCE}"
        );
    }

    // The board that curve is drawn on. The anchor is a 1 mm square at (10, 10) mm and the track
    // starts at (13, 10) mm, so nothing but the curve's far end can reach it.
    let pad = PadRef {
        footprint: "3c1f0e22-0000-4000-8000-000000000300".into(),
        pad: "1".into(),
    };
    let track = ItemRef::Segment("3c1f0e22-0000-4000-8000-000000000320".into());
    let both: BTreeSet<String> = ["GND".to_string(), "SIG".to_string()].into_iter().collect();
    let islands = finger_islands(CURVE);
    assert_eq!(
        islands.len(),
        1,
        "the curve reaches the track, so all of this copper is one island: {islands:?}"
    );
    assert!(
        islands[0].pads.contains(&pad),
        "the island holds the curved pad: {islands:?}"
    );
    assert!(
        islands[0].items.contains(&track),
        "and the track that only ever touched the curve's far end: {islands:?}"
    );
    assert_eq!(
        islands[0].nets, both,
        "one island carrying two net names is the short this pad really has"
    );

    let refused = |primitives: String, expected: &str| {
        let bytes = FINGER_BOARD.replace("@PRIMITIVES@", &primitives);
        let why = BoardFile::parse("finger.kicad_pcb", bytes.as_bytes())
            .unwrap_or_else(|why| panic!("the board still reads: {why}"))
            .islands()
            .expect_err(expected);
        assert!(why.contains(expected), "{expected}: {why}");
    };
    // Only `gr_curve` was added: a construct this codec still does not interpret is refused with
    // its pad rather than flattened by guesswork.
    refused(CURVE.replace("gr_curve", "gr_blob"), "gr_blob");
    // And a `gr_curve` that is not four points is not a cubic Bézier, so it is refused too.
    refused(
        r#"(primitives (gr_curve (pts (xy 0 0) (xy 1 -1) (xy 3 0)) (width 0.25)))"#.to_string(),
        "not the four control points",
    );
}

/// A board whose one custom pad carries a 1 mm square `(size ...)` at (10, 10) mm and a track of
/// another net that runs away diagonally from (10.53, 10.53) mm. That track clears a 0.5 mm disc
/// about the pad centre by 0.2 mm and passes 0.042 mm from the corner of the inscribed 1 mm
/// square, so the anchor shape the pad names decides whether the two touch at all.
/// `@ANCHOR@` is filled in by each case below.
const ANCHOR_BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "lince")
  (general (thickness 1.6)) (paper "A4")
  (layers
    (0 "F.Cu" signal) (2 "B.Cu" signal) (13 "F.Paste" user) (1 "F.Mask" user)
    (5 "F.SilkS" user) (25 "Edge.Cuts" user))
  (setup (pad_to_mask_clearance 0))
  (footprint "Ailuros:Anchored" (layer "F.Cu") (uuid "3c1f0e22-0000-4000-8000-000000000400") (at 10 10)
    (property "Reference" "U2" (at 0 -2 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (attr smd)
    (pad "1" smd custom (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (options (clearance outline) (anchor @ANCHOR@))
      (primitives (gr_line (start 0 0) (end 0.1 0) (width 0.05)))
      (net "SIG") (pintype "passive") (uuid "3c1f0e22-0000-4000-8000-000000000410")))
  (segment (start 10.53 10.53) (end 11.5 11.5) (width 0.1) (layer "F.Cu") (net "GND")
    (uuid "3c1f0e22-0000-4000-8000-000000000420"))
  (gr_rect (start 0 0) (end 20 20) (stroke (width 0.05) (type default)) (fill no)
    (layer "Edge.Cuts") (uuid "3c1f0e22-0000-4000-8000-000000000430")))
"#;

/// The copper partition of that board with `anchor` written into the custom pad's options.
fn anchor_islands(anchor: &str) -> Vec<lince_ecad::kicad::board::Island> {
    use lince_ecad::kicad::board::BoardFile;
    let bytes = ANCHOR_BOARD.replace("@ANCHOR@", anchor);
    BoardFile::parse("anchored.kicad_pcb", bytes.as_bytes())
        .unwrap_or_else(|why| panic!("the anchored board reads: {why}"))
        .islands()
        .unwrap_or_else(|why| panic!("the copper partitions: {why}"))
}

/// A custom pad's anchor is the shape its `(options (anchor ...))` names. `circle` is a disc of
/// the pad's size, which is exact: a track that clears the disc is not a short. `rect` is the
/// rectangle of that size, and the same track touches its corner, which is. An anchor spelling
/// this codec cannot read keeps the rectangle, which contains either anchor, so an unreadable
/// anchor over-states the pad and can only report a touch early — never miss one.
#[test]
fn a_circular_anchor_is_modelled_as_a_disc_and_an_unread_one_over_states() {
    use lince_ecad::kicad::board::{ItemRef, PadRef};
    let pad = PadRef {
        footprint: "3c1f0e22-0000-4000-8000-000000000400".into(),
        pad: "1".into(),
    };
    let track = ItemRef::Segment("3c1f0e22-0000-4000-8000-000000000420".into());
    let both: BTreeSet<String> = ["GND".to_string(), "SIG".to_string()].into_iter().collect();

    let round = anchor_islands("circle");
    assert_eq!(
        round.len(),
        2,
        "a circular anchor is a disc the track clears, so the two stay apart: {round:?}"
    );
    assert!(
        round.iter().all(|i| i.nets.len() == 1),
        "no island carries two names: {round:?}"
    );
    assert!(
        round
            .iter()
            .any(|i| i.pads.contains(&pad) && !i.items.contains(&track)),
        "the pad's island does not reach the track: {round:?}"
    );

    // The same pad on a rectangular anchor, and on an anchor this codec cannot read: both keep
    // the full rectangle, whose corner the track does touch.
    for spelling in ["rect", "dogbone"] {
        let islands = anchor_islands(spelling);
        assert_eq!(
            islands.len(),
            1,
            "{spelling}: the rectangle's corner meets the track: {islands:?}"
        );
        assert!(
            islands[0].pads.contains(&pad) && islands[0].items.contains(&track),
            "{spelling}: one island holds both: {islands:?}"
        );
        assert_eq!(
            islands[0].nets, both,
            "{spelling}: one island carrying two net names is the short"
        );
    }
}

/// A track start moves with its part (Divider, "Move J1 to (11, 5) and move its three track starts
/// with it"): `MoveSegment` rewrites both ends of one segment and keeps its identity, width, layer
/// and net, the reopened board says so, and a target that is not a segment is refused by name.
#[test]
fn a_moved_segment_keeps_its_identity_width_layer_and_net() {
    use lince_ecad::kicad::board::BoardFile;
    use lince_ecad::kicad::edit::{self, Change, Edit, Target};
    use lince_ecad::kicad::sexpr::Source;

    const VIN: &str = "9a510d2b-744a-40a6-aaeb-000000000150";
    let original = reference_board();
    let board = BoardFile::parse("divider.kicad_pcb", &original).expect("the reference board");
    let before = board
        .segments()
        .iter()
        .find(|s| s.uuid == VIN)
        .expect("the VIN track")
        .clone();
    assert_eq!((before.start, before.end), ([10_000_000, 5_000_000], [21_000_000, 5_000_000]));

    let mut files = std::collections::BTreeMap::from([(
        "divider.kicad_pcb".to_string(),
        Source::parse("divider.kicad_pcb", &original).expect("source"),
    )]);
    let moved = |target: Target| Edit {
        file: "divider.kicad_pcb".into(),
        target,
        change: Change::MoveSegment {
            start: [11_000_000, 5_000_000],
            end: [21_000_000, 5_000_000],
        },
    };
    let staged = edit::apply(
        &mut files,
        &[moved(Target::Segment {
            uuid: VIN.to_owned(),
        })],
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let after = BoardFile::parse("divider.kicad_pcb", &staged.bytes["divider.kicad_pcb"])
        .expect("the moved board");
    let track = after
        .segments()
        .iter()
        .find(|s| s.uuid == VIN)
        .expect("the same track, by its identity");
    assert_eq!((track.start, track.end), ([11_000_000, 5_000_000], [21_000_000, 5_000_000]));
    assert_eq!(
        (track.width, &track.layer, &track.net),
        (before.width, &before.layer, &before.net)
    );
    assert_eq!(after.segments().len(), board.segments().len());

    let j1 = placement_uuid(&board, "J1");
    let refused = edit::apply(&mut files, &[moved(Target::Placement { uuid: j1 })])
        .expect_err("a placement is not a segment");
    assert!(refused.contains("move segment addresses a track segment"), "{refused}");
}
