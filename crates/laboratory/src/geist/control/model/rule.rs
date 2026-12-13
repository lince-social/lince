//! A typed expression language with forward jumps only. No bytecode is
//! accepted on disk. Compiling the editable source checks port widths, types,
//! arity and bounds, including the arms that may never be taken.

use super::{MAX_REGISTERS, Requirements, charge};
use std::sync::Arc;

pub const RULE_HELP: &str = "Read x0, x1, … in input order. Assign m0 through m255 before the results, e.g. m0 = 0.9*m0 + 0.1*x0; clamp(m0, -1, 1), x1 > 0. Registers start at zero and update in order. Separate results with commas. Comparisons return true (1) or false (0). Use if(x0 != 0, x1/x0, 0) to guard partial expressions. Operators + - * / % ^ == != < <= > >= && || !. Constants pi, tau, e. Functions abs, sin, cos, tan, asin, acos, atan, atan2, tanh, sigmoid, sqrt, exp, log, log10, floor, ceil, round, sign, min, max, hypot, pow, clamp, deg, rad.";

const MAX_SOURCE: usize = 64 * 1024;
const MAX_CODE: usize = 16 * 1024;
const MAX_DEPTH: usize = 64;
const REGISTERS: usize = 256;
// At most two saved operands per nested expression (clamp), plus its value.
const STACK: usize = 2 * MAX_DEPTH + 1;

