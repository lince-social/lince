//! Board routing from the schematic (stage 067, Workspace 11a.T04, D11a.1, D11a.2, D11a.4).
//!
//! - **Footprints and placement**: an instance takes another part revision only when every one
//!   of its terminals keeps its id and symbol pin, so net membership stands ([`assign`]); a
//!   placement keeps every pad inside the board outline ([`place`], [`place_rotated`]) at an
//!   arbitrary angle on either face.
//! - **Routes keep net identity**: a route starts on a land of its net and goes on in straight
//!   tracks on one copper face and through vias between faces; every copper item it makes
//!   carries the net ([`route`]). A track changes face only at a via or a through-hole land.
//! - **Physical islands**: [`islands`] joins every piece of touching copper — pads of any
//!   [`crate::Land`], tracks, vias and copper regions — across an ordered [`Layers`] stack
//!   **before** any net attribute is consulted, so a short across differently named nets shows
//!   up as one island carrying two nets ([`crate::rules::cross_net_shorts`]).
//! - **Connectivity**: a net's own pads and copper joined where they touch on a shared layer,
//!   so removing one segment shows which terminals it disconnected ([`connectivity`]).
//! - **Cross-selection**: a terminal picked in the schematic, on the board or in its package
//!   resolves to one pin, and from it the identity chain and the copper on its island
//!   ([`pick`], [`cross_select`]).
//! - **Closed forms** for the inspector (D11a.4): trace resistance from the resistivity of copper,
//!   current capacity from IPC-2221's external-layer fit, via barrel resistance and capacity, and
//!   microstrip impedance from IPC-2141A where its fit holds ([`inspect`], [`inspect_selected`]).
//!   No solve.
//! - **Measured paths** (stage 12): a supply or return path is compiled from measured contacts
//!   and cables first and from routed copper second, each segment carrying where it is, which
//!   revision it came from and how its resistance was obtained ([`compile_paths`]). Replacing an
//!   estimate reports its removal from the voltage and the heat calculation ([`replace_estimate`]).
//! - **Path calculations** (stage 12): the closed forms of a net turned into a network, branches
//!   split at every junction, each layer's copper thickness, the material's resistivity at a
//!   temperature, and a path between two pads solved ([`extract`]).
pub mod extract;
pub(crate) mod physical;

use crate::geometry::Sets;
use crate::rules::Object;
use crate::{
    Contact, Copper, Design, Document, Id, Land, LayerSet, Pin, Point, Result, Shape, Side,
    contact_at, contact_land_outline, contact_outline, contact_side, pad_at, pad_side, symbol_at,
    valid_point,
};
use lince_network_solver::{Element, Model};
use physical::{Form, Piece};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

/// The most lands one net's connectivity takes.
pub const MAX_NET_LANDS: usize = 4096;
/// The most steps one route takes.
pub const MAX_STEPS: usize = 256;
/// The most pieces of copper one island reconstruction takes.
pub const MAX_PIECES: usize = 8192;

/// Gives instance `instance` the part `part`: refused unless every terminal of its part keeps
/// its id and symbol pin in the new one.
pub fn assign(design: &mut Design, instance: Id, part: Id) -> Result<()> {
    let inst = design.instances.get(&instance).ok_or("unknown instance")?;
    let old = design.parts.get(&inst.part).ok_or("missing pinned part")?;
    let new = design.parts.get(&part).ok_or("unknown part revision")?;
    let keeps = old
        .terminals
        .iter()
        .all(|(id, t)| new.terminals.get(id).is_some_and(|n| n.pin == t.pin));
    if !keeps {
        return Err("the footprint does not keep every terminal of the symbol".into());
    }
    if let Some(inst) = design.instances.get_mut(&instance) {
        inst.part = part;
    }
    Ok(())
}

/// Places instance `instance` at `at` turned `quarter_turns`: the quarter-turn case of
/// [`place_rotated`], kept for callers that can only express quarter turns.
pub fn place(design: &mut Design, instance: Id, at: Point, quarter_turns: u8) -> Result<()> {
    if quarter_turns > 3 {
        return Err("invalid placement".into());
    }
    place_rotated(design, instance, at, i32::from(quarter_turns) * 90_000, false)
}

/// Places instance `instance` at `at`, turned `rotation_mdeg` thousandths of a degree
/// counter-clockwise and reflected onto the other face when `mirrored`: refused unless the real
/// outline of each pad lies wholly inside the board outline.
pub fn place_rotated(
    design: &mut Design,
    instance: Id,
    at: Point,
    rotation_mdeg: i32,
    mirrored: bool,
) -> Result<()> {
    if !valid_point(at) || !(-360_000..=360_000).contains(&rotation_mdeg) {
        return Err("invalid placement".into());
    }
    let inst = design.instances.get(&instance).ok_or("unknown instance")?;
    let part = design.parts.get(&inst.part).ok_or("missing pinned part")?;
    let mut moved = inst.clone();
    moved.board_at = at;
    moved.rotation_mdeg = rotation_mdeg;
    moved.mirrored = mirrored;
    moved.migrate();
    let (min, max) = (design.board.min, design.board.max);
    for t in part.terminals.values() {
        let land = t.land();
        for c in t.contacts() {
            let centre = contact_at(&moved, c.offset).ok_or("invalid pad position")?;
            let land = if c.pad == t.pad { land.clone() } else { c.land.clone() };
            // Both bounds span the two axes of a [`Point`]; neither arm pins the length on its
            // own, and the `inside` check below indexes at run time, so the width is stated here.
            let (low, high): ([Option<i64>; 2], [Option<i64>; 2]) = match &land {
                Land::Circle { diameter } => {
                    let r = diameter / 2;
                    (
                        std::array::from_fn(|k| centre[k].checked_sub(r)),
                        std::array::from_fn(|k| centre[k].checked_add(r)),
                    )
                }
                _ => {
                    let outline = contact_outline(&moved, &c, &land);
                    if outline.is_empty() {
                        return Err("invalid pad outline".into());
                    }
                    (
                        std::array::from_fn(|k| outline.iter().map(|p| p[k]).min()),
                        std::array::from_fn(|k| outline.iter().map(|p| p[k]).max()),
                    )
                }
            };
            let inside = (0..2).all(|k| {
                low[k].is_some_and(|l| l >= min[k]) && high[k].is_some_and(|h| h <= max[k])
            });
            if !inside {
                return Err(format!(
                    "pad {} of {} would leave the board outline",
                    c.pad, moved.label
                ));
            }
        }
    }
    design.instances.insert(instance, moved);
    Ok(())
}

