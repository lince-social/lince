//! The one typed form (M5.R4, DOA.1, EVT.T02).
//!
//! Device templates, behavior fragments, bounded expressions, CAD-to-behavior formulas, control
//! maps and Area rules all compile to a [`Form`]; [`check`] is the one unit and type checker and
//! [`Checked::evaluate`] the one evaluator. The form is internal: what a person edits stays a
//! native configurable definition (a Timer's instant, a control map's gain), and no user language
//! is added.
//!
//! A form is a node with ports ([`Port`], each with its type, unit and causality), state slots
//! (stored in its activity's state array, M5.R5), timers, an arena of operations in which every
//! operand comes before its user ([`Op`]), and reactions: on a trigger (start, an input's arrival,
//! a timer), an optional guard, then effects — set a slot, emit an output after a delay, arm or
//! cancel a timer. Every reaction of one event reads the values from before the event.

use lince_wire::stepping::{
    Causality, Dim, Frame, NO_FRAME, Port, PortId, SECOND, Time, Ty, Value,
};

use crate::refusal::Refusal;

/// A node of a form's arena.
pub type NodeIx = u32;
/// A state slot of a form.
pub type StateIx = u16;
/// A timer of a form.
pub type TimerIx = u16;

/// A quantity as an editor holds it: a number in SI base units and its dimension.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quantity {
    pub value: f64,
    pub dim: Dim,
}

impl Quantity {
    pub const fn new(value: f64, dim: Dim) -> Quantity {
        Quantity { value, dim }
    }

    /// A duration in seconds.
    pub const fn seconds(s: f64) -> Quantity {
        Quantity::new(s, Dim::TIME)
    }

    /// The constant the form holds for it.
    pub const fn op(self) -> Op {
        Op::Const(Value::Real(self.value), Ty::real(self.dim))
    }
}

/// One operation. Operands are earlier nodes of the same arena.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Const(Value, Ty),
    /// An input's or a parameter's current value.
    Input(PortId),
    State(StateIx),
    Add(NodeIx, NodeIx),
    Sub(NodeIx, NodeIx),
    Mul(NodeIx, NodeIx),
    Div(NodeIx, NodeIx),
    Neg(NodeIx),
    Lt(NodeIx, NodeIx),
    Le(NodeIx, NodeIx),
    Eq(NodeIx, NodeIx),
    Ne(NodeIx, NodeIx),
    And(NodeIx, NodeIx),
    Or(NodeIx, NodeIx),
    Not(NodeIx),
    /// If the first, the second, else the third.
    Select(NodeIx, NodeIx, NodeIx),
    /// A whole number as a dimensionless real.
    Real(NodeIx),
}

/// A state slot: its name, type and first value.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub name: String,
    pub ty: Ty,
    pub init: Value,
}

/// What starts a reaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// The node joins its activity (or the activity is reset).
    Start,
    Input(PortId),
    Timer(TimerIx),
}

/// What a reaction does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Set(StateIx, NodeIx),
    /// The output takes the value; every connection from it delivers it after `delay` ns plus
    /// the connection's own delay. No delay: the same time, the next microstep.
    Emit {
        port: PortId,
        value: NodeIx,
        delay: Time,
    },
    /// The timer fires after `after` (a duration); arming it again replaces the earlier arming.
    Arm {
        timer: TimerIx,
        after: NodeIx,
    },
    Cancel(TimerIx),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub trigger: Trigger,
    pub guard: Option<NodeIx>,
    pub effects: Vec<Effect>,
}

/// A form before it is checked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    pub name: String,
    pub ports: Vec<Port>,
    pub state: Vec<Slot>,
    pub timers: u16,
    pub nodes: Vec<Op>,
    pub reactions: Vec<Reaction>,
}

impl Form {
    pub fn new(name: &str) -> Form {
        Form {
            name: name.to_string(),
            ..Form::default()
        }
    }

    pub fn port(&mut self, port: Port) -> PortId {
        self.ports.push(port);
        (self.ports.len() - 1) as PortId
    }

    pub fn slot(&mut self, name: &str, ty: Ty, init: Value) -> StateIx {
        self.state.push(Slot {
            name: name.to_string(),
            ty,
            init,
        });
        (self.state.len() - 1) as StateIx
    }

    pub fn timer(&mut self) -> TimerIx {
        self.timers += 1;
        self.timers - 1
    }

