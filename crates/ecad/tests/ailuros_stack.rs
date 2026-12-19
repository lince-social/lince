//! Ailuros 11, "Extend the top and bottom geometry … to ordered copper and dielectric layers.
//! Model layer spans, reference planes, differential pairs and length constraints. Apply the
//! selected fabrication limits to widths, gaps, annular rings, drill sizes, masks and edge
//! distances. Explain unsupported processes before release": a four-layer board drawn by hand
//! here, with its stackup, three planes, a microstrip, a stripline, a differential pair, a blind
//! via and two pads whose mask web is too thin. Every expected answer is worked out by hand from
//! the numbers below.
use lince_ecad::Document;
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::layout;
use lince_ecad::kicad::project::{Json, ProjectFile};
use lince_ecad::kicad::rules::RulesFile;
use lince_ecad::rules::Rule;
use lince_ecad::rules::pairs::Constraints;
use lince_ecad::rules::process::{self, Board, Checked};
use lince_ecad::rules::stack::{Ply, references};
use std::collections::BTreeSet;

/// A 40 × 30 mm board on four copper layers, 1.6 mm thick:
///
/// - F.Cu 0.035 · prepreg 0.2 mm in two 0.1 mm sublayers of εr 4.0 and 4.4 · In1.Cu 0.035 · core
///   0.2 mm of εr 4.6 · In2.Cu 0.035 · prepreg 1.06 mm with no εr stated · B.Cu 0.035.
/// - Planes: GND1 on In1 over x 2–18, y 2–20; GND on F.Cu and GND2 on In2 over x 22–38,
///   y 2–20. Each is a net of its own, so no plane is an open waiting for a stitching via.
/// - SIG: a 0.3 mm F.Cu track from (4, 10) to (16, 10), 12 mm, over GND1.
/// - STRIP: a 0.12 mm In1 track from (24, 10) to (34, 10), between the two GND planes.
/// - USB_D+ on B.Cu from (24, 24) to (34, 24), 10 mm; USB_D- from (24, 24.3) to (30, 24.3), 6 mm;
///   both 0.15 mm wide, so 0.15 mm apart edge to edge, with no plane over y = 24.
/// - BV: a blind via from F.Cu to In1 at (20, 26).
/// - TOPX on F.Cu from (19, 5) to (21, 5) crosses INX on In1 from (20, 4) to (20, 6), both
///   0.2 mm wide: one point of the board, two layers.
/// - U1: two 1 mm square front pads, nets A and B, 1.15 mm apart centre to centre (0.15 mm of
///   copper between them), the mask opened 0.05 mm past each.
const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "lince")
  (general (thickness 1.6)) (paper "A4")
  (layers
    (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal)
    (1 "F.Mask" user) (3 "B.Mask" user) (13 "F.Paste" user) (15 "B.Paste" user)
    (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user) (35 "F.Fab" user))
  (setup
    (stackup
      (layer "F.SilkS" (type "Top Silk Screen"))
      (layer "F.Mask" (type "Top Solder Mask") (thickness 0.01))
      (layer "F.Cu" (type "copper") (thickness 0.035))
      (layer "dielectric 1" (type "prepreg") (thickness 0.1) (material "FR4") (epsilon_r 4.0)
        addsublayer (thickness 0.1) (material "FR4") (epsilon_r 4.4))
      (layer "In1.Cu" (type "copper") (thickness 0.035))
      (layer "dielectric 2" (type "core") (thickness 0.2) (material "FR4") (epsilon_r 4.6))
      (layer "In2.Cu" (type "copper") (thickness 0.035))
      (layer "dielectric 3" (type "prepreg") (thickness 1.06) (material "FR4"))
      (layer "B.Cu" (type "copper") (thickness 0.035))
      (layer "B.Mask" (type "Bottom Solder Mask") (thickness 0.01)))
    (pad_to_mask_clearance 0.05))
  (footprint "Test:Pair" (layer "F.Cu") (uuid "5d1c0000-0000-4000-8000-000000000100") (at 10 25)
    (property "Reference" "U1" (at 0 -2 0) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (property "Value" "Pair" (at 0 2 0) (layer "F.Fab")
      (effects (font (size 1 1) (thickness 0.15))))
    (attr smd)
    (pad "1" smd rect (at -0.575 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (net "A") (pintype "passive") (uuid "5d1c0000-0000-4000-8000-000000000110"))
    (pad "2" smd rect (at 0.575 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (net "B") (pintype "passive") (uuid "5d1c0000-0000-4000-8000-000000000111")))
  (gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type default)) (fill no)
    (layer "Edge.Cuts") (uuid "5d1c0000-0000-4000-8000-000000000130"))
  (segment (start 4 10) (end 16 10) (width 0.3) (layer "F.Cu")
    (net "SIG") (uuid "5d1c0000-0000-4000-8000-000000000150"))
  (segment (start 24 10) (end 34 10) (width 0.12) (layer "In1.Cu")
    (net "STRIP") (uuid "5d1c0000-0000-4000-8000-000000000151"))
  (segment (start 24 24) (end 34 24) (width 0.15) (layer "B.Cu")
    (net "USB_D+") (uuid "5d1c0000-0000-4000-8000-000000000152"))
  (segment (start 24 24.3) (end 30 24.3) (width 0.15) (layer "B.Cu")
    (net "USB_D-") (uuid "5d1c0000-0000-4000-8000-000000000153"))
  (segment (start 19 5) (end 21 5) (width 0.2) (layer "F.Cu")
    (net "TOPX") (uuid "5d1c0000-0000-4000-8000-000000000154"))
  (segment (start 20 4) (end 20 6) (width 0.2) (layer "In1.Cu")
    (net "INX") (uuid "5d1c0000-0000-4000-8000-000000000155"))
  (via blind (at 20 26) (size 0.6) (drill 0.3) (layers "F.Cu" "In1.Cu")
    (net "BV") (uuid "5d1c0000-0000-4000-8000-000000000161"))
  (zone (net "GND1") (layer "In1.Cu") (uuid "5d1c0000-0000-4000-8000-000000000170")
    (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
    (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5))
    (polygon (pts (xy 2 2) (xy 18 2) (xy 18 20) (xy 2 20)))
    (filled_polygon (layer "In1.Cu") (pts (xy 2 2) (xy 18 2) (xy 18 20) (xy 2 20))))
  (zone (net "GND") (layer "F.Cu") (uuid "5d1c0000-0000-4000-8000-000000000171")
    (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
    (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5))
    (polygon (pts (xy 22 2) (xy 38 2) (xy 38 20) (xy 22 20)))
    (filled_polygon (layer "F.Cu") (pts (xy 22 2) (xy 38 2) (xy 38 20) (xy 22 20))))
  (zone (net "GND2") (layer "In2.Cu") (uuid "5d1c0000-0000-4000-8000-000000000172")
    (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
    (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5))
    (polygon (pts (xy 22 2) (xy 38 2) (xy 38 20) (xy 22 20)))
    (filled_polygon (layer "In2.Cu") (pts (xy 22 2) (xy 38 2) (xy 38 20) (xy 22 20)))))
