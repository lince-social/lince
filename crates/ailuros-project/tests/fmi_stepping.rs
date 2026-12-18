//! An FMU as a domain of the master (FMI, "Bridge messages to `lince_wire::stepping::Stepping` …
//! validated early returns. Negotiate state capture before allowing rollback. Persist a replay
//! recipe when a portable checkpoint is unavailable.").
//!
//! The model behind the [`Host`] here is a deterministic insulated body written for this test —
//! the same one `crates/worker/tests/fmu/insulated_body.c` compiles for the confined worker — so
//! that the bridge, the master's checked path and the rollback negotiation are tested without a
//! process. Every expected number is a hand calculation of dT/dt = P / C with C = 10 J/K:
//!
//! - 0.8 W for 1 s: 300 + 0.8 × 1 / 10 = 300.08 K;
//! - the loss switched off by the model's own event at 350 ms: 300 + 0.8 × 0.35 / 10 = 300.028 K;
//! - a worker lost on the step to 500 ms leaves the run at 400 ms: 300 + 0.8 × 0.4 / 10 = 300.032 K.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use lince_ailuros_project::fmi::{
    Capture, Causality, FmuDomain, Host, HostError, MAX_ARCHIVE_ENTRIES, Offered, Port,
    ReadLimits, Returned, Run, Sign, bind, describe, read_fmu,
};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::{Error, ProjectId};
use lince_kernel::master::SettleError;
use lince_kernel::{
    Advanced, Clock, Dim, DomainId, Master, PortId, Snapshot, StepError, Stepping, Time, Ty, Value,
};

const MS: Time = 1_000_000;

/// The body's description: power in, temperature and the trip flag out, capacity and the event
/// time as parameters.
fn description(get_and_set: bool, serialize: bool) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<fmiModelDescription fmiVersion="3.0" modelName="InsulatedBody"
                     instantiationToken="{{lince-insulated-body-1}}" version="1">
  <CoSimulation modelIdentifier="insulated_body"
                canGetAndSetFMUState="{get_and_set}"
                canSerializeFMUState="{serialize}"
                canHandleVariableCommunicationStepSize="true"/>
  <ModelVariables>
    <Float64 name="time" valueReference="0" causality="independent" variability="continuous"
             unit="s"/>
    <Float64 name="dissipation" valueReference="1" causality="input" variability="continuous"
             unit="W" start="0"/>
    <Float64 name="temperature" valueReference="2" causality="output" variability="continuous"
             unit="K" start="300"/>
    <Float64 name="capacity" valueReference="3" causality="parameter" variability="fixed"
             unit="J/K" start="10"/>
    <Float64 name="event_time" valueReference="4" causality="parameter" variability="fixed"
             unit="s" start="-1"/>
    <Float64 name="tripped" valueReference="6" causality="output" variability="discrete"
             start="0"/>
  </ModelVariables>
  <ModelStructure>
    <Output valueReference="2" dependencies=""/>
    <Output valueReference="6" dependencies=""/>
  </ModelStructure>
</fmiModelDescription>"#
    )
}

/// The body's state: what the model holds and nothing else.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Body {
    time: f64,
    power: f64,
    temperature: f64,
    capacity: f64,
    event_time: f64,
    tripped: f64,
}

impl Body {
    const START: Body = Body {
        time: 0.0,
        power: 0.0,
        temperature: 300.0,
        capacity: 10.0,
        event_time: -1.0,
        tripped: 0.0,
    };

    fn bytes(&self) -> Vec<u8> {
        [
            self.time,
            self.power,
            self.temperature,
            self.capacity,
            self.event_time,
            self.tripped,
        ]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect()
    }

