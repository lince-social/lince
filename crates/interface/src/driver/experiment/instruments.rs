//! Instruments on the selected schematic (Ailuros 13, "Make the probes, scope, spectrum,
//! triggers, sweeps and assertions in `lince-network-instruments` available from the selected
//! schematic. Compare ideal observation with a meter of known input resistance. Store the
//! stimuli, model choices, simulation clock, tolerances and results with the circuit
//! revision.").
//!
//! | Sentence | Where |
//! | --- | --- |
//! | Probes | [`Instruments::add_voltage_probe`] (between two terminals of the sheet, or one and the reference; ideal, or a meter of stated input resistance) and [`Instruments::add_current_probe`] (through a two-terminal part or a source of these instruments), each a `lince_network_instruments::Probe` on the compiled design ([`Instruments::build`]) |
//! | Scope and triggers | [`Instruments::set_scope`]: channels, the probe the trigger watches, a rising or falling edge (located by the solver on a voltage against the reference) or a level, the sample period, samples before and after the trigger and the window; recorded by a `Bench` capture on the same circuit with the same stimuli ([`scope`]) |
//! | Spectrum | [`Instruments::set_spectrum`]: one channel of the finished capture through `lince_network_instruments::spectrum::analyse` |
//! | Sweeps | [`Instruments::set_sweep`]: one part's or source's parameter over listed values, each a candidate run of the `Experiment` |
//! | Assertions | [`Instruments::add_assertion`]: a value at a time, a range over a span, a crossing at a time, each decided against [`Instruments::set_tolerances`] |
//! | Stimuli | [`Instruments::add_stimulus`] and [`Instruments::add_source`]: a value for the whole trial, a change at a time, or values stepped through at a period; sources of the experiment's own, never drawn on the sheet |
//! | Ideal against a meter | [`Instruments::run`]: every run again with each meter made ideal, and per meter the largest difference it makes and when; the scope's trigger time with and without the meters |
//! | Stored with the circuit revision | [`keep`]: the recipe ([`recipe_path`], a source), the `lince-network-instruments` experiment as it saves itself ([`experiment_path`]: the stimuli as overrides and a timeline, the model choices, the simulation clock, the tolerances, the circuit revision and fingerprint it ran on and its recorded digest) and the results ([`results_path`]), both derived from the recipe and every sheet the design is read from |
//!
//! **One circuit for every instrument.** The design is compiled once at the chosen reference and
//! temperature ([`compile_with`]), the experiment's sources added there, so the design check,
//! the solve group, the probes, the scope and the sweep all see the same parts. A part with no
//! model on the solved circuit leaves nothing solved and says why.
//!
//! **A result answers its inputs.** [`Record`] names the design digest, the recipe digest and the
//! circuit revision; it is said stale once either input moves ([`Record::stale`]), and a run on
//! the same revision says whether it reproduced the digest the saved experiment recorded.
//!
//! In the Castle: `New instruments` (at the typed `Reference terminal` and `Temperature`),
//! `Add instrument source`, `Add voltage probe`, `Add current probe`, `Remove instrument`, `Add
//! stimulus`, `Clear stimuli`, `Set clock`, `Set tolerances`, `Set scope`, `Clear scope`, `Set
//! spectrum`, `Set sweep`, `Clear sweep`, `Add assertion`, `Clear assertions` and `Run
//! instruments`, with their inputs ([`controls`]); the values `Instrument setup`, `Instrument
//! results`, `Instrument loading`, `Instrument scope` and `Instrument spectrum` ([`values`]).

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_package::Role;
use lince_ailuros_project::session::Session;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_network_instruments::experiment::{
    Assertion, CandidateCircuit, Change, Clock, Experiment, MAX_CHANGES, Override, Parameter,
    Results, Revision, Sweep, Tolerances, Verdict,
};
use lince_network_instruments::probe::{Loading, Probe};
use lince_network_instruments::spectrum::{self, Spectrum, Window};
use lince_network_instruments::{Bench, Capture, Edge, Phase, Setup, Trigger};
use lince_network_solver::{Element, ElementId, Model, Node};
use lince_wire::stepping::Stepping;
use serde::{Deserialize, Serialize};

use super::compiled::{Compiled, compile_with};
use super::selected::{PRODUCER, Sheet, Terminal, finish, quantity};
use super::study::{model_gaps, temperature};
use crate::driver::ailuros_project::Shared;

/// The schema of a saved instrument recipe.
pub const SCHEMA: &str = "ailuros.circuit-instruments/1";
/// The schema of a kept result.
pub const RECORD_SCHEMA: &str = "ailuros.circuit-instruments-results/2";
/// The solver authority of the scope's group.
pub(super) const AUTHORITY: u64 = 133;

/// The recipe's package path: a source.
pub fn recipe_path(id: &str) -> String {
    format!("experiments/{id}.instruments.json")
}

/// The package path of the `lince-network-instruments` experiment as it saved itself.
pub fn experiment_path(id: &str) -> String {
    format!("experiments/{id}.instruments.experiment.txt")
}

/// The package path of the kept results.
pub fn results_path(id: &str) -> String {
    format!("experiments/{id}.instruments.results.json")
}

/// A voltage source of the experiment's own, from a terminal to the reference. It is never drawn
/// on the sheet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Supply {
    /// Its name, which stimuli, sweeps and current probes use.
    pub name: String,
    /// The terminal its positive lead is on.
    pub plus: Terminal,
    /// Its output, volts.
    pub volts: f64,
}

/// What a probe observes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Observe {
    /// The voltage of `plus` against `minus`, or against the reference with none; an ideal
    /// observer, or a meter of `input_ohms` input resistance.
    Voltage {
        plus: Terminal,
        minus: Option<Terminal>,
        input_ohms: Option<f64>,
    },
    /// The current through a two-terminal part or a source of these instruments, from its first
    /// terminal to its second.
    Current { target: String },
}

/// A probe by name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeSpec {
    pub name: String,
    pub on: Observe,
}

/// A stimulus: a parameter of a part or a source for the whole trial (`at_ns` none), changed at
/// a time, or stepped through `values` every `every_ns` from `at_ns` to the stop time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stimulus {
    pub target: String,
    /// The parameter's word, such as `volts` or `ohms`.
    pub parameter: String,
    /// In the parameter's SI unit.
    pub values: Vec<f64>,
    pub at_ns: Option<u64>,
    pub every_ns: Option<u64>,
}

/// A sweep: one parameter of a part or a source over listed values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SweepSpec {
    pub target: String,
    pub parameter: String,
    pub values: Vec<f64>,
}

/// What an assertion expects of a probe, in the probe's unit.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Check {
    At {
        at_ns: u64,
        expected: f64,
    },
    Within {
        from_ns: u64,
        to_ns: u64,
        min: f64,
        max: f64,
    },
    Crosses {
        rising: bool,
        level: f64,
        at_ns: u64,
    },
}

/// An assertion on a probe by name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub probe: String,
    pub check: Check,
}

/// The simulation clock: the sample period and stop time of every run, where its zero sits on the
/// project's shared clock and the tick every time lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClockSpec {
    pub period_ns: u64,
    pub stop_ns: u64,
    pub origin_ns: u64,
    pub tick_ns: u64,
}

/// How close is close enough: in the observation's unit, as a fraction of the expected value, and
/// for a crossing's time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToleranceSpec {
    pub absolute: f64,
    pub relative: f64,
    pub time_ns: u64,
}

/// What starts the scope's record.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TriggerSpec {
    Rising(f64),
    Falling(f64),
    Above(f64),
    Below(f64),
}

/// The scope.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeSpec {
    /// The probes recorded, by name.
    pub channels: Vec<String>,
    /// The probe the trigger watches.
    pub source: String,
    pub trigger: TriggerSpec,
    pub period_ns: u64,
    /// Samples kept before the trigger.
    pub before: usize,
    /// Samples taken after the trigger sample.
    pub after: usize,
    /// How long the scope waits armed for its trigger.
    pub window_ns: u64,
}

/// The spectrum of one scope channel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpectrumSpec {
    pub channel: String,
    /// A periodic Hann window; otherwise rectangular.
    pub hann: bool,
}

/// The editable recipe of the instruments on the project's sheet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Instruments {
    /// Always [`SCHEMA`].
    pub schema: String,
    pub id: String,
    /// The root sheet's package path.
    pub sheet: String,
    /// Node 0 of every run.
    pub reference: Terminal,
    /// The temperature every characterized part is evaluated at, as typed.
    pub temperature: String,
    pub sources: Vec<Supply>,
    pub probes: Vec<ProbeSpec>,
    pub stimuli: Vec<Stimulus>,
    pub sweep: Option<SweepSpec>,
    pub assertions: Vec<Expect>,
    pub clock: ClockSpec,
    pub tolerances: ToleranceSpec,
    pub scope: Option<ScopeSpec>,
    pub spectrum: Option<SpectrumSpec>,
}

/// The instruments built on the compiled design.
pub struct Built {
    /// The design compiled at the reference and temperature, the sources included.
    pub compiled: Compiled,
    /// The solve group the probes read, as a revision of `lince-network-instruments`.
    pub revision: Revision,
    /// Probes, stimuli, sweep, assertions, tolerances, clock and model choices.
    pub experiment: Experiment,
    /// The scope's setup, channels and trigger source by probe index.
    pub scope: Option<Setup>,
    /// The spectrum's channel by probe index, and its window.
    pub spectrum: Option<(usize, Window)>,
    /// The sheet it was built from.
    pub sheet: String,
    /// The sources of these instruments, by name, as elements of the solved circuit.
    pub sources: Vec<(String, ElementId)>,
}

impl Built {
    /// A part or a source by its name: one two-terminal element of the solved circuit.
    pub fn target(&self, name: &str) -> Result<ElementId, String> {
        target_in(&self.compiled, &self.sources, &self.revision, &self.sheet, name)
    }
}

/// A part of `compiled` or a source of `added` by its name: one two-terminal element of the
/// solved circuit `revision`.
fn target_in(
    compiled: &Compiled,
    added: &[(String, ElementId)],
    revision: &Revision,
    sheet: &str,
    name: &str,
) -> Result<ElementId, String> {
    if let Some((_, id)) = added.iter().find(|(n, _)| n == name) {
        return Ok(*id);
    }
    let of: Vec<ElementId> = compiled
        .checked
        .elements
        .iter()
        .filter(|e| {
            compiled
                .checked
                .map
                .part_of(e.id)
                .is_some_and(|p| p.reference == name)
        })
        .map(|e| e.id)
        .collect();
    match of.as_slice() {
        [] => Err(format!(
            "{name} is neither a modelled part of {sheet} nor a source of these instruments"
        )),
        [id] if compiled.is_device(*id) => Err(format!(
            "{name} is a characterized device; a probe, a stimulus or a sweep acts on a \
             two-terminal part with a stated value"
        )),
        [id] if revision.element(*id).is_none() => Err(format!(
            "{name} is not on the solved circuit: nothing joins it to the reference"
        )),
        [id] => Ok(*id),
        many => Err(format!(
            "{name} is modelled by {} elements; a probe, a stimulus or a sweep acts on a \
             two-terminal part",
            many.len()
        )),
    }
}

/// One run of the instruments.
pub struct Ran {
    pub built: Built,
    /// Every candidate with the probes as declared.
    pub results: Results,
    /// The same with every meter made ideal; `None` when every probe is ideal.
    pub ideal: Option<Results>,
    /// Each candidate's readings and measurements. Retain summaries, never one
    /// live scope buffer per swept value.
    pub runs: Vec<RunRecord>,
}

/// A name a builder gives a probe or a source: it is saved in the experiment's text, so it is
/// one word.
fn plain_name(text: &str, what: &str) -> Result<String, String> {
    let name = text.trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!(
            "{what} {name:?} must be one word of letters, digits, - or _"
        ));
    }
    Ok(name.to_owned())
}

/// A typed time in whole nanoseconds.
fn ns(text: &str) -> Result<u64, String> {
    let seconds = quantity(text, "s")?;
    let nanoseconds = (seconds * 1e9).round();
    if !(nanoseconds.is_finite() && (0. ..=u64::MAX as f64).contains(&nanoseconds)) {
        return Err(format!("{} is not a time from zero", text.trim()));
    }
    Ok(nanoseconds as u64)
}

/// A typed time, or `None` when nothing is typed.
fn maybe_ns(text: &str) -> Result<Option<u64>, String> {
    if text.trim().is_empty() {
        Ok(None)
    } else {
        ns(text).map(Some)
    }
}

/// A count of samples.
fn count(text: &str, what: &str) -> Result<usize, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("{} is not a count of {what}", text.trim()))
}

/// A typed list of values in `unit`, separated by commas.
fn list(text: &str, unit: &str) -> Result<Vec<f64>, String> {
    let values: Vec<f64> = text
        .split(',')
        .filter(|v| !v.trim().is_empty())
        .map(|v| quantity(v, unit))
        .collect::<Result<_, _>>()?;
    if values.is_empty() {
        return Err(format!("type at least one value in {unit}"));
    }
    Ok(values)
}

