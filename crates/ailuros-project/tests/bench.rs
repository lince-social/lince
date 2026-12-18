//! The Workbench and 10-schematics bench cases: the contact table's groups and proposed sheet,
//! `bench_wrong_row` and `bench_portability`, on the Record's own contact fixture, and
//! Potentiometer.lingua's `shaft_binding` on the synthetic 270° knob.

use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_project::RevisionId;
use lince_ailuros_project::bench::Compiled;
use lince_network_solver::{ElementId, Model, Node};
use lince_ailuros_project::bench::{
    Contacts, Instrument, JumperDoc, LayoutDoc, Loading, MismatchKind, Selected, SheetEdit,
    PROPOSED_ROW_NM, Surface, SymbolChoice, Virtual, Which, compile, groups, import_preview,
    parse_quantity, propose_sheet, spice_passive_quantity, to_kicad,
};
use lince_ailuros_project::objects::Quantity;

/// The Commodity fixture, quoted from 10-schematics: A through E in each numbered row form a
/// strip, rows are isolated, two jumpers join strips and J1 is a three-contact header.
const CONTACTS: &str = "part,pin,socket\n\
J1,1,A1\n\
J1,2,A2\n\
J1,3,A3\n\
R1,1,B1\n\
R1,2,B6\n\
R2,1,D2\n\
R2,2,D7\n\
W1,1,C2\n\
W1,2,C6\n\
W2,1,C3\n\
W2,2,C7\n";

/// 2.54 mm, the fixture's pitch.
const PITCH_NM: i64 = 2_540_000;

/// The sheet the Record authors the divider on.
const SHEET: &str = "electronics/divider.kicad_sch";

fn fixture() -> (LayoutDoc, Contacts) {
    let mut layout = LayoutDoc::strips("commodity-protoboard", 7, "ABCDE", PITCH_NM)
        .expect("the strip pattern is well formed");
    layout
        .define_jumper(
            1,
            JumperDoc {
                part: "W1".to_string(),
                bends: Vec::new(),
                rgb: [220, 20, 20],
            },
        )
        .expect("W1 is declared once");
    layout
        .define_jumper(
            2,
            JumperDoc {
                part: "W2".to_string(),
                bends: vec![[4 * PITCH_NM, 4 * PITCH_NM]],
                rgb: [20, 20, 220],
            },
        )
        .expect("W2 is declared once");
    let contacts = Contacts::read(CONTACTS.as_bytes()).expect("the fixture CSV is well formed");
    (layout, contacts)
}

fn set(labels: &[&str]) -> BTreeSet<String> {
    labels.iter().map(|l| (*l).to_string()).collect()
}

/// The three nets of 10-schematics, derived from the contact table alone: VIN is J1.1 and R1.1,
/// SENSE is J1.2, R1.2 and R2.1, RET is J1.3 and R2.2. The jumper ends are excluded.
#[test]
fn contact_table_groups_and_proposal() {
    let (layout, contacts) = fixture();
    assert_eq!(contacts.len(), 11, "seven terminals and two jumpers");

    let found = groups(&layout, &contacts);
    assert_eq!(
        found,
        vec![
            set(&["J1.1", "R1.1"]),
            set(&["J1.2", "R1.2", "R2.1"]),
            set(&["J1.3", "R2.2"]),
        ],
        "the three connected groups, independent of how the wires look"
    );

    // Seven component terminals across the three groups; no W1 or W2 among them.
    let terminals: BTreeSet<&String> = found.iter().flatten().collect();
    assert_eq!(terminals.len(), 7);
    assert!(
        terminals.iter().all(|t| !t.starts_with('W')),
        "a jumper is a conductor, not a terminal of the circuit"
    );

    // The sheet can be proposed from the board, and nothing is written until it is accepted.
    let proposal = propose_sheet(&layout, &contacts);
    assert_eq!(proposal.groups, found);
    assert!(proposal.open.is_empty(), "every lead is on a strip");
    assert_eq!(
        proposal.symbols.keys().map(String::as_str).collect::<Vec<_>>(),
        vec!["J1", "R1", "R2"],
        "three symbols are staged, the two jumpers are not"
    );

    // Acceptance produces the typed intermediate, and the bridge to the KiCad writer converts
    // exactly the constructs the codec can write.
    let staged = proposal.accept("electronics/divider.kicad_sch");
    assert!(!staged.is_empty(), "acceptance stages the sheet writes");
    assert!(
        staged.iter().all(|e| e.file() == "electronics/divider.kicad_sch"),
        "every edit names the sheet it addresses"
    );

    let mut identities =
        lince_ecad::kicad::Identities::seeded("contact_table_groups_and_proposal");

    // A wire and a junction convert, each taking a fresh UUID from the codec's one generator.
    let wires: Vec<&SheetEdit> = staged
        .iter()
        .filter(|e| matches!(e, SheetEdit::Wire { .. }))
        .collect();
    assert!(!wires.is_empty(), "the proposal draws wires");
    let mut uuids = BTreeSet::new();
    for wire in &wires {
        let edit = wire
            .to_kicad(&mut identities)
            .expect("a wire is a construct the codec writes");
        assert_eq!(edit.file, "electronics/divider.kicad_sch");
        assert_eq!(edit.target, lince_ecad::kicad::edit::Target::Root);
        let lince_ecad::kicad::edit::Change::AddWire { uuid, .. } = &edit.change else {
            panic!("a wire converts to AddWire");
        };
        assert!(uuids.insert(uuid.clone()), "every fresh object gets its own UUID");
    }

    // A symbol no library symbol was chosen for is refused naming the part and the resolver that
    // has to supply the choice. The codec writes new symbols; what is absent is the choice.
    let place = staged
        .iter()
        .find(|e| matches!(e, SheetEdit::PlaceSymbol { .. }))
        .expect("the proposal stages symbols");
    match place.to_kicad(&mut identities) {
        Err(lince_ailuros_project::Error::Unsupported { what, reason }) => {
            assert!(what.contains("J1"), "the part is named: {what}");
            assert!(reason.contains("resolver"), "the resolver is named: {reason}");
            assert!(
                !reason.contains("has no operation"),
                "the codec writes it; the choice is what is missing: {reason}"
            );
        }
        other => panic!("expected the missing choice to be explained, found {other:?}"),
    }

    // Bound to an existing instance it converts to a move, and a rotation that is not a quarter
    // turn is refused by name rather than rounded.
    let bound = SheetEdit::PlaceSymbol {
        file: "electronics/divider.kicad_sch".to_string(),
        part: "R1".to_string(),
        symbol: Some("9a510d2b-744a-40a6-aaeb-000000000002".to_string()),
        choice: None,
        at: [38_100_000, 50_800_000],
        rotation_mdeg: 90_000,
    };
    let edit = bound.to_kicad(&mut identities).expect("a move is writable");
    assert_eq!(
        edit.change,
        lince_ecad::kicad::edit::Change::MovePlacement {
            to: [38_100_000, 50_800_000],
            rotation_mdeg: 90_000,
        }
    );
    let skewed = SheetEdit::PlaceSymbol {
        file: "electronics/divider.kicad_sch".to_string(),
        part: "R1".to_string(),
        symbol: Some("9a510d2b-744a-40a6-aaeb-000000000002".to_string()),
        choice: None,
        at: [38_100_000, 50_800_000],
        rotation_mdeg: 45_000,
    };
    match skewed.to_kicad(&mut identities) {
        Err(lince_ailuros_project::Error::Refused(text)) => {
            assert!(text.contains("quarter turn"), "refused by name: {text}");
            assert!(text.contains("not rounded"), "and not rounded: {text}");
        }
        other => panic!("expected a refusal, found {other:?}"),
    }

    // A board file cannot be addressed from here, so no change of side can be implied.
    let misdirected = SheetEdit::Junction {
        file: "electronics/divider.kicad_pcb".to_string(),
        at: [0, 0],
    };
    match misdirected.to_kicad(&mut identities) {
        Err(lince_ailuros_project::Error::Unsupported { reason, .. }) => {
            assert!(reason.contains("side"), "the side rule is the reason: {reason}");
        }
        other => panic!("expected the file to be refused, found {other:?}"),
    }

    // All or nothing: one unwritable edit returns no edits at all.
    assert!(
        to_kicad(&staged, &mut identities).is_err(),
        "a proposal that is partly writable is never half written"
    );
    let writable: Vec<SheetEdit> = staged
        .iter()
        .filter(|e| matches!(e, SheetEdit::Wire { .. } | SheetEdit::Junction { .. }))
        .cloned()
        .collect();
    assert_eq!(
        to_kicad(&writable, &mut identities)
            .expect("wires and junctions convert")
            .len(),
        writable.len()
    );
}

