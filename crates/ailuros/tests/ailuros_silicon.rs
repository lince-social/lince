// non-lean-yet

//! `silicon_review` from Ailuros 23, on the registered saturating adder from
//! 22 with an authorized test library. No tool is invoked and no process data
//! is read: these are the rights and hashes a design records before any claim.

#![cfg(test)]

use lince_ailuros::silicon::{
    Item, ProcessInputs, Redistribute, invalidate_timing, permitted_in_release, shareable,
    stage_folder, unavailable_without,
};

fn item(id: &str, present: bool, redistribute: Redistribute, shareable: bool) -> Item {
    Item {
        id: id.to_owned(),
        revision: "2026.1".to_owned(),
        sha384: present.then(|| "a".repeat(96)),
        licence: "authorized-test-library".to_owned(),
        redistribute,
        shareable,
    }
}

fn authorized() -> ProcessInputs {
    ProcessInputs {
        kit: item("process-kit", true, Redistribute::Permitted, true),
        libraries: vec![
            item("liberty-tt-25c", true, Redistribute::Permitted, true),
            item("cell-lef", true, Redistribute::Permitted, true),
        ],
        rules: vec![item("drc-deck", true, Redistribute::Permitted, true)],
        corners: vec![
            item("ss-0p9v-125c", true, Redistribute::Permitted, true),
            item("ff-1p1v-m40c", true, Redistribute::Permitted, true),
        ],
    }
}

#[test]
fn removing_the_process_kit_identifies_exactly_which_checks_are_unavailable() {
    let mut inputs = authorized();
    assert_eq!(inputs.items().len(), 6);
    assert!(unavailable_without(&inputs).is_empty());

    // Reopen without access to the process library.
    inputs.kit.sha384 = None;
    let missing = unavailable_without(&inputs);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].0, "process-kit");
    for lost in [
        "floorplan",
        "power-distribution",
        "placement",
        "clock-distribution",
        "routing",
        "design-rule-check",
        "layout-versus-schematic",
        "parasitic-extraction",
        "layout-exchange",
    ] {
        assert!(missing[0].1.contains(&lost), "{lost} should be unavailable");
    }
    // What the kit does not provide stays verifiable.
    for kept in ["synthesis", "logical-equivalence", "static-timing-analysis"] {
        assert!(!missing[0].1.contains(&kept), "{kept} should remain");
    }

    // Each input is reviewed on its own: removing a corner names only its
    // checks, not the kit's.
    let mut without_corner = authorized();
    without_corner.corners[1].sha384 = None;
    let missing = unavailable_without(&without_corner);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].0, "ff-1p1v-m40c");
    assert!(missing[0].1.contains(&"signoff-timing"));
    assert!(!missing[0].1.contains(&"routing"));
}

#[test]
fn changing_a_constraint_invalidates_dependent_timing_evidence() {
    let invalidated = invalidate_timing("constraints");
    for dependent in [
        "static-timing-analysis",
        "signoff-timing",
        "clock-distribution",
        "timing-reports-by-corner",
        "power-analysis",
    ] {
        assert!(
            invalidated.contains(&dependent),
            "{dependent} depends on the constraints"
        );
    }
    // Geometry checks do not depend on a clock constraint.
    assert!(!invalidated.contains(&"design-rule-check"));
    assert!(!invalidated.contains(&"layout-versus-schematic"));

    // Changing the layout invalidates geometry and extraction, not synthesis.
    let layout = invalidate_timing("layout");
    assert!(layout.contains(&"parasitic-extraction"));
    assert!(layout.contains(&"design-rule-check"));
    assert!(!layout.contains(&"synthesis"));

    // Changing the netlist reaches the most, because everything is derived
    // from it.
    assert!(invalidate_timing("netlist").len() > invalidated.len());
    // An unrelated change invents no dependency.
    assert!(invalidate_timing("housing").is_empty());

    // Editable constraints stay separate from generated and extracted data.
    assert_eq!(stage_folder("constraints"), Some("logic/"));
    assert_eq!(stage_folder("testbench"), Some("logic/"));
    assert_eq!(stage_folder("def"), Some("layout/"));
    assert_eq!(stage_folder("spef"), Some("verification/"));
    assert_eq!(stage_folder("timing-report"), Some("verification/"));
    assert_eq!(stage_folder("delivery"), Some("release/"));
    assert_eq!(stage_folder("unknown-stage"), None);
}

#[test]
fn a_restricted_input_cannot_silently_enter_a_shared_package() {
    let inputs = authorized();
    assert_eq!(shareable(&inputs).unwrap().len(), 6);
    let release = permitted_in_release(&inputs);
    assert!(release.contains(&"process-kit".to_owned()));
    assert!(release.contains(&"release/layout.oas".to_owned()));

    // A foundry-only Liberty file blocks the package and names itself.
    let mut restricted = authorized();
    restricted.libraries[0].redistribute = Redistribute::NotBundled;
    let blocked = shareable(&restricted).unwrap_err();
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].id, "liberty-tt-25c");
    assert!(!permitted_in_release(&restricted).contains(&"liberty-tt-25c".to_owned()));
    // The remaining inputs are still permitted on their own terms.
    assert!(permitted_in_release(&restricted).contains(&"drc-deck".to_owned()));

    // Unread terms are treated as restricted, never as permitted.
    let mut unverified = authorized();
    unverified.rules[0].redistribute = Redistribute::Unverified;
    assert_eq!(shareable(&unverified).unwrap_err()[0].id, "drc-deck");
    assert!(!unverified.rules[0].may_share());

    // A reviewer's decision and the recorded terms must agree.
    let mut withheld = authorized();
    withheld.corners[0].shareable = false;
    assert_eq!(shareable(&withheld).unwrap_err()[0].id, "ss-0p9v-125c");

    // A restricted kit keeps the generated deliveries out of `release/` too,
    // which can leave the release empty. That is the correct answer.
    let mut closed = authorized();
    closed.kit.redistribute = Redistribute::NotBundled;
    let release = permitted_in_release(&closed);
    assert!(!release.iter().any(|entry| entry.starts_with("release/")));
    assert!(!release.contains(&"process-kit".to_owned()));
}

#[test]
fn an_input_without_a_digest_supports_no_claim() {
    let inputs = authorized();
    assert!(inputs.items().iter().all(|item| item.present()));
    let absent = item("unhashed-kit", false, Redistribute::Permitted, true);
    assert!(!absent.present());
    // Permitted terms do not make an absent input usable.
    assert!(absent.may_share());
    let mut inputs = inputs;
    inputs.kit = absent;
    assert!(!permitted_in_release(&inputs).contains(&"unhashed-kit".to_owned()));
    assert_eq!(unavailable_without(&inputs).len(), 1);
}
