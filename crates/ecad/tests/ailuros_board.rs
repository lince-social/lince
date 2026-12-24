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
        Some((sheet.design(), 2)),
        &Stackup::FR4,
        &[Measured {
            at,
            ohms: 0.20,
            what: Estimate::MeasuredCable,
            revision: 7,
        }],
    )
    .expect("the measured loop");
    assert_eq!(segments.len(), 1, "one resistance per modeled segment");
    assert_eq!(segments[0].source, Estimate::MeasuredCable);
    assert_eq!(segments[0].at, at, "with its location");
    assert_eq!(segments[0].revision, 7, "and its measurement's revision");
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
            uuid: None,
        },
    );
    assert_eq!(replaced.from_voltage, 0.20, "removed from the voltage drop");
    assert_eq!(replaced.from_heat, 0.20, "and from the heat");
    assert!((5.0 - 2.0 * total(&segments) - 4.80).abs() < 1e-9, "4.80 V");
    assert!((watts(&segments, 2.0) - 0.40).abs() < 1e-9, "0.40 W");
    let unchanged = segments[0].clone();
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
            revision: 41,
        },
        Measured {
            at: [30_000_000, 10_080_000],
            ohms: 0.05,
            what: Estimate::MeasuredContact,
            revision: 42,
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
    assert_eq!(
        path.iter().map(|s| s.revision).collect::<Vec<_>>()[..2],
        [41, 42],
        "a measured element names its own measurement's revision"
    );
    assert!(
        path[2..].iter().all(|s| s.revision == board.revision()),
        "a routed element names the board's revision"
    );
    assert!(path[..2].iter().all(|s| s.uuid.is_none()));

    // A protoboard bench has no board: its measured path is the whole path.
    let bench = compile_paths(None, &Stackup::FR4, &measured).expect("the bench path");
    assert_eq!(bench.len(), 2);
    assert_eq!(bench, path[..2]);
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
        .join("../../institute/trails/final/ailuros/examples/Divider.ailuros")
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

// ------------------------------------------------- placing a whole library footprint

/// A kept library footprint with more than pads: a courtyard, a fab outline, a hidden datasheet
/// property and an identity on every item, as KiCad 10 writes them.
const KEPT: &str = r#"(footprint "R_Kept" (version 20260206) (generator "lince")
  (layer "F.Cu")
  (property "Reference" "REF**" (at 0 -2 0) (layer "F.SilkS")
    (effects (font (size 1 1) (thickness 0.15))))
  (property "Value" "R_Kept" (at 0 4.54 0) (layer "F.Fab")
    (effects (font (size 1 1) (thickness 0.15))))
  (property "Datasheet" "https://example.invalid/r" (at 0 0 0) (layer "F.Fab") (hide yes)
    (effects (font (size 1 1) (thickness 0.15))))
  (attr smd)
  (fp_rect (start -1 -1) (end 1 3.54) (stroke (width 0.05) (type default)) (fill no)
    (layer "F.CrtYd") (uuid "5d0c8a11-0000-4000-8000-000000000001"))
  (fp_line (start -0.6 0.6) (end -0.6 1.94) (stroke (width 0.1) (type default))
    (layer "F.Fab") (uuid "5d0c8a11-0000-4000-8000-000000000002"))
  (pad "1" smd rect (at 0 0) (size 1.2 1.2) (layers "F.Cu" "F.Paste" "F.Mask")
    (uuid "5d0c8a11-0000-4000-8000-000000000003"))
  (pad "2" smd rect (at 0 2.54) (size 1.2 1.2) (layers "F.Cu" "F.Paste" "F.Mask")
    (uuid "5d0c8a11-0000-4000-8000-000000000004")))
"#;

