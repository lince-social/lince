//! User-authored compositions (`05e` §9–§10, `05s` E7).
//!
//! A saved composition document — parts, their settings, their event bindings — is decoded,
//! validated and compiled on a worker ([`World::job`]), never in a Content turn: a document from a
//! contact is untrusted, and every limit is checked before anything is built. What comes back is
//! a [`Compiled`] composition: parts with their settings as literals or small stack programs,
//! bindings as ordinary actions. Its builder makes real rows, like any component: a text part's text
//! follows the composition's values; a binding listens for its event in the item's scope; a
//! button runs its action. Actions are composition-local (`composition.set`, `composition.emit`)
//! or go to the backend as ordinary Actions, where permissions are decided.

use crate::card;
use lince_content::bus::{RecordId, SubDemand, SubId};
use lince_content::place::AreaDef;
use lince_content::reactive::{EventMsg, EventName, RtExt, Signal, SignalId};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Dir, LayoutStyle, Overflow, Sizing, TextStyle, Visual};
use lince_content::template::{TemplateDef, TemplateLogic};
use lince_content::view_state::PerItem;
use lince_content::vocab::{Immunity as ShieldMode, ItemId};
use lince_content::world::{Builder, World};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

/// The document's format.
pub const FORMAT: &str = "lince.custom_component";
/// The most bytes a document has.
pub const MAX_BYTES: usize = 256 * 1024;
pub const MAX_PARTS: usize = 256;
pub const MAX_DEPTH: usize = 8;
pub const MAX_SETTINGS: usize = 32;
pub const MAX_BINDINGS: usize = 32;
/// The most steps an expression runs.
pub const MAX_STEPS: usize = 4096;
/// The most characters a text (a setting, an expression's result) has.
pub const MAX_TEXT: usize = 4096;
/// The most operations an expression compiles to.
pub const MAX_OPS: usize = 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub format: String,
    pub composition: Composition,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Composition {
    pub name: String,
    pub parts: Vec<Part>,
    #[serde(default)]
    pub origin: Option<Origin>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub agent: String,
    pub thread: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    #[serde(default)]
    pub settings: BTreeMap<String, Value>,
    pub id: String,
    #[serde(default)]
    pub position: [i32; 2],
    pub size: [u32; 2],
    pub component: Component,
    #[serde(default)]
    pub events: Vec<EventBinding>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventBinding {
    pub event: String,
    pub action: Value,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecordMode {
    #[default]
    Full,
    Description,
    Call,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CallMedia {
    #[default]
    Audio,
    Video,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallStart {
    pub thread: String,
    pub person: String,
    #[serde(default)]
    pub media: CallMedia,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Immunity {
    #[default]
    None,
    External,
    Internal,
    All,
    Containment,
    Isolation,
}

/// What a part is (CC8).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Component {
    Record {
        #[serde(default)]
        record: String,
        #[serde(default)]
        mode: RecordMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_call: Option<CallStart>,
    },
    Text {
        text: String,
    },
    Karma {
        #[serde(default)]
        search: String,
    },
    Frequency {
        #[serde(default)]
        search: String,
    },
    Transfer {
        #[serde(default)]
        search: String,
    },
    Calendar,
    Area {
        #[serde(default)]
        immunity: Immunity,
        #[serde(default)]
        strength: i32,
    },
    Button {
        label: String,
        action: Value,
    },
    Composition {
        composition: Composition,
    },
}

/// A value an expression works with.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Num(f64),
    Text(Arc<str>),
    Bool(bool),
}

/// Longer than [`MAX_TEXT`] characters (a text's bytes are never fewer than its characters,
/// so a short one is not counted).
fn too_long(t: &str) -> bool {
    t.len() > MAX_TEXT && t.chars().count() > MAX_TEXT
}

impl Val {
    /// Writes the value as text at the end of `out`, as [`Val::text`] makes it.
    fn push_text(&self, out: &mut String) {
        use std::fmt::Write;
        match self {
            Val::Text(t) => out.push_str(t),
            Val::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => {
                let _ = write!(out, "{}", *n as i64);
            }
            Val::Num(n) => {
                let _ = write!(out, "{n}");
            }
            Val::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        }
    }

    pub fn text(&self) -> Arc<str> {
        match self {
            Val::Text(t) => t.clone(),
            Val::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => {
                Arc::from(format!("{}", *n as i64))
            }
            Val::Num(n) => Arc::from(format!("{n}")),
            Val::Bool(b) => Arc::from(if *b { "true" } else { "false" }),
        }
    }

    fn truthy(&self) -> bool {
        match self {
            Val::Bool(b) => *b,
            Val::Num(n) => *n != 0.0,
            Val::Text(t) => !t.is_empty(),
        }
    }

    fn num(&self) -> f64 {
        match self {
            Val::Num(n) => *n,
            Val::Bool(b) => f64::from(u8::from(*b)),
            Val::Text(t) => t.trim().parse().unwrap_or(0.0),
        }
    }

    fn from_json(v: &Value) -> Option<Val> {
        match v {
            Value::Bool(b) => Some(Val::Bool(*b)),
            Value::Number(n) => n.as_f64().map(Val::Num),
            Value::String(s) => Some(Val::Text(Arc::from(s.as_str()))),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Func {
    Len,
    Upper,
    Lower,
    Str,
    Num,
    Round,
    Min,
    Max,
}

#[derive(Clone, Debug, PartialEq)]
enum Op {
    Push(Val),
    Load(u16),
    Neg,
    Not,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// Forward only: skip this many operations.
    Jump(u16),
    /// Pops; forward if false.
    JumpIfFalse(u16),
    /// Peeks; forward if false (keeps the value: `&&`).
    JumpIfFalseKeep(u16),
    /// Peeks; forward if true (keeps the value: `||`).
    JumpIfTrueKeep(u16),
    Pop,
    Call(Func, u8),
}

/// A compiled expression: a stack program that only jumps forward, so it runs at most as many
/// steps as it has operations, and at most [`MAX_STEPS`].
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    ops: Vec<Op>,
    /// The input slots it reads, ascending: what a computation running it depends on.
    used: Vec<u16>,
}

/// The names an expression may read, as slots: what the composition gives it at run time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inputs {
    names: Vec<Arc<str>>,
}

impl Inputs {
    fn slot(&mut self, name: &str) -> u16 {
        if let Some(i) = self.names.iter().position(|n| &**n == name) {
            return i as u16;
        }
        self.names.push(Arc::from(name));
        (self.names.len() - 1) as u16
    }

    pub fn names(&self) -> &[Arc<str>] {
        &self.names
    }
}

struct Parser<'a> {
    src: &'a [u8],
    at: usize,
    ops: Vec<Op>,
    known: &'a dyn Fn(&str) -> bool,
    inputs: &'a mut Inputs,
    depth: u32,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.at < self.src.len() && self.src[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.src.get(self.at).copied()
    }

    fn eat(&mut self, s: &str) -> bool {
        self.ws();
        if self.src[self.at..].starts_with(s.as_bytes()) {
            self.at += s.len();
            true
        } else {
            false
        }
    }

    fn emit(&mut self, op: Op) -> Result<usize, String> {
        if self.ops.len() >= MAX_OPS {
            return Err(format!(
                "An expression compiles to at most {MAX_OPS} operations"
            ));
        }
        self.ops.push(op);
        Ok(self.ops.len() - 1)
    }

    fn patch(&mut self, at: usize) -> Result<(), String> {
        let skip = self.ops.len() - at - 1;
        let skip = u16::try_from(skip).map_err(|_| "An expression is too long".to_string())?;
        self.ops[at] = match self.ops[at] {
            Op::Jump(_) => Op::Jump(skip),
            Op::JumpIfFalse(_) => Op::JumpIfFalse(skip),
            Op::JumpIfFalseKeep(_) => Op::JumpIfFalseKeep(skip),
            Op::JumpIfTrueKeep(_) => Op::JumpIfTrueKeep(skip),
            ref o => o.clone(),
        };
        Ok(())
    }

    /// expr := or ('?' expr ':' expr)?
    fn expr(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > 64 {
            return Err("An expression nests too deeply".into());
        }
        self.or()?;
        if self.eat("?") {
            let jf = self.emit(Op::JumpIfFalse(0))?;
            self.expr()?;
            let j = self.emit(Op::Jump(0))?;
            self.patch(jf)?;
            if !self.eat(":") {
                return Err("Expected ':' in a conditional expression".into());
            }
            self.expr()?;
            self.patch(j)?;
        }
        self.depth -= 1;
        Ok(())
    }

    fn or(&mut self) -> Result<(), String> {
        self.and()?;
        while self.eat("||") {
            let j = self.emit(Op::JumpIfTrueKeep(0))?;
            self.emit(Op::Pop)?;
            self.and()?;
            self.patch(j)?;
        }
        Ok(())
    }

    fn and(&mut self) -> Result<(), String> {
        self.cmp()?;
        while self.eat("&&") {
            let j = self.emit(Op::JumpIfFalseKeep(0))?;
            self.emit(Op::Pop)?;
            self.cmp()?;
            self.patch(j)?;
        }
        Ok(())
    }

    fn cmp(&mut self) -> Result<(), String> {
        self.sum()?;
        loop {
            let op = if self.eat("==") {
                Op::Eq
            } else if self.eat("!=") {
                Op::Ne
            } else if self.eat("<=") {
                Op::Le
            } else if self.eat(">=") {
                Op::Ge
            } else if self.eat("<") {
                Op::Lt
            } else if self.eat(">") {
                Op::Gt
            } else {
                return Ok(());
            };
            self.sum()?;
            self.emit(op)?;
        }
    }

    fn sum(&mut self) -> Result<(), String> {
        self.term()?;
        loop {
            let op = if self.eat("+") {
                Op::Add
            } else if self.eat("-") {
                Op::Sub
            } else {
                return Ok(());
            };
            self.term()?;
            self.emit(op)?;
        }
    }

    fn term(&mut self) -> Result<(), String> {
        self.unary()?;
        loop {
            let op = if self.eat("*") {
                Op::Mul
            } else if self.eat("/") {
                Op::Div
            } else if self.eat("%") {
                Op::Rem
            } else {
                return Ok(());
            };
            self.unary()?;
            self.emit(op)?;
        }
    }

    fn unary(&mut self) -> Result<(), String> {
        if self.eat("-") {
            self.unary()?;
            self.emit(Op::Neg)?;
            return Ok(());
        }
        if self.eat("!") {
            self.unary()?;
            self.emit(Op::Not)?;
            return Ok(());
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<(), String> {
        match self.peek() {
            Some(b'(') => {
                self.at += 1;
                self.expr()?;
                if !self.eat(")") {
                    return Err("Expected ')'".into());
                }
                Ok(())
            }
            Some(b'"') => {
                self.at += 1;
                let mut s = String::new();
                loop {
                    let Some(&c) = self.src.get(self.at) else {
                        return Err("A text in an expression is not closed".into());
                    };
                    self.at += 1;
                    match c {
                        b'"' => break,
                        b'\\' => {
                            let e = self
                                .src
                                .get(self.at)
                                .copied()
                                .ok_or("A text in an expression is not closed")?;
                            self.at += 1;
                            s.push(match e {
                                b'n' => '\n',
                                b't' => '\t',
                                other => other as char,
                            });
                        }
                        _ => {
                            let start = self.at - 1;
                            let mut end = self.at;
                            while end < self.src.len() && (self.src[end] & 0xC0) == 0x80 {
                                end += 1;
                            }
                            s.push_str(
                                std::str::from_utf8(&self.src[start..end])
                                    .map_err(|_| "Invalid text")?,
                            );
                            self.at = end;
                        }
                    }
                    if s.chars().count() > MAX_TEXT {
                        return Err(format!(
                            "A text in an expression has at most {MAX_TEXT} characters"
                        ));
                    }
                }
                self.emit(Op::Push(Val::Text(Arc::from(s))))?;
                Ok(())
            }
            Some(c) if c.is_ascii_digit() || c == b'.' => {
                let start = self.at;
                while self.at < self.src.len()
                    && (self.src[self.at].is_ascii_digit() || self.src[self.at] == b'.')
                {
                    self.at += 1;
                }
                let s =
                    std::str::from_utf8(&self.src[start..self.at]).map_err(|_| "Invalid number")?;
                let n: f64 = s.parse().map_err(|_| format!("Invalid number {s}"))?;
                self.emit(Op::Push(Val::Num(n)))?;
                Ok(())
            }
            Some(c) if c.is_ascii_alphabetic() || c == b'_' => {
                let start = self.at;
                while self.at < self.src.len()
                    && (self.src[self.at].is_ascii_alphanumeric()
                        || matches!(self.src[self.at], b'_' | b'-' | b'.'))
                {
                    self.at += 1;
                }
                let name = std::str::from_utf8(&self.src[start..self.at])
                    .map_err(|_| "Invalid name")?
                    .to_string();
                match name.as_str() {
                    "true" => {
                        self.emit(Op::Push(Val::Bool(true)))?;
                        return Ok(());
                    }
                    "false" => {
                        self.emit(Op::Push(Val::Bool(false)))?;
                        return Ok(());
                    }
                    _ => {}
                }
                if self.peek() == Some(b'(') {
                    self.at += 1;
                    let f = match name.as_str() {
                        "len" => Func::Len,
                        "upper" => Func::Upper,
                        "lower" => Func::Lower,
                        "str" => Func::Str,
                        "num" => Func::Num,
                        "round" => Func::Round,
                        "min" => Func::Min,
                        "max" => Func::Max,
                        other => return Err(format!("Unknown function {other}")),
                    };
                    let mut argc = 0u8;
                    if !self.eat(")") {
                        loop {
                            self.expr()?;
                            argc = argc.saturating_add(1);
                            if self.eat(")") {
                                break;
                            }
                            if !self.eat(",") {
                                return Err("Expected ',' or ')'".into());
                            }
                        }
                    }
                    let want = match f {
                        Func::Min | Func::Max => 2,
                        _ => 1,
                    };
                    if argc != want {
                        return Err(format!("{name} takes {want} argument(s)"));
                    }
                    self.emit(Op::Call(f, argc))?;
                    return Ok(());
                }
                if !(self.known)(&name) {
                    return Err(format!("Unknown name {name} in an expression"));
                }
                let slot = self.inputs.slot(&name);
                self.emit(Op::Load(slot))?;
                Ok(())
            }
            _ => Err("Expected a value in an expression".into()),
        }
    }
}

/// Compiles an expression (without its leading `=`). `known` says which names it may read.
pub fn compile(
    src: &str,
    known: &dyn Fn(&str) -> bool,
    inputs: &mut Inputs,
) -> Result<Program, String> {
    if src.chars().count() > MAX_TEXT {
        return Err(format!("An expression has at most {MAX_TEXT} characters"));
    }
    let mut p = Parser {
        src: src.as_bytes(),
        at: 0,
        ops: Vec::new(),
        known,
        inputs,
        depth: 0,
    };
    p.expr()?;
    p.ws();
    if p.at != p.src.len() {
        return Err(format!("Unexpected text in an expression at {}", p.at));
    }
    let mut used: Vec<u16> = p
        .ops
        .iter()
        .filter_map(|o| if let Op::Load(i) = o { Some(*i) } else { None })
        .collect();
    used.sort_unstable();
    used.dedup();
    Ok(Program { ops: p.ops, used })
}

/// An expression's stack: on the thread's stack for the usual depth, no allocation.
type Stack = smallvec::SmallVec<[Val; 8]>;

impl Program {
    /// Runs the program over `inputs` (by slot). At most [`MAX_STEPS`] steps; texts of at most
    /// [`MAX_TEXT`] characters.
    pub fn run(&self, inputs: &[Val]) -> Result<Val, String> {
        self.run_with(|i| {
            inputs
                .get(i as usize)
                .cloned()
                .unwrap_or(Val::Text(Arc::from("")))
        })
    }

    /// Runs the program, asking `load` for an input slot each time it reads one: a computation
    /// running it depends on what this run read, no more.
    pub fn run_with(&self, mut load: impl FnMut(u16) -> Val) -> Result<Val, String> {
        let mut stack = Stack::new();
        let mut pc = 0usize;
        let mut steps = 0usize;
        let pop = |s: &mut Stack| {
            s.pop()
                .ok_or_else(|| "An expression ran out of values".to_string())
        };
        while pc < self.ops.len() {
            steps += 1;
            if steps > MAX_STEPS {
                return Err(format!("An expression ran more than {MAX_STEPS} steps"));
            }
            match &self.ops[pc] {
                Op::Push(v) => stack.push(v.clone()),
                Op::Load(i) => stack.push(load(*i)),
                Op::Neg => {
                    let a = pop(&mut stack)?;
                    stack.push(Val::Num(-a.num()));
                }
                Op::Not => {
                    let a = pop(&mut stack)?;
                    stack.push(Val::Bool(!a.truthy()));
                }
                Op::Add => {
                    let b = pop(&mut stack)?;
                    let a = pop(&mut stack)?;
                    stack.push(match (&a, &b) {
                        (Val::Num(x), Val::Num(y)) => Val::Num(x + y),
                        _ => {
                            let mut t = String::new();
                            a.push_text(&mut t);
                            b.push_text(&mut t);
                            if too_long(&t) {
                                return Err(format!(
                                    "An expression made a text longer than {MAX_TEXT} characters"
                                ));
                            }
                            Val::Text(Arc::from(t))
                        }
                    });
                }
                Op::Sub | Op::Mul | Op::Div | Op::Rem => {
                    let b = pop(&mut stack)?.num();
                    let a = pop(&mut stack)?.num();
                    stack.push(Val::Num(match &self.ops[pc] {
                        Op::Sub => a - b,
                        Op::Mul => a * b,
                        Op::Div if b != 0.0 => a / b,
                        Op::Rem if b != 0.0 => a % b,
                        _ => 0.0,
                    }));
                }
                Op::Eq | Op::Ne => {
                    let b = pop(&mut stack)?;
                    let a = pop(&mut stack)?;
                    let eq = match (&a, &b) {
                        (Val::Num(x), Val::Num(y)) => x == y,
                        (Val::Bool(x), Val::Bool(y)) => x == y,
                        _ => a.text() == b.text(),
                    };
                    stack.push(Val::Bool(if matches!(self.ops[pc], Op::Eq) {
                        eq
                    } else {
                        !eq
                    }));
                }
                Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                    let b = pop(&mut stack)?;
                    let a = pop(&mut stack)?;
                    let o = match (&a, &b) {
                        (Val::Text(x), Val::Text(y)) => x.cmp(y),
                        _ => a
                            .num()
                            .partial_cmp(&b.num())
                            .unwrap_or(std::cmp::Ordering::Equal),
                    };
                    use std::cmp::Ordering::*;
                    stack.push(Val::Bool(match &self.ops[pc] {
                        Op::Lt => o == Less,
                        Op::Le => o != Greater,
                        Op::Gt => o == Greater,
                        _ => o != Less,
                    }));
                }
                Op::Jump(k) => pc += *k as usize,
                Op::JumpIfFalse(k) => {
                    if !pop(&mut stack)?.truthy() {
                        pc += *k as usize;
                    }
                }
                Op::JumpIfFalseKeep(k) => {
                    if !stack.last().is_some_and(Val::truthy) {
                        pc += *k as usize;
                    }
                }
                Op::JumpIfTrueKeep(k) => {
                    if stack.last().is_some_and(Val::truthy) {
                        pc += *k as usize;
                    }
                }
                Op::Pop => {
                    pop(&mut stack)?;
                }
                Op::Call(f, _) => {
                    let v = match f {
                        Func::Min | Func::Max => {
                            let b = pop(&mut stack)?.num();
                            let a = pop(&mut stack)?.num();
                            Val::Num(if *f == Func::Min { a.min(b) } else { a.max(b) })
                        }
                        _ => {
                            let a = pop(&mut stack)?;
                            match f {
                                Func::Len => Val::Num(a.text().chars().count() as f64),
                                Func::Upper => Val::Text(Arc::from(a.text().to_uppercase())),
                                Func::Lower => Val::Text(Arc::from(a.text().to_lowercase())),
                                Func::Str => Val::Text(a.text()),
                                Func::Num => Val::Num(a.num()),
                                _ => Val::Num(a.num().round()),
                            }
                        }
                    };
                    if let Val::Text(t) = &v
                        && too_long(t)
                    {
                        return Err(format!(
                            "An expression made a text longer than {MAX_TEXT} characters"
                        ));
                    }
                    stack.push(v);
                }
            }
            pc += 1;
        }
        stack
            .pop()
            .ok_or_else(|| "An expression gave no value".into())
    }

    /// Operations it compiled to.
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}

/// A setting: a literal, or an expression over the composition's inputs.
#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    Literal(Val),
    Expr(Program),
}

/// What a binding or a button does (CC16).
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// A composition value takes the setting's value.
    Set { value: Arc<str>, to: Setting },
    /// A named event, heard by any listener in scope, with a text payload.
    Emit {
        event: Arc<str>,
        payload: Option<Setting>,
    },
    /// An ordinary Action for the backend: its JSON, with the part's Record as its argument.
    Backend { json: Arc<str>, record: Option<u64> },
}

/// A part, compiled.
#[derive(Clone, Debug, PartialEq)]
pub struct CPart {
    pub id: Arc<str>,
    pub position: [f32; 2],
    pub size: [f32; 2],
    pub kind: CKind,
    /// (event, what it does)
    pub bindings: Vec<(Arc<str>, Act)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CKind {
    /// Text shown, from its `text` setting or its own text.
    Text(Setting),
    Button {
        label: Setting,
        act: Option<Act>,
    },
    /// A Record shown by reference, a Record UID: the Record card (full), its body
    /// (description) or a call placeholder once the reference resolves to a Record of the store.
    Record {
        record: Arc<str>,
        mode: RecordMode,
    },
    /// A component this crate does not build (a calendar, Karma, an Area): its frame and name.
    Placeholder(&'static str),
    Nested(Box<Compiled>),
}

/// A composition, validated and compiled: what its builder instantiates.
#[derive(Clone, Debug, PartialEq)]
pub struct Compiled {
    pub name: Arc<str>,
    pub parts: Vec<CPart>,
    /// The names its expressions read, by slot: `event`, its values, other parts' settings.
    pub inputs: Inputs,
    /// Literal settings other parts' expressions read (`part.setting`), by input name.
    pub constants: Vec<(Arc<str>, Val)>,
    /// Its values (`composition.set` names), in order.
    pub values: Vec<Arc<str>>,
}

fn bad(s: &str) -> bool {
    s.chars().any(char::is_control)
}

/// Decodes, validates and compiles a document (CC1–CC8, CC14–CC17). Pure: run it on a worker.
pub fn decode(body: &str) -> Result<Compiled, String> {
    if body.len() > MAX_BYTES {
        return Err("Composition exceeds 256 KiB".into());
    }
    let doc: Document =
        serde_json::from_str(body).map_err(|e| format!("Invalid composition document: {e}"))?;
    if doc.format != FORMAT {
        return Err("Invalid composition format".into());
    }
    let mut total = 0usize;
    check(&doc.composition, 0, &mut total)?;
    let mut values = BTreeSet::new();
    let mut constants = BTreeMap::new();
    collect(&doc.composition, &mut values, &mut constants);
    let values: Vec<Arc<str>> = values.into_iter().map(|v: String| Arc::from(v)).collect();
    let constants: Vec<(Arc<str>, Val)> = constants
        .into_iter()
        .map(|(k, v): (String, Val)| (Arc::from(k), v))
        .collect();
    let known_values = values.clone();
    let known_consts: Vec<Arc<str>> = constants.iter().map(|c| c.0.clone()).collect();
    let known = move |n: &str| {
        n == "event"
            || known_values.iter().any(|v| &**v == n)
            || known_consts.iter().any(|c| &**c == n)
    };
    let mut inputs = Inputs::default();
    inputs.slot("event");
    for v in &values {
        inputs.slot(v);
    }
    for (c, _) in &constants {
        inputs.slot(c);
    }
    let parts = compile_parts(&doc.composition, &known, &mut inputs)?;
    Ok(Compiled {
        name: Arc::from(doc.composition.name.as_str()),
        parts,
        inputs,
        constants,
        values,
    })
}

fn check(c: &Composition, depth: usize, total: &mut usize) -> Result<(), String> {
    if let Some(o) = &c.origin
        && (o.agent.is_empty()
            || o.thread.is_empty()
            || o.agent.len() > 128
            || o.thread.len() > 128
            || bad(&o.agent)
            || bad(&o.thread))
    {
        return Err("Composition origin requires stable Agent and conversation UIDs".into());
    }
    if depth >= MAX_DEPTH
        || c.parts.is_empty()
        || c.name.trim().is_empty()
        || c.name.chars().count() > 80
        || bad(&c.name)
    {
        return Err(
            "Use a name of 1–80 characters, nonempty parts and at most 8 nested compositions"
                .into(),
        );
    }
    let mut ids = BTreeSet::new();
    for p in &c.parts {
        if p.settings.len() > MAX_SETTINGS
            || p.settings.iter().any(|(id, v)| {
                id.is_empty()
                    || id.len() > 80
                    || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    || match v {
                        Value::Bool(_) | Value::Number(_) => false,
                        Value::String(s) => s.chars().nth(MAX_TEXT).is_some(),
                        _ => true,
                    }
            })
        {
            return Err(
                "A part supports at most 32 settings with boolean, numeric or text values".into(),
            );
        }
        if p.events.len() > MAX_BINDINGS
            || p.events.iter().any(|b| {
                b.event.trim().is_empty()
                    || b.event.len() > 128
                    || bad(&b.event)
                    || !b.action.get("action").is_some_and(Value::is_string)
            })
        {
            return Err(
                "A part supports at most 32 named event bindings to ordinary Actions".into(),
            );
        }
        *total += 1;
        if *total > MAX_PARTS
            || p.id.is_empty()
            || p.id.chars().count() > 80
            || bad(&p.id)
            || !ids.insert(&p.id)
            || p.position.iter().any(|v| v.unsigned_abs() > 100_000)
            || p.size.iter().any(|v| !(1..=10_000).contains(v))
        {
            return Err("Invalid or duplicate part ID, bounds, or more than 256 parts".into());
        }
        match &p.component {
            Component::Composition { composition } => check(composition, depth + 1, total)?,
            Component::Record {
                record,
                mode,
                start_call,
            } => {
                if record.trim().is_empty() || record.len() > 256 || bad(record) {
                    return Err("Choose a Record for the component".into());
                }
                if let Some(s) = start_call
                    && (*mode != RecordMode::Call
                        || [&s.thread, &s.person]
                            .iter()
                            .any(|r| r.trim().is_empty() || r.len() > 256 || bad(r)))
                {
                    return Err(
                        "Automatic calling requires Record mode call, a thread and a Person".into(),
                    );
                }
            }
            Component::Text { text } if text.chars().nth(MAX_TEXT).is_some() => {
                return Err("Component text exceeds 4096 characters".into());
            }
            Component::Karma { search }
            | Component::Frequency { search }
            | Component::Transfer { search }
                if search.len() > 256 || bad(search) =>
            {
                return Err(
                    "Component search exceeds 256 bytes or contains control characters".into(),
                );
            }
            Component::Button { label, action }
                if label.trim().is_empty()
                    || label.chars().count() > 80
                    || bad(label)
                    || !action.get("action").is_some_and(Value::is_string) =>
            {
                return Err("A button needs a label and an ordinary Action".into());
            }
            Component::Area { strength, .. } if !(0..=100_000).contains(strength) => {
                return Err("Area strength must be between 0 and 100000".into());
            }
            _ => {}
        }
    }
    Ok(())
}

/// The values bindings set, and the literal settings expressions may read (`part.setting`).
fn collect(c: &Composition, values: &mut BTreeSet<String>, constants: &mut BTreeMap<String, Val>) {
    for p in &c.parts {
        for (k, v) in &p.settings {
            let literal = !matches!(v, Value::String(s) if s.starts_with('='));
            if literal && let Some(val) = Val::from_json(v) {
                constants.insert(format!("{}.{k}", p.id), val);
            }
        }
        let acts = p
            .events
            .iter()
            .map(|b| &b.action)
            .chain(match &p.component {
                Component::Button { action, .. } => Some(action),
                _ => None,
            });
        for a in acts {
            if a.get("action").and_then(Value::as_str) == Some("composition.set")
                && let Some(n) = a.get("value").and_then(Value::as_str)
                && !n.is_empty()
                && n.len() <= 80
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                values.insert(n.to_string());
            }
        }
        if let Component::Composition { composition } = &p.component {
            collect(composition, values, constants);
        }
    }
}

fn setting(
    v: &Value,
    known: &dyn Fn(&str) -> bool,
    inputs: &mut Inputs,
) -> Result<Setting, String> {
    match v {
        Value::String(s) if s.starts_with('=') => {
            Ok(Setting::Expr(compile(&s[1..], known, inputs)?))
        }
        other => Val::from_json(other)
            .map(Setting::Literal)
            .ok_or_else(|| "A setting is a boolean, a number or a text".to_string()),
    }
}

fn act(a: &Value, known: &dyn Fn(&str) -> bool, inputs: &mut Inputs) -> Result<Act, String> {
    let name = a.get("action").and_then(Value::as_str).unwrap_or_default();
    match name {
        "composition.set" => {
            let value = a
                .get("value")
                .and_then(Value::as_str)
                .filter(|n| !n.is_empty() && n.len() <= 80)
                .ok_or("composition.set needs a value name")?;
            let to = setting(
                a.get("to").unwrap_or(&Value::String("=event".into())),
                known,
                inputs,
            )?;
            Ok(Act::Set {
                value: Arc::from(value),
                to,
            })
        }
        "composition.emit" => {
            let event = a
                .get("event")
                .and_then(Value::as_str)
                .filter(|n| !n.trim().is_empty() && n.len() <= 128 && !bad(n))
                .ok_or("composition.emit needs an event name")?;
            let payload = a
                .get("payload")
                .map(|p| setting(p, known, inputs))
                .transpose()?;
            Ok(Act::Emit {
                event: Arc::from(event),
                payload,
            })
        }
        _ => {
            let json = serde_json::to_string(a).map_err(|e| e.to_string())?;
            if json.len() > 64 * 1024 {
                return Err("An action exceeds 64 KiB".into());
            }
            let record = a.get("record").and_then(Value::as_u64);
            Ok(Act::Backend {
                json: Arc::from(json),
                record,
            })
        }
    }
}

fn compile_parts(
    c: &Composition,
    known: &dyn Fn(&str) -> bool,
    inputs: &mut Inputs,
) -> Result<Vec<CPart>, String> {
    let mut out = Vec::with_capacity(c.parts.len());
    for p in &c.parts {
        let kind = match &p.component {
            Component::Text { text } => CKind::Text(match p.settings.get("text") {
                Some(v) => setting(v, known, inputs)?,
                None => Setting::Literal(Val::Text(Arc::from(text.as_str()))),
            }),
            Component::Button { label, action } => {
                let l = match p.settings.get("label") {
                    Some(v) => setting(v, known, inputs)?,
                    None => Setting::Literal(Val::Text(Arc::from(label.as_str()))),
                };
                CKind::Button {
                    label: l,
                    act: Some(act(action, known, inputs)?),
                }
            }
            Component::Record { record, mode, .. } => CKind::Record {
                record: Arc::from(record.as_str()),
                mode: *mode,
            },
            Component::Calendar => CKind::Placeholder("Calendar"),
            Component::Karma { .. } => CKind::Placeholder("Karma"),
            Component::Frequency { .. } => CKind::Placeholder("Frequency"),
            Component::Transfer { .. } => CKind::Placeholder("Transfer"),
            Component::Area { .. } => CKind::Placeholder("Area"),
            Component::Composition { composition } => {
                let parts = compile_parts(composition, known, inputs)?;
                CKind::Nested(Box::new(Compiled {
                    name: Arc::from(composition.name.as_str()),
                    parts,
                    inputs: Inputs::default(),
                    constants: Vec::new(),
                    values: Vec::new(),
                }))
            }
        };
        let mut bindings = Vec::with_capacity(p.events.len());
        for b in &p.events {
            bindings.push((Arc::from(b.event.as_str()), act(&b.action, known, inputs)?));
        }
        out.push(CPart {
            id: Arc::from(p.id.as_str()),
            position: [p.position[0] as f32, p.position[1] as f32],
            size: [p.size[0] as f32, p.size[1] as f32],
            kind,
            bindings,
        });
    }
    Ok(out)
}

/// The payload of a named event as a value: a text, a number, a Record id.
fn payload_val(p: &dyn std::any::Any) -> Val {
    if let Some(s) = p.downcast_ref::<Arc<str>>() {
        Val::Text(s.clone())
    } else if let Some(s) = p.downcast_ref::<String>() {
        Val::Text(Arc::from(s.as_str()))
    } else if let Some(n) = p.downcast_ref::<u64>() {
        Val::Num(*n as f64)
    } else if let Some(n) = p.downcast_ref::<i64>() {
        Val::Num(*n as f64)
    } else if let Some(n) = p.downcast_ref::<f64>() {
        Val::Num(*n)
    } else if let Some(b) = p.downcast_ref::<bool>() {
        Val::Bool(*b)
    } else {
        Val::Text(Arc::from(""))
    }
}

fn ink(size: f32) -> TextStyle {
    TextStyle {
        face: 0,
        size,
        line_height: 1.3,
        colour: crate::look::INK,
    }
}

fn empty() -> Val {
    Val::Text(Arc::from(""))
}

/// What an action does once compiled into a template: names resolved to locals and interned
/// event names, so running it looks nothing up by name.
#[derive(Clone, Debug)]
enum Do {
    /// A value (its local, if the composition has it) takes the setting's value.
    Set { local: Option<u16>, to: Setting },
    Emit {
        event: EventName,
        payload: Option<Setting>,
    },
    /// An ordinary Action; `part` is the Record part (by its place among them) whose Record is
    /// the argument when the Action names none.
    Backend {
        json: Arc<str>,
        record: Option<u64>,
        part: Option<u32>,
    },
}

/// A part the logic builds when its template is instanced.
#[derive(Clone, Debug)]
enum Built {
    /// A Record part, by its place among the composition's Record parts (its query's key).
    Record {
        uid: Arc<str>,
        mode: RecordMode,
        ordinal: u32,
    },
    /// A component of another crate, or its frame and name when nobody registered it.
    Kind(&'static str),
}

/// What a composition item keeps apart from its rows (`05ah` step 2), so it outlives a release
/// and a rebuild: the document it shows (an item of the Program's) and its values.
#[derive(Default)]
struct ItemState {
    doc: RefCell<Option<Rc<Doc>>>,
    /// Which logic made them, and the signals.
    values: RefCell<Option<(u64, Rc<[SignalId]>)>>,
}

/// The composition items' kept state.
type Kept = PerItem<ItemState>;

/// A composition compiled for the content core's template path (`05e` §9, CC14): what its
/// computed texts, buttons, bindings and built parts do, shared by every instance of its
/// document. An instance holds only its rows, function-pointer bindings and listeners, and its
/// values (C-116).
struct Logic {
    /// Tells this logic's kept values from another document's for the same item.
    id: u64,
    compiled: Arc<Compiled>,
    kinds: Parts,
    kept: Rc<Kept>,
    /// Computed text `k`: the expression it runs.
    texts: Vec<Setting>,
    /// Logic click `k`: what a button does.
    clicks: Vec<Do>,
    /// Listener `k`: what a binding does.
    events: Vec<Do>,
    /// Part `k`, built by the logic.
    parts: Vec<Built>,
    /// The local holding the last event's payload, made only when a text reads `event`.
    event_local: Option<u16>,
    /// The locals of the values start here (after the event's).
    value_base: u16,
}

impl Logic {
    /// Input slot `slot` of an expression run for instance `inst`: the event's payload (given,
    /// or the last one kept), a value (tracked), or a literal setting of another part.
    fn input(&self, w: &mut World, inst: u32, slot: u16, payload: Option<&Val>) -> Val {
        if slot == 0 {
            if let Some(p) = payload {
                return p.clone();
            }
            return match self.event_local.and_then(|l| w.local::<Val>(inst, l)) {
                Some(s) => w.get(s),
                None => empty(),
            };
        }
        let v = usize::from(slot) - 1;
        let values = self.compiled.values.len();
        if v < values {
            return match w.local::<Val>(inst, self.value_base + v as u16) {
                Some(s) => w.get(s),
                None => empty(),
            };
        }
        self.compiled
            .constants
            .get(v - values)
            .map_or_else(empty, |c| c.1.clone())
    }

    fn eval(&self, w: &mut World, inst: u32, s: &Setting, payload: Option<&Val>) -> Val {
        match s {
            Setting::Literal(v) => v.clone(),
            Setting::Expr(p) => p
                .run_with(|slot| self.input(w, inst, slot, payload))
                .unwrap_or_else(|e| Val::Text(Arc::from(format!("⚠ {e}")))),
        }
    }

    /// The Record a Record part of instance `inst` resolved to, if it has.
    fn part_record(&self, w: &mut World, inst: u32, ordinal: u32) -> Option<RecordId> {
        let item = w.instance_item(inst)?;
        let sub = *self.kinds.record_subs.borrow().get(&(item, ordinal))?;
        w.untrack(|w| {
            let keys = w.sub_keys(sub);
            keys.first().and_then(|k| w.sub_record(sub, *k))
        })
    }

    /// Runs an action of instance `inst` with the event's payload (CC16).
    fn run(&self, w: &mut World, inst: u32, what: &Do, payload: Val) {
        if let Some(s) = self.event_local.and_then(|l| w.local::<Val>(inst, l)) {
            w.set(s, payload.clone());
        }
        match what {
            Do::Set { local, to } => {
                let v = w.untrack(|w| self.eval(w, inst, to, Some(&payload)));
                if let Some(s) = local.and_then(|l| w.local::<Val>(inst, l)) {
                    w.set(s, v);
                }
            }
            Do::Emit { event, payload: p } => {
                let text: Arc<str> = match p {
                    Some(s) => w.untrack(|w| self.eval(w, inst, s, Some(&payload))).text(),
                    None => Arc::from(""),
                };
                if let Some(scope) = w.instance(inst).map(|i| i.scope) {
                    w.emit(scope, *event, Rc::new(text));
                }
            }
            Do::Backend { json, record, part } => {
                let part = part.and_then(|o| self.part_record(w, inst, o));
                let _ = w.action(record.or(part), json);
            }
        }
    }
}

impl TemplateLogic for Logic {
    fn locals(&self, w: &mut World, item: ItemId) -> Option<Rc<[SignalId]>> {
        let n = usize::from(self.value_base) + self.compiled.values.len();
        if n == 0 {
            return None;
        }
        let st = self.kept.get_or_make(w, item, |_| ItemState::default());
        if let Some((id, l)) = &*st.values.borrow()
            && *id == self.id
        {
            return Some(l.clone());
        }
        let made: Rc<[SignalId]> = self
            .kept
            .within(w, item, |w| (0..n).map(|_| w.signal(empty()).id).collect())?;
        *st.values.borrow_mut() = Some((self.id, made.clone()));
        Some(made)
    }

    fn text(&self, w: &mut World, inst: u32, k: u16) -> Arc<str> {
        match self.texts.get(usize::from(k)) {
            Some(s) => self.eval(w, inst, s, None).text(),
            None => Arc::from(""),
        }
    }

    fn click(&self, w: &mut World, inst: u32, k: u16) {
        if let Some(what) = self.clicks.get(usize::from(k)) {
            self.run(w, inst, what, empty());
        }
    }

    fn event(&self, w: &mut World, inst: u32, k: u16, msg: &EventMsg) {
        if let Some(what) = self.events.get(usize::from(k)) {
            self.run(w, inst, what, payload_val(msg.payload.as_ref()));
        }
    }

    fn build(&self, w: &mut World, inst: u32, k: u16, node: NodeIdx) {
        let Some(item) = w.instance_item(inst) else {
            return;
        };
        match self.parts.get(usize::from(k)) {
            Some(Built::Record { uid, mode, ordinal }) => {
                let sub = self.kinds.record_sub(w, item, *ordinal);
                let views = self.kinds.views.borrow().clone();
                record_part(w, node, item, sub, uid, *mode, views);
            }
            Some(Built::Kind(kind)) => match self.kinds.get(&kind.to_lowercase()) {
                Some(b) => b(w, item, node),
                None => {
                    let b = w.node(
                        node,
                        NodeKind::Box,
                        LayoutStyle::default()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fill(1.0))
                            .pad(6.0),
                        crate::look::field_visual(),
                    );
                    w.label(b, LayoutStyle::default(), ink(12.0), kind);
                }
            },
            None => {}
        }
    }
}

/// Compiles a checked composition into a template of the content core (CC14): its rows once,
/// with its logic; every instance is then made as a built-in card's is. Run once per document
/// on the Content thread (it interns the rows' styles); `id` tells its kept values apart.
fn compile_template(
    w: &mut World,
    compiled: &Arc<Compiled>,
    kinds: &Parts,
    kept: &Rc<Kept>,
    id: u64,
) -> u32 {
    let reads_event = |s: &Setting| matches!(s, Setting::Expr(p) if p.used.first() == Some(&0));
    fn texts_of(parts: &[CPart], out: &mut Vec<Setting>) {
        for p in parts {
            match &p.kind {
                CKind::Text(s @ Setting::Expr(_))
                | CKind::Button {
                    label: s @ Setting::Expr(_),
                    ..
                } => out.push(s.clone()),
                CKind::Nested(c) => texts_of(&c.parts, out),
                _ => {}
            }
        }
    }
    let mut all = Vec::new();
    texts_of(&compiled.parts, &mut all);
    let event_local = all.iter().any(reads_event).then_some(0u16);
    let value_base = u16::from(event_local.is_some());
    let mut logic = Logic {
        id,
        compiled: compiled.clone(),
        kinds: kinds.clone(),
        kept: kept.clone(),
        texts: Vec::new(),
        clicks: Vec::new(),
        events: Vec::new(),
        parts: Vec::new(),
        event_local,
        value_base,
    };
    let mut t = w.template(&compiled.name);
    let frame = t.node(
        None,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        }
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0)),
        crate::look::panel_visual(),
    );
    let mut records = 0u32;
    template_parts(&mut t, &mut logic, frame, &compiled.parts, &mut records);
    t.logic(Rc::new(logic));
    t.compile()
}