    fn from_bytes(bytes: &[u8]) -> Option<Body> {
        let v: Vec<f64> = bytes
            .chunks_exact(8)
            .map(|c| f64::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let &[time, power, temperature, capacity, event_time, tripped] = &v[..] else {
            return None;
        };
        Some(Body {
            time,
            power,
            temperature,
            capacity,
            event_time,
            tripped,
        })
    }
}

/// What the test can still see of a model after the domain took its host.
#[derive(Debug)]
struct Model {
    body: Body,
    initializing: bool,
    states: BTreeMap<u32, Body>,
    next: u32,
    /// A step ending after this time loses the worker.
    lose_after: Option<f64>,
    lost: bool,
    offered: Offered,
}

/// A host that runs [`Body`] in this process.
struct TestHost(Arc<Mutex<Model>>);

fn model_host(offered: Offered, lose_after: Option<f64>) -> (Box<dyn Host>, Arc<Mutex<Model>>) {
    let model = Arc::new(Mutex::new(Model {
        body: Body::START,
        initializing: false,
        states: BTreeMap::new(),
        next: 1,
        lose_after,
        lost: false,
        offered,
    }));
    (Box::new(TestHost(Arc::clone(&model))), model)
}

const LOST: &str = "the worker ended on signal 6";

impl TestHost {
    fn model(&self) -> Result<std::sync::MutexGuard<'_, Model>, HostError> {
        let model = self.0.lock().unwrap();
        if model.lost {
            return Err(HostError::Lost(LOST.to_string()));
        }
        Ok(model)
    }
}

impl Host for TestHost {
    fn offered(&self) -> Offered {
        self.0.lock().unwrap().offered
    }

    fn enter_initialization(&mut self, start_s: f64, _: Option<f64>) -> Result<(), HostError> {
        let mut m = self.model()?;
        m.body.time = start_s;
        m.initializing = true;
        Ok(())
    }

    fn exit_initialization(&mut self) -> Result<(), HostError> {
        self.model()?.initializing = false;
        Ok(())
    }

    fn set_float64(&mut self, references: &[u32], values: &[f64]) -> Result<(), HostError> {
        let mut m = self.model()?;
        for (&r, &v) in references.iter().zip(values) {
            match r {
                1 => m.body.power = v,
                3 | 4 if !m.initializing => {
                    return Err(HostError::Refused(format!("{r} is fixed after initialization")));
                }
                3 => m.body.capacity = v,
                4 => m.body.event_time = v,
                _ => return Err(HostError::Refused(format!("{r} cannot be set"))),
            }
        }
        Ok(())
    }

    fn get_float64(&mut self, references: &[u32]) -> Result<Vec<f64>, HostError> {
        let m = self.model()?;
        references
            .iter()
            .map(|r| match r {
                0 => Ok(m.body.time),
                1 => Ok(m.body.power),
                2 => Ok(m.body.temperature),
                3 => Ok(m.body.capacity),
                4 => Ok(m.body.event_time),
                6 => Ok(m.body.tripped),
                _ => Err(HostError::Refused(format!("no variable {r}"))),
            })
            .collect()
    }

    fn do_step(&mut self, at_s: f64, step_s: f64) -> Result<Returned, HostError> {
        let mut m = self.model()?;
        let end = at_s + step_s;
        if m.lose_after.is_some_and(|after| end > after) {
            m.lost = true;
            return Err(HostError::Lost(LOST.to_string()));
        }
        if (at_s - m.body.time).abs() > 1e-9 {
            return Err(HostError::Refused(format!(
                "the step starts at {at_s} s and the model is at {} s",
                m.body.time
            )));
        }
        let b = &mut m.body;
        let event = b.tripped == 0.0 && b.event_time > at_s && b.event_time < end;
        let stop = if event { b.event_time } else { end };
        b.temperature += b.power * (stop - at_s) / b.capacity;
        b.time = stop;
        if event {
            b.tripped = 1.0;
        }
        Ok(Returned {
            last_successful_s: stop,
            early: event,
            event,
            terminate: false,
        })
    }

    fn get_state(&mut self) -> Result<u32, HostError> {
        let mut m = self.model()?;
        let handle = m.next;
        m.next += 1;
        let body = m.body;
        m.states.insert(handle, body);
        Ok(handle)
    }

    fn set_state(&mut self, handle: u32) -> Result<(), HostError> {
        let mut m = self.model()?;
        let body = *m
            .states
            .get(&handle)
            .ok_or_else(|| HostError::Refused(format!("no state {handle}")))?;
        m.body = body;
        Ok(())
    }

    fn free_state(&mut self, handle: u32) -> Result<(), HostError> {
        let mut m = self.model()?;
        m.states
            .remove(&handle)
            .map(|_| ())
            .ok_or_else(|| HostError::Refused(format!("no state {handle}")))
    }

    fn serialize_state(&mut self, handle: u32) -> Result<Vec<u8>, HostError> {
        let m = self.model()?;
        m.states
            .get(&handle)
            .map(Body::bytes)
            .ok_or_else(|| HostError::Refused(format!("no state {handle}")))
    }