pub(super) fn validate_length(text: &str) -> Result<(), String> {
    if text.is_empty() || text.len() > MAX_SOURCE || !text.is_ascii() {
        return Err("a rule needs 1 to 65536 ASCII bytes".into());
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Type {
    Number,
    Boolean,
}

impl Type {
    fn expect(self, other: Self) -> Result<(), String> {
        if self != other {
            return Err(match other {
                Self::Number => "expected a number",
                Self::Boolean => "expected a Boolean condition, e.g. x0 > 0",
            }
            .into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Op {
    Literal(f64),
    Input(usize),
    Register(usize),
    Store(usize),
    Output(usize),
    Unary(fn(f64) -> f64),
    Binary(fn(f64, f64) -> f64),
    Clamp,
    IfFalse(usize),
    Jump(usize),
    ShortCircuit(bool, usize),
}

#[derive(Clone)]
pub(super) struct Machine {
    code: Arc<[Op]>,
    stack: Vec<f64>,
}

fn boolean(value: bool) -> f64 {
    f64::from(u8::from(value))
}

impl Machine {
    pub fn run(
        &mut self,
        input: &[f64],
        output: &mut [f64],
        state: &mut [f64],
    ) -> Result<(), String> {
        let stack = &mut self.stack;
        let mut sp = 0;
        let mut pc = 0;
        while pc < self.code.len() {
            let op = self.code[pc];
            pc += 1;
            let value = match op {
                Op::Literal(x) => x,
                Op::Input(index) => input[index],
                Op::Register(index) => state[index],
                Op::Store(index) => {
                    sp -= 1;
                    state[index] = stack[sp];
                    continue;
                }
                Op::Output(index) => {
                    sp -= 1;
                    output[index] = stack[sp];
                    continue;
                }
                Op::Unary(f) => {
                    sp -= 1;
                    f(stack[sp])
                }
                Op::Binary(f) => {
                    sp -= 2;
                    f(stack[sp], stack[sp + 1])
                }
                Op::Clamp => {
                    sp -= 3;
                    let (low, high) = (stack[sp + 1], stack[sp + 2]);
                    if low > high {
                        return Err("reversed clamp limits".into());
                    }
                    stack[sp].clamp(low, high)
                }
                Op::IfFalse(target) => {
                    sp -= 1;
                    if stack[sp] == 0. {
                        pc = target;
                    }
                    continue;
                }
                Op::Jump(target) => {
                    pc = target;
                    continue;
                }
                Op::ShortCircuit(value, target) => {
                    if (stack[sp - 1] != 0.) == value {
                        pc = target;
                    } else {
                        sp -= 1;
                    }
                    continue;
                }
            };
            if !value.is_finite() {
                return Err(format!("non-finite result at rule instruction {pc}"));
            }
            stack[sp] = value;
            sp += 1;
        }
        Ok(())
    }
}

fn tokens(mut text: &str) -> Result<Vec<&str>, String> {
    let mut words = Vec::new();
    while !text.is_empty() {
        let bytes = text.as_bytes();
        let mut n = 1;
        match bytes[0] {
            b' ' | b'\t' | b'\n' | b'\r' => {
                text = &text[1..];
                continue;
            }
            b'#' => {
                text = text.split_once('\n').map_or("", |(_, rest)| rest);
                continue;
            }
            b'a'..=b'z' | b'A'..=b'Z' => {
                while bytes.get(n).is_some_and(u8::is_ascii_alphanumeric) {
                    n += 1;
                }
            }
            b'0'..=b'9' | b'.' => {
                while bytes
                    .get(n)
                    .is_some_and(|c| *c == b'.' || c.is_ascii_digit())
                {
                    n += 1;
                }
                if matches!(bytes.get(n), Some(b'e' | b'E')) {
                    n += 1;
                    if matches!(bytes.get(n), Some(b'-' | b'+')) {
                        n += 1;
                    }
                    while bytes.get(n).is_some_and(u8::is_ascii_digit) {
                        n += 1;
                    }
                }
            }
            _ if matches!(text.get(..2), Some("<=" | ">=" | "==" | "!=" | "&&" | "||")) => n = 2,
            b'+' | b'-' | b'*' | b'/' | b'%' | b'^' | b'!' | b'=' | b'<' | b'>' | b',' | b'('
            | b')' | b';' => {}
            c => return Err(format!("unexpected character '{}'", char::from(c))),
        }
        words.push(&text[..n]);
        text = &text[n..];
    }
    Ok(words)
}

struct Parser<'a> {
    tokens: Vec<&'a str>,
    pos: usize,
    inputs: usize,
    base: usize,
    registers: usize,
    code: Vec<Op>,
}

fn index(word: &str, prefix: char, limit: usize) -> Result<usize, String> {
    word.strip_prefix(prefix)
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|&n| n < limit)
        .ok_or_else(|| format!("expected {prefix}0 through {prefix}{}", limit - 1))
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &'a str {
        self.tokens.get(self.pos).copied().unwrap_or("")
    }

    fn eat(&mut self, word: &str) -> bool {
        if self.peek() != word {
            return false;
        }
        self.pos += 1;
        true
    }

    fn require(&mut self, word: &str) -> Result<(), String> {
        if self.eat(word) {
            Ok(())
        } else {
            Err(format!("expected '{word}'"))
        }
    }

    fn register(&mut self, word: &str) -> Result<usize, String> {
        let slot = index(word, 'm', REGISTERS)?;
        self.registers = self.registers.max(slot + 1);
        Ok(self.base + slot)
    }

    fn program(&mut self, outputs: usize) -> Result<(), String> {
        while self.tokens.get(self.pos + 1) == Some(&"=") {
            let slot = self.register(self.peek())?;
            self.pos += 2;
            self.expr(0, 1)?;
            self.code.push(Op::Store(slot));
            self.require(";")?;
        }
        for i in 0..outputs {
            if i > 0 {
                self.require(",")?;
            }
            self.expr(0, 1)?;
            self.code.push(Op::Output(i));
        }
        self.eat(";");
        if self.pos != self.tokens.len() {
            return Err(format!("unexpected token after {outputs} result(s)"));
        }
        Ok(())
    }

    /// Precedence climbing. Power binds tighter than unary minus and is
    /// right-associative. Each recursive call consumes at least one token.
    fn expr(&mut self, min: u8, depth: usize) -> Result<Type, String> {
        if depth > MAX_DEPTH {
            return Err("expression nesting exceeds 64".into());
        }
        let mut ty = self.atom(depth)?;
        loop {
            let op = self.peek();
            let prec = match op {
                "||" => 1,
                "&&" => 2,
                "==" | "!=" => 3,
                ">" | "<" | ">=" | "<=" => 4,
                "+" | "-" => 5,
                "*" | "/" | "%" => 6,
                "^" => 8,
                _ => break,
            };
            if prec < min {
                break;
            }
            self.pos += 1;
            if matches!(op, "&&" | "||") {
                ty.expect(Type::Boolean)?;
                let jump = self.code.len();
                self.code.push(Op::Jump(0));
                self.expr(prec + 1, depth + 1)?.expect(Type::Boolean)?;
                self.code[jump] = Op::ShortCircuit(op == "||", self.code.len());
                continue;
            }
            if prec != 3 {
                ty.expect(Type::Number)?;
            }
            self.expr(if op == "^" { prec } else { prec + 1 }, depth + 1)?
                .expect(ty)?;
            ty = if prec <= 4 {
                Type::Boolean
            } else {
                Type::Number
            };
            self.code.push(Op::Binary(match op {
                "+" => |a, b| a + b,
                "-" => |a, b| a - b,
                "*" => |a, b| a * b,
                "/" => |a, b| a / b,
                "%" => |a, b| a % b,
                "^" => f64::powf,
                "==" => |a, b| boolean(a == b),
                "!=" => |a, b| boolean(a != b),
                "<" => |a, b| boolean(a < b),
                ">" => |a, b| boolean(a > b),
                "<=" => |a, b| boolean(a <= b),
                ">=" => |a, b| boolean(a >= b),
                _ => return Err("unknown binary operator".into()),
            }));
        }
        Ok(ty)
    }

    fn atom(&mut self, depth: usize) -> Result<Type, String> {
        use std::f64::consts::{E, PI, TAU};
        let token = self.peek();
        if token.is_empty() {
            return Err("expected expression".into());
        }
        self.pos += 1;
        let mut ty = Type::Number;
        let op = match token {
            "(" => {
                ty = self.expr(0, depth + 1)?;
                self.require(")")?;
                return Ok(ty);
            }
            "!" => {
                ty = Type::Boolean;
                self.expr(7, depth + 1)?.expect(ty)?;
                Op::Unary(|x| boolean(x == 0.))
            }
            "-" | "+" => {
                self.expr(7, depth + 1)?.expect(ty)?;
                if token == "+" {
                    return Ok(ty);
                }
                Op::Unary(|x| -x)
            }
            "true" | "false" => {
                ty = Type::Boolean;
                Op::Literal(boolean(token == "true"))
            }
            "pi" => Op::Literal(PI),
            "tau" => Op::Literal(TAU),
            "e" => Op::Literal(E),
            _ if self.eat("(") => return self.call(token, depth),
            _ if token.starts_with('x') => Op::Input(index(token, 'x', self.inputs)?),
            _ if token.starts_with('m') => Op::Register(self.register(token)?),
            _ => Op::Literal(
                token
                    .parse::<f64>()
                    .ok()
                    .filter(|x| x.is_finite())
                    .ok_or("expected a finite number, variable or function")?,
            ),
        };
        self.code.push(op);
        Ok(ty)
    }

    fn call(&mut self, name: &str, depth: usize) -> Result<Type, String> {
        let first = self.expr(0, depth + 1)?;
        if name == "if" {
            first.expect(Type::Boolean)?;
            self.require(",")?;
            let skip_yes = self.code.len();
            self.code.push(Op::Jump(0));
            let ty = self.expr(0, depth + 1)?;
            self.require(",")?;
            let skip_no = self.code.len();
            self.code.push(Op::Jump(0));
            self.code[skip_yes] = Op::IfFalse(skip_no + 1);
            self.expr(0, depth + 1)?.expect(ty)?;
            self.require(")")?;
            self.code[skip_no] = Op::Jump(self.code.len());
            return Ok(ty);
        }
        first.expect(Type::Number)?;
        let op = match name {
            "sin" => Op::Unary(f64::sin),
            "cos" => Op::Unary(f64::cos),
            "tan" => Op::Unary(f64::tan),
            "asin" => Op::Unary(f64::asin),
            "acos" => Op::Unary(f64::acos),
            "atan" => Op::Unary(f64::atan),
            "tanh" => Op::Unary(f64::tanh),
            "exp" => Op::Unary(f64::exp),
            "log" => Op::Unary(f64::ln),
            "log10" => Op::Unary(f64::log10),
            "sqrt" => Op::Unary(f64::sqrt),
            "abs" => Op::Unary(f64::abs),
            "ceil" => Op::Unary(f64::ceil),
            "floor" => Op::Unary(f64::floor),
            "round" => Op::Unary(f64::round),
            "rad" => Op::Unary(f64::to_radians),
            "deg" => Op::Unary(f64::to_degrees),
            "sign" => Op::Unary(|x| if x == 0. { 0. } else { x.signum() }),
            "sigmoid" => Op::Unary(|x| {
                let e = (-x.abs()).exp();
                if x >= 0. { 1. / (1. + e) } else { e / (1. + e) }
            }),
            "atan2" => Op::Binary(f64::atan2),
            "hypot" => Op::Binary(f64::hypot),
            "min" => Op::Binary(f64::min),
            "max" => Op::Binary(f64::max),
            "pow" => Op::Binary(f64::powf),
            "clamp" => Op::Clamp,
            _ => return Err(format!("unknown rule function '{name}'")),
        };
        if matches!(op, Op::Binary(_) | Op::Clamp) {
            self.require(",")?;
            self.expr(0, depth + 1)?.expect(Type::Number)?;
        }
        if matches!(op, Op::Clamp) {
            self.require(",")?;
            self.expr(0, depth + 1)?.expect(Type::Number)?;
        }
        self.require(")")?;
        self.code.push(op);
        Ok(Type::Number)
    }
}

pub(super) fn compile(
    text: &str,
    inputs: usize,
    outputs: usize,
    budget: &mut Requirements,
) -> Result<Machine, String> {
    validate_length(text)?;
    let mut p = Parser {
        tokens: tokens(text)?,
        pos: 0,
        inputs,
        base: budget.registers,
        registers: 0,
        code: Vec::new(),
    };
    p.program(outputs)
        .map_err(|e| format!("rule at token {}: {e}", p.pos + 1))?;
    if p.code.len() > MAX_CODE {
        return Err("rule exceeds 16384 instructions".into());
    }
    charge(
        &mut budget.registers,
        p.registers,
        MAX_REGISTERS,
        "memory register",
    )?;
    budget.reserve(
        0,
        p.code.len(),
        (2 * p.registers + STACK) * size_of::<f64>(),
    )?;
    Ok(Machine {
        code: p.code.into(),
        stack: vec![0.; STACK],
    })
}
