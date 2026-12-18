//! Ailuros 17 · "Order events by nanoseconds, microstep and source. Schedule both edges of a
//! short pulse even between mechanical updates. Report overruns, failed convergence and the
//! first divergent signal. Show how device cycles map to time and where a timing comparison lacks
//! evidence."
//!
//! A compiled coupled graph on its one clock: a device on the 25 ns Laboratory timebase samples
//! a short pulse whose edges, at 100 and 150 ns, fall between two mechanical updates (a kernel
//! Timer firing every 200 ns into a counter). The answers are worked by hand: the sampler's own
//! cycle at an edge's nanosecond runs before the edge, so it shows the rise at its next cycle,
//! 125 ns (cycle 5), and the fall at 175 ns (cycle 7); the counter reads 1 to 5 at 200, 400, 600,
//! 800 and 1000 ns. Edges 50 ns apart are resolved by a 25 ns step and not by a device driven by
//! events alone. A replay from a checkpoint records the same changes; a fall moved to 175 ns first
//! diverges at the sampler's output at 175 ns.

use std::collections::BTreeMap;
use std::sync::Arc;

use lince_ailuros_project::coupled::{Edge, Graph, Launched, NodeSpec, compile};
use lince_kernel::master::{ClockCheckpoint, Lacking, Sample, first_divergence};
use lince_kernel::ports::{Data, DeviceId, End, Interface, Port};
use lince_kernel::{
    Activity, Advanced, Clock, PortId, Quantity, Snapshot, Stamp, StepError, Stepping, Time, Ty,
    Value, devices,
};

const SAMPLER: DeviceId = DeviceId(1);
const TIMER: DeviceId = DeviceId(2);
const DRIVEN: DeviceId = DeviceId(3);

/// A device on the 25 ns Laboratory timebase: at each cycle it samples `in` and shows it at
/// `out` until the next cycle. It never answers at the same instant, so it has no feedthrough.
struct Sampler {
    ports: Vec<lince_kernel::Port>,
    now: Time,
    input: bool,
    shown: bool,
}

impl Sampler {
    const PERIOD: Time = 25;

    fn new() -> Sampler {
        Sampler {
            // In the reverse of the interface's order, so a port index cannot match by accident.
            ports: vec![
                lince_kernel::Port::output("out", Ty::Bool),
                lince_kernel::Port::input("in", Ty::Bool),
            ],
            now: 0,
            input: false,
            shown: false,
        }
    }
}

impl Stepping for Sampler {
    fn name(&self) -> &str {
        "sampler"
    }
    fn clock(&self) -> Clock {
        Clock::fixed(Sampler::PERIOD)
    }
    fn ports(&self) -> &[lince_kernel::Port] {
        &self.ports
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        Vec::new()
    }
    fn now(&self) -> Time {
        self.now
    }
    fn next_due(&self) -> Option<Time> {
        self.clock().next_after(self.now)
    }
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        match (port, value) {
            (1, Value::Bool(b)) => {
                self.input = b;
                Ok(())
            }
            (1, _) => Err(StepError::WrongType {
                port,
                expected: Ty::Bool,
            }),
            (0, _) => Err(StepError::NotAnInput(port)),
            _ => Err(StepError::NoSuchPort(port)),
        }
    }
    fn output(&self, port: PortId) -> Option<Value> {
        (port == 0).then_some(Value::Bool(self.shown))
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        let mut work = 0;
        while let Some(tick) = self.clock().next_after(self.now).filter(|&tick| tick <= t) {
            self.now = tick;
            self.shown = self.input;
            work += 1;
        }
        self.now = self.now.max(t);
        Advanced {
            reached: self.now,
            work,
        }
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now,
            hash: self.state_hash(),
            state: Box::new((self.now, self.input, self.shown)),
        }
    }
    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let &(now, input, shown) = snapshot
            .state
            .downcast_ref::<(Time, bool, bool)>()
            .ok_or(StepError::ForeignSnapshot)?;
        (self.now, self.input, self.shown) = (now, input, shown);
        Ok(())
    }
    fn state_hash(&self) -> u64 {
        self.now ^ (u64::from(self.input) << 62) ^ (u64::from(self.shown) << 63)
    }
}

