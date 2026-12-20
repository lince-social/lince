//! Ailuros 17 · the graph compiler stands a coupled experiment on one clock authority.
//!
//! A mechanical update (a kernel Timer firing every 200 ns) drives a counter over a direct
//! signal edge, and a short pulse whose two edges fall between two updates reaches a second
//! counter from outside. The answers are counted by hand: the timer fires at 200, 400, 600, 800
//! and 1000 ns, so the first counter reads 5 at 1 µs; the pulse has two edges, at 100 and 150 ns,
//! so the second reads 2. The journal keeps both edges with their stamps, a checkpoint replays
//! them, and a changed model or assembly refuses the checkpoint.

use std::collections::BTreeMap;
use std::sync::Arc;

use lince_ailuros_project::coupled::{Edge, Graph, NodeSpec, Refusal, compile};
use lince_kernel::master::ClockError;
use lince_kernel::ports::{Data, DeviceId, End, Interface, Port};
use lince_kernel::{Activity, Quantity, Stamp, Stepping, Value, devices};
use lince_network_solver::domains::Domain;

const TIMER: DeviceId = DeviceId(1);
const DRIVEN: DeviceId = DeviceId(2);
const PULSED: DeviceId = DeviceId(3);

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

/// The kernel Timer as its own activity, its `fired` output exposed under the interface's name.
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

/// The kernel Counter as its own activity, `count` and `value` exposed under the interface's
/// names, in the reverse order of the interface, so a port index cannot match by accident.
fn counter_adapter(name: &str) -> Box<dyn Stepping + Send> {
    let mut a = Activity::new(name, 64);
    let node = a
        .add("counter", 1, Arc::new(devices::counter().expect("counter")))
        .expect("add the counter");
    let value = a.end(node, "value").expect("value");
    let count = a.end(node, "count").expect("count");
    a.expose(value, "value").expect("expose value");
    a.expose(count, "count").expect("expose count");
    Box::new(a)
}

fn end(device: DeviceId, port: u16) -> End {
    End { device, port }
}

fn graph(model: &str, assembly: &str) -> Graph {
    Graph {
        nodes: vec![
            NodeSpec::new(TIMER, "mechanics", timer_interface(), "timer-1"),
            NodeSpec::new(DRIVEN, "driven", counter_interface(), model),
            NodeSpec::new(PULSED, "pulsed", counter_interface(), "counter-1"),
        ],
        edges: vec![Edge::new(end(TIMER, 0), end(DRIVEN, 0), "count", 0)],
        assembly: assembly.to_string(),
    }
}

fn adapters() -> BTreeMap<DeviceId, Box<dyn Stepping + Send>> {
    BTreeMap::from([
        (TIMER, timer_adapter()),
        (DRIVEN, counter_adapter("driven")),
        (PULSED, counter_adapter("pulsed")),
    ])
}

