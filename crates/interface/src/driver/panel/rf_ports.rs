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
const TITLE: &str = "RF network";
const CAPTION: &str = "R Ω, L H, Z0 Ω, start Hz, stop Hz, points";
const INITIAL: &str = "50 0.000001 50 7957747.154594767 7957747.154594767 1";
const ACTIONS: [&str; 1] = ["Measure two-port"];
const DONE: &str = "Two-port response complete";
use lince_network_solver::{Element, Group, Model, ac, groups};

fn fixture(reverse: bool, r: f64, l: f64, z: f64) -> Result<Group, String> {
    let (start, end) = if reverse { (2, 1) } else { (1, 2) };
    let parts = [
        (1, 3, 0, Model::Voltage { volts: 0. }),
        (2, 3, start, Model::Resistor { ohms: z }),
        (3, 1, 4, Model::Resistor { ohms: r }),
        (
            4,
            4,
            2,
            Model::Inductor {
                henries: l,
                initial_amps: 0.,
            },
        ),
        (5, end, 0, Model::Resistor { ohms: z }),
    ];
    let elements = parts.map(|(id, a, b, model)| Element { id, a, b, model });
    groups(190, 1, &elements, &[0])
        .map_err(|e| format!("Invalid calibrated fixture: {e:?}"))?
        .pop()
        .ok_or("Missing network".into())
}
fn run(_: &str, input: &str, cancel: &AtomicBool) -> Result<Vec<String>, String> {
    let mut fields = input.split_whitespace();
    let mut number = || {
        fields
            .next()
            .ok_or("Missing parameter")?
            .parse::<f64>()
            .map_err(|_| "Invalid number")
    };
    let (r, l, z, first, last) = (number()?, number()?, number()?, number()?, number()?);
    let count = fields
        .next()
        .ok_or("Missing point count")?
        .parse()
        .map_err(|_| "Invalid count")?;
    if fields.next().is_some() || !(1e3..=1e8).contains(&first) || !(first..=1e8).contains(&last) {
        return Err(
            "Admit a 1 kHz–100 MHz lumped series-RL network and equal real Z0 ports".into(),
        );
    }
    let frequencies =
        ac::frequencies(first, last, count).map_err(|e| format!("Sweep refused: {e:?}"))?;
    let forward = fixture(false, r, l, z)?;
    let reverse = fixture(true, r, l, z)?;
    let mut rows = vec![format!(
        "two-port-series/1 · terminal planes nodes 1,2 relative to 0 · both matched to {z} Ω · unit Thevenin source"
    )];
    let mut error: f64 = 0.;
    for (i, hz) in frequencies.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let x = std::f64::consts::TAU * hz * l;
        let den = (2. * z + r).hypot(x);
        let tr = (2. * z / den) * ((2. * z + r) / den);
        let ti = -(2. * z / den) * (x / den);
        for (g, a, b, label) in [(&forward, 1, 2, "S11, S21"), (&reverse, 2, 1, "S22, S12")] {
            let values = g
                .ac(*hz, 1, &[a, b])
                .map_err(|e| format!("RF solve refused: {e:?}"))?;
            let (reflect_r, reflect_i) = (2. * values[0].real - 1., 2. * values[0].imag);
            let (through_r, through_i) = (2. * values[1].real, 2. * values[1].imag);
            error = error
                .max((reflect_r - (1. - tr)).hypot(reflect_i + ti))
                .max((through_r - tr).hypot(through_i - ti));
            if count <= 6 || i == 0 || i + 1 == count {
                rows.push(format!("{hz:.4} Hz · {label} = {reflect_r:.8}{reflect_i:+.8}j, {through_r:.8}{through_i:+.8}j"));
            }
        }
    }
    rows.push(format!(
        "{count} frequencies · {} M6 solves · maximum complex error {error:.3e}",
        2 * count
    ));
    Ok(rows)
}
