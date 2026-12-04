//! A user's WGSL function evaluated on the CPU (the Stage's DR-104): what the mesh mode's vertex
//! stages run on, so that a mesh effect's geometry needs no shader, pipeline or compute job of
//! its own.
//!
//! [`Machine::call`] walks naga's IR of one function: numbers, vectors and structs of `f32`,
//! `i32`, `u32` and `bool`; local variables, branches, switches, loops and calls. Every evaluated
//! expression and statement spends one unit of the call's fuel, and a call that runs out stops
//! with [`Stop::Fuel`]: a function can never run longer than its fuel, whatever it loops over.
//! What the stages have no use for stops the call with [`Stop::Unsupported`]: matrices, arrays,
//! resources and global variables, derivatives, `discard`, the packing and bit-counting
//! built-ins.
//!
//! The module handed in passed naga's validator, so an operand of the wrong kind cannot be
//! reached; where the walk meets one all the same it stops with [`Stop::Shape`] instead of
//! panicking. Integer division by zero gives the dividend and a remainder by zero gives zero, as
//! WGSL says for run time.
//!
//! **Never compiled or run** (28 November, code only). No GPU code: this file runs on a worker
//! of the Program's, behind the gate `mesh-effect` all the same.

use naga::{
    Arena, BinaryOperator, Block, Expression, Function, Handle, Literal, MathFunction, Module,
    RelationalFunction, ScalarKind, Statement, SwitchValue, TypeInner, UnaryOperator,
};

/// Calls nested deeper than this stop the evaluation (WGSL has no recursion; a module holds at
/// most 64 functions).
pub const MAX_DEPTH: u32 = 64;

/// One number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum S {
    F(f32),
    I(i32),
    U(u32),
    B(bool),
}

/// A value of the evaluation.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Scalar(S),
    /// Two to four numbers of one kind: the count and the numbers (the rest unused).
    Vector(u8, [S; 4]),
    /// A struct's members in their order.
    Struct(Vec<Value>),
    /// A local variable (its index) and the path of member and component indices into it.
    Pointer(usize, Vec<u32>),
}

impl Value {
    pub fn f(v: f32) -> Value {
        Value::Scalar(S::F(v))
    }

    pub fn u(v: u32) -> Value {
        Value::Scalar(S::U(v))
    }

    /// A vector of `v`'s floats (two to four).
    pub fn floats(v: &[f32]) -> Value {
        let mut c = [S::F(0.0); 4];
        for (o, x) in c.iter_mut().zip(v) {
            *o = S::F(*x);
        }
        Value::Vector(v.len().clamp(2, 4) as u8, c)
    }

    /// The floats of a vector of exactly `N` of them.
    pub fn as_floats<const N: usize>(&self) -> Option<[f32; N]> {
        match self {
            Value::Vector(n, c) if *n as usize == N => {
                let mut out = [0.0f32; N];
                for (o, s) in out.iter_mut().zip(c.iter()) {
                    *o = match s {
                        S::F(v) => *v,
                        _ => return None,
                    };
                }
                Some(out)
            }
            _ => None,
        }
    }
}

/// Why an evaluation stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The call's fuel ran out.
    Fuel,
    /// Something the stages do not take.
    Unsupported(&'static str),
    /// An operand of a kind the validator rules out.
    Shape(&'static str),
}

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Stop::Fuel => f.write_str("the function takes too many steps"),
            Stop::Unsupported(what) => write!(f, "mesh stages do not take {what}"),
            Stop::Shape(what) => write!(f, "{what} of an unexpected kind"),
        }
    }
}

type R<T> = Result<T, Stop>;

/// The zero value of type `ty`.
pub fn zero(module: &Module, ty: Handle<naga::Type>) -> R<Value> {
    match &module.types[ty].inner {
        TypeInner::Scalar(s) => Ok(Value::Scalar(zero_scalar(s.kind))),
        TypeInner::Vector { size, scalar } => {
            Ok(Value::Vector(*size as u8, [zero_scalar(scalar.kind); 4]))
        }
        TypeInner::Struct { members, .. } => members
            .iter()
            .map(|m| zero(module, m.ty))
            .collect::<R<Vec<Value>>>()
            .map(Value::Struct),
        _ => Err(Stop::Unsupported("matrices, arrays or resources")),
    }
}

fn zero_scalar(kind: ScalarKind) -> S {
    match kind {
        ScalarKind::Sint | ScalarKind::AbstractInt => S::I(0),
        ScalarKind::Uint => S::U(0),
        ScalarKind::Float | ScalarKind::AbstractFloat => S::F(0.0),
        ScalarKind::Bool => S::B(false),
    }
}

/// One call's variables and the expressions evaluated so far.
struct Frame<'m> {
    exprs: &'m Arena<Expression>,
    args: Vec<Value>,
    locals: Vec<Value>,
    seen: Vec<Option<Value>>,
}

