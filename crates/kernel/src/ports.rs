//! Typed ports and the connection check (Workspace stage 014: D04.5, M6.R1, task 04.T07).
//!
//! A **port** is a localized interface of a device with a stable identity: a number its
//! interface declares, independent of any symbol or mesh that draws it. It states its direction,
//! its kind (a signal, a data stream, or a terminal of one of M6's physical domains), the
//! quantity it carries with its unit, the conversions it accepts and whether it is required.
//!
//! **Sign convention.** A terminal carries one across and one through quantity
//! ([`Domain::ports`]). Terminals joined by connections form a node. The across values of a
//! node's terminals are equal. Each terminal's through value is positive when it flows from the
//! node into the terminal's device, so the through values at a node sum to zero. A signal port is
//! the case with no through quantity: its value goes one way, from the one port that writes it to
//! the ports that read it.
//!
//! **The check.** [`Bench::check`] says, before anything is accepted, whether two ports may be
//! joined, and when they may not, which endpoints are at fault ([`Refused::endpoints`]):
//!
//! - a terminal joins only a terminal of the same domain; a signal never becomes a terminal or a
//!   stream, and no conversion is guessed;
//! - a signal goes from an output to an input, an input has one writer, and units of the same
//!   dimension convert only when the reading port accepts scaling ([`Mapping::Scale`]);
//! - a signal connection with no delay that would close a loop through the devices' feedthrough
//!   is a forbidden cycle, named port by port. Loops of terminals are allowed: closing them is
//!   the domain solver's business (R0167).
//!
//! [`Bench::query`] is the shared query path: the native connection editor and any other client
//! read the same rows ([`Row`]) for direction, quantity, units and accepted mappings.
//!
//! [`b42`] is the bench of fixture B42 used by the stage's proofs.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::sync::Arc;

use lince_network_solver::domains::Domain;
use lince_wire::stepping::Time;

use crate::units::unit;

/// Which way a port's value goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Direction {
    /// A value the device reads.
    In,
    /// A value the device writes.
    Out,
    /// A physical terminal: no direction; its through value follows the sign convention.
    Terminal,
}

impl fmt::Display for Direction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Direction::In => "in",
            Direction::Out => "out",
            Direction::Terminal => "terminal",
        })
    }
}

/// What a signal's value is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    /// A truth value.
    Bool,
    /// A whole number.
    Int,
    /// A quantity written in a unit symbol the kernel reads ([`unit`]).
    Real(String),
}

impl Data {
    /// A quantity in `symbol`.
    pub fn real(symbol: &str) -> Data {
        Data::Real(symbol.to_string())
    }
}

impl fmt::Display for Data {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Data::Bool => f.write_str("truth value"),
            Data::Int => f.write_str("whole number"),
            Data::Real(symbol) => write!(f, "quantity in {symbol}"),
        }
    }
}

/// What a port is: a signal, a data stream or a physical terminal. They are distinct kinds and
/// none becomes another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A directed signal: an across value and no through value.
    Signal(Data),
    /// A directed stream of frames in a named format (an image stream, a data stream).
    Stream(String),
    /// A terminal of one of M6's physical domains (never [`Domain::Signal`]).
    Terminal(Domain),
}

impl Kind {
    /// How the kind is said: "signal", "data stream", "electrical terminal".
    pub fn name(&self) -> String {
        match self {
            Kind::Signal(_) => "signal".to_string(),
            Kind::Stream(_) => "data stream".to_string(),
            Kind::Terminal(domain) => format!("{} terminal", domain.ports().name.to_lowercase()),
        }
    }
}

/// The conversions a reading port accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mapping {
    /// Only a value in its own unit or format.
    Exact,
    /// Also a quantity of the same dimension in another unit, scaled by the ratio of the units.
    Scale,
}

impl fmt::Display for Mapping {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Mapping::Exact => "its own unit only",
            Mapping::Scale => "any unit of its dimension, scaled",
        })
    }
}

/// A port of a device interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    /// Its stable number in the interface.
    pub id: u16,
    pub name: String,
    pub direction: Direction,
    pub kind: Kind,
    pub mapping: Mapping,
    pub required: bool,
}

impl Port {
    fn new(id: u16, name: &str, direction: Direction, kind: Kind) -> Port {
        Port {
            id,
            name: name.to_string(),
            direction,
            kind,
            mapping: Mapping::Exact,
            required: false,
        }
    }

    /// A signal the device reads.
    pub fn input(id: u16, name: &str, data: Data) -> Port {
        Port::new(id, name, Direction::In, Kind::Signal(data))
    }

    /// A signal the device writes.
    pub fn output(id: u16, name: &str, data: Data) -> Port {
        Port::new(id, name, Direction::Out, Kind::Signal(data))
    }

    /// A stream of frames in `format` the device reads.
    pub fn stream_in(id: u16, name: &str, format: &str) -> Port {
        Port::new(id, name, Direction::In, Kind::Stream(format.to_string()))
    }

    /// A stream of frames in `format` the device writes.
    pub fn stream_out(id: u16, name: &str, format: &str) -> Port {
        Port::new(id, name, Direction::Out, Kind::Stream(format.to_string()))
    }

    /// A terminal of `domain`.
    pub fn terminal(id: u16, name: &str, domain: Domain) -> Port {
        Port::new(id, name, Direction::Terminal, Kind::Terminal(domain))
    }

    /// The same port, required.
    pub fn required(mut self) -> Port {
        self.required = true;
        self
    }

    /// The same port, accepting a quantity in another unit of its dimension.
    pub fn scaled(mut self) -> Port {
        self.mapping = Mapping::Scale;
        self
    }

    /// The across quantity with its unit: "Voltage (V)", "Signal value (truth value)".
    pub fn across(&self) -> String {
        match &self.kind {
            Kind::Signal(data) => format!("Signal value ({data})"),
            Kind::Stream(format) => format!("Frames ({format})"),
            Kind::Terminal(domain) => domain.ports().across.to_string(),
        }
    }

    /// The through quantity with its unit; none for a signal or a stream.
    pub fn through(&self) -> Option<&'static str> {
        match &self.kind {
            Kind::Terminal(domain) => domain.ports().through,
            Kind::Signal(_) | Kind::Stream(_) => None,
        }
    }

    /// What the port carries, as a conversion is said: "truth value", "m", "rgba8".
    fn carries(&self) -> String {
        match &self.kind {
            Kind::Signal(Data::Real(symbol)) => symbol.clone(),
            Kind::Signal(data) => data.to_string(),
            Kind::Stream(format) => format.clone(),
            Kind::Terminal(domain) => domain.ports().name.to_string(),
        }
    }
}

