//! Circuit studies of the compiled design (Ailuros 13, "Deliver operating point, transient,
//! frequency response and noise studies with explicit conditions and units. Extend passive,
//! diode, switch and controlled-source models with characterized transistor, regulator, sensor
//! and motor behavior. Expose assumptions, initialization, temperature, tolerances and numerical
//! limits. Preserve the supplied model revision and compare supported cases with an independent
//! evaluator.").
//!
//! | Sentence | Where |
//! | --- | --- |
//! | Operating point | [`operating_point`]: every solved node in volts, every source's current and every characterized part's terminals, at the DC operating point the solver finds with capacitors open and inductors shorted |
//! | Transient | [`transient`]: the compiled run from each storage element's stated initial value, its watched terminal and crossing, and every characterized part's terminals at the end |
//! | Frequency response | [`frequency`]: gain in dB and phase in degrees at a terminal per volt of a chosen source, linearized at the operating point (`lince_network_solver::ac`) |
//! | Noise | [`noise`]: thermal noise density in V/√Hz at a terminal and its RMS in volts over a band, from 4kT·Re Z (`lince_network_solver::noise`) |
//! | Explicit conditions and units | Every study is asked at a typed temperature ([`temperature`]) and says it in kelvin and °C; every figure carries its unit |
//! | Characterized transistor, regulator, sensor and motor | [`super::model::Characterized`], built from the solver's own elements by [`super::checked::Checked::at`]: Ebers–Moll NPN and PNP, the zener and the three-terminal linear regulator (output voltage, dropout, quiescent current, current limit, line and load regulation, as supplied), the NTC sensor, the brushed motor and its shaft, and the current-controlled source, beside the diode and the switch |
//! | Assumptions, initialization, temperature, tolerances, numerical limits | [`Study::assumptions`], [`Study::initialization`], [`Study::conditions`], [`Study::tolerances`] (every part's stated tolerance, or "none stated", and that the results are nominal) and [`Study::limits`], from the models, the parts' fields and the solver's own constants |
//! | The supplied model revision | [`Study::digest`] is the design's digest — every sheet and parameter the models were read from — and [`Study::models`] each model as supplied; a study is only run on the design as it stands, and a kept one is said stale once it changes |
//! | An independent evaluator | [`reference_deck`], [`offer_reference`] and [`receive`]: each study solved again by ngspice in the confined worker, from Gummel–Poon and diode `.model` cards written from the same supplied parameters, as its [`Question`] puts it, every value compared within the typed agreement |
//!
//! **Supported cases.** Every study is put to ngspice: the operating point (`op`, every node),
//! the transient (`tran … uic` from the same initial values, every node at the end of the span
//! and the watched terminal at the native crossing), the frequency response (`ac` at each point,
//! its real and imaginary parts) and the noise (`noise` over the band and over a narrow band at
//! each end, held to the relative `Noise agreement`). A study ngspice cannot be asked — noise in
//! a group without a voltage source to refer it to — says why. The same studies are checked
//! against closed forms in this module's tests.
//!
//! In the Castle: the input `Temperature` beside `Compile circuit`; the buttons `Operating
//! point`, `Transient`, `Frequency response`, `Noise` and `Compare study with ngspice`; the inputs
//! `Drive source`, `Study output`, `From frequency`, `To frequency`, `Points`, `Agreement` and
//! `Noise agreement`;
//! and the values `Circuit study`, `Study exposure` and `Study reference`. `Transient` reads
//! `Run span`, `Watch terminal` and `Crossing volts`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::jobs::{JobKind, JobSpec, Jobs, Landed, Outcome, Reply};
use lince_ailuros_project::objects::ObjectRef;
use lince_ailuros_project::session::{Local, Session, Started};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_network_solver::devices::{Conditions, Polarity, VOLTS_PER_KELVIN};
use lince_network_solver::{
    Element, ElementId, Error, GMIN_LADDER, GMIN_START, Group, Model, NEWTON_ITERATIONS,
    NEWTON_RELATIVE, Node, RESOLUTION_NS, RegulatorMode, SOURCE_LEVELS, STEP_ABSOLUTE,
    STEP_RELATIVE, ac, noise,
};
use lince_worker::tool::ngspice::{self, Command};

use super::checked::Device;
use super::compiled::{Compiled, MAX_SPAN_NS, compile};
use super::model::Characterized;
use super::selected::{PRODUCER, Sheet, SourceSpec, Terminal, finish, quantity};
use crate::driver::ailuros_project::Shared;

/// The most points one frequency response takes.
pub const MAX_POINTS: usize = 64;
/// The log-spaced points a noise band is integrated over, by Simpson's rule: an odd count.
pub const NOISE_POINTS: usize = 129;
/// The most nodes one reference comparison prints.
pub const MAX_COMPARED: usize = 64;
/// The relative, voltage and current tolerances ngspice is held to when it re-solves a study:
/// far tighter than its defaults, so its own convergence and step control are not what is
/// compared.
pub const REFERENCE_TOLERANCES: (f64, f64, f64) = (1e-6, 1e-9, 1e-12);
/// The points a decade ngspice integrates a noise band over.
pub const REFERENCE_NOISE_POINTS: u32 = 100;
/// The width of the band a noise density is read over, as a fraction of its frequency.
pub const DENSITY_BAND: f64 = 1e-4;
/// 0 °C in kelvin.
const CELSIUS_ZERO: f64 = 273.15;
/// The id the reference run of a circuit study is tracked under.
pub const STUDY: &str = "circuit-study";

/// The package path of the generated reference deck of a circuit study's analysis: one per
/// analysis, so comparing a transient leaves the operating point's comparison current.
pub fn deck_path(analysis: &str) -> String {
    format!("experiments/{}.reference.cir", study_experiment(analysis))
}

/// A temperature as typed: `27 °C`, `27C` or `300.15 K`.
pub fn temperature(text: &str) -> Result<Conditions, String> {
    let typed = text.trim();
    let (number, offset) = if let Some(number) = typed.strip_suffix('K') {
        (number, 0.)
    } else if let Some(number) = typed
        .strip_suffix("°C")
        .or_else(|| typed.strip_suffix("ºC"))
        .or_else(|| typed.strip_suffix('C'))
    {
        (number, CELSIUS_ZERO)
    } else {
        return Err(format!(
            "{typed}: a temperature needs its unit, °C or K, such as 27 °C"
        ));
    };
    let value: f64 = number
        .trim()
        .parse()
        .map_err(|_| format!("{typed}: {:?} is not a number", number.trim()))?;
    let kelvin = value + offset;
    if !(kelvin.is_finite() && noise::KELVIN.contains(&kelvin)) {
        return Err(format!(
            "{typed} is {kelvin} K; the models are evaluated from {} K to {} K",
            noise::KELVIN.start(),
            noise::KELVIN.end()
        ));
    }
    Ok(Conditions { kelvin })
}

/// A temperature in kelvin and degrees Celsius.
pub fn said(conditions: Conditions) -> String {
    format!(
        "{:.2} K ({:.2} °C)",
        conditions.kelvin,
        conditions.kelvin - CELSIUS_ZERO
    )
}

/// One study, with everything it was solved under.
#[derive(Clone, Debug, PartialEq)]
pub struct Study {
    /// The analysis, as the builder reads it.
    pub analysis: &'static str,
    /// The design digest it was solved at: the revision of every sheet and parameter its models
    /// were read from.
    pub digest: String,
    /// The temperature, in kelvin and °C.
    pub conditions: String,
    /// The results, each leading with its figure and its unit.
    pub results: Vec<String>,
    /// Where stored energy starts.
    pub initialization: String,
    /// What the models and the analysis leave out.
    pub assumptions: Vec<String>,
    /// The solver's tolerances and limits the analysis ran under.
    pub limits: Vec<String>,
    /// Each characterized part's model as supplied.
    pub models: Vec<String>,
    /// Every modelled part's stated tolerance, or that none is stated, and that the results are
    /// the nominal ones.
    pub tolerances: String,
    /// Every part the solve left out, each as `<ref>: <kind> unsupported · <why>` ([`gaps`]):
    /// the study's result holds nothing of them.
    pub gaps: Vec<String>,
    /// The operating point's node voltages, for the builder and the tests.
    pub operating_point: Option<Vec<(Node, String, f64)>>,
    /// A transient's samples: each instant in seconds, the terminal and its volts — every solved
    /// node at the end of the span and the watched terminal where it crossed. Empty otherwise.
    pub samples: Vec<(f64, String, f64)>,
    /// What the independent evaluator is asked to solve again and the native answers it is held
    /// to, or why this study cannot be asked.
    pub question: Result<Question, String>,
}

/// One analysis put to ngspice: its control commands and the native answers it is held to.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    /// The analysis commands, after the cards; the deck adds `quit`.
    pub commands: Vec<Command>,
    /// The voltage source given `AC 1`: a frequency response's drive, or the source a noise
    /// analysis refers its input noise to, which ngspice needs to carry an AC value.
    pub ac_drive: Option<ElementId>,
    /// Every value asked.
    pub expected: Vec<Expected>,
}

/// One value ngspice is asked for and the native answer it is held to.
#[derive(Clone, Debug, PartialEq)]
pub struct Expected {
    /// The name ngspice prints it under.
    pub printed: String,
    /// What it is, as the builder reads it.
    pub what: String,
    /// The native answer.
    pub native: f64,
    /// Its unit.
    pub unit: &'static str,
    /// Held to the relative agreement (a noise figure) rather than the absolute one in volts.
    pub relative: bool,
}

impl Study {
    /// The study in one line: its analysis, conditions and results.
    pub fn line(&self) -> String {
        format!(
            "{} at {} · {}{}",
            self.analysis,
            self.conditions,
            self.results.join(" · "),
            self.gaps_said()
        )
    }

    /// ` · gaps: …` when the solve left a part out, else nothing.
    fn gaps_said(&self) -> String {
        if self.gaps.is_empty() {
            String::new()
        } else {
            format!(" · gaps: {}", self.gaps.join("; "))
        }
    }

    /// What it assumed and ran under, in one line.
    pub fn exposure(&self) -> String {
        let models = if self.models.is_empty() {
            "no characterized part".to_owned()
        } else {
            self.models.join("; ")
        };
        format!(
            "temperature {} · initialization: {} · assumptions: {} · numerical limits: {} · {} · \
             models as supplied: {models} · design revision {}{}",
            self.conditions,
            self.initialization,
            self.assumptions.join("; "),
            self.limits.join("; "),
            self.tolerances,
            &self.digest[..self.digest.len().min(12)],
            self.gaps_said()
        )
    }
}

/// The Newton solve's tolerance and its fallbacks, from the solver's own constants.
fn newton_limits() -> String {
    let ladder: Vec<String> = GMIN_LADDER.iter().map(|g| format!("{g:e}")).collect();
    format!(
        "Newton converges when every junction and controlling voltage moves by at most \
         {NEWTON_RELATIVE:e} of (1 V + its value), in at most {NEWTON_ITERATIONS} iterations; \
         otherwise the sources are raised in {SOURCE_LEVELS} steps with {GMIN_START:e} S from \
         every node, then that shunt is walked down through {} S",
        ladder.join(", ")
    )
}

/// The transient's step control, from the solver's own constants.
fn step_limits() -> String {
    format!(
        "two-stage L-stable SDIRK steps, each accepted when step doubling estimates its error \
         within {STEP_ABSOLUTE:e} absolute plus {STEP_RELATIVE:e} relative; {RESOLUTION_NS} ns \
         resolution, crossings located to it; at most {} ms per run",
        MAX_SPAN_NS / 1_000_000
    )
}

/// The small-signal analysis's limits, from the solver's own constants.
fn small_signal_limits() -> String {
    format!(
        "{} Hz to {} Hz; at most {} nodes and voltage sources in the group; at most {MAX_POINTS} \
         frequencies",
        ac::LOWEST_HZ,
        ac::HIGHEST_HZ,
        ac::MAX_UNKNOWNS
    )
}

/// A solver refusal in words.
fn refused(e: Error) -> String {
    match e {
        Error::Unsupported(why) => why.to_owned(),
        Error::ResourceLimit => format!(
            "the group is larger than the {} nodes and voltage sources a small-signal analysis \
             solves",
            ac::MAX_UNKNOWNS
        ),
        other => format!("the solver refused it ({other:?})"),
    }
}

fn no_point() -> String {
    "the solver found no DC operating point: a node held only by capacitors or current sources \
     has none; run a transient study instead"
        .to_owned()
}

/// Whether `compiled` still answers `sheet` and solved anything.
fn ready(compiled: &Compiled, sheet: &Sheet) -> Result<(), String> {
    if sheet.path != compiled.path || sheet.digest != compiled.digest {
        return Err("the design changed since it was compiled; run the study again".to_owned());
    }
    if compiled.groups.is_empty() {
        return Err(format!(
            "nothing is solved: {}",
            compiled.unsolved.join("; ")
        ));
    }
    Ok(())
}

fn kelvin(compiled: &Compiled) -> Result<f64, String> {
    compiled
        .checked
        .conditions
        .map(|c| c.kelvin)
        .ok_or_else(|| "the design was compiled at no stated temperature".to_owned())
}

/// The solve group a node is in.
fn group_of(compiled: &Compiled, node: Node) -> Option<&Group> {
    compiled.groups.iter().find(|g| g.has_node(node))
}

/// A study's output terminal as a node of its group, never the reference.
fn output<'a>(
    compiled: &'a Compiled,
    sheet: &Sheet,
    terminal: &Terminal,
) -> Result<(Node, &'a Group), String> {
    let node = compiled
        .checked
        .node(terminal)
        .ok_or("that terminal is not in the compiled design")?;
    if node == 0 {
        return Err(format!(
            "{} is on the reference; choose another output",
            sheet.display(terminal)
        ));
    }
    let group = group_of(compiled, node).ok_or_else(|| {
        format!(
            "{} is in no solve group: no modelled part joins it to the reference",
            sheet.display(terminal)
        )
    })?;
    Ok((node, group))
}

/// Every part a solve of `compiled` leaves out, in the line a study shows beside its result:
/// each part the native evaluator has no equations for, at its designator, then each whose
/// library side a study cannot use ([`Compiled::gaps`]). The experiment view shows the same
/// lines beside its reading.
pub fn gaps(compiled: &Compiled) -> Vec<String> {
    compiled
        .checked
        .unsupported
        .iter()
        .map(|u| {
            format!(
                "{}: {} unsupported · the native evaluator has no equations for it; blocks {}",
                u.part,
                u.kind,
                u.analyses.join(", ")
            )
        })
        .chain(compiled.gaps.iter().cloned())
        .collect()
}

/// The library-side gaps of the parts placed on `sheet` (`crate::driver::parts::models::gaps`),
/// each as [`Compiled::gaps`] keeps it. A project whose parts cannot be read is one gap saying
/// why, never no gap.
pub fn model_gaps(session: &Session, sheet: &Sheet) -> Vec<String> {
    match crate::driver::parts::models::gaps(session) {
        Ok(found) => found
            .into_iter()
            .filter(|g| !sheet.hierarchy.by_reference(&g.reference).is_empty())
            .map(|g| g.line())
            .collect(),
        Err(why) => vec![format!("the parts' models could not be read: {why}")],
    }
}