/// The part reference a terminal label names, "J1.2" -> "J1". The proposal lays a part out in one
/// column, so this is what says which column a wire end sits on.
fn part_of(label: &str) -> &str {
    label.split_once('.').map_or(label, |(part, _)| part)
}

/// The resolver's answer for the three staged parts of the fixture: which library symbol each is
/// placed from. A contact table cannot say this, so the test states it exactly as a session's
/// library resolver would.
fn chosen() -> [(&'static str, SymbolChoice); 3] {
    [
        (
            "J1",
            SymbolChoice {
                lib_id: "Ailuros:Conn_01x03".to_string(),
                value: "Conn_01x03".to_string(),
                unit: 1,
            },
        ),
        (
            "R1",
            SymbolChoice {
                lib_id: "Ailuros:R_Test".to_string(),
                value: "1 kΩ".to_string(),
                unit: 1,
            },
        ),
        (
            "R2",
            SymbolChoice {
                lib_id: "Ailuros:R_Test".to_string(),
                value: "1 kΩ".to_string(),
                unit: 1,
            },
        ),
    ]
}

/// The fixture's proposal with every binding a resolver supplies: a library symbol per part and
/// the three net names 10-schematics authors.
fn resolved_proposal() -> lince_ailuros_project::bench::Proposal {
    let (layout, contacts) = fixture();
    let mut proposal = propose_sheet(&layout, &contacts);
    assert!(
        proposal.symbols_library.is_empty(),
        "the board answers no library symbol; the resolver does"
    );
    for (part, choice) in chosen() {
        proposal.symbols_library.insert(part.to_string(), choice);
    }
    for (index, name) in [(0usize, "VIN"), (1, "SENSE"), (2, "RET")] {
        proposal.names.insert(index, name.to_string());
    }
    proposal
}

/// `10-schematics` authors the divider **from a blank sheet**: with a library symbol chosen for
/// each part, an accepted proposal writes the three symbols, the wires, their junctions and the
/// three global labels, and every new object takes its own identity from the codec's generator.
#[test]
fn accepted_proposal_writes_symbols_wires_and_labels() {
    use lince_ecad::kicad::edit::{Change, Target};

    let proposal = resolved_proposal();
    // What the acceptance is derived from, kept so the drawn connectivity can be compared with it.
    let partition = proposal.groups.clone();
    let columns = proposal.symbols.clone();
    let edits = proposal.accept(SHEET);
    let mut identities = lince_ecad::kicad::Identities::seeded("divider-from-blank");
    let written =
        to_kicad(&edits, &mut identities).expect("every edit of this proposal is written");

    let mut symbols: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut wires: Vec<([i64; 2], [i64; 2])> = Vec::new();
    let mut junctions: Vec<[i64; 2]> = Vec::new();
    let mut minted: BTreeSet<String> = BTreeSet::new();
    for edit in &written {
        assert_eq!(edit.file, SHEET, "every edit names the sheet it addresses");
        let uuid = edit
            .change
            .mints()
            .expect("authoring a blank sheet adds objects, and each is a fresh identity");
        assert!(
            minted.insert(uuid.to_string()),
            "every fresh object gets its own UUID"
        );
        match &edit.change {
            Change::AddSymbol {
                lib_id,
                reference,
                value,
                unit,
                rotation_mdeg,
                ..
            } => {
                assert_eq!(edit.target, Target::Root, "an addition addresses the file");
                assert_eq!(*unit, 1, "the resolver's unit, not a guessed one");
                assert_eq!(*rotation_mdeg, 0, "an unturned initial layout");
                assert!(!lib_id.is_empty() && !value.is_empty());
                symbols.push(reference.clone());
            }
            Change::AddWire { from, to, .. } => wires.push((*from, *to)),
            Change::AddJunction { at, .. } => junctions.push(*at),
            Change::AddLabel {
                kind,
                text,
                rotation_mdeg,
                ..
            } => {
                assert_eq!(*kind, lince_ecad::kicad::sheet::LabelKind::Global);
                assert_eq!(*rotation_mdeg, 0);
                labels.push(text.clone());
            }
            other => panic!("a blank sheet is authored by additions only, found {other:?}"),
        }
    }

    assert_eq!(
        symbols,
        vec!["J1", "R1", "R2"],
        "three symbols, each placed under the part reference the contact table uses"
    );
    assert_eq!(
        wires.len(),
        4,
        "a group of n terminals is one run of n - 1 wires: 1 + 2 + 1 across the three groups"
    );

    // One dot, and it sits where the three SENSE conductors meet: the two wire ends of the run
    // and R1's own pin, at R1's column on the SENSE row. The groups of two terminals get none —
    // a dot there would mark a plain end-to-end join as a three-way node.
    let sense_row = 2 * PROPOSED_ROW_NM;
    let sense_middle = columns["R1"][0];
    assert_eq!(
        junctions,
        vec![[sense_middle, sense_row]],
        "a dot marks a node where three or more conductors meet, and nothing else"
    );
    let meeting = wires
        .iter()
        .filter(|(from, to)| from[1] == sense_row && to[1] == sense_row)
        .filter(|(from, to)| from[0] == sense_middle || to[0] == sense_middle)
        .count();
    assert_eq!(
        meeting, 2,
        "two wire ends meet R1 on the SENSE row, which with its pin is the third conductor"
    );

    // Dropping the redundant dots changes no connectivity. The partition is the board's, each
    // named net still holds exactly the terminals it held, and each group is still drawn as one
    // run reaching every column its parts occupy.
    let (layout, contacts) = fixture();
    assert_eq!(
        partition,
        groups(&layout, &contacts),
        "the proposal carries the board's partition, before and after"
    );
    assert_eq!(partition[0], set(&["J1.1", "R1.1"]), "VIN");
    assert_eq!(partition[1], set(&["J1.2", "R1.2", "R2.1"]), "SENSE");
    assert_eq!(partition[2], set(&["J1.3", "R2.2"]), "RET");
    for (index, group) in partition.iter().enumerate() {
        let row = (index as i64 + 1) * PROPOSED_ROW_NM;
        let expected: BTreeSet<i64> = group.iter().map(|t| columns[part_of(t)][0]).collect();
        let run: Vec<&([i64; 2], [i64; 2])> = wires
            .iter()
            .filter(|(from, to)| from[1] == row && to[1] == row)
            .collect();
        let reached: BTreeSet<i64> = run.iter().flat_map(|(from, to)| [from[0], to[0]]).collect();
        assert_eq!(
            reached, expected,
            "the run reaches every column this group's parts occupy"
        );
        assert_eq!(
            run.len(),
            expected.len() - 1,
            "n columns joined by n - 1 wires is one net, with or without a dot at its ends"
        );
    }
    assert_eq!(
        labels,
        vec!["VIN", "SENSE", "RET"],
        "the exact net names: a global label joins every other one spelling the same thing"
    );
    assert_eq!(
        minted.len(),
        written.len(),
        "every written edit mints exactly one identity, and no two share it"
    );
}

/// A part the resolver has not answered for is refused naming the part and the resolver. The
/// codec writes new symbols, so the refusal never claims otherwise.
#[test]
fn a_part_with_no_library_symbol_names_the_resolver() {
    let unchosen = SheetEdit::PlaceSymbol {
        file: SHEET.to_string(),
        part: "R1".to_string(),
        symbol: None,
        choice: None,
        at: [0, 0],
        rotation_mdeg: 0,
    };
    let mut identities = lince_ecad::kicad::Identities::seeded("unchosen");
    match unchosen.to_kicad(&mut identities) {
        Err(lince_ailuros_project::Error::Unsupported { what, reason }) => {
            assert!(what.contains("R1"), "the part is named: {what}");
            assert!(reason.contains("R1"), "and named in the reason: {reason}");
            assert!(reason.contains("resolver"), "the resolver is named: {reason}");
            assert!(
                !reason.contains("has no operation") && !reason.contains("cannot"),
                "the codec writes a new symbol; the choice is what is missing: {reason}"
            );
        }
        other => panic!("expected the missing choice to be explained, found {other:?}"),
    }
}

/// A binding that already exists is still what it always was: a placement moves and a label is
/// renamed, keeping the terminals' identities.
#[test]
fn a_bound_symbol_moves_and_a_bound_label_is_renamed() {
    use lince_ecad::kicad::edit::{Change, Target};

    let mut identities = lince_ecad::kicad::Identities::seeded("bound");
    let (_, choice) = chosen()[1].clone();
    // A choice beside an existing instance does not re-place it: moving a part never re-chooses
    // its library symbol.
    let moved = SheetEdit::PlaceSymbol {
        file: SHEET.to_string(),
        part: "R1".to_string(),
        symbol: Some("9a510d2b-744a-40a6-aaeb-000000000002".to_string()),
        choice: Some(choice),
        at: [38_100_000, 50_800_000],
        rotation_mdeg: 90_000,
    };
    let edit = moved.to_kicad(&mut identities).expect("a move is written");
    assert_eq!(
        edit.target,
        Target::Symbol {
            uuid: "9a510d2b-744a-40a6-aaeb-000000000002".to_string()
        }
    );
    assert_eq!(
        edit.change,
        Change::MovePlacement {
            to: [38_100_000, 50_800_000],
            rotation_mdeg: 90_000,
        }
    );

    let renamed = SheetEdit::GlobalLabel {
        file: SHEET.to_string(),
        name: "SENSE".to_string(),
        label: Some("9a510d2b-744a-40a6-aaeb-000000000007".to_string()),
        at: [0, 10_000_000],
        rotation_mdeg: 0,
    };
    let edit = renamed.to_kicad(&mut identities).expect("a rename is written");
    assert_eq!(
        edit.target,
        Target::Label {
            uuid: "9a510d2b-744a-40a6-aaeb-000000000007".to_string()
        }
    );
    assert_eq!(
        edit.change,
        Change::RenameLabel {
            text: "SENSE".to_string()
        }
    );
}

/// A label faces the wire it sits on, and an angle the sheet format cannot carry is refused by
/// name rather than rounded to one it can.
#[test]
fn a_label_turns_only_by_quarters() {
    use lince_ecad::kicad::edit::Change;

    let mut identities = lince_ecad::kicad::Identities::seeded("turned-label");
    let turned = SheetEdit::GlobalLabel {
        file: SHEET.to_string(),
        name: "RET".to_string(),
        label: None,
        at: [0, 20_000_000],
        rotation_mdeg: 90_000,
    };
    let edit = turned.to_kicad(&mut identities).expect("a quarter turn is written");
    let Change::AddLabel {
        text,
        rotation_mdeg,
        ..
    } = &edit.change
    else {
        panic!("an unbound label converts to AddLabel");
    };
    assert_eq!(text, "RET", "the exact name, which is what joins it");
    assert_eq!(*rotation_mdeg, 90_000, "it faces the wire it sits on");

    let skewed = SheetEdit::GlobalLabel {
        file: SHEET.to_string(),
        name: "RET".to_string(),
        label: None,
        at: [0, 20_000_000],
        rotation_mdeg: 45_000,
    };
    match skewed.to_kicad(&mut identities) {
        Err(lince_ailuros_project::Error::Refused(text)) => {
            assert!(text.contains("RET"), "the label is named: {text}");
            assert!(text.contains("quarter turn"), "refused by name: {text}");
            assert!(text.contains("not rounded"), "and not rounded: {text}");
        }
        other => panic!("expected a refusal, found {other:?}"),
    }
}

/// `Workbench.lingua` requires undoing an acceptance as one edit. The acceptance answers the
/// batch that removes exactly the objects it minted, in the reverse order they were written.
#[test]
fn an_acceptance_is_undone_as_one_batch() {
    use lince_ecad::kicad::edit::{Change, Target};

    let mut identities = lince_ecad::kicad::Identities::seeded("undoable-acceptance");
    let (written, undo) = resolved_proposal()
        .accept_undoable(SHEET, &mut identities)
        .expect("every edit of this proposal is written");
    assert_eq!(
        undo.len(),
        written.len(),
        "every addition of this acceptance has a reverse"
    );

    // An AddSymbol inverts to a RemoveSymbol of the identity it minted, and so does every other
    // addition.
    for edit in &written {
        let uuid = edit.change.mints().expect("an addition mints an identity");
        let found = undo.iter().any(|back| match back {
            SheetEdit::RemoveSymbol { uuid: id, .. }
            | SheetEdit::RemoveLabel { uuid: id, .. }
            | SheetEdit::RemoveWire { uuid: id, .. }
            | SheetEdit::RemoveJunction { uuid: id, .. } => id == uuid,
            _ => false,
        });
        assert!(found, "{uuid} is minted and not removed by the undo batch");
    }
    let added_symbols: Vec<&str> = written
        .iter()
        .filter_map(|e| match &e.change {
            Change::AddSymbol { uuid, .. } => Some(uuid.as_str()),
            _ => None,
        })
        .collect();
    for uuid in &added_symbols {
        assert!(
            undo.iter()
                .any(|back| matches!(back, SheetEdit::RemoveSymbol { uuid: id, .. } if id == uuid)),
            "the placement {uuid} is undone by removing that instance"
        );
    }
    assert_eq!(added_symbols.len(), 3);

    // The last object written is the first one removed.
    let last = written
        .last()
        .and_then(|e| e.change.mints())
        .expect("the acceptance wrote something");
    assert!(
        matches!(&undo[0], SheetEdit::RemoveLabel { uuid, .. } if uuid == last),
        "the undo batch runs in reverse"
    );

    // The batch itself is written, removes only, and mints nothing of its own.
    let mut back = lince_ecad::kicad::Identities::seeded("undoable-acceptance-undo");
    let reversed =
        to_kicad(&undo, &mut back).expect("every removal is a construct the codec writes");
    for edit in &reversed {
        assert!(
            matches!(
                edit.change,
                Change::RemoveSymbol
                    | Change::RemoveLabel
                    | Change::RemoveWire
                    | Change::RemoveJunction
            ),
            "undoing an acceptance removes what it added: {:?}",
            edit.change
        );
        assert!(edit.change.mints().is_none(), "undoing mints no identity");
        assert_ne!(edit.target, Target::Root, "a removal names the object it removes");
    }

    // A move and a rename are not inverted here: the position, rotation and text the object had
    // are the sheet's, and the proposal never read them.
    let moved = SheetEdit::PlaceSymbol {
        file: SHEET.to_string(),
        part: "R1".to_string(),
        symbol: Some("9a510d2b-744a-40a6-aaeb-000000000002".to_string()),
        choice: None,
        at: [0, 0],
        rotation_mdeg: 0,
    };
    let edit = moved.to_kicad(&mut identities).expect("a move is written");
    assert!(
        moved.inverse(&edit).is_none(),
        "a move back needs the position the instance left, which the proposal does not carry"
    );
}

/// A partly wired prototype with an isolated pin is savable and the open connection stays
/// unresolved: removing W1 strands R1.2.
#[test]
fn removing_w1_isolates_r1_2() {
    let (mut layout, mut contacts) = fixture();
    layout.jumpers.remove(&1);
    contacts.vacate("W1", "1").expect("W1 is placed");
    contacts.vacate("W1", "2").expect("W1 is placed");

    let found = groups(&layout, &contacts);
    assert_eq!(
        found,
        vec![
            set(&["J1.1", "R1.1"]),
            set(&["J1.2", "R2.1"]),
            set(&["J1.3", "R2.2"]),
            set(&["R1.2"]),
        ],
        "R1.2 is alone on row 6"
    );

    let proposal = propose_sheet(&layout, &contacts);
    assert!(
        proposal.groups.contains(&set(&["R1.2"])),
        "the open connection is shown and left unresolved"
    );
}

/// `bench_wrong_row`: move W1 from C6 to E3. SENSE joins RET, R1.2 is stranded on the prototype
/// only, J1.2 and J1.3 sit on the same conductor so their ideal potential difference is zero, the
/// unedited sheet still gives 2.500 V, and undo restores the independent partitions.
#[test]
fn bench_wrong_row() {
    let (layout, mut contacts) = fixture();
    let drawn = vec![
        set(&["J1.1", "R1.1"]),
        set(&["J1.2", "R1.2", "R2.1"]),
        set(&["J1.3", "R2.2"]),
    ];

    let was = contacts.reconnect("W1", "2", "E3").expect("E3 is free");
    assert_eq!(was, "C6", "W1's second end left C6");

    let wired = groups(&layout, &contacts);
    assert_eq!(
        wired,
        vec![
            set(&["J1.1", "R1.1"]),
            set(&["J1.2", "J1.3", "R2.1", "R2.2"]),
            set(&["R1.2"]),
        ],
        "SENSE is joined to RET and R1.2 is stranded"
    );

    // Both ends of the discrepancy are named, and the mismatch shows even though the numbers
    // are still computable.
    let build = Virtual {
        verified_by_continuity: false,
    };
    let mismatches = build.mismatch(&wired, &drawn);
    assert!(
        mismatches.iter().any(|m| m.terminals.contains(&"J1.2".to_string())
            && m.terminals.contains(&"J1.3".to_string())),
        "the short names both of its endpoints"
    );
    assert!(
        mismatches
            .iter()
            .any(|m| m.terminals == vec!["J1.2".to_string(), "R1.2".to_string(), "R2.1".to_string()]),
        "the intended SENSE net is now open across two conductors"
    );
    assert!(
        mismatches.iter().all(|m| !m.verified_by_continuity),
        "a virtual layout is marked apart from a build verified by continuity"
    );

    // J1.2 and J1.3 touch the same conductor, so they share a node: their ideal potential
    // difference is zero whatever the solver says.
    let values: BTreeMap<String, Quantity> = ["R1", "R2"]
        .into_iter()
        .map(|part| {
            (
                part.to_string(),
                parse_quantity("1 kΩ").expect("1 kΩ parses"),
            )
        })
        .collect();
    let as_wired = compile(
        Which::AsWired,
        &layout,
        &contacts,
        &lince_ailuros_project::bench::Partitions {
            revision: RevisionId("bench-1".to_string()),
            groups: drawn.clone(),
        },
        None,
        &values,
        Some("J1.3"),
        Selected {
            which: Which::AsWired,
            revision: RevisionId("bench-2".to_string()),
            probe_loading: None,
            assumptions: vec!["ideal wires".to_string()],
        },
    )
    .expect("the wired graph compiles, mistakes included");
    assert_eq!(
        as_wired.node_of("J1.2"),
        as_wired.node_of("J1.3"),
        "the same conductor is the same node, so the difference is exactly zero"
    );
    assert!(
        as_wired.selected.line().contains("As wired"),
        "the trace is labelled with the selected source"
    );
    assert!(
        as_wired.selected.line().contains("ideal probe"),
        "the trace is labelled with the probe loading"
    );
    assert!(
        as_wired.selected.line().contains("ideal wires"),
        "the trace is labelled with its assumptions"
    );

    // The unedited sheet still gives 2.500 V: As drawn uses the sheet's own partitions, and the
    // bench run never substitutes them for its own.
    let as_drawn = compile(
        Which::AsDrawn,
        &layout,
        &contacts,
        &lince_ailuros_project::bench::Partitions {
            revision: RevisionId("bench-1".to_string()),
            groups: drawn.clone(),
        },
        None,
        &values,
        Some("J1.3"),
        Selected {
            which: Which::AsDrawn,
            revision: RevisionId("bench-1".to_string()),
            probe_loading: None,
            assumptions: Vec::new(),
        },
    )
    .expect("the drawn graph compiles");
    assert_eq!(as_drawn.groups, drawn, "the sheet is unedited");
    assert_ne!(
        as_drawn.node_of("J1.2"),
        as_drawn.node_of("J1.3"),
        "on the sheet SENSE and RET are still separate, so the divider still reads 2.500 V"
    );
    assert_ne!(
        as_wired.groups, as_drawn.groups,
        "the failed bench run is never made to look successful by using the intended netlist"
    );

    // As routed needs an extraction model; without one the operation is unavailable.
    let routed = compile(
        Which::AsRouted,
        &layout,
        &contacts,
        &lince_ailuros_project::bench::Partitions {
            revision: RevisionId("bench-1".to_string()),
            groups: drawn.clone(),
        },
        None,
        &values,
        Some("J1.3"),
        Selected {
            which: Which::AsRouted,
            revision: RevisionId("card-2".to_string()),
            probe_loading: None,
            assumptions: Vec::new(),
        },
    );
    assert!(
        matches!(
            routed,
            Err(lince_ailuros_project::Error::Unavailable { .. })
        ),
        "As routed is unavailable rather than approximated"
    );

    // Undo restores the independent partitions.
    contacts.reconnect("W1", "2", &was).expect("C6 is free again");
    assert_eq!(groups(&layout, &contacts), drawn, "undo restores the three nets");
}

/// A loaded meter changes the circuit once, however many displays show it, and a vanished
/// terminal marks its probe unbound.
#[test]
fn loaded_meter_changes_the_circuit_once() {
    let (layout, contacts) = fixture();
    let drawn = vec![
        set(&["J1.1", "R1.1"]),
        set(&["J1.2", "R1.2", "R2.1"]),
        set(&["J1.3", "R2.2"]),
    ];
    let values: BTreeMap<String, Quantity> = ["R1", "R2"]
        .into_iter()
        .map(|p| (p.to_string(), parse_quantity("1 kΩ").expect("parses")))
        .collect();
    let mut compiled = compile(
        Which::AsWired,
        &layout,
        &contacts,
        &lince_ailuros_project::bench::Partitions {
            revision: RevisionId("bench-1".to_string()),
            groups: drawn,
        },
        None,
        &values,
        Some("J1.3"),
        Selected {
            which: Which::AsWired,
            revision: RevisionId("bench-1".to_string()),
            probe_loading: Some(1000.0),
            assumptions: Vec::new(),
        },
    )
    .expect("the wired graph compiles");
    let before = compiled.elements.len();

    let meter = Instrument::Meter {
        plus: "J1.2".to_string(),
        minus: "J1.3".to_string(),
        loading: Loading::Input { ohms: 1000.0 },
    };
    assert!(
        compiled.attach(&meter).expect("both contacts exist").is_some(),
        "a 1 kΩ meter is an element of the circuit"
    );
    assert_eq!(compiled.elements.len(), before + 1);
    assert!(
        compiled.attach(&meter).is_err(),
        "a second display of the same meter adds no second load"
    );
    assert_eq!(compiled.elements.len(), before + 1);

    let ideal = Instrument::Meter {
        plus: "J1.2".to_string(),
        minus: "J1.3".to_string(),
        loading: Loading::Ideal,
    };
    assert!(
        ideal.loads().is_none(),
        "an ideal meter adds nothing to the topology"
    );

    // Closing the display keeps the connections and the load until it is disconnected.
    let retained = meter.retained_when_closed();
    assert_eq!(retained.connections, vec!["J1.2", "J1.3"]);
    assert!(retained.load.is_some());

    // A vanished terminal leaves the probe unbound rather than silently dropped.
    let present: BTreeSet<String> = set(&["J1.2"]);
    let unbound = meter.unbound(&present);
    assert_eq!(unbound.len(), 1);
    assert_eq!(unbound[0].terminal, "J1.3");
}

/// `bench_portability`: the layout and contact table round-trip through bytes, and a split rail,
/// a wire crossing and a misplaced lead all survive.
#[test]
fn bench_portability() {
    let (mut layout, contacts) = fixture();

    // A split rail: two halves of a printed supply rail that do not touch. The colour says
    // nothing; the conductive group does.
    layout
        .define_hole("plus-upper", "rail.plus.upper", [-2 * PITCH_NM, 0], Surface::Breadboard)
        .expect("the hole is new");
    layout
        .define_hole("plus-lower", "rail.plus.lower", [-2 * PITCH_NM, 6 * PITCH_NM], Surface::Breadboard)
        .expect("the hole is new");
    assert_ne!(
        layout.holes["plus-upper"].group, layout.holes["plus-lower"].group,
        "one printed rail, two conductors: the break is in the layout, not in the colour"
    );

    // A wire crossing: W2's bend passes over another strip and touches nothing.
    assert_eq!(
        layout.jumpers[&2].bends.len(),
        1,
        "a bend is stored in the layout by jumper ID"
    );

    let bytes = layout.write().expect("the layout serializes");
    let reopened = LayoutDoc::read(&bytes).expect("the layout reopens");
    assert_eq!(reopened, layout, "the layout round-trips byte for byte");
    assert_eq!(
        reopened.write().expect("serializes again"),
        bytes,
        "a no-op save is byte identical"
    );

    let csv = contacts.write(&|_| "J1".to_string());
    assert_eq!(
        csv, CONTACTS.as_bytes(),
        "an unresolved table writes back exactly what was imported"
    );
    let reread = Contacts::read(&csv).expect("the table reopens");
    assert_eq!(reread, contacts);

    // A misplaced lead survives the round trip: R1.2 on the wrong row is still on the wrong row.
    let mut misplaced = contacts.clone();
    misplaced.reconnect("R1", "2", "B5").expect("B5 is free");
    let bytes = misplaced.write(&|_| "R1".to_string());
    let back = Contacts::read(&bytes).expect("the misplaced table reopens");
    assert_eq!(
        back.socket_of("R1", "2"),
        Some("B5"),
        "the misplaced lead is recovered, not corrected"
    );
    assert!(
        groups(&layout, &back).contains(&set(&["R1.2"])),
        "and it is still visibly stranded"
    );

    // Ambiguity is refused rather than resolved.
    assert!(
        Contacts::read(b"part,pin,socket\nJ1,1,A1\nR1,1,A1\n").is_err(),
        "two leads cannot share one socket"
    );
    assert!(
        Contacts::read(b"part,pin,socket\nJ1,1,A1\nJ1,1,A2\n").is_err(),
        "one lead cannot occupy two sockets"
    );
    assert!(
        Contacts::read(b"reference,pin,socket\nJ1,1,A1\n").is_err(),
        "the header is exact"
    );
}

/// The two value dialects: `1 MΩ` is one megohm in the Lince field, `1M` is one milliohm in the
/// passive SPICE reader, and the import preview shows both.
#[test]
fn both_quantity_parsers() {
    let lince = parse_quantity("1 MΩ").expect("1 MΩ parses");
    assert_eq!(lince.value, 1e6, "M is the SI mega prefix");
    assert_eq!(lince.unit, "Ω");
    assert_eq!(parse_quantity("1MΩ").expect("no space needed").value, 1e6);
    assert_eq!(parse_quantity("1 kΩ").expect("kilo").value, 1e3);
    assert_eq!(parse_quantity("1 mΩ").expect("milli").value, 1e-3);
    assert_eq!(parse_quantity("10 µF").expect("micro").value, 1e-5);
    assert_eq!(parse_quantity("2.5 V").expect("volts").value, 2.5);
    assert!(
        parse_quantity("1 M").is_err(),
        "a typed value needs an explicit unit"
    );

    let spice = spice_passive_quantity("1M").expect("1M parses");
    assert_eq!(spice.value, 1e-3, "SPICE spells mega Meg, so M is milli");
    assert_eq!(
        spice_passive_quantity("1Meg").expect("1Meg parses").value,
        1e6
    );
    assert_eq!(spice_passive_quantity("1k").expect("1k parses").value, 1e3);
    assert_eq!(
        spice_passive_quantity("1MEG").expect("case-insensitive").value,
        1e6
    );

    // Nine orders of magnitude apart on the same three characters, so the preview shows both.
    let preview = import_preview("1M", "Ω");
    assert_eq!(preview.len(), 2, "both interpretations are shown");
    assert_eq!(preview[0].value, 1e6);
    assert_eq!(preview[1].value, 1e-3);
    assert_eq!(preview[0].value / preview[1].value, 1e9);
}

// --- shaft_binding ------------------------------------------------------------------------------

/// The Record's `experiments/models/linear-track.json`, quoted from Potentiometer.lingua.
const LINEAR_TRACK: &str = r#"{
  "schema": "ailuros.behavior/1",
  "id": "linear-track",
  "revision": "1",
  "interface": "track/1",
  "evaluator": "lince-network-solver/0.1.0",
  "ports": ["VIN", "SENSE", "RET"],
  "parameters": {
    "track": {"unit": "ohm", "min": 100, "max": 1000000}
  },
  "controls": {
    "position": {"unit": "1", "min": 0.01, "max": 0.99, "initial": 0.5}
  },
  "elements": [
    {"id": "upper", "kind": "resistor", "pins": ["VIN", "SENSE"],
     "ohms": ["mul", "track", ["sub", 1, "position"]]},
    {"id": "lower", "kind": "resistor", "pins": ["SENSE", "RET"],
     "ohms": ["mul", "track", "position"]}
  ],
  "analyses": ["dc", "transient"],
  "limits": {"taper": "linear", "wiper": "ideal", "temperature": "unmodeled"},
  "provenance": {"origin": "synthetic Ailuros test", "validation": "analytic only"}
}"#;