/// A parameter by its word.
pub(super) fn parameter_of(word: &str) -> Result<Parameter, String> {
    let word = word.trim();
    Parameter::ALL
        .into_iter()
        .find(|p| p.word() == word)
        .ok_or_else(|| {
            let words: Vec<&str> = Parameter::ALL.iter().map(|p| p.word()).collect();
            format!("{word:?} is not a parameter: use one of {}", words.join(", "))
        })
}

/// A time as the builder reads it.
pub(super) fn time(ns: u64) -> String {
    format!("{} µs", ns as f64 / 1e3)
}

/// A terminal as the builder reads it, or that it left the sheet.
fn shown(sheet: &Sheet, terminal: &Terminal) -> String {
    if sheet.has(terminal) {
        sheet.display(terminal)
    } else {
        "a terminal no longer on the sheet".to_owned()
    }
}

/// A typed trigger: `rising 1 V`, `falling 1 V`, `above 1 V` or `below 1 V`, in `unit`.
fn trigger_of(text: &str, unit: &str) -> Result<TriggerSpec, String> {
    let form = || {
        format!(
            "{}: type rising, falling, above or below and a level, such as rising 1.25 {unit}",
            text.trim()
        )
    };
    let (word, level) = text.trim().split_once(' ').ok_or_else(form)?;
    let level = quantity(level, unit)?;
    Ok(match word {
        "rising" => TriggerSpec::Rising(level),
        "falling" => TriggerSpec::Falling(level),
        "above" => TriggerSpec::Above(level),
        "below" => TriggerSpec::Below(level),
        _ => return Err(form()),
    })
}

/// A typed assertion in `unit`: `at 1 ms is 2.5 V`, `within 1 ms to 4 ms between 1 V and 2 V`,
/// `rises through 1.25 V at 450 µs` or `falls through 1.25 V at 450 µs`.
fn check_of(text: &str, unit: &str) -> Result<Check, String> {
    let typed = text.trim();
    let form = || {
        format!(
            "{typed}: type at <time> is <value>, within <time> to <time> between <value> and \
             <value>, or rises (falls) through <value> at <time>"
        )
    };
    if let Some(rest) = typed.strip_prefix("at ") {
        let (at, value) = rest.split_once(" is ").ok_or_else(form)?;
        return Ok(Check::At {
            at_ns: ns(at)?,
            expected: quantity(value, unit)?,
        });
    }
    if let Some(rest) = typed.strip_prefix("within ") {
        let (span, range) = rest.split_once(" between ").ok_or_else(form)?;
        let (from, to) = span.split_once(" to ").ok_or_else(form)?;
        let (min, max) = range.split_once(" and ").ok_or_else(form)?;
        let (from_ns, to_ns) = (ns(from)?, ns(to)?);
        let (min, max) = (quantity(min, unit)?, quantity(max, unit)?);
        if from_ns > to_ns || min > max {
            return Err(format!(
                "{typed}: the span starts before it ends and the range's low end is under its \
                 high end"
            ));
        }
        return Ok(Check::Within {
            from_ns,
            to_ns,
            min,
            max,
        });
    }
    let (rising, rest) = if let Some(rest) = typed.strip_prefix("rises through ") {
        (true, rest)
    } else if let Some(rest) = typed.strip_prefix("falls through ") {
        (false, rest)
    } else {
        return Err(form());
    };
    let (level, at) = rest.split_once(" at ").ok_or_else(form)?;
    Ok(Check::Crosses {
        rising,
        level: quantity(level, unit)?,
        at_ns: ns(at)?,
    })
}

impl Check {
    /// The assertion as the builder reads it.
    fn said(&self, unit: &str) -> String {
        match *self {
            Check::At { at_ns, expected } => format!("at {} is {expected} {unit}", time(at_ns)),
            Check::Within {
                from_ns,
                to_ns,
                min,
                max,
            } => format!(
                "within {} to {} between {min} {unit} and {max} {unit}",
                time(from_ns),
                time(to_ns)
            ),
            Check::Crosses {
                rising,
                level,
                at_ns,
            } => format!(
                "{} through {level} {unit} at {}",
                if rising { "rises" } else { "falls" },
                time(at_ns)
            ),
        }
    }
}

impl Instruments {
    /// Fresh instruments on `sheet` at `reference`, with the default clock and tolerances and
    /// nothing attached yet.
    pub fn new(id: &str, sheet: &Sheet, reference: Terminal, temperature: &str) -> Instruments {
        Instruments {
            schema: SCHEMA.to_owned(),
            id: id.to_owned(),
            sheet: sheet.path.clone(),
            reference,
            temperature: temperature.trim().to_owned(),
            sources: Vec::new(),
            probes: Vec::new(),
            stimuli: Vec::new(),
            sweep: None,
            assertions: Vec::new(),
            clock: ClockSpec {
                period_ns: 10_000,
                stop_ns: 5_000_000,
                origin_ns: 0,
                tick_ns: 1,
            },
            tolerances: ToleranceSpec {
                absolute: 1e-3,
                relative: 0.,
                time_ns: 20_000,
            },
            scope: None,
            spectrum: None,
        }
    }

