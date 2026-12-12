//! Guests (M8.R2, D09.6): importers of foreign files and user logic run as WebAssembly with a
//! fuel limit and a memory cap, with no imports — no files, no network, nothing but their own
//! memory.
//!
//! [`GuestRuntime`] is the seam. The runtime linked today, [`InTree`], is a small interpreter
//! written here: modules of one memory and functions over `i32`, without calls, tables, globals
//! or data segments. It counts one unit of fuel per instruction and refuses memory growth past the
//! cap. A full runtime (`wasmtime` with fuel, the architecture's candidate) is not in the tree; it
//! goes behind the same trait. Guests with input get a fixed writable prefix followed by
//! the read-only descriptor mapping. The runtime has no knowledge of any file format.

use serde::{Deserialize, Serialize};

use crate::limits::MIB;

/// A WebAssembly page.
pub const PAGE: u64 = 65_536;

/// A guest's fuel (instructions) and memory (bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestLimits {
    pub fuel: u64,
    pub memory: u64,
}

impl GuestLimits {
    /// An importer's guest: a starting value, replaced by the measured cap of stage 076.
    pub const IMPORTER: GuestLimits = GuestLimits {
        fuel: 1_000_000_000,
        memory: 192 * MIB,
    };
}

/// How a guest ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GuestOutcome {
    Finished {
        value: Option<i32>,
        fuel_used: u64,
        memory: u64,
        refused_growth: u32,
    },
    /// Stopped at its fuel limit.
    FuelExhausted {
        fuel_used: u64,
        memory: u64,
        refused_growth: u32,
    },
    /// Its initial memory is larger than the cap: not started.
    MemoryCap { wanted: u64, cap: u64 },
    /// It trapped (out-of-bounds access, `unreachable`, a malformed stack).
    Trapped { reason: String, fuel_used: u64 },
    /// The module is not one this runtime runs.
    Rejected(String),
}

impl GuestOutcome {
    pub fn words(&self) -> String {
        match self {
            GuestOutcome::Finished {
                value, fuel_used, ..
            } => match value {
                Some(v) => format!("finished with {v} after {fuel_used} instructions"),
                None => format!("finished after {fuel_used} instructions"),
            },
            GuestOutcome::FuelExhausted {
                fuel_used,
                refused_growth,
                ..
            } => format!(
                "stopped at its fuel limit after {fuel_used} instructions ({refused_growth} memory growths refused)"
            ),
            GuestOutcome::MemoryCap { wanted, cap } => format!(
                "not started: it asks for {} MiB, over its cap of {} MiB",
                wanted / MIB,
                cap / MIB
            ),
            GuestOutcome::Trapped { reason, .. } => format!("trapped: {reason}"),
            GuestOutcome::Rejected(why) => format!("rejected: {why}"),
        }
    }
}

/// A WebAssembly runtime with fuel and a memory cap.
pub trait GuestRuntime {
    fn name(&self) -> &'static str;
    /// Runs the export `entry` of `module`, which takes no parameters.
    fn run(&self, module: &[u8], entry: &str, limits: GuestLimits) -> GuestOutcome;
    /// A page-aligned writable prefix followed by the sealed input, included
    /// in the guest cap but never copied. Stores outside the prefix trap.
    /// Copy results back only after a successful return.
    fn run_mapped(
        &self,
        module: &[u8],
        entry: &str,
        limits: GuestLimits,
        input: &[u8],
        scratch: &mut [u8],
    ) -> GuestOutcome;
}

/// The runtime linked today.
pub fn runtime() -> &'static dyn GuestRuntime {
    &InTree
}

/// The small interpreter written in the tree (see the module).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InTree;

