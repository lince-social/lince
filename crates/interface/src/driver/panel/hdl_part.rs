use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
pub(super) struct Bench {
    input: Option<String>,
    cancel: Option<Arc<AtomicBool>>,
    lines: Vec<String>,
}

pub(super) fn show(
    w: &mut World,
    body: NodeIdx,
    state: &Rc<RefCell<Bench>>,
    revision: Signal<u64>,
) {
    let bench = state.borrow();
    look::label(w, body, look::TITLE, look::INK, TITLE);
    let field = look::field(
        w,
        body,
        CAPTION,
        bench.input.as_deref().unwrap_or(INITIAL),
        65536,
    );
    if let Some(f) = w.fields.get_mut(&field) {
        f.field.multiline = true;
    }
    let row = look::wrap_row(w, body);
    for action in ACTIONS {
        let state = state.clone();
        look::button(w, row, action, move |w| {
            if state.borrow().cancel.is_some() {
                return;
            }
            let input = look::field_text(w, field);
            let cancel = Arc::new(AtomicBool::new(false));
            {
                let mut b = state.borrow_mut();
                b.input = Some(input.clone());
                b.cancel = Some(cancel.clone());
                b.lines = vec!["Running".into()];
            }
            let reply = state.clone();
            w.job(
                move || {
                    let start = std::time::Instant::now();
                    let result = run(action, &input, &cancel);
                    (result, start.elapsed(), cancel.load(Ordering::Relaxed))
                },
                move |w, (result, elapsed, stopped)| {
                    let mut b = reply.borrow_mut();
                    b.cancel = None;
                    b.lines = if stopped {
                        vec!["Cancelled".into()]
                    } else {
                        match result {
                            Ok(mut rows) => {
                                rows.insert(0, DONE.into());
                                rows.push(format!(
                                    "Elapsed {:.3} ms",
                                    elapsed.as_secs_f64() * 1000.
                                ));
                                rows
                            }
                            Err(e) => vec![e],
                        }
                    };
                    let n = w.get(revision);
                    w.set(revision, n + 1);
                },
            );
            let n = w.get(revision);
            w.set(revision, n + 1);
        });
    }
    if let Some(cancel) = bench.cancel.clone() {
        look::button(w, row, "Cancel", move |_| {
            cancel.store(true, Ordering::Relaxed)
        });
    }
    for line in &bench.lines {
        look::label(w, body, look::BODY, look::INK, line);
    }
}
const TITLE: &str = "HDL part";
const CAPTION: &str = "Structural netlist and timed pin assignments";
const INITIAL: &str = "and y a b\ndff q y clk\n@0 a 1\n@0 b 1\n@0 clk 0\n@10 clk 1";
const ACTIONS: [&str; 2] = ["Evaluate netlist", "Exercise contention"];
const DONE: &str = "Netlist evaluation complete";

fn run(action: &str, input: &str, cancel: &AtomicBool) -> Result<Vec<String>, String> {
    use lince_mixed_signal::{Logic, hdl};
    hdl::reference(cancel)?;
    let source = if action == ACTIONS[1] {
        "@0 bus 1 0\n@1 bus 0 1\n@2 bus Z 1"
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
