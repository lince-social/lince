//! Rebuild a bench experiment from project sources and explicit electrical
//! boundary conditions. A repeat uses its own clock and never moves a control
//! or attaches another load to the live groups.
use super::{
    Bench, Terminal, Value, Which,
    clock::{Control, Resistance, Run},
    live::{self, Live},
};
use crate::driver::ailuros_project::{self as project, Castle, studies::records};
use lince_ailuros_project::session::{Edit, Session};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, rc::Rc, sync::Arc};

const SCHEMA: &str = "ailuros.bench-replay/1";
const ENGINE: &str = "network-instruments/1 · declared initial state · constant meter";
const MAX_BYTES: usize = 2 * 1024 * 1024;
const VOLTS: f64 = 1e-3;
const AMPS: f64 = 1e-6;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Input {
    Real(f64),
    Flag(bool),
    Integer(i64),
}
impl From<Value> for Input {
    fn from(v: Value) -> Self {
        match v {
            Value::Real(x) => Self::Real(x),
            Value::Bool(b) => Self::Flag(b),
            Value::Int(i) => Self::Integer(i),
        }
    }
}
impl Input {
    fn value(&self) -> Value {
        match *self {
            Self::Real(x) => Value::Real(x),
            Self::Flag(b) => Value::Bool(b),
            Self::Integer(i) => Value::Int(i),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    ns: u64,
    microstep: u32,
    control: String,
    occurrence: String,
    source: String,
    unit: String,
    setting: Input,
    resistances: Vec<Resistance>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Replay {
    schema: String,
    engine: String,
    kelvin: f64,
    topology: Which,
    study: String,
    sources: BTreeMap<String, String>,
    model: String,
    supply: Terminal,
    reference: Terminal,
    plus: Terminal,
    supply_volts: f64,
    meter_ohms: Option<f64>,
    until_ns: u64,
    timeline: Vec<Event>,
    expected_volts: f64,
    expected_amps: f64,
    volts_limit: f64,
    amps_limit: f64,
}

fn unit(live: &Live, name: &str) -> Result<String, String> {
    let control = live
        .controls
        .iter()
        .find(|c| c.name == name)
        .ok_or_else(|| format!("Missing control {name}"))?;
    let s = Control::unit(control);
    Ok(if matches!(control.rest, Value::Bool(_)) {
        "boolean"
    } else if s.is_empty() {
        "1"
    } else {
        s
    }
    .into())
}

fn sample(live: &Live) -> Result<(f64, f64), String> {
    let v = live.meter().ok_or("Attach the meter first")??;
    // The solver's probe is positive into the source. A bench replay
    // records current delivered to the circuit, in amperes.
    let a = -live.supply_amps()?;
    if !v.is_finite() || !a.is_finite() {
        return Err("The meter or supply has no finite reading".into());
    }
    Ok((v, a))
}

impl Replay {
    fn capture(
        live: &Live,
        run: &Run,
        study: &str,
        supply_volts: f64,
        meter_ohms: Option<f64>,
    ) -> Result<Self, String> {
        let [supply, reference, plus] = live.endpoints()?;
        let (expected_volts, expected_amps) = sample(live)?;
        let timeline = run
            .inputs(live)?
            .into_iter()
            .map(|(control, a, resistances)| {
                Ok::<_, String>(Event {
                    ns: a.stamp.time,
                    microstep: a.stamp.micro,
                    source: a.source,
                    occurrence: a.occurrence,
                    unit: unit(live, &control)?,
                    control,
                    setting: a.value.into(),
                    resistances,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let recipe = Self {
            schema: SCHEMA.into(),
            engine: ENGINE.into(),
            kelvin: live::ROOM.kelvin,
            topology: live.which,
            study: study.into(),
            sources: live.read.clone(),
            model: live.model_digest(),
            supply,
            reference,
            plus,
            supply_volts,
            meter_ohms,
            until_ns: run.now(),
            timeline,
            expected_volts,
            expected_amps,
            volts_limit: VOLTS,
            amps_limit: AMPS,
        };
        recipe.check()?;
        Ok(recipe)
    }
    fn check(&self) -> Result<(), String> {
        if self.schema != SCHEMA
            || self.engine != ENGINE
            || self.kelvin != live::ROOM.kelvin
            || self.volts_limit != VOLTS
            || self.amps_limit != AMPS
            || self.sources.is_empty()
            || self.timeline.len() > 4096
            || self.until_ns > 3_600_000_000_000
            || self.meter_ohms.is_some_and(|r| !r.is_finite() || r <= 0.)
            || ![self.supply_volts, self.expected_volts, self.expected_amps]
                .iter()
                .all(|x| x.is_finite())
        {
            return Err("Use the current bench solver, a positive meter load and at most 4096 events over one hour.".into());
        }
        let mut previous = 0;
        // Each bench edit settles before the next one, including edits
        // to different controls at the same simulated nanosecond.
        let mut next = 0u32;
        for e in &self.timeline {
            if e.ns != previous {
                next = 0;
            }
            if e.microstep != next
                || !(previous..=self.until_ns).contains(&e.ns)
                || e.source.is_empty()
                || e.control.is_empty()
                || e.occurrence.is_empty()
                || e.resistances
                    .iter()
                    .any(|r| r.element.is_empty() || !r.ohms.is_finite() || r.ohms <= 0.)
                || e.setting.value().as_real().is_some_and(|v| !v.is_finite())
            {
                return Err(format!("Invalid timeline at {} ns for {}", e.ns, e.control));
            }
            next += 1;
            previous = e.ns;
        }
        Ok(())
    }
    fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err("Bench replay exceeds 2 MiB".into());
        }
        let recipe: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        recipe.check()?;
        Ok(recipe)
    }
    fn text(&self) -> String {
        let meter = self
            .meter_ohms
            .map_or_else(|| "ideal".into(), |v| format!("{v} Ω"));
        format!(
            "{} · {} controls · {meter} · {:.6} V · {:.9} A · {} ns · {} input files · {}",
            self.topology,
            self.timeline.len(),
            self.expected_volts,
            self.expected_amps,
            self.until_ns,
            self.sources.len(),
            self.engine
        )
    }
    fn repeat(&self, session: &Session) -> Result<String, String> {
        self.check()?;
        for (path, digest) in &self.sources {
            if session.require_current(path)?.digest != *digest {
                return Err(format!("Stale bench replay · {path} missing or changed"));
            }
        }
        let rails = BTreeMap::from([(live::SUPPLY_V.into(), self.supply_volts)]);
        let mut fresh = Live::with_study(session, self.topology, &rails, &self.study)?;
        if fresh.read != self.sources || fresh.model_digest() != self.model {
            return Err("Stale bench replay · the topology, model or its inputs changed".into());
        }
        fresh.observe(self.plus.clone(), self.meter_ohms)?;
        let [positive, negative, _] = fresh.endpoints()?;
        if self.supply != positive || self.reference != negative {
            return Err("Supply pin map changed".into());
        }
        let mut run = Run::new(Box::new(|| 0));
        run.reset(&fresh);
        for e in &self.timeline {
            if unit(&fresh, &e.control)? != e.unit {
                return Err(format!("Wrong unit for {}", e.control));
            }
            run.reach(e.ns)?;
            let accepted =
                run.replay_event(&e.control, e.setting.value(), &e.source, &e.occurrence)?;
            if accepted.stamp.time != e.ns
                || accepted.stamp.micro != e.microstep
                || accepted.occurrence != e.occurrence
                || accepted.source != e.source
                || accepted.value != e.setting.value()
                || run.last_batch().as_deref() != Some(e.resistances.as_slice())
            {
                return Err(format!("Control delivery changed at {} ns", e.ns));
            }
        }
        run.reach(self.until_ns)?;
        let (volts, amps) = sample(&fresh)?;
        let delta_v = (volts - self.expected_volts).abs();
        let delta_a = (amps - self.expected_amps).abs();
        if delta_v > self.volts_limit || delta_a > self.amps_limit {
            return Err(format!(
                "Replay disagrees · ΔV {delta_v} V · ΔI {delta_a} A. Reset the run with the intended meter and inputs."
            ));
        }
        Ok(format!(
            "Repeated · {} · ΔV {delta_v} V · ΔI {delta_a} A · within 1 mV and 1 µA",
            self.text()
        ))
    }
}
fn path(id: &str) -> Result<String, String> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("Name this run with letters, digits, _ or -".into());
    }
    Ok(format!("experiments/bench/{id}.json"))
}
fn keep(b: &Bench, w: &World, shared: &project::Shared, id: &str) -> Result<Edit, String> {
    let file = path(id)?;
    let session = shared.session.borrow();
    if session.bytes_of(&file).is_some() {
        return Err("This run already exists. Choose a new replay name.".into());
    }
    let live = b.live.borrow();
    let live = live.as_ref().map_err(Clone::clone)?;
    let voltage = *shared
        .work
        .values
        .borrow()
        .get(live::SUPPLY_V)
        .ok_or("Missing supply")?;
    let study = w
        .peek(b.input_study)
        .ok_or("The bench study is no longer open.")?;
    let recipe = Replay::capture(live, &b.run.borrow(), &study, voltage, b.load_ohms.get())?;
    let bytes = serde_json::to_vec_pretty(&recipe).map_err(|e| e.to_string())?;
    Replay::read(&bytes)?.repeat(&session)?;
    Ok(Edit::Source { path: file, bytes })
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>, b: &Rc<Bench>) {
    let bench = b.clone();
    records::section(w, body, v, "Portable bench", move |w, p, v| {
        let [id] = records::fields(w, p, [("Replay name", "measurement", 180.)]);
        let row = look::wrap_row(w, p);
        let (view, b) = (v.clone(), bench.clone());
        look::button(w, row, "Keep bench replay", move |w| {
            let Some(s) = view.shared(w) else { return };
            let name = records::string(w, id);
            match keep(&b, w, &s, &name) {
                Ok(edit) => project::apply_edit(w, &view, &s, "Keep bench replay", edit),
                Err(why) => view.say(w, why),
            }
        });
        let view = v.clone();
        look::button(w, row, "Repeat bench replay", move |w| {
            let Some(s) = view.shared(w) else { return };
            let session = s.session.borrow();
            let result = path(&records::string(w, id))
                .and_then(|file| {
                    Replay::read(session.bytes_of(&file).ok_or("No such bench replay")?)
                })
                .and_then(|r| r.repeat(&session));
            drop(session);
            view.say(
                w,
                result.unwrap_or_else(|e| format!("Replay refused · {e}")),
            )
        });
        let view = v.clone();
        look::status(w, p, "Saved bench replay", move |w| {
            let Some(s) = view.shared(w) else {
                return Arc::from("Open a project");
            };
            let _ = w.get(s.turn);
            let session = s.session.borrow();
            let result = path(&records::string(w, id)).and_then(|file| {
                Replay::read(session.bytes_of(&file).ok_or(
                    "Keep a replay to repeat the controls with this meter connected throughout.",
                )?)
            });
            Arc::from(match result {
                Err(e) => e,
                Ok(r) => {
                    let events = r
                        .timeline
                        .iter()
                        .take(32)
                        .map(|e| {
                            let mut text = format!(
                                "{} ns · µ{} · {} · {} = {} {}",
                                e.ns,
                                e.microstep,
                                e.source,
                                e.occurrence,
                                e.setting.value(),
                                e.unit
                            );
                            if !e.resistances.is_empty() {
                                text.push_str(" · ");
                                text.push_str(&super::clock::resistance_text(&e.resistances));
                            }
                            text
                        })
                        .collect::<Vec<_>>();
                    format!(
                        "{} · {}.{} against {}.{} · {}",
                        r.text(),
                        r.plus.symbol,
                        r.plus.pin,
                        r.reference.symbol,
                        r.reference.pin,
                        events.join(" | ")
                    )
                }
            })
        });
    });
}

#[cfg(test)]
mod tests {
    use super::super::{
        clock::TYPED,
        live::tests::{apply, divider, rewire, sense, values},
    };
    use super::*;
    use lince_ailuros_package::{Limits, read::Archive};
    use lince_ailuros_project::session::Expectation;

    #[test]
    fn bench_portability() {
        let mut s = divider();
        let mut live = Live::build(&s, Which::AsWired, &values()).unwrap();
        live.observe(sense(&live, &s), Some(1000.)).unwrap();
        let mut run = Run::new(Box::new(|| 0));
        run.reset(&live);
        run.reach(100_000).unwrap();
        for r in [1500., 2000.] {
            run.apply("R2 resistance", Value::Real(r), TYPED).unwrap();
        }
        let wanted = Replay::capture(&live, &run, "", 5., Some(1000.)).unwrap();
        // 2 kΩ in parallel with the 1 kΩ meter, fed through 1 kΩ.
        assert!((wanted.expected_volts - 2.).abs() < 1e-9);
        assert!((wanted.expected_amps - 0.003).abs() < 1e-9);
        assert_eq!(wanted.timeline[1].ns, 100_000);
        assert_eq!(wanted.timeline[1].microstep, 1);
        let file = path("loaded").unwrap();
        apply(
            &mut s,
            Edit::Source {
                path: file.clone(),
                bytes: serde_json::to_vec(&wanted).unwrap(),
            },
        );
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("Shared.ailuros");
        assert!(
            s.save_revision(&target, Expectation::absent())
                .unwrap()
                .receipt()
                .is_some()
        );
        let mut archive = Archive::open_path(&target).unwrap();
        let (mut opened, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        let replay = Replay::read(opened.bytes_of(&file).unwrap()).unwrap();
        assert!(replay.repeat(&opened).unwrap().contains("2.000000 V"));
        let mut bad = replay.clone();
        bad.timeline[1].unit = "V".into();
        assert!(bad.repeat(&opened).unwrap_err().contains("Wrong unit"));
        let mut changed = replay.clone();
        changed.timeline[0].microstep = 2;
        assert!(changed.repeat(&opened).is_err());
        changed = replay.clone();
        changed.meter_ohms = None;
        assert!(changed.repeat(&opened).is_err());
        rewire(&mut opened, "B6", "B5");
        assert!(replay.repeat(&opened).unwrap_err().contains("Stale"));
    }
}
