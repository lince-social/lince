//! Native electrical replay. No model import, installation lookup or device
//! access. Both the stimulus and the checkpoint belong to this experiment.
use super::{
    Budget, Closure, DigitalEdge, Graph, Launched, NodeSpec, Refusal, Term, Trace, compile, to_vcd,
};
use crate::assembly_experiment::refusal_text;
use lince_kernel::{
    Activity, Stepping, Value, devices,
    master::{Authority, ClockCheckpoint, first_divergence},
    ports::{Data, DeviceId, End, Interface, Port},
};
use lince_network_solver::stepping::IdealLoad;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub budget: Budget,
    pub observed_j: f64,
    pub pulse_ns: Vec<u64>,
    pub csv: String,
    pub vcd: String,
    pub metadata: String,
    pub journal: Vec<String>,
    pub samples: usize,
    pub summary: String,
}

pub fn refusals(why: Vec<Refusal>) -> String {
    why.iter().map(refusal_text).collect::<Vec<_>>().join("\n")
}

const DC: DeviceId = DeviceId(1);
const PROBE: DeviceId = DeviceId(2);

fn end(device: DeviceId, port: u16) -> End {
    End { device, port }
}

fn launch(ohm: f64, revision: &str) -> Result<Launched, String> {
    let dc = IdealLoad::new(ohm).map_err(|e| format!("Loop · {e:?}"))?;
    let circuit = Interface::new(
        "Loop",
        vec![
            Port::input(0, "supply", Data::real("V")),
            Port::input(1, "current", Data::real("A")),
            Port::output(2, "rail", Data::real("V")),
            Port::output(3, "loss", Data::real("W")),
            Port::output(4, "supplied", Data::real("J")),
            Port::output(5, "delivered", Data::real("J")),
            Port::output(6, "dissipated", Data::real("J")),
        ],
        &[(0, 2), (1, 2), (0, 3), (1, 3)],
    )
    .map_err(|e| e.to_string())?;
    let probe = Interface::new(
        "Probe",
        vec![
            Port::input(0, "count", Data::Int),
            Port::output(1, "value", Data::Int),
        ],
        &[(0, 1)],
    )
    .map_err(|e| e.to_string())?;
    let graph = Graph {
        assembly: revision.into(),
        nodes: vec![
            NodeSpec::new(
                DC,
                "supply",
                Arc::new(circuit),
                &format!("ideal-loop/1/{ohm}"),
            ),
            NodeSpec::new(PROBE, "laboratory", Arc::new(probe), "counter/1"),
        ],
        edges: vec![],
    };
    let mut sensor = Activity::new("Laboratory", 64);
    let device = devices::counter().map_err(|e| e.to_string())?;
    let node = sensor
        .add("pulse", 1, Arc::new(device))
        .map_err(|e| e.to_string())?;
    for name in ["value", "count"] {
        let handle = sensor.end(node, name).map_err(|e| e.to_string())?;
        sensor.expose(handle, name).map_err(|e| e.to_string())?;
    }
    let mut adapters: BTreeMap<DeviceId, Box<dyn Stepping + Send>> = BTreeMap::new();
    adapters.insert(DC, Box::new(dc));
    adapters.insert(PROBE, Box::new(sensor));
    compile(&graph)
        .map_err(refusals)?
        .launch(&graph, adapters)
        .map_err(refusals)
}

/// Call at the last accepted instant. Keep the replay at that same instant,
/// so that the caller can also inspect individual adapter outputs.
pub fn compare(clock: &mut Authority, before: &ClockCheckpoint, until: u64) -> Result<(), String> {
    let journal = clock.journal().cloned().collect::<Vec<_>>();
    let samples = clock.samples().to_vec();
    let states = clock.master().state_hashes();
    clock.restore(before).map_err(|e| e.to_string())?;
    clock.advance_to(until).map_err(|e| e.to_string())?;
    if let Some(d) = first_divergence(&samples, clock.samples(), 0.) {
        return Err(d.line());
    }
    if samples != clock.samples() {
        return Err("The order of output samples changed on replay.".into());
    }
    let mut replay = clock.journal();
    for original in journal {
        if replay.next() != Some(&original) {
            return Err(format!("First different input · {}", original.line()));
        }
    }
    if let Some(extra) = replay.next() {
        return Err(format!("Unexpected replay input · {}", extra.line()));
    }
    if states != clock.master().state_hashes() {
        return Err("A domain state diverged despite matching samples.".into());
    }
    Ok(())
}