/// What one study found, before [`study`] adds what every study says.
struct Found {
    analysis: &'static str,
    results: Vec<String>,
    initialization: String,
    assumptions: Vec<String>,
    limits: Vec<String>,
    operating_point: Option<Vec<(Node, String, f64)>>,
    samples: Vec<(f64, String, f64)>,
    question: Result<Question, String>,
}

/// Assemble a study with the conditions, the device assumptions, the supplied models and the
/// stated tolerances.
fn study(compiled: &Compiled, found: Found) -> Study {
    let Found {
        analysis,
        results,
        initialization,
        mut assumptions,
        limits,
        operating_point,
        samples,
        question,
    } = found;
    for device in &compiled.checked.devices {
        for assumed in device.device.assumptions() {
            assumptions.push(format!("{}: {assumed}", device.part));
        }
    }
    Study {
        analysis,
        digest: compiled.digest.clone(),
        conditions: compiled
            .checked
            .conditions
            .map_or_else(|| "no stated temperature".to_owned(), said),
        results,
        initialization,
        assumptions,
        limits,
        models: compiled
            .checked
            .devices
            .iter()
            .map(|d| format!("{}: {}", d.part, d.supplied))
            .collect(),
        tolerances: compiled.checked.tolerance_line(),
        gaps: gaps(compiled),
        operating_point,
        samples,
        question,
    }
}

/// Where a reading is taken.
#[derive(Clone, Copy, PartialEq, Eq)]
enum At {
    /// The DC operating point.
    Dc,
    /// The state a run left.
    Now,
}

/// Every source's current (at the operating point) and every characterized part's terminals.
fn readings(compiled: &Compiled, at: At) -> Result<Vec<String>, String> {
    let amps = |group: &Group, id: ElementId| -> Result<f64, String> {
        match at {
            At::Dc => group.dc_amps(id).map_err(refused)?.ok_or_else(no_point),
            At::Now => group.amps(id).map_err(refused),
        }
    };
    let volts = |group: &Group, node: Node| -> Result<f64, String> {
        match at {
            At::Dc => group.dc_across(node).map_err(refused)?.ok_or_else(no_point),
            At::Now => group.volts(node).map_err(refused),
        }
    };
    let mut out = Vec::new();
    if at == At::Dc {
        for group in &compiled.groups {
            for e in group.elements() {
                if compiled.is_device(e.id)
                    || !matches!(e.model, Model::Voltage { .. } | Model::Current { .. })
                {
                    continue;
                }
                let Some(part) = compiled.checked.map.part_of(e.id) else {
                    continue;
                };
                // The solver reports a source's current into its positive terminal.
                let delivered = -amps(group, e.id)?;
                out.push(format!(
                    "{:.6} mA delivered by {}",
                    delivered * 1e3,
                    part.reference
                ));
            }
        }
    }
    for device in &compiled.checked.devices {
        let Some(&first) = device.elements.first() else {
            continue;
        };
        let Some(group) = compiled
            .groups
            .iter()
            .find(|g| g.elements().iter().any(|e| e.id == first))
        else {
            continue;
        };
        let parts: Vec<Element> = group
            .elements()
            .into_iter()
            .filter(|e| device.elements.contains(&e.id))
            .collect();
        let mut terminals = Vec::new();
        let mut into_first = 0.;
        for (index, &(role, node)) in device.ends.iter().enumerate() {
            let mut into = 0.;
            for e in &parts {
                let i = amps(group, e.id)?;
                if e.a == node {
                    into += i;
                }
                if e.b == node {
                    into -= i;
                }
            }
            if index == 0 {
                into_first = into;
            }
            terminals.push(format!(
                "{role} at {:.6} V, {:.6} mA in",
                volts(group, node)?,
                into * 1e3
            ));
        }
        let mut line = format!("{}: {}", device.part, terminals.join(", "));
        match device.device {
            Characterized::Thermistor(_) => {
                if let Some(Model::Resistor { ohms }) = parts.first().map(|e| e.model) {
                    line.push_str(&format!(" · {ohms:.3} Ω at the stated temperature"));
                }
            }
            Characterized::Regulator { .. } => {
                let output = parts.iter().find(|e| matches!(e.model, Model::Regulator { .. }));
                if let Some(output) = output {
                    let mode = group
                        .regulator_mode(output.id, at == At::Dc)
                        .map_err(refused)?
                        .ok_or_else(no_point)?;
                    line.push_str(match mode {
                        RegulatorMode::Regulating => " · regulating",
                        RegulatorMode::Dropout => " · in dropout: too little input to regulate",
                        RegulatorMode::Limiting => " · at its current limit",
                    });
                }
            }
            Characterized::Motor {
                newton_metres_per_amp,
                ..
            } => {
                // The back EMF k·ω stands across the shaft's capacitance, from the last inner
                // node to the motor's `-`.
                let ends = (device.inner.last(), device.ends.get(1));
                if let (Some(&emf), Some(&(_, minus))) = ends {
                    let across = volts(group, emf)? - volts(group, minus)?;
                    let speed = across / newton_metres_per_amp;
                    line.push_str(&format!(
                        " · shaft {speed:.4} rad/s ({:.2} rpm), torque {:.6} N·m",
                        speed * 60. / std::f64::consts::TAU,
                        newton_metres_per_amp * into_first
                    ));
                }
            }
            _ => {}
        }
        out.push(line);
    }
    Ok(out)
}

/// The operating point of every solve group: capacitors open, inductors shorted.
pub fn operating_point(compiled: &Compiled, sheet: &Sheet) -> Result<Study, String> {
    ready(compiled, sheet)?;
    compiled.fixed("an operating point")?;
    let mut results = Vec::new();
    let mut nodes = Vec::new();
    for (node, _) in compiled.checked.map.nodes() {
        if node == 0 {
            continue;
        }
        let Some(group) = group_of(compiled, node) else {
            continue;
        };
        let volts = group
            .dc_across(node)
            .map_err(refused)?
            .ok_or_else(no_point)?;
        let at = compiled.checked.map.at(sheet, node);
        results.push(format!("{volts:.6} V at {at}"));
        nodes.push((node, at, volts));
    }
    results.extend(readings(compiled, At::Dc)?);
    let expected: Vec<Expected> = nodes
        .iter()
        .take(MAX_COMPARED)
        .map(|(node, at, volts)| Expected {
            printed: format!("v({})", spice_node(*node)),
            what: at.clone(),
            native: *volts,
            unit: "V",
            relative: false,
        })
        .collect();
    let question = if expected.is_empty() {
        Err("no solved node to compare".to_owned())
    } else {
        Ok(Question {
            commands: vec![
                accuracy(),
                Command::Op,
                Command::Print(expected.iter().map(|e| e.printed.clone()).collect()),
            ],
            ac_drive: None,
            expected,
        })
    };
    Ok(study(
        compiled,
        Found {
            analysis: "operating point",
            results,
            initialization: "none: capacitors are open and inductors shorted, and no ic= is used"
                .to_owned(),
            assumptions: vec![
                "one DC operating point at one temperature: no self-heating".to_owned(),
            ],
            limits: vec![newton_limits()],
            operating_point: Some(nodes),
            samples: Vec::new(),
            question,
        },
    ))
}

/// The tolerances ngspice is held to, [`REFERENCE_TOLERANCES`], as its command.
fn accuracy() -> Command {
    let (reltol, vntol, abstol) = REFERENCE_TOLERANCES;
    Command::Accuracy {
        reltol,
        vntol,
        abstol,
    }
}

/// A node as the reference deck names it: `0` for the reference, `n<node>` otherwise.
fn spice_node(node: Node) -> String {
    if node == 0 {
        "0".to_owned()
    } else {
        format!("n{node}")
    }
}

/// The compiled run for `span_ns` from each storage element's stated initial value.
pub fn transient(
    compiled: &mut Compiled,
    sheet: &Sheet,
    span_ns: u64,
    watch: Option<(&Terminal, Option<f64>)>,
) -> Result<Study, String> {
    ready(compiled, sheet)?;
    let ran = compiled.run(sheet, span_ns, watch)?;
    let mut results = ran.lines();
    results.extend(readings(compiled, At::Now)?);
    let mut starts = Vec::new();
    for group in &compiled.groups {
        for e in group.elements() {
            let name = compiled
                .checked
                .map
                .part_of(e.id)
                .map_or_else(|| format!("element {}", e.id), |p| p.reference.clone());
            match e.model {
                Model::Capacitor { initial_volts, .. } => {
                    starts.push(format!("{name} from {initial_volts} V"));
                }
                Model::Inductor { initial_amps, .. } => {
                    starts.push(format!("{name} from {initial_amps} A"));
                }
                _ => {}
            }
        }
    }
    let initialization = if starts.is_empty() {
        "no stored energy: every instant is the response to the sources".to_owned()
    } else {
        format!(
            "each storage element from its ic= (zero when unstated), not from the operating \
             point: {}",
            starts.join(", ")
        )
    };
    let question = transient_question(compiled, sheet, span_ns, watch, &ran);
    let span_s = span_ns as f64 * 1e-9;
    let mut samples = Vec::new();
    for (node, _) in compiled.checked.map.nodes() {
        if node == 0 {
            continue;
        }
        if let Some(group) = group_of(compiled, node) {
            let volts = group.volts(node).map_err(refused)?;
            samples.push((span_s, compiled.checked.map.at(sheet, node), volts));
        }
    }
    if let (Some((terminal, _)), Some((level, Some((ns, _))))) = (watch, ran.crossing) {
        samples.push((ns as f64 * 1e-9, sheet.display(terminal), level));
    }
    Ok(study(
        compiled,
        Found {
            analysis: "transient",
            results,
            initialization,
            assumptions: vec![
                "the sources are steady from the first instant: a DC step at time zero"
                    .to_owned(),
            ],
            limits: vec![newton_limits(), step_limits()],
            operating_point: None,
            samples,
            question,
        },
    ))
}

/// The transient put to ngspice: the same run from the same initial values (`uic`, every
/// storage card with its `IC=`), tightened to [`REFERENCE_TOLERANCES`]; every solved node at the
/// end of the span, and the watched terminal at the instant the native run crossed its level,
/// which must read that level.
fn transient_question(
    compiled: &Compiled,
    sheet: &Sheet,
    span_ns: u64,
    watch: Option<(&Terminal, Option<f64>)>,
    ran: &super::compiled::Ran,
) -> Result<Question, String> {
    compiled.fixed("the ngspice comparison")?;
    if span_ns == 0 {
        return Err("a run of no span has nothing to compare".to_owned());
    }
    let span_s = span_ns as f64 * 1e-9;
    let mut commands = vec![
        accuracy(),
        // A little past the span, so the span itself is inside the run ngspice reads.
        Command::TranFromRest {
            step_s: span_s / 1000.,
            stop_s: span_s * 1.001,
        },
    ];
    let mut expected = Vec::new();
    for (node, _) in compiled.checked.map.nodes() {
        if node == 0 || expected.len() >= MAX_COMPARED {
            continue;
        }
        let Some(group) = group_of(compiled, node) else {
            continue;
        };
        let volts = group.volts(node).map_err(refused)?;
        let name = format!("t{}", expected.len());
        commands.push(Command::FindAt {
            name: name.clone(),
            vector: format!("v({})", spice_node(node)),
            at_s: span_s,
        });
        expected.push(Expected {
            printed: name,
            what: format!("{} after {} ms", compiled.checked.map.at(sheet, node), span_s * 1e3),
            native: volts,
            unit: "V",
            relative: false,
        });
    }
    if let (Some((terminal, _)), Some((level, Some((ns, _))))) = (watch, ran.crossing)
        && let Some(node) = compiled.checked.node(terminal)
        && node != 0
        && ns > 0
    {
        commands.push(Command::FindAt {
            name: "x0".to_owned(),
            vector: format!("v({})", spice_node(node)),
            at_s: ns as f64 * 1e-9,
        });
        expected.push(Expected {
            printed: "x0".to_owned(),
            what: format!(
                "{} at {ns} ns, where the native run crossed it",
                sheet.display(terminal)
            ),
            native: level,
            unit: "V",
            relative: false,
        });
    }
    if expected.is_empty() {
        return Err("no solved node to compare".to_owned());
    }
    commands.push(Command::Print(
        expected.iter().map(|e| e.printed.clone()).collect(),
    ));
    Ok(Question {
        commands,
        ac_drive: None,
        expected,
    })
}

/// The voltage source of the design typed by its designator.
fn source_named(compiled: &Compiled, typed: &str) -> Result<ElementId, String> {
    let typed = typed.trim();
    compiled
        .checked
        .elements
        .iter()
        .find(|e| {
            matches!(e.model, Model::Voltage { .. })
                && !compiled.is_device(e.id)
                && compiled
                    .checked
                    .map
                    .part_of(e.id)
                    .is_some_and(|p| p.reference == typed)
        })
        .map(|e| e.id)
        .ok_or_else(|| {
            format!("{typed} is no voltage source of the compiled design; type one such as V2")
        })
}

/// Gain and phase at `output` per volt of the source `drive`, at `points` log-spaced
/// frequencies from `from_hz` to `to_hz`, linearized at the operating point.
pub fn frequency(
    compiled: &Compiled,
    sheet: &Sheet,
    drive: &str,
    output_terminal: &Terminal,
    (from_hz, to_hz, points): (f64, f64, usize),
) -> Result<Study, String> {
    ready(compiled, sheet)?;
    compiled.fixed("a frequency response")?;
    if points == 0 || points > MAX_POINTS {
        return Err(format!("a sweep takes 1 to {MAX_POINTS} points"));
    }
    let source = source_named(compiled, drive)?;
    let (node, group) = output(compiled, sheet, output_terminal)?;
    if !group.elements().iter().any(|e| e.id == source) {
        return Err(format!(
            "{} does not drive {}: they are in different solve groups",
            drive.trim(),
            sheet.display(output_terminal)
        ));
    }
    let sweep = ac::frequencies(from_hz, to_hz, points).map_err(|e| {
        format!("the sweep from {from_hz} Hz to {to_hz} Hz in {points} points is refused ({e:?})")
    })?;
    let at = sheet.display(output_terminal);
    let mut results = Vec::with_capacity(sweep.len());
    let mut commands = vec![accuracy()];
    let mut expected = Vec::new();
    for (k, hz) in sweep.into_iter().enumerate() {
        let v = group.ac(hz, source, &[node]).map_err(refused)?[0];
        results.push(format!(
            "{:.6} dB, {:.4}° at {at} at {hz:.4} Hz per volt of {}",
            20. * v.real.hypot(v.imag).log10(),
            v.imag.atan2(v.real).to_degrees(),
            drive.trim()
        ));
        // ngspice at this one frequency, its real and imaginary parts under names of their own.
        let (real, imag) = (format!("a{k}r"), format!("a{k}i"));
        let vector = format!("v({})", spice_node(node));
        commands.push(Command::AcAt { hz });
        commands.push(Command::Let {
            name: real.clone(),
            vector: format!("real({vector})"),
        });
        commands.push(Command::Let {
            name: imag.clone(),
            vector: format!("imag({vector})"),
        });
        commands.push(Command::Print(vec![real.clone(), imag.clone()]));
        for (printed, part, native) in [(real, "real", v.real), (imag, "imaginary", v.imag)] {
            expected.push(Expected {
                printed,
                what: format!("the {part} part at {at} at {hz:.4} Hz per volt of {}", drive.trim()),
                native,
                unit: "V",
                relative: false,
            });
        }
    }
    Ok(study(
        compiled,
        Found {
            analysis: "frequency response",
            results,
            initialization: "the DC operating point at the stated temperature, about which every \
                             junction, controlled source and regulator is linearized; storage \
                             holds no initial value"
                .to_owned(),
            assumptions: vec![
                "small signals only: each junction is its conductance at the operating point"
                    .to_owned(),
                "every other independent source is zeroed: a voltage source shorted, a current \
                 source open"
                    .to_owned(),
            ],
            limits: vec![newton_limits(), small_signal_limits()],
            operating_point: None,
            samples: Vec::new(),
            question: Ok(Question {
                commands,
                ac_drive: Some(source),
                expected,
            }),
        },
    ))
}