    pub fn push(&mut self, op: Op) -> NodeIx {
        self.nodes.push(op);
        (self.nodes.len() - 1) as NodeIx
    }

    pub fn react(&mut self, trigger: Trigger, guard: Option<NodeIx>, effects: Vec<Effect>) {
        self.reactions.push(Reaction {
            trigger,
            guard,
            effects,
        });
    }

    /// The port called `name`.
    pub fn port_named(&self, name: &str) -> Option<PortId> {
        self.ports
            .iter()
            .position(|p| p.name == name)
            .map(|i| i as PortId)
    }
}

/// A form the checker accepted, with the type of every node.
#[derive(Debug, PartialEq)]
pub struct Checked {
    form: Form,
    types: Vec<Ty>,
    feedthrough: Vec<(PortId, PortId)>,
}

impl Checked {
    pub fn form(&self) -> &Form {
        &self.form
    }

    pub fn ty(&self, node: NodeIx) -> Option<Ty> {
        self.types.get(node as usize).copied()
    }

    /// Pairs (input, output) where the input's arrival emits the output at the same time.
    pub fn feedthrough(&self) -> &[(PortId, PortId)] {
        &self.feedthrough
    }

    /// Additional policy for proposed decisions. Use the checked arena's
    /// original operands so a wrapped integer can never appear well-formed.
    pub(crate) fn numeric_result_valid(&self, out: &[Value]) -> bool {
        let whole = |n: NodeIx| out[n as usize].as_int();
        self.form.nodes.iter().zip(out).all(|(&op, &value)| {
            if let Value::Real(v) = value { return v.is_finite(); }
            if !matches!(value,Value::Int(_)) { return true; }
            match op {
                Op::Add(a,b) => whole(a).zip(whole(b)).and_then(|(x,y)|x.checked_add(y)).is_some(),
                Op::Sub(a,b) => whole(a).zip(whole(b)).and_then(|(x,y)|x.checked_sub(y)).is_some(),
                Op::Mul(a,b) => whole(a).zip(whole(b)).and_then(|(x,y)|x.checked_mul(y)).is_some(),
                Op::Div(a,b) => whole(a).zip(whole(b)).and_then(|(x,y)|x.checked_div(y)).is_some(),
                Op::Neg(a) => whole(a).and_then(i64::checked_neg).is_some(),
                _ => true,
            }
        })
    }

    /// The one evaluator: every node, in order, over the node's port values and state slots,
    /// into `out` (cleared first). A checked form never meets values of the wrong kind; integer
    /// arithmetic wraps and an integer division by zero gives 0.
    pub fn evaluate(&self, ports: &[Value], state: &[Value], out: &mut Vec<Value>) {
        out.clear();
        for op in &self.form.nodes {
            let at = |n: NodeIx| out[n as usize];
            let v = match *op {
                Op::Const(v, _) => v,
                Op::Input(p) => ports[p as usize],
                Op::State(s) => state[s as usize],
                Op::Add(a, b) => arith(at(a), at(b), i64::wrapping_add, |x, y| x + y),
                Op::Sub(a, b) => arith(at(a), at(b), i64::wrapping_sub, |x, y| x - y),
                Op::Mul(a, b) => arith(at(a), at(b), i64::wrapping_mul, |x, y| x * y),
                Op::Div(a, b) => arith(
                    at(a),
                    at(b),
                    |x, y| x.checked_div(y).unwrap_or(0),
                    |x, y| x / y,
                ),
                Op::Neg(a) => match at(a) {
                    Value::Int(x) => Value::Int(x.wrapping_neg()),
                    Value::Real(x) => Value::Real(-x),
                    other => other,
                },
                Op::Lt(a, b) => Value::Bool(less(at(a), at(b))),
                Op::Le(a, b) => Value::Bool(less(at(a), at(b)) || at(a) == at(b)),
                Op::Eq(a, b) => Value::Bool(at(a) == at(b)),
                Op::Ne(a, b) => Value::Bool(at(a) != at(b)),
                Op::And(a, b) => Value::Bool(truth(at(a)) && truth(at(b))),
                Op::Or(a, b) => Value::Bool(truth(at(a)) || truth(at(b))),
                Op::Not(a) => Value::Bool(!truth(at(a))),
                Op::Select(c, a, b) => {
                    if truth(at(c)) {
                        at(a)
                    } else {
                        at(b)
                    }
                }
                Op::Real(a) => match at(a) {
                    Value::Int(x) => Value::Real(x as f64),
                    other => other,
                },
            };
            out.push(v);
        }
    }
}