impl GuestRuntime for InTree {
    fn name(&self) -> &'static str {
        "the in-tree WebAssembly subset"
    }

    fn run(&self, module: &[u8], entry: &str, limits: GuestLimits) -> GuestOutcome {
        match Module::parse(module) {
            Ok(module) => module.run(entry, limits, None),
            Err(why) => GuestOutcome::Rejected(why),
        }
    }
    fn run_mapped(
        &self,
        module: &[u8],
        entry: &str,
        limits: GuestLimits,
        input: &[u8],
        scratch: &mut [u8],
    ) -> GuestOutcome {
        match Module::parse(module) {
            Ok(module) => module.run(entry, limits, Some((input, scratch))),
            Err(why) => GuestOutcome::Rejected(why),
        }
    }
}

/// Small modules for the tests and the Laboratory.
pub mod modules {
    /// `main` loops without end.
    pub const ENDLESS: &[u8] = &[
        0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // header
        0x01, 0x04, 0x01, 0x60, 0x00, 0x00, // type: [] -> []
        0x03, 0x02, 0x01, 0x00, // function 0 of type 0
        0x07, 0x08, 0x01, 0x04, b'm', b'a', b'i', b'n', 0x00, 0x00, // export "main"
        0x0a, 0x09, 0x01, 0x07, 0x00, 0x03, 0x40, 0x0c, 0x00, 0x0b, 0x0b, // loop br 0 end end
    ];

    /// `main` returns 42.
    pub const FORTY_TWO: &[u8] = &[
        0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // header
        0x01, 0x05, 0x01, 0x60, 0x00, 0x01, 0x7f, // type: [] -> [i32]
        0x03, 0x02, 0x01, 0x00, // function 0 of type 0
        0x07, 0x08, 0x01, 0x04, b'm', b'a', b'i', b'n', 0x00, 0x00, // export "main"
        0x0a, 0x06, 0x01, 0x04, 0x00, 0x41, 0x2a, 0x0b, // i32.const 42 end
    ];

    /// `main` grows its memory by a page at a time without end.
    pub const GROWER: &[u8] = &[
        0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // header
        0x01, 0x04, 0x01, 0x60, 0x00, 0x00, // type: [] -> []
        0x03, 0x02, 0x01, 0x00, // function 0 of type 0
        0x05, 0x03, 0x01, 0x00, 0x01, // one memory of at least one page
        0x07, 0x08, 0x01, 0x04, b'm', b'a', b'i', b'n', 0x00, 0x00, // export "main"
        0x0a, 0x0e, 0x01, 0x0c, 0x00, 0x03, 0x40, 0x41, 0x01, 0x40, 0x00, 0x1a, 0x0c, 0x00, 0x0b,
        0x0b, // loop (memory.grow 1) drop br 0 end end
    ];
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, at: 0 }
    }

    fn done(&self) -> bool {
        self.at >= self.bytes.len()
    }

    fn byte(&mut self) -> Result<u8, String> {
        let b = *self
            .bytes
            .get(self.at)
            .ok_or("the module ends in the middle of a value")?;
        self.at += 1;
        Ok(b)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&end| end <= self.bytes.len())
            .ok_or("the module ends in the middle of a section")?;
        let taken = &self.bytes[self.at..end];
        self.at = end;
        Ok(taken)
    }

    fn rest(&mut self) -> &'a [u8] {
        let rest = &self.bytes[self.at.min(self.bytes.len())..];
        self.at = self.bytes.len();
        rest
    }

    fn u32(&mut self) -> Result<u32, String> {
        let mut result: u64 = 0;
        let mut shift = 0u32;
        loop {
            let b = self.byte()?;
            result |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                break;
            }
            shift += 7;
            if shift > 28 {
                return Err("an integer is too long".into());
            }
        }
        u32::try_from(result).map_err(|_| "an integer is out of range".to_string())
    }

    fn size(&mut self) -> Result<usize, String> {
        usize::try_from(self.u32()?).map_err(|_| "a size is out of range".to_string())
    }

    fn i32(&mut self) -> Result<i32, String> {
        let mut result: i64 = 0;
        let mut shift = 0u32;
        loop {
            let b = self.byte()?;
            result |= i64::from(b & 0x7f) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                if shift < 64 && b & 0x40 != 0 {
                    result |= -1i64 << shift;
                }
                break;
            }
            if shift >= 35 {
                return Err("an integer is too long".into());
            }
        }
        i32::try_from(result).map_err(|_| "an integer is out of range".to_string())
    }
}