/// What an action does, resolved against the composition (its values' locals, the event names).
fn resolve(t: &mut TemplateDef<'_>, logic: &Logic, a: &Act, part: Option<u32>) -> Do {
    match a {
        Act::Set { value, to } => Do::Set {
            local: logic
                .compiled
                .values
                .iter()
                .position(|n| n == value)
                .map(|i| logic.value_base + i as u16),
            to: to.clone(),
        },
        Act::Emit { event, payload } => Do::Emit {
            event: t.event_name(event),
            payload: payload.clone(),
        },
        Act::Backend { json, record } => Do::Backend {
            json: json.clone(),
            record: *record,
            part,
        },
    }
}

/// The parts' rows, in order, under template row `parent` (CC5, CC8).
fn template_parts(
    t: &mut TemplateDef<'_>,
    logic: &mut Logic,
    parent: u16,
    parts: &[CPart],
    records: &mut u32,
) {
    for p in parts {
        let mut l = LayoutStyle::default()
            .w(Sizing::Fixed(p.size[0]))
            .h(Sizing::Fixed(p.size[1]));
        l.free_pos = p.position;
        let mut part_record = None;
        match &p.kind {
            CKind::Text(Setting::Literal(v)) => {
                t.label(parent, l, ink(14.0), &v.text());
            }
            CKind::Text(s) => {
                t.computed_text(parent, l, ink(14.0), logic.texts.len() as u16);
                logic.texts.push(s.clone());
            }
            CKind::Button { label, act } => {
                let b = t.node(Some(parent), l.pad(6.0), crate::look::button_visual());
                let row = match label {
                    Setting::Literal(v) => t.label(b, LayoutStyle::default(), ink(14.0), &v.text()),
                    Setting::Expr(_) => {
                        let row = t.computed_text(
                            b,
                            LayoutStyle::default(),
                            ink(14.0),
                            logic.texts.len() as u16,
                        );
                        logic.texts.push(label.clone());
                        row
                    }
                };
                t.semantics(row, None);
                let name = match label {
                    Setting::Literal(v) => Some(v.text()),
                    Setting::Expr(_) => None,
                };
                if let Some(a) = act {
                    let what = resolve(t, logic, a, None);
                    t.on_logic_click(b, logic.clicks.len() as u16, name.as_deref());
                    logic.clicks.push(what);
                } else {
                    t.semantics(
                        b,
                        Some(Semantics {
                            role: Role::Button,
                            name,
                            ..Default::default()
                        }),
                    );
                }
            }
            CKind::Record { record, mode } => {
                let ordinal = *records;
                *records += 1;
                part_record = Some(ordinal);
                t.part(
                    Some(parent),
                    LayoutStyle {
                        overflow: [Overflow::Clip; 2],
                        ..l
                    },
                    Visual::NONE,
                    logic.parts.len() as u16,
                );
                logic.parts.push(Built::Record {
                    uid: record.clone(),
                    mode: *mode,
                    ordinal,
                });
            }
            CKind::Placeholder(kind) => {
                t.part(Some(parent), l, Visual::NONE, logic.parts.len() as u16);
                logic.parts.push(Built::Kind(kind));
            }
            CKind::Nested(c) => {
                let mut fl = l;
                fl.dir = Dir::Free;
                let b = t.node(Some(parent), fl, Visual::NONE);
                template_parts(t, logic, b, &c.parts, records);
            }
        }
        for (event, a) in &p.bindings {
            let what = resolve(t, logic, a, part_record);
            t.listen(event, logic.events.len() as u16);
            logic.events.push(what);
        }
    }
}

