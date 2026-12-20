//! The `ailuros.behavior/1` regression checks of Behavior.lingua and the
//! canonical `linear-track.json` of Potentiometer.lingua: the numbers a second
//! builder must be able to predict with the same executable.
use lince_mixed_signal::behavior::{
    Analysis, ControlSpec, Definition, Dimension, Error, Expansion, Initial, Inputs, Limits,
    OccurrenceKey, Origin, Setting, Supplied, Table, admit, aggregate_check, aggregate_check_with,
    inspect, inspect_with, parse, parse_with,
};
use lince_mixed_signal::dialect::{EVALUATOR, NATIVE_DIALECT, Profile, SPICE_DIALECT};
use lince_network_solver::{Element, ElementId, Model, Node};

/// The document of Potentiometer.lingua, "What the builder saves", verbatim.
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

/// The same family with the nodes and elements of one variant substituted, so a
/// refusal case differs from the canonical document only where it means to.
fn document(nodes: &str, elements: &str) -> String {
    format!(
        r#"{{"schema":"ailuros.behavior/1","id":"linear-track","revision":"1",
            "interface":"track/1","evaluator":"lince-network-solver/0.1.0",
            "ports":["VIN","SENSE","RET"],{nodes}
            "parameters":{{"track":{{"unit":"ohm","min":100,"max":1000000}}}},
            "controls":{{"position":{{"unit":"1","min":0.01,"max":0.99,"initial":0.5}}}},
            "elements":[{elements}],
            "analyses":["dc","transient"],
            "limits":{{"taper":"linear"}},
            "provenance":{{"origin":"synthetic","validation":"analytic only"}}}}"#
    )
}

const UPPER: &str = r#"{"id":"upper","kind":"resistor","pins":["VIN","SENSE"],
                        "ohms":["mul","track",["sub",1,"position"]]}"#;
const LOWER: &str = r#"{"id":"lower","kind":"resistor","pins":["SENSE","RET"],
                        "ohms":["mul","track","position"]}"#;

fn track() -> Definition {
    parse(LINEAR_TRACK.as_bytes()).expect("the canonical document parses")
}

/// One revision of the inputs: the track from the sheet's value field and the
/// position from a timed control event.
fn knob(definition: &Definition, ohms: f64, position: f64) -> Inputs {
    Inputs::new(definition, 1, Analysis::Dc)
        .with("track", Supplied::number(ohms, Origin::Component))
        .with("position", Supplied::number(position, Origin::Stimulus))
}

/// VIN, SENSE and RET on nodes 1, 2 and 0, with private nodes from 10 and
/// element identifiers from 100.
fn occurrence(name: &str, first_node: Node, first_element: ElementId) -> OccurrenceKey {
    OccurrenceKey {
        occurrence: name.to_string(),
        ports: vec![1, 2, 0],
        first_private_node: first_node,
        first_element,
    }
}

fn element<'a>(expansion: &'a Expansion, model_id: &str) -> &'a Element {
    let (&id, _) = expansion
        .back_map
        .iter()
        .find(|(_, back)| back.element_id == model_id)
        .unwrap_or_else(|| panic!("{model_id} is not in the back map"));
    expansion
        .elements
        .iter()
        .find(|e| e.id == id)
        .expect("a back-mapped element exists")
}

fn ohms(expansion: &Expansion, model_id: &str) -> f64 {
    match element(expansion, model_id).model {
        Model::Resistor { ohms } => ohms,
        other => panic!("{model_id} lowered to {other:?}"),
    }
}

/// A chain of `count` resistors between fresh nodes, for the aggregate budget.
fn chain(count: usize) -> Vec<Element> {
    (0..count)
        .map(|i| Element {
            id: i as ElementId,
            a: i as Node,
            b: i as Node + 1,
            model: Model::Resistor { ohms: 1000. },
        })
        .collect()
}

#[test]
fn canonical_document_parses_and_validates() {
    let definition = track();
    assert_eq!(definition.schema, "ailuros.behavior/1");
    assert_eq!(definition.id, "linear-track");
    assert_eq!(definition.revision, "1");
    assert_eq!(definition.interface, "track/1");
    assert_eq!(definition.evaluator, EVALUATOR);
    // The external terminal order is the contract.
    assert_eq!(definition.ports, ["VIN", "SENSE", "RET"]);
    assert!(definition.private().is_empty());
    assert_eq!(definition.analyses, [Analysis::Dc, Analysis::Transient]);
    assert_eq!(definition.limits["taper"], "linear");
    assert_eq!(definition.provenance.origin, "synthetic Ailuros test");
    assert_eq!(definition.check(&Limits::default()), Ok(()));
    // The independent terminal map of the selected variant agrees.
    assert_eq!(definition.check_terminals(&["VIN", "SENSE", "RET"]), Ok(()));
    assert!(definition.missing().is_empty());
    assert_eq!(definition.parameters["track"].unit, "ohm");
    assert_eq!(definition.parameters["track"].min, 100.);
    assert_eq!(definition.parameters["track"].max, 1_000_000.);
    assert_eq!(
        definition.controls["position"],
        ControlSpec::Numeric {
            unit: "1".into(),
            min: 0.01,
            max: 0.99,
            initial: 0.5,
        }
    );
}

#[test]
fn quarter_travel_splits_a_ten_kilohm_track() {
    let definition = track();
    let expansion = definition
        .expand(
            &occurrence("RV1", 10, 100),
            &knob(&definition, 10_000., 0.25),
        )
        .expect("25% travel expands");
    // 7.5 kΩ above the wiper, 2.5 kΩ below it, and the sum stays 10 kΩ.
    assert_eq!(ohms(&expansion, "upper"), 7500.);
    assert_eq!(ohms(&expansion, "lower"), 2500.);
    assert_eq!(
        ohms(&expansion, "upper") + ohms(&expansion, "lower"),
        10_000.
    );
    // Declared port order: VIN, SENSE, RET on the caller's nodes 1, 2 and 0.
    assert_eq!(
        (
            element(&expansion, "upper").a,
            element(&expansion, "upper").b
        ),
        (1, 2)
    );
    assert_eq!(
        (
            element(&expansion, "lower").a,
            element(&expansion, "lower").b
        ),
        (2, 0)
    );
    assert_eq!(expansion.nodes["RV1/VIN"], 1);
    assert_eq!(expansion.nodes["RV1/SENSE"], 2);
    assert_eq!(expansion.nodes["RV1/RET"], 0);
    // Every solver element maps back to its occurrence and model field.
    let back = &expansion.back_map[&element(&expansion, "upper").id];
    assert_eq!(back.occurrence, "RV1");
    assert_eq!(back.element_id, "upper");
    assert_eq!(back.field, "ohms");
    // The Inspector can say which source supplied each effective value.
    assert_eq!(expansion.effective["track"].origin, Origin::Component);
    assert_eq!(expansion.effective["position"].origin, Origin::Stimulus);
    assert_eq!(
        expansion.effective["position"].setting,
        Setting::Number(0.25)
    );
    assert!(expansion.refusals.is_empty());
    assert!(expansion.initial.is_empty());
}