fn value_type(r: &mut Reader<'_>) -> Result<(), String> {
    match r.byte()? {
        0x7f => Ok(()),
        other => Err(format!(
            "value type 0x{other:02x} is outside the in-tree subset (i32 only)"
        )),
    }
}

/// One instruction of the subset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Unreachable,
    Nop,
    Block,
    Loop,
    End,
    Br(u32),
    BrIf(u32),
    Return,
    Drop,
    LocalGet(u32),
    LocalSet(u32),
    LocalTee(u32),
    Load(u32, usize),
    And,
    Store(u32),
    MemorySize,
    MemoryGrow,
    Const(i32),
    Eqz,
    Eq,
    Ne,
    LtS,
    LtU,
    Add,
    Sub,
    Mul,
}

fn decode(code: &[u8]) -> Result<Vec<Op>, String> {
    let mut r = Reader::new(code);
    let mut ops = Vec::new();
    while !r.done() {
        let opcode = r.byte()?;
        let op = match opcode {
            0x00 => Op::Unreachable,
            0x01 => Op::Nop,
            0x02 | 0x03 => {
                if r.byte()? != 0x40 {
                    return Err("blocks with values are outside the in-tree subset".into());
                }
                if opcode == 0x02 { Op::Block } else { Op::Loop }
            }
            0x0b => Op::End,
            0x0c => Op::Br(r.u32()?),
            0x0d => Op::BrIf(r.u32()?),
            0x0f => Op::Return,
            0x1a => Op::Drop,
            0x20 => Op::LocalGet(r.u32()?),
            0x21 => Op::LocalSet(r.u32()?),
            0x22 => Op::LocalTee(r.u32()?),
            0x28 | 0x2d | 0x2f => {
                let size = match opcode {
                    0x2d => 1usize,
                    0x2f => 2,
                    _ => 4,
                };
                if r.u32()? > size.ilog2() {
                    return Err("invalid load alignment".into());
                }
                Op::Load(r.u32()?, size)
            }
            0x36 => {
                let _align = r.u32()?;
                Op::Store(r.u32()?)
            }
            0x3f | 0x40 => {
                if r.byte()? != 0 {
                    return Err("only memory 0 exists".into());
                }
                if opcode == 0x3f {
                    Op::MemorySize
                } else {
                    Op::MemoryGrow
                }
            }
            0x41 => Op::Const(r.i32()?),
            0x45 => Op::Eqz,
            0x46 => Op::Eq,
            0x47 => Op::Ne,
            0x48 => Op::LtS,
            0x49 => Op::LtU,
            0x6a => Op::Add,
            0x6b => Op::Sub,
            0x6c => Op::Mul,
            0x71 => Op::And,
            other => {
                return Err(format!(
                    "instruction 0x{other:02x} is outside the in-tree subset"
                ));
            }
        };
        ops.push(op);
    }
    Ok(ops)
}

/// For each `block` and `loop`, the index of its `end`; checks that blocks nest and that the
/// function's own `end` comes last.
fn structure(ops: &[Op]) -> Result<Vec<usize>, String> {
    let mut ends = vec![usize::MAX; ops.len()];
    let mut open: Vec<usize> = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        match op {
            Op::Block | Op::Loop => open.push(i),
            Op::End => match open.pop() {
                Some(start) => ends[start] = i,
                None if i + 1 == ops.len() => {}
                None => return Err("code after the function's end".into()),
            },
            _ => {}
        }
    }
    if !open.is_empty() || ops.last() != Some(&Op::End) {
        return Err("the function's blocks do not close".into());
    }
    Ok(ends)
}