    /// The recipe's bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec_pretty(self)
            .map_err(|e| format!("the instruments could not be written: {e}"))
    }

    /// A recipe read back. Another schema is refused, never guessed at.
    pub fn read(bytes: &[u8]) -> Result<Instruments, String> {
        let read: Instruments = serde_json::from_slice(bytes)
            .map_err(|e| format!("the instruments could not be read: {e}"))?;
        if read.schema != SCHEMA {
            return Err(format!("the instruments are {}, not {SCHEMA}", read.schema));
        }
        Ok(read)
    }

    fn probe(&self, name: &str) -> Result<&ProbeSpec, String> {
        let name = name.trim();
        self.probes
            .iter()
            .find(|p| p.name == name)
            .ok_or_else(|| format!("there is no probe named {name}"))
    }

    /// The assertion of index `i` as the builder reads it: its probe and its check.
    pub(super) fn assertion(&self, i: usize) -> Option<String> {
        let a = self.assertions.get(i)?;
        Some(format!(
            "{} {}",
            a.probe,
            a.check.said(self.unit_of(&a.probe).unwrap_or(""))
        ))
    }

    fn unit_of(&self, probe: &str) -> Result<&'static str, String> {
        Ok(match self.probe(probe)?.on {
            Observe::Voltage { .. } => "V",
            Observe::Current { .. } => "A",
        })
    }

    fn named(&self, name: &str) -> bool {
        self.probes.iter().any(|p| p.name == name) || self.sources.iter().any(|s| s.name == name)
    }

    /// A voltage source of the experiment's own on `terminal`, against the reference.
    pub fn add_source(
        &mut self,
        sheet: &Sheet,
        name: &str,
        terminal: &str,
        volts: &str,
    ) -> Result<String, String> {
        let name = plain_name(name, "a source's name")?;
        if !sheet.hierarchy.by_reference(&name).is_empty() {
            return Err(format!(
                "{name} is a part on the sheet; name the source apart from the parts"
            ));
        }
        if self.named(&name) {
            return Err(format!("{name} is already a probe or a source here"));
        }
        let plus = sheet.resolve(terminal)?;
        let volts = quantity(volts, "V")?;
        let said = format!(
            "source {name}: {volts} V at {} against the reference",
            sheet.display(&plus)
        );
        self.sources.push(Supply { name, plus, volts });
        Ok(said)
    }

    /// A voltage probe at `plus` against `minus` (the reference when empty), ideal or with a
    /// typed input resistance.
    pub fn add_voltage_probe(
        &mut self,
        sheet: &Sheet,
        name: &str,
        plus: &str,
        minus: &str,
        input: &str,
    ) -> Result<String, String> {
        let name = plain_name(name, "a probe's name")?;
        if self.named(&name) {
            return Err(format!("{name} is already a probe or a source here"));
        }
        let plus = sheet.resolve(plus)?;
        let minus = if minus.trim().is_empty() {
            None
        } else {
            Some(sheet.resolve(minus)?)
        };
        let input_ohms = if input.trim().is_empty() {
            None
        } else {
            let ohms = quantity(input, "Ω")?;
            if !(ohms.is_finite() && ohms > 0.) {
                return Err(format!("{} is not a meter's input resistance", input.trim()));
            }
            Some(ohms)
        };
        let said = format!(
            "probe {name}: volts at {} against {}, {}",
            sheet.display(&plus),
            minus
                .as_ref()
                .map_or_else(|| "the reference".to_owned(), |t| sheet.display(t)),
            input_ohms.map_or_else(
                || "an ideal observer".to_owned(),
                |ohms| format!("a meter of {ohms} Ω input resistance")
            )
        );
        self.probes.push(ProbeSpec {
            name,
            on: Observe::Voltage {
                plus,
                minus,
                input_ohms,
            },
        });
        Ok(said)
    }

    /// A current probe through a two-terminal part or a source of these instruments.
    pub fn add_current_probe(&mut self, name: &str, target: &str) -> Result<String, String> {
        let name = plain_name(name, "a probe's name")?;
        if self.named(&name) {
            return Err(format!("{name} is already a probe or a source here"));
        }
        let target = target.trim();
        if target.is_empty() {
            return Err(
                "type the part, such as R1, or the source the current flows through".to_owned(),
            );
        }
        let said = format!("probe {name}: amperes through {target}, from its first terminal");
        self.probes.push(ProbeSpec {
            name,
            on: Observe::Current {
                target: target.to_owned(),
            },
        });
        Ok(said)
    }

    /// Remove a probe or a source, unless something still reads it.
    pub fn remove(&mut self, name: &str) -> Result<String, String> {
        let name = name.trim();
        let mut users = Vec::new();
        if let Some(scope) = &self.scope
            && (scope.source == name || scope.channels.iter().any(|c| c == name))
        {
            users.push("the scope".to_owned());
        }
        if self.assertions.iter().any(|a| a.probe == name) {
            users.push("an assertion".to_owned());
        }
        if self.stimuli.iter().any(|s| s.target == name) {
            users.push("a stimulus".to_owned());
        }
        if self.sweep.as_ref().is_some_and(|s| s.target == name) {
            users.push("the sweep".to_owned());
        }
        for p in &self.probes {
            if matches!(&p.on, Observe::Current { target } if target == name) {
                users.push(format!("probe {}", p.name));
            }
        }
        if let Some(i) = self.probes.iter().position(|p| p.name == name) {
            if !users.is_empty() {
                return Err(format!("{name} is read by {}; clear that first", users.join(", ")));
            }
            self.probes.remove(i);
            return Ok(format!("probe {name} removed"));
        }
        if let Some(i) = self.sources.iter().position(|s| s.name == name) {
            if !users.is_empty() {
                return Err(format!("{name} is used by {}; clear that first", users.join(", ")));
            }
            self.sources.remove(i);
            return Ok(format!("source {name} removed"));
        }
        Err(format!("there is no probe or source named {name}"))
    }

    /// A stimulus on a part or a source: one value for the whole trial (no time), one change at
    /// a time, or several values stepped through at a period from a time.
    pub fn add_stimulus(
        &mut self,
        target: &str,
        parameter: &str,
        values: &str,
        at: &str,
        every: &str,
    ) -> Result<String, String> {
        let target = target.trim();
        if target.is_empty() {
            return Err("type the part or the source the stimulus acts on".to_owned());
        }
        let parameter = parameter_of(parameter)?;
        let values = list(values, parameter.unit())?;
        if let Some(v) = values.iter().find(|v| !parameter.admissible(**v)) {
            return Err(format!(
                "{v} {} is outside the {} a part can take",
                parameter.unit(),
                parameter.word()
            ));
        }
        let (at_ns, every_ns) = (maybe_ns(at)?, maybe_ns(every)?);
        if at_ns.is_some() && parameter.initial() {
            return Err(format!(
                "{} is an initial condition: it is set for the whole trial, not at a time",
                parameter.word()
            ));
        }
        let when = match (at_ns, every_ns, values.len()) {
            (None, Some(_), _) => {
                return Err("a repeating stimulus starts at a time: type Stimulus at".to_owned());
            }
            (None, None, 1) => "for the whole trial".to_owned(),
            (None, None, _) => {
                return Err(
                    "one value holds for the whole trial; give a time and a period to step \
                     through several"
                        .to_owned(),
                );
            }
            (Some(at), None, 1) => format!("from {}", time(at)),
            (Some(_), None, _) => {
                return Err("several values are stepped through at a period: type Stimulus every"
                    .to_owned());
            }
            (Some(_), Some(0), _) => return Err("a period of 0 s repeats nothing".to_owned()),
            (Some(at), Some(every), _) => {
                format!("stepped every {} from {}", time(every), time(at))
            }
        };
        let said = format!(
            "stimulus: {target} {} {} {when}",
            parameter.word(),
            values
                .iter()
                .map(|v| format!("{v} {}", parameter.unit()))
                .collect::<Vec<_>>()
                .join(", ")
        );
        self.stimuli.push(Stimulus {
            target: target.to_owned(),
            parameter: parameter.word().to_owned(),
            values,
            at_ns,
            every_ns,
        });
        Ok(said)
    }

    /// The simulation clock.
    pub fn set_clock(
        &mut self,
        period: &str,
        stop: &str,
        origin: &str,
        tick: &str,
    ) -> Result<String, String> {
        let clock = ClockSpec {
            period_ns: ns(period)?,
            stop_ns: ns(stop)?,
            origin_ns: maybe_ns(origin)?.unwrap_or(0),
            tick_ns: maybe_ns(tick)?.unwrap_or(1),
        };
        if clock.period_ns == 0 || clock.stop_ns == 0 || clock.tick_ns == 0 {
            return Err("the sample period, the stop time and the tick are longer than 0 s".into());
        }
        if !clock.period_ns.is_multiple_of(clock.tick_ns)
            || !clock.stop_ns.is_multiple_of(clock.tick_ns)
        {
            return Err(format!(
                "the sample period and the stop time land on the {} tick",
                time(clock.tick_ns)
            ));
        }
        self.clock = clock;
        Ok(format!("clock: {}", clock_line(&clock)))
    }

    /// The tolerances: in the observation's unit (V or A), relative as a percentage, and for a
    /// crossing's time.
    pub fn set_tolerances(
        &mut self,
        value: &str,
        relative: &str,
        crossing: &str,
    ) -> Result<String, String> {
        let typed = lince_ailuros_project::bench::parse_quantity(value).map_err(|e| e.to_string())?;
        if typed.unit != "V" && typed.unit != "A" {
            return Err(format!("{}: a value tolerance is in V or A", value.trim()));
        }
        let percent = relative
            .trim()
            .strip_suffix('%')
            .ok_or_else(|| format!("{}: type the relative tolerance with %", relative.trim()))?;
        let fraction: f64 = percent
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("{} is not a percentage", relative.trim()))?
            / 100.;
        let tolerances = ToleranceSpec {
            absolute: typed.value,
            relative: fraction,
            time_ns: ns(crossing)?,
        };
        let usable = |v: f64| v.is_finite() && v >= 0.;
        if !usable(tolerances.absolute) || !usable(tolerances.relative) {
            return Err("a tolerance is a finite number, not negative".to_owned());
        }
        self.tolerances = tolerances;
        Ok(format!("tolerances: {}", tolerance_line(&tolerances)))
    }

    /// The scope: channels by probe name (comma separated), the probe the trigger watches (the
    /// first channel when empty), the trigger, the sample period, samples before and after the
    /// trigger and the window it waits armed.
    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per input of the Set scope row, each parsed here"
    )]
    pub fn set_scope(
        &mut self,
        channels: &str,
        source: &str,
        trigger: &str,
        period: &str,
        before: &str,
        after: &str,
        window: &str,
    ) -> Result<String, String> {
        let channels: Vec<String> = channels
            .split(',')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_owned)
            .collect();
        let first = channels
            .first()
            .ok_or("type the probes the scope records, such as sense")?;
        for c in &channels {
            self.probe(c)?;
        }
        let source = if source.trim().is_empty() {
            first.clone()
        } else {
            source.trim().to_owned()
        };
        let trigger = trigger_of(trigger, self.unit_of(&source)?)?;
        let scope = ScopeSpec {
            channels,
            source,
            trigger,
            period_ns: ns(period)?,
            before: count(before, "samples before the trigger")?,
            after: count(after, "samples after the trigger")?,
            window_ns: ns(window)?,
        };
        if scope.period_ns == 0 || scope.window_ns == 0 {
            return Err("the scope's period and window are longer than 0 s".to_owned());
        }
        let said = format!("scope: {}", scope_line(&scope));
        if let Some(s) = &self.spectrum
            && !scope.channels.contains(&s.channel)
        {
            self.spectrum = None;
        }
        self.scope = Some(scope);
        Ok(said)
    }

    /// The spectrum of one scope channel, through a rectangular or periodic Hann window.
    pub fn set_spectrum(&mut self, channel: &str, window: &str) -> Result<String, String> {
        let scope = self
            .scope
            .as_ref()
            .ok_or("set the scope first: the spectrum reads its record")?;
        let channel = channel.trim();
        if !scope.channels.iter().any(|c| c == channel) {
            return Err(format!("{channel} is not a channel of the scope"));
        }
        let hann = match window.trim().to_ascii_lowercase().as_str() {
            "hann" => true,
            "rectangular" => false,
            other => return Err(format!("{other:?} is not a window: type hann or rectangular")),
        };
        let spectrum = SpectrumSpec {
            channel: channel.to_owned(),
            hann,
        };
        let said = format!("spectrum: {}", spectrum_line(&spectrum));
        self.spectrum = Some(spectrum);
        Ok(said)
    }

    /// A sweep of a part's or a source's parameter over typed values, separated by commas.
    pub fn set_sweep(
        &mut self,
        target: &str,
        parameter: &str,
        values: &str,
    ) -> Result<String, String> {
        let target = target.trim();
        if target.is_empty() {
            return Err("type the part or the source the sweep varies".to_owned());
        }
        let parameter = parameter_of(parameter)?;
        let values = list(values, parameter.unit())?;
        if let Some(v) = values.iter().find(|v| !parameter.admissible(**v)) {
            return Err(format!(
                "{v} {} is outside the {} a part can take",
                parameter.unit(),
                parameter.word()
            ));
        }
        let sweep = SweepSpec {
            target: target.to_owned(),
            parameter: parameter.word().to_owned(),
            values,
        };
        let said = format!("sweep: {}", sweep_line(&sweep));
        self.sweep = Some(sweep);
        Ok(said)
    }

    /// An assertion on a probe, typed in the probe's unit.
    pub fn add_assertion(&mut self, probe: &str, text: &str) -> Result<String, String> {
        let probe = probe.trim().to_owned();
        let unit = self.unit_of(&probe)?;
        let check = check_of(text, unit)?;
        let said = format!("assertion: {probe} {}", check.said(unit));
        self.assertions.push(Expect { probe, check });
        Ok(said)
    }

    /// The recipe in lines, as the builder reads it.
    pub fn lines(&self, sheet: &Sheet) -> Vec<String> {
        let mut out = vec![format!(
            "{} · reference {} · {}",
            self.id,
            shown(sheet, &self.reference),
            self.temperature
        )];
        for s in &self.sources {
            out.push(format!(
                "source {}: {} V at {}",
                s.name,
                s.volts,
                shown(sheet, &s.plus)
            ));
        }
        for p in &self.probes {
            out.push(match &p.on {
                Observe::Voltage {
                    plus,
                    minus,
                    input_ohms,
                } => format!(
                    "probe {}: volts at {} against {}, {}",
                    p.name,
                    shown(sheet, plus),
                    minus
                        .as_ref()
                        .map_or_else(|| "the reference".to_owned(), |t| shown(sheet, t)),
                    input_ohms.map_or_else(
                        || "ideal".to_owned(),
                        |ohms| format!("{ohms} Ω meter")
                    )
                ),
                Observe::Current { target } => {
                    format!("probe {}: amperes through {target}", p.name)
                }
            });
        }
        out.extend(self.stimuli.iter().map(stimulus_line));
        if let Some(sweep) = &self.sweep {
            out.push(format!("sweep {}", sweep_line(sweep)));
        }
        for a in &self.assertions {
            let unit = self.unit_of(&a.probe).unwrap_or("");
            out.push(format!("assert {} {}", a.probe, a.check.said(unit)));
        }
        out.push(format!("clock {}", clock_line(&self.clock)));
        out.push(format!("tolerances {}", tolerance_line(&self.tolerances)));
        if let Some(scope) = &self.scope {
            out.push(format!("scope {}", scope_line(scope)));
        }
        if let Some(spectrum) = &self.spectrum {
            out.push(format!("spectrum {}", spectrum_line(spectrum)));
        }
        out
    }

    /// The instruments on the design as it stands: compiled at the reference and temperature
    /// with the sources added, the solve group as a revision, and the probes, stimuli, sweep,
    /// assertions, tolerances, clock and model choices as a `lince-network-instruments`
    /// experiment on it.
    pub fn build(&self, sheet: &Sheet) -> Result<Built, String> {
        match self.assemble(sheet)? {
            Ok(built) => Ok(built),
            Err(compiled) => Err(format!("nothing is solved: {}", compiled.unsolved.join("; "))),
        }
    }

    /// [`Instruments::build`], or the compiled design when it solves nothing: its `unsolved`
    /// says why, a part with no model on the solved circuit among them.
    pub fn assemble(&self, sheet: &Sheet) -> Result<Result<Built, Box<Compiled>>, String> {
        if sheet.path != self.sheet {
            return Err(format!(
                "these instruments read {} but the project's sheet is now {}",
                self.sheet, sheet.path
            ));
        }
        if !sheet.has(&self.reference) {
            return Err("the reference terminal is no longer on the sheet".to_owned());
        }
        if self.probes.is_empty() {
            return Err("add a probe first: the instruments observe at least one".to_owned());
        }
        let conditions = temperature(&self.temperature)?;
        let mut added: Vec<(String, ElementId)> = Vec::new();
        let compiled = compile_with(sheet, &self.reference, conditions, |c| {
            for s in &self.sources {
                let node = c.node(&s.plus).ok_or_else(|| {
                    format!("source {}'s terminal is not on {} any more", s.name, sheet.path)
                })?;
                if node == 0 {
                    return Err(format!(
                        "{} is on the reference net, so source {} would be shorted by it",
                        sheet.display(&s.plus),
                        s.name
                    ));
                }
                if !s.volts.is_finite() {
                    return Err(format!("source {} needs a finite voltage", s.name));
                }
                added.push((s.name.clone(), c.push(node, 0, Model::Voltage { volts: s.volts })));
            }
            Ok(())
        })?;
        if !compiled.unsolved.is_empty() {
            return Ok(Err(Box::new(compiled)));
        }
        let group = match compiled.groups.as_slice() {
            [one] => one,
            [] => return Err("no solve group reaches the reference".to_owned()),
            many => {
                return Err(format!(
                    "the design compiles into {} solve groups; one run of these instruments reads \
                     one",
                    many.len()
                ));
            }
        };
        let in_group: BTreeSet<ElementId> = group.elements().iter().map(|e| e.id).collect();
        let elements: Vec<Element> = compiled
            .checked
            .elements
            .iter()
            .copied()
            .filter(|e| in_group.contains(&e.id))
            .collect();
        let revision = Revision {
            name: format!("{} · {}", self.id, sheet.path),
            revision: u64::from_str_radix(&sheet.digest[..15], 16).unwrap_or(0),
            reference: 0,
            elements,
        };

        // A part or a source by its name: one two-terminal element of the solved circuit.
        let target =
            |name: &str| -> Result<ElementId, String> {
                target_in(&compiled, &added, &revision, &sheet.path, name)
            };
        let node = |t: &Terminal| -> Result<Node, String> {
            let n = compiled
                .checked
                .node(t)
                .ok_or_else(|| format!("{} is not in the compiled design", shown(sheet, t)))?;
            if n != 0 && !group.has_node(n) {
                return Err(format!(
                    "{} is in no solve group: no modelled part joins it to the reference",
                    sheet.display(t)
                ));
            }
            Ok(n)
        };
        let index = |name: &str| -> Result<usize, String> {
            self.probes
                .iter()
                .position(|p| p.name == name)
                .ok_or_else(|| format!("there is no probe named {name}"))
        };

        // Each meter's input resistance is an element no part uses.
        let mut free = compiled
            .checked
            .elements
            .iter()
            .map(|e| e.id)
            .max()
            .map_or(0, |m| m + 1);
        let mut probes = Vec::with_capacity(self.probes.len());
        for p in &self.probes {
            probes.push(match &p.on {
                Observe::Voltage {
                    plus,
                    minus,
                    input_ohms,
                } => {
                    let a = node(plus)?;
                    let b = match minus {
                        Some(t) => node(t)?,
                        None => 0,
                    };
                    if a == b {
                        return Err(format!(
                            "probe {}: both tips are on one net, so it reads nothing",
                            p.name
                        ));
                    }
                    match input_ohms {
                        None => Probe::ideal(&p.name, a, b),
                        Some(ohms) => {
                            let id = free;
                            free += 1;
                            Probe::meter(&p.name, a, b, *ohms, id)
                        }
                    }
                }
                Observe::Current { target: t } => Probe::current(&p.name, target(t)?),
            });
        }

        let mut experiment = Experiment::new(
            &format!("{} on {}", self.id, sheet.path),
            &revision,
            self.clock.period_ns,
            self.clock.stop_ns,
        );
        experiment.probes = probes;
        experiment.clock = Clock {
            origin_ns: self.clock.origin_ns,
            resolution_ns: self.clock.tick_ns,
        };
        experiment.tolerances = Tolerances {
            absolute: self.tolerances.absolute,
            relative: self.tolerances.relative,
            time_ns: self.tolerances.time_ns,
        };
        for s in &self.stimuli {
            let element = target(&s.target)?;
            let parameter = parameter_of(&s.parameter)?;
            let first = *s
                .values
                .first()
                .ok_or_else(|| format!("the stimulus on {} has no value", s.target))?;
            match (s.at_ns, s.every_ns) {
                (None, _) => experiment.overrides.push(Override {
                    element,
                    parameter,
                    value: first,
                }),
                (Some(at), None) => experiment.timeline.push(Change {
                    time_ns: at,
                    element,
                    parameter,
                    value: first,
                }),
                (Some(at), Some(every)) => {
                    let mut at = Some(at);
                    let mut k = 0;
                    while let Some(time_ns) = at.filter(|t| *t <= self.clock.stop_ns) {
                        if experiment.timeline.len() >= MAX_CHANGES {
                            return Err(format!(
                                "the stimuli make more than {MAX_CHANGES} changes before the stop \
                                 time; lengthen the period or shorten the run"
                            ));
                        }
                        experiment.timeline.push(Change {
                            time_ns,
                            element,
                            parameter,
                            value: s.values[k % s.values.len()],
                        });
                        k += 1;
                        at = time_ns.checked_add(every);
                    }
                }
            }
        }
        if let Some(sweep) = &self.sweep {
            experiment.sweep = Some(Sweep {
                element: target(&sweep.target)?,
                parameter: parameter_of(&sweep.parameter)?,
                values: sweep.values.clone(),
            });
        }
        for a in &self.assertions {
            let probe = index(&a.probe)?;
            experiment.assertions.push(match a.check {
                Check::At { at_ns, expected } => Assertion::At {
                    probe,
                    time_ns: at_ns,
                    expected,
                },
                Check::Within {
                    from_ns,
                    to_ns,
                    min,
                    max,
                } => Assertion::Within {
                    probe,
                    from_ns,
                    to_ns,
                    min,
                    max,
                },
                Check::Crosses {
                    rising,
                    level,
                    at_ns,
                } => Assertion::Crosses {
                    probe,
                    edge: if rising { Edge::Rising } else { Edge::Falling },
                    level,
                    expected_ns: at_ns,
                },
            });
        }
        // Which model each part was run with: as supplied for a characterized part, as stated
        // on the sheet at its digest otherwise, and the experiment's own sources as such.
        let at = format!("{} {}", sheet.path, &sheet.digest[..12]);
        experiment.model_choices = revision
            .elements
            .iter()
            .filter_map(|e| {
                if let Some((name, _)) = added.iter().find(|(_, id)| *id == e.id) {
                    return Some((
                        name.clone(),
                        format!("ideal voltage source of these instruments, {:?}", e.model),
                    ));
                }
                let part = compiled.checked.map.part_of(e.id)?;
                let supplied = compiled
                    .checked
                    .devices
                    .iter()
                    .find(|d| d.elements.contains(&e.id))
                    .map(|d| d.supplied.clone());
                Some((
                    part.reference.clone(),
                    match supplied {
                        Some(model) => format!("{model} as supplied on {at}"),
                        None => format!("{:?} as stated on {at}", e.model),
                    },
                ))
            })
            .collect();

        let scope = match &self.scope {
            None => None,
            Some(s) => Some(Setup {
                channels: s
                    .channels
                    .iter()
                    .map(|c| index(c.as_str()))
                    .collect::<Result<_, _>>()?,
                source: index(&s.source)?,
                trigger: match s.trigger {
                    TriggerSpec::Rising(level) => Trigger::Edge {
                        edge: Edge::Rising,
                        level,
                    },
                    TriggerSpec::Falling(level) => Trigger::Edge {
                        edge: Edge::Falling,
                        level,
                    },
                    TriggerSpec::Above(level) => Trigger::Level { above: true, level },
                    TriggerSpec::Below(level) => Trigger::Level {
                        above: false,
                        level,
                    },
                },
                period_ns: s.period_ns,
                pre: s.before,
                post: s.after,
                window_ns: s.window_ns,
            }),
        };
        let spectrum = match &self.spectrum {
            None => None,
            Some(s) => Some((
                index(&s.channel)?,
                if s.hann {
                    Window::PeriodicHann
                } else {
                    Window::Rectangular
                },
            )),
        };
        let sheet = sheet.path.clone();
        Ok(Ok(Built {
            compiled,
            revision,
            experiment,
            scope,
            spectrum,
            sheet,
            sources: added,
        }))
    }

    /// Build and run: every candidate of the sweep with its assertions, the same with every meter
    /// made ideal, the scope with and without the meters, and the spectrum of its record. The
    /// experiment keeps the digest of what it recorded.
    pub fn run(&self, sheet: &Sheet) -> Result<Ran, String> {
        let mut built = self.build(sheet)?;
        built
            .experiment
            .check(&built.revision)
            .map_err(|e| format!("the experiment was refused: {e}"))?;
        let results = built
            .experiment
            .run(&built.revision)
            .map_err(|e| format!("the experiment was refused: {e}"))?;
        let metered = built
            .experiment
            .probes
            .iter()
            .any(|p| p.loading != Loading::Ideal);
        let ideal_probes: Vec<Probe> = built
            .experiment
            .probes
            .iter()
            .map(|p| Probe {
                loading: Loading::Ideal,
                ..p.clone()
            })
            .collect();
        let ideal = if metered {
            let twin = Experiment {
                probes: ideal_probes.clone(),
                recorded: None,
                ..built.experiment.clone()
            };
            Some(
                twin.run(&built.revision)
                    .map_err(|e| format!("the ideal comparison was refused: {e}"))?,
            )
        } else {
            None
        };
        let mut runs = run_records(self, &built.experiment.probes, &results);
        if let Some(setup) = &built.scope {
            for (index, run) in runs.iter_mut().enumerate() {
                let capture = |probes: &[Probe]| {
                    let circuit = built
                        .experiment
                        .replay_candidate(&built.revision, &results, index)
                        .map_err(|e| format!("the scope's circuit was refused: {e}"))?;
                    scope(circuit, &built.experiment, probes, setup, None)
                };
                let probes = &built.experiment.probes;
                let declared = capture(probes)?;
                let mut summary = scope_record(&declared, probes);
                if let Some((channel, window)) = built.spectrum {
                    run.spectrum = Some(
                        spectrum::analyse(&declared, channel, window, || false)
                            .map(|found| spectrum_record(&found, probes, channel, window))
                            .map_err(str::to_owned),
                    );
                }
                drop(declared);
                if metered {
                    summary.ideal_trigger_ns = capture(&ideal_probes)?.trigger_ns();
                }
                run.scope = Some(summary);
            }
        }
        built.experiment.record(&results);
        Ok(Ran {
            built,
            results,
            ideal,
            runs,
        })
    }
}

