//! One editable experiment on the selected circuit: the recipe, the instruments bound to the
//! chosen topology, the plan before anything starts, the run, and what a cancelled run adopts
//! (nothing).
//!
//! This is the whole behaviour of the view with no `World` in it, so every rule the Records state
//! is testable on its own: the design revision is unchanged across attaching and detaching a
//! meter, a loaded probe's resistor enters the group exactly once, a changed input leaves the
//! previous result readable and marked stale, and a cancelled run adopts nothing.

use std::collections::BTreeMap;

use lince_ecad::prototype::Prototype;
use lince_ecad::{Document, Pin};
use lince_network_instruments::experiment::{
    Assertion, Experiment, Plan, Results, Revision, Tolerances,
};
use lince_wire::stepping::StateHasher;

use super::circuit::{
    Instrument, Instrumented, Mapping, Measured, Unsupported, Which, compile, instrument, read,
    value,
};
use super::recipe::{Generated, Recipe, Study, Trace};
use crate::driver::named_nets::fixture;

/// The package path of the sheet this driver's divider stands for.
pub const SHEET: &str = "electronics/divider.kicad_sch";
/// Where the **generated** ngspice deck belongs.
///
/// It is deliberately not `experiments/divider.cir`: that path holds the hand-written reference
/// deck the Record publishes, which is [`lince_ailuros_package::Role::Reference`] and is not a
/// product of this project's sources. A generated file written over a reference would let a
/// regeneration destroy the independent evidence it is meant to be compared against.
pub const DECK: &str = "experiments/divider-generated.cir";
/// Where the **generated** passive subcircuit belongs, apart from the reference `divider.sub` for
/// the same reason.
pub const SUBCIRCUIT: &str = "experiments/divider-generated.sub";
/// The hand-written reference deck of Ailuros 13, which this project never writes.
#[allow(dead_code, reason = "only tests use it; no caller yet")]
pub const REFERENCE_DECK: &str = "experiments/divider.cir";
/// The recipe's stable id.
pub const STUDY: &str = "divider-op";

/// The sample period of the operating-point experiment, ns.
pub const PERIOD_NS: u64 = 1_000;
/// Its stop time, ns.
pub const STOP_NS: u64 = 1_000;
/// How far a reading may be from the expected value, volts.
pub const VOLT_TOLERANCE: f64 = 1e-3;
/// How far a current may be from the expected value, amperes.
#[allow(dead_code, reason = "no caller yet, not even a test")]
pub const AMP_TOLERANCE: f64 = 1e-6;

/// The label the meter's reading is shown under.
pub const METER: &str = "Meter reading";
/// The label the supply's current is shown under.
pub const SUPPLY: &str = "Supply current";
/// The simulated supply's output, volts.
pub const SUPPLY_VOLTS: f64 = 5.;

/// One editable experiment on a selected circuit.
pub struct Editable {
    /// The sheet. Attaching and detaching an instrument never changes it.
    pub document: Document,
    /// The assembly, when the bench has authored one.
    pub prototype: Option<Prototype>,
    /// Which implementation runs.
    pub which: Which,
    /// The meter's input resistance, or `None` for an ideal observation.
    pub load_ohms: Option<f64>,
    /// Whether a scope is docked on the observed terminal.
    pub scope: bool,
    /// The saved recipe with its generated products and traces.
    pub study: Study,
    /// The last result that was current for its own input, kept beside a stale or failed one.
    #[allow(dead_code, reason = "no caller yet, not even a test")]
    pub last_valid: Option<String>,
}

impl Editable {
    /// The divider, drawn and wired, with an ideal probe on `J1.2` against `J1.3`.
    pub fn divider() -> Result<Editable, String> {
        let document = fixture::divider()?;
        let prototype = Some(fixture::divider_bench(&document)?);
        let mut editable = Editable {
            document,
            prototype,
            which: Which::AsDrawn,
            load_ohms: None,
            scope: false,
            study: Study::new(
                STUDY,
                Recipe::new(Experiment::new("", &empty(), 1, 1), Which::AsDrawn),
            ),
            last_valid: None,
        };
        editable.restate()?;
        Ok(editable)
    }

    /// The divider with the bench's W2 on the wrong row. The sheet is identical; only the
    /// assembly differs.
    #[allow(dead_code, reason = "no caller yet, not even a test")]
    pub fn divider_wrong_row() -> Result<Editable, String> {
        let document = fixture::divider()?;
        let prototype = Some(fixture::divider_bench_wrong_row(&document)?);
        let mut editable = Editable {
            document,
            prototype,
            which: Which::AsWired,
            load_ohms: None,
            scope: false,
            study: Study::new(
                STUDY,
                Recipe::new(Experiment::new("", &empty(), 1, 1), Which::AsWired),
            ),
            last_valid: None,
        };
        editable.restate()?;
        Ok(editable)
    }

