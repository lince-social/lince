//! Ailuros 09: "Map logical functions, symbol pins, package contacts, board pads and simulation
//! terminals explicitly. Extend the current one-to-one mapping for split symbols, repeated
//! grounds, exposed thermal pads, configurable pins and intentionally unused contacts."
//!
//! `U_Test` is drawn in **New component** the way the hand-written `U_Test` of `ailuros_pads.rs`
//! is built: a signal unit (IN, OUT) and a ground unit, GND landing on pads 3 and 5 and on the
//! exposed pad, pad 4 left open by design, IN configurable as SDA, and a behavior model with one
//! port per function. Every expectation below is worked out by hand from that description: the
//! terminal lines, the manifest the reader is handed, the pins KiCad's file carries, the sheet
//! the preview reads back, and the nets a board from the sheet gives each pad. KiCad's own netlist
//! of the same sheet is `kicad::a_split_symbol_with_stacked_pads_partitions_as_kicad_derives`.
#[path = "support/board.rs"]
mod support;

use lince_ecad::Role;
use lince_ecad::kicad::Identities;
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::component::{
    ComponentDraft, LibraryFiles, MODEL_DIGEST_PROPERTY, MODEL_PINS_PROPERTY, ModelLink,
    UNUSED_PROPERTY, local_part,
    local_terminal, symbol_terminals,
};
use lince_ecad::kicad::edit::{self, Change, Edit, Target};
use lince_ecad::kicad::sexpr::{Source, write};
use lince_ecad::kicad::sheet;
use lince_ecad::kicad::symbol::{ElectricalType, SymbolLibrary, definition_node};
use std::collections::BTreeMap;

fn ok<T>(result: Result<T, String>) -> T {
    result.unwrap_or_else(|why| panic!("{why}"))
}

/// `U_Test` drawn, mapped and linked to its model, every step as a builder presses it.
fn drawn_u() -> ComponentDraft {
    let mut u = ok(ComponentDraft::new("U_Test", "U"));
    ok(u.draw_body("5.08", "7.62"));
    ok(u.add_pin("1", "IN", "input", "left"));
    ok(u.add_pin("2", "OUT", "output", "right"));
    ok(u.add_pin("3", "GND", "power_in", "left"));
    // GND leaves the signal unit for a unit of its own, first place on the left there.
    assert_eq!(
        u.set_unit("3", "2"),
        Ok("pin 3 is now drawn in unit 2, place 1 of its left side".to_owned())
    );
    for (number, x, y, w, h) in [
        ("1", "-1.5", "-1", "0.6", "0.4"),
        ("2", "-1.5", "1", "0.6", "0.4"),
        ("3", "1.5", "1", "0.6", "0.4"),
        ("4", "1.5", "0", "0.6", "0.4"),
        ("5", "1.5", "-1", "0.6", "0.4"),
        ("EP", "0", "0", "1.6", "2"),
    ] {
        ok(u.add_pad(number, "smd", "rect", x, y, w, h, ""));
    }
    ok(u.measure_outline("4", "3", "0", "0"));
    // The repeated ground and the exposed pad join GND; joining onto a stacked pin finds GND.
    assert_eq!(
        u.join("5", "3"),
        Ok("pad 5 now lands on GND with pin 3: a hidden pin 5 is stacked under it, so pads 3, 5 \
            are one terminal"
            .to_owned())
    );
    assert_eq!(
        u.join("EP", "5"),
        Ok("pad EP now lands on GND with pin 3: a hidden pin EP is stacked under it, so pads 3, \
            5, EP are one terminal"
            .to_owned())
    );
    assert_eq!(
        u.mark_unused("4", true),
        Ok("pad 4 is left unconnected by design".to_owned())
    );
    assert_eq!(
        u.add_alternate("1", "SDA", "bidirectional"),
        Ok("pin 1 IN may also be configured as SDA (bidirectional)".to_owned())
    );
    let ports = ok(u.variant_ports("1=A,2=Y,3=G"));
    u.link_model(Some(ModelLink {
        file: "experiments/u-test.json".to_owned(),
        revision: "1".to_owned(),
        digest: U_TEST_DIGEST.to_owned(),
        ports,
    }));
    u
}