/// The builder of a compiled composition: one instance of its template, compiled at its first
/// build (the Program's items go through [`composition_in`], which shares one template per
/// document).
pub fn composition(compiled: Arc<Compiled>) -> Builder {
    let kinds = Parts::default();
    let kept: Rc<Kept> = Rc::default();
    let tpl: Rc<std::cell::Cell<Option<u32>>> = Rc::default();
    Rc::new(move |w: &mut World, _item: ItemId, root: NodeIdx| {
        let t = match tpl.get() {
            Some(t) => t,
            None => {
                let t = compile_template(w, &compiled, &kinds, &kept, 0);
                tpl.set(Some(t));
                t
            }
        };
        w.instantiate(t, root, 0);
    })
}

/// Builders of the part kinds other crates' components provide (a calendar from the boards), by the
/// kind's name in the document (`calendar`, `karma`, `frequency`, `transfer`, `area`). The Program
/// registers them; a part of a kind nobody registered shows its frame and name.
#[derive(Clone, Default)]
pub struct Parts {
    builders: Rc<RefCell<FxHashMap<Arc<str>, Builder>>>,
    /// The Record cards' per-Record view state (the components' `ViewStore`), for Record parts.
    views: Rc<RefCell<Option<Rc<card::ViewStore>>>>,
    /// The query of each Record part, by (item, its place among the item's Record parts): one id
    /// per part for the item's life, so a rebuild reopens the same query.
    record_subs: Rc<RefCell<FxHashMap<(ItemId, u32), SubId>>>,
}

