use super::Logic;
use lince_kernel::{
    Stamp,
    agenda::{Agenda, Job},
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

pub mod sv;
pub use crate::vcd::capture;
pub use crate::vcd::{Trace, Value, VcdLimits, read_vcd, write_vcd};

pub const METHOD: &str = "structural-hdl/1";
const MAX_EVENTS: usize = 4096;
const INPUT_DRIVER: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    And,
    Or,
    Xor,
    Not,
    Buf,
    Dff,
}
#[derive(Clone, Copy, Debug)]
struct Cell {
    op: Op,
    out: usize,
    a: usize,
    b: usize,
}

fn gate(c: Cell, pins: &[Logic]) -> Logic {
    use Logic::*;
    let (a, b) = (pins[c.a], pins[c.b]);
    match c.op {
        Op::And if a == Low || b == Low => Low,
        Op::And if a == High && b == High => High,
        Op::Or if a == High || b == High => High,
        Op::Or if a == Low && b == Low => Low,
        Op::Xor if matches!(a, Low | High) && matches!(b, Low | High) => {
            if a == b {
                Low
            } else {
                High
            }
        }
        Op::Not if a == Low => High,
        Op::Not if a == High => Low,
        Op::Buf if matches!(a, Low | High) => a,
        _ => X,
    }
}
fn resolve(drivers: &BTreeMap<u32, Logic>) -> Logic {
    drivers
        .values()
        .fold(Logic::Z, |result, &v| match (result, v) {
            (a, Logic::Z) => a,
            (Logic::Z, b) => b,
            (a, b) if a == b => a,
            _ => Logic::X,
        })
}
fn symbol(s: &str) -> Result<Logic, String> {
    match s {
        "0" => Ok(Logic::Low),
        "1" => Ok(Logic::High),
        "X" | "x" => Ok(Logic::X),
        "Z" | "z" => Ok(Logic::Z),
        _ => Err(format!("Unknown logic value {s}")),
    }
}
fn intern(names: &mut Vec<String>, name: &str) -> Result<usize, String> {
    if name.len() > 64
        || name.is_empty()
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(format!("Invalid scalar terminal {name}"));
    }
    if let Some(i) = names.iter().position(|s| s == name) {
        return Ok(i);
    }
    if names.len() >= 64 {
        return Err("HDL exceeds 64 scalar nets".into());
    }
    names.push(name.into());
    Ok(names.len() - 1)
}