fn arith(a: Value, b: Value, int: fn(i64, i64) -> i64, real: fn(f64, f64) -> f64) -> Value {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => Value::Int(int(x, y)),
        (Value::Real(x), Value::Real(y)) => Value::Real(real(x, y)),
        _ => a,
    }
}

fn less(a: Value, b: Value) -> bool {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x < y,
        (Value::Real(x), Value::Real(y)) => x < y,
        (Value::Bool(x), Value::Bool(y)) => !x && y,
        _ => false,
    }
}

fn truth(v: Value) -> bool {
    v.as_bool().unwrap_or(false)
}

/// A duration value in seconds as kernel time: rounded to the nanosecond; 0 for a negative or
/// non-finite duration.
pub fn duration(v: Value) -> Time {
    match v.as_real() {
        Some(s) if s.is_finite() && s > 0.0 => (s * SECOND as f64).round() as Time,
        _ => 0,
    }
}

/// The one checker: types every node, then every reaction; refuses mismatched units, frames and
/// kinds, ports used against their causality, and references out of range.
pub fn check(form: Form) -> Result<Checked, Refusal> {
    for slot in &form.state {
        if !slot.init.fits(slot.ty) {
            return Err(Refusal::BadConstant {
                name: format!("{}.{}", form.name, slot.name),
            });
        }
    }
    let mut types: Vec<Ty> = Vec::with_capacity(form.nodes.len());
    for (i, op) in form.nodes.iter().enumerate() {
        let operand = |n: NodeIx| -> Result<Ty, Refusal> {
            types
                .get(n as usize)
                .copied()
                .ok_or(Refusal::ForwardReference { node: i as NodeIx })
        };
        let ty = match *op {
            Op::Const(v, ty) => {
                if !v.fits(ty) {
                    return Err(Refusal::BadConstant {
                        name: format!("{} node {i}", form.name),
                    });
                }
                ty
            }
            Op::Input(p) => {
                let port = form
                    .ports
                    .get(p as usize)
                    .ok_or(Refusal::UnknownPort { port: p })?;
                if port.causality == Causality::Output {
                    return Err(Refusal::Causality {
                        port: format!("{}.{}", form.name, port.name),
                        expected: Causality::Input,
                        found: port.causality,
                    });
                }
                port.ty
            }
            Op::State(s) => {
                form.state
                    .get(s as usize)
                    .ok_or(Refusal::UnknownState { slot: s })?
                    .ty
            }
            Op::Add(a, b) => additive("+", operand(a)?, operand(b)?)?,
            Op::Sub(a, b) => additive("-", operand(a)?, operand(b)?)?,
            Op::Mul(a, b) => multiplicative("×", operand(a)?, operand(b)?, false)?,
            Op::Div(a, b) => multiplicative("/", operand(a)?, operand(b)?, true)?,
            Op::Neg(a) => match operand(a)? {
                Ty::Bool => {
                    return Err(Refusal::Expected {
                        what: "a number",
                        found: Ty::Bool,
                    });
                }
                t => t,
            },
            Op::Lt(a, b) => {
                additive("<", operand(a)?, operand(b)?)?;
                Ty::Bool
            }
            Op::Le(a, b) => {
                additive("≤", operand(a)?, operand(b)?)?;
                Ty::Bool
            }
            Op::Eq(a, b) | Op::Ne(a, b) => {
                let (l, r) = (operand(a)?, operand(b)?);
                if !(l == Ty::Bool && r == Ty::Bool) {
                    additive("=", l, r)?;
                }
                Ty::Bool
            }
            Op::And(a, b) | Op::Or(a, b) => {
                truth_ty(operand(a)?)?;
                truth_ty(operand(b)?)?;
                Ty::Bool
            }
            Op::Not(a) => {
                truth_ty(operand(a)?)?;
                Ty::Bool
            }
            Op::Select(c, a, b) => {
                truth_ty(operand(c)?)?;
                same("if", operand(a)?, operand(b)?)?
            }
            Op::Real(a) => match operand(a)? {
                Ty::Int => Ty::real(Dim::NONE),
                found => {
                    return Err(Refusal::Expected {
                        what: "a whole number",
                        found,
                    });
                }
            },
        };
        types.push(ty);
    }
    let node_ty = |n: NodeIx| -> Result<Ty, Refusal> {
        types
            .get(n as usize)
            .copied()
            .ok_or(Refusal::ForwardReference { node: n })
    };
    let port_of = |p: PortId, want: Causality| -> Result<Ty, Refusal> {
        let port = form
            .ports
            .get(p as usize)
            .ok_or(Refusal::UnknownPort { port: p })?;
        if port.causality != want {
            return Err(Refusal::Causality {
                port: format!("{}.{}", form.name, port.name),
                expected: want,
                found: port.causality,
            });
        }
        Ok(port.ty)
    };
    let timer = |t: TimerIx| -> Result<(), Refusal> {
        if t < form.timers {
            Ok(())
        } else {
            Err(Refusal::UnknownTimer { timer: t })
        }
    };
    let mut feedthrough = Vec::new();
    for reaction in &form.reactions {
        match reaction.trigger {
            Trigger::Start => {}
            Trigger::Input(p) => {
                port_of(p, Causality::Input)?;
            }
            Trigger::Timer(t) => timer(t)?,
        }
        if let Some(g) = reaction.guard {
            truth_ty(node_ty(g)?)?;
        }
        for effect in &reaction.effects {
            match *effect {
                Effect::Set(s, n) => {
                    let slot = form
                        .state
                        .get(s as usize)
                        .ok_or(Refusal::UnknownState { slot: s })?;
                    same("=", slot.ty, node_ty(n)?)?;
                }
                Effect::Emit { port, value, delay } => {
                    let out = port_of(port, Causality::Output)?;
                    same("→", out, node_ty(value)?)?;
                    if let (Trigger::Input(input), 0) = (reaction.trigger, delay) {
                        feedthrough.push((input, port));
                    }
                }
                Effect::Arm { timer: t, after } => {
                    timer(t)?;
                    match node_ty(after)? {
                        Ty::Real { dim, .. } if dim == Dim::TIME => {}
                        Ty::Real { dim, .. } => {
                            return Err(Refusal::UnitMismatch {
                                op: "after",
                                left: Dim::TIME,
                                right: dim,
                            });
                        }
                        found => {
                            return Err(Refusal::Expected {
                                what: "a duration",
                                found,
                            });
                        }
                    }
                }
                Effect::Cancel(t) => timer(t)?,
            }
        }
    }
    feedthrough.sort_unstable();
    feedthrough.dedup();
    Ok(Checked {
        form,
        types,
        feedthrough,
    })
}

