//! Occurrence ports as `lince_kernel::ports` endpoints, and where each one lands in the other
//! editors (02).
//!
//! **Two names, one terminal.** A binding (`assembly/bindings.json`, [`crate::bindings`]) names a
//! terminal by its occurrence's local placement key and its port's name: `head-test.VBUS`. The
//! scene holds that key on the placement ([`lince_scene::doc::Placement::key`]) and the port on
//! the device definition placed there. [`resolve`] joins them: the placement, the scene's port id,
//! and the kernel [`End`] and [`kernel::Port`] the graph compiler ([`crate::coupled`]) and the
//! bench read. Nothing is matched by position, label or guess: a key no placement holds, a
//! placement with no typed interface and a port name the interface does not hold are each refused
//! by name.
//!
//! **The key outlives the unit.** Fitting, moving or removing a physical unit ([`crate::units`])
//! changes the placement's installation and history, never its key, so a terminal keeps its
//! identity when the hardware standing there changes. Only [`name`] changes a key, as its own
//! scene op.
//!
//! **Kernel numbering.** A device is numbered by its key's rank among the keyed devices of the
//! design, from 0, and a port by its rank in its interface, which keeps its ports by id ascending.
//! Both numbers are stable while the design's keys and the interface's revision are; the
//! persistent identity is the (key, port name) pair, not the number.
//!
//! **Kinds translate one for one.** A directed signal is a kernel signal, a terminal a terminal of
//! the same physical domain, a stream a stream of the same format; none becomes another. A
//! signal's value is a quantity when its `signal` text is a unit the kernel reads (`"V"`), and a
//! truth value otherwise, as every stage 006 signal is ("supply available", "presence"). The
//! scene declares no feedthrough, so every input is taken to reach every output at once: a
//! zero-delay loop through a device is refused by the kernel rather than missed.
//!
//! **The other editors resolve as each exists (09–11).** A binding's sheet side resolves against
//! the project's KiCad sheet by instance path, symbol UUID and pin (a path the flattened sheet
//! spells otherwise is read by the UUID's one occurrence, as the bench view reads it); its socket
//! follows from that symbol's current reference in `bench/contacts.csv`; its layout side resolves
//! against the board it names by footprint UUID and pad UUIDs. A side the binding does not name is [`Link::Unbound`];
//! a side it names that the project no longer holds is [`Link::Lost`], and is never re-pointed at
//! a look-alike: a symbol deleted and drawn again with the old label needs explicit rebinding.

use std::collections::BTreeMap;
use std::sync::Arc;

use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::circuit::{ProjectSheet, SheetPart};
use lince_kernel::ports::{self as kernel, Data, DeviceId, End};
use lince_network_solver::domains::Domain;
use lince_scene::doc::{self, DefinitionKind, Direction, DocOp, Document, PortKind, TerminalKind};
use lince_scene::ids::{PortId, SlotId};
use lince_scene::model::Text;

use crate::Error;
use crate::bench::{CONTACTS_PATH, Contacts};
use crate::bindings::{Binding, Bindings};
use crate::objects::{Discipline, ObjectKey, directory};
use crate::session::Session;

/// One keyed device placement, as the kernel numbers it.
#[derive(Clone, Debug)]
pub struct Device {
    /// Its local placement key.
    pub key: String,
    /// The placement.
    pub slot: SlotId,
    /// Its kernel number: its key's rank among the keyed devices.
    pub id: DeviceId,
    /// Its interface in kernel terms, named by its key.
    pub interface: Arc<kernel::Interface>,
    /// The scene port id of each kernel port number, in number order.
    pub ports: Vec<PortId>,
}

/// One identity a binding names in another editor, as the project holds it now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link<T> {
    /// The binding names none.
    Unbound,
    /// The binding names one and the project holds it.
    Found(T),
    /// The binding names one the project no longer holds: why, by name. Rebinding is explicit.
    Lost(String),
}

impl<T> Link<T> {
    /// What it resolved to, when it did.
    pub fn found(&self) -> Option<&T> {
        match self {
            Link::Found(value) => Some(value),
            Link::Unbound | Link::Lost(_) => None,
        }
    }
}

/// A symbol pin a binding names, found on the sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetPin {
    /// The sheet instance path.
    pub sheet_path: String,
    /// The symbol's UUID.
    pub symbol_uuid: String,
    /// The pin number.
    pub pin: String,
    /// The reference the sheet gives that symbol now: a display label, not an identity.
    pub reference: String,
}

/// The pads a binding names, found on the board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardPads {
    /// The board file, relative to the KiCad project directory.
    pub board: String,
    /// The footprint's UUID.
    pub footprint_uuid: String,
    /// The pad numbers, in the binding's pad order.
    pub pads: Vec<String>,
}