/// Thermal noise at `output` relative to the reference over `from_hz` to `to_hz`.
pub fn noise(
    compiled: &Compiled,
    sheet: &Sheet,
    output_terminal: &Terminal,
    from_hz: f64,
    to_hz: f64,
) -> Result<Study, String> {
    ready(compiled, sheet)?;
    compiled.fixed("a noise analysis")?;
    let kelvin = kelvin(compiled)?;
    if !(from_hz < to_hz && from_hz >= ac::LOWEST_HZ && to_hz <= ac::HIGHEST_HZ) {
        return Err(format!(
            "a noise band runs upwards within {} Hz to {} Hz; From is {from_hz} Hz and To is \
             {to_hz} Hz",
            ac::LOWEST_HZ,
            ac::HIGHEST_HZ
        ));
    }
    let (node, group) = output(compiled, sheet, output_terminal)?;
    let density = |hz: f64| group.network_noise(node, 0, kelvin, hz).map_err(refused);
    // Simpson's rule in ln f: ∫ S(f) df = ∫ S(e^x)·e^x dx.
    let (low, high) = (from_hz.ln(), to_hz.ln());
    let step = (high - low) / (NOISE_POINTS - 1) as f64;
    let mut sum = 0.;
    for i in 0..NOISE_POINTS {
        let hz = match i {
            0 => from_hz,
            last if last + 1 == NOISE_POINTS => to_hz,
            _ => (low + step * i as f64).exp(),
        };
        let weight = if i == 0 || i + 1 == NOISE_POINTS {
            1.
        } else if i % 2 == 1 {
            4.
        } else {
            2.
        };
        sum += weight * density(hz)? * hz;
    }
    let rms = (sum * step / 3.).sqrt();
    let at = sheet.display(output_terminal);
    let results = vec![
        format!(
            "{:.6e} V/√Hz at {at} at {from_hz} Hz",
            density(from_hz)?.sqrt()
        ),
        format!("{:.6e} V/√Hz at {at} at {to_hz} Hz", density(to_hz)?.sqrt()),
        format!("{rms:.6e} V rms at {at} from {from_hz} Hz to {to_hz} Hz"),
    ];
    // ngspice's output noise over the band, and over a band of DENSITY_BAND at each end, whose
    // RMS is √(S·Δf) for the density S there. It needs an independent voltage source to refer
    // its input noise to; any one of the group's will do, since only the output is compared.
    let referred = group.elements().into_iter().find(|e| {
        matches!(e.model, Model::Voltage { .. })
            && !compiled.is_device(e.id)
            && compiled.checked.map.part_of(e.id).is_some()
    });
    let question = match referred {
        None => Err(
            "ngspice's noise analysis refers its input noise to a voltage source, and this \
             group has none"
                .to_owned(),
        ),
        Some(referred) => {
            let output = format!("v({})", spice_node(node));
            let mut commands = vec![accuracy()];
            let mut expected = Vec::new();
            let mut band = |name: &str, linear: bool, low: f64, high: f64, native: f64, what| {
                commands.push(Command::Noise {
                    output: output.clone(),
                    source: format!("v{}", referred.id),
                    per_decade: if linear { 2 } else { REFERENCE_NOISE_POINTS },
                    linear,
                    from_hz: low,
                    to_hz: high,
                });
                commands.push(Command::Let {
                    name: name.to_owned(),
                    vector: "onoise_total".to_owned(),
                });
                commands.push(Command::Print(vec![name.to_owned()]));
                expected.push(Expected {
                    printed: name.to_owned(),
                    what,
                    native,
                    unit: "V rms",
                    relative: true,
                });
            };
            band(
                "n0",
                false,
                from_hz,
                to_hz,
                rms,
                format!("the noise at {at} from {from_hz} Hz to {to_hz} Hz"),
            );
            // Each narrow band lies inside the band asked: above From, below To.
            let (low_width, high_width) = (from_hz * DENSITY_BAND, to_hz * DENSITY_BAND);
            for (name, low, high) in [
                ("n1", from_hz, from_hz + low_width),
                ("n2", to_hz - high_width, to_hz),
            ] {
                let width = high - low;
                let native = (density(0.5 * (low + high))? * width).sqrt();
                band(
                    name,
                    true,
                    low,
                    high,
                    native,
                    format!("the noise at {at} over {width:.3e} Hz from {low} Hz"),
                );
            }
            Ok(Question {
                commands,
                ac_drive: Some(referred.id),
                expected,
            })
        }
    };
    Ok(study(
        compiled,
        Found {
            analysis: "noise",
            results,
            initialization: "thermal equilibrium: every independent source zeroed, no stored \
                             energy"
                .to_owned(),
            assumptions: vec![
                "Nyquist: 4kT·Re Z of a passive, reciprocal network at one temperature; a \
                 junction's shot noise, flicker noise and active sources are not modelled, so a \
                 group holding one is refused"
                    .to_owned(),
            ],
            limits: vec![
                small_signal_limits(),
                format!(
                    "the band is integrated by Simpson's rule over {NOISE_POINTS} log-spaced \
                     points"
                ),
            ],
            operating_point: None,
            samples: Vec::new(),
            question,
        },
    ))
}

/// The ngspice deck that puts `question` to ngspice, written from the parts as supplied.
///
/// Passive parts and sources are their own cards, every capacitor and inductor with its `IC=`
/// (read only by a transient from rest) and the frequency response's drive with `AC 1`; a diode
/// or zener a `D` card and a bipolar transistor a `Q` card, each with a `.model` of its supplied
/// parameters and `TNOM` at the study's temperature, so ngspice scales nothing the native model
/// does not; an NTC is a `B` source evaluating the B-parameter equation at ngspice's own
/// `temper`; a regulator a `B` source holding its law exactly, with an `F` card drawing its
/// output current from its input; a motor is written as the electrical equivalent it is solved
/// as, and a controlled source as an `F` card sensing its voltage source.
pub fn reference_deck(
    compiled: &Compiled,
    sheet: &Sheet,
    question: &Question,
) -> Result<String, String> {
    ready(compiled, sheet)?;
    compiled.fixed("the ngspice deck")?;
    let kelvin = kelvin(compiled)?;
    let celsius = kelvin - CELSIUS_ZERO;
    let name = spice_node;
    let solved: Vec<Element> = compiled.groups.iter().flat_map(Group::elements).collect();
    let part = |id: ElementId| {
        compiled
            .checked
            .map
            .part_of(id)
            .map_or_else(|| format!("element {id}"), |p| p.reference.clone())
    };
    let noise = question
        .commands
        .iter()
        .any(|c| matches!(c, Command::Noise { .. }));
    let mut cards = vec![format!(".temp {celsius:.6}")];
    let mut written = BTreeSet::new();
    for e in &solved {
        if let Some(index) = compiled
            .checked
            .devices
            .iter()
            .position(|d| d.elements.contains(&e.id))
        {
            if written.insert(index) {
                let device = &compiled.checked.devices[index];
                cards.extend(device_cards(device, index, &solved, kelvin, &name, noise)?);
            }
            continue;
        }
        let (a, b) = (name(e.a), name(e.b));
        let id = e.id;
        cards.push(match e.model {
            Model::Resistor { ohms } => format!("R{id} {a} {b} {ohms:e}"),
            Model::Switch {
                closed,
                on_ohms,
                off_ohms,
            } => format!("R{id} {a} {b} {:e}", if closed { on_ohms } else { off_ohms }),
            Model::Voltage { volts } if question.ac_drive == Some(id) => {
                format!("V{id} {a} {b} DC {volts:e} AC 1")
            }
            Model::Voltage { volts } => format!("V{id} {a} {b} DC {volts:e}"),
            Model::Current { amps } => format!("I{id} {a} {b} DC {amps:e}"),
            Model::Capacitor {
                farads,
                initial_volts,
            } => format!("C{id} {a} {b} {farads:e} IC={initial_volts:e}"),
            Model::Inductor {
                henries,
                initial_amps,
            } => format!("L{id} {a} {b} {henries:e} IC={initial_amps:e}"),
            other => {
                return Err(format!(
                    "{} is {other:?}, which the reference deck does not write",
                    part(id)
                ));
            }
        });
    }
    let mut commands = question.commands.clone();
    commands.push(Command::Quit);
    Ok(ngspice::deck(&cards.join("\n"), &commands))
}

/// The cards of one characterized part.
fn device_cards(
    device: &Device,
    index: usize,
    solved: &[Element],
    kelvin: f64,
    name: &dyn Fn(Node) -> String,
    noise: bool,
) -> Result<Vec<String>, String> {
    let end = |k: usize| device.ends.get(k).map_or_else(|| "0".to_owned(), |e| name(e.1));
    let celsius = kelvin - CELSIUS_ZERO;
    Ok(match device.device {
        Characterized::Diode {
            saturation_amps,
            emission,
            breakdown_volts,
        } => {
            let mut model = format!("IS={saturation_amps:e} N={emission:e}");
            if let Some(volts) = breakdown_volts {
                // ngspice fits its knee to IBV; a current below IS·BV/(kT/q) keeps the breakdown
                // at BV itself, which is the native model's junction in series with BV.
                let knee = saturation_amps * volts / (VOLTS_PER_KELVIN * kelvin) * 1e-3;
                model.push_str(&format!(" BV={volts:e} IBV={knee:e}"));
            }
            vec![
                format!("D{index} {} {} LD{index}", end(0), end(1)),
                format!(".model LD{index} D({model} TNOM={celsius:.6})"),
            ]
        }
        Characterized::Bipolar { polarity, params } => {
            let kind = match polarity {
                Polarity::Npn => "NPN",
                Polarity::Pnp => "PNP",
            };
            vec![
                format!("Q{index} {} {} {} LQ{index}", end(0), end(1), end(2)),
                format!(
                    ".model LQ{index} {kind}(IS={:e} BF={:e} BR={:e} TNOM={celsius:.6})",
                    params.saturation_amps, params.forward_beta, params.reverse_beta
                ),
            ]
        }
        Characterized::Thermistor(_) if noise => {
            // A B source is noiseless in ngspice: for noise the sensor is the resistance the
            // native model computed at this temperature, whose 4kTR ngspice then adds. Its law
            // is compared by the operating point and the transient.
            let (a, b) = (end(0), end(1));
            let ohms = solved
                .iter()
                .filter(|e| device.elements.contains(&e.id))
                .find_map(|e| match e.model {
                    Model::Resistor { ohms } => Some(ohms),
                    _ => None,
                })
                .ok_or_else(|| format!("{} was not solved as a resistance", device.part))?;
            vec![format!("R{index}t {a} {b} {ohms:e}")]
        }
        Characterized::Thermistor(t) => {
            let (a, b) = (end(0), end(1));
            vec![format!(
                "B{index} {a} {b} I=V({a},{b})/({:e}*exp({:e}*(1/(temper+{CELSIUS_ZERO})-1/{:e})))",
                t.r0_ohms, t.beta_kelvin, t.t0_kelvin
            )]
        }
        Characterized::Regulator {
            law,
            quiescent_amps,
        } => {
            // V(x) = min(regulated, input − dropout, V(x) − 1 Ω·(i − limit)): the same three
            // conditions as one expression, so whichever holds is the one ngspice solves. The
            // zero-volt source between x and the output carries the delivered current i.
            let (input, ground, output) = (end(0), end(1), end(2));
            let (x, sense) = (format!("x{index}"), format!("VR{index}"));
            let current = format!("i({sense})");
            let regulated = format!(
                "({:e})+({:e})*(v({input},{ground})-({:e}))-({:e})*{current}",
                law.volts, law.line, law.at_input_volts, law.load_ohms
            );
            let headroom = format!("v({input},{ground})-({:e})", law.dropout_volts);
            let limited = format!("v({x},{ground})-({current}-({:e}))", law.limit_amps);
            vec![
                format!("I{index}q {input} {ground} DC {quiescent_amps:e}"),
                format!("B{index} {x} {ground} V=min({regulated},min({headroom},{limited}))"),
                format!("{sense} {x} {output} DC 0"),
                format!("F{index}r {input} {ground} {sense} 1"),
            ]
        }
        Characterized::Motor { .. } | Characterized::Controlled { .. } => {
            let mut cards = Vec::new();
            for e in solved.iter().filter(|e| device.elements.contains(&e.id)) {
                let (a, b, id) = (name(e.a), name(e.b), e.id);
                cards.push(match e.model {
                    Model::Resistor { ohms } => format!("R{id} {a} {b} {ohms:e}"),
                    Model::Capacitor {
                        farads,
                        initial_volts,
                    } => format!("C{id} {a} {b} {farads:e} IC={initial_volts:e}"),
                    Model::Inductor {
                        henries,
                        initial_amps,
                    } => format!("L{id} {a} {b} {henries:e} IC={initial_amps:e}"),
                    Model::Controlled { source, gain } => {
                        let senses_a_source = solved
                            .iter()
                            .any(|c| c.id == source && matches!(c.model, Model::Voltage { .. }));
                        if !senses_a_source {
                            return Err(format!(
                                "{} senses a part that is not a voltage source; ngspice's F \
                                 senses voltage sources only, so this case is not compared",
                                device.part
                            ));
                        }
                        format!("F{id} {a} {b} V{source} {gain:e}")
                    }
                    other => {
                        return Err(format!(
                            "{} holds {other:?}, which the reference deck does not write",
                            device.part
                        ));
                    }
                });
            }
            cards
        }
    })
}

