//! The offline **starting library** (Behavior, "Provide an offline starting library with
//! editable resistor, capacitor, inductor, switch, linear potentiometer, diode, LED and connector
//! examples, a virtual supply and measuring instruments. Declare exactly what each supports. Each
//! part uses the public authoring path. A connector may specify only contact groups. Simulated
//! light output may be limited to a current indicator.").
//!
//! **Offline.** Every example is built here, in the installed program, from the rows of
//! [`PARTS`] and [`INSTRUMENTS`]: nothing is fetched, and a blank project on a machine with no
//! network starts from them.
//!
//! **The public authoring path, and nothing else.** A part example is made exactly as a builder
//! makes one in New component: a [`ComponentDraft`] drawn pin by pin (and pad by pad for the
//! connector), its behavior written and read back by [`super::author`], linked through the
//! variant's own terminal map by [`super::link`]. `Start from example` hands that draft and model
//! to the editor as a local copy, so it is changed, published (`Publish revision`) and accepted
//! into the project library (`Accept library edit`) with the same controls as any component.
//!
//! **Declared support.** [`declaration`] states, for each example, its model, analyses, elements,
//! controls and every limit the model records, beside what the example itself declares: the
//! connector only its contact groups (no behavior model; the sheet joins each group, and the
//! bench compiles it as terminals), the LED only a current indicator, lit above 5 mA, with no
//! luminous flux. The virtual supply and the measuring instruments are not parts: they belong to
//! an experiment and are added on the bench, and each says which control adds it and what it
//! does and does not model.
//!
//! **On the bench.** A part placed from the library carries `Ailuros Model` and `Ailuros Model
//! Pins`; the bench's compiled circuit expands that model per occurrence
//! ([`crate::driver::experiment::model::linked`]), so the diode and LED reach it as their own
//! exponential junctions.

use std::rc::Rc;
use std::sync::Arc;

use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::component::ComponentDraft;
use lince_mixed_signal::behavior::{self, ControlSpec};

use super::super::super::Castle;
use super::{Authored, Family, author, link};