/// One bound terminal, resolved.
#[derive(Clone, Debug)]
pub struct Endpoint {
    /// The occurrence's local placement key.
    pub occurrence: String,
    /// The port's name.
    pub port: String,
    /// The placement the key names.
    pub slot: SlotId,
    /// The scene port.
    pub port_id: PortId,
    /// The kernel endpoint.
    pub end: End,
    /// The kernel port, as the device's interface holds it.
    pub kernel: kernel::Port,
    /// Its symbol pin (09–10).
    pub sheet: Link<SheetPin>,
    /// The bench socket its lead occupies, when the sheet pin is found and the contact table
    /// places that lead.
    pub socket: Option<String>,
    /// Its board pads (11).
    pub pads: Link<BoardPads>,
}

/// Every keyed device and every bound terminal of one design.
#[derive(Clone, Debug, Default)]
pub struct Endpoints {
    /// The keyed devices, by key ascending, which is kernel number order.
    pub devices: Vec<Device>,
    /// The bound terminals, in (occurrence, port) order.
    pub endpoints: Vec<Endpoint>,
}

impl Endpoints {
    /// The device keyed `key`.
    pub fn device(&self, key: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.key == key)
    }

    /// The terminal bound as `occurrence.port`.
    pub fn get(&self, occurrence: &str, port: &str) -> Option<&Endpoint> {
        self.endpoints
            .iter()
            .find(|e| e.occurrence == occurrence && e.port == port)
    }
}

/// What the other editors hold, each when the project has it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Editors<'a> {
    /// The KiCad project's files, by path inside `electronics/`.
    pub electronics: Option<&'a BTreeMap<String, Vec<u8>>>,
    /// `bench/contacts.csv`, read.
    pub contacts: Option<&'a Contacts>,
}

/// The kernel domain of a scene terminal.
pub fn domain(kind: TerminalKind) -> Domain {
    match kind {
        TerminalKind::Electrical => Domain::Electrical,
        TerminalKind::Thermal => Domain::Thermal,
        TerminalKind::Rotation => Domain::Rotation,
        TerminalKind::Translation => Domain::Translation,
        TerminalKind::Hydraulic => Domain::Hydraulic,
    }
}

/// The kernel port numbered `number` for the scene port `port`.
pub fn kernel_port(number: u16, port: &doc::Port) -> kernel::Port {
    match &port.kind {
        PortKind::Signal(way) => {
            let data = if lince_kernel::units::unit(&port.signal).is_some() {
                Data::real(&port.signal)
            } else {
                Data::Bool
            };
            match way {
                Direction::Input => kernel::Port::input(number, &port.name, data),
                Direction::Output => kernel::Port::output(number, &port.name, data),
            }
        }
        PortKind::Terminal(kind) => kernel::Port::terminal(number, &port.name, domain(*kind)),
        PortKind::Stream { direction, format } => match direction {
            Direction::Input => kernel::Port::stream_in(number, &port.name, format),
            Direction::Output => kernel::Port::stream_out(number, &port.name, format),
        },
    }
}

/// The device keyed `key` at `slot`, numbered `id`, over the scene interface `interface`.
/// Refused, naming the device, when the kernel refuses the interface: two ports of one name, which
/// a binding could not tell apart, among them.
pub fn device(
    key: &str,
    slot: SlotId,
    id: DeviceId,
    interface: &doc::Interface,
) -> Result<Device, Error> {
    let mut ports = Vec::with_capacity(interface.ports.len());
    let mut typed = Vec::with_capacity(interface.ports.len());
    for (number, port) in interface.ports.iter().enumerate() {
        let number = u16::try_from(number)
            .map_err(|_| Error::Refused(format!("device {key}: too many ports")))?;
        ports.push(port.id);
        typed.push(kernel_port(number, port));
    }
    let outputs: Vec<u16> = typed
        .iter()
        .filter(|p| p.direction == kernel::Direction::Out)
        .map(|p| p.id)
        .collect();
    let feedthrough: Vec<(u16, u16)> = typed
        .iter()
        .filter(|p| p.direction == kernel::Direction::In)
        .flat_map(|i| outputs.iter().map(move |o| (i.id, *o)))
        .collect();
    let interface = kernel::Interface::new(key, typed, &feedthrough)
        .map_err(|why| Error::Refused(format!("device {key}: {why}")))?;
    Ok(Device {
        key: key.to_owned(),
        slot,
        id,
        interface: Arc::new(interface),
        ports,
    })
}