impl std::fmt::Debug for Parts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Parts")
            .field("kinds", &self.builders.borrow().len())
            .finish()
    }
}

impl Parts {
    /// Parts of `kind` are built by `builder`, under the part's node, in the composition's item.
    pub fn register(&self, kind: &str, builder: Builder) {
        self.builders.borrow_mut().insert(Arc::from(kind), builder);
    }

    fn get(&self, kind: &str) -> Option<Builder> {
        self.builders.borrow().get(kind).cloned()
    }

    /// The Record cards' view state Record parts share with the Record card.
    pub fn set_views(&self, views: Rc<card::ViewStore>) {
        *self.views.borrow_mut() = Some(views);
    }

    fn record_sub(&self, w: &mut World, item: ItemId, k: u32) -> SubId {
        *self
            .record_subs
            .borrow_mut()
            .entry((item, k))
            .or_insert_with(|| w.own_sub())
    }

    /// Forgets an item's Record parts' queries (the item is gone).
    pub fn forget(&self, item: ItemId) {
        self.record_subs.borrow_mut().retain(|(i, _), _| *i != item);
    }
}

/// A Record part (CC8): its reference, a Record UID, resolves through a query of its own
/// (`uid_eq`; the backend's adapter turns the UID into the store's Record id), and the part then
/// shows the Record card (full), its body (description) or a call placeholder under `b`; until
/// then, the reference.
fn record_part(
    w: &mut World,
    b: NodeIdx,
    item: ItemId,
    sub: SubId,
    uid: &Arc<str>,
    mode: RecordMode,
    views: Option<Rc<card::ViewStore>>,
) {
    let query: Arc<str> =
        serde_json::json!({ "source": "record", "where": [{ "uid_eq": &**uid }], "limit": 1 })
            .to_string()
            .into();
    let fields: Arc<[lince_content::bus::FieldId]> = match mode {
        RecordMode::Full => Arc::from([]),
        RecordMode::Description => w.schema.id("body").into_iter().collect(),
        RecordMode::Call => w.schema.id("head").into_iter().collect(),
    };
    w.open_query(
        item,
        sub,
        query,
        SubDemand {
            live: true,
            window: 0..1,
            fields,
            keys_only: false,
        },
    );
    let uid = uid.clone();
    w.effect(move |w| {
        let keys = w.sub_keys(sub);
        let record = keys.first().and_then(|k| w.sub_record(sub, *k));
        match (record, mode, &views) {
            (Some(r), RecordMode::Full, Some(v)) => {
                card::record_card_body(w, b, r, v);
            }
            (Some(r), RecordMode::Full, None) | (Some(r), RecordMode::Description, _) => {
                card::description(w, b, r)
            }
            (Some(r), RecordMode::Call, _) => card::call_placeholder(w, b, r),
            (None, _, _) => {
                let n = w.label(
                    b,
                    LayoutStyle::default().pad(6.0),
                    ink(12.0),
                    &format!("Record {uid}"),
                );
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Label,
                        ..Default::default()
                    },
                );
            }
        }
    });
}