enum Flow {
    Next,
    Break,
    Continue,
    Return(Option<Value>),
}

/// The evaluator of one module's functions.
pub struct Machine<'m> {
    module: &'m Module,
    fuel: u32,
    depth: u32,
    /// The module's constants, evaluated once.
    constants: Vec<Option<Value>>,
}

impl<'m> Machine<'m> {
    pub fn new(module: &'m Module) -> Machine<'m> {
        Machine {
            module,
            fuel: 0,
            depth: 0,
            constants: vec![None; module.constants.len()],
        }
    }

    /// The fuel the last call left.
    pub fn fuel(&self) -> u32 {
        self.fuel
    }

    /// Calls `function` with `args`, spending at most `fuel`; its result.
    pub fn call(&mut self, function: Handle<Function>, args: Vec<Value>, fuel: u32) -> R<Value> {
        self.fuel = fuel;
        self.depth = 0;
        self.run(function, args)?
            .ok_or(Stop::Shape("a function with no result"))
    }

    fn spend(&mut self) -> R<()> {
        self.fuel = self.fuel.checked_sub(1).ok_or(Stop::Fuel)?;
        Ok(())
    }

    fn run(&mut self, function: Handle<Function>, args: Vec<Value>) -> R<Option<Value>> {
        if self.depth >= MAX_DEPTH {
            return Err(Stop::Unsupported("calls nested this deep"));
        }
        let module = self.module;
        let f: &'m Function = &module.functions[function];
        if args.len() != f.arguments.len() {
            return Err(Stop::Shape("a call's arguments"));
        }
        let mut frame = Frame {
            exprs: &f.expressions,
            args,
            locals: Vec::with_capacity(f.local_variables.len()),
            seen: vec![None; f.expressions.len()],
        };
        for (_, var) in f.local_variables.iter() {
            frame.locals.push(zero(module, var.ty)?);
        }
        for (h, var) in f.local_variables.iter() {
            if let Some(init) = var.init {
                let v = self.value(&mut frame, init)?;
                frame.locals[h.index()] = v;
            }
        }
        self.depth += 1;
        let flow = self.block(&mut frame, &f.body);
        self.depth -= 1;
        match flow? {
            Flow::Return(v) => Ok(v),
            _ => Ok(None),
        }
    }

    fn constant(&mut self, c: Handle<naga::Constant>) -> R<Value> {
        if let Some(v) = &self.constants[c.index()] {
            return Ok(v.clone());
        }
        let module = self.module;
        let mut frame = Frame {
            exprs: &module.global_expressions,
            args: Vec::new(),
            locals: Vec::new(),
            seen: vec![None; module.global_expressions.len()],
        };
        let v = self.value(&mut frame, module.constants[c].init)?;
        self.constants[c.index()] = Some(v.clone());
        Ok(v)
    }

    /// The value of expression `h`: as evaluated at its `Emit`, else evaluated now (constants,
    /// arguments, variables' pointers: what no statement emits).
    fn value(&mut self, fr: &mut Frame<'m>, h: Handle<Expression>) -> R<Value> {
        if let Some(v) = &fr.seen[h.index()] {
            return Ok(v.clone());
        }
        let v = self.compute(fr, h)?;
        fr.seen[h.index()] = Some(v.clone());
        Ok(v)
    }

    fn compute(&mut self, fr: &mut Frame<'m>, h: Handle<Expression>) -> R<Value> {
        self.spend()?;
        let exprs = fr.exprs;
        match &exprs[h] {
            Expression::Literal(l) => literal(l),
            Expression::Constant(c) => self.constant(*c),
            Expression::ZeroValue(ty) => zero(self.module, *ty),
            Expression::Compose { ty, components } => {
                let mut parts = Vec::with_capacity(components.len());
                for c in components {
                    parts.push(self.value(fr, *c)?);
                }
                compose(self.module, *ty, parts)
            }
            Expression::Access { base, index } => {
                let i = match self.value(fr, *index)? {
                    Value::Scalar(S::U(i)) => i,
                    Value::Scalar(S::I(i)) if i >= 0 => i as u32,
                    _ => return Err(Stop::Shape("an index")),
                };
                let base = self.value(fr, *base)?;
                element(base, i)
            }
            Expression::AccessIndex { base, index } => {
                let base = self.value(fr, *base)?;
                element(base, *index)
            }
            Expression::Splat { size, value } => match self.value(fr, *value)? {
                Value::Scalar(s) => Ok(Value::Vector(*size as u8, [s; 4])),
                _ => Err(Stop::Shape("a splat")),
            },
            Expression::Swizzle {
                size,
                vector,
                pattern,
            } => match self.value(fr, *vector)? {
                Value::Vector(n, c) => {
                    let mut out = [c[0]; 4];
                    for (o, p) in out.iter_mut().zip(pattern.iter()).take(*size as usize) {
                        let i = *p as usize;
                        if i >= n as usize {
                            return Err(Stop::Shape("a swizzle"));
                        }
                        *o = c[i];
                    }
                    Ok(Value::Vector(*size as u8, out))
                }
                _ => Err(Stop::Shape("a swizzle")),
            },
            Expression::FunctionArgument(i) => fr
                .args
                .get(*i as usize)
                .cloned()
                .ok_or(Stop::Shape("an argument")),
            Expression::LocalVariable(v) => Ok(Value::Pointer(v.index(), Vec::new())),
            Expression::Load { pointer } => match self.value(fr, *pointer)? {
                Value::Pointer(local, path) => load(
                    fr.locals.get(local).ok_or(Stop::Shape("a variable"))?,
                    &path,
                ),
                _ => Err(Stop::Shape("a load")),
            },
            Expression::Unary { op, expr } => {
                let v = self.value(fr, *expr)?;
                let op = *op;
                map1(&v, |s| unary(op, s))
            }
            Expression::Binary { op, left, right } => {
                let a = self.value(fr, *left)?;
                let b = self.value(fr, *right)?;
                let op = *op;
                map2(&a, &b, |x, y| binary(op, x, y))
            }
            Expression::Select {
                condition,
                accept,
                reject,
            } => {
                let c = self.value(fr, *condition)?;
                let a = self.value(fr, *accept)?;
                let r = self.value(fr, *reject)?;
                match c {
                    Value::Scalar(S::B(c)) => Ok(if c { a } else { r }),
                    Value::Vector(..) => map3(&c, &a, &r, |c, a, r| match c {
                        S::B(true) => Ok(a),
                        S::B(false) => Ok(r),
                        _ => Err(Stop::Shape("a select")),
                    }),
                    _ => Err(Stop::Shape("a select")),
                }
            }
            Expression::Relational { fun, argument } => {
                let v = self.value(fr, *argument)?;
                relational(*fun, &v)
            }
            Expression::Math {
                fun,
                arg,
                arg1,
                arg2,
                ..
            } => {
                let a = self.value(fr, *arg)?;
                let b = match arg1 {
                    Some(h) => Some(self.value(fr, *h)?),
                    None => None,
                };
                let c = match arg2 {
                    Some(h) => Some(self.value(fr, *h)?),
                    None => None,
                };
                math(*fun, &a, b.as_ref(), c.as_ref())
            }
            Expression::As {
                expr,
                kind,
                convert,
            } => {
                let v = self.value(fr, *expr)?;
                let (kind, bits) = (*kind, convert.is_none());
                map1(&v, |s| Ok(cast(s, kind, bits)))
            }
            Expression::CallResult(_) => Err(Stop::Shape("a call's result before its call")),
            _ => Err(Stop::Unsupported(
                "resources, global variables, derivatives or matrices",
            )),
        }
    }

    fn block(&mut self, fr: &mut Frame<'m>, block: &'m Block) -> R<Flow> {
        for stmt in block.iter() {
            self.spend()?;
            match stmt {
                Statement::Emit(range) => {
                    for h in range.clone() {
                        let v = self.compute(fr, h)?;
                        fr.seen[h.index()] = Some(v);
                    }
                }
                Statement::Block(b) => match self.block(fr, b)? {
                    Flow::Next => {}
                    other => return Ok(other),
                },
                Statement::If {
                    condition,
                    accept,
                    reject,
                } => {
                    let yes = matches!(self.value(fr, *condition)?, Value::Scalar(S::B(true)));
                    match self.block(fr, if yes { accept } else { reject })? {
                        Flow::Next => {}
                        other => return Ok(other),
                    }
                }
                Statement::Switch { selector, cases } => {
                    let sel = self.value(fr, *selector)?;
                    let hit = cases.iter().position(|c| match (&c.value, &sel) {
                        (SwitchValue::I32(a), Value::Scalar(S::I(b))) => a == b,
                        (SwitchValue::U32(a), Value::Scalar(S::U(b))) => a == b,
                        _ => false,
                    });
                    let start = hit.or_else(|| {
                        cases
                            .iter()
                            .position(|c| matches!(c.value, SwitchValue::Default))
                    });
                    if let Some(start) = start {
                        for case in &cases[start..] {
                            match self.block(fr, &case.body)? {
                                Flow::Next => {}
                                Flow::Break => break,
                                other => return Ok(other),
                            }
                            if !case.fall_through {
                                break;
                            }
                        }
                    }
                }
                Statement::Loop {
                    body,
                    continuing,
                    break_if,
                } => loop {
                    self.spend()?;
                    match self.block(fr, body)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        Flow::Next | Flow::Continue => {}
                    }
                    if let Flow::Return(v) = self.block(fr, continuing)? {
                        return Ok(Flow::Return(v));
                    }
                    if let Some(c) = break_if
                        && matches!(self.value(fr, *c)?, Value::Scalar(S::B(true)))
                    {
                        break;
                    }
                },
                Statement::Break => return Ok(Flow::Break),
                Statement::Continue => return Ok(Flow::Continue),
                Statement::Return { value } => {
                    let v = match value {
                        Some(h) => Some(self.value(fr, *h)?),
                        None => None,
                    };
                    return Ok(Flow::Return(v));
                }
                Statement::Store { pointer, value } => {
                    let v = self.value(fr, *value)?;
                    match self.value(fr, *pointer)? {
                        Value::Pointer(local, path) => store(
                            fr.locals.get_mut(local).ok_or(Stop::Shape("a variable"))?,
                            &path,
                            v,
                        )?,
                        _ => return Err(Stop::Shape("a store")),
                    }
                }
                Statement::Call {
                    function,
                    arguments,
                    result,
                } => {
                    let mut args = Vec::with_capacity(arguments.len());
                    for a in arguments {
                        args.push(self.value(fr, *a)?);
                    }
                    let out = self.run(*function, args)?;
                    if let Some(r) = result {
                        fr.seen[r.index()] = Some(out.ok_or(Stop::Shape("a call with no result"))?);
                    }
                }
                _ => {
                    return Err(Stop::Unsupported(
                        "`discard`, barriers, atomics or image writes",
                    ));
                }
            }
        }
        Ok(Flow::Next)
    }
}