/// One step of a route.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Step {
    /// A straight track on `side` (top or bottom) to `to`.
    Track { to: Point, side: Side, width: i64 },
    /// A through via where the route stands.
    Via { diameter: i64, drill: i64 },
}

/// A route of `net` from `from`, a land of that net, through `steps`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Route {
    pub net: Id,
    pub from: Point,
    pub steps: Vec<Step>,
}

/// The faces a land at `at` of `net` offers a route: `Some(Both)` on a through-hole land or a
/// via, the track's or region's face where one stands there, `None` when no land of the net is.
fn start_faces(design: &Design, net: Id, at: Point) -> Option<Side> {
    let n = design.nets.get(&net)?;
    for pin in &n.pins {
        let inst = design.instances.get(&pin.instance)?;
        let t = design.parts.get(&inst.part)?.terminals.get(&pin.terminal)?;
        // Any contact of the terminal starts a route: a repeated ground or an exposed pad too.
        for c in t.resolved_contacts() {
            if contact_at(inst, c.offset) == Some(at) {
                return Some(if c.hole.through() {
                    Side::Both
                } else {
                    contact_side(inst, &c)
                });
            }
        }
    }
    let mut found = None;
    for c in design.board.copper.values().filter(|c| c.net == net) {
        match &c.shape {
            Shape::Via { .. } if c.at == at => return Some(Side::Both),
            Shape::Track { end, side, .. } if c.at == at || *end == at => {
                found = Some(side.clone());
            }
            Shape::Region { outline, side } => {
                let ring: Vec<Point> = outline
                    .iter()
                    .map(|p| [c.at[0] + p[0], c.at[1] + p[1]])
                    .collect();
                if physical::inside(&ring, at) {
                    found = Some(side.clone());
                }
            }
            _ => {}
        }
    }
    found
}

/// Adds the copper of `route` to the board, each item on the route's net, and returns the new
/// ids in order. Refused, with nothing added, when the route does not start on a land of its
/// net, a track has no length or changes face away from a via or a through-hole land, or the
/// copper would not validate.
pub fn route(design: &mut Design, route: &Route) -> Result<Vec<Id>> {
    if route.steps.is_empty() || route.steps.len() > MAX_STEPS {
        return Err("a route takes 1 to 256 steps".into());
    }
    let mut face =
        start_faces(design, route.net, route.from).ok_or("a route starts on a land of its net")?;
    let mut next = design
        .board
        .copper
        .keys()
        .next_back()
        .map_or(Some(1), |last| last.checked_add(1))
        .ok_or("copper ids exhausted")?;
    let mut at = route.from;
    let mut added = Vec::new();
    let mut copper = design.board.copper.clone();
    for step in &route.steps {
        let shape = match step {
            Step::Track { to, side, width } => {
                if *side == Side::Both {
                    return Err("a track runs on one copper face".into());
                }
                if face != Side::Both && face != *side {
                    return Err("a track changes face only through a via".into());
                }
                if *to == at {
                    return Err("a track has a length".into());
                }
                face = side.clone();
                Shape::Track {
                    end: *to,
                    width: *width,
                    side: side.clone(),
                }
            }
            Step::Via { diameter, drill } => {
                face = Side::Both;
                Shape::Via {
                    diameter: *diameter,
                    drill: *drill,
                }
            }
        };
        // A newly authored object takes a fresh identity; an edit of an existing object keeps
        // the one it already carries.
        let mut seed = Vec::new();
        seed.extend(route.net.to_be_bytes());
        seed.extend(next.to_be_bytes());
        for v in [at[0], at[1]] {
            seed.extend(v.to_be_bytes());
        }
        copper.insert(
            next,
            Copper {
                net: route.net,
                at,
                shape,
                uuid: Some(Copper::fresh_uuid(&seed)),
            },
        );
        added.push(next);
        if let Step::Track { to, .. } = step {
            at = *to;
        }
        next = next.checked_add(1).ok_or("copper ids exhausted")?;
    }
    let previous = std::mem::replace(&mut design.board.copper, copper);
    if let Err(e) = design.validate() {
        design.board.copper = previous;
        return Err(e);
    }
    Ok(added)
}

/// An ordered copper stack: the layer names from the top face down, and the explicit span of
/// copper items that do not reach the whole board, by item id. Beyond two layers a span is the
/// only way to tell an inner trace from an outer one.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Layers {
    pub names: Vec<String>,
    pub spans: BTreeMap<Id, (usize, usize)>,
}

impl Layers {
    /// The two-layer board the schema-1 export assumes.
    pub fn two_sided() -> Self {
        Self {
            names: vec!["F.Cu".into(), "B.Cu".into()],
            spans: BTreeMap::new(),
        }
    }
    /// An ordered stack from the top face down; at least two layers, at most 64.
    pub fn stack(names: Vec<String>) -> Result<Self> {
        let unique: BTreeSet<&String> = names.iter().collect();
        if !(2..=64).contains(&names.len())
            || unique.len() != names.len()
            || names.iter().any(|n| !n.ends_with(".Cu"))
        {
            return Err("a copper stack is 2 to 64 uniquely named .Cu layers".into());
        }
        Ok(Self {
            names,
            spans: BTreeMap::new(),
        })
    }
    pub fn index(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| n == name)
    }
    /// The last copper index: the bottom face.
    pub fn bottom(&self) -> usize {
        self.names.len().saturating_sub(1)
    }
    fn side_span(&self, side: &Side) -> (usize, usize) {
        match side {
            Side::Top => (0, 0),
            Side::Bottom => (self.bottom(), self.bottom()),
            Side::Both => (0, self.bottom()),
        }
    }
    /// The span a pad's layer set occupies. A wildcard set or a hole through the board reaches
    /// every copper layer; otherwise the named layers bound it.
    pub fn span_of_set(&self, set: &LayerSet, through: bool) -> (usize, usize) {
        if through || set.copper.iter().any(|n| n == "*.Cu") {
            return (0, self.bottom());
        }
        let found: Vec<usize> = set.copper.iter().filter_map(|n| self.index(n)).collect();
        match (found.iter().min(), found.iter().max()) {
            (Some(low), Some(high)) => (*low, *high),
            _ => self.side_span(&set.side()),
        }
    }
    /// The span a copper item occupies: its declared span when one is given, the face of a
    /// track or region, the whole stack for a via.
    pub fn span_of(&self, id: Id, shape: &Shape) -> (usize, usize) {
        if let Some(span) = self.spans.get(&id) {
            let high = span.1.min(self.bottom());
            return (span.0.min(high), high);
        }
        match shape {
            Shape::Track { side, .. } | Shape::Region { side, .. } => self.side_span(side),
            Shape::Via { .. } => (0, self.bottom()),
        }
    }
}