#[test]
fn coupled_graph_runs_on_one_clock_authority_and_journals_its_inputs() {
    let g = graph("counter-1", "assembly-rev-1");
    let compiled = compile(&g).expect("the graph compiles");
    let mut run = compiled.launch(&g, adapters()).expect("the graph launches");
    // The interface's `count` resolves to the adapter's local port 1, not to its number 0.
    let (_, count) = run.ports[&end(PULSED, 0)];
    assert_eq!(count, 1);

    run.authority.advance_to(75).expect("to 75 ns");
    let before = run.authority.checkpoint();
    let rise = run
        .schedule(100, "pulse", end(PULSED, 0), Value::Int(1), "rise")
        .expect("rise");
    let fall = run
        .schedule(150, "pulse", end(PULSED, 0), Value::Int(0), "fall")
        .expect("fall");
    // The driven counter's input has its one writer already: the timer's wire.
    assert!(
        run.schedule(120, "pulse", end(DRIVEN, 0), Value::Int(1), "second writer")
            .is_err()
    );
    let reached = run.authority.advance_to(1_000).expect("to 1 µs");
    assert_eq!(reached.now, 1_000);
    assert_eq!(reached.delivered, vec![rise, fall]);
    assert_eq!((rise.time, fall.time), (100, 150));
    // Counted by hand: five updates over the direct edge, two pulse edges from outside.
    assert_eq!(run.output(end(TIMER, 0)), Some(Value::Int(5)));
    assert_eq!(run.output(end(DRIVEN, 1)), Some(Value::Int(5)));
    assert_eq!(run.output(end(PULSED, 1)), Some(Value::Int(2)));
    let journal: Vec<_> = run.authority.journal().cloned().collect();
    let stamps: Vec<Stamp> = journal.iter().map(|a| a.stamp).collect();
    assert_eq!(stamps, vec![rise, fall]);
    assert_eq!(journal[0].occurrence, "rise");
    assert_eq!(journal[1].source, "pulse");
    let hashes = run.authority.master().state_hashes();

    // Replay from the checkpoint: the same input sequence, the same states.
    run.authority.restore(&before).expect("restore");
    let again = run.authority.advance_to(1_000).expect("replay");
    assert_eq!(again.delivered, vec![rise, fall]);
    assert_eq!(run.authority.journal().cloned().collect::<Vec<_>>(), journal);
    assert_eq!(run.authority.master().state_hashes(), hashes);

    // A changed model: compiled and launched afresh, the old checkpoint is refused.
    let changed = graph("counter-2", "assembly-rev-1");
    let mut other = compile(&changed)
        .expect("compiles")
        .launch(&changed, adapters())
        .expect("launches");
    assert!(matches!(
        other.authority.restore(&before),
        Err(ClockError::Stale { what: "model", .. })
    ));
    // A changed assembly revision, or a rewired edge, changes the assembly digest.
    let moved = graph("counter-1", "assembly-rev-2");
    let mut other = compile(&moved)
        .expect("compiles")
        .launch(&moved, adapters())
        .expect("launches");
    assert!(matches!(
        other.authority.restore(&before),
        Err(ClockError::Stale {
            what: "assembly",
            ..
        })
    ));
    let mut rewired = graph("counter-1", "assembly-rev-1");
    rewired.edges = vec![Edge::new(end(TIMER, 0), end(PULSED, 0), "count", 0)];
    assert_ne!(
        compile(&rewired).expect("compiles").assembly_hash,
        compiled.assembly_hash
    );
    // The same model and assembly: admitted.
    let mut same = compiled.launch(&g, adapters()).expect("launches");
    same.authority.restore(&before).expect("the same run admits it");
}

