//! Stage 02's `replacement_preview`, on the Record's own numbers.
//!
//! One head against two hosts; a synthetic rail limited to 2.00 A; 0.80 A and 0.90 A together
//! allowed; a third 0.40 A load reported as a 0.10 A deficit; the same rail *unverified* once the
//! third rating is removed. Then the terminal identity itself: a port exists before a symbol,
//! socket or pad, a reference rename preserves the binding, and a symbol deleted and drawn again
//! with the old label requires explicit rebinding.
//!
//! Every number and every phrase quoted in a comment comes from
//! `institute/trails/ailuros/02-interfaces.lingua`.

use std::collections::BTreeMap;

use lince_ailuros_project::bindings::{
    Association, Binding, Bindings, Budgets, Change, Rail, Ratings, Replacement, Requirement, Side,
    try_replacement,
};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef, Quantity};
use lince_ailuros_project::{Error, ProjectId};

/// The version 1 binding record of 02, quoted byte for byte, down to the two-space indent, the
/// one-line array and the trailing newline.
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

/// The symbol UUID the Record's record names. Identity is this, never the label J1.
const SYMBOL: &str = "9a510d2b-744a-40a6-aaeb-000000000002";
/// A symbol deleted and drawn again carries a fresh UUID, whatever label is typed on it.
const REDRAWN_SYMBOL: &str = "9a510d2b-744a-40a6-aaeb-000000000003";

fn project() -> ProjectId {
    ProjectId("Head".to_string())
}

/// One endpoint of a mismatch: the host slot's shared rail.
fn port_ref(occurrence: &str, port: &str) -> ObjectRef {
    ObjectRef::new(
        project(),
        Vec::new(),
        Discipline::Assembly,
        ObjectKey::Port {
            occurrence: occurrence.to_string(),
            port: port.to_string(),
        },
    )
    .expect("a port reference names a non-empty occurrence and port")
}

/// The other endpoint: the candidate part, as the distinct physical unit it is.
fn unit_ref(serial: &str) -> ObjectRef {
    ObjectRef::new(
        project(),
        Vec::new(),
        Discipline::Assembly,
        ObjectKey::Unit {
            serial: serial.to_string(),
        },
    )
    .expect("a unit reference names a non-empty serial")
}

/// A host slot whose one synthetic `V5` rail can supply `amps`.
fn host(slot: &str, amps: f64) -> Budgets {
    Budgets {
        at: port_ref(slot, "v5"),
        rails: BTreeMap::from([("V5".to_string(), Rail { amps })]),
    }
}

/// A candidate's declared draws, by `<rail>.<function>`. `None` is an absent rating.
fn candidate(serial: &str, draws: &[(&str, Option<f64>)]) -> Ratings {
    Ratings {
        at: unit_ref(serial),
        draws: draws
            .iter()
            .map(|(key, draw)| ((*key).to_string(), *draw))
            .collect(),
    }
}

/// The Record's own record, parsed.
fn record() -> Binding {
    Binding::read(RECORD.as_bytes()).expect("the Record's binding record reads")
}

/// A second occupant of the same assembly, fully bound through 09–11.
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