fn stimulus_line(s: &Stimulus) -> String {
    let unit = parameter_of(&s.parameter).map_or("", Parameter::unit);
    let values: Vec<String> = s.values.iter().map(|v| format!("{v} {unit}")).collect();
    let when = match (s.at_ns, s.every_ns) {
        (None, _) => "for the whole trial".to_owned(),
        (Some(at), None) => format!("from {}", time(at)),
        (Some(at), Some(every)) => format!("stepped every {} from {}", time(every), time(at)),
    };
    format!(
        "stimulus {} {} {} {when}",
        s.target,
        s.parameter,
        values.join(", ")
    )
}

fn sweep_line(s: &SweepSpec) -> String {
    let unit = parameter_of(&s.parameter).map_or("", Parameter::unit);
    let values: Vec<String> = s.values.iter().map(|v| format!("{v} {unit}")).collect();
    format!("{} {} over {}", s.target, s.parameter, values.join(", "))
}

fn clock_line(c: &ClockSpec) -> String {
    format!(
        "a sample every {} to {}, zero at {} on the shared clock, tick {}",
        time(c.period_ns),
        time(c.stop_ns),
        time(c.origin_ns),
        time(c.tick_ns)
    )
}

fn tolerance_line(t: &ToleranceSpec) -> String {
    format!(
        "{} in the observation's unit plus {} % of the expected value, {} for a crossing",
        t.absolute,
        t.relative * 100.,
        time(t.time_ns)
    )
}

fn scope_line(s: &ScopeSpec) -> String {
    let trigger = match s.trigger {
        TriggerSpec::Rising(l) => format!("rising through {l}"),
        TriggerSpec::Falling(l) => format!("falling through {l}"),
        TriggerSpec::Above(l) => format!("at or above {l}"),
        TriggerSpec::Below(l) => format!("at or below {l}"),
    };
    format!(
        "{} triggered on {} {trigger}, a sample every {}, {} before and {} after, waiting {}",
        s.channels.join(", "),
        s.source,
        time(s.period_ns),
        s.before,
        s.after,
        time(s.window_ns)
    )
}

fn spectrum_line(s: &SpectrumSpec) -> String {
    format!(
        "{} through a {} window",
        s.channel,
        if s.hann { "periodic Hann" } else { "rectangular" }
    )
}

/// The scope's record: a `Bench` on the same swept candidate as the assertions, `probes`
/// attached in order (a meter's input resistance entering the circuit), armed with `setup` and
/// advanced to the stop time with the experiment's timeline applied, each change on the next
/// microstep after a sample due at its time, as the experiment's own runs apply it.
///
/// With `cancel`, the bench advances one sample period at a time and stops where `cancel` first
/// says so, its capture as far as it got; without, it advances from change to change.
pub(super) fn scope(
    circuit: CandidateCircuit,
    experiment: &Experiment,
    probes: &[Probe],
    setup: &Setup,
    cancel: Option<&dyn Fn(u64) -> bool>,
) -> Result<Capture, String> {
    let CandidateCircuit {
        group,
        timeline: mut changes,
    } = circuit;
    let mut bench = Bench::new(&experiment.name, group);
    for p in probes {
        bench
            .attach(p.clone())
            .map_err(|f| format!("probe {} could not be attached: {f}", p.name))?;
    }
    bench
        .arm(setup.clone())
        .map_err(|f| format!("the scope could not be armed: {f}"))?;
    changes.retain(|c| c.0 <= experiment.stop_ns);
    let mut next = 0;
    let mut at = bench.now();
    while bench.fault().is_none() {
        let goal = changes.get(next).map_or(experiment.stop_ns, |c| c.0);
        let reach = match cancel {
            None => goal,
            Some(cancelled) => {
                if cancelled(at) {
                    break;
                }
                at.saturating_add(experiment.period_ns.max(1)).min(goal)
            }
        };
        bench.advance_to(reach);
        at = reach.max(at);
        if bench.fault().is_some() || at < goal {
            continue;
        }
        let Some(&(at_ns, element, model)) = changes.get(next) else {
            break;
        };
        bench
            .edit(element, model)
            .map_err(|f| format!("a stimulus was refused at {}: {f}", time(at_ns)))?;
        next += 1;
    }
    bench
        .capture()
        .cloned()
        .ok_or_else(|| "the scope recorded nothing".to_owned())
}

/// One assertion's verdict on one run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerdictRecord {
    pub assertion: String,
    /// `pass`, `fail`, `missing`, `incomplete` or `unsupported`.
    pub word: String,
    /// The value observed, or the crossing's time in ns.
    pub observed: Option<f64>,
}

/// A probe's reading at a time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reading {
    pub probe: String,
    pub at_ns: u64,
    pub value: f64,
    pub unit: String,
}

/// One candidate's run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRecord {
    /// The swept value; `None` without a sweep.
    pub candidate: Option<f64>,
    /// It reached the stop time and met every assertion.
    pub passed: bool,
    /// Why it stopped early.
    pub stop: Option<String>,
    pub verdicts: Vec<VerdictRecord>,
    /// Every probe at the last sample.
    pub end: Vec<Reading>,
    pub scope: Option<ScopeRecord>,
    pub spectrum: Option<Result<SpectrumRecord, String>>,
}

/// What one meter changes: its reading and the ideal one where they differ most.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoadingRecord {
    pub probe: String,
    pub ohms: f64,
    pub candidate: Option<f64>,
    pub at_ns: u64,
    pub ideal: f64,
    pub loaded: f64,
    pub unit: String,
    /// The scope's trigger with every meter ideal, and as declared.
    pub ideal_trigger_ns: Option<u64>,
    pub loaded_trigger_ns: Option<u64>,
}

/// What one scope channel measured over the whole record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measured {
    pub probe: String,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub peak_to_peak: f64,
    pub rise_ns: Option<u64>,
    pub fall_ns: Option<u64>,
    pub unit: String,
}