#[test]
fn an_endpoint_is_refused_and_never_clamped() {
    let definition = track();
    for requested in [0., 1.] {
        let refusal = definition
            .expand(
                &occurrence("RV1", 10, 100),
                &knob(&definition, 10_000., requested),
            )
            .expect_err("the admitted interval excludes the endpoints");
        assert_eq!(
            refusal,
            Error::OutOfRange {
                input: "position".into(),
                value: requested,
                min: 0.01,
                max: 0.99,
            }
        );
        // The report carries the request itself: 0% was not quietly made 1%.
        let Error::OutOfRange { value, .. } = refusal else {
            panic!("expected an out-of-range refusal");
        };
        assert_eq!(value, requested);
    }
    for admitted in [0.01, 0.99] {
        assert!(
            definition
                .expand(
                    &occurrence("RV1", 10, 100),
                    &knob(&definition, 10_000., admitted)
                )
                .is_ok()
        );
    }
}

#[test]
fn taper_interpolates_linearly_and_never_extrapolates() {
    let taper: Table = serde_json::from_str(
        r#"{"input_unit":"1","output_unit":"1","points":[[0,0],[0.5,0.1],[1,1]]}"#,
    )
    .expect("the sampled law parses");
    assert_eq!(taper.check("taper"), Ok(()));
    // 0.1 + (0.75 − 0.5) × (1 − 0.1) / (0.5) = 0.55, before solving anything.
    assert!((taper.interpolate("taper", 0.75).expect("inside the span") - 0.55).abs() < 1e-12);
    assert_eq!(taper.interpolate("taper", 0.).expect("the first point"), 0.);
    assert_eq!(taper.interpolate("taper", 1.).expect("the last point"), 1.);
    for outside in [-0.5, 1.5] {
        assert_eq!(
            taper.interpolate("taper", outside),
            Err(Error::OutsideTable {
                table: "taper".into(),
                at: outside,
            })
        );
    }
}

#[test]
fn a_lookup_drives_a_resistance_and_reports_what_is_outside_it() {
    let law = |points: &str| {
        document(
            &format!(
                r#""tables":{{"taper":{{"input_unit":"1","output_unit":"1","points":{points}}}}},"#
            ),
            r#"{"id":"upper","kind":"resistor","pins":["VIN","SENSE"],
                "ohms":["mul","track",["lookup","taper","position"]]}"#,
        )
    };
    let definition =
        parse(law("[[0,0],[0.5,0.1],[1,1]]").as_bytes()).expect("a sampled law parses");
    let expansion = definition
        .expand(
            &occurrence("RV1", 10, 100),
            &knob(&definition, 10_000., 0.75),
        )
        .expect("0.75 is inside the span");
    assert!((ohms(&expansion, "upper") - 5500.).abs() < 1e-9);
    let narrow = parse(law("[[0,0],[0.5,0.1]]").as_bytes()).expect("a short law parses");
    assert_eq!(
        narrow.expand(&occurrence("RV1", 10, 100), &knob(&narrow, 10_000., 0.75)),
        Err(Error::OutsideTable {
            table: "taper".into(),
            at: 0.75,
        })
    );
    // A lookup of a table the document does not declare is named by table.
    let unknown = parse(
        document(
            "",
            r#"{"id":"upper","kind":"resistor","pins":["VIN","SENSE"],
                "ohms":["mul","track",["lookup","missing","position"]]}"#,
        )
        .as_bytes(),
    )
    .expect("the document itself is well formed");
    assert_eq!(
        unknown.check(&Limits::default()),
        Err(Error::UnknownTable("missing".into()))
    );
}

#[test]
fn the_wiper_variant_expands_three_resistors_in_port_order() {
    let definition = parse(
        document(
            r#""private_nodes":["tap"],"#,
            r#"{"id":"upper","kind":"resistor","pins":["VIN","tap"],
                "ohms":["mul","track",["sub",1,"position"]]},
               {"id":"lower","kind":"resistor","pins":["tap","RET"],
                "ohms":["mul","track","position"]},
               {"id":"tip","kind":"resistor","pins":["tap","SENSE"],
                "ohms":{"value":100,"unit":"ohm"}}"#,
        )
        .as_bytes(),
    )
    .expect("the wiper-resistance variant parses");
    assert_eq!(definition.private().len(), 1);
    assert_eq!(definition.private()[0], "tap");
    let expansion = definition
        .expand(
            &occurrence("RV1", 10, 100),
            &knob(&definition, 10_000., 0.25),
        )
        .expect("the variant expands");
    assert_eq!(expansion.elements.len(), 3);
    assert_eq!(ohms(&expansion, "upper"), 7500.);
    assert_eq!(ohms(&expansion, "lower"), 2500.);
    assert_eq!(ohms(&expansion, "tip"), 100.);
    // The external port order is kept and the private node is a fresh number.
    let tap = expansion.nodes["RV1/tap"];
    assert_eq!(tap, 10);
    assert_eq!(element(&expansion, "upper").a, 1);
    assert_eq!(element(&expansion, "upper").b, tap);
    assert_eq!(element(&expansion, "lower").a, tap);
    assert_eq!(element(&expansion, "lower").b, 0);
    assert_eq!(element(&expansion, "tip").a, tap);
    assert_eq!(element(&expansion, "tip").b, 2);
    assert!(![0, 1, 2].contains(&tap));
}

#[test]
fn model_isolation() {
    let definition = parse(
        document(
            r#""private_nodes":["tap"],"#,
            r#"{"id":"upper","kind":"resistor","pins":["VIN","tap"],
                "ohms":["mul","track",["sub",1,"position"]]},
               {"id":"lower","kind":"resistor","pins":["tap","RET"],
                "ohms":["mul","track","position"]}"#,
        )
        .as_bytes(),
    )
    .expect("the variant parses");
    let first = definition
        .expand(
            &occurrence("RV1", 10, 100),
            &knob(&definition, 10_000., 0.25),
        )
        .expect("RV1 expands");
    let second = definition
        .expand(&occurrence("RV2", 20, 200), &knob(&definition, 4_700., 0.5))
        .expect("RV2 expands");
    // The same private node name, two distinct solver nodes.
    assert_eq!(first.nodes["RV1/tap"], 10);
    assert_eq!(second.nodes["RV2/tap"], 20);
    assert_ne!(first.nodes["RV1/tap"], second.nodes["RV2/tap"]);
    // Distinct element identifiers, and each keeps its own parameters.
    let ids = |expansion: &Expansion| -> Vec<ElementId> {
        expansion.elements.iter().map(|e| e.id).collect()
    };
    assert_eq!(ids(&first), [100, 101]);
    assert_eq!(ids(&second), [200, 201]);
    assert_eq!(ohms(&first, "upper"), 7500.);
    assert_eq!(ohms(&second, "upper"), 2350.);
    assert_eq!(ohms(&second, "lower"), 2350.);
    assert_eq!(first.back_map[&100].occurrence, "RV1");
    assert_eq!(second.back_map[&200].occurrence, "RV2");
    // Driving the second leaves the first exactly as it was.
    assert_eq!(ohms(&first, "lower"), 2500.);
}