    fn deserialize_state(&mut self, bytes: &[u8]) -> Result<u32, HostError> {
        let body = Body::from_bytes(bytes)
            .ok_or_else(|| HostError::Refused("not a state".to_string()))?;
        let mut m = self.model()?;
        let handle = m.next;
        m.next += 1;
        m.states.insert(handle, body);
        Ok(handle)
    }

    fn terminate(&mut self) -> Result<(), HostError> {
        self.model().map(|_| ())
    }
}

fn project_port(name: &str, unit: &str, causality: Causality, sign: Sign) -> Port {
    Port {
        object: ObjectRef::new(
            ProjectId("head".to_owned()),
            Vec::new(),
            Discipline::Experiments,
            ObjectKey::Port {
                occurrence: "housing".to_owned(),
                port: name.to_owned(),
            },
        )
        .expect("a port reference"),
        unit: unit.to_owned(),
        causality,
        sign,
    }
}

const BOTH: Offered = Offered {
    get_and_set: true,
    serialize: true,
};

/// The body bound to the housing's ports on a 100 ms schedule to 1 s, opened over `host`.
fn domain(
    declared: (bool, bool),
    host: Box<dyn Host>,
    parameters: &[(&str, f64)],
    recipe: std::path::PathBuf,
) -> Result<FmuDomain, Error> {
    let fmu = describe(
        description(declared.0, declared.1).as_bytes(),
        ReadLimits::DEFAULT,
    )
    .expect("a readable description");
    let ports = BTreeMap::from([
        (
            "dissipation".to_owned(),
            project_port("dissipation", "W", Causality::Input, Sign::IntoModel),
        ),
        (
            "temperature".to_owned(),
            project_port("temperature", "K", Causality::Output, Sign::OutOfModel),
        ),
        (
            "tripped".to_owned(),
            project_port("tripped", "", Causality::Output, Sign::OutOfModel),
        ),
    ]);
    let binding = bind(&fmu, &ports)
        .expect("units, causality and sign agree")
        .with_schedule(&(0..=10).map(|k| k * 100).collect::<Vec<u64>>());
    let run = Run {
        parameters: parameters
            .iter()
            .map(|&(name, value)| (name.to_string(), value))
            .collect(),
        binary: "binaries/x86_64-linux/insulated_body.so".to_string(),
        platform: "x86_64-linux".to_string(),
        binary_digest: "d1g35t".to_string(),
        recipe,
    };
    FmuDomain::open(&fmu, &binding, host, &run)
}

// Ports of the bound body: inputs then outputs, each in name order.
const DISSIPATION: PortId = 0;
const TEMPERATURE: PortId = 1;
const TRIPPED: PortId = 2;

fn real(master: &Master, domain: DomainId, port: PortId) -> f64 {
    master
        .domain(domain)
        .expect("the domain")
        .output(port)
        .and_then(Value::as_real)
        .expect("a real output")
}

#[test]
fn an_fmu_on_the_checked_path_takes_the_body_to_300_08_k() {
    let scratch = tempfile::tempdir().unwrap();
    let (host, model) = model_host(BOTH, None);
    let fmu = domain((true, true), host, &[], scratch.path().join("replay.jsonl")).unwrap();
    // Declared, served and tried both ways: a portable checkpoint, so no recipe is needed.
    assert_eq!(fmu.capture(), &Capture::Durable);
    assert!(!fmu.records_recipe());
    assert!(fmu.portable_state().is_ok_and(|bytes| bytes.len() == 48));
    let watts = lince_kernel::units::unit("W").unwrap().0;
    assert_eq!(
        fmu.ports()[DISSIPATION as usize].ty,
        Ty::real(watts),
        "the port carries the declared unit's SI dimension"
    );
    let mut master = Master::new();
    let id = master.add(Box::new(fmu));
    master.set_input(id, DISSIPATION, Value::Real(0.8)).unwrap();
    let done = master.try_advance_to(1_000 * MS).unwrap();
    assert_eq!(done.reached, 1_000 * MS);
    // By hand: 300 K + 0.8 W × 1 s / 10 J/K.
    let temperature = real(&master, id, TEMPERATURE);
    assert!((temperature - 300.08).abs() < 1e-9, "{temperature}");
    // One wake per communication point, and a checkpoint at each, freed once dropped: the
    // states held in the worker do not grow with the run.
    assert_eq!(master.wakes(), 10);
    assert!(model.lock().unwrap().states.len() < 5);
    assert!(!scratch.path().join("replay.jsonl").exists());
}

