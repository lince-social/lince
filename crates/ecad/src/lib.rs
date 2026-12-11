//! Revisioned electronic source data. Coordinates use integer nanometres in local frames.
pub mod catalogue;
pub mod equivalent;
pub mod fabrication;
pub mod fabrication_review;
pub mod functional;
mod geometry;
pub mod library;
pub mod powered;
pub mod prototype;
pub mod routing;
pub mod rules;
pub mod wiring;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Id = u64;
pub type Point = [i64; 2];
pub type Result<T> = std::result::Result<T, String>;
pub const MAX_COORD: i64 = 1_000_000_000;
pub(crate) fn valid_point(p: Point) -> bool {
    p.iter().all(|x| (-MAX_COORD..=MAX_COORD).contains(x))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Passive,
    Input,
    Output,
    PowerSource,
    Supply,
    ReferenceSource,
    Reference,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Top,
    Bottom,
    Both,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Terminal {
    pub label: String,
    pub symbol_at: Point,
    pub pin: String,
    pub pad: String,
    pub model_pin: Option<String>,
    pub role: Role,
    pub required: bool,
    pub offset: Point,
    pub diameter: i64,
    pub drill: i64,
    pub side: Side,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Part {
    pub library: String,
    pub version: String,
    pub symbol: String,
    pub footprint: String,
    pub license: String,
    pub terminals: BTreeMap<Id, Terminal>,
}
impl Part {
    pub fn validate(&self) -> Result<()> {
        if [
            &self.library,
            &self.version,
            &self.symbol,
            &self.footprint,
            &self.license,
        ]
        .iter()
        .any(|v| v.trim().is_empty())
            || self.terminals.is_empty()
            || self.terminals.len() > 512
        {
            return Err("invalid part provenance or terminal count".into());
        }
        let mut pins = BTreeSet::new();
        let mut pads = BTreeSet::new();
        let mut model = BTreeSet::new();
        for t in self.terminals.values() {
            if t.pin.is_empty()
                || t.pad.is_empty()
                || !pins.insert(&t.pin)
                || !pads.insert(&t.pad)
                || t.model_pin
                    .as_ref()
                    .is_some_and(|p| p.is_empty() || !model.insert(p))
                || !valid_point(t.symbol_at)
                || !valid_point(t.offset)
                || !(1..=MAX_COORD).contains(&t.diameter)
                || !(0..=MAX_COORD).contains(&t.drill)
                || (t.side == Side::Both) != (t.drill > 0)
            {
                return Err("invalid pin, pad or model mapping".into());
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Pin {
    pub instance: Id,
    pub terminal: Id,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Instance {
    pub part: Id,
    pub module: Id,
    pub label: String,
    pub schematic_at: Point,
    pub board_at: Point,
    pub quarter_turns: u8,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Module {
    pub parent: Option<Id>,
    pub ports: BTreeMap<String, Pin>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Net {
    pub name: String,
    pub pins: BTreeSet<Pin>,
}
/// A displayed wire on an explicitly identified net. Crossing paths do not join nets.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Wire {
    pub net: Id,
    pub path: Vec<Point>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Shape {
    Track { end: Point, width: i64, side: Side },
    Via { diameter: i64, drill: i64 },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Copper {
    pub net: Id,
    pub at: Point,
    pub shape: Shape,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Board {
    pub min: Point,
    pub max: Point,
    pub copper: BTreeMap<Id, Copper>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Design {
    pub parts: BTreeMap<Id, Part>,
    pub instances: BTreeMap<Id, Instance>,
    pub modules: BTreeMap<Id, Module>,
    pub nets: BTreeMap<Id, Net>,
    pub wires: BTreeMap<Id, Wire>,
    pub board: Board,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection<'a> {
    pub pin: Pin,
    pub schematic_at: Point,
    pub symbol_pin: &'a str,
    pub footprint_pad: &'a str,
    pub model_pin: Option<&'a str>,
    pub net: Option<Id>,
    pub board_at: Point,
}
impl Design {
    pub fn select(&self, pin: Pin) -> Option<Selection<'_>> {
        let inst = self.instances.get(&pin.instance)?;
        let terminal = self.parts.get(&inst.part)?.terminals.get(&pin.terminal)?;
        Some(Selection {
            pin,
            schematic_at: symbol_at(inst, terminal)?,
            symbol_pin: &terminal.pin,
            footprint_pad: &terminal.pad,
            model_pin: terminal.model_pin.as_deref(),
            net: self
                .nets
                .iter()
                .find_map(|(id, n)| n.pins.contains(&pin).then_some(*id)),
            board_at: pad_at(inst, terminal)?,
        })
    }
    pub fn connect(&mut self, pin: Pin, net: Id) -> Result<()> {
        if self.select(pin).is_none() || !self.nets.contains_key(&net) {
            return Err("unknown pin or net".into());
        }
        self.disconnect(pin);
        self.nets.get_mut(&net).unwrap().pins.insert(pin);
        Ok(())
    }
    pub fn disconnect(&mut self, pin: Pin) {
        for n in self.nets.values_mut() {
            n.pins.remove(&pin);
        }
    }
    pub fn validate(&self) -> Result<()> {
        let b = &self.board;
        if self.parts.len() > 4096
            || self.instances.len() > 4096
            || self.modules.len() > 256
            || self.nets.len() > 8192
            || self.wires.len() > 16384
            || b.copper.len() > 16384
        {
            return Err("design exceeds bounded subset".into());
        }
        if !valid_point(b.min)
            || !valid_point(b.max)
            || b.min.iter().zip(b.max).any(|(l, h)| *l >= h)
        {
            return Err("invalid rectangular board extent".into());
        }
        for p in self.parts.values() {
            p.validate()?;
        }
        for (id, m) in &self.modules {
            let mut parent = m.parent;
            let mut visited = BTreeSet::from([*id]);
            while let Some(p) = parent {
                if !visited.insert(p) {
                    return Err("module cycle".into());
                }
                parent = self.modules.get(&p).ok_or("unknown parent module")?.parent;
            }
            for (name, pin) in &m.ports {
                if name.is_empty()
                    || self
                        .instances
                        .get(&pin.instance)
                        .is_none_or(|i| i.module != *id)
                    || self.select(*pin).is_none()
                {
                    return Err("invalid exposed module port".into());
                }
            }
        }
        let mut count = 0;
        for i in self.instances.values() {
            let p = self.parts.get(&i.part).ok_or("missing pinned part")?;
            count += p.terminals.len();
            if count > 16384
                || !self.modules.contains_key(&i.module)
                || i.quarter_turns > 3
                || !valid_point(i.board_at)
                || !valid_point(i.schematic_at)
                || p.terminals
                    .values()
                    .any(|t| pad_at(i, t).is_none() || symbol_at(i, t).is_none())
            {
                return Err("invalid instance placement or pin budget".into());
            }
        }
        let mut seen = BTreeSet::new();
        for n in self.nets.values() {
            if n.name.trim().is_empty() {
                return Err("empty net label".into());
            }
            for pin in &n.pins {
                if !seen.insert(pin)
                    || self
                        .instances
                        .get(&pin.instance)
                        .and_then(|i| self.parts.get(&i.part))
                        .is_none_or(|p| !p.terminals.contains_key(&pin.terminal))
                {
                    return Err("unresolved or multiply connected pin".into());
                }
            }
        }
        for w in self.wires.values() {
            if !self.nets.contains_key(&w.net)
                || !(2..=1024).contains(&w.path.len())
                || !w.path.iter().copied().all(valid_point)
            {
                return Err("invalid wire path".into());
            }
        }
        for c in b.copper.values() {
            let valid = match &c.shape {
                Shape::Track { end, width, side } => {
                    valid_point(*end) && (1..=MAX_COORD).contains(width) && side != &Side::Both
                }
                Shape::Via { diameter, drill } => {
                    (1..=MAX_COORD).contains(diameter) && (1..=MAX_COORD).contains(drill)
                }
            };
            if !valid || !valid_point(c.at) || !self.nets.contains_key(&c.net) {
                return Err("invalid copper or net mapping".into());
            }
        }
        Ok(())
    }
}
pub(crate) fn symbol_at(i: &Instance, t: &Terminal) -> Option<Point> {
    let p = [
        i.schematic_at[0].checked_add(t.symbol_at[0])?,
        i.schematic_at[1].checked_add(t.symbol_at[1])?,
    ];
    valid_point(p).then_some(p)
}
pub(crate) fn pad_at(i: &Instance, t: &Terminal) -> Option<Point> {
    let [x, y] = t.offset;
    if !valid_point(t.offset) {
        return None;
    }
    let [x, y] = match i.quarter_turns {
        0 => [x, y],
        1 => [-y, x],
        2 => [-x, -y],
        3 => [y, -x],
        _ => return None,
    };
    let p = [i.board_at[0].checked_add(x)?, i.board_at[1].checked_add(y)?];
    valid_point(p).then_some(p)
}
/// A revision is accepted only after all source identities validate.
#[derive(Clone, Debug, Serialize)]
pub struct Document {
    id: Id,
    schema: u16,
    revision: u64,
    design: Design,
}
impl Document {
    pub fn new(id: Id, design: Design) -> Result<Self> {
        design.validate()?;
        Ok(Self {
            id,
            schema: 1,
            revision: 1,
            design,
        })
    }
    pub fn design(&self) -> &Design {
        &self.design
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn edit(
        &mut self,
        expected: u64,
        apply: impl FnOnce(&mut Design) -> Result<()>,
    ) -> Result<Design> {
        if expected != self.revision {
            return Err("stale revision".into());
        }
        let mut next = self.design.clone();
        apply(&mut next)?;
        next.validate()?;
        self.revision = self.revision.checked_add(1).ok_or("revision overflow")?;
        Ok(std::mem::replace(&mut self.design, next))
    }
    pub fn save(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err("design exceeds save budget".into());
        }
        Ok(bytes)
    }
    pub fn reopen(data: &[u8]) -> Result<Self> {
        if data.len() > 16 * 1024 * 1024 {
            return Err("design exceeds decode limit".into());
        }
        #[derive(Deserialize)]
        struct Saved {
            id: Id,
            schema: u16,
            revision: u64,
            design: Design,
        }
        let Saved {
            id,
            schema,
            revision,
            design,
        } = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        let doc = Self {
            id,
            schema,
            revision,
            design,
        };
        if doc.schema != 1 || doc.revision == 0 {
            return Err("unsupported document revision".into());
        }
        doc.design.validate()?;
        Ok(doc)
    }
}