fn truth_ty(t: Ty) -> Result<(), Refusal> {
    if t == Ty::Bool {
        Ok(())
    } else {
        Err(Refusal::Expected {
            what: "a truth value",
            found: t,
        })
    }
}

fn join(op: &'static str, a: Frame, b: Frame) -> Result<Frame, Refusal> {
    if a == NO_FRAME {
        Ok(b)
    } else if b == NO_FRAME || a == b {
        Ok(a)
    } else {
        Err(Refusal::FrameMismatch {
            op,
            left: a,
            right: b,
        })
    }
}

/// Addition, subtraction and comparison: the same kind, the same dimension, compatible frames.
fn additive(op: &'static str, l: Ty, r: Ty) -> Result<Ty, Refusal> {
    match (l, r) {
        (Ty::Int, Ty::Int) => Ok(Ty::Int),
        (Ty::Real { dim: a, frame: fa }, Ty::Real { dim: b, frame: fb }) => {
            if a != b {
                return Err(Refusal::UnitMismatch {
                    op,
                    left: a,
                    right: b,
                });
            }
            Ok(Ty::Real {
                dim: a,
                frame: join(op, fa, fb)?,
            })
        }
        _ => Err(Refusal::TypeMismatch {
            op,
            left: l,
            right: r,
        }),
    }
}

fn multiplicative(op: &'static str, l: Ty, r: Ty, divide: bool) -> Result<Ty, Refusal> {
    match (l, r) {
        (Ty::Int, Ty::Int) => Ok(Ty::Int),
        (Ty::Real { dim: a, frame: fa }, Ty::Real { dim: b, frame: fb }) => Ok(Ty::Real {
            dim: if divide { a.per(b) } else { a.times(b) },
            frame: join(op, fa, fb)?,
        }),
        _ => Err(Refusal::TypeMismatch {
            op,
            left: l,
            right: r,
        }),
    }
}