/// The synthetic knob of `shaft_binding`: 270° of travel between the two mechanical stops.
const TRAVEL_DEG: f64 = 270.0;
/// The nominal track of the Record's table.
const TRACK_OHMS: f64 = 10_000.0;
/// The meter the Record's loaded column uses.
const METER_OHMS: f64 = 10_000.0;

/// The knob's three contacts on a protoboard: J1 is the header, RU the track above the wiper and
/// RL the track below it. Row 1 is VIN, row 2 is SENSE and row 3 is RET.
const KNOB_CONTACTS: &str = "part,pin,socket\n\
J1,1,A1\n\
J1,2,A2\n\
J1,3,A3\n\
RU,1,B1\n\
RU,2,B2\n\
RL,1,C2\n\
RL,2,C3\n";

/// The fraction one shaft angle commands: 0° at RET is a fraction of 0 and 270° at VIN is 1.
///
/// The mapping is mechanical. It is not clamped to the electrical model's admitted interval and
/// it is not inverted by a reversed mate; both of those are separate, explicit decisions.
fn fraction_at(degrees: f64) -> f64 {
    degrees / TRAVEL_DEG
}

/// The knob's board and contact table, before any mate is reversed.
fn knob_fixture() -> (LayoutDoc, Contacts) {
    let layout = LayoutDoc::strips("knob-protoboard", 7, "ABCDE", PITCH_NM)
        .expect("the strip pattern is well formed");
    let contacts = Contacts::read(KNOB_CONTACTS.as_bytes()).expect("the knob table is well formed");
    (layout, contacts)
}

