//! A power-to-temperature comparison never silently becomes a live
//! feedback controller. Review the proposed return edge, then put the
//! resistance law and the insulated capacity in the same Newton system.
use super::{Fmu, Mapping, NS_MS, Settings, Trace};
use crate::fmi::{Causality, Feedthrough};
use lince_network_solver::{
    Element, Error, Model,
    coupled::{self, Coupling, Law},
};
use serde::{Deserialize, Serialize};

pub fn inspect(model: &Fmu, map: &Mapping) -> Result<String, String> {
    for (name, unit, direction) in [
        (&map.power, "W", Causality::Input),
        (&map.temperature, "K", Causality::Output),
    ] {
        if model
            .variable(name)
            .is_none_or(|v| v.causality != direction || v.unit != unit)
        {
            return Err(format!("Check {name} · expected {direction} in {unit}"));
        }
    }
    let path = format!(
        "{} → {} → R(T) → I²R → {}",
        map.power, map.temperature, map.power
    );
    match model.dependencies.get(&map.temperature) {
        Some(Feedthrough::Declared(names)) if !names.contains(&map.power) => Ok(format!(
            "{path} · no direct W → K edge declared · solve the coupled pair in one native group"
        )),
        Some(Feedthrough::Declared(_)) => Err(format!(
            "Instantaneous algebraic loop · {path}. Keep the external comparison one-way."
        )),
        None | Some(Feedthrough::Unknown) => Err(format!(
            "Possible instantaneous algebraic loop · {path}. Unknown dependencies require a one-way comparison."
        )),
    }
}

/// A reviewed, bounded experiment with no worker, callback or sampled
/// return edge. Only the six complete one-way comparisons admit it.
pub struct Reviewed {
    alpha: f64,
    held: Trace,
    switched: Trace,
}

impl Reviewed {
    pub fn new(model: &Fmu, map: &Mapping, runs: &[&Trace], alpha: f64) -> Result<Self, String> {
        inspect(model, map)?;
        if !model.runnable() || !model.rights.source_available {
            return Err("Use a supported reference FMU with its source files".into());
        }
        Self::evidence(runs, alpha)
    }

    /// Recheck a retained solution without the model or any live solver.
    pub fn audit(runs: &[&Trace], alpha: f64, result: &Feedback) -> Result<(), String> {
        Self::evidence(runs, alpha)?.verify(result)
    }

    fn evidence(runs: &[&Trace], alpha: f64) -> Result<Self, String> {
        if !alpha.is_finite() || alpha <= 0. || alpha > 0.01 {
            return Err("Use a positive resistance coefficient up to 0.01 per K".into());
        }
        if runs.len() != 6 {
            return Err("Compare held and switched loss at 100, 50 and 25 ms first".into());
        }
        let origin_ns = runs[0].settings.origin_ns;
        for (i, t) in runs.iter().enumerate() {
            let wanted = Settings {
                origin_ns,
                interval_ms: [100, 50, 25][i % 3],
                switch_off_ms: (i >= 3).then_some(350),
                ..Settings::default()
            };
            if t.settings != wanted {
                return Err(
                    "Start with 5 V, 2 A, 0.20 Ω for 1 s, ±0.001 J, 300 K, 10 J/K and ±0.001 K"
                        .into(),
                );
            }
            t.audit()?;
            if t.points.iter().any(|p| {
                p.external_k
                    .is_none_or(|k| !k.is_finite() || (k - p.native_k).abs() > wanted.tolerance_k)
            }) {
                return Err(format!(
                    "Run {} has a missing or out-of-tolerance temperature",
                    i + 1
                ));
            }
        }
        Ok(Self {
            alpha,
            held: runs[2].clone(),
            switched: runs[5].clone(),
        })
    }

    pub fn solve(&self) -> Result<Feedback, String> {
        let run = |t: &Trace| solve(t, self.alpha).map_err(|e| format!("Coupled network · {e:?}"));
        let answer = Feedback {
            alpha_per_k: self.alpha,
            held: run(&self.held)?,
            switched: run(&self.switched)?,
        };
        self.verify(&answer)?;
        Ok(answer)
    }

