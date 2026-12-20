//! Export the committed digital trace on its original integer time base.
pub mod capture;
use super::*;
use lince_kernel::What;
use std::io::{self, Write};

fn bit(v: Logic) -> char {
    match v {
        Logic::Low => '0',
        Logic::High => '1',
        Logic::Z => 'z',
        Logic::X => 'x',
    }
}

impl Circuit {
    /// Write commands, resolved drive and receiver state. VCD uses the same
    /// nanoseconds as the kernel. Equal-time changes retain kernel order.
    /// A wrapped ring cannot reproduce the initial segment.
    pub fn write_vcd(&self, mut out: impl Write) -> io::Result<()> {
        if self.trace.wrapped() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "mixed-signal trace has wrapped",
            ));
        }
        writeln!(out, "$timescale 1ns $end\n$scope module bus $end")?;
        writeln!(
            out,
            "$var wire 1 r receiver $end\n$var wire 1 b resolved $end"
        )?;
        let mut commands = Vec::new();
        for d in &self.model.drivers {
            writeln!(out, "$var wire 1 d{} driver_{} $end", d.source, d.source)?;
            commands.push(d.initial);
        }
        let mut sensed = self.initial_sense;
        let mut bus = self.resolve(&commands);
        let mut receiver = Self::read_receiver(bus, &commands, sensed);
        writeln!(
            out,
            "$upscope $end\n$enddefinitions $end\n#0\n$dumpvars\n{}r\n{}b",
            bit(receiver),
            bit(bus)
        )?;
        for (d, c) in self.model.drivers.iter().zip(&commands) {
            writeln!(out, "{}d{}", bit(*c), d.source)?;
        }
        writeln!(out, "$end")?;
        let mut events = self.trace.iter().peekable();
        let mut time = 0;
        while let Some(first) = events.peek() {
            let stamp = first.stamp;
            if time != stamp.time {
                time = stamp.time;
                writeln!(out, "#{time}")?;
            }
            // The electrical ports publish the settled value for a microstep.
            while let Some(e) =
                events.next_if(|e| (e.stamp.time, e.stamp.micro) == (stamp.time, stamp.micro))
            {
                let What::Input { port, value } = e.what else {
                    continue;
                };
                let state = Logic::decode(value).expect("bus trace value");
                if port == SENSE {
                    sensed = state;
                } else {
                    commands[usize::from(port - INPUT)] = state;
                    writeln!(out, "{}d{}", bit(state), e.stamp.source)?;
                }
            }
            let next = self.resolve(&commands);
            if next != bus {
                bus = next;
                writeln!(out, "{}b", bit(bus))?;
            }
            let next = Self::read_receiver(bus, &commands, sensed);
            if next != receiver {
                receiver = next;
                writeln!(out, "{}r", bit(receiver))?;
            }
        }
        if self.now() > time {
            writeln!(out, "#{}", self.now())?;
        }
        Ok(())
    }
}

/// One digital value on a trace: a resolved scalar or a packed unsigned
/// vector. Four-state vectors collapse to `X` when any bit is unknown, which
/// is what a synthesizable comparison can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Scalar(Logic),
    Vector { width: u8, bits: u64 },
}

impl Value {
    /// The VCD rendering, which is also what a difference reports.
    pub fn render(self) -> String {
        match self {
            Self::Scalar(level) => bit(level).to_string(),
            Self::Vector { width, bits } => {
                let mut text = String::with_capacity(usize::from(width));
                for index in (0..width).rev() {
                    text.push(if bits >> index & 1 == 1 { '1' } else { '0' });
                }
                text
            }
        }
    }

    /// The unsigned value, for comparison against a Rust reference. A scalar
    /// `X` or `Z` has no number.
    pub fn number(self) -> Option<u64> {
        match self {
            Self::Scalar(Logic::Low) => Some(0),
            Self::Scalar(Logic::High) => Some(1),
            Self::Scalar(_) => None,
            Self::Vector { bits, .. } => Some(bits),
        }
    }

    pub fn width(self) -> u8 {
        match self {
            Self::Scalar(_) => 1,
            Self::Vector { width, .. } => width,
        }
    }
}

/// A digital waveform: each signal's value changes on the integer nanosecond
/// time base, in time order. Equal times are kept in insertion order so a
/// microstep sequence stays readable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trace {
    pub signals: std::collections::BTreeMap<String, Vec<(u64, Value)>>,
}