/// A peer that switches the loss off when the body trips: the event's consumer.
struct Breaker {
    ports: Vec<lince_kernel::Port>,
    now: Time,
    tripped: bool,
    trips: f64,
}

impl Breaker {
    fn new() -> Breaker {
        let watts = lince_kernel::units::unit("W").unwrap().0;
        Breaker {
            ports: vec![
                lince_kernel::Port::input("tripped", Ty::real(Dim::NONE)),
                lince_kernel::Port::output("power", Ty::real(watts)),
                lince_kernel::Port::output("trips", Ty::real(Dim::NONE)),
            ],
            now: 0,
            tripped: false,
            trips: 0.0,
        }
    }

    fn hash(&self) -> u64 {
        self.now ^ (u64::from(self.tripped) << 1) ^ self.trips.to_bits().rotate_left(7)
    }
}

impl Stepping for Breaker {
    fn name(&self) -> &str {
        "breaker"
    }
    fn clock(&self) -> Clock {
        Clock::EVENTS
    }
    fn ports(&self) -> &[lince_kernel::Port] {
        &self.ports
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        vec![(0, 1)]
    }
    fn now(&self) -> Time {
        self.now
    }
    fn next_due(&self) -> Option<Time> {
        None
    }
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        let Some(v) = value.as_real().filter(|_| port == 0) else {
            return Err(StepError::NotAnInput(port));
        };
        if v >= 0.5 && !self.tripped {
            self.trips += 1.0;
        }
        self.tripped = v >= 0.5;
        Ok(())
    }
    fn output(&self, port: PortId) -> Option<Value> {
        match port {
            1 => Some(Value::Real(if self.tripped { 0.0 } else { 0.8 })),
            2 => Some(Value::Real(self.trips)),
            _ => None,
        }
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        self.now = self.now.max(t);
        Advanced {
            reached: self.now,
            work: 0,
        }
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now,
            hash: self.hash(),
            state: Box::new((self.now, self.tripped, self.trips)),
        }
    }
    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let Some(&(now, tripped, trips)) = snapshot.state.downcast_ref::<(Time, bool, f64)>()
        else {
            return Err(StepError::ForeignSnapshot);
        };
        (self.now, self.tripped, self.trips) = (now, tripped, trips);
        Ok(())
    }
    fn state_hash(&self) -> u64 {
        self.hash()
    }
}

#[test]
fn the_models_early_return_at_350_ms_is_agreed_and_its_event_processed_once() {
    let scratch = tempfile::tempdir().unwrap();
    let (host, _) = model_host(BOTH, None);
    let fmu = domain(
        (true, true),
        host,
        &[("event_time", 0.35)],
        scratch.path().join("replay.jsonl"),
    )
    .unwrap();
    let mut master = Master::new();
    let body = master.add(Box::new(fmu));
    let breaker = master.add(Box::new(Breaker::new()));
    master.connect((body, TRIPPED), (breaker, 0)).unwrap();
    master.connect((breaker, 1), (body, DISSIPATION)).unwrap();
    master.set_input(body, DISSIPATION, Value::Real(0.8)).unwrap();
    // The step to 400 ms comes back at 350 ms: the run stands there, not at 400 ms.
    let first = master.try_advance_to(1_000 * MS).unwrap();
    assert_eq!(first.reached, 1_000 * MS);
    assert_eq!(master.take_early(), [(body, 350 * MS)]);
    // The breaker saw the trip once, at the agreed boundary, and cut the loss from there.
    assert_eq!(real(&master, breaker, 2), 1.0);
    // By hand: 300 + 0.8 × 0.35 / 10; nothing after 350 ms.
    let temperature = real(&master, body, TEMPERATURE);
    assert!((temperature - 300.028).abs() < 1e-9, "{temperature}");
}

/// A native peer whose own event stops it at 350 ms, so the master must take the body back.
struct Stopper {
    now: Time,
    stopped: bool,
    early: Option<Time>,
}