/// A device interface: its ports, and which inputs reach which outputs at the same instant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub name: String,
    pub ports: Vec<Port>,
    /// (input, output) port numbers: a value arriving at the input can change the output with
    /// no delay.
    pub feedthrough: Vec<(u16, u16)>,
}

impl Interface {
    /// An interface, checked: distinct port numbers and names, terminals of a physical domain
    /// only, units the kernel reads, feedthrough from an input to an output.
    pub fn new(name: &str, ports: Vec<Port>, feedthrough: &[(u16, u16)]) -> Result<Self, Refused> {
        let invalid = |why: String| Refused::Interface {
            name: name.to_string(),
            why,
        };
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        for port in &ports {
            if !ids.insert(port.id) {
                return Err(invalid(format!("port number {} is used twice", port.id)));
            }
            if port.name.is_empty() || !names.insert(port.name.as_str()) {
                return Err(invalid(format!(
                    "port name “{}” is empty or used twice",
                    port.name
                )));
            }
            let terminal = matches!(port.kind, Kind::Terminal(_));
            if terminal != (port.direction == Direction::Terminal) {
                return Err(invalid(format!(
                    "{} is a {} with the direction {}",
                    port.name,
                    port.kind.name(),
                    port.direction
                )));
            }
            match &port.kind {
                Kind::Terminal(Domain::Signal) => {
                    return Err(invalid(format!(
                        "{} is a terminal of the signal domain: a signal has no through quantity",
                        port.name
                    )));
                }
                Kind::Signal(Data::Real(symbol)) if unit(symbol).is_none() => {
                    return Err(invalid(format!(
                        "{} is in an unknown unit “{symbol}”",
                        port.name
                    )));
                }
                _ => {}
            }
        }
        for &(input, output) in feedthrough {
            let direction = |id: u16| ports.iter().find(|p| p.id == id).map(|p| p.direction);
            if direction(input) != Some(Direction::In) || direction(output) != Some(Direction::Out)
            {
                return Err(invalid(format!(
                    "feedthrough {input} → {output} does not go from an input to an output"
                )));
            }
        }
        Ok(Interface {
            name: name.to_string(),
            ports,
            feedthrough: feedthrough.to_vec(),
        })
    }

    /// The port numbered `id`.
    pub fn port(&self, id: u16) -> Option<&Port> {
        self.ports.iter().find(|p| p.id == id)
    }

    /// The port named `name`.
    pub fn find(&self, name: &str) -> Option<&Port> {
        self.ports.iter().find(|p| p.name == name)
    }
}

/// A device on a bench: an occurrence of an interface, by its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeviceId(pub u32);

/// A port of a device on a bench.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct End {
    pub device: DeviceId,
    pub port: u16,
}

/// An accepted connection's number. Numbers are not reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConnectionId(pub u32);

/// A device on a bench.
#[derive(Clone, Debug)]
pub struct Device {
    pub name: String,
    pub interface: Arc<Interface>,
}

/// What a connection does to the value it carries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Conversion {
    /// The value arrives as it was written.
    Same,
    /// The value arrives multiplied by this factor (the ratio of the two units).
    Scale(f64),
    /// Two terminals share a node: across equal, through summing to zero.
    Node,
}

/// A connection between two ports: from the writer to the reader for a signal or a stream; for
/// two terminals, in the order they were picked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Connection {
    pub from: End,
    pub to: End,
    /// A signal's delay in nanoseconds; always 0 for terminals.
    pub delay: Time,
    pub conversion: Conversion,
}

/// A connection the check allowed, not yet accepted.
#[derive(Clone, Debug, PartialEq)]
pub struct Proposal {
    pub connection: Connection,
    /// The bench revision it was checked against.
    pub revision: u64,
    /// What it joins and how: "Sensor A.distance → Actuator.target · m to mm, ×1000".
    pub summary: String,
    /// The sign convention of what it joins.
    pub convention: String,
}

/// Why two ports may not be joined, or an interface or a device not admitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// An interface that does not hold together, or a device name already taken.
    Interface {
        name: String,
        why: String,
    },
    /// No device of this name.
    UnknownDevice(String),
    /// A port that is not there (removed, or never declared).
    UnknownEnd(String),
    /// A port picked twice.
    SameEnd(String),
    /// Two outputs, or two inputs.
    Direction {
        a: String,
        b: String,
        why: &'static str,
    },
    /// Ports of different kinds: a signal and a terminal, a signal and a stream.
    Kinds {
        a: String,
        a_kind: String,
        b: String,
        b_kind: String,
    },
    /// Terminals of different domains.
    Domains {
        a: String,
        a_domain: &'static str,
        b: String,
        b_domain: &'static str,
    },
    /// A conversion the reading port does not accept, or none exists.
    Conversion {
        from: String,
        from_unit: String,
        to: String,
        to_unit: String,
        why: String,
    },
    /// An input that already has a writer.
    Writer {
        to: String,
        writer: String,
    },
    /// The two ports are already connected.
    Duplicate {
        a: String,
        b: String,
    },
    /// A loop with no delay, port by port, its first port repeated at its end.
    Cycle {
        path: Vec<String>,
    },
    /// The bench changed since the proposal was checked.
    Stale {
        expected: u64,
        found: u64,
    },
    UnknownConnection(u32),
    /// No more numbers for devices or connections.
    Full,
}

impl Refused {
    /// The endpoints at fault, by name, each once, in the order the refusal says them.
    pub fn endpoints(&self) -> Vec<String> {
        let named: Vec<&String> = match self {
            Refused::UnknownEnd(end) | Refused::SameEnd(end) | Refused::UnknownDevice(end) => {
                vec![end]
            }
            Refused::Direction { a, b, .. }
            | Refused::Kinds { a, b, .. }
            | Refused::Domains { a, b, .. }
            | Refused::Duplicate { a, b } => vec![a, b],
            Refused::Conversion { from, to, .. } => vec![from, to],
            Refused::Writer { to, writer } => vec![to, writer],
            Refused::Cycle { path } => path.iter().collect(),
            Refused::Interface { .. }
            | Refused::Stale { .. }
            | Refused::UnknownConnection(_)
            | Refused::Full => Vec::new(),
        };
        let mut once: Vec<String> = Vec::new();
        for name in named {
            if !once.contains(name) {
                once.push(name.clone());
            }
        }
        once
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Interface { name, why } => write!(f, "{name} is not admitted: {why}"),
            Refused::UnknownDevice(name) => write!(f, "No device is called {name}"),
            Refused::UnknownEnd(end) => {
                write!(f, "No port {end}: it was removed or never declared")
            }
            Refused::SameEnd(end) => write!(f, "A port does not connect to itself: {end}"),
            Refused::Direction { a, b, why } => write!(f, "Wrong direction: {a} and {b} {why}"),
            Refused::Kinds {
                a,
                a_kind,
                b,
                b_kind,
            } => write!(
                f,
                "Different kinds: {a} is {}, {b} is {}; no conversion is guessed",
                article(a_kind),
                article(b_kind)
            ),
            Refused::Domains {
                a,
                a_domain,
                b,
                b_domain,
            } => write!(f, "Different domains: {a} is {a_domain}, {b} is {b_domain}"),
            Refused::Conversion {
                from,
                from_unit,
                to,
                to_unit,
                why,
            } => write!(
                f,
                "Unsupported conversion: {from} ({from_unit}) → {to} ({to_unit}): {why}"
            ),
            Refused::Writer { to, writer } => write!(f, "{to} already has a writer: {writer}"),
            Refused::Duplicate { a, b } => write!(f, "Already connected: {a} and {b}"),
            Refused::Cycle { path } => {
                write!(f, "A forbidden cycle with no delay: {}", path.join(" → "))
            }
            Refused::Stale { expected, found } => write!(
                f,
                "The bench changed: it is at revision {found}, the edit was checked at {expected}"
            ),
            Refused::UnknownConnection(id) => write!(f, "No connection {id}"),
            Refused::Full => f.write_str("The bench has no more numbers"),
        }
    }
}

