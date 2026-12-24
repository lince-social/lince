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

#[derive(Clone, Debug)]
pub struct Device {
    pub key: String,
    pub slot: SlotId,
    pub id: DeviceId,
    pub interface: Arc<kernel::Interface>,
    pub ports: Vec<PortId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link<T> {
    Unbound,
    Found(T),
    Lost(String),
}

impl<T> Link<T> {
    pub fn found(&self) -> Option<&T> {
        match self {
            Link::Found(value) => Some(value),
            Link::Unbound | Link::Lost(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetPin {
    pub sheet_path: String,
    pub symbol_uuid: String,
    pub pin: String,
    pub reference: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardPads {
    pub board: String,
    pub footprint_uuid: String,
    pub pads: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Endpoint {
    pub occurrence: String,
    pub port: String,
    pub slot: SlotId,
    pub port_id: PortId,
    pub end: End,
    pub kernel: kernel::Port,
    pub sheet: Link<SheetPin>,
    pub socket: Option<String>,
    pub pads: Link<BoardPads>,
}

#[derive(Clone, Debug, Default)]
pub struct Endpoints {
    pub devices: Vec<Device>,
    pub endpoints: Vec<Endpoint>,
}

impl Endpoints {
    pub fn device(&self, key: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.key == key)
    }

    pub fn get(&self, occurrence: &str, port: &str) -> Option<&Endpoint> {
        self.endpoints
            .iter()
            .find(|e| e.occurrence == occurrence && e.port == port)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Editors<'a> {
    pub electronics: Option<&'a BTreeMap<String, Vec<u8>>>,
    pub contacts: Option<&'a Contacts>,
}

pub fn domain(kind: TerminalKind) -> Domain {
    match kind {
        TerminalKind::Electrical => Domain::Electrical,
        TerminalKind::Thermal => Domain::Thermal,
        TerminalKind::Rotation => Domain::Rotation,
        TerminalKind::Translation => Domain::Translation,
        TerminalKind::Hydraulic => Domain::Hydraulic,
    }
}

pub fn kernel_port(number: u16, port: &doc::Port) -> kernel::Port {
    match &port.kind {
        PortKind::Signal(way) => {
            let data = if matches!(port.signal.as_ref(), "integer" | "count" | "logic4" | "cycles") {
                Data::Int
            } else if lince_kernel::units::unit(&port.signal).is_some() {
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

pub fn resolve(doc: &Document, bindings: &Bindings, editors: Editors) -> Result<Endpoints, Error> {
    let devices = devices(doc)?;
    let sheet = editors.electronics.filter(|files| files.keys().any(|n| n.ends_with(".kicad_sch")))
        .map(ProjectSheet::read).transpose()
        .map_err(|why| Error::Refused(format!("the KiCad sheet cannot be read: {why}")))?;
    let parts = sheet.as_ref().map(ProjectSheet::parts).transpose().map_err(Error::Refused)?;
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
        let mut at = binding.clone();
        if let Some(root) = sheet.as_ref().and_then(|s| s.at("/")) {
            at.flatten_path(root.uuid());
        }
        let sheet = sheet_link(&at, parts.as_deref());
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
    let found = parts.iter().find(|part| {
        part.pins.get(pin).is_some_and(|id| id.path == *sheet_path && id.symbol == *symbol_uuid)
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

fn has_rows(bytes: &[u8]) -> bool {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .nth(1)
        .is_some()
}