fn literal(l: &Literal) -> R<Value> {
    Ok(Value::Scalar(match l {
        Literal::F32(v) => S::F(*v),
        Literal::F64(v) => S::F(*v as f32),
        Literal::AbstractFloat(v) => S::F(*v as f32),
        Literal::I32(v) => S::I(*v),
        Literal::AbstractInt(v) => S::I(*v as i32),
        Literal::U32(v) => S::U(*v),
        Literal::Bool(v) => S::B(*v),
        _ => return Err(Stop::Unsupported("16-bit or 64-bit numbers")),
    }))
}

/// A scalar as `(0, [s; 4])`, a vector as its count and numbers: what the component-wise
/// operations walk, a scalar standing for every component.
fn comps(v: &Value) -> R<(u8, [S; 4])> {
    match v {
        Value::Scalar(s) => Ok((0, [*s; 4])),
        Value::Vector(n, c) => Ok((*n, *c)),
        _ => Err(Stop::Shape("a number or a vector")),
    }
}

fn rebuild(n: u8, c: [S; 4]) -> Value {
    if n == 0 {
        Value::Scalar(c[0])
    } else {
        Value::Vector(n, c)
    }
}

/// The component count two or three operands share (a scalar fits any).
fn common(counts: &[u8]) -> R<u8> {
    let n = counts.iter().copied().max().unwrap_or(0);
    if counts.iter().any(|c| *c != 0 && *c != n) {
        return Err(Stop::Shape("vectors of two sizes"));
    }
    Ok(n)
}