impl std::error::Error for Refused {}

/// Terminals joined into one node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub domain: Domain,
    /// Its terminals, in order.
    pub ends: Vec<End>,
}

impl Node {
    /// Whether values at the node keep the convention: every terminal's across value equal and
    /// the through values (positive into each device) summing to zero, both within `tolerance`.
    /// `values` gives (across, through) by terminal; a terminal without a value fails.
    pub fn holds(&self, values: &BTreeMap<End, (f64, f64)>, tolerance: f64) -> bool {
        let mut across: Option<f64> = None;
        let mut sum = 0.0_f64;
        for end in &self.ends {
            let Some(&(a, t)) = values.get(end) else {
                return false;
            };
            if !a.is_finite() || !t.is_finite() {
                return false;
            }
            let first = *across.get_or_insert(a);
            if (a - first).abs() > tolerance {
                return false;
            }
            sum += t;
        }
        sum.abs() <= tolerance
    }
}

/// Which ports a query asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Select {
    All,
    /// The ports of the device of this name.
    Device(String),
    /// One port.
    End(End),
    /// Terminals of a physical domain, or signals for [`Domain::Signal`].
    Domain(Domain),
}

/// A port as the shared query path returns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub end: End,
    /// "Sensor A.detected".
    pub name: String,
    pub direction: Direction,
    /// "signal", "electrical terminal".
    pub kind: String,
    /// The across quantity with its unit.
    pub across: String,
    /// The through quantity with its unit; none for a signal or a stream.
    pub through: Option<&'static str>,
    pub mapping: Mapping,
    pub required: bool,
    /// How many accepted connections it has.
    pub connections: usize,
}

impl Row {
    /// The row as one line: "Sensor A.detected · signal out · across Signal value (truth value)
    /// · no through quantity".
    pub fn line(&self) -> String {
        let kind = match self.direction {
            Direction::Terminal => self.kind.clone(),
            direction => format!("{} {direction}", self.kind),
        };
        let through = self.through.map_or_else(
            || "no through quantity".to_string(),
            |t| format!("through {t}"),
        );
        let mut line = format!(
            "{} · {kind} · across {} · {through}",
            self.name, self.across
        );
        if self.direction == Direction::In {
            line.push_str(&format!(" · takes {}", self.mapping));
        }
        if self.required {
            line.push_str(" · required");
        }
        line
    }
}

/// Devices and the connections between their ports.
#[derive(Clone, Debug, Default)]
pub struct Bench {
    devices: BTreeMap<DeviceId, Device>,
    connections: BTreeMap<ConnectionId, Connection>,
    last_device: u32,
    last_connection: u32,
    revision: u64,
}

impl Bench {
    pub fn new() -> Bench {
        Bench::default()
    }

    /// Increases with every accepted change.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn bump(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    /// Adds a device called `name`; names are distinct.
    pub fn add(&mut self, name: &str, interface: Arc<Interface>) -> Result<DeviceId, Refused> {
        if name.is_empty() || self.device(name).is_some() {
            return Err(Refused::Interface {
                name: name.to_string(),
                why: "a device needs a name no other device on the bench has".to_string(),
            });
        }
        let next = self.last_device.checked_add(1).ok_or(Refused::Full)?;
        self.last_device = next;
        let id = DeviceId(next);
        self.devices.insert(
            id,
            Device {
                name: name.to_string(),
                interface,
            },
        );
        self.bump();
        Ok(id)
    }

    /// The devices, in the order they were added.
    pub fn devices(&self) -> impl Iterator<Item = (DeviceId, &Device)> {
        self.devices.iter().map(|(&id, d)| (id, d))
    }

    /// The device called `name`.
    pub fn device(&self, name: &str) -> Option<DeviceId> {
        self.devices
            .iter()
            .find(|(_, d)| d.name == name)
            .map(|(&id, _)| id)
    }

    /// Port `port` of the device called `device`.
    pub fn end(&self, device: &str, port: &str) -> Result<End, Refused> {
        let id = self
            .device(device)
            .ok_or_else(|| Refused::UnknownDevice(device.to_string()))?;
        let found = self
            .devices
            .get(&id)
            .and_then(|d| d.interface.find(port))
            .ok_or_else(|| Refused::UnknownEnd(format!("{device}.{port}")))?;
        Ok(End {
            device: id,
            port: found.id,
        })
    }

    /// A port's name, "Sensor A.detected"; a port that is not there by its numbers.
    pub fn name(&self, end: End) -> String {
        match self.devices.get(&end.device) {
            Some(device) => match device.interface.port(end.port) {
                Some(port) => format!("{}.{}", device.name, port.name),
                None => format!("{}.#{}", device.name, end.port),
            },
            None => format!("device {}.#{}", end.device.0, end.port),
        }
    }

    fn port(&self, end: End) -> Result<&Port, Refused> {
        self.devices
            .get(&end.device)
            .and_then(|d| d.interface.port(end.port))
            .ok_or_else(|| Refused::UnknownEnd(self.name(end)))
    }

    /// The accepted connections, in the order they were accepted.
    pub fn connections(&self) -> impl Iterator<Item = (ConnectionId, &Connection)> {
        self.connections.iter().map(|(&id, c)| (id, c))
    }