/// The pin a link carries for `experiments/u-test.json`: what the property holds, verbatim.
const U_TEST_DIGEST: &str = "5f0e0b3a9c4d2e1f00112233445566778899aabbccddeeff0011223344556677";

const LINES: [&str; 4] = [
    "IN input, unit 1: pin 1 → pad 1 · also SDA bidirectional · model port A",
    "OUT output, unit 1: pin 2 → pad 2 · model port Y",
    "GND power_in, unit 2: pins 3+5+EP (5+EP stacked) → pads 3+5+EP · model port G",
    "unused: pad 4 left open by design",
];

/// The explicit map: four functions over five pins and six contacts, each line as worked out
/// above, and the manifest the library reader is handed holds exactly those associations.
#[test]
fn functions_pins_pads_units_alternates_and_model_ports_are_one_explicit_map() {
    let u = drawn_u();
    let lines: Vec<String> = u.terminals().iter().map(|t| t.line()).collect();
    assert_eq!(lines, LINES);
    assert_eq!(u.findings(), Vec::<String>::new());
    assert_eq!(
        u.terminal("EP").map(|t| t.function),
        Some("GND".to_owned()),
        "a stacked pad selects its function"
    );
    assert_eq!(u.terminal("4").map(|t| t.unused), Some(true));
    assert_eq!(u.terminal("9"), None);

    let manifest = u.manifest();
    let stated: Vec<_> = manifest
        .mappings
        .iter()
        .map(|m| {
            (
                m.terminal,
                m.pins.join("+"),
                m.pads.join("+"),
                m.role.clone(),
                m.unit,
                m.model_pin.clone(),
                m.unused,
                m.required,
            )
        })
        .collect();
    let some = |s: &str| Some(s.to_owned());
    assert_eq!(
        stated,
        [
            (1, "1".into(), "1".into(), Role::Input, Some(1), some("A"), false, true),
            (2, "2".into(), "2".into(), Role::Output, Some(1), some("Y"), false, true),
            (3, "3+5+EP".into(), "3+5+EP".into(), Role::Supply, Some(2), some("G"), false, true),
            (4, String::new(), "4".into(), Role::Passive, None, None, true, false),
        ]
    );
}

/// Each refusal names its object and leaves the draft as it was.
#[test]
fn a_stacked_pin_an_unused_pad_and_a_unit_gap_are_refused_by_name() {
    let mut u = drawn_u();
    let before = u.clone();
    let refused = [
        u.variant_ports("1=A,2=Y,5=G").map(|_| String::new()),
        u.add_alternate("EP", "X", "input"),
        u.join("4", "3"),
        u.mark_unused("3", true),
        u.set_unit("1", "0"),
        u.map("2", "4"),
    ];
    let expected = [
        "terminal map names pin 5, which is stacked under pin 3 and shares its port; name pin 3",
        "pin EP is stacked under pin 3; give the alternate to pin 3",
        "pad 4 is marked unused; clear that before landing a function on it",
        "pin 3 GND lands on pad 3; remove or remap it before leaving the pad open",
        "unit \"0\" is not a whole number from 1 to 16",
        "pad 4 is marked unused; clear that before landing a pin on it",
    ];
    for (got, want) in refused.into_iter().zip(expected) {
        assert_eq!(got, Err(want.to_owned()));
    }
    assert_eq!(u, before, "a refusal changes nothing");

    // KiCad numbers units without gaps: GND moved to unit 3 leaves unit 2 empty.
    ok(u.set_unit("3", "3"));
    assert!(
        u.findings().contains(
            &"unit 2 draws no pin while unit 3 does: KiCad numbers units without gaps, so move a \
              pin into unit 2 with Set unit"
                .to_owned()
        ),
        "{:?}",
        u.findings()
    );
    // Removing GND takes the pins stacked under it; pads 3, 5 and EP then wait for a pin.
    let mut v = drawn_u();
    ok(v.remove_pin("3"));
    assert_eq!(v.pins.len(), 2);
    assert_eq!(v.terminal_map().open_pads, ["3", "5", "EP"]);
}

