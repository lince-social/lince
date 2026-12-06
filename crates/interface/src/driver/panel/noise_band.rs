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
const TITLE: &str = "Thermal noise";
const CAPTION: &str = "R Ω, C F (zero for flat), T K, low Hz, high Hz, bins";
const INITIAL: &str = "1000 0 300 0 1000 4";
const ACTIONS: [&str; 2] = ["Integrate band", "Double bandwidth"];
const DONE: &str = "Noise integral complete";
fn run(action: &str, input: &str, cancel: &AtomicBool) -> Result<Vec<String>, String> {
    use lince_network_solver::{Element, Model, groups, noise};
    let mut fields = input.split_whitespace();
    let mut number = || {
        fields
            .next()
            .ok_or("Missing condition")?
            .parse::<f64>()
            .map_err(|_| "Invalid condition")
    };
    let (r, c, t, lo, mut hi) = (number()?, number()?, number()?, number()?, number()?);
    let bins: usize = fields
        .next()
        .ok_or("Missing bin count")?
        .parse()
        .map_err(|_| "Invalid bin count")?;
    if fields.next().is_some() || !(1..=512).contains(&bins) {
        return Err("Admit 1–512 bins".into());
    }
    if c < 0. || !c.is_finite() {
        return Err("Capacitance must be finite and nonnegative".into());
    }
    if action == "Double bandwidth" {
        hi = lo + 2. * (hi - lo)
    }
    let mut elements = vec![Element {
        id: 1,
        a: 1,
        b: 0,
        model: Model::Resistor { ohms: r },
    }];
    if c > 0. {
        elements.push(Element {
            id: 2,
            a: 1,
            b: 0,
            model: Model::Capacitor {
                farads: c,
                initial_volts: 0.,
            },
        })
    }
    let groups = groups(184, 1, &elements, &[0]).map_err(|e| format!("Invalid network: {e:?}"))?;
    let source = groups[0]
        .thermal_noise(1, 0, t)
        .map_err(|e| format!("Unsupported model or temperature: {e:?}"))?;
    let variance = source
        .variance(lo, hi)
        .map_err(|e| format!("Invalid measurement band: {e:?}"))?;
    let mut rows = vec![
        format!(
            "{} · terminals 1–0 · {r} Ω, {c} F at {t} K · one-sided power density",
            noise::METHOD
        ),
        format!(
            "{lo}–{hi} Hz · variance {variance:.9e} V² · RMS {:.9e} V",
            variance.sqrt()
        ),
    ];
    for i in 0..=bins {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let f = if i == bins {
            hi
        } else {
            lo + (hi - lo) * i as f64 / bins as f64
        };
        let psd = source.density(f).map_err(|e| format!("{e:?}"))?;
        if bins <= 12 || i == 0 || i == bins || i % (bins / 10) == 0 {
            rows.push(format!("{f:.4} Hz · {psd:.9e} V²/Hz"))
        }
    }
    Ok(rows)
}