#[test]
fn a_private_node_may_not_alias_an_external_node() {
    let definition = parse(
        document(
            r#""private_nodes":["tap"],"#,
            r#"{"id":"upper","kind":"resistor","pins":["VIN","tap"],
                "ohms":["mul","track",["sub",1,"position"]]},
               {"id":"lower","kind":"resistor","pins":["tap","RET"],
                "ohms":["mul","track","position"]}"#,
        )
        .as_bytes(),
    )
    .expect("the variant parses");
    let clash = OccurrenceKey {
        occurrence: "RV1".into(),
        ports: vec![1, 2, 0],
        first_private_node: 2,
        first_element: 100,
    };
    assert_eq!(
        definition.expand(&clash, &knob(&definition, 10_000., 0.25)),
        Err(Error::DuplicateId("RV1/tap aliases external node 2".into()))
    );
}

#[test]
fn model_refusal() {
    let good = track();
    let key = occurrence("RV1", 10, 100);
    let inputs = knob(&good, 10_000., 0.25);

    // A swapped wiper pin, against the variant's independent terminal map.
    assert_eq!(
        good.check_terminals(&["VIN", "RET", "SENSE"]),
        Err(Error::PortOrder(
            "port 1 is \"SENSE\" in the model and \"RET\" in the variant".into()
        ))
    );
    // A pin wired to no declared node.
    let dangling = parse(
        document(
            "",
            r#"{"id":"upper","kind":"resistor","pins":["VIN","TAP"],
                "ohms":["mul","track",["sub",1,"position"]]}"#,
        )
        .as_bytes(),
    )
    .expect("the document parses");
    assert_eq!(
        dangling.check(&Limits::default()),
        Err(Error::DanglingPin {
            element: "upper".into(),
            pin: "TAP".into(),
        })
    );
    // A dimension mismatch: ohm added to a dimensionless ratio.
    let mismatch = parse(
        document(
            "",
            r#"{"id":"upper","kind":"resistor","pins":["VIN","SENSE"],
                "ohms":["add","track","position"]}"#,
        )
        .as_bytes(),
    )
    .expect("the document parses");
    assert_eq!(
        mismatch.check(&Limits::default()),
        Err(Error::DimensionMismatch {
            at: "elements.upper.ohms".into(),
            left: "ohm".into(),
            right: "1".into(),
        })
    );
    // Division by zero, named by field.
    let divide = parse(
        document(
            "",
            r#"{"id":"upper","kind":"resistor","pins":["VIN","SENSE"],
                "ohms":["div","track",["sub","position","position"]]}"#,
        )
        .as_bytes(),
    )
    .expect("the document parses");
    assert_eq!(divide.check(&Limits::default()), Ok(()));
    assert_eq!(
        divide.expand(&key, &knob(&divide, 10_000., 0.25)),
        Err(Error::DivideByZero("elements.upper.ohms".into()))
    );
    // An unsupported evaluator is refused at the door and kept for inspection.
    let foreign = LINEAR_TRACK.replace("lince-network-solver/0.1.0", "ngspice/42");
    assert_eq!(
        parse(foreign.as_bytes()),
        Err(Error::UnsupportedEvaluator("ngspice/42".into()))
    );
    // An over-budget graph names the budget it exceeded.
    assert_eq!(
        good.check(&Limits {
            elements: 1,
            ..Limits::default()
        }),
        Err(Error::Budget {
            budget: "elements",
            limit: 1,
            found: 2,
        })
    );
    // A missing dependency: a required parameter with no default.
    let bare = Inputs::new(&good, 1, Analysis::Dc);
    assert_eq!(
        good.expand(&key, &bare),
        Err(Error::Unresolved("track".into()))
    );
    // An unknown primitive and a field the primitive does not take.
    let strange = parse(
        document(
            "",
            r#"{"id":"upper","kind":"memristor","pins":["VIN","SENSE"],"ohms":1}"#,
        )
        .as_bytes(),
    )
    .expect("the document parses");
    assert_eq!(
        strange.check(&Limits::default()),
        Err(Error::UnknownPrimitive("memristor".into()))
    );
    let extra = parse(
        document(
            "",
            r#"{"id":"upper","kind":"resistor","pins":["VIN","SENSE"],
                "ohms":{"value":100,"unit":"ohm"},"farads":1}"#,
        )
        .as_bytes(),
    )
    .expect("the document parses");
    assert_eq!(
        extra.check(&Limits::default()),
        Err(Error::UnknownField {
            element: "upper".into(),
            field: "farads".into(),
        })
    );
    // An unknown operator and an unknown input.
    let operator = parse(
        document(
            "",
            r#"{"id":"upper","kind":"resistor","pins":["VIN","SENSE"],
                "ohms":["pow","track","position"]}"#,
        )
        .as_bytes(),
    )
    .expect("the document parses");
    assert_eq!(
        operator.check(&Limits::default()),
        Err(Error::UnknownOperator("pow".into()))
    );
    let unknown = parse(
        document(
            "",
            r#"{"id":"upper","kind":"resistor","pins":["VIN","SENSE"],
                "ohms":["mul","track","angle"]}"#,
        )
        .as_bytes(),
    )
    .expect("the document parses");
    assert_eq!(
        unknown.check(&Limits::default()),
        Err(Error::UnknownInput("angle".into()))
    );
    let missing = unknown.missing();
    assert_eq!(missing.len(), 1);
    assert!(missing.contains("angle"));

    // Every refusal above left the previous definition usable.
    assert_eq!(good.check(&Limits::default()), Ok(()));
    assert_eq!(
        ohms(&good.expand(&key, &inputs).expect("still usable"), "upper"),
        7500.
    );
}