"#;

/// The pair, a length on SIG, and a rule this check does not read (a net class).
const DRU: &str = r#"(version 1)
(rule "usb"
  (condition "A.inDiffPair('USB_D')")
  (constraint diff_pair_gap (min 0.2mm) (opt 0.2mm) (max 0.25mm))
  (constraint diff_pair_uncoupled (max 3mm))
  (constraint skew (max 1mm))
  (constraint length (max 9mm)))
(rule "sig"
  (condition "A.NetName == 'SIG'")
  (constraint length (min 15mm)))
(rule "fast"
  (condition "A.NetClass == 'HS'")
  (constraint length (max 50mm)))
"#;

fn board() -> BoardFile {
    BoardFile::parse("stack.kicad_pcb", BOARD.as_bytes()).unwrap_or_else(|e| panic!("{e}"))
}

fn constraints(board: &BoardFile) -> Constraints {
    let rules = RulesFile::parse("stack.kicad_dru", DRU.as_bytes()).unwrap_or_else(|e| panic!("{e}"));
    let nets: BTreeSet<String> = board
        .segments()
        .iter()
        .filter_map(|s| s.net.clone())
        .chain(board.vias().iter().filter_map(|v| v.net.clone()))
        .chain(["A", "B", "GND", "GND1", "GND2"].map(str::to_owned))
        .collect();
    Constraints::read(rules.parsed(), &nets)
}

