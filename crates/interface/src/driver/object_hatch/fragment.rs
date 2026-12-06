//! A trigger–predicate–timer–state–action fragment lowered to the shared typed form.
use super::*;
use lince_kernel::{
    Activity, End, Form, Port, PortId, Quantity, Stepping, Ty, Value as V, check,
    form::{Effect, Op, Trigger},
};
use std::cell::RefCell;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Fragment {
    hold_ms: u32,
    retrigger: bool,
}
impl Default for Fragment {
    fn default() -> Self {
        Self {
            hold_ms: 500,
            retrigger: true,
        }
    }
}
struct Running {
    engine: Activity,
    input: PortId,
    output: End,
}
impl Fragment {
    fn build(&self) -> Result<Running, String> {
        if !(1..=60_000).contains(&self.hold_ms) {
            return Err("Hold must be 1–60000 ms.".into());
        }
        let mut f = Form::new("Hatch hold");
        let input = f.port(Port::input("trigger", Ty::Bool));
        let output = f.port(Port::output("open", Ty::Bool));
        let state = f.slot("open", Ty::Bool, V::Bool(false));
        let timer = f.timer();
        let trigger = f.push(Op::Input(input));
        let guard = if self.retrigger {
            trigger
        } else {
            let open = f.push(Op::State(state));
            let shut = f.push(Op::Not(open));
            f.push(Op::And(trigger, shut))
        };
        let on = f.push(Op::Const(V::Bool(true), Ty::Bool));
        let off = f.push(Op::Const(V::Bool(false), Ty::Bool));
        let period = f.push(Quantity::seconds(f64::from(self.hold_ms) / 1000.).op());
        f.react(
            Trigger::Input(input),
            Some(guard),
            vec![
                Effect::Set(state, on),
                Effect::Emit {
                    port: output,
                    value: on,
                    delay: 0,
                },
                Effect::Arm {
                    timer,
                    after: period,
                },
            ],
        );
        f.react(
            Trigger::Timer(timer),
            None,
            vec![
                Effect::Set(state, off),
                Effect::Emit {
                    port: output,
                    value: off,
                    delay: 0,
                },
            ],
        );
        let mut a = Activity::new("Hatch hold trial", 64);
        let form = check(f).map_err(|e| e.to_string())?;
        let node = a
            .add("Hatch", 1, Arc::new(form))
            .map_err(|e| e.to_string())?;
        let input = a.end(node, "trigger").map_err(|e| e.to_string())?;
        let output = a.end(node, "open").map_err(|e| e.to_string())?;
        let port = a.expose(input, "trigger").map_err(|e| e.to_string())?;
        a.run_to(0);
        Ok(Running {
            engine: a,
            input: port,
            output,
        })
    }
}
pub(super) fn controls(w: &mut World, p: NodeIdx, cfg: Signal<Config>) {
    let fragment = w.get(cfg).fragment;
    let trial = Rc::new(RefCell::new(fragment.build()));
    let ms = numeric(w, p, "Hold duration (ms)", f64::from(fragment.hold_ms));
    let status = w.signal(Arc::<str>::from(
        "trigger → predicate → hold timer → open state → hatch action",
    ));
    // Six buttons are wider than the hatch: the row wraps, so "Try immediate loop" is not cut off.
    let row = look::wrap_row(w, p);
    for name in [
        "Save hold fragment",
        "Toggle retrigger",
        "Trigger hatch",
        "Advance 100 ms",
        "Step next event",
        "Try immediate loop",
    ] {
        let trial = trial.clone();
        look::button(w, row, name, move |w| {
            let result = (|| -> Result<String, String> {
                let mut c = w.get(cfg);
                if matches!(name, "Save hold fragment" | "Toggle retrigger") {
                    let mut f = c.fragment.clone();
                    if name == "Toggle retrigger" {
                        f.retrigger = !f.retrigger;
                    } else {
                        f.hold_ms = look::field_text(w, ms)
                            .trim()
                            .parse()
                            .map_err(|_| "Invalid hold duration")?;
                    }
                    let activity = f.build()?;
                    *trial.borrow_mut() = Ok(activity);
                    let msg = format!("Saved {} ms; retrigger {}.", f.hold_ms, f.retrigger);
                    c.fragment = f;
                    w.set(cfg, c);
                    return Ok(msg);
                }
                let mut trial = trial.borrow_mut();
                let r = trial.as_mut().map_err(|e| e.clone())?;
                match name {
                    "Trigger hatch" => {
                        r.engine
                            .set_input(r.input, V::Bool(true))
                            .map_err(|e| format!("{e:?}"))?;
                        r.engine.run_to(r.engine.now());
                    }
                    "Advance 100 ms" => {
                        r.engine.run_to(r.engine.now().saturating_add(100_000_000));
                    }
                    "Step next event" => {
                        r.engine.step();
                    }
                    _ => {
                        let input = r
                            .engine
                            .end(r.output.node, "trigger")
                            .map_err(|e| e.to_string())?;
                        return r
                            .engine
                            .connect(r.output, input, 0)
                            .map(|_| "Connected".into())
                            .map_err(|e| e.to_string());
                    }
                }
                c.open = r.engine.value(r.output) == Some(V::Bool(true));
                w.set(cfg, c);
                Ok(format!(
                    "Time {} ns · next event {:?} · {}",
                    r.engine.now(),
                    r.engine.next_due(),
                    r.engine
                        .trace()
                        .iter()
                        .last()
                        .map(|e| r.engine.describe(e))
                        .unwrap_or_default()
                ))
            })();
            w.set(status, result.unwrap_or_else(|e| e).into());
        });
    }
    look::value_label(
        w,
        p,
        LayoutStyle::default(),
        look::SMALL,
        look::INK,
        "Hold fragment status",
        move |w| w.get(status),
    );
}
