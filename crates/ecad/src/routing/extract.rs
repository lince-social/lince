use std::collections::{BTreeMap, BTreeSet};

use lince_network_solver::{Element, ElementId, Model, Node};

use super::physical::{Form, Piece};
use super::{COPPER_RESISTIVITY, Layers, MAX_NET_LANDS, MAX_PIECES, Stackup, barrel_area, gap};
use crate::rules::Object;
use crate::{Design, Id, Pin, Point, Result, Shape, contact_at};

const NM: f64 = 1e-9;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Material {
    pub resistivity_ohm_m: f64,
    pub reference_c: f64,
    pub alpha_per_k: f64,
}

impl Material {
    pub const ANNEALED_COPPER: Material = Material {
        resistivity_ohm_m: COPPER_RESISTIVITY,
        reference_c: 20.0,
        alpha_per_k: 0.00393,
    };

    pub fn at(&self, celsius: f64) -> Result<f64> {
        if !(self.resistivity_ohm_m.is_finite()
            && self.resistivity_ohm_m > 0.0
            && self.reference_c.is_finite()
            && self.alpha_per_k.is_finite())
        {
            return Err("a material states a positive resistivity, a reference temperature and \
                        a temperature coefficient"
                .into());
        }
        if !(celsius.is_finite() && celsius > -273.15) {
            return Err(format!("{celsius} °C is not a temperature"));
        }
        let rho =
            self.resistivity_ohm_m * (1.0 + self.alpha_per_k * (celsius - self.reference_c));
        if !(rho.is_finite() && rho > 0.0) {
            return Err(format!(
                "at {celsius} °C this material's linear law gives no positive resistivity"
            ));
        }
        Ok(rho)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Physical {
    pub copper_nm: Vec<i64>,
    pub board_nm: i64,
    pub plating_nm: i64,
    pub material: Material,
    pub celsius: f64,
}

impl Physical {
    pub fn uniform(layers: &Layers, stackup: &Stackup, material: Material, celsius: f64) -> Self {
        Physical {
            copper_nm: vec![stackup.copper_nm; layers.names.len()],
            board_nm: stackup.board_nm,
            plating_nm: stackup.plating_nm,
            material,
            celsius,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Junction {
    pub at: Point,
    pub layers: (usize, usize),
    pub pads: Vec<Pin>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Item {
    Track,
    Via,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Branch {
    pub copper: Id,
    pub uuid: Option<String>,
    pub item: Item,
    pub piece: usize,
    pub pieces: usize,
    pub a: usize,
    pub b: usize,
    pub from: Point,
    pub to: Point,
    pub layers: (usize, usize),
    pub length_m: f64,
    pub share: f64,
    pub ohms: f64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Extraction {
    pub net: Id,
    pub resistivity_ohm_m: f64,
    pub junctions: Vec<Junction>,
    pub branches: Vec<Branch>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Flow {
    pub branch: usize,
    pub amps: f64,
    pub watts: f64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct PathCalculation {
    pub from: Pin,
    pub to: Pin,
    pub amps: f64,
    pub volts: f64,
    pub ohms: f64,
    pub flows: Vec<Flow>,
    pub watts: f64,
    pub series: bool,
}

impl PathCalculation {
    pub fn losses(&self, x: &Extraction) -> Vec<(Point, Point, (usize, usize), f64)> {
        self.flows
            .iter()
            .filter_map(|f| {
                let b = x.branches.get(f.branch)?;
                Some((b.from, b.to, b.layers, f.watts))
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Pad(Pin),
    On(Id, Point),
    Via(Id, usize),
}

fn nearest(p: Point, a: Point, b: Point) -> Point {
    let (dx, dy) = ((b[0] - a[0]) as f64, (b[1] - a[1]) as f64);
    let length = dx * dx + dy * dy;
    if length == 0.0 {
        return a;
    }
    let t = ((((p[0] - a[0]) as f64) * dx + ((p[1] - a[1]) as f64) * dy) / length).clamp(0.0, 1.0);
    if t == 0.0 {
        return a;
    }
    if t == 1.0 {
        return b;
    }
    [
        (a[0] as f64 + t * dx).round() as i64,
        (a[1] as f64 + t * dy).round() as i64,
    ]
}

fn closest(a: Point, b: Point, c: Point, d: Point) -> (Point, Point) {
    let (r, s) = (
        [(b[0] - a[0]) as f64, (b[1] - a[1]) as f64],
        [(d[0] - c[0]) as f64, (d[1] - c[1]) as f64],
    );
    let denom = r[0] * s[1] - r[1] * s[0];
    if denom != 0.0 {
        let (qx, qy) = ((c[0] - a[0]) as f64, (c[1] - a[1]) as f64);
        let t = (qx * s[1] - qy * s[0]) / denom;
        let u = (qx * r[1] - qy * r[0]) / denom;
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
            let p = [
                (a[0] as f64 + t * r[0]).round() as i64,
                (a[1] as f64 + t * r[1]).round() as i64,
            ];
            return (p, p);
        }
    }
    [
        (a, nearest(a, c, d)),
        (b, nearest(b, c, d)),
        (nearest(c, a, b), c),
        (nearest(d, a, b), d),
    ]
    .into_iter()
    .min_by(|x, y| gap(x.0, x.1).total_cmp(&gap(y.0, y.1)))
    .unwrap_or((a, c))
}

struct Sets(Vec<usize>);

impl Sets {
    fn root(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    fn join(&mut self, i: usize, j: usize) {
        let (a, b) = (self.root(i), self.root(j));
        if a != b {
            let (low, high) = if a < b { (a, b) } else { (b, a) };
            self.0[high] = low;
        }
    }
}

fn centre(form: &Form) -> Point {
    match form {
        Form::Capsule { a, .. } => *a,
        Form::Polygon { points } => {
            let n = points.len().max(1) as i128;
            let sum = points.iter().fold([0i128, 0i128], |s, p| {
                [s[0] + i128::from(p[0]), s[1] + i128::from(p[1])]
            });
            [(sum[0] / n) as i64, (sum[1] / n) as i64]
        }
    }
}

pub fn extract(design: &Design, layers: &Layers, net: Id, physical: &Physical) -> Result<Extraction> {
    let n = design.nets.get(&net).ok_or("unknown net")?;
    if physical.copper_nm.len() != layers.names.len() || physical.copper_nm.iter().any(|t| *t <= 0)
    {
        return Err(format!(
            "the physical copper states {} foil thicknesses for a stack of {} copper layers; \
             each is positive",
            physical.copper_nm.len(),
            layers.names.len()
        ));
    }
    if physical.board_nm <= 0 || physical.plating_nm <= 0 {
        return Err("a board and a via's plating have a positive thickness".into());
    }
    let rho = physical.material.at(physical.celsius)?;

    let mut pieces: Vec<(Piece, Point)> = Vec::new();
    for &pin in &n.pins {
        let inst = design.instances.get(&pin.instance).ok_or("unknown instance")?;
        let t = design
            .parts
            .get(&inst.part)
            .and_then(|p| p.terminals.get(&pin.terminal))
            .ok_or("unknown terminal")?;
        let found = super::contact_piece(design, layers, pin, Some(net)).ok_or("unknown terminal")?;
        for (piece, c) in found.into_iter().zip(t.contacts()) {
            let at = contact_at(inst, c.offset).unwrap_or_else(|| centre(&piece.form));
            pieces.push((piece, at));
        }
    }
    for (&id, c) in design.board.copper.iter().filter(|(_, c)| c.net == net) {
        match &c.shape {
            Shape::Region { .. } => {
                return Err(format!(
                    "copper region {id}{} carries net {}: a pour's spreading resistance needs a \
                     field solution and is not extracted",
                    c.uuid.as_deref().map_or_else(String::new, |u| format!(" ({u})")),
                    n.name
                ));
            }
            Shape::Track { width, .. } if *width <= 0 => {
                return Err(format!("track {id} of net {} has no width", n.name));
            }
            Shape::Via { drill, .. } if *drill <= physical.plating_nm => {
                return Err(format!(
                    "via {id} of net {}: its drill is no wider than its plating",
                    n.name
                ));
            }
            _ => {}
        }
        pieces.push((super::copper_piece(id, c, layers), c.at));
    }
    if pieces.len() > MAX_NET_LANDS {
        return Err("net exceeds the extraction budget".into());
    }

    let ends = |id: Id| -> Option<(Point, Point)> {
        match &design.board.copper.get(&id)?.shape {
            Shape::Track { end, .. } => Some((design.board.copper.get(&id)?.at, *end)),
            _ => None,
        }
    };
    let mut cuts: BTreeMap<Id, BTreeSet<Point>> = BTreeMap::new();
    let mut via_layers: BTreeMap<Id, BTreeSet<usize>> = BTreeMap::new();
    for (piece, _) in &pieces {
        if let Object::Copper(id) = piece.object {
            match ends(id) {
                Some((a, b)) => {
                    cuts.insert(id, BTreeSet::from([a, b]));
                }
                None => {
                    via_layers.insert(id, BTreeSet::new());
                }
            }
        }
    }
    let mut joins: Vec<(Key, Key)> = Vec::new();
    for (i, (p, p_at)) in pieces.iter().enumerate() {
        for (q, q_at) in pieces.iter().skip(i + 1) {
            if !p.touches(q) {
                continue;
            }
            let shared = (p.span.0.max(q.span.0), p.span.1.min(q.span.1));
            match (p.object, q.object) {
                (Object::Pin(a), Object::Pin(b)) => joins.push((Key::Pad(a), Key::Pad(b))),
                (Object::Pin(pad), Object::Copper(id)) | (Object::Copper(id), Object::Pin(pad)) => {
                    let pad_at = if matches!(p.object, Object::Pin(_)) { *p_at } else { *q_at };
                    match ends(id) {
                        Some((a, b)) => {
                            let at = nearest(pad_at, a, b);
                            cuts.entry(id).or_default().insert(at);
                            joins.push((Key::Pad(pad), Key::On(id, at)));
                        }
                        None => {
                            for layer in [shared.0, shared.1] {
                                via_layers.entry(id).or_default().insert(layer);
                                joins.push((Key::Pad(pad), Key::Via(id, layer)));
                            }
                        }
                    }
                }
                (Object::Copper(x), Object::Copper(y)) => match (ends(x), ends(y)) {
                    (Some((a, b)), Some((c, d))) => {
                        let (on_x, on_y) = closest(a, b, c, d);
                        cuts.entry(x).or_default().insert(on_x);
                        cuts.entry(y).or_default().insert(on_y);
                        joins.push((Key::On(x, on_x), Key::On(y, on_y)));
                    }
                    (Some((a, b)), None) | (None, Some((a, b))) => {
                        let (track, via, via_at) = if ends(x).is_some() {
                            (x, y, *q_at)
                        } else {
                            (y, x, *p_at)
                        };
                        let at = nearest(via_at, a, b);
                        let layer = layers.span_of(
                            track,
                            &design.board.copper.get(&track).ok_or("unknown copper")?.shape,
                        );
                        cuts.entry(track).or_default().insert(at);
                        via_layers.entry(via).or_default().insert(layer.0);
                        joins.push((Key::On(track, at), Key::Via(via, layer.0)));
                    }
                    (None, None) => {
                        for layer in [shared.0, shared.1] {
                            via_layers.entry(x).or_default().insert(layer);
                            via_layers.entry(y).or_default().insert(layer);
                            joins.push((Key::Via(x, layer), Key::Via(y, layer)));
                        }
                    }
                },
            }
        }
    }

    let mut keys: BTreeMap<Key, usize> = BTreeMap::new();
    let mut order: Vec<Key> = Vec::new();
    let mut add = |k: Key, keys: &mut BTreeMap<Key, usize>| {
        keys.entry(k).or_insert_with(|| {
            order.push(k);
            order.len() - 1
        });
    };
    for &pin in &n.pins {
        add(Key::Pad(pin), &mut keys);
    }
    for (&id, points) in &cuts {
        for &p in points {
            add(Key::On(id, p), &mut keys);
        }
    }
    for (&id, set) in &via_layers {
        for &layer in set {
            add(Key::Via(id, layer), &mut keys);
        }
    }
    let mut sets = Sets((0..order.len()).collect());
    for (a, b) in &joins {
        if let (Some(&i), Some(&j)) = (keys.get(a), keys.get(b)) {
            sets.join(i, j);
        }
    }
    let pad_at: BTreeMap<Pin, (Point, (usize, usize))> = pieces
        .iter()
        .filter_map(|(p, at)| match p.object {
            Object::Pin(pin) => Some((pin, (*at, p.span))),
            Object::Copper(_) => None,
        })
        .collect();
    let mut junction_of: BTreeMap<usize, usize> = BTreeMap::new();
    let mut junctions: Vec<Junction> = Vec::new();
    for (index, key) in order.iter().enumerate() {
        let root = sets.root(index);
        let at = *junction_of.entry(root).or_insert_with(|| {
            let (at, span) = match *key {
                Key::Pad(pin) => pad_at.get(&pin).copied().unwrap_or(([0, 0], (0, 0))),
                Key::On(id, p) => (
                    p,
                    design
                        .board
                        .copper
                        .get(&id)
                        .map_or((0, 0), |c| layers.span_of(id, &c.shape)),
                ),
                Key::Via(id, layer) => (
                    design.board.copper.get(&id).map_or([0, 0], |c| c.at),
                    (layer, layer),
                ),
            };
            junctions.push(Junction {
                at,
                layers: span,
                pads: Vec::new(),
            });
            junctions.len() - 1
        });
        if let Key::Pad(pin) = *key {
            junctions[at].pads.push(pin);
        }
    }
    let mut node = |k: Key| -> Result<usize> {
        let index = *keys.get(&k).ok_or("a cut was not numbered")?;
        let root = sets.root(index);
        junction_of.get(&root).copied().ok_or_else(|| "a node was not numbered".into())
    };

    let stack = layers.names.len().saturating_sub(1).max(1) as f64;
    let mut branches: Vec<Branch> = Vec::new();
    for (&id, c) in design.board.copper.iter().filter(|(_, c)| c.net == net) {
        let span = layers.span_of(id, &c.shape);
        match &c.shape {
            Shape::Track { end, width, .. } => {
                let (a, b) = (c.at, *end);
                let whole = gap(a, b);
                if whole == 0.0 {
                    continue;
                }
                let along = |p: &Point| {
                    ((p[0] - a[0]) as f64 * (b[0] - a[0]) as f64
                        + (p[1] - a[1]) as f64 * (b[1] - a[1]) as f64)
                        / (whole * whole)
                };
                let mut points: Vec<Point> =
                    cuts.get(&id).map(|s| s.iter().copied().collect()).unwrap_or_default();
                points.sort_by(|p, q| along(p).total_cmp(&along(q)));
                points.dedup();
                let thickness = physical.copper_nm[span.0.min(physical.copper_nm.len() - 1)];
                let mut made = Vec::new();
                for pair in points.windows(2) {
                    let (from, to) = (pair[0], pair[1]);
                    let length = gap(from, to);
                    let (na, nb) = (node(Key::On(id, from))?, node(Key::On(id, to))?);
                    if length == 0.0 || na == nb {
                        continue;
                    }
                    let length_m = length * NM;
                    made.push(Branch {
                        copper: id,
                        uuid: c.uuid.clone(),
                        item: Item::Track,
                        piece: 0,
                        pieces: 0,
                        a: na,
                        b: nb,
                        from,
                        to,
                        layers: span,
                        length_m,
                        share: length / whole,
                        ohms: rho * length_m / (*width as f64 * NM * thickness as f64 * NM),
                    });
                }
                let count = made.len();
                for (k, mut branch) in made.into_iter().enumerate() {
                    branch.piece = k + 1;
                    branch.pieces = count;
                    branches.push(branch);
                }
            }
            Shape::Via { drill, .. } => {
                let met: Vec<usize> = via_layers
                    .get(&id)
                    .map(|s| s.iter().copied().collect())
                    .unwrap_or_default();
                let area = barrel_area(*drill as f64 * NM, physical.plating_nm as f64 * NM);
                let own = (span.1.saturating_sub(span.0)).max(1) as f64;
                let mut made = Vec::new();
                for pair in met.windows(2) {
                    let (top, bottom) = (pair[0], pair[1]);
                    let (na, nb) = (node(Key::Via(id, top))?, node(Key::Via(id, bottom))?);
                    if na == nb {
                        continue;
                    }
                    let length_m =
                        physical.board_nm as f64 * NM * (bottom - top) as f64 / stack;
                    made.push(Branch {
                        copper: id,
                        uuid: c.uuid.clone(),
                        item: Item::Via,
                        piece: 0,
                        pieces: 0,
                        a: na,
                        b: nb,
                        from: c.at,
                        to: c.at,
                        layers: (top, bottom),
                        length_m,
                        share: (bottom - top) as f64 / own,
                        ohms: rho * length_m / area,
                    });
                }
                let count = made.len();
                for (k, mut branch) in made.into_iter().enumerate() {
                    branch.piece = k + 1;
                    branch.pieces = count;
                    branches.push(branch);
                }
            }
            Shape::Region { .. } => {}
        }
    }
    if branches.len() > MAX_PIECES {
        return Err("net exceeds the extraction budget".into());
    }
    Ok(Extraction {
        net,
        resistivity_ohm_m: rho,
        junctions,
        branches,
    })
}

impl Extraction {
    pub fn node_of(&self, pin: Pin) -> Option<usize> {
        self.junctions.iter().position(|j| j.pads.contains(&pin))
    }

    fn reach(&self, start: usize) -> BTreeSet<usize> {
        let mut seen = BTreeSet::from([start]);
        let mut pending = vec![start];
        while let Some(at) = pending.pop() {
            for b in &self.branches {
                let next = if b.a == at {
                    b.b
                } else if b.b == at {
                    b.a
                } else {
                    continue;
                };
                if seen.insert(next) {
                    pending.push(next);
                }
            }
        }
        seen
    }

    pub fn between(&self, from: Pin, to: Pin, amps: f64) -> Result<PathCalculation> {
        if !(amps.is_finite() && amps > 0.0) {
            return Err("a path is calculated at a positive current".into());
        }
        let a = self.node_of(from).ok_or("the first pad is not on this net")?;
        let b = self.node_of(to).ok_or("the second pad is not on this net")?;
        if a == b {
            return Err("the two pads stand at one node: no copper lies between them".into());
        }
        let joined = self.reach(a);
        if !joined.contains(&b) {
            return Err("the net's copper does not join the two pads: it is open between them".into());
        }
        let node = |j: usize| j as Node;
        let mut elements = vec![Element {
            id: 1,
            a: node(b),
            b: node(a),
            model: Model::Current { amps },
        }];
        let mut ids: Vec<(usize, ElementId)> = Vec::new();
        for (index, branch) in self.branches.iter().enumerate() {
            if !joined.contains(&branch.a) {
                continue;
            }
            let id = elements.len() as ElementId + 1;
            ids.push((index, id));
            elements.push(Element {
                id,
                a: node(branch.a),
                b: node(branch.b),
                model: Model::Resistor { ohms: branch.ohms },
            });
        }
        let groups = lince_network_solver::groups(1, 1, &elements, &[node(b)])
            .map_err(|e| format!("the path does not solve: {e:?}"))?;
        let group = match groups.as_slice() {
            [one] => one,
            _ => return Err("the path's copper does not solve as one network".into()),
        };
        let read = |e: lince_network_solver::Error| format!("the solved path does not read: {e:?}");
        let volts = group.volts(node(a)).map_err(read)? - group.volts(node(b)).map_err(read)?;
        let mut flows: Vec<(f64, Flow)> = Vec::new();
        for (index, id) in ids {
            let branch_amps = group.amps(id).map_err(read)?;
            if branch_amps.abs() <= 1e-9 * amps {
                continue;
            }
            let branch = &self.branches[index];
            let high = group
                .volts(node(branch.a))
                .map_err(read)?
                .max(group.volts(node(branch.b)).map_err(read)?);
            flows.push((
                high,
                Flow {
                    branch: index,
                    amps: branch_amps,
                    watts: group.watts(id).map_err(read)?,
                },
            ));
        }
        flows.sort_by(|x, y| y.0.total_cmp(&x.0));
        let flows: Vec<Flow> = flows.into_iter().map(|(_, f)| f).collect();
        let series = flows
            .iter()
            .all(|f| (f.amps.abs() - amps).abs() <= 1e-6 * amps);
        Ok(PathCalculation {
            from,
            to,
            amps,
            volts,
            ohms: volts / amps,
            watts: flows.iter().map(|f| f.watts).sum(),
            flows,
            series,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad::board::BoardFile;
    use crate::kicad::layout::{self, Layout};
    use crate::{Copper, Side};
    use std::f64::consts::PI;

    const TEE: &[u8] = include_bytes!("../../tests/fixtures/power-tee.kicad_pcb");

    fn tee() -> Layout {
        let file = BoardFile::parse("power-tee.kicad_pcb", TEE).expect("the board reads");
        layout::copper(&file).expect("its copper reads")
    }

    fn net(l: &Layout, name: &str) -> Id {
        l.design
            .nets
            .iter()
            .find(|(_, n)| n.name == name)
            .map(|(id, _)| *id)
            .expect("the net")
    }

    fn pad(l: &Layout, reference: &str, number: &str) -> Pin {
        for (&instance, inst) in &l.design.instances {
            if inst.label != reference {
                continue;
            }
            for (&terminal, t) in &l.design.parts[&inst.part].terminals {
                if t.pad == number {
                    return Pin { instance, terminal };
                }
            }
        }
        panic!("no pad {reference}.{number}");
    }

    fn physical(celsius: f64) -> Physical {
        Physical {
            copper_nm: vec![70_000, 70_000],
            board_nm: 1_600_000,
            plating_nm: 25_000,
            material: Material::ANNEALED_COPPER,
            celsius,
        }
    }

    fn track(rho: f64, length_mm: f64, width_mm: f64) -> f64 {
        rho * length_mm * 1e-3 / (width_mm * 1e-3 * 70e-6)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-12 + 1e-9 * b.abs()
    }

    #[test]
    fn a_branched_net_is_split_at_its_junctions_and_solved_between_two_pads() {
        let l = tee();
        let rho = 1.724e-8;
        let vin = extract(&l.design, &l.layers, net(&l, "VIN"), &physical(20.0)).unwrap();
        assert_eq!(vin.branches.len(), 3, "the trunk cut at the T, and the branch");
        let mut lengths: Vec<f64> = vin.branches.iter().map(|b| b.length_m).collect();
        lengths.sort_by(f64::total_cmp);
        assert!(close(lengths[0], 0.010) && close(lengths[1], 0.020) && close(lengths[2], 0.020));
        let tee_node = vin
            .junctions
            .iter()
            .position(|j| j.at == [25_000_000, 5_000_000])
            .expect("the T is a node");
        let at_tee = vin
            .branches
            .iter()
            .filter(|b| b.a == tee_node || b.b == tee_node)
            .count();
        assert_eq!(at_tee, 3);
        assert!(vin.branches.iter().filter(|b| b.pieces == 2).all(|b| close(b.share, 0.5)));

        let (j1, u1, u2) = (pad(&l, "J1", "1"), pad(&l, "U1", "1"), pad(&l, "U2", "1"));
        let to_u2 = vin.between(j1, u2, 1.0).unwrap();
        assert!(close(to_u2.ohms, 2.0 * track(rho, 20.0, 0.5)), "{}", to_u2.ohms);
        assert!(to_u2.series);
        assert_eq!(to_u2.flows.len(), 2, "the branch to U1 carries nothing");
        assert!(close(to_u2.watts, to_u2.ohms));
        let to_u1 = vin.between(j1, u1, 2.0).unwrap();
        let r = track(rho, 20.0, 0.5) + track(rho, 10.0, 0.3);
        assert!(close(to_u1.ohms, r) && close(to_u1.volts, 2.0 * r) && close(to_u1.watts, 4.0 * r));

        let hot = rho * (1.0 + 0.00393 * 50.0);
        let gnd = extract(&l.design, &l.layers, net(&l, "GND"), &physical(70.0)).unwrap();
        assert_eq!(gnd.branches.len(), 7, "five track pieces and two barrels");
        assert!(close(gnd.resistivity_ohm_m, hot));
        let via = hot * 1.6e-3 / (PI * 25e-6 * (0.4e-3 - 25e-6));
        let back = gnd
            .between(pad(&l, "U1", "2"), pad(&l, "J1", "2"), 0.5)
            .unwrap();
        let expected =
            track(hot, 4.0, 0.25) + via + track(hot, 2.0, 0.25) + track(hot, 20.0, 0.5);
        assert!(close(back.ohms, expected), "{} against {expected}", back.ohms);
        assert!(back.series);
        assert_eq!(back.flows.len(), 4);
        let losses = back.losses(&gnd);
        assert_eq!(losses[0].0, [25_000_000, 19_000_000], "nearest U1.2 first");
        assert!(close(losses[0].3, 0.25 * track(hot, 4.0, 0.25)));
        assert!(losses.iter().any(|l| l.2 == (0, 1) && close(l.3, 0.25 * via)));

        let mut looped = l.clone();
        let next = looped.design.board.copper.keys().max().copied().unwrap_or(0) + 1;
        let vin_id = net(&l, "VIN");
        for (id, from, to) in [
            (next, [5_000_000, 5_000_000], [5_000_000, 8_000_000]),
            (next + 1, [5_000_000, 8_000_000], [25_000_000, 8_000_000]),
        ] {
            looped.design.board.copper.insert(
                id,
                Copper {
                    net: vin_id,
                    at: from,
                    shape: Shape::Track {
                        end: to,
                        width: 500_000,
                        side: Side::Top,
                    },
                    uuid: Some(format!("added-{id}")),
                },
            );
        }
        let x = extract(&looped.design, &looped.layers, vin_id, &physical(20.0)).unwrap();
        let divided = x.between(j1, u1, 1.0).unwrap();
        let first = track(rho, 20.0, 0.5) + track(rho, 3.0, 0.3);
        let second = track(rho, 3.0, 0.5) + track(rho, 20.0, 0.5);
        let parallel = 1.0 / (1.0 / first + 1.0 / second) + track(rho, 7.0, 0.3);
        assert!(close(divided.ohms, parallel), "{} against {parallel}", divided.ohms);
        assert!(!divided.series, "the current divides between two routes");

        let mut open = l.clone();
        open.design.board.copper.retain(|_, c| {
            c.uuid.as_deref() != Some("c0ffee00-0000-4000-8000-000000000151")
        });
        let x = extract(&open.design, &open.layers, vin_id, &physical(20.0)).unwrap();
        let why = x.between(j1, u1, 1.0).unwrap_err();
        assert!(why.contains("open between them"), "{why}");
        let mut poured = l.clone();
        poured.design.board.copper.insert(
            next,
            Copper {
                net: net(&l, "GND"),
                at: [1_000_000, 1_000_000],
                shape: Shape::Region {
                    outline: vec![[0, 0], [2_000_000, 0], [2_000_000, 2_000_000]],
                    side: Side::Bottom,
                },
                uuid: Some("pour".to_owned()),
            },
        );
        let why = extract(&poured.design, &poured.layers, net(&l, "GND"), &physical(20.0))
            .unwrap_err();
        assert!(why.contains("(pour) carries net GND"), "{why}");
        assert!(Material::ANNEALED_COPPER.at(-300.0).is_err());
    }
}
