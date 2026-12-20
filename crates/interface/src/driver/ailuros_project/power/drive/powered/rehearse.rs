//! Checkpoint and compare a fully simulated powered start. Virtual event
//! order, wall costs and experimental errors are three different records.
//! Reopening a variant checks all source hashes before a checkpoint is used.
use super::refine::{self, Body};
use super::*;
use lince_ailuros_project::session::sha256_hex;
use lince_world::transient_heat::Slab;
use std::time::Instant;

const VERSION: &str = "powered-rehearsal/1";
const LABELS: [&str; 4] = ["base", "slow", "heavy", "disconnected"];

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Proposal {
    powered: String,
    heat: [String; 2],
    period: u64,
    slow: u64,
    kg: f64,
    cut: u64,
    checkpoint: u64,
    uncertainty: Option<[f64; 3]>,
}
impl Proposal {
    fn check(&self, c: &Spec) -> Result<(), String> {
        c.check()?;
        if c.steps > 2500
            || self.slow <= self.period
            || self.kg <= 0.
            || !self.kg.is_finite()
            || [self.period, self.slow, self.cut, self.checkpoint]
                .iter()
                .any(|&n| n == 0 || n >= c.end() || n % c.step != 0)
            || self
                .uncertainty
                .is_some_and(|a| !a.iter().all(|v| *v >= 0. && v.is_finite()))
        {
            return Err("Use up to 2500 powered steps. Give a longer slow period, positive additional head mass and nonzero step-aligned times before the end. Uncertainty bounds must be nonnegative.".into());
        }
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    variant: String,
    digest: String,
    state: State,
    ground: Prediction,
    temperatures: [Vec<f64>; 2],
    duty: [f64; 2],
    requested: [f64; 2],
    next_control: u64,
    connected: bool,
    energy: Energy,
    lost_j: [f64; 2],
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
struct Event {
    ns: u64,
    micro: u8,
    source: String,
    values: Vec<f64>,
}
impl Event {
    fn text(&self) -> String {
        format!(
            "{} ns · {} · {} · {:.7?}",
            self.ns, self.micro, self.source, self.values
        )
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
struct Observed {
    ns: u64,
    duty: [f64; 2],
    amps: [f64; 2],
    source: f64,
    rail: f64,
    speed: [f64; 2],
    sensor: Option<[f64; 2]>,
    axle: [f64; 2],
    yaw: f64,
    slip: [f64; 2],
    mean: [f64; 2],
    loss: [f64; 2],
    balance: f64,
}
impl Observed {
    fn text(&self) -> String {
        format!(
            "{} ns · duty {:?} · {:.7?} A · source {:.7} A · {:.7} V\nWheel {:.7?} rad/s · observed {:?} · axle {:.7?} m · yaw {:.7} rad · slip {:.6?} m/s\nMean {:.7?} K · winding {:.7?} W · residual {:.10} J",
            self.ns,
            self.duty,
            self.amps,
            self.source,
            self.rail,
            self.speed,
            self.sensor,
            self.axle,
            self.yaw,
            self.slip,
            self.mean,
            self.loss,
            self.balance
        )
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Series {
    events: Vec<Event>,
    readings: Vec<Observed>,
}
impl Series {
    fn first(&self, other: &Self) -> Option<String> {
        let mut differences = Vec::new();
        for i in 0..self.events.len().max(other.events.len()) {
            let (a, b) = (self.events.get(i), other.events.get(i));
            if a != b {
                differences.push((
                    a.or(b).map_or(0, |e| e.ns),
                    format!("ordered event {i} · {a:?} vs {b:?}"),
                ));
                break;
            }
        }
        for i in 0..self.readings.len().max(other.readings.len()) {
            let (a, b) = (self.readings.get(i), other.readings.get(i));
            if a != b {
                differences.push((
                    a.or(b).map_or(0, |e| e.ns),
                    format!("sample {i} · {a:?} vs {b:?}"),
                ));
                break;
            }
        }
        differences
            .into_iter()
            .min_by_key(|(t, _)| *t)
            .map(|(t, s)| format!("First difference at {t} ns · {s}"))
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Timing {
    overruns: u32,
    worst_ns: u64,
    total_ns: u64,
}
struct RunState {
    series: Series,
    timing: Timing,
    checkpoint: Option<Snapshot>,
    state: Snapshot,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultLine {
    summary: String,
    initial: Snapshot,
    checkpoint: Snapshot,
    samples: Series,
    final_state: Snapshot,
    cost: [Timing; 3],
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StudySet {
    cases: BTreeMap<String, ResultLine>,
}

fn heavier(rig: &mut Rig, extra: f64) {
    let body = &mut rig.base.chassis;
    let m = body.kg;
    let head = rig.base.head_centre_m;
    let d = [0, 1, 2].map(|i| head[i] - body.centre_m[i]);
    body.kg += extra;
    body.yaw_inertia += (m * extra / body.kg) * (d[0] * d[0] + d[1] * d[1]);
    body.centre_m = [0, 1, 2].map(|i| body.centre_m[i] + d[i] * extra / body.kg);
}
struct Case<'a> {
    label: &'static str,
    hash: &'a str,
    rig: Rig,
    heat: [Body; 2],
    c: &'a Spec,
    p: &'a Proposal,
    validate: &'a dyn Fn(usize, f64) -> Result<(), String>,
}
impl Case<'_> {
    fn initial(&self) -> Result<Snapshot, String> {
        let dt = self.c.step as f64 * 1e-9;
        Ok(Snapshot {
            variant: self.label.to_owned(),
            digest: self.hash.into(),
            state: State::default(),
            ground: self.rig.base.initial(dt)?,
            temperatures: self.heat.map(|b| vec![b.start; b.nodes]),
            duty: [0.; 2],
            requested: [0.; 2],
            next_control: 0,
            connected: true,
            energy: Energy::default(),
            lost_j: [0.; 2],
        })
    }
    fn simulate(&self, mut x: Snapshot) -> Result<RunState, String> {
        let mut series = Series::default();
        let mut timing = Timing::default();
        let mut checkpoint = None;
        let c = self.c;
        let period = if self.label == "slow" {
            self.p.slow
        } else {
            self.p.period
        };
        if x.variant != self.label
            || x.digest != self.hash
            || x.state.ns >= c.end()
            || x.state.ns % c.step != 0
            || x.next_control < x.state.ns
            || (0..2).any(|i| self.heat[i].nodes != x.temperatures[i].len())
        {
            return Err("Checkpoint scenario, time, mesh or assembly inputs changed.".into());
        }
        let dt = c.step as f64 * 1e-9;
        while x.state.ns < c.end() {
            let t = x.state.ns;
            if t == self.p.checkpoint {
                checkpoint = Some(x.clone())
            }
            let start = Instant::now();
            let mut push = |micro, source: &str, values: Vec<f64>| {
                series.events.push(Event {
                    ns: t,
                    micro,
                    source: source.into(),
                    values,
                })
            };
            if t == 0
                || x.requested != c.duty(t)
                || c.commands.binary_search_by_key(&t, |v| v.ns).is_ok()
            {
                x.requested = c.duty(t);
                push(0, "requested duty", x.requested.to_vec());
            }
            if self.label == "disconnected" && t == self.p.cut {
                x.connected = false;
                push(1, "encoder disconnected", vec![]);
            }
            if x.next_control == t {
                if x.connected {
                    push(2, "encoder rad/s", x.state.speed.to_vec());
                    x.duty = x.requested;
                } else {
                    push(2, "encoder unavailable", vec![]);
                    x.duty = [0.; 2];
                }
                push(3, "controller duty", x.duty.to_vec());
                x.next_control += period;
            }
            let (out, g) = self.rig.advance(x.state, &x.ground, t + c.step, x.duty)?;
            if g.tipping || g.separated.contains(&true) || out.rail_v <= 0. || out.mid_rail_v <= 0.
            {
                return Err(format!(
                    "{} model domain ended at {} ns · tipping {}, separation {:?}, rail {} V.",
                    self.label,
                    t + c.step,
                    g.tipping,
                    g.separated,
                    out.rail_v
                ));
            }
            x.energy.add(&out.energy);
            x.state = out.state;
            x.ground = g;
            let loss = out.energy.winding.map(|v| v / dt);
            let mut mean = [0.; 2];
            let mut residual = x.energy.residual();
            for side in 0..2 {
                let h = self.heat[side];
                let mut power = [0.; 2];
                power[h.face] = loss[side];
                let heat = h
                    .slab
                    .advance_with_faces(&x.temperatures[side], dt, power)?;
                for &k in &heat.temperature {
                    (self.validate)(side, k)?
                }
                x.temperatures[side] = heat.temperature;
                x.lost_j[side] += heat.lost_j;
                mean[side] = Slab::mean(&x.temperatures[side]);
                residual += x.energy.winding[side]
                    - x.lost_j[side]
                    - h.slab.capacity() * (mean[side] - h.start);
            }
            series.readings.push(Observed {
                ns: x.state.ns,
                duty: x.duty,
                amps: x.state.amps,
                source: out.source_a,
                rail: out.rail_v,
                speed: x.state.speed,
                sensor: x.connected.then_some(x.state.speed),
                axle: g.pose.at_m,
                yaw: g.pose.heading_rad,
                slip: g.slip_m_s,
                mean,
                loss,
                balance: residual,
            });
            let cost = start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
            timing.total_ns = timing.total_ns.saturating_add(cost);
            if cost > c.step {
                timing.overruns += 1;
                timing.worst_ns = timing.worst_ns.max(cost - c.step)
            }
        }
        Ok(RunState {
            series,
            timing,
            checkpoint,
            state: x,
        })
    }

    fn compare(&self, previous: Option<&ResultLine>) -> Result<ResultLine, String> {
        let initial = self.initial()?;
        let full = self.simulate(initial.clone())?;
        let checkpoint = full.checkpoint.ok_or("Missing requested checkpoint.")?;
        let stored = previous.map_or((&initial, &checkpoint), |record| {
            (&record.initial, &record.checkpoint)
        });
        if *stored.0 != initial || *stored.1 != checkpoint {
            return Err(format!(
                "{} · saved checkpoint differs from the current run.",
                self.label
            ));
        }
        let restore = |x: &Snapshot| -> Result<Snapshot, String> {
            let bytes = serde_json::to_vec(x).map_err(|e| e.to_string())?;
            studies_decode(&bytes)
        };
        let replay = self.simulate(restore(stored.0)?)?;
        let mut suffix = self.simulate(restore(stored.1)?)?;
        let cut = checkpoint.state.ns;
        let mut joined = Series::default();
        joined
            .events
            .extend(replay.series.events.iter().filter(|e| e.ns < cut).cloned());
        joined.readings.extend(
            replay
                .series
                .readings
                .iter()
                .filter(|e| e.ns <= cut)
                .cloned(),
        );
        joined.events.append(&mut suffix.series.events);
        joined.readings.append(&mut suffix.series.readings);
        let mut model = Vec::new();
        if let Some(old) = previous {
            if let Some(diff) = old.samples.first(&full.series) {
                model.push(format!("Saved run · {diff}"))
            }
            if old.final_state != full.state {
                model.push("Changed saved end state".into())
            }
        }
        if let Some(diff) = full.series.first(&replay.series) {
            model.push(format!("Initial replay · {diff}"))
        }
        if let Some(diff) = full.series.first(&joined) {
            model.push(format!("Checkpoint replay · {diff}"))
        }
        if full.state != replay.state || full.state != suffix.state {
            model.push("Final state mismatch".into())
        }
        let worst = full
            .series
            .readings
            .iter()
            .map(|r| r.balance.abs())
            .fold(0., f64::max);
        let bound = 1e-6 * (1. + full.state.energy.source.abs());
        if worst > bound {
            model.push(format!(
                "Energy residual {worst:.10} J exceeds {bound:.10} J"
            ))
        }
        let model = if model.is_empty() {
            format!(
                "Ordered events and sampled values match across complete and checkpoint replay · maximum energy error {worst:.9} J · limit {bound:.9} J"
            )
        } else {
            model.join("\n")
        };
        let cost = [full.timing, replay.timing, suffix.timing];
        let mut summary = vec![
            format!(
                "{} · {} kg · period {} ns · {} events · {} samples · restore at {cut} ns",
                self.label,
                self.rig.base.chassis.kg,
                if self.label == "slow" {
                    self.p.slow
                } else {
                    self.p.period
                },
                full.series.events.len(),
                full.series.readings.len()
            ),
            format!("Model · {model}"),
        ];
        for (kind, clock) in ["Run", "Replay", "Resume"].into_iter().zip(&cost) {
            summary.push(format!(
                "Wall time · {kind} {} ns · {} steps over budget · maximum overrun {} ns",
                clock.total_ns, clock.overruns, clock.worst_ns
            ))
        }
        summary.push(self.p.uncertainty.map_or_else(||"Experiment · no measured uncertainty supplied".into(),
            |[a,w,t]|format!("Experiment · declared uncertainty ±{a} A, ±{w} rad/s and ±{t} K · no physical observation implied")));
        Ok(ResultLine {
            summary: summary.join("\n"),
            initial,
            checkpoint,
            samples: full.series,
            final_state: full.state,
            cost,
        })
    }
}

struct Rehearse;
impl Study<8> for Rehearse {
    type Config = Proposal;
    type Output = StudySet;
    const KIND: &'static str = "rehearsal";
    const TITLE: &'static str = "Powered replay";
    const BUDGET_MS: u64 = 90000;
    fn parse(
        &self,
        _: &Shared,
        [powered, l, r, times, kg, cut, at, err]: [String; 8],
    ) -> Result<Proposal, String> {
        let (period, slow) = times
            .split_once(',')
            .ok_or("Enter normal and slow periods in ns.")?;
        let ns = |s: &str| {
            s.trim()
                .parse::<u64>()
                .map_err(|_| "Use integer nanoseconds.")
        };
        Ok(Proposal {
            powered,
            heat: [l, r],
            period: ns(period)?,
            slow: ns(slow)?,
            kg: forms::positive(&kg)?,
            cut: ns(&cut)?,
            checkpoint: ns(&at)?,
            uncertainty: (!err.is_empty()).then(|| forms::vector(&err)).transpose()?,
        })
    }
    fn fields(&self, p: &Proposal) -> [String; 8] {
        [
            p.powered.clone(),
            p.heat[0].clone(),
            p.heat[1].clone(),
            format!("{},{}", p.period, p.slow),
            p.kg.to_string(),
            p.cut.to_string(),
            p.checkpoint.to_string(),
            p.uncertainty.map(forms::list).unwrap_or_default(),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, p: Proposal) -> Result<Job, String> {
        let powered = Key::new(Run::KIND, &p.powered)?;
        let mut read = key.inputs(s, [powered.path()])?;
        let c = powered.read::<Spec>(s)?;
        p.check(&c)?;
        let rig = Rig::read(s, &c, &mut read)?;
        let loads = refine::bind(s, &mut read, &rig, &p.heat)?;
        let hash = sha256_hex(&serde_json::to_vec(&(VERSION, &read)).map_err(|e| e.to_string())?);
        let prior = if s.bytes_of(&key.output()).is_some() {
            let prior = key.historical::<StudySet>(s)?;
            (prior.inputs == read && prior.producer == VERSION).then_some(prior.data)
        } else {
            None
        };
        Ok(Box::new(move || {
            let heat = [0, 1].map(|i| Body::from(&loads[i]));
            let mut cases = BTreeMap::new();
            for label in LABELS {
                let mut rig = rig.clone();
                if label == "heavy" {
                    heavier(&mut rig, p.kg)
                }
                let valid = |side: usize, k| loads[side].admit(k);
                let scenario = Case {
                    label,
                    hash: &hash,
                    rig,
                    c: &c,
                    p: &p,
                    heat,
                    validate: &valid,
                };
                cases.insert(
                    label.into(),
                    scenario.compare(prior.as_ref().and_then(|t| t.cases.get(label)))?,
                );
            }
            key.produce(read, VERSION, StudySet { cases }, vec![])
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        _: &Proposal,
        f: &Field<StudySet>,
        query: &str,
    ) -> Result<String, String> {
        let words = query.split_whitespace().collect::<Vec<_>>();
        if words.is_empty() || words == ["all"] {
            return Ok(f
                .data
                .cases
                .values()
                .map(|v| v.summary.clone())
                .collect::<Vec<_>>()
                .join("\n"));
        }
        let case = f
            .data
            .cases
            .get(words[0])
            .ok_or("Choose base, slow, heavy or disconnected.")?;
        match &words[1..] {
            [] => Ok(case.summary.clone()),
            ["checkpoint"] => {
                serde_json::to_string_pretty(&case.checkpoint).map_err(|e| e.to_string())
            }
            ["events", t] => {
                let t = t
                    .parse::<u64>()
                    .map_err(|_| "Choose a starting time in ns.")?;
                Ok(case
                    .samples
                    .events
                    .iter()
                    .filter(|e| e.ns >= t)
                    .take(20)
                    .map(Event::text)
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            [at] => {
                let t = at
                    .parse::<u64>()
                    .map_err(|_| "Choose a step end time in ns.")?;
                Ok(case
                    .samples
                    .readings
                    .iter()
                    .find(|s| s.ns == t)
                    .ok_or("No such sample.")?
                    .text())
            }
            _ => Err("Use scenario then checkpoint, a time or events followed by ns.".into()),
        }
    }
}
fn studies_decode(bytes: &[u8]) -> Result<Snapshot, String> {
    crate::driver::ailuros_project::studies::decode(bytes)
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    forms::panel(
        w,
        body,
        v,
        Rehearse,
        &[
            "The simulated controller samples requested duty and both encoders each period. Loss of the encoder zeros duty on the next update. The heavier case adds a point mass at the camera centre. Up to 2500 steps.",
            "Each variant replays from time zero and an interior checkpoint. Run again after reopening to compare against saved samples. Inspect all, base, slow, heavy or disconnected. Append checkpoint, a sample time or events and a time in ns.",
        ],
        [
            ("Travel to rehearse", "first", 115.),
            ("Left heat network", "left", 100.),
            ("Right heat network", "right", 100.),
            ("Normal, slow ns", "10000000,50000000", 185.),
            ("Added head kg", "0.1", 95.),
            ("Encoder cut ns", "400000000", 125.),
            ("Checkpoint ns", "300000000", 130.),
            ("Uncertainty A, rad/s, K", "", 160.),
        ],
        "base",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn complete_powered_replay_preserves_pending_requests_and_sample_order() {
        let (mut c, rig) = super::super::tests::fixture();
        c.steps = 80;
        c.commands.push(Command {
            ns: 12_000_000,
            duty: [0.8; 2],
        });
        let p = Proposal {
            powered: "base".into(),
            heat: ["a".into(), "b".into()],
            period: 10_000_000,
            slow: 30_000_000,
            kg: 0.1,
            cut: 23_000_000,
            checkpoint: 15_000_000,
            uncertainty: None,
        };
        p.check(&c).unwrap();
        let heat = Body {
            slab: Slab {
                length: 0.002,
                area: 0.1,
                k: 20.,
                density: 1000.,
                cp: 500.,
                source_w: 0.,
                ambient: 300.,
                film: 0.,
                emissivity: 0.,
            },
            nodes: 5,
            start: 300.,
            face: 1,
        };
        for label in LABELS {
            let mut rig = rig.clone();
            if label == "heavy" {
                heavier(&mut rig, p.kg);
                assert_eq!(rig.base.chassis.kg, 1.1)
            }
            let case = Case {
                label,
                hash: "revision",
                rig,
                heat: [heat; 2],
                c: &c,
                p: &p,
                validate: &|_, _| Ok(()),
            };
            let mut result = case.compare(None).unwrap();
            assert!(result.summary.contains("sampled values match"));
            assert_eq!(result.checkpoint.requested, [0.8; 2]);
            assert_eq!(
                result.samples.readings[20].duty,
                if label == "slow" { [1.; 2] } else { [0.8; 2] }
            );
            if label == "disconnected" {
                assert_eq!(result.samples.readings[30].duty, [0.; 2]);
            }
            result.samples.readings[14].rail += 0.01;
            let changed = case.compare(Some(&result)).unwrap();
            assert!(changed.summary.contains("First difference at 15000000 ns"));
        }
    }
}