/// What a reference run was asked, kept until its reply lands.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    /// The design digest the native study was solved at.
    pub digest: String,
    /// The analysis asked.
    pub analysis: &'static str,
    /// Every value asked and its native answer.
    pub expected: Vec<Expected>,
    /// How far ngspice may be from a native value in volts, volts.
    pub agreement_volts: f64,
    /// How far ngspice may be from a native noise figure, as a fraction of it.
    pub agreement_relative: f64,
}

/// A circuit study's comparison with the independent evaluator.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Verdict {
    /// Not asked for yet.
    #[default]
    NotRun,
    /// Dispatched to the reviewed worker and not yet answered.
    Running {
        /// The runner's id for it.
        job: u64,
        /// What it was asked.
        asked: Asked,
    },
    /// Every value within the agreement.
    Agrees {
        /// The solver and the version it ran as.
        solver: String,
        /// The analysis compared.
        analysis: &'static str,
        /// How many values were compared.
        compared: usize,
        /// The largest difference of a value held in volts, volts.
        worst_volts: f64,
        /// The agreement asked for, volts.
        agreement_volts: f64,
        /// The largest difference of a noise figure, as a fraction of it.
        worst_relative: f64,
        /// The agreement asked for noise, as a fraction.
        agreement_relative: f64,
    },
    /// At least one value outside the agreement.
    Disagrees {
        /// The solver and the version it ran as.
        solver: String,
        /// The values outside, in words.
        outside: Vec<String>,
    },
    /// Not run, or run without a usable answer: an **unverified** comparison, never a failure.
    Unverified {
        /// Why.
        reason: String,
    },
    /// The tool ran and failed.
    Failed {
        /// What it said.
        reason: String,
    },
    /// Not run again: the current result was made from exactly these inputs — design, deck at
    /// this temperature and agreement — which still hold ([`Session::run_or_reuse`]).
    Reused {
        /// The current result reused.
        result: ObjectRef,
        /// Its comparison as it was said, or the result's name when this Castle did not say it.
        said: String,
    },
    /// The reply answers a design that changed after it was asked: kept against its own inputs
    /// for Inspect, and never compared or put in place of a newer result.
    Superseded {
        /// The result as kept.
        result: ObjectRef,
    },
}

impl Verdict {
    /// The comparison in one line.
    pub fn line(&self) -> String {
        match self {
            Verdict::NotRun => "not compared · press Compare study with ngspice".to_owned(),
            Verdict::Running { job, asked } => format!(
                "running as job {job} · {} value(s) of the {} asked",
                asked.expected.len(),
                asked.analysis
            ),
            Verdict::Agrees {
                solver,
                analysis,
                compared,
                worst_volts,
                agreement_volts,
                worst_relative,
                agreement_relative,
            } => {
                let noise = if *worst_relative > 0. {
                    format!(
                        ", noise within {:.3} %, the largest difference {:.3e} %",
                        agreement_relative * 100.,
                        worst_relative * 100.
                    )
                } else {
                    String::new()
                };
                format!(
                    "agrees · {solver} · {compared} value(s) of the {analysis} within \
                     {agreement_volts} V, the largest difference {worst_volts:.3e} V{noise}"
                )
            }
            Verdict::Disagrees { solver, outside } => {
                format!("disagrees · {solver} · {}", outside.join("; "))
            }
            Verdict::Unverified { reason } => format!("unverified · {reason}"),
            Verdict::Failed { reason } => format!("failed · {reason}"),
            Verdict::Reused { said, .. } => format!("reused, inputs unchanged · {said}"),
            Verdict::Superseded { result } => format!(
                "superseded · {result} answers a design that changed after it was asked; it is \
                 kept against its own inputs and never replaces a newer result · press Inspect \
                 to see what moved, then run the study and the comparison again"
            ),
        }
    }
}

/// Offer `study` to the reference worker — its operating point, transient, frequency response or
/// noise, as its [`Question`] puts it: stage the generated deck, then dispatch it as its own job,
/// unless the current result was made from exactly these inputs ([`Session::run_or_reuse`]):
/// then nothing runs and its comparison, as `said` holds it, is said again. A runner that
/// cannot run ngspice answers an unverified comparison with its reason.
pub fn offer_reference(
    session: &mut Session,
    study: &Study,
    compiled: &Compiled,
    agreement_volts: f64,
    agreement_relative: f64,
    runner: &dyn Jobs,
    said: &BTreeMap<ObjectRef, String>,
) -> Result<Verdict, String> {
    let question = study.question.clone().map_err(|why| {
        format!("the {} cannot be put to ngspice: {why}", study.analysis)
    })?;
    if !(agreement_volts.is_finite() && agreement_volts > 0.) {
        return Err("the agreement must be a positive voltage".to_owned());
    }
    if !(agreement_relative.is_finite() && agreement_relative > 0.) {
        return Err("the noise agreement must be a positive percentage".to_owned());
    }
    let sheet = Sheet::of(session)?;
    if sheet.digest != study.digest {
        return Err(format!(
            "the design changed since the study; press {} again",
            button_of(study.analysis)
        ));
    }
    let deck = reference_deck(compiled, &sheet, &question)?;
    let path = deck_path(study.analysis);
    session
        .stage_derived(
            &path,
            deck.clone().into_bytes(),
            sheet.members(),
            PRODUCER.to_owned(),
        )
        .map_err(|e| e.to_string())?;
    session.offer(runner);
    let read: BTreeMap<String, String> = sheet
        .members()
        .into_iter()
        .chain([path.clone()])
        .filter_map(|p| {
            let digest = session.sources().get(&p)?.digest.clone();
            Some((p, digest))
        })
        .collect();
    let spec = JobSpec::new(
        JobKind::Ngspice,
        read,
        serde_json::json!({
            "experiment": format!("{}.reference", study_experiment(study.analysis)),
            "deck": path,
            "deck_text": deck,
            "analysis": study.analysis,
            "print": question.expected.iter().map(|e| e.printed.clone()).collect::<Vec<_>>(),
            // Part of the question: the native answers, and another agreement, are compared
            // afresh, never reused.
            "native": question.expected.iter().map(|e| e.native).collect::<Vec<_>>(),
            "agreement_volts": agreement_volts,
            "agreement_relative": agreement_relative,
        }),
    );
    let asked = Asked {
        digest: study.digest.clone(),
        analysis: study.analysis,
        expected: question.expected,
        agreement_volts,
        agreement_relative,
    };
    Ok(match session.run_or_reuse(spec, runner) {
        Ok(Started::Running(running)) => Verdict::Running {
            job: running.id,
            asked,
        },
        Ok(Started::Reused(result)) => Verdict::Reused {
            said: said
                .get(&result)
                .cloned()
                .unwrap_or_else(|| format!("the current result {result}")),
            result,
        },
        Err(e) => Verdict::Unverified {
            reason: e.to_string(),
        },
    })
}

/// A reply from the reference worker, back on the Content thread: delivered into the session
/// first, so a grant withdrawn while it ran adopts nothing, then compared value by value with the
/// native study it was asked about. With the verdict comes the current result it was
/// made from, so a later reuse can say it again.
pub fn receive(
    session: &mut Session,
    asked: &Asked,
    reply: Reply,
    runner: &dyn Jobs,
) -> (Verdict, Option<ObjectRef>) {
    session.offer(runner);
    let outcome = reply.outcome.clone();
    let landed = match session.deliver(reply) {
        Ok(landed) => landed,
        Err(e) => {
            let reason = e.to_string();
            return (Verdict::Unverified { reason }, None);
        }
    };
    match (&outcome, landed) {
        (Outcome::Completed { .. }, Landed::Stale { reason }) => {
            (Verdict::Unverified { reason }, None)
        }
        (_, Landed::Superseded { result, .. }) => (Verdict::Superseded { result }, None),
        (_, Landed::Current { result }) => (compare(&outcome, asked), Some(result)),
        (_, Landed::Stale { .. }) => (compare(&outcome, asked), None),
    }
}

/// What a reply means against the native study it was asked about: each value in volts within
/// the agreement in volts, each noise figure within the relative agreement.
pub fn compare(outcome: &Outcome, asked: &Asked) -> Verdict {
    let Outcome::Completed { outputs, tool, .. } = outcome else {
        return match outcome {
            Outcome::Failed(detail) => Verdict::Failed {
                reason: detail.clone(),
            },
            other => Verdict::Unverified {
                reason: other
                    .refusal()
                    .unwrap_or_else(|| "the reply carried nothing".to_owned()),
            },
        };
    };
    let solver = match tool {
        Some(tool) => format!(
            "{} {}",
            tool.id,
            tool.version.as_deref().unwrap_or("(version not reported)")
        ),
        None => "an unnamed tool".to_owned(),
    };
    let printed = outputs.values().find_map(|bytes| {
        let values = ngspice::read_print(std::str::from_utf8(bytes).ok()?).ok()?;
        asked
            .expected
            .iter()
            .all(|e| ngspice::printed(&values, &e.printed).is_some())
            .then_some(values)
    });
    let Some(observed) = printed else {
        return Verdict::Unverified {
            reason: format!(
                "the reply printed no block of the {} values asked",
                asked.expected.len()
            ),
        };
    };
    let mut outside = Vec::new();
    let (mut worst_volts, mut worst_relative): (f64, f64) = (0., 0.);
    for expected in &asked.expected {
        let Some(found) = ngspice::printed(&observed, &expected.printed) else {
            outside.push(format!("{} was not printed", expected.printed));
            continue;
        };
        let (native, unit, what) = (expected.native, expected.unit, &expected.what);
        let difference = (found - native).abs();
        let within = if expected.relative {
            let fraction = if native == 0. {
                f64::INFINITY
            } else {
                difference / native.abs()
            };
            worst_relative = worst_relative.max(fraction);
            fraction <= asked.agreement_relative
        } else {
            worst_volts = worst_volts.max(difference);
            difference <= asked.agreement_volts
        };
        if !within {
            outside.push(format!(
                "{found:.9e} {unit} for {what} against the native {native:.9e} {unit}, \
                 {difference:.3e} {unit} apart"
            ));
        }
    }
    if outside.is_empty() {
        Verdict::Agrees {
            solver,
            analysis: asked.analysis,
            compared: asked.expected.len(),
            worst_volts,
            agreement_volts: asked.agreement_volts,
            worst_relative,
            agreement_relative: asked.agreement_relative,
        }
    } else {
        Verdict::Disagrees { solver, outside }
    }
}

/// The session target a study's results are kept under: one per analysis, so an operating
/// point never supersedes a noise study.
fn study_experiment(analysis: &str) -> String {
    format!("{STUDY}.{}", analysis.replace(' ', "-"))
}

/// The job kind a study's result is kept as: a transient's run in time, every other study about
/// the DC operating point.
fn study_kind(analysis: &str) -> JobKind {
    if analysis == "transient" {
        JobKind::NativeTransient
    } else {
        JobKind::NativeDc
    }
}

/// A value for a CSV cell: quoted, its own quotes doubled.
fn cell(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// Keep `study` as the session's result for its analysis ([`Session::run_local`]): it read
/// every sheet and parameter of the design, and ran with the reference, the conditions and
/// `parameters` (the span, band, drive or output the builder typed). Its outputs are the study
/// itself — `operating-point.json` for a study about the DC point; `waveforms.csv` (its samples)
/// and `events.json` for a transient — so the same inputs reuse it ([`Local::Reused`]), a
/// changed design makes it stale, and Inspect shows what it read. The session must have been
/// offered a runner that grants the native kinds.
pub fn record(
    session: &mut Session,
    study: &Study,
    reference: &str,
    parameters: serde_json::Value,
) -> Result<Local, String> {
    let sheet = Sheet::of(session)?;
    if sheet.digest != study.digest {
        return Err(format!(
            "the design changed since the study; press {} again",
            button_of(study.analysis)
        ));
    }
    let read: BTreeMap<String, String> = sheet
        .members()
        .into_iter()
        .filter_map(|path| {
            let digest = session.sources().get(&path)?.digest.clone();
            Some((path, digest))
        })
        .collect();
    let kind = study_kind(study.analysis);
    let spec = JobSpec::new(
        kind,
        read,
        serde_json::json!({
            "experiment": study_experiment(study.analysis),
            "analysis": study.analysis,
            "reference": reference,
            "conditions": study.conditions,
            "parameters": parameters,
        }),
    );
    let summary = serde_json::to_vec_pretty(&serde_json::json!({
        "analysis": study.analysis,
        "conditions": study.conditions,
        "results": study.results,
        "exposure": study.exposure(),
        "gaps": study.gaps,
    }))
    .map_err(|e| format!("the study could not be written: {e}"))?;
    let mut waveforms = String::from("seconds,terminal,volts\n");
    for (seconds, terminal, volts) in &study.samples {
        waveforms.push_str(&format!("{seconds:e},{},{volts:e}\n", cell(terminal)));
    }
    crate::driver::ailuros_project::workload::job();
    // Through the kept-results runner, so `Keep result` can store what the study answered.
    crate::driver::ailuros_project::kept::run_local(session, spec, move |_| {
        Ok(match kind {
            JobKind::NativeTransient => BTreeMap::from([
                ("waveforms.csv".to_owned(), waveforms.into_bytes()),
                ("events.json".to_owned(), summary),
            ]),
            _ => BTreeMap::from([("operating-point.json".to_owned(), summary)]),
        })
    })
    .map_err(|e| e.to_string())
}

/// What [`record`] did, in the words that lead the study's notice. A superseded result is kept
/// for Inspect.
fn recorded(w: &mut World, shared: &Rc<Shared>, local: Local) -> Result<String, String> {
    match local {
        Local::Reused(result) => Ok(format!("reused, inputs unchanged · {result} · ")),
        Local::Landed(Landed::Current { result }) => Ok(format!("kept as {result} · ")),
        Local::Landed(Landed::Superseded { result, .. }) => {
            crate::driver::ailuros_project::superseded::kept(w, shared, &result);
            Ok(format!(
                "superseded · {result} answers a design that changed while it ran; it is kept \
                 against its own inputs · press Inspect to see what moved · "
            ))
        }
        Local::Landed(Landed::Stale { reason }) => Err(reason),
    }
}

/// The button that runs an analysis again.
fn button_of(analysis: &str) -> &'static str {
    match analysis {
        "transient" => "Transient",
        "frequency response" => "Frequency response",
        "noise" => "Noise",
        _ => "Operating point",
    }
}

/// The last study and its comparison, shared by the controls and the values.
#[derive(Default)]
pub(super) struct Kept {
    /// The design compiled for the last study, and the study.
    last: RefCell<Option<(Compiled, Study)>>,
    blocked: RefCell<Option<(String, String)>>,
    /// Its comparison with the independent evaluator.
    reference: RefCell<Verdict>,
    /// Each comparison said here, by the job result it was made from, for a reuse to say again.
    said: RefCell<BTreeMap<ObjectRef, String>>,
}

/// The Castle inputs the studies read that live beside `Compile circuit` and `Run compiled
/// circuit`.
#[derive(Clone, Copy)]
pub(super) struct Fields {
    pub(super) reference: NodeIdx,
    pub(super) temperature: NodeIdx,
    pub(super) span: NodeIdx,
    pub(super) watch: NodeIdx,
    pub(super) crossing: NodeIdx,
}

