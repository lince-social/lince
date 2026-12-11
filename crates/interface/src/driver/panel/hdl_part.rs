use super::instrument::{Instrument, Task};
use std::sync::atomic::AtomicBool;

pub(super) const PANEL: Instrument = Instrument {
    title: TITLE,
    caption: CAPTION,
    initial: INITIAL,
    actions: &ACTIONS,
    done: DONE,
    task: Task::Calculate(run),
};

const TITLE: &str = "HDL part";
const CAPTION: &str = "Structural netlist and timed pin assignments";
const INITIAL: &str = "and y a b\ndff q y clk\n@0 a 1\n@0 b 1\n@0 clk 0\n@10 clk 1";
const ACTIONS: [&str; 2] = ["Evaluate netlist", "Exercise contention"];
const DONE: &str = "Netlist evaluation complete";

fn run(action: &str, input: &str, cancel: &AtomicBool) -> Result<Vec<String>, String> {
    use lince_mixed_signal::{Logic, hdl};
    hdl::reference(cancel)?;
    let source = if action == ACTIONS[1] {
        "@0 bus 1 0\n@1 bus 0 1\n@2 bus Z 1\n@3 bus Z 0"
    } else {
        input
    };
    let result = hdl::evaluate(source, cancel)?;
    if action == ACTIONS[1]
        && !result
            .changes
            .iter()
            .any(|(s, _, v)| s.time == 1 && *v == Logic::X)
    {
        return Err("Expected opposing drivers to resolve to X".into());
    }
    if action == ACTIONS[1] && result.part.level(0) != Some(Logic::Z) {
        return Err("The bus stayed driven after both outputs released".into());
    }
    let mut rows = vec![format!(
        "{} · truth table and rising-edge hold matched · {} terminals · {} transitions",
        hdl::METHOD,
        result.part.terminals().len(),
        result.changes.len()
    )];
    for (s, pin, v) in result.changes.iter().take(64) {
        rows.push(format!(
            "{} ns + μ{} · {} = {v:?}",
            s.time,
            s.micro,
            result.part.terminals()[*pin]
        ));
    }
    if result.changes.len() > 64 {
        rows.push("Showing the first 64 retained transitions".into());
    }
    Ok(rows)
}