fn map1(a: &Value, f: impl Fn(S) -> R<S>) -> R<Value> {
    let (n, ca) = comps(a)?;
    let mut out = ca;
    for o in out.iter_mut().take((n as usize).max(1)) {
        *o = f(*o)?;
    }
    Ok(rebuild(n, out))
}

fn map2(a: &Value, b: &Value, f: impl Fn(S, S) -> R<S>) -> R<Value> {
    let (na, ca) = comps(a)?;
    let (nb, cb) = comps(b)?;
    let n = common(&[na, nb])?;
    let mut out = ca;
    for i in 0..(n as usize).max(1) {
        out[i] = f(ca[i], cb[i])?;
    }
    Ok(rebuild(n, out))
}

fn map3(a: &Value, b: &Value, c: &Value, f: impl Fn(S, S, S) -> R<S>) -> R<Value> {
    let (na, ca) = comps(a)?;
    let (nb, cb) = comps(b)?;
    let (nc, cc) = comps(c)?;
    let n = common(&[na, nb, nc])?;
    let mut out = ca;
    for i in 0..(n as usize).max(1) {
        out[i] = f(ca[i], cb[i], cc[i])?;
    }
    Ok(rebuild(n, out))
}

fn compose(module: &Module, ty: Handle<naga::Type>, parts: Vec<Value>) -> R<Value> {
    match &module.types[ty].inner {
        TypeInner::Vector { size, .. } => {
            let n = *size as usize;
            let mut out = [S::F(0.0); 4];
            let mut k = 0usize;
            for p in &parts {
                let (pn, pc) = comps(p)?;
                for s in pc.iter().take((pn as usize).max(1)) {
                    if k >= n {
                        return Err(Stop::Shape("a vector's components"));
                    }
                    out[k] = *s;
                    k += 1;
                }
            }
            if k != n {
                return Err(Stop::Shape("a vector's components"));
            }
            Ok(Value::Vector(n as u8, out))
        }
        TypeInner::Struct { members, .. } if members.len() == parts.len() => {
            Ok(Value::Struct(parts))
        }
        _ => Err(Stop::Unsupported("matrices or arrays")),
    }
}

