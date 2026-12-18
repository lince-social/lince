//! Ailuros 11, **Add board from sheet**: the divider's sheet becomes a new two-layer board, SENSE
//! is routed across both layers through a via, R2 is flipped and picked from the underside, and a
//! picked pad answers to its sheet pin.
//!
//! The sheet is the reference package's `electronics/divider.kicad_sch` (J1, R1 and R2 on VIN,
//! SENSE and RET), with the package's own board left out so the project starts without one. Every
//! anchor and pad position below is worked out by hand from the Record's footprints: J1_Test's
//! 1.8 mm lands at y 0, 2.54 and 5.08 mm, and R_Test's 1.2 mm lands at y 0 and -2.54 mm, laid in a
//! row 5 mm apart across the middle of a 40 × 20 mm outline.
use lince_ecad::kicad::Identities;
use lince_ecad::kicad::board::{BoardFile, PadRef};
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::edit::{self, Change, Edit, Target};
use lince_ecad::kicad::layout;
use lince_ecad::kicad::new_board::{
    BoardPlan, RouteRequest, Stack, add_board_from_sheet, board_pad, route_net,
};
use lince_ecad::kicad::sexpr::Source;
use lince_ecad::routing::{self, View};
use lince_ecad::{Pin, Side};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

/// Every `electronics/` member of the reference package but its board.
fn sheet_only() -> BTreeMap<String, Vec<u8>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/trails/ailuros/examples/Divider.ailuros");
    let file =
        std::fs::File::open(&path).unwrap_or_else(|why| panic!("open {}: {why}", path.display()));
    let mut archive = zip::ZipArchive::new(file).unwrap_or_else(|why| panic!("{why}"));
    let names: Vec<String> = archive.file_names().map(str::to_owned).collect();
    let mut out = BTreeMap::new();
    for name in names {
        let Some(inside) = name.strip_prefix("electronics/") else {
            continue;
        };
        let mut bytes = Vec::new();
        archive
            .by_name(&name)
            .unwrap_or_else(|why| panic!("{name}: {why}"))
            .read_to_end(&mut bytes)
            .unwrap_or_else(|why| panic!("{name}: {why}"));
        out.insert(inside.to_owned(), bytes);
    }
    assert!(out.remove("divider.kicad_pcb").is_some(), "the package carries a board");
    out
}

fn mm(text: &str) -> i64 {
    lince_ecad::kicad::mm_to_nm(text, "test").unwrap_or_else(|why| panic!("{why}"))
}

/// The board after `edits`, through the same codec a session publishes with.
fn applied(board: &BoardFile, edits: &[Edit]) -> BoardFile {
    let mut files = BTreeMap::from([(
        "divider.kicad_pcb".to_owned(),
        Source::parse("divider.kicad_pcb", board.bytes()).unwrap_or_else(|why| panic!("{why}")),
    )]);
    let staged = edit::apply(&mut files, edits).unwrap_or_else(|why| panic!("{why}"));
    BoardFile::parse("divider.kicad_pcb", &staged.bytes["divider.kicad_pcb"])
        .unwrap_or_else(|why| panic!("{why}"))
}

/// Whether the net named `name` joins all of its pads in copper.
fn connected(board: &BoardFile, name: &str) -> bool {
    let layout = layout::design(board).unwrap_or_else(|why| panic!("{why}"));
    let (&net, _) = layout
        .design
        .nets
        .iter()
        .find(|(_, n)| n.name == name)
        .unwrap_or_else(|| panic!("no net {name}"));
    routing::connectivity_on(&layout.design, net, &layout.layers)
        .unwrap_or_else(|why| panic!("{why}"))
        .connected()
}

/// The part and pad picked at `at` on `side`, as `REF.PAD`.
fn picked(board: &BoardFile, at: [i64; 2], side: Side) -> Option<String> {
    let layout = layout::design(board).unwrap_or_else(|why| panic!("{why}"));
    let pin: Pin = routing::pick(&layout.design, &View::Board { at, side }, 0)?;
    let seen = routing::cross_select(&layout.design, pin).unwrap_or_else(|why| panic!("{why}"));
    Some(format!("{}.{}", seen.package, seen.footprint_pad))
}

