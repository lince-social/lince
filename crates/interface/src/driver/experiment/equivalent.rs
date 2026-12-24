use lince_ailuros_project::session::Session;
use lince_network_solver::equivalent::{self, Measured, Output, Thevenin};
use lince_network_solver::transition::Fidelity;
use lince_network_solver::{Element, ElementId, Error, Group, Model, Node, groups};
use std::collections::BTreeSet;

use super::selected::{self, AMP_TOLERANCE, AUTHORITY, MeterSpec, Sheet, VOLT_TOLERANCE};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Readings {
    pub ideal: f64,
    pub metered: f64,
    pub recovered: f64,
    pub loaded: f64,
    pub through: f64,
}

impl Readings {
    pub fn meter_effect(&self) -> f64 {
        self.metered - self.ideal
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    pub observed: String,
    pub reference: String,
    pub meter_ohms: f64,
    pub load_ohms: f64,
    pub thevenin: Thevenin,
    pub original: Readings,
    pub substitute: Readings,
    pub internal: usize,
    pub kept: usize,
    pub open_source_amps: f64,
    pub substitute_source_amps: f64,
    pub measured: Measured,
    pub sheet_digest: String,
}

impl Comparison {
    pub fn departures(&self) -> Vec<String> {
        let (o, s) = (&self.original, &self.substitute);
        let mut out = Vec::new();
        for (what, a, b) in [
            ("ideal probe", o.ideal, s.ideal),
            ("meter connected", o.metered, s.metered),
            ("meter removed", o.recovered, s.recovered),
            ("held-out load", o.loaded, s.loaded),
        ] {
            if (a - b).abs() > VOLT_TOLERANCE {
                out.push(format!(
                    "{what}: original {a:.6} V, substitute {b:.6} V, beyond 1 mV"
                ));
            }
        }
        if (o.through - s.through).abs() > AMP_TOLERANCE {
            out.push(format!(
                "held-out load current: original {:.6} mA, substitute {:.6} mA, beyond 1 µA",
                o.through * 1e3,
                s.through * 1e3
            ));
        }
        out.extend(self.unreactive());
        out
    }

    fn unreactive(&self) -> Vec<String> {
        let (o, s) = (&self.original, &self.substitute);
        let mut out = Vec::new();
        if s.meter_effect() == 0. || (s.meter_effect() - o.meter_effect()).abs() > VOLT_TOLERANCE
        {
            out.push(format!(
                "the substitute does not react to connecting the meter as the original does: \
                 {:+.6} V against {:+.6} V",
                s.meter_effect(),
                o.meter_effect()
            ));
        }
        if (s.recovered - s.ideal).abs() > VOLT_TOLERANCE {
            out.push(format!(
                "removing the meter does not return the substitute to {:.6} V: it reads {:.6} V",
                s.ideal, s.recovered
            ));
        }
        out
    }

    pub fn coverage_line(&self) -> String {
        let covers = &self.thevenin.covers;
        let work = |w: &lince_network_solver::equivalent::Work| {
            format!(
                "{} unknowns, {} elements, {} bytes",
                w.unknowns, w.elements, w.retained_bytes
            )
        };
        let m = &self.measured;
        let saving = match m.saving() {
            Some(s) => format!(
                "measured saving per solve: {} unknowns, {} elements, {} bytes",
                s.unknowns, s.elements, s.retained_bytes
            ),
            None => "no saving claimed: the substitute does not solve fewer unknowns, elements \
                     and bytes alike, so it stands as a correctness check"
                .to_owned(),
        };
        format!(
            "covers {} to {} · study types {} only · {} · work per solve: original {}, \
             substitute {}; taking it cost one solve of {} · {saving}",
            self.observed,
            self.reference,
            covers.analyses.join(", "),
            covers.conditions,
            work(&m.original),
            work(&m.substitute),
            work(&m.switch),
        )
    }

