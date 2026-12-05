//! Two authoring paths onto the one typed form: a bounded expression typed in an editor, and a
//! control map set in a panel's fields. Both build a [`Form`] and hand it to the one checker,
//! [`check`]; neither types or evaluates anything itself (M5.R4: one checker, no second
//! evaluator).

use lince_wire::stepping::{Causality, Port, Ty, Value};

use crate::form::{Checked, Effect, Form, NodeIx, Op, Quantity, Trigger, check};
use crate::refusal::Refusal;
use crate::units::unit;

/// A bounded expression over named inputs, emitted on `output` whenever an input arrives:
/// numbers with an optional unit (`2 s`, `3.5 mm`), `true` and `false`, the inputs' names,
/// `+ - * /`, comparisons (`< <= > >= == !=`), `and`, `or`, `not`, `if … then … else …` and
/// parentheses.
pub fn expression(
    name: &str,
    text: &str,
    inputs: &[Port],
    output: Port,
) -> Result<Checked, Refusal> {
    let mut form = Form::new(name);
    let mut ins = Vec::new();
    for p in inputs {
        ins.push(form.port(Port {
            causality: Causality::Input,
            ..p.clone()
        }));
    }
    let out = form.port(Port {
        causality: Causality::Output,
        ..output
    });
    let tokens = lex(text)?;
    let mut parser = Parser {
        tokens: &tokens,
        at: 0,
        end: text.len(),
        form: &mut form,
    };
    let root = parser.expr()?;
    if let Some((at, _)) = parser.tokens.get(parser.at) {
        return Err(Refusal::Syntax {
            at: *at,
            what: "expected the end of the expression".into(),
        });
    }
    for i in ins {
        form.react(
            Trigger::Input(i),
            None,
            vec![Effect::Emit {
                port: out,
                value: root,
                delay: 0,
            }],
        );
    }
    check(form)
}

/// A control map: an output that follows an input, `output = input × gain + offset`.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlMap {
    pub name: String,
    pub input: Port,
    pub gain: Quantity,
    pub offset: Quantity,
    pub output: Port,
}

pub fn control_map(map: &ControlMap) -> Result<Checked, Refusal> {
    let mut form = Form::new(&map.name);
    let input = form.port(Port {
        causality: Causality::Input,
        ..map.input.clone()
    });
    let output = form.port(Port {
        causality: Causality::Output,
        ..map.output.clone()
    });
    let x = form.push(Op::Input(input));
    let gain = form.push(map.gain.op());
    let scaled = form.push(Op::Mul(x, gain));
    let offset = form.push(map.offset.op());
    let y = form.push(Op::Add(scaled, offset));
    form.react(
        Trigger::Input(input),
        None,
        vec![Effect::Emit {
            port: output,
            value: y,
            delay: 0,
        }],
    );
    check(form)
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num { value: f64, whole: Option<i64> },
    Word(String),
    Sym(&'static str),
}

const SYMBOLS: [&str; 12] = [
    "<=", ">=", "==", "!=", "+", "-", "*", "/", "(", ")", "<", ">",
];

fn lex(text: &str) -> Result<Vec<(usize, Tok)>, Refusal> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let Some(c) = rest.chars().next() else { break };
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && rest[1..].starts_with(|d: char| d.is_ascii_digit())) {
            let mut len = 0;
            let mut seen_e = false;
            let bytes = rest.as_bytes();
            while len < bytes.len() {
                let b = bytes[len];
                let sign_after_e = (b == b'+' || b == b'-')
                    && len > 0
                    && (bytes[len - 1] == b'e' || bytes[len - 1] == b'E');
                if b.is_ascii_digit() || b == b'.' || sign_after_e {
                    len += 1;
                } else if (b == b'e' || b == b'E')
                    && !seen_e
                    && bytes
                        .get(len + 1)
                        .is_some_and(|n| n.is_ascii_digit() || *n == b'+' || *n == b'-')
                {
                    seen_e = true;
                    len += 1;
                } else {
                    break;
                }
            }
            let s = &rest[..len];
            let value: f64 = s.parse().map_err(|_| Refusal::Syntax {
                at: i,
                what: format!("“{s}” is not a number"),
            })?;
            let whole = if s.contains(['.', 'e', 'E']) {
                None
            } else {
                s.parse::<i64>().ok()
            };
            out.push((i, Tok::Num { value, whole }));
            i += len;
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let len: usize = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .map(char::len_utf8)
                .sum();
            out.push((i, Tok::Word(rest[..len].to_string())));
            i += len;
            continue;
        }
        match SYMBOLS.iter().copied().find(|s| rest.starts_with(*s)) {
            Some(s) => {
                out.push((i, Tok::Sym(s)));
                i += s.len();
            }
            None => {
                return Err(Refusal::Syntax {
                    at: i,
                    what: format!("“{c}” is not part of an expression"),
                });
            }
        }
    }
    Ok(out)
}