impl Trace {
    /// Record one change. Time may not move backwards on a signal, and a
    /// change must keep the signal's width.
    pub fn push(&mut self, signal: &str, at_ns: u64, value: Value) -> Result<(), String> {
        if signal.is_empty()
            || signal.len() > 128
            || !signal
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_$[].".contains(&b))
        {
            return Err(format!("Invalid trace signal name {signal}"));
        }
        let changes = self.signals.entry(signal.to_owned()).or_default();
        if let Some((last, previous)) = changes.last() {
            if *last > at_ns {
                return Err(format!(
                    "Trace signal {signal} moved backwards from {last} ns to {at_ns} ns"
                ));
            }
            if previous.width() != value.width() {
                return Err(format!(
                    "Trace signal {signal} changed width from {} to {}",
                    previous.width(),
                    value.width()
                ));
            }
        }
        changes.push((at_ns, value));
        Ok(())
    }

    /// The value a signal holds at a time: its last change at or before it.
    pub fn at(&self, signal: &str, at_ns: u64) -> Option<Value> {
        self.signals
            .get(signal)?
            .iter()
            .take_while(|(time, _)| *time <= at_ns)
            .last()
            .map(|(_, value)| *value)
    }

    /// Every time at which any signal changes, in order.
    pub fn times(&self) -> std::collections::BTreeSet<u64> {
        self.signals
            .values()
            .flat_map(|changes| changes.iter().map(|(time, _)| *time))
            .collect()
    }

    pub fn changes(&self) -> usize {
        self.signals.values().map(Vec::len).sum()
    }

    pub fn span_ns(&self) -> u64 {
        self.times().last().copied().unwrap_or(0)
    }
}

/// The identifier code a signal is written under. Printable ASCII without
/// whitespace, so it round-trips through the reader below.
fn code(index: usize) -> String {
    format!("s{index}")
}

/// Write the trace as VCD on its original nanosecond time base.
///
/// The hierarchy is a single `trace` scope. Signal order is the map's order,
/// so two traces of the same design produce comparable documents. A trace with
/// at most one change per signal per nanosecond reads back exactly; several
/// changes at the same nanosecond are written in order, and the ones at the
/// very first nanosecond collapse into `$dumpvars`.
pub fn write_vcd(trace: &Trace, mut out: impl Write) -> io::Result<()> {
    writeln!(out, "$timescale 1ns $end")?;
    writeln!(out, "$scope module trace $end")?;
    let names: Vec<&String> = trace.signals.keys().collect();
    for (index, name) in names.iter().enumerate() {
        let width = trace.signals[*name]
            .first()
            .map_or(1, |(_, value)| value.width());
        writeln!(out, "$var wire {width} {} {name} $end", code(index))?;
    }
    writeln!(out, "$upscope $end")?;
    writeln!(out, "$enddefinitions $end")?;
    let times = trace.times();
    let first = times.iter().next().copied().unwrap_or(0);
    writeln!(out, "#{first}")?;
    writeln!(out, "$dumpvars")?;
    // Only a signal that actually changes at the first time has an initial
    // value. A signal that starts later stays undumped rather than acquiring
    // an invented one, so a trace with at most one change per nanosecond
    // reads back exactly as it was written.
    for (index, name) in names.iter().enumerate() {
        if let Some(value) = trace.at(name, first) {
            write_change(&mut out, &code(index), value)?;
        }
    }
    writeln!(out, "$end")?;
    for time in times {
        if time == first {
            continue;
        }
        writeln!(out, "#{time}")?;
        for (index, name) in names.iter().enumerate() {
            for (at, value) in &trace.signals[*name] {
                if *at == time {
                    write_change(&mut out, &code(index), *value)?;
                }
            }
        }
    }
    Ok(())
}

fn write_change(out: &mut impl Write, code: &str, value: Value) -> io::Result<()> {
    match value {
        Value::Scalar(level) => writeln!(out, "{}{code}", bit(level)),
        Value::Vector { .. } => writeln!(out, "b{} {code}", value.render()),
    }
}

/// How much of a VCD document the reader will accept.
///
/// The defaults suit a bench waveform, not a long capture: 4 MiB of text, 256
/// signals and 65,536 changes. A document that exceeds any one of them is
/// refused by that limit, naming it, rather than being truncated silently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VcdLimits {
    pub max_bytes: usize,
    pub max_signals: usize,
    pub max_changes: usize,
}

impl Default for VcdLimits {
    fn default() -> Self {
        Self {
            max_bytes: 4 * 1024 * 1024,
            max_signals: 256,
            max_changes: 65_536,
        }
    }
}

