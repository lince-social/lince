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

pub const MAX_NET_LANDS: usize = 4096;
pub const MAX_STEPS: usize = 256;
pub const MAX_PIECES: usize = 8192;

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

pub fn place(design: &mut Design, instance: Id, at: Point, quarter_turns: u8) -> Result<()> {
    if quarter_turns > 3 {
        return Err("invalid placement".into());
    }
    place_rotated(design, instance, at, i32::from(quarter_turns) * 90_000, false)
}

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

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Step {
    Track { to: Point, side: Side, width: i64 },
    Via { diameter: i64, drill: i64 },
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Route {
    pub net: Id,
    pub from: Point,
    pub steps: Vec<Step>,
}

fn start_faces(design: &Design, net: Id, at: Point) -> Option<Side> {
    let n = design.nets.get(&net)?;
    for pin in &n.pins {
        let inst = design.instances.get(&pin.instance)?;
        let t = design.parts.get(&inst.part)?.terminals.get(&pin.terminal)?;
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

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Layers {
    pub names: Vec<String>,
    pub spans: BTreeMap<Id, (usize, usize)>,
}

impl Layers {
    pub fn two_sided() -> Self {
        Self {
            names: vec!["F.Cu".into(), "B.Cu".into()],
            spans: BTreeMap::new(),
        }
    }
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

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Island {
    pub objects: Vec<Object>,
    pub nets: BTreeSet<Id>,
}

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

pub fn islands(design: &Design, layers: &Layers) -> Vec<Island> {
    match board_pieces(design, layers) {
        Ok(pieces) => group(&pieces),
        Err(_) => Vec::new(),
    }
}

pub fn try_islands(design: &Design, layers: &Layers) -> Result<Vec<Island>> {
    Ok(group(&board_pieces(design, layers)?))
}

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

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Connectivity {
    pub net: Id,
    pub islands: Vec<Vec<Object>>,
}

impl Connectivity {
    pub fn connected(&self) -> bool {
        self.pins_by_island().len() <= 1
    }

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

    pub fn unrouted(&self) -> usize {
        self.pins_by_island().len().saturating_sub(1)
    }

    pub fn island_of(&self, object: Object) -> Option<&[Object]> {
        self.islands
            .iter()
            .find(|island| island.contains(&object))
            .map(Vec::as_slice)
    }
}

pub fn connectivity(design: &Design, net: Id) -> Result<Connectivity> {
    connectivity_on(design, net, &Layers::two_sided())
}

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    Schematic(Point),
    Board { at: Point, side: Side },
    Package { instance: Id, pad: String },
}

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

pub fn pick(design: &Design, view: &View, tolerance: i64) -> Option<Pin> {
    let mut best: Option<(f64, Pin)> = None;
    for (&instance, inst) in &design.instances {
        let part = design.parts.get(&inst.part)?;
        for (&terminal, t) in &part.terminals {
            let pin = Pin { instance, terminal };
            let distance = match view {
                View::Schematic(at) => gap(symbol_at(inst, t)?, *at),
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

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CrossSelection {
    pub pin: Pin,
    pub package: String,
    pub symbol_pin: String,
    pub footprint_pad: String,
    pub model_pin: Option<String>,
    pub net: Option<Id>,
    pub net_name: Option<String>,
    pub schematic_at: Point,
    pub board_at: Point,
    pub side: Side,
    pub copper: Vec<Id>,
}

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

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Stackup {
    pub copper_nm: i64,
    pub board_nm: i64,
    pub plating_nm: i64,
    pub rise_k: f64,
    pub permittivity: f64,
}

impl Stackup {
    pub const FR4: Stackup = Stackup {
        copper_nm: 35_000,
        board_nm: 1_600_000,
        plating_nm: 25_000,
        rise_k: 10.0,
        permittivity: 4.5,
    };
}

pub const COPPER_RESISTIVITY: f64 = 1.724e-8;
pub const IPC2221_EXTERNAL: f64 = 0.048;
const SQUARE_MIL: f64 = 25.4e-6 * 25.4e-6;
const NM: f64 = 1e-9;

pub fn track_resistance(length_m: f64, width_m: f64, copper_m: f64) -> f64 {
    COPPER_RESISTIVITY * length_m / (width_m * copper_m)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Conductor {
    pub material: extract::Material,
    pub source: String,
    pub length_m: f64,
    pub width_m: f64,
    pub thickness_m: f64,
    pub celsius: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub ohms: f64,
    pub resistivity_ohm_m: f64,
    pub source: String,
    pub dimensions: String,
}

impl extract::Material {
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

pub fn current_capacity(area_m2: f64, rise_k: f64) -> f64 {
    IPC2221_EXTERNAL * rise_k.powf(0.44) * (area_m2 / SQUARE_MIL).powf(0.725)
}

pub fn barrel_area(drill_m: f64, plating_m: f64) -> f64 {
    PI * plating_m * (drill_m - plating_m)
}

pub fn microstrip_impedance(width_m: f64, height_m: f64, copper_m: f64, er: f64) -> Option<f64> {
    let ratio = width_m / height_m;
    if !(0.1..=2.0).contains(&ratio) || !(1.0..=15.0).contains(&er) {
        return None;
    }
    Some(87.0 / (er + 1.41).sqrt() * (5.98 * height_m / (0.8 * width_m + copper_m)).ln())
}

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

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct ViaForm {
    pub id: Id,
    pub resistance: f64,
    pub capacity: f64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct NetForms {
    pub net: Id,
    pub tracks: Vec<TrackForm>,
    pub vias: Vec<ViaForm>,
    pub length_m: f64,
    pub resistance: f64,
    pub capacity: Option<f64>,
}

pub fn inspect(design: &Design, net: Id, stackup: &Stackup) -> Result<NetForms> {
    inspect_selected(design, net, stackup, &[])
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Estimate {
    MeasuredContact,
    MeasuredCable,
    Jumper,
    Stated,
    Routed { net: Id },
    Extracted,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct PathSegment {
    pub id: Id,
    pub at: Point,
    pub revision: u64,
    pub ohms: f64,
    pub source: Estimate,
    pub length_m: f64,
    pub uuid: Option<String>,
}

pub const SEGMENT_UNITS: [(&str, &str); 3] = [("at", "nm"), ("ohms", "Ω"), ("length_m", "m")];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    pub at: Point,
    pub ohms: f64,
    pub what: Estimate,
    pub revision: u64,
}

pub const MEASURED_BASE: Id = 1;
pub const ROUTED_BASE: Id = 1_000_000;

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

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Replaced {
    pub from_voltage: f64,
    pub from_heat: f64,
}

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

pub fn losses(segments: &[PathSegment], amps: f64) -> Vec<(Point, f64)> {
    segments
        .iter()
        .map(|s| (s.at, amps * amps * s.ohms))
        .collect()
}

pub fn elements(segments: &[PathSegment], nodes: &dyn Fn(Id) -> (u64, u64)) -> Vec<Element> {
    segments
        .iter()
        .map(|s| {
            let (a, b) = nodes(s.id);
            Element {
                id: s.id,
                a,
                b,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AssemblyFrame {
    pub stack_nm: i64,
    pub origin_nm: Point,
}

impl AssemblyFrame {
    pub const FR4: AssemblyFrame = AssemblyFrame {
        stack_nm: 1_600_000,
        origin_nm: [0, 0],
    };
}

pub fn to_assembly(frame: &AssemblyFrame, at: Point, side: Side) -> [i64; 3] {
    let x = at[0].saturating_sub(frame.origin_nm[0]);
    let y = at[1].saturating_sub(frame.origin_nm[1]);
    let z = match side {
        Side::Top | Side::Both => 0,
        Side::Bottom => -frame.stack_nm,
    };
    [x, y.saturating_neg(), z]
}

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

pub fn unroute(design: &mut Design, net: Id) {
    design.board.copper.retain(|_, c| c.net != net);
}

pub const B43_DRIVE: Id = 5;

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
