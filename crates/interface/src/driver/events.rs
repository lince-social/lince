//! The Laboratory's events bench (Workspace stage 044a): the time and event kernel
//! (`lince-kernel`) shown on the bench. Two Timers set to the same instant (1 s) and one Counter,
//! both Timers wired to it, run to 2 s; the panel's lines are the trace strip, in the order the
//! kernel handled the events. The bench is built twice, its Timers added in opposite orders, and
//! the two traces must agree. Wiring the Counter's output back to its input is refused when the
//! connection is made, with the loop named.

use std::sync::Arc;

use lince_kernel::devices;
use lince_kernel::{Activity, NodeId, Quantity, Refusal, SECOND};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Events bench";
/// The panel's button that wires the Counter to itself.
pub const LOOP: &str = "Wire the counter to itself";

/// Trace entries the bench keeps.
const TRACE: usize = 64;

/// The bench: two Timers at 1 s, added in `order` (name, source id), wired to one Counter.
fn build(order: [(&str, u32); 2]) -> Result<(Activity, NodeId), Refusal> {
    let mut a = Activity::new(BENCH, TRACE);
    let timer = Arc::new(devices::timer(Quantity::seconds(1.0), None)?);
    let mut timers = Vec::new();
    for (name, source) in order {
        timers.push(a.add(name, source, timer.clone())?);
    }
    let counter = a.add("Counter", 3, Arc::new(devices::counter()?))?;
    for t in timers {
        let (from, to) = (a.end(t, "fired")?, a.end(counter, "count")?);
        a.connect(from, to, 0)?;
    }
    Ok((a, counter))
}

/// The trace strip of one run to 2 s, and the Counter's total.
fn run(order: [(&str, u32); 2]) -> Result<(Vec<String>, String), Refusal> {
    let (mut a, counter) = build(order)?;
    a.run_to(2 * SECOND);
    let lines = a.trace().iter().map(|e| a.describe(e)).collect();
    let total = a
        .state_of(counter)
        .first()
        .map_or_else(|| "?".to_string(), |v| v.to_string());
    Ok((lines, total))
}

/// "Events bench": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    let first = run([("Timer A", 1), ("Timer B", 2)]);
    let second = run([("Timer B", 2), ("Timer A", 1)]);
    match (first, second) {
        (Ok((lines, total)), Ok((again, _))) => {
            let same = if lines == again {
                "the same order on both runs"
            } else {
                "the runs differ"
            };
            let mut out = vec![
                "Timer A · fires at 1 s · source 1".to_string(),
                "Timer B · fires at 1 s · source 2".to_string(),
                "Counter · counts each value that arrives · source 3".to_string(),
            ];
            out.extend(lines);
            out.push(format!("Counter: {total}"));
            (format!("{BENCH}: Counter {total}, {same}"), out)
        }
        (Err(why), _) | (_, Err(why)) => (format!("{BENCH}: {why}"), Vec::new()),
    }
}

/// "Wire the counter to itself": the refusal, said as the status line.
pub fn wire_loop() -> String {
    let wired = build([("Timer A", 1), ("Timer B", 2)]).and_then(|(mut a, counter)| {
        let (from, to) = (a.end(counter, "value")?, a.end(counter, "count")?);
        a.connect(from, to, 0)
    });
    match wired {
        Err(why) => format!("Refused: {why}"),
        Ok(()) => "Connected".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bench_reads_one_order_and_the_loop_is_refused_by_name() {
        let (status, lines) = bench();
        assert_eq!(
            status,
            "Events bench: Counter 2, the same order on both runs"
        );
        assert!(lines.contains(&"1.000000000 s · µ0 · Timer A: timer fired".to_string()));
        let a = lines
            .iter()
            .position(|l| l == "1.000000000 s · µ1 · Counter: count ← 1 from Timer A");
        let b = lines
            .iter()
            .position(|l| l == "1.000000000 s · µ1 · Counter: count ← 1 from Timer B");
        assert!(a.is_some() && a < b);
        assert_eq!(
            wire_loop(),
            "Refused: A zero-delay loop: Counter.value → Counter.count → Counter.value"
        );
    }
}
