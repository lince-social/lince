use lince_wire::stepping::{Port, Ty, Value};

use crate::form::{Checked, Effect, Form, Op, Quantity, Trigger, check};
use crate::refusal::Refusal;

pub fn timer(at: Quantity, every: Option<Quantity>) -> Result<Checked, Refusal> {
    let mut f = Form::new("Timer");
    let fired = f.port(Port::output("fired", Ty::Int));
    let count = f.slot("count", Ty::Int, Value::Int(0));
    let t = f.timer();
    let first = f.push(at.op());
    let now = f.push(Op::State(count));
    let one = f.push(Op::Const(Value::Int(1), Ty::Int));
    let next = f.push(Op::Add(now, one));
    f.react(
        Trigger::Start,
        None,
        vec![Effect::Arm {
            timer: t,
            after: first,
        }],
    );
    let mut on_fire = vec![
        Effect::Set(count, next),
        Effect::Emit {
            port: fired,
            value: next,
            delay: 0,
        },
    ];
    if let Some(every) = every {
        let period = f.push(every.op());
        on_fire.push(Effect::Arm {
            timer: t,
            after: period,
        });
    }
    f.react(Trigger::Timer(t), None, on_fire);
    check(f)
}

pub fn counter() -> Result<Checked, Refusal> {
    let mut f = Form::new("Counter");
    let count = f.port(Port::input("count", Ty::Int));
    let value = f.port(Port::output("value", Ty::Int));
    let n = f.slot("total", Ty::Int, Value::Int(0));
    let now = f.push(Op::State(n));
    let one = f.push(Op::Const(Value::Int(1), Ty::Int));
    let next = f.push(Op::Add(now, one));
    f.react(
        Trigger::Input(count),
        None,
        vec![
            Effect::Set(n, next),
            Effect::Emit {
                port: value,
                value: next,
                delay: 0,
            },
        ],
    );
    check(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::stepping::Dim;

    #[test]
    fn a_timer_set_in_metres_is_refused_by_the_one_checker() {
        assert_eq!(
            timer(Quantity::new(1.0, Dim::LENGTH), None),
            Err(Refusal::UnitMismatch {
                op: "after",
                left: Dim::TIME,
                right: Dim::LENGTH
            })
        );
        let c = counter().expect("counter");
        assert_eq!(c.feedthrough(), &[(0u16, 1u16)]);
        let t = timer(Quantity::seconds(1.0), Some(Quantity::seconds(0.5))).expect("timer");
        assert!(
            t.feedthrough().is_empty(),
            "a timer's output follows its timer"
        );
    }
}