    /// The instruments this experiment attaches. They belong to the experiment: no physical
    /// supply and no microcontroller connection is implied.
    pub fn instruments(&self) -> Vec<Instrument> {
        let mut out = vec![
            Instrument::Supply {
                plus: fixture::J1_1,
                minus: fixture::J1_3,
                volts: SUPPLY_VOLTS,
            },
            Instrument::Meter {
                name: METER.to_string(),
                plus: fixture::J1_2,
                minus: fixture::J1_3,
                ohms: self.load_ohms,
            },
            Instrument::SupplyCurrent {
                name: SUPPLY.to_string(),
            },
        ];
        if self.scope {
            // A docked scope observes the same terminal with its own ideal channel. It adds no
            // load, so it cannot change the reading the meter already gives.
            out.push(Instrument::Meter {
                name: "Scope channel A".to_string(),
                plus: fixture::J1_2,
                minus: fixture::J1_3,
                ohms: None,
            });
        }
        out
    }

    /// Compile the selected implementation once.
    pub fn compiled(&self) -> Result<(Revision, Mapping, Vec<Unsupported>), String> {
        compile(&self.document, self.which, self.prototype.as_ref())
    }

    /// The compiled circuit with every instrument bound to it.
    pub fn instrumented(&self) -> Result<Instrumented, String> {
        let (circuit, mapping, _) = self.compiled()?;
        instrument(&circuit, &mapping, &self.instruments())
    }

    /// Every probe's reading, from one authoritative solve.
    pub fn readings(&self) -> Result<Vec<Measured>, String> {
        read(&self.instrumented()?)
    }

    /// One probe's reading by name.
    #[allow(dead_code, reason = "only tests use it; no caller yet")]
    pub fn reading(&self, name: &str) -> Result<f64, String> {
        self.readings()?
            .into_iter()
            .find(|m| m.name == name)
            .map(|m| m.value)
            .ok_or_else(|| format!("{name} is not attached"))
    }