    pub fn covers(&self, analysis: &str) -> Result<(), String> {
        if self.thevenin.covers.analyses.iter().any(|a| *a == analysis) {
            Ok(())
        } else {
            Err(format!(
                "the equivalent covers {} only; a {analysis} study needs the original circuit",
                self.thevenin.covers.analyses.join(", ")
            ))
        }
    }

    pub fn line(&self) -> String {
        let (o, s) = (&self.original, &self.substitute);
        let departures = self.departures();
        let verdict = if departures.is_empty() {
            "the substitute agrees with the original within 1 mV and 1 µA and reacts to \
             connecting and removing the meter"
                .to_owned()
        } else {
            format!("the substitute departs · {}", departures.join("; "))
        };
        format!(
            "{:.6} V behind {:.6} Ω at {} against {} · original / substitute: ideal probe \
             {:.6} / {:.6} V · {} Ω meter {:.6} / {:.6} V, removed {:.6} / {:.6} V · held-out {} Ω \
             load {:.6} / {:.6} V, {:.6} / {:.6} mA through it · {} internal elements unloaded, \
             {} solved in their place · at open circuit the original's battery delivers {:.6} mA \
             and the substitute's own source {:.6} mA · {verdict}",
            self.thevenin.open_volts,
            self.thevenin.ohms,
            self.observed,
            self.reference,
            o.ideal,
            s.ideal,
            self.meter_ohms,
            o.metered,
            s.metered,
            o.recovered,
            s.recovered,
            self.load_ohms,
            o.loaded,
            s.loaded,
            o.through * 1e3,
            s.through * 1e3,
            self.internal,
            self.kept,
            self.open_source_amps * 1e3,
            self.substitute_source_amps * 1e3,
        )
    }
}

fn solver(e: Error) -> String {
    format!("the solver refused the equivalent: {e:?}")
}

struct Selected {
    elements: Vec<Element>,
    observed: Node,
    source: ElementId,
    revision: u64,
    observed_name: String,
    reference_name: String,
    sheet_digest: String,
}

impl Selected {
    fn of(session: &Session, id: &str) -> Result<Selected, String> {
        let mut setup = selected::open(session, id)?;
        let sheet = Sheet::of(session)?;
        setup.meter = Some(MeterSpec { load_ohms: None });
        let circuit = setup.instrumented(&sheet)?;
        Ok(Selected {
            observed: circuit.observed,
            source: circuit.source,
            revision: circuit.circuit.revision,
            elements: circuit.circuit.elements,
            observed_name: sheet.display(&setup.observed),
            reference_name: setup
                .reference
                .as_ref()
                .map(|t| sheet.display(t))
                .unwrap_or_default(),
            sheet_digest: sheet.digest,
        })
    }

    fn group(&self) -> Result<Group, String> {
        let mut solved = groups(AUTHORITY, self.revision, &self.elements, &[0]).map_err(solver)?;
        if solved.len() != 1 || !solved[0].has_node(self.observed) || !solved[0].has_node(0) {
            return Err("The selected circuit, terminal and reference must form one group".into());
        }
        Ok(solved.remove(0))
    }