/// What a composition item shows (plain data): its saved document.
#[derive(Clone, Debug, PartialEq)]
pub struct CompositionDef {
    pub body: Arc<str>,
}

/// Where a composition item's document stands: being checked on a worker, compiled, or
/// rejected with its reason.
pub type Checked = Option<Result<Arc<Compiled>, Arc<str>>>;

/// One document, shared by every item that shows it: checked once on a worker, compiled into a
/// template once.
struct Doc {
    body: Arc<str>,
    /// Where its check stands (in the root scope: it outlives any one item).
    checked: Signal<Checked>,
    /// Its template, once compiled.
    tpl: std::cell::Cell<Option<u32>>,
}

/// The compositions' state, kept apart from their rows: each distinct document is checked and
/// compiled once, whatever the number of items showing it, and an item's values outlive its
/// rows.
#[derive(Default)]
pub struct CompositionStore {
    /// The documents, by a hash of their text.
    docs: RefCell<FxHashMap<u64, Vec<Rc<Doc>>>>,
    /// Each item's document and values.
    kept: Rc<Kept>,
    /// The next template logic's id (0 is [`composition`]'s).
    next_logic: std::cell::Cell<u64>,
    /// The part kinds other components provide.
    pub parts: Parts,
}

impl std::fmt::Debug for CompositionStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompositionStore")
            .field("docs", &self.docs.borrow().len())
            .finish_non_exhaustive()
    }
}