/// Member or component `i` of `base`; of a pointer, the pointer to it.
fn element(base: Value, i: u32) -> R<Value> {
    match base {
        Value::Pointer(local, mut path) => {
            path.push(i);
            Ok(Value::Pointer(local, path))
        }
        Value::Vector(n, c) if i < n as u32 => Ok(Value::Scalar(c[i as usize])),
        Value::Struct(mut m) if (i as usize) < m.len() => Ok(m.swap_remove(i as usize)),
        _ => Err(Stop::Shape("an element")),
    }
}

fn load(target: &Value, path: &[u32]) -> R<Value> {
    let Some((i, rest)) = path.split_first() else {
        return Ok(target.clone());
    };
    match target {
        Value::Struct(m) => load(m.get(*i as usize).ok_or(Stop::Shape("a member"))?, rest),
        Value::Vector(n, c) if rest.is_empty() && *i < *n as u32 => {
            Ok(Value::Scalar(c[*i as usize]))
        }
        _ => Err(Stop::Shape("a path")),
    }
}

fn store(target: &mut Value, path: &[u32], v: Value) -> R<()> {
    let Some((i, rest)) = path.split_first() else {
        *target = v;
        return Ok(());
    };
    match target {
        Value::Struct(m) => store(
            m.get_mut(*i as usize).ok_or(Stop::Shape("a member"))?,
            rest,
            v,
        ),
        Value::Vector(n, c) if rest.is_empty() && *i < *n as u32 => match v {
            Value::Scalar(s) => {
                c[*i as usize] = s;
                Ok(())
            }
            _ => Err(Stop::Shape("a component")),
        },
        _ => Err(Stop::Shape("a path")),
    }
}

fn unary(op: UnaryOperator, s: S) -> R<S> {
    Ok(match (op, s) {
        (UnaryOperator::Negate, S::F(x)) => S::F(-x),
        (UnaryOperator::Negate, S::I(x)) => S::I(x.wrapping_neg()),
        (UnaryOperator::LogicalNot, S::B(x)) => S::B(!x),
        (UnaryOperator::BitwiseNot, S::I(x)) => S::I(!x),
        (UnaryOperator::BitwiseNot, S::U(x)) => S::U(!x),
        _ => return Err(Stop::Shape("a unary operator's operand")),
    })
}

fn binary(op: BinaryOperator, a: S, b: S) -> R<S> {
    use BinaryOperator as O;
    let wrong = Err(Stop::Shape("an operator's operands"));
    Ok(match (a, b) {
        (S::F(x), S::F(y)) => match op {
            O::Add => S::F(x + y),
            O::Subtract => S::F(x - y),
            O::Multiply => S::F(x * y),
            O::Divide => S::F(x / y),
            O::Modulo => S::F(x % y),
            O::Equal => S::B(x == y),
            O::NotEqual => S::B(x != y),
            O::Less => S::B(x < y),
            O::LessEqual => S::B(x <= y),
            O::Greater => S::B(x > y),
            O::GreaterEqual => S::B(x >= y),
            _ => return wrong,
        },
        (S::I(x), S::I(y)) => match op {
            O::Add => S::I(x.wrapping_add(y)),
            O::Subtract => S::I(x.wrapping_sub(y)),
            O::Multiply => S::I(x.wrapping_mul(y)),
            O::Divide => S::I(if y == 0 { x } else { x.wrapping_div(y) }),
            O::Modulo => S::I(if y == 0 { 0 } else { x.wrapping_rem(y) }),
            O::Equal => S::B(x == y),
            O::NotEqual => S::B(x != y),
            O::Less => S::B(x < y),
            O::LessEqual => S::B(x <= y),
            O::Greater => S::B(x > y),
            O::GreaterEqual => S::B(x >= y),
            O::And => S::I(x & y),
            O::ExclusiveOr => S::I(x ^ y),
            O::InclusiveOr => S::I(x | y),
            _ => return wrong,
        },
        (S::U(x), S::U(y)) => match op {
            O::Add => S::U(x.wrapping_add(y)),
            O::Subtract => S::U(x.wrapping_sub(y)),
            O::Multiply => S::U(x.wrapping_mul(y)),
            O::Divide => S::U(x.checked_div(y).unwrap_or(x)),
            O::Modulo => S::U(if y == 0 { 0 } else { x % y }),
            O::Equal => S::B(x == y),
            O::NotEqual => S::B(x != y),
            O::Less => S::B(x < y),
            O::LessEqual => S::B(x <= y),
            O::Greater => S::B(x > y),
            O::GreaterEqual => S::B(x >= y),
            O::And => S::U(x & y),
            O::ExclusiveOr => S::U(x ^ y),
            O::InclusiveOr => S::U(x | y),
            O::ShiftLeft => S::U(x.wrapping_shl(y)),
            O::ShiftRight => S::U(x.wrapping_shr(y)),
            _ => return wrong,
        },
        (S::I(x), S::U(y)) => match op {
            O::ShiftLeft => S::I(x.wrapping_shl(y)),
            O::ShiftRight => S::I(x.wrapping_shr(y)),
            _ => return wrong,
        },
        (S::B(x), S::B(y)) => match op {
            O::Equal => S::B(x == y),
            O::NotEqual => S::B(x != y),
            O::And | O::LogicalAnd => S::B(x && y),
            O::InclusiveOr | O::LogicalOr => S::B(x || y),
            O::ExclusiveOr => S::B(x ^ y),
            _ => return wrong,
        },
        _ => return wrong,
    })
}