struct Body {
    locals: u32,
    ops: Vec<Op>,
    ends: Vec<usize>,
}

/// The parts of a module the subset runs.
struct Module {
    /// Parameter and result counts.
    types: Vec<(u32, u32)>,
    /// Each function's type.
    functions: Vec<u32>,
    /// Minimum and maximum pages.
    memory: Option<(u32, Option<u32>)>,
    exports: Vec<(String, u32)>,
    bodies: Vec<Body>,
}

impl Module {
    fn parse(bytes: &[u8]) -> Result<Module, String> {
        let mut r = Reader::new(bytes);
        if r.take(4)? != b"\0asm" {
            return Err("not a WebAssembly module".into());
        }
        if r.take(4)? != b"\x01\0\0\0" {
            return Err("only version 1 modules run".into());
        }
        let mut m = Module {
            types: Vec::new(),
            functions: Vec::new(),
            memory: None,
            exports: Vec::new(),
            bodies: Vec::new(),
        };
        let mut last = 0u8;
        while !r.done() {
            let id = r.byte()?;
            let size = r.size()?;
            let mut s = Reader::new(r.take(size)?);
            if id == 0 {
                continue;
            }
            if id <= last {
                return Err("the module's sections are out of order".into());
            }
            last = id;
            match id {
                1 => {
                    for _ in 0..s.u32()? {
                        if s.byte()? != 0x60 {
                            return Err("a type is not a function type".into());
                        }
                        let params = s.u32()?;
                        for _ in 0..params {
                            value_type(&mut s)?;
                        }
                        let results = s.u32()?;
                        for _ in 0..results {
                            value_type(&mut s)?;
                        }
                        if results > 1 {
                            return Err(
                                "functions with several results are outside the in-tree subset"
                                    .into(),
                            );
                        }
                        m.types.push((params, results));
                    }
                }
                2 => {
                    if s.u32()? > 0 {
                        return Err(
                            "guests are offered no imports: no files, no network, nothing but their memory"
                                .into(),
                        );
                    }
                }
                3 => {
                    for _ in 0..s.u32()? {
                        m.functions.push(s.u32()?);
                    }
                }
                5 => match s.u32()? {
                    0 => {}
                    1 => {
                        let flag = s.byte()?;
                        let min = s.u32()?;
                        let max = match flag {
                            0 => None,
                            1 => Some(s.u32()?),
                            _ => {
                                return Err("shared memories are outside the in-tree subset".into());
                            }
                        };
                        m.memory = Some((min, max));
                    }
                    _ => return Err("a module has at most one memory".into()),
                },
                7 => {
                    for _ in 0..s.u32()? {
                        let len = s.size()?;
                        let name = String::from_utf8(s.take(len)?.to_vec())
                            .map_err(|_| "an export's name is not UTF-8".to_string())?;
                        let kind = s.byte()?;
                        let index = s.u32()?;
                        if kind == 0 {
                            m.exports.push((name, index));
                        }
                    }
                }
                10 => {
                    for _ in 0..s.u32()? {
                        let size = s.size()?;
                        let mut b = Reader::new(s.take(size)?);
                        let mut locals = 0u32;
                        for _ in 0..b.u32()? {
                            let count = b.u32()?;
                            value_type(&mut b)?;
                            locals = locals
                                .checked_add(count)
                                .filter(|&l| l <= 50_000)
                                .ok_or("a function has too many locals")?;
                        }
                        let ops = decode(b.rest())?;
                        let ends = structure(&ops)?;
                        m.bodies.push(Body { locals, ops, ends });
                    }
                }
                other => {
                    return Err(format!("section {other} is outside the in-tree subset"));
                }
            }
            if !s.done() {
                return Err("a section is longer than what it holds".into());
            }
        }
        if m.functions.len() != m.bodies.len() {
            return Err("the module's functions and bodies differ in number".into());
        }
        if m.functions.iter().any(|&t| t as usize >= m.types.len()) {
            return Err("a function names a type that does not exist".into());
        }
        Ok(m)
    }