    fn substituted(&self, thevenin: &Thevenin) -> Result<(Group, BTreeSet<ElementId>), String> {
        let mut g = self.group()?;
        let inner: BTreeSet<ElementId> = g.elements().iter().map(|e| e.id).collect();
        let at = g.revision();
        match equivalent::substitute(&mut g, at, &inner, thevenin) {
            Ok(()) => {}
            Err(Error::StaleRevision { expected, found }) => {
                return Err(format!(
                    "stale evidence · the equivalent was taken from circuit revision {found:x}, \
                     and the sheet now compiles to revision {expected:x}: a part changed since. \
                     Press Compare equivalent again"
                ));
            }
            Err(e) => return Err(solver(e)),
        }
        if g.elements().iter().any(|e| inner.contains(&e.id)) {
            return Err("the substitution left an internal element loaded".to_owned());
        }
        Ok((g, inner))
    }
}

pub fn compare(
    session: &Session,
    id: &str,
    meter_ohms: f64,
    load_ohms: f64,
) -> Result<Comparison, String> {
    for (what, ohms) in [("meter", meter_ohms), ("held-out load", load_ohms)] {
        if !(ohms.is_finite() && ohms > 0.) {
            return Err(format!("{ohms} Ω is not a {what} resistance"));
        }
    }
    let circuit = Selected::of(session, id)?;
    let mut original = circuit.group()?;
    let thevenin = equivalent::extract(&original, [circuit.observed, 0]).map_err(solver)?;
    let (mut substitute, inner) = circuit.substituted(&thevenin)?;

    let open_source_amps = -original.amps(circuit.source).map_err(solver)?;
    let own_source = substitute
        .elements()
        .into_iter()
        .find(|e| matches!(e.model, Model::Voltage { .. }))
        .ok_or("the substitute holds no source of its own")?;
    let substitute_source_amps = -substitute.amps(own_source.id).map_err(solver)?;
    let measured = Measured::of(&original, &substitute);

    Ok(Comparison {
        observed: circuit.observed_name.clone(),
        reference: circuit.reference_name.clone(),
        meter_ohms,
        load_ohms,
        original: readings(&mut original, circuit.observed, meter_ohms, load_ohms)?,
        substitute: readings(&mut substitute, circuit.observed, meter_ohms, load_ohms)?,
        thevenin,
        internal: inner.len(),
        kept: substitute.elements().len(),
        open_source_amps,
        substitute_source_amps,
        measured,
        sheet_digest: circuit.sheet_digest,
    })
}

pub fn still_current(session: &Session, id: &str, comparison: &Comparison) -> Result<(), String> {
    comparison.covers("dc")?;
    Selected::of(session, id)?
        .substituted(&comparison.thevenin)
        .map(|_| ())
}

pub fn battery_current(
    session: &Session,
    id: &str,
    comparison: &Comparison,
) -> Result<(Fidelity, f64, String), String> {
    still_current(session, id, comparison)?;
    let required = [Output::SourceCurrent];
    let model = comparison.thevenin.select(&required);
    let missing = comparison.thevenin.missing(&required);
    if model != Fidelity::Detailed || missing != required {
        return Err("the equivalent claims a battery current it does not hold".to_owned());
    }
    let amps = comparison.open_source_amps;
    Ok((
        model,
        amps,
        format!(
            "battery current {:.6} mA at open circuit, from the original circuit · the output-only \
             equivalent supplies only the terminal voltage and current, and its own source \
             delivers {:.6} mA",
            amps * 1e3,
            comparison.substitute_source_amps * 1e3
        ),
    ))
}

fn readings(g: &mut Group, observed: Node, meter: f64, load: f64) -> Result<Readings, String> {
    let across = |g: &Group| -> Result<f64, String> {
        Ok(g.volts(observed).map_err(solver)? - g.volts(0).map_err(solver)?)
    };
    let id = g
        .elements()
        .iter()
        .map(|e| e.id)
        .max()
        .map_or(Some(0), |m| m.checked_add(1))
        .ok_or("No available element ID for the meter")?;
    let attached = |ohms: f64| Element {
        id,
        a: observed,
        b: 0,
        model: Model::Resistor { ohms },
    };
    let ideal = across(&*g)?;
    g.insert(g.revision(), attached(meter)).map_err(solver)?;
    let metered = across(&*g)?;
    g.remove(g.revision(), id).map_err(solver)?;
    let recovered = across(&*g)?;
    g.insert(g.revision(), attached(load)).map_err(solver)?;
    let loaded = across(&*g)?;
    let through = g.amps(id).map_err(solver)?;
    g.remove(g.revision(), id).map_err(solver)?;
    Ok(Readings {
        ideal,
        metered,
        recovered,
        loaded,
        through,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::experiment::selected::{SourceSpec, new_experiment, part_value_edit, save};
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;

    const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/reference/ailuros/examples/Divider.ailuros"
    );

    fn close(found: f64, expected: f64, tolerance: f64, what: &str) {
        assert!(
            (found - expected).abs() <= tolerance,
            "{what}: {found} is not within {tolerance} of {expected}"
        );
    }

    #[test]
    fn divider_equivalent() {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("the archive");
        let mut session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        let (id, _) = new_experiment(&mut session, "J1.2", None).expect("typed J1.2");

        assert!(compare(&session, &id, 1000., 2000.).is_err());

        let sheet = Sheet::of(&session).expect("the root sheet");
        let mut setup = selected::open(&session, &id).expect("the recipe");
        setup.reference = Some(sheet.resolve("RET").expect("RET"));
        setup.source = Some(SourceSpec {
            plus: sheet.resolve("VIN").expect("VIN"),
            volts: 5.,
        });
        save(&mut session, &setup).expect("the recipe stages");

        for (meter, load) in [(0., 2000.), (1000., -1.), (f64::NAN, 2000.)] {
            assert!(
                compare(&session, &id, meter, load).is_err(),
                "{meter} Ω meter and {load} Ω load are refused"
            );
        }

        let c = compare(&session, &id, 1000., 2000.).expect("the comparison");
        close(c.thevenin.open_volts, 2.5, VOLT_TOLERANCE, "open voltage");
        close(c.thevenin.ohms, 500., 1e-6, "Thévenin resistance");
        for (name, r) in [("original", c.original), ("substitute", c.substitute)] {
            close(r.ideal, 2.5, VOLT_TOLERANCE, &format!("{name} ideal probe"));
            close(r.metered, 5. / 3., VOLT_TOLERANCE, &format!("{name} 1 kΩ meter"));
            close(r.recovered, 2.5, VOLT_TOLERANCE, &format!("{name} meter removed"));
            close(r.loaded, 2.0, VOLT_TOLERANCE, &format!("{name} 2 kΩ load"));
            close(r.through, 1e-3, AMP_TOLERANCE, &format!("{name} load current"));
            assert!(r.metered < r.ideal, "{name} reacts to connecting the meter");
        }
        assert!(c.departures().is_empty(), "{:?}", c.departures());
        assert_eq!((c.internal, c.kept), (3, 2));
        assert!(c.line().starts_with("2.500000 V behind 500.000000 Ω at "), "{}", c.line());
        assert!(c.line().ends_with("reacts to connecting and removing the meter"), "{}", c.line());

        let mut deaf = c.clone();
        deaf.substitute.metered = deaf.substitute.ideal;
        assert!(
            deaf.departures()
                .iter()
                .any(|d| d.contains("does not react to connecting the meter")),
            "{:?}",
            deaf.departures()
        );
        let mut stuck = c.clone();
        stuck.substitute.recovered = stuck.substitute.metered;
        assert!(stuck.departures().iter().any(|d| d.contains("removing the meter")));
    }

    #[test]
    fn divider_equivalent_keeps_the_battery_and_refuses_stale_evidence() {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("the archive");
        let mut session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        let (id, _) = new_experiment(&mut session, "J1.2", None).expect("typed J1.2");
        let sheet = Sheet::of(&session).expect("the root sheet");
        let mut setup = selected::open(&session, &id).expect("the recipe");
        setup.reference = Some(sheet.resolve("RET").expect("RET"));
        setup.source = Some(SourceSpec {
            plus: sheet.resolve("VIN").expect("VIN"),
            volts: 5.,
        });
        save(&mut session, &setup).expect("the recipe stages");

        let c = compare(&session, &id, 1000., 2000.).expect("the comparison");
        close(c.open_source_amps, 2.5e-3, AMP_TOLERANCE, "the battery at open circuit");
        close(c.substitute_source_amps, 0., AMP_TOLERANCE, "the substitute's own source");

        assert_eq!(
            c.thevenin.missing(&[Output::TerminalVoltage, Output::SourceCurrent]),
            [Output::SourceCurrent],
            "an output-only equivalent cannot satisfy the request"
        );
        assert_eq!(
            c.thevenin.select(&[Output::TerminalVoltage, Output::TerminalCurrent]),
            Fidelity::Reduced
        );
        let (model, amps, line) = battery_current(&session, &id, &c).expect("answered");
        assert_eq!(model, Fidelity::Detailed);
        close(amps, 2.5e-3, AMP_TOLERANCE, "the battery current answered");
        assert!(line.starts_with("battery current 2.500000 mA"), "{line}");
        assert!(still_current(&session, &id, &c).is_ok());

        let edit = part_value_edit(&session, "R2", "2k").expect("R2 is on the sheet");
        let preview = session.preview(&edit).expect("the edit previews");
        session.apply(preview).expect("the edit applies");
        let stale = still_current(&session, &id, &c).expect_err("stale evidence is refused");
        assert!(stale.starts_with("stale evidence"), "{stale}");
        assert!(battery_current(&session, &id, &c).is_err(), "and so is the request");

        let again = compare(&session, &id, 1000., 2000.).expect("a new comparison");
        close(again.thevenin.open_volts, 10. / 3., VOLT_TOLERANCE, "new open voltage");
        close(again.thevenin.ohms, 2000. / 3., 1e-6, "new Thévenin resistance");
        close(again.open_source_amps, 5. / 3000., AMP_TOLERANCE, "new battery current");
        assert!(still_current(&session, &id, &again).is_ok());
    }

    #[test]
    fn divider_equivalent_states_its_coverage_and_measures_work() {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("the archive");
        let mut session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        let (id, _) = new_experiment(&mut session, "J1.2", None).expect("typed J1.2");
        let sheet = Sheet::of(&session).expect("the root sheet");
        let mut setup = selected::open(&session, &id).expect("the recipe");
        setup.reference = Some(sheet.resolve("RET").expect("RET"));
        setup.source = Some(SourceSpec {
            plus: sheet.resolve("VIN").expect("VIN"),
            volts: 5.,
        });
        save(&mut session, &setup).expect("the recipe stages");
        let c = compare(&session, &id, 1000., 2000.).expect("the comparison");

        let covers = &c.thevenin.covers;
        assert_eq!(covers.terminals.len(), 2);
        assert_eq!(covers.terminals[1], 0, "the reference is node 0");
        assert_eq!(covers.analyses, ["dc"]);
        assert!(!covers.small_signal, "two resistors need no operating point");
        assert!(covers.conditions.contains("linear resistive interior"));
        assert!(
            covers
                .conditions
                .contains("no frequency, transient, noise or temperature coverage")
        );
        assert!(c.covers("dc").is_ok());
        assert!(c.covers("transient").is_err());
        assert!(c.covers("noise").is_err());

        let m = c.measured;
        assert_eq!((m.original.unknowns, m.original.elements), (3, 3));
        assert_eq!((m.substitute.unknowns, m.substitute.elements), (3, 2));
        assert_eq!(m.switch, m.original, "one solve of the original's size");
        assert_eq!(m.saving(), None);
        assert!(c.departures().is_empty(), "{:?}", c.departures());

        let line = c.coverage_line();
        assert!(
            line.starts_with("covers J1.2 (SENSE) to J1.3 (RET) · study types dc only · "),
            "{line}"
        );
        assert!(line.contains("original 3 unknowns, 3 elements, "), "{line}");
        assert!(line.contains("substitute 3 unknowns, 2 elements, "), "{line}");
        assert!(line.ends_with("so it stands as a correctness check"), "{line}");
    }
}
