use lince_ailuros_project::Error;
use lince_ailuros_project::bindings::{Association, Binding, Bindings, Change, Requirement, Side};

const RECORD: &str = r#"{
  "schema": "lince.hardware-bindings/1",
  "occurrence": "head-test",
  "port": "sense",
  "sheet_path": "/9a510d2b-744a-40a6-aaeb-000000000001",
  "symbol_uuid": "9a510d2b-744a-40a6-aaeb-000000000002",
  "pin": "2",
  "board": "divider.kicad_pcb",
  "footprint_uuid": "9a510d2b-744a-40a6-aaeb-000000000100",
  "pad_uuids": ["9a510d2b-744a-40a6-aaeb-000000000111"]
}
"#;

const SYMBOL: &str = "9a510d2b-744a-40a6-aaeb-000000000002";
const REDRAWN_SYMBOL: &str = "9a510d2b-744a-40a6-aaeb-000000000003";

fn record() -> Binding {
    Binding::read(RECORD.as_bytes()).expect("the Record's binding record reads")
}

fn neighbour() -> Binding {
    Binding {
        schema: lince_ailuros_project::bindings::SCHEMA.to_string(),
        occurrence: "neighbour-01".to_string(),
        port: "sense".to_string(),
        sheet_path: Some("/9a510d2b-744a-40a6-aaeb-000000000001".to_string()),
        symbol_uuid: Some("9a510d2b-744a-40a6-aaeb-000000000012".to_string()),
        pin: Some("2".to_string()),
        board: Some("divider.kicad_pcb".to_string()),
        footprint_uuid: Some("9a510d2b-744a-40a6-aaeb-000000000110".to_string()),
        pad_uuids: vec!["9a510d2b-744a-40a6-aaeb-000000000121".to_string()],
    }
}

#[test]
fn a_conflicting_binding_is_refused_and_a_neighbour_keeps_its_ports() {
    let mut set = Bindings::new();
    set.insert(record()).expect("the Record's own binding");
    let mirrored = Binding {
        pad_uuids: vec!["9a510d2b-744a-40a6-aaeb-000000000222".to_string()],
        ..record()
    };
    let refusal = set
        .insert(mirrored)
        .expect_err("a mirrored connector cannot quietly take over the binding");
    match &refusal {
        Error::Refused(text) => {
            assert!(
                text.contains("conflicting binding"),
                "the refusal says what it is: {text}"
            );
            assert!(
                text.contains("head-test.sense"),
                "and names the pair at fault: {text}"
            );
        }
        other => panic!("expected a refused conflicting association, found {other:?}"),
    }
    assert_eq!(
        set.len(),
        1,
        "the accepted binding is left exactly as it was"
    );
    assert_eq!(
        set.get("head-test", "sense"),
        Some(&record()),
        "including its pad"
    );

    let mut assembly = Bindings::new();
    assembly.insert(record()).expect("the head's own port");
    assembly.insert(neighbour()).expect("the neighbour's port");
    let files = assembly.write_dir();
    assert_eq!(
        files.keys().cloned().collect::<Vec<String>>(),
        vec![
            "head-test.sense.json".to_string(),
            "neighbour-01.sense.json".to_string(),
        ],
        "one record per occurrence and port under assembly/bindings/"
    );
    let reopened = Bindings::read_dir(&files).expect("the directory form reopens");
    assert_eq!(reopened, assembly, "the whole set round-trips");
    let kept = reopened
        .get("neighbour-01", "sense")
        .expect("the neighbour is still resolved by its own pair");
    assert_eq!(
        kept,
        &neighbour(),
        "the neighbour's ports are retained exactly"
    );
    assert!(
        kept.has_sheet() && kept.has_layout(),
        "sheet, symbol, pin, board, footprint and pad are all still named"
    );

    let before = kept.write();
    let mut fitted = reopened.clone();
    fitted
        .apply(&Change::Unbind {
            occurrence: "head-test".to_string(),
            port: "sense".to_string(),
            what: Side::Layout,
        })
        .expect("the replaced head releases its pad");
    fitted
        .apply(&Change::Bind {
            occurrence: "head-test".to_string(),
            port: "sense".to_string(),
            to: Association::Layout {
                board: "divider.kicad_pcb".to_string(),
                footprint_uuid: "9a510d2b-744a-40a6-aaeb-000000000200".to_string(),
                pad_uuids: vec!["9a510d2b-744a-40a6-aaeb-000000000211".to_string()],
            },
        })
        .expect("the candidate's pad is bound explicitly");
    let after = fitted
        .get("neighbour-01", "sense")
        .expect("the neighbour is untouched")
        .write();
    assert_eq!(
        after, before,
        "neighbour-01.sense is byte identical after the head is replaced"
    );
    assert_eq!(
        fitted
            .get("head-test", "sense")
            .and_then(|b| b.footprint_uuid.clone())
            .as_deref(),
        Some("9a510d2b-744a-40a6-aaeb-000000000200"),
        "and only the replaced head moved to a new footprint"
    );
}