fn sampler_interface() -> Arc<Interface> {
    Arc::new(
        Interface::new(
            "Sampler",
            vec![
                Port::input(0, "in", Data::Bool),
                Port::output(1, "out", Data::Bool),
            ],
            &[],
        )
        .expect("sampler interface"),
    )
}

fn timer_interface() -> Arc<Interface> {
    Arc::new(
        Interface::new("Timer", vec![Port::output(0, "fired", Data::Int)], &[])
            .expect("timer interface"),
    )
}

fn counter_interface() -> Arc<Interface> {
    Arc::new(
        Interface::new(
            "Counter",
            vec![
                Port::input(0, "count", Data::Int),
                Port::output(1, "value", Data::Int),
            ],
            &[(0, 1)],
        )
        .expect("counter interface"),
    )
}

/// The mechanical update: a kernel Timer firing at 200 ns and every 200 ns after.
fn timer_adapter() -> Box<dyn Stepping + Send> {
    let mut a = Activity::new("mechanics", 64);
    let every = Quantity::seconds(200e-9);
    let node = a
        .add(
            "update",
            1,
            Arc::new(devices::timer(every, Some(every)).expect("timer")),
        )
        .expect("add the timer");
    let fired = a.end(node, "fired").expect("fired");
    a.expose(fired, "fired").expect("expose fired");
    Box::new(a)
}

fn counter_adapter() -> Box<dyn Stepping + Send> {
    let mut a = Activity::new("driven", 64);
    let node = a
        .add("counter", 1, Arc::new(devices::counter().expect("counter")))
        .expect("add the counter");
    let count = a.end(node, "count").expect("count");
    let value = a.end(node, "value").expect("value");
    a.expose(count, "count").expect("expose count");
    a.expose(value, "value").expect("expose value");
    Box::new(a)
}

fn end(device: DeviceId, port: u16) -> End {
    End { device, port }
}

fn graph() -> Graph {
    Graph {
        nodes: vec![
            NodeSpec::new(SAMPLER, "sampler", sampler_interface(), "sampler-1"),
            NodeSpec::new(TIMER, "mechanics", timer_interface(), "timer-1"),
            NodeSpec::new(DRIVEN, "driven", counter_interface(), "counter-1"),
        ],
        edges: vec![Edge::new(end(TIMER, 0), end(DRIVEN, 0), "count", 0)],
        assembly: "bench-rev-1".to_string(),
    }
}

fn adapters() -> BTreeMap<DeviceId, Box<dyn Stepping + Send>> {
    BTreeMap::from([
        (SAMPLER, Box::new(Sampler::new()) as Box<dyn Stepping + Send>),
        (TIMER, timer_adapter()),
        (DRIVEN, counter_adapter()),
    ])
}

/// Launches the graph, watches both outputs, checkpoints at 75 ns, sends the pulse's rise at
/// 100 ns and its fall at `fall_at`, and runs to 1 µs.
fn pulse(fall_at: Time) -> (Launched, ClockCheckpoint) {
    let g = graph();
    let mut run = compile(&g)
        .expect("the graph compiles")
        .launch(&g, adapters())
        .expect("the graph launches");
    run.watch(end(SAMPLER, 1), "sampler.out")
        .expect("watch the sampler");
    run.watch(end(DRIVEN, 1), "driven.value")
        .expect("watch the counter");
    run.authority.advance_to(75).expect("to 75 ns");
    let checkpoint = run.authority.checkpoint();
    run.schedule(100, "pulse", end(SAMPLER, 0), Value::Bool(true), "rise")
        .expect("rise");
    run.schedule(fall_at, "pulse", end(SAMPLER, 0), Value::Bool(false), "fall")
        .expect("fall");
    run.authority.advance_to(1_000).expect("to 1 µs");
    (run, checkpoint)
}