/// The board checked against the preset named `process`.
fn checked(process: &str) -> (Document, Checked) {
    let board = board();
    let layout = layout::design(&board).unwrap_or_else(|e| panic!("{e}"));
    let stack = layout::stack(&board).unwrap_or_else(|e| panic!("{e}"));
    let expansion = layout::mask_expansion(&board).unwrap_or_else(|e| panic!("{e}"));
    let found = constraints(&board);
    let doc = Document::new(1, layout.design).unwrap_or_else(|e| panic!("{e}"));
    let process = process::preset(process).unwrap_or_else(|e| panic!("{e}"));
    let checked = process::check(
        &doc,
        &Board {
            layers: &layout.layers,
            stack: &stack,
            mask_expansion: expansion,
            constraints: &found,
        },
        &process,
        &[],
    )
    .unwrap_or_else(|e| panic!("{e}"));
    (doc, checked)
}

fn close(found: f64, expected: f64, within: f64) -> bool {
    (found - expected).abs() <= within
}

#[test]
fn the_stackup_is_read_in_order_with_its_sublayers_in_series() {
    let board = board();
    let stack = layout::stack(&board).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(stack.copper(), ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]);
    assert_eq!(stack.thickness(), 1_600_000, "4 × 0.035 + 0.2 + 0.2 + 1.06 mm");
    let dielectrics: Vec<(String, i64, f64)> = stack
        .plies()
        .iter()
        .filter_map(|p| match p {
            Ply::Dielectric {
                kind,
                thickness,
                permittivity,
                ..
            } => Some((kind.clone(), *thickness, *permittivity)),
            Ply::Copper { .. } => None,
        })
        .collect();
    assert_eq!(dielectrics.len(), 3);
    // 0.2 / (0.1 / 4.0 + 0.1 / 4.4) = 4.190476…
    assert_eq!((dielectrics[0].0.as_str(), dielectrics[0].1), ("prepreg", 200_000));
    assert!(close(dielectrics[0].2, 4.190_476, 1e-5), "{dielectrics:?}");
    assert_eq!((dielectrics[1].0.as_str(), dielectrics[1].1), ("core", 200_000));
    assert!(close(dielectrics[1].2, 4.6, 1e-9), "{dielectrics:?}");
    // No εr stated: FR-4's 4.5.
    assert_eq!(dielectrics[2].1, 1_060_000);
    assert!(close(dielectrics[2].2, 4.5, 1e-9), "{dielectrics:?}");
    assert_eq!(layout::mask_expansion(&board), Ok(50_000));
}

#[test]
fn each_track_finds_its_planes_and_its_impedance() {
    let board = board();
    let layout = layout::design(&board).unwrap_or_else(|e| panic!("{e}"));
    let stack = layout::stack(&board).unwrap_or_else(|e| panic!("{e}"));
    let tracks = references(&layout.design, &layout.layers, &stack).unwrap_or_else(|e| panic!("{e}"));
    let of = |net: &str| {
        tracks
            .iter()
            .find(|t| t.net == net)
            .unwrap_or_else(|| panic!("a {net} track"))
    };

    // SIG, outer, over GND1 0.2 mm below: microstrip,
    // 87 / √(4.190476 + 1.41) · ln(5.98 · 0.2 / (0.8 · 0.3 + 0.035)) = 54.04 Ω.
    let sig = of("SIG");
    assert!(sig.above.is_none());
    let below = sig.below.as_ref().expect("GND1 under SIG");
    assert_eq!((below.layer.as_str(), below.net.as_str(), below.height), ("In1.Cu", "GND1", 200_000));
    let ohms = sig.impedance.clone().unwrap_or_else(|e| panic!("{e}"));
    assert!(close(ohms, 54.04, 0.01), "{ohms}");

    // STRIP, on In1 between GND on F.Cu and GND2 on In2, 0.2 mm each way: a centred stripline with
    // b = 0.2 + 0.2 + 0.035 = 0.435 mm and εr = 0.4 / (0.2 / 4.190476 + 0.2 / 4.6) = 4.3857,
    // 60 / √4.3857 · ln(4 · 0.435 / (0.67π · (0.8 · 0.12 + 0.035))) = 52.78 Ω.
    let strip = of("STRIP");
    let above = strip.above.as_ref().expect("GND on F.Cu over STRIP");
    let below = strip.below.as_ref().expect("GND2 on In2 under STRIP");
    assert_eq!((above.layer.as_str(), above.net.as_str(), above.height), ("F.Cu", "GND", 200_000));
    assert_eq!((below.layer.as_str(), below.net.as_str(), below.height), ("In2.Cu", "GND2", 200_000));
    let ohms = strip.impedance.clone().unwrap_or_else(|e| panic!("{e}"));
    assert!(close(ohms, 52.78, 0.01), "{ohms}");

    // The pair runs where no layer has a plane.
    for net in ["USB_D+", "USB_D-"] {
        let t = of(net);
        assert!(t.above.is_none() && t.below.is_none(), "{t:?}");
        assert_eq!(t.impedance, Err("no reference plane on either side".to_owned()));
    }
}