#[test]
fn launch_refuses_what_the_master_cannot_carry_at_both_ends() {
    // A graph changed after compiling is refused before anything is added.
    let g = graph("counter-1", "a");
    let compiled = compile(&g).expect("compiles");
    let changed = graph("counter-1", "b");
    assert!(matches!(
        compiled.launch(&changed, adapters()).map(|_| ()),
        Err(refusals) if matches!(refusals[0], Refusal::StaleCheckpoint { what: "assembly", .. })
    ));

    // A missing adapter is named. A sampled connection gets its own clocked exchange.
    let mut sampled = graph("counter-1", "a");
    sampled.edges = vec![Edge::new(end(TIMER, 0), end(DRIVEN, 0), "count", 25)];
    let compiled = compile(&sampled).expect("a sampled edge compiles");
    let mut missing = adapters();
    missing.remove(&PULSED);
    let refusals = compiled
        .launch(&sampled, missing)
        .map(|_| ())
        .expect_err("refused");
    let ends: Vec<Vec<String>> = refusals.iter().map(Refusal::ends).collect();
    assert!(ends.contains(&vec!["pulsed".to_string()]), "{refusals:?}");
    sampled.edges[0].delay_ns = 10;
    assert!(compiled.launch(&sampled,adapters()).is_err());
    let mut run=compile(&sampled).unwrap().launch(&sampled,adapters()).unwrap();
    // At 200 ns the timer fires after the sample. At 225 ns the new
    // count is sampled and arrives 10 ns later.
    run.authority.advance_to(234).unwrap();
    assert_ne!(run.output(end(DRIVEN,1)),Some(Value::Int(1)));
    run.authority.advance_to(235).unwrap();
    assert_eq!(run.output(end(DRIVEN,1)),Some(Value::Int(1)));

    // Terminals of two separate solvers are one circuit split in two.
    let wire = |name: &str| {
        Arc::new(
            Interface::new(
                name,
                vec![
                    Port::terminal(0, "a", Domain::Electrical),
                    Port::terminal(1, "b", Domain::Electrical),
                ],
                &[],
            )
            .expect("terminal interface"),
        )
    };
    let split = Graph {
        nodes: vec![
            NodeSpec::new(DeviceId(1), "left", wire("Left"), "l"),
            NodeSpec::new(DeviceId(2), "right", wire("Right"), "r"),
        ],
        edges: vec![
            Edge::new(end(DeviceId(1), 0), end(DeviceId(2), 0), "V", 0),
            Edge::new(end(DeviceId(1), 1), end(DeviceId(2), 1), "V", 0),
        ],
        assembly: "split".to_string(),
    };
    let compiled = compile(&split).expect("a closed loop of terminals compiles");
    let refusals = compiled
        .launch(
            &split,
            BTreeMap::from([
                (DeviceId(1), counter_adapter("left")),
                (DeviceId(2), counter_adapter("right")),
            ]),
        )
        .map(|_| ())
        .expect_err("two solvers for one circuit");
    assert_eq!(refusals.len(), 2, "{refusals:?}");
    assert_eq!(
        refusals[0].ends(),
        vec!["left.a".to_string(), "right.a".to_string()]
    );
}

#[test]
fn a_branch_is_one_node_with_three_flows_and_sparse_assembly_ids(){
    let ids=[DeviceId(0),DeviceId(27),DeviceId(101)];
    let mut graph=Graph{assembly:"branch".into(),..Default::default()};
    for d in ids{
        let name=format!("device-{}",d.0);
        let interface=Interface::new(&name,vec![
            Port::terminal(2,"V",Domain::Electrical),
            Port::terminal(7,"return",Domain::Electrical).required(),
        ],&[]).unwrap();
        graph.nodes.push(NodeSpec::new(d,&name,Arc::new(interface),"branch-r1"));
    }
    for p in [2,7]{
        for d in &ids[1..]{graph.edges.push(Edge::new(end(*d,p),end(ids[0],p),"V",0));}
    }
    let compiled=compile(&graph).unwrap();
    assert_eq!(compiled.groups,vec![ids.to_vec()]);
    assert!(compiled.writers.is_empty());
    assert_eq!(compiled.nodes.len(),2);
    let node=compiled.nodes.iter().find(|n|n.ends[0].port==2).unwrap();
    let flows=BTreeMap::from([(end(ids[0],2),(5.,-3.)),(end(ids[1],2),(5.,1.)),(end(ids[2],2),(5.,2.))]);
    assert!(node.holds(&flows,1e-9));
    graph.edges.pop();
    assert!(compile(&graph).unwrap_err().iter().any(|e|matches!(e,Refusal::OpenReturn{..})));
}

#[test]
fn an_interface_edit_without_renaming_the_device_still_invalidates_a_checkpoint(){
    let mut g=graph("counter","assembly");
    let before=compile(&g).unwrap();
    let checkpoint=before.launch(&g,adapters()).unwrap().authority.checkpoint();
    g.nodes[2].interface=Arc::new(Interface::new("Counter",vec![
        Port::input(0,"count",Data::Int),Port::output(1,"value",Data::Int),
        Port::input(2,"extra",Data::Bool),
    ],&[(0,1)]).unwrap());
    assert_ne!(before.assembly_hash,compile(&g).unwrap().assembly_hash);
    assert_ne!(checkpoint.assembly(),compile(&g).unwrap().assembly_hash.as_str());
}

