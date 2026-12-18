//! One editable experiment on the selected circuit: the recipe, the instruments bound to the
//! chosen topology, the plan before anything starts, the run, and what a cancelled run adopts
//! (nothing).
//!
//! Outside the tests it keeps only what the Castle's view uses — [`Started`], [`Landed`] and the
//! labels and timing of a reading; the view itself runs on the session's circuit (`view::live`).
//! [`Editable`] is the fixture divider's whole behaviour with no `World` in it, a test input, so
//! every rule the Records state is testable on its own: the design revision is unchanged across
//! attaching and detaching a meter, a loaded probe's resistor enters the group exactly once, a
//! changed input leaves the previous result readable and marked stale, and a cancelled run adopts
//! nothing.

use std::collections::BTreeMap;

#[cfg(test)]
use lince_ecad::prototype::Prototype;
#[cfg(test)]
use lince_ecad::{Document, Pin};
#[cfg(test)]
use lince_network_instruments::experiment::{
    Assertion, Experiment, Plan, Results, Revision, Tolerances,
};
#[cfg(test)]
use lince_wire::stepping::StateHasher;

#[cfg(test)]
use super::circuit::{
    Instrument, Instrumented, Mapping, Measured, Unsupported, Which, compile, instrument, read,
    value,
};
#[cfg(test)]
use super::recipe::{Generated, Recipe, Study, Trace};
#[cfg(test)]
use crate::driver::named_nets::fixture;

/// The package path of the sheet this driver's divider stands for.
#[cfg(test)]
pub const SHEET: &str = "electronics/divider.kicad_sch";
/// Where the **generated** ngspice deck belongs.
///
/// It is deliberately not `experiments/divider.cir`: that path holds the hand-written reference
/// deck the Record publishes, which is [`lince_ailuros_package::Role::Reference`] and is not a
/// product of this project's sources. A generated file written over a reference would let a
/// regeneration destroy the independent evidence it is meant to be compared against.
#[cfg(test)]
pub const DECK: &str = "experiments/divider-generated.cir";
/// Where the **generated** passive subcircuit belongs, apart from the reference `divider.sub` for
/// the same reason.
#[cfg(test)]
pub const SUBCIRCUIT: &str = "experiments/divider-generated.sub";
/// The hand-written reference deck of Ailuros 13, which this project never writes.
#[cfg(test)]
pub const REFERENCE_DECK: &str = "experiments/divider.cir";
/// The recipe's stable id.
#[cfg(test)]
pub const STUDY: &str = "divider-op";

/// The sample period of the operating-point experiment, ns.
pub const PERIOD_NS: u64 = 1_000;
/// Its stop time, ns.
pub const STOP_NS: u64 = 1_000;
/// How far a reading may be from the expected value, volts.
#[cfg(test)]
pub const VOLT_TOLERANCE: f64 = 1e-3;

/// The label the meter's reading is shown under.
pub const METER: &str = "Meter reading";
/// The label the supply's current is shown under.
pub const SUPPLY: &str = "Supply current";
/// The simulated supply's output, volts.
#[cfg(test)]
pub const SUPPLY_VOLTS: f64 = 5.;

/// What a run planned against: the read set and the design revision at `Start run`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Started {
    pub read: BTreeMap<String, String>,
    pub revision: u64,
}

/// How a completed run landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landed {
    /// The circuit had not moved: the run is the current result.
    Current { revision: u64 },
    /// The circuit moved while it ran: the trace is kept against its own inputs only.
    Superseded { ran: u64, now: u64 },
}

impl Landed {
    /// The `Run status` text, and the new `Last valid result` text, or `None` to leave it as it
    /// is: a superseded run never replaces the last valid result of the newer circuit.
    pub fn said(&self, digest: u64) -> (String, Option<String>) {
        match self {
            Landed::Current { revision } => (
                format!("completed · digest {digest:016x}"),
                Some(format!(
                    "digest {digest:016x} on revision {revision} · current"
                )),
            ),
            Landed::Superseded { ran, now } => (
                format!(
                    "completed against revision {ran} · the circuit is now revision {now}: kept \
                     against its own inputs, and no newer verdict changed"
                ),
                None,
            ),
        }
    }
}

/// One editable experiment on a selected circuit: the fixture divider the tests drive. The
/// Castle's experiment view runs on the session's own circuit (`view::live`) and keeps only
/// [`Started`], [`Landed`] and the labels of this module.
#[cfg(test)]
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
}

