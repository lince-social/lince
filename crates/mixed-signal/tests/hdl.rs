use lince_kernel::{Stamp, agenda::Agenda};
use lince_mixed_signal::{Logic, hdl};
use std::fmt::Write;
use std::sync::atomic::AtomicBool;

fn evaluate(source: &str) -> Result<hdl::Evaluation, String> {
    hdl::evaluate(source, &AtomicBool::new(false))
}

#[test]
fn simultaneous_drivers_resolve_to_x_then_release_to_z() {
    let run = evaluate("@0 bus 1 1\n@0 bus 0 2\n@1 bus Z 1\n@1 bus Z 2").unwrap();
    let trace = run
        .changes
        .iter()
        .map(|(stamp, pin, state)| (stamp.time, stamp.micro, *pin, *state))
        .collect::<Vec<_>>();
    assert_eq!(trace, [(0, 0, 0, Logic::X), (1, 0, 0, Logic::Z)]);
    assert_eq!(run.part.level(0), Some(Logic::Z));
    assert_eq!(
        evaluate("always clk").unwrap_err(),
        "Line 1: unsupported construct always"
    );
    assert_eq!(
        evaluate("not a a").unwrap_err(),
        "Unsupported combinational feedback"
    );
}

#[test]
fn scalar_net_cell_and_source_bounds_are_inclusive() {
    let mut nets = String::new();
    for n in 0..64 {
        writeln!(nets, "@0 n{n} 0").unwrap();
    }
    assert_eq!(evaluate(&nets).unwrap().part.terminals().len(), 64);
    assert_eq!(
        evaluate(&(nets + "@0 extra 0")).unwrap_err(),
        "HDL exceeds 64 scalar nets"
    );
    let cells = "buf y a\n".repeat(64);
    evaluate(&cells).unwrap();
    assert_eq!(
        evaluate(&(cells + "buf y a")).unwrap_err(),
        "HDL exceeds 64 cells"
    );
    let source = "#".repeat(65536);
    evaluate(&source).unwrap();
    assert_eq!(
        evaluate(&(source + "#")).unwrap_err(),
        "HDL source exceeds 64 KiB"
    );
}

#[test]
fn input_delivery_and_trace_quotas_fail_independently() {
    // Repeated identical drives consume deliveries without adding transitions.
    let inputs = "@0 x 0\n".repeat(4096);
    assert_eq!(evaluate(&inputs).unwrap().changes.len(), 1);
    assert_eq!(
        evaluate(&(inputs + "@0 x 0")).unwrap_err(),
        "HDL input quota exceeded"
    );

    // A single clock-to-Q delivery adds one event beyond the count of inputs.
    let clock = "dff q d c\n@0 d 1\n@0 c 0\n@1 c 1\n";
    let mut batch = format!("{clock}{}", "@0 x 0\n".repeat(4092));
    evaluate(&batch).unwrap();
    batch.push_str("@0 x 0\n");
    assert_eq!(
        evaluate(&batch).unwrap_err(),
        "HDL delivery quota exceeds 4096"
    );

    // The combinational buffer changes twice as many nets as delivered inputs.
    let mut trace = String::from("buf y a\n");
    for t in 0..2048 {
        writeln!(trace, "@{t} a {}", t % 2).unwrap();
    }
    assert_eq!(evaluate(&trace).unwrap().changes.len(), 4096);
    trace.push_str("@2048 a 0\n");
    assert_eq!(
        evaluate(&trace).unwrap_err(),
        "HDL trace quota exceeds 4096"
    );
}

#[test]
fn clock_to_q_can_reach_microstep_63_but_cannot_schedule_64() {
    let armed = || evaluate("dff q d clk\n@0 d 1\n@0 clk 0").unwrap().part;
    let mut part = armed();
    let clk = part.terminals().iter().position(|t| t == "clk").unwrap();
    let rising = [(clk, 64, Logic::High)];
    let mut agenda = Agenda::default();
    armed()
        .deliver(Stamp::new(1, 62, 64), &rising, &mut agenda)
        .unwrap();
    assert_eq!(agenda.pop().unwrap().stamp.micro, 63);
    let error = part
        .deliver(Stamp::new(1, 63, 64), &rising, &mut agenda)
        .unwrap_err();
    assert_eq!(error, "HDL causal depth exceeds 64 microsteps");
    assert!(agenda.is_empty());
}