#[test]
fn duplicate_identifiers_and_keys_are_refused() {
    let twice = LINEAR_TRACK.replace(
        r#""revision": "1","#,
        r#""revision": "1",
           "revision": "2","#,
    );
    assert_eq!(
        parse(twice.as_bytes()),
        Err(Error::DuplicateKey("revision".into()))
    );
    let nested = LINEAR_TRACK.replace(
        r#""track": {"unit": "ohm", "min": 100, "max": 1000000}"#,
        r#""track": {"unit": "ohm", "min": 100, "max": 1000000, "min": 200}"#,
    );
    assert_eq!(
        parse(nested.as_bytes()),
        Err(Error::DuplicateKey("parameters.track.min".into()))
    );
    let same_element =
        parse(document("", &format!("{UPPER},{UPPER}")).as_bytes()).expect("the document parses");
    assert_eq!(
        same_element.check(&Limits::default()),
        Err(Error::DuplicateId("elements: upper".into()))
    );
    let same_node =
        parse(document(r#""private_nodes":["SENSE"],"#, &format!("{UPPER},{LOWER}")).as_bytes())
            .expect("the document parses");
    assert_eq!(
        same_node.check(&Limits::default()),
        Err(Error::DuplicateId("private_nodes: SENSE".into()))
    );
}

#[test]
fn every_per_definition_cap_reports_at_and_one_over() {
    let definition = track();
    let bytes = LINEAR_TRACK.as_bytes();
    // 128 KiB of document, here injected as the exact length and one less.
    let at = Limits {
        document_bytes: bytes.len(),
        ..Limits::default()
    };
    assert!(parse_with(bytes, &at).is_ok());
    assert_eq!(
        parse_with(
            bytes,
            &Limits {
                document_bytes: bytes.len() - 1,
                ..Limits::default()
            }
        ),
        Err(Error::Budget {
            budget: "document bytes",
            limit: bytes.len() - 1,
            found: bytes.len(),
        })
    );
    // Three external ports.
    assert_eq!(
        definition.check(&Limits {
            ports: 3,
            ..Limits::default()
        }),
        Ok(())
    );
    assert_eq!(
        definition.check(&Limits {
            ports: 2,
            ..Limits::default()
        }),
        Err(Error::Budget {
            budget: "external ports",
            limit: 2,
            found: 3,
        })
    );
    // Eight total input parameters and controls; this document uses two.
    assert_eq!(
        definition.check(&Limits {
            inputs: 2,
            ..Limits::default()
        }),
        Ok(())
    );
    assert_eq!(
        definition.check(&Limits {
            inputs: 1,
            ..Limits::default()
        }),
        Err(Error::Budget {
            budget: "input parameters and controls",
            limit: 1,
            found: 2,
        })
    );
    // Elements.
    assert_eq!(
        definition.check(&Limits {
            elements: 2,
            ..Limits::default()
        }),
        Ok(())
    );
    assert_eq!(
        definition.check(&Limits {
            elements: 1,
            ..Limits::default()
        }),
        Err(Error::Budget {
            budget: "elements",
            limit: 1,
            found: 2,
        })
    );
    // Private nodes.
    let tapped = parse(
        document(
            r#""private_nodes":["tap"],"#,
            r#"{"id":"upper","kind":"resistor","pins":["VIN","tap"],
                "ohms":["mul","track",["sub",1,"position"]]},
               {"id":"lower","kind":"resistor","pins":["tap","RET"],
                "ohms":["mul","track","position"]}"#,
        )
        .as_bytes(),
    )
    .expect("the variant parses");
    assert_eq!(
        tapped.check(&Limits {
            private_nodes: 1,
            ..Limits::default()
        }),
        Ok(())
    );
    assert_eq!(
        tapped.check(&Limits {
            private_nodes: 0,
            ..Limits::default()
        }),
        Err(Error::Budget {
            budget: "private nodes",
            limit: 0,
            found: 1,
        })
    );
    // Sixteen levels of expression nesting; this document uses two.
    assert_eq!(
        definition.check(&Limits {
            nesting: 2,
            ..Limits::default()
        }),
        Ok(())
    );
    assert_eq!(
        definition.check(&Limits {
            nesting: 1,
            ..Limits::default()
        }),
        Err(Error::Nesting(1))
    );
}

#[test]
fn the_aggregate_respects_the_native_group_limits() {
    // 512 unknowns: a chain of 512 resistors spans 513 nodes, one of them the
    // group's reference.
    assert_eq!(aggregate_check(&chain(512), 0, 0), Ok(()));
    assert_eq!(
        aggregate_check(&chain(513), 0, 0),
        Err(Error::Budget {
            budget: "group unknowns",
            limit: 512,
            found: 513,
        })
    );
    // An instrument load is charged against the same budget.
    assert_eq!(
        aggregate_check(&chain(512), 1, 0),
        Err(Error::Budget {
            budget: "group unknowns",
            limit: 512,
            found: 513,
        })
    );
    // 4096 elements per group, counted in parallel so the unknowns stay small.
    let bank = |count: usize| -> Vec<Element> {
        (0..count)
            .map(|i| Element {
                id: i as ElementId,
                a: 0,
                b: 1,
                model: Model::Resistor { ohms: 1000. },
            })
            .collect()
    };
    assert_eq!(aggregate_check(&bank(4096), 0, 0), Ok(()));
    assert_eq!(
        aggregate_check(&bank(4096), 0, 1),
        Err(Error::Budget {
            budget: "group elements",
            limit: 4096,
            found: 4097,
        })
    );
    // A branch current uses an unknown too: a capacitor adds one to its group.
    let storage = vec![
        Element {
            id: 1,
            a: 1,
            b: 0,
            model: Model::Resistor { ohms: 1000. },
        },
        Element {
            id: 2,
            a: 1,
            b: 0,
            model: Model::Capacitor {
                farads: 1e-6,
                initial_volts: 0.,
            },
        },
    ];
    assert_eq!(
        aggregate_check_with(
            &storage,
            0,
            0,
            &Limits {
                group_unknowns: 2,
                ..Limits::default()
            }
        ),
        Ok(())
    );
    assert_eq!(
        aggregate_check_with(
            &storage,
            0,
            0,
            &Limits {
                group_unknowns: 1,
                ..Limits::default()
            }
        ),
        Err(Error::Budget {
            budget: "group unknowns",
            limit: 1,
            found: 2,
        })
    );
}

#[test]
fn a_switch_needs_an_off_resistance_at_least_as_large() {
    let switched = |on: &str, off: &str| {
        format!(
            r#"{{"schema":"ailuros.behavior/1","id":"relay","revision":"1",
                "interface":"relay/1","evaluator":"lince-network-solver/0.1.0",
                "ports":["A","B"],
                "controls":{{"engaged":{{"initial":true}}}},
                "elements":[{{"id":"sw","kind":"switch","pins":["A","B"],
                    "closed":"engaged",
                    "on_ohms":{{"value":{on},"unit":"ohm"}},
                    "off_ohms":{{"value":{off},"unit":"ohm"}}}}],
                "analyses":["dc"],"limits":{{"bounce":"unmodeled"}},
                "provenance":{{"origin":"synthetic","validation":"analytic only"}}}}"#
        )
    };
    let key = OccurrenceKey {
        occurrence: "SW1".into(),
        ports: vec![1, 0],
        first_private_node: 10,
        first_element: 100,
    };
    let good = parse(switched("100", "1000000").as_bytes()).expect("the relay parses");
    let expansion = good
        .expand(&key, &Inputs::new(&good, 1, Analysis::Dc))
        .expect("the relay expands");
    assert_eq!(
        element(&expansion, "sw").model,
        Model::Switch {
            closed: true,
            on_ohms: 100.,
            off_ohms: 1_000_000.,
        }
    );
    assert_eq!(expansion.back_map[&100].field, "on_ohms");
    // Equal resistances are admitted; a smaller off resistance is not.
    let equal = parse(switched("100", "100").as_bytes()).expect("the relay parses");
    assert!(
        equal
            .expand(&key, &Inputs::new(&equal, 1, Analysis::Dc))
            .is_ok()
    );
    let smaller = parse(switched("100", "50").as_bytes()).expect("the relay parses");
    assert_eq!(
        smaller.expand(&key, &Inputs::new(&smaller, 1, Analysis::Dc)),
        Err(Error::OutOfRange {
            input: "elements.sw.off_ohms".into(),
            value: 50.,
            min: 100.,
            max: f64::MAX,
        })
    );
    // A boolean field takes a boolean control, never a numeric one.
    let numeric = parse(
        switched("100", "1000000")
            .replace(
                r#""engaged":{"initial":true}"#,
                r#""engaged":{"unit":"1","min":0,"max":1,"initial":1}"#,
            )
            .as_bytes(),
    )
    .expect("the relay parses");
    assert_eq!(
        numeric.check(&Limits::default()),
        Err(Error::NotBoolean("elements.sw.closed: engaged".into()))
    );
}