/// One physical island: every piece of copper that touches, and the nets its pieces claim.
/// More than one net on an island is a short, whatever the names are.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Island {
    pub objects: Vec<Object>,
    pub nets: BTreeSet<Id>,
}

/// The piece of copper a terminal's contact covers.
fn contact_piece(
    design: &Design,
    layers: &Layers,
    pin: Pin,
    net: Option<Id>,
) -> Option<Vec<Piece>> {
    let inst = design.instances.get(&pin.instance)?;
    let t = design.parts.get(&inst.part)?.terminals.get(&pin.terminal)?;
    let resolved = t.land();
    let mut pieces = Vec::new();
    for c in t.contacts() {
        let land = if c.pad == t.pad {
            resolved.clone()
        } else {
            c.land.clone()
        };
        let centre = contact_at(inst, c.offset)?;
        let set = if inst.mirrored {
            c.layers.flipped()
        } else {
            c.layers.clone()
        };
        let set = if set.is_unset() {
            LayerSet::for_side(&pad_side(inst, t))
        } else {
            set
        };
        let form = match &land {
            Land::Circle { diameter } => Form::Capsule {
                a: centre,
                b: centre,
                width: *diameter,
            },
            _ => Form::Polygon {
                points: contact_outline(inst, &c, &land),
            },
        };
        // A hole through the board carries copper on every layer it passes.
        let through = if c.pad == t.pad {
            t.hole().through()
        } else {
            c.hole.through()
        };
        pieces.push(Piece {
            object: Object::Pin(pin),
            net,
            span: layers.span_of_set(&set, through),
            form,
        });
    }
    Some(pieces)
}

/// The piece of copper one board item covers.
fn copper_piece(id: Id, c: &Copper, layers: &Layers) -> Piece {
    let form = match &c.shape {
        Shape::Track { end, width, .. } => Form::Capsule {
            a: c.at,
            b: *end,
            width: *width,
        },
        Shape::Via { diameter, .. } => Form::Capsule {
            a: c.at,
            b: c.at,
            width: *diameter,
        },
        Shape::Region { outline, .. } => Form::Polygon {
            points: outline
                .iter()
                .map(|p| [c.at[0] + p[0], c.at[1] + p[1]])
                .collect(),
        },
    };
    Piece {
        object: Object::Copper(id),
        net: Some(c.net),
        span: layers.span_of(id, &c.shape),
        form,
    }
}

/// Every piece of copper on the board: pads first, in pin order, then board items by id.
fn board_pieces(design: &Design, layers: &Layers) -> Result<Vec<Piece>> {
    let mut membership = BTreeMap::new();
    for (&id, net) in &design.nets {
        for &pin in &net.pins {
            membership.insert(pin, id);
        }
    }
    let mut pieces = Vec::new();
    for (&instance, inst) in &design.instances {
        let part = design.parts.get(&inst.part).ok_or("missing pinned part")?;
        for &terminal in part.terminals.keys() {
            let pin = Pin { instance, terminal };
            let net = membership.get(&pin).copied();
            pieces.extend(
                contact_piece(design, layers, pin, net).ok_or("invalid pad position")?,
            );
        }
    }
    for (&id, c) in &design.board.copper {
        pieces.push(copper_piece(id, c, layers));
    }
    if pieces.len() > MAX_PIECES {
        return Err("board exceeds the island reconstruction budget".into());
    }
    Ok(pieces)
}

/// Joins `pieces` where they touch and returns the islands in the order of their first piece.
fn group(pieces: &[Piece]) -> Vec<Island> {
    let mut sets = Sets::new(pieces.len());
    for (i, a) in pieces.iter().enumerate() {
        for (j, b) in pieces.iter().enumerate().skip(i.saturating_add(1)) {
            if a.touches(b) {
                sets.join(i, j);
            }
        }
    }
    let mut islands: Vec<Island> = Vec::new();
    let mut index: BTreeMap<usize, usize> = BTreeMap::new();
    for (i, piece) in pieces.iter().enumerate() {
        let root = sets.root(i);
        let at = *index.entry(root).or_insert_with(|| {
            islands.push(Island {
                objects: Vec::new(),
                nets: BTreeSet::new(),
            });
            islands.len().saturating_sub(1)
        });
        if let Some(island) = islands.get_mut(at) {
            if !island.objects.contains(&piece.object) {
                island.objects.push(piece.object);
            }
            island.nets.extend(piece.net);
        }
    }
    islands
}

/// The physical islands of the whole board: every touching pad, track, via and copper region
/// joined across `layers`, **before** any comparison against the intended nets. Two pieces
/// touch only when they share a layer, so a crossing on two faces is not a connection and a via
/// that spans both joins them.
pub fn islands(design: &Design, layers: &Layers) -> Vec<Island> {
    match board_pieces(design, layers) {
        Ok(pieces) => group(&pieces),
        Err(_) => Vec::new(),
    }
}

/// The physical islands of the whole board, with the reason when the board cannot be read.
pub fn try_islands(design: &Design, layers: &Layers) -> Result<Vec<Island>> {
    Ok(group(&board_pieces(design, layers)?))
}