/// A typed percentage, `1 %` or `0.5%`, as a fraction.
fn percent(text: &str) -> Result<f64, String> {
    let number = text
        .trim()
        .strip_suffix('%')
        .ok_or_else(|| format!("{text} is not a percentage: type it with %"))?;
    let value: f64 = number
        .trim()
        .parse()
        .map_err(|_| format!("{text} is not a percentage"))?;
    if !(value.is_finite() && value > 0.) {
        return Err(format!("{text} is not a positive percentage"));
    }
    Ok(value / 100.)
}

impl Kept {
    /// A blocked solve has no values to record or send to a reference tool. Keep its
    /// diagnostics in place of any earlier study, including after a selection change.
    fn require_groups(
        &self,
        analysis: &str,
        sheet: &Sheet,
        compiled: &Compiled,
    ) -> Result<(), String> {
        if let Err(why) = ready(compiled, sheet) {
            let mut line = format!("{analysis} at {} · {why}", said(Conditions { kelvin: kelvin(compiled)? }));
            let missing = gaps(compiled);
            if !missing.is_empty() {
                line.push_str(&format!(" · gaps: {}", missing.join("; ")));
            }
            *self.last.borrow_mut() = None;
            *self.reference.borrow_mut() = Verdict::NotRun;
            *self.blocked.borrow_mut() = Some((compiled.digest.clone(), line.clone()));
            return Err(line);
        }
        Ok(())
    }
}

/// Read the sheet and the user's explicit choices before adding any study instruments.
fn inputs(w: &mut World, shared: &Shared, fields: Fields) -> Result<(Sheet, Terminal, Conditions), String> {
    let reference = look::field_text(w, fields.reference);
    let conditions = temperature(&look::field_text(w, fields.temperature))?;
    let sheet = Sheet::of(&shared.session.borrow())?;
    let reference = sheet.resolve(&reference)?;
    Ok((sheet, reference, conditions))
}

/// A bench supply is external to the sheet. The independent operating-point study
/// only includes one if the builder specifies both the terminal and the voltage.
fn dc_circuit(
    sheet: &Sheet,
    reference: &Terminal,
    conditions: Conditions,
    terminal: &str,
    voltage: &str,
) -> Result<(Compiled, Option<SourceSpec>), String> {
    if terminal.trim().is_empty() && voltage.trim().is_empty() {
        return Ok((compile(sheet, reference, conditions)?, None));
    }
    let source = SourceSpec {
        plus: sheet.resolve(terminal)?,
        volts: quantity(voltage, "V")?,
    };
    let compiled = super::compiled::compile_with(sheet, reference, conditions, |checked| {
        let plus = checked.node(&source.plus).ok_or("the DC supply is on no node")?;
        if plus == 0 {
            return Err("the DC supply terminal is on the reference".to_owned());
        }
        checked.push(plus, 0, Model::Voltage { volts: source.volts });
        Ok(())
    })?;
    Ok((compiled, Some(source)))
}

/// Compile the design as it stands, at the typed reference and temperature.
fn fresh(w: &mut World, shared: &Shared, fields: Fields) -> Result<(Sheet, Compiled), String> {
    let (sheet, reference, conditions) = inputs(w, shared, fields)?;
    let mut compiled = compile(&sheet, &reference, conditions)?;
    compiled.gaps = model_gaps(&shared.session.borrow(), &sheet);
    Ok((sheet, compiled))
}

/// The study controls: `Operating point`, `Transient`, `Frequency response`, `Noise` and
/// `Compare study with ngspice`, with their inputs.
pub(super) fn controls(
    w: &mut World,
    body: NodeIdx,
    shared: &Rc<Shared>,
    fields: Fields,
    notice: Signal<Arc<str>>,
    runner: fn(&mut World) -> Box<dyn Jobs>,
    kept: &Rc<Kept>,
) {
    let field = |w: &mut World, row: NodeIdx, name: &str, initial: &str, width: f32| {
        look::input(
            w,
            row,
            LayoutStyle::default().w(Sizing::Fixed(width)),
            name,
            initial,
            64,
        )
    };
    // Each study is kept in the session as its analysis's result, with what it read — reused
    // when nothing it read moved — and here with what it ran on, dropping any comparison of the
    // one before.
    let keep = move |w: &mut World,
                     shared: &Rc<Shared>,
                     kept: &Kept,
                     (compiled, study): (Compiled, Study),
                     parameters: serde_json::Value|
          -> Result<String, String> {
        let jobs = runner(w);
        let local = {
            let mut session = shared.session.borrow_mut();
            session.offer(&*jobs);
            record(&mut session, &study, &compiled.reference, parameters)?
        };
        let said = recorded(w, shared, local)?;
        let line = format!("{said}{}", study.line());
        *kept.blocked.borrow_mut() = None;
        *kept.last.borrow_mut() = Some((compiled, study));
        *kept.reference.borrow_mut() = Verdict::NotRun;
        Ok(line)
    };

    let row = look::wrap_row(w, body);
    {
        let (shared, kept) = (shared.clone(), kept.clone());
        let terminal = field(w, row, "DC supply terminal", "", 110.);
        let voltage = field(w, row, "DC supply voltage", "", 90.);
        look::button(w, row, "Operating point", move |w| {
            let said = (|| -> Result<String, String> {
                let (sheet, reference, conditions) = inputs(w, &shared, fields)?;
                let (mut compiled, source) = dc_circuit(
                    &sheet, &reference, conditions,
                    &look::field_text(w, terminal), &look::field_text(w, voltage),
                )?;
                compiled.gaps = model_gaps(&shared.session.borrow(), &sheet);
                kept.require_groups("operating point", &sheet, &compiled)?;
                let mut study = operating_point(&compiled, &sheet)?;
                let mut parameters = serde_json::json!({});
                if let Some(source) = source {
                    study.assumptions.push(format!(
                        "ideal {} V supply from {} to {} for this study",
                        source.volts, sheet.display(&source.plus), compiled.reference
                    ));
                    parameters["supply"] = serde_json::json!(source);
                }
                keep(w, &shared, &kept, (compiled, study), parameters)
            })();
            finish(w, &shared, notice, said);
        });
    }
    {
        let (shared, kept) = (shared.clone(), kept.clone());
        look::button(w, row, "Transient", move |w| {
            let span = look::field_text(w, fields.span);
            let watch = look::field_text(w, fields.watch);
            let crossing = look::field_text(w, fields.crossing);
            let said = (|| -> Result<String, String> {
                let seconds = quantity(&span, "s")?;
                if !(seconds.is_finite() && seconds >= 0.) {
                    return Err(format!("{span} is not a span of time"));
                }
                let level = if crossing.trim().is_empty() {
                    None
                } else {
                    Some(quantity(&crossing, "V")?)
                };
                let (sheet, mut compiled) = fresh(w, &shared, fields)?;
                kept.require_groups("transient", &sheet, &compiled)?;
                let watched = if watch.trim().is_empty() {
                    None
                } else {
                    Some(sheet.resolve(&watch)?)
                };
                if watched.is_none() && level.is_some() {
                    return Err("a crossing is watched at a terminal; type one".to_owned());
                }
                let span_ns = (seconds * 1e9).round() as u64;
                let study = transient(
                    &mut compiled,
                    &sheet,
                    span_ns,
                    watched.as_ref().map(|t| (t, level)),
                )?;
                let parameters = serde_json::json!({
                    "span_ns": span_ns,
                    "watch": watched.as_ref().map(|t| sheet.display(t)),
                    "crossing_volts": level,
                });
                keep(w, &shared, &kept, (compiled, study), parameters)
            })();
            finish(w, &shared, notice, said);
        });
    }

    let row = look::wrap_row(w, body);
    let drive_field = field(w, row, "Drive source", "V1", 60.);
    let output_field = field(w, row, "Study output", "", 110.);
    let from_field = field(w, row, "From frequency", "10 Hz", 80.);
    let to_field = field(w, row, "To frequency", "100 kHz", 80.);
    let points_field = field(w, row, "Points", "13", 50.);
    // The band and the output both studies read.
    let band = move |w: &mut World| -> Result<(String, f64, f64), String> {
        Ok((
            look::field_text(w, output_field),
            quantity(&look::field_text(w, from_field), "Hz")?,
            quantity(&look::field_text(w, to_field), "Hz")?,
        ))
    };
    {
        let (shared, kept) = (shared.clone(), kept.clone());
        look::button(w, row, "Frequency response", move |w| {
            let drive = look::field_text(w, drive_field);
            let points = look::field_text(w, points_field);
            let said = (|| -> Result<String, String> {
                let (typed, from, to) = band(w)?;
                let points: usize = points
                    .trim()
                    .parse()
                    .map_err(|_| format!("{points} is not a count of points"))?;
                let (sheet, compiled) = fresh(w, &shared, fields)?;
                kept.require_groups("frequency response", &sheet, &compiled)?;
                let at = sheet.resolve(&typed)?;
                let study = frequency(&compiled, &sheet, &drive, &at, (from, to, points))?;
                let parameters = serde_json::json!({
                    "drive": drive.trim(),
                    "output": sheet.display(&at),
                    "from_hz": from,
                    "to_hz": to,
                    "points": points,
                });
                keep(w, &shared, &kept, (compiled, study), parameters)
            })();
            finish(w, &shared, notice, said);
        });
    }
    {
        let (shared, kept) = (shared.clone(), kept.clone());
        look::button(w, row, "Noise", move |w| {
            let said = (|| -> Result<String, String> {
                let (typed, from, to) = band(w)?;
                let (sheet, compiled) = fresh(w, &shared, fields)?;
                kept.require_groups("noise", &sheet, &compiled)?;
                let at = sheet.resolve(&typed)?;
                let study = noise(&compiled, &sheet, &at, from, to)?;
                let parameters = serde_json::json!({
                    "output": sheet.display(&at),
                    "from_hz": from,
                    "to_hz": to,
                });
                keep(w, &shared, &kept, (compiled, study), parameters)
            })();
            finish(w, &shared, notice, said);
        });
    }

    let row = look::wrap_row(w, body);
    let agreement_field = field(w, row, "Agreement", "1 mV", 80.);
    let noise_field = field(w, row, "Noise agreement", "1 %", 80.);
    {
        let (shared, kept) = (shared.clone(), kept.clone());
        look::button(w, row, "Compare study with ngspice", move |w| {
            let agreement = look::field_text(w, agreement_field);
            let noise_agreement = look::field_text(w, noise_field);
            let jobs = runner(w);
            let said = (|| -> Result<String, String> {
                let volts = quantity(&agreement, "V")?;
                let relative = percent(&noise_agreement)?;
                let verdict = {
                    let last = kept.last.borrow();
                    let (compiled, study) = last.as_ref().ok_or(
                        "press Operating point, Transient, Frequency response or Noise first: \
                         its result is what is compared",
                    )?;
                    let mut session = shared.session.borrow_mut();
                    let said = kept.said.borrow();
                    offer_reference(
                        &mut session,
                        study,
                        compiled,
                        volts,
                        relative,
                        &*jobs,
                        &said,
                    )?
                };
                let line = verdict.line();
                if let Verdict::Running { job, asked } = &verdict {
                    // The reply comes back on the Content thread in a later turn, to this
                    // landing, registered before that turn can run.
                    let (shared, kept, asked) = (shared.clone(), kept.clone(), asked.clone());
                    super::worker::on_reply(w, *job, move |w, reply| {
                        let jobs = runner(w);
                        let (landed, from) = {
                            let mut session = shared.session.borrow_mut();
                            receive(&mut session, &asked, reply, &*jobs)
                        };
                        if let Some(result) = from {
                            kept.said.borrow_mut().insert(result, landed.line());
                        }
                        if let Verdict::Superseded { result } = &landed {
                            // Kept for Inspect; the line tells the builder to press it.
                            crate::driver::ailuros_project::superseded::kept(w, &shared, result);
                        }
                        *kept.reference.borrow_mut() = landed;
                        shared.changed(w);
                    });
                }
                *kept.reference.borrow_mut() = verdict;
                Ok(format!("study reference run · {line}"))
            })();
            finish(w, &shared, notice, said);
        });
    }
}