#[test]
fn the_pair_and_length_constraints_are_read_from_the_rules_file() {
    let found = constraints(&board());
    assert_eq!(found.pairs.len(), 1);
    let pair = &found.pairs[0];
    assert_eq!((pair.positive.as_str(), pair.negative.as_str()), ("USB_D+", "USB_D-"));
    assert_eq!(pair.min_gap, Some(200_000));
    assert_eq!(pair.coupling, Some(250_000), "the gap's max");
    assert_eq!(pair.max_uncoupled, Some(3_000_000));
    assert_eq!(pair.max_skew, Some(1_000_000));
    assert_eq!((pair.min_length, pair.max_length), (None, Some(9_000_000)));
    assert_eq!(found.lengths.len(), 1);
    assert_eq!(
        (found.lengths[0].net.as_str(), found.lengths[0].min, found.lengths[0].max),
        ("SIG", Some(15_000_000), None)
    );
    assert_eq!(found.unread.len(), 1, "{:?}", found.unread);
    assert!(found.unread[0].contains("\"fast\""), "{:?}", found.unread);
}

/// Under the fine-line process every width, gap, ring, drill and edge holds; what fails is the
/// mask web, the two lengths, the pair's gap, skew and uncoupled length, and the pair's two
/// tracks with no plane; and the blind via is something it makes.
#[test]
fn the_hdi_process_finds_the_mask_web_and_the_pair_and_makes_the_blind_via() {
    let (_, checked) = checked("6-layer HDI");
    let mut rules: Vec<Rule> = checked.report.findings.iter().map(|f| f.rule).collect();
    rules.sort();
    let mut expected = vec![
        Rule::Mask,
        Rule::Length,
        Rule::Length,
        Rule::Skew,
        Rule::DiffPairGap,
        Rule::DiffPairUncoupled,
        Rule::Reference,
        Rule::Reference,
    ];
    expected.sort();
    assert_eq!(rules, expected, "{:#?}", checked.report.findings);
    let measured = |rule: Rule| {
        checked
            .report
            .findings
            .iter()
            .filter(|f| f.rule == rule)
            .map(|f| (f.measured_nm.map(f64::round), f.limit_nm))
            .collect::<Vec<_>>()
    };
    // 0.15 mm of copper less 2 × 0.05 mm of opening is a 0.05 mm web, under HDI's 0.075 mm.
    assert_eq!(measured(Rule::Mask), [(Some(50_000.), Some(75_000))]);
    // USB_D+ is 10 mm against 9 mm; SIG is 12 mm against 15 mm.
    let mut lengths = measured(Rule::Length);
    lengths.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(lengths, [(Some(10_000_000.), Some(9_000_000)), (Some(12_000_000.), Some(15_000_000))]);
    // 10 − 6 mm of skew against 1 mm.
    assert_eq!(measured(Rule::Skew), [(Some(4_000_000.), Some(1_000_000))]);
    // 0.3 mm centre to centre less two half widths of 0.075 mm.
    assert_eq!(measured(Rule::DiffPairGap), [(Some(150_000.), Some(200_000))]);
    // USB_D+ runs 4 of its 10 mm past the end of USB_D-.
    assert_eq!(measured(Rule::DiffPairUncoupled), [(Some(4_000_000.), Some(3_000_000))]);
    assert!(checked.unsupported.is_empty(), "{:?}", checked.unsupported);
}