/// A net's lands: its pads (by pin) and its copper, as round-ended segments for the series
/// path check. A copper region has no series path and is refused here.
fn net_lands(design: &Design, net: Id) -> Result<Vec<crate::geometry::Land>> {
    let n = design.nets.get(&net).ok_or("unknown net")?;
    let mut lands = Vec::new();
    for pin in &n.pins {
        let inst = design
            .instances
            .get(&pin.instance)
            .ok_or("unknown instance")?;
        let t = design
            .parts
            .get(&inst.part)
            .and_then(|p| p.terminals.get(&pin.terminal))
            .ok_or("unknown terminal")?;
        // One land per package contact: the series path may run through any of them.
        for c in t.resolved_contacts() {
            let at = contact_at(inst, c.offset).ok_or("invalid pad position")?;
            lands.push(crate::geometry::Land {
                id: Object::Pin(*pin),
                net: Some(net),
                side: if c.hole.through() {
                    Side::Both
                } else {
                    contact_side(inst, &c)
                },
                start: at,
                end: at,
                diameter: c.land.min_extent(),
                drill: c.hole.drill(),
            });
        }
    }
    for (id, c) in design.board.copper.iter().filter(|(_, c)| c.net == net) {
        let (side, end, diameter, drill) = match &c.shape {
            Shape::Track { end, width, side } => (side.clone(), *end, *width, 0),
            Shape::Via { diameter, drill } => (Side::Both, c.at, *diameter, *drill),
            Shape::Region { .. } => {
                return Err("A copper region requires network extraction".into());
            }
        };
        lands.push(crate::geometry::Land {
            id: Object::Copper(*id),
            net: Some(net),
            side,
            start: c.at,
            end,
            diameter,
            drill,
        });
    }
    if lands.len() > MAX_NET_LANDS {
        return Err("net exceeds the connectivity budget".into());
    }
    Ok(lands)
}

/// A net's connected copper: each island its pads and copper, the islands in the order of
/// their first land (pins first, then copper by id).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Connectivity {
    pub net: Id,
    pub islands: Vec<Vec<Object>>,
}

impl Connectivity {
    /// Whether every pad of the net is joined by copper.
    pub fn connected(&self) -> bool {
        self.pins_by_island().len() <= 1
    }

    /// The pins on each island that holds any.
    pub fn pins_by_island(&self) -> Vec<Vec<Pin>> {
        self.islands
            .iter()
            .map(|island| {
                island
                    .iter()
                    .filter_map(|o| match o {
                        Object::Pin(pin) => Some(*pin),
                        Object::Copper(_) => None,
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|pins| !pins.is_empty())
            .collect()
    }

    /// The connections still to route: one fewer than the islands holding pins.
    pub fn unrouted(&self) -> usize {
        self.pins_by_island().len().saturating_sub(1)
    }

    /// The island holding `object`.
    pub fn island_of(&self, object: Object) -> Option<&[Object]> {
        self.islands
            .iter()
            .find(|island| island.contains(&object))
            .map(Vec::as_slice)
    }
}

/// The islands of `net` on a two-layer board: two lands join when they touch on a shared layer.
pub fn connectivity(design: &Design, net: Id) -> Result<Connectivity> {
    connectivity_on(design, net, &Layers::two_sided())
}

/// The islands of `net` on an explicit copper stack.
pub fn connectivity_on(design: &Design, net: Id, layers: &Layers) -> Result<Connectivity> {
    let n = design.nets.get(&net).ok_or("unknown net")?;
    let mut pieces = Vec::new();
    for &pin in &n.pins {
        pieces.extend(contact_piece(design, layers, pin, Some(net)).ok_or("unknown terminal")?);
    }
    for (&id, c) in design.board.copper.iter().filter(|(_, c)| c.net == net) {
        pieces.push(copper_piece(id, c, layers));
    }
    if pieces.len() > MAX_NET_LANDS {
        return Err("net exceeds the connectivity budget".into());
    }
    Ok(Connectivity {
        net,
        islands: group(&pieces).into_iter().map(|i| i.objects).collect(),
    })
}

/// Require a single series path from pad centre to pad centre. Summing
/// the resistance of every segment would count floating copper and paths
/// bypassed through same-face intersections. A track needs one neighbour
/// at each end, a via one on each face, and a pad just one connection.
pub fn validate_series_path(design: &Design, net: Id) -> Result<()> {
    design.validate()?;
    let lands = net_lands(design, net)?;
    if lands.iter().filter(|l| matches!(l.id, Object::Pin(_))).count() != 2 || lands.len() < 3 {
        return Err("Series measurement requires two pins and a routed path".into());
    }
    let mut used = vec![0_u8; lands.len()];
    let mut sets = Sets::new(lands.len());
    for (i, a) in lands.iter().enumerate() {
        for (j, b) in lands.iter().enumerate().skip(i + 1) {
            if (a.side != Side::Both && b.side != Side::Both && a.side != b.side)
                || a.spacing(b).0 > 0.
            {
                continue;
            }
            let joint = [a.start, a.end]
                .into_iter()
                .find(|&p| p == b.start || p == b.end)
                .ok_or("A contact inside a segment requires network extraction")?;
            for (index, here, other) in [(i, a, b), (j, b, a)] {
                let port = match here.id {
                    Object::Pin(_) => 1,
                    Object::Copper(_) if here.start != here.end => {
                        if joint == here.start { 1 } else { 2 }
                    }
                    Object::Copper(_) if here.side == Side::Both => match other.side {
                        Side::Top => 1,
                        Side::Bottom => 2,
                        Side::Both => return Err("Ambiguous via contact".into()),
                    },
                    Object::Copper(_) => return Err("Zero-length series track".into()),
                };
                if used[index] & port != 0 {
                    return Err("Branched copper requires network extraction".into());
                }
                used[index] |= port;
            }
            if sets.root(i) == sets.root(j) {
                return Err("A copper loop requires network extraction".into());
            }
            sets.join(i, j);
        }
    }
    let root = sets.root(0);
    for (i, land) in lands.iter().enumerate() {
        let required = if matches!(land.id, Object::Pin(_)) { 1 } else { 3 };
        if used[i] != required || sets.root(i) != root {
            return Err("Open or floating copper in the selected path".into());
        }
    }
    Ok(())
}

/// Where a terminal is picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    /// A point of the schematic frame.
    Schematic(Point),
    /// A point of the board frame, on a copper face.
    Board { at: Point, side: Side },
    /// A pad of a package occurrence, by its instance and pad name.
    Package { instance: Id, pad: String },
}

/// The distance from `at` to the copper of one contact, negative inside it. The real land is
/// used, so a rectangular pad is picked by its corner as well as its centre.
fn land_gap(inst: &crate::Instance, c: &Contact, at: Point) -> Option<f64> {
    let centre = contact_at(inst, c.offset)?;
    if let Land::Circle { diameter } = c.land {
        return Some(gap(centre, at) - diameter as f64 / 2.);
    }
    let outline = contact_land_outline(inst, c);
    if outline.len() < 3 {
        return Some(gap(centre, at));
    }
    let edge = (0..outline.len())
        .map(|i| physical::point_segment(at, outline[i], outline[(i + 1) % outline.len()]))
        .fold(f64::INFINITY, f64::min);
    Some(if physical::inside(&outline, at) {
        -edge
    } else {
        edge
    })
}

/// The terminal picked in `view`: in the schematic the nearest symbol pin within `tolerance`, on
/// the board the pad under the point on that face, in a package the pad named.
pub fn pick(design: &Design, view: &View, tolerance: i64) -> Option<Pin> {
    let mut best: Option<(f64, Pin)> = None;
    for (&instance, inst) in &design.instances {
        let part = design.parts.get(&inst.part)?;
        for (&terminal, t) in &part.terminals {
            let pin = Pin { instance, terminal };
            let distance = match view {
                // The sheet pose, not the board pose: `symbol_at` turns the pin anchor by the
                // occurrence's own `symbol_rotation_mdeg`, so a turned symbol is picked where
                // the sheet draws it and a turned package does not move it.
                View::Schematic(at) => gap(symbol_at(inst, t)?, *at),
                // Every contact on the face is a place to pick the terminal: an exposed pad
                // or a repeated ground picks the same terminal as its first pad.
                View::Board { at, side } => {
                    let mut nearest: Option<f64> = None;
                    for c in t.resolved_contacts() {
                        let face = if c.hole.through() {
                            Side::Both
                        } else {
                            contact_side(inst, &c)
                        };
                        if face != Side::Both && face != *side {
                            continue;
                        }
                        let d = land_gap(inst, &c, *at)?;
                        nearest = Some(nearest.map_or(d, |n| n.min(d)));
                    }
                    let Some(d) = nearest else {
                        continue;
                    };
                    d
                }
                View::Package {
                    instance: wanted,
                    pad,
                } => {
                    if *wanted == instance && t.pads().contains(&pad.as_str()) {
                        return Some(pin);
                    }
                    continue;
                }
            };
            if distance <= tolerance as f64 && best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, pin));
            }
        }
    }
    best.map(|(_, pin)| pin)
}