#[test]
fn a_diode_needs_positive_constants_and_its_anode_first() {
    let diode = |saturation: &str, thermal: &str| {
        format!(
            r#"{{"schema":"ailuros.behavior/1","id":"signal-diode","revision":"1",
                "interface":"diode/1","evaluator":"lince-network-solver/0.1.0",
                "ports":["ANODE","CATHODE"],
                "elements":[{{"id":"d1","kind":"diode","pins":["ANODE","CATHODE"],
                    "saturation_amps":{{"value":{saturation},"unit":"ampere"}},
                    "thermal_volts":{{"value":{thermal},"unit":"volt"}}}}],
                "analyses":["dc"],
                "limits":{{"breakdown":"unmodeled","self_heating":"unmodeled"}},
                "provenance":{{"origin":"synthetic","validation":"analytic only"}}}}"#
        )
    };
    let key = OccurrenceKey {
        occurrence: "D1".into(),
        ports: vec![1, 0],
        first_private_node: 10,
        first_element: 100,
    };
    // The synthetic constants of the diode_curve check: 1 nA and 25 mV.
    let good = parse(diode("1e-9", "0.025").as_bytes()).expect("the diode parses");
    let expansion = good
        .expand(&key, &Inputs::new(&good, 1, Analysis::Dc))
        .expect("the diode expands");
    let d1 = element(&expansion, "d1");
    assert_eq!(
        d1.model,
        Model::Diode {
            saturation_amps: 1e-9,
            thermal_volts: 0.025,
        }
    );
    // Anode first: positive current flows from the first terminal to the second.
    assert_eq!((d1.a, d1.b), (1, 0));
    for (saturation, thermal, field, value) in [
        ("0", "0.025", "saturation_amps", 0.),
        ("-1e-9", "0.025", "saturation_amps", -1e-9),
        ("1e-9", "0", "thermal_volts", 0.),
    ] {
        let refused = parse(diode(saturation, thermal).as_bytes()).expect("the diode parses");
        assert_eq!(
            refused.check(&Limits::default()),
            Err(Error::OutOfRange {
                input: format!("elements.d1.{field}"),
                value,
                min: f64::MIN_POSITIVE,
                max: f64::MAX,
            })
        );
    }
}