/// The three intended nets of the knob: VIN, SENSE and RET.
fn knob_drawn() -> Vec<BTreeSet<String>> {
    vec![
        set(&["J1.1", "RU.1"]),
        set(&["J1.2", "RL.1", "RU.2"]),
        set(&["J1.3", "RL.2"]),
    ]
}

/// One revision of the knob's inputs: the track from the sheet's value field and the position
/// from a timed control event, which is what an explicit shaft binding supplies.
fn bound_shaft(
    definition: &lince_mixed_signal::behavior::Definition,
    position: f64,
) -> lince_mixed_signal::behavior::Inputs {
    use lince_mixed_signal::behavior::{Analysis, Inputs, Origin, Supplied};
    Inputs::new(definition, 1, Analysis::Dc)
        .with("track", Supplied::number(TRACK_OHMS, Origin::Component))
        .with("position", Supplied::number(position, Origin::Stimulus))
}

/// The resistance one lowered model element carries.
fn ohms_of(models: &BTreeMap<String, Model>, id: &str) -> f64 {
    match models.get(id) {
        Some(Model::Resistor { ohms }) => *ohms,
        other => panic!("{id} lowered to {other:?} rather than a resistor"),
    }
}

/// Compile the knob at the given two resistances and attach the ideal 5 V supply, optionally with
/// the loaded meter. Answers the compiled bench, the supply's element id and the SENSE node.
fn knob_circuit(
    layout: &LayoutDoc,
    contacts: &Contacts,
    upper_ohms: f64,
    lower_ohms: f64,
    meter: Option<f64>,
) -> (Compiled, ElementId, Node) {
    let values: BTreeMap<String, Quantity> = BTreeMap::from([
        ("RU".to_string(), Quantity::new(upper_ohms, "Ω")),
        ("RL".to_string(), Quantity::new(lower_ohms, "Ω")),
    ]);
    let mut compiled = compile(
        Which::AsWired,
        layout,
        contacts,
        &lince_ailuros_project::bench::Partitions {
            revision: RevisionId("knob-1".to_string()),
            groups: knob_drawn(),
        },
        None,
        &values,
        Some("J1.3"),
        Selected {
            which: Which::AsWired,
            revision: RevisionId("knob-1".to_string()),
            probe_loading: meter,
            assumptions: vec!["ideal wiper".to_string()],
        },
    )
    .expect("the knob's wired graph compiles");

    // J1 is a three-contact header, not a two-terminal passive: it is reported rather than
    // guessed at, and it contributes no element.
    assert_eq!(
        compiled.unresolved.len(),
        1,
        "only the connector is unmodelled"
    );
    assert!(
        compiled.unresolved[0].text.starts_with("J1"),
        "and the finding names it: {}",
        compiled.unresolved[0].text
    );

    let supply = compiled
        .attach(&Instrument::Supply {
            plus: "J1.1".to_string(),
            minus: "J1.3".to_string(),
            volts: 5.0,
            series_ohms: 0.0,
            warn_above_a: None,
        })
        .expect("both supply contacts exist")
        .expect("a supply is always an element of the circuit");
    if let Some(ohms) = meter {
        compiled
            .attach(&Instrument::Meter {
                plus: "J1.2".to_string(),
                minus: "J1.3".to_string(),
                loading: Loading::Input { ohms },
            })
            .expect("both meter contacts exist")
            .expect("a loaded meter is an element of the circuit");
    }
    let sense = compiled.node_of("J1.2").expect("SENSE is a contact");
    (compiled, supply, sense)
}