fn gap(a: Point, b: Point) -> f64 {
    (a[0] as f64 - b[0] as f64).hypot(a[1] as f64 - b[1] as f64)
}

/// A terminal seen in every view: the identity chain (symbol pin, logical terminal, footprint
/// pad, package occurrence, model pin), its net, its places and the copper on its island.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CrossSelection {
    pub pin: Pin,
    /// The package occurrence's label.
    pub package: String,
    pub symbol_pin: String,
    pub footprint_pad: String,
    pub model_pin: Option<String>,
    pub net: Option<Id>,
    pub net_name: Option<String>,
    pub schematic_at: Point,
    pub board_at: Point,
    /// The face the pad's copper reaches, after a mirrored placement.
    pub side: Side,
    /// The copper joined to its pad, by id.
    pub copper: Vec<Id>,
}

/// `pin` in every view.
pub fn cross_select(design: &Design, pin: Pin) -> Result<CrossSelection> {
    let s = design.select(pin).ok_or("unknown pin")?;
    let inst = design
        .instances
        .get(&pin.instance)
        .ok_or("unknown instance")?;
    let t = design
        .parts
        .get(&inst.part)
        .and_then(|p| p.terminals.get(&pin.terminal))
        .ok_or("unknown terminal")?;
    let mut copper = Vec::new();
    if let Some(net) = s.net {
        let c = connectivity(design, net)?;
        if let Some(island) = c.island_of(Object::Pin(pin)) {
            copper = island
                .iter()
                .filter_map(|o| match o {
                    Object::Copper(id) => Some(*id),
                    Object::Pin(_) => None,
                })
                .collect();
        }
    }
    Ok(CrossSelection {
        pin,
        package: inst.label.clone(),
        symbol_pin: s.symbol_pin.to_owned(),
        footprint_pad: s.footprint_pad.to_owned(),
        model_pin: s.model_pin.map(str::to_owned),
        net: s.net,
        net_name: s
            .net
            .and_then(|n| design.nets.get(&n))
            .map(|n| n.name.clone()),
        schematic_at: s.schematic_at,
        board_at: s.board_at,
        side: pad_side(inst, t),
        copper,
    })
}

/// The copper and board the closed forms assume.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Stackup {
    /// Copper foil thickness, nanometres (35 µm: one ounce).
    pub copper_nm: i64,
    /// Board thickness, nanometres: a via barrel's length and a microstrip's height.
    pub board_nm: i64,
    /// Via barrel plating, nanometres.
    pub plating_nm: i64,
    /// The temperature rise a capacity is taken at, kelvin.
    pub rise_k: f64,
    /// The dielectric's relative permittivity.
    pub permittivity: f64,
}

impl Stackup {
    /// One-ounce copper on a 1.6 mm FR-4 board, 25 µm via plating, a 10 K rise.
    pub const FR4: Stackup = Stackup {
        copper_nm: 35_000,
        board_nm: 1_600_000,
        plating_nm: 25_000,
        rise_k: 10.0,
        permittivity: 4.5,
    };
}

/// The resistivity of annealed copper at 20 °C, ohm metres (IEC 60028).
pub const COPPER_RESISTIVITY: f64 = 1.724e-8;
/// IPC-2221's constant for an external layer (amperes, kelvin, square mils).
pub const IPC2221_EXTERNAL: f64 = 0.048;
/// Square metres in a square mil.
const SQUARE_MIL: f64 = 25.4e-6 * 25.4e-6;
const NM: f64 = 1e-9;

/// A track's resistance, ohms: `ρ L / (w t)`.
pub fn track_resistance(length_m: f64, width_m: f64, copper_m: f64) -> f64 {
    COPPER_RESISTIVITY * length_m / (width_m * copper_m)
}