/// Every keyed device of `doc`, numbered by key ascending.
pub fn devices(doc: &Document) -> Result<Vec<Device>, Error> {
    let keyed: BTreeMap<&str, (SlotId, &doc::Interface)> = doc
        .placements
        .iter()
        .filter_map(|(slot, p)| {
            let key = p.key.as_deref()?;
            match &doc.definitions.get(&p.definition)?.kind {
                DefinitionKind::Device { interface } => Some((key, (*slot, interface))),
                _ => None,
            }
        })
        .collect();
    keyed
        .into_iter()
        .enumerate()
        .map(|(rank, (key, (slot, interface)))| {
            let id = u32::try_from(rank)
                .map_err(|_| Error::Refused("too many keyed devices".to_owned()))?;
            device(key, slot, DeviceId(id), interface)
        })
        .collect()
}

/// Every binding of `bindings` as a kernel endpoint of `doc`, with its sheet pin, socket and pads
/// as `editors` hold them. Refused, naming the binding, when its key names no placement, its
/// placement has no typed interface, or its port is not on that interface.
pub fn resolve(doc: &Document, bindings: &Bindings, editors: Editors) -> Result<Endpoints, Error> {
    let devices = devices(doc)?;
    let parts = match editors.electronics {
        Some(files) if files.keys().any(|name| name.ends_with(".kicad_sch")) => Some(
            ProjectSheet::read(files)
                .and_then(|sheet| sheet.parts())
                .map_err(|why| Error::Refused(format!("the KiCad sheet cannot be read: {why}")))?,
        ),
        _ => None,
    };
    let mut endpoints = Vec::new();
    for binding in bindings.records() {
        let name = format!("{}.{}", binding.occurrence, binding.port);
        let Some(slot) = doc::keyed(doc, &binding.occurrence) else {
            return Err(Error::Refused(format!(
                "binding {name}: no placement has the key {:?}",
                binding.occurrence
            )));
        };
        let Some(device) = devices.iter().find(|d| d.key == binding.occurrence) else {
            return Err(Error::Refused(format!(
                "binding {name}: placement {:?} is not a device with a typed interface",
                binding.occurrence
            )));
        };
        let Some(kernel) = device.interface.find(&binding.port).cloned() else {
            return Err(Error::Refused(format!(
                "binding {name}: device {:?} has no port named {:?}",
                binding.occurrence, binding.port
            )));
        };
        let sheet = sheet_link(binding, parts.as_deref());
        let socket = match (sheet.found(), editors.contacts) {
            (Some(pin), Some(contacts)) => socket_of(contacts, pin).map(str::to_owned),
            _ => None,
        };
        endpoints.push(Endpoint {
            occurrence: binding.occurrence.clone(),
            port: binding.port.clone(),
            slot,
            port_id: device.ports[usize::from(kernel.id)],
            end: End {
                device: device.id,
                port: kernel.id,
            },
            kernel,
            sheet,
            socket,
            pads: pads_link(binding, editors.electronics)?,
        });
    }
    Ok(Endpoints { devices, endpoints })
}

/// The sheet side of `binding`, against the sheet's parts when the project has a sheet.
fn sheet_link(binding: &Binding, parts: Option<&[SheetPart]>) -> Link<SheetPin> {
    let (Some(sheet_path), Some(symbol_uuid), Some(pin)) =
        (&binding.sheet_path, &binding.symbol_uuid, &binding.pin)
    else {
        return Link::Unbound;
    };
    let Some(parts) = parts else {
        return Link::Lost(format!(
            "symbol {symbol_uuid} pin {pin}: the project has no sheet"
        ));
    };
    // The exact instance first; else the symbol's one occurrence, since a binding may spell the
    // root instance by the root sheet's UUID where the flattened sheet says `/`. A symbol placed
    // in several instances is never picked from them by guess.
    let exact = parts.iter().find(|part| {
        part.pins
            .get(pin)
            .is_some_and(|id| id.path == *sheet_path && id.symbol == *symbol_uuid)
    });
    let found = exact.or_else(|| {
        let mut by_uuid = parts.iter().filter(|part| {
            part.pins
                .get(pin)
                .is_some_and(|id| id.symbol == *symbol_uuid)
        });
        match (by_uuid.next(), by_uuid.next()) {
            (Some(one), None) => Some(one),
            _ => None,
        }
    });
    match found {
        Some(part) => Link::Found(SheetPin {
            sheet_path: sheet_path.clone(),
            symbol_uuid: symbol_uuid.clone(),
            pin: pin.clone(),
            reference: part.reference.clone(),
        }),
        None => Link::Lost(format!(
            "symbol {symbol_uuid} pin {pin} is not on sheet instance {sheet_path}; a symbol drawn \
             again is a new one and is bound explicitly"
        )),
    }
}

