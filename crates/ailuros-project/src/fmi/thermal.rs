//! Insulated housing comparison driven by the Coupled experiment's own
//! ideal source or retained recording. Loss is solved once, then replayed
//! identically into independent thermal solvers with left-held power.
pub mod feedback;

use super::{Binding, Causality, Fmu, FmuDomain, Port, Sign};
use crate::{
    ProjectId,
    coupled::recipe::Stimulus,
    objects::{Discipline, ObjectKey, ObjectRef},
    session::Session,
};
use lince_kernel::{Stepping, Value};
use lince_network_solver::{stepping::IdealLoad, thermal_model};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const NS_MS: u64 = 1_000_000;
pub const MAX_POINTS: usize = 8192;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub source: Stimulus,
    pub initial_k: f64,
    pub capacity_j_k: f64,
    pub tolerance_k: f64,
    pub origin_ns: u64,
    pub interval_ms: u64,
    pub switch_off_ms: Option<u64>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            source: Stimulus::default(),
            initial_k: 300.,
            capacity_j_k: 10.,
            tolerance_k: 0.001,
            origin_ns: 0,
            interval_ms: 100,
            switch_off_ms: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub power: String,
    pub temperature: String,
    pub parameters: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub at_ns: u64,
    /// Power held from this instant to the next. No input follows the last point.
    pub watts: Option<f64>,
    pub dissipated_j: f64,
    pub native_k: f64,
    pub external_k: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    pub settings: Settings,
    pub points: Vec<Point>,
}

fn number(domain: &dyn Stepping, port: u16) -> Result<f64, String> {
    domain
        .output(port)
        .and_then(Value::as_real)
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("{} · missing or nonfinite output {port}", domain.name()))
}

impl Settings {
    /// Generate the native reference independently of FMU availability.
    pub fn reference(&self, s: &Session) -> Result<Trace, String> {
        let trace = self.source.input(s)?;
        let v = trace
            .columns
            .iter()
            .position(|p| p == "supply")
            .ok_or("Missing supply_V")?;
        let i = trace
            .columns
            .iter()
            .position(|p| p == "current")
            .ok_or("Missing current_A")?;
        let end = trace.rows.last().ok_or("Empty stimulus")?.0;
        let step = self
            .interval_ms
            .checked_mul(NS_MS)
            .filter(|&v| v > 0)
            .ok_or("Use a positive communication interval in whole milliseconds")?;
        if end == 0
            || end / step >= MAX_POINTS as u64
            || trace.rows.len() > MAX_POINTS
            || self.origin_ns.checked_add(end).is_none()
            || !self.tolerance_k.is_finite()
            || self.tolerance_k <= 0.
        {
            return Err(format!(
                "Use a positive tolerance and up to {MAX_POINTS} representable instants"
            ));
        }
        let off = self
            .switch_off_ms
            .map(|ms| {
                ms.checked_mul(NS_MS)
                    .filter(|&ns| ns > 0 && ns < end)
                    .ok_or("Switch off strictly inside the run")
            })
            .transpose()?;
        let mut times = (0..=end / step).map(|n| n * step).collect::<BTreeSet<_>>();
        times.extend(trace.rows.iter().map(|r| r.0));
        times.extend(off);
        if times.len() > MAX_POINTS || times.iter().any(|ns| ns % NS_MS != 0) {
            return Err(format!(
                "Use at most {MAX_POINTS} communication points on whole milliseconds. Edges are never rounded."
            ));
        }
        let mut model =
            IdealLoad::new(self.source.loop_ohm).map_err(|e| format!("Loop · {e:?}"))?;
        let mut heat = thermal_model::project(&[self.initial_k; 3], self.capacity_j_k, 0., 0.)?;
        let mut points = Vec::with_capacity(times.len());
        let mut previous = 0;
        let mut power = 0.;
        let mut row = 0;
        for t in times {
            if t > previous {
                if model.advance_to(t).reached != t || model.advance_failure().is_some() {
                    return Err("The native loop did not reach the requested time".into());
                }
                heat = heat.held(previous, t, 0., self.initial_k, power)?;
            }
            let dissipated_j = number(&model, 6)?;
            let supplied = number(&model, 4)?;
            let delivered = number(&model, 5)?;
            let stored = (heat.kelvin - self.initial_k) * self.capacity_j_k;
            if !stored.is_finite()
                || (stored - dissipated_j).abs() > self.source.tolerance_j
                || (supplied - delivered - dissipated_j).abs() > self.source.tolerance_j
            {
                return Err(format!(
                    "Electrical and thermal energy do not balance at {t} ns"
                ));
            }
            if t < end {
                while trace.rows[row + 1].0 <= t {
                    row += 1
                }
                let values = &trace.rows[row].1;
                let amps = if off.is_some_and(|at| t >= at) {
                    0.
                } else {
                    values[i]
                };
                for (port, x) in [(3, values[v]), (2, amps)] {
                    model
                        .set_input(port, Value::Real(x))
                        .map_err(|e| format!("Input at {t} ns · {e:?}"))?;
                }
                power = number(&model, 1)?;
                if power < 0. {
                    return Err("Loss must be a nonnegative input to the body".into());
                }
            }
            points.push(Point {
                at_ns: self.origin_ns + t,
                watts: (t < end).then_some(power),
                dissipated_j,
                native_k: heat.kelvin,
                external_k: None,
            });
            previous = t;
        }
        Ok(Trace {
            settings: self.clone(),
            points,
        })
    }
}

