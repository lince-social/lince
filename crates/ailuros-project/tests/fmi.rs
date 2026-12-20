//! `fmi_thermal_comparison` and the bounded `modelDescription.xml` reader.
//!
//! The question is the one stage 17 asks across domains: given the 0.80 W a 0.20 Ω loop loses at
//! 5 V and 2 A, how hot does an insulated 10 J/K body starting at 300 K get? The expected answer is
//! 300.08 K after one second, and 300.028 K when the loss switches off at exactly 350 ms. These
//! tests check that the external model is read as data, bound only when units, causality and sign
//! agree, compared against the native prediction while staying distinguishable from it, and
//! inventoried as a dependency — and that none of that is confused with being reproducible.

use std::collections::BTreeMap;

use lince_ailuros_package::Inventory;

use lince_ailuros_project::dependencies::{Phase, Review};
use lince_ailuros_project::fmi::{
    Availability, Causality, Feedthrough, FmuKind, Port, ReadLimits, Redistribute, Rollback, Sign,
    Step, Variability, accept_step, availability, bind, comparison, describe, energy_joules,
    insulated_body, inventory_item, job_plan, plan, reproducible, rollback, schedule, verdicts,
};
use lince_ailuros_project::jobs::{JobKind, Tool};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::{Error, ProjectId};

/// The synthetic housing model of the Openness example: one scalar power input in watts and one
/// temperature output in kelvin, compiled only, with no distribution grant on file.
const HOUSING: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<fmiModelDescription fmiVersion="3.0" modelName="housing-thermal"
                     instantiationToken="example-1" version="example-1">
  <CoSimulation modelIdentifier="housing_thermal"
                canGetAndSetFMUState="true"
                canSerializeFMUState="false"
                providesDirectionalDerivatives="false"
                canHandleVariableCommunicationStepSize="true"/>
  <UnitDefinitions>
    <Unit name="W"><BaseUnit kg="1" m="2" s="-3"/></Unit>
    <Unit name="V"><BaseUnit kg="1" m="2" s="-3" A="-1"/></Unit>
    <Unit name="K"><BaseUnit K="1"/></Unit>
    <Unit name="J/K"><BaseUnit kg="1" m="2" s="-2" K="-1"/></Unit>
    <Unit name="s"><BaseUnit s="1"/></Unit>
  </UnitDefinitions>
  <ModelVariables>
    <Float64 name="time" valueReference="0" causality="independent"/>
    <Float64 name="dissipation" valueReference="1" causality="input" variability="continuous"
             unit="W"/>
    <Float64 name="temperature" valueReference="2" causality="output" variability="continuous"
             unit="K" initial="exact" start="300"/>
  </ModelVariables>
  <ModelStructure>
    <Output valueReference="2" dependencies="1"/>
  </ModelStructure>
</fmiModelDescription>"#;

fn project() -> ProjectId {
    ProjectId("head".to_owned())
}

/// A project port of the housing occurrence.
fn port(name: &str, unit: &str, causality: Causality, sign: Sign) -> Port {
    Port {
        object: ObjectRef::new(
            project(),
            Vec::new(),
            Discipline::Experiments,
            ObjectKey::Port {
                occurrence: "housing".to_owned(),
                port: name.to_owned(),
            },
        )
        .expect("a port reference with a named occurrence and port"),
        unit: unit.to_owned(),
        causality,
        sign,
    }
}

/// The two ports the housing model needs, both agreeing on unit, causality and sign.
fn matching_ports() -> BTreeMap<String, Port> {
    BTreeMap::from([
        (
            "dissipation".to_owned(),
            port("dissipation", "W", Causality::Input, Sign::IntoModel),
        ),
        (
            "temperature".to_owned(),
            port("temperature", "K", Causality::Output, Sign::OutOfModel),
        ),
    ])
}