/// `shaft_binding`: a synthetic knob with 270° of travel, mapped 0 at RET and 1 at VIN, tested at
/// 67.5°, 135° and 202.5° against the Record's table; a reversed mate that is shown rather than
/// silently inverted; mechanical stops that stay reachable while the electrical model refuses the
/// endpoints; and a cosmetic knob body that changes nothing until a shaft binding exists.
#[test]
fn shaft_binding() {
    let definition =
        lince_mixed_signal::behavior::parse(LINEAR_TRACK.as_bytes()).expect("the Record's model");
    let (layout, contacts) = knob_fixture();
    assert_eq!(
        groups(&layout, &contacts),
        knob_drawn(),
        "as wired agrees with as drawn before anything is reversed"
    );

    // "Map 0° at RET to a fraction of 0 and 270° at VIN to 1." Both ends of the travel are
    // exactly representable, so the mapping is asserted exactly.
    assert_eq!(fraction_at(0.0), 0.0, "0° at RET is a fraction of 0");
    assert_eq!(fraction_at(TRAVEL_DEG), 1.0, "270° at VIN is a fraction of 1");

    // "Test 67.5°, 135° and 202.5° against the table."
    //
    // | Position | Ideal voltage | Loaded voltage | Loaded supply current |
    // | 25 %     | 1.250000 V    | 1.052632 V     | 0.526316 mA           |
    // | 50 %     | 2.500000 V    | 2.000000 V     | 0.600000 mA           |
    // | 75 %     | 3.750000 V    | 3.157895 V     | 0.736842 mA           |
    let table = [
        (67.5, 0.25, 7_500.0, 2_500.0, 1.250_000, 1.052_632, 0.000_526_316),
        (135.0, 0.50, 5_000.0, 5_000.0, 2.500_000, 2.000_000, 0.000_600_000),
        (202.5, 0.75, 2_500.0, 7_500.0, 3.750_000, 3.157_895, 0.000_736_842),
    ];
    for (degrees, fraction, upper, lower, ideal, loaded, amps) in table {
        assert_eq!(
            fraction_at(degrees),
            fraction,
            "{degrees}° of 270° is a fraction of {fraction}"
        );

        // One accepted control time, two resistances, from one input revision.
        let models = definition
            .evaluate(&bound_shaft(&definition, fraction_at(degrees)))
            .unwrap_or_else(|e| panic!("the knob evaluates at {degrees}°: {e:?}"));
        assert!(
            (ohms_of(&models, "upper") - upper).abs() < 1e-9,
            "{degrees}°: {upper} Ω above the wiper, found {} Ω",
            ohms_of(&models, "upper")
        );
        assert!(
            (ohms_of(&models, "lower") - lower).abs() < 1e-9,
            "{degrees}°: {lower} Ω below the wiper, found {} Ω",
            ohms_of(&models, "lower")
        );
        assert!(
            (ohms_of(&models, "upper") + ohms_of(&models, "lower") - TRACK_OHMS).abs() < 1e-9,
            "{degrees}°: the sum stays 10 kΩ"
        );

        // An ideal probe: 1 mV of the Record's own figure.
        let (ideal_bench, _, sense) = knob_circuit(&layout, &contacts, upper, lower, None);
        let solved = lince_network_solver::groups(91, 1, &ideal_bench.elements, &[0])
            .expect("the ideal knob is one group with one reference")
            .remove(0);
        let volts = solved.volts(sense).expect("SENSE is a solved node");
        assert!(
            (volts - ideal).abs() <= 1e-3,
            "{degrees}° with an ideal probe reads {ideal:.6} V, found {volts} V"
        );

        // The 10 kΩ meter is one element of the circuit, and its own presence pulls the reading
        // down: 1 mV on the voltage and 1 µA on the delivered current.
        let (loaded_bench, supply, sense) =
            knob_circuit(&layout, &contacts, upper, lower, Some(METER_OHMS));
        let solved = lince_network_solver::groups(91, 1, &loaded_bench.elements, &[0])
            .expect("the loaded knob is one group")
            .remove(0);
        let volts = solved.volts(sense).expect("SENSE is a solved node");
        assert!(
            (volts - loaded).abs() <= 1e-3,
            "{degrees}° with the 10 kΩ meter reads {loaded:.6} V, found {volts} V"
        );
        // A solver report defined into the source's positive terminal is reversed.
        let delivered = -solved.amps(supply).expect("the supply is a branch element");
        assert!(
            (delivered - amps).abs() <= 1e-6,
            "{degrees}° delivers {:.6} mA, found {:.6} mA",
            amps * 1000.0,
            delivered * 1000.0
        );
    }

    // "Reverse the mating orientation and require an explicit review of the direction."
    //
    // Reversing the mate swaps which end of the track sits on VIN. The mapping is NOT inverted to
    // compensate: 67.5° is still a fraction of 0.25, the reading moves from 1.250000 V to
    // 3.750000 V, and the disagreement with the sheet is shown at both ends of every net it
    // touches, which is the review the direction requires.
    let (layout, mut reversed) = knob_fixture();
    assert_eq!(
        reversed.vacate("RU", "1").expect("RU.1 is placed"),
        "B1",
        "RU.1 left the VIN strip"
    );
    reversed
        .reconnect("RL", "2", "B1")
        .expect("B1 is free, so the low end can take the VIN strip");
    reversed
        .occupy("RU", "1", "C3")
        .expect("C3 is free, so the high end takes the RET strip");

    let wired = groups(&layout, &reversed);
    assert_eq!(
        wired,
        vec![
            set(&["J1.1", "RL.2"]),
            set(&["J1.2", "RL.1", "RU.2"]),
            set(&["J1.3", "RU.1"]),
        ],
        "the track's two ends have changed places"
    );
    let build = Virtual {
        verified_by_continuity: false,
    };
    let mismatches = build.mismatch(&wired, &knob_drawn());
    assert_eq!(
        mismatches.len(),
        4,
        "two conductors carry terminals of two intended nets, and two intended nets are open"
    );
    assert_eq!(
        mismatches
            .iter()
            .filter(|m| m.kind == MismatchKind::Short)
            .count(),
        2,
        "the reversal is reported, never absorbed"
    );
    assert_eq!(
        mismatches
            .iter()
            .filter(|m| m.kind == MismatchKind::Open)
            .count(),
        2
    );
    assert!(
        mismatches.iter().all(|m| m.terminals.len() >= 2),
        "every finding names both of its endpoints: {:?}",
        mismatches
            .iter()
            .find(|m| m.terminals.len() < 2)
            .map(|m| m.terminals.clone())
    );
    assert_eq!(
        fraction_at(67.5),
        0.25,
        "and the angle still means what it meant: a reversed mate is not silently inverted"
    );
    let (bench, _, sense) = knob_circuit(&layout, &reversed, 7_500.0, 2_500.0, None);
    let solved = lince_network_solver::groups(91, 1, &bench.elements, &[0])
        .expect("the reversed knob still compiles and solves")
        .remove(0);
    let volts = solved.volts(sense).expect("SENSE is a solved node");
    assert!(
        (volts - 3.750_000).abs() <= 1e-3,
        "67.5° reversed reads 3.750000 V where the table says 1.250000 V, found {volts} V"
    );

    // "The mechanical stops are reachable even when the ideal electrical model cannot solve the
    // endpoints. Show that missing coverage."
    //
    // Both stops are reachable: the mapping is defined at 0° and at 270°. The electrical model's
    // admitted interval is 0.01..=0.99, so each endpoint is refused by name, carrying the request
    // itself — 0 % was not quietly made 1 %.
    assert_eq!(
        definition.controls["position"],
        lince_mixed_signal::behavior::ControlSpec::Numeric {
            unit: "1".to_string(),
            min: 0.01,
            max: 0.99,
            initial: 0.5,
        },
        "the admitted interval is the Record's own, and it excludes ideal zero resistance"
    );
    for stop in [0.0, TRAVEL_DEG] {
        let fraction = fraction_at(stop);
        assert!(
            (0.0..=1.0).contains(&fraction),
            "{stop}° is a reachable mechanical stop at a fraction of {fraction}"
        );
        let refusal = definition
            .evaluate(&bound_shaft(&definition, fraction))
            .expect_err("the ideal electrical model cannot solve an endpoint");
        match refusal {
            lince_mixed_signal::behavior::Error::OutOfRange {
                input,
                value,
                min,
                max,
            } => {
                assert_eq!(input, "position", "the refusal names the control");
                assert_eq!(value, fraction, "and carries the request, unclamped");
                assert_eq!(min, 0.01, "with the interval it is outside");
                assert_eq!(max, 0.99);
            }
            other => panic!("expected an explicit endpoint refusal, found {other:?}"),
        }
    }

    // "Rotate the cosmetic knob body alone and verify no electrical change until an explicit
    // shaft binding exists."
    //
    // With no binding the body angle is not an input of this model at all: supplying one is
    // refused by name rather than quietly accepted, and the electrical state stays at the
    // control's declared initial value.
    use lince_mixed_signal::behavior::{Analysis, Inputs, Origin, Supplied};
    let unbound = Inputs::new(&definition, 1, Analysis::Dc)
        .with("track", Supplied::number(TRACK_OHMS, Origin::Component));
    let resting = definition
        .evaluate(&unbound)
        .expect("the control falls back to its initial value");
    assert!(
        (ohms_of(&resting, "upper") - 5_000.0).abs() < 1e-9,
        "the declared initial 0.5 leaves 5 kΩ above the wiper"
    );
    assert!(
        (ohms_of(&resting, "lower") - 5_000.0).abs() < 1e-9,
        "and 5 kΩ below it"
    );

    let cosmetic = unbound
        .clone()
        .with("body_angle", Supplied::number(202.5, Origin::Stimulus));
    match definition.evaluate(&cosmetic) {
        Err(lince_mixed_signal::behavior::Error::UnknownInput(name)) => assert_eq!(
            name, "body_angle",
            "turning the body reaches no declared input"
        ),
        other => panic!("expected an unknown input, found {other:?}"),
    }
    assert_eq!(
        definition
            .evaluate(&unbound)
            .expect("the model still resolves"),
        resting,
        "the electrical state is untouched: nothing changed until a shaft binding exists"
    );

    // With the binding in place the same angle does change both resistances, together.
    let turned = definition
        .evaluate(&bound_shaft(&definition, fraction_at(202.5)))
        .expect("an explicit shaft binding supplies the control");
    assert_ne!(
        turned, resting,
        "the explicit binding is what makes a turn electrical"
    );
    assert!(
        (ohms_of(&turned, "upper") - 2_500.0).abs() < 1e-9
            && (ohms_of(&turned, "lower") - 7_500.0).abs() < 1e-9,
        "and both resistances moved in one accepted revision"
    );
}