    /// What a connection joins and how, as one line.
    pub fn summary(&self, connection: &Connection) -> String {
        let (from, to) = (self.name(connection.from), self.name(connection.to));
        let mut line = match connection.conversion {
            Conversion::Node => {
                let domain = match self.port(connection.from).map(|p| &p.kind) {
                    Ok(Kind::Terminal(domain)) => domain.ports().name.to_lowercase(),
                    _ => "physical".to_string(),
                };
                format!("{from} — {to} · one {domain} node")
            }
            Conversion::Same => {
                let carries = self
                    .port(connection.from)
                    .map_or_else(|_| "value".to_string(), |p| p.carries());
                format!("{from} → {to} · {carries}, no conversion")
            }
            Conversion::Scale(factor) => {
                let (a, b) = (
                    self.port(connection.from).map(Port::carries),
                    self.port(connection.to).map(Port::carries),
                );
                let (a, b) = (a.unwrap_or_default(), b.unwrap_or_default());
                format!("{from} → {to} · {a} to {b}, ×{}", number(factor))
            }
        };
        if connection.delay > 0 {
            line.push_str(&format!(" · after {}", duration(connection.delay)));
        }
        line
    }

    /// Whether `a` and `b` may be joined, checked against the bench as it is, before anything is
    /// accepted. A signal or stream's `delay` is in nanoseconds; terminals take none.
    pub fn check(&self, a: End, b: End, delay: Time) -> Result<Proposal, Refused> {
        let (pa, pb) = (self.port(a)?, self.port(b)?);
        if a == b {
            return Err(Refused::SameEnd(self.name(a)));
        }
        let kinds = || Refused::Kinds {
            a: self.name(a),
            a_kind: pa.kind.name(),
            b: self.name(b),
            b_kind: pb.kind.name(),
        };
        let (connection, convention) = match (&pa.kind, &pb.kind) {
            (Kind::Terminal(da), Kind::Terminal(db)) => {
                if da != db {
                    return Err(Refused::Domains {
                        a: self.name(a),
                        a_domain: da.ports().name,
                        b: self.name(b),
                        b_domain: db.ports().name,
                    });
                }
                if self
                    .connections
                    .values()
                    .any(|c| (c.from == a && c.to == b) || (c.from == b && c.to == a))
                {
                    return Err(Refused::Duplicate {
                        a: self.name(a),
                        b: self.name(b),
                    });
                }
                let connection = Connection {
                    from: a,
                    to: b,
                    delay: 0,
                    conversion: Conversion::Node,
                };
                (connection, convention(*da))
            }
            (Kind::Terminal(_), _) | (_, Kind::Terminal(_)) => return Err(kinds()),
            (Kind::Signal(_), Kind::Stream(_)) | (Kind::Stream(_), Kind::Signal(_)) => {
                return Err(kinds());
            }
            _ => {
                let (from, to, pf, pt) = match (pa.direction, pb.direction) {
                    (Direction::Out, Direction::In) => (a, b, pa, pb),
                    (Direction::In, Direction::Out) => (b, a, pb, pa),
                    (Direction::Out, _) => {
                        return Err(Refused::Direction {
                            a: self.name(a),
                            b: self.name(b),
                            why: "both write a value",
                        });
                    }
                    _ => {
                        return Err(Refused::Direction {
                            a: self.name(a),
                            b: self.name(b),
                            why: "both read a value and neither writes it",
                        });
                    }
                };
                let conversion = self.convert(from, pf, to, pt)?;
                if let Some(existing) = self.connections.values().find(|c| c.to == to) {
                    return Err(if existing.from == from {
                        Refused::Duplicate {
                            a: self.name(from),
                            b: self.name(to),
                        }
                    } else {
                        Refused::Writer {
                            to: self.name(to),
                            writer: self.name(existing.from),
                        }
                    });
                }
                if delay == 0
                    && let Some(path) = self.closes_loop(from, to)
                {
                    return Err(Refused::Cycle { path });
                }
                let connection = Connection {
                    from,
                    to,
                    delay,
                    conversion,
                };
                let kind = match pf.kind {
                    Kind::Stream(_) => "Data stream",
                    Kind::Signal(_) | Kind::Terminal(_) => "Signal",
                };
                let convention = format!(
                    "{kind}: across {}, no through quantity; the value goes from {} to {}",
                    pf.across(),
                    self.name(from),
                    self.name(to)
                );
                (connection, convention)
            }
        };
        Ok(Proposal {
            summary: self.summary(&connection),
            connection,
            revision: self.revision,
            convention,
        })
    }

    /// The conversion from `pf` (at `from`) to `pt` (at `to`), both signals or both streams.
    fn convert(&self, from: End, pf: &Port, to: End, pt: &Port) -> Result<Conversion, Refused> {
        let refuse = |why: String| Refused::Conversion {
            from: self.name(from),
            from_unit: pf.carries(),
            to: self.name(to),
            to_unit: pt.carries(),
            why,
        };
        match (&pf.kind, &pt.kind) {
            (Kind::Signal(df), Kind::Signal(dt)) => match (df, dt) {
                (Data::Bool, Data::Bool) | (Data::Int, Data::Int) => Ok(Conversion::Same),
                (Data::Real(uf), Data::Real(ut)) => {
                    if uf == ut {
                        return Ok(Conversion::Same);
                    }
                    let (Some((dim_f, factor_f)), Some((dim_t, factor_t))) = (unit(uf), unit(ut))
                    else {
                        return Err(refuse("a unit is not one the kernel reads".to_string()));
                    };
                    if dim_f != dim_t {
                        return Err(refuse(format!(
                            "{uf} and {ut} measure different things ({dim_f} and {dim_t})"
                        )));
                    }
                    match pt.mapping {
                        Mapping::Exact => Err(refuse(format!("{} takes {ut} only", self.name(to)))),
                        Mapping::Scale => Ok(Conversion::Scale(factor_f / factor_t)),
                    }
                }
                _ => Err(refuse(format!(
                    "no conversion from a {df} to a {dt} is guessed"
                ))),
            },
            (Kind::Stream(ff), Kind::Stream(ft)) => {
                if ff == ft {
                    Ok(Conversion::Same)
                } else {
                    Err(refuse(format!("{} takes {ft} only", self.name(to))))
                }
            }
            _ => Err(refuse("the ports are of different kinds".to_string())),
        }
    }

    /// The ports a value at `end` reaches with no delay: an input's outputs by feedthrough, an
    /// output's readers by connections with no delay.
    fn reaches(&self, end: End) -> Vec<End> {
        let Some(device) = self.devices.get(&end.device) else {
            return Vec::new();
        };
        match device.interface.port(end.port).map(|p| p.direction) {
            Some(Direction::In) => device
                .interface
                .feedthrough
                .iter()
                .filter(|&&(input, _)| input == end.port)
                .map(|&(_, output)| End {
                    device: end.device,
                    port: output,
                })
                .collect(),
            Some(Direction::Out) => self
                .connections
                .values()
                .filter(|c| c.from == end && c.delay == 0)
                .map(|c| c.to)
                .collect(),
            Some(Direction::Terminal) | None => Vec::new(),
        }
    }