/// The scope's record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeRecord {
    /// `done`, `armed`, `triggered`, `timed out` or why the solver stopped.
    pub phase: String,
    pub trigger_ns: Option<u64>,
    /// Trigger on this same candidate with all meters made ideal.
    pub ideal_trigger_ns: Option<u64>,
    pub samples: usize,
    pub events: usize,
    pub channels: Vec<Measured>,
}

/// The spectrum of a scope channel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpectrumRecord {
    pub channel: String,
    pub window: String,
    pub rate_hz: f64,
    pub bin_hz: f64,
    /// The one-sided amplitude at 0 Hz.
    pub dc: f64,
    /// The largest bin above 0 Hz: its frequency and amplitude.
    pub peak_hz: f64,
    pub peak: f64,
}

/// A run kept with everything it answers: the design and recipe digests, the circuit revision,
/// the experiment's fingerprint and its results' digest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// Always [`RECORD_SCHEMA`].
    pub schema: String,
    pub id: String,
    pub sheet: String,
    pub sheet_digest: String,
    pub recipe_digest: String,
    pub circuit_revision: u64,
    pub circuit_fingerprint: String,
    pub experiment_fingerprint: String,
    pub digest: String,
    /// Whether the run reproduced the digest the saved experiment recorded on the same revision;
    /// `None` when there was none to compare with.
    pub reproduced: Option<bool>,
    pub clock: String,
    pub tolerances: String,
    pub stimuli: Vec<String>,
    pub models: Vec<String>,
    pub findings: String,
    pub runs: Vec<RunRecord>,
    pub loading: Vec<LoadingRecord>,
}

/// Each candidate's run as kept: its verdicts by assertion, and every probe at its last sample.
pub(super) fn run_records(
    setup: &Instruments,
    probes: &[Probe],
    results: &Results,
) -> Vec<RunRecord> {
    results
        .runs
        .iter()
        .map(|run| RunRecord {
            candidate: run.candidate,
            scope: None,
            spectrum: None,
            passed: run.passed(),
            stop: run.stop.map(|s| format!("{s:?}")),
            verdicts: setup
                .assertions
                .iter()
                .zip(&run.verdicts)
                .map(|(a, v)| VerdictRecord {
                    assertion: format!(
                        "{} {}",
                        a.probe,
                        a.check.said(setup.unit_of(&a.probe).unwrap_or(""))
                    ),
                    word: v.word().to_owned(),
                    observed: match *v {
                        Verdict::Pass(x) | Verdict::Fail(x) => Some(x),
                        _ => None,
                    },
                })
                .collect(),
            end: probes
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    let at_ns = run.end_ns()?;
                    Some(Reading {
                        probe: p.name.clone(),
                        at_ns,
                        value: run.value(i, at_ns)?,
                        unit: p.unit().to_owned(),
                    })
                })
                .collect(),
        })
        .collect()
}

/// A capture as kept: its phase, its trigger, and each channel measured over the whole record.
pub(super) fn scope_record(c: &Capture, probes: &[Probe]) -> ScopeRecord {
    let setup = c.setup();
    let before = i64::try_from(setup.pre as u64 * setup.period_ns).unwrap_or(i64::MAX);
    let after = i64::try_from(setup.post as u64 * setup.period_ns).unwrap_or(i64::MAX);
    ScopeRecord {
        phase: phase_word(c.phase()),
        trigger_ns: c.trigger_ns(),
        ideal_trigger_ns: None,
        samples: c.len(),
        events: c.events().len(),
        channels: setup
            .channels
            .iter()
            .filter_map(|&channel| {
                let m = c.measure(channel, (-before, after))?;
                Some(Measured {
                    probe: probes.get(channel)?.name.clone(),
                    min: m.min,
                    max: m.max,
                    mean: m.mean,
                    peak_to_peak: m.peak_to_peak,
                    rise_ns: m.rise_ns,
                    fall_ns: m.fall_ns,
                    unit: m.unit.to_owned(),
                })
            })
            .collect(),
    }
}

fn spectrum_record(
    found: &Spectrum,
    probes: &[Probe],
    channel: usize,
    window: Window,
) -> SpectrumRecord {
    let n = (found.amplitudes.len().saturating_sub(1) * 2).max(1);
    let bin_hz = found.rate / n as f64;
    let (peak_bin, peak) =
        found
            .amplitudes
            .iter()
            .enumerate()
            .skip(1)
            .fold(
                (0, 0.),
                |(bin, best), (k, &a)| {
                    if a > best { (k, a) } else { (bin, best) }
                },
            );
    SpectrumRecord {
        channel: probes
            .get(channel)
            .map_or_else(String::new, |p| p.name.clone()),
        window: match window {
            Window::Rectangular => "rectangular".to_owned(),
            Window::PeriodicHann => "periodic Hann".to_owned(),
        },
        rate_hz: found.rate,
        bin_hz,
        dc: found.amplitudes.first().copied().unwrap_or(0.),
        peak_hz: peak_bin as f64 * bin_hz,
        peak,
    }
}

pub(super) fn phase_word(phase: Phase) -> String {
    match phase {
        Phase::Armed => "armed, not triggered by the stop time".to_owned(),
        Phase::Triggered => "triggered, incomplete at the stop time".to_owned(),
        Phase::Done => "done".to_owned(),
        Phase::TimedOut => "timed out, no trigger in the window".to_owned(),
        Phase::Failed(e) => format!("the solver stopped: {e:?}"),
    }
}

impl Record {
    fn of(
        setup: &Instruments,
        sheet: &Sheet,
        ran: Ran,
        recipe_digest: String,
        previous: Option<&Experiment>,
        gaps: Vec<String>,
    ) -> Record {
        let experiment = &ran.built.experiment;
        let probes = &experiment.probes;
        let reproduced = previous
            .filter(|p| {
                p.circuit == experiment.circuit && p.fingerprint() == experiment.fingerprint()
            })
            .map(|p| ran.results.reproduces(p));
        let runs = ran.runs;
        let mut loading = Vec::new();
        if let Some(ideal) = &ran.ideal {
            for (i, p) in probes.iter().enumerate() {
                let Loading::Input { ohms, .. } = p.loading else {
                    continue;
                };
                for ((loaded_run, ideal_run), run) in
                    ran.results.runs.iter().zip(&ideal.runs).zip(&runs)
                {
                    let mut worst: Option<(u64, f64, f64)> = None;
                    for s in &loaded_run.samples {
                        let (Some(l), Some(x)) = (
                            loaded_run.value(i, s.time_ns),
                            ideal_run.value(i, s.time_ns),
                        ) else {
                            continue;
                        };
                        if worst.is_none_or(|(_, wx, wl)| (l - x).abs() > (wl - wx).abs()) {
                            worst = Some((s.time_ns, x, l));
                        }
                    }
                    if let Some((at_ns, x, l)) = worst {
                        loading.push(LoadingRecord {
                            probe: p.name.clone(),
                            ohms,
                            candidate: loaded_run.candidate,
                            at_ns,
                            ideal: x,
                            loaded: l,
                            unit: p.unit().to_owned(),
                            ideal_trigger_ns: run.scope.as_ref().and_then(|s| s.ideal_trigger_ns),
                            loaded_trigger_ns: run.scope.as_ref().and_then(|s| s.trigger_ns),
                        });
                    }
                }
            }
        }

        let mut findings = ran.built.compiled.findings_line();
        if !gaps.is_empty() {
            findings = format!("{findings} · model gaps: {}", gaps.join("; "));
        }
        let id = ran.built.revision.id();
        Record {
            schema: RECORD_SCHEMA.to_owned(),
            id: setup.id.clone(),
            sheet: sheet.path.clone(),
            sheet_digest: sheet.digest.clone(),
            recipe_digest,
            circuit_revision: id.revision,
            circuit_fingerprint: format!("{:016x}", id.fingerprint),
            experiment_fingerprint: format!("{:016x}", experiment.fingerprint()),
            digest: format!("{:016x}", ran.results.digest()),
            reproduced,
            clock: clock_line(&setup.clock),
            tolerances: tolerance_line(&setup.tolerances),
            stimuli: setup.stimuli.iter().map(stimulus_line).collect(),
            models: experiment
                .model_choices
                .iter()
                .map(|(part, model)| format!("{part}: {model}"))
                .collect(),
            findings,
            runs,
            loading,
        }
    }

    /// Why this record no longer answers the project, or `None` while it does.
    pub fn stale(&self, session: &Session) -> Option<String> {
        let now = Sheet::of(session).map(|s| s.digest).ok();
        if now.as_deref() != Some(self.sheet_digest.as_str()) {
            return Some("stale: the design changed since it ran".to_owned());
        }
        let recipe = session
            .sources()
            .get(&recipe_path(&self.id))
            .map(|s| s.digest.as_str());
        if recipe != Some(self.recipe_digest.as_str()) {
            return Some("stale: the instruments changed since they ran".to_owned());
        }
        None
    }