impl Trace {
    pub fn schedule(&self) -> Result<Vec<u64>, String> {
        if !(2..=MAX_POINTS).contains(&self.points.len())
            || self.points[0].at_ns != self.settings.origin_ns
            || self.points.windows(2).any(|p| p[0].at_ns >= p[1].at_ns)
        {
            return Err("The thermal schedule must start at the origin and increase".into());
        }
        self.points
            .iter()
            .map(|p| {
                let dt = p.at_ns - self.settings.origin_ns;
                if dt % NS_MS != 0 {
                    return Err(
                        "A thermal communication point is not on a whole millisecond".into(),
                    );
                }
                Ok(dt / NS_MS)
            })
            .collect()
    }
    /// Recheck the entire retained trajectory. A matching endpoint must
    /// not cover a missing edge, a later change of load or a second heat input.
    pub fn audit(&self) -> Result<(), String> {
        let times = self.schedule()?;
        let a = &self.settings;
        let end = *times.last().ok_or("Missing final sample")?;
        if a.interval_ms == 0
            || end / a.interval_ms >= MAX_POINTS as u64
            || !a.source.tolerance_j.is_finite()
            || a.source.tolerance_j <= 0.
            || !a.capacity_j_k.is_finite()
            || a.capacity_j_k <= 0.
            || !a.initial_k.is_finite()
            || a.tolerance_k <= 0.
            || !a.tolerance_k.is_finite()
            || a.switch_off_ms
                .is_some_and(|off| off == 0 || off >= end || times.binary_search(&off).is_err())
        {
            return Err("The saved schedule or the exact switch boundary is missing".into());
        }
        if a.source.recording.is_none() {
            let end_ns = (a.source.seconds * 1e9).round() as u64;
            let mut expected = (0..=end / a.interval_ms)
                .map(|k| k * a.interval_ms)
                .collect::<BTreeSet<_>>();
            expected.insert(end);
            expected.extend(a.switch_off_ms);
            if end * NS_MS != end_ns || !expected.into_iter().eq(times.iter().copied()) {
                return Err("The saved schedule does not reproduce the held load".into());
            }
        }
        let mut energy = 0.;
        for (i, p) in self.points.iter().enumerate() {
            if !p.dissipated_j.is_finite()
                || (p.dissipated_j - energy).abs() > a.source.tolerance_j
                || !p.native_k.is_finite()
                || (p.native_k - (a.initial_k + energy / a.capacity_j_k)).abs() > 1e-8
                || p.watts.is_some() != (i + 1 < times.len())
            {
                return Err(format!("Inspect thermal energy at {} ns", p.at_ns));
            }
            if let Some(watts) = p.watts {
                let off = a.switch_off_ms.is_some_and(|at| times[i] >= at);
                let ideal = a.source.current_a.powi(2) * a.source.loop_ohm;
                if !watts.is_finite()
                    || watts < 0.
                    || (off && watts != 0.)
                    || (!off
                        && a.source.recording.is_none()
                        && (!ideal.is_finite() || (ideal - watts).abs() > 1e-9 * (1. + watts)))
                {
                    return Err(format!("Inspect the held loss at {} ns", p.at_ns));
                }
                energy += watts * ((times[i + 1] - times[i]) as f64 * 1e-3);
                if !energy.is_finite() {
                    return Err("Invalid integrated loss".into());
                }
            }
        }
        Ok(())
    }

