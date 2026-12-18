//! Ailuros 13, `divider_equivalent`: replace only what the next component can ignore.
//!
//! The open experiment names a terminal, a reference and a virtual source on the builder's own
//! sheet. The circuit they select — the sheet's connected parts, any path selected from 12 and the
//! ideal source itself — is reduced at those two terminals to one ideal voltage source and one
//! series resistor ([`equivalent::extract`]), and that pair is given to the same
//! `lince-network-solver` in place of the circuit ([`equivalent::substitute`]), which unloads
//! every internal element in the same step. Both are then asked the same three questions: an ideal
//! probe, a meter connected and removed again, and a held-out load the equivalent was never taken
//! with. They must agree within 1 mV and 1 µA, and the substitute must react to the meter as the
//! original does.
//!
//! Nothing here is saved: the comparison is evidence about the sheet revision it was taken from,
//! and the view marks it stale once the sheet changes.

use lince_ailuros_project::session::Session;
use lince_network_solver::equivalent::{self, Thevenin};
use lince_network_solver::{Element, Error, Group, Model, Node, groups};
use std::collections::BTreeSet;

use super::selected::{self, AMP_TOLERANCE, AUTHORITY, MeterSpec, Sheet, VOLT_TOLERANCE};

/// One model's answers at the terminals, in volts of the observed terminal against the reference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Readings {
    /// Nothing attached: the ideal probe.
    pub ideal: f64,
    /// The meter connected.
    pub metered: f64,
    /// The meter removed again.
    pub recovered: f64,
    /// The held-out load connected.
    pub loaded: f64,
    /// The current through the held-out load, from the observed terminal to the reference, A.
    pub through: f64,
}

impl Readings {
    /// What connecting the meter changed.
    pub fn meter_effect(&self) -> f64 {
        self.metered - self.ideal
    }
}

/// The original and its substitute, asked the same questions.
#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    /// `J1.2 (SENSE)`: the terminal the equivalent is taken at.
    pub observed: String,
    /// `J1.3 (RET)`: the other terminal, node 0.
    pub reference: String,
    pub meter_ohms: f64,
    pub load_ohms: f64,
    pub thevenin: Thevenin,
    pub original: Readings,
    pub substitute: Readings,
    /// How many elements the substitute unloaded.
    pub internal: usize,
    /// How many elements the substitute solves: its ideal source and series resistor.
    pub kept: usize,
    /// The sheet the comparison was taken from.
    pub sheet_digest: String,
}

impl Comparison {
    /// Every answer on which the substitute departs from the original beyond 1 mV or 1 µA, and
    /// every failure to react to the meter. Empty when they agree.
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

    /// The substitute must react to connecting the meter as the original does, and return to its
    /// ideal reading when the meter is removed.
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

    /// The comparison in one line, the open voltage first.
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
             {} solved in their place · {verdict}",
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
        )
    }
}

fn solver(e: Error) -> String {
    format!("the solver refused the equivalent: {e:?}")
}

/// Take the equivalent of experiment `id` at its terminal and reference, substitute it, and ask
/// both the ideal probe, a `meter_ohms` meter and a held-out `load_ohms` load.
///
/// The experiment's own meter is not part of the circuit reduced: what is reduced is what the
/// next component sees, the sheet's parts with the experiment's source and any selected path.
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
    let mut setup = selected::open(session, id)?;
    let sheet = Sheet::of(session)?;
    setup.meter = Some(MeterSpec { load_ohms: None });
    let circuit = setup.instrumented(&sheet)?;
    let observed = circuit.observed;
    let elements = circuit.circuit.elements;
    let revision = circuit.circuit.revision;
    let build = || -> Result<Group, String> {
        groups(AUTHORITY, revision, &elements, &[0])
            .map_err(solver)?
            .into_iter()
            .find(|g| g.has_node(observed) && g.has_node(0))
            .ok_or_else(|| "the terminal and the reference are not in one circuit".to_owned())
    };

    let mut original = build()?;
    let thevenin = equivalent::extract(&original, [observed, 0]).map_err(solver)?;
    let mut substitute = build()?;
    let inner: BTreeSet<_> = substitute.elements().iter().map(|e| e.id).collect();
    let at = substitute.revision();
    equivalent::substitute(&mut substitute, at, &inner, &thevenin).map_err(solver)?;
    let kept = substitute.elements();
    if kept.iter().any(|e| inner.contains(&e.id)) {
        return Err("the substitution left an internal element loaded".to_owned());
    }

    Ok(Comparison {
        observed: sheet.display(&setup.observed),
        reference: setup
            .reference
            .as_ref()
            .map(|t| sheet.display(t))
            .unwrap_or_default(),
        meter_ohms,
        load_ohms,
        original: readings(&mut original, observed, meter_ohms, load_ohms)?,
        substitute: readings(&mut substitute, observed, meter_ohms, load_ohms)?,
        thevenin,
        internal: inner.len(),
        kept: kept.len(),
        sheet_digest: sheet.digest,
    })
}

/// The ideal probe, the meter connected and removed, then the held-out load connected and
/// removed, each as one accepted revision of `g`.
fn readings(g: &mut Group, observed: Node, meter: f64, load: f64) -> Result<Readings, String> {
    let across = |g: &Group| -> Result<f64, String> {
        Ok(g.volts(observed).map_err(solver)? - g.volts(0).map_err(solver)?)
    };
    let id = g
        .elements()
        .iter()
        .map(|e| e.id)
        .max()
        .map_or(0, |m| m + 1);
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
    use crate::driver::experiment::selected::{SourceSpec, new_experiment, save};
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;

    /// The divider the plan publishes, opened as a builder opens it.
    const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/ailuros/examples/Divider.ailuros"
    );

    fn close(found: f64, expected: f64, tolerance: f64, what: &str) {
        assert!(
            (found - expected).abs() <= tolerance,
            "{what}: {found} is not within {tolerance} of {expected}"
        );
    }

    /// `divider_equivalent` (13, "Compare the original and substitute…"): on the published
    /// divider, New experiment on J1.2 against RET with the 5 V source on VIN. By hand: two 1 kΩ
    /// give 2.500 V behind 500 Ω; a 1 kΩ meter reads 2.5 · 1000 / 1500 = 5/3 V; a 2 kΩ load reads
    /// 2.5 · 2000 / 2500 = 2.000 V with 1 mA through it.
    #[test]
    fn divider_equivalent() {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("the archive");
        let mut session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        let (id, _) = new_experiment(&mut session, "J1.2", None).expect("typed J1.2");

        // Without a reference and a source there is nothing to reduce.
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
        // R1, R2 and the virtual source left the circuit; one source and one resistor took over.
        assert_eq!((c.internal, c.kept), (3, 2));
        assert!(c.line().starts_with("2.500000 V behind 500.000000 Ω at "), "{}", c.line());
        assert!(c.line().ends_with("reacts to connecting and removing the meter"), "{}", c.line());

        // A substitute that ignored the meter is reported, never passed.
        let mut deaf = c.clone();
        deaf.substitute.metered = deaf.substitute.ideal;
        assert!(
            deaf.departures()
                .iter()
                .any(|d| d.contains("does not react to connecting the meter")),
            "{:?}",
            deaf.departures()
        );
        // So is one that stayed loaded after the meter was removed.
        let mut stuck = c.clone();
        stuck.substitute.recovered = stuck.substitute.metered;
        assert!(stuck.departures().iter().any(|d| d.contains("removing the meter")));
    }
}