/// The blank project's KiCad files, as **New project** seeds them, opened by name.
fn blank_project() -> BTreeMap<String, Source> {
    let mut ids = Identities::seeded("terminal-map");
    ok(sheet::blank_files("divider", &mut ids))
        .into_iter()
        .map(|(name, bytes)| {
            let source = ok(Source::parse(&name, &bytes));
            (name, source)
        })
        .collect()
}

fn bytes(project: &BTreeMap<String, Source>) -> BTreeMap<String, Vec<u8>> {
    project
        .iter()
        .map(|(name, source)| (name.clone(), source.bytes().to_vec()))
        .collect()
}

/// Accepted into a blank project, the map lives in KiCad's two files alone, and `local_part`
/// reads every function, pin, pad, unit, alternate and port back from them.
#[test]
fn the_map_is_written_as_kicad_reads_it_and_read_back_from_the_library_alone() {
    let u = drawn_u();
    let mut project = blank_project();
    let files = ok(LibraryFiles::resolve(
        Some(project["sym-lib-table"].bytes()),
        Some(project["fp-lib-table"].bytes()),
    ));
    let edits = ok(u.edits(&files, &mut Identities::seeded("terminal-map")));
    ok(edit::apply(&mut project, &edits));
    let reopened = bytes(&project);

    // KiCad's file: two unit symbols; pins 5 and EP hidden, passive and on pin 3's point; the
    // alternate on pin 1; the unused pad and the model ports as hidden properties.
    let library = ok(SymbolLibrary::parse(
        "Ailuros.kicad_sym",
        &reopened["Ailuros.kicad_sym"],
    ));
    let symbol = library.symbol("U_Test").expect("U_Test is in the library");
    assert_eq!(symbol.units, ["U_Test_1_1", "U_Test_2_1"]);
    let pin = |n: &str| symbol.pin(n).unwrap_or_else(|| panic!("pin {n}"));
    for stacked in ["5", "EP"] {
        assert!(pin(stacked).hidden, "pin {stacked} is hidden");
        assert_eq!(pin(stacked).electrical, ElectricalType::Passive);
        assert_eq!(pin(stacked).at, pin("3").at, "pin {stacked} sits on pin 3");
        assert_eq!(pin(stacked).unit, 2);
    }
    assert!(!pin("3").hidden);
    assert_eq!(pin("1").unit, 1);
    assert_eq!(
        pin("1").alternates,
        [("SDA".to_owned(), ElectricalType::Bidirectional)]
    );
    assert_eq!(
        symbol.property(UNUSED_PROPERTY).map(|p| p.value.as_str()),
        Some("4")
    );
    assert_eq!(
        symbol.property(MODEL_PINS_PROPERTY).map(|p| p.value.as_str()),
        Some("1=A,2=Y,3=G")
    );
    // The link's digest pins the model file's bytes beside its revision.
    assert_eq!(
        symbol.property(MODEL_DIGEST_PROPERTY).map(|p| p.value.as_str()),
        Some(U_TEST_DIGEST)
    );
    // Read back from the symbol alone, the terminals are the drawn ones.
    assert_eq!(ok(symbol_terminals(symbol, "Ailuros.kicad_sym")), u.terminals());

    // The library reader takes the part from the project's bytes with no manifest beside them.
    let part = ok(local_part(&reopened, "Ailuros:U_Test", "Ailuros:U_Test"));
    assert_eq!(part.terminals.len(), 4, "four functions, not six contacts");
    let ground = &part.terminals[&3];
    assert_eq!(ground.symbol_pins(), ["3", "5", "EP"]);
    assert_eq!(ground.pads(), ["3", "5", "EP"]);
    assert_eq!(ground.unit, Some(2));
    assert_eq!(ground.model_pin.as_deref(), Some("G"));
    assert_eq!(ground.contacts()[2].offset, [0, 0], "the exposed pad keeps its land");
    let open = &part.terminals[&4];
    assert!(open.unused && !open.required && open.symbol_pins().is_empty());
    assert_eq!(open.pads(), ["4"]);
    assert_eq!(part.terminals[&1].unit, Some(1));

    assert_eq!(
        ok(local_terminal(&reopened, "Ailuros:U_Test", "EP")).map(|t| t.line()),
        Some(LINES[2].to_owned())
    );
}

