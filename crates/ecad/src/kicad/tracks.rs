use crate::kicad::board::{BoardFile, ItemRef, PadRef, Piece, Segment, Shape};
use crate::kicad::edit::{Change, Edit, Target};
use crate::kicad::frame::{self, Contour};
use crate::kicad::new_board::{MAX_TRACK, MIN_TRACK, VIA};
use crate::kicad::pour;
use crate::kicad::{Identities, nm_to_mm, rotate};
use crate::{Point, Result};
use std::collections::{BTreeMap, BTreeSet};

pub const SNAP_RADIUS: i64 = 250_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    pub clearance: i64,
    pub edge: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Track,
    Route,
}

impl Scope {
    pub fn parse(text: &str) -> Result<Self> {
        match text.trim() {
            "track" | "" => Ok(Self::Track),
            "route" => Ok(Self::Route),
            other => Err(format!("the scope {other:?} is track or route")),
        }
    }
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn mm(p: Point) -> String {
    format!("({}, {}) mm", nm_to_mm(p[0]), nm_to_mm(p[1]))
}

fn length(a: Point, b: Point) -> f64 {
    ((b[0] - a[0]) as f64).hypot((b[1] - a[1]) as f64)
}

pub fn pad_label(board: &BoardFile, pad: &PadRef) -> String {
    let reference = board
        .placement(&pad.footprint)
        .and_then(|p| p.reference())
        .unwrap_or("?");
    format!("{reference}.{}", pad.pad)
}

pub fn land_at(board: &BoardFile, pad: &PadRef) -> Option<Point> {
    let placement = board.placement(&pad.footprint)?;
    let p = placement.footprint.pad(&pad.pad)?;
    let offset = p.drill.map_or([0, 0], |d| rotate(d.offset, p.rotation_mdeg));
    Some(add(placement.pad_at(p), offset))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub net: String,
    pub from: PadRef,
    pub to: PadRef,
    pub ends: [Point; 2],
}

fn pads_by_net(board: &BoardFile) -> BTreeMap<String, Vec<(PadRef, Point)>> {
    let mut out: BTreeMap<String, Vec<(PadRef, Point)>> = BTreeMap::new();
    for placement in board.placements() {
        for pad in &placement.footprint.pads {
            if !pad.kind.conducts() || pad.number.is_empty() {
                continue;
            }
            let Some(net) = placement.nets.get(&pad.number).filter(|n| !n.is_empty()) else {
                continue;
            };
            let reference = PadRef {
                footprint: placement.uuid.clone(),
                pad: pad.number.clone(),
            };
            if let Some(at) = land_at(board, &reference) {
                out.entry(net.clone()).or_default().push((reference, at));
            }
        }
    }
    out
}

pub fn remaining(board: &BoardFile) -> Result<Vec<Connection>> {
    let islands = board.islands()?;
    let mut island_of: BTreeMap<PadRef, usize> = BTreeMap::new();
    for (k, island) in islands.iter().enumerate() {
        for pad in &island.pads {
            island_of.insert(pad.clone(), k);
        }
    }
    let mut out = Vec::new();
    for (net, pads) in pads_by_net(board) {
        let mut groups: BTreeMap<usize, Vec<(PadRef, Point)>> = BTreeMap::new();
        for (k, (pad, at)) in pads.into_iter().enumerate() {
            let group = island_of.get(&pad).copied().unwrap_or(islands.len() + k);
            groups.entry(group).or_default().push((pad, at));
        }
        let groups: Vec<Vec<(PadRef, Point)>> = groups.into_values().collect();
        if groups.len() < 2 {
            continue;
        }
        let nearest = |a: &[(PadRef, Point)], b: &[(PadRef, Point)]| {
            let mut best: Option<(i128, usize, usize)> = None;
            for (i, (_, p)) in a.iter().enumerate() {
                for (j, (_, q)) in b.iter().enumerate() {
                    let dx = i128::from(p[0] - q[0]);
                    let dy = i128::from(p[1] - q[1]);
                    let d = dx * dx + dy * dy;
                    if best.is_none_or(|(b, _, _)| d < b) {
                        best = Some((d, i, j));
                    }
                }
            }
            best
        };
        let mut joined = vec![false; groups.len()];
        joined[0] = true;
        for _ in 1..groups.len() {
            let mut best: Option<(i128, usize, usize, usize, usize)> = None;
            for (g, a) in groups.iter().enumerate().filter(|(g, _)| joined[*g]) {
                for (h, b) in groups.iter().enumerate().filter(|(h, _)| !joined[*h]) {
                    if let Some((d, i, j)) = nearest(a, b)
                        && best.is_none_or(|(e, ..)| d < e)
                    {
                        best = Some((d, g, i, h, j));
                    }
                }
            }
            let Some((_, g, i, h, j)) = best else { break };
            joined[h] = true;
            out.push(Connection {
                net: net.clone(),
                from: groups[g][i].0.clone(),
                to: groups[h][j].0.clone(),
                ends: [groups[g][i].1, groups[h][j].1],
            });
        }
    }
    Ok(out)
}

pub fn remaining_text(board: &BoardFile) -> String {
    match remaining(board) {
        Err(why) => format!("the copper cannot be read: {why}"),
        Ok(left) if left.is_empty() => "none: every net is joined in copper".to_owned(),
        Ok(left) => {
            let each: Vec<String> = left
                .iter()
                .map(|c| {
                    format!(
                        "{} {} – {} {} mm",
                        c.net,
                        pad_label(board, &c.from),
                        pad_label(board, &c.to),
                        nm_to_mm(length(c.ends[0], c.ends[1]).round() as i64)
                    )
                })
                .collect();
            format!("{} left · {}", left.len(), each.join(" · "))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapped {
    pub at: Point,
    pub by: String,
}

pub fn snap(board: &BoardFile, at: Point, layer: Option<&str>, grid: i64) -> Result<Snapped> {
    let copper = board.copper_layers();
    let on = |layers: &BTreeSet<String>| layer.is_none_or(|l| layers.contains(l));
    let probe = Shape::Disc {
        center: at,
        radius: 0,
    };
    let mut best: Option<(f64, Point, String)> = None;
    fn offer(best: &mut Option<(f64, Point, String)>, d: f64, p: Point, by: String) {
        if best.as_ref().is_none_or(|(e, ..)| d < *e) {
            *best = Some((d, p, by));
        }
    }
    for piece in board.pieces(&copper)? {
        if !on(&piece.layers) {
            continue;
        }
        if let ItemRef::Pad(pad) = &piece.item
            && let Some(centre) = land_at(board, pad)
        {
            let d = length(at, centre);
            if piece.shapes.iter().any(|s| s.touches(&probe)) || d <= SNAP_RADIUS as f64 {
                offer(&mut best, d, centre, pad_label(board, pad));
            }
        }
    }
    if best.is_none() {
        for via in board.vias() {
            let d = length(at, via.at);
            if d <= (via.size / 2) as f64 {
                offer(
                    &mut best,
                    d,
                    via.at,
                    format!("the {} via", via.net.as_deref().unwrap_or("unnamed")),
                );
            }
        }
    }
    if best.is_none() {
        for s in board.segments().iter().filter(|s| layer.is_none_or(|l| s.layer == l)) {
            for end in [s.start, s.end] {
                let d = length(at, end);
                if d <= SNAP_RADIUS as f64 {
                    offer(
                        &mut best,
                        d,
                        end,
                        format!("the end of a {} track", s.net.as_deref().unwrap_or("unnamed")),
                    );
                }
            }
        }
    }
    if let Some((_, p, by)) = best {
        return Ok(Snapped { at: p, by });
    }
    if grid <= 0 {
        return Err("the snap grid is wider than zero".to_owned());
    }
    let round = |v: i64| (v as f64 / grid as f64).round() as i64 * grid;
    Ok(Snapped {
        at: [round(at[0]), round(at[1])],
        by: format!("the {} mm grid", nm_to_mm(grid)),
    })
}

pub fn copper_at(board: &BoardFile, at: Point, layer: Option<&str>) -> Result<ItemRef> {
    let probe = Shape::Disc {
        center: at,
        radius: 0,
    };
    if let Some(v) = board.vias().iter().find(|v| {
        (Shape::Disc {
            center: v.at,
            radius: v.size / 2,
        })
        .touches(&probe)
    }) {
        return Ok(ItemRef::Via(v.uuid.clone()));
    }
    let copper = board.copper_layers();
    for name in copper.iter().filter(|l| layer.is_none_or(|n| n == l.as_str())) {
        if let Some(s) = board
            .segments()
            .iter()
            .find(|s| &s.layer == name && capsule(s).touches(&probe))
        {
            return Ok(ItemRef::Segment(s.uuid.clone()));
        }
        if let Some(a) = board.arcs().iter().find(|a| {
            &a.layer == name
                && (Shape::Capsule {
                    a: a.start,
                    b: a.end,
                    radius: a.width / 2,
                })
                .touches(&probe)
        }) {
            return Ok(ItemRef::Arc(a.uuid.clone()));
        }
    }
    Err(format!(
        "no track or via at {}{}",
        mm(at),
        layer.map_or(String::new(), |l| format!(" on {l}"))
    ))
}

fn capsule(s: &Segment) -> Shape {
    Shape::Capsule {
        a: s.start,
        b: s.end,
        radius: s.width / 2,
    }
}

fn item_of(board: &BoardFile, uuid: &str) -> Result<(ItemRef, Option<String>, bool, String)> {
    if let Some(s) = board.segments().iter().find(|s| s.uuid == uuid) {
        return Ok((
            ItemRef::Segment(uuid.to_owned()),
            s.net.clone(),
            s.locked,
            format!(
                "the {} track from {} to {} on {}",
                s.net.as_deref().unwrap_or("unnamed"),
                mm(s.start),
                mm(s.end),
                s.layer
            ),
        ));
    }
    if let Some(v) = board.vias().iter().find(|v| v.uuid == uuid) {
        return Ok((
            ItemRef::Via(uuid.to_owned()),
            v.net.clone(),
            v.locked,
            format!(
                "the {} via at {}",
                v.net.as_deref().unwrap_or("unnamed"),
                mm(v.at)
            ),
        ));
    }
    if let Some(a) = board.arcs().iter().find(|a| a.uuid == uuid) {
        return Ok((
            ItemRef::Arc(uuid.to_owned()),
            a.net.clone(),
            a.locked,
            format!(
                "the {} arc from {} to {} on {}",
                a.net.as_deref().unwrap_or("unnamed"),
                mm(a.start),
                mm(a.end),
                a.layer
            ),
        ));
    }
    Err(format!("the board has no track or via {uuid}"))
}

pub fn named(board: &BoardFile, uuid: &str) -> String {
    item_of(board, uuid).map_or_else(|why| why, |(.., words)| words)
}

fn describe(board: &BoardFile, item: &ItemRef) -> String {
    match item {
        ItemRef::Pad(pad) => format!("pad {}", pad_label(board, pad)),
        ItemRef::Segment(u) | ItemRef::Via(u) | ItemRef::Arc(u) => {
            item_of(board, u).map_or_else(|_| format!("item {u}"), |(.., words)| words)
        }
        ItemRef::Zone(u, layer) => format!("the fill of zone {u} on {layer}"),
    }
}

fn scoped(board: &BoardFile, uuid: &str, scope: Scope) -> Result<Vec<ItemRef>> {
    let (item, ..) = item_of(board, uuid)?;
    match scope {
        Scope::Track => Ok(vec![item]),
        Scope::Route => {
            let island = board
                .islands()?
                .into_iter()
                .find(|i| i.items.contains(&item))
                .ok_or_else(|| format!("{} lies on no copper", describe(board, &item)))?;
            Ok(island
                .items
                .into_iter()
                .filter(|i| matches!(i, ItemRef::Segment(_) | ItemRef::Via(_) | ItemRef::Arc(_)))
                .collect())
        }
    }
}

fn uuid_of(item: &ItemRef) -> &str {
    match item {
        ItemRef::Segment(u) | ItemRef::Via(u) | ItemRef::Arc(u) | ItemRef::Zone(u, _) => u,
        ItemRef::Pad(p) => &p.pad,
    }
}

fn target_of(item: &ItemRef) -> Target {
    match item {
        ItemRef::Via(u) => Target::Via { uuid: u.clone() },
        other => Target::Segment {
            uuid: uuid_of(other).to_owned(),
        },
    }
}

pub fn set_locked(
    board: &BoardFile,
    file: &str,
    uuid: &str,
    scope: Scope,
    locked: bool,
) -> Result<Vec<Edit>> {
    let mut edits = Vec::new();
    for item in scoped(board, uuid, scope)? {
        let (_, _, now, _) = item_of(board, uuid_of(&item))?;
        if now != locked {
            edits.push(Edit {
                file: file.to_owned(),
                target: target_of(&item),
                change: Change::SetLocked { locked },
            });
        }
    }
    if edits.is_empty() {
        return Err(format!(
            "{} is already {}",
            describe(board, &item_of(board, uuid)?.0),
            if locked { "locked" } else { "unlocked" }
        ));
    }
    Ok(edits)
}

pub fn remove(
    board: &BoardFile,
    file: &str,
    uuid: &str,
    scope: Scope,
    rules: Rules,
) -> Result<(Vec<Edit>, usize)> {
    let items = scoped(board, uuid, scope)?;
    let mut edits = Vec::new();
    for item in &items {
        let (_, _, locked, words) = item_of(board, uuid_of(item))?;
        if locked {
            return Err(format!("{words} is locked; unlock it first"));
        }
        edits.push(Edit {
            file: file.to_owned(),
            target: target_of(item),
            change: match item {
                ItemRef::Via(_) => Change::RemoveVia,
                _ => Change::RemoveSegment,
            },
        });
    }
    let count = edits.len();
    Ok((pour::with_refill(board, file, edits, rules.edge)?, count))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Blocker {
    name: String,
    push: Option<String>,
}

struct Scene<'a> {
    board: &'a BoardFile,
    copper: Vec<String>,
    pieces: Vec<Piece>,
    holes: Vec<(String, Shape)>,
    edges: Vec<(Point, Point)>,
    outline: (Contour, Vec<Contour>),
    rules: Rules,
}

#[derive(Clone, Debug)]
struct Laid {
    shape: Shape,
    layers: Vec<String>,
    net: String,
    via: bool,
}

impl<'a> Scene<'a> {
    fn new(board: &'a BoardFile, rules: Rules) -> Result<Self> {
        let copper = board.copper_layers();
        Ok(Self {
            board,
            pieces: board.pieces(&copper)?,
            copper,
            holes: pour::unplated_holes(board),
            edges: pour::edges(board)?,
            outline: frame::outline(board)?,
            rules,
        })
    }

    fn on_board(&self, p: Point) -> bool {
        self.outline.0.contains(p) && !self.outline.1.iter().any(|c| c.contains(p))
    }

    fn blockers(&self, laid: &Laid, skip: &BTreeSet<ItemRef>) -> Vec<Blocker> {
        let mut out = Vec::new();
        let named = |name: String| Blocker { name, push: None };
        let points: Vec<Point> = match &laid.shape {
            Shape::Disc { center, .. } => vec![*center],
            Shape::Capsule { a, b, .. } => vec![*a, *b],
            Shape::Polygon { points } => points.clone(),
        };
        if let Some(p) = points.iter().find(|p| !self.on_board(**p)) {
            out.push(named(format!("the board outline, which {} lies outside", mm(*p))));
            return out;
        }
        if self.edges.iter().any(|&(a, b)| {
            Shape::Capsule { a, b, radius: 0 }.within(&laid.shape, self.rules.edge)
        }) {
            out.push(named(format!(
                "the board edge, nearer than {} mm",
                nm_to_mm(self.rules.edge)
            )));
        }
        for (name, hole) in &self.holes {
            if hole.within(&laid.shape, self.rules.clearance) {
                out.push(named(name.clone()));
            }
        }
        for layer in &laid.layers {
            let forbidden = pour::keepouts(self.board, layer, |k| {
                if laid.via { k.vias } else { k.tracks }
            });
            for (name, area) in forbidden {
                if area.touches(&laid.shape) {
                    out.push(named(format!(
                        "{name}, which forbids {} on {layer}",
                        if laid.via { "vias" } else { "tracks" }
                    )));
                }
            }
        }
        for piece in &self.pieces {
            if matches!(piece.item, ItemRef::Zone(..))
                || skip.contains(&piece.item)
                || piece.net.as_deref() == Some(laid.net.as_str())
                || !laid.layers.iter().any(|l| piece.layers.contains(l))
            {
                continue;
            }
            if piece
                .shapes
                .iter()
                .any(|s| s.within(&laid.shape, self.rules.clearance))
            {
                let push = match &piece.item {
                    ItemRef::Segment(u) => self
                        .board
                        .segments()
                        .iter()
                        .find(|s| &s.uuid == u && !s.locked)
                        .map(|s| s.uuid.clone()),
                    _ => None,
                };
                let mut name = describe(self.board, &piece.item);
                if matches!(piece.item, ItemRef::Segment(_)) && push.is_none() {
                    name.push_str(", which is locked");
                }
                out.push(Blocker { name, push });
            }
        }
        out
    }

    fn anchored(&self, p: Point, layer: &str, net: &str) -> bool {
        let probe = Shape::Disc {
            center: p,
            radius: 0,
        };
        self.pieces.iter().any(|piece| {
            matches!(piece.item, ItemRef::Pad(_) | ItemRef::Via(_))
                && piece.net.as_deref() == Some(net)
                && piece.layers.contains(layer)
                && piece.shapes.iter().any(|s| s.touches(&probe))
        })
    }

    fn on_pad(&self, p: Point, layer: &str, net: &str) -> bool {
        let probe = Shape::Disc {
            center: p,
            radius: 0,
        };
        self.pieces.iter().any(|piece| {
            matches!(piece.item, ItemRef::Pad(_))
                && piece.net.as_deref() == Some(net)
                && piece.layers.contains(layer)
                && piece.shapes.iter().any(|s| s.touches(&probe))
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NewTrack {
    ends: [Point; 2],
    width: i64,
    layer: String,
    net: String,
}

#[derive(Clone, Debug, Default)]
struct Plan {
    moves: BTreeMap<String, [Point; 2]>,
    via_moves: BTreeMap<String, Point>,
    tracks: Vec<NewTrack>,
    vias: Vec<(Point, String)>,
}

impl Plan {
    fn laid(&self, board: &BoardFile, copper: &[String]) -> (Vec<Laid>, BTreeSet<ItemRef>) {
        let mut out = Vec::new();
        let mut skip = BTreeSet::new();
        for (uuid, ends) in &self.moves {
            if let Some(s) = board.segments().iter().find(|s| &s.uuid == uuid) {
                skip.insert(ItemRef::Segment(uuid.clone()));
                out.push(Laid {
                    shape: Shape::Capsule {
                        a: ends[0],
                        b: ends[1],
                        radius: s.width / 2,
                    },
                    layers: vec![s.layer.clone()],
                    net: s.net.clone().unwrap_or_default(),
                    via: false,
                });
            }
        }
        for (uuid, at) in &self.via_moves {
            if let Some(v) = board.vias().iter().find(|v| &v.uuid == uuid) {
                skip.insert(ItemRef::Via(uuid.clone()));
                out.push(Laid {
                    shape: Shape::Disc {
                        center: *at,
                        radius: v.size / 2,
                    },
                    layers: board.via_span(v, copper).map_or_else(
                        |_| copper.to_vec(),
                        |span| span.into_iter().collect(),
                    ),
                    net: v.net.clone().unwrap_or_default(),
                    via: true,
                });
            }
        }
        for t in &self.tracks {
            out.push(Laid {
                shape: Shape::Capsule {
                    a: t.ends[0],
                    b: t.ends[1],
                    radius: t.width / 2,
                },
                layers: vec![t.layer.clone()],
                net: t.net.clone(),
                via: false,
            });
        }
        for (at, net) in &self.vias {
            out.push(Laid {
                shape: Shape::Disc {
                    center: *at,
                    radius: VIA[0] / 2,
                },
                layers: copper.to_vec(),
                net: net.clone(),
                via: true,
            });
        }
        (out, skip)
    }

    fn edits(&self, board: &BoardFile, file: &str, ids: &mut Identities) -> Vec<Edit> {
        let copper = board.copper_layers();
        let mut out = Vec::new();
        for (uuid, [start, end]) in &self.moves {
            out.push(Edit {
                file: file.to_owned(),
                target: Target::Segment { uuid: uuid.clone() },
                change: Change::MoveSegment {
                    start: *start,
                    end: *end,
                },
            });
        }
        for (uuid, to) in &self.via_moves {
            out.push(Edit {
                file: file.to_owned(),
                target: Target::Via { uuid: uuid.clone() },
                change: Change::MoveVia { to: *to },
            });
        }
        for t in &self.tracks {
            if t.ends[0] == t.ends[1] {
                continue;
            }
            out.push(Edit {
                file: file.to_owned(),
                target: Target::Root,
                change: Change::AddSegment {
                    start: t.ends[0],
                    end: t.ends[1],
                    width: t.width,
                    layer: t.layer.clone(),
                    net: Some(t.net.clone()),
                    uuid: ids.next(),
                },
            });
        }
        for (at, net) in &self.vias {
            out.push(Edit {
                file: file.to_owned(),
                target: Target::Root,
                change: Change::AddVia {
                    at: *at,
                    size: VIA[0],
                    drill: VIA[1],
                    layers: (
                        copper.first().cloned().unwrap_or_default(),
                        copper.last().cloned().unwrap_or_default(),
                    ),
                    net: Some(net.clone()),
                    uuid: ids.next(),
                },
            });
        }
        out
    }
}

fn closest(a1: Point, b1: Point, a2: Point, b2: Point) -> (f64, [f64; 2], [f64; 2]) {
    let f = |p: Point| [p[0] as f64, p[1] as f64];
    let on = |p: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        let d = [b[0] - a[0], b[1] - a[1]];
        let len2 = d[0] * d[0] + d[1] * d[1];
        let t = if len2 == 0.0 {
            0.0
        } else {
            (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len2).clamp(0.0, 1.0)
        };
        [a[0] + t * d[0], a[1] + t * d[1]]
    };
    let dist = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]);
    let (a1, b1, a2, b2) = (f(a1), f(b1), f(a2), f(b2));
    let mut best = (f64::MAX, a1, a2);
    for (p, a, b, first) in [
        (a1, a2, b2, true),
        (b1, a2, b2, true),
        (a2, a1, b1, false),
        (b2, a1, b1, false),
    ] {
        let q = on(p, a, b);
        let d = dist(p, q);
        if d < best.0 {
            best = if first { (d, p, q) } else { (d, q, p) };
        }
    }
    best
}

fn round(shape: &Shape) -> Option<(Point, Point, i64)> {
    match shape {
        Shape::Disc { center, radius } => Some((*center, *center, *radius)),
        Shape::Capsule { a, b, radius } => Some((*a, *b, *radius)),
        Shape::Polygon { .. } => None,
    }
}

fn shift_away(s: &Segment, against: &Shape, gap: i64, words: &str) -> Result<Point> {
    let (a, b, r) = round(against).ok_or_else(|| format!("{words} cannot be pushed off a polygon"))?;
    let (d, on_us, on_it) = closest(a, b, s.start, s.end);
    let crossing = Shape::Capsule {
        a,
        b,
        radius: 0,
    }
    .touches(&Shape::Capsule {
        a: s.start,
        b: s.end,
        radius: 0,
    });
    if crossing || d < 1.0 {
        return Err(format!("{words} crosses it, so it cannot be pushed aside"));
    }
    let dir = [(s.end[0] - s.start[0]) as f64, (s.end[1] - s.start[1]) as f64];
    let len = dir[0].hypot(dir[1]);
    let away = [on_it[0] - on_us[0], on_it[1] - on_us[1]];
    let mut n = if len == 0.0 {
        [away[0] / d, away[1] / d]
    } else {
        [-dir[1] / len, dir[0] / len]
    };
    if n[0] * away[0] + n[1] * away[1] < 0.0 {
        n = [-n[0], -n[1]];
    }
    let need = (r + s.width / 2 + gap) as f64;
    let mut t = (need - d).max(0.0) + 2.0;
    for _ in 0..12 {
        let shift = [(n[0] * t).round() as i64, (n[1] * t).round() as i64];
        let moved = Shape::Capsule {
            a: add(s.start, shift),
            b: add(s.end, shift),
            radius: s.width / 2,
        };
        if !moved.within(against, gap) {
            return Ok(shift);
        }
        let (now, ..) = closest(a, b, add(s.start, shift), add(s.end, shift));
        t += (need - now).max(1_000.0);
    }
    Err(format!("{words} could not be pushed clear"))
}

fn push_aside(scene: &Scene, plan: &mut Plan) -> Result<Vec<String>> {
    let board = scene.board;
    let (ours, skip) = plan.laid(board, &scene.copper);
    let mut shifts: BTreeMap<String, Point> = BTreeMap::new();
    for laid in &ours {
        for blocker in scene.blockers(laid, &skip) {
            let Some(uuid) = blocker.push else {
                return Err(format!("{} stands in the way and is not pushed aside", blocker.name));
            };
            let s = board
                .segments()
                .iter()
                .find(|s| s.uuid == uuid)
                .ok_or_else(|| format!("the board lost track {uuid}"))?;
            let shift = shift_away(s, &laid.shape, scene.rules.clearance, &blocker.name)?;
            match shifts.get(&uuid).copied() {
                Some(seen)
                    if (i128::from(seen[0]) * i128::from(shift[0])
                        + i128::from(seen[1]) * i128::from(shift[1]))
                        <= 0 =>
                {
                    return Err(format!(
                        "{} is pressed from both sides, so it cannot be pushed aside",
                        blocker.name
                    ));
                }
                Some(seen)
                    if (seen[0] as f64).hypot(seen[1] as f64)
                        >= (shift[0] as f64).hypot(shift[1] as f64) => {}
                _ => {
                    shifts.insert(uuid, shift);
                }
            }
        }
    }
    let mut said = Vec::new();
    let mut pushed_moves: BTreeMap<String, [Point; 2]> = BTreeMap::new();
    let mut links: Vec<NewTrack> = Vec::new();
    for (uuid, d) in &shifts {
        let s = board.segments().iter().find(|s| &s.uuid == uuid).expect("found above");
        pushed_moves.insert(uuid.clone(), [add(s.start, *d), add(s.end, *d)]);
        said.push(format!(
            "pushed {} aside by {} mm",
            describe(board, &ItemRef::Segment(uuid.clone())),
            nm_to_mm(length([0, 0], *d).round() as i64)
        ));
    }
    for (uuid, d) in &shifts {
        let s = board.segments().iter().find(|s| &s.uuid == uuid).expect("found above");
        let net = s.net.clone().unwrap_or_default();
        for e in [s.start, s.end] {
            if scene.anchored(e, &s.layer, &net) {
                links.push(NewTrack {
                    ends: [e, add(e, *d)],
                    width: s.width,
                    layer: s.layer.clone(),
                    net: net.clone(),
                });
                continue;
            }
            for nb in board.segments().iter().filter(|o| {
                o.uuid != s.uuid && o.layer == s.layer && o.net == s.net && (o.start == e || o.end == e)
            }) {
                if let Some(d2) = shifts.get(&nb.uuid) {
                    if d2 != d && s.uuid < nb.uuid {
                        links.push(NewTrack {
                            ends: [add(e, *d), add(e, *d2)],
                            width: s.width.min(nb.width),
                            layer: s.layer.clone(),
                            net: net.clone(),
                        });
                    }
                    continue;
                }
                if nb.locked {
                    return Err(format!(
                        "{} is locked, so the track it joins cannot be pushed aside",
                        describe(board, &ItemRef::Segment(nb.uuid.clone()))
                    ));
                }
                let entry = pushed_moves
                    .entry(nb.uuid.clone())
                    .or_insert([nb.start, nb.end]);
                if nb.start == e {
                    entry[0] = add(e, *d);
                }
                if nb.end == e {
                    entry[1] = add(e, *d);
                }
            }
        }
    }
    if shifts.is_empty() {
        return Ok(said);
    }
    let pushed = Plan {
        moves: pushed_moves.clone(),
        tracks: links.clone(),
        ..Plan::default()
    };
    let (theirs, mut moved) = pushed.laid(board, &scene.copper);
    moved.extend(skip.iter().cloned());
    for laid in &theirs {
        if let Some(b) = scene.blockers(laid, &moved).first() {
            return Err(format!(
                "pushing aside would bring {} copper within clearance of {}",
                laid.net, b.name
            ));
        }
        for other in ours.iter().chain(theirs.iter()) {
            if other.net != laid.net
                && other.layers.iter().any(|l| laid.layers.contains(l))
                && other.shape.within(&laid.shape, scene.rules.clearance)
            {
                return Err(format!(
                    "pushing aside would bring {} copper within clearance of the {} copper",
                    laid.net, other.net
                ));
            }
        }
    }
    for (uuid, ends) in pushed_moves {
        plan.moves.insert(uuid, ends);
    }
    plan.tracks.extend(links);
    Ok(said)
}

fn settle(
    scene: &Scene,
    file: &str,
    mut plan: Plan,
    ids: &mut Identities,
) -> Result<(Vec<Edit>, Vec<String>)> {
    let said = push_aside(scene, &mut plan)?;
    let edits = plan.edits(scene.board, file, ids);
    Ok((
        pour::with_refill(scene.board, file, edits, scene.rules.edge)?,
        said,
    ))
}

fn check_width(width: i64) -> Result<()> {
    if (MIN_TRACK..=MAX_TRACK).contains(&width) {
        Ok(())
    } else {
        Err(format!(
            "a track is {} to {} mm wide",
            nm_to_mm(MIN_TRACK),
            nm_to_mm(MAX_TRACK)
        ))
    }
}

fn shapes_between(a: Point, b: Point) -> Vec<Vec<Point>> {
    let d = sub(b, a);
    let m = d[0].abs().min(d[1].abs());
    let diag = [d[0].signum() * m, d[1].signum() * m];
    let mut out = vec![vec![a, b]];
    for corner in [
        add(a, diag),
        sub(b, diag),
        [b[0], a[1]],
        [a[0], b[1]],
    ] {
        if corner != a && corner != b && !out.iter().any(|p| p.get(1) == Some(&corner)) {
            out.push(vec![a, corner, b]);
        }
    }
    out
}

fn connect(
    scene: &Scene,
    net: &str,
    (a, from_layers): (Point, &[String]),
    (b, to_layers): (Point, &[String]),
    width: i64,
    words: &str,
) -> Result<(Plan, Vec<String>)> {
    let mut candidates: Vec<(usize, f64, Plan)> = Vec::new();
    let track = |ends: [Point; 2], layer: &str| NewTrack {
        ends,
        width,
        layer: layer.to_owned(),
        net: net.to_owned(),
    };
    for layer in scene
        .copper
        .iter()
        .filter(|l| from_layers.contains(l) && to_layers.contains(l))
    {
        for path in shapes_between(a, b) {
            let total: f64 = path.windows(2).map(|w| length(w[0], w[1])).sum();
            let plan = Plan {
                tracks: path.windows(2).map(|w| track([w[0], w[1]], layer)).collect(),
                ..Plan::default()
            };
            candidates.push((0, total, plan));
        }
    }
    let mut stops: Vec<Point> = vec![[(a[0] + b[0]) / 2, (a[1] + b[1]) / 2]];
    for path in shapes_between(a, b).into_iter().skip(1) {
        stops.push(path[1]);
    }
    for first in from_layers {
        for last in to_layers.iter().filter(|l| *l != first) {
            for via in &stops {
                let plan = Plan {
                    tracks: vec![track([a, *via], first), track([*via, b], last)],
                    vias: vec![(*via, net.to_owned())],
                    ..Plan::default()
                };
                candidates.push((1, length(a, *via) + length(*via, b), plan));
            }
        }
    }
    if candidates.is_empty() {
        return Err(format!("{words}: the two pads share no copper layer and no via joins them"));
    }
    candidates.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)));
    let none = BTreeSet::new();
    for (_, _, plan) in &candidates {
        let (laid, _) = plan.laid(scene.board, &scene.copper);
        if laid.iter().all(|l| scene.blockers(l, &none).is_empty()) {
            return Ok((plan.clone(), Vec::new()));
        }
    }
    let mut first_refusal = None;
    for (_, _, plan) in &candidates {
        let mut pushed = plan.clone();
        match push_aside(scene, &mut pushed) {
            Ok(said) => return Ok((pushed, said)),
            Err(why) => {
                first_refusal.get_or_insert(why);
            }
        }
    }
    Err(format!(
        "{words}: no clear path; the shortest one is refused because {}",
        first_refusal.unwrap_or_default()
    ))
}

fn reaches(board: &BoardFile, pad: &PadRef, copper: &[String]) -> Vec<String> {
    board
        .placement(&pad.footprint)
        .and_then(|p| p.footprint.pad(&pad.pad))
        .map_or_else(Vec::new, |p| p.copper_layers(copper))
}

pub fn route_pad(
    board: &BoardFile,
    file: &str,
    pad: &PadRef,
    width: i64,
    rules: Rules,
    ids: &mut Identities,
) -> Result<(Vec<Edit>, String)> {
    check_width(width)?;
    let label = pad_label(board, pad);
    let net = board
        .placement(&pad.footprint)
        .and_then(|p| p.nets.get(&pad.pad))
        .filter(|n| !n.is_empty())
        .cloned()
        .ok_or_else(|| format!("{label} carries no net, so there is nothing to route it to"))?;
    let islands = board.islands()?;
    let mine = islands.iter().find(|i| i.pads.contains(pad));
    let start = land_at(board, pad).ok_or_else(|| format!("the board lost pad {label}"))?;
    let target = pads_by_net(board)
        .remove(&net)
        .unwrap_or_default()
        .into_iter()
        .filter(|(p, _)| p != pad && mine.is_none_or(|i| !i.pads.contains(p)))
        .min_by(|x, y| length(start, x.1).total_cmp(&length(start, y.1)))
        .ok_or_else(|| {
            format!("{label} is already joined in copper to every pad of {net}")
        })?;
    let scene = Scene::new(board, rules)?;
    let to_label = pad_label(board, &target.0);
    let words = format!("{net} from {label} to {to_label}");
    let (plan, pushed) = connect(
        &scene,
        &net,
        (start, reaches(board, pad, &scene.copper).as_slice()),
        (target.1, reaches(board, &target.0, &scene.copper).as_slice()),
        width,
        &words,
    )?;
    let laid = laid_words(&plan);
    let (edits, _) = settle(&scene, file, plan, ids)?;
    Ok((edits, said(&words, &laid, &pushed)))
}

fn laid_words(plan: &Plan) -> String {
    let layers: BTreeSet<&str> = plan.tracks.iter().map(|t| t.layer.as_str()).collect();
    format!(
        "{} track(s) on {}{}",
        plan.tracks.len(),
        layers.into_iter().collect::<Vec<_>>().join(" and "),
        match plan.vias.len() {
            0 => String::new(),
            n => format!(" through {n} via(s)"),
        }
    )
}

fn said(words: &str, laid: &str, pushed: &[String]) -> String {
    if pushed.is_empty() {
        format!("{words}: {laid}")
    } else {
        format!("{words}: {laid}; {}", pushed.join("; "))
    }
}

pub fn route_net(
    board: &BoardFile,
    file: &str,
    net: &str,
    width: i64,
    rules: Rules,
    ids: &mut Identities,
) -> Result<(Vec<Edit>, Vec<String>)> {
    check_width(width)?;
    let net = net.trim();
    if !pads_by_net(board).contains_key(net) {
        return Err(format!("no pad of this board carries the net {net:?}"));
    }
    let left: Vec<Connection> = remaining(board)?
        .into_iter()
        .filter(|c| c.net == net)
        .collect();
    if left.is_empty() {
        return Err(format!("{net} is already joined in copper"));
    }
    let scene = Scene::new(board, rules)?;
    let mut whole = Plan::default();
    let mut lines = Vec::new();
    for c in &left {
        let words = format!(
            "{net} from {} to {}",
            pad_label(board, &c.from),
            pad_label(board, &c.to)
        );
        let (plan, pushed) = connect(
            &scene,
            net,
            (c.ends[0], reaches(board, &c.from, &scene.copper).as_slice()),
            (c.ends[1], reaches(board, &c.to, &scene.copper).as_slice()),
            width,
            &words,
        )?;
        lines.push(said(&words, &laid_words(&plan), &pushed));
        for (uuid, ends) in plan.moves {
            if whole.moves.insert(uuid.clone(), ends).is_some() {
                return Err(format!(
                    "{words}: two connections of {net} would push the same track; route them one at a time"
                ));
            }
        }
        whole.tracks.extend(plan.tracks);
        whole.vias.extend(plan.vias);
    }
    let (edits, _) = settle(&scene, file, whole, ids)?;
    Ok((edits, lines))
}

pub fn bend(
    board: &BoardFile,
    file: &str,
    uuid: &str,
    at: Point,
    rules: Rules,
    ids: &mut Identities,
) -> Result<(Vec<Edit>, Vec<String>)> {
    let s = board
        .segments()
        .iter()
        .find(|s| s.uuid == uuid)
        .ok_or_else(|| format!("the board has no straight track {uuid} to bend"))?;
    let words = describe(board, &ItemRef::Segment(uuid.to_owned()));
    if s.locked {
        return Err(format!("{words} is locked; unlock it first"));
    }
    if at == s.start || at == s.end {
        return Err(format!("a bend at {} is one of the track's own ends", mm(at)));
    }
    let scene = Scene::new(board, rules)?;
    let plan = Plan {
        moves: BTreeMap::from([(uuid.to_owned(), [s.start, at])]),
        tracks: vec![NewTrack {
            ends: [at, s.end],
            width: s.width,
            layer: s.layer.clone(),
            net: s.net.clone().unwrap_or_default(),
        }],
        ..Plan::default()
    };
    settle(&scene, file, plan, ids)
}

#[allow(clippy::too_many_arguments, reason = "a drag names its board, file, item, scope, two points, rules and identities")]
pub fn drag(
    board: &BoardFile,
    file: &str,
    uuid: &str,
    scope: Scope,
    grab: Point,
    to: Point,
    rules: Rules,
    ids: &mut Identities,
) -> Result<(Vec<Edit>, Vec<String>)> {
    let by = sub(to, grab);
    if by == [0, 0] {
        return Err("a drag moves its copper somewhere else".to_owned());
    }
    let scene = Scene::new(board, rules)?;
    let mut plan = Plan::default();
    let items = scoped(board, uuid, scope)?;
    for item in &items {
        let (_, _, locked, words) = item_of(board, uuid_of(item))?;
        if locked {
            return Err(format!("{words} is locked; unlock it first"));
        }
        if matches!(item, ItemRef::Arc(_)) {
            return Err(format!("{words} is an arc, which is not dragged here"));
        }
    }
    let segment = |u: &str| board.segments().iter().find(|s| s.uuid == u);
    match (&items[..], scope) {
        ([ItemRef::Segment(u)], Scope::Track) => {
            let s = segment(u).ok_or("the track is gone")?;
            let net = s.net.clone().unwrap_or_default();
            plan.moves.insert(u.clone(), [add(s.start, by), add(s.end, by)]);
            for e in [s.start, s.end] {
                if scene.anchored(e, &s.layer, &net) {
                    plan.tracks.push(NewTrack {
                        ends: [e, add(e, by)],
                        width: s.width,
                        layer: s.layer.clone(),
                        net: net.clone(),
                    });
                    continue;
                }
                for nb in board.segments().iter().filter(|o| {
                    o.uuid != s.uuid
                        && o.layer == s.layer
                        && o.net == s.net
                        && (o.start == e || o.end == e)
                }) {
                    if nb.locked {
                        return Err(format!(
                            "{} is locked, so the track it joins cannot be dragged",
                            describe(board, &ItemRef::Segment(nb.uuid.clone()))
                        ));
                    }
                    let entry = plan.moves.entry(nb.uuid.clone()).or_insert([nb.start, nb.end]);
                    if nb.start == e {
                        entry[0] = add(e, by);
                    }
                    if nb.end == e {
                        entry[1] = add(e, by);
                    }
                }
            }
        }
        ([ItemRef::Via(u)], Scope::Track) => {
            let v = board
                .vias()
                .iter()
                .find(|v| &v.uuid == u)
                .ok_or("the via is gone")?;
            plan.via_moves.insert(u.clone(), add(v.at, by));
            for s in board
                .segments()
                .iter()
                .filter(|s| s.net == v.net && (s.start == v.at || s.end == v.at))
            {
                if s.locked {
                    return Err(format!(
                        "{} is locked, so the via it joins cannot be dragged",
                        describe(board, &ItemRef::Segment(s.uuid.clone()))
                    ));
                }
                let entry = plan.moves.entry(s.uuid.clone()).or_insert([s.start, s.end]);
                if s.start == v.at {
                    entry[0] = add(v.at, by);
                }
                if s.end == v.at {
                    entry[1] = add(v.at, by);
                }
            }
        }
        (all, _) => {
            for item in all {
                match item {
                    ItemRef::Segment(u) => {
                        let s = segment(u).ok_or("a track of the route is gone")?;
                        let net = s.net.clone().unwrap_or_default();
                        let moved = |p: Point| {
                            if scene.on_pad(p, &s.layer, &net) {
                                p
                            } else {
                                add(p, by)
                            }
                        };
                        plan.moves.insert(u.clone(), [moved(s.start), moved(s.end)]);
                    }
                    ItemRef::Via(u) => {
                        let v = board
                            .vias()
                            .iter()
                            .find(|v| &v.uuid == u)
                            .ok_or("a via of the route is gone")?;
                        plan.via_moves.insert(u.clone(), add(v.at, by));
                    }
                    _ => {}
                }
            }
        }
    }
    plan.moves.retain(|u, ends| {
        segment(u).is_none_or(|s| [s.start, s.end] != *ends)
    });
    settle(&scene, file, plan, ids)
}

pub fn push(
    board: &BoardFile,
    file: &str,
    uuid: &str,
    scope: Scope,
    rules: Rules,
    ids: &mut Identities,
) -> Result<(Vec<Edit>, Vec<String>)> {
    let scene = Scene::new(board, rules)?;
    let mut plan = Plan::default();
    for item in scoped(board, uuid, scope)? {
        match &item {
            ItemRef::Segment(u) => {
                if let Some(s) = board.segments().iter().find(|s| &s.uuid == u) {
                    plan.moves.insert(u.clone(), [s.start, s.end]);
                }
            }
            ItemRef::Via(u) => {
                if let Some(v) = board.vias().iter().find(|v| &v.uuid == u) {
                    plan.via_moves.insert(u.clone(), v.at);
                }
            }
            _ => {}
        }
    }
    let (edits, said) = {
        let mut probe = plan.clone();
        let said = push_aside(&scene, &mut probe)?;
        if said.is_empty() {
            return Err(format!(
                "nothing of another net comes within {} mm of it; nothing to push",
                nm_to_mm(rules.clearance)
            ));
        }
        probe.moves.retain(|u, _| !plan.moves.contains_key(u));
        probe.via_moves.clear();
        (probe.edits(board, file, ids), said)
    };
    Ok((pour::with_refill(board, file, edits, rules.edge)?, said))
}