#[test]
fn a_port_exists_before_a_symbol_socket_or_pad() {
    let mut set = Bindings::new();
    set.apply(&Change::Define {
        occurrence: "head-test".to_string(),
        port: "sense".to_string(),
    })
    .expect("a typed contact can be declared with no symbol, no socket and no pad");

    let bare = set
        .get("head-test", "sense")
        .expect("the port resolves by its own pair");
    assert!(!bare.has_sheet(), "no sheet instance yet");
    assert!(!bare.has_layout(), "and no board yet");
    assert_eq!(
        String::from_utf8(bare.write()).expect("UTF-8"),
        "{\n  \"schema\": \"lince.hardware-bindings/1\",\n  \"occurrence\": \"head-test\",\n  \
         \"port\": \"sense\"\n}\n",
        "the six unestablished identities are absent members, not empty ones"
    );
    for absent in ["board", "footprint_uuid", "pad_uuids", "null", "[]"] {
        assert!(
            !String::from_utf8_lossy(&bare.write()).contains(absent),
            "head-test.sense writes no {absent} before a PCB exists"
        );
    }
    assert_eq!(
        set.unresolved(),
        vec![
            ("head-test.sense".to_string(), "sheet"),
            ("head-test.sense".to_string(), "board"),
        ],
        "both absences are reported with the editor that would supply them, and neither is filled"
    );

    set.apply(&Change::Bind {
        occurrence: "head-test".to_string(),
        port: "sense".to_string(),
        to: Association::Sheet {
            sheet_path: "/9a510d2b-744a-40a6-aaeb-000000000001".to_string(),
            symbol_uuid: SYMBOL.to_string(),
            pin: "2".to_string(),
        },
    })
    .expect("the sheet instance, symbol and pin bind together");
    let drawn = set.get("head-test", "sense").expect("still the same pair");
    assert!(drawn.has_sheet(), "the symbol and pin are named");
    assert!(
        !drawn.has_layout(),
        "and the board, footprint and pad still are not"
    );
    assert_eq!(
        set.unresolved(),
        vec![("head-test.sense".to_string(), "board")],
        "only the board is still outstanding"
    );

    set.apply(&Change::Bind {
        occurrence: "head-test".to_string(),
        port: "sense".to_string(),
        to: Association::Layout {
            board: "divider.kicad_pcb".to_string(),
            footprint_uuid: "9a510d2b-744a-40a6-aaeb-000000000100".to_string(),
            pad_uuids: vec!["9a510d2b-744a-40a6-aaeb-000000000111".to_string()],
        },
    })
    .expect("the board, footprint and pad bind together");
    assert!(set.unresolved().is_empty(), "nothing is outstanding now");
    assert_eq!(
        String::from_utf8(
            set.get("head-test", "sense")
                .expect("the pair still resolves")
                .write()
        )
        .expect("UTF-8"),
        RECORD,
        "and the result is the Record's own record, byte for byte"
    );

    let half = Binding {
        board: Some("divider.kicad_pcb".to_string()),
        ..Binding::new("head-test", "other")
    };
    match half.validate() {
        Err(Error::Refused(text)) => assert!(
            text.contains("board, footprint_uuid and pad_uuids together"),
            "the refusal names the three fields: {text}"
        ),
        other => panic!("expected a refused half-named layout, found {other:?}"),
    }
}

#[test]
fn renaming_j1_preserves_the_binding_and_a_redrawn_symbol_does_not_inherit_it() {
    let mut set = Bindings::read_one(RECORD.as_bytes()).expect("the single-contact form reads");
    assert_eq!(set.len(), 1, "assembly/bindings.json holds exactly one record");
    let before = set.clone();

    let kept = set.rename_reference("J1", "J5");
    assert_eq!(
        kept,
        vec!["head-test.sense".to_string()],
        "the renamed designator's binding is named as kept"
    );
    assert_eq!(
        set.get("head-test", "sense"),
        before.get("head-test", "sense"),
        "and the record itself did not change: identity is the symbol UUID"
    );
    assert_eq!(
        set.renames(),
        &[("J1".to_string(), "J5".to_string())],
        "the rename is logged so the bench contact table can regenerate its labels"
    );
    assert!(
        set.rename_reference("J5", "J5").is_empty(),
        "an unchanged name renames nothing"
    );

    assert_eq!(
        set.recreated(SYMBOL),
        Requirement::Resolved {
            occurrence: "head-test".to_string(),
            port: "sense".to_string(),
        },
        "the symbol the binding names is still the symbol the binding names"
    );

    match set.recreated(REDRAWN_SYMBOL) {
        Requirement::ExplicitRebinding {
            symbol_uuid,
            reason,
        } => {
            assert_eq!(symbol_uuid, REDRAWN_SYMBOL, "the fresh UUID is named");
            assert!(
                reason.contains("must be bound again"),
                "and the reason says what is required: {reason}"
            );
        }
        other => panic!("expected explicit rebinding, found {other:?}"),
    }

    let mut several = set.clone();
    several.insert(neighbour()).expect("a second contact");
    match several.write_one() {
        Err(Error::Refused(text)) => assert!(
            text.contains("assembly/bindings/"),
            "the refusal names the directory form: {text}"
        ),
        other => panic!("expected a refusal naming the directory form, found {other:?}"),
    }
    assert_eq!(
        String::from_utf8(set.write_one().expect("one record writes")).expect("UTF-8"),
        RECORD,
        "and one record still writes the Record's bytes exactly"
    );
}
