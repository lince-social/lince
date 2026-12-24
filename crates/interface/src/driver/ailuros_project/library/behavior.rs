#[cfg(test)]
pub(crate) mod blink;
mod bindings;
pub(crate) mod composer;
mod import;
mod origin;
mod starting;
mod devices;
pub(super) mod refresh;

pub(crate) use bindings::controls as bindings_controls;
pub(crate) use import::controls as import_controls;
pub(crate) use origin::controls as origin_controls;
pub(crate) use starting::controls as starting_controls;

use lince_ailuros_project::session::sha256_hex;
use lince_content::reactive::RtExt;
use lince_ecad::kicad::component::{ComponentDraft, ModelLink};
use lince_mixed_signal::behavior::{self, Definition, Limits};
use lince_mixed_signal::trigger::{self, Input};
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    Resistor,
    Potentiometer,
    Diode,
    Trigger,
    Capacitor,
    Inductor,
    Switch,
    Led,
}

impl Family {
    pub(crate) fn parse(text: &str) -> Result<Family, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "resistor" => Ok(Family::Resistor),
            "linear potentiometer" | "potentiometer" | "variable resistor" => {
                Ok(Family::Potentiometer)
            }
            "diode" => Ok(Family::Diode),
            "schmitt trigger" | "inverting schmitt trigger" | "trigger" => Ok(Family::Trigger),
            "capacitor" => Ok(Family::Capacitor),
            "inductor" => Ok(Family::Inductor),
            "switch" => Ok(Family::Switch),
            "led" | "light-emitting diode" | "light emitting diode" => Ok(Family::Led),
            other => Err(format!(
                "Component family {other:?} has no behavior here; use Resistor, Capacitor, \
                 Inductor, Switch, Linear potentiometer, Diode, LED or Schmitt trigger"
            )),
        }
    }

    pub(crate) fn ports(self) -> &'static [&'static str] {
        match self {
            Family::Resistor => &["A", "B"],
            Family::Potentiometer => &["VIN", "SENSE", "RET"],
            Family::Diode => &["A", "K"],
            Family::Trigger => &trigger::BLINK_PORTS,
            Family::Capacitor | Family::Inductor | Family::Switch => &["A", "B"],
            Family::Led => &["A", "K"],
        }
    }

    fn value(self) -> (&'static str, &'static str) {
        match self {
            Family::Resistor => ("Ω", "resistance"),
            Family::Potentiometer => ("Ω", "track resistance"),
            Family::Diode => ("A", "saturation current"),
            Family::Trigger => ("s", "sampling period"),
            Family::Capacitor => ("F", "capacitance"),
            Family::Inductor => ("H", "inductance"),
            Family::Switch => ("Ω", "on resistance"),
            Family::Led => ("A", "forward current at 2 V"),
        }
    }
}

fn unit_word(unit: &str) -> &'static str {
    match unit {
        "Ω" => "ohms",
        "A" => "amperes",
        "F" => "farads",
        "H" => "henries",
        "s" => "seconds",
        _ => "its own unit",
    }
}

const OFF_OHMS: f64 = 1e12;

const LED_VOLTS: f64 = 2.;

fn trigger_input(value: &str) -> Result<Input, String> {
    let text = value.trim();
    if matches!(
        text.to_ascii_lowercase().as_str(),
        "continuous" | "continuous crossing"
    ) {
        return Ok(Input::Continuous);
    }
    let quantity = super::super::bench::parse(text).map_err(|e| {
        format!("{e}; a trigger's input is \"continuous\" or a sampling period such as 1 ms")
    })?;
    if quantity.unit != "s" {
        return Err(format!(
            "{}: a trigger's input is \"continuous\" or a sampling period in seconds, not {}",
            quantity.text, quantity.unit
        ));
    }
    if !(quantity.value.is_finite() && quantity.value > 0.) {
        return Err(format!("{}: a sampling period is above zero", quantity.text));
    }
    Ok(Input::Sampled {
        period_seconds: quantity.value,
    })
}

const THERMAL_VOLTS: f64 = 0.025;

const STIMULUS: [f64; 3] = [-0.10, 0., 0.10];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Authored {
    pub(crate) definition: Definition,
    pub(crate) bytes: Vec<u8>,
    pub(crate) file: String,
}