    /// The loop a connection with no delay from `from` to `to` would close, port by port from
    /// `from` back to it, if it closes one.
    fn closes_loop(&self, from: End, to: End) -> Option<Vec<String>> {
        let mut came_from = BTreeMap::new();
        let mut seen = BTreeSet::from([to]);
        let mut queue = VecDeque::from([to]);
        while let Some(end) = queue.pop_front() {
            for next in self.reaches(end) {
                if !seen.insert(next) {
                    continue;
                }
                came_from.insert(next, end);
                if next == from {
                    let mut back = vec![from];
                    let mut at = from;
                    while let Some(&previous) = came_from.get(&at) {
                        back.push(previous);
                        at = previous;
                    }
                    back.reverse();
                    let mut path = vec![self.name(from)];
                    path.extend(back.into_iter().map(|e| self.name(e)));
                    return Some(path);
                }
                queue.push_back(next);
            }
        }
        None
    }

    /// Accepts a proposal checked against this revision of the bench.
    pub fn accept(&mut self, proposal: &Proposal) -> Result<ConnectionId, Refused> {
        if proposal.revision != self.revision {
            return Err(Refused::Stale {
                expected: proposal.revision,
                found: self.revision,
            });
        }
        let c = proposal.connection;
        let checked = self.check(c.from, c.to, c.delay)?;
        let next = self.last_connection.checked_add(1).ok_or(Refused::Full)?;
        self.last_connection = next;
        let id = ConnectionId(next);
        self.connections.insert(id, checked.connection);
        self.bump();
        Ok(id)
    }

    /// Checks and accepts in one step.
    pub fn connect(&mut self, a: End, b: End, delay: Time) -> Result<ConnectionId, Refused> {
        let proposal = self.check(a, b, delay)?;
        self.accept(&proposal)
    }

    /// Removes an accepted connection and returns it.
    pub fn disconnect(&mut self, id: ConnectionId) -> Result<Connection, Refused> {
        let removed = self
            .connections
            .remove(&id)
            .ok_or(Refused::UnknownConnection(id.0))?;
        self.bump();
        Ok(removed)
    }

    /// The nodes the terminals form, each with its domain, in the order of their first terminal.
    pub fn nodes(&self) -> Vec<Node> {
        let mut joined: BTreeMap<End, Vec<End>> = BTreeMap::new();
        for c in self.connections.values() {
            if matches!(c.conversion, Conversion::Node) {
                joined.entry(c.from).or_default().push(c.to);
                joined.entry(c.to).or_default().push(c.from);
            }
        }
        let mut seen = BTreeSet::new();
        let mut nodes = Vec::new();
        for &start in joined.keys() {
            if !seen.insert(start) {
                continue;
            }
            let mut ends = Vec::new();
            let mut stack = vec![start];
            while let Some(end) = stack.pop() {
                ends.push(end);
                for &next in joined.get(&end).into_iter().flatten() {
                    if seen.insert(next) {
                        stack.push(next);
                    }
                }
            }
            ends.sort_unstable();
            if let Ok(Port {
                kind: Kind::Terminal(domain),
                ..
            }) = self.port(start)
            {
                nodes.push(Node {
                    domain: *domain,
                    ends,
                });
            }
        }
        nodes
    }

    /// A node as one line: "Electrical node: Supply.+, Lamp.+".
    pub fn node_line(&self, node: &Node) -> String {
        let names: Vec<String> = node.ends.iter().map(|&e| self.name(e)).collect();
        format!("{} node: {}", node.domain.ports().name, names.join(", "))
    }

    /// What the bench lacks: each required port with no connection.
    pub fn diagnose(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for (&id, device) in &self.devices {
            for port in device.interface.ports.iter().filter(|p| p.required) {
                let end = End {
                    device: id,
                    port: port.id,
                };
                if !self
                    .connections
                    .values()
                    .any(|c| c.from == end || c.to == end)
                {
                    lines.push(format!("{} is required and unconnected", self.name(end)));
                }
            }
        }
        lines
    }

    /// The shared query path: the ports `select` names, as rows.
    pub fn query(&self, select: &Select) -> Vec<Row> {
        let mut rows = Vec::new();
        for (&id, device) in &self.devices {
            if let Select::Device(name) = select
                && device.name != *name
            {
                continue;
            }
            for port in &device.interface.ports {
                let end = End {
                    device: id,
                    port: port.id,
                };
                let wanted = match select {
                    Select::All | Select::Device(_) => true,
                    Select::End(e) => *e == end,
                    Select::Domain(Domain::Signal) => matches!(port.kind, Kind::Signal(_)),
                    Select::Domain(domain) => port.kind == Kind::Terminal(*domain),
                };
                if !wanted {
                    continue;
                }
                rows.push(Row {
                    end,
                    name: self.name(end),
                    direction: port.direction,
                    kind: port.kind.name(),
                    across: port.across(),
                    through: port.through(),
                    mapping: port.mapping,
                    required: port.required,
                    connections: self
                        .connections
                        .values()
                        .filter(|c| c.from == end || c.to == end)
                        .count(),
                });
            }
        }
        rows
    }
}

/// The sign convention of terminals of `domain`.
pub fn convention(domain: Domain) -> String {
    let ports = domain.ports();
    match ports.through {
        Some(through) => format!(
            "{}: {} equal at the node; {through} positive into each device at its terminal, \
             summing to zero at the node",
            ports.name, ports.across
        ),
        None => format!("{}: {}, no through quantity", ports.name, ports.across),
    }
}