struct Parser<'a> {
    tokens: &'a [(usize, Tok)],
    at: usize,
    end: usize,
    form: &'a mut Form,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Tok> {
        self.tokens.get(self.at).map(|t| &t.1)
    }

    fn offset(&self) -> usize {
        self.tokens.get(self.at).map_or(self.end, |t| t.0)
    }

    fn sym(&mut self, s: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Sym(x)) if *x == s) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn word(&mut self, w: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Word(x)) if x == w) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect_word(&mut self, w: &str) -> Result<(), Refusal> {
        if self.word(w) {
            Ok(())
        } else {
            Err(Refusal::Syntax {
                at: self.offset(),
                what: format!("expected “{w}”"),
            })
        }
    }

    fn push(&mut self, op: Op) -> NodeIx {
        self.form.push(op)
    }

    fn expr(&mut self) -> Result<NodeIx, Refusal> {
        if self.word("if") {
            let c = self.expr()?;
            self.expect_word("then")?;
            let a = self.expr()?;
            self.expect_word("else")?;
            let b = self.expr()?;
            return Ok(self.push(Op::Select(c, a, b)));
        }
        let mut l = self.and()?;
        while self.word("or") {
            let r = self.and()?;
            l = self.push(Op::Or(l, r));
        }
        Ok(l)
    }

    fn and(&mut self) -> Result<NodeIx, Refusal> {
        let mut l = self.not()?;
        while self.word("and") {
            let r = self.not()?;
            l = self.push(Op::And(l, r));
        }
        Ok(l)
    }

    fn not(&mut self) -> Result<NodeIx, Refusal> {
        if self.word("not") {
            let a = self.not()?;
            return Ok(self.push(Op::Not(a)));
        }
        self.compare()
    }

    fn compare(&mut self) -> Result<NodeIx, Refusal> {
        let l = self.sum()?;
        for s in ["<=", ">=", "==", "!=", "<", ">"] {
            if self.sym(s) {
                let r = self.sum()?;
                let op = match s {
                    "<=" => Op::Le(l, r),
                    ">=" => Op::Le(r, l),
                    "==" => Op::Eq(l, r),
                    "!=" => Op::Ne(l, r),
                    "<" => Op::Lt(l, r),
                    _ => Op::Lt(r, l),
                };
                return Ok(self.push(op));
            }
        }
        Ok(l)
    }

    fn sum(&mut self) -> Result<NodeIx, Refusal> {
        let mut l = self.product()?;
        loop {
            if self.sym("+") {
                let r = self.product()?;
                l = self.push(Op::Add(l, r));
            } else if self.sym("-") {
                let r = self.product()?;
                l = self.push(Op::Sub(l, r));
            } else {
                return Ok(l);
            }
        }
    }

    fn product(&mut self) -> Result<NodeIx, Refusal> {
        let mut l = self.unary()?;
        loop {
            if self.sym("*") {
                let r = self.unary()?;
                l = self.push(Op::Mul(l, r));
            } else if self.sym("/") {
                let r = self.unary()?;
                l = self.push(Op::Div(l, r));
            } else {
                return Ok(l);
            }
        }
    }

    fn unary(&mut self) -> Result<NodeIx, Refusal> {
        if self.sym("-") {
            let a = self.unary()?;
            return Ok(self.push(Op::Neg(a)));
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<NodeIx, Refusal> {
        let at = self.offset();
        let Some(tok) = self.peek().cloned() else {
            return Err(Refusal::Syntax {
                at,
                what: "the expression ends too soon".into(),
            });
        };
        self.at += 1;
        match tok {
            Tok::Num { value, whole } => {
                if let Some(Tok::Word(w)) = self.peek()
                    && let Some((dim, factor)) = unit(w)
                {
                    self.at += 1;
                    return Ok(self.push(Quantity::new(value * factor, dim).op()));
                }
                Ok(self.push(match whole {
                    Some(i) => Op::Const(Value::Int(i), Ty::Int),
                    None => Quantity::new(value, lince_wire::stepping::Dim::NONE).op(),
                }))
            }
            Tok::Sym("(") => {
                let e = self.expr()?;
                if self.sym(")") {
                    Ok(e)
                } else {
                    Err(Refusal::Syntax {
                        at: self.offset(),
                        what: "expected “)”".into(),
                    })
                }
            }
            Tok::Word(w) if w == "true" || w == "false" => {
                Ok(self.push(Op::Const(Value::Bool(w == "true"), Ty::Bool)))
            }
            Tok::Word(w) => match self.form.port_named(&w) {
                Some(p) => Ok(self.push(Op::Input(p))),
                None => Err(Refusal::UnknownName(w)),
            },
            Tok::Sym(s) => Err(Refusal::Syntax {
                at,
                what: format!("unexpected “{s}”"),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::stepping::Dim;

    fn length() -> Port {
        Port::input("length", Ty::real(Dim::LENGTH))
    }

    fn result() -> Port {
        Port::output("result", Ty::real(Dim::LENGTH))
    }

    #[test]
    fn mismatched_units_are_refused_by_the_one_checker_from_two_editors() {
        let typed = expression("Formula", "length + 2 s", &[length()], result());
        let mapped = control_map(&ControlMap {
            name: "Control map".into(),
            input: length(),
            gain: Quantity::new(1.0, Dim::NONE),
            offset: Quantity::seconds(2.0),
            output: result(),
        });
        let expected = Refusal::UnitMismatch {
            op: "+",
            left: Dim::LENGTH,
            right: Dim::TIME,
        };
        assert_eq!(typed, Err(expected.clone()));
        assert_eq!(mapped, Err(expected));
        assert_eq!(
            typed.expect_err("refused").to_string(),
            "Mismatched units: m + s"
        );
    }

    #[test]
    fn the_same_quantity_passes_from_both_editors_and_evaluates_alike() {
        let typed =
            expression("Formula", "length * 2.0 + 3 mm", &[length()], result()).expect("checked");
        let mapped = control_map(&ControlMap {
            name: "Control map".into(),
            input: length(),
            gain: Quantity::new(2.0, Dim::NONE),
            offset: Quantity::new(0.003, Dim::LENGTH),
            output: result(),
        })
        .expect("checked");
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let ports = [Value::Real(1.0), Value::Real(0.0)];
        typed.evaluate(&ports, &[], &mut a);
        mapped.evaluate(&ports, &[], &mut b);
        assert_eq!(a.last(), b.last());
        assert_eq!(a.last(), Some(&Value::Real(2.003)));
    }

    #[test]
    fn expressions_read_conditions_and_refuse_what_does_not_read() {
        let flag = Port::output("on", Ty::Bool);
        let speed = Port::input("speed", Ty::real(Dim::LENGTH.per(Dim::TIME)));
        assert!(
            expression(
                "Rule",
                "if speed > 2 m / 1 s and not false then true else speed == 0 m / 1 s",
                &[speed.clone()],
                flag.clone()
            )
            .is_ok()
        );
        assert_eq!(
            expression("Rule", "nobody > 1", &[speed.clone()], flag.clone()),
            Err(Refusal::UnknownName("nobody".into()))
        );
        assert!(matches!(
            expression("Rule", "speed > (1 m", &[speed.clone()], flag.clone()),
            Err(Refusal::Syntax { .. })
        ));
        assert!(matches!(
            expression("Rule", "speed $ 1", &[speed], flag),
            Err(Refusal::Syntax { at: 6, .. })
        ));
    }
}