    /// The runs in one line: the circuit revision, the digest and each candidate's verdicts.
    pub fn results_line(&self) -> String {
        let mut out = vec![format!(
            "circuit revision {} ({}) · results {}{}",
            self.circuit_revision,
            self.circuit_fingerprint,
            self.digest,
            match self.reproduced {
                Some(true) => " · reproduces the recorded run",
                Some(false) => " · differs from the recorded run",
                None => "",
            }
        )];
        for run in &self.runs {
            let (passed, total) = (
                run.verdicts.iter().filter(|v| v.word == "pass").count(),
                run.verdicts.len(),
            );
            let readings: Vec<String> = run
                .end
                .iter()
                .map(|r| format!("{} {:.6} {}", r.probe, r.value, r.unit))
                .collect();
            let verdicts: Vec<String> = run
                .verdicts
                .iter()
                .map(|v| match v.observed {
                    Some(x) => format!("{}: {} ({x})", v.assertion, v.word),
                    None => format!("{}: {}", v.assertion, v.word),
                })
                .collect();
            out.push(format!(
                "{}{passed} of {total} assertions passed{}{} · at the end {}{}",
                run.candidate
                    .map_or_else(String::new, |c| format!("swept to {c}: ")),
                if run.passed { "" } else { ", not passed" },
                run.stop
                    .as_ref()
                    .map_or_else(String::new, |s| format!(" (stopped: {s})")),
                readings.join(", "),
                if verdicts.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", verdicts.join("; "))
                }
            ));
        }
        out.join(" · ")
    }

    /// Each meter against an ideal observer.
    pub fn loading_line(&self) -> String {
        if self.loading.is_empty() {
            return "every probe is ideal; give a probe an input resistance to compare".to_owned();
        }
        self.loading
            .iter()
            .map(|l| {
                format!(
                    "{}{} with a {} Ω meter: {:.6} {} against {:.6} {} ideal at {} (the meter \
                     changes it by {:.6} {}){}",
                    l.candidate
                        .map_or_else(String::new, |c| format!("swept to {c}: ")),
                    l.probe,
                    l.ohms,
                    l.loaded,
                    l.unit,
                    l.ideal,
                    l.unit,
                    time(l.at_ns),
                    l.loaded - l.ideal,
                    l.unit,
                    match (l.loaded_trigger_ns, l.ideal_trigger_ns) {
                        (Some(m), Some(i)) => format!(
                            "; the scope triggers at {} with it and {} without",
                            time(m),
                            time(i)
                        ),
                        _ => String::new(),
                    }
                )
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    fn readings(&self, describe: fn(&RunRecord) -> String) -> String {
        self.runs
            .iter()
            .map(|run| {
                let text = describe(run);
                match run.candidate {
                    Some(value) => format!("swept to {value}: {text}"),
                    None => text,
                }
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// One scope record per candidate in sweep order.
    pub fn scope_line(&self) -> String {
        if self.runs.iter().all(|run| run.scope.is_none()) {
            return "no scope set".to_owned();
        }
        self.readings(RunRecord::scope_line)
    }

    /// Keep failures alongside the spectra of the other candidates.
    pub fn spectrum_line(&self) -> String {
        if self.runs.iter().all(|run| run.spectrum.is_none()) {
            return "no spectrum set".to_owned();
        }
        self.readings(RunRecord::spectrum_line)
    }
}

impl RunRecord {
    fn scope_line(&self) -> String {
        let Some(s) = &self.scope else {
            return "no scope set".to_owned();
        };
        let channels: Vec<String> = s
            .channels
            .iter()
            .map(|m| {
                format!(
                    "{}: {:.6} to {:.6} {}, mean {:.6}, {:.6} peak to peak{}{}",
                    m.probe,
                    m.min,
                    m.max,
                    m.unit,
                    m.mean,
                    m.peak_to_peak,
                    m.rise_ns
                        .map_or_else(String::new, |r| format!(", 30–70 % rise {}", time(r))),
                    m.fall_ns
                        .map_or_else(String::new, |f| format!(", 70–30 % fall {}", time(f)))
                )
            })
            .collect();
        format!(
            "{} · trigger {} · {} samples, {} events{}",
            s.phase,
            s.trigger_ns.map_or_else(|| "none".to_owned(), time),
            s.samples,
            s.events,
            if channels.is_empty() {
                String::new()
            } else {
                format!(" · {}", channels.join("; "))
            }
        )
    }

    fn spectrum_line(&self) -> String {
        match &self.spectrum {
            None => "no spectrum set".to_owned(),
            Some(Err(why)) => format!("not analysed: {why}"),
            Some(Ok(s)) => format!(
                "{} through a {} window: {} Hz sampling, {} Hz bins, {:.6} at 0 Hz, largest \
                 {:.6} at {} Hz",
                s.channel, s.window, s.rate_hz, s.bin_hz, s.dc, s.peak, s.peak_hz
            ),
        }
    }
}

/// The ids of every instrument recipe the project carries, in path order.
pub fn ids(session: &Session) -> Vec<String> {
    session
        .sources()
        .iter()
        .filter_map(|(path, staged)| {
            let id = path
                .strip_prefix("experiments/")?
                .strip_suffix(".instruments.json")?;
            Instruments::read(&staged.bytes).ok().map(|_| id.to_owned())
        })
        .collect()
}

/// A saved recipe.
pub fn open(session: &Session, id: &str) -> Result<Instruments, String> {
    let path = recipe_path(id);
    let bytes = session
        .bytes_of(&path)
        .ok_or_else(|| format!("{path} is not in this project"))?;
    Instruments::read(bytes)
}

/// Stage the recipe as a project source.
pub fn save(session: &mut Session, setup: &Instruments) -> Result<(), String> {
    session
        .stage_source(&recipe_path(&setup.id), setup.to_bytes()?, Role::Source)
        .map_err(|e| e.to_string())
}

/// New instruments on the project's sheet at the typed reference and temperature, staged.
pub fn new_instruments(
    session: &mut Session,
    reference: &str,
    temperature_typed: &str,
) -> Result<(String, String), String> {
    let sheet = Sheet::of(session)?;
    let reference = sheet.resolve(reference)?;
    temperature(temperature_typed)?;
    let mut id = "instruments".to_owned();
    let mut n = 2;
    while session.bytes_of(&recipe_path(&id)).is_some() {
        id = format!("instruments-{n}");
        n += 1;
    }
    let setup = Instruments::new(&id, &sheet, reference.clone(), temperature_typed);
    save(session, &setup)?;
    let said = format!(
        "instruments {id} on {} at {} · {}",
        sheet.path,
        sheet.display(&reference),
        setup.temperature
    );
    Ok((id, said))
}

/// Run the saved instruments on the design as it stands and keep the experiment as it saved
/// itself and the results, both derived from the recipe and every sheet the design is read from.
pub fn keep(session: &mut Session, id: &str) -> Result<Record, String> {
    let setup = open(session, id)?;
    let sheet = Sheet::of(session)?;
    let ran = setup.run(&sheet)?;
    let recipe = recipe_path(id);
    let recipe_digest = session
        .sources()
        .get(&recipe)
        .map(|s| s.digest.clone())
        .ok_or_else(|| format!("{recipe} is not in this project"))?;
    let previous = session
        .bytes_of(&experiment_path(id))
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .and_then(|text| Experiment::open(text).ok());
    let gaps = model_gaps(session, &sheet);
    let experiment = ran.built.experiment.save().into_bytes();
    let record = Record::of(&setup, &sheet, ran, recipe_digest, previous.as_ref(), gaps);
    let mut inputs = vec![recipe];
    inputs.extend(sheet.members());
    session
        .stage_derived(
            &experiment_path(id),
            experiment,
            inputs.clone(),
            PRODUCER.to_owned(),
        )
        .map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec_pretty(&record)
        .map_err(|e| format!("the results could not be written: {e}"))?;
    session
        .stage_derived(&results_path(id), bytes, inputs, PRODUCER.to_owned())
        .map_err(|e| e.to_string())?;
    Ok(record)
}

/// The kept results, if any.
pub fn record(session: &Session, id: &str) -> Result<Option<Record>, String> {
    let Some(bytes) = session.bytes_of(&results_path(id)) else {
        return Ok(None);
    };
    let read: Record = serde_json::from_slice(bytes)
        .map_err(|e| format!("{} could not be read: {e}", results_path(id)))?;
    if read.schema != RECORD_SCHEMA {
        return Err(format!("the results are {}, not {RECORD_SCHEMA}", read.schema));
    }
    Ok(Some(read))
}

/// Which instruments the view shows: the last the project carries until the builder starts
/// another.
pub(super) struct Held {
    current: RefCell<Option<String>>,
}

impl Held {
    pub(super) fn opened(session: &Session) -> Held {
        Held {
            current: RefCell::new(ids(session).pop()),
        }
    }

    /// The instruments the view shows, if any.
    pub(super) fn current(&self) -> Option<String> {
        self.current.borrow().clone()
    }
}

/// The inputs beside `Compile circuit` the instruments read.
#[derive(Clone, Copy)]
pub(super) struct Fields {
    pub(super) reference: NodeIdx,
    pub(super) temperature: NodeIdx,
}

/// A button that changes the open instruments: read, changed by `change`, staged back, said in
/// the notice.
fn act(
    w: &mut World,
    row: NodeIdx,
    button: &str,
    (shared, held, notice): (&Rc<Shared>, &Rc<Held>, Signal<Arc<str>>),
    change: impl Fn(&mut World, &mut Instruments, &Sheet) -> Result<String, String> + 'static,
) {
    let (shared, held) = (shared.clone(), held.clone());
    look::button(w, row, button, move |w| {
        let said = (|| -> Result<String, String> {
            let id = held
                .current
                .borrow()
                .clone()
                .ok_or("press New instruments first")?;
            let (mut setup, sheet) = {
                let session = shared.session.borrow();
                (open(&session, &id)?, Sheet::of(&session)?)
            };
            let said = change(w, &mut setup, &sheet)?;
            save(&mut shared.session.borrow_mut(), &setup)?;
            Ok(said)
        })();
        finish(w, &shared, notice, said);
    });
}

/// The instrument controls, mounted under **New experiment** over the session.
pub(super) fn controls(
    w: &mut World,
    body: NodeIdx,
    shared: &Rc<Shared>,
    fields: Fields,
    notice: Signal<Arc<str>>,
    held: &Rc<Held>,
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
    let on = (shared, held, notice);

    let row = look::wrap_row(w, body);
    {
        let (shared, held) = (shared.clone(), held.clone());
        look::button(w, row, "New instruments", move |w| {
            let reference = look::field_text(w, fields.reference);
            let temperature_typed = look::field_text(w, fields.temperature);
            let said = new_instruments(
                &mut shared.session.borrow_mut(),
                &reference,
                &temperature_typed,
            )
            .map(|(id, said)| {
                *held.current.borrow_mut() = Some(id);
                said
            });
            finish(w, &shared, notice, said);
        });
    }
    let removed = field(w, row, "Instrument name", "", 90.);
    act(w, row, "Remove instrument", on, move |w, s, _| {
        s.remove(&look::field_text(w, removed))
    });

    let row = look::wrap_row(w, body);
    let source_name = field(w, row, "Instrument source", "VS", 60.);
    let source_terminal = field(w, row, "Instrument source terminal", "", 90.);
    let source_volts = field(w, row, "Instrument source volts", "5 V", 70.);
    act(w, row, "Add instrument source", on, move |w, s, sheet| {
        s.add_source(
            sheet,
            &look::field_text(w, source_name),
            &look::field_text(w, source_terminal),
            &look::field_text(w, source_volts),
        )
    });

    let row = look::wrap_row(w, body);
    let probe_name = field(w, row, "Probe name", "sense", 70.);
    let probe_terminal = field(w, row, "Probe terminal", "", 90.);
    let probe_against = field(w, row, "Probe against", "", 90.);
    let probe_input = field(w, row, "Probe input resistance", "", 90.);
    act(w, row, "Add voltage probe", on, move |w, s, sheet| {
        s.add_voltage_probe(
            sheet,
            &look::field_text(w, probe_name),
            &look::field_text(w, probe_terminal),
            &look::field_text(w, probe_against),
            &look::field_text(w, probe_input),
        )
    });
    let probe_part = field(w, row, "Probe part", "", 70.);
    act(w, row, "Add current probe", on, move |w, s, _| {
        s.add_current_probe(
            &look::field_text(w, probe_name),
            &look::field_text(w, probe_part),
        )
    });

    let row = look::wrap_row(w, body);
    let stimulus_target = field(w, row, "Stimulus target", "", 70.);
    let stimulus_parameter = field(w, row, "Stimulus parameter", "volts", 80.);
    let stimulus_values = field(w, row, "Stimulus values", "", 110.);
    let stimulus_at = field(w, row, "Stimulus at", "", 80.);
    let stimulus_every = field(w, row, "Stimulus every", "", 80.);
    act(w, row, "Add stimulus", on, move |w, s, _| {
        s.add_stimulus(
            &look::field_text(w, stimulus_target),
            &look::field_text(w, stimulus_parameter),
            &look::field_text(w, stimulus_values),
            &look::field_text(w, stimulus_at),
            &look::field_text(w, stimulus_every),
        )
    });
    act(w, row, "Clear stimuli", on, |_, s, _| {
        s.stimuli.clear();
        Ok("stimuli cleared".to_owned())
    });

    let row = look::wrap_row(w, body);
    let period = field(w, row, "Sample period", "10 µs", 70.);
    let stop = field(w, row, "Stop time", "5 ms", 70.);
    let origin = field(w, row, "Clock origin", "0 s", 70.);
    let tick = field(w, row, "Clock tick", "1 ns", 70.);
    act(w, row, "Set clock", on, move |w, s, _| {
        s.set_clock(
            &look::field_text(w, period),
            &look::field_text(w, stop),
            &look::field_text(w, origin),
            &look::field_text(w, tick),
        )
    });
    let value_tolerance = field(w, row, "Value tolerance", "1 mV", 70.);
    let relative_tolerance = field(w, row, "Relative tolerance", "0 %", 60.);
    let time_tolerance = field(w, row, "Time tolerance", "20 µs", 70.);
    act(w, row, "Set tolerances", on, move |w, s, _| {
        s.set_tolerances(
            &look::field_text(w, value_tolerance),
            &look::field_text(w, relative_tolerance),
            &look::field_text(w, time_tolerance),
        )
    });

    let row = look::wrap_row(w, body);
    let channels = field(w, row, "Scope channels", "sense", 90.);
    let trigger_probe = field(w, row, "Trigger probe", "", 70.);
    let trigger = field(w, row, "Trigger condition", "rising 1 V", 90.);
    let scope_period = field(w, row, "Scope period", "10 µs", 70.);
    let before = field(w, row, "Before trigger", "8", 50.);
    let after = field(w, row, "After trigger", "40", 50.);
    let window = field(w, row, "Scope window", "5 ms", 70.);
    act(w, row, "Set scope", on, move |w, s, _| {
        s.set_scope(
            &look::field_text(w, channels),
            &look::field_text(w, trigger_probe),
            &look::field_text(w, trigger),
            &look::field_text(w, scope_period),
            &look::field_text(w, before),
            &look::field_text(w, after),
            &look::field_text(w, window),
        )
    });
    act(w, row, "Clear scope", on, |_, s, _| {
        s.scope = None;
        s.spectrum = None;
        Ok("scope and spectrum cleared".to_owned())
    });

    let row = look::wrap_row(w, body);
    let spectrum_channel = field(w, row, "Spectrum channel", "sense", 70.);
    let spectrum_window = field(w, row, "Spectrum window", "hann", 80.);
    act(w, row, "Set spectrum", on, move |w, s, _| {
        s.set_spectrum(
            &look::field_text(w, spectrum_channel),
            &look::field_text(w, spectrum_window),
        )
    });
    let sweep_target = field(w, row, "Sweep target", "", 70.);
    let sweep_parameter = field(w, row, "Sweep parameter", "ohms", 70.);
    let sweep_values = field(w, row, "Sweep values", "", 110.);
    act(w, row, "Set sweep", on, move |w, s, _| {
        s.set_sweep(
            &look::field_text(w, sweep_target),
            &look::field_text(w, sweep_parameter),
            &look::field_text(w, sweep_values),
        )
    });
    act(w, row, "Clear sweep", on, |_, s, _| {
        s.sweep = None;
        Ok("sweep cleared".to_owned())
    });

    let row = look::wrap_row(w, body);
    let assert_probe = field(w, row, "Assert probe", "sense", 70.);
    let assertion = field(w, row, "Assertion text", "", 200.);
    act(w, row, "Add assertion", on, move |w, s, _| {
        s.add_assertion(
            &look::field_text(w, assert_probe),
            &look::field_text(w, assertion),
        )
    });
    act(w, row, "Clear assertions", on, |_, s, _| {
        s.assertions.clear();
        Ok("assertions cleared".to_owned())
    });
    {
        let (shared, held) = (shared.clone(), held.clone());
        look::button(w, row, "Run instruments", move |w| {
            let said = (|| -> Result<String, String> {
                let id = held
                    .current
                    .borrow()
                    .clone()
                    .ok_or("press New instruments first")?;
                let kept = keep(&mut shared.session.borrow_mut(), &id)?;
                Ok(format!("ran {id} · {}", kept.results_line()))
            })();
            finish(w, &shared, notice, said);
        });
    }
}

/// The instruments' values: the recipe, and the kept results said stale once the design or the
/// recipe moved.
pub(super) fn values(w: &mut World, body: NodeIdx, shared: &Rc<Shared>, held: &Rc<Held>) {
    {
        let (shared, held) = (shared.clone(), held.clone());
        crate::driver::ailuros_project::value(w, body, "Instrument setup", move |w| {
            let _ = w.get(shared.turn);
            let Some(id) = held.current.borrow().clone() else {
                return Arc::from("no instruments yet · press New instruments");
            };
            let session = shared.session.borrow();
            let lines = Sheet::of(&session)
                .and_then(|sheet| open(&session, &id).map(|setup| setup.lines(&sheet)));
            Arc::from(match lines {
                Ok(lines) => lines.join(" · "),
                Err(why) => why,
            })
        });
    }
    let kept = |name: &'static str, line: fn(&Record) -> String| {
        let (shared, held) = (shared.clone(), held.clone());
        move |w: &mut World| -> Arc<str> {
            let _ = w.get(shared.turn);
            let Some(id) = held.current.borrow().clone() else {
                return Arc::from("no instruments yet · press New instruments");
            };
            let session = shared.session.borrow();
            Arc::from(match record(&session, &id) {
                Err(why) => why,
                Ok(None) => format!("{name} · not run · press Run instruments"),
                Ok(Some(r)) => match r.stale(&session) {
                    Some(why) => format!("{} · {why}", line(&r)),
                    None => line(&r),
                },
            })
        }
    };
    for (name, line) in [
        ("Instrument results", Record::results_line as fn(&Record) -> String),
        ("Instrument loading", Record::loading_line),
        ("Instrument scope", Record::scope_line),
        ("Instrument spectrum", Record::spectrum_line),
    ] {
        crate::driver::ailuros_project::value(w, body, name, kept(name, line));
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_project::session::{Edit, Expectation, SaveOutcome, Seed};
    use lince_ecad::kicad::SHEET_VERSION;
    use lince_ecad::kicad::sheet::SheetFile;
    use std::f64::consts::PI;

    /// The divider the plan publishes: J1 (VIN, SENSE, RET), R1 and R2 of 1 kΩ, no source.
    pub(in crate::driver::experiment) const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
    );

    pub(in crate::driver::experiment) fn opened(path: &std::path::Path) -> Session {
        let mut archive = Archive::open_path(path).expect("the archive opens");
        Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0
    }

    pub(in crate::driver::experiment) fn close(
        found: f64,
        expected: f64,
        tolerance: f64,
        what: &str,
    ) {
        assert!(
            (found - expected).abs() <= tolerance,
            "{what}: {found} is not within {tolerance} of {expected}"
        );
    }

    fn reopened(session: &mut Session, name: &str) -> Session {
        let scratch = tempfile::tempdir().expect("a scratch directory");
        let to = scratch.path().join(name);
        let outcome = session
            .save_revision(&to, Expectation::absent())
            .expect("the save runs");
        assert!(
            matches!(outcome, SaveOutcome::Saved { .. } | SaveOutcome::Blocked { receipt: Some(_), .. }),
            "{outcome:?}"
        );
        opened(&to)
    }

    /// The builder's route on the published divider: New instruments at RET, a 5 V source of
    /// the experiment's own on VIN stepped as a 1 kHz square wave, a 1 kΩ meter on SENSE and the
    /// source's current, a scope on SENSE with a level trigger, its spectrum, R2 swept over 1 kΩ
    /// and 2 kΩ and three assertions; run, kept, run again, saved and reopened, then R2 edited.
    ///
    /// Every expected value is calculated here by hand, never read from the solver:
    ///
    /// - The 13 table: 2.500 V with an ideal probe, 5/3 V with a 1 kΩ meter, −10/3 mA into the
    ///   source's positive terminal with the meter; with R2 = 2 kΩ and the meter, 2 kΩ ∥ 1 kΩ
    ///   = 2/3 kΩ gives 2.000 V, and 10/3 V with an ideal probe.
    /// - The square wave: the source changes at 31.25 µs + k·500 µs; the scope samples every
    ///   62.5 µs from its trigger at 62.5 µs, so sample i is high (5/3 V) for i mod 16 < 8. Its
    ///   one-sided DFT over 64 samples has 0 Hz at H/2 and its largest bin at 1 kHz (bin 4 of
    ///   250 Hz) of H / (8 sin(π/16)), from |Σ_{k<8} e^{−iπk/8}| = 1 / sin(π/16).
    #[test]
    fn probes_scope_spectrum_sweep_and_assertions_on_the_selected_divider() {
        let mut session = opened(std::path::Path::new(ARCHIVE));
        let sheet_bytes = session
            .bytes_of("electronics/divider.kicad_sch")
            .expect("the published sheet")
            .to_vec();
        let (id, said) = new_instruments(&mut session, "RET", "27 °C").expect("instruments at RET");
        assert!(said.contains("J1.3 (RET)"), "{said}");
        assert_eq!(ids(&session), vec![id.clone()]);
        let sheet = Sheet::of(&session).expect("the sheet");
        let mut s = open(&session, &id).expect("the recipe is staged");

        // Nothing is observed yet; a source cannot take a part's name.
        assert!(s.build(&sheet).is_err(), "no probe yet");
        assert!(s.add_source(&sheet, "R1", "VIN", "5 V").is_err());
        assert!(s.add_source(&sheet, "VS", "VIN", "5").is_err(), "volts need their unit");

        s.add_source(&sheet, "VS", "VIN", "5 V")
            .expect("a source on VIN");
        s.add_voltage_probe(&sheet, "sense", "SENSE", "", "1 kΩ")
            .expect("a 1 kΩ meter on SENSE");
        s.add_current_probe("supply", "VS")
            .expect("the source's current");
        assert!(s.add_current_probe("sense", "VS").is_err(), "one name, one probe");
        s.add_stimulus("VS", "volts", "0 V", "", "")
            .expect("held at 0 V for the whole trial");
        s.add_stimulus("VS", "volts", "5 V, 0 V", "31.25 µs", "500 µs")
            .expect("a 1 kHz square wave");
        assert!(s.add_stimulus("VS", "volts", "5 V, 0 V", "", "").is_err());
        assert!(s.add_stimulus("R1", "ohms", "0 Ω", "", "").is_err(), "outside the domain");
        s.set_clock("62.5 µs", "4 ms", "", "").expect("the clock");
        s.set_tolerances("1 mV", "0 %", "62.5 µs")
            .expect("the tolerances");
        assert!(s.set_scope("nothing", "", "above 1 V", "1 µs", "0", "1", "1 ms").is_err());
        s.set_scope("sense", "", "above 0.8 V", "62.5 µs", "0", "63", "4 ms")
            .expect("the scope");
        s.set_spectrum("sense", "rectangular").expect("its spectrum");
        s.set_sweep("R2", "ohms", "1 kΩ, 2 kΩ").expect("R2 swept");
        s.add_assertion("sense", "at 250 µs is 1.666667 V")
            .expect("a value at a time");
        s.add_assertion("sense", "within 0 s to 4 ms between -0.1 V and 1.7 V")
            .expect("a range over the run");
        s.add_assertion("sense", "rises through 1 V at 62.5 µs")
            .expect("a crossing");
        assert!(s.add_assertion("nothing", "at 1 ms is 1 V").is_err());
        assert!(s.remove("sense").is_err(), "the scope reads it");
        assert!(s.remove("VS").is_err(), "a stimulus drives it");
        save(&mut session, &s).expect("the recipe stages");

        // A source on the reference, or a stimulus on a part the sheet lacks, is refused at build.
        let mut shorted = s.clone();
        shorted.sources[0].plus = sheet.resolve("RET").expect("RET");
        assert!(shorted.build(&sheet).is_err());
        let mut absent = s.clone();
        absent.stimuli[0].target = "R9".to_owned();
        assert!(absent.build(&sheet).err().is_some_and(|why| why.contains("R9")));

        // The run, read here.
        let ran = s.run(&sheet).expect("the instruments run");
        assert_eq!(ran.results.runs.len(), 2, "one run per swept value");
        let (one, two) = (&ran.results.runs[0], &ran.results.runs[1]);
        assert_eq!((one.candidate, two.candidate), (Some(1000.), Some(2000.)));
        close(one.value(0, 250_000).expect("sense"), 5. / 3., 1e-3, "5/3 V");
        close(one.value(1, 250_000).expect("supply"), -10e-3 / 3., 1e-6, "−10/3 mA");
        close(two.value(0, 250_000).expect("sense"), 2., 1e-3, "2 kΩ ∥ 1 kΩ");
        let words = |r: &lince_network_instruments::experiment::Run| -> Vec<&'static str> {
            r.verdicts.iter().map(|v| v.word()).collect()
        };
        assert_eq!(words(one), ["pass", "pass", "pass"]);
        assert_eq!(words(two), ["fail", "fail", "pass"]);
        let ideal = ran.ideal.as_ref().expect("the meter is compared with an ideal probe");
        close(ideal.runs[0].value(0, 250_000).expect("ideal"), 2.5, 1e-3, "2.500 V");
        close(ideal.runs[1].value(0, 250_000).expect("ideal"), 10. / 3., 1e-3, "10/3 V");

        // Kept with the circuit revision.
        let kept = keep(&mut session, &id).expect("the run is kept");
        assert_eq!(kept.reproduced, None, "nothing was recorded before");
        assert_eq!(kept.digest, format!("{:016x}", ran.results.digest()));
        assert_eq!(
            record(&session, &id).expect("readable").map(|r| r.digest),
            Some(kept.digest.clone())
        );
        assert_eq!(kept.runs[1].verdicts[0].word, "fail");
        close(kept.runs[1].verdicts[0].observed.expect("observed"), 2., 1e-3, "2 V kept");
        let sense_end = &kept.runs[0].end[0];
        assert_eq!((sense_end.probe.as_str(), sense_end.at_ns), ("sense", 4_000_000));
        close(sense_end.value, 0., 1e-9, "the square wave is low at 4 ms");

        let meter = &kept.loading[0];
        assert_eq!((meter.probe.as_str(), meter.candidate), ("sense", Some(1000.)));
        close(meter.ideal, 2.5, 1e-3, "ideal");
        close(meter.loaded, 5. / 3., 1e-3, "with the meter");
        // Where they differ most, the square wave is high: 62.5 µs · (i + 1) for i mod 16 < 8.
        assert!((meter.at_ns / 62_500).checked_sub(1).is_some_and(|i| i % 16 < 8));
        close(kept.loading[1].loaded, 2., 1e-3, "2 kΩ with the meter");
        close(kept.loading[1].ideal, 10. / 3., 1e-3, "2 kΩ ideal");

        let scope = kept.runs[0].scope.as_ref().expect("the scope recorded");
        assert_eq!(
            (scope.phase.as_str(), scope.trigger_ns, scope.samples),
            ("done", Some(62_500), 64)
        );
        close(scope.channels[0].mean, 5. / 6., 1e-6, "half high");
        close(scope.channels[0].max, 5. / 3., 1e-6, "high");
        let spectrum = kept.runs[0]
            .spectrum
            .clone()
            .expect("a spectrum was asked")
            .expect("the record is a power of two");
        close(spectrum.rate_hz, 16_000., 1e-9, "1 / 62.5 µs");
        close(spectrum.bin_hz, 250., 1e-9, "16 kHz / 64");
        close(spectrum.dc, 5. / 6., 1e-6, "H / 2");
        close(spectrum.peak_hz, 1000., 1e-9, "the fundamental");
        close(
            spectrum.peak,
            (5. / 3.) / (8. * (PI / 16.).sin()),
            1e-6,
            "H / (8 sin(π/16))",
        );

        let next = &kept.runs[1];
        let failed = next.scope.as_ref().expect("scope on the failed candidate");
        assert_eq!(
            (failed.trigger_ns, failed.samples, failed.events),
            (Some(62_500), 64, 8)
        );
        assert_eq!(scope.events, 8);
        close(failed.channels[0].mean, 1., 1e-6, "half high at 2 kΩ");
        close(failed.channels[0].max, 2., 1e-6, "high at 2 kΩ");
        let second = next
            .spectrum
            .as_ref()
            .expect("second spectrum")
            .as_ref()
            .expect("64 samples");
        close(second.dc, 1., 1e-6, "H/2 at 2 kΩ");
        close(second.peak_hz, 1000., 1e-9, "the second fundamental");
        close(
            second.peak,
            2. / (8. * (PI / 16.).sin()),
            1e-6,
            "the second amplitude",
        );
        let recovered = record(&session, &id).expect("readable").expect("stored");
        assert_eq!(recovered.scope_line(), kept.scope_line());
        assert_eq!(recovered.spectrum_line(), kept.spectrum_line());

        // The first loaded plateau is below 1.8 V. Its ideal twin and both
        // versions of the second candidate still trigger on the first step.
        let mut high = s.clone();
        high.set_scope("sense", "", "above 1.8 V", "62.5 µs", "0", "63", "4 ms")
            .expect("higher trigger");
        let replay = high.run(&sheet).expect("capture both at 1.8 V");
        let first = replay.runs[0].scope.as_ref().expect("scope at 1 kΩ");
        assert_eq!(
            (first.trigger_ns, first.ideal_trigger_ns),
            (None, Some(62_500))
        );
        assert!(matches!(&replay.runs[0].spectrum, Some(Err(_))));
        let second = replay.runs[1].scope.as_ref().expect("scope at 2 kΩ");
        assert_eq!(
            (second.trigger_ns, second.ideal_trigger_ns),
            (Some(62_500), Some(62_500))
        );
        assert!(matches!(&replay.runs[1].spectrum, Some(Ok(_))));
        let revision = &ran.built.revision;
        let mut changed = ran.built.experiment.clone();
        changed.stop_ns += 1;
        assert!(matches!(
            changed.replay_candidate(revision, &ran.results, 0),
            Err(lince_network_instruments::experiment::Refusal::StaleResults)
        ));

        // The experiment as it saved itself: stimuli, model choices, clock, tolerances, the
        // circuit revision and the recorded digest, reading back to the same text.
        let text = std::str::from_utf8(
            session
                .bytes_of(&experiment_path(&id))
                .expect("the experiment is kept"),
        )
        .expect("text")
        .to_owned();
        let saved = Experiment::open(&text).expect("it reopens");
        assert_eq!(saved.save(), text);
        assert!(ran.results.reproduces(&saved), "it recorded this run's digest");
        assert_eq!(saved.circuit.revision, kept.circuit_revision);
        assert_eq!(format!("{:016x}", saved.circuit.fingerprint), kept.circuit_fingerprint);
        for line in [
            "clock 0 1\n",
            "sample 62500 4000000\n",
            "tolerance 0.001 0.0 62500\n",
            "change 31250 ",
            "change 531250 ",
            "override ",
            "model R1 ",
            "model R2 ",
            "model VS ",
            "sweep ",
            "probe meter ",
            "probe current ",
            "recorded ",
        ] {
            assert!(text.contains(line), "{line:?} in {text}");
        }
        assert_eq!(kept.stimuli.len(), 2);
        assert_eq!(kept.models.len(), 3, "R1, R2 and the source");

        // The same inputs again reproduce the recorded digest; so does the reopened project.
        let again = keep(&mut session, &id).expect("run again");
        assert_eq!((again.reproduced, &again.digest), (Some(true), &kept.digest));
        let mut back = reopened(&mut session, "Divider.ailuros");
        assert_eq!(
            record(&back, &id).expect("readable"),
            record(&session, &id).expect("readable"),
            "the kept results come back as saved"
        );
        assert_eq!(record(&back, &id).expect("readable").map(|r| r.digest), Some(again.digest));
        assert_eq!(
            open(&back, &id).expect("the recipe reopens"),
            open(&session, &id).expect("the recipe")
        );
        assert_eq!(record(&back, &id).expect("readable").and_then(|r| r.stale(&back)), None);
        let rerun = keep(&mut back, &id).expect("run after reopening");
        assert_eq!((rerun.reproduced, &rerun.digest), (Some(true), &kept.digest));

        // A changed design leaves the kept result readable and stale; a new run is on another
        // revision, so it reproduces nothing recorded.
        let edit = super::super::selected::part_value_edit(&back, "R1", "2k").expect("R1");
        let preview = back.preview(&edit).expect("the edit previews");
        back.apply(preview).expect("the edit applies");
        let stale = record(&back, &id).expect("readable").expect("kept");
        assert!(stale.stale(&back).is_some_and(|why| why.contains("design")));
        let changed = keep(&mut back, &id).expect("run on the changed design");
        assert_ne!(changed.circuit_fingerprint, kept.circuit_fingerprint);
        assert_eq!(changed.reproduced, None);
        // R1 = 2 kΩ, R2 = 1 kΩ ∥ the 1 kΩ meter: 5 × 500 / 2500 = 1.000 V.
        close(changed.loading[0].loaded, 1., 1e-3, "R1 2 kΩ with the meter");

        // A changed recipe leaves it stale too.
        let mut fewer = open(&back, &id).expect("the recipe");
        fewer.assertions.clear();
        save(&mut back, &fewer).expect("staged");
        assert!(
            record(&back, &id)
                .expect("readable")
                .and_then(|r| r.stale(&back))
                .is_some_and(|why| why.contains("instruments"))
        );

        // None of it edited the published sheet.
        assert_eq!(
            session.bytes_of("electronics/divider.kicad_sch"),
            Some(sheet_bytes.as_slice())
        );
    }

    /// A two-pin library symbol: pin 1 at its top, pin 2 at its bottom.
    pub(in crate::driver::experiment) fn library(lib_id: &str) -> String {
        let bare = lib_id.rsplit(':').next().unwrap_or(lib_id);
        format!(
            "    (symbol \"{lib_id}\" (pin_names (hide yes)) (in_bom yes) (on_board yes)\n      \
             (property \"Reference\" \"X\" (at 2 0 0))\n      (symbol \"{bare}_1_1\"\n        \
             (pin passive line (at 0 3.81 270) (length 1.27) (name \"~\") (number \"1\"))\n        \
             (pin passive line (at 0 -3.81 90) (length 1.27) (name \"~\") (number \"2\"))\n      \
             ))\n"
        )
    }

    pub(in crate::driver::experiment) fn uuid(n: u32) -> String {
        format!("00000000-0000-4000-8000-{n:012x}")
    }

    /// One drawn two-pin part with a label naming the net on each pin.
    pub(in crate::driver::experiment) fn draw(
        n: u32,
        (lib, reference, value): (&str, &str, &str),
        nets: [&str; 2],
        fields: &[(&str, &str)],
    ) -> String {
        let x = 20 + 20 * n;
        let mut properties = String::new();
        for (key, value) in fields {
            properties.push_str(&format!("    (property \"{key}\" \"{value}\" (at {x} 60 0))\n"));
        }
        let symbol = 0x100 + 0x10 * n;
        format!(
            "  (symbol (lib_id \"{lib}\") (at {x} 50 0) (unit 1)\n    (uuid \"{}\")\n    \
             (property \"Reference\" \"{reference}\" (at {x} 45 0))\n    (property \"Value\" \
             \"{value}\" (at {x} 55 0))\n{properties}  )\n  (label \"{}\" (shape passive) (at {x} \
             46.19 0) (uuid \"{}\"))\n  (label \"{}\" (shape passive) (at {x} 53.81 0) (uuid \
             \"{}\"))\n",
            uuid(symbol),
            nets[0],
            uuid(symbol * 10 + 1),
            nets[1],
            uuid(symbol * 10 + 2)
        )
    }

    /// A drawn RC divider: V1 5 V on VIN, R1 1 kΩ from VIN to S, R2 1 kΩ and C1 1 µF from S to
    /// GND, written through the editor's whole-source route.
    fn drawn_rc() -> Session {
        drawn(&[], "")
    }

    /// [`drawn_rc`] with `libraries` and `extra` drawn beside it.
    pub(in crate::driver::experiment) fn drawn(libraries: &[&str], extra: &str) -> Session {
        let (mut session, _) = Session::new_project("Scope", Seed::Sheet).expect("a blank project");
        let root = Sheet::of(&session).expect("the blank sheet").path;
        let uuid_of = SheetFile::parse(&root, session.bytes_of(&root).expect("the root"))
            .expect("the root reads")
            .uuid()
            .to_owned();
        let libraries: String = ["Lince:C", "Lince:R", "Lince:VDC"]
            .iter()
            .chain(libraries)
            .map(|l| library(l))
            .collect();
        let body = [
            draw(
                0,
                ("Lince:VDC", "V1", "VDC"),
                ["VIN", "GND"],
                &[
                    ("Sim.Device", "V"),
                    ("Sim.Params", "dc=5"),
                    ("Sim.Pins", "1=+ 2=-"),
                ],
            ),
            draw(1, ("Lince:R", "R1", "1k"), ["VIN", "S"], &[]),
            draw(2, ("Lince:R", "R2", "1k"), ["S", "GND"], &[]),
            draw(
                3,
                ("Lince:C", "C1", "C"),
                ["S", "GND"],
                &[("Sim.Device", "C"), ("Sim.Params", "c=1u")],
            ),
            extra.to_owned(),
        ]
        .concat();
        let text = format!(
            "(kicad_sch (version {SHEET_VERSION}) (generator \"lince\")\n  (uuid \"{uuid_of}\") \
             (paper \"A4\")\n  (lib_symbols\n{libraries}  )\n{body}  (sheet_instances\n    \
             (path \"/\" (page \"1\"))\n  ))\n"
        );
        let edit = Edit::Source {
            path: root.clone(),
            bytes: text.into_bytes(),
        };
        let preview = session.preview(&edit).expect("the sheet previews");
        session.apply(preview).expect("the sheet applies");
        session
    }

    /// An edge trigger on a drawn RC, located by the solver, with and without a 1 kΩ meter.
    ///
    /// By hand: V1 steps from 0 V to 5 V at 100 µs into C1 from 0 V. Seen from C1 the rest is
    /// 2.5 V behind 500 Ω (τ = 0.5 ms), or with the meter 5/3 V behind 1/3 kΩ (τ = 1/3 ms). So
    /// S rises through 1.25 V at 100 µs + 0.5 ms · ln 2 = 446.574 µs ideally and at 100 µs +
    /// (1/3 ms) · ln 4 = 562.098 µs with the meter, and stands at H (1 − e^{−(t − 100 µs)/τ}).
    #[test]
    fn a_located_edge_trigger_with_and_without_the_meter_on_a_drawn_rc() {
        let mut session = drawn_rc();
        let (id, _) = new_instruments(&mut session, "GND", "27 °C").expect("instruments at GND");
        let sheet = Sheet::of(&session).expect("the sheet");
        let mut s = open(&session, &id).expect("staged");
        s.add_voltage_probe(&sheet, "sense", "S", "", "1 kΩ")
            .expect("a meter on S");
        s.add_stimulus("V1", "volts", "0 V", "", "")
            .expect("V1 at 0 V");
        s.add_stimulus("V1", "volts", "5 V", "100 µs", "")
            .expect("V1 steps to 5 V");
        s.set_clock("10 µs", "3 ms", "", "").expect("the clock");
        s.set_tolerances("1 mV", "0 %", "20 µs").expect("tolerances");
        s.set_scope("sense", "sense", "rising 1.25 V", "10 µs", "8", "40", "3 ms")
            .expect("the scope");
        s.add_assertion("sense", "rises through 1.25 V at 562 µs")
            .expect("the crossing");
        let charged = |h: f64, tau: f64, t: f64| h * (1. - (-(t - 100e-6) / tau).exp());
        let loaded_end = charged(5. / 3., 1e-3 / 3., 3e-3);
        s.add_assertion("sense", &format!("at 3 ms is {loaded_end:.7} V"))
            .expect("the end");
        save(&mut session, &s).expect("staged");

        let kept = keep(&mut session, &id).expect("the instruments run");
        let words: Vec<&str> = kept.runs[0].verdicts.iter().map(|v| v.word.as_str()).collect();
        assert_eq!(words, ["pass", "pass"]);
        let ideal_edge = 100e-6 + 0.5e-3 * 2f64.ln();
        let loaded_edge = 100e-6 + (1e-3 / 3.) * 4f64.ln();
        let meter = &kept.loading[0];
        let ns = |t: Option<u64>| t.expect("triggered") as f64 * 1e-9;
        close(ns(meter.loaded_trigger_ns), loaded_edge, 1e-6, "loaded edge");
        close(ns(meter.ideal_trigger_ns), ideal_edge, 1e-6, "ideal edge");
        let t = meter.at_ns as f64 * 1e-9;
        close(meter.ideal, charged(2.5, 0.5e-3, t), 1e-3, "ideal at the widest gap");
        close(meter.loaded, charged(5. / 3., 1e-3 / 3., t), 1e-3, "loaded at the widest gap");
        let scope = kept.runs[0].scope.as_ref().expect("the scope recorded");
        assert_eq!((scope.phase.as_str(), scope.samples), ("done", 8 + 1 + 40));
        assert_eq!(scope.trigger_ns, meter.loaded_trigger_ns);
        close(kept.runs[0].end[0].value, loaded_end, 1e-3, "S at 3 ms");
    }
}