/// `replacement_preview`: the three loads, the 0.10 A shortfall, the unverified total, the two
/// separately rejected conditions, both endpoints of every violation, an accepted replacement
/// whose neighbour keeps its ports, and rejection reasons that survive a change of display units.
#[test]
fn replacement_preview() {
    // One head against two hosts: a 2.00 A rail and a 1.50 A one.
    let two_amp = host("host-a", 2.00);
    let one_and_a_half = host("host-b", 1.50);

    // "allow simultaneous 0.80 A and 0.90 A loads": 1.70 A inside a 2.00 A budget.
    let two_loads = candidate(
        "HEAD-0001",
        &[("V5.sense", Some(0.80)), ("V5.heater", Some(0.90))],
    );
    let allowed = try_replacement(&two_amp, &two_loads);
    assert_eq!(
        allowed.met,
        vec!["V5".to_string()],
        "0.80 A and 0.90 A together are 1.70 A of a 2.00 A rail: V5 is met"
    );
    assert!(
        allowed.violated.is_empty(),
        "nothing is short on host-a: {:?}",
        allowed.violated.first().map(|s| s.rail.clone())
    );
    assert!(
        allowed.unverified.is_empty(),
        "both ratings are stated, so the total is established"
    );
    assert!(
        allowed.lost.is_empty(),
        "and no dependent function is taken away: {:?}",
        allowed.lost
    );

    // The same head against the second host answers differently: 1.70 A of a 1.50 A rail is
    // short by 0.20 A. Two hosts, two comparisons, neither one standing in for the other.
    let on_small = try_replacement(&one_and_a_half, &two_loads);
    assert_eq!(
        on_small.violated.len(),
        1,
        "host-b cannot carry 1.70 A on V5"
    );
    assert!(
        (on_small.violated[0].deficit_a - 0.20).abs() < 1e-9,
        "host-b is short by 0.20 A, found {} A",
        on_small.violated[0].deficit_a
    );
    assert!(
        allowed.met != on_small.met || allowed.violated.len() != on_small.violated.len(),
        "the two hosts do not give the same answer for one head"
    );

    // "then add 0.40 A and report a 0.10 A deficit": 0.80 + 0.90 + 0.40 = 2.10 A of 2.00 A.
    let three_loads = candidate(
        "HEAD-0001",
        &[
            ("V5.sense", Some(0.80)),
            ("V5.heater", Some(0.90)),
            ("V5.fan", Some(0.40)),
        ],
    );
    let short = try_replacement(&two_amp, &three_loads);
    assert!(
        short.met.is_empty(),
        "V5 is no longer met: {:?}",
        short.met.first()
    );
    assert_eq!(short.violated.len(), 1, "one rail, one shortfall");
    let shortfall = short.violated[0].clone();
    assert_eq!(shortfall.rail, "V5", "V5 is the rail at fault");
    assert!(
        (shortfall.budget_a - 2.00).abs() < 1e-12,
        "the synthetic rail is limited to 2.00 A, found {} A",
        shortfall.budget_a
    );
    assert!(
        (shortfall.demanded_a - 2.10).abs() < 1e-9,
        "the three loads demand 2.10 A, found {} A",
        shortfall.demanded_a
    );
    // The Record's deficit is 0.10 A. Binary floating point cannot hold 0.8 + 0.9 + 0.4 − 2.0
    // exactly, so the equality is stated at nine decimals and again as the reading itself.
    assert!(
        (shortfall.deficit_a - 0.10).abs() < 1e-9,
        "the Record's 0.10 A deficit, found {} A",
        shortfall.deficit_a
    );
    assert_eq!(
        format!("{:.2}", shortfall.deficit_a),
        "0.10",
        "and it reads 0.10 A"
    );
    assert_eq!(
        short.lost,
        vec![
            "V5.fan".to_string(),
            "V5.heater".to_string(),
            "V5.sense".to_string(),
        ],
        "every function on the violated rail is identified as lost"
    );

    // "Highlight both endpoints of a mismatch": every shortfall carries the host rail and the
    // candidate drawing on it, and the two are different objects.
    for (budgets, comparison) in [(&two_amp, &short), (&one_and_a_half, &on_small)] {
        for violation in &comparison.violated {
            assert_eq!(
                violation.host, budgets.at,
                "the host rail is one endpoint of {}",
                violation.rail
            );
            assert_eq!(
                violation.candidate,
                unit_ref("HEAD-0001"),
                "the candidate is the other endpoint of {}",
                violation.rail
            );
            assert_ne!(
                violation.host, violation.candidate,
                "two endpoints, so a view can frame both of them together"
            );
        }
    }

    // "Remove the third rating and mark the total unverified." Not zero, and not a pass: at
    // 1.70 A a zero reading would have passed, which is exactly the mistake being prevented.
    let unrated = candidate(
        "HEAD-0001",
        &[
            ("V5.sense", Some(0.80)),
            ("V5.heater", Some(0.90)),
            ("V5.fan", None),
        ],
    );
    let unknown = try_replacement(&two_amp, &unrated);
    assert_eq!(
        unknown.unverified,
        vec!["V5".to_string()],
        "the rail whose total includes an absent rating is named unverified"
    );
    assert!(
        unknown.violated.is_empty(),
        "no shortfall is reported for an unknown draw: {:?}",
        unknown.violated.first().map(|s| s.rail.clone())
    );
    assert!(
        unknown.met.is_empty(),
        "and it is not passed either, which reading the absent rating as zero would have done"
    );
    assert_eq!(
        unknown.lost,
        vec![
            "V5.fan".to_string(),
            "V5.heater".to_string(),
            "V5.sense".to_string(),
        ],
        "the functions on the rail stay listed as lost until a rating arrives"
    );

    // "Reject a mirrored connector and a missing return separately." Two findings, from the two
    // APIs responsible for them, never merged into one.
    //
    // The missing return is electrical: the candidate draws on a rail the host does not have at
    // all, which is a violation against a zero budget rather than an absent condition.
    let needs_return = candidate(
        "HEAD-0001",
        &[("V5.sense", Some(0.80)), ("RET.sense", Some(0.80))],
    );
    let no_return = try_replacement(&two_amp, &needs_return);
    assert_eq!(
        no_return.met,
        vec!["V5".to_string()],
        "the supply rail is still met"
    );
    assert_eq!(
        no_return.violated.len(),
        1,
        "exactly one electrical finding, for the return"
    );
    assert_eq!(
        no_return.violated[0].rail, "RET",
        "the return the host does not supply"
    );
    assert!(
        (no_return.violated[0].budget_a - 0.0).abs() < 1e-12,
        "a rail the host lacks is a zero budget, found {} A",
        no_return.violated[0].budget_a
    );

    // The mirrored connector is a binding finding: the same (occurrence, port) pair would now
    // resolve to a different pad. That is refused as a conflicting association, never merged
    // with the existing record and never merged with the electrical finding above.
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
    assert!(
        !format!("{refusal}").contains("RET"),
        "the connector refusal says nothing about the return rail"
    );
    assert!(
        no_return.violated.iter().all(|one| one.rail == "RET"),
        "and the electrical finding is about the return rail alone, not about the connector"
    );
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

    // "Accept a compatible replacement ... Keep the previous configuration available."
    // A preview fits nothing: it is the comparison and only the comparison.
    let proposal = Replacement {
        host: two_amp.clone(),
        candidate: two_loads.clone(),
        restored: vec!["head-test.sense".to_string()],
        requires_mapping: Vec::new(),
    };
    assert_eq!(
        proposal.preview(),
        allowed,
        "the proposal previews the same comparison and changes nothing"
    );
    assert_eq!(
        try_replacement(&two_amp, &two_loads),
        allowed,
        "and the previous configuration is still there to compare against"
    );

    // "reopen and show that its neighbor retains its ports and calibration."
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

    // Fitting the candidate rebinds the head's layout and touches nothing of the neighbour's.
    // Calibration follows the neighbour's own physical unit, which this never addresses.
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

    // "Preserve the rejection reasons through a change of display units." The stored draw is in
    // amperes; presenting it in milliamperes is a view decision and re-derives no refusal.
    let in_amps = Quantity::new(shortfall.deficit_a, "A");
    let in_milliamps = Quantity::displayed(shortfall.deficit_a * 1000.0, "mA", "100 mA");
    assert_eq!(
        format!("{:.2}", in_amps.value),
        "0.10",
        "0.10 A as the comparison holds it"
    );
    assert_eq!(
        format!("{:.0}", in_milliamps.value),
        "100",
        "100 mA as a builder reads it"
    );
    assert_eq!(in_milliamps.text, "100 mA", "with its own display text");
    assert!(
        (in_milliamps.value / 1000.0 - in_amps.value).abs() < 1e-12,
        "one quantity, two displays: {} mA against {} A",
        in_milliamps.value,
        in_amps.value
    );
    assert_eq!(
        try_replacement(&two_amp, &three_loads),
        short,
        "the same rail, budget, demand and 0.10 A deficit after the display changed"
    );
}