#[cfg(test)]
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
    #[cfg(test)]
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

    /// What a run plans against, held from the moment it starts until it lands.
    pub fn started(&self) -> Result<Started, String> {
        Ok(Started {
            read: self.read_set()?,
            revision: self.document.revision(),
        })
    }

    /// Adopt a completed run that started against `started`.
    ///
    /// The trace is always filed under the read set the run **started** with, never the one the
    /// circuit holds when it lands: a run that lands after an edit answered the old circuit. When
    /// the circuit has not moved, the run is the study's current result. When it has, the trace
    /// is kept, inspectable and stale, and the recipe's record is left as it was, so no verdict
    /// on the newer circuit changes.
    ///
    /// A cancelled run adopts nothing: it is refused here, so there is no path by which a
    /// cancelled dispatch records a trace or updates the recipe's record.
    pub fn adopt(
        &mut self,
        cancelled: bool,
        results: Results,
        started: &Started,
    ) -> Result<Landed, String> {
        if cancelled {
            return Err("the run was cancelled; nothing is adopted".to_string());
        }
        let now = self.read_set()?;
        let landed = if now == started.read {
            self.study.recipe.experiment.record(&results);
            Landed::Current {
                revision: started.revision,
            }
        } else {
            Landed::Superseded {
                ran: started.revision,
                now: self.document.revision(),
            }
        };
        self.study.traces.push(Trace {
            read: started.read.clone(),
            results,
        });
        Ok(landed)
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
#[cfg(test)]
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
#[cfg(test)]
pub fn expected_supply_amps(load_ohms: Option<f64>) -> f64 {
    let (upper, lower) = (1000., 1000.);
    let lower = match load_ohms {
        Some(ohms) if ohms > 0. => lower * ohms / (lower + ohms),
        _ => lower,
    };
    -SUPPLY_VOLTS / (upper + lower)
}

/// A placeholder revision for an experiment that has not been stated on a circuit yet.
#[cfg(test)]
fn empty() -> Revision {
    Revision {
        name: "unstated".to_string(),
        revision: 0,
        reference: 0,
        elements: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_that_lands_after_an_edit_is_kept_against_its_own_revision() {
        let mut editable = Editable::divider().expect("the divider builds");
        // Start: hold what the run plans against, then run on the unedited divider.
        let held = editable.started().expect("the start is held");
        let ran_on = held.revision;
        let (results, _) = editable.run().expect("the experiment runs");
        let digest = results.digest();
        let recorded = editable.study.recipe.experiment.recorded;

        // Edit while it runs: the design takes the next revision.
        editable.set_value("2k").expect("R2 takes a new value");
        let now = editable.document.revision();
        assert_eq!(now, ran_on + 1);
        assert_ne!(editable.read_set().expect("it reads"), held.read);

        // Land.
        let landed = editable
            .adopt(false, results, &held)
            .expect("a completed run is kept");
        assert_eq!(landed, Landed::Superseded { ran: ran_on, now });

        // The trace is filed under the read set the run started with, not the edited one.
        assert_eq!(editable.study.traces.len(), 1);
        assert_eq!(editable.study.traces[0].read, held.read);
        assert_eq!(editable.study.traces[0].results.digest(), digest);
        // Nothing is current for the edited circuit, and the recipe's record did not move.
        assert_eq!(editable.study.recipe.experiment.recorded, recorded);
        assert!(
            editable
                .study
                .traces
                .iter()
                .all(|t| !t.current(&editable.study.recipe.experiment))
        );
        assert_eq!(editable.stale().len(), 1);
        // The status says so exactly, and the last valid result is left unchanged.
        let (status, last) = landed.said(digest);
        assert_eq!(
            status,
            format!(
                "completed against revision {ran_on} · the circuit is now revision {now}: kept \
                 against its own inputs, and no newer verdict changed"
            )
        );
        assert_eq!(last, None);
    }

    #[test]
    fn a_run_that_lands_on_an_unmoved_circuit_is_current() {
        let mut editable = Editable::divider().expect("the divider builds");
        let held = editable.started().expect("the start is held");
        let (results, _) = editable.run().expect("the experiment runs");
        let digest = results.digest();
        let landed = editable
            .adopt(false, results, &held)
            .expect("a completed run adopts");
        assert_eq!(
            landed,
            Landed::Current {
                revision: held.revision
            }
        );
        assert_eq!(editable.study.recipe.experiment.recorded, Some(digest));
        assert!(editable.stale().is_empty());
        assert_eq!(
            landed.said(digest).1,
            Some(format!(
                "digest {digest:016x} on revision {} · current",
                held.revision
            ))
        );
    }
}