/// The stamp of the master's own communication point at `time`: microstep 0, source 0 (the
/// master stands outside every domain).
fn at(time: Time) -> Stamp {
    Stamp::new(time, 0, 0)
}

#[test]
fn coupled_timing_records_cycles_divergence_and_evidence_on_one_clock() {
    let (mut run, checkpoint) = pulse(150);
    let recorded: Vec<(Stamp, &str, Value)> = run
        .authority
        .samples()
        .iter()
        .map(|s| (s.stamp, s.signal.as_str(), s.value))
        .collect();
    assert_eq!(
        recorded,
        vec![
            (at(0), "sampler.out", Value::Bool(false)),
            (at(0), "driven.value", Value::Int(0)),
            (at(125), "sampler.out", Value::Bool(true)),
            (at(175), "sampler.out", Value::Bool(false)),
            (at(200), "driven.value", Value::Int(1)),
            (at(400), "driven.value", Value::Int(2)),
            (at(600), "driven.value", Value::Int(3)),
            (at(800), "driven.value", Value::Int(4)),
            (at(1_000), "driven.value", Value::Int(5)),
        ]
    );
    // Both edges are journalled with their own stamps, between the updates at 0 and 200 ns.
    let edges: Vec<Time> = run.authority.journal().map(|a| a.stamp.time).collect();
    assert_eq!(edges, vec![100, 150]);
    assert!(run.authority.incidents().is_empty(), "no overrun, no failed settle");

    // Device cycles and time.
    let times = run.device_times();
    let sampler = &times[&SAMPLER];
    assert_eq!(sampler.cycles, 40, "1 µs of 25 ns cycles");
    assert_eq!(sampler.time_of(5), Some(125));
    assert_eq!(sampler.time_of(7), Some(175));
    assert_eq!(sampler.cycle_at(150), Some(6));
    assert!(sampler.line().starts_with("sampler: one cycle every 25 ns"));
    let mechanics = &times[&TIMER];
    assert_eq!(mechanics.time_of(1), None);
    assert!(mechanics.line().contains("driven by events alone"));

    // The two edges, 50 ns apart: resolved on the 25 ns timebase, not by the event-driven
    // mechanics.
    let timing = run.timing(&[SAMPLER], 50).expect("timing");
    assert!(timing.evidenced(), "{:?}", timing.lines());
    let timing = run.timing(&[SAMPLER, TIMER], 50).expect("timing");
    assert_eq!(
        timing.lacking,
        vec![Lacking::NoTimebase {
            domain: run.domains[&TIMER],
            name: "mechanics".to_string()
        }]
    );
    assert!(!run.timing(&[SAMPLER], 25).expect("timing").evidenced());
    assert!(run.timing(&[DeviceId(9)], 50).is_err());

    // Replay from the checkpoint at 75 ns: the same changes at the same stamps.
    let first: Vec<Sample> = run.authority.samples().to_vec();
    run.authority.restore(&checkpoint).expect("restore");
    run.authority.advance_to(1_000).expect("replay");
    assert_eq!(run.authority.samples(), first.as_slice());
    assert_eq!(first_divergence(&first, run.authority.samples(), 0.0), None);

    // The fall moved to 175 ns: the first divergent signal is the sampler's output at 175 ns.
    let (late, _) = pulse(175);
    let divergence =
        first_divergence(&first, late.authority.samples(), 0.0).expect("the runs differ");
    assert_eq!(divergence.signal, "sampler.out");
    assert_eq!(divergence.stamp, at(175));
    assert_eq!(
        (divergence.a, divergence.b),
        (Some(Value::Bool(false)), Some(Value::Bool(true)))
    );
}