/// A stable port exists before a symbol, socket or pad, and the three layout fields stay
/// *omitted* until a PCB exists — never `null` and never `[]`.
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

    // 09–10 arrive: the sheet binding attaches, and the three layout fields stay absent.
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

    // 11 arrives: now, and only now, the three layout fields appear — all three together.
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

    // A half-named layout is a missing identity, not a binding.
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

/// Identity is the UUID, not the label: renaming J1 preserves the binding, and a symbol deleted
/// and drawn again with the old label requires explicit rebinding.
#[test]
fn renaming_j1_preserves_the_binding_and_a_redrawn_symbol_does_not_inherit_it() {
    let mut set = Bindings::read_one(RECORD.as_bytes()).expect("the single-contact form reads");
    assert_eq!(set.len(), 1, "assembly/bindings.json holds exactly one record");
    let before = set.clone();

    // "Renaming J1 must preserve the binding."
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

    // The old UUID still resolves.
    assert_eq!(
        set.recreated(SYMBOL),
        Requirement::Resolved {
            occurrence: "head-test".to_string(),
            port: "sense".to_string(),
        },
        "the symbol the binding names is still the symbol the binding names"
    );

    // "Copying its label onto a new part cannot transfer it."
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

    // The single-contact form refuses to write two records, and says where they belong.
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