/// The socket the lead of `pin` occupies: a row resolved to that very symbol pin, else an
/// unresolved row with its current reference and pin number. A row resolved to another object is
/// never taken for it, whatever its label.
fn socket_of<'a>(contacts: &'a Contacts, pin: &SheetPin) -> Option<&'a str> {
    let same = |key: &ObjectKey| match key {
        ObjectKey::SheetPin {
            sheet_path,
            symbol,
            pin: number,
        } => *sheet_path == pin.sheet_path && *symbol == pin.symbol_uuid && *number == pin.pin,
        _ => false,
    };
    let rows = contacts.rows();
    rows.iter()
        .find(|row| row.object.as_ref().is_some_and(|o| same(&o.key)))
        .or_else(|| {
            rows.iter().find(|row| {
                row.object.is_none() && row.part == pin.reference && row.pin == pin.pin
            })
        })
        .map(|row| row.socket.as_str())
}

/// The layout side of `binding`, against the board it names.
fn pads_link(
    binding: &Binding,
    electronics: Option<&BTreeMap<String, Vec<u8>>>,
) -> Result<Link<BoardPads>, Error> {
    let (Some(board), Some(footprint_uuid)) = (&binding.board, &binding.footprint_uuid) else {
        return Ok(Link::Unbound);
    };
    let Some(bytes) = electronics.and_then(|files| files.get(board)) else {
        return Ok(Link::Lost(format!("board {board} is not in the project")));
    };
    let parsed = BoardFile::parse(board, bytes)
        .map_err(|why| Error::Refused(format!("board {board} cannot be read: {why}")))?;
    let Some(placed) = parsed.placement(footprint_uuid) else {
        return Ok(Link::Lost(format!(
            "footprint {footprint_uuid} is not on {board}"
        )));
    };
    let mut pads = Vec::with_capacity(binding.pad_uuids.len());
    for uuid in &binding.pad_uuids {
        let pad = placed
            .footprint
            .pads
            .iter()
            .find(|pad| pad.uuid.as_deref() == Some(uuid.as_str()));
        match pad {
            Some(pad) => pads.push(pad.number.clone()),
            None => {
                return Ok(Link::Lost(format!(
                    "pad {uuid} is not on footprint {footprint_uuid} of {board}"
                )));
            }
        }
    }
    Ok(Link::Found(BoardPads {
        board: board.clone(),
        footprint_uuid: footprint_uuid.clone(),
        pads,
    }))
}

/// The scene op that gives placement `slot` the key `key`, renames it, or takes it away
/// (`None`). Refused, naming why, for a placement not in the design, an unchanged key, an empty
/// key, or one another placement holds.
pub fn name(doc: &Document, slot: SlotId, key: Option<&str>) -> Result<Vec<DocOp>, Error> {
    let here = doc
        .placements
        .get(&slot)
        .ok_or_else(|| Error::Refused(format!("placement {slot} is not in the design")))?;
    let key = key.map(str::trim);
    if here.key.as_deref() == key {
        return Err(Error::Refused(match key {
            Some(key) => format!("placement {slot} is already keyed {key:?}"),
            None => format!("placement {slot} has no key to take away"),
        }));
    }
    if let Some(key) = key {
        if key.is_empty() {
            return Err(Error::Refused(
                "a placement key is non-empty text".to_owned(),
            ));
        }
        if let Some(other) = doc::keyed(doc, key) {
            return Err(Error::Refused(format!(
                "the key {key:?} already names placement {other}"
            )));
        }
    }
    Ok(vec![DocOp::Key {
        slot,
        from: here.key.clone(),
        to: key.map(Text::from),
    }])
}

impl Session {
    /// Every keyed device and bound terminal of this working branch: the scene, every binding
    /// record, and the KiCad project and bench contact table as far as the project holds them.
    pub fn endpoints(&self) -> Result<Endpoints, Error> {
        let bindings = crate::bindings::of_project(self.sources())?;
        let prefix = directory(Discipline::Electronics);
        let electronics: BTreeMap<String, Vec<u8>> = self
            .sources()
            .iter()
            .filter_map(|(path, staged)| {
                path.strip_prefix(prefix)
                    .map(|name| (name.to_owned(), staged.bytes.clone()))
            })
            .collect();
        let contacts = match self.bytes_of(CONTACTS_PATH) {
            Some(bytes) if has_rows(bytes) => Some(Contacts::read(bytes)?),
            _ => None,
        };
        resolve(
            self.scene(),
            &bindings,
            Editors {
                electronics: (!electronics.is_empty()).then_some(&electronics),
                contacts: contacts.as_ref(),
            },
        )
    }
}

/// Whether a contact table holds a row past its header: the blank seed holds none.
fn has_rows(bytes: &[u8]) -> bool {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .nth(1)
        .is_some()
}
