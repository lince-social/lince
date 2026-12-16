//! Ideal electrical contact topology for the bounded stage-115 bench.
//! Prototype edits reference a pinned schematic document and never rewrite its intended nets.
mod fixture;
pub use fixture::{PITCH, demo_document, wiring_bench};

use crate::{Document, Id, Net, Pin, Point, Result, Side, geometry::Sets, pad_at, valid_point};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Breadboard,
    Socket,
    SocketPost,
    Perfboard,
}
#[derive(Debug, Clone)]
pub struct Hole {
    pub group: String,
    pub at: Point,
    pub surface: Surface,
}
pub struct Layout {
    holes: BTreeMap<String, Hole>,
}
impl Layout {
    pub fn holes(&self) -> &BTreeMap<String, Hole> {
        &self.holes
    }
    fn hole(&self, name: &str) -> Result<&Hole> {
        self.holes
            .get(name)
            .ok_or_else(|| format!("unknown contact {name}"))
    }
    /// A numeric pointer snap only proposes an endpoint. Equidistant holes need an explicit choice.
    pub fn snap(&self, point: Point, radius_nm: i64) -> Result<&str> {
        if !valid_point(point) || !(0..=crate::MAX_COORD).contains(&radius_nm) {
            return Err("invalid snap coordinates".into());
        }
        let limit = i128::from(radius_nm).pow(2);
        let mut best = None;
        let mut tied = false;
        for (name, hole) in &self.holes {
            let d = (0..2)
                .map(|i| i128::from(hole.at[i] - point[i]).pow(2))
                .sum::<i128>();
            if d > limit {
                continue;
            }
            match best {
                Some((old, _)) if d > old => (),
                Some((old, _)) if d == old => tied = true,
                _ => {
                    best = Some((d, name.as_str()));
                    tied = false;
                }
            }
        }
        if tied {
            return Err("ambiguous snap; select a named hole".into());
        }
        best.map(|(_, name)| name)
            .ok_or_else(|| "no contact in snap radius".into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    pub anchor_terminal: Id,
    pub anchor_hole: String,
    pub quarter_turns: u8,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Jumper {
    pub ends: [String; 2],
    /// Interior control points in board nanometres; ends always follow their explicit holes.
    pub bends: Vec<Point>,
    pub rgb: [u8; 3],
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum Tip {
    Start,
    End,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Command {
    Seat {
        instance: Id,
        pose: Seat,
    },
    Unseat {
        instance: Id,
    },
    Attach {
        id: Id,
        wire: Jumper,
    },
    Detach {
        id: Id,
    },
    Reconnect {
        id: Id,
        tip: Tip,
        hole: String,
    },
    Reshape {
        id: Id,
        bends: Vec<Point>,
        rgb: [u8; 3],
    },
    Solder {
        ends: [String; 2],
        connected: bool,
    },
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Assembly {
    seats: BTreeMap<Id, Seat>,
    jumpers: BTreeMap<Id, Jumper>,
    bridges: BTreeSet<[String; 2]>,
}
impl Assembly {
    fn apply(&mut self, c: &Command) -> Result<()> {
        match c {
            Command::Seat { instance, pose } => {
                self.seats.insert(*instance, pose.clone());
            }
            Command::Unseat { instance } => {
                self.seats.remove(instance).ok_or("part is not seated")?;
            }
            Command::Attach { id, wire } => {
                if self.jumpers.contains_key(id) {
                    return Err("jumper identity already in use".into());
                }
                self.jumpers.insert(*id, wire.clone());
            }
            Command::Detach { id } => {
                self.jumpers.remove(id).ok_or("unknown jumper")?;
            }
            Command::Reconnect { id, tip, hole } => {
                self.jumpers.get_mut(id).ok_or("unknown jumper")?.ends[match tip {
                    Tip::Start => 0,
                    Tip::End => 1,
                }] = hole.clone();
            }
            Command::Reshape { id, bends, rgb } => {
                let wire = self.jumpers.get_mut(id).ok_or("unknown jumper")?;
                wire.bends.clone_from(bends);
                wire.rgb = *rgb;
            }
            Command::Solder { ends, connected } => {
                let mut ends = ends.clone();
                ends.sort();
                if *connected {
                    if !self.bridges.insert(ends) {
                        return Err("bridge already exists".into());
                    }
                } else if !self.bridges.remove(&ends) {
                    return Err("bridge does not exist".into());
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Topology {
    pub document: Id,
    pub source_revision: u64,
    pub prototype: Id,
    pub revision: u64,
    /// A realized net's ID is its least hole ordinal in this version of the fixture.
    pub nets: BTreeMap<Id, Net>,
    pub hole_net: BTreeMap<String, Id>,
    pub pin_hole: BTreeMap<Pin, String>,
}

fn extract(source: &Document, prototype: Id, revision: u64, state: &Assembly) -> Result<Topology> {
    let layout = Layout::bench();
    let mut sets = Sets::new(layout.holes.len());
    let ordinals: BTreeMap<_, _> = layout
        .holes
        .keys()
        .enumerate()
        .map(|(i, h)| (h.as_str(), i))
        .collect();
    let mut groups = BTreeMap::new();
    let at: BTreeMap<_, _> = layout.holes.iter().map(|(h, item)| (item.at, h)).collect();
    for (name, hole) in &layout.holes {
        let i = ordinals[name.as_str()];
        let first = groups.entry(&hole.group).or_insert(i);
        sets.join(*first, i);
    }
    let mut occupied = BTreeSet::new();
    let mut pin_hole = BTreeMap::new();
    for (&id, pose) in &state.seats {
        let design = source.design();
        let mut inst = design
            .instances
            .get(&id)
            .ok_or("unknown schematic occurrence")?
            .clone();
        inst.board_at = [0, 0];
        inst.quarter_turns = pose.quarter_turns;
        let part = &design.parts[&inst.part];
        let lead = part
            .terminals
            .get(&pose.anchor_terminal)
            .ok_or("unknown anchor terminal")?;
        let anchor_offset = pad_at(&inst, lead).ok_or("invalid seat orientation")?;
        let anchor = layout.hole(&pose.anchor_hole)?;
        if anchor.surface == Surface::SocketPost {
            return Err("socket breakout posts accept jumper endpoints only".into());
        }
        for (&terminal, t) in &part.terminals {
            if t.side != Side::Both {
                return Err("only through-hole leads may be inserted".into());
            }
            let offset = pad_at(&inst, t).ok_or("unsupported lead position")?;
            let xy = std::array::from_fn(|i| anchor.at[i] + offset[i] - anchor_offset[i]);
            let hole = *at
                .get(&xy)
                .ok_or_else(|| format!("terminal {terminal} has no hole at its rotated span"))?;
            if layout.hole(hole)?.surface != anchor.surface {
                return Err("one package must seat on one surface".into());
            }
            if !occupied.insert(hole.as_str()) {
                return Err(format!("occupied hole {hole}"));
            }
            pin_hole.insert(
                Pin {
                    instance: id,
                    terminal,
                },
                hole.clone(),
            );
        }
    }
    for wire in state.jumpers.values() {
        if wire.bends.len() > 128 || !wire.bends.iter().copied().all(valid_point) {
            return Err("unsupported wire shape".into());
        }
        for end in &wire.ends {
            layout.hole(end)?;
            if !occupied.insert(end.as_str()) {
                return Err(format!("occupied hole {end}"));
            }
        }
        sets.join(
            ordinals[wire.ends[0].as_str()],
            ordinals[wire.ends[1].as_str()],
        );
    }
    for ends in &state.bridges {
        let a = layout.hole(&ends[0])?;
        let b = layout.hole(&ends[1])?;
        if ends[0] >= ends[1]
            || a.surface != Surface::Perfboard
            || b.surface != Surface::Perfboard
            || (a.at[0] - b.at[0]).abs() + (a.at[1] - b.at[1]).abs() != PITCH
        {
            return Err("bridge requires adjacent perfboard lands".into());
        }
        sets.join(ordinals[ends[0].as_str()], ordinals[ends[1].as_str()]);
    }
    let mut first = BTreeMap::new();
    let mut nets = BTreeMap::new();
    let mut hole_net = BTreeMap::new();
    for (name, hole) in &layout.holes {
        let index = ordinals[name.as_str()];
        let id = *first.entry(sets.root(index)).or_insert(index as Id + 1);
        nets.entry(id).or_insert_with(|| Net {
            name: hole.group.clone(),
            pins: BTreeSet::new(),
        });
        hole_net.insert(name.clone(), id);
    }
    for (&pin, h) in &pin_hole {
        nets.get_mut(&hole_net[h]).unwrap().pins.insert(pin);
    }
    Ok(Topology {
        document: source.id,
        source_revision: source.revision(),
        prototype,
        revision,
        nets,
        hole_net,
        pin_hole,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prototype {
    schema: u16,
    id: Id,
    document: Id,
    source_revision: u64,
    revision: u64,
    state: Assembly,
}
pub struct Undo {
    accepted: Prototype,
    before: Assembly,
}
pub struct Preview {
    /// Maps every previously realized net to its successors by common physical holes.
    pub successors: BTreeMap<Id, BTreeSet<Id>>,
    pub topology: Topology,
    /// Changed physical terminal bindings, including unseated or newly inserted leads.
    pub changes: Vec<(Pin, Option<String>, Option<String>)>,
}
impl Prototype {
    pub fn new(id: Id, source: &Document) -> Self {
        Self {
            schema: 1,
            id,
            document: source.id,
            source_revision: source.revision(),
            revision: 1,
            state: Assembly::default(),
        }
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn jumpers(&self) -> &BTreeMap<Id, Jumper> {
        &self.state.jumpers
    }
    pub fn seats(&self) -> &BTreeMap<Id, Seat> {
        &self.state.seats
    }
    fn check(&self, source: &Document, expected: u64) -> Result<()> {
        if self.schema != 1 || self.revision == 0 {
            return Err("unknown prototype schema or revision".into());
        }
        if self.document != source.id || self.source_revision != source.revision() {
            return Err("pinned schematic changed".into());
        }
        if self.revision != expected {
            return Err("stale prototype revision".into());
        }
        Ok(())
    }
    pub fn topology(&self, source: &Document) -> Result<Topology> {
        self.check(source, self.revision)?;
        extract(source, self.id, self.revision, &self.state)
    }
    fn candidate(
        &self,
        source: &Document,
        expected: u64,
        cmd: &Command,
    ) -> Result<(u64, Assembly, Topology)> {
        self.check(source, expected)?;
        let revision = self.revision.checked_add(1).ok_or("revision overflow")?;
        let mut state = self.state.clone();
        state.apply(cmd)?;
        let topology = extract(source, self.id, revision, &state)?;
        Ok((revision, state, topology))
    }
    pub fn preview(&self, source: &Document, expected: u64, cmd: &Command) -> Result<Preview> {
        let (_, _, topology) = self.candidate(source, expected, cmd)?;
        let before = self.topology(source)?;
        let pins: BTreeSet<_> = before
            .pin_hole
            .keys()
            .chain(topology.pin_hole.keys())
            .copied()
            .collect();
        let changes = pins
            .into_iter()
            .filter_map(|p| {
                let a = before.pin_hole.get(&p);
                let b = topology.pin_hole.get(&p);
                (a != b).then(|| (p, a.cloned(), b.cloned()))
            })
            .collect();
        let mut successors = BTreeMap::<Id, BTreeSet<Id>>::new();
        for (hole, old_net) in before.hole_net {
            successors
                .entry(old_net)
                .or_default()
                .insert(topology.hole_net[&hole]);
        }
        Ok(Preview {
            topology,
            changes,
            successors,
        })
    }
    pub fn accept(&mut self, source: &Document, expected: u64, cmd: &Command) -> Result<Undo> {
        let (revision, state, _) = self.candidate(source, expected, cmd)?;
        let before = std::mem::replace(&mut self.state, state);
        self.revision = revision;
        Ok(Undo {
            accepted: self.clone(),
            before,
        })
    }
    pub fn undo(&mut self, source: &Document, undo: &Undo) -> Result<()> {
        self.check(source, undo.accepted.revision)?;
        if *self != undo.accepted {
            return Err("undo belongs to another prototype edit".into());
        }
        self.revision = self.revision.checked_add(1).ok_or("revision overflow")?;
        self.state = undo.before.clone();
        Ok(())
    }
    pub fn save(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|e| e.to_string())
    }
    pub fn reopen(source: &Document, bytes: &[u8]) -> Result<Self> {
        if bytes.len() > 1_048_576 {
            return Err("prototype exceeds read budget".into());
        }
        let prototype: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        prototype.topology(source)?;
        Ok(prototype)
    }
}