/// The reader takes a further pin as stacked only when it is hidden, passive and on the first
/// pin's point; anywhere else a passive pin under a supply is the role mismatch it always was.
#[test]
fn a_passive_pin_off_the_first_pins_point_is_not_stacked() {
    let footprint = r#"(footprint "S_Test" (version 20260206) (generator "lince") (layer "F.Cu")
  (attr smd)
  (pad "1" smd rect (at 0 0) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "2" smd rect (at 1 0) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste")))"#;
    let symbol = |second: &str| {
        format!(
            r#"(kicad_symbol_lib (version 20260206) (generator "lince")
  (symbol "S_Test"
    (symbol "S_Test_1_1"
      (pin power_in line (at 0 0 0) (length 2.54) (name "GND") (number "1"))
      (pin passive line (at {second} 0) (length 2.54) (hide yes) (name "GND") (number "2")))))"#
        )
    };
    let manifest = lince_ecad::library::Manifest {
        library: "Ailuros".into(),
        revision: "1".into(),
        symbol: "S_Test".into(),
        footprint: "S_Test".into(),
        license: "project".into(),
        mappings: vec![lince_ecad::library::Mapping {
            terminal: 1,
            pins: vec!["1".into(), "2".into()],
            pads: vec!["1".into(), "2".into()],
            role: Role::Supply,
            required: true,
            model_pin: None,
            unused: false,
            unit: None,
        }],
    };
    let stacked = lince_ecad::library::import(&manifest, &symbol("0 0"), footprint);
    assert_eq!(stacked.map(|p| p.terminals[&1].pads().len()), Ok(2));
    let off = lince_ecad::library::import(&manifest, &symbol("2.54 0"), footprint)
        .expect_err("a passive pin elsewhere is not a supply");
    assert!(
        off.contains("symbol pin 2") && off.contains("incompatible pin role"),
        "{off}"
    );
}

/// The root sheet of a blank project with both units of `U_Test` placed as U1. The sheet embeds
/// nothing beforehand: the first placement copies `U_Test` from the project library into
/// `lib_symbols`, and each placement names its footprint as KiCad's placements do. `U_Other`, the
/// same drawing under another name and in no library, is embedded by hand so a second symbol can
/// try the reference U1.
fn sheet_with_u(u: &ComponentDraft) -> BTreeMap<String, Source> {
    let mut project = blank_project();
    let files = ok(LibraryFiles::resolve(
        Some(project["sym-lib-table"].bytes()),
        Some(project["fp-lib-table"].bytes()),
    ));
    ok(edit::apply(
        &mut project,
        &ok(u.edits(&files, &mut Identities::seeded("sheet-with-u"))),
    ));
    let embedded = |name: &str| {
        let mut draft = u.symbol_draft();
        draft.name = name.to_owned();
        write(&definition_node(&draft, None))
    };
    let root = "divider.kicad_sch";
    let text = String::from_utf8(project[root].bytes().to_vec()).expect("UTF-8");
    assert!(text.contains("(lib_symbols)"), "a blank sheet embeds nothing yet");
    let text = text.replace(
        "(lib_symbols)",
        &format!("(lib_symbols\n    {})", embedded("Ailuros:U_Other")),
    );
    project.insert(root.to_owned(), ok(Source::parse(root, text.as_bytes())));
    let mut ids = Identities::seeded("place-u");
    let place = |unit: u8, x: i64, lib_id: &str, uuid: String| Edit {
        file: root.to_owned(),
        target: Target::Root,
        change: Change::AddSymbol {
            lib_id: lib_id.to_owned(),
            reference: "U1".to_owned(),
            value: "U_Test".to_owned(),
            at: [x, 50_800_000],
            rotation_mdeg: 0,
            unit,
            uuid,
        },
    };
    let uuids = [ids.next(), ids.next()];
    let units = [
        place(1, 50_800_000, "Ailuros:U_Test", uuids[0].clone()),
        place(2, 76_200_000, "Ailuros:U_Test", uuids[1].clone()),
    ];
    ok(edit::apply(&mut project, &units));
    // A unit placed twice, or another symbol under U1, is a reused label, not a further unit.
    for (unit, lib_id) in [(2, "Ailuros:U_Test"), (3, "Ailuros:U_Other")] {
        let err = edit::apply(
            &mut project.clone(),
            &[place(unit, 101_600_000, lib_id, ids.next())],
        )
        .expect_err("refused");
        assert!(err.contains("reference designator \"U1\" is already placed"), "{err}");
    }
    // The definition was copied once, and each placement names the footprint it gives.
    let source = &project[root];
    let block = source.child_named(0, "lib_symbols").expect("lib_symbols");
    let defined: Vec<&str> = source
        .children_named(block, "symbol")
        .into_iter()
        .filter_map(|index| source.node(index).and_then(|n| n.text(1)))
        .collect();
    assert_eq!(defined, ["Ailuros:U_Other", "Ailuros:U_Test"]);
    for uuid in &uuids {
        let index = source
            .by_uuid(&["kicad_sch", "symbol"], uuid)
            .expect("the placed unit");
        let node = source.node(index).expect("the placed unit");
        let footprint = node
            .children("property")
            .find(|p| p.text(1) == Some("Footprint"))
            .expect("a Footprint property");
        assert_eq!(footprint.text(2), Some("Ailuros:U_Test"));
        assert!(footprint.child("hide").is_some(), "the Footprint property is hidden");
    }
    project
}