#[test]
fn describe_recovers_variables_units_causality_and_capabilities() {
    let fmu = describe(HOUSING.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");
    assert_eq!(fmu.id, "housing-thermal");
    assert_eq!(fmu.revision, "example-1");
    assert_eq!(fmu.kind, FmuKind::CoSimulation);
    assert_eq!(fmu.provenance.model_identifier, "housing_thermal");
    assert_eq!(fmu.provenance.instantiation_token, "example-1");
    assert_eq!(fmu.interface.len(), 3);
    assert_eq!(fmu.variable("time").unwrap().unit, "s");

    let dissipation = fmu.variable("dissipation").expect("the power input");
    assert_eq!(dissipation.unit, "W");
    assert_eq!(dissipation.causality, Causality::Input);
    assert_eq!(dissipation.variability, Variability::Continuous);
    assert_eq!(dissipation.value_reference, 1);
    assert_eq!(dissipation.start, None);
    // No start value, so the host must supply it before the model can begin.
    assert!(dissipation.is_required());
    assert_eq!(dissipation.sign, Sign::IntoModel);

    let temperature = fmu.variable("temperature").expect("the temperature output");
    assert_eq!(temperature.unit, "K");
    assert_eq!(temperature.causality, Causality::Output);
    assert_eq!(temperature.start, Some(300.0));
    assert_eq!(temperature.sign, Sign::OutOfModel);

    assert!(fmu.capabilities.can_get_and_set_state);
    assert!(!fmu.capabilities.can_serialize_state);
    assert!(!fmu.capabilities.provides_directional_derivatives);
    assert!(fmu.capabilities.can_handle_variable_step);
    assert!(!fmu.capabilities.event_mode);

    // The declared direct dependency of the output is the input, not an unknown feedthrough.
    assert_eq!(
        fmu.dependencies.get("temperature"),
        Some(&Feedthrough::Declared(vec!["dissipation".to_owned()]))
    );
    // No source files are declared, so the model is compiled only.
    assert!(!fmu.rights.source_available);
    assert_eq!(fmu.rights.licence, "unknown");
    assert_eq!(fmu.rights.redistribute, Redistribute::Unverified);
    assert!(fmu.runnable());
}

#[test]
fn describe_treats_an_undeclared_dependency_conservatively() {
    let xml = HOUSING.replace(
        "<Output valueReference=\"2\" dependencies=\"1\"/>",
        "<Output valueReference=\"2\"/>",
    );
    let fmu = describe(xml.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");
    assert_eq!(
        fmu.dependencies.get("temperature"),
        Some(&Feedthrough::Unknown)
    );
}

#[test]
fn describe_refuses_a_doctype() {
    let xml = HOUSING.replace(
        "<fmiModelDescription",
        "<!DOCTYPE fmiModelDescription SYSTEM \"fmi3.dtd\">\n<fmiModelDescription",
    );
    match describe(xml.as_bytes(), ReadLimits::DEFAULT) {
        Err(Error::Refused(reason)) => assert!(reason.contains("doctype"), "{reason}"),
        other => panic!("a doctype must be refused outright, got {other:?}"),
    }
}

#[test]
fn describe_refuses_an_entity_reference() {
    let xml = HOUSING.replace("modelName=\"housing-thermal\"", "modelName=\"&payload;\"");
    match describe(xml.as_bytes(), ReadLimits::DEFAULT) {
        Err(Error::Refused(reason)) => assert!(reason.contains("&payload;"), "{reason}"),
        other => panic!("an entity reference must be refused outright, got {other:?}"),
    }
}

/// The defect this reader was rewritten to fix: a name that needs an XML escape is read, not
/// refused. A character reference resolves too, and an entity nothing defines is still refused.
#[test]
fn describe_resolves_escapes_and_still_refuses_an_unknown_entity() {
    let escaped = HOUSING
        .replace(
            "modelName=\"housing-thermal\"",
            "modelName=\"R&amp;D housing\"",
        )
        .replace("name=\"dissipation\"", "name=\"R&amp;D.dissipation\"");
    let fmu = describe(escaped.as_bytes(), ReadLimits::DEFAULT)
        .expect("a well-formed &amp; is read, not refused");
    assert_eq!(fmu.id, "R&D housing", "&amp; resolved to &");
    assert!(
        fmu.variable("R&D.dissipation").is_some(),
        "the escaped variable name reads back: {:?}",
        fmu.interface
    );

    // A numeric character reference resolves as well: &#45; is the hyphen.
    let numeric = HOUSING.replace(
        "modelName=\"housing-thermal\"",
        "modelName=\"housing&#45;thermal\"",
    );
    let fmu = describe(numeric.as_bytes(), ReadLimits::DEFAULT)
        .expect("a character reference is read, not refused");
    assert_eq!(fmu.id, "housing-thermal");

    // An entity nothing defines is still refused, named, rather than expanding to nothing.
    let unknown = HOUSING.replace("modelName=\"housing-thermal\"", "modelName=\"&nope;\"");
    match describe(unknown.as_bytes(), ReadLimits::DEFAULT) {
        Err(Error::Refused(reason)) => assert!(reason.contains("&nope;"), "{reason}"),
        other => panic!("an unknown entity must be refused by name, got {other:?}"),
    }
}

/// A close tag that does not match the element it closes is an error, not silence.
#[test]
fn describe_refuses_a_mismatched_end_tag() {
    let xml = HOUSING.replace("</ModelVariables>", "</ModelStructure>");
    assert_ne!(xml, HOUSING, "the mutation applies");
    match describe(xml.as_bytes(), ReadLimits::DEFAULT) {
        Err(Error::Refused(reason)) => {
            assert!(reason.contains("while ModelVariables is open"), "{reason}");
        }
        other => panic!("a mismatched end tag must be refused, got {other:?}"),
    }
}

#[test]
fn describe_refuses_an_external_reference() {
    let xml = HOUSING.replace(
        "modelIdentifier=\"housing_thermal\"",
        "modelIdentifier=\"https://example.invalid/housing\"",
    );
    match describe(xml.as_bytes(), ReadLimits::DEFAULT) {
        Err(Error::Refused(reason)) => assert!(reason.contains("outside the document"), "{reason}"),
        other => panic!("an external reference must be refused, got {other:?}"),
    }
}

#[test]
fn describe_refuses_excessive_depth() {
    // The root is level one and `ModelVariables` is level two, so a variable at level three is one
    // beyond a two-level bound.
    let limits = ReadLimits::new(1 << 20, 2, 1000, 1000);
    match describe(HOUSING.as_bytes(), limits) {
        Err(Error::Refused(reason)) => assert!(reason.contains("nests deeper than 2"), "{reason}"),
        other => panic!("nesting past the bound must be refused, got {other:?}"),
    }
    // Exactly at the bound the same document reads.
    let at_bound = ReadLimits::new(1 << 20, 4, 1000, 1000);
    assert!(describe(HOUSING.as_bytes(), at_bound).is_ok());
}

#[test]
fn describe_refuses_too_many_variables() {
    // Two exposed variables and the independent clock.
    let limits = ReadLimits::new(1 << 20, 32, 1000, 1);
    match describe(HOUSING.as_bytes(), limits) {
        Err(Error::Refused(reason)) => {
            assert!(reason.contains("declares 3 variables"), "{reason}");
        }
        other => panic!("more variables than admitted must be refused, got {other:?}"),
    }
    assert!(describe(HOUSING.as_bytes(), ReadLimits::new(1 << 20, 32, 1000, 3)).is_ok());
}

#[test]
fn describe_refuses_an_oversized_document() {
    let limits = ReadLimits::new(HOUSING.len() - 1, 32, 1000, 1000);
    match describe(HOUSING.as_bytes(), limits) {
        Err(Error::Refused(reason)) => assert!(reason.contains("bytes and at most"), "{reason}"),
        other => panic!("an oversized document must be refused, got {other:?}"),
    }
    let exact = ReadLimits::new(HOUSING.len(), 32, 1000, 1000);
    assert!(describe(HOUSING.as_bytes(), exact).is_ok());
}

#[test]
fn describe_refuses_more_elements_than_admitted() {
    let limits = ReadLimits::new(1 << 20, 32, 3, 1000);
    match describe(HOUSING.as_bytes(), limits) {
        Err(Error::Refused(reason)) => assert!(reason.contains("more than 3 elements"), "{reason}"),
        other => panic!("more elements than admitted must be refused, got {other:?}"),
    }
}

#[test]
fn bind_refuses_a_unit_mismatch_naming_both_endpoints() {
    let fmu = describe(HOUSING.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");
    let mut ports = matching_ports();
    // A voltage mapped to the power input: the rail is 4.60 V, the loss is 0.80 W, and the two are
    // not interchangeable.
    ports.insert(
        "dissipation".to_owned(),
        port("rail", "V", Causality::Input, Sign::IntoModel),
    );
    let mismatches = bind(&fmu, &ports).expect_err("a volt is not a watt");
    let unit = mismatches
        .iter()
        .find(|mismatch| mismatch.variable == "dissipation")
        .expect("the refused variable is named");
    assert!(unit.reason.contains("W"), "{}", unit.reason);
    assert!(unit.reason.contains("V"), "{}", unit.reason);
    // Both endpoints: the variable by name and the port by its durable reference.
    assert_eq!(unit.variable, "dissipation");
    assert!(unit.port.to_string().contains("rail"), "{}", unit.port);
    assert!(unit.reason.contains(&unit.port.to_string()), "{}", unit.reason);
}

#[test]
fn bind_refuses_a_wrong_causality_naming_both_endpoints() {
    let fmu = describe(HOUSING.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");
    let mut ports = matching_ports();
    ports.insert(
        "temperature".to_owned(),
        port("temperature", "K", Causality::Input, Sign::OutOfModel),
    );
    let mismatches = bind(&fmu, &ports).expect_err("an output cannot be driven");
    let causality = mismatches
        .iter()
        .find(|mismatch| mismatch.variable == "temperature")
        .expect("the refused variable is named");
    assert!(causality.reason.contains("output"), "{}", causality.reason);
    assert!(causality.reason.contains("input"), "{}", causality.reason);
    assert!(
        causality.reason.contains(&causality.port.to_string()),
        "{}",
        causality.reason
    );
}

#[test]
fn bind_refuses_a_reversed_sign() {
    let fmu = describe(HOUSING.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");
    let mut ports = matching_ports();
    ports.insert(
        "dissipation".to_owned(),
        port("dissipation", "W", Causality::Input, Sign::OutOfModel),
    );
    let mismatches = bind(&fmu, &ports).expect_err("the same watt would be counted twice");
    assert!(
        mismatches
            .iter()
            .any(|mismatch| mismatch.reason.contains("counted twice")),
        "{mismatches:?}"
    );
}

#[test]
fn bind_refuses_a_missing_required_input() {
    let fmu = describe(HOUSING.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");
    let mut ports = matching_ports();
    ports.remove("dissipation");
    let mismatches = bind(&fmu, &ports).expect_err("the required input has no port");
    let missing = mismatches
        .iter()
        .find(|mismatch| mismatch.variable == "dissipation")
        .expect("the unsupplied input is named");
    assert!(missing.reason.contains("no port supplies it"), "{}", missing.reason);
    assert!(missing.reason.contains("housing-thermal"), "{}", missing.reason);
}

#[test]
fn bind_accepts_agreeing_ports() {
    let fmu = describe(HOUSING.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");
    let binding = bind(&fmu, &matching_ports()).expect("every port agrees");
    assert_eq!(binding.fmu, "housing-thermal");
    assert_eq!(binding.revision, "example-1");
    assert_eq!(binding.inputs, vec!["dissipation".to_owned()]);
    assert_eq!(binding.outputs, vec!["temperature".to_owned()]);
    assert_eq!(binding.starts.get("temperature"), Some(&300.0));
    assert_eq!(binding.ports.len(), 2);
}

#[test]
fn availability_without_a_provider_reports_the_native_alternative() {
    let fmu = describe(HOUSING.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");
    let binding = bind(&fmu, &matching_ports()).expect("every port agrees");

    match availability(&fmu, None) {
        Availability::Unavailable {
            reason,
            native_alternative,
        } => {
            assert!(reason.contains("no FMI provider"), "{reason}");
            let alternative = native_alternative.expect("a native alternative");
            assert!(alternative.contains("insulated-body"), "{alternative}");
        }
        other => panic!("a stock installation has no FMI provider, got {other:?}"),
    }

    // The job is described and still not dispatchable in that state.
    let unavailable = job_plan(&fmu, &binding, None);
    assert_eq!(unavailable.kind, JobKind::Fmi);
    assert!(!unavailable.available());
    assert_eq!(unavailable.unavailable.len(), 1);

    // A provider that only reports a version earns no approval either.
    let untested = Tool {
        id: "fmi",
        version: Some("3.0.2".to_owned()),
        provider: None,
        self_tested: false,
    };
    assert!(!job_plan(&fmu, &binding, Some(&untested)).available());

    let reviewed = Tool {
        self_tested: true,
        ..untested
    };
    assert!(job_plan(&fmu, &binding, Some(&reviewed)).available());
    assert!(matches!(
        availability(&fmu, Some(&reviewed)),
        Availability::Available { .. }
    ));

    // The spec a dispatch would carry names the FMI job kind and freezes its read set.
    let spec = plan(&fmu, &binding);
    assert_eq!(spec.kind, JobKind::Fmi);
    assert_eq!(spec.read, binding.read);
}

#[test]
fn fmi_thermal_comparison() {
    let fmu = describe(HOUSING.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");

    // The native answer, computed here and not by any model: 0.80 W held for one second is 0.80 J,
    // and 0.80 J into 10 J/K from 300 K is 300.08 K.
    let one_second = energy_joules(&[(0.80, 1.0)]);
    assert!((one_second - 0.80).abs() < 1e-12);
    assert!((insulated_body(300.0, 10.0, one_second) - 300.08).abs() < 1e-9);

    // Switching the loss off at exactly 350 ms gives 0.28 J and 300.028 K at one second.
    let switched = energy_joules(&[(0.80, 0.350), (0.0, 0.650)]);
    assert!((switched - 0.28).abs() < 1e-12);
    assert!((insulated_body(300.0, 10.0, switched) - 300.028).abs() < 1e-9);

    // The same instants on both sides, with the external model within the synthetic 0.001 K limit.
    let native = [(0.0, 300.0), (0.5, 300.04), (1.0, 300.08)];
    let external = [(0.0, 300.0), (0.5, 300.0405), (1.0, 300.0805)];
    let agreed = comparison(&native, &external, 0.001);
    assert!(agreed.within);
    assert!(agreed.max_absolute <= 0.001);
    assert!(agreed.native_only.is_empty());
    assert!(agreed.external_only.is_empty());

    // The two series stay distinguishable: an instant only one of them covers is reported on its
    // own and is never interpolated into agreement.
    let longer = [
        (0.0, 300.0),
        (0.5, 300.0405),
        (1.0, 300.0805),
        (1.5, 300.12),
    ];
    let partial = comparison(&native, &longer, 0.001);
    assert_eq!(partial.external_only, vec![1.5]);
    assert!(!partial.within, "a comparison not made is not a comparison passed");

    // A difference beyond the limit is found and located.
    let wrong = [(0.0, 300.0), (0.5, 300.04), (1.0, 300.1)];
    let missed = comparison(&native, &wrong, 0.001);
    assert!(!missed.within);
    assert!((missed.at - 1.0).abs() < 1e-12);
    assert!((missed.max_absolute - 0.02).abs() < 1e-9);

    // Agreement is not reproducibility: this FMU declares no source files.
    assert!(!reproducible(&fmu));
    assert!(agreed.within && !reproducible(&fmu));
}

#[test]
fn an_exchange_check_and_a_numerical_check_are_separate_claims() {
    // The Dahlquist reference: ten Euler steps of 0.1 s give 0.9^10 = 0.34867844, while the
    // analytical answer is 0.36787944. Reproducing the sequence exactly is an exchange result and
    // says nothing about accuracy.
    let euler = [(1.0, 0.348_678_44)];
    let external = [(1.0, 0.348_678_44)];
    let analytical = [(1.0, 0.367_879_44)];
    let both = verdicts(&euler, &external, &analytical, 1e-8, 0.001);
    assert!(both.exchange.within, "the adapter reproduced the sequence");
    assert!(
        !both.numerical.within,
        "replaying an inaccurate calculation exactly cannot make it accurate"
    );
}

#[test]
fn the_350_ms_edge_is_never_silently_moved() {
    let fmu = describe(HOUSING.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");
    // This model handles a variable step, so the 100 ms schedule ends its active interval at the
    // edge itself.
    let points =
        schedule(100, &[350], 1000, &fmu).expect("a variable-step model lands on the edge");
    assert!(points.contains(&350));
    assert!(points.contains(&300));
    assert!(points.contains(&400));
    assert_eq!(points.first(), Some(&0));
    assert_eq!(points.last(), Some(&1000));

    // A fixed-step model cannot, so the comparison is refused rather than moved to 400 ms.
    let fixed = describe(
        HOUSING
            .replace(
                "canHandleVariableCommunicationStepSize=\"true\"",
                "canHandleVariableCommunicationStepSize=\"false\"",
            )
            .as_bytes(),
        ReadLimits::DEFAULT,
    )
    .expect("a readable description");
    match schedule(100, &[350], 1000, &fixed) {
        Err(Error::Refused(reason)) => {
            assert!(reason.contains("350 ms"), "{reason}");
            assert!(reason.contains("400 ms"), "{reason}");
        }
        other => panic!("a fixed-step model must refuse the edge, got {other:?}"),
    }
    // A 50 ms schedule lands on the edge, so the comparison is possible after all.
    assert!(schedule(50, &[350], 1000, &fixed).is_ok());
}

#[test]
fn an_unmet_communication_point_is_never_reported_as_reached() {
    // One second, requested on the nanosecond clock, with a one microsecond resolution.
    let requested = 1_000_000_000i128;
    assert_eq!(accept_step(requested, 1.0, 1_000), Step::Reached);
    match accept_step(requested, 0.35, 1_000) {
        Step::Early { last_successful_s } => assert!((last_successful_s - 0.35).abs() < 1e-12),
        other => panic!("a short return is an early return, got {other:?}"),
    }
    match accept_step(requested, 1.25, 1_000) {
        Step::Overshot { reported_s } => assert!((reported_s - 1.25).abs() < 1e-12),
        other => panic!("a long return is never accepted, got {other:?}"),
    }
}

#[test]
fn rollback_needs_verified_state_capture() {
    let mut fmu =
        describe(HOUSING.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");
    // Flags in modelDescription cannot establish that a runtime can actually restore.
    assert!(matches!(rollback(&fmu), Rollback::ReplayOnly { .. }));
    fmu.capabilities.can_serialize_state = true;
    assert!(matches!(rollback(&fmu), Rollback::ReplayOnly { .. }));

    fmu.capabilities.can_get_and_set_state = false;
    assert!(matches!(rollback(&fmu), Rollback::ReplayOnly { .. }));
}

#[test]
fn unverified_terms_block_adoption_from_custom_onward() {
    let fmu = describe(HOUSING.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");
    let item = inventory_item(&fmu);
    assert_eq!(item.id, "housing-thermal");
    assert_eq!(item.kind, "fmi3-co-simulation");
    assert_eq!(item.revision, "example-1");
    assert_eq!(item.license, "unknown");
    assert_eq!(item.redistribution, "unverified");
    assert_eq!(item.sha256, None);
    assert_eq!(item.source, "unavailable");
    // The bytes are absent, and the replacement path must still answer the thermal question.
    assert!(!item.included);
    assert!(item.alternative.is_some());
    assert!(!item.affects.is_empty());
    assert!(item.is_unresolved());

    let review = Review::from_inventory(&Inventory::new(vec![item]));
    // Commodity blocks nothing: the limits are recorded for the next review.
    assert!(review.adoptable(Phase::Commodity).is_ok());
    let blocked = review
        .adoptable(Phase::Custom)
        .expect_err("unverified terms stay unknown");
    assert!(blocked.iter().all(|one| one.item == "housing-thermal"));
    assert!(blocked.iter().all(|one| one.replacement.is_some()));
}

#[test]
fn a_model_exchange_interface_is_declined_before_running() {
    // The element is self-closing, so renaming the start tag renames the whole interface.
    let xml = HOUSING.replace("<CoSimulation", "<ModelExchange");
    let fmu = describe(xml.as_bytes(), ReadLimits::DEFAULT).expect("a readable description");
    assert_eq!(fmu.kind, FmuKind::ModelExchange);
    assert!(!fmu.runnable());
    assert!(
        fmu.unsupported
            .iter()
            .any(|one| one.contains("own the integration")),
        "{:?}",
        fmu.unsupported
    );
    // Declined features make the model unavailable whatever provider is installed.
    let reviewed = Tool {
        id: "fmi",
        version: Some("3.0.2".to_owned()),
        provider: None,
        self_tested: true,
    };
    assert!(matches!(
        availability(&fmu, Some(&reviewed)),
        Availability::Unavailable { .. }
    ));
}

#[test]
fn metadata_never_discards_a_bad_reference_or_assumes_an_empty_connection() {
    for (from, to) in [
        (r#"fmiVersion="3.0""#, r#"fmiVersion="3.1""#),
        (r#"fmiVersion="3.0""#, r#"fmiVersion="30""#),
        (r#"instantiationToken="example-1""#, ""),
        (r#"modelIdentifier="housing_thermal""#, r#"modelIdentifier="../engine""#),
        (r#"canGetAndSetFMUState="true""#, r#"canGetAndSetFMUState="yes""#),
        (r#"valueReference="0""#, r#"valueReference="1""#),
        (r#"causality="independent""#, r#"causality="local""#),
        (r#"causality="input""#, r#"causality="parameter""#),
        (r#"start="300""#, r#"start="NaN""#),
        (r#"unit="W""#, r#"unit="missing""#),
        (r#"unit="W""#, r#"declaredType="bad""#),
        (r#"kg="1" m="2" s="-3""#, r#"kg="1" m="2" s="-3" A="-1""#),
        (r#"<BaseUnit K="1"/>"#, r#"<BaseUnit K="1" offset="273.15"/>"#),
        (r#"dependencies="1""#, r#"dependencies="broken""#),
        (r#"dependencies="1""#, r#"dependencies="9000""#),
        (r#"dependencies="1""#, r#"dependencies="1 1""#),
        (r#"dependencies="1""#, r#"dependenciesKind="dependent""#),
        (r#"dependencies="1""#, r#"dependencies="1" dependenciesKind="fixed dependent""#),
        (r#"dependencies="1""#, r#"dependencies="1" dependenciesKind="never""#),
        (r#"<Output valueReference="2""#, r#"<Output valueReference="1""#),
        ("<ModelVariables>", "<ModelVariables/><ModelVariables>"),
        ("</ModelStructure>", r#"<Output valueReference="2" dependencies=""/></ModelStructure>"#),
        ("</fmiModelDescription>", "</fmiModelDescription><extra/>"),
    ] {
        let xml = HOUSING.replacen(from, to, 1);
        assert_ne!(xml, HOUSING, "{from}");
        assert!(describe(xml.as_bytes(), ReadLimits::DEFAULT).is_err(), "{to}");
    }
    let local = HOUSING.replace("</ModelVariables>",
        r#"<Float64 name="local" valueReference="9"/></ModelVariables>"#)
        .replace(r#"dependencies="1""#, r#"dependencies="9""#);
    let model = describe(local.as_bytes(), ReadLimits::DEFAULT).unwrap();
    assert_eq!(model.dependencies["temperature"], Feedthrough::Unknown);
}

#[test]
fn a_declared_float_type_carries_its_unit_and_bounds_and_inspection_exposes_limits() {
    let typed = HOUSING.replace("<ModelVariables>",
        r#"<TypeDefinitions><Float64Type name="Power" unit="W" min="0" max="1"/></TypeDefinitions><ModelVariables>"#)
        .replace(r#"unit="W""#,r#"declaredType="Power""#)
        .replacen(r#"name="Power" declaredType="Power""#,r#"name="Power" unit="W""#,1)
        .replace("<CoSimulation ",r#"<CoSimulation fixedInternalStepSize="0.025" canBeInstantiatedOnlyOncePerProcess="true" "#);
    let fmu = describe(typed.as_bytes(), ReadLimits::DEFAULT).unwrap();
    assert!(fmu.runnable());
    assert_eq!(fmu.capabilities.internal_step_ns, Some(25_000_000));
    assert!(fmu.capabilities.single_instance);
    let v = fmu.variable("dissipation").unwrap();
    assert_eq!(v.unit, "W");
    assert!(v.admits(0.) && v.admits(1.) && !v.admits(-0.1) && !v.admits(2.));
    for flag in ["hasEventMode", "needsExecutionTool"] {
        let unsupported = typed.replace("<CoSimulation ", &format!("<CoSimulation {flag}=\"true\" "));
        assert!(!describe(unsupported.as_bytes(), ReadLimits::DEFAULT).unwrap().runnable());
    }
}

#[test]
fn clocks_preserve_one_nanosecond_and_reject_unschedulable_intervals() {
    use lince_ailuros_project::fmi::to_fmi_seconds;
    assert_eq!(accept_step(100_000_000, 0.099_999_999, 1), Step::Early { last_successful_s: 0.099_999_999 });
    assert!(matches!(accept_step(100_000_000, 0.100_000_001, 1), Step::Overshot { .. }));
    assert_eq!(accept_step(i128::MAX, to_fmi_seconds(i128::MAX), 1), Step::Invalid);
    assert_eq!(accept_step(100, 1e-7, i128::MIN), Step::Invalid);
    let mut fmu = describe(HOUSING.as_bytes(), ReadLimits::DEFAULT).unwrap();
    let start = u64::MAX - 100_000_000;
    let binding = bind(&fmu, &matching_ports()).unwrap()
        .with_schedule(&[0, 50, 100]).at_origin(i128::from(start));
    assert_eq!(binding.communication_points(&fmu).unwrap(), [start, start + 50_000_000, u64::MAX]);
    assert!(binding.clone().at_origin(i128::from(start)+1).communication_points(&fmu).is_err());
    assert!(binding.clone().at_origin(-1).communication_points(&fmu).is_err());
    fmu.capabilities.can_handle_variable_step = false;
    for bad in [&[0, 50, 100, 100][..], &[50, 100], &[0, 50, 25], &[0, 25, 100], &[0, u64::MAX]] {
        assert!(binding.clone().with_schedule(bad).communication_points(&fmu).is_err());
    }
    fmu.capabilities.can_handle_variable_step = true;
    fmu.capabilities.internal_step_ns = Some(100_000_000);
    assert!(schedule(100, &[350], 1000, &fmu).is_err());
    fmu.capabilities.internal_step_ns = Some(25_000_000);
    assert!(schedule(100, &[350], 1000, &fmu).is_ok());
}