/// "a signal", "an electrical terminal".
fn article(noun: &str) -> String {
    let vowel = noun
        .chars()
        .next()
        .is_some_and(|c| matches!(c.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u'));
    if vowel {
        format!("an {noun}")
    } else {
        format!("a {noun}")
    }
}

/// A factor as few digits as say it: 1000, 0.001, 2.5.
fn number(x: f64) -> String {
    let fixed = format!("{x:.6}");
    let trimmed = fixed.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-" || trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// A delay in the largest unit that says it whole.
fn duration(ns: Time) -> String {
    if ns % 1_000_000 == 0 {
        format!("{} ms", ns / 1_000_000)
    } else if ns % 1_000 == 0 {
        format!("{} µs", ns / 1_000)
    } else {
        format!("{ns} ns")
    }
}

/// Port numbers of fixture B42's interfaces.
pub mod b42_ports {
    pub const SUPPLY_AVAILABLE: u16 = 1;
    pub const SUPPLY_PLUS: u16 = 2;
    pub const SUPPLY_MINUS: u16 = 3;
    pub const SENSOR_SUPPLY: u16 = 1;
    pub const SENSOR_ENABLE: u16 = 2;
    pub const SENSOR_DETECTED: u16 = 3;
    pub const SENSOR_DISTANCE: u16 = 4;
    pub const GATE_A: u16 = 1;
    pub const GATE_B: u16 = 2;
    pub const GATE_OUT: u16 = 3;
}

/// Fixture B42's bench: a supply, two occurrences of one sensor interface, an either-or gate, a
/// functional lamp, an unconditional light, a camera with a monitor, and a sliding actuator.
/// Nothing is connected.
///
/// | Device | Ports |
/// | --- | --- |
/// | Supply | `available` (truth value, out); `+`, `-` (electrical) |
/// | Sensor A, Sensor B | `supply` (truth value, in, required); `enable` (truth value, in); `detected` (truth value, out); `distance` (m, out). `supply` and `enable` reach `detected` at once |
/// | Gate | `a` (truth value, in, required), `b` (truth value, in); `out` (truth value, out). Both inputs reach `out` at once |
/// | Lamp | `on` (truth value, in, required); `+`, `-` (electrical); `case` (thermal) |
/// | Light | `+`, `-` (electrical) |
/// | Camera | `trigger` (truth value, in); `focus` (mm, in, its own unit only); `frames` (rgba8 stream, out) |
/// | Monitor | `view` (rgba8 stream, in) |
/// | Actuator | `target` (mm, in, scaled); `reached` (truth value, out); `carriage` (translation) |
pub fn b42() -> Result<Bench, Refused> {
    use b42_ports::*;
    let truth = || Data::Bool;
    let supply = Interface::new(
        "Supply",
        vec![
            Port::output(SUPPLY_AVAILABLE, "available", truth()),
            Port::terminal(SUPPLY_PLUS, "+", Domain::Electrical),
            Port::terminal(SUPPLY_MINUS, "-", Domain::Electrical),
        ],
        &[],
    )?;
    let sensor = Arc::new(Interface::new(
        "Sensor",
        vec![
            Port::input(SENSOR_SUPPLY, "supply", truth()).required(),
            Port::input(SENSOR_ENABLE, "enable", truth()),
            Port::output(SENSOR_DETECTED, "detected", truth()),
            Port::output(SENSOR_DISTANCE, "distance", Data::real("m")),
        ],
        &[
            (SENSOR_SUPPLY, SENSOR_DETECTED),
            (SENSOR_ENABLE, SENSOR_DETECTED),
        ],
    )?);
    let gate = Interface::new(
        "Gate",
        vec![
            Port::input(GATE_A, "a", truth()).required(),
            Port::input(GATE_B, "b", truth()),
            Port::output(GATE_OUT, "out", truth()),
        ],
        &[(GATE_A, GATE_OUT), (GATE_B, GATE_OUT)],
    )?;
    let lamp = Interface::new(
        "Lamp",
        vec![
            Port::input(1, "on", truth()).required(),
            Port::terminal(2, "+", Domain::Electrical),
            Port::terminal(3, "-", Domain::Electrical),
            Port::terminal(4, "case", Domain::Thermal),
        ],
        &[],
    )?;
    let light = Interface::new(
        "Light",
        vec![
            Port::terminal(1, "+", Domain::Electrical),
            Port::terminal(2, "-", Domain::Electrical),
        ],
        &[],
    )?;
    let camera = Interface::new(
        "Camera",
        vec![
            Port::input(1, "trigger", truth()),
            Port::input(2, "focus", Data::real("mm")),
            Port::stream_out(3, "frames", "rgba8"),
        ],
        &[],
    )?;
    let monitor = Interface::new("Monitor", vec![Port::stream_in(1, "view", "rgba8")], &[])?;
    let actuator = Interface::new(
        "Actuator",
        vec![
            Port::input(1, "target", Data::real("mm")).scaled(),
            Port::output(2, "reached", truth()),
            Port::terminal(3, "carriage", Domain::Translation),
        ],
        &[],
    )?;
    let mut bench = Bench::new();
    bench.add("Supply", Arc::new(supply))?;
    bench.add("Sensor A", sensor.clone())?;
    bench.add("Sensor B", sensor)?;
    bench.add("Gate", Arc::new(gate))?;
    bench.add("Lamp", Arc::new(lamp))?;
    bench.add("Light", Arc::new(light))?;
    bench.add("Camera", Arc::new(camera))?;
    bench.add("Monitor", Arc::new(monitor))?;
    bench.add("Actuator", Arc::new(actuator))?;
    Ok(bench)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end(bench: &Bench, device: &str, port: &str) -> End {
        bench.end(device, port).expect("the fixture has the port")
    }

    fn join(bench: &mut Bench, a: (&str, &str), b: (&str, &str)) -> Result<ConnectionId, Refused> {
        let (a, b) = (end(bench, a.0, a.1), end(bench, b.0, b.1));
        bench.connect(a, b, 0)
    }

    /// The signal wiring of check 1: the sensor powered and seen by the lamp through the gate.
    fn wired() -> Bench {
        let mut bench = b42().expect("fixture B42 is admitted");
        join(&mut bench, ("Supply", "available"), ("Sensor A", "supply")).expect("supply");
        join(&mut bench, ("Sensor A", "detected"), ("Gate", "a")).expect("sensor to gate");
        join(&mut bench, ("Gate", "out"), ("Lamp", "on")).expect("gate to lamp");
        bench
    }

    #[test]
    fn compatible_b42_ports_connect() {
        let mut bench = wired();
        assert_eq!(bench.connections().count(), 3);
        // Picked reader first, the connection still goes from the writer.
        let id = join(&mut bench, ("Sensor B", "supply"), ("Supply", "available"))
            .expect("an output fans out");
        let (_, c) = bench
            .connections()
            .find(|&(i, _)| i == id)
            .expect("accepted");
        assert_eq!(bench.name(c.from), "Supply.available");
        assert_eq!(bench.name(c.to), "Sensor B.supply");
        // Metres into a port that accepts scaling: ×1000 to millimetres.
        let (from, to) = (
            end(&bench, "Sensor A", "distance"),
            end(&bench, "Actuator", "target"),
        );
        let proposal = bench.check(from, to, 0).expect("scaled");
        match proposal.connection.conversion {
            Conversion::Scale(f) => assert!((f - 1000.0).abs() < 1e-9),
            other => panic!("expected a scale, got {other:?}"),
        }
        assert_eq!(
            proposal.summary,
            "Sensor A.distance → Actuator.target · m to mm, ×1000"
        );
        bench.accept(&proposal).expect("accepted");
        join(&mut bench, ("Camera", "frames"), ("Monitor", "view")).expect("same stream format");
        assert_eq!(bench.connections().count(), 6);
        assert_eq!(
            bench.revision(),
            9 + 6,
            "nine devices added, six connections accepted"
        );
    }

    #[test]
    fn an_unsupported_conversion_names_both_endpoints_before_acceptance() {
        let bench = wired();
        let before = bench.revision();
        let (distance, focus) = (
            end(&bench, "Sensor A", "distance"),
            end(&bench, "Camera", "focus"),
        );
        let refused = bench
            .check(distance, focus, 0)
            .expect_err("focus takes mm only");
        assert_eq!(
            refused.to_string(),
            "Unsupported conversion: Sensor A.distance (m) → Camera.focus (mm): Camera.focus takes mm only"
        );
        assert_eq!(refused.endpoints(), ["Sensor A.distance", "Camera.focus"]);
        // A truth value is never guessed into a length.
        let detected = end(&bench, "Sensor B", "detected");
        let target = end(&bench, "Actuator", "target");
        let refused = bench.check(detected, target, 0).expect_err("no guess");
        assert_eq!(
            refused.to_string(),
            "Unsupported conversion: Sensor B.detected (truth value) → Actuator.target (mm): no conversion from a truth value to a quantity in mm is guessed"
        );
        assert_eq!(
            refused.endpoints(),
            ["Sensor B.detected", "Actuator.target"]
        );
        assert_eq!(bench.revision(), before, "nothing was accepted");
        assert_eq!(bench.connections().count(), 3);
    }

    #[test]
    fn units_of_different_dimensions_never_convert() {
        let probe = Interface::new(
            "Probe",
            vec![Port::output(1, "temperature", Data::real("K"))],
            &[],
        )
        .expect("admitted");
        let heater = Interface::new(
            "Heater",
            vec![Port::input(1, "level", Data::real("m")).scaled()],
            &[],
        )
        .expect("admitted");
        let mut bench = Bench::new();
        bench.add("Probe", Arc::new(probe)).expect("added");
        bench.add("Heater", Arc::new(heater)).expect("added");
        let refused = join(&mut bench, ("Probe", "temperature"), ("Heater", "level"))
            .expect_err("K is not a length");
        assert_eq!(
            refused.to_string(),
            "Unsupported conversion: Probe.temperature (K) → Heater.level (m): K and m measure different things (K and m)"
        );
    }

    #[test]
    fn a_forbidden_cycle_is_refused_with_its_loop_named() {
        let mut bench = wired();
        let (out, enable) = (
            end(&bench, "Gate", "out"),
            end(&bench, "Sensor A", "enable"),
        );
        let refused = bench
            .check(out, enable, 0)
            .expect_err("a loop with no delay");
        assert_eq!(
            refused,
            Refused::Cycle {
                path: vec![
                    "Gate.out".into(),
                    "Sensor A.enable".into(),
                    "Sensor A.detected".into(),
                    "Gate.a".into(),
                    "Gate.out".into(),
                ]
            }
        );
        assert_eq!(
            refused.to_string(),
            "A forbidden cycle with no delay: Gate.out → Sensor A.enable → Sensor A.detected → Gate.a → Gate.out"
        );
        assert_eq!(
            refused.endpoints(),
            ["Gate.out", "Sensor A.enable", "Sensor A.detected", "Gate.a"]
        );
        // The same feedback with a delay is not a loop at one instant.
        let proposal = bench
            .check(out, enable, 1_000_000)
            .expect("delayed feedback");
        assert_eq!(
            proposal.summary,
            "Gate.out → Sensor A.enable · truth value, no conversion · after 1 ms"
        );
        bench.accept(&proposal).expect("accepted");
        // The delayed connection is in no loop at one instant; the gate's own feedback still is.
        assert!(matches!(
            bench.check(out, end(&bench, "Gate", "b"), 0),
            Err(Refused::Cycle { .. })
        ));
    }

    #[test]
    fn a_self_loop_through_a_gate_is_named() {
        let bench = b42().expect("fixture");
        let (out, b) = (end(&bench, "Gate", "out"), end(&bench, "Gate", "b"));
        assert_eq!(
            bench.check(out, b, 0).expect_err("loop").to_string(),
            "A forbidden cycle with no delay: Gate.out → Gate.b → Gate.out"
        );
    }

    #[test]
    fn terminals_of_one_domain_state_the_sign_convention() {
        let mut bench = b42().expect("fixture");
        let (plus, lamp) = (end(&bench, "Supply", "+"), end(&bench, "Lamp", "+"));
        let proposal = bench.check(plus, lamp, 0).expect("one domain");
        assert_eq!(
            proposal.convention,
            "Electrical: Voltage (V) equal at the node; Current (A) positive into each device at its terminal, summing to zero at the node"
        );
        assert_eq!(proposal.summary, "Supply.+ — Lamp.+ · one electrical node");
        bench.accept(&proposal).expect("accepted");
        let light = end(&bench, "Light", "+");
        bench.connect(lamp, light, 0).expect("a node of three");
        let nodes = bench.nodes();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].domain, Domain::Electrical);
        assert_eq!(nodes[0].ends, vec![plus, lamp, light]);
        assert_eq!(
            bench.node_line(&nodes[0]),
            "Electrical node: Supply.+, Lamp.+, Light.+"
        );
        // The supply drives 0.75 A into the node: its through value, into the supply, is −0.75.
        let values = BTreeMap::from([
            (plus, (12.0, -0.75)),
            (lamp, (12.0, 0.5)),
            (light, (12.0, 0.25)),
        ]);
        assert!(nodes[0].holds(&values, 1e-12));
        let unbalanced = BTreeMap::from([
            (plus, (12.0, -0.75)),
            (lamp, (12.0, 0.5)),
            (light, (12.0, 0.5)),
        ]);
        assert!(!nodes[0].holds(&unbalanced, 1e-12));
        let unequal = BTreeMap::from([
            (plus, (12.0, -0.75)),
            (lamp, (11.0, 0.5)),
            (light, (12.0, 0.25)),
        ]);
        assert!(!nodes[0].holds(&unequal, 1e-12));
        // A loop of terminals is the solver's business, not a forbidden cycle.
        bench
            .connect(light, plus, 0)
            .expect("terminal loops are allowed");
        assert_eq!(
            bench.connect(plus, lamp, 0).expect_err("already joined"),
            Refused::Duplicate {
                a: "Supply.+".into(),
                b: "Lamp.+".into()
            }
        );
    }

    #[test]
    fn terminals_of_different_domains_and_signals_on_terminals_are_refused() {
        let bench = b42().expect("fixture");
        let (plus, case) = (end(&bench, "Supply", "+"), end(&bench, "Lamp", "case"));
        let refused = bench.check(plus, case, 0).expect_err("different domains");
        assert_eq!(
            refused.to_string(),
            "Different domains: Supply.+ is Electrical, Lamp.case is Thermal"
        );
        assert_eq!(refused.endpoints(), ["Supply.+", "Lamp.case"]);
        let carriage = end(&bench, "Actuator", "carriage");
        assert!(matches!(
            bench.check(carriage, plus, 0),
            Err(Refused::Domains { .. })
        ));
        // A truth value does not become an electrical source.
        let available = end(&bench, "Supply", "available");
        let refused = bench
            .check(available, end(&bench, "Lamp", "+"), 0)
            .expect_err("different kinds");
        assert_eq!(
            refused.to_string(),
            "Different kinds: Supply.available is a signal, Lamp.+ is an electrical terminal; no conversion is guessed"
        );
        let frames = end(&bench, "Camera", "frames");
        let on = end(&bench, "Lamp", "on");
        assert!(matches!(
            bench.check(frames, on, 0),
            Err(Refused::Kinds { .. })
        ));
    }

    #[test]
    fn a_signal_port_is_the_case_with_no_through_quantity() {
        let bench = b42().expect("fixture");
        let detected = end(&bench, "Sensor A", "detected");
        let rows = bench.query(&Select::End(detected));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].through, None);
        assert_eq!(
            rows[0].line(),
            "Sensor A.detected · signal out · across Signal value (truth value) · no through quantity"
        );
        let plus = bench.query(&Select::End(end(&bench, "Lamp", "+")));
        assert_eq!(plus[0].through, Some("Current (A)"));
        assert_eq!(
            plus[0].line(),
            "Lamp.+ · electrical terminal · across Voltage (V) · through Current (A)"
        );
        let target = bench.query(&Select::End(end(&bench, "Actuator", "target")));
        assert_eq!(
            target[0].line(),
            "Actuator.target · signal in · across Signal value (quantity in mm) · no through quantity · takes any unit of its dimension, scaled"
        );
        let mut rewired = wired();
        let (out, lamp) = (end(&rewired, "Gate", "out"), end(&rewired, "Lamp", "on"));
        rewired
            .disconnect(ConnectionId(3))
            .expect("the gate's connection");
        let proposal = rewired.check(out, lamp, 0).expect("again");
        assert_eq!(
            proposal.convention,
            "Signal: across Signal value (truth value), no through quantity; the value goes from Gate.out to Lamp.on"
        );
        // The query path sees what the editor sees.
        assert_eq!(bench.query(&Select::Device("Sensor B".into())).len(), 4);
        assert_eq!(bench.query(&Select::Domain(Domain::Electrical)).len(), 6);
        assert_eq!(bench.query(&Select::Domain(Domain::Thermal)).len(), 1);
        assert_eq!(bench.query(&Select::Domain(Domain::Signal)).len(), 17);
        assert_eq!(bench.query(&Select::All).len(), 27);
    }

    #[test]
    fn a_second_writer_a_stale_proposal_and_directions_are_refused() {
        let mut bench = wired();
        let (b_detected, gate_a) = (
            end(&bench, "Sensor B", "detected"),
            end(&bench, "Gate", "a"),
        );
        let refused = bench.check(b_detected, gate_a, 0).expect_err("one writer");
        assert_eq!(
            refused.to_string(),
            "Gate.a already has a writer: Sensor A.detected"
        );
        assert_eq!(refused.endpoints(), ["Gate.a", "Sensor A.detected"]);
        let gate_b = end(&bench, "Gate", "b");
        let proposal = bench.check(b_detected, gate_b, 0).expect("free input");
        join(&mut bench, ("Supply", "available"), ("Sensor B", "supply")).expect("changes it");
        assert!(matches!(
            bench.accept(&proposal),
            Err(Refused::Stale { .. })
        ));
        let (a_out, b_out) = (
            end(&bench, "Sensor A", "detected"),
            end(&bench, "Sensor B", "detected"),
        );
        assert_eq!(
            bench
                .check(a_out, b_out, 0)
                .expect_err("two outputs")
                .to_string(),
            "Wrong direction: Sensor A.detected and Sensor B.detected both write a value"
        );
        let (on, trigger) = (end(&bench, "Lamp", "on"), end(&bench, "Camera", "trigger"));
        assert!(matches!(
            bench.check(on, trigger, 0),
            Err(Refused::Direction { .. })
        ));
        assert!(matches!(bench.check(on, on, 0), Err(Refused::SameEnd(_))));
        let gone = End {
            device: DeviceId(99),
            port: 1,
        };
        assert_eq!(
            bench
                .check(gone, on, 0)
                .expect_err("no such port")
                .endpoints(),
            ["device 99.#1"]
        );
    }

    #[test]
    fn required_ports_without_connections_are_listed() {
        let bench = wired();
        assert_eq!(
            bench.diagnose(),
            ["Sensor B.supply is required and unconnected"]
        );
    }

    #[test]
    fn interfaces_that_do_not_hold_together_are_refused() {
        let unknown = Interface::new("Odd", vec![Port::input(1, "x", Data::real("furlong"))], &[]);
        assert!(matches!(unknown, Err(Refused::Interface { .. })));
        let signal_terminal =
            Interface::new("Odd", vec![Port::terminal(1, "t", Domain::Signal)], &[]);
        assert!(matches!(signal_terminal, Err(Refused::Interface { .. })));
        let twice = Interface::new(
            "Odd",
            vec![
                Port::input(1, "x", Data::Bool),
                Port::output(1, "y", Data::Bool),
            ],
            &[],
        );
        assert!(matches!(twice, Err(Refused::Interface { .. })));
        let backwards = Interface::new(
            "Odd",
            vec![
                Port::input(1, "x", Data::Bool),
                Port::output(2, "y", Data::Bool),
            ],
            &[(2, 1)],
        );
        assert!(matches!(backwards, Err(Refused::Interface { .. })));
        let mut bench = b42().expect("fixture");
        let gate = bench
            .devices()
            .find(|(_, d)| d.name == "Gate")
            .map(|(_, d)| d.interface.clone())
            .expect("the gate");
        assert!(bench.add("Gate", gate).is_err(), "names are distinct");
    }

    #[test]
    fn factors_and_delays_read_short() {
        assert_eq!(number(1.0 / 0.001), "1000");
        assert_eq!(article("electrical terminal"), "an electrical terminal");
        assert_eq!(number(0.001), "0.001");
        assert_eq!(number(2.5), "2.5");
        assert_eq!(duration(1_000_000), "1 ms");
        assert_eq!(duration(1_500), "1500 ns");
        assert_eq!(duration(2_000), "2 µs");
    }
}