/// Read a bounded VCD document back into a trace.
///
/// Only the subset this writer produces is accepted: a 1 ns timescale, scalar
/// and unsigned vector wires, `#time` markers and `$dumpvars`. Anything else
/// is refused by name so a failing vector can be located in the waveform
/// rather than guessed at.
pub fn read_vcd(bytes: &[u8], limits: VcdLimits) -> Result<Trace, String> {
    if bytes.len() > limits.max_bytes {
        return Err(format!(
            "VCD document is {} bytes, over the {} byte limit",
            bytes.len(),
            limits.max_bytes
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "VCD document must be UTF-8")?;
    let mut widths: std::collections::BTreeMap<String, (String, u8)> =
        std::collections::BTreeMap::new();
    let mut trace = Trace::default();
    let mut time = 0_u64;
    let mut changes = 0_usize;
    let mut tokens = text.split_whitespace().peekable();
    while let Some(token) = tokens.next() {
        match token {
            "$timescale" => {
                let unit = tokens.next().ok_or("VCD timescale is truncated")?;
                let unit = if unit == "1ns" {
                    "1ns".to_owned()
                } else {
                    format!("{unit}{}", tokens.next().unwrap_or_default())
                };
                if unit != "1ns" {
                    return Err(format!("VCD timescale {unit} is not the 1 ns kernel base"));
                }
                while tokens.next_if(|token| *token != "$end").is_some() {}
                tokens.next();
            }
            "$var" => {
                let kind = tokens.next().ok_or("VCD variable is truncated")?;
                if !["wire", "reg"].contains(&kind) {
                    return Err(format!("VCD variable kind {kind} is not supported"));
                }
                let width: u8 = tokens
                    .next()
                    .ok_or("VCD variable has no width")?
                    .parse()
                    .map_err(|_| "VCD variable width must be 1–64")?;
                if width == 0 || width > 64 {
                    return Err("VCD variable width must be 1–64".into());
                }
                let identifier = tokens.next().ok_or("VCD variable has no identifier")?;
                let name = tokens.next().ok_or("VCD variable has no name")?;
                if widths.len() >= limits.max_signals {
                    return Err(format!(
                        "VCD declares more than {} signals",
                        limits.max_signals
                    ));
                }
                if widths
                    .insert(identifier.to_owned(), (name.to_owned(), width))
                    .is_some()
                {
                    return Err(format!("VCD reuses the identifier {identifier}"));
                }
                while tokens.next_if(|token| *token != "$end").is_some() {}
                tokens.next();
            }
            "$scope" | "$upscope" | "$enddefinitions" | "$dumpvars" | "$dumpall" | "$comment"
            | "$version" | "$date" | "$end" => {
                if ["$scope", "$comment", "$version", "$date"].contains(&token) {
                    while tokens.next_if(|token| *token != "$end").is_some() {}
                    tokens.next();
                }
            }
            _ if token.starts_with('#') => {
                let next: u64 = token[1..]
                    .parse()
                    .map_err(|_| format!("Invalid VCD time marker {token}"))?;
                if next < time {
                    return Err(format!("VCD time moved backwards to {next} ns"));
                }
                time = next;
            }
            _ if token.starts_with('b') || token.starts_with('B') => {
                let digits = &token[1..];
                if !digits.bytes().all(|b| b"01xXzZ".contains(&b)) {
                    return Err(format!("Invalid VCD vector {token}"));
                }
                let identifier = tokens.next().ok_or("VCD vector change has no identifier")?;
                let (name, width) = widths
                    .get(identifier)
                    .ok_or_else(|| format!("VCD change names the unknown signal {identifier}"))?;
                if digits.is_empty() || digits.len() > 64 {
                    return Err(format!("Invalid VCD vector {token}"));
                }
                let value = if digits.bytes().any(|b| b == b'x' || b == b'X' || b == b'z') {
                    Value::Scalar(Logic::X)
                } else {
                    Value::Vector {
                        width: *width,
                        bits: u64::from_str_radix(digits, 2)
                            .map_err(|_| format!("Invalid VCD vector {token}"))?,
                    }
                };
                changes += 1;
                if changes > limits.max_changes {
                    return Err(format!(
                        "VCD carries more than {} changes",
                        limits.max_changes
                    ));
                }
                trace.push(name, time, value)?;
            }
            _ => {
                // The first byte is ASCII once it matches, so slicing at 1 is
                // always a character boundary.
                let level = match token.as_bytes().first().copied() {
                    Some(b'0') => Logic::Low,
                    Some(b'1') => Logic::High,
                    Some(b'x' | b'X') => Logic::X,
                    Some(b'z' | b'Z') => Logic::Z,
                    _ => return Err(format!("Unsupported VCD token {token}")),
                };
                let identifier = &token[1..];
                let identifier = if identifier.is_empty() {
                    tokens.next().ok_or("VCD scalar change has no identifier")?
                } else {
                    identifier
                };
                let (name, _) = widths
                    .get(identifier)
                    .ok_or_else(|| format!("VCD change names the unknown signal {identifier}"))?;
                changes += 1;
                if changes > limits.max_changes {
                    return Err(format!(
                        "VCD carries more than {} changes",
                        limits.max_changes
                    ));
                }
                trace.push(name, time, Value::Scalar(level))?;
            }
        }
    }
    if trace.signals.is_empty() {
        return Err("VCD document declares no signal changes".into());
    }
    Ok(trace)
}