#[test]
fn storage_takes_a_number_or_an_explicit_equilibrium() {
    let storage = |kind: &str, field: &str, size: &str, initial: &str| {
        format!(
            r#"{{"schema":"ailuros.behavior/1","id":"store","revision":"1",
                "interface":"store/1","evaluator":"lince-network-solver/0.1.0",
                "ports":["A","B"],
                "elements":[{{"id":"s1","kind":"{kind}","pins":["A","B"],
                    {size},"{field}":{initial}}}],
                "analyses":["dc","transient"],"limits":{{"leakage":"unmodeled"}},
                "provenance":{{"origin":"synthetic","validation":"analytic only"}}}}"#
        )
    };
    let key = OccurrenceKey {
        occurrence: "C1".into(),
        ports: vec![1, 0],
        first_private_node: 10,
        first_element: 100,
    };
    let farads = r#""farads":{"value":1e-6,"unit":"farad"}"#;
    let henries = r#""henries":{"value":0.01,"unit":"henry"}"#;
    // A stated initial voltage is carried into the model.
    let stated = parse(
        storage(
            "capacitor",
            "initial_volts",
            farads,
            r#"{"value":2,"unit":"volt"}"#,
        )
        .as_bytes(),
    )
    .expect("the capacitor parses");
    let expansion = stated
        .expand(&key, &Inputs::new(&stated, 1, Analysis::Transient))
        .expect("the capacitor expands");
    assert_eq!(
        element(&expansion, "s1").model,
        Model::Capacitor {
            farads: 1e-6,
            initial_volts: 2.,
        }
    );
    assert_eq!(expansion.initial[&100], Initial::Volts(2.));
    // The explicit equilibrium marker is surfaced, not invented: the caller
    // solves the DC operating point and applies it before any transient run.
    for (kind, field, size) in [
        ("capacitor", "initial_volts", farads),
        ("inductor", "initial_amps", henries),
    ] {
        let settled = parse(storage(kind, field, size, r#""equilibrium""#).as_bytes())
            .expect("the equilibrium marker parses");
        let expansion = settled
            .expand(&key, &Inputs::new(&settled, 1, Analysis::Transient))
            .expect("the element expands");
        assert_eq!(expansion.initial[&100], Initial::Equilibrium);
        // The expanded model carries a placeholder of zero, never a guess.
        match element(&expansion, "s1").model {
            Model::Capacitor { initial_volts, .. } => assert_eq!(initial_volts, 0.),
            Model::Inductor { initial_amps, .. } => assert_eq!(initial_amps, 0.),
            other => panic!("{kind} lowered to {other:?}"),
        }
    }
    // A capacitance must still be positive and dimensionally a farad.
    let wrong = parse(
        storage(
            "capacitor",
            "initial_volts",
            r#""farads":{"value":1e-6,"unit":"ohm"}"#,
            "0",
        )
        .as_bytes(),
    )
    .expect("the capacitor parses");
    assert_eq!(
        wrong.check(&Limits::default()),
        Err(Error::DimensionMismatch {
            at: "elements.s1.farads".into(),
            left: "ohm".into(),
            right: "farad".into(),
        })
    );
}

#[test]
fn a_parameter_without_a_default_stays_unresolved() {
    let definition = track();
    assert_eq!(definition.parameters["track"].default, None);
    let bare = Inputs::new(&definition, 1, Analysis::Dc);
    assert_eq!(
        definition.resolve(&bare),
        Err(Error::Unresolved("track".into()))
    );
    // Nothing fell back to zero: the value appears only once something supplies it.
    let supplied = definition
        .resolve(
            &bare
                .clone()
                .with("track", Supplied::number(10_000., Origin::Component)),
        )
        .expect("a supplied value resolves");
    assert_eq!(
        supplied.effective["track"].setting,
        Setting::Number(10_000.)
    );
    assert_eq!(supplied.origin("track"), Some(&Origin::Component));
    // A declared default is used, with its own source.
    let defaulted = LINEAR_TRACK.replace(
        r#""unit": "ohm", "min": 100, "max": 1000000"#,
        r#""unit": "ohm", "min": 100, "max": 1000000, "default": 10000"#,
    );
    let definition = parse(defaulted.as_bytes()).expect("a default parses");
    let resolved = definition
        .resolve(&Inputs::new(&definition, 1, Analysis::Dc))
        .expect("the default resolves");
    assert_eq!(resolved.origin("track"), Some(&Origin::Default));
    assert_eq!(resolved.number("track"), Ok(10_000.));
    assert_eq!(resolved.number("position"), Ok(0.5));
}

#[test]
fn one_revision_of_the_inputs_updates_both_resistances_at_once() {
    let definition = track();
    let batch = definition
        .evaluate(&knob(&definition, 10_000., 0.25))
        .expect("one atomic batch");
    assert_eq!(batch.len(), 2);
    assert_eq!(batch["upper"], Model::Resistor { ohms: 7500. });
    assert_eq!(batch["lower"], Model::Resistor { ohms: 2500. });
    // An invalid second value refuses the whole evaluation: nothing partial is
    // published, so no probe can observe half a potentiometer update.
    assert_eq!(
        definition.evaluate(&knob(&definition, 10_000., 1.5)),
        Err(Error::OutOfRange {
            input: "position".into(),
            value: 1.5,
            min: 0.01,
            max: 0.99,
        })
    );
    assert_eq!(
        definition.evaluate(&knob(&definition, 10_000., 0.25)),
        Ok(batch)
    );
    // A stale input set is refused before anything is evaluated.
    let mut stale = knob(&definition, 10_000., 0.25);
    stale.model_revision = "2".into();
    assert_eq!(
        definition.evaluate(&stale),
        Err(Error::Stale {
            expected: "linear-track@1".into(),
            found: "linear-track@2".into(),
        })
    );
    // An analysis the definition does not declare is refused by name.
    let dc_only = LINEAR_TRACK.replace(r#"["dc", "transient"]"#, r#"["dc"]"#);
    let dc_only = parse(dc_only.as_bytes()).expect("the document parses");
    let mut transient = knob(&dc_only, 10_000., 0.25);
    transient.analysis = Analysis::Transient;
    assert_eq!(
        dc_only.evaluate(&transient),
        Err(Error::UnsupportedAnalysis("transient".into()))
    );
}

#[test]
fn an_override_is_admitted_only_when_the_study_enables_it() {
    let definition = track();
    let measured = Origin::Measured {
        source: "unit 7, bench meter".into(),
    };
    let mut inputs = knob(&definition, 10_000., 0.25);
    inputs.values.insert(
        "position".into(),
        Supplied {
            setting: Setting::Number(0.75),
            origin: measured.clone(),
        },
    );
    // Not enabled: the measured value is refused and the control's initial
    // value stands, with the reason recorded.
    let refused = definition.resolve(&inputs).expect("a fallback exists");
    assert_eq!(refused.number("position"), Ok(0.5));
    assert_eq!(refused.origin("position"), Some(&Origin::Default));
    assert_eq!(refused.refusals.len(), 1);
    assert_eq!(refused.refusals[0].object, "position");
    // Enabled: the measured value wins and keeps its named source.
    inputs.overrides = true;
    let accepted = definition
        .resolve(&inputs)
        .expect("the override is admitted");
    assert_eq!(accepted.number("position"), Ok(0.75));
    assert_eq!(accepted.origin("position"), Some(&measured));
    assert!(accepted.refusals.is_empty());
    // A measured override with no source is refused outright.
    inputs.values.insert(
        "position".into(),
        Supplied {
            setting: Setting::Number(0.75),
            origin: Origin::Measured {
                source: "  ".into(),
            },
        },
    );
    assert!(matches!(definition.resolve(&inputs), Err(Error::Schema(_))));
}

#[test]
fn the_three_source_profiles_stay_distinct() {
    assert_eq!(admit("ailuros.behavior/1", EVALUATOR), Ok(()));
    // This reader refuses both dialects of the existing importer.
    for dialect in [NATIVE_DIALECT, SPICE_DIALECT] {
        assert!(matches!(admit(dialect, EVALUATOR), Err(Error::Schema(_))));
        let foreign = LINEAR_TRACK.replace("ailuros.behavior/1", dialect);
        assert!(matches!(parse(foreign.as_bytes()), Err(Error::Schema(_))));
    }
    // And the existing importer refuses this profile.
    assert!(Profile::admit(EVALUATOR, "ailuros.behavior/1").is_err());
    assert_eq!(
        admit("ailuros.behavior/1", "fmi/2.0"),
        Err(Error::UnsupportedEvaluator("fmi/2.0".into()))
    );
}

/// Behavior, "Preserve unsupported versions for inspection": a document naming an
/// evaluator this installation does not run, or a later schema version with a field
/// this reader has never seen, is still refused by `parse`, and its header reads
/// back exactly as written for the builder to inspect. Only bytes that are not a
/// JSON object, or more bytes than the cap, have no header.
#[test]
fn an_unsupported_version_is_refused_and_still_inspectable() {
    let foreign = LINEAR_TRACK.replace("lince-network-solver/0.1.0", "ngspice/42");
    assert_eq!(
        parse(foreign.as_bytes()),
        Err(Error::UnsupportedEvaluator("ngspice/42".into()))
    );
    let header = inspect(foreign.as_bytes()).expect("the header reads");
    assert_eq!(header.schema.as_deref(), Some("ailuros.behavior/1"));
    assert_eq!(header.id.as_deref(), Some("linear-track"));
    assert_eq!(header.revision.as_deref(), Some("1"));
    assert_eq!(header.interface.as_deref(), Some("track/1"));
    assert_eq!(header.evaluator.as_deref(), Some("ngspice/42"));
    assert_eq!(
        header.admitted(),
        Err(Error::UnsupportedEvaluator("ngspice/42".into()))
    );
    assert_eq!(
        header.to_string(),
        "schema ailuros.behavior/1, model linear-track revision 1, interface track/1, \
         evaluator ngspice/42"
    );

    // A later version: another schema and a field version 1 does not know.
    let later = LINEAR_TRACK
        .replace("ailuros.behavior/1", "ailuros.behavior/2")
        .replace(
            "\"revision\": \"1\",",
            "\"revision\": \"4\", \"wear\": {\"cycles\": 10000},",
        );
    assert!(later.contains("\"wear\""), "the later field is in the document");
    assert!(matches!(parse(later.as_bytes()), Err(Error::Schema(_))));
    let header = inspect(later.as_bytes()).expect("the later header reads");
    assert_eq!(header.schema.as_deref(), Some("ailuros.behavior/2"));
    assert_eq!(header.revision.as_deref(), Some("4"));
    assert_eq!(header.evaluator.as_deref(), Some(EVALUATOR));
    assert!(matches!(header.admitted(), Err(Error::Schema(_))));

    // The admitted document's header agrees with what parse reads.
    let header = inspect(LINEAR_TRACK.as_bytes()).expect("reads");
    assert_eq!(header.admitted(), Ok(()));
    assert_eq!(header.id.as_deref(), Some(track().id.as_str()));

    // A missing field is said as missing, never guessed.
    let bare = inspect(br#"{"schema":"ailuros.behavior/9"}"#).expect("reads");
    assert_eq!(bare.id, None);
    assert!(bare.to_string().contains("model not stated revision not stated"));

    // Only what is not a JSON object, or is over the cap, has no header.
    assert!(matches!(inspect(b"not json"), Err(Error::Schema(_))));
    assert!(matches!(inspect(b"[1, 2]"), Err(Error::Schema(_))));
    assert_eq!(
        inspect_with(
            LINEAR_TRACK.as_bytes(),
            &Limits {
                document_bytes: 64,
                ..Limits::default()
            }
        ),
        Err(Error::Budget {
            budget: "document bytes",
            limit: 64,
            found: LINEAR_TRACK.len(),
        })
    );
}

#[test]
fn units_and_dimensions_are_inferred_through_an_expression() {
    assert_eq!(Dimension::parse("at", "ohm"), Ok(Dimension::OHM));
    assert_eq!(Dimension::parse("at", "1"), Ok(Dimension::ONE));
    assert_eq!(
        Dimension::parse("parameters.track.unit", "kiloohm"),
        Err(Error::UnknownUnit {
            at: "parameters.track.unit".into(),
            unit: "kiloohm".into(),
        })
    );
    // ohm × 1 is an ohm; volt ÷ ohm is an ampere; ohm × ohm is neither.
    assert_eq!(Dimension::OHM.times(Dimension::ONE), Ok(Dimension::OHM));
    assert_eq!(Dimension::VOLT.over(Dimension::OHM), Ok(Dimension::AMPERE));
    assert_eq!(
        Dimension::OHM.times(Dimension::OHM).map(|d| d.to_string()),
        Ok("m^4·kg^2·s^-6·A^-4".to_string())
    );
    assert_eq!(Dimension::ONE.to_string(), "1");
    // An undeclared unit inside a quantity is named with its field.
    let strange = parse(
        document(
            "",
            r#"{"id":"upper","kind":"resistor","pins":["VIN","SENSE"],
                "ohms":{"value":100,"unit":"kiloohm"}}"#,
        )
        .as_bytes(),
    )
    .expect("the document parses");
    assert_eq!(
        strange.check(&Limits::default()),
        Err(Error::UnknownUnit {
            at: "elements.upper.ohms".into(),
            unit: "kiloohm".into(),
        })
    );
}

/// `diode_curve` (Behavior.lingua): the native diode against `I = Is × (exp(V / Vt) − 1)` with
/// the synthetic Is = 1 nA and Vt = 25 mV, at −0.10, 0 and +0.10 V across anode and cathode,
/// signed current within 1 pA, then with the orientation reversed. By hand: e^4 = 54.598150,
/// so +0.10 V carries 53.598150 nA and −0.10 V carries (e^−4 − 1) nA = −0.981684 nA. Optical
/// output, reverse breakdown and self-heating are outside this claim and the model says so.
#[test]
fn diode_curve() {
    use lince_mixed_signal::behavior::curve;
    let text = r#"{"schema":"ailuros.behavior/1","id":"signal-diode","revision":"1",
        "interface":"diode/1","evaluator":"lince-network-solver/0.1.0",
        "ports":["ANODE","CATHODE"],
        "elements":[{"id":"d1","kind":"diode","pins":["ANODE","CATHODE"],
            "saturation_amps":{"value":1e-9,"unit":"ampere"},
            "thermal_volts":{"value":0.025,"unit":"volt"}}],
        "analyses":["dc"],
        "limits":{"optical":"unmodeled","breakdown":"unmodeled","self_heating":"unmodeled"},
        "provenance":{"origin":"synthetic","validation":"analytic only"}}"#;
    let diode = parse(text.as_bytes()).expect("the diode parses");
    diode.check(&Limits::default()).expect("the diode checks");
    let inputs = Inputs::new(&diode, 1, Analysis::Dc);
    let shockley = |v: f64| 1e-9 * ((v / 0.025).exp() - 1.);
    let volts = [-0.10, 0., 0.10];

    let forward = curve(&diode, &inputs, ("ANODE", "CATHODE"), &volts).expect("it solves");
    assert_eq!(forward.len(), 3);
    for point in &forward {
        let expected = shockley(point.volts);
        assert!(
            (point.amps - expected).abs() <= 1e-12,
            "{} V: {} A against {expected} A",
            point.volts,
            point.amps
        );
    }
    // The hand values, so the formula above is checked too.
    assert!((forward[2].amps - 53.598150e-9).abs() <= 1e-12, "{:?}", forward[2]);
    assert!((forward[0].amps + 0.981684e-9).abs() <= 1e-12, "{:?}", forward[0]);
    assert!(forward[1].amps.abs() <= 1e-12, "{:?}", forward[1]);

    // Reversed: the stimulus holds the cathode V above the anode, so the diode sees −V and the
    // current entering the cathode is the diode's own current reversed.
    let reverse = curve(&diode, &inputs, ("CATHODE", "ANODE"), &volts).expect("it solves");
    for point in &reverse {
        let expected = -shockley(-point.volts);
        assert!(
            (point.amps - expected).abs() <= 1e-12,
            "reversed, {} V: {} A against {expected} A",
            point.volts,
            point.amps
        );
    }
    assert!((reverse[2].amps - 0.981684e-9).abs() <= 1e-12, "{:?}", reverse[2]);

    // A port outside the stimulus, or one the model lacks, is refused.
    assert!(curve(&diode, &inputs, ("ANODE", "GATE"), &volts).is_err());
    assert!(curve(&diode, &inputs, ("ANODE", "ANODE"), &volts).is_err());
    let limits = diode.limits.get("breakdown").map(String::as_str);
    assert_eq!(limits, Some("unmodeled"), "outside the claim, and said");
}

#[test]
fn the_editor_compares_a_loaded_tap_by_stimulus_and_units() {
    use lince_mixed_signal::behavior::sweep::Stimulus;

    let definition = track();
    let inputs = Inputs::new(&definition, 1, Analysis::Dc)
        .with("track", Supplied::number(10_000., Origin::Component));
    let mut fixture = Stimulus {
        plus: "VIN".into(),
        minus: "RET".into(),
        tap: Some("SENSE".into()),
        load_ohms: Some(10_000.),
        source_ohms: 0.,
        control: Some("position".into()),
        supply_v: 5.,
        range: [0.25, 0.75],
        count: 3,
    };
    let response = fixture.solve(&definition, &inputs).unwrap();
    let mut expected = response.clone();
    for [x, y] in &mut expected.points {
        *y = 5. * *x / (1. + *x * (1. - *x));
    }
    assert_eq!(response.compare(&expected, 1e-6).unwrap().first_outside, None);
    assert!((response.points[1][1] - 2.).abs() < 1e-6);
    expected.points[1][1] = 2.5;
    assert_eq!(response.compare(&expected, 1e-6).unwrap().first_outside, Some(1));
    expected.points.reverse();
    assert!(response.compare(&expected, 1e-6).is_err());
    fixture.tap = None;
    fixture.load_ohms = None;
    assert!(fixture.solve(&definition, &inputs).is_err());
}

#[test]
fn a_study_can_mask_then_reveal_the_typed_sheet_value() {
    let mut d=track();
    d.parameters.get_mut("track").unwrap().field=Some("Value".into());
    let mut inputs=Inputs::new(&d,9,Analysis::Dc);
    inputs.bind_fields(&d,|field,unit|{
        assert_eq!((field,unit),("Value","ohm"));
        Ok(4700.)
    }).unwrap();
    let measured=Origin::Measured{source:"RV7 · meter run 17".into()};
    inputs=inputs.with("track",Supplied::number(4696.,measured.clone()));
    let component=d.resolve(&inputs).unwrap();
    assert_eq!(component.origin("track"),Some(&Origin::Component));
    assert_eq!(component.number("track"),Ok(4700.));
    inputs.overrides=true;
    let other=d.resolve(&inputs).unwrap();
    assert_eq!(other.number("track"),Ok(4696.));
    assert_eq!(other.origin("track"),Some(&measured));
    inputs.overrides=false;
    assert!(inputs.bind_fields(&d,|_,_|Ok(f64::NAN)).is_err());
    assert_eq!(d.resolve(&inputs).unwrap().number("track"),Ok(4700.));
    inputs.bind_fields(&d,|_,_|Ok(10000.)).unwrap();
    assert_eq!(d.resolve(&inputs).unwrap().number("track"),Ok(10000.));
    inputs.overrides = true;
    inputs = inputs.with("track", Supplied::number(3300., Origin::Component));
    assert_eq!(d.resolve(&inputs).unwrap().number("track"), Ok(4696.));
    inputs.overrides = false;
    assert_eq!(d.resolve(&inputs).unwrap().number("track"), Ok(3300.));
    let mut direct = knob(&d, 10000., 0.5);
    direct.bind_fields(&d, |_,_| Ok(2200.)).unwrap();
    assert_eq!(d.resolve(&direct).unwrap().number("track"), Ok(2200.));
    assert!(d.resolve(&direct.clone().with("track",Supplied::number(1000.,Origin::Stimulus))).is_err());
    assert!(d.resolve(&direct.with("position",Supplied::number(0.5,Origin::Default))).is_err());
}


#[test]
fn contact_graph_edited_then_reopened_with_two_independent_wipers() {
    use lince_mixed_signal::behavior::compose::{Draft, Edit, Term};
    use lince_network_solver::groups;
    let original = Draft::read(LINEAR_TRACK.as_bytes()).unwrap();
    let mut edit = original.revision("contact-test", "2").unwrap()
        .apply(Edit::AddNode("tap".into())).unwrap();
    for (id, ends) in [("upper", ["VIN", "tap"]), ("lower", ["tap", "RET"])] {
        edit = edit.apply(Edit::Reconnect {
            key: id.into(), pins: ends.map(str::to_string),
        }).unwrap();
    }
    let connected = edit.apply(Edit::Element {
        key: "tip".into(),
        kind: "resistor".into(),
        pins: ["tap".into(), "SENSE".into()],
        values: vec![Term::Constant(100.)],
        gate: None,
    }).unwrap();
    let limit = |statement: &str| Edit::Limit { key: "wiper".into(), statement: statement.into() };
    assert!(connected.apply(limit("   ")).is_err());
    let bytes = connected.apply(limit("100 ohm series contact")).unwrap().bytes().unwrap();
    let d = parse(&bytes).unwrap();
    assert_eq!(d.ports, ["VIN", "SENSE", "RET"]);
    assert_eq!(d.private(), ["tap"]);
    assert_eq!(d.limits["wiper"], "100 ohm series contact");
    assert_eq!(original.definition().unwrap().limits["wiper"], "ideal");
    assert_eq!(
        d.elements[2].fields["ohms"],
        lince_mixed_signal::behavior::Value::Quantity {
            value: 100.,
            unit: "ohm".into(),
        }
    );
    assert!(d.provenance.validation.contains("awaiting comparison"));
    let r1 = occurrence("RV1", 10, 100);
    let r2 = OccurrenceKey { ports: vec![1, 3, 0], ..occurrence("RV2", 20, 200) };
    for (p, q) in [(0.5, 0.75), (0.25, 0.5), (0.4, 0.6)] {
        let left = d.expand(&r1, &knob(&d, 10_000., p)).unwrap();
        let right = d.expand(&r2, &knob(&d, 10_000., q)).unwrap();
        assert_ne!(left.nodes["RV1/tap"], right.nodes["RV2/tap"]);
        let mut circuit = vec![Element { id: 1, a: 1, b: 0, model: Model::Voltage { volts: 5. } }];
        circuit.extend(left.elements);
        circuit.extend(right.elements);
        for load in [None, Some(2), Some(3)] {
            let mut measured = circuit.clone();
            if let Some(a) = load {
                measured.push(Element { id: 2, a, b: 0, model: Model::Resistor { ohms: 10_000. } });
            }
            let g = groups(13, 1, &measured, &[0]).unwrap().remove(0);
            for (terminal, position) in [(2,p), (3,q)] {
                // Thevenin voltage and resistance looking into the unloaded wiper.
                let open = 5. * position;
                let source = 10_000. * position * (1. - position) + 100.;
                let want = if Some(terminal) == load {
                    open * 10_000. / (10_000. + source)
                } else { open };
                let actual = g.volts(terminal).unwrap();
                assert!((actual-want).abs() <= 0.001, "node {terminal}, p={p}, q={q}, load={load:?}: {actual} V vs {want} V");
            }
        }
    }
}