pub fn run(trace: Trace, revision: &str) -> Result<Report, String> {
    let last = trace.rows.last().ok_or("Missing input trace.")?.0;
    if trace.rows.first().is_none_or(|r| r.0 != 0)
        || last < 150
        || trace.rows.len() > 65536
        || trace.rows.windows(2).any(|w| w[0].0 >= w[1].0)
        || trace
            .rows
            .iter()
            .any(|r| r.1.len() != trace.columns.len() || !r.1.iter().all(|x| x.is_finite()))
        || trace.metadata.interpolation != super::Interpolation::Constant
    {
        return Err(
            "Use a finite, held trace from zero through at least 150 ns with increasing stamps."
                .into(),
        );
    }
    let column = |key: &str, unit: &str| {
        trace
            .columns
            .iter()
            .zip(&trace.units)
            .position(|(k, u)| k == key && u == unit)
            .ok_or_else(|| format!("Missing {key}_{unit}"))
    };
    let v = column("supply", "V")?;
    let i = column("current", "A")?;
    column("load", "V")?;
    let ohm = *trace
        .metadata
        .assumptions
        .get("loop_ohm")
        .ok_or("Missing loop resistance.")?;
    let tolerance = *trace
        .metadata
        .absolute_error
        .get("J")
        .ok_or("Missing energy tolerance.")?;
    let mut run = launch(ohm, revision)?;
    for (port, signal) in [
        (2, "rail"),
        (3, "loss"),
        (4, "supplied"),
        (5, "delivered"),
        (6, "dissipated"),
    ] {
        run.watch(end(DC, port), signal)
            .map_err(|e| e.to_string())?;
    }
    run.watch(end(PROBE, 1), "pulse edges")
        .map_err(|e| e.to_string())?;
    for (at, values) in &trace.rows {
        for (port, col, key) in [(0, v, "supply"), (1, i, "current")] {
            run.schedule(
                *at,
                &trace.metadata.source,
                end(DC, port),
                Value::Real(values[col]),
                key,
            )
            .map_err(|e| e.to_string())?;
        }
    }
    for (tick, level, edge) in [(4, 1, "rise"), (6, 0, "fall")] {
        run.schedule(25 * tick, "pulse", end(PROBE, 0), Value::Int(level), edge)
            .map_err(|e| e.to_string())?;
    }
    run.authority.advance_to(75).map_err(|e| e.to_string())?;
    let before = run.authority.checkpoint();
    run.authority.advance_to(last).map_err(|e| e.to_string())?;
    compare(&mut run.authority, &before, last)?;
    let edges: Vec<_> = run
        .authority
        .journal()
        .filter(|a| a.source == "pulse")
        .map(|a| DigitalEdge {
            signal: "pulse".into(),
            at_ns: a.stamp.time,
            high: a.value == Value::Int(1),
        })
        .collect();
    let pulse_ns = edges.iter().map(|e| e.at_ns).collect::<Vec<_>>();
    if pulse_ns != [100, 150]
        || !edges[0].high
        || edges[1].high
        || run.output(end(PROBE, 1)) != Some(Value::Int(2))
    {
        return Err(
            "Both Laboratory pulse edges must arrive at 100 and 150 ns across restore.".into(),
        );
    }
    let read = |port| {
        run.output(end(DC, port))
            .and_then(|v| v.as_real())
            .ok_or_else(|| format!("Missing energy on loop port {port}."))
    };
    let (supplied, delivered, loss) = (read(4)?, read(5)?, read(6)?);
    let budget = Budget {
        boundary: "DC supply to load terminals".into(),
        interval_s: (0., last as f64 * 1e-9),
        supplied: vec![Term::new("external supply", supplied, 0.)],
        work: vec![Term::new("load", delivered, 0.)],
        losses: vec![Term::new("loop", loss, 0.)],
        stored_change: vec![],
        into_thermal: vec![],
        thermal_inputs: vec![],
        numerical_tolerance_j: tolerance,
    };
    let checked = budget.check()?;
    if checked.closure != Closure::Numerical {
        return Err(checked.text());
    }
    let injected = trace
        .energy_j("supply", "current")
        .map_err(|e| e.to_string())?;
    let observed_j = trace
        .energy_j("load", "current")
        .map_err(|e| e.to_string())?;
    let error = delivered - observed_j;
    if ![injected, observed_j, error].iter().all(|v| v.is_finite())
        || (injected - supplied).abs() > tolerance
    {
        return Err(format!(
            "Recorded input {injected} J disagrees with the integrated supply {supplied} J."
        ));
    }
    let journal = run
        .authority
        .journal()
        .map(|a| a.line())
        .collect::<Vec<_>>();
    let samples = run.authority.samples().len();
    let source = &trace.metadata.source;
    let comparison = if error.abs() <= tolerance {
        "within bound"
    } else {
        "outside bound"
    };
    let summary = format!(
        "Native electrical replay · {source} input · external supply · {ohm} Ω loop\n{supplied:.8} J supplied · {delivered:.8} J delivered · {loss:.8} J dissipated\n{}\nTrace load {observed_j:.8} J · model minus trace {error:+.8} J · {comparison} · measurement uncertainty unspecified\nCheckpoint 75 ns · injected Laboratory pulse ↑100 ns ↓150 ns · {} ordered inputs and {samples} samples matched.",
        checked.text(),
        journal.len()
    );
    let mut meta: serde_json::Value =
        serde_json::from_slice(&trace.metadata.write()).map_err(|e| e.to_string())?;
    meta["project_revision"] = revision.into();
    meta["pulse_tick_ns"] = 25.into();
    meta["model"] = "native DC loop with an ideal current sink".into();
    meta["measurement_uncertainty_J"] = serde_json::Value::Null;
    meta["budget"] = serde_json::to_value(&budget).map_err(|e| e.to_string())?;
    meta["load_error_J"] = error.into();
    let metadata = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
    Ok(Report {
        budget,
        observed_j,
        pulse_ns,
        csv: String::from_utf8(trace.to_csv()).map_err(|e| e.to_string())?,
        vcd: String::from_utf8(to_vcd(&edges)).map_err(|e| e.to_string())?,
        metadata,
        journal,
        samples,
        summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        coupled::recipe::Stimulus,
        session::{Seed, Session},
    };

    #[test]
    fn coupled_replay() {
        let s = Session::new_project("Native without FMI", Seed::Assembly)
            .unwrap()
            .0;
        let report = run(Stimulus::default().input(&s).unwrap(), "assembly").unwrap();
        let b = &report.budget;
        for (got, want) in [
            (b.supplied[0].joules, 10.),
            (b.work[0].joules, 9.2),
            (b.losses[0].joules, 0.8),
        ] {
            assert!((got - want).abs() <= 0.001);
        }
        assert_eq!(report.pulse_ns, [100, 150]);
        assert!(report.vcd.contains("#100\n") && report.vcd.contains("#150\n"));
        assert!(
            report
                .csv
                .starts_with("time_ns,supply_V,current_A,load_V\n")
        );
        let mut duplicate = b.clone();
        duplicate.thermal_inputs.push("loop".into());
        duplicate
            .stored_change
            .push(Term::new("wire heat", 0.8, 0.));
        assert!(duplicate.check().unwrap_err().contains("counted twice"));
        duplicate.into_thermal.push("loop".into());
        assert_eq!(duplicate.check().unwrap().closure, Closure::Numerical);
    }
    #[test]
    fn a_changed_load_interval_is_integrated_and_observation_error_survives_replay() {
        let s = Session::new_project("Variable load", Seed::Assembly)
            .unwrap()
            .0;
        let mut trace = Stimulus::default().input(&s).unwrap();
        trace.rows.insert(1, (250_000_000, vec![5., 1., 4.7]));
        let result = run(trace, "b").unwrap();
        // Quarter second at 10 W, then three quarters at 5 W.
        assert!((result.budget.supplied[0].joules - 6.25).abs() < 1e-9);
        assert!((result.budget.losses[0].joules - 0.35).abs() < 1e-9);
        assert!(result.summary.contains("outside bound"));
    }
}