/// A conversion to `kind`: of the value, or of its bits (`bits`).
fn cast(s: S, kind: ScalarKind, bits: bool) -> S {
    match kind {
        ScalarKind::Float | ScalarKind::AbstractFloat => S::F(match s {
            S::F(x) => x,
            S::I(x) => {
                if bits {
                    f32::from_bits(x as u32)
                } else {
                    x as f32
                }
            }
            S::U(x) => {
                if bits {
                    f32::from_bits(x)
                } else {
                    x as f32
                }
            }
            S::B(x) => {
                if x {
                    1.0
                } else {
                    0.0
                }
            }
        }),
        ScalarKind::Sint | ScalarKind::AbstractInt => S::I(match s {
            S::F(x) => {
                if bits {
                    x.to_bits() as i32
                } else {
                    x as i32
                }
            }
            S::I(x) => x,
            S::U(x) => x as i32,
            S::B(x) => x as i32,
        }),
        ScalarKind::Uint => S::U(match s {
            S::F(x) => {
                if bits {
                    x.to_bits()
                } else {
                    x as u32
                }
            }
            S::I(x) => x as u32,
            S::U(x) => x,
            S::B(x) => x as u32,
        }),
        ScalarKind::Bool => S::B(match s {
            S::F(x) => x != 0.0,
            S::I(x) => x != 0,
            S::U(x) => x != 0,
            S::B(x) => x,
        }),
    }
}

fn relational(fun: RelationalFunction, v: &Value) -> R<Value> {
    let (n, c) = comps(v)?;
    let used = &c[..(n as usize).max(1)];
    match fun {
        RelationalFunction::All => Ok(Value::Scalar(S::B(
            used.iter().all(|s| matches!(s, S::B(true))),
        ))),
        RelationalFunction::Any => Ok(Value::Scalar(S::B(
            used.iter().any(|s| matches!(s, S::B(true))),
        ))),
        RelationalFunction::IsNan => map1(v, |s| Ok(S::B(matches!(s, S::F(x) if x.is_nan())))),
        RelationalFunction::IsInf => map1(v, |s| Ok(S::B(matches!(s, S::F(x) if x.is_infinite())))),
    }
}

/// The floats of a number or a vector: how many, and the numbers.
fn floats(v: &Value) -> R<(usize, [f32; 4])> {
    let (n, c) = comps(v)?;
    let mut out = [0.0f32; 4];
    for (o, s) in out.iter_mut().zip(c.iter()) {
        *o = match s {
            S::F(x) => *x,
            _ => return Err(Stop::Shape("a float")),
        };
    }
    Ok(((n as usize).max(1), out))
}

/// `n` floats as a value: a number for one, a vector for more.
fn from_floats(n: usize, v: [f32; 4]) -> Value {
    if n <= 1 {
        Value::f(v[0])
    } else {
        Value::floats(&v[..n.min(4)])
    }
}

fn dot(n: usize, a: &[f32; 4], b: &[f32; 4]) -> f32 {
    (0..n.min(4)).map(|i| a[i] * b[i]).sum()
}