/// A uniform conductor whose resistance comes from an accepted electrical property, its geometry
/// and its temperature (06, "generalize the fixed copper calculation"): `R = ρ(T) L / (w t)`.
/// [`track_resistance`] stays as the reference, which [`Conductor::copper`] reproduces at 20 °C.
#[derive(Clone, Debug, PartialEq)]
pub struct Conductor {
    /// The accepted property, as resistivity at its reference temperature with its coefficient.
    pub material: extract::Material,
    /// The material revision that accepted the property, `sense-strip@B`; for the reference,
    /// `annealed copper (IEC 60028)`.
    pub source: String,
    pub length_m: f64,
    pub width_m: f64,
    pub thickness_m: f64,
    pub celsius: f64,
}

/// A conductor's resolved resistance, with what produced it.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub ohms: f64,
    pub resistivity_ohm_m: f64,
    /// The material revision the property came from.
    pub source: String,
    /// The dimensions and temperature it was resolved at, as a reader reads them.
    pub dimensions: String,
}

impl extract::Material {
    /// An accepted electrical conductivity σ (S/m) at `reference_c`, with `alpha_per_k`: ρ = 1/σ.
    /// Zero, negative or invalid conductivity is refused: it is no conductor at DC.
    pub fn from_conductivity(
        conductivity_s_per_m: f64,
        reference_c: f64,
        alpha_per_k: f64,
    ) -> Result<extract::Material> {
        if !(conductivity_s_per_m.is_finite() && conductivity_s_per_m > 0.0) {
            return Err(format!(
                "conductivity {conductivity_s_per_m} S/m is not a conductor at DC"
            ));
        }
        Ok(extract::Material {
            resistivity_ohm_m: 1.0 / conductivity_s_per_m,
            reference_c,
            alpha_per_k,
        })
    }
}

impl Conductor {
    /// A copper track or strip: the reference calculation.
    pub fn copper(length_m: f64, width_m: f64, thickness_m: f64) -> Conductor {
        Conductor {
            material: extract::Material::ANNEALED_COPPER,
            source: "annealed copper (IEC 60028)".to_owned(),
            length_m,
            width_m,
            thickness_m,
            celsius: 20.0,
        }
    }

    /// `ρ(T) L / (w t)`, refused for a dimension that is not positive.
    pub fn resolve(&self) -> Result<Resolved> {
        let dims = [self.length_m, self.width_m, self.thickness_m];
        if !dims.iter().all(|d| d.is_finite() && *d > 0.0) {
            return Err(format!(
                "a conductor of {} m × {} m × {} m has no positive length and cross-section",
                self.length_m, self.width_m, self.thickness_m
            ));
        }
        let rho = self.material.at(self.celsius)?;
        Ok(Resolved {
            ohms: rho * self.length_m / (self.width_m * self.thickness_m),
            resistivity_ohm_m: rho,
            source: self.source.clone(),
            dimensions: {
                // To the micrometre or nanometre: a reader's figure, not the float's last bit.
                let tidy = |v: f64| (v * 1e3).round() / 1e3;
                format!(
                    "{} mm long, {} mm wide, {} µm thick, at {} °C",
                    tidy(self.length_m * 1e3),
                    tidy(self.width_m * 1e3),
                    tidy(self.thickness_m * 1e6),
                    self.celsius
                )
            },
        })
    }
}

/// The current a cross-section of `area_m2` carries at `rise_k` on an external layer, amperes:
/// IPC-2221's `I = 0.048 ΔT^0.44 A^0.725`, `A` in square mils.
pub fn current_capacity(area_m2: f64, rise_k: f64) -> f64 {
    IPC2221_EXTERNAL * rise_k.powf(0.44) * (area_m2 / SQUARE_MIL).powf(0.725)
}

/// A via barrel's copper cross-section, square metres: the plating grown inward from the drilled
/// wall, `π t (d − t)`.
pub fn barrel_area(drill_m: f64, plating_m: f64) -> f64 {
    PI * plating_m * (drill_m - plating_m)
}

/// A surface microstrip's impedance, ohms (IPC-2141A):
/// `87 / √(εr + 1.41) · ln(5.98 h / (0.8 w + t))`; `None` outside its fit (0.1 ≤ w/h ≤ 2.0,
/// εr ≤ 15).
pub fn microstrip_impedance(width_m: f64, height_m: f64, copper_m: f64, er: f64) -> Option<f64> {
    let ratio = width_m / height_m;
    if !(0.1..=2.0).contains(&ratio) || !(1.0..=15.0).contains(&er) {
        return None;
    }
    Some(87.0 / (er + 1.41).sqrt() * (5.98 * height_m / (0.8 * width_m + copper_m)).ln())
}

/// One track of a net, as the inspector shows it.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct TrackForm {
    pub id: Id,
    pub top: bool,
    pub length_m: f64,
    pub width_m: f64,
    pub resistance: f64,
    pub capacity: f64,
    pub impedance: Option<f64>,
}

/// One via of a net.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct ViaForm {
    pub id: Id,
    pub resistance: f64,
    pub capacity: f64,
}

/// A routed net's closed forms: each track and via, the resistance of them all in series and
/// the capacity of the weakest.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct NetForms {
    pub net: Id,
    pub tracks: Vec<TrackForm>,
    pub vias: Vec<ViaForm>,
    pub length_m: f64,
    /// The sum of every track's and via's resistance: the end-to-end resistance of a net routed
    /// as one chain.
    pub resistance: f64,
    /// The least capacity of any track or via; `None` when the net has no copper.
    pub capacity: Option<f64>,
}

/// The closed forms of `net`'s copper on `stackup`.
pub fn inspect(design: &Design, net: Id, stackup: &Stackup) -> Result<NetForms> {
    inspect_selected(design, net, stackup, &[])
}