    fn run(
        &self,
        entry: &str,
        limits: GuestLimits,
        map: Option<(&[u8], &mut [u8])>,
    ) -> GuestOutcome {
        let Some(&(_, function)) = self.exports.iter().find(|(name, _)| name == entry) else {
            return GuestOutcome::Rejected(format!("the module exports no function {entry:?}"));
        };
        let (Some(&ty), Some(body)) = (
            self.functions.get(function as usize),
            self.bodies.get(function as usize),
        ) else {
            return GuestOutcome::Rejected("the export names no function".into());
        };
        let (params, results) = self.types[ty as usize];
        if params != 0 {
            return GuestOutcome::Rejected("the entry takes parameters".into());
        }
        let pages = self.memory.map_or(0, |(min, _)| u64::from(min));
        if pages * PAGE > limits.memory {
            return GuestOutcome::MemoryCap {
                wanted: pages * PAGE,
                cap: limits.memory,
            };
        }
        let declared = self
            .memory
            .and_then(|(_, max)| max)
            .map_or(65_536, u64::from);
        if pages > declared || pages > 65536 {
            return GuestOutcome::Rejected("invalid memory declaration".into());
        }
        let (input, memory, out) = match map {
            Some((input, scratch)) => {
                if scratch.is_empty()
                    || !(scratch.len() as u64).is_multiple_of(PAGE)
                    || (input.len() as u64).div_ceil(PAGE) + scratch.len() as u64 / PAGE != pages
                {
                    return GuestOutcome::Rejected(
                        "mapped memory does not fit the declared pages".into(),
                    );
                }
                (Some(input), scratch.to_vec(), Some(scratch))
            }
            None => (None, vec![0; (pages * PAGE) as usize], None),
        };
        let mut machine = Machine {
            memory,
            input,
            has_memory: self.memory.is_some(),
            max_pages: declared.min(limits.memory / PAGE),
            fuel: limits.fuel,
            used: 0,
            refused: 0,
        };
        match machine.execute(body, results) {
            Ok(outcome) => {
                if let Some(out) = out
                    && matches!(outcome, GuestOutcome::Finished { .. })
                {
                    out.copy_from_slice(&machine.memory);
                }
                outcome
            }
            Err(reason) => GuestOutcome::Trapped {
                reason,
                fuel_used: machine.used,
            },
        }
    }
}

struct Label {
    is_loop: bool,
    /// The index of its `block` or `loop`.
    start: usize,
    /// The index of its `end`.
    end: usize,
    /// The value stack's height when it began.
    height: usize,
}

struct Machine<'a> {
    input: Option<&'a [u8]>,
    memory: Vec<u8>,
    has_memory: bool,
    max_pages: u64,
    fuel: u64,
    used: u64,
    refused: u32,
}

fn pop(stack: &mut Vec<i32>) -> Result<i32, String> {
    stack
        .pop()
        .ok_or_else(|| "the value stack is empty".to_string())
}