fn math(fun: MathFunction, a: &Value, b: Option<&Value>, c: Option<&Value>) -> R<Value> {
    use MathFunction as M;
    let missing = Stop::Shape("a built-in's arguments");
    match fun {
        M::Dot => {
            let ((n, x), (_, y)) = (floats(a)?, floats(b.ok_or(missing)?)?);
            Ok(Value::f(dot(n, &x, &y)))
        }
        M::Cross => {
            let ((n, x), (_, y)) = (floats(a)?, floats(b.ok_or(missing)?)?);
            if n != 3 {
                return Err(Stop::Shape("a cross product's operands"));
            }
            Ok(Value::floats(&[
                x[1] * y[2] - x[2] * y[1],
                x[2] * y[0] - x[0] * y[2],
                x[0] * y[1] - x[1] * y[0],
            ]))
        }
        M::Length => {
            let (n, x) = floats(a)?;
            Ok(Value::f(dot(n, &x, &x).sqrt()))
        }
        M::Distance => {
            let ((n, x), (_, y)) = (floats(a)?, floats(b.ok_or(missing)?)?);
            let d = [x[0] - y[0], x[1] - y[1], x[2] - y[2], x[3] - y[3]];
            Ok(Value::f(dot(n, &d, &d).sqrt()))
        }
        M::Normalize => {
            let (n, x) = floats(a)?;
            let len = dot(n, &x, &x).sqrt();
            Ok(from_floats(n, x.map(|v| v / len)))
        }
        M::Reflect => {
            let ((n, i), (_, nn)) = (floats(a)?, floats(b.ok_or(missing)?)?);
            let k = 2.0 * dot(n, &nn, &i);
            Ok(from_floats(
                n,
                [
                    i[0] - k * nn[0],
                    i[1] - k * nn[1],
                    i[2] - k * nn[2],
                    i[3] - k * nn[3],
                ],
            ))
        }
        M::FaceForward => {
            let ((n, e1), (_, e2), (_, e3)) = (
                floats(a)?,
                floats(b.ok_or(missing)?)?,
                floats(c.ok_or(missing)?)?,
            );
            let sign = if dot(n, &e2, &e3) < 0.0 { 1.0 } else { -1.0 };
            Ok(from_floats(n, e1.map(|v| v * sign)))
        }
        M::Refract => {
            let ((n, e1), (_, e2), (_, e3)) = (
                floats(a)?,
                floats(b.ok_or(missing)?)?,
                floats(c.ok_or(missing)?)?,
            );
            let (eta, d) = (e3[0], dot(n, &e2, &e1));
            let k = 1.0 - eta * eta * (1.0 - d * d);
            if k < 0.0 {
                return Ok(from_floats(n, [0.0; 4]));
            }
            let s = eta * d + k.sqrt();
            Ok(from_floats(
                n,
                [
                    eta * e1[0] - s * e2[0],
                    eta * e1[1] - s * e2[1],
                    eta * e1[2] - s * e2[2],
                    eta * e1[3] - s * e2[3],
                ],
            ))
        }
        _ => match (b, c) {
            (None, _) => map1(a, |x| math1(fun, x)),
            (Some(b), None) => map2(a, b, |x, y| math2(fun, x, y)),
            (Some(b), Some(c)) => map3(a, b, c, |x, y, z| math3(fun, x, y, z)),
        },
    }
}

fn math1(fun: MathFunction, s: S) -> R<S> {
    use MathFunction as M;
    let unsupported = Err(Stop::Unsupported("this built-in function"));
    Ok(match s {
        S::F(x) => S::F(match fun {
            M::Abs => x.abs(),
            M::Saturate => x.clamp(0.0, 1.0),
            M::Cos => x.cos(),
            M::Cosh => x.cosh(),
            M::Sin => x.sin(),
            M::Sinh => x.sinh(),
            M::Tan => x.tan(),
            M::Tanh => x.tanh(),
            M::Acos => x.acos(),
            M::Asin => x.asin(),
            M::Atan => x.atan(),
            M::Asinh => x.asinh(),
            M::Acosh => x.acosh(),
            M::Atanh => x.atanh(),
            M::Radians => x.to_radians(),
            M::Degrees => x.to_degrees(),
            M::Ceil => x.ceil(),
            M::Floor => x.floor(),
            M::Round => x.round_ties_even(),
            M::Fract => x - x.floor(),
            M::Trunc => x.trunc(),
            M::Exp => x.exp(),
            M::Exp2 => x.exp2(),
            M::Log => x.ln(),
            M::Log2 => x.log2(),
            M::Sign => {
                if x > 0.0 {
                    1.0
                } else if x < 0.0 {
                    -1.0
                } else {
                    0.0
                }
            }
            M::Sqrt => x.sqrt(),
            M::InverseSqrt => 1.0 / x.sqrt(),
            _ => return unsupported,
        }),
        S::I(x) => S::I(match fun {
            M::Abs => x.wrapping_abs(),
            M::Sign => x.signum(),
            _ => return unsupported,
        }),
        S::U(x) => match fun {
            M::Abs => S::U(x),
            _ => return unsupported,
        },
        S::B(_) => return unsupported,
    })
}