/// The reference board with `KEPT` placed once as R9 on `side` at (30, 15) mm, turned 90°.
fn place_kept(
    side: lince_ecad::kicad::Side,
    uuid: &str,
) -> std::result::Result<Vec<u8>, String> {
    use lince_ecad::kicad::edit::{self, Change, Edit, Target};
    use lince_ecad::kicad::sexpr::Source;
    let mut files = std::collections::BTreeMap::from([(
        "divider.kicad_pcb".to_string(),
        Source::parse("divider.kicad_pcb", &reference_board())?,
    )]);
    let staged = edit::apply(
        &mut files,
        &[Edit {
            file: "divider.kicad_pcb".into(),
            target: Target::Root,
            change: Change::PlaceLibraryFootprint {
                text: KEPT.to_owned(),
                lib_id: "Ailuros:R_Kept".into(),
                uuid: uuid.to_owned(),
                at: [30_000_000, 15_000_000],
                rotation_mdeg: 90_000,
                side,
                path: Some("/5d0c8a11-0000-4000-8000-0000000000aa".into()),
                reference: "R9".into(),
                value: "4k7".into(),
                nets: std::collections::BTreeMap::from([
                    ("1".to_owned(), "VIN".to_owned()),
                    ("2".to_owned(), "SENSE".to_owned()),
                ]),
            },
        }],
    )?;
    Ok(staged.bytes["divider.kicad_pcb"].clone())
}

/// Every `(uuid ...)` a board's placement `uuid` holds inside it, its own excluded.
fn nested_uuids(bytes: &[u8], uuid: &str) -> BTreeSet<String> {
    use lince_ecad::kicad::sexpr::Source;
    let source = Source::parse("divider.kicad_pcb", bytes).expect("source");
    let root = source
        .children_named(0, "footprint")
        .into_iter()
        .find(|&f| source.uuid(f) == Some(uuid))
        .expect("the placement");
    let mut found = BTreeSet::new();
    let mut stack = source.children(root);
    while let Some(index) = stack.pop() {
        if let Some(id) = source.uuid(index) {
            found.insert(id.to_owned());
        }
        stack.extend(source.children(index));
    }
    found
}

/// A library footprint placed on the board brings every item it holds, not its pads alone: the
/// courtyard, the fab outline and the hidden datasheet survive the reopen, mirrored onto the back
/// with the same flip a placement takes, every pad carries the net it was given, every nested
/// identity is new and the same change always writes the same bytes.
#[test]
fn a_placed_library_footprint_keeps_its_courtyard_fab_outline_and_hidden_properties() {
    use lince_ecad::kicad::Side as Face;
    use lince_ecad::kicad::board::BoardFile;
    use lince_ecad::kicad::footprint::FpGraphic;
    const BACK: &str = "5d0c8a11-0000-4000-8000-0000000000b0";
    const FRONT: &str = "5d0c8a11-0000-4000-8000-0000000000f0";

    let back = place_kept(Face::Back, BACK).unwrap_or_else(|why| panic!("{why}"));
    let board = BoardFile::parse("divider.kicad_pcb", &back).expect("the board reopens");
    let r9 = board.placement(BACK).expect("R9 by its identity");
    assert_eq!(r9.reference(), Some("R9"));
    assert_eq!(r9.footprint.property("Value"), Some("4k7"));
    assert_eq!(
        r9.footprint.property("Datasheet"),
        Some("https://example.invalid/r"),
        "the hidden property comes with the footprint"
    );
    assert_eq!((r9.at, r9.rotation_mdeg, r9.side), ([30_000_000, 15_000_000], 90_000, Face::Back));
    assert!(r9.mirror, "a back placement is stored flipped");
    assert_eq!(r9.path.as_deref(), Some("/5d0c8a11-0000-4000-8000-0000000000aa"));
    assert_eq!(
        r9.nets,
        std::collections::BTreeMap::from([
            ("1".to_owned(), "VIN".to_owned()),
            ("2".to_owned(), "SENSE".to_owned()),
        ])
    );
    let pad2 = r9.footprint.pad("2").expect("pad 2");
    assert_eq!(pad2.at, [0, -2_540_000], "a back pad has its local y negated");
    assert!(pad2.layers.iter().any(|l| l == "B.Cu"), "{:?}", pad2.layers);
    assert_eq!(
        pad2.rotation_mdeg.rem_euclid(360_000),
        90_000,
        "a pad's angle on the board includes the placement's, so the library's 0° pad reads 90°"
    );
    let courtyard = r9.footprint.graphics.iter().find_map(|g| match g {
        FpGraphic::Rect { start, end, layer, .. } => Some((*start, *end, layer.clone())),
        _ => None,
    });
    assert_eq!(
        courtyard,
        Some(([-1_000_000, 1_000_000], [1_000_000, -3_540_000], "B.CrtYd".to_owned())),
        "the courtyard is mirrored onto the back"
    );
    let fab = r9.footprint.graphics.iter().find_map(|g| match g {
        FpGraphic::Line { start, end, layer, .. } => Some((*start, *end, layer.clone())),
        _ => None,
    });
    assert_eq!(
        fab,
        Some(([-600_000, -600_000], [-600_000, -1_940_000], "B.Fab".to_owned())),
        "the fab outline is mirrored onto the back"
    );
    assert_eq!(board.placements().len(), 4, "the three parts stay and R9 joins them");

    let library: BTreeSet<String> = (1..=4)
        .map(|k| format!("5d0c8a11-0000-4000-8000-00000000000{k}"))
        .collect();
    let minted = nested_uuids(&back, BACK);
    assert_eq!(minted.len(), 4, "the courtyard, the fab line and both pads: {minted:?}");
    assert!(minted.is_disjoint(&library), "no library identity reaches the board");
    assert_eq!(
        place_kept(Face::Back, BACK).expect("again"),
        back,
        "the same change writes the same bytes"
    );

    let front = place_kept(Face::Front, FRONT).unwrap_or_else(|why| panic!("{why}"));
    let board = BoardFile::parse("divider.kicad_pcb", &front).expect("the board reopens");
    let r9 = board.placement(FRONT).expect("R9 on the front");
    assert!(!r9.mirror);
    assert_eq!(r9.footprint.pad("1").map(|p| p.rotation_mdeg), Some(90_000));
    assert!(
        r9.footprint.graphics.iter().any(|g| matches!(
            g,
            FpGraphic::Rect { start: [-1_000_000, -1_000_000], layer, .. } if layer == "F.CrtYd"
        )),
        "a front placement keeps the library's own frame"
    );
    assert!(
        nested_uuids(&front, FRONT).is_disjoint(&minted),
        "two placements never share a nested identity"
    );

    let refused = {
        use lince_ecad::kicad::edit::{self, Change, Edit, Target};
        use lince_ecad::kicad::sexpr::Source;
        let mut files = std::collections::BTreeMap::from([(
            "divider.kicad_pcb".to_string(),
            Source::parse("divider.kicad_pcb", &reference_board()).expect("source"),
        )]);
        edit::apply(
            &mut files,
            &[Edit {
                file: "divider.kicad_pcb".into(),
                target: Target::Root,
                change: Change::PlaceLibraryFootprint {
                    text: KEPT.to_owned(),
                    lib_id: "Ailuros:R_Kept".into(),
                    uuid: FRONT.to_owned(),
                    at: [30_000_000, 15_000_000],
                    rotation_mdeg: 0,
                    side: Face::Front,
                    path: None,
                    reference: "R9".into(),
                    value: "4k7".into(),
                    nets: std::collections::BTreeMap::from([("3".to_owned(), "RET".to_owned())]),
                },
            }],
        )
        .expect_err("R_Kept has no pad 3")
    };
    assert!(refused.contains("has no pad [\"3\"]"), "{refused}");
}