    /// The ports of the independent pin order `[VIN, SENSE, RET]` that Ailuros 10 supplies.
    pub fn ports(&self) -> [(&'static str, Pin); 3] {
        [
            ("VIN", fixture::J1_1),
            ("SENSE", fixture::J1_2),
            ("RET", fixture::J1_3),
        ]
    }

    /// The experiment as it now stands, on the instrumented circuit.
    ///
    /// It asserts the ideal divider's 2.500 V at the operating point when no meter loads it, and
    /// 5/3 V when a 1 kΩ meter does: the expectation follows the instrument, because a loaded
    /// meter is part of the circuit it measures.
    pub fn experiment(&self, instrumented: &Instrumented) -> Experiment {
        let mut e = Experiment::new(
            &format!("Divider operating point · {}", self.which),
            &instrumented.circuit,
            PERIOD_NS,
            STOP_NS,
        );
        e.probes = instrumented.probes.clone();
        e.tolerances = Tolerances {
            absolute: VOLT_TOLERANCE,
            relative: 0.,
            time_ns: PERIOD_NS,
        };
        if let Some(probe) = instrumented.probes.iter().position(|p| p.name == METER) {
            e.assertions.push(Assertion::At {
                probe,
                time_ns: 0,
                expected: expected_sense(self.load_ohms),
            });
        }
        e
    }

    /// The plan: what would run and what it would hold, before anything starts.
    pub fn plan(&self) -> Result<(Plan, Experiment, Instrumented), String> {
        let instrumented = self.instrumented()?;
        let experiment = self.experiment(&instrumented);
        let plan = experiment
            .check(&instrumented.circuit)
            .map_err(|r| r.to_string())?;
        Ok((plan, experiment, instrumented))
    }

    /// Run the planned experiment. It changes nothing: the caller adopts the result explicitly.
    pub fn run(&self) -> Result<(Results, Experiment), String> {
        let (_, experiment, instrumented) = self.plan()?;
        let results = experiment
            .run(&instrumented.circuit)
            .map_err(|r| r.to_string())?;
        Ok((results, experiment))
    }

    /// What the run read: the package path of each source with its content digest.
    pub fn read_set(&self) -> Result<BTreeMap<String, String>, String> {
        let bytes = self.document.save()?;
        let mut h = StateHasher::new();
        h.bytes(&bytes);
        Ok(BTreeMap::from([(
            SHEET.to_string(),
            format!("{:016x}", h.finish()),
        )]))
    }

    /// Adopt a completed run as the study's current trace.
    ///
    /// A cancelled run adopts nothing: it is refused here, so there is no path by which a
    /// cancelled dispatch records a trace or updates the recipe's record.
    pub fn adopt(&mut self, cancelled: bool, results: Results) -> Result<(), String> {
        if cancelled {
            return Err("the run was cancelled; nothing is adopted".to_string());
        }
        let read = self.read_set()?;
        self.study.recipe.experiment.record(&results);
        self.study.traces.push(Trace { read, results });
        Ok(())
    }

    /// Change `R2`'s value through the guarded edit.
    ///
    /// This is a **design** edit and takes the next revision, which is what makes every recorded
    /// trace stale for the new input while leaving each readable for its own. Attaching a meter is
    /// not a design edit and never comes here.
    ///
    /// The value is written to the occurrence, not to the part: `R1` and `R2` are two occurrences
    /// of one resistor, so editing one must not move the other. The authoritative owner of the
    /// value is the KiCad symbol's `Value` property — `Instance::properties` is the projection a
    /// study reads, and a published edit goes back out through `lince_ecad::kicad::edit`.
    pub fn set_value(&mut self, ohms: &str) -> Result<(), String> {
        if value(ohms).is_none() {
            return Err(format!(
                "{ohms:?} is not a value with an optional scale letter"
            ));
        }
        let stated = ohms.to_owned();
        let revision = self.document.revision();
        let target = fixture::R2_1.instance;
        self.document.edit(revision, move |d| {
            d.instances
                .get_mut(&target)
                .ok_or("R2 is not in the design")?
                .properties
                .insert(lince_ecad::VALUE.to_owned(), stated);
            Ok(())
        })?;
        // The prototype is pinned to the revision it was authored against: rebind it by terminal
        // identity rather than leaving a stale assembly bound to a newer sheet.
        if self.prototype.is_some() {
            self.prototype = Some(fixture::divider_bench(&self.document)?);
        }
        self.restate()
    }

    /// Put the recipe back onto the circuit as it now stands, keeping every trace.
    ///
    /// `Experiment::on` records nothing, so a trace taken on the previous input reads as stale
    /// for this one through `Results::reproduces` rather than through a timestamp.
    pub fn restate(&mut self) -> Result<(), String> {
        let instrumented = self.instrumented()?;
        let mut experiment = self.experiment(&instrumented);
        let old = &self.study.recipe.experiment;
        // A restatement that asks exactly the same question keeps its record. Staleness must
        // follow the inputs, not the number of times a view recomputed its labels: without this,
        // reopening a panel would mark a perfectly current result stale.
        if old.circuit == experiment.circuit && old.fingerprint() == experiment.fingerprint() {
            experiment.recorded = old.recorded;
        }
        self.study.recipe.experiment = experiment;
        self.study.recipe.which = self.which;
        Ok(())
    }

    /// The traces that are no longer current for the recipe as it now stands.
    pub fn stale(&self) -> Vec<(String, String)> {
        self.study.stale()
    }

    /// The generated deck and subcircuit, both derived from this one compilation.
    pub fn generate(&self) -> Result<Vec<Generated>, String> {
        let (circuit, mapping, _) = self.compiled()?;
        let instrumented = instrument(&circuit, &mapping, &self.instruments())?;
        let read = self.read_set()?;
        let ports = self.ports();
        let cards = super::reference::cards(&instrumented.circuit, &mapping, &ports)?;
        let supply = instrumented
            .supply
            .ok_or("the deck needs the experiment's simulated supply")?;
        let vectors = [
            super::reference::voltage_vector("SENSE"),
            super::reference::current_vector(supply),
        ];
        let deck = super::reference::deck(
            &cards,
            &vectors.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        let subcircuit = super::circuit::passive_subcircuit("DIVIDER", &circuit, &mapping, &ports)?;
        Ok(vec![
            Generated::new(DECK, &read, "lince-interface experiment", deck.into_bytes()),
            Generated::new(
                SUBCIRCUIT,
                &read,
                "lince-interface experiment",
                subcircuit.into_bytes(),
            ),
        ])
    }
}

/// What the observed terminal should read on the fixture's **nominal** 1 kΩ arms: the ideal
/// divider, or the divider with the meter's resistance in parallel with the lower arm. It is the
/// closed form the solver is checked against, so it deliberately does not read the design.
pub fn expected_sense(load_ohms: Option<f64>) -> f64 {
    let (upper, lower) = (1000., 1000.);
    let lower = match load_ohms {
        Some(ohms) if ohms > 0. => lower * ohms / (lower + ohms),
        _ => lower,
    };
    SUPPLY_VOLTS * lower / (upper + lower)
}

/// What the supply should deliver on the fixture's nominal arms, positive from its `plus` to its
/// `minus`: the current flows the other way through an ideal source, so it is negative, which is
/// the sign the Record's table gives for the current into Vtest's positive terminal.
#[allow(dead_code, reason = "only tests use it; no caller yet")]
pub fn expected_supply_amps(load_ohms: Option<f64>) -> f64 {
    let (upper, lower) = (1000., 1000.);
    let lower = match load_ohms {
        Some(ohms) if ohms > 0. => lower * ohms / (lower + ohms),
        _ => lower,
    };
    -SUPPLY_VOLTS / (upper + lower)
}

/// A placeholder revision for an experiment that has not been stated on a circuit yet.
fn empty() -> Revision {
    Revision {
        name: "unstated".to_string(),
        revision: 0,
        reference: 0,
        elements: Vec::new(),
    }
}
