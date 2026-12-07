//! A local lamp recipe trial using the shared logical-time agenda and causal ring.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::LayoutStyle,
    world::World,
};
use lince_controls::look;
use lince_kernel::{
    Activity, Form, NodeId, Port, Quantity, Refusal, Ty, Value, check, devices,
    form::{Effect, Op, Trigger},
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

const SOURCE: &str = "Two triggers at 1 s drive the lamp. Each input toggles its lit state and emits the new output.";
struct Trial {
    activity: Activity,
    lamp: NodeId,
}
impl Trial {
    fn new() -> Result<Self, Refusal> {
        let mut a = Activity::new("Lamp trial", 32);
        let timer = Arc::new(devices::timer(Quantity::seconds(1.), None)?);
        let mut f = Form::new("Lamp");
        let input = f.port(Port::input("trigger", Ty::Int));
        let output = f.port(Port::output("light", Ty::Bool));
        let state = f.slot("lit", Ty::Bool, Value::Bool(false));
        let old = f.push(Op::State(state));
        let next = f.push(Op::Not(old));
        f.react(
            Trigger::Input(input),
            None,
            vec![
                Effect::Set(state, next),
                Effect::Emit {
                    port: output,
                    value: next,
                    delay: 0,
                },
            ],
        );
        let lamp = a.add("Lamp", 3, Arc::new(check(f)?))?;
        for (name, source) in [("Trigger A", 1), ("Trigger B", 2)] {
            let n = a.add(name, source, timer.clone())?;
            let from = a.end(n, "fired")?;
            let to = a.end(lamp, "trigger")?;
            a.connect(from, to, 0)?;
        }
        Ok(Self { activity: a, lamp })
    }
    fn inspect(&self) -> String {
        let a = &self.activity;
        let mut lines = vec![format!(
            "Lamp · state {:?} · next timer {:?} ns · {} earlier entries dropped",
            a.state_of(self.lamp),
            a.next_due(),
            a.trace().lost()
        )];
        for e in a.trace().iter() {
            let cause = e
                .cause
                .map_or_else(|| "source".to_owned(), |id| format!("cause #{id}"));
            lines.push(format!("#{} · {} · {cause}", e.id, a.describe(e)));
        }
        lines.join("\n")
    }
}
struct Session {
    trial: Option<Trial>,
    epoch: u64,
}
fn tick(w: &mut World, session: Rc<RefCell<Session>>, status: Signal<Arc<str>>, epoch: u64) {
    if !w.rt.signal_alive(status.id) {
        return;
    }
    let mut s = session.borrow_mut();
    if s.epoch != epoch {
        return;
    }
    let Some(t) = &mut s.trial else {
        return;
    };
    t.activity.step();
    w.set(status, t.inspect().into());
    if let Some(time) = t.activity.next_due() {
        let delay = time.saturating_sub(t.activity.now());
        drop(s);
        w.after(delay, move |w| tick(w, session, status, epoch));
    }
}
pub(super) fn controls(w: &mut World, parent: NodeIdx) {
    let session = Rc::new(RefCell::new(Session {
        trial: None,
        epoch: 0,
    }));
    let status = w.signal(Arc::<str>::from(SOURCE));
    let row = look::row(w, parent, 4.);
    for name in [
        "Run lamp",
        "Pause lamp",
        "Step lamp",
        "Reset lamp",
        "Discard lamp trial",
    ] {
        let session = session.clone();
        look::button(w, row, name, move |w| {
            let mut s = session.borrow_mut();
            s.epoch += 1;
            if name == "Discard lamp trial" {
                s.trial = None;
                w.set(status, SOURCE.into());
                return;
            }
            if s.trial.is_none() {
                match Trial::new() {
                    Ok(t) => s.trial = Some(t),
                    Err(e) => {
                        w.set(status, e.to_string().into());
                        return;
                    }
                }
            }
            let epoch = s.epoch;
            let t = s.trial.as_mut().unwrap();
            match name {
                "Run lamp" => {
                    let delay = t
                        .activity
                        .next_due()
                        .map(|v| v.saturating_sub(t.activity.now()));
                    drop(s);
                    if let Some(delay) = delay {
                        let session = session.clone();
                        w.after(delay, move |w| tick(w, session, status, epoch));
                    }
                    return;
                }
                "Step lamp" => {
                    t.activity.step();
                }
                "Reset lamp" => t.activity.reset(),
                _ => {}
            }
            w.set(status, t.inspect().into());
        });
    }
    look::value_label(
        w,
        parent,
        LayoutStyle::default(),
        look::SMALL,
        look::INK,
        "Lamp trial status",
        move |w| w.get(status),
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_reproduces_both_triggers_and_lamp_causal_parents() {
        let mut t = Trial::new().unwrap();
        t.activity.step();
        t.activity.step();
        let first = t.inspect();
        let inputs = t
            .activity
            .trace()
            .iter()
            .filter(|e| matches!(e.what, lince_kernel::What::Input { .. }))
            .collect::<Vec<_>>();
        assert_eq!(inputs.len(), 2);
        assert!(
            inputs
                .iter()
                .all(|e| e.cause.and_then(|id| t.activity.trace().find(id)).is_some())
        );
        assert_eq!(t.activity.state_of(t.lamp), &[Value::Bool(false)]);
        t.activity.reset();
        t.activity.step();
        t.activity.step();
        assert_eq!(t.inspect(), first);
    }
}
