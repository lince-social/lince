//! Board routing from the schematic (stage 067, Workspace 11a.T04, D11a.1, D11a.2, D11a.4).
//!
//! - **Footprints and placement**: an instance takes another part revision only when every one
//!   of its terminals keeps its id and symbol pin, so net membership stands ([`assign`]); a
//!   placement keeps every pad inside the board outline ([`place`]).
//! - **Routes keep net identity**: a route starts on a land of its net and goes on in straight
//!   tracks on one copper face and through vias between faces; every copper item it makes
//!   carries the net ([`route`]). A track changes face only at a via or a through-hole land.
//! - **Connectivity**: a net's pads and copper joined where they touch on a shared face
//!   (union–find over the same round-ended segments the checks of stage 068 use), so removing
//!   one segment shows which terminals it disconnected ([`connectivity`]).
//! - **Cross-selection**: a terminal picked in the schematic, on the board or in its package
//!   resolves to one pin, and from it the identity chain and the copper on its island
//!   ([`pick`], [`cross_select`]).
//! - **Closed forms** for the inspector (D11a.4): trace resistance from the resistivity of copper,
//!   current capacity from IPC-2221's external-layer fit, via barrel resistance and capacity, and
//!   microstrip impedance from IPC-2141A where its fit holds ([`inspect`]). No solve.
use crate::geometry::{Land, Sets};
use crate::rules::Object;
use crate::{Copper, Design, Id, Pin, Point, Result, Shape, Side, pad_at, symbol_at, valid_point};
use std::collections::BTreeMap;
use std::f64::consts::PI;

/// The most lands one net's connectivity takes.
pub const MAX_NET_LANDS: usize = 4096;
/// The most steps one route takes.
pub const MAX_STEPS: usize = 256;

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

/// Places instance `instance` at `at` turned `quarter_turns`: refused unless each pad lies
/// wholly inside the board outline.
pub fn place(design: &mut Design, instance: Id, at: Point, quarter_turns: u8) -> Result<()> {
    if quarter_turns > 3 || !valid_point(at) {
        return Err("invalid placement".into());
    }
    let inst = design.instances.get(&instance).ok_or("unknown instance")?;
    let part = design.parts.get(&inst.part).ok_or("missing pinned part")?;
    let mut moved = inst.clone();
    moved.board_at = at;
    moved.quarter_turns = quarter_turns;
    let (min, max) = (design.board.min, design.board.max);
    for t in part.terminals.values() {
        let p = pad_at(&moved, t).ok_or("invalid pad position")?;
        let r = t.diameter / 2;
        let inside = (0..2).all(|k| {
            p[k].checked_sub(r).is_some_and(|low| low >= min[k])
                && p[k].checked_add(r).is_some_and(|high| high <= max[k])
        });
        if !inside {
            return Err(format!(
                "pad {} of {} would leave the board outline",
                t.pad, moved.label
            ));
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
/// via, the track's face at a track's end, `None` when no land of the net stands there.
fn start_faces(design: &Design, net: Id, at: Point) -> Option<Side> {
    let n = design.nets.get(&net)?;
    for pin in &n.pins {
        let inst = design.instances.get(&pin.instance)?;
        let t = design.parts.get(&inst.part)?.terminals.get(&pin.terminal)?;
        if pad_at(inst, t) == Some(at) {
            return Some(t.side.clone());
        }
    }
    let mut found = None;
    for c in design.board.copper.values().filter(|c| c.net == net) {
        match &c.shape {
            Shape::Via { .. } if c.at == at => return Some(Side::Both),
            Shape::Track { end, side, .. } if c.at == at || *end == at => {
                found = Some(side.clone());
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
        copper.insert(
            next,
            Copper {
                net: route.net,
                at,
                shape,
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

/// A net's lands: its pads (by pin) and its copper.
fn net_lands(design: &Design, net: Id) -> Result<Vec<Land>> {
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
        let at = pad_at(inst, t).ok_or("invalid pad position")?;
        lands.push(Land {
            id: Object::Pin(*pin),
            net: Some(net),
            side: t.side.clone(),
            start: at,
            end: at,
            diameter: t.diameter,
            drill: t.drill,
        });
    }
    for (id, c) in design.board.copper.iter().filter(|(_, c)| c.net == net) {
        let (side, end, diameter, drill) = match &c.shape {
            Shape::Track { end, width, side } => (side.clone(), *end, *width, 0),
            Shape::Via { diameter, drill } => (Side::Both, c.at, *diameter, *drill),
        };
        lands.push(Land {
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

/// The islands of `net`: two lands join when they touch on a face both are on.
pub fn connectivity(design: &Design, net: Id) -> Result<Connectivity> {
    let lands = net_lands(design, net)?;
    let mut sets = Sets::new(lands.len());
    for (i, a) in lands.iter().enumerate() {
        for (j, b) in lands.iter().enumerate().skip(i.saturating_add(1)) {
            if a.side != Side::Both && b.side != Side::Both && a.side != b.side {
                continue;
            }
            if a.spacing(b).0 <= 0. {
                sets.join(i, j);
            }
        }
    }
    let mut islands: Vec<Vec<Object>> = Vec::new();
    let mut index: BTreeMap<usize, usize> = BTreeMap::new();
    for (i, land) in lands.iter().enumerate() {
        let root = sets.root(i);
        let at = *index.entry(root).or_insert_with(|| {
            islands.push(Vec::new());
            islands.len().saturating_sub(1)
        });
        if let Some(island) = islands.get_mut(at) {
            island.push(land.id);
        }
    }
    Ok(Connectivity { net, islands })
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

/// The terminal picked in `view`: in the schematic the nearest symbol pin within `tolerance`, on
/// the board the pad under the point on that face, in a package the pad named.
pub fn pick(design: &Design, view: &View, tolerance: i64) -> Option<Pin> {
    let mut best: Option<(f64, Pin)> = None;
    for (&instance, inst) in &design.instances {
        let part = design.parts.get(&inst.part)?;
        for (&terminal, t) in &part.terminals {
            let pin = Pin { instance, terminal };
            let distance = match view {
                View::Schematic(at) => gap(symbol_at(inst, t)?, *at),
                View::Board { at, side } => {
                    if t.side != Side::Both && t.side != *side {
                        continue;
                    }
                    gap(pad_at(inst, t)?, *at) - t.diameter as f64 / 2.
                }
                View::Package {
                    instance: wanted,
                    pad,
                } => {
                    if *wanted == instance && t.pad == *pad {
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
    /// The copper joined to its pad, by id.
    pub copper: Vec<Id>,
}

/// `pin` in every view.
pub fn cross_select(design: &Design, pin: Pin) -> Result<CrossSelection> {
    let s = design.select(pin).ok_or("unknown pin")?;
    let package = design
        .instances
        .get(&pin.instance)
        .map(|i| i.label.clone())
        .ok_or("unknown instance")?;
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
        package,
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
    for (&id, c) in design.board.copper.iter().filter(|(_, c)| c.net == net) {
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
        };
        forms.resistance += resistance;
        forms.capacity = Some(forms.capacity.map_or(capacity, |c| c.min(capacity)));
    }
    Ok(forms)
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
