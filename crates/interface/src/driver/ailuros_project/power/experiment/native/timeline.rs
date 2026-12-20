//! Timeline and inspector for one assembly. Input order, signal changes
//! and timing evidence survive reopening independently of solver state.
use super::{
    Config,
    models::{self, Model, Plan},
};
use lince_ailuros_project::coupled::{Compiled, Launched, replay};
use lince_kernel::{
    Causality, Ty, Value,
    master::{Authority, wall_clock},
    ports::{Direction, End},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Results {
    summary: String,
    detail: Vec<String>,
    marks: String,
    pub(super) complete: bool,
    pub(super) reached: u64,
    mappings: Vec<String>,
    timing: Vec<String>,
    inputs: Vec<String>,
    changes: Vec<Change>,
    // A watched value is recorded only when it changes. Keep the actual
    // communication points to distinguish flat intervals from missing data.
    boundaries: Vec<u64>,
    withdrawn: BTreeMap<String, u64>,
    incidents: Vec<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    ns: u64,
    micro: u32,
    source: u32,
    name: String,
    value: String,
    kind: Encoding,
    diagnostic: bool,
}
#[derive(Serialize, Deserialize, Clone, Copy)]
enum Encoding {
    Real,
    Int,
    Bool,
}
impl Change {
    fn sample(&self) -> Result<lince_kernel::master::Sample, String> {
        let ty = match self.kind {
            Encoding::Bool => Ty::Bool,
            Encoding::Int => Ty::Int,
            Encoding::Real => Ty::real(lince_kernel::Dim::NONE),
        };
        Ok(lince_kernel::master::Sample {
            stamp: lince_kernel::Stamp::new(self.ns, self.micro, self.source),
            signal: self.name.clone(),
            value: value(ty, &self.value)?,
        })
    }

    fn line(&self) -> String {
        format!(
            "{} ns · µ{} · source {} · {} = {}",
            self.ns, self.micro, self.source, self.name, self.value
        )
    }
}
impl Results {
    pub(super) fn duty(&self, end: u64, name: &str, unit: &str) -> Result<Vec<(f64, f64)>, String> {
        if !self.complete || self.reached != end || end == 0 || !matches!(unit, "W" | "J") {
            return Err("Use a complete experiment and a W or cumulative J output.".into());
        }
        if let Some(since) = self.withdrawn.get(name) {
            return Err(format!("{name} is unavailable from {since} ns."));
        }
        let mut samples = BTreeMap::new();
        let mut prior = None;
        for c in self.changes.iter().filter(|c| c.name == name && !c.diagnostic) {
            let key = (c.ns, c.micro, c.source);
            if prior.is_some_and(|p| p > key) || c.ns > end || !matches!(c.kind, Encoding::Real) {
                return Err("Review the assembly clock sample order and type.".into());
            }
            prior = Some(key);
            // Only the final microstep has a nonzero duration.
            let v = c.value.parse::<f64>().map_err(|_| "Invalid port sample.")?;
            if !v.is_finite() { return Err("Non-finite clock output.".into()) }
            samples.insert(c.ns, v);
        }
        let mut level = *samples.get(&0).ok_or("Record the output from time zero.")?;
        if unit == "J" {
            if self.boundaries.first() != Some(&0) || self.boundaries.last() != Some(&end)
                || self.boundaries.windows(2).any(|p| p[0] >= p[1])
            {
                return Err("A cumulative energy trace needs the full ordered clock interval.".into());
            }
            // A change-only journal omits flat readings, including the
            // reading at the end of an idle period before a new load.
            for &at in &self.boundaries {
                if let Some((_, &held)) = samples.range(..=at).next_back() {
                    samples.entry(at).or_insert(held);
                }
            }
        }
        let mut start = 0;
        let mut result = Vec::new();
        for (ns, next) in samples.into_iter().skip(1) {
            let watts = if unit == "J" { (next - level) * 1e9 / (ns - start) as f64 } else { level };
            if !watts.is_finite() {
                return Err(format!("The mean power of {name} exceeds numeric range at {ns} ns."));
            }
            result.push((ns as f64 * 1e-9, watts));
            level = next;
            start = ns;
        }
        if start < end {
            if unit == "J" {
                return Err("A cumulative energy trace needs a reading at the end.".into());
            }
            result.push((end as f64 * 1e-9, level));
        }
        Ok(result)
    }

    pub fn require_same(&self, prior: &Self) -> Result<(), String> {
        let signals = |r: &Results| {
            r.changes
                .iter()
                .filter(|c| !c.diagnostic)
                .map(Change::sample)
                .collect::<Result<Vec<_>, _>>()
        };
        if self.complete
            && prior.complete
            && self.reached == prior.reached
            && self.inputs == prior.inputs
            && self.boundaries == prior.boundaries
            && self.withdrawn == prior.withdrawn
            && signals(self)? == signals(prior)?
        {
            return Ok(());
        }
        Err("The prior run has different inputs, samples or end time. Restart explicitly.".into())
    }
    pub fn compare(&self, other: &Self) -> Result<String, String> {
        if !self.complete || !other.complete || self.reached != other.reached {
            return Err("Compare two completed clock runs covering the same interval.".into());
        }
        let mut common = self.withdrawn.clone();
        for (signal, &since) in &other.withdrawn {
            common.entry(signal.clone()).and_modify(|t| *t = (*t).min(since)).or_insert(since);
        }
        let samples = |r: &Self| {
            r.changes
                .iter()
                .filter(|c| !c.diagnostic && common.get(&c.name).is_none_or(|&t| c.ns < t))
                .map(Change::sample)
                .collect::<Result<Vec<_>, _>>()
        };
        let first = lince_kernel::master::first_divergence(&samples(self)?, &samples(other)?, 0.);
        let signals = first
            .map(|d| d.line())
            .unwrap_or_else(|| "All comparable outputs agree at their recorded instants.".into());
        let inputs = if self.inputs == other.inputs {
            "Matched input journal".into()
        } else {
            let i = self
                .inputs
                .iter()
                .zip(&other.inputs)
                .take_while(|(a, b)| a == b)
                .count();
            format!(
                "First input change at row {} · {} versus {}",
                i + 1,
                self.inputs.get(i).map_or("absent", String::as_str),
                other.inputs.get(i).map_or("absent", String::as_str)
            )
        };
        let gaps = common.iter().map(|(signal, at)| {
            format!("\n{signal} unavailable for comparison from {at} ns.")
        }).collect::<String>();
        Ok(format!(
            "{}\nCompared with {}\n{signals}{gaps}\n{inputs}\nUse timing for device resolution and incidents for missed wall deadlines.",
            self.marks, other.marks
        ))
    }

    pub fn inspect(&self, q: &str) -> Result<String, String> {
        self.read(q)
            .map(|report| format!("{}\n{report}", self.marks))
    }
    fn read(&self, q: &str) -> Result<String, String> {
        let (key, offset) = q
            .rsplit_once(' ')
            .and_then(|(name, n)| Some((name, n.parse::<usize>().ok()?)))
            .unwrap_or((q, 1));
        if offset == 0 {
            return Err("Rows begin at 1.".into());
        }
        let rows = match key {
            "" | "summary" => return Ok(self.summary.clone()),
            "detail" => &self.detail,
            "ports" => &self.mappings,
            "timing" => &self.timing,
            "inputs" => &self.inputs,
            "incidents" => &self.incidents,
            _ => {
                let entries = self
                    .changes
                    .iter()
                    .filter(|c| key == "changes" || c.name == key);
                let count = entries.clone().count();
                if count == 0 && key != "changes" {
                    return Err("Choose ports, timing, inputs, changes, incidents or an output named in ports.".into());
                }
                return Ok(page(
                    entries.skip(offset - 1).take(18).map(Change::line),
                    count,
                    offset,
                ));
            }
        };
        Ok(page(
            rows.iter().skip(offset - 1).take(18).cloned(),
            rows.len(),
            offset,
        ))
    }
}
fn page(rows: impl Iterator<Item = String>, count: usize, start: usize) -> String {
    let mut lines = vec![format!("{count} rows")];
    lines.extend(
        rows.enumerate()
            .map(|(i, s)| format!("{} · {s}", i + start)),
    );
    lines.join("\n")
}

fn value(ty: Ty, word: &str) -> Result<Value, String> {
    let wrong = || format!("Cannot inject {word} into {ty}.");
    match ty {
        Ty::Int => word.parse().map(Value::Int).map_err(|_| wrong()),
        Ty::Real { .. } => word
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .map(Value::Real)
            .ok_or_else(wrong),
        Ty::Bool => match word {
            "1" | "true" => Ok(Value::Bool(true)),
            "0" | "false" => Ok(Value::Bool(false)),
            _ => Err(wrong()),
        },
    }
}

fn schedule(
    plan: &Plan,
    c: &Config,
    compiled: &Compiled,
    run: &mut Launched,
) -> Result<Vec<String>, String> {
    let mut mappings = Vec::new();
    let mut written = BTreeSet::new();
    for node in &plan.graph.nodes {
        let d = run.domains[&node.device];
        let model = &plan.models[&node.device];
        let solver = run.authority.master().domain(d).ok_or("Missing solver.")?;
        mappings.push(format!("{} → domain {d} · {}", node.name, solver.name()));
        let locals = solver.ports().to_vec();
        for p in &node.interface.ports {
            let end = End {
                device: node.device,
                port: p.id,
            };
            let label = format!("{}.{}", node.name, p.name);
            if p.direction == Direction::Terminal {
                let n = compiled
                    .nodes
                    .iter()
                    .position(|n| n.ends.contains(&end))
                    .ok_or_else(|| format!("{label} has no physical node."))?;
                mappings.push(format!(
                    "{label} → node {} · positive current enters the component",
                    n + 1
                ));
                continue;
            }
            let index = run.ports[&end].1;
            mappings.push(format!(
                "{label} → {} · local {index} · {:?} · {}",
                plan.name(node, p.id),
                p.direction,
                locals[index as usize].ty
            ));
            if p.direction == Direction::Out {
                run.watch(end, &label).map_err(|e| e.to_string())?;
            }
        }
        let mut schedule_local =
            |key: &str, source: &str, times: &[(u64, Value)]| -> Result<(), String> {
                let i = locals
                    .iter()
                    .position(|p| p.name == key && p.causality == Causality::Input)
                    .ok_or_else(|| format!("Missing input {key}."))? as u16;
                if run
                    .ports
                    .iter()
                    .any(|(end, &pair)| pair == (d, i) && compiled.writers.contains_key(end))
                {
                    if matches!(model, Model::Loop) {
                        return Ok(());
                    }
                    return Err(format!("{}.{} already has a writer.", node.name, key));
                }
                let id = run.authority.source(source);
                written.insert((d, i));
                let name = format!("{}.{}", node.name, key);
                for &(at, v) in times.iter().filter(|(t, _)| *t <= c.until) {
                    run.authority
                        .schedule(at, id, d, i, v, &name)
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            };
        match model {
            Model::Loop => {
                if plan.trace.rows.last().is_none_or(|r| r.0 < c.until) {
                    return Err("The experiment ends after its saved supply trace.".into());
                }
                for key in ["supply", "current"] {
                    let col = plan
                        .trace
                        .columns
                        .iter()
                        .position(|p| p == key)
                        .ok_or("Missing electrical stimulus column.")?;
                    let times = plan
                        .trace
                        .rows
                        .iter()
                        .map(|(t, row)| (*t, Value::Real(row[col])))
                        .collect::<Vec<_>>();
                    schedule_local(key, &plan.trace.metadata.source, &times)?;
                }
            }
            Model::Frames(times) if !times.is_empty() => {
                if times[0].0 > c.until {
                    return Err(format!(
                        "No recorded frame reaches {} before the end.",
                        node.name
                    ));
                }
                let arrivals = times
                    .iter()
                    .map(|&(t, stamp)| (t, Value::Int(stamp)))
                    .collect::<Vec<_>>();
                schedule_local("capture", "recorded frame timestamps", &arrivals)?;
            }
            _ => (),
        }
    }
    for spec in models::instructions(&c.events) {
        let parts = spec.split_whitespace().collect::<Vec<_>>();
        let (name, words) = match parts.as_slice() {
            ["pulse", name] => (*name, vec![(100, "1"), (150, "0")]),
            [time, name, word] => (
                *name,
                vec![(
                    time.parse::<u64>()
                        .map_err(|_| "Use an integer input time in ns.")?,
                    *word,
                )],
            ),
            _ => {
                return Err(format!(
                    "Use time_ns key.port value or pulse key.port · {spec}"
                ));
            }
        };
        let end = models::endpoint(&plan.graph, name)?;
        let pair = *run
            .ports
            .get(&end)
            .ok_or_else(|| format!("{name} is not a signal input."))?;
        if written.contains(&pair) {
            return Err(format!("{name} already has a retained input."));
        }
        let ty = run
            .authority
            .master()
            .domain(pair.0)
            .and_then(|d| d.ports().get(pair.1 as usize))
            .ok_or("Missing input port.")?
            .ty;
        for (t, word) in words {
            if t > c.until {
                return Err(format!("{name} at {t} ns follows the experiment end."));
            }
            run.schedule(t, "injected", end, value(ty, word)?, name)
                .map_err(|e| format!("{name} · {e}"))?;
        }
    }
    if run.authority.pending().count() > 150_000 {
        return Err("Choose at most 150000 scheduled inputs.".into());
    }
    Ok(mappings)
}

/// Bound work as well as end time. In particular, a delayed feedback
/// oscillator can have a nanosecond period in a day-long study.
fn through(clock: &mut Authority, target: u64, boundaries: &mut Vec<u64>) -> Result<(), String> {
    loop {
        let pending = clock.pending().next().map(|p| p.0.time);
        let due = clock.master().next_due();
        let t = pending
            .into_iter()
            .chain(due)
            .min()
            .unwrap_or(target)
            .min(target);
        if boundaries.len() > 250_000 || clock.samples().len() > 150_000 {
            return Err(format!(
                "Clock budget reached at {} ns. Shorten the interval.",
                clock.now()
            ));
        }
        clock.advance_to(t).map_err(|e| e.to_string())?;
        if boundaries.last() != Some(&t) {
            boundaries.push(t);
        }
        if t == target {
            return Ok(());
        }
    }
}

pub(super) fn run(plan: Plan, c: &Config) -> Result<Results, String> {
    with_detail(plan, c, None)
}
pub(super) fn with_detail(
    mut plan: Plan,
    c: &Config,
    choice: Option<&super::choices::Choice>,
) -> Result<Results, String> {
    let (compiled, mut run) = plan.launch(choice)?;
    let mappings = schedule(&plan, c, &compiled, &mut run)?;
    if let Some(choice) = choice {
        choice.schedule(&mut run)?;
    }
    if c.paced {
        run.authority.real_time(wall_clock())
    }
    let mut boundaries = vec![0];
    let mut incidents = vec![];
    let replayed = (|| -> Result<(), String> {
        through(&mut run.authority, c.boundary, &mut boundaries)?;
        let saved = run.authority.checkpoint();
        through(&mut run.authority, c.until, &mut boundaries)?;
        replay::compare(&mut run.authority, &saved, c.until)
    })();
    let complete = replayed.is_ok();
    let outcome = match replayed {
        Ok(()) => format!(
            "Replay from {} ns matched all events, samples and states.",
            c.boundary
        ),
        Err(reason) => {
            incidents.push(reason.clone());
            format!("Incomplete or divergent run · {reason}")
        }
    };
    incidents.extend(run.authority.incidents().iter().map(|i| i.line()));
    let times = run.device_times();
    let mut timing = plan
        .graph
        .nodes
        .iter()
        .filter_map(|n| Some(format!("{} · {}", n.name, times.get(&n.device)?.line())))
        .collect::<Vec<_>>();
    timing.extend(
        run.timing(&compiled.order, c.difference)
            .map_err(|e| e.to_string())?
            .lines(),
    );
    if plan
        .models
        .values()
        .any(|m| matches!(m, Model::Firmware(..)))
    {
        timing.push("RV32I uses a 25 ns Laboratory quantum. cycles reports retired instructions. Waits occupy time without retiring instructions. Physical board timing is unmeasured.".into())
    }
    if plan
        .models
        .values()
        .any(|m| matches!(m,Model::Frames(f) if !f.is_empty()))
    {
        timing.push("Recorded capture times resolve milliseconds. Each session starts at its first retained capture. Age is the delay before injection. Different sessions have no measured common origin.".into())
    }
    let detail = if let Some(choice) = choice {
        choice.report(&run)?
    } else {
        vec!["Running the explicitly selected assembly models.".into()]
    };
    let withdrawn = choice.map(|c| c.withdrawn(run.authority.now())).unwrap_or_default();
    let unavailable = withdrawn.iter().map(|(signal, at)| {
        format!("\n{signal} unavailable from {at} ns")
    }).collect::<String>();
    let marks = format!(
        "{} input · external power · injected events · hypothetical material data · {}{unavailable}",
        plan.trace.metadata.source,
        detail.first().map_or("no override", String::as_str)
    );
    let inputs = run
        .authority
        .journal()
        .map(|e| e.line())
        .collect::<Vec<_>>();
    let changes = run
        .authority
        .samples()
        .iter()
        .map(|s| Change {
            ns: s.stamp.time,
            micro: s.stamp.micro,
            source: s.stamp.source,
            diagnostic: choice.is_some_and(|c| c.diagnostic(&s.signal)),
            name: s.signal.clone(),
            kind: match s.value {
                Value::Bool(_) => Encoding::Bool,
                Value::Real(_) => Encoding::Real,
                Value::Int(_) => Encoding::Int,
            },
            value: s.value.to_string(),
        })
        .collect::<Vec<_>>();
    let final_readings = changes
        .iter()
        .filter(|r| choice.is_none_or(|c| !c.lost(&r.name, run.authority.now())))
        .map(|r| (&r.name, &r.value))
        .collect::<BTreeMap<_, _>>()
        .into_iter()
        .take(15)
        .map(|(n, v)| format!("{n} = {v}"))
        .collect::<Vec<_>>();
    let wall = if c.paced {
        "Wall timing recorded"
    } else {
        "Virtual time · no wall timing claim"
    };
    let summary = format!(
        "{} ns · {} devices · {} ordered inputs · {} changes\n{outcome}\n{wall} · {} incidents\n{}\nInjected signals and external supply are simulation inputs. Material and body parameters are assumptions.",
        run.authority.now(),
        plan.graph.nodes.len(),
        inputs.len(),
        changes.len(),
        incidents.len(),
        final_readings.join("\n")
    );
    Ok(Results {
        detail,
        marks,
        complete,
        reached: run.authority.now(),
        summary,
        mappings,
        timing,
        inputs,
        changes,
        boundaries,
        withdrawn,
        incidents,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::{
        coupled::{Edge, Graph, NodeSpec, recipe::Stimulus},
        session::{Seed, Session},
    };
    use lince_kernel::ports::{Data, DeviceId, Interface, Port};
    use std::sync::Arc;
    fn setup(nodes: Vec<NodeSpec>, links: Vec<Edge>, models: Vec<Model>) -> (Plan, Config) {
        let project = Session::new_project("Clock", Seed::Assembly).unwrap().0;
        (
            Plan {
                trace: Stimulus::default().input(&project).unwrap(),
                names: BTreeMap::new(),
                models: nodes.iter().map(|n| n.device).zip(models).collect(),
                graph: Graph {
                    assembly: "fixture".into(),
                    nodes,
                    edges: links,
                },
            },
            Config {
                recipe: "test".into(),
                models: String::new(),
                ports: String::new(),
                events: String::new(),
                until: 1_000_000,
                boundary: 75,
                difference: 50,
                paced: false,
            },
        )
    }
    fn node(id: u32, name: &str, ports: Vec<Port>) -> NodeSpec {
        NodeSpec::new(
            DeviceId(id),
            name,
            Arc::new(Interface::new(name, ports, &[]).unwrap()),
            "source",
        )
    }
    fn edge(a: u32, i: u16, b: u32, j: u16, u: &str) -> Edge {
        Edge::new(
            End {
                device: DeviceId(a),
                port: i,
            },
            End {
                device: DeviceId(b),
                port: j,
            },
            u,
            0,
        )
    }
    #[test]
    fn cumulative_energy_keeps_idle_intervals_before_and_after_a_load() {
        let supply = node(1, "source", vec![Port::output(4, "supplied", Data::real("J"))]);
        let (mut plan, mut c) = setup(vec![supply], vec![], vec![Model::Loop]);
        c.until = 1_000_000_000;
        c.boundary = 200_000_000;
        plan.trace.rows = vec![
            (0, vec![5., 0., 5.]),
            (200_000_000, vec![5., 2., 4.6]),
            (600_000_000, vec![5., 0., 5.]),
            (c.until, vec![5., 0., 5.]),
        ];
        let report = run(plan, &c).unwrap();
        let duty = report.duty(c.until, "source.supplied", "J").unwrap();
        assert_eq!(duty.len(), 3);
        for ((at, watts), (end, power)) in duty.iter().zip([(0.2, 0.), (0.6, 10.), (1., 0.)]) {
            assert!((*at - end).abs() < 1e-12);
            assert!((*watts - power).abs() < 1e-12);
        }
    }

    #[test]
    fn checkpoint_refuses_a_changed_thermal_capacity_with_identical_ports() {
        let body = node(1, "body", vec![Port::output(0, "temperature", Data::real("K"))]);
        let (mut plan, _) = setup(vec![body], vec![], vec![Model::Slab([300., 10., 0.05, 2., 300.])]);
        let (first, original) = plan.launch(None).unwrap();
        let saved = original.authority.checkpoint();
        let (same, mut repeat) = plan.launch(None).unwrap();
        assert_eq!(first.model_hash, same.model_hash);
        repeat.authority.restore(&saved).unwrap();
        plan.models.insert(DeviceId(1), Model::Slab([300., 20., 0.05, 2., 300.]));
        let (changed, mut revised) = plan.launch(None).unwrap();
        assert_ne!(first.model_hash, changed.model_hash);
        assert!(revised.authority.restore(&saved).is_err());
    }
    #[test]
    fn zero_is_a_valid_first_frame_and_only_the_timestamp_crosses_the_delay() {
        let camera = node(4, "camera", vec![Port::stream_out(9, "frame", "jpeg")]);
        let viewer = node(
            6,
            "viewer",
            vec![
                Port::stream_in(3, "capture", "jpeg"),
                Port::output(4, "age_ns", Data::Int),
                Port::output(8, "count", Data::Int),
            ],
        );
        let mut wire = edge(4, 9, 6, 3, "jpeg");
        wire.delay_ns = 50;
        let (plan, c) = setup(
            vec![camera, viewer],
            vec![wire],
            vec![
                Model::Frames(vec![(40, 0), (202, 200)]),
                Model::Frames(vec![]),
            ],
        );
        let r = run(plan, &c).unwrap();
        assert!(r.incidents.is_empty(), "{:?}", r.incidents);
        let observed = r
            .changes
            .iter()
            .filter(|e| e.name == "viewer.count" && e.ns > 0)
            .map(|x| x.ns)
            .collect::<Vec<_>>();
        assert_eq!(observed, [90, 252]);
        let mut changed: Results =
            serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
        let row = changed
            .changes
            .iter_mut()
            .find(|x| x.name == "viewer.count" && x.ns == 252)
            .unwrap();
        row.value = "5".into();
        assert!(
            r.compare(&changed)
                .unwrap()
                .contains("viewer.count first differs")
        );
        assert!(
            r.changes
                .iter()
                .any(|v| v.name == "viewer.age_ns" && v.ns == 90 && v.value == "90")
        );
    }
    #[test]
    fn laboratory_port_and_mixed_signal_pad_use_local_indices() {
        let firmware = node(
            1,
            "controller",
            vec![
                Port::input(10, "adc0", Data::real("V")),
                Port::input(11, "sample", Data::Bool),
                Port::output(3, "driver", Data::Int),
                Port::output(4, "cycles", Data::Int),
            ],
        );
        let pad = node(
            2,
            "pin",
            vec![
                Port::input(0, "driven", Data::Int),
                Port::output(1, "volts", Data::real("V")),
            ],
        );
        let (mut plan, mut c) = setup(
            vec![firmware, pad],
            vec![edge(1, 3, 2, 0, "logic4")],
            vec![
                Model::Firmware(lince_ailuros::project::counter::ELF.to_vec(), 10_000),
                Model::Pad,
            ],
        );
        for (port, name) in [(0, "driver 1"), (1, "line voltage")] {
            plan.names.insert(
                End {
                    device: DeviceId(2),
                    port,
                },
                name.into(),
            );
        }
        c.events = "0 controller.adc0 3.0; 10000 controller.sample true".into();
        let r = run(plan, &c).unwrap();
        assert!(r.incidents.is_empty(), "{:?}", r.incidents);
        let level = r
            .changes
            .iter()
            .rev()
            .find(|o| o.name == "pin.volts")
            .unwrap()
            .value
            .parse::<f64>()
            .unwrap();
        // 20 Ω push-pull output driving the 100 kΩ pad pull-down.
        assert!((level - 3.3 * 100000. / 100020.).abs() < 1e-4);
    }
    #[test]
    fn a_short_pulse_does_not_wait_for_the_mechanical_step() {
        let body = node(
            1,
            "body",
            vec![
                Port::input(2, "wake", Data::Bool),
                Port::output(5, "awake bodies", Data::Int),
            ],
        );
        let (plan, mut c) = setup(vec![body], vec![], vec![Model::Body([0.1, 0.2])]);
        c.events = "pulse body.wake".into();
        c.until = 10_000_000;
        let r = run(plan, &c).unwrap();
        assert_eq!(r.inputs.len(), 2);
        assert!(r.inputs[0].contains("0.000000100") && r.inputs[1].contains("0.000000150"));
        assert!(r.timing.iter().any(|x| x.contains("50 ns")));
        assert!(r.incidents.is_empty(), "{:?}", r.incidents);
    }
}