fn slug(ohms: f64) -> String {
    format!("{ohms}").replace('.', "p").replace('-', "m")
}

pub(crate) fn author(family: Family, value: &str, evaluator: &str) -> Result<Authored, String> {
    let input = match family {
        Family::Trigger => Some(trigger_input(value)?),
        _ => None,
    };
    let ohms = match input {
        Some(_) => 0.,
        None => {
            let quantity = super::super::bench::parse(value)?;
            let (unit, what) = family.value();
            if quantity.unit != unit {
                return Err(format!(
                    "{}: a {what} is given in {}, not {}",
                    quantity.text,
                    unit_word(unit),
                    quantity.unit
                ));
            }
            if !(quantity.value.is_finite() && quantity.value > 0.) {
                return Err(format!("{}: a {what} is above zero", quantity.text));
            }
            quantity.value
        }
    };
    behavior::admit(behavior::SCHEMA, evaluator.trim()).map_err(|e| {
        format!(
            "Evaluator {:?}: {e}; this installation runs {}",
            evaluator.trim(),
            behavior::EVALUATORS.join(", ")
        )
    })?;
    let provenance = json!({
        "origin": "authored in New component → Behavior",
        "validation": "analytic only",
    });
    let nominal = |unit: &str| json!({
        "unit": unit, "min": f64::MIN_POSITIVE.min(ohms), "max": f64::MAX,
        "default": ohms, "field": "Value"
    });
    let (id, document) = match family {
        Family::Resistor => {
            let id = format!("resistor-{}-ohm", slug(ohms));
            let document = json!({
                "schema": behavior::SCHEMA,
                "id": id,
                "revision": "1",
                "interface": "resistor/1",
                "evaluator": evaluator.trim(),
                "ports": Family::Resistor.ports(),
                "parameters": {"nominal": nominal("ohm")},
                "elements": [
                    {"id": "body", "kind": "resistor", "pins": ["A", "B"],
                     "ohms": "nominal"}
                ],
                "analyses": ["dc", "transient"],
                "limits": {"value": format!("{ohms} ohm"), "temperature": "unmodeled"},
                "provenance": provenance,
            });
            (id, document)
        }
        Family::Potentiometer => {
            let id = format!("linear-track-{}-ohm", slug(ohms));
            let document = json!({
                "schema": behavior::SCHEMA,
                "id": id,
                "revision": "1",
                "interface": "track/1",
                "evaluator": evaluator.trim(),
                "ports": Family::Potentiometer.ports(),
                "parameters": {
                    "track": {"unit": "ohm", "min": 100, "max": 1_000_000, "default": ohms, "field": "Value"}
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
                "provenance": provenance,
            });
            (id, document)
        }
        Family::Diode => {
            let amps = ohms;
            let id = format!("diode-{}-ampere", slug(amps));
            let document = json!({
                "schema": behavior::SCHEMA,
                "id": id,
                "revision": "1",
                "interface": "diode/1",
                "evaluator": evaluator.trim(),
                "ports": Family::Diode.ports(),
                "elements": [
                    {"id": "junction", "kind": "diode", "pins": ["A", "K"],
                     "saturation_amps": {"value": amps, "unit": "ampere"},
                     "thermal_volts": {"value": THERMAL_VOLTS, "unit": "volt"}}
                ],
                "analyses": ["dc", "transient"],
                "limits": {"thermal_volts": format!("{THERMAL_VOLTS} V, not a temperature"),
                           "optical": "unmodeled", "breakdown": "unmodeled",
                           "self_heating": "unmodeled"},
                "provenance": provenance,
            });
            (id, document)
        }
        Family::Capacitor => {
            let farads = ohms;
            let id = format!("capacitor-{}-farad", slug(farads));
            let document = json!({
                "schema": behavior::SCHEMA,
                "id": id,
                "revision": "1",
                "interface": "capacitor/1",
                "evaluator": evaluator.trim(),
                "ports": Family::Capacitor.ports(),
                "parameters": {"nominal": nominal("farad")},
                "elements": [
                    {"id": "body", "kind": "capacitor", "pins": ["A", "B"],
                     "farads": "nominal",
                     "initial_volts": {"value": 0, "unit": "volt"}}
                ],
                "analyses": ["dc", "transient"],
                "limits": {"value": format!("{farads} F"), "initial": "discharged, 0 V",
                           "leakage": "unmodeled", "series_resistance": "unmodeled",
                           "rated_voltage": "unmodeled"},
                "provenance": provenance,
            });
            (id, document)
        }
        Family::Inductor => {
            let henries = ohms;
            let id = format!("inductor-{}-henry", slug(henries));
            let document = json!({
                "schema": behavior::SCHEMA,
                "id": id,
                "revision": "1",
                "interface": "inductor/1",
                "evaluator": evaluator.trim(),
                "ports": Family::Inductor.ports(),
                "parameters": {"nominal": nominal("henry")},
                "elements": [
                    {"id": "winding", "kind": "inductor", "pins": ["A", "B"],
                     "henries": "nominal",
                     "initial_amps": {"value": 0, "unit": "ampere"}}
                ],
                "analyses": ["dc", "transient"],
                "limits": {"value": format!("{henries} H"), "initial": "no current, 0 A",
                           "winding_resistance": "unmodeled", "saturation": "unmodeled"},
                "provenance": provenance,
            });
            (id, document)
        }
        Family::Switch => {
            let id = format!("switch-{}-ohm", slug(ohms));
            let document = json!({
                "schema": behavior::SCHEMA,
                "id": id,
                "revision": "1",
                "interface": "switch/1",
                "evaluator": evaluator.trim(),
                "ports": Family::Switch.ports(),
                "controls": {"closed": {"initial": false}},
                "elements": [
                    {"id": "contact", "kind": "switch", "pins": ["A", "B"],
                     "closed": "closed",
                     "on_ohms": {"value": ohms, "unit": "ohm"},
                     "off_ohms": {"value": OFF_OHMS, "unit": "ohm"}}
                ],
                "analyses": ["dc", "transient"],
                "limits": {"on": format!("{ohms} ohm"), "off": format!("{OFF_OHMS} ohm"),
                           "bounce": "unmodeled", "rating": "unmodeled"},
                "provenance": provenance,
            });
            (id, document)
        }
        Family::Led => {
            let amps = ohms;
            let thermal = trigger::LED_THERMAL_VOLTS;
            let saturation = amps / (LED_VOLTS / thermal).exp_m1();
            let lit_ma = (trigger::LIT_AMPS * 1e6).round() / 1e3;
            let id = format!("led-{}-ampere", slug(amps));
            let document = json!({
                "schema": behavior::SCHEMA,
                "id": id,
                "revision": "1",
                "interface": "led/1",
                "evaluator": evaluator.trim(),
                "ports": Family::Led.ports(),
                "elements": [
                    {"id": "junction", "kind": "diode", "pins": ["A", "K"],
                     "saturation_amps": {"value": saturation, "unit": "ampere"},
                     "thermal_volts": {"value": thermal, "unit": "volt"}}
                ],
                "analyses": ["dc", "transient"],
                "limits": {"forward": format!("{amps} A at {LED_VOLTS} V"),
                           "light": format!("current indicator only: lit above {lit_ma} mA, no \
                                             luminous flux"),
                           "breakdown": "unmodeled", "self_heating": "unmodeled"},
                "provenance": provenance,
            });
            (id, document)
        }
        Family::Trigger => {
            let input = input.unwrap_or(Input::Continuous);
            let id = trigger::blink_definition(input).id;
            let declared = serde_json::to_value(trigger::blink(input)).map_err(|e| e.to_string())?;
            let document = json!({
                "schema": behavior::SCHEMA,
                "id": id,
                "revision": "1",
                "interface": trigger::KIND,
                "evaluator": evaluator.trim(),
                "ports": Family::Trigger.ports(),
                "elements": [],
                "trigger": declared,
                "analyses": ["transient"],
                "limits": {"drive": "ideal rails, driver losses unmodeled",
                           "supply": "aging unmodeled",
                           "light": "current indicator only, no luminous flux"},
                "provenance": provenance,
            });
            (id, document)
        }
    };
    read_back(&id, &document)
}

pub(crate) fn read_back(id: &str, document: &serde_json::Value) -> Result<Authored, String> {
    let mut bytes = serde_json::to_vec_pretty(document).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    let definition = behavior::parse(&bytes).map_err(|e| format!("{id}: {e}"))?;
    definition
        .check(&Limits::default())
        .map_err(|e| format!("{id}: {e}"))?;
    let missing = definition.missing();
    if !missing.is_empty() {
        return Err(format!(
            "{id}: reads inputs it does not declare: {}",
            missing.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    Ok(Authored {
        definition,
        file: format!("experiments/{id}.json"),
        bytes,
    })
}

pub(crate) fn link(
    authored: &Authored,
    draft: &ComponentDraft,
    map: &str,
) -> Result<ModelLink, String> {
    let ports = draft.variant_ports(map)?;
    let order: Vec<&str> = ports.iter().map(|(_, port)| port.as_str()).collect();
    authored
        .definition
        .check_terminals(&order)
        .map_err(|e| format!("{} against {}'s terminal map: {e}", authored.file, draft.name))?;
    Ok(ModelLink {
        file: authored.file.clone(),
        revision: authored.definition.revision.clone(),
        digest: sha256_hex(&authored.bytes),
        ports,
    })
}

pub(crate) fn kept_for_inspection<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
) -> Vec<String> {
    files
        .into_iter()
        .filter(|(path, _)| path.starts_with("experiments/") && path.ends_with(".json"))
        .filter_map(|(path, bytes)| {
            let header = behavior::inspect(bytes).ok()?;
            let schema = header.schema.as_deref().unwrap_or_default();
            if !schema.starts_with("ailuros.behavior/") {
                return None;
            }
            let why = match behavior::parse(bytes) {
                Ok(definition) => definition.check(&Limits::default()).err()?,
                Err(why) => why,
            };
            Some(format!(
                "{path}: {header}; refused: {why}; kept unchanged for inspection, run by no study"
            ))
        })
        .collect()
}

pub(crate) fn inspection_controls(
    w: &mut lince_content::world::World,
    section: lince_content::rows::NodeIdx,
    view: &std::rc::Rc<super::super::Castle>,
) {
    let v = view.clone();
    lince_controls::look::status(w, section, "Kept models", move |w| {
        let Some(shared) = v.shared(w) else {
            return std::sync::Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let session = shared.session.borrow();
        let kept = kept_for_inspection(
            session
                .sources()
                .iter()
                .map(|(path, staged)| (path.as_str(), staged.bytes.as_slice())),
        );
        std::sync::Arc::from(if kept.is_empty() {
            "every behavior model in the project is supported".to_owned()
        } else {
            kept.join(" · ")
        })
    });
}

pub(crate) fn describe(authored: &Authored) -> String {
    description(authored, true)
}

pub(super) fn description(authored: &Authored, preview: bool) -> String {
    let d = &authored.definition;
    let parameters = d
        .parameters
        .iter()
        .map(|(name, p)| match p.default {
            Some(value) => format!("{name} {value} {} ({}–{})", p.unit, p.min, p.max),
            None => format!("{name} in {} ({}–{})", p.unit, p.min, p.max),
        })
        .collect::<Vec<_>>();
    let controls = d
        .controls
        .iter()
        .map(|(name, c)| match c {
            behavior::ControlSpec::Numeric {
                unit,
                min,
                max,
                initial,
            } => format!("{name} {initial} {unit} ({min}–{max})"),
            behavior::ControlSpec::Boolean { initial } => format!("{name} {initial}"),
        })
        .collect::<Vec<_>>();
    format!(
        "{} revision {} · {} · ports {} · parameters: {} · controls: {} · elements: {}{}",
        d.id,
        d.revision,
        d.interface,
        d.ports.join(", "),
        if parameters.is_empty() {
            "none".to_owned()
        } else {
            parameters.join(", ")
        },
        if controls.is_empty() {
            "none".to_owned()
        } else {
            controls.join(", ")
        },
        if d.elements.is_empty() {
            "none".to_owned()
        } else {
            d.elements
                .iter()
                .map(|e| format!("{} {} {}", e.id, e.kind, e.pins.join("–")))
                .collect::<Vec<_>>()
                .join(", ")
        },
        if preview { response(d) } else { String::new() }
    ) + &d
        .trigger
        .as_ref()
        .map(|t| format!(" · {}", t.describe()))
        .unwrap_or_default()
}

fn response(d: &Definition) -> String {
    let [plus, minus] = d.ports.as_slice() else {
        return String::new();
    };
    let inputs = behavior::Inputs::new(d, 1, behavior::Analysis::Dc);
    match behavior::curve(d, &inputs, (plus.as_str(), minus.as_str()), &STIMULUS) {
        Ok(points) => format!(
            " · response into {plus}, {plus} against {minus}: {}",
            points
                .iter()
                .map(|p| format!("{:+} V {:.6e} A", p.volts, p.amps))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Err(why) => format!(" · no response: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_mixed_signal::behavior::{Analysis, Inputs, OccurrenceKey, Origin, Supplied};
    use lince_network_solver::{Element, Model, groups};

    fn drawn(name: &str, prefix: &str, pins: &[(&str, &str)]) -> ComponentDraft {
        let mut draft = ComponentDraft::new(name, prefix).expect("a draft");
        let height = 2.54 * (pins.len() + 1) as f64;
        draft.draw_body("5.08", &format!("{height:.2}")).expect("a body");
        for (number, pin) in pins {
            draft
                .add_pin(number, pin, "passive", "left")
                .expect("a pin");
        }
        draft
    }

    fn sense(definition: &Definition, position: f64, load: Option<f64>) -> f64 {
        const RET: u64 = 0;
        const VIN: u64 = 1;
        const SENSE: u64 = 2;
        let inputs = Inputs::new(definition, 1, Analysis::Dc)
            .with("position", Supplied::number(position, Origin::Stimulus));
        let expansion = definition
            .expand(
                &OccurrenceKey {
                    occurrence: "RV1".to_owned(),
                    ports: vec![VIN, SENSE, RET],
                    first_private_node: 10,
                    first_element: 100,
                },
                &inputs,
            )
            .expect("the model expands");
        let mut elements = expansion.elements;
        elements.push(Element {
            id: 1,
            a: VIN,
            b: RET,
            model: Model::Voltage { volts: 5. },
        });
        if let Some(ohms) = load {
            elements.push(Element {
                id: 2,
                a: SENSE,
                b: RET,
                model: Model::Resistor { ohms },
            });
        }
        groups(1, 1, &elements, &[RET])
            .expect("one solvable group")
            .remove(0)
            .volts(SENSE)
            .expect("SENSE is solved")
    }

    #[test]
    fn a_resistor_value_serves_two_packages_and_a_reversed_map_is_refused() {
        let first = author(Family::Resistor, "1 kΩ", behavior::EVALUATORS[0]).expect("authored");
        let second = author(Family::Resistor, "1000 Ω", behavior::EVALUATORS[0]).expect("again");
        assert_eq!(first.file, "experiments/resistor-1000-ohm.json");
        assert_eq!(first.bytes, second.bytes, "one value, one model");
        let models = first
            .definition
            .evaluate(&Inputs::new(&first.definition, 1, Analysis::Dc))
            .expect("the model evaluates");
        assert_eq!(models.len(), 1);
        assert!(matches!(models["body"], Model::Resistor { ohms } if ohms == 1000.));

        let mut second_input = Inputs::new(&first.definition, 2, Analysis::Dc);
        second_input.bind_fields(&first.definition, |field, unit| {
            assert_eq!((field, unit), ("Value", "ohm"));
            Ok(2000.)
        }).unwrap();
        let changed = first.definition.evaluate(&second_input).unwrap();
        assert!(matches!(changed["body"], Model::Resistor { ohms } if ohms == 2000.));
        assert!(second_input.bind_fields(&first.definition, |_, _| Ok(0.)).is_err());
        let unchanged = first.definition.evaluate(&Inputs::new(&first.definition, 1, Analysis::Dc)).unwrap();
        assert!(matches!(unchanged["body"], Model::Resistor { ohms } if ohms == 1000.));

        let through_hole = drawn("R_1k_Axial", "R", &[("1", "~"), ("2", "~")]);
        let chip = drawn("R_1k_0805", "R", &[("2", "~"), ("1", "~")]);
        let a = link(&first, &through_hole, "1=A,2=B").expect("the axial package links");
        let b = link(&second, &chip, "2=B,1=A").expect("the chip package links");
        assert_eq!(a.file, b.file);
        assert_eq!(a.ports, b.ports, "pin-number order, however the pins were drawn");
        assert_eq!(a.map_text(), "1=A,2=B");

        let reversed = link(&first, &chip, "1=B,2=A").expect_err("ports reversed");
        assert!(
            reversed.contains("port 0 is \"A\" in the model and \"B\" in the variant"),
            "{reversed}"
        );
        let unit = author(Family::Resistor, "1 kV", behavior::EVALUATORS[0]).expect_err("volts");
        assert!(unit.contains("in ohms"), "{unit}");
        let evaluator = author(Family::Resistor, "1 kΩ", "ngspice/42").expect_err("evaluator");
        assert!(evaluator.contains("ngspice/42"), "{evaluator}");
    }

    #[test]
    fn an_unsupported_model_is_kept_and_shown_with_its_header() {
        let pot = author(Family::Potentiometer, "10 kΩ", behavior::EVALUATORS[0]).expect("pot");
        let foreign = String::from_utf8(pot.bytes.clone())
            .expect("text")
            .replace(behavior::EVALUATORS[0], "ngspice/42")
            .into_bytes();
        let recipe = br#"{"schema":"ailuros.experiment/1","probes":[]}"#.to_vec();
        let files = [
            ("experiments/linear-track-10000-ohm.json", pot.bytes.as_slice()),
            ("experiments/foreign.json", foreign.as_slice()),
            ("experiments/probe.json", recipe.as_slice()),
        ];
        let kept = kept_for_inspection(files);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(
            kept[0],
            "experiments/foreign.json: schema ailuros.behavior/1, model linear-track-10000-ohm \
             revision 1, interface track/1, evaluator ngspice/42; refused: unsupported evaluator \
             \"ngspice/42\"; kept unchanged for inspection, run by no study"
        );
    }

    #[test]
    fn the_wiper_track_solves_to_the_pages_table_and_a_swapped_wiper_is_refused() {
        let pot = author(Family::Potentiometer, "10 kΩ", behavior::EVALUATORS[0]).expect("pot");
        assert_eq!(pot.file, "experiments/linear-track-10000-ohm.json");
        let quarter = Inputs::new(&pot.definition, 1, Analysis::Dc)
            .with("position", Supplied::number(0.25, Origin::Stimulus));
        let models = pot.definition.evaluate(&quarter).expect("evaluates");
        assert!(matches!(models["upper"], Model::Resistor { ohms } if (ohms - 7500.).abs() < 1e-9));
        assert!(matches!(models["lower"], Model::Resistor { ohms } if (ohms - 2500.).abs() < 1e-9));

        let ideal = sense(&pot.definition, 0.25, None);
        let loaded = sense(&pot.definition, 0.25, Some(10_000.));
        assert!((ideal - 1.25).abs() < 1e-3, "{ideal}");
        assert!((loaded - 1.052632).abs() < 1e-3, "{loaded}");
        let half = sense(&pot.definition, 0.5, Some(10_000.));
        assert!((half - 2.0).abs() < 1e-3, "{half}");

        let knob = drawn("RV_10k", "RV", &[("1", "VIN"), ("2", "SENSE"), ("3", "RET")]);
        let linked = link(&pot, &knob, "1=VIN,2=SENSE,3=RET").expect("the wiper on pin 2");
        assert_eq!(linked.revision, "1");
        let swapped = link(&pot, &knob, "1=VIN,2=RET,3=SENSE").expect_err("swapped wiper");
        assert!(
            swapped.contains("port 1 is \"SENSE\" in the model and \"RET\" in the variant"),
            "{swapped}"
        );
        let short = link(&pot, &knob, "1=VIN,2=SENSE").expect_err("pin 3 unmapped");
        assert!(short.contains("pin 3 is drawn"), "{short}");
        assert!(describe(&pot).contains("position 0.5 1 (0.01–0.99)"), "{}", describe(&pot));
    }

    #[test]
    fn a_diode_behavior_shows_its_curve_and_refuses_a_reversed_map() {
        let family = Family::parse("Diode").expect("a diode family");
        let diode = author(family, "1 nA", behavior::EVALUATORS[0]).expect("authored");
        assert_eq!(diode.definition.ports, ["A", "K"]);
        let models = diode
            .definition
            .evaluate(&Inputs::new(&diode.definition, 1, Analysis::Dc))
            .expect("the model evaluates");
        assert_eq!(
            models["junction"],
            Model::Diode {
                saturation_amps: 1e-9,
                thermal_volts: 0.025,
            }
        );
        let said = describe(&diode);
        assert!(
            said.contains(
                "response into A, A against K: -0.1 V -9.816844e-10 A, +0 V 0.000000e0 A, \
                 +0.1 V 5.359815e-8 A"
            ),
            "{said}"
        );
        assert!(diode.definition.limits.get("breakdown").is_some_and(|l| l == "unmodeled"));

        let drawn = drawn("D_1N4148", "D", &[("1", "A"), ("2", "K")]);
        link(&diode, &drawn, "1=A,2=K").expect("anode on pin 1");
        let reversed = link(&diode, &drawn, "1=K,2=A").expect_err("cathode first");
        assert!(reversed.contains("port 0 is \"A\""), "{reversed}");
        let ohms = author(family, "1 kΩ", behavior::EVALUATORS[0]).expect_err("not amperes");
        assert!(ohms.contains("in amperes"), "{ohms}");
    }

    #[test]
    fn a_trigger_behavior_tells_a_sampled_input_from_a_continuous_crossing() {
        let evaluator = behavior::EVALUATORS[0];
        let family = Family::parse("Schmitt trigger").expect("a trigger family");
        let continuous = author(family, "continuous", evaluator).expect("authored");
        let sampled = author(family, "1 ms", evaluator).expect("authored");
        assert_ne!(continuous.file, sampled.file, "two models, two files");
        for authored in [&continuous, &sampled] {
            assert!(authored.definition.elements.is_empty(), "no primitive encodes it");
            assert_eq!(authored.definition.ports, ["VCC", "RET", "SENSE", "Q"]);
        }
        let read = |a: &Authored| a.definition.trigger.clone().expect("a trigger entry");
        assert_eq!(read(&continuous).input, Input::Continuous);
        assert_eq!(read(&continuous).period_ns(), None);
        assert_eq!(read(&sampled).period_ns(), Some(1_000_000));

        let (shown, other) = (describe(&continuous), describe(&sampled));
        assert!(shown.contains("continuous crossing: the solver locates"), "{shown}");
        assert!(!shown.contains("sampled input"), "{shown}");
        assert!(other.contains("sampled input: SENSE is read every 1 ms"), "{other}");
        assert!(!other.contains("continuous crossing"), "{other}");
        for said in [&shown, &other] {
            for stated in [
                "elements: none",
                "trigger trigger schmitt/1 inverting",
                "state: Q starts high",
                "kept between",
                "threshold order: falling",
                "drive: ideal rails, Q at VCC while high and at RET while low",
                "the output current drawn from VCC once",
                "supply: powered from 4.5 V across VCC–RET; below it Q held at the return and \
                 no logic level",
                "indicator: the synthetic LED, lit above 5 mA",
            ] {
                assert!(said.contains(stated), "{stated:?} in {said}");
            }
        }

        let ohms = author(family, "2 kΩ", evaluator).expect_err("no input mode");
        assert!(ohms.contains("not Ω"), "{ohms}");
        let draft = drawn(
            "U_Schmitt",
            "U",
            &[("1", "VCC"), ("2", "RET"), ("3", "SENSE"), ("4", "Q")],
        );
        link(&continuous, &draft, "1=VCC,2=RET,3=SENSE,4=Q").expect("in declared order");
        let swapped = link(&continuous, &draft, "1=VCC,2=RET,3=Q,4=SENSE").expect_err("swapped");
        assert!(swapped.contains("port 2 is \"SENSE\""), "{swapped}");
    }
}

pub(super) fn initial_value(draft: &mut ComponentDraft, model: &Authored) {
    draft.nominal = model.definition.parameters.values()
        .find(|p| p.field.as_deref() == Some("Value"))
        .and_then(|p| {
            let value = p.default?;
            let suffix = crate::driver::experiment::inputs::symbol(&p.unit)?;
            Some(format!("{value} {suffix}").trim().to_owned())
        });
}
