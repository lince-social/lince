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

#[cfg(test)]
pub const SHEET: &str = "electronics/divider.kicad_sch";
#[cfg(test)]
pub const DECK: &str = "experiments/divider-generated.cir";
#[cfg(test)]
pub const SUBCIRCUIT: &str = "experiments/divider-generated.sub";
#[cfg(test)]
pub const REFERENCE_DECK: &str = "experiments/divider.cir";
#[cfg(test)]
pub const STUDY: &str = "divider-op";

pub const PERIOD_NS: u64 = 1_000;
pub const STOP_NS: u64 = 1_000;
#[cfg(test)]
pub const VOLT_TOLERANCE: f64 = 1e-3;

pub const METER: &str = "Meter reading";
pub const SUPPLY: &str = "Supply current";
#[cfg(test)]
pub const SUPPLY_VOLTS: f64 = 5.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Started {
    pub read: BTreeMap<String, String>,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landed {
    Current { revision: u64 },
    Superseded { ran: u64, now: u64 },
}

impl Landed {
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

#[cfg(test)]
pub struct Editable {
    pub document: Document,
    pub prototype: Option<Prototype>,
    pub which: Which,
    pub load_ohms: Option<f64>,
    pub scope: bool,
    pub study: Study,
}

#[cfg(test)]
impl Editable {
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
            out.push(Instrument::Meter {
                name: "Scope channel A".to_string(),
                plus: fixture::J1_2,
                minus: fixture::J1_3,
                ohms: None,
            });
        }
        out
    }

    pub fn compiled(&self) -> Result<(Revision, Mapping, Vec<Unsupported>), String> {
        compile(&self.document, self.which, self.prototype.as_ref())
    }

    pub fn instrumented(&self) -> Result<Instrumented, String> {
        let (circuit, mapping, _) = self.compiled()?;
        instrument(&circuit, &mapping, &self.instruments())
    }

    pub fn readings(&self) -> Result<Vec<Measured>, String> {
        read(&self.instrumented()?)
    }

    #[cfg(test)]
    pub fn reading(&self, name: &str) -> Result<f64, String> {
        self.readings()?
            .into_iter()
            .find(|m| m.name == name)
            .map(|m| m.value)
            .ok_or_else(|| format!("{name} is not attached"))
    }

    pub fn ports(&self) -> [(&'static str, Pin); 3] {
        [
            ("VIN", fixture::J1_1),
            ("SENSE", fixture::J1_2),
            ("RET", fixture::J1_3),
        ]
    }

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

    pub fn plan(&self) -> Result<(Plan, Experiment, Instrumented), String> {
        let instrumented = self.instrumented()?;
        let experiment = self.experiment(&instrumented);
        let plan = experiment
            .check(&instrumented.circuit)
            .map_err(|r| r.to_string())?;
        Ok((plan, experiment, instrumented))
    }

    pub fn run(&self) -> Result<(Results, Experiment), String> {
        let (_, experiment, instrumented) = self.plan()?;
        let results = experiment
            .run(&instrumented.circuit)
            .map_err(|r| r.to_string())?;
        Ok((results, experiment))
    }

    pub fn read_set(&self) -> Result<BTreeMap<String, String>, String> {
        let bytes = self.document.save()?;
        let mut h = StateHasher::new();
        h.bytes(&bytes);
        Ok(BTreeMap::from([(
            SHEET.to_string(),
            format!("{:016x}", h.finish()),
        )]))
    }

    pub fn started(&self) -> Result<Started, String> {
        Ok(Started {
            read: self.read_set()?,
            revision: self.document.revision(),
        })
    }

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
        if self.prototype.is_some() {
            self.prototype = Some(fixture::divider_bench(&self.document)?);
        }
        self.restate()
    }

    pub fn restate(&mut self) -> Result<(), String> {
        let instrumented = self.instrumented()?;
        let mut experiment = self.experiment(&instrumented);
        let old = &self.study.recipe.experiment;
        if old.circuit == experiment.circuit && old.fingerprint() == experiment.fingerprint() {
            experiment.recorded = old.recorded;
        }
        self.study.recipe.experiment = experiment;
        self.study.recipe.which = self.which;
        Ok(())
    }

    pub fn stale(&self) -> Vec<(String, String)> {
        self.study.stale()
    }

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

#[cfg(test)]
pub fn expected_sense(load_ohms: Option<f64>) -> f64 {
    let (upper, lower) = (1000., 1000.);
    let lower = match load_ohms {
        Some(ohms) if ohms > 0. => lower * ohms / (lower + ohms),
        _ => lower,
    };
    SUPPLY_VOLTS * lower / (upper + lower)
}

#[cfg(test)]
pub fn expected_supply_amps(load_ohms: Option<f64>) -> f64 {
    let (upper, lower) = (1000., 1000.);
    let lower = match load_ohms {
        Some(ohms) if ohms > 0. => lower * ohms / (lower + ohms),
        _ => lower,
    };
    -SUPPLY_VOLTS / (upper + lower)
}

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
        let held = editable.started().expect("the start is held");
        let ran_on = held.revision;
        let (results, _) = editable.run().expect("the experiment runs");
        let digest = results.digest();
        let recorded = editable.study.recipe.experiment.recorded;

        editable.set_value("2k").expect("R2 takes a new value");
        let now = editable.document.revision();
        assert_eq!(now, ran_on + 1);
        assert_ne!(editable.read_set().expect("it reads"), held.read);

        let landed = editable
            .adopt(false, results, &held)
            .expect("a completed run is kept");
        assert_eq!(landed, Landed::Superseded { ran: ran_on, now });

        assert_eq!(editable.study.traces.len(), 1);
        assert_eq!(editable.study.traces[0].read, held.read);
        assert_eq!(editable.study.traces[0].results.digest(), digest);
        assert_eq!(editable.study.recipe.experiment.recorded, recorded);
        assert!(
            editable
                .study
                .traces
                .iter()
                .all(|t| !t.current(&editable.study.recipe.experiment))
        );
        assert_eq!(editable.stale().len(), 1);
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
