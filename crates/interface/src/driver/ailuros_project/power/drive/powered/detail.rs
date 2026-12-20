//! Two independent choices of thermal detail. The detailed electrical
//! group and motion stop interlock stay connected throughout; camera
//! visibility is a local presentation choice, never an input to this job.
use super::*;
use crate::driver::ailuros_project::part::loads::winding;
use lince_ailuros_project::fidelity::{Answer, History, Interface, Port};
use lince_network_solver::thermal_model::{self, Projection};
use lince_world::transient_heat::Slab;

const SIDE: [&str; 2] = ["left", "right"];
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Policy {
    powered: String,
    heat: [String; 2],
    pinned: usize,
    lower: u64,
    resume: Option<u64>,
    stop: u64,
    error: [f64; 3],
}
impl Policy {
    fn schedule(&self, c: &Spec) -> Result<Spec, String> {
        c.check()?;
        let later = self.resume.unwrap_or(c.end());
        if self.pinned >= 2
            || self.heat[0] == self.heat[1]
            || self.lower >= later
            || later > c.end()
            || self.stop >= c.end()
            || [self.lower, later, self.stop]
                .iter()
                .any(|t| t % c.step != 0)
            || !self.error.iter().all(|&x| x.is_finite() && x >= 0.)
        {
            return Err("Choose distinct windings, a pin side, nonnegative errors and step-aligned adaptation, return and stop times within Powered travel.".into());
        }
        let mut actual = c.clone();
        actual.commands.retain(|v| v.ns < self.stop);
        actual.commands.push(Command {
            ns: self.stop,
            duty: [0.; 2],
        });
        Ok(actual)
    }
}
#[derive(Clone, Copy)]
struct PathHeat {
    body: Slab,
    count: usize,
    face: usize,
    initial: f64,
}
impl From<&winding::Winding> for PathHeat {
    fn from(w: &winding::Winding) -> Self {
        Self {
            body: w.slab,
            count: w.nodes,
            face: w.face,
            initial: w.start,
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadingK {
    mean: f64,
    peak: Option<f64>,
    stored: f64,
    environment: f64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Track {
    samples: Vec<ReadingK>,
    history: Vec<String>,
    transition_j: f64,
}
fn demand(source: &str, error: [f64; 3], step: u64) -> Result<Interface, String> {
    let interface = Interface {
        alternative: "one capacity".into(),
        inputs: vec![Port::new("winding", "W", "into the selected end", None)],
        outputs: vec![
            Port::new("mean", "K", "absolute", None),
            Port::new("storage", "J", "above initial", None),
        ],
        timing: format!("held interval mean over {step} ns"),
        allowed: vec![format!(
            "No radiation, Biot below 0.1 and deviation at most {} K",
            error[0]
        )],
        error_limits: [
            ("mean".into(), format!("{} K", error[1])),
            ("storage".into(), format!("{} J", error[2])),
        ]
        .into_iter()
        .collect(),
        provenance: format!(
            "Sample comparison on Heat network {source} with this run's winding powers"
        ),
        state_in: "capacity-weighted mesh mean".into(),
        state_out: "original spatial study replay with the same per-step losses".into(),
        cost: None,
    };
    interface.check().map_err(|e| e.to_string())?;
    Ok(interface)
}
fn candidate(
    body: Slab,
    nodes: &[f64],
    start: u64,
    end: u64,
    dt: u64,
    powers: &[f64],
    comparison: &[ReadingK],
    gradients: &[f64],
    tolerance: [f64; 3],
) -> Result<Vec<ReadingK>, String> {
    if body.emissivity != 0. {
        return Err("Radiative heat loss needs the spatial model.".into());
    }
    let cap = body.capacity();
    let mut p: Projection = thermal_model::project(nodes, cap, body.biot(), tolerance[0])?;
    let mut next = Vec::new();
    let mut t = start;
    let i = (start / dt) as usize;
    let mut storage = comparison[i].stored;
    let mut environment = comparison[i].environment;
    while t < end {
        let i = (t / dt) as usize;
        let watts = powers[i];
        let after = p.held(t, t + dt, 2. * body.film * body.area, body.ambient, watts)?;
        let change = cap * (after.kelvin - p.kelvin);
        storage += change;
        environment += watts * dt as f64 * 1e-9 - change;
        let ref_k = &comparison[i + 1];
        let errors = [
            gradients[i + 1],
            (ref_k.mean - after.kelvin).abs(),
            (ref_k.stored - storage).abs(),
        ];
        if errors.iter().zip(tolerance).any(|(&err, max)| err > max) {
            return Err(format!(
                "At {} ns errors {errors:.7?} exceed bounds {tolerance:?}.",
                t + dt
            ));
        }
        next.push(ReadingK {
            mean: after.kelvin,
            peak: None,
            stored: storage,
            environment,
        });
        p = after;
        t += dt;
    }
    Ok(next)
}
fn trace(
    path: PathHeat,
    powers: &[f64],
    step: u64,
    policy: &Policy,
    side: usize,
    admit: impl Fn(f64) -> Result<(), String>,
    answers: &mut History,
) -> Result<Track, String> {
    let duration = powers.len() as u64 * step;
    let mut samples = vec![];
    let mut gradients = Vec::new();
    let mut nodes = vec![path.initial; path.count];
    let mut snapshot = None;
    let mut environment = 0.;
    let cap = path.body.capacity();
    // This comparison pass precedes admission. While the substitute owns
    // a live answer the comparison supplies no power or heat to the run.
    for i in 0..=powers.len() {
        if i > 0 {
            let mut q = [0.; 2];
            q[path.face] = powers[i - 1];
            let t = path
                .body
                .advance_with_faces(&nodes, step as f64 * 1e-9, q)?;
            nodes = t.temperature;
            environment += t.lost_j;
        }
        let mean = Slab::mean(&nodes);
        let mut gradient = 0f64;
        let mut high = 0f64;
        for &k in &nodes {
            admit(k)?;
            gradient = gradient.max((k - mean).abs());
            high = high.max(k)
        }
        if i as u64 * step == policy.lower {
            snapshot = Some(nodes.clone())
        }
        gradients.push(gradient);
        samples.push(ReadingK {
            mean,
            peak: Some(high),
            stored: cap * (mean - path.initial),
            environment,
        });
    }
    let mut history = vec![format!(
        "{} · {:.6} J/K · {} nodes · Biot {:.6}",
        SIDE[side],
        cap,
        path.count,
        path.body.biot()
    )];
    let mut selected = None;
    let end = policy.resume.unwrap_or(duration);
    if policy.pinned != side {
        let alt = demand(&policy.heat[side], policy.error, step)?;
        history.push(alt.text());
        match candidate(
            path.body,
            &snapshot.ok_or("Missing projection boundary.")?,
            policy.lower,
            end,
            step,
            powers,
            &samples,
            &gradients,
            policy.error,
        ) {
            Ok(rows) => {
                for v in &rows {
                    admit(v.mean)?
                }
                history.push(format!("Automatic · comparison admitted over {} to {end} ns · spatial peak unavailable during reduction.",policy.lower));
                selected = Some(rows)
            }
            Err(e) => history.push(format!("Automatic · stayed spatial · {e}")),
        }
    } else {
        history.push("Pinned spatial through the entire experiment.".into())
    }
    let mut transition_j = 0.;
    let mut owner = |start: u64, end: u64, reduced: bool| -> Result<(), String> {
        if start >= end {
            return Ok(());
        }
        for port in ["mean", "storage", "peak"] {
            let (name, kind) = if !reduced {
                ("spatial slab", Answer::Computed)
            } else if port == "peak" {
                ("one capacity", Answer::Unavailable)
            } else {
                ("one capacity", Answer::Computed)
            };
            answers
                .answer(
                    &format!("{}.{}", SIDE[side], port),
                    (start, end),
                    name,
                    kind,
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    };
    if let Some(rows) = selected {
        owner(0, policy.lower, false)?;
        owner(policy.lower, end, true)?;
        owner(end, duration, false)?;
        for (idx, r) in rows.into_iter().enumerate() {
            let i = idx + 1 + (policy.lower / step) as usize;
            if i as u64 * step == end && policy.resume.is_some() {
                let mut replay = vec![path.initial; path.count];
                for watts in &powers[..i] {
                    let mut heat = [0.; 2];
                    heat[path.face] = *watts;
                    replay = path
                        .body
                        .advance_with_faces(&replay, step as f64 * 1e-9, heat)?
                        .temperature;
                }
                let mean = Slab::mean(&replay);
                if mean != samples[i].mean {
                    return Err("Spatial replay diverged at the return boundary.".into());
                }
                samples[i].peak = Some(replay.into_iter().fold(0., f64::max));
                let delta = samples[i].stored - r.stored;
                transition_j = -delta;
                history.push(format!("At {end} ns replay from step zero for local peak · storage change on return {delta:.9} J."));
                let shift = r.environment - samples[i].environment;
                for after in &mut samples[i..] {
                    after.environment += shift
                }
                // A sample exactly on the return boundary uses the replay.
                answers
                    .answer(
                        &format!("{}.peak", SIDE[side]),
                        (end, end),
                        "spatial replay",
                        Answer::Computed,
                    )
                    .map_err(|e| e.to_string())?;
            } else {
                samples[i] = r
            }
        }
    } else {
        owner(0, duration, false)?;
    }
    Ok(Track {
        samples,
        history,
        transition_j,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultSet {
    travel: Travel,
    tracks: [Track; 2],
    history: Vec<String>,
    stop: String,
}

fn simulate(
    c: &Spec,
    rig: &Rig,
    p: &Policy,
    paths: [PathHeat; 2],
    validate: impl Fn(usize, f64) -> Result<(), String>,
) -> Result<(ResultSet, Vec<Point>), String> {
    let applied = p.schedule(c)?;
    let (mut travel, points) = run(&applied, rig)?;
    travel.require_complete(&applied)?;
    let mut answers = History::default();
    let mut tracks = Vec::new();
    for side in 0..2 {
        let label = SIDE[side];
        let site = format!("{label}-winding");
        let powers = points
            .iter()
            .filter(|p| p.site == site)
            .map(|p| p.loss_w.ok_or("Missing winding heat."))
            .collect::<Result<Vec<_>, _>>()?;
        if powers.len() != c.steps as usize {
            return Err(format!("Missing samples for {label}."));
        }
        let track = trace(
            paths[side],
            &powers,
            c.step,
            p,
            side,
            |k| validate(side, k),
            &mut answers,
        )?;
        let end = track.samples.last().ok_or("No thermal output.")?;
        let term = format!("{label} winding");
        let b = &mut travel.budget;
        b.into_thermal.push(term.clone());
        b.thermal_inputs.push(term);
        b.stored_change.push(Term::new(
            &format!("{label} thermal storage"),
            end.stored,
            0.,
        ));
        b.work.push(Term::new(
            &format!("{label} to ambient"),
            end.environment,
            0.,
        ));
        b.work.push(Term::new(
            &format!("{label} mapping correction"),
            track.transition_j,
            0.,
        ));
        for port in ["current", "heat", "omega", "torque", "lead loss"] {
            answers
                .answer(
                    &format!("{label}.{port}"),
                    (0, c.end()),
                    "coupled inductive axle",
                    Answer::Computed,
                )
                .map_err(|e| e.to_string())?;
        }
        tracks.push(track);
    }
    travel
        .budget
        .boundary
        .push_str(" including both winding slabs");
    let balance = travel.budget.check()?;
    if balance.closure != Closure::Numerical {
        return Err(balance.text());
    }
    for (signal, owner, kind) in [
        ("rail", "both bridges and auxiliary loads", Answer::Computed),
        (
            "shaft stop",
            "contact and winding dynamics",
            Answer::Computed,
        ),
        (
            "controller stop input",
            "injected latched stop",
            Answer::Assumed,
        ),
        ("real stopping evidence", "simulation", Answer::Unavailable),
    ] {
        answers
            .answer(signal, (0, c.end()), owner, kind)
            .map_err(|e| e.to_string())?;
    }
    let at = travel
        .frames
        .iter()
        .find(|f| f.ns == p.stop)
        .ok_or("No controller stop boundary.")?;
    let after = travel.frames.iter().filter(|f| f.ns > p.stop);
    if after.clone().any(|f| f.duty != [0.; 2]) {
        return Err("A command survived the latched stop.".into());
    }
    let rest = after
        .clone()
        .find(|f| f.ground.stopped && f.omega.iter().all(|v| v.abs() < 1e-5));
    let end = rest
        .or_else(|| travel.frames.last())
        .ok_or("Missing travel.")?;
    let stop = format!(
        "Injected controller stop at {} ns · both bridges latched at zero duty · {} · {:.6} m after request · simulation only. A speed animation supplies no electrical or stopping evidence.",
        p.stop,
        if let Some(frame) = rest {
            format!("simulated rest at {} ns", frame.ns)
        } else {
            "still moving at the end".into()
        },
        end.ground.pose.body_travel_m - at.ground.pose.body_travel_m
    );
    let history = answers
        .answers
        .into_iter()
        .map(|row| {
            format!(
                "{} · {} to {} ns · {} · {:?}",
                row.output, row.interval.0, row.interval.1, row.alternative, row.kind
            )
        })
        .collect();
    Ok((
        ResultSet {
            travel,
            tracks: tracks.try_into().map_err(|_| "Need both sides.")?,
            history,
            stop,
        },
        points,
    ))
}
struct Adaptive;
impl Study<8> for Adaptive {
    type Config = Policy;
    type Output = ResultSet;
    const KIND: &'static str = "drive-detail";
    const TITLE: &'static str = "Drive detail";
    const BUDGET_MS: u64 = 30000;
    fn parse(
        &self,
        _: &Shared,
        [powered, left, right, pin, lower, resume, stop, error]: [String; 8],
    ) -> Result<Policy, String> {
        let ns = |s: &str| s.parse::<u64>().map_err(|_| "Use whole nanoseconds.");
        Ok(Policy {
            powered,
            heat: [left, right],
            pinned: SIDE
                .iter()
                .position(|s| *s == pin)
                .ok_or("Pin left or right.")?,
            lower: ns(&lower)?,
            resume: (!resume.is_empty()).then(|| ns(&resume)).transpose()?,
            stop: ns(&stop)?,
            error: forms::vector(&error)?,
        })
    }
    fn fields(&self, p: &Policy) -> [String; 8] {
        [
            p.powered.clone(),
            p.heat[0].clone(),
            p.heat[1].clone(),
            SIDE.get(p.pinned).unwrap_or(&"invalid").to_string(),
            p.lower.to_string(),
            p.resume.map(|n| n.to_string()).unwrap_or_default(),
            p.stop.to_string(),
            forms::list(p.error),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, p: Policy) -> Result<Job, String> {
        let powered = Key::new(Run::KIND, &p.powered)?;
        let c = powered.read::<Spec>(s)?;
        p.schedule(&c)?;
        let mut read = key.inputs(s, [powered.path()])?;
        let rig = Rig::read(s, &c, &mut read)?;
        if rig.drives[0].winding_site.slot == rig.drives[1].winding_site.slot {
            return Err("Separate the two winding occurrences to adapt one independently.".into());
        }
        let mut load = |i: usize| {
            winding::read(
                s,
                &p.heat[i],
                &rig.drives[i].winding_site.point(SIDE[i], 0, 0.),
                &mut read,
            )
        };
        let loads = [load(0)?, load(1)?];
        Ok(Box::new(move || {
            let paths = [0, 1].map(|i| PathHeat::from(&loads[i]));
            let (result, points) = simulate(&c, &rig, &p, paths, |i, k| loads[i].admit(k))?;
            key.produce(read, "drive-detail/1", result, points)
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        p: &Policy,
        field: &Field<ResultSet>,
        q: &str,
    ) -> Result<String, String> {
        let t = &field.data;
        if p.pinned >= 2 {
            return Err("Invalid pin.".into());
        }
        match q {
            "" | "summary" => Ok(format!(
                "Pinned {} · {}\n{}\n{}\n{}",
                SIDE[p.pinned],
                t.stop,
                t.tracks[0].history.last().map_or("", String::as_str),
                t.tracks[1].history.last().map_or("", String::as_str),
                t.travel.budget.check()?.text()
            )),
            "balance" => Ok(format!(
                "{}\n{}",
                t.travel.budget.check()?.text(),
                serde_json::to_string_pretty(&t.travel.budget).map_err(|e| e.to_string())?
            )),
            "stop" => Ok(t.stop.clone()),
            "history" => Ok(t.history.join("\n")),
            "left" | "right" => Ok(t.tracks[usize::from(q == "right")].history.join("\n")),
            _ => {
                let ns = q.parse::<u64>().map_err(
                    |_| "Inspect summary, history, left, right, balance, stop or a time in ns.",
                )?;
                let (i, f) = t
                    .travel
                    .frames
                    .iter()
                    .enumerate()
                    .find(|(_, f)| f.ns == ns)
                    .ok_or("Choose a recorded time.")?;
                let mut rows = vec![
                    f.text(),
                    format!(
                        "Controller stop input {} · shown duty covers the preceding interval",
                        ns >= p.stop
                    ),
                ];
                for side in 0..2 {
                    let r = t.tracks[side]
                        .samples
                        .get(i)
                        .ok_or("Missing thermal sample.")?;
                    rows.push(format!(
                        "{} · {:.8} K mean · {:.8} J stored · {:.8} J to ambient · {}",
                        SIDE[side],
                        r.mean,
                        r.stored,
                        r.environment,
                        r.peak
                            .map_or("one capacity · peak unavailable".into(), |k| format!(
                                "spatial · peak {k:.8} K"
                            ))
                    ))
                }
                rows.extend(
                    field
                        .points
                        .iter()
                        .filter(|v| v.at_ns == ns)
                        .map(|p| format!("{} · {:.7} W", p.site, p.loss_w.unwrap_or_default())),
                );
                Ok(rows.join("\n"))
            }
        }
    }
}

pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    let form = forms::panel(
        w,
        body,
        v,
        Adaptive,
        &[
            "Pin one drive in spatial detail. For each winding use a Heat network with one @occurrence receiving the winding loss on its top or bottom, equal end films and no other sources. Powered travel provides the clock.",
            "Automatic uses one capacity only where a sample comparison meets the limits for gradient, mean and stored heat. Request a local peak to return by replay. Stop latches both duties to zero at the selected boundary.",
            "Inspect history, left, right, balance, stop or a time in ns. Changing the camera only loads the visible housing section.",
        ],
        [
            ("Powered travel source", "first", 120.),
            ("Left heat study", "left", 110.),
            ("Right heat study", "right", 110.),
            ("Pin in detail", "left", 85.),
            ("Automatic from ns", "100000000", 130.),
            ("Return for peak ns", "", 130.),
            ("Stop at ns", "800000000", 130.),
            ("Errors K, K, J", "0.1,0.01,0.1", 160.),
        ],
        "summary",
    );
    winding::camera(w, form.section, v, [form.entries[1], form.entries[2]]);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drive_detail_keeps_current_and_stop_with_one_hidden_drive() {
        let (c, rig) = super::super::tests::fixture();
        let body = Slab {
            length: 0.002,
            area: 0.1,
            k: 100.,
            density: 2500.,
            cp: 500.,
            ambient: 300.,
            film: 5.,
            emissivity: 0.,
            source_w: 0.,
        };
        let paths = [PathHeat {
            body,
            count: 5,
            face: 1,
            initial: 300.,
        }; 2];
        let mut p = Policy {
            powered: "first".into(),
            heat: ["a".into(), "b".into()],
            pinned: 0,
            lower: 100_000_000,
            resume: Some(900_000_000),
            stop: 700_000_000,
            error: [0.1, 0.01, 0.1],
        };
        let (t, _) = simulate(&c, &rig, &p, paths, |_, _| Ok(())).unwrap();
        assert!(t.tracks[0].samples.iter().all(|r| r.peak.is_some()));
        assert!(t.tracks[1].samples[500].peak.is_none());
        assert!(t.tracks[1].samples[900].peak.is_some());
        let f = &t.travel.frames[500];
        assert!(f.amps[1] > 1.);
        assert!((f.rail_v - (5. - 0.1 * (f.amps[0] + f.amps[1]))).abs() < 1e-9);
        assert!(t.travel.frames[701..].iter().all(|f| f.duty == [0.; 2]));
        assert!(
            t.history
                .iter()
                .any(|s| s.contains("right.peak") && s.contains("Unavailable"))
        );
        p.error = [0.; 3];
        let (strict, _) = simulate(&c, &rig, &p, paths, |_, _| Ok(())).unwrap();
        assert!(strict.tracks[1].samples.iter().all(|r| r.peak.is_some()));
        assert!(strict.travel.frames == t.travel.frames);
    }
}