/// One part example: how it is drawn and the behavior it is given, as a builder would type it.
pub(crate) struct Part {
    /// What the builder types in `Starting example`.
    pub(crate) name: &'static str,
    /// The component name the draft is drawn under.
    pub(crate) component: &'static str,
    pub(crate) reference: &'static str,
    /// The behavior family and the `Model value` typed for it; `None` for the connector, which
    /// has contact groups and no behavior.
    pub(crate) model: Option<(Family, &'static str)>,
    /// Pin number and name, drawn on the left in this order.
    pub(crate) pins: &'static [(&'static str, &'static str)],
    /// Pads beyond the pins' own, each joined to a pin's function: a contact group.
    pub(crate) joined: &'static [(&'static str, &'static str)],
    /// The variant's terminal map.
    pub(crate) map: &'static str,
    /// The leads of a leaded example, in a row from pin 1: their pitch and their thickness, mm.
    /// `None` for the connector, whose contacts are its sketched pads.
    pub(crate) leads: Option<(&'static str, &'static str)>,
    /// What the example declares beyond its model.
    pub(crate) declares: &'static str,
}

/// What every part example supports where it is placed.
const PLACED: &str = "leaded: its leads are placed on the breadboard with no footprint; on the \
                      bench the compiled circuit expands its linked model";

pub(crate) const PARTS: [Part; 9] = [
    Part {
        name: "Schmitt trigger",
        component: "Starter_Schmitt",
        reference: "U",
        model: Some((Family::Trigger, "continuous")),
        pins: &[("1", "VCC"), ("2", "RET"), ("3", "SENSE"), ("4", "Q")],
        joined: &[],
        map: "1=VCC,2=RET,3=SENSE,4=Q",
        leads: Some(("2.54", "0.5")),
        declares: "inverting ideal 5 V driver, continuous threshold crossings, no driver losses",
    },
    Part {
        name: "Resistor",
        component: "Starter_Resistor",
        reference: "R",
        model: Some((Family::Resistor, "1 kΩ")),
        pins: &[("1", "A"), ("2", "B")],
        joined: &[],
        map: "1=A,2=B",
        leads: Some(("10.16", "0.6")),
        declares: "linear at every voltage; temperature, power rating and noise unmodeled",
    },
    Part {
        name: "Capacitor",
        component: "Starter_Capacitor",
        reference: "C",
        model: Some((Family::Capacitor, "10 µF")),
        pins: &[("1", "A"), ("2", "B")],
        joined: &[],
        map: "1=A,2=B",
        leads: Some(("2.54", "0.5")),
        declares: "ideal, starts discharged; leakage, series resistance and voltage rating \
                   unmodeled",
    },
    Part {
        name: "Inductor",
        component: "Starter_Inductor",
        reference: "L",
        model: Some((Family::Inductor, "10 mH")),
        pins: &[("1", "A"), ("2", "B")],
        joined: &[],
        map: "1=A,2=B",
        leads: Some(("5.08", "0.6")),
        declares: "ideal, starts with no current; winding resistance and saturation unmodeled",
    },
    Part {
        name: "Switch",
        component: "Starter_Switch",
        reference: "SW",
        model: Some((Family::Switch, "0.1 Ω")),
        pins: &[("1", "A"), ("2", "B")],
        joined: &[],
        map: "1=A,2=B",
        leads: Some(("5.08", "0.8")),
        declares: "finite resistance, 0.1 Ω closed and 10¹² Ω open, by its closed control, \
                   which starts open; bounce and contact rating unmodeled",
    },
    Part {
        name: "Linear potentiometer",
        component: "Starter_Potentiometer",
        reference: "RV",
        model: Some((Family::Potentiometer, "10 kΩ")),
        pins: &[("1", "VIN"), ("2", "SENSE"), ("3", "RET")],
        joined: &[],
        map: "1=VIN,2=SENSE,3=RET",
        leads: Some(("2.54", "0.8")),
        declares: "a linear track with an ideal wiper, its position control from 1% to 99%, \
                   starting at 50%",
    },
    Part {
        name: "Diode",
        component: "Starter_Diode",
        reference: "D",
        model: Some((Family::Diode, "1 nA")),
        pins: &[("1", "A"), ("2", "K")],
        joined: &[],
        map: "1=A,2=K",
        leads: Some(("10.16", "0.5")),
        declares: "the exponential junction at 25 mV; reverse breakdown, self-heating and \
                   optical output unmodeled",
    },
    Part {
        name: "LED",
        component: "Starter_LED",
        reference: "D",
        model: Some((Family::Led, "10 mA")),
        pins: &[("1", "A"), ("2", "K")],
        joined: &[],
        map: "1=A,2=K",
        leads: Some(("2.54", "0.5")),
        declares: "the synthetic LED, 10 mA at 2 V; its light is a current indicator only, lit \
                   above 5 mA, with no luminous flux, colour or optical power",
    },
    Part {
        name: "Connector",
        component: "Conn_Shielded_2",
        reference: "J",
        model: None,
        pins: &[("1", "SIG"), ("2", "GND")],
        joined: &[("3", "2"), ("4", "2")],
        map: "",
        leads: None,
        declares: "contact groups only: SIG on pad 1, GND on pads 2, 3 and 4 (the shield); no \
                   behavior model, so the bench compiles it as terminals and the sheet joins \
                   each group",
    },
];

/// A virtual supply or measuring instrument: an experiment's own, never a sheet part.
pub(crate) struct Instrument {
    pub(crate) name: &'static str,
    /// The bench control that adds it.
    pub(crate) control: &'static str,
    pub(crate) declares: &'static str,
}

pub(crate) const INSTRUMENTS: [Instrument; 4] = [
    Instrument {
        name: "Virtual supply",
        control: "Add instrument source",
        declares: "an ideal DC voltage source of the experiment's own, never drawn on the sheet: \
                   a value for the whole trial, a change at a time, or values stepped at a \
                   period; no internal resistance, current limit or aging",
    },
    Instrument {
        name: "Voltage probe",
        control: "Add voltage probe",
        declares: "between two terminals, or one and the reference: an ideal observer adding \
                   nothing, or a meter of a stated input resistance inserted between its tips",
    },
    Instrument {
        name: "Current probe",
        control: "Add current probe",
        declares: "through a two-terminal part or a source of the experiment, positive from its \
                   first terminal; ideal, with no burden voltage",
    },
    Instrument {
        name: "Scope",
        control: "Set scope",
        declares: "channels of the probes, a trigger on an edge the solver locates or on a level, \
                   a sample period and a window; triggered and measured on solver data before \
                   display reduction",
    },
];

/// What `Start from example` opens.
#[derive(Clone, Debug)]
pub(crate) enum Started {
    /// A part: its draft and, but for the connector, its behavior, both ready to edit.
    Part {
        draft: Box<ComponentDraft>,
        model: Option<Box<Authored>>,
    },
    /// An instrument: what it is and where it is added.
    Instrument(String),
}

/// The part example through the public authoring path: drawn, its behavior authored and read
/// back, and linked through its own terminal map.
pub(crate) fn build(part: &Part) -> Result<(ComponentDraft, Option<Authored>), String> {
    let mut draft = ComponentDraft::new(part.component, part.reference)?;
    draft.draw_body("5.08", if part.pins.len() > 3 { "12.7" } else { "10.16" })?;
    for (number, name) in part.pins {
        draft.add_pin(number, name, "passive", "left")?;
    }
    // A leaded example's leads, in a row: no footprint is needed to test it on a breadboard.
    if let Some((pitch, thickness)) = part.leads {
        let pitch = lince_ecad::kicad::mm_to_nm(pitch, "lead pitch")?;
        for (index, (number, _)) in part.pins.iter().enumerate() {
            let x = lince_ecad::kicad::nm_to_mm(pitch * index as i64);
            draft.add_lead(number, &x, "0", thickness)?;
        }
    }
    if !part.joined.is_empty() {
        // The connector's contacts: one pad per pin, and each extra pad joined to a pin's
        // function, which is all a contact group is.
        for (index, (number, _)) in part.pins.iter().enumerate() {
            let y = format!("{}", 2.54 * index as f64);
            draft.add_pad(number, "thru_hole", "circle", "0", &y, "1.8", "1.8", "1")?;
        }
        for (index, (pad, pin)) in part.joined.iter().enumerate() {
            let x = if index % 2 == 0 { "-3.81" } else { "3.81" };
            draft.add_pad(pad, "thru_hole", "circle", x, "1.27", "2", "2", "1.2")?;
            draft.join(pad, pin)?;
        }
    }
    let authored = match part.model {
        Some((family, value)) => {
            let authored = author(family, value, behavior::EVALUATORS[0])?;
            let linked = link(&authored, &draft, part.map)?;
            super::initial_value(&mut draft, &authored);
            draft.link_model(Some(linked));
            Some(authored)
        }
        None => None,
    };
    Ok((draft, authored))
}

/// The example a builder typed, refused by name when the library has none.
pub(crate) fn start(name: &str) -> Result<Started, String> {
    let wanted = name.trim().to_ascii_lowercase();
    if let Some(part) = PARTS.iter().find(|p| p.name.to_ascii_lowercase() == wanted) {
        let (draft, model) = build(part)?;
        return Ok(Started::Part {
            draft: Box::new(draft),
            model: model.map(Box::new),
        });
    }
    if let Some(instrument) = INSTRUMENTS
        .iter()
        .find(|i| i.name.to_ascii_lowercase() == wanted)
    {
        return Ok(Started::Instrument(format!(
            "{} is an instrument, not a part: {}. It belongs to an experiment; add it on the \
             bench with {}.",
            instrument.name, instrument.declares, instrument.control
        )));
    }
    Err(format!(
        "the starting library has no {name:?}; it has {}",
        PARTS
            .iter()
            .map(|p| p.name)
            .chain(INSTRUMENTS.iter().map(|i| i.name))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// What one part example supports, stated from its own model and its declaration.
pub(crate) fn declaration(part: &Part) -> String {
    let built = build(part);
    let (draft, authored) = match built {
        Ok(built) => built,
        Err(why) => return format!("{}: not available: {why}", part.name),
    };
    let model = match &authored {
        None => "no behavior model".to_owned(),
        Some(authored) => {
            let d = &authored.definition;
            let controls = d
                .controls
                .iter()
                .map(|(name, c)| match c {
                    ControlSpec::Numeric {
                        unit,
                        min,
                        max,
                        initial,
                    } => format!("{name} {min}–{max} {unit} from {initial}"),
                    ControlSpec::Boolean { initial } => format!("{name} from {initial}"),
                })
                .collect::<Vec<_>>();
            format!(
                "model {} revision {} ({}) · analyses {} · elements {} · controls {} · limits {}",
                d.id,
                d.revision,
                authored.file,
                d.analyses
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
                d.elements
                    .iter()
                    .map(|e| format!("{} {}", e.id, e.kind))
                    .collect::<Vec<_>>()
                    .join(", "),
                if controls.is_empty() {
                    "none".to_owned()
                } else {
                    controls.join(", ")
                },
                d.limits
                    .iter()
                    .map(|(k, v)| format!("{k} {v}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    };
    let groups = draft
        .terminals()
        .iter()
        .map(|t| format!("{} pins {} pads {}", t.function, t.pins.join("+"), t.pads.join("+")))
        .collect::<Vec<_>>()
        .join("; ");
    format!(
        "{} ({} {}, terminals {groups}) · {model} · {} · {PLACED}",
        part.name, part.component, part.reference, part.declares
    )
}

/// The whole library in words: every part and every instrument with what it supports.
pub(crate) fn catalogue() -> String {
    PARTS
        .iter()
        .map(declaration)
        .chain(INSTRUMENTS.iter().map(|i| {
            format!(
                "{} (instrument, added with {}) · {}",
                i.name, i.control, i.declares
            )
        }))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// `Starting example` and `Start from example`, and the value `Starting library`: open any
/// example as a local copy in the component editor.
pub(crate) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    super::devices::controls(w, section, view);
    let row = look::wrap_row(w, section);
    let chosen = super::super::field(w, row, "Starting example", "LED", 170.);
    let v = view.clone();
    look::button(w, row, "Start from example", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open or start a project first.");
        };
        let name = look::field_text(w, chosen);
        match start(&name) {
            Ok(Started::Part { draft, model }) => {
                let library = &shared.work.library;
                let typed = PARTS
                    .iter()
                    .find(|p| p.component == draft.name)
                    .and_then(|p| p.model.map(|(family, value)| (family, value, p.map)));
                let said = match (&model, typed) {
                    (Some(model), Some((family, value, map))) => format!(
                        "{} opened as a local copy: {} · To change it, set Component family \
                         {family:?}, Model value {value} and Terminal map {map} and press \
                         Behavior; Publish revision and Accept library edit keep it, as for any \
                         component.",
                        draft.name,
                        super::describe(model)
                    ),
                    _ => format!(
                        "{} opened as a local copy: contact groups only, no behavior model. \
                         Change its pads and joins above; Accept library edit keeps it.",
                        draft.name
                    ),
                };
                *library.component.borrow_mut() = Some(*draft);
                library.previewed.borrow_mut().take();
                library.composer.take();
                *library.model.borrow_mut() = model.map(|m| *m);
                library.refused.borrow_mut().take();
                library.terminal.borrow_mut().take();
                shared.changed(w);
                v.say(w, said);
            }
            Ok(Started::Instrument(said)) => v.say(w, said),
            Err(why) => v.say(w, format!("Refused: {why}. The draft is kept as it was.")),
        }
    });
    let shown: Arc<str> = Arc::from(catalogue());
    look::status(w, section, "Starting library", move |_| shown.clone());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_project::session::Session;
    use lince_mixed_signal::trigger;
    use lince_network_solver::{Element, Model, groups};

    use crate::driver::experiment::checked::Checked;
    use crate::driver::experiment::circuit::{Device, device};
    use crate::driver::experiment::selected::Sheet;

    /// Every example is made through New component's own calls and says what it supports; the
    /// connector carries contact groups and nothing else; the instruments say where they are
    /// added; a name the library lacks is refused with the list.
    #[test]
    fn every_starting_example_is_authored_through_the_public_path_and_declares_its_support() {
        let shown = catalogue();
        for part in &PARTS {
            let Ok(Started::Part { draft, model }) = start(part.name) else {
                panic!("{} starts as a part", part.name);
            };
            assert_eq!(draft.name, part.component);
            assert!(shown.contains(part.declares), "{} declared in {shown}", part.name);
            match (part.model, model) {
                (Some(_), Some(model)) => {
                    // The model is the reader's own reading of the bytes kept, and the draft
                    // links it through the example's own map.
                    let read = behavior::parse(&model.bytes).expect("the kept bytes read");
                    assert_eq!(read, model.definition);
                    read.check(&behavior::Limits::default()).expect("and check");
                    let linked = draft.model.as_ref().expect("the draft links its model");
                    assert_eq!(linked.file, model.file);
                    assert_eq!(linked.map_text(), part.map);
                    assert!(
                        shown.contains(&format!("model {} revision 1", model.definition.id)),
                        "{shown}"
                    );
                    // Leaded: its measured leads are its contacts, and Accept library edit asks
                    // for no footprint and writes none.
                    assert!(draft.pads.is_empty() && !draft.leads.is_empty(), "{}", part.name);
                    assert_eq!(draft.findings(), Vec::<String>::new(), "{} accepts", part.name);
                    let files = lince_ecad::kicad::component::LibraryFiles::resolve(None, None)
                        .expect("the default library");
                    let edits = draft
                        .edits(&files, &mut lince_ecad::kicad::Identities::seeded(part.name))
                        .expect("accepted");
                    assert!(
                        edits.iter().all(|e| !e.file.ends_with(".kicad_mod")),
                        "{}: no footprint is written",
                        part.name
                    );
                }
                (None, None) => {
                    assert!(draft.model.is_none(), "the connector links no model");
                    let groups: Vec<(String, Vec<String>)> = draft
                        .terminals()
                        .into_iter()
                        .map(|t| (t.function, t.pads))
                        .collect();
                    assert_eq!(
                        groups,
                        [
                            ("SIG".to_owned(), vec!["1".to_owned()]),
                            (
                                "GND".to_owned(),
                                vec!["2".to_owned(), "3".to_owned(), "4".to_owned()]
                            ),
                        ]
                    );
                    let lib_id = format!("Ailuros:{}", part.component);
                    assert_eq!(device(&lib_id), Some(Device::Terminals));
                }
                (declared, model) => {
                    panic!("{}: declared {declared:?}, built {model:?}", part.name)
                }
            }
        }
        // The LED's light is an indicator: its model says so, and its 10 mA at 2 V is the
        // lamp's synthetic LED.
        let Ok(Started::Part { model: Some(led), .. }) = start("led") else {
            panic!("the LED starts");
        };
        assert!(
            led.definition.limits["light"].contains("current indicator only: lit above 5 mA"),
            "{:?}",
            led.definition.limits
        );
        let models = led
            .definition
            .evaluate(&behavior::Inputs::new(&led.definition, 1, behavior::Analysis::Dc))
            .expect("the LED evaluates");
        let Model::Diode {
            saturation_amps,
            thermal_volts,
        } = models["junction"]
        else {
            panic!("the LED is a diode");
        };
        let Model::Diode {
            saturation_amps: lamp_amps,
            ..
        } = trigger::led()
        else {
            panic!("the lamp's LED is a diode");
        };
        assert!((saturation_amps / lamp_amps - 1.).abs() < 1e-12);
        assert!((saturation_amps * (2. / thermal_volts).exp_m1() - 0.010).abs() < 1e-15);

        for instrument in &INSTRUMENTS {
            let Ok(Started::Instrument(said)) = start(instrument.name) else {
                panic!("{} is an instrument", instrument.name);
            };
            assert!(said.contains(instrument.control), "{said}");
            assert!(shown.contains(instrument.declares), "{shown}");
        }
        let refused = start("Transistor").expect_err("not in the starting library");
        assert!(refused.contains("Resistor, Capacitor"), "{refused}");
    }

    const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
    );
    const SHEET: &str = "electronics/divider.kicad_sch";
    /// R2's value field in that sheet, unique by its position.
    const R2_VALUE: &str = "(property \"Value\" \"1k\" (at 106.68 58.42 0)";

    fn divider() -> String {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("it opens");
        let (session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("a project");
        let text = String::from_utf8(session.bytes_of(SHEET).expect("the sheet").to_vec())
            .expect("the sheet is text");
        assert_eq!(text.matches(R2_VALUE).count(), 1, "R2's value field is where it was");
        text
    }

    /// The divider with R2 replaced by a part linking `link` through `map` and pinning `digest`
    /// (none when empty), and `models` as the project's model files.
    fn linked_r2(link: &str, map: &str, digest: &str, models: BTreeMap<String, Vec<u8>>) -> Sheet {
        let pin = if digest.is_empty() {
            String::new()
        } else {
            format!(
                "(property \"Ailuros Model Digest\" \"{digest}\" (at 106.68 58.42 0) (effects \
                 (hide yes))) "
            )
        };
        let text = divider().replace(
            R2_VALUE,
            &format!(
                "(property \"Ailuros Model\" \"{link}\" (at 106.68 58.42 0) (effects (hide yes))) \
                 (property \"Ailuros Model Pins\" \"{map}\" (at 106.68 58.42 0) (effects (hide \
                 yes))) {pin}{R2_VALUE}"
            ),
        );
        Sheet::parse(SHEET, text.as_bytes())
            .expect("the edited sheet reads")
            .with_models(models)
    }

    /// The starting LED, placed as R2 of the divider (5 V through R1 = 1 kΩ), reaches the
    /// bench's compiled circuit as its own exponential junction, and the solved operating point
    /// is the one a bisection of `5 − V = 1 kΩ × Is (exp(V / 0.1) − 1)` finds by hand: about
    /// 3 mA, so the indicator is dark. A swapped map and a missing file are said at R2.
    #[test]
    fn a_starting_led_placed_on_the_sheet_reaches_the_bench_as_its_own_junction() {
        let Ok(Started::Part { model: Some(led), .. }) = start("LED") else {
            panic!("the LED starts");
        };
        let link = format!("{}#{}", led.file, led.definition.revision);
        let digest = lince_ailuros_project::session::sha256_hex(&led.bytes);
        let models = BTreeMap::from([(led.file.clone(), led.bytes.clone())]);

        // Which of R2's pins is on SENSE decides the anode.
        let plain = Sheet::parse(SHEET, divider().as_bytes()).expect("the divider reads");
        let ret = plain.resolve("RET").expect("RET");
        let c = Checked::of(&plain, &ret).expect("it compiles");
        let sense = c.node(&plain.resolve("SENSE").expect("SENSE")).expect("a node");
        let r2_1 = c.node(&plain.resolve("R2.1").expect("R2.1")).expect("a node");
        let map = if r2_1 == sense { "1=A,2=K" } else { "2=A,1=K" };

        let sheet = linked_r2(&link, map, &digest, models.clone());
        let ret = sheet.resolve("RET").expect("RET");
        let c = Checked::of(&sheet, &ret).expect("it compiles");
        assert!(c.unsupported.is_empty(), "{:?}", c.unsupported);
        let sense = c.node(&sheet.resolve("SENSE").expect("SENSE")).expect("a node");
        let vin = c.node(&sheet.resolve("VIN").expect("VIN")).expect("a node");
        let junction = c
            .elements
            .iter()
            .find(|e| matches!(e.model, Model::Diode { .. }))
            .expect("R2 is the LED's junction");
        assert_eq!((junction.a, junction.b), (sense, 0), "anode on SENSE, cathode on RET");
        assert_eq!(c.map.part_of(junction.id).map(|p| p.reference.as_str()), Some("R2"));
        let Model::Diode {
            saturation_amps,
            thermal_volts,
        } = junction.model
        else {
            unreachable!("matched above");
        };

        let mut elements = c.elements.clone();
        let source = elements.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        elements.push(Element {
            id: source,
            a: vin,
            b: 0,
            model: Model::Voltage { volts: 5. },
        });
        let group = groups(1, 1, &elements, &[0])
            .expect("it solves")
            .into_iter()
            .find(|g| g.volts(sense).is_ok())
            .expect("SENSE is solved");
        let solved = group.volts(sense).expect("SENSE");

        // By hand: bisect 5 − V − 1000 Is (exp(V / Vt) − 1) = 0 on 0..5 V.
        let residual = |v: f64| 5. - v - 1000. * saturation_amps * (v / thermal_volts).exp_m1();
        let (mut low, mut high) = (0., 5.);
        for _ in 0..200 {
            let mid = 0.5 * (low + high);
            if residual(mid) > 0. {
                low = mid;
            } else {
                high = mid;
            }
        }
        assert!((solved - low).abs() < 1e-6, "{solved} V against {low} V by hand");
        let amps = group.amps(junction.id).expect("the LED's current");
        assert!((amps - (5. - low) / 1000.).abs() < 1e-8, "{amps} A");
        assert!((0.0029..0.0032).contains(&amps), "{amps} A");
        assert!(!trigger::lit(amps), "about 3 mA leaves the indicator dark");

        let swapped = linked_r2(&link, "1=K,2=A", &digest, models);
        let c = Checked::of(&swapped, &swapped.resolve("RET").expect("RET")).expect("compiles");
        let said = c
            .unsupported
            .iter()
            .find(|u| u.part == "R2")
            .map(|u| u.kind.clone())
            .expect("R2 is said");
        assert!(said.contains("port 0 is \"A\""), "{said}");

        let absent = linked_r2(&link, map, &digest, BTreeMap::new());
        let c = Checked::of(&absent, &absent.resolve("RET").expect("RET")).expect("compiles");
        let said = c
            .unsupported
            .iter()
            .find(|u| u.part == "R2")
            .map(|u| u.kind.clone())
            .expect("R2 is said");
        assert!(said.contains("is not in this project"), "{said}");
    }

    /// Behavior, "Use the manifest digest to pin the file": the starting LED's link pins the
    /// model's bytes by their SHA-256, worked out here with `sha2` apart from the editor. The
    /// file edited by hand while it keeps revision 1 still reads and checks, but R2 is refused at
    /// the link by digest and is not solved from the edited bytes; a link that pins nothing is
    /// refused too. The unedited file links.
    #[test]
    fn a_model_edited_without_a_new_revision_is_refused_by_its_digest_at_link() {
        use sha2::{Digest as _, Sha256};
        let hex = |bytes: &[u8]| -> String {
            Sha256::digest(bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        };
        let Ok(Started::Part {
            draft,
            model: Some(led),
        }) = start("LED")
        else {
            panic!("the LED starts");
        };
        let linked = draft.model.clone().expect("the LED links its model");
        assert_eq!(linked.digest, hex(&led.bytes), "the link pins the file's own bytes");
        assert_eq!(linked.digest.len(), 64);

        let link = format!("{}#{}", led.file, led.definition.revision);
        let plain = Sheet::parse(SHEET, divider().as_bytes()).expect("the divider reads");
        let c = Checked::of(&plain, &plain.resolve("RET").expect("RET")).expect("it compiles");
        let sense = c.node(&plain.resolve("SENSE").expect("SENSE")).expect("a node");
        let r2_1 = c.node(&plain.resolve("R2.1").expect("R2.1")).expect("a node");
        let map = if r2_1 == sense { "1=A,2=K" } else { "2=A,1=K" };
        let said_at_r2 = |sheet: &Sheet| {
            let c = Checked::of(sheet, &sheet.resolve("RET").expect("RET")).expect("compiles");
            c.unsupported
                .iter()
                .find(|u| u.part == "R2")
                .map(|u| u.kind.clone())
        };

        let original = BTreeMap::from([(led.file.clone(), led.bytes.clone())]);
        let sheet = linked_r2(&link, map, &linked.digest, original.clone());
        assert_eq!(said_at_r2(&sheet), None, "the pinned bytes link");

        // Edited by hand, revision 1 kept: still a model the reader admits.
        let edited = String::from_utf8(led.bytes.clone())
            .expect("text")
            .replace("authored in New component → Behavior", "edited by hand")
            .into_bytes();
        assert_ne!(edited, led.bytes, "the edit changed the bytes");
        let reread = behavior::parse(&edited).expect("the edited model still reads");
        assert_eq!(reread.revision, led.definition.revision, "and keeps its revision");
        let sheet = linked_r2(
            &link,
            map,
            &linked.digest,
            BTreeMap::from([(led.file.clone(), edited.clone())]),
        );
        let said = said_at_r2(&sheet).expect("R2 is refused");
        assert!(
            said.contains(&format!(
                "pins {} at digest {}, and the file now holds digest {}",
                led.file,
                linked.digest,
                hex(&edited)
            )),
            "{said}"
        );
        assert!(said.contains("changed without a new revision"), "{said}");

        let unpinned = linked_r2(&link, map, "", original);
        let said = said_at_r2(&unpinned).expect("R2 is refused");
        assert!(said.contains("pins no digest"), "{said}");
    }
}