impl CompositionStore {
    /// Where item `item`'s document stands.
    pub fn checked(&self, w: &mut World, item: ItemId) -> Checked {
        let doc = self.kept.get(w, item)?.doc.borrow().clone()?;
        w.peek(doc.checked).flatten()
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.kept.forget(w, item);
        self.parts.forget(item);
    }

    /// The document with this text: found, or started on a worker (CC14, CC17).
    fn doc(&self, w: &mut World, body: &Arc<str>) -> Rc<Doc> {
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = rustc_hash::FxHasher::default();
            body.hash(&mut h);
            h.finish()
        };
        if let Some(d) = self
            .docs
            .borrow()
            .get(&key)
            .and_then(|v| v.iter().find(|d| d.body == *body))
        {
            return d.clone();
        }
        let root = w.rt.root();
        let checked: Signal<Checked> = w.within(root, |w| w.signal(None));
        let text = body.clone();
        w.job(
            move || decode(&text).map(Arc::new).map_err(Arc::<str>::from),
            move |w: &mut World, r: Result<Arc<Compiled>, Arc<str>>| w.set(checked, Some(r)),
        );
        let d = Rc::new(Doc {
            body: body.clone(),
            checked,
            tpl: std::cell::Cell::new(None),
        });
        self.docs
            .borrow_mut()
            .entry(key)
            .or_default()
            .push(d.clone());
        d
    }

    /// The template of a checked document, compiled at its first use.
    fn template(&self, w: &mut World, doc: &Doc, compiled: &Arc<Compiled>) -> u32 {
        if let Some(t) = doc.tpl.get() {
            return t;
        }
        let id = self.next_logic.get() + 1;
        self.next_logic.set(id);
        let t = compile_template(w, compiled, &self.parts, &self.kept, id);
        doc.tpl.set(Some(t));
        t
    }
}