impl Stepping for Stopper {
    fn name(&self) -> &str {
        "stopper"
    }
    fn clock(&self) -> Clock {
        Clock::EVENTS
    }
    fn ports(&self) -> &[lince_kernel::Port] {
        &[]
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        Vec::new()
    }
    fn now(&self) -> Time {
        self.now
    }
    fn next_due(&self) -> Option<Time> {
        None
    }
    fn set_input(&mut self, port: PortId, _: Value) -> Result<(), StepError> {
        Err(StepError::NoSuchPort(port))
    }
    fn output(&self, _: PortId) -> Option<Value> {
        None
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        self.early = None;
        let stop = 350 * MS;
        if !self.stopped && self.now < stop && stop < t {
            self.stopped = true;
            self.now = stop;
            self.early = Some(stop);
        } else {
            self.now = self.now.max(t);
        }
        Advanced {
            reached: self.now,
            work: 1,
        }
    }
    fn early_return(&self) -> Option<Time> {
        self.early
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now,
            hash: self.state_hash(),
            state: Box::new((self.now, self.stopped)),
        }
    }
    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let Some(&(now, stopped)) = snapshot.state.downcast_ref::<(Time, bool)>() else {
            return Err(StepError::ForeignSnapshot);
        };
        (self.now, self.stopped, self.early) = (now, stopped, None);
        Ok(())
    }
    fn state_hash(&self) -> u64 {
        self.now ^ u64::from(self.stopped)
    }
}

#[test]
fn without_agreed_state_capture_the_body_is_never_rolled_back_and_its_recipe_replays_it() {
    let scratch = tempfile::tempdir().unwrap();
    let recipe = scratch.path().join("runs/replay.jsonl");
    // The description declares capture; the host serves none for this library.
    let (host, model) = model_host(Offered::default(), None);
    let fmu = domain((true, true), host, &[], recipe.clone()).unwrap();
    let Capture::None { reason } = fmu.capture().clone() else {
        panic!("capture was not served, so it cannot be agreed");
    };
    assert!(reason.contains("does not serve"), "{reason}");
    assert!(fmu.records_recipe());
    assert!(fmu.portable_state().is_err());
    let mut master = Master::new();
    let body = master.add(Box::new(fmu));
    let stopper = master.add(Box::new(Stopper {
        now: 0,
        stopped: false,
        early: None,
    }));
    master.set_input(body, DISSIPATION, Value::Real(0.8)).unwrap();
    master.try_advance_to(300 * MS).unwrap();
    // The stopper comes back at 350 ms; the body already stands at 400 ms and cannot go back.
    let error = master.try_advance_to(1_000 * MS).unwrap_err();
    assert_eq!(error, SettleError::Restore(body), "the stopper is {stopper}");
    let why = master
        .domain(body)
        .unwrap()
        .advance_failure()
        .expect("why the body stopped");
    assert!(why.contains("state capture was not agreed"), "{why}");
    // What the model reached, by hand: 300 + 0.8 × 0.4 / 10.
    let reached = model.lock().unwrap().body;
    assert!((reached.temperature - 300.032).abs() < 1e-9);

    // The recipe names the build and replays to the same state on a fresh model.
    let text = std::fs::read_to_string(&recipe).expect("the recipe");
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON value per line"))
        .collect();
    assert_eq!(lines[0]["schema"], "ailuros.fmi.replay/1");
    assert_eq!(lines[0]["binary_digest"], "d1g35t");
    assert_eq!(lines[0]["instantiation_token"], "{lince-insulated-body-1}");
    let (mut replay, fresh) = model_host(BOTH, None);
    replay.enter_initialization(0.0, None).unwrap();
    replay.exit_initialization().unwrap();
    let ns = |v: &serde_json::Value| v.as_str().unwrap().parse::<u64>().unwrap() as f64 / 1e9;
    let mut steps = 0;
    for line in &lines[1..] {
        if line["set"] == "dissipation" {
            replay
                .set_float64(&[1], &[line["value"].as_f64().unwrap()])
                .unwrap();
        } else if line.get("step_from_ns").is_some() {
            let (from, to) = (ns(&line["step_from_ns"]), ns(&line["to_ns"]));
            replay.do_step(from, to - from).unwrap();
            steps += 1;
        }
    }
    assert_eq!(steps, 4, "100, 200, 300 and 400 ms");
    assert_eq!(fresh.lock().unwrap().body, reached);
}