#[derive(Debug)]
pub struct Part {
    names: Vec<String>,
    cells: Vec<Cell>,
    order: Vec<usize>,
    drivers: Vec<BTreeMap<u32, Logic>>,
    pins: Vec<Logic>,
    clocks: Vec<Logic>,
}
impl Part {
    fn new(names: Vec<String>, cells: Vec<Cell>) -> Result<Self, String> {
        let mut remaining: BTreeSet<_> = (0..cells.len())
            .filter(|&i| cells[i].op != Op::Dff)
            .collect();
        let mut order = Vec::new();
        while !remaining.is_empty() {
            let next = remaining
                .iter()
                .copied()
                .find(|&i| {
                    !remaining
                        .iter()
                        .any(|&j| cells[j].out == cells[i].a || cells[j].out == cells[i].b)
                })
                .ok_or("Unsupported combinational feedback")?;
            remaining.remove(&next);
            order.push(next);
        }
        let mut drivers = vec![BTreeMap::new(); names.len()];
        for (i, c) in cells.iter().enumerate() {
            drivers[c.out].insert(i as u32, Logic::X);
        }
        let pins = drivers.iter().map(resolve).collect();
        let clocks = vec![Logic::Z; cells.len()];
        let mut part = Self {
            names,
            cells,
            order,
            drivers,
            pins,
            clocks,
        };
        part.settle();
        Ok(part)
    }
    pub fn terminals(&self) -> &[String] {
        &self.names
    }
    pub fn level(&self, pin: usize) -> Option<Logic> {
        self.pins.get(pin).copied()
    }
    fn settle(&mut self) {
        for &i in &self.order {
            let c = self.cells[i];
            let v = gate(c, &self.pins);
            self.drivers[c.out].insert(i as u32, v);
            self.pins[c.out] = resolve(&self.drivers[c.out]);
        }
    }
    pub fn deliver(
        &mut self,
        stamp: Stamp,
        batch: &[(usize, u32, Logic)],
        agenda: &mut Agenda,
    ) -> Result<(), String> {
        for &(pin, source, v) in batch {
            let drivers = self.drivers.get_mut(pin).ok_or("Unknown HDL terminal")?;
            drivers.insert(source, v);
            self.pins[pin] = resolve(drivers);
        }
        self.settle();
        for (i, c) in self
            .cells
            .iter()
            .enumerate()
            .filter(|(_, c)| c.op == Op::Dff)
        {
            let clk = self.pins[c.b];
            if self.clocks[i] == Logic::Low && clk == Logic::High {
                let data = match self.pins[c.a] {
                    Logic::Z => Logic::X,
                    v => v,
                };
                if self.drivers[c.out].get(&(i as u32)) != Some(&data) {
                    if stamp.micro >= 63 {
                        return Err("HDL causal depth exceeds 64 microsteps".into());
                    }
                    agenda.push(
                        stamp.after(0, i as u32),
                        i as u32,
                        Job::Deliver {
                            port: c.out as u16,
                            value: data.value(),
                        },
                        None,
                    );
                }
            }
            self.clocks[i] = clk;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timing {
    pub span_ns: u64,
    pub microsteps: u32,
    pub changes: usize,
}

#[derive(Debug)]
pub struct Evaluation {
    pub part: Part,
    pub changes: Vec<(Stamp, usize, Logic)>,
    pub trace: Trace,
    pub timing: Timing,
}

impl Evaluation {
    pub fn waveform(&self, signal: &str) -> Option<&[(u64, Value)]> {
        self.trace.signals.get(signal).map(Vec::as_slice)
    }
}

pub fn evaluate(source: &str, cancel: &AtomicBool) -> Result<Evaluation, String> {
    if source.len() > 65536 {
        return Err("HDL source exceeds 64 KiB".into());
    }
    let mut cells = Vec::new();
    let mut names = Vec::new();
    let mut agenda = Agenda::default();
    for (line_no, line) in source.lines().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let fields: Vec<_> = line
            .split('#')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        let Some(&head) = fields.first() else {
            continue;
        };
        if let Some(t) = head.strip_prefix('@') {
            if !(3..=4).contains(&fields.len()) {
                return Err(format!(
                    "Line {}: expected @ns pin value [driver]",
                    line_no + 1
                ));
            }
            let time = t
                .parse()
                .map_err(|_| "Invalid unsigned nanosecond timestamp")?;
            let pin = intern(&mut names, fields[1])?;
            let value = symbol(fields[2])?;
            let source = fields
                .get(3)
                .map_or(Ok(0), |s| s.parse::<u8>())
                .map_err(|_| "Driver must be 0–255")? as u32
                + INPUT_DRIVER;
            if agenda.len() >= MAX_EVENTS {
                return Err("HDL input quota exceeded".into());
            }
            agenda.push(
                Stamp::new(time, 0, source),
                source,
                Job::Deliver {
                    port: pin as u16,
                    value: value.value(),
                },
                None,
            );
        } else {
            let op = match head {
                "and" => Op::And,
                "or" => Op::Or,
                "xor" => Op::Xor,
                "not" => Op::Not,
                "buf" => Op::Buf,
                "dff" => Op::Dff,
                _ => {
                    return Err(format!(
                        "Line {}: unsupported construct {head}",
                        line_no + 1
                    ));
                }
            };
            let unary = matches!(op, Op::Buf | Op::Not);
            if fields.len() != if unary { 3 } else { 4 } {
                return Err(format!("Line {}: wrong terminal count", line_no + 1));
            }
            if cells.len() >= 64 {
                return Err("HDL exceeds 64 cells".into());
            }
            let out = intern(&mut names, fields[1])?;
            let a = intern(&mut names, fields[2])?;
            let b = if unary {
                a
            } else {
                intern(&mut names, fields[3])?
            };
            cells.push(Cell { op, out, a, b });
        }
    }
    let mut part = Part::new(names, cells)?;
    let mut changes = Vec::new();
    let mut work = 0usize;
    while let Some(first) = agenda.peek() {
        let stamp = first.stamp;
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let before = part.pins.clone();
        let mut batch = Vec::new();
        while agenda
            .peek()
            .is_some_and(|p| (p.stamp.time, p.stamp.micro) == (stamp.time, stamp.micro))
        {
            let event = agenda.pop().ok_or("Empty HDL agenda")?;
            let Job::Deliver { port, value } = event.job else {
                return Err("Unexpected HDL event".into());
            };
            batch.push((
                usize::from(port),
                event.node,
                Logic::decode(value).ok_or("Invalid kernel logic")?,
            ));
        }
        work += batch.len();
        if work > MAX_EVENTS {
            return Err("HDL delivery quota exceeds 4096".into());
        }
        part.deliver(stamp, &batch, &mut agenda)?;
        for (pin, (&old, &new)) in before.iter().zip(&part.pins).enumerate() {
            if old != new {
                if changes.len() >= MAX_EVENTS {
                    return Err("HDL trace quota exceeds 4096".into());
                }
                changes.push((stamp, pin, new));
            }
        }
    }
    let mut trace = Trace::default();
    let mut microsteps = 0;
    for (stamp, pin, value) in &changes {
        let name = part
            .names
            .get(*pin)
            .ok_or("HDL change names an unknown terminal")?;
        microsteps = microsteps.max(stamp.micro);
        trace.push(name, stamp.time, Value::Scalar(*value))?;
    }
    let timing = Timing {
        span_ns: trace.span_ns(),
        microsteps,
        changes: changes.len(),
    };
    Ok(Evaluation {
        part,
        changes,
        trace,
        timing,
    })
}

pub fn reference(cancel: &AtomicBool) -> Result<(), String> {
    let src = "and y a b\ndff q y clk\n@0 clk 0\n@0 a 0\n@0 b 0\n@1 b 1\n@2 a 1\n@2 b 0\n@3 b 1\n@4 clk 1\n@5 b 0";
    let run = evaluate(src, cancel)?;
    let y = run
        .part
        .names
        .iter()
        .position(|n| n == "y")
        .ok_or("Missing AND terminal")?;
    let q = run
        .part
        .names
        .iter()
        .position(|n| n == "q")
        .ok_or("Missing DFF terminal")?;
    let series = |pin| {
        run.changes
            .iter()
            .filter(|(_, i, _)| *i == pin)
            .map(|(s, _, v)| (s.time, s.micro, *v))
            .collect::<Vec<_>>()
    };
    if series(y) != [(0, 0, Logic::Low), (3, 0, Logic::High), (5, 0, Logic::Low)]
        || series(q) != [(4, 1, Logic::High)]
    {
        return Err("Independent AND truth table or clocked hold did not match".into());
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    pub at_ns: u64,
    pub signal: String,
    pub expected: String,
    pub observed: String,
    pub vector: Vec<u64>,
}

pub fn first_difference(a: &Trace, b: &Trace) -> Option<Difference> {
    let mut names: BTreeSet<&str> = a.signals.keys().map(String::as_str).collect();
    names.extend(b.signals.keys().map(String::as_str));
    let mut times = a.times();
    times.extend(b.times());
    for at_ns in times {
        for signal in &names {
            let expected = a.at(signal, at_ns);
            let observed = b.at(signal, at_ns);
            if expected == observed {
                continue;
            }
            let render =
                |value: Option<Value>| value.map_or_else(|| "absent".to_owned(), Value::render);
            let vector = names
                .iter()
                .filter(|other| *other != signal)
                .filter_map(|other| a.at(other, at_ns).and_then(Value::number))
                .collect();
            return Some(Difference {
                at_ns,
                signal: (*signal).to_owned(),
                expected: render(expected),
                observed: render(observed),
                vector,
            });
        }
    }
    None
}

pub const PIXEL_PAIRS: u32 = 65_536;
pub const PIXEL_CYCLE_NS: u64 = 1;

pub fn saturating_reference(a: u8, b: u8) -> u8 {
    a.saturating_add(b)
}

fn pair(index: u64) -> (u64, u64) {
    (index / 256, index % 256)
}

pub fn compare_all_pairs(evaluate: impl Fn(u64, u64) -> u64) -> Result<(), Difference> {
    compare_combinational(&evaluate)?;
    compare_all_pairs_registered(evaluate)
}

fn compare_combinational(evaluate: &impl Fn(u64, u64) -> u64) -> Result<(), Difference> {
    for index in 0..u64::from(PIXEL_PAIRS) {
        let (pixel, bias) = pair(index);
        let expected = u64::from(saturating_reference(pixel as u8, bias as u8));
        let observed = evaluate(pixel, bias);
        if observed != expected {
            return Err(Difference {
                at_ns: index * PIXEL_CYCLE_NS,
                signal: "result".to_owned(),
                expected: expected.to_string(),
                observed: observed.to_string(),
                vector: vec![pixel, bias],
            });
        }
    }
    Ok(())
}

pub fn compare_all_pairs_registered(evaluate: impl Fn(u64, u64) -> u64) -> Result<(), Difference> {
    let mut held: Option<(u64, u64, u64)> = None;
    let mut compared = 0_u32;
    for index in 0..=u64::from(PIXEL_PAIRS) {
        if let Some((pixel, bias, observed)) = held {
            let expected = u64::from(saturating_reference(pixel as u8, bias as u8));
            compared += 1;
            if observed != expected {
                return Err(Difference {
                    at_ns: index * PIXEL_CYCLE_NS,
                    signal: "result_q".to_owned(),
                    expected: expected.to_string(),
                    observed: observed.to_string(),
                    vector: vec![pixel, bias],
                });
            }
        }
        held = (index < u64::from(PIXEL_PAIRS)).then(|| {
            let (pixel, bias) = pair(index);
            (pixel, bias, evaluate(pixel, bias))
        });
    }
    if compared != PIXEL_PAIRS {
        return Err(Difference {
            at_ns: 0,
            signal: "compared".to_owned(),
            expected: PIXEL_PAIRS.to_string(),
            observed: compared.to_string(),
            vector: Vec::new(),
        });
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Claim {
    Simulated {
        trace: String,
    },
    Synthesized {
        netlist: String,
        tool: String,
    },
    TimingClosed {
        report: String,
        corner: String,
    },
    Fabricated {
        lot: String,
        process: String,
    },
}

impl Claim {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Simulated { .. } => "simulation",
            Self::Synthesized { .. } => "synthesis",
            Self::TimingClosed { .. } => "timing",
            Self::Fabricated { .. } => "fabrication",
        }
    }

    pub fn source(&self) -> &str {
        match self {
            Self::Simulated { trace } => trace,
            Self::Synthesized { netlist, .. } => netlist,
            Self::TimingClosed { report, .. } => report,
            Self::Fabricated { lot, .. } => lot,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Open {
    Yes { reason: String },
    No { evidence: Vec<String> },
}

impl Open {
    pub fn is_open(&self) -> bool {
        matches!(self, Self::Yes { .. })
    }
}

pub fn hardware_claim(claims: &[Claim]) -> Open {
    let held = |kind: &str| claims.iter().any(|claim| claim.kind() == kind);
    for (kind, reason) in [
        (
            "simulation",
            "No simulation evidence was recorded; nothing about this block is established yet",
        ),
        (
            "synthesis",
            "No synthesis provider produced a netlist; the simulation evidence stays readable and the hardware claim is open",
        ),
        (
            "timing",
            "No timing report closed a corner; a candidate with unconstrained or missed paths stays experimental",
        ),
        (
            "fabrication",
            "No fabricated part was measured; a successful simulation, netlist and timing run still leaves silicon qualification open",
        ),
    ] {
        if !held(kind) {
            return Open::Yes {
                reason: reason.to_owned(),
            };
        }
    }
    Open::No {
        evidence: claims
            .iter()
            .map(|claim| claim.source().to_owned())
            .collect(),
    }
}

pub fn readable_evidence(claims: &[Claim]) -> BTreeMap<&'static str, Vec<String>> {
    let mut readable: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    for claim in claims {
        readable
            .entry(claim.kind())
            .or_default()
            .push(claim.source().to_owned());
    }
    readable
}