#[test]
fn the_sheet_becomes_a_board_routed_across_layers_and_picked_from_its_underside() {
    let files = sheet_only();
    let sheet = ProjectSheet::read(&files).unwrap_or_else(|why| panic!("{why}"));

    // ---- the plan is read and refused by name -------------------------------------------------
    assert!(BoardPlan::parse("3", "40", "20", "").is_err(), "3 layers");
    assert!(BoardPlan::parse("2", "0", "20", "").is_err(), "no width");
    assert!(BoardPlan::parse("2", "40", "20", "R1").is_err(), "no footprint named");
    let plan = BoardPlan::parse("2 layers", "40", "20", "").expect("a plan");
    assert_eq!(plan.stack, Stack::Two);
    let tiny = BoardPlan::parse("2", "12", "20", "").expect("a plan");
    let err = add_board_from_sheet(&files, &tiny, &mut Identities::seeded("t"))
        .expect_err("three parts do not fit 12 mm");
    assert!(err.starts_with("R1 does not fit the 12 × 20 mm outline"), "{err}");
    let wrong = BoardPlan::parse("2", "40", "20", "R1=Ailuros:J1_Test").expect("a plan");
    let err = add_board_from_sheet(&files, &wrong, &mut Identities::seeded("t"))
        .expect_err("a three-pad footprint for a two-pin symbol");
    assert!(err.starts_with("R1 cannot take Ailuros:J1_Test"), "{err}");

    // ---- added: placements and nets as worked out by hand ------------------------------------
    let new = add_board_from_sheet(&files, &plan, &mut Identities::seeded("board"))
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(new.file, "divider.kicad_pcb");
    assert_eq!(
        new.placed,
        [
            "J1 Ailuros:J1_Test at (5.9, 7.46) mm: 1 VIN, 2 SENSE, 3 RET",
            "R1 Ailuros:R_Test at (12.4, 11.27) mm: 1 VIN, 2 SENSE",
            "R2 Ailuros:R_Test at (18.6, 11.27) mm: 1 SENSE, 2 RET",
        ]
    );
    let mut with_board = files.clone();
    with_board.insert(new.file.clone(), new.text.clone().into_bytes());
    assert!(
        add_board_from_sheet(&with_board, &plan, &mut Identities::seeded("again"))
            .expect_err("added once")
            .contains("already has divider.kicad_pcb")
    );
    let board = BoardFile::parse(&new.file, new.text.as_bytes()).expect("the codec reads it");
    assert_eq!(board.copper_layers(), ["F.Cu", "B.Cu"]);
    for (label, at) in [
        ("J1.2", [mm("5.9"), mm("10")]),
        ("R1.2", [mm("12.4"), mm("8.73")]),
        ("R2.1", [mm("18.6"), mm("11.27")]),
    ] {
        let (placement, pad) = board_pad(&board, label).expect("a pad");
        assert_eq!(placement.pad_at(pad), at, "{label}");
    }
    // A pad answers to its own sheet pin, through the placement's path.
    let (r2, _) = board_pad(&board, "R2.1").expect("a pad");
    assert_eq!(
        board.cross_probe(PadRef {
            footprint: r2.uuid.clone(),
            pad: "1".to_owned(),
        }),
        Some(sheet.terminal("R2.1").expect("R2.1").clone())
    );
    assert!(!connected(&board, "SENSE"), "nothing is routed yet");

    // ---- SENSE across both layers ------------------------------------------------------------
    let route = |net: &str, from: &str, to: &str, layers: (&str, &str), via: Option<[i64; 2]>| {
        RouteRequest {
            net: net.to_owned(),
            from: from.to_owned(),
            to: to.to_owned(),
            layers: (layers.0.to_owned(), layers.1.to_owned()),
            via,
            width: mm("0.25"),
        }
    };
    let mut ids = Identities::seeded("route");
    let err = route_net(
        &board,
        &new.file,
        &route("VIN", "J1.1", "R1.2", ("F.Cu", "F.Cu"), None),
        &mut ids,
    )
    .expect_err("R1.2 is on SENSE");
    assert_eq!(err, "R1.2 is on SENSE, not on VIN");
    let err = route_net(
        &board,
        &new.file,
        &route("SENSE", "J1.2", "R1.2", ("B.Cu", "B.Cu"), None),
        &mut ids,
    )
    .expect_err("R1.2 is a front surface land");
    assert!(err.starts_with("R1.2 has copper on F.Cu only"), "{err}");
    let mut edits = route_net(
        &board,
        &new.file,
        &route("SENSE", "J1.2", "R1.2", ("B.Cu", "F.Cu"), Some([mm("9"), mm("10")])),
        &mut ids,
    )
    .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(edits.len(), 3, "a track, a via and a track");
    assert!(matches!(
        &edits[1].change,
        Change::AddVia { layers, .. } if layers.0 == "F.Cu" && layers.1 == "B.Cu"
    ));
    edits.extend(
        route_net(
            &board,
            &new.file,
            &route("SENSE", "R1.2", "R2.1", ("F.Cu", "F.Cu"), None),
            &mut ids,
        )
        .unwrap_or_else(|why| panic!("{why}")),
    );
    let routed = applied(&board, &edits);
    assert!(connected(&routed, "SENSE"), "J1.2, R1.2 and R2.1 joined in copper");
    assert!(!connected(&routed, "VIN"), "VIN is still to be laid");

    // ---- R2 flipped: its surface lands are on the back, R2.2 mirrored -------------------------
    assert_eq!(
        picked(&routed, [mm("18.6"), mm("11.27")], Side::Top).as_deref(),
        Some("R2.1")
    );
    let (r2, _) = board_pad(&routed, "R2.1").expect("a pad");
    let flipped = applied(
        &routed,
        &[Edit {
            file: new.file.clone(),
            target: Target::Placement {
                uuid: r2.uuid.clone(),
            },
            change: Change::flip(r2.at, r2.rotation_mdeg, Side::Bottom),
        }],
    );
    assert_eq!(picked(&flipped, [mm("18.6"), mm("11.27")], Side::Top), None);
    assert_eq!(
        picked(&flipped, [mm("18.6"), mm("11.27")], Side::Bottom).as_deref(),
        Some("R2.1")
    );
    assert_eq!(
        picked(&flipped, [mm("18.6"), mm("13.81")], Side::Bottom).as_deref(),
        Some("R2.2"),
        "y mirrored about the anchor"
    );
    assert_eq!(picked(&flipped, [mm("18.6"), mm("8.73")], Side::Bottom), None);
    assert!(
        !connected(&flipped, "SENSE"),
        "the front track no longer meets R2.1 on the back"
    );
    let err = route_net(
        &flipped,
        &new.file,
        &route("RET", "J1.3", "R2.2", ("F.Cu", "F.Cu"), None),
        &mut ids,
    )
    .expect_err("R2.2 is on the back now");
    assert!(
        err.starts_with("R2.2 has copper on B.Cu only")
            && err.ends_with("its part is flipped to the back"),
        "{err}"
    );
    // The flipped pad still answers to its own sheet pin.
    let (r2, _) = board_pad(&flipped, "R2.2").expect("a pad");
    assert_eq!(
        flipped.cross_probe(PadRef {
            footprint: r2.uuid.clone(),
            pad: "2".to_owned(),
        }),
        Some(sheet.terminal("R2.2").expect("R2.2").clone())
    );
}

#[test]
fn a_four_layer_board_shows_its_cross_section() {
    let section = Stack::Four.section();
    assert_eq!(
        section.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        ["F.Cu", "prepreg", "In1.Cu", "core", "In2.Cu", "prepreg", "B.Cu"]
    );
    assert_eq!(section.iter().map(|(_, t)| t).sum::<i64>(), mm("1.6"));
    assert_eq!(Stack::Two.section().iter().map(|(_, t)| t).sum::<i64>(), mm("1.6"));
    let new = add_board_from_sheet(
        &sheet_only(),
        &BoardPlan::parse("4", "40", "20", "").expect("a plan"),
        &mut Identities::seeded("four"),
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let board = BoardFile::parse(&new.file, new.text.as_bytes()).expect("the codec reads it");
    assert_eq!(board.copper_layers(), ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]);
    // A through-hole land reaches the inner layers; a surface land does not.
    let (_, j1) = board_pad(&board, "J1.2").expect("a pad");
    assert_eq!(j1.copper_layers(&board.copper_layers()).len(), 4);
    let (_, r1) = board_pad(&board, "R1.2").expect("a pad");
    assert_eq!(r1.copper_layers(&board.copper_layers()), ["F.Cu"]);
}