impl Machine<'_> {
    fn bytes(&self) -> u64 {
        self.memory.len() as u64
            + self
                .input
                .map_or(0, |input| (input.len() as u64).div_ceil(PAGE) * PAGE)
    }
    fn finished(&self, stack: &mut Vec<i32>, results: u32) -> Result<GuestOutcome, String> {
        let value = if results == 1 {
            Some(pop(stack)?)
        } else {
            None
        };
        Ok(GuestOutcome::Finished {
            value,
            fuel_used: self.used,
            memory: self.bytes(),
            refused_growth: self.refused,
        })
    }

    fn address(&self, base: i32, offset: u32) -> Result<usize, String> {
        let at = u64::from(base as u32) + u64::from(offset);
        if at + 4 > self.memory.len() as u64 {
            return Err("an access outside the guest's memory".into());
        }
        usize::try_from(at).map_err(|_| "an address is out of range".to_string())
    }

    fn execute(&mut self, body: &Body, results: u32) -> Result<GuestOutcome, String> {
        let ops = &body.ops;
        let mut locals = vec![0i32; body.locals as usize];
        let mut stack: Vec<i32> = Vec::new();
        let mut labels = vec![Label {
            is_loop: false,
            start: 0,
            end: ops.len() - 1,
            height: 0,
        }];
        let mut pc = 0usize;
        loop {
            if self.used >= self.fuel {
                return Ok(GuestOutcome::FuelExhausted {
                    fuel_used: self.used,
                    memory: self.bytes(),
                    refused_growth: self.refused,
                });
            }
            self.used += 1;
            let op = *ops.get(pc).ok_or("the guest ran past its end")?;
            pc += 1;
            match op {
                Op::Unreachable => return Err("unreachable".into()),
                Op::Nop => {}
                Op::Block | Op::Loop => labels.push(Label {
                    is_loop: op == Op::Loop,
                    start: pc - 1,
                    end: body.ends[pc - 1],
                    height: stack.len(),
                }),
                Op::End => {
                    labels.pop();
                    if labels.is_empty() {
                        return self.finished(&mut stack, results);
                    }
                }
                Op::Br(depth) => {
                    if branch(&mut labels, &mut stack, depth, &mut pc)? {
                        return self.finished(&mut stack, results);
                    }
                }
                Op::BrIf(depth) => {
                    if pop(&mut stack)? != 0 && branch(&mut labels, &mut stack, depth, &mut pc)? {
                        return self.finished(&mut stack, results);
                    }
                }
                Op::Return => return self.finished(&mut stack, results),
                Op::Drop => {
                    pop(&mut stack)?;
                }
                Op::LocalGet(i) => {
                    let v = *locals.get(i as usize).ok_or("no such local")?;
                    stack.push(v);
                }
                Op::LocalSet(i) => {
                    let v = pop(&mut stack)?;
                    *locals.get_mut(i as usize).ok_or("no such local")? = v;
                }
                Op::LocalTee(i) => {
                    let v = *stack.last().ok_or("the value stack is empty")?;
                    *locals.get_mut(i as usize).ok_or("no such local")? = v;
                }
                Op::Load(offset, width) => {
                    let start = u64::from(pop(&mut stack)? as u32) + u64::from(offset);
                    let mut word = [0u8; 4];
                    let (segment, at) = if start >= self.memory.len() as u64 {
                        (
                            self.input.ok_or("load beyond memory")?,
                            start - self.memory.len() as u64,
                        )
                    } else {
                        (self.memory.as_slice(), start)
                    };
                    let at = usize::try_from(at).map_err(|_| "load address overflow")?;
                    let data = segment
                        .get(at..)
                        .and_then(|s| s.get(..width))
                        .ok_or("load outside mapped memory")?;
                    word[..width].copy_from_slice(data);
                    stack.push(i32::from_le_bytes(word));
                }
                Op::Store(offset) => {
                    let value = pop(&mut stack)?;
                    let base = pop(&mut stack)?;
                    let at = self.address(base, offset)?;
                    self.memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
                }
                Op::MemorySize => stack.push((self.bytes() / PAGE) as i32),
                Op::MemoryGrow => {
                    let more = u64::from(pop(&mut stack)? as u32);
                    if !self.has_memory {
                        return Err("the module has no memory".into());
                    }
                    let now = self.bytes() / PAGE;
                    if more == 0 {
                        stack.push(now as i32);
                    } else if self.input.is_some() || now + more > self.max_pages {
                        self.refused = self.refused.saturating_add(1);
                        stack.push(-1);
                    } else {
                        self.memory.resize(((now + more) * PAGE) as usize, 0);
                        stack.push(now as i32);
                    }
                }
                Op::Const(v) => stack.push(v),
                Op::Eqz => {
                    let a = pop(&mut stack)?;
                    stack.push(i32::from(a == 0));
                }
                Op::Eq | Op::Ne | Op::LtS | Op::LtU | Op::Add | Op::Sub | Op::Mul | Op::And => {
                    let b = pop(&mut stack)?;
                    let a = pop(&mut stack)?;
                    stack.push(match op {
                        Op::Eq => i32::from(a == b),
                        Op::Ne => i32::from(a != b),
                        Op::LtS => i32::from(a < b),
                        Op::LtU => i32::from((a as u32) < (b as u32)),
                        Op::And => a & b,
                        Op::Add => a.wrapping_add(b),
                        Op::Sub => a.wrapping_sub(b),
                        _ => a.wrapping_mul(b),
                    });
                }
            }
        }
    }
}