/// An assignment, an emission or the two branches of a choice: the same type exactly.
fn same(op: &'static str, l: Ty, r: Ty) -> Result<Ty, Refusal> {
    match (l, r) {
        (Ty::Real { dim: a, .. }, Ty::Real { dim: b, .. }) if a != b => {
            Err(Refusal::UnitMismatch {
                op,
                left: a,
                right: b,
            })
        }
        (Ty::Real { frame: a, .. }, Ty::Real { frame: b, .. }) if a != b => {
            Err(Refusal::FrameMismatch {
                op,
                left: a,
                right: b,
            })
        }
        _ if l != r => Err(Refusal::TypeMismatch {
            op,
            left: l,
            right: r,
        }),
        _ => Ok(l),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn length() -> Ty {
        Ty::real(Dim::LENGTH)
    }

    #[test]
    fn a_form_is_typed_node_by_node_and_evaluated_once() {
        let mut f = Form::new("Spring");
        let x = f.port(Port::input("x", length()));
        let force = f.port(Port::output(
            "force",
            Ty::real(Dim::MASS.times(Dim::LENGTH).per(Dim::TIME).per(Dim::TIME)),
        ));
        let xi = f.push(Op::Input(x));
        let k = f.push(Quantity::new(-3.0, Dim::MASS.per(Dim::TIME).per(Dim::TIME)).op());
        let fx = f.push(Op::Mul(k, xi));
        f.react(
            Trigger::Input(x),
            None,
            vec![Effect::Emit {
                port: force,
                value: fx,
                delay: 0,
            }],
        );
        let checked = check(f).expect("a spring's force is in newtons");
        assert_eq!(checked.feedthrough(), &[(x, force)]);
        let mut out = Vec::new();
        checked.evaluate(&[Value::Real(2.0), Value::Real(0.0)], &[], &mut out);
        assert_eq!(out[fx as usize], Value::Real(-6.0));
    }

    #[test]
    fn the_checker_refuses_units_frames_kinds_and_causality() {
        let mut f = Form::new("Bad");
        let a = f.port(Port::input("a", length()));
        let b = f.port(Port::input("b", Ty::real(Dim::TIME)));
        let na = f.push(Op::Input(a));
        let nb = f.push(Op::Input(b));
        f.push(Op::Add(na, nb));
        assert_eq!(
            check(f),
            Err(Refusal::UnitMismatch {
                op: "+",
                left: Dim::LENGTH,
                right: Dim::TIME
            })
        );

        let mut f = Form::new("Frames");
        let a = f.port(Port::input(
            "a",
            Ty::Real {
                dim: Dim::LENGTH,
                frame: 1,
            },
        ));
        let b = f.port(Port::input(
            "b",
            Ty::Real {
                dim: Dim::LENGTH,
                frame: 2,
            },
        ));
        let na = f.push(Op::Input(a));
        let nb = f.push(Op::Input(b));
        f.push(Op::Sub(na, nb));
        assert_eq!(
            check(f),
            Err(Refusal::FrameMismatch {
                op: "-",
                left: 1,
                right: 2
            })
        );

        let mut f = Form::new("Reads");
        let out = f.port(Port::output("out", Ty::Int));
        f.push(Op::Input(out));
        assert!(matches!(check(f), Err(Refusal::Causality { .. })));

        let mut f = Form::new("Ahead");
        f.push(Op::Neg(1));
        assert_eq!(check(f), Err(Refusal::ForwardReference { node: 0 }));

        let mut f = Form::new("Late");
        let t = f.timer();
        let wrong = f.push(Quantity::new(1.0, Dim::LENGTH).op());
        f.react(
            Trigger::Start,
            None,
            vec![Effect::Arm {
                timer: t,
                after: wrong,
            }],
        );
        assert_eq!(
            check(f),
            Err(Refusal::UnitMismatch {
                op: "after",
                left: Dim::TIME,
                right: Dim::LENGTH
            })
        );
    }

    #[test]
    fn a_duration_rounds_to_the_nanosecond() {
        assert_eq!(duration(Value::Real(1.0)), SECOND);
        assert_eq!(duration(Value::Real(1.5e-9)), 2);
        assert_eq!(duration(Value::Real(-1.0)), 0);
        assert_eq!(duration(Value::Real(f64::NAN)), 0);
    }
}