/// The values `Circuit study`, `Study exposure` and `Study reference`, each said stale once the
/// design changed.
pub(super) fn values(w: &mut World, body: NodeIdx, shared: &Rc<Shared>, kept: &Rc<Kept>) {
    let stale = |shared: &Shared, digest: &str| {
        !Sheet::of(&shared.session.borrow()).is_ok_and(|sheet| sheet.digest == digest)
    };
    let mark = move |shared: &Shared, digest: &str, line: String| {
        if stale(shared, digest) {
            format!("{line} · stale for the present design")
        } else {
            line
        }
    };
    {
        let (shared, kept) = (shared.clone(), kept.clone());
        crate::driver::ailuros_project::value(w, body, "Circuit study", move |w| {
            let _ = w.get(shared.turn);
            if let Some((digest, line)) = &*kept.blocked.borrow() {
                return Arc::from(mark(&shared, digest, line.clone()));
            }
            Arc::from(match &*kept.last.borrow() {
                None => "no study yet · press Operating point, Transient, Frequency response or \
                         Noise"
                    .to_owned(),
                Some((_, study)) => mark(&shared, &study.digest, study.line()),
            })
        });
    }
    {
        let (shared, kept) = (shared.clone(), kept.clone());
        crate::driver::ailuros_project::value(w, body, "Study exposure", move |w| {
            let _ = w.get(shared.turn);
            if let Some((digest, line)) = &*kept.blocked.borrow() {
                return Arc::from(mark(&shared, digest, line.clone()));
            }
            Arc::from(match &*kept.last.borrow() {
                None => "no study yet".to_owned(),
                Some((_, study)) => mark(&shared, &study.digest, study.exposure()),
            })
        });
    }
    {
        let (shared, kept) = (shared.clone(), kept.clone());
        crate::driver::ailuros_project::value(w, body, "Study reference", move |w| {
            let _ = w.get(shared.turn);
            let line = kept.reference.borrow().line();
            Arc::from(match &*kept.last.borrow() {
                Some((_, study)) if !matches!(*kept.reference.borrow(), Verdict::NotRun) => {
                    mark(&shared, &study.digest, line)
                }
                _ => line,
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::jobs::{Running, Tool};
    use lince_ailuros_project::session::{Edit, Seed};
    use lince_ecad::kicad::SHEET_VERSION;
    use lince_ecad::kicad::sheet::SheetFile;

    const ROOT: &str = "electronics/Study.kicad_sch";
    /// kT/q at `kelvin` from the SI constants, written here rather than read from the solver.
    fn thermal(kelvin: f64) -> f64 {
        1.380_649e-23 * kelvin / 1.602_176_634e-19
    }

    fn uuid(n: u32) -> String {
        format!("00000000-0000-4000-8000-{n:012x}")
    }

    /// A library symbol: pin 1 at its top, pin 2 at its bottom and, for three, pin 3 at its
    /// right, each 3.81 mm from its anchor.
    fn library(lib_id: &str, pins: usize) -> String {
        let bare = lib_id.rsplit(':').next().unwrap_or(lib_id);
        let mut body = String::new();
        for (number, at) in [("1", "0 3.81 270"), ("2", "0 -3.81 90"), ("3", "3.81 0 180")]
            .into_iter()
            .take(pins)
        {
            body.push_str(&format!(
                "        (pin passive line (at {at}) (length 1.27) (name \"~\") (number \
                 \"{number}\"))\n"
            ));
        }
        format!(
            "    (symbol \"{lib_id}\" (pin_names (hide yes)) (in_bom yes) (on_board yes)\n      \
             (property \"Reference\" \"X\" (at 2 0 0))\n      (symbol \"{bare}_1_1\"\n{body}      \
             ))\n"
        )
    }

    /// One drawn part: a label naming its net on each of its pins, in pin order.
    struct Part<'a> {
        lib: &'a str,
        reference: &'a str,
        value: &'a str,
        nets: &'a [&'a str],
        fields: Vec<(&'a str, &'a str)>,
    }

    fn draw(p: &Part, n: u32, x: u32) -> String {
        let mut fields = String::new();
        for (key, value) in &p.fields {
            fields.push_str(&format!("    (property \"{key}\" \"{value}\" (at {x} 60 0))\n"));
        }
        let anchors = [
            (format!("{x}"), "46.19"),
            (format!("{x}"), "53.81"),
            (format!("{}.81", x + 3), "50"),
        ];
        let mut labels = String::new();
        for (k, (net, (lx, ly))) in p.nets.iter().zip(anchors).enumerate() {
            labels.push_str(&format!(
                "  (label \"{net}\" (shape passive) (at {lx} {ly} 0) (uuid \"{}\"))\n",
                uuid(n * 10 + k as u32 + 1)
            ));
        }
        format!(
            "  (symbol (lib_id \"{}\") (at {x} 50 0) (unit 1)\n    (uuid \"{}\")\n    (property \
             \"Reference\" \"{}\" (at {x} 45 0))\n    (property \"Value\" \"{}\" (at {x} 55 0))\n\
             {fields}  )\n{labels}",
            p.lib,
            uuid(n),
            p.reference,
            p.value
        )
    }

    fn write(session: &mut Session, path: &str, bytes: Vec<u8>) {
        let edit = Edit::Source {
            path: path.to_owned(),
            bytes,
        };
        let preview = session
            .preview(&edit)
            .unwrap_or_else(|e| panic!("{path} previews: {e}"));
        session
            .apply(preview)
            .unwrap_or_else(|e| panic!("{path} applies: {e}"));
    }

    /// The drawn design, written through the editor's whole-source route, `rc` ohms in the
    /// transistor's collector:
    ///
    /// - V1 5 V on VCC, V2 0 V on IN, V3 5 V on STEP, each `+` on its pin 1;
    /// - an NPN common emitter: RS 100k from IN and RB 100k from VCC to B, RC to C, Q1
    ///   (IS 1e-14 A, BF 100) with its collector on C, base on B and emitter on GND;
    /// - a zener regulator: R1 470 Ω from VCC to Z, D1 (IS 1 pA, BV 3.3 V) from Z to GND;
    /// - an NTC divider: TH1 (10 kΩ at 298.15 K, B 3950 K) from VCC to T, R2 10k to GND;
    /// - a motor M1 (2 Ω, 0.1 N·m/A, 0.001 kg·m², 0.002 N·m·s/rad) across VCC;
    /// - the RC filter: R5 1k (Tolerance 1 %) from STEP to F, C1 1 µF from F to GND;
    /// - two linear regulators fed from VCC: U1 (3.3 V at 5 V in, line 0.001 V/V, load 0.2 Ω,
    ///   dropout 1 V, 1 mA quiescent, 0.5 A limit) into R6 330 Ω on REG, and U2 (5 V, dropout
    ///   1 V, 1 mA quiescent, 0.5 A limit) into R7 1k on R5V, which 5 V in cannot regulate.
    ///
    /// With `devices` false, Q1, D1, TH1, M1, U1 and U2 are left out of simulation
    /// (`Sim.Enable` 0).
    fn drawn(rc: &'static str, devices: bool) -> Session {
        let (mut session, _) = Session::new_project("Study", Seed::Sheet).expect("a blank project");
        redraw(&mut session, rc, devices);
        session
    }

    /// [`drawn`]'s design written over `session`'s root sheet, keeping its identity.
    fn redraw(session: &mut Session, rc: &'static str, devices: bool) {
        redraw_with(session, rc, devices, Vec::new());
    }

    /// [`redraw`] with `extra` parts placed beside the design.
    fn redraw_with(
        session: &mut Session,
        rc: &'static str,
        devices: bool,
        extra: Vec<Part<'static>>,
    ) {
        let root = SheetFile::parse(ROOT, session.bytes_of(ROOT).expect("the root sheet"))
            .expect("the root reads")
            .uuid()
            .to_owned();
        let source = |volts: &'static str| {
            vec![
                ("Sim.Device", "V"),
                ("Sim.Params", volts),
                ("Sim.Pins", "1=+ 2=-"),
            ]
        };
        let device = |mut fields: Vec<(&'static str, &'static str)>| {
            if !devices {
                fields.push(("Sim.Enable", "0"));
            }
            fields
        };
        let resistor = |reference: &'static str,
                        value: &'static str,
                        nets: &'static [&'static str]| Part {
            lib: "Lince:R",
            reference,
            value,
            nets,
            fields: Vec::new(),
        };
        let mut parts = vec![
            Part {
                lib: "Lince:VDC",
                reference: "V1",
                value: "VDC",
                nets: &["VCC", "GND"],
                fields: source("dc=5"),
            },
            Part {
                lib: "Lince:VDC",
                reference: "V2",
                value: "VDC",
                nets: &["IN", "GND"],
                fields: source("dc=0"),
            },
            Part {
                lib: "Lince:VDC",
                reference: "V3",
                value: "VDC",
                nets: &["STEP", "GND"],
                fields: source("dc=5"),
            },
            resistor("RS", "100k", &["IN", "B"]),
            resistor("RB", "100k", &["VCC", "B"]),
            resistor("RC", rc, &["VCC", "C"]),
            Part {
                lib: "Lince:Q",
                reference: "Q1",
                value: "2N3904",
                nets: &["C", "B", "GND"],
                fields: device(vec![
                    ("Sim.Device", "NPN"),
                    ("Sim.Params", "is=1e-14 bf=100"),
                    ("Sim.Pins", "1=C 2=B 3=E"),
                ]),
            },
            resistor("R1", "470", &["VCC", "Z"]),
            Part {
                lib: "Lince:D",
                reference: "D1",
                value: "3V3",
                nets: &["Z", "GND"],
                fields: device(vec![
                    ("Sim.Device", "D"),
                    ("Sim.Params", "is=1e-12 bv=3.3"),
                    ("Sim.Pins", "1=K 2=A"),
                ]),
            },
            Part {
                lib: "Lince:NTC",
                reference: "TH1",
                value: "10k",
                nets: &["VCC", "T"],
                fields: device(vec![
                    ("Sim.Device", "NTC"),
                    ("Sim.Params", "t0=298.15 b=3950"),
                    ("Sim.Pins", "1=+ 2=-"),
                ]),
            },
            resistor("R2", "10k", &["T", "GND"]),
            Part {
                lib: "Lince:M",
                reference: "M1",
                value: "M",
                nets: &["VCC", "GND"],
                fields: device(vec![
                    ("Sim.Device", "MOTOR"),
                    ("Sim.Params", "r=2 k=0.1 j=0.001 b=0.002"),
                    ("Sim.Pins", "1=+ 2=-"),
                ]),
            },
            Part {
                fields: vec![("Tolerance", "1 %")],
                ..resistor("R5", "1k", &["STEP", "F"])
            },
            Part {
                lib: "Lince:C",
                reference: "C1",
                value: "C",
                nets: &["F", "GND"],
                fields: vec![("Sim.Device", "C"), ("Sim.Params", "c=1u")],
            },
            Part {
                lib: "Lince:VREG",
                reference: "U1",
                value: "3V3",
                nets: &["VCC", "GND", "REG"],
                fields: device(vec![
                    ("Sim.Device", "VREG"),
                    (
                        "Sim.Params",
                        "vout=3.3 vin=5 line=0.001 load=0.2 dropout=1 iq=0.001 ilim=0.5",
                    ),
                    ("Sim.Pins", "1=IN 2=GND 3=OUT"),
                ]),
            },
            resistor("R6", "330", &["REG", "GND"]),
            Part {
                lib: "Lince:VREG",
                reference: "U2",
                value: "5V",
                nets: &["VCC", "GND", "R5V"],
                fields: device(vec![
                    ("Sim.Device", "VREG"),
                    ("Sim.Params", "vout=5 dropout=1 iq=0.001 ilim=0.5"),
                    ("Sim.Pins", "1=IN 2=GND 3=OUT"),
                ]),
            },
            resistor("R7", "1k", &["R5V", "GND"]),
        ];
        parts.extend(extra);
        let mut libs: Vec<(&str, usize)> = parts.iter().map(|p| (p.lib, p.nets.len())).collect();
        libs.sort_unstable();
        libs.dedup();
        let libraries: String = libs.iter().map(|(l, n)| library(l, *n)).collect();
        let body: String = parts
            .iter()
            .enumerate()
            .map(|(i, p)| draw(p, 0x100 + 0x10 * i as u32, 20 + 20 * i as u32))
            .collect();
        let text = format!(
            "(kicad_sch (version {SHEET_VERSION}) (generator \"lince\")\n  (uuid \"{root}\") \
             (paper \"A4\")\n  (lib_symbols\n{libraries}  )\n{body}  (sheet_instances\n    \
             (path \"/\" (page \"1\"))\n  ))\n"
        );
        write(session, ROOT, text.into_bytes());
    }

    /// The design compiled at `typed` temperature, as the study buttons compile it.
    fn compiled_at(session: &Session, typed: &str) -> (Sheet, Compiled) {
        let sheet = Sheet::of(session).expect("the drawn design reads");
        let gnd = sheet.resolve("GND").expect("GND");
        let conditions = temperature(typed).expect("a temperature");
        let compiled = compile(&sheet, &gnd, conditions).expect("it compiles");
        assert!(compiled.unsolved.is_empty(), "{:?}", compiled.unsolved);
        assert!(compiled.missing.is_empty(), "{:?}", compiled.missing);
        (sheet, compiled)
    }

    /// The operating point's volts at a net.
    fn volts(study: &Study, sheet: &Sheet, compiled: &Compiled, net: &str) -> f64 {
        let node = compiled
            .checked
            .node(&sheet.resolve(net).expect("the net"))
            .expect("compiled");
        study
            .operating_point
            .as_ref()
            .expect("an operating point")
            .iter()
            .find(|(n, _, _)| *n == node)
            .unwrap_or_else(|| panic!("{net} has no reading"))
            .2
    }

    /// The root of `f` between `low` and `high`, by bisection: `f(low)` and `f(high)` differ in
    /// sign.
    fn bisect(f: impl Fn(f64) -> f64, mut low: f64, mut high: f64) -> f64 {
        let rising = f(high) > f(low);
        for _ in 0..200 {
            let mid = 0.5 * (low + high);
            if (f(mid) > 0.) == rising {
                high = mid;
            } else {
                low = mid;
            }
        }
        0.5 * (low + high)
    }

    fn close(found: f64, expected: f64, tolerance: f64, what: &str) {
        assert!(
            (found - expected).abs() <= tolerance,
            "{what}: {found} against {expected} (tolerance {tolerance})"
        );
    }

    /// The figure a result line leads with.
    fn figure(line: &str) -> f64 {
        line.split_whitespace()
            .next()
            .and_then(|f| f.trim_end_matches('°').parse().ok())
            .unwrap_or_else(|| panic!("{line} leads with no figure"))
    }

    /// The four studies on a newly drawn design with a transistor, a zener regulator, an NTC
    /// sensor and a motor, through the routes the Castle's buttons take, against answers
    /// worked here by hand and by bisection.
    ///
    /// - Operating point at 27 °C: B solves (5 − V)/RB − V/RS = (IS/BF)(e^(V/VT) − 1) and C is
    ///   5 − RC·IS·e^(VB/VT); Z solves (5 − V)/R1 = IS·(e^((V − BV)/VT) − 1) − IS·(e^(−V/VT) − 1);
    ///   T is 5·R2/(R_T + R2) with R_T = 10k·e^(3950·(1/T − 1/298.15)); F is 5 V with C1 open;
    ///   the motor draws 5/(2 + k²/b) = 5/7 A and turns at (5 − 2·5/7)/k = 35.7143 rad/s.
    /// - At 0 °C only the temperature moves T.
    /// - Transient: F starts from C1's 0 V and rises through 2.5 V at RC·ln 2 = 693 147 ns.
    /// - Frequency response: F per volt of V3 is 1/(1 + jf/fc), fc = 1/(2π·1k·1µ); C per volt
    ///   of V2 is −gm·RC·(1/RS)/(1/RS + 1/RB + gm/BF), gm = (IS/VT)·e^(VB/VT), flat.
    /// - Noise, the devices left out: F sees 1 kΩ ∥ 1 µF, so S(f) = 4kTR/(1 + (2πfRC)²) and its
    ///   integral is 4kTR/(2πRC)·(atan 2πRC·f₂ − atan 2πRC·f₁); with a junction it is refused.
    /// - A changed design is never studied with the old models, and the study says what it
    ///   assumed, how it started, its temperature, its limits and each model as supplied.
    #[test]
    fn studies_of_a_drawn_design_answer_their_closed_forms() {
        let session = drawn("470", true);
        let (sheet, mut compiled) = compiled_at(&session, "27 °C");
        let vt = thermal(300.15);

        let op = operating_point(&compiled, &sheet).expect("the operating point");
        let base = bisect(
            |v| (5. - v) / 100e3 - v / 100e3 - 1e-14 / 100. * (v / vt).exp_m1(),
            0.,
            1.,
        );
        close(volts(&op, &sheet, &compiled, "B"), base, 1e-6, "B");
        let collector = 5. - 470. * 1e-14 * (base / vt).exp_m1();
        close(volts(&op, &sheet, &compiled, "C"), collector, 1e-6, "C");
        let zener = bisect(
            |v| {
                (5. - v) / 470. - 1e-12 * ((v - 3.3) / vt).exp_m1() + 1e-12 * (-v / vt).exp_m1()
            },
            0.,
            5.,
        );
        close(volts(&op, &sheet, &compiled, "Z"), zener, 1e-6, "Z");
        let ntc = |kelvin: f64| 10e3 * (3950. * (1. / kelvin - 1. / 298.15)).exp();
        let divider = |kelvin: f64| 5. * 10e3 / (ntc(kelvin) + 10e3);
        close(volts(&op, &sheet, &compiled, "T"), divider(300.15), 1e-9, "T");
        close(volts(&op, &sheet, &compiled, "F"), 5., 1e-9, "F, C1 open");
        // U1 regulates: V = 3.3 − 0.2·V/330. U2 has 5 V in and needs 6: 5 − 1 V of dropout.
        close(volts(&op, &sheet, &compiled, "REG"), 3.3 / (1. + 0.2 / 330.), 1e-9, "REG");
        close(volts(&op, &sheet, &compiled, "R5V"), 4., 1e-9, "R5V, in dropout");
        for (part, mode) in [("U1:", "regulating"), ("U2:", "in dropout")] {
            assert!(
                op.results.iter().any(|l| l.starts_with(part) && l.contains(mode)),
                "{part} {mode}: {:?}",
                op.results
            );
        }
        assert!(
            op.results
                .iter()
                .any(|l| l.starts_with("M1:") && l.contains("shaft 35.7143 rad/s")),
            "{:?}",
            op.results
        );
        assert!(op.conditions.starts_with("300.15 K"), "{}", op.conditions);
        assert!(op.initialization.contains("no ic="), "{}", op.initialization);
        let exposed = op.exposure();
        for said in [
            "Q1: Sim.Device NPN · Sim.Params bf=100 is=1e-14",
            "D1: Sim.Device D · Sim.Params bv=3.3 is=1e-12",
            "Ebers–Moll",
            "B-parameter",
            "in at most 96 iterations",
            "U1: Sim.Device VREG",
            "results are nominal",
            "R5 1 %",
            "R1 none stated",
            "U1 none stated",
            &compiled.digest[..12],
        ] {
            assert!(exposed.contains(said), "{said} in {exposed}");
        }
        // Every node is put to ngspice with its native answer.
        let asked = op.question.as_ref().expect("the operating point is asked");
        let reg = compiled
            .checked
            .node(&sheet.resolve("REG").expect("REG"))
            .expect("compiled");
        assert!(
            asked.expected.iter().any(|e| e.printed == format!("v(n{reg})")
                && (e.native - 3.3 / (1. + 0.2 / 330.)).abs() < 1e-9),
            "{:?}",
            asked.expected
        );

        // At 0 °C the sensor reads colder; nothing else was asked to change.
        let (cold_sheet, cold) = compiled_at(&session, "0 °C");
        let cold_op = operating_point(&cold, &cold_sheet).expect("the cold operating point");
        close(
            volts(&cold_op, &cold_sheet, &cold, "T"),
            divider(273.15),
            1e-9,
            "T at 0 °C",
        );
        assert!(cold_op.conditions.starts_with("273.15 K"), "{}", cold_op.conditions);

        let f = sheet.resolve("F").expect("F");
        let ran = transient(&mut compiled, &sheet, 1_000_000, Some((&f, Some(2.5))))
            .expect("the transient");
        let crossed = ran
            .results
            .iter()
            .find(|l| l.contains("rises through 2.5 V"))
            .unwrap_or_else(|| panic!("F rises through 2.5 V: {:?}", ran.results));
        close(figure(crossed), 693_147., 1_000., "the half-supply crossing, ns");
        assert!(ran.initialization.contains("C1 from 0 V"), "{}", ran.initialization);
        assert!(ran.initialization.contains("M1 from 0 V"), "{}", ran.initialization);
        assert!(ran.limits.iter().any(|l| l.contains("1e-9 absolute")), "{:?}", ran.limits);
        assert!(ran.exposure().contains("R5 1 %"), "every study lists the tolerances");
        // ngspice is asked F at the native crossing, where it must read the level.
        let asked = ran.question.as_ref().expect("the transient is asked");
        let at = asked
            .commands
            .iter()
            .find_map(|c| match c {
                Command::FindAt { name, at_s, .. } if name == "x0" => Some(*at_s),
                _ => None,
            })
            .expect("the crossing is asked");
        close(at * 1e9, figure(crossed), 0.5, "asked at the native crossing, ns");
        assert!(
            asked.expected.iter().any(|e| e.printed == "x0" && e.native == 2.5),
            "{:?}",
            asked.expected
        );
        assert!(
            asked
                .commands
                .iter()
                .any(|c| matches!(c, Command::TranFromRest { .. })),
            "from the stated initial values"
        );

        let pole = 1. / (std::f64::consts::TAU * 1e3 * 1e-6);
        let rc = frequency(&compiled, &sheet, "V3", &f, (pole / 10., pole * 10., 3))
            .expect("the filter's response");
        // The phase is the line's third word: "<dB> dB, <degrees>° at …".
        let phase = |line: &str| -> f64 {
            line.split_whitespace()
                .nth(2)
                .and_then(|d| d.trim_end_matches('°').parse().ok())
                .unwrap_or_else(|| panic!("{line} states no phase"))
        };
        for (line, ratio) in rc.results.iter().zip([0.1_f64, 1., 10.]) {
            let decibels = -10. * (1. + ratio * ratio).log10();
            close(figure(line), decibels, 1e-5, "the filter's gain, dB");
            close(phase(line), -ratio.atan().to_degrees(), 1e-3, "the filter's phase");
        }
        // Each point's real and imaginary parts, 1/(1 + r²) and −r/(1 + r²), are asked.
        let asked = rc.question.as_ref().expect("the response is asked");
        assert_eq!(asked.expected.len(), 6);
        for (pair, ratio) in asked.expected.chunks(2).zip([0.1_f64, 1., 10.]) {
            close(pair[0].native, 1. / (1. + ratio * ratio), 1e-9, "the real part");
            close(pair[1].native, -ratio / (1. + ratio * ratio), 1e-9, "the imaginary part");
        }
        let gm = 1e-14 / vt * (base / vt).exp();
        let gain = gm * 470. * (1. / 100e3) / (2. / 100e3 + gm / 100.);
        let c = sheet.resolve("C").expect("C");
        let amplifier = frequency(&compiled, &sheet, "V2", &c, (10., 100e3, 5))
            .expect("the amplifier's response");
        for line in &amplifier.results {
            close(figure(line), 20. * gain.log10(), 1e-4, "the amplifier's gain, dB");
            close(phase(line).abs(), 180., 1e-3, "inverting: the amplifier's phase");
        }
        assert!(
            frequency(&compiled, &sheet, "R5", &c, (10., 100e3, 5)).is_err(),
            "only a voltage source drives"
        );

        assert!(
            noise(&compiled, &sheet, &f, 10., 100e3)
                .is_err_and(|why| why.contains("shot noise")),
            "a junction's noise is not claimed"
        );
        let quiet = drawn("470", false);
        let (quiet_sheet, quiet_compiled) = compiled_at(&quiet, "27 °C");
        let quiet_f = quiet_sheet.resolve("F").expect("F");
        let band = noise(&quiet_compiled, &quiet_sheet, &quiet_f, 10., 100e3).expect("the noise");
        let four_ktr = 4. * 1.380_649e-23 * 300.15 * 1e3;
        let tau = std::f64::consts::TAU * 1e3 * 1e-6;
        for (line, hz) in band.results.iter().zip([10_f64, 100e3]) {
            let density = (four_ktr / (1. + (tau * hz).powi(2))).sqrt();
            close(figure(line) / density, 1., 1e-5, "the density, V/√Hz");
        }
        let rms = (four_ktr / tau * ((tau * 100e3).atan() - (tau * 10.).atan())).sqrt();
        close(figure(&band.results[2]) / rms, 1., 1e-4, "the band's RMS, V");
        // The band, and a narrow band at each end whose RMS is √(S·Δf), are asked relatively.
        let asked = band.question.as_ref().expect("the noise is asked");
        close(asked.expected[0].native / rms, 1., 1e-4, "the band asked");
        let width = (10. + 10. * DENSITY_BAND) - 10.;
        let narrow = (four_ktr / (1. + (tau * (10. + width / 2.)).powi(2)) * width).sqrt();
        close(asked.expected[1].native / narrow, 1., 1e-5, "the low band asked");
        assert!(asked.expected.iter().all(|e| e.relative && e.unit == "V rms"));

        // The design moves on: the old compilation answers nothing, and the study is stale.
        let changed = drawn("1k", true);
        let now = Sheet::of(&changed).expect("the changed design");
        assert_ne!(now.digest, op.digest, "the study keeps the revision it was solved at");
        assert!(
            operating_point(&compiled, &now).is_err_and(|why| why.contains("changed")),
            "a changed design is never studied with the old models"
        );
    }

    #[test]
    fn an_external_dc_supply_is_explicit_and_stays_out_of_the_drawing() {
        let session = super::super::view::live::tests::divider();
        let sheet = Sheet::of(&session).unwrap();
        let ret = sheet.resolve("RET").unwrap();
        let circuit = |at, v| dc_circuit(&sheet, &ret, temperature("27 °C").unwrap(), at, v);
        assert!(circuit("VIN", "").is_err());
        assert!(circuit("", "5 V").is_err());
        assert!(circuit("VIN", "3 A").is_err());
        assert!(circuit("RET", "5 V").is_err());
        for (at, voltage, expected) in [("VIN", "5 V", 2.5), ("J1.1", "3 V", 1.5), ("", "", 0.)] {
            let (compiled, supply) = circuit(at, voltage).unwrap();
            assert_eq!(supply.is_some(), !at.is_empty());
            let op = operating_point(&compiled, &sheet).unwrap();
            close(volts(&op, &sheet, &compiled, "SENSE"), expected, 1e-9, "equal halves");
        }
    }

    #[test]
    fn a_gap_on_the_return_blocks_the_study_and_discards_the_previous_values() {
        let mut session = drawn("470", true);
        let (sheet, compiled) = compiled_at(&session, "27 °C");
        let kept = Kept::default();
        let study = operating_point(&compiled, &sheet).unwrap();
        *kept.last.borrow_mut() = Some((compiled, study));
        redraw_with(&mut session, "470", true, vec![Part {
            lib: "Lince:OPAMP",
            reference: "U9",
            value: "LM358",
            nets: &["NC1", "NC2", "GND"],
            fields: Vec::new(),
        }]);
        let now = Sheet::of(&session).unwrap();
        let compiled = compile(&now, &now.resolve("GND").unwrap(), temperature("27 °C").unwrap()).unwrap();
        let why = kept.require_groups("operating point", &now, &compiled).unwrap_err();
        assert!(why.contains("nothing is solved") && why.contains(" · gaps: U9:"), "{why}");
        assert!(kept.last.borrow().is_none());
        assert_eq!(kept.blocked.borrow().as_ref(), Some(&(now.digest, why)));
    }

    /// A part the native evaluator has no equations for — three terminals, no model — is left
    /// out, never replaced: the study of the rest still runs, and names it as a gap in its line
    /// and its exposure, with the analyses it blocks.
    #[test]
    fn a_study_with_an_unsupported_part_runs_and_names_the_gap() {
        let (mut session, _) =
            Session::new_project("Study", Seed::Sheet).expect("a blank project");
        let op_amp = Part {
            lib: "Lince:OPAMP",
            reference: "U9",
            value: "LM358",
            nets: &["NC1", "NC2", "NC3"],
            fields: Vec::new(),
        };
        redraw_with(&mut session, "470", true, vec![op_amp]);
        let sheet = Sheet::of(&session).expect("the drawn design reads");
        let gnd = sheet.resolve("GND").expect("GND");
        let compiled = compile(&sheet, &gnd, temperature("27 °C").expect("a temperature"))
            .expect("it compiles");
        assert!(compiled.unsolved.is_empty(), "{:?}", compiled.unsolved);
        let op = operating_point(&compiled, &sheet).expect("the rest is studied");
        close(volts(&op, &sheet, &compiled, "F"), 5., 1e-9, "the rest is solved");
        assert_eq!(op.gaps.len(), 1, "{:?}", op.gaps);
        let gap = &op.gaps[0];
        assert!(
            gap.starts_with("U9")
                && gap.contains("unsupported · the native evaluator has no equations for it")
                && gap.contains("blocks operating point, transient, frequency response, noise"),
            "{gap}"
        );
        assert!(op.line().contains(&format!(" · gaps: {gap}")), "{}", op.line());
        assert!(op.exposure().ends_with(&format!(" · gaps: {gap}")), "{}", op.exposure());
        // A design with no gap says none.
        let whole = drawn("470", true);
        let (whole_sheet, whole_compiled) = compiled_at(&whole, "27 °C");
        let whole_op = operating_point(&whole_compiled, &whole_sheet).expect("studied");
        assert!(whole_op.gaps.is_empty() && !whole_op.line().contains("gaps:"));
    }

    /// Each study is the session's result for its analysis, solved here and landed as a
    /// worker's result lands:
    ///
    /// - the operating point lands current, with evidence of every sheet it read, as
    ///   `NativeDc`; asked again with nothing changed it is reused, not solved again;
    /// - the transient is its own result, `NativeTransient`, with its samples — the half-supply
    ///   crossing at RC·ln 2 among them — and keeps the operating point's current;
    /// - another span is another question;
    /// - the design edited: both results are stale, Inspect names the sheet that moved, and the
    ///   old study is never kept against the new design.
    #[test]
    fn a_study_is_kept_with_its_evidence_reused_while_its_inputs_hold_and_stale_after() {
        let mut session = drawn("470", true);
        session.offer(&super::super::selected::tests::Native);
        let (sheet, mut compiled) = compiled_at(&session, "27 °C");
        let none = || serde_json::json!({});

        let op = operating_point(&compiled, &sheet).expect("the operating point");
        let Local::Landed(Landed::Current { result }) =
            record(&mut session, &op, "GND", none()).expect("kept")
        else {
            panic!("the operating point lands current");
        };
        let evidence = session.evidence(&result).expect("it carries evidence").clone();
        assert_eq!(evidence.kind, JobKind::NativeDc);
        assert!(evidence.read.contains_key(ROOT), "{:?}", evidence.read);
        assert_eq!(
            record(&mut session, &op, "GND", none()).expect("asked again"),
            Local::Reused(result.clone())
        );

        let f = sheet.resolve("F").expect("F");
        let ran = transient(&mut compiled, &sheet, 1_000_000, Some((&f, Some(2.5))))
            .expect("the transient");
        assert!(
            ran.samples
                .iter()
                .any(|(t, _, v)| *v == 2.5 && (t - 693.147e-6).abs() < 1e-6),
            "{:?}",
            ran.samples
        );
        let span = |ns: u64| serde_json::json!({ "span_ns": ns });
        let Local::Landed(Landed::Current { result: run }) =
            record(&mut session, &ran, "GND", span(1_000_000)).expect("kept")
        else {
            panic!("the transient lands current");
        };
        assert_eq!(
            session.evidence(&run).map(|e| e.kind),
            Some(JobKind::NativeTransient)
        );
        assert_eq!(
            record(&mut session, &op, "GND", none()).expect("asked again"),
            Local::Reused(result.clone()),
            "another analysis is its own result"
        );
        assert!(
            matches!(
                record(&mut session, &ran, "GND", span(2_000_000)).expect("another span"),
                Local::Landed(Landed::Current { .. })
            ),
            "another span is another question"
        );

        redraw(&mut session, "1k", true);
        let stale = session.stale_results();
        for kept in [&result, &run] {
            let target = &session.evidence(kept).expect("recorded").target;
            assert!(stale.contains(target), "{stale:?}");
            assert!(session.inspect_result(kept).is_ok_and(|i| !i.current));
        }
        assert!(
            session
                .inspect_result(&result)
                .is_ok_and(|i| i.moved.iter().any(|p| p == ROOT)),
            "Inspect names the sheet that moved"
        );
        assert!(
            record(&mut session, &op, "GND", none()).is_err_and(|why| why.contains("changed")),
            "an old study is never kept against the new design"
        );
    }

    /// The reference deck is written from the parts as supplied, carries the study's
    /// temperature, and is one the worker runs.
    #[test]
    fn the_reference_deck_writes_the_supplied_models_at_the_stated_temperature() {
        let session = drawn("470", true);
        let (sheet, mut compiled) = compiled_at(&session, "27 °C");
        let op = operating_point(&compiled, &sheet).expect("the operating point");
        let question = op.question.as_ref().expect("asked");
        let deck = reference_deck(&compiled, &sheet, question).expect("the deck");
        for card in [
            ".temp 27.000000",
            "NPN(IS=1e-14 BF=1e2 BR=1e0 TNOM=27.000000)",
            "D(IS=1e-12 N=1e0 BV=3.3e0",
            "temper+273.15",
            // U1's law as supplied: regulated, dropout and limited, the least of them.
            "V=min((3.3e0)+(1e-3)*(v(n1,0)-(5e0))-(2e-1)*i(VR4),\
             min(v(n1,0)-(1e0),v(x4,0)-(i(VR4)-(5e-1))))",
            "DC 1e-3",
            "option reltol=1e-6",
        ] {
            assert!(deck.contains(card), "{card} in {deck}");
        }
        assert_eq!(super::super::worker::generated_only(&deck), Ok(()), "{deck}");
        let b = compiled
            .checked
            .node(&sheet.resolve("B").expect("B"))
            .expect("B is compiled");
        assert!(deck.contains(&format!("v(n{b})")), "{deck}");

        // The transient starts each storage card from its IC=, with no operating point first.
        let f = sheet.resolve("F").expect("F");
        let ran = transient(&mut compiled, &sheet, 1_000_000, Some((&f, Some(2.5))))
            .expect("the transient");
        let deck = reference_deck(&compiled, &sheet, ran.question.as_ref().expect("asked"))
            .expect("the transient deck");
        for card in ["IC=0e0", " uic\n", "\ntran ", "meas tran x0 find v(n"] {
            assert!(deck.contains(card), "{card} in {deck}");
        }
        assert_eq!(super::super::worker::generated_only(&deck), Ok(()), "{deck}");

        // The frequency response drives V3 with AC 1, and only V3.
        let rc = frequency(&compiled, &sheet, "V3", &f, (10., 1e3, 3)).expect("the response");
        let deck = reference_deck(&compiled, &sheet, rc.question.as_ref().expect("asked"))
            .expect("the response deck");
        assert_eq!(deck.matches(" AC 1").count(), 1, "{deck}");
        for card in ["DC 5e0 AC 1", "ac lin 1 1e1 1e1", "let a0r = real(v(n"] {
            assert!(deck.contains(card), "{card} in {deck}");
        }
        assert_eq!(super::super::worker::generated_only(&deck), Ok(()), "{deck}");

        // Noise is referred to a source carrying an AC value.
        let quiet = drawn("470", false);
        let (quiet_sheet, quiet_compiled) = compiled_at(&quiet, "27 °C");
        let quiet_f = quiet_sheet.resolve("F").expect("F");
        let band = noise(&quiet_compiled, &quiet_sheet, &quiet_f, 10., 100e3).expect("the noise");
        let deck = reference_deck(
            &quiet_compiled,
            &quiet_sheet,
            band.question.as_ref().expect("asked"),
        )
        .expect("the noise deck");
        for card in [" AC 1", "dec 100 1e1 1e5", "let n0 = onoise_total", "lin 2 1e1 "] {
            assert!(deck.contains(card), "{card} in {deck}");
        }
        assert_eq!(super::super::worker::generated_only(&deck), Ok(()), "{deck}");
    }

    /// ngspice's answer to `asked`: each printed value at its native answer, the first moved by
    /// `shift`, in the upper case a deck may write, with the version it ran as.
    fn answered(running: Running, asked: &Asked, shift: f64) -> Reply {
        let mut text = String::new();
        for (k, expected) in asked.expected.iter().enumerate() {
            let value = expected.native + if k == 0 { shift } else { 0. };
            text.push_str(&format!(
                "{} = {value:e}\n",
                expected.printed.to_ascii_uppercase()
            ));
        }
        Reply {
            running,
            outcome: Outcome::Completed {
                outputs: BTreeMap::from([("print.txt".to_owned(), text.into_bytes())]),
                diagnostics: Vec::new(),
                tool: Some(Tool {
                    id: "ngspice",
                    version: Some("44.2".to_owned()),
                    provider: Some("file:7".to_owned()),
                    self_tested: true,
                }),
            },
        }
    }

    /// `Compare study with ngspice` through the session, a runner standing in for the worker:
    ///
    /// - the deck dispatched carries the agreement; ngspice 0.5 mV off at one node agrees within
    ///   1 mV, and the comparison is had with the result it was made from;
    /// - asked again with nothing changed, nothing runs and that comparison is said again,
    ///   "reused, inputs unchanged";
    /// - a 0.1 mV agreement is a new question: it runs, and the same 0.5 mV now disagrees;
    /// - at 0 °C, the design edited while it runs: the reply is kept superseded for Inspect,
    ///   against its own inputs, and never compared.
    #[test]
    fn a_study_comparison_is_reused_while_its_inputs_hold_and_a_late_one_is_kept_superseded() {
        let worker = super::super::selected::tests::Asking::default();
        let mut session = drawn("470", true);
        let (sheet, compiled) = compiled_at(&session, "27 °C");
        let op = operating_point(&compiled, &sheet).expect("the operating point");

        let none = BTreeMap::new();
        let offered = offer_reference(&mut session, &op, &compiled, 1e-3, 0.01, &worker, &none)
            .expect("it is offered");
        let Verdict::Running { asked, .. } = &offered else {
            panic!("dispatched: {offered:?}");
        };
        let (running, spec) = worker.last();
        assert_eq!(spec.settings["agreement_volts"].as_f64(), Some(1e-3));
        assert!(asked.expected.len() >= 10, "every net is asked: {:?}", asked.expected);
        let (landed, from) = receive(&mut session, asked, answered(running, asked, 5e-4), &worker);
        let Verdict::Agrees { worst_volts, .. } = &landed else {
            panic!("0.5 mV is within 1 mV: {landed:?}");
        };
        close(*worst_volts, 5e-4, 1e-12, "the largest difference");
        let from = from.expect("it landed current");

        let said = BTreeMap::from([(from.clone(), landed.line())]);
        let dispatched = worker.asked.borrow().len();
        let again = offer_reference(&mut session, &op, &compiled, 1e-3, 0.01, &worker, &said)
            .expect("offered again");
        assert_eq!(
            again,
            Verdict::Reused {
                result: from,
                said: landed.line()
            }
        );
        assert!(again.line().starts_with("reused, inputs unchanged · agrees · ngspice 44.2"));
        assert_eq!(worker.asked.borrow().len(), dispatched, "nothing was run");

        let tighter = offer_reference(&mut session, &op, &compiled, 1e-4, 0.01, &worker, &said)
            .expect("offered tighter");
        let Verdict::Running { asked, .. } = &tighter else {
            panic!("another agreement is asked afresh: {tighter:?}");
        };
        let (running, _) = worker.last();
        let (landed, _) = receive(&mut session, asked, answered(running, asked, 5e-4), &worker);
        assert!(matches!(landed, Verdict::Disagrees { .. }), "{landed:?}");

        let (cold_sheet, cold) = compiled_at(&session, "0 °C");
        let cold_op = operating_point(&cold, &cold_sheet).expect("the cold operating point");
        let offered = offer_reference(&mut session, &cold_op, &cold, 1e-3, 0.01, &worker, &said)
            .expect("offered at 0 °C");
        let Verdict::Running { asked, .. } = &offered else {
            panic!("another temperature is another deck: {offered:?}");
        };
        let (running, _) = worker.last();
        redraw(&mut session, "1k", true);
        let (late, from) = receive(&mut session, asked, answered(running, asked, 0.), &worker);
        assert_eq!(from, None, "a late reply is no current result");
        let Verdict::Superseded { result } = &late else {
            panic!("superseded: {late:?}");
        };
        assert!(late.line().contains("press Inspect"), "{}", late.line());
        assert!(
            session.inspect_result(result).is_ok_and(|i| !i.current),
            "kept against its own inputs"
        );
    }

    /// The transient, the frequency response and the noise are put to the worker as the
    /// operating point is, each in its own deck, and compared value by value: exact answers
    /// agree; a noise figure 2 % off disagrees within 1 % and agrees within 5 %, since noise is
    /// held to the relative agreement and not to volts.
    #[test]
    fn every_study_is_compared_value_by_value() {
        let worker = super::super::selected::tests::Asking::default();
        let mut session = drawn("470", true);
        let (sheet, mut compiled) = compiled_at(&session, "27 °C");
        let f = sheet.resolve("F").expect("F");
        let none = BTreeMap::new();

        let ran = transient(&mut compiled, &sheet, 1_000_000, Some((&f, Some(2.5))))
            .expect("the transient");
        let rc = frequency(&compiled, &sheet, "V3", &f, (10., 1e3, 3)).expect("the response");
        for study in [&ran, &rc] {
            let offered =
                offer_reference(&mut session, study, &compiled, 1e-3, 0.01, &worker, &none)
                    .expect("it is offered");
            let Verdict::Running { asked, .. } = &offered else {
                panic!("dispatched: {offered:?}");
            };
            let (running, spec) = worker.last();
            let deck = spec.settings["deck_text"].as_str().expect("the deck");
            assert_eq!(super::super::worker::generated_only(deck), Ok(()), "{deck}");
            assert_eq!(spec.settings["analysis"].as_str(), Some(study.analysis));
            let (landed, _) = receive(&mut session, asked, answered(running, asked, 0.), &worker);
            let Verdict::Agrees {
                analysis, compared, ..
            } = &landed
            else {
                panic!("the {} agrees: {landed:?}", study.analysis);
            };
            assert_eq!((*analysis, *compared), (study.analysis, asked.expected.len()));
        }

        let quiet = drawn("470", false);
        let (quiet_sheet, quiet_compiled) = compiled_at(&quiet, "27 °C");
        let quiet_f = quiet_sheet.resolve("F").expect("F");
        let band = noise(&quiet_compiled, &quiet_sheet, &quiet_f, 10., 100e3).expect("the noise");
        let mut session = quiet;
        let mut verdicts = Vec::new();
        for relative in [0.01, 0.05] {
            let offered = offer_reference(
                &mut session,
                &band,
                &quiet_compiled,
                1e-3,
                relative,
                &worker,
                &none,
            )
            .expect("it is offered");
            let Verdict::Running { asked, .. } = &offered else {
                panic!("another agreement is asked afresh: {offered:?}");
            };
            let (running, _) = worker.last();
            let reply = answered(running, asked, asked.expected[0].native * 0.02);
            verdicts.push(receive(&mut session, asked, reply, &worker).0);
        }
        assert!(matches!(verdicts[0], Verdict::Disagrees { .. }), "{:?}", verdicts[0]);
        let Verdict::Agrees { worst_relative, .. } = &verdicts[1] else {
            panic!("2 % is within 5 %: {:?}", verdicts[1]);
        };
        close(*worst_relative, 0.02, 1e-9, "the largest relative difference");
        assert!(verdicts[1].line().contains("noise within 5.000 %"), "{}", verdicts[1].line());
    }

    /// Every study of [`drawn`], transistor, zener, regulators, NTC and motor included, solved
    /// again by ngspice in the confined worker the Castle dispatches: the operating point at
    /// 27 °C and at 0 °C, the transient of the RC filter and the motor from rest, the frequency
    /// response of the filter and of the amplifier, each within 1 mV, and the filter's noise,
    /// left without its junctions, within 1 %. Each is kept with the version ngspice ran as.
    #[test]
    #[ignore = "needs ngspice on PATH and LINCE_BOUNDED_WORKER: nix develop .#ailuros-tools"]
    fn circuit_study_with_ngspice() {
        let present = super::super::selected::tests::Present::here();
        let none = BTreeMap::new();
        let compare = |session: &mut Session, study: &Study, compiled: &Compiled| {
            let offered = offer_reference(session, study, compiled, 1e-3, 0.01, &present, &none)
                .expect("it is offered");
            let Verdict::Running { asked, .. } = &offered else {
                panic!("dispatched: {offered:?}");
            };
            let reply = present.replies.borrow_mut().pop().expect("the worker answered");
            let (landed, _) = receive(session, asked, reply, &present);
            let Verdict::Agrees {
                solver, compared, ..
            } = &landed
            else {
                panic!("ngspice agrees on the {}: {landed:?}", study.analysis);
            };
            assert_eq!(solver, &format!("ngspice {}", present.version));
            assert_eq!(*compared, asked.expected.len());
            *compared
        };

        let mut session = drawn("470", true);
        for typed in ["27 °C", "0 °C"] {
            let (sheet, compiled) = compiled_at(&session, typed);
            let study = operating_point(&compiled, &sheet).expect("the operating point");
            let compared = compare(&mut session, &study, &compiled);
            assert!(compared >= 10, "every net is compared at {typed}: {compared}");
        }
        let (sheet, mut compiled) = compiled_at(&session, "27 °C");
        let f = sheet.resolve("F").expect("F");
        let c = sheet.resolve("C").expect("C");
        let ran = transient(&mut compiled, &sheet, 1_000_000, Some((&f, Some(2.5))))
            .expect("the transient");
        compare(&mut session, &ran, &compiled);
        let pole = 1. / (std::f64::consts::TAU * 1e3 * 1e-6);
        let rc = frequency(&compiled, &sheet, "V3", &f, (pole / 10., pole * 10., 3))
            .expect("the filter's response");
        compare(&mut session, &rc, &compiled);
        let amplifier = frequency(&compiled, &sheet, "V2", &c, (10., 100e3, 3))
            .expect("the amplifier's response");
        compare(&mut session, &amplifier, &compiled);

        let mut quiet = drawn("470", false);
        let (quiet_sheet, quiet_compiled) = compiled_at(&quiet, "27 °C");
        let quiet_f = quiet_sheet.resolve("F").expect("F");
        let band = noise(&quiet_compiled, &quiet_sheet, &quiet_f, 10., 100e3).expect("the noise");
        assert_eq!(compare(&mut quiet, &band, &quiet_compiled), 3);
    }
}