// ------------------------------------------------- the accepted outline, holes and placements

/// The divider's frame, worked out from the board text by hand: the 40 × 25 mm `gr_rect`, J1's
/// three plated 1 mm holes, the SENSE via at (16, 7.54) mm through both layers, and the three
/// placements, J1 on the front and both resistors on the back.
#[test]
fn the_divider_frame_shares_its_outline_holes_and_placements() {
    use lince_ecad::kicad::Side as Face;
    use lince_ecad::kicad::board::BoardFile;
    use lince_ecad::kicad::footprint::DrillHole;
    use lince_ecad::kicad::frame::{HoleOf, frame};

    let board = BoardFile::parse("divider.kicad_pcb", &reference_board()).expect("the board");
    let frame = frame(&board).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(frame.outline.extent(), [[0, 0], [40_000_000, 25_000_000]]);
    assert_eq!(frame.outline.points.len(), 4);
    assert!(frame.cutouts.is_empty());
    let holes: Vec<(&str, Point, DrillHole, bool)> = frame
        .holes
        .iter()
        .map(|h| (h.name.as_str(), h.at, h.hole, h.plated))
        .collect();
    assert_eq!(
        holes,
        vec![
            ("J1.1", [10_000_000, 5_000_000], DrillHole::Circle(1_000_000), true),
            ("J1.2", [10_000_000, 7_540_000], DrillHole::Circle(1_000_000), true),
            ("J1.3", [10_000_000, 10_080_000], DrillHole::Circle(1_000_000), true),
            (
                "via 81140804-fca9-47b0-9d1b-18d864c4baf9",
                [16_000_000, 7_540_000],
                DrillHole::Circle(400_000),
                true
            ),
        ]
    );
    assert!(matches!(&frame.holes[3].of, HoleOf::Via(uuid) if uuid == "81140804-fca9-47b0-9d1b-18d864c4baf9"));
    assert_eq!(frame.holes[3].layers, vec!["F.Cu".to_owned(), "B.Cu".to_owned()]);
    let faces: Vec<(Option<&str>, Point, Face)> = frame
        .seats
        .iter()
        .map(|s| (s.reference.as_deref(), s.at, s.side))
        .collect();
    assert_eq!(
        faces,
        vec![
            (Some("J1"), [10_000_000, 5_000_000], Face::Front),
            (Some("R1"), [21_000_000, 5_000_000], Face::Back),
            (Some("R2"), [30_000_000, 7_540_000], Face::Back),
        ]
    );
    assert!(frame.stray().is_empty());
    assert_eq!(
        frame.text(),
        "outline 40 × 25 mm over 4 point(s), no cutout · 4 hole(s): 3 plated pad hole(s), 0 \
         unplated, 1 via(s) · 3 placement(s): J1 front 0°, R1 back 0°, R2 back 0°"
    );
}

