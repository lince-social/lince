use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Default)]
pub(super) struct Bench {
    input: Option<String>,
    cancel: Option<Arc<lince_worker::Cancel>>,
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
            let cancel = match lince_worker::Cancel::new() {
                Ok(c) => Arc::new(c),
                Err(e) => {
                    state.borrow_mut().lines = vec![e.to_string()];
                    let n = w.get(revision);
                    w.set(revision, n + 1);
                    return;
                }
            };
            {
                let mut b = state.borrow_mut();
                b.input = Some(input.clone());
                b.cancel = Some(cancel.clone());
                b.lines = vec!["Running".into()];
            }
            let reply = state.clone();
            crate::study_waiter::wait(
                w,
                move || {
                    let start = std::time::Instant::now();
                    let result = run(action, &input, &cancel);
                    (result, start.elapsed(), cancel.is_cancelled())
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
        look::button(w, row, "Cancel", move |_| cancel.cancel());
    }
    for line in &bench.lines {
        look::label(w, body, look::BODY, look::INK, line);
    }
}
const TITLE: &str = "AVR GPIO";
const CAPTION: &str = "AVR assembly or ELF followed by a file path";
const INITIAL: &str = lince_laboratory::avr_gpio::PROGRAM;
const ACTIONS: [&str; 2] = ["Assemble and run", "Check peripheral refusal"];
const DONE: &str = "AVR run complete";

fn run(action: &str, input: &str, cancel: &lince_worker::Cancel) -> Result<Vec<String>, String> {
    use lince_worker::{
        Budget, Discard, Input, Job, JobResult, Launcher, Limits, Outcome, Request, Requirement,
        SealedBlob,
    };
    use std::io::Read;
    let bytes = if action == ACTIONS[1] {
        b"CHECK-PERIPHERAL".to_vec()
    } else if let Some(path) = input.trim().strip_prefix("ELF ") {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("Choose a regular AVR executable".into());
        }
        let mut bytes = Vec::new();
        file.take(131_073)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 131_072 || !bytes.starts_with(b"\x7fELF") {
            return Err("Expected AVR ELF up to 128 KiB".into());
        }
        bytes
    } else {
        input.as_bytes().to_vec()
    };
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::this_program(scratch.path()).map_err(|e| e.to_string())?;
    let limits = Limits::EMULATOR;
    let lease = Budget::new(limits.memory, limits.cores)
        .reserve(&limits)
        .map_err(|e| e.to_string())?;
    let request = Request {
        name: "AVR GPIO".into(),
        job: Job::Method {
            name: lince_laboratory::avr_gpio::METHOD.into(),
            input: 0,
            parameters: vec![],
        },
        inputs: vec![Input::Sealed(
            SealedBlob::from_bytes("avr-program", &bytes).map_err(|e| e.to_string())?,
        )],
        limits,
        readable: vec![],
        requirement: Requirement::Confined,
    };
    match launcher.run(request, lease, cancel, &mut Discard).outcome {
        Outcome::Completed(JobResult::Method { answer, .. }) => Ok(String::from_utf8(answer)
            .map_err(|e| e.to_string())?
            .lines()
            .map(str::to_owned)
            .collect()),
        e => Err(e.words()),
    }
}