/// A composition's own Area (CC11): a shield over its whole box that nothing crosses, attracting
/// nothing, with no rules; declared again when the box changes size (a binding: no closure).
fn own_area(w: &mut World, [item, ..]: [u32; 4]) {
    let [width, height] = w.item_size(item);
    if width > 0.0 && height > 0.0 {
        w.areas(
            item,
            vec![AreaDef {
                key: 0,
                rect: [0.0, 0.0, width, height],
                immunity: ShieldMode::Isolation,
                ..Default::default()
            }],
        );
    }
}

/// The builder of a composition item: its document is decoded, validated and compiled on a worker
/// once for every item that shows it (CC14, CC17), then into a template once; every build is one
/// instance of it, as a built-in card's is. Until the check lands the item shows nothing; a
/// rejected document shows its reason.
pub fn composition_in(def: CompositionDef, store: Rc<CompositionStore>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let st = store.kept.get_or_make(w, item, |w| {
            w.bind(own_area, [item, 0, 0, 0]);
            ItemState::default()
        });
        let found = st.doc.borrow().clone();
        let doc = match found {
            Some(d) => d,
            None => {
                let d = store.doc(w, &def.body);
                *st.doc.borrow_mut() = Some(d.clone());
                d
            }
        };
        match w.peek(doc.checked).flatten() {
            Some(Ok(c)) => {
                let t = store.template(w, &doc, &c);
                w.instantiate(t, root, 0);
            }
            _ => {
                let store = store.clone();
                w.effect(move |w| match w.get(doc.checked) {
                    None => {}
                    Some(Err(e)) => {
                        let n = w.label(
                            root,
                            LayoutStyle::default().pad(8.0),
                            ink(13.0),
                            &format!("This composition cannot be shown: {e}"),
                        );
                        w.semantics(
                            n,
                            Semantics {
                                role: Role::Label,
                                ..Default::default()
                            },
                        );
                    }
                    Some(Ok(c)) => {
                        let t = store.template(w, &doc, &c);
                        w.instantiate(t, root, 0);
                    }
                });
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(src: &str) -> Result<Val, String> {
        let mut inputs = Inputs::default();
        let p = compile(src, &|n| n == "x", &mut inputs)?;
        p.run(&[Val::Num(2.0)])
    }

    #[test]
    fn expressions_compute_and_stay_inside_their_inputs() {
        assert_eq!(eval("1 + 2 * 3").unwrap(), Val::Num(7.0));
        assert_eq!(
            eval("\"Day: \" + x").unwrap(),
            Val::Text(Arc::from("Day: 2"))
        );
        assert_eq!(
            eval("x > 1 ? \"big\" : \"small\"").unwrap(),
            Val::Text(Arc::from("big"))
        );
        assert_eq!(
            eval("x == 2 && len(\"abc\") == 3").unwrap(),
            Val::Bool(true)
        );
        assert_eq!(eval("false || max(x, 5)").unwrap(), Val::Num(5.0));
        assert!(
            eval("y + 1").unwrap_err().contains("Unknown name"),
            "nothing outside its inputs"
        );
        assert!(
            eval("system(\"rm\")")
                .unwrap_err()
                .contains("Unknown function")
        );
        let mut inputs = Inputs::default();
        let long = (0..400).map(|_| "1").collect::<Vec<_>>().join("+");
        let p = compile(&long, &|_| false, &mut inputs).unwrap();
        assert_eq!(p.run(&[]).unwrap(), Val::Num(400.0));
        let mut inputs = Inputs::default();
        let longer = (0..600).map(|_| "1").collect::<Vec<_>>().join("+");
        assert!(
            compile(&longer, &|_| false, &mut inputs)
                .unwrap_err()
                .contains("operations")
        );
        let mut inputs = Inputs::default();
        let p = compile("x + x", &|n| n == "x", &mut inputs).unwrap();
        let big = Val::Text(Arc::from("a".repeat(3000)));
        assert!(p.run(&[big]).is_err());
    }

    fn doc(parts: &str) -> String {
        format!(
            r#"{{"format":"lince.custom_component","composition":{{"name":"Habit tracker","parts":[{parts}]}}}}"#
        )
    }

    #[test]
    fn a_document_is_decoded_validated_and_compiled() {
        let d = doc(r#"
            {"id":"title","size":[200,30],"component":{"kind":"text","text":"Habits"},
             "settings":{"text":"=\"On \" + day"},
             "events":[{"event":"Date selected","action":{"action":"composition.set","value":"day","to":"=event"}}]},
            {"id":"plus","position":[0,40],"size":[80,30],"component":{"kind":"button","label":"+1","action":{"action":"increment","record":7}}}
        "#);
        let c = decode(&d).expect("valid");
        assert_eq!(&*c.name, "Habit tracker");
        assert_eq!(c.values, vec![Arc::<str>::from("day")]);
        assert!(matches!(&c.parts[0].kind, CKind::Text(Setting::Expr(_))));
        assert!(matches!(
            &c.parts[1].kind,
            CKind::Button {
                act: Some(Act::Backend {
                    record: Some(7),
                    ..
                }),
                ..
            }
        ));
    }

    #[test]
    fn hostile_documents_are_rejected_with_a_reason() {
        let cases: Vec<(String, &str)> = vec![
            ("{".into(), "Invalid composition document"),
            (
                r#"{"format":"other","composition":{"name":"x","parts":[]}}"#.into(),
                "format",
            ),
            (
                doc(r#"{"id":"a","size":[1,1],"component":{"kind":"text","text":"x"},"extra":1}"#),
                "Invalid composition document",
            ),
            (
                doc(r#"{"id":"a","size":[0,1],"component":{"kind":"text","text":"x"}}"#),
                "bounds",
            ),
            (
                doc(
                    r#"{"id":"a","size":[1,1],"component":{"kind":"text","text":"x"},"settings":{"text":"=steal()"}}"#,
                ),
                "Unknown function",
            ),
            (
                doc(
                    r#"{"id":"a","size":[1,1],"component":{"kind":"text","text":"x"},"settings":{"text":"=secret"}}"#,
                ),
                "Unknown name",
            ),
            ("x".repeat(MAX_BYTES + 1), "256 KiB"),
        ];
        for (d, why) in cases {
            let e = decode(&d).expect_err("rejected");
            assert!(e.contains(why), "{why}: {e}");
        }
        let many: Vec<String> = (0..257)
            .map(|i| {
                format!(r#"{{"id":"p{i}","size":[1,1],"component":{{"kind":"text","text":"x"}}}}"#)
            })
            .collect();
        assert!(
            decode(&doc(&many.join(",")))
                .unwrap_err()
                .contains("256 parts")
        );
        let mut inner =
            r#"{"id":"leaf","size":[1,1],"component":{"kind":"text","text":"x"}}"#.to_string();
        for k in 0..9 {
            inner = format!(
                r#"{{"id":"n{k}","size":[10,10],"component":{{"kind":"composition","composition":{{"name":"n","parts":[{inner}]}}}}}}"#
            );
        }
        assert!(decode(&doc(&inner)).unwrap_err().contains("8 nested"));
        let settings: Vec<String> = (0..33).map(|i| format!(r#""s{i}":1"#)).collect();
        let d = doc(&format!(
            r#"{{"id":"a","size":[1,1],"component":{{"kind":"text","text":"x"}},"settings":{{{}}}}}"#,
            settings.join(",")
        ));
        assert!(decode(&d).unwrap_err().contains("32 settings"));
    }
}