    /// Independent solution for this one current-driven insulated body.
    /// The reference clock stops accumulating heat exactly at switch off.
    pub fn verify(&self, result: &Feedback) -> Result<(), String> {
        for (record, trace) in [
            (&result.held, &self.held),
            (&result.switched, &self.switched),
        ] {
            let a = &trace.settings;
            let s = &a.source;
            if result.alpha_per_k != self.alpha || record.len() != trace.points.len() {
                return Err("Incomplete electrothermal feedback trace".into());
            }
            for (p, r) in record.iter().zip(&trace.points) {
                let t = r.at_ns - a.origin_ns;
                let active = a.switch_off_ms.map_or(t, |ms| t.min(ms * NS_MS));
                let amps = if a.switch_off_ms.is_some_and(|ms| t >= ms * NS_MS) {
                    0.
                } else {
                    s.current_a
                };
                let constant = s.current_a.powi(2) * s.loop_ohm / a.capacity_j_k;
                let rise = (constant * self.alpha * active as f64 * 1e-9).exp_m1() / self.alpha;
                let resistance = s.loop_ohm * (1. + self.alpha * (p.kelvin - a.initial_k));
                let close = |x: f64, y: f64, tol: f64| (x - y).abs() <= tol;
                if p.at_ns != r.at_ns
                    || !close(p.kelvin, a.initial_k + rise, 1e-7)
                    || !close(p.ohms, resistance, 1e-11)
                    || !close(p.rail_v, s.supply_v - amps * resistance, 1e-9)
                    || !close(p.watts, amps.powi(2) * resistance, 1e-9)
                    || !close(p.stored_j, (p.kelvin - a.initial_k) * a.capacity_j_k, 1e-9)
                    || !close(p.stored_j, rise * a.capacity_j_k, s.tolerance_j)
                {
                    return Err(format!(
                        "Review the joint electrothermal solution at {} ns",
                        r.at_ns
                    ));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub at_ns: u64,
    pub kelvin: f64,
    pub ohms: f64,
    pub rail_v: f64,
    pub watts: f64,
    pub stored_j: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feedback {
    pub alpha_per_k: f64,
    pub held: Vec<Sample>,
    pub switched: Vec<Sample>,
}

fn solve(trace: &Trace, alpha: f64) -> Result<Vec<Sample>, Error> {
    let a = &trace.settings;
    let s = &a.source;
    // Reference the positive terminal so that the two-terminal wire
    // law spans the load node and the reference. The body's across
    // variable is its rise above the initial temperature.
    let elements = [
        Element {
            id: 1,
            a: 0,
            b: 3,
            model: Model::Voltage { volts: s.supply_v },
        },
        Element {
            id: 2,
            a: 1,
            b: 3,
            model: Model::Current { amps: s.current_a },
        },
        Element {
            id: 3,
            a: 2,
            b: 0,
            model: Model::Capacitor {
                farads: a.capacity_j_k,
                initial_volts: 0.,
            },
        },
    ];
    let mut group = coupled::group(
        1,
        1,
        &elements,
        0,
        &[Coupling {
            driver: 1,
            receiver: 2,
            law: Law::Joule {
                ohms: s.loop_ohm,
                alpha,
            },
        }],
    )?;
    let mut points = Vec::with_capacity(trace.points.len());
    for p in &trace.points {
        let t = p.at_ns - a.origin_ns;
        if group.advance_to(t)?.reached_ns != t {
            return Err(Error::NonConverged);
        }
        if a.switch_off_ms.is_some_and(|off| t == off * NS_MS) {
            group.edit(group.revision(), 2, Model::Current { amps: 0. })?;
        }
        let rise = group.volts(2)?;
        let rail_v = group.volts(1)? - group.volts(3)?;
        let watts = -group.watts(1)? - group.watts(2)?;
        points.push(Sample {
            at_ns: p.at_ns,
            kelvin: a.initial_k + rise,
            ohms: s.loop_ohm * (1. + alpha * rise),
            rail_v,
            watts,
            stored_j: rise * a.capacity_j_k,
        });
    }
    Ok(points)
}