/// The inner copper is checked on its own layer: INX on In1 crossing TOPX on F.Cu, STRIP on In1
/// under the F.Cu plane and GND1 on In1 under SIG are neither a short nor a clearance against the
/// front copper. Read as faces, INX would be front copper overlapping TOPX: a short.
#[test]
fn inner_copper_is_not_checked_against_the_front() {
    let (doc, checked) = checked("6-layer HDI");
    let named = |net: &str| {
        let id = doc
            .design()
            .nets
            .iter()
            .find(|(_, n)| n.name == net)
            .map(|(id, _)| *id)
            .unwrap_or_else(|| panic!("net {net}"));
        doc.design()
            .board
            .copper
            .iter()
            .filter(|(_, c)| c.net == id)
            .map(|(id, _)| lince_ecad::rules::Object::Copper(*id))
            .collect::<Vec<_>>()
    };
    let inner: Vec<_> =
        named("STRIP").into_iter().chain(named("GND1")).chain(named("INX")).collect();
    assert_eq!(inner.len(), 3);
    for f in &checked.report.findings {
        assert!(
            !matches!(f.rule, Rule::Short | Rule::Clearance | Rule::CrossNetShort)
                || !f.objects.iter().any(|o| inner.contains(o)),
            "{f:?}"
        );
    }
}

/// What a process cannot make is explained, naming it, and keeps the board from release.
#[test]
fn a_process_explains_what_it_cannot_make() {
    let (doc, four) = checked("4-layer standard");
    assert_eq!(four.unsupported.len(), 1, "{:?}", four.unsupported);
    assert!(
        four.unsupported[0].what.starts_with(
            "via 5d1c0000-0000-4000-8000-000000000161 from F.Cu to In1.Cu is blind or buried"
        ),
        "{:?}",
        four.unsupported
    );
    assert!(!four.releasable(&doc));

    let (_, two) = checked("2-layer standard");
    let what: Vec<&str> = two.unsupported.iter().map(|u| u.what.as_str()).collect();
    assert_eq!(what.len(), 2, "{what:?}");
    assert_eq!(what[0], "the board has 4 copper layers; 2-layer standard laminates at most 2");
    assert!(what[1].contains("is blind or buried"), "{what:?}");
    // Its limits are the basic ones: the 0.12 mm stripline and the 0.15 mm pair are too narrow.
    let narrow = two.report.findings.iter().filter(|f| f.rule == Rule::Width).count();
    assert_eq!(narrow, 3, "{:#?}", two.report.findings);
}

/// The selection is written under the keys KiCad's own rule check reads, read back as written,
/// and a limit retuned in KiCad wins over the preset's.
#[test]
fn a_selected_process_round_trips_through_the_project_file() {
    let bytes = br#"{"meta":{"filename":"stack.kicad_pro","version":1}}"#;
    let mut project = ProjectFile::parse("stack.kicad_pro", bytes).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(process::selected(&project), Ok(None));
    let hdi = process::preset("6-layer HDI").unwrap_or_else(|e| panic!("{e}"));
    process::select(&mut project, &hdi).unwrap_or_else(|e| panic!("{e}"));
    let reread =
        ProjectFile::parse("stack.kicad_pro", &project.write()).unwrap_or_else(|e| panic!("{e}"));
    let rules = reread
        .value()
        .get("board")
        .and_then(|b| b.get("design_settings"))
        .and_then(|d| d.get("rules"))
        .expect("KiCad's rule settings");
    assert_eq!(rules.get("min_clearance").and_then(Json::as_f64), Some(0.1));
    assert_eq!(rules.get("min_track_width").and_then(Json::as_f64), Some(0.1));
    assert_eq!(rules.get("min_through_hole_diameter").and_then(Json::as_f64), Some(0.15));
    assert_eq!(rules.get("min_via_annular_width").and_then(Json::as_f64), Some(0.075));
    assert_eq!(rules.get("min_copper_edge_clearance").and_then(Json::as_f64), Some(0.25));
    assert_eq!(rules.get("allow_blind_buried_vias"), Some(&Json::Bool(true)));
    assert_eq!(process::selected(&reread), Ok(Some(hdi.clone())));

    let mut retuned = reread;
    retuned
        .set(
            &["board", "design_settings", "rules", "min_clearance"],
            Json::number("0.12"),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    let read = process::selected(&retuned).unwrap_or_else(|e| panic!("{e}")).expect("selected");
    assert_eq!(read.limits.clearance, 120_000);
    assert_eq!(read.limits.min_width, hdi.limits.min_width);
    assert!(process::preset("a shop").is_err());
}