fn math2(fun: MathFunction, a: S, b: S) -> R<S> {
    use MathFunction as M;
    let unsupported = Err(Stop::Unsupported("this built-in function"));
    Ok(match (a, b) {
        (S::F(x), S::F(y)) => S::F(match fun {
            M::Min => x.min(y),
            M::Max => x.max(y),
            M::Atan2 => x.atan2(y),
            M::Pow => x.powf(y),
            M::Step => {
                if x <= y {
                    1.0
                } else {
                    0.0
                }
            }
            _ => return unsupported,
        }),
        (S::I(x), S::I(y)) => S::I(match fun {
            M::Min => x.min(y),
            M::Max => x.max(y),
            _ => return unsupported,
        }),
        (S::U(x), S::U(y)) => S::U(match fun {
            M::Min => x.min(y),
            M::Max => x.max(y),
            _ => return unsupported,
        }),
        _ => return unsupported,
    })
}

fn math3(fun: MathFunction, a: S, b: S, c: S) -> R<S> {
    use MathFunction as M;
    let unsupported = Err(Stop::Unsupported("this built-in function"));
    Ok(match (a, b, c) {
        (S::F(x), S::F(y), S::F(z)) => S::F(match fun {
            M::Clamp => x.max(y).min(z),
            M::Mix => x * (1.0 - z) + y * z,
            M::SmoothStep => {
                let t = ((z - x) / (y - x)).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            }
            M::Fma => x * y + z,
            _ => return unsupported,
        }),
        (S::I(x), S::I(y), S::I(z)) => match fun {
            M::Clamp => S::I(x.max(y).min(z)),
            _ => return unsupported,
        },
        (S::U(x), S::U(y), S::U(z)) => match fun {
            M::Clamp => S::U(x.max(y).min(z)),
            _ => return unsupported,
        },
        _ => return unsupported,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(source: &str, name: &str, args: Vec<Value>, fuel: u32) -> R<Value> {
        let module = naga::front::wgsl::parse_str(source).expect("parses");
        let f = module
            .functions
            .iter()
            .find(|(_, f)| f.name.as_deref() == Some(name))
            .map(|(h, _)| h)
            .expect("the function");
        Machine::new(&module).call(f, args, fuel)
    }

    #[test]
    fn numbers_vectors_and_branches_evaluate_as_wgsl_says() {
        let src = "const K: f32 = 2.0;\nfn f(p: vec3<f32>, t: f32) -> vec3<f32> {\n    var q = p * K + vec3<f32>(0.0, t, 0.0);\n    if q.y > 1.0 {\n        q.x = -q.x;\n    }\n    return normalize(q) * length(q) + select(vec3<f32>(0.0), vec3<f32>(1.0), q > vec3<f32>(100.0));\n}";
        let out = run(
            src,
            "f",
            vec![Value::floats(&[1.0, 0.5, 0.0]), Value::f(1.0)],
            10_000,
        )
        .expect("evaluates");
        let v = out.as_floats::<3>().expect("a vec3");
        assert!(
            (v[0] + 2.0).abs() < 1e-5 && (v[1] - 2.0).abs() < 1e-5 && v[2].abs() < 1e-5,
            "{v:?}"
        );
    }

    #[test]
    fn structs_calls_and_integers_evaluate() {
        let src = "struct V { position: vec3<f32>, uv: vec2<f32> }\nfn half(x: f32) -> f32 { return x * 0.5; }\nfn g(index: u32, count: u32) -> V {\n    let slot = index % 3u;\n    let x = select(-0.4, 0.4, slot == 1u);\n    return V(vec3<f32>(x, half(f32(count)), 0.0), vec2<f32>(x, 0.0) + 0.5);\n}";
        let out = run(src, "g", vec![Value::u(4), Value::u(6)], 10_000).expect("evaluates");
        let Value::Struct(m) = out else {
            panic!("a struct")
        };
        let (p, uv) = (
            m[0].as_floats::<3>().expect("a vec3"),
            m[1].as_floats::<2>().expect("a vec2"),
        );
        assert!(
            (p[0] - 0.4).abs() < 1e-6 && (p[1] - 3.0).abs() < 1e-6 && p[2] == 0.0,
            "{p:?}"
        );
        assert!(
            (uv[0] - 0.9).abs() < 1e-6 && (uv[1] - 0.5).abs() < 1e-6,
            "{uv:?}"
        );
    }

    #[test]
    fn a_loop_stops_when_its_fuel_is_spent() {
        let src = "fn spin(x: f32) -> f32 {\n    var s = x;\n    loop {\n        s = s + 1.0;\n        if s < 0.0 { break; }\n    }\n    return s;\n}";
        assert_eq!(
            run(src, "spin", vec![Value::f(0.0)], 5_000),
            Err(Stop::Fuel)
        );
        let counted = "fn sum(n: u32) -> f32 {\n    var s = 0.0;\n    for (var i = 0u; i < n; i++) {\n        s += f32(i);\n    }\n    return s;\n}";
        assert_eq!(
            run(counted, "sum", vec![Value::u(5)], 5_000),
            Ok(Value::f(10.0))
        );
    }
}