/// The closed forms of the selected copper of `net`. An empty selection takes the whole net, so
/// [`inspect`] is the unselected case; naming ids computes one path of a branched net alone.
/// A copper region carries no series length and is not part of a path calculation.
pub fn inspect_selected(
    design: &Design,
    net: Id,
    stackup: &Stackup,
    select: &[Id],
) -> Result<NetForms> {
    if !design.nets.contains_key(&net) {
        return Err("unknown net".into());
    }
    if stackup.copper_nm <= 0
        || stackup.board_nm <= 0
        || stackup.plating_nm <= 0
        || !(stackup.rise_k.is_finite() && stackup.rise_k > 0.0)
    {
        return Err("invalid stackup".into());
    }
    if let Some(unknown) = select
        .iter()
        .copied()
        .find(|id| design.board.copper.get(id).is_none_or(|c| c.net != net))
    {
        return Err(format!("copper {unknown} is not on the selected net"));
    }
    let copper = stackup.copper_nm as f64 * NM;
    let height = stackup.board_nm as f64 * NM;
    let plating = stackup.plating_nm as f64 * NM;
    let mut forms = NetForms {
        net,
        tracks: Vec::new(),
        vias: Vec::new(),
        length_m: 0.0,
        resistance: 0.0,
        capacity: None,
    };
    for (&id, c) in design
        .board
        .copper
        .iter()
        .filter(|(id, c)| c.net == net && (select.is_empty() || select.contains(*id)))
    {
        let (resistance, capacity) = match &c.shape {
            Shape::Track { end, width, side } => {
                let length_m = gap(c.at, *end) * NM;
                let width_m = *width as f64 * NM;
                let track = TrackForm {
                    id,
                    top: *side == Side::Top,
                    length_m,
                    width_m,
                    resistance: track_resistance(length_m, width_m, copper),
                    capacity: current_capacity(width_m * copper, stackup.rise_k),
                    impedance: microstrip_impedance(width_m, height, copper, stackup.permittivity),
                };
                forms.length_m += length_m;
                forms.tracks.push(track);
                (track.resistance, track.capacity)
            }
            Shape::Via { drill, .. } => {
                let drill_m = *drill as f64 * NM;
                if drill_m <= plating {
                    return Err("a via's drill is narrower than its plating".into());
                }
                let area = barrel_area(drill_m, plating);
                let via = ViaForm {
                    id,
                    resistance: COPPER_RESISTIVITY * height / area,
                    capacity: current_capacity(area, stackup.rise_k),
                };
                forms.vias.push(via);
                (via.resistance, via.capacity)
            }
            Shape::Region { .. } => continue,
        };
        forms.resistance += resistance;
        forms.capacity = Some(forms.capacity.map_or(capacity, |c| c.min(capacity)));
    }
    Ok(forms)
}

/// How a segment's resistance was obtained. A measurement and an extraction are never mixed
/// silently: the source stays beside the number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Estimate {
    /// A measured contact or connector resistance.
    MeasuredContact,
    /// A measured cable or harness conductor.
    MeasuredCable,
    /// A protoboard jumper, from its authored length.
    Jumper,
    /// A contact, jumper or cable resistance estimated from a datasheet or a typical value, not
    /// measured on the built assembly.
    Stated,
    /// Closed forms over the routed copper of a net (stage 11).
    Routed { net: Id },
    /// Extracted elements that replaced an estimate.
    Extracted,
}

/// One modeled segment of a supply or return path, with where it is, which
/// revision it came from and how its resistance was obtained.
///
/// Its units are fixed and named by [`SEGMENT_UNITS`]: `at` in nanometres, `ohms` in ohms,
/// `length_m` in metres.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct PathSegment {
    pub id: Id,
    /// Where it is, nm.
    pub at: Point,
    /// The revision of what it came from: the measurement's own for a measured segment, the
    /// board's for routed copper.
    pub revision: u64,
    /// Its resistance, Ω.
    pub ohms: f64,
    pub source: Estimate,
    /// Its length, m; 0 for a contact.
    pub length_m: f64,
    /// The stored identity of the routed copper item it is, so a caller can name it; `None` for
    /// a measured segment and for copper not yet saved.
    pub uuid: Option<String>,
}

/// The unit of a [`PathSegment`]'s `at`, `ohms` and `length_m`.
pub const SEGMENT_UNITS: [(&str, &str); 3] = [("at", "nm"), ("ohms", "Ω"), ("length_m", "m")];

/// A resistance measured on the built assembly, at a board location.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    pub at: Point,
    pub ohms: f64,
    pub what: Estimate,
    /// The revision of the measurement record it was read from.
    pub revision: u64,
}

/// The first id a measured segment takes.
pub const MEASURED_BASE: Id = 1;
/// The id a routed segment takes, added to its copper id, so measured and routed segments
/// never collide and a segment keeps its id across a recompilation.
pub const ROUTED_BASE: Id = 1_000_000;

/// The modeled path: the measured contacts, jumpers and cables first, in the order given, each
/// at its own measurement's revision; then, when a board and net are given, the routed copper
/// of the net from the layer and via data of stage 11. With no board (a protoboard bench) the
/// measured path is the whole path. Every segment carries its location, its source revision (0
/// for routed copper until a document stamps it) and ohms.
pub fn compile_paths(
    board: Option<(&Design, Id)>,
    stackup: &Stackup,
    measured: &[Measured],
) -> Result<Vec<PathSegment>> {
    if measured.len() > MAX_NET_LANDS {
        return Err("measured path exceeds the segment budget".into());
    }
    let mut segments = Vec::new();
    for (i, m) in measured.iter().enumerate() {
        if !m.ohms.is_finite() || m.ohms < 0. || !valid_point(m.at) {
            return Err("a measured resistance is finite, positive and on the board".into());
        }
        if matches!(m.what, Estimate::Routed { .. } | Estimate::Extracted) {
            return Err("a measured segment is a contact, a cable or a jumper".into());
        }
        segments.push(PathSegment {
            id: MEASURED_BASE + i as Id,
            at: m.at,
            revision: m.revision,
            ohms: m.ohms,
            source: m.what,
            length_m: 0.,
            uuid: None,
        });
    }
    let Some((design, net)) = board else {
        return Ok(segments);
    };
    let forms = inspect(design, net, stackup)?;
    let mut by_id = BTreeMap::new();
    for t in &forms.tracks {
        by_id.insert(t.id, (t.resistance, t.length_m));
    }
    for v in &forms.vias {
        by_id.insert(v.id, (v.resistance, stackup.board_nm as f64 * NM));
    }
    for (id, (ohms, length_m)) in by_id {
        let copper = design.board.copper.get(&id);
        segments.push(PathSegment {
            id: ROUTED_BASE + id,
            at: copper.map_or([0, 0], |c| c.at),
            revision: 0,
            ohms,
            source: Estimate::Routed { net },
            length_m,
            uuid: copper.and_then(|c| c.uuid.clone()),
        });
    }
    Ok(segments)
}