/// A board drawn the way a person draws one: four lines and a rounded corner in no particular
/// order or direction, a round cutout, a rectangular cutout that a footprint turned 90° draws, a
/// slotted pad in a part turned 30°, an unplated mounting hole and a via left inside the round
/// cutout. `@LEFT@` is the left side, removed to open the outline.
const DRAWN: &str = r#"(kicad_pcb (version 20260206) (generator "lince")
  (general (thickness 1.6)) (paper "A4")
  (layers
    (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user)
    (5 "F.SilkS" user) (25 "Edge.Cuts" user))
  (setup (pad_to_mask_clearance 0))
  (footprint "Ailuros:Slot" (layer "F.Cu") (uuid "6e2b9d40-0000-4000-8000-000000000100") (at 15 12 30)
    (property "Reference" "J2" (at 0 -2 30) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (pad "1" thru_hole oval (at 2 0 30) (size 1.6 2.6) (drill oval 1 2) (layers "*.Cu" "*.Mask")
      (net "A") (uuid "6e2b9d40-0000-4000-8000-000000000101"))
    (pad "2" thru_hole circle (at 0 0 30) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask")
      (net "A") (uuid "6e2b9d40-0000-4000-8000-000000000102")))
  (footprint "Ailuros:MountingHole" (layer "F.Cu") (uuid "6e2b9d40-0000-4000-8000-000000000200") (at 25 15)
    (property "Reference" "H1" (at 0 -3 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (pad "" np_thru_hole circle (at 0 0) (size 3.2 3.2) (drill 3.2) (layers "*.Cu" "*.Mask")
      (uuid "6e2b9d40-0000-4000-8000-000000000201")))
  (footprint "Ailuros:Notch" (layer "F.Cu") (uuid "6e2b9d40-0000-4000-8000-000000000300") (at 20 6 90)
    (property "Reference" "N1" (at 0 0 90) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (fp_rect (start -1 -0.5) (end 1 0.5) (stroke (width 0.05) (type default)) (fill no)
      (layer "Edge.Cuts") (uuid "6e2b9d40-0000-4000-8000-000000000301")))
  (gr_line (start 30 20) (end 30 2) (stroke (width 0.05) (type default)) (layer "Edge.Cuts")
    (uuid "6e2b9d40-0000-4000-8000-000000000401"))
  (gr_line (start 0 0) (end 28 0) (stroke (width 0.05) (type default)) (layer "Edge.Cuts")
    (uuid "6e2b9d40-0000-4000-8000-000000000402"))
  (gr_line (start 0 20) (end 30 20) (stroke (width 0.05) (type default)) (layer "Edge.Cuts")
    (uuid "6e2b9d40-0000-4000-8000-000000000403"))
  (gr_arc (start 28 0) (mid 29.414214 0.585786) (end 30 2) (stroke (width 0.05) (type default))
    (layer "Edge.Cuts") (uuid "6e2b9d40-0000-4000-8000-000000000404"))
  @LEFT@
  (gr_circle (center 6 14) (end 8 14) (stroke (width 0.05) (type default)) (fill no)
    (layer "Edge.Cuts") (uuid "6e2b9d40-0000-4000-8000-000000000406"))
  (via (at 6 14) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net "A")
    (uuid "6e2b9d40-0000-4000-8000-000000000500")))
"#;
const LEFT: &str = r#"(gr_line (start 0 0) (end 0 20) (stroke (width 0.05) (type default)) (layer "Edge.Cuts")
    (uuid "6e2b9d40-0000-4000-8000-000000000405"))"#;

/// The outline is chained from its pieces whatever their order and direction, the rounded corner
/// is part of it, every cutout is found — including the one a turned footprint draws — the slot
/// sits where the 30° turn puts it, the mounting hole is unplated, and the via left inside the
/// round cutout is named as off the board. Taking away one side opens the outline at the end
/// nothing continues, and the design reader, which takes a plain rectangle only, refuses this
/// outline by the same reading.
#[test]
fn a_drawn_outline_chains_its_arc_and_finds_its_cutouts_and_stray_holes() {
    use lince_ecad::kicad::board::{ARC_SEGMENTS, BoardFile};
    use lince_ecad::kicad::footprint::DrillHole;
    use lince_ecad::kicad::frame::frame;
    let read = |left: &str| {
        BoardFile::parse("drawn.kicad_pcb", DRAWN.replace("@LEFT@", left).as_bytes())
            .unwrap_or_else(|why| panic!("the drawn board reads: {why}"))
    };
    let board = read(LEFT);
    let frame = frame(&board).unwrap_or_else(|why| panic!("{why}"));

    // (30, 20), (30, 2), the arc's inner points, (28, 0), (0, 0) and (0, 20).
    assert_eq!(frame.outline.points.len(), ARC_SEGMENTS + 4);
    assert_eq!(frame.outline.items.len(), 5, "{:?}", frame.outline.items);
    assert_eq!(frame.outline.extent(), [[0, 0], [30_000_000, 20_000_000]]);
    // The corner at (30, 0) is cut away: (29.9, 0.1) is 2.69 mm from the arc's centre at
    // (28, 2), outside its 2 mm radius, while (29, 1) is 1.41 mm from it, inside.
    assert!(!frame.on_board([29_900_000, 100_000]));
    assert!(frame.on_board([29_000_000, 1_000_000]));
    assert!(frame.on_board([10_000_000, 10_000_000]));

    assert_eq!(frame.cutouts.len(), 2, "the circle and the footprint's rectangle");
    // N1 at (20, 6) turned 90°: KiCad's turn takes local (x, y) to (y, −x), so the 2 × 1 mm
    // rectangle stands 1 mm wide and 2 mm tall about its anchor.
    let notch = frame
        .cutouts
        .iter()
        .find(|c| c.items.iter().any(|i| i.starts_with("N1 fp_rect")))
        .expect("the cutout N1 draws");
    assert_eq!(notch.extent(), [[19_500_000, 5_000_000], [20_500_000, 7_000_000]]);
    assert!(!frame.on_board([20_000_000, 6_000_000]), "the notch is not board");
    assert!(!frame.on_board([6_000_000, 14_000_000]), "nor is the round cutout");

    let hole = |name: &str| {
        frame
            .holes
            .iter()
            .find(|h| h.name == name)
            .unwrap_or_else(|| panic!("no hole {name}: {:?}", frame.holes))
    };
    // J2 at (15, 12) turned 30°: pad (2, 0) lands at (15 + 2 cos 30°, 12 − 2 sin 30°).
    let slot = hole("J2.1");
    assert_eq!(slot.at, [16_732_051, 11_000_000]);
    assert_eq!(slot.hole, DrillHole::Oval([1_000_000, 2_000_000]));
    assert_eq!(slot.rotation_mdeg, 30_000, "the slot turns with its pad on the board");
    assert!(slot.plated);
    assert_eq!(slot.layers, vec!["F.Cu".to_owned(), "B.Cu".to_owned()]);
    let mounting = hole("H1 hole");
    assert!(!mounting.plated);
    assert!(mounting.layers.is_empty(), "an unplated hole joins no copper");
    assert_eq!(mounting.hole, DrillHole::Circle(3_200_000));

    let stray = frame.stray();
    let stray: Vec<&str> = stray.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(stray, vec!["via 6e2b9d40-0000-4000-8000-000000000500"]);
    let text = frame.text();
    assert!(text.contains("outline 30 × 20 mm"), "{text}");
    assert!(text.contains("2 cutout(s)"), "{text}");
    assert!(
        text.contains("4 hole(s): 2 plated pad hole(s), 1 unplated, 1 via(s)"),
        "{text}"
    );
    assert!(
        text.contains("3 placement(s): H1 front 0°, J2 front 30°, N1 front 90°"),
        "{text}"
    );
    assert!(
        text.ends_with("off the board: via 6e2b9d40-0000-4000-8000-000000000500 at (6, 14) mm"),
        "{text}"
    );

    let refused = lince_ecad::kicad::layout::design(&board)
        .map(|_| ())
        .expect_err("a design takes a plain rectangle");
    assert!(
        refused.contains("only a rectangular board without cutouts"),
        "{refused}"
    );

    let open = lince_ecad::kicad::frame::frame(&read(""))
        .expect_err("three sides and a corner do not close");
    assert!(
        open.contains("open at (0, 0) mm")
            && open.contains("gr_line 6e2b9d40-0000-4000-8000-000000000402"),
        "{open}"
    );
}

/// The three consumers get the same geometry, without turning a back pad twice.
#[test]
fn finished_board_frames_and_stack() {
    use lince_ecad::{fabrication, fabrication_review, kicad::{
        Side as KiSide, board::BoardFile, edit::Change, finished::{Finished, attachment},
    }};
    let bytes = reference_board();
    let board = BoardFile::parse("divider.kicad_pcb", &bytes).unwrap();
    let physical = Finished::read(&board, [0, 0]).unwrap();
    let expected = [
        ("J1", "1", [10_000_000, -5_000_000, 0]),
        ("J1", "2", [10_000_000, -7_540_000, 0]),
        ("J1", "3", [10_000_000, -10_080_000, 0]),
        ("R1", "1", [21_000_000, -5_000_000, -1_600_000]),
        ("R1", "2", [21_000_000, -7_540_000, -1_600_000]),
        ("R2", "1", [30_000_000, -7_540_000, -1_600_000]),
        ("R2", "2", [30_000_000, -10_080_000, -1_600_000]),
    ];
    for (r, n, want) in expected {
        let part = board.placement(&placement_uuid(&board, r)).unwrap();
        assert_eq!(physical.pad(part, part.footprint.pad(n).unwrap()), want);
    }
    assert!(physical.frame.holes.iter().any(|h| {
        h.at == [16_000_000, 7_540_000] && h.layers == ["F.Cu", "B.Cu"]
    }));
    let id = placement_uuid(&board, "R1");
    let moved = write_board(&bytes, &id, Change::MoveFootprint {
        to: [21_000_000, 5_000_000], rotation_mdeg: 30_000, side: KiSide::Back,
    }).unwrap();
    let board = BoardFile::parse("divider.kicad_pcb", &moved).unwrap();
    let shifted = Finished::read(&board, [1_000_000, 1_500_000]).unwrap();
    let r1 = board.placement(&id).unwrap();
    let frame = attachment(&shifted.axes, r1);
    assert_eq!(frame.at, [20_000_000, -3_500_000, -1_600_000]);
    assert_eq!(frame.axes[2], [0., 0., -1.]);
    assert!((frame.axes[0][1] - 0.5).abs() < 1e-12);
    let [x, y, z] = shifted.pad(r1, r1.footprint.pad("2").unwrap());
    assert_eq!([x, z], [21_270_000, -1_600_000]);
    assert!((y + 5_699_705).abs() <= 1);

    let file = BoardFile::parse("tee.kicad_pcb", include_bytes!("fixtures/power-tee.kicad_pcb")).unwrap();
    let physical = Finished::read(&file, [0, 0]).unwrap();
    let layout = physical.fabrication().unwrap();
    let doc = lince_ecad::Document::new(1, layout.design).unwrap();
    let xml = fabrication::export_ipc2581_stack(
        &doc, doc.revision(), &layout.layers, &physical.construction,
    ).unwrap();
    assert!(xml.contains("thickness=\"1.46\""));
    assert!(xml.contains("thickness=\"0.07\""));
    fabrication_review::check_stack(&xml, &physical.construction).unwrap();
    let wrong = xml.replacen("thickness=\"1.46\"", "thickness=\"1.47\"", 1);
    assert!(fabrication_review::check_stack(&wrong, &physical.construction).is_err());
}