    pub fn connect(
        &self,
        project: &ProjectId,
        id: &str,
        model: &Fmu,
        map: &Mapping,
    ) -> Result<Binding, String> {
        if !model.runnable() || model.kind != super::FmuKind::CoSimulation {
            return Err(format!(
                "{} cannot run Co-Simulation · {}",
                model.id,
                model.unsupported.join(" · ")
            ));
        }
        if model.capabilities.might_return_early {
            return Err("This recorded-input comparison needs every requested communication point. Select a model without unprompted early return.".into());
        }
        if map.power.is_empty() || map.temperature.is_empty() || map.power == map.temperature {
            return Err("Choose distinct scalar power and temperature variables".into());
        }
        let mut ports = BTreeMap::new();
        for (name, port, unit, causality, sign) in [
            (&map.power, "loss", "W", Causality::Input, Sign::IntoModel),
            (
                &map.temperature,
                "temperature",
                "K",
                Causality::Output,
                Sign::OutOfModel,
            ),
        ] {
            let object = ObjectRef::new(
                project.clone(),
                Vec::new(),
                Discipline::Experiments,
                ObjectKey::Port {
                    occurrence: format!("housing-{id}"),
                    port: port.to_owned(),
                },
            )
            .map_err(|e| e.to_string())?;
            ports.insert(
                name.clone(),
                Port {
                    object,
                    unit: unit.into(),
                    causality,
                    sign,
                },
            );
        }
        let mut binding = super::bind(model, &ports).map_err(|why| {
            why.into_iter()
                .map(|e| e.reason)
                .collect::<Vec<_>>()
                .join(" · ")
        })?;
        if binding.inputs != [map.power.clone()] || binding.outputs != [map.temperature.clone()] {
            return Err("Connect the W input and K output in their declared directions".into());
        }
        for (name, &value) in &map.parameters {
            if !value.is_finite()
                || model
                    .variable(name)
                    .is_none_or(|v| v.causality != Causality::Parameter || !v.admits(value))
            {
                return Err(format!(
                    "Choose a Float64 parameter within its declared range · {name}"
                ));
            }
        }
        self.audit()?;
        let power = model.variable(&map.power).ok_or("Missing power input")?;
        let body = model
            .variable(&map.temperature)
            .ok_or("Missing temperature output")?;
        if !body.admits(self.settings.initial_k)
            || self
                .points
                .iter()
                .filter_map(|p| p.watts)
                .any(|value| !power.admits(value))
        {
            return Err(
                "Check the initial temperature and power history against the FMU variable bounds"
                    .into(),
            );
        }
        let schedule = self.schedule()?;
        let proposed = super::schedule(
            self.settings.interval_ms,
            &schedule,
            *schedule.last().ok_or("Missing end time")?,
            model,
        )
        .map_err(|e| e.to_string())?;
        if proposed != schedule {
            return Err("A communication point is missing".into());
        }
        binding.initial_inputs.insert(
            map.power.clone(),
            self.points[0].watts.ok_or("Missing initial wire loss")?,
        );
        binding.origin_ns = self.settings.origin_ns.into();
        binding.schedule_ms = schedule;
        binding.communication_points(model).map_err(|e|e.to_string())?;
        Ok(binding)
    }

    /// This one-way comparison uses a complete input recording, so the
    /// native experiment never needs to roll back for a missing FMU.
    pub fn compare(
        mut self,
        domain: &mut FmuDomain,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, String> {
        self.audit()?;
        // The electrical recording is frozen. Initialize a fresh native capacity
        // beside the initialized worker, then take each step on both clocks.
        let mut native = thermal_model::project(
            &[self.settings.initial_k; 3],
            self.settings.capacity_j_k,
            0.,
            0.,
        )?;
        if domain.now() != self.settings.origin_ns
            || (number(domain, 1)? - native.kelvin).abs() > self.settings.tolerance_k
        {
            return Err(format!(
                "Initialize both bodies at {} K before stepping",
                self.settings.initial_k
            ));
        }
        let mut previous = None;
        let mut at = self.settings.origin_ns;
        for p in &mut self.points {
            if cancelled() {
                return Err("Comparison cancelled".into());
            }
            if let Some(watts) = previous {
                domain
                    .set_input(0, Value::Real(watts))
                    .map_err(|e| format!("Power input · {e:?}"))?;
                native = native.held(at, p.at_ns, 0., self.settings.initial_k, watts)?;
                let advanced = domain.advance_to(p.at_ns);
                if let Some(reason) = domain.advance_failure() {
                    return Err(reason);
                }
                if advanced.reached != p.at_ns || domain.early_return().is_some() {
                    return Err(format!(
                        "Thermal replay stopped at {} ns before the agreed {} ns boundary",
                        advanced.reached, p.at_ns
                    ));
                }
            }
            if (p.native_k - native.kelvin).abs() > 1e-9 {
                return Err("The frozen input no longer reproduces the native reference".into());
            }
            at = p.at_ns;
            p.native_k = native.kelvin;
            if domain.now() != p.at_ns {
                return Err(format!("No external result at {} ns", p.at_ns));
            }
            let temperature = number(domain, 1)?;
            if temperature < 0. {
                return Err("External temperature below zero kelvin".into());
            }
            p.external_k = Some(temperature);
            previous = p.watts;
        }
        domain.finish()?;
        if cancelled() {
            return Err("Comparison cancelled".into());
        }
        Ok(self)
    }
}