/// [`compile_paths`] over a document's net, with the document's revision stamped on every routed
/// segment, so a prediction names the source it came from. A measured segment keeps its own.
pub fn compile_document_paths(
    doc: &Document,
    net: Id,
    stackup: &Stackup,
    measured: &[Measured],
) -> Result<Vec<PathSegment>> {
    let mut segments = compile_paths(Some((doc.design(), net)), stackup, measured)?;
    for s in &mut segments {
        if matches!(s.source, Estimate::Routed { .. }) {
            s.revision = doc.revision();
        }
    }
    Ok(segments)
}

/// What replacing an estimate removed. Both numbers are the resistance that left the model; they
/// are reported separately so a caller can prove it left the voltage drop **and** the loss.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Replaced {
    pub from_voltage: f64,
    pub from_heat: f64,
}

/// Replacing an estimate removes its old resistance from BOTH the voltage and
/// the heat calculation. The two removals are returned so a caller can prove it.
/// An unknown id changes nothing and removes nothing.
pub fn replace_estimate(segments: &mut Vec<PathSegment>, id: Id, with: PathSegment) -> Replaced {
    let Some(at) = segments.iter().position(|s| s.id == id) else {
        return Replaced::default();
    };
    let old = std::mem::replace(&mut segments[at], with);
    Replaced {
        from_voltage: old.ohms,
        from_heat: old.ohms,
    }
}

/// The loss of each segment at `amps`, by location, for the structural study of stage 07.
pub fn losses(segments: &[PathSegment], amps: f64) -> Vec<(Point, f64)> {
    segments
        .iter()
        .map(|s| (s.at, amps * amps * s.ohms))
        .collect()
}

/// The solver elements of a modeled path: one resistance per segment, so a branch is a separate
/// element and no segment is counted twice. `nodes` gives each segment its two junctions.
pub fn elements(segments: &[PathSegment], nodes: &dyn Fn(Id) -> (u64, u64)) -> Vec<Element> {
    segments
        .iter()
        .map(|s| {
            let (a, b) = nodes(s.id);
            Element {
                id: s.id,
                a,
                b,
                // The solver takes a positive resistance; a measured short becomes the
                // smallest resistance the model can carry rather than a refused element.
                model: Model::Resistor {
                    ohms: if s.ohms.is_finite() && s.ohms > 1e-9 {
                        s.ohms
                    } else {
                        1e-9
                    },
                },
            }
        })
        .collect()
}

/// The right-handed assembly frame of a board: a common origin at the upper
/// left, x right, z outward from the top face. A PCB top view at (x, y) in mm
/// maps to (x, −y, 0) mm on that face; the bottom face sits at negative stack
/// thickness. Each footprint's side and rotation is applied exactly once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AssemblyFrame {
    pub stack_nm: i64,
    pub origin_nm: Point,
}

impl AssemblyFrame {
    /// A 1.6 mm board whose export origin is the board frame's own origin.
    pub const FR4: AssemblyFrame = AssemblyFrame {
        stack_nm: 1_600_000,
        origin_nm: [0, 0],
    };
}

/// The assembly coordinates of a board point on `side`. The argument is always a source-format
/// board coordinate and the result is always an assembly coordinate, so there is no path that
/// can consume its own output and turn a footprint twice.
pub fn to_assembly(frame: &AssemblyFrame, at: Point, side: Side) -> [i64; 3] {
    let x = at[0].saturating_sub(frame.origin_nm[0]);
    let y = at[1].saturating_sub(frame.origin_nm[1]);
    // A through-hole land reaches both faces; its nominal position is the top face.
    let z = match side {
        Side::Top | Side::Both => 0,
        Side::Bottom => -frame.stack_nm,
    };
    [x, y.saturating_neg(), z]
}

/// Every pad centre in the assembly frame. Each footprint's side and rotation is applied once,
/// by [`crate::pad_at`] and [`crate::pad_side`], and never again by this mapping.
pub fn pad_frames(design: &Design, frame: &AssemblyFrame) -> Result<BTreeMap<Pin, [i64; 3]>> {
    let mut out = BTreeMap::new();
    for (&instance, inst) in &design.instances {
        let part = design.parts.get(&inst.part).ok_or("missing pinned part")?;
        for (&terminal, t) in &part.terminals {
            let at = pad_at(inst, t).ok_or("invalid pad position")?;
            let face = if t.hole().through() {
                Side::Both
            } else {
                pad_side(inst, t)
            };
            out.insert(Pin { instance, terminal }, to_assembly(frame, at, face));
        }
    }
    Ok(out)
}

/// Every copper item's position in the assembly frame, with the layer span it occupies.
pub fn copper_frames(
    design: &Design,
    frame: &AssemblyFrame,
    layers: &Layers,
) -> BTreeMap<Id, ([i64; 3], (usize, usize))> {
    design
        .board
        .copper
        .iter()
        .map(|(&id, c)| {
            let side = match &c.shape {
                Shape::Track { side, .. } | Shape::Region { side, .. } => side.clone(),
                Shape::Via { .. } => Side::Both,
            };
            (
                id,
                (to_assembly(frame, c.at, side), layers.span_of(id, &c.shape)),
            )
        })
        .collect()
}

/// Removes every copper item of `net`: the net left to route from its schematic.
pub fn unroute(design: &mut Design, net: Id) {
    design.board.copper.retain(|_, c| c.net != net);
}

/// Fixture B43's output net, DRIVE: the driver's output, the indicator and the output connector.
pub const B43_DRIVE: Id = 5;

/// DRIVE routed from the driver's output in three segments: a top track to x = 17 mm, a through
/// via, and a bottom track on through the indicator's pad to the output connector.
pub fn b43_drive_segments() -> [Route; 3] {
    let width = 300_000;
    let turn = [17_000_000, 10_000_000];
    [
        Route {
            net: B43_DRIVE,
            from: [15_000_000, 10_000_000],
            steps: vec![Step::Track {
                to: turn,
                side: Side::Top,
                width,
            }],
        },
        Route {
            net: B43_DRIVE,
            from: turn,
            steps: vec![Step::Via {
                diameter: 800_000,
                drill: 300_000,
            }],
        },
        Route {
            net: B43_DRIVE,
            from: turn,
            steps: vec![Step::Track {
                to: [25_000_000, 10_000_000],
                side: Side::Bottom,
                width,
            }],
        },
    ]
}

#[cfg(test)]
mod tests;