#[test]
fn a_lost_worker_fails_the_point_and_the_run_stands_at_the_last_complete_one() {
    let scratch = tempfile::tempdir().unwrap();
    let (host, _) = model_host(BOTH, Some(0.45));
    let fmu = domain((true, true), host, &[], scratch.path().join("replay.jsonl")).unwrap();
    let mut master = Master::new();
    let body = master.add(Box::new(fmu));
    master.set_input(body, DISSIPATION, Value::Real(0.8)).unwrap();
    let error = master.try_advance_to(1_000 * MS).unwrap_err();
    let SettleError::Failed { domain, at, reason } = error else {
        panic!("a lost worker is a failure, got {error:?}");
    };
    assert_eq!((domain, at), (body, 500 * MS));
    assert!(reason.contains(LOST), "{reason}");
    // Never a reached point: the run stands at 400 ms with what was reached there.
    assert_eq!(master.now(), 400 * MS);
    let temperature = real(&master, body, TEMPERATURE);
    assert!((temperature - 300.032).abs() < 1e-9, "{temperature}");
    assert!(master.try_advance_to(1_000 * MS).is_err());
    assert_eq!(master.now(), 400 * MS);
}

#[test]
fn rollback_is_agreed_only_when_declared_and_served() {
    let scratch = tempfile::tempdir().unwrap();
    for (declared, offered, expected) in [
        ((false, false), BOTH, "does not declare canGetAndSetFMUState"),
        ((true, false), BOTH, ""),
        (
            (true, true),
            Offered {
                get_and_set: true,
                serialize: false,
            },
            "",
        ),
    ] {
        let (host, _) = model_host(offered, None);
        let fmu = domain(declared, host, &[], scratch.path().join("r.jsonl")).unwrap();
        match fmu.capture() {
            Capture::None { reason } => assert!(reason.contains(expected), "{reason}"),
            // Live: rollback without a portable checkpoint, so the recipe is kept.
            Capture::Live => assert!(expected.is_empty() && fmu.records_recipe()),
            Capture::Durable => panic!("serialization was not agreed for {declared:?}"),
        }
    }
}

/// Packs `entries` as a `.fmu` archive.
fn pack(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn the_metadata_reader_reads_the_archive_bounded_and_runs_nothing() {
    let xml = description(true, true);
    let archive = pack(&[
        ("modelDescription.xml", xml.as_bytes()),
        ("binaries/x86_64-linux/insulated_body.so", b"\x7fELF not run"),
        ("binaries/aarch64-linux/insulated_body.so", b"\x7fELF not run"),
        ("binaries/x86_64-linux/another_model.so", b"not this model's"),
        ("resources/readme.txt", b"an insulated body"),
    ]);
    let fmu = read_fmu(&archive, ReadLimits::DEFAULT).expect("a readable archive");
    assert_eq!(fmu.id, "InsulatedBody");
    assert_eq!(fmu.provenance.platforms, ["aarch64-linux", "x86_64-linux"]);
    // The archive's digest, computed here and not by the reader.
    let digest: String = {
        use sha2::Digest;
        sha2::Sha256::digest(&archive)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    assert_eq!(fmu.provenance.sha256.as_deref(), Some(digest.as_str()));
    // The archive read is the description `describe` reads.
    let direct = describe(xml.as_bytes(), ReadLimits::DEFAULT).unwrap();
    assert_eq!(fmu.interface, direct.interface);

    // A description larger than the bound is refused before it is parsed, and one byte under is
    // the bound: exactly at it is read.
    let at = ReadLimits::new(xml.len(), 32, 20_000, 2048);
    assert!(read_fmu(&archive, at).is_ok());
    let under = ReadLimits::new(xml.len() - 1, 32, 20_000, 2048);
    let Err(Error::Refused(why)) = read_fmu(&archive, under) else {
        panic!("a description past the bound is refused");
    };
    assert!(why.contains("bytes and at most"), "{why}");
    // No description, not an archive, too many entries.
    let bare = pack(&[("binaries/x86_64-linux/insulated_body.so", b"x")]);
    let Err(Error::Refused(why)) = read_fmu(&bare, ReadLimits::DEFAULT) else {
        panic!("no description");
    };
    assert!(why.contains("no modelDescription.xml"), "{why}");
    assert!(read_fmu(b"<fmiModelDescription/>", ReadLimits::DEFAULT).is_err());
    let names: Vec<String> = (0..=MAX_ARCHIVE_ENTRIES).map(|k| format!("resources/{k}")).collect();
    let many: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), b"".as_slice())).collect();
    let Err(Error::Refused(why)) = read_fmu(&pack(&many), ReadLimits::DEFAULT) else {
        panic!("too many entries");
    };
    assert!(why.contains("entries"), "{why}");
}
