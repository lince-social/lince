//! Ideal electrical contact topology for the bounded stage-115 bench, generalised to
//! project-defined layouts.
//!
//! A builder supplies the hole pattern, the pitch and the conductive groups
//! ([`Layout::from_groups`]); [`Layout::bench`] stays as the regression fixture. What touches is
//! derived from the authored groups, rails, jumpers and solder bridges alone — **an electrical
//! connection is never inferred from a rail's printed colour**, and every gap between adjacent
//! holes of different conductors is a labelled [`Break`].
//!
//! A placement can be staged before it is accepted: [`Command::Provisional`] stages a pose that
//! [`Prototype::topology`] does not see, [`Command::Seat`] accepts it and [`Command::Cancel`]
//! removes it entirely. Prototype edits reference a pinned schematic document and never rewrite
//! its intended nets.
mod fixture;
pub use fixture::{
    DIVIDER, J1_TEST, PITCH, R_LEADED, R_TEST, demo_document, divider_bench, divider_board,
    divider_layout, divider_sheet, j1_test, r_leaded, r_test, wiring_bench,
};

use crate::{Document, Id, Net, Pin, Point, Result, geometry::Sets, pad_at, valid_point};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Surface {
    Breadboard,
    Socket,
    SocketPost,
    Perfboard,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hole {
    pub group: String,
    pub at: Point,
    pub surface: Surface,
}
/// A labelled gap between two adjacent holes that are **not** one conductor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Break {
    pub between: [String; 2],
    pub label: String,
}
/// A compatible, blocked or incompatible seat for one occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    pub anchor_hole: String,
    /// The occupied hole that blocks this seat.
    pub blocked: Option<String>,
    /// Why the package cannot seat here at all.
    pub incompatible: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    holes: BTreeMap<String, Hole>,
    pitch: i64,
}
impl Layout {
    /// A project-defined board: an arbitrary hole pattern on `pitch`, each hole naming the
    /// conductive group it belongs to. Holes of one group are one conductor; nothing else is.
    pub fn from_groups(holes: BTreeMap<String, Hole>, pitch: i64) -> Result<Layout> {
        if holes.is_empty() || holes.len() > 4096 || !(1..=crate::MAX_COORD).contains(&pitch) {
            return Err("a protoboard has 1 to 4096 holes on a positive pitch".into());
        }
        let mut seen = BTreeSet::new();
        for (name, hole) in &holes {
            if name.trim().is_empty()
                || hole.group.trim().is_empty()
                || !valid_point(hole.at)
                || !seen.insert(hole.at)
            {
                return Err(format!("hole {name} has no name, group or distinct position"));
            }
        }
        Ok(Layout { holes, pitch })
    }
    pub fn holes(&self) -> &BTreeMap<String, Hole> {
        &self.holes
    }
    pub fn pitch(&self) -> i64 {
        self.pitch
    }
    /// The holes joined to `group`, in name order: what is revealed under the pointer.
    pub fn group_members(&self, group: &str) -> Vec<&str> {
        self.holes
            .iter()
            .filter(|(_, h)| h.group == group)
            .map(|(name, _)| name.as_str())
            .collect()
    }
    /// Every gap between two holes one pitch apart that belong to different conductors, each
    /// labelled with the two groups it separates. A printed colour says nothing; this does.
    pub fn breaks(&self) -> Vec<Break> {
        let mut out = Vec::new();
        let names: Vec<&String> = self.holes.keys().collect();
        for (i, a) in names.iter().enumerate() {
            for b in names.iter().skip(i.saturating_add(1)) {
                let (x, y) = (&self.holes[*a], &self.holes[*b]);
                let distance = (x.at[0] - y.at[0]).abs() + (x.at[1] - y.at[1]).abs();
                if distance == self.pitch && x.group != y.group {
                    out.push(Break {
                        between: [(*a).clone(), (*b).clone()],
                        label: format!("{} and {} are separate conductors", x.group, y.group),
                    });
                }
            }
        }
        out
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

/// One conductor of an authored cable: which cavity it leaves, which it reaches, the splice it
/// passes through and the supply whose return it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conductor {
    pub from: String,
    pub to: String,
    pub splice: Option<String>,
    pub return_of: Option<String>,
}
/// An authored cable: its mating face, its numbered cavities, its length and whether it is
/// shielded. Observations stay with the physical cable, not with the design.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cable {
    pub face: String,
    pub cavities: BTreeMap<String, Conductor>,
    pub length_nm: i64,
    pub shield: bool,
}
impl Cable {
    /// Every continuity measurement this cable asks for, in cavity order: one leg per
    /// conductor, split in two at a splice, plus the shield's own run when it is shielded.
    pub fn continuity_checklist(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for c in self.cavities.values() {
            match &c.splice {
                None => out.push((c.from.clone(), c.to.clone())),
                Some(s) => {
                    out.push((c.from.clone(), s.clone()));
                    out.push((s.clone(), c.to.clone()));
                }
            }
        }
        if self.shield {
            out.push((format!("{} shield", self.face), "shield return".into()));
        }
        out
    }
    pub fn validate(&self) -> Result<()> {
        if self.face.trim().is_empty()
            || self.cavities.is_empty()
            || self.cavities.len() > 512
            || !(1..=crate::MAX_COORD).contains(&self.length_nm)
        {
            return Err("a cable has a mating face, 1 to 512 cavities and a length".into());
        }
        for (cavity, c) in &self.cavities {
            if cavity.trim().is_empty() || c.from.trim().is_empty() || c.to.trim().is_empty() {
                return Err(format!("cavity {cavity} has an unnamed end"));
            }
            if let Some(of) = &c.return_of
                && !self.cavities.contains_key(of)
            {
                return Err(format!("cavity {cavity} returns an absent conductor {of}"));
            }
        }
        Ok(())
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
    /// A staged placement: previewed, not accepted, and absent from [`Prototype::topology`].
    Provisional {
        instance: Id,
        pose: Seat,
    },
    /// Escape: the staged placement goes entirely.
    Cancel {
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
    /// A project-defined rail: one conductor across the whole group, or two conductors split at
    /// the named hole, which becomes the first hole of the second conductor.
    Rail {
        group: String,
        split_at: Option<String>,
    },
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Assembly {
    seats: BTreeMap<Id, Seat>,
    jumpers: BTreeMap<Id, Jumper>,
    bridges: BTreeSet<[String; 2]>,
    #[serde(default)]
    provisional: BTreeMap<Id, Seat>,
    #[serde(default)]
    rails: BTreeMap<String, Option<String>>,
}
impl Assembly {
    fn apply(&mut self, c: &Command) -> Result<()> {
        match c {
            Command::Seat { instance, pose } => {
                self.provisional.remove(instance);
                self.seats.insert(*instance, pose.clone());
            }
            Command::Unseat { instance } => {
                self.seats.remove(instance).ok_or("part is not seated")?;
            }
            Command::Provisional { instance, pose } => {
                if self.seats.contains_key(instance) {
                    return Err("the part is already seated".into());
                }
                self.provisional.insert(*instance, pose.clone());
            }
            Command::Cancel { instance } => {
                self.provisional
                    .remove(instance)
                    .ok_or("no staged placement to cancel")?;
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
            Command::Rail { group, split_at } => {
                self.rails.insert(group.clone(), split_at.clone());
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

/// Where every lead of a seated or staged package lands, by hole name.
fn seated_holes(
    source: &Document,
    layout: &Layout,
    id: Id,
    pose: &Seat,
    at: &BTreeMap<Point, &String>,
) -> Result<Vec<(Pin, String)>> {
    // A seat states a quarter turn, so there are exactly four. A fifth would seat the package
    // exactly where the first does — `quarter_turns * 90_000` is reduced modulo a full turn
    // downstream — and the board would then have two spellings for one pose, which a saved
    // prototype must not: reopening it has to give back the pose it was written from.
    if pose.quarter_turns > 3 {
        return Err(format!(
            "a seat turns by 0, 1, 2 or 3 quarters, not {}",
            pose.quarter_turns
        ));
    }
    let design = source.design();
    let mut inst = design
        .instances
        .get(&id)
        .ok_or("unknown schematic occurrence")?
        .clone();
    inst.board_at = [0, 0];
    inst.quarter_turns = pose.quarter_turns;
    inst.rotation_mdeg = i32::from(pose.quarter_turns) * 90_000;
    inst.mirrored = false;
    let part = design
        .parts
        .get(&inst.part)
        .ok_or("missing pinned part")?;
    let lead = part
        .terminals
        .get(&pose.anchor_terminal)
        .ok_or("unknown anchor terminal")?;
    let anchor_offset = pad_at(&inst, lead).ok_or("invalid seat orientation")?;
    let anchor = layout.hole(&pose.anchor_hole)?;
    if anchor.surface == Surface::SocketPost {
        return Err("socket breakout posts accept jumper endpoints only".into());
    }
    let mut out = Vec::new();
    for (&terminal, t) in &part.terminals {
        if !t.hole().through() {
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
        out.push((
            Pin {
                instance: id,
                terminal,
            },
            hole.clone(),
        ));
    }
    Ok(out)
}

fn extract(
    source: &Document,
    layout: &Layout,
    prototype: Id,
    revision: u64,
    state: &Assembly,
) -> Result<Topology> {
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
        // A project-defined rail split makes two conductors of one printed group: the named
        // hole starts the second one.
        let part = match state.rails.get(&hole.group) {
            Some(Some(split)) if name.as_str() >= split.as_str() => 1,
            _ => 0,
        };
        let first = groups.entry((&hole.group, part)).or_insert(i);
        sets.join(*first, i);
    }
    // A split must name an actual hole of this conductor, with at least
    // one hole before it. Apply the same checks to previews and saved state.
    for (group, split) in &state.rails {
        if !groups.contains_key(&(group, 0)) {
            return Err("unknown rail or empty first conductor".into());
        }
        if let Some(name) = split
            && !layout.holes.get(name).is_some_and(|hole| &hole.group == group)
        {
            return Err("rail split must name a hole in the selected group".into());
        }
    }
    let mut occupied = BTreeSet::new();
    let mut pin_hole = BTreeMap::new();
    for (&id, pose) in &state.seats {
        for (pin, hole) in seated_holes(source, layout, id, pose, &at)? {
            if !occupied.insert(hole.clone()) {
                return Err(format!("occupied hole {hole}"));
            }
            pin_hole.insert(pin, hole);
        }
    }
    for wire in state.jumpers.values() {
        if wire.bends.len() > 128 || !wire.bends.iter().copied().all(valid_point) {
            return Err("unsupported wire shape".into());
        }
        for end in &wire.ends {
            layout.hole(end)?;
            if !occupied.insert(end.clone()) {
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
            || (a.at[0] - b.at[0]).abs() + (a.at[1] - b.at[1]).abs() != layout.pitch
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
        document: source.id(),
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
    #[serde(default = "Layout::bench")]
    layout: Layout,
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
        Self::on(id, source, Layout::bench())
    }
    /// A prototype on a project-defined layout.
    pub fn on(id: Id, source: &Document, layout: Layout) -> Self {
        Self {
            schema: 1,
            id,
            document: source.id(),
            source_revision: source.revision(),
            revision: 1,
            state: Assembly::default(),
            layout,
        }
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn layout(&self) -> &Layout {
        &self.layout
    }
    pub fn jumpers(&self) -> &BTreeMap<Id, Jumper> {
        &self.state.jumpers
    }
    pub fn seats(&self) -> &BTreeMap<Id, Seat> {
        &self.state.seats
    }
    /// The staged placements. They are previewed and inspected, and stay out of
    /// [`Prototype::topology`] until an explicit [`Command::Seat`] accepts one.
    pub fn provisional(&self) -> &BTreeMap<Id, Seat> {
        &self.state.provisional
    }
    /// The project-defined rails and where each is split.
    pub fn rails(&self) -> &BTreeMap<String, Option<String>> {
        &self.state.rails
    }
    fn check(&self, source: &Document, expected: u64) -> Result<()> {
        if self.schema != 1 || self.revision == 0 {
            return Err("unknown prototype schema or revision".into());
        }
        if self.document != source.id() || self.source_revision != source.revision() {
            return Err("pinned schematic changed".into());
        }
        if self.revision != expected {
            return Err("stale prototype revision".into());
        }
        Ok(())
    }
    pub fn topology(&self, source: &Document) -> Result<Topology> {
        self.check(source, self.revision)?;
        extract(source, &self.layout, self.id, self.revision, &self.state)
    }
    /// Every seat this occurrence could take, with the hole that blocks it or the reason it is
    /// incompatible. A blocked or incompatible seat is shown before anything is committed.
    pub fn seats_for(&self, source: &Document, instance: Id) -> Vec<Suggestion> {
        let design = source.design();
        let Some(inst) = design.instances.get(&instance) else {
            return Vec::new();
        };
        let Some(part) = design.parts.get(&inst.part) else {
            return Vec::new();
        };
        let Some(&anchor_terminal) = part.terminals.keys().next() else {
            return Vec::new();
        };
        let at: BTreeMap<_, _> = self
            .layout
            .holes
            .iter()
            .map(|(h, item)| (item.at, h))
            .collect();
        let mut taken = BTreeSet::new();
        for (&id, pose) in &self.state.seats {
            if id == instance {
                continue;
            }
            if let Ok(holes) = seated_holes(source, &self.layout, id, pose, &at) {
                taken.extend(holes.into_iter().map(|(_, h)| h));
            }
        }
        for wire in self.state.jumpers.values() {
            taken.extend(wire.ends.iter().cloned());
        }
        let mut out = Vec::new();
        for anchor_hole in self.layout.holes.keys() {
            let pose = Seat {
                anchor_terminal,
                anchor_hole: anchor_hole.clone(),
                quarter_turns: 0,
            };
            let suggestion = match seated_holes(source, &self.layout, instance, &pose, &at) {
                Err(reason) => Suggestion {
                    anchor_hole: anchor_hole.clone(),
                    blocked: None,
                    incompatible: Some(reason),
                },
                Ok(holes) => Suggestion {
                    anchor_hole: anchor_hole.clone(),
                    blocked: holes
                        .iter()
                        .find(|(_, h)| taken.contains(h))
                        .map(|(_, h)| h.clone()),
                    incompatible: None,
                },
            };
            out.push(suggestion);
        }
        out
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
        let topology = extract(source, &self.layout, self.id, revision, &state)?;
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