/// A branch to the label `depth` out: a loop starts again, a block is left. True when it leaves
/// the function.
fn branch(
    labels: &mut Vec<Label>,
    stack: &mut Vec<i32>,
    depth: u32,
    pc: &mut usize,
) -> Result<bool, String> {
    let depth = depth as usize;
    if depth >= labels.len() {
        return Err("a branch past the function".into());
    }
    let index = labels.len() - 1 - depth;
    if index == 0 {
        return Ok(true);
    }
    let label = &labels[index];
    stack.truncate(label.height);
    if label.is_loop {
        *pc = label.start + 1;
        labels.truncate(index + 1);
    } else {
        *pc = label.end + 1;
        labels.truncate(index);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: GuestLimits = GuestLimits {
        fuel: 100_000,
        memory: MIB,
    };

    #[test]
    fn an_endless_guest_stops_at_its_fuel_limit() {
        match InTree.run(modules::ENDLESS, "main", LIMITS) {
            GuestOutcome::FuelExhausted { fuel_used, .. } => assert_eq!(fuel_used, LIMITS.fuel),
            other => panic!("expected the fuel limit, got {other:?}"),
        }
    }

    #[test]
    fn a_guest_returns_its_value() {
        assert!(matches!(
            InTree.run(modules::FORTY_TWO, "main", LIMITS),
            GuestOutcome::Finished {
                value: Some(42),
                ..
            }
        ));
        assert!(matches!(
            InTree.run(modules::FORTY_TWO, "other", LIMITS),
            GuestOutcome::Rejected(_)
        ));
    }

    #[test]
    fn a_growing_guest_is_held_at_its_memory_cap() {
        match InTree.run(modules::GROWER, "main", LIMITS) {
            GuestOutcome::FuelExhausted {
                memory,
                refused_growth,
                ..
            } => {
                assert_eq!(memory, MIB);
                assert!(refused_growth > 0);
            }
            other => panic!("expected the fuel limit, got {other:?}"),
        }
        assert!(matches!(
            InTree.run(
                modules::GROWER,
                "main",
                GuestLimits {
                    fuel: 10,
                    memory: 0
                }
            ),
            GuestOutcome::MemoryCap { .. }
        ));
    }

    #[test]
    fn hostile_modules_are_rejected_without_a_panic() {
        assert!(matches!(
            InTree.run(b"not wasm", "main", LIMITS),
            GuestOutcome::Rejected(_)
        ));
        for cut in 0..modules::ENDLESS.len() {
            let outcome = InTree.run(&modules::ENDLESS[..cut], "main", LIMITS);
            assert!(
                !matches!(outcome, GuestOutcome::FuelExhausted { .. }),
                "a module cut at {cut} must not run"
            );
        }
        let mut import = modules::FORTY_TWO.to_vec();
        // An import section with one entry, inserted after the type section.
        import.splice(15..15, [0x02, 0x01, 0x01]);
        assert!(matches!(
            InTree.run(&import, "main", LIMITS),
            GuestOutcome::Rejected(_)
        ));
    }
}