/// The preview reads both units back, the stacked pins on one point and no short among them;
/// on the project's sheet the three ground pins are one net, and a board from that sheet puts
/// pads 3, 5 and EP on it while pads 1, 2 and 4 stay on none.
#[test]
fn a_sheet_joins_the_stacked_pins_and_the_board_gives_their_pads_one_net() {
    let u = drawn_u();
    let preview = ok(u.preview("terminal-map"));
    let placed: Vec<(&str, u32)> = preview
        .pins
        .iter()
        .map(|p| (p.number.as_str(), p.unit))
        .collect();
    assert_eq!(placed, [("1", 1), ("2", 1), ("3", 2), ("5", 2), ("EP", 2)]);
    assert_eq!(preview.body.len(), 2, "one body per unit");
    assert_eq!(preview.shorted, Vec::<Vec<String>>::new(), "stacked pins are no short");
    let anchor = |n: &str| preview.pins.iter().find(|p| p.number == n).map(|p| p.anchor);
    assert_eq!(anchor("5"), anchor("3"));
    assert_eq!(anchor("EP"), anchor("3"));

    let project = sheet_with_u(&u);
    let files = bytes(&project);
    let sheet = ok(ProjectSheet::read(&files));
    let grounds: Vec<Vec<String>> = sheet
        .graph()
        .groups
        .iter()
        .map(|g| g.iter().map(|p| p.number.clone()).collect())
        .collect();
    assert_eq!(grounds, [["3", "5", "EP"]], "the ground pins are one net, the rest dangle");

    // The board as the project's writer makes it: U_Test copied whole, each pad on its pin's net.
    let (_, board) = ok(support::placed(
        &files,
        &["F.Cu", "B.Cu"],
        [20_000_000, 10_000_000],
        &[("U1", [10_000_000, 5_000_000])],
        &mut Identities::seeded("u-board"),
    ));
    let u1 = board
        .placements()
        .iter()
        .find(|p| p.reference() == Some("U1"))
        .expect("U1 is placed once, both units in one footprint");
    assert_eq!(board.placements().len(), 1);
    let net = |pad: &str| u1.nets.get(pad).cloned();
    let ground = net("3").expect("pad 3 has a net");
    assert_eq!((net("5"), net("EP")), (Some(ground.clone()), Some(ground)));
    assert_eq!((net("1"), net("2"), net("4")), (None, None, None));
}
