use crate::kicad::footprint::{Footprint, Pad, PadShape, read_footprint};
use crate::kicad::sexpr::{Atom, Node, Rewrite, Source};
use crate::kicad::sheet::{PinId, SheetGraph};
use crate::kicad::symbol::{read_at, read_pts, read_scalar, read_version, read_xy};
use crate::kicad::{BOARD_VERSION, Side, is_uuid, nm_to_mm, rotate, version_support};
use crate::{Point, Result};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_COPPER_PIECES: usize = 20_000;
pub const MAX_INDEX_CELLS: usize = 2_000_000;
pub const INDEX_CELL: i64 = 1_000_000;
pub const ARC_SEGMENTS: usize = 32;
pub const CURVE_TOLERANCE: i64 = 1_000;
pub const MAX_CURVE_DEPTH: u32 = 10;
pub const MAX_PLACEMENTS: usize = 8192;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub user_name: Option<String>,
}
impl Layer {
    pub fn is_copper(&self) -> bool {
        self.name.ends_with(".Cu")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PadRef {
    pub footprint: String,
    pub pad: String,
}

#[derive(Clone, Debug)]
pub struct Placement {
    pub lib_id: String,
    pub uuid: String,
    pub at: Point,
    pub rotation_mdeg: i32,
    pub layer: String,
    pub side: Side,
    pub mirror: bool,
    pub path: Option<String>,
    pub locked: bool,
    pub footprint: Footprint,
    pub nets: BTreeMap<String, String>,
    pub node: usize,
}
impl Placement {
    pub fn reference(&self) -> Option<&str> {
        self.footprint.property("Reference")
    }
    pub fn symbol_uuid(&self) -> Option<&str> {
        self.path.as_deref()?.rsplit('/').next()
    }
    pub fn pad_at(&self, pad: &Pad) -> Point {
        let spun = rotate(pad.at, self.rotation_mdeg);
        [self.at[0] + spun[0], self.at[1] + spun[1]]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start: Point,
    pub end: Point,
    pub width: i64,
    pub layer: String,
    pub net: Option<String>,
    pub locked: bool,
    pub uuid: String,
    pub node: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArcTrack {
    pub start: Point,
    pub mid: Point,
    pub end: Point,
    pub width: i64,
    pub layer: String,
    pub net: Option<String>,
    pub locked: bool,
    pub uuid: String,
    pub node: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Via {
    pub at: Point,
    pub size: i64,
    pub drill: i64,
    pub layers: Vec<String>,
    pub net: Option<String>,
    pub locked: bool,
    pub uuid: String,
    pub node: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    pub net: Option<String>,
    pub layers: Vec<String>,
    pub polygons: Vec<(String, Vec<Point>)>,
    pub outline: Vec<Point>,
    pub keepout: Option<Keepout>,
    pub settings: PourSettings,
    pub priority: u32,
    pub locked: bool,
    pub uuid: String,
    pub node: usize,
}

impl Zone {
    pub fn copper_layers(&self, copper: &[String]) -> Vec<String> {
        copper
            .iter()
            .filter(|layer| {
                self.layers.iter().any(|named| {
                    named == *layer
                        || named == "*.Cu"
                        || (named == "F&B.Cu" && (layer.as_str() == "F.Cu" || layer.as_str() == "B.Cu"))
                        || (named == "In*.Cu" && layer.starts_with("In"))
                })
            })
            .cloned()
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keepout {
    pub tracks: bool,
    pub vias: bool,
    pub pads: bool,
    pub copperpour: bool,
    pub footprints: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadConnection {
    Thermal,
    Solid,
    None,
    ThruHoleThermal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PourSettings {
    pub clearance: i64,
    pub min_thickness: i64,
    pub thermal_gap: i64,
    pub thermal_bridge_width: i64,
    pub connection: PadConnection,
}

impl Default for PourSettings {
    fn default() -> Self {
        Self {
            clearance: 500_000,
            min_thickness: 250_000,
            thermal_gap: 500_000,
            thermal_bridge_width: 500_000,
            connection: PadConnection::Thermal,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphicItem {
    pub construct: String,
    pub layer: String,
    pub points: Vec<Point>,
    pub uuid: Option<String>,
    pub node: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesignRule {
    pub name: String,
    pub condition: Option<String>,
    pub constraints: Vec<String>,
    pub node: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ItemRef {
    Pad(PadRef),
    Segment(String),
    Arc(String),
    Via(String),
    Zone(String, String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Island {
    pub pads: BTreeSet<PadRef>,
    pub nets: BTreeSet<String>,
    pub layers: BTreeSet<String>,
    pub items: Vec<ItemRef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiscrepancyKind {
    Open,
    Short,
    Unrouted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discrepancy {
    pub kind: DiscrepancyKind,
    pub pads: Vec<PadRef>,
    pub nets: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct BoardFile {
    source: Source,
    version: u32,
    generator: Option<String>,
    writable: bool,
    layers: Vec<Layer>,
    setup: Option<usize>,
    placements: Vec<Placement>,
    segments: Vec<Segment>,
    arcs: Vec<ArcTrack>,
    vias: Vec<Via>,
    zones: Vec<Zone>,
    graphics: Vec<GraphicItem>,
    rules: Vec<DesignRule>,
}

impl BoardFile {
    pub fn parse(file: &str, bytes: &[u8]) -> Result<Self> {
        let source = Source::parse(file, bytes)?;
        if source.kind() != "kicad_pcb" {
            return Err(format!(
                "{file}: root construct {:?} is not kicad_pcb",
                source.kind()
            ));
        }
        let version = read_version(&source, "kicad_pcb")?;
        let writable = version_support(file, "kicad_pcb", version, BOARD_VERSION)?;
        let generator = source
            .child_named(0, "generator")
            .and_then(|i| source.node(i))
            .and_then(|n| n.text(1))
            .map(str::to_string);

        let mut layers = Vec::new();
        if let Some(block) = source.child_named(0, "layers") {
            for child in source.children(block) {
                let node = source
                    .node(child)
                    .ok_or_else(|| format!("{file}: lost layer"))?;
                let Node::List(items) = node else { continue };
                let at = source.where_is(child);
                let id = items
                    .first()
                    .and_then(|n| match n {
                        Node::Atom(a) => a.text().parse::<i64>().ok(),
                        Node::List(_) => None,
                    })
                    .ok_or_else(|| format!("{at}: layer has no numeric id"))?;
                let name = node
                    .text(1)
                    .ok_or_else(|| format!("{at}: layer {id} has no name"))?
                    .to_string();
                let kind = node
                    .text(2)
                    .ok_or_else(|| format!("{at}: layer {name:?} has no type"))?
                    .to_string();
                layers.push(Layer {
                    id,
                    name,
                    kind,
                    user_name: node.text(3).map(str::to_string),
                });
            }
        }
        if layers.is_empty() {
            return Err(format!("{file}: board declares no (layers ...)"));
        }
        let mut seen = BTreeSet::new();
        for layer in &layers {
            if !seen.insert(layer.name.clone()) {
                return Err(format!("{file}: layer {:?} is declared twice", layer.name));
            }
        }

        let placement_nodes = source.children_named(0, "footprint");
        if placement_nodes.len() > MAX_PLACEMENTS {
            return Err(format!(
                "{file}: {} placements exceeds the {MAX_PLACEMENTS} limit",
                placement_nodes.len()
            ));
        }
        let mut placements = Vec::new();
        for index in placement_nodes {
            placements.push(read_placement(&source, index)?);
        }

        let mut segments = Vec::new();
        for index in source.children_named(0, "segment") {
            segments.push(Segment {
                start: read_xy(&source, index, "start")?,
                end: read_xy(&source, index, "end")?,
                width: read_scalar(&source, index, "width")?,
                layer: layer_name(&source, index, "segment")?,
                net: text_child(&source, index, "net"),
                locked: is_locked(&source, index),
                uuid: copper_uuid(&source, index, "segment")?,
                node: index,
            });
        }
        let mut arcs = Vec::new();
        for index in source.children_named(0, "arc") {
            arcs.push(ArcTrack {
                start: read_xy(&source, index, "start")?,
                mid: read_xy(&source, index, "mid")?,
                end: read_xy(&source, index, "end")?,
                width: read_scalar(&source, index, "width")?,
                layer: layer_name(&source, index, "arc")?,
                net: text_child(&source, index, "net"),
                locked: is_locked(&source, index),
                uuid: copper_uuid(&source, index, "arc")?,
                node: index,
            });
        }
        let mut vias = Vec::new();
        for index in source.children_named(0, "via") {
            let at = source.where_is(index);
            let names = source
                .child_named(index, "layers")
                .and_then(|i| source.node(i))
                .map(|n| {
                    n.items()
                        .iter()
                        .skip(1)
                        .filter_map(|i| match i {
                            Node::Atom(a) => Some(a.text().to_string()),
                            Node::List(_) => None,
                        })
                        .collect::<Vec<_>>()
                })
                .ok_or_else(|| format!("{at}: via has no (layers ...)"))?;
            if names.len() != 2 {
                return Err(format!(
                    "{at}: via names {} layers; a span needs exactly two",
                    names.len()
                ));
            }
            vias.push(Via {
                at: read_at(&source, index)?.0,
                size: read_scalar(&source, index, "size")?,
                drill: read_scalar(&source, index, "drill")?,
                layers: names,
                net: text_child(&source, index, "net"),
                locked: is_locked(&source, index),
                uuid: copper_uuid(&source, index, "via")?,
                node: index,
            });
        }
        let mut zones = Vec::new();
        for index in source.children_named(0, "zone") {
            let at = source.where_is(index);
            let declared = source
                .child_named(index, "layers")
                .or_else(|| source.child_named(index, "layer"))
                .and_then(|i| source.node(i))
                .map(|n| {
                    n.items()
                        .iter()
                        .skip(1)
                        .filter_map(|i| match i {
                            Node::Atom(a) => Some(a.text().to_string()),
                            Node::List(_) => None,
                        })
                        .collect::<Vec<_>>()
                })
                .ok_or_else(|| format!("{at}: zone has no (layer ...) or (layers ...)"))?;
            let mut polygons = Vec::new();
            for fill in source.children_named(index, "filled_polygon") {
                let layer = layer_name(&source, fill, "filled_polygon")?;
                polygons.push((layer, read_pts(&source, fill)?));
            }
            let outline = match source.child_named(index, "polygon") {
                Some(polygon) => read_pts(&source, polygon)?,
                None => Vec::new(),
            };
            let keepout = source.child_named(index, "keepout").map(|k| {
                let forbids = |what: &str| text_child(&source, k, what).as_deref() == Some("not_allowed");
                Keepout {
                    tracks: forbids("tracks"),
                    vias: forbids("vias"),
                    pads: forbids("pads"),
                    copperpour: forbids("copperpour"),
                    footprints: forbids("footprints"),
                }
            });
            let mut settings = PourSettings::default();
            if let Some(connect) = source.child_named(index, "connect_pads") {
                settings.connection = match source.node(connect).and_then(|n| n.text(1)) {
                    Some("yes") => PadConnection::Solid,
                    Some("no") => PadConnection::None,
                    Some("thru_hole_only") => PadConnection::ThruHoleThermal,
                    _ => PadConnection::Thermal,
                };
                if source.child_named(connect, "clearance").is_some() {
                    settings.clearance = read_scalar(&source, connect, "clearance")?;
                }
            }
            if source.child_named(index, "min_thickness").is_some() {
                settings.min_thickness = read_scalar(&source, index, "min_thickness")?;
            }
            if let Some(fill) = source.child_named(index, "fill") {
                if source.child_named(fill, "thermal_gap").is_some() {
                    settings.thermal_gap = read_scalar(&source, fill, "thermal_gap")?;
                }
                if source.child_named(fill, "thermal_bridge_width").is_some() {
                    settings.thermal_bridge_width =
                        read_scalar(&source, fill, "thermal_bridge_width")?;
                }
            }
            let priority = match text_child(&source, index, "priority") {
                Some(text) => text.parse().map_err(|_| {
                    format!("{at}: zone priority {text:?} is not a whole number")
                })?,
                None => 0,
            };
            zones.push(Zone {
                net: text_child(&source, index, "net_name")
                    .or_else(|| text_child(&source, index, "net")),
                layers: declared,
                polygons,
                outline,
                keepout,
                settings,
                priority,
                locked: is_locked(&source, index),
                uuid: copper_uuid(&source, index, "zone")?,
                node: index,
            });
        }
        let mut graphics = Vec::new();
        for child in source.children(0) {
            let node = source
                .node(child)
                .ok_or_else(|| format!("{file}: lost board item"))?;
            let Some(head) = node.head() else { continue };
            if !head.starts_with("gr_") {
                continue;
            }
            let mut points = Vec::new();
            for key in ["start", "mid", "end", "center"] {
                if source.child_named(child, key).is_some() {
                    points.push(read_xy(&source, child, key)?);
                }
            }
            if points.is_empty() && source.child_named(child, "pts").is_some() {
                points = read_pts(&source, child)?;
            }
            graphics.push(GraphicItem {
                construct: head.to_string(),
                layer: layer_name(&source, child, head)?,
                points,
                uuid: source.uuid(child).map(str::to_string),
                node: child,
            });
        }
        let mut rules = Vec::new();
        for index in source.children_named(0, "rule") {
            let node = source
                .node(index)
                .ok_or_else(|| format!("{file}: lost rule"))?;
            rules.push(DesignRule {
                name: node
                    .text(1)
                    .ok_or_else(|| format!("{}: rule has no name", source.where_is(index)))?
                    .to_string(),
                condition: node
                    .child("condition")
                    .and_then(|n| n.text(1))
                    .map(str::to_string),
                constraints: node
                    .children("constraint")
                    .map(crate::kicad::sexpr::write)
                    .collect(),
                node: index,
            });
        }

        let setup = source.child_named(0, "setup");
        Ok(Self {
            source,
            version,
            generator,
            writable,
            layers,
            setup,
            placements,
            segments,
            arcs,
            vias,
            zones,
            graphics,
            rules,
        })
    }

    pub fn source(&self) -> &Source {
        &self.source
    }
    pub fn bytes(&self) -> &[u8] {
        self.source.bytes()
    }
    pub fn version(&self) -> u32 {
        self.version
    }
    pub fn generator(&self) -> Option<&str> {
        self.generator.as_deref()
    }
    pub fn writable(&self) -> bool {
        self.writable
    }
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }
    pub fn setup(&self) -> Option<usize> {
        self.setup
    }
    pub fn placements(&self) -> &[Placement] {
        &self.placements
    }
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }
    pub fn arcs(&self) -> &[ArcTrack] {
        &self.arcs
    }
    pub fn vias(&self) -> &[Via] {
        &self.vias
    }
    pub fn zones(&self) -> &[Zone] {
        &self.zones
    }
    pub fn graphics(&self) -> &[GraphicItem] {
        &self.graphics
    }
    pub fn rules(&self) -> &[DesignRule] {
        &self.rules
    }
    pub fn edge_cuts(&self) -> Vec<&GraphicItem> {
        self.graphics
            .iter()
            .filter(|g| g.layer == "Edge.Cuts")
            .collect()
    }
    pub fn copper_layers(&self) -> Vec<String> {
        let rank = |name: &str| -> (u8, u32) {
            match name {
                "F.Cu" => (0, 0),
                "B.Cu" => (2, 0),
                other => (
                    1,
                    other
                        .strip_prefix("In")
                        .and_then(|n| n.strip_suffix(".Cu"))
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(u32::MAX),
                ),
            }
        };
        let mut copper: Vec<&Layer> = self.layers.iter().filter(|l| l.is_copper()).collect();
        copper.sort_by(|a, b| {
            rank(&a.name)
                .cmp(&rank(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        copper.into_iter().map(|l| l.name.clone()).collect()
    }
    pub fn placement(&self, uuid: &str) -> Option<&Placement> {
        self.placements.iter().find(|p| p.uuid == uuid)
    }
    pub fn pad_position(&self, pad: &PadRef) -> Option<Point> {
        let placement = self.placement(&pad.footprint)?;
        Some(placement.pad_at(placement.footprint.pad(&pad.pad)?))
    }
    pub fn pad_side(&self, pad: &PadRef) -> Option<Side> {
        Some(self.placement(&pad.footprint)?.side)
    }

    pub fn cross_probe(&self, pad: PadRef) -> Option<PinId> {
        let placement = self.placement(&pad.footprint)?;
        placement.footprint.pad(&pad.pad)?;
        let symbol = placement.symbol_uuid()?;
        if symbol.is_empty() {
            return None;
        }
        let path = placement.path.as_ref()?.rsplit_once('/')?.0;
        Some(PinId {
            path: if path.is_empty() { "/".into() } else { path.to_owned() },
            symbol: symbol.to_owned(),
            number: pad.pad,
        })
    }

    pub fn cross_probe_pin(&self, pin: &PinId) -> Option<PadRef> {
        let path = format!("{}/{}", pin.path.trim_end_matches('/'), pin.symbol);
        let mut found = self.placements.iter().filter(|p| p.path.as_deref() == Some(path.as_str()));
        let placement = found.next()?;
        if found.next().is_some() { return None; }
        placement.footprint.pad(&pin.number)?;
        Some(PadRef {
            footprint: placement.uuid.clone(),
            pad: pin.number.clone(),
        })
    }

    pub fn islands(&self) -> Result<Vec<Island>> {
        let copper = self.copper_layers();
        let pieces = self.pieces(&copper)?;
        if pieces.len() > MAX_COPPER_PIECES {
            return Err(format!(
                "{}: {} copper pieces exceeds the {MAX_COPPER_PIECES} limit",
                self.source.file(),
                pieces.len()
            ));
        }
        let mut parent: Vec<usize> = (0..pieces.len()).collect();
        fn root(parent: &mut [usize], mut index: usize) -> usize {
            while parent[index] != index {
                parent[index] = parent[parent[index]];
                index = parent[index];
            }
            index
        }
        let mut cells: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
        let mut inserted = 0usize;
        for (i, piece) in pieces.iter().enumerate() {
            let (min, max) = piece.bounds();
            let (x0, x1) = (min[0].div_euclid(INDEX_CELL), max[0].div_euclid(INDEX_CELL));
            let (y0, y1) = (min[1].div_euclid(INDEX_CELL), max[1].div_euclid(INDEX_CELL));
            for x in x0..=x1 {
                for y in y0..=y1 {
                    inserted += 1;
                    if inserted > MAX_INDEX_CELLS {
                        return Err(format!(
                            "{}: copper index exceeds {MAX_INDEX_CELLS} cells",
                            self.source.file()
                        ));
                    }
                    cells.entry((x, y)).or_default().push(i);
                }
            }
        }
        let mut tested: BTreeSet<(usize, usize)> = BTreeSet::new();
        for bucket in cells.values() {
            for (slot, a) in bucket.iter().enumerate() {
                for b in bucket.iter().skip(slot + 1) {
                    let key = (*a.min(b), *a.max(b));
                    if !tested.insert(key) {
                        continue;
                    }
                    if pieces[key.0].touches(&pieces[key.1]) {
                        let (ra, rb) = (root(&mut parent, key.0), root(&mut parent, key.1));
                        if ra != rb {
                            parent[ra.max(rb)] = ra.min(rb);
                        }
                    }
                }
            }
        }
        let mut grouped: BTreeMap<usize, Island> = BTreeMap::new();
        for index in 0..pieces.len() {
            let key = root(&mut parent, index);
            let piece = &pieces[index];
            let island = grouped.entry(key).or_insert_with(|| Island {
                pads: BTreeSet::new(),
                nets: BTreeSet::new(),
                layers: BTreeSet::new(),
                items: Vec::new(),
            });
            if let Some(pad) = &piece.pad {
                island.pads.insert(pad.clone());
            }
            if let Some(net) = &piece.net
                && !net.is_empty()
            {
                island.nets.insert(net.clone());
            }
            island.layers.extend(piece.layers.iter().cloned());
            island.items.push(piece.item.clone());
        }
        let mut islands: Vec<Island> = grouped.into_values().collect();
        for island in &mut islands {
            island.items.sort();
            island.items.dedup();
        }
        islands.sort_by(|a, b| a.items.first().cmp(&b.items.first()));
        Ok(islands)
    }

    pub(crate) fn pieces(&self, copper: &[String]) -> Result<Vec<Piece>> {
        let mut out = Vec::new();
        for placement in &self.placements {
            for pad in &placement.footprint.pads {
                if !pad.kind.conducts() {
                    continue;
                }
                let layers: BTreeSet<String> = pad
                    .copper_layers(copper)
                    .into_iter()
                    .filter(|l| copper.contains(l))
                    .collect();
                if layers.is_empty() {
                    continue;
                }
                let reference = PadRef {
                    footprint: placement.uuid.clone(),
                    pad: pad.number.clone(),
                };
                out.push(Piece {
                    layers,
                    shapes: pad_shapes(&self.source, placement, pad)?,
                    item: ItemRef::Pad(reference.clone()),
                    net: placement.nets.get(&pad.number).cloned(),
                    pad: Some(reference),
                });
            }
        }
        for segment in &self.segments {
            if !copper.iter().any(|l| *l == segment.layer) {
                continue;
            }
            out.push(Piece {
                layers: BTreeSet::from([segment.layer.clone()]),
                shapes: vec![Shape::Capsule {
                    a: segment.start,
                    b: segment.end,
                    radius: segment.width / 2,
                }],
                item: ItemRef::Segment(segment.uuid.clone()),
                net: segment.net.clone(),
                pad: None,
            });
        }
        for arc in &self.arcs {
            if !copper.iter().any(|l| *l == arc.layer) {
                continue;
            }
            out.push(Piece {
                layers: BTreeSet::from([arc.layer.clone()]),
                shapes: arc_shapes(arc),
                item: ItemRef::Arc(arc.uuid.clone()),
                net: arc.net.clone(),
                pad: None,
            });
        }
        for via in &self.vias {
            let span = self.via_span(via, copper)?;
            out.push(Piece {
                layers: span,
                shapes: vec![Shape::Disc {
                    center: via.at,
                    radius: via.size / 2,
                }],
                item: ItemRef::Via(via.uuid.clone()),
                net: via.net.clone(),
                pad: None,
            });
        }
        for zone in &self.zones {
            for (layer, points) in &zone.polygons {
                if !copper.iter().any(|l| l == layer) || points.len() < 3 {
                    continue;
                }
                out.push(Piece {
                    layers: BTreeSet::from([layer.clone()]),
                    shapes: vec![Shape::Polygon {
                        points: points.clone(),
                    }],
                    item: ItemRef::Zone(zone.uuid.clone(), layer.clone()),
                    net: zone.net.clone(),
                    pad: None,
                });
            }
        }
        Ok(out)
    }

    pub fn via_span(&self, via: &Via, copper: &[String]) -> Result<BTreeSet<String>> {
        let index = |name: &str| copper.iter().position(|l| l == name);
        let at = self.source.where_is(via.node);
        let (a, b) = (
            index(&via.layers[0]).ok_or_else(|| {
                format!(
                    "{at}: via names layer {:?}, which the board does not declare as copper",
                    via.layers[0]
                )
            })?,
            index(&via.layers[1]).ok_or_else(|| {
                format!(
                    "{at}: via names layer {:?}, which the board does not declare as copper",
                    via.layers[1]
                )
            })?,
        );
        Ok(copper[a.min(b)..=a.max(b)].iter().cloned().collect())
    }

    pub fn compare(&self, sheet: &SheetGraph) -> Vec<Discrepancy> {
        self.compare_checked(sheet).unwrap_or_default()
    }

    pub fn compare_checked(&self, sheet: &SheetGraph) -> Result<Vec<Discrepancy>> {
        self.compare_pads(sheet, |pin| self.cross_probe_pin(pin))
    }

    pub fn compare_project(&self, sheet: &super::circuit::ProjectSheet) -> Result<Vec<Discrepancy>> {
        let pins = sheet.pins_on(self)?;
        let mut issues = self.compare_pads(sheet.graph(), |pin| pins.pad(pin).cloned())?;
        for group in sheet.intended() {
            for pin in group {
                if pins.pad(&pin).is_none() && let Some(label) = sheet.label(&pin) {
                    issues.push(Discrepancy {
                        kind: DiscrepancyKind::Unrouted,
                        pads: vec![],
                        nets: vec![format!("No matching board pad for {label}")],
                    });
                }
            }
        }
        Ok(issues)
    }

    fn compare_pads(
        &self,
        sheet: &SheetGraph,
        resolve: impl Fn(&PinId) -> Option<PadRef>,
    ) -> Result<Vec<Discrepancy>> {
        let islands = self.islands()?;
        let mut out = Vec::new();

        let mut pad_net = BTreeMap::<PadRef, usize>::new();
        let mut net_pads = BTreeMap::<usize, BTreeSet<PadRef>>::new();
        let label = |group: usize| {
            sheet.net_names.get(&group).filter(|v| !v.is_empty())
                .map(|v| v.iter().cloned().collect::<Vec<_>>().join(" / "))
                .or_else(|| sheet.names.get(&group).cloned())
                .unwrap_or_else(|| format!("unnamed-{group}"))
        };
        for (group, pins) in sheet.groups.iter().enumerate() {
            for pin in pins {
                if let Some(pad) = resolve(pin) {
                    pad_net.insert(pad.clone(), group);
                    net_pads.entry(group).or_default().insert(pad);
                }
            }
        }
        for (i, pin) in sheet.dangling.iter().chain(&sheet.open).enumerate() {
            if let Some(pad) = resolve(pin) {
                pad_net.insert(pad, sheet.groups.len() + i);
            }
        }

        for island in &islands {
            let groups: BTreeSet<_> = island.pads.iter()
                .filter_map(|pad| pad_net.get(pad).copied()).collect();
            if groups.len() > 1 {
                let mut nets = groups.into_iter().map(label).collect::<Vec<_>>();
                nets.sort();
                out.push(Discrepancy {
                    kind: DiscrepancyKind::Short,
                    pads: island.pads.iter().cloned().collect(),
                    nets,
                });
            }
        }

        let island_of = |pad: &PadRef| islands.iter().position(|i| i.pads.contains(pad));
        for (&group, pads) in &net_pads {
            let name = label(group);
            if pads.len() < 2 {
                continue;
            }
            let mut unrouted = Vec::new();
            let mut reached: BTreeMap<usize, Vec<PadRef>> = BTreeMap::new();
            for pad in pads {
                match island_of(pad) {
                    Some(index) => {
                        if islands[index].items.len() == 1 {
                            unrouted.push(pad.clone());
                        }
                        reached.entry(index).or_default().push(pad.clone());
                    }
                    None => unrouted.push(pad.clone()),
                }
            }
            if !unrouted.is_empty() {
                unrouted.sort();
                out.push(Discrepancy {
                    kind: DiscrepancyKind::Unrouted,
                    pads: unrouted,
                    nets: vec![name.clone()],
                });
            }
            if reached.len() > 1 {
                out.push(Discrepancy {
                    kind: DiscrepancyKind::Open,
                    pads: pads.iter().cloned().collect(),
                    nets: vec![name.clone()],
                });
            }
        }
        out.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then(a.nets.cmp(&b.nets))
                .then(a.pads.cmp(&b.pads))
        });
        Ok(out)
    }

    pub fn remove_via(&mut self, uuid: &str) -> Result<()> {
        let node = self
            .vias
            .iter()
            .find(|v| v.uuid == uuid)
            .map(|v| v.node)
            .ok_or_else(|| format!("{}: no via {uuid}", self.source.file()))?;
        self.source.rewrite(&[Rewrite::Delete { node }])?;
        self.reload()
    }

    pub fn remove_segment(&mut self, uuid: &str) -> Result<()> {
        let node = self
            .segments
            .iter()
            .find(|s| s.uuid == uuid)
            .map(|s| s.node)
            .ok_or_else(|| format!("{}: no segment {uuid}", self.source.file()))?;
        self.source.rewrite(&[Rewrite::Delete { node }])?;
        self.reload()
    }

    pub fn add_segment(
        &mut self,
        start: Point,
        end: Point,
        width: i64,
        layer: &str,
        net: Option<&str>,
        uuid: &str,
    ) -> Result<()> {
        if !is_uuid(uuid) {
            return Err(format!(
                "{}: segment identity {uuid:?} is not a UUID",
                self.source.file()
            ));
        }
        if self.segments.iter().any(|s| s.uuid == uuid) {
            return Err(format!(
                "{}: segment {uuid} already exists",
                self.source.file()
            ));
        }
        if !self.layers.iter().any(|l| l.name == layer) {
            return Err(format!(
                "{}: segment names layer {layer:?}, which the board does not declare",
                self.source.file()
            ));
        }
        if width <= 0 {
            return Err(format!(
                "{}: segment width must be positive",
                self.source.file()
            ));
        }
        self.source.rewrite(&[Rewrite::Append {
            parent: 0,
            node: segment_node(start, end, width, layer, net, uuid),
        }])?;
        self.reload()
    }

    fn reload(&mut self) -> Result<()> {
        let file = self.source.file().to_string();
        let bytes = self.source.bytes().to_vec();
        *self = Self::parse(&file, &bytes)?;
        Ok(())
    }
}

pub fn segment_node(
    start: Point,
    end: Point,
    width: i64,
    layer: &str,
    net: Option<&str>,
    uuid: &str,
) -> Node {
    let num = |v: i64| Node::Atom(Atom::number(nm_to_mm(v)));
    let mut items = vec![
        Node::list("start", vec![num(start[0]), num(start[1])]),
        Node::list("end", vec![num(end[0]), num(end[1])]),
        Node::list("width", vec![num(width)]),
        Node::list("layer", vec![Node::Atom(Atom::string(layer))]),
    ];
    if let Some(net) = net {
        items.push(Node::list("net", vec![Node::Atom(Atom::string(net))]));
    }
    items.push(Node::list("uuid", vec![Node::Atom(Atom::string(uuid))]));
    Node::list("segment", items)
}

pub(crate) fn is_locked(source: &Source, index: usize) -> bool {
    let bare = source.node(index).is_some_and(|n| {
        n.items()
            .iter()
            .skip(1)
            .any(|i| matches!(i, Node::Atom(a) if !a.quoted() && a.text() == "locked"))
    });
    let flagged = source
        .child_named(index, "locked")
        .and_then(|i| source.node(i))
        .is_some_and(|n| !matches!(n.text(1), Some("no")));
    bare || flagged
}

fn text_child(source: &Source, parent: usize, head: &str) -> Option<String> {
    source
        .child_named(parent, head)
        .and_then(|i| source.node(i))
        .and_then(|n| n.text(1))
        .map(str::to_string)
}

fn layer_name(source: &Source, index: usize, construct: &str) -> Result<String> {
    text_child(source, index, "layer")
        .ok_or_else(|| format!("{}: {construct} has no (layer ...)", source.where_is(index)))
}

fn copper_uuid(source: &Source, index: usize, construct: &str) -> Result<String> {
    let uuid = source
        .uuid(index)
        .ok_or_else(|| format!("{}: {construct} has no (uuid ...)", source.where_is(index)))?;
    if !is_uuid(uuid) {
        return Err(format!(
            "{}: {construct} identity {uuid:?} is not a UUID",
            source.where_is(index)
        ));
    }
    Ok(uuid.to_string())
}

fn read_placement(source: &Source, index: usize) -> Result<Placement> {
    let at = source.where_is(index);
    let footprint = read_footprint(source, index)?;
    footprint.check_supported(source)?;
    let uuid = copper_uuid(source, index, "footprint")?;
    let (position, rotation_mdeg) = read_at(source, index)?;
    let side = Side::from_layer(&footprint.layer).map_err(|why| format!("{at}: {why}"))?;
    let explicit_mirror = source
        .child_named(index, "mirror")
        .and_then(|i| source.node(i))
        .map(|n| !matches!(n.text(1), Some("no")));
    let bare = source.node(index).is_some_and(|n| {
        n.items()
            .iter()
            .skip(2)
            .any(|i| matches!(i, Node::Atom(a) if !a.quoted() && a.text() == "locked"))
    });
    let flagged = source
        .child_named(index, "locked")
        .and_then(|i| source.node(i))
        .is_some_and(|n| !matches!(n.text(1), Some("no")));
    let mut nets = BTreeMap::new();
    for pad in source.children_named(index, "pad") {
        let node = source.node(pad).ok_or_else(|| format!("{at}: lost pad"))?;
        let number = node.text(1).unwrap_or_default().to_string();
        if let Some(net) = node.child("net")
            && let Some(name) = net.text(1)
        {
            nets.insert(number, name.to_string());
        }
    }
    Ok(Placement {
        lib_id: footprint.name.clone(),
        uuid,
        at: position,
        rotation_mdeg,
        layer: footprint.layer.clone(),
        side,
        mirror: explicit_mirror.unwrap_or(side == Side::Back),
        path: text_child(source, index, "path"),
        locked: bare || flagged,
        footprint,
        nets,
        node: index,
    })
}

pub(crate) struct Piece {
    pub(crate) layers: BTreeSet<String>,
    pub(crate) shapes: Vec<Shape>,
    pub(crate) item: ItemRef,
    pub(crate) net: Option<String>,
    pub(crate) pad: Option<PadRef>,
}
impl Piece {
    pub(crate) fn bounds(&self) -> (Point, Point) {
        let mut min = [i64::MAX, i64::MAX];
        let mut max = [i64::MIN, i64::MIN];
        for shape in &self.shapes {
            let (lo, hi) = shape.bounds();
            for axis in 0..2 {
                min[axis] = min[axis].min(lo[axis]);
                max[axis] = max[axis].max(hi[axis]);
            }
        }
        if min[0] > max[0] {
            return ([0, 0], [0, 0]);
        }
        (min, max)
    }
    pub(crate) fn touches(&self, other: &Piece) -> bool {
        if self.layers.is_disjoint(&other.layers) {
            return false;
        }
        self.shapes
            .iter()
            .any(|a| other.shapes.iter().any(|b| a.touches(b)))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    Disc { center: Point, radius: i64 },
    Capsule { a: Point, b: Point, radius: i64 },
    Polygon { points: Vec<Point> },
}
impl Shape {
    pub(crate) fn bounds(&self) -> (Point, Point) {
        match self {
            Self::Disc { center, radius } => (
                [center[0] - radius, center[1] - radius],
                [center[0] + radius, center[1] + radius],
            ),
            Self::Capsule { a, b, radius } => (
                [a[0].min(b[0]) - radius, a[1].min(b[1]) - radius],
                [a[0].max(b[0]) + radius, a[1].max(b[1]) + radius],
            ),
            Self::Polygon { points } => {
                let mut min = [i64::MAX, i64::MAX];
                let mut max = [i64::MIN, i64::MIN];
                for p in points {
                    for axis in 0..2 {
                        min[axis] = min[axis].min(p[axis]);
                        max[axis] = max[axis].max(p[axis]);
                    }
                }
                if min[0] > max[0] {
                    return ([0, 0], [0, 0]);
                }
                (min, max)
            }
        }
    }
    pub(crate) fn grown(&self, by: i64) -> Shape {
        match self {
            Self::Disc { center, radius } => Self::Disc {
                center: *center,
                radius: radius + by,
            },
            Self::Capsule { a, b, radius } => Self::Capsule {
                a: *a,
                b: *b,
                radius: radius + by,
            },
            Self::Polygon { points } => Self::Polygon {
                points: points.clone(),
            },
        }
    }
    pub(crate) fn within(&self, other: &Shape, gap: i64) -> bool {
        if gap <= 0 {
            return self.touches(other);
        }
        match (self, other) {
            (Self::Polygon { points: p }, Self::Polygon { points: q }) => {
                self.touches(other)
                    || polygon_edges(p).any(|(a, b)| {
                        Shape::Capsule { a, b, radius: gap }.touches(other)
                    })
                    || polygon_edges(q).any(|(a, b)| {
                        Shape::Capsule { a, b, radius: gap }.touches(self)
                    })
            }
            (Self::Polygon { .. }, round) => round.grown(gap).touches(self),
            (round, _) => round.grown(gap).touches(other),
        }
    }
    pub(crate) fn touches(&self, other: &Shape) -> bool {
        match (self, other) {
            (
                Self::Disc {
                    center: c1,
                    radius: r1,
                },
                Self::Disc {
                    center: c2,
                    radius: r2,
                },
            ) => within(*c1, *c2, r1 + r2),
            (Self::Disc { center, radius }, Self::Capsule { a, b, radius: cr })
            | (Self::Capsule { a, b, radius: cr }, Self::Disc { center, radius }) => {
                point_segment_within(*center, *a, *b, radius + cr)
            }
            (
                Self::Capsule {
                    a: a1,
                    b: b1,
                    radius: r1,
                },
                Self::Capsule {
                    a: a2,
                    b: b2,
                    radius: r2,
                },
            ) => segment_segment_within(*a1, *b1, *a2, *b2, r1 + r2),
            (Self::Polygon { points }, Self::Disc { center, radius })
            | (Self::Disc { center, radius }, Self::Polygon { points }) => {
                point_in_polygon(*center, points)
                    || polygon_edges(points)
                        .any(|(a, b)| point_segment_within(*center, a, b, *radius))
            }
            (Self::Polygon { points }, Self::Capsule { a, b, radius })
            | (Self::Capsule { a, b, radius }, Self::Polygon { points }) => {
                point_in_polygon(*a, points)
                    || point_in_polygon(*b, points)
                    || points
                        .iter()
                        .any(|p| point_segment_within(*p, *a, *b, *radius))
                    || polygon_edges(points)
                        .any(|(p, q)| segment_segment_within(*a, *b, p, q, *radius))
            }
            (Self::Polygon { points: p1 }, Self::Polygon { points: p2 }) => {
                p1.iter().any(|p| point_in_polygon(*p, p2))
                    || p2.iter().any(|p| point_in_polygon(*p, p1))
                    || polygon_edges(p1)
                        .any(|(a, b)| polygon_edges(p2).any(|(c, d)| segments_cross(a, b, c, d)))
            }
        }
    }
}

fn polygon_edges(points: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    (0..points.len()).map(move |i| (points[i], points[(i + 1) % points.len()]))
}

fn within(a: Point, b: Point, radius: i64) -> bool {
    let dx = i128::from(a[0] - b[0]);
    let dy = i128::from(a[1] - b[1]);
    dx * dx + dy * dy <= i128::from(radius) * i128::from(radius)
}

fn point_segment_within(p: Point, a: Point, b: Point, radius: i64) -> bool {
    let r2 = i128::from(radius) * i128::from(radius);
    let (ax, ay) = (i128::from(a[0]), i128::from(a[1]));
    let (bx, by) = (i128::from(b[0]), i128::from(b[1]));
    let (px, py) = (i128::from(p[0]), i128::from(p[1]));
    let (dx, dy) = (bx - ax, by - ay);
    let length2 = dx * dx + dy * dy;
    if length2 == 0 {
        return within(p, a, radius);
    }
    let dot = (px - ax) * dx + (py - ay) * dy;
    if dot <= 0 {
        return within(p, a, radius);
    }
    if dot >= length2 {
        return within(p, b, radius);
    }
    let cross = dx * (py - ay) - dy * (px - ax);
    cross * cross <= r2 * length2
}

fn orientation(a: Point, b: Point, c: Point) -> i32 {
    let value = i128::from(b[0] - a[0]) * i128::from(c[1] - a[1])
        - i128::from(b[1] - a[1]) * i128::from(c[0] - a[0]);
    match value.cmp(&0) {
        std::cmp::Ordering::Greater => 1,
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
    }
}

fn on_span(a: Point, b: Point, p: Point) -> bool {
    orientation(a, b, p) == 0
        && p[0] >= a[0].min(b[0])
        && p[0] <= a[0].max(b[0])
        && p[1] >= a[1].min(b[1])
        && p[1] <= a[1].max(b[1])
}

fn segments_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    let (o1, o2, o3, o4) = (
        orientation(a, b, c),
        orientation(a, b, d),
        orientation(c, d, a),
        orientation(c, d, b),
    );
    if o1 != o2 && o3 != o4 {
        return true;
    }
    on_span(a, b, c) || on_span(a, b, d) || on_span(c, d, a) || on_span(c, d, b)
}

fn segment_segment_within(a1: Point, b1: Point, a2: Point, b2: Point, radius: i64) -> bool {
    if segments_cross(a1, b1, a2, b2) {
        return true;
    }
    point_segment_within(a1, a2, b2, radius)
        || point_segment_within(b1, a2, b2, radius)
        || point_segment_within(a2, a1, b1, radius)
        || point_segment_within(b2, a1, b1, radius)
}

fn point_in_polygon(p: Point, points: &[Point]) -> bool {
    if points.len() < 3 {
        return false;
    }
    let mut inside = false;
    for (a, b) in polygon_edges(points) {
        if on_span(a, b, p) {
            return true;
        }
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let dy = i128::from(b[1] - a[1]);
            let left = i128::from(p[0] - a[0]) * dy;
            let right = i128::from(b[0] - a[0]) * i128::from(p[1] - a[1]);
            if (dy > 0 && left < right) || (dy < 0 && left > right) {
                inside = !inside;
            }
        }
    }
    inside
}

pub(crate) fn pad_shapes(source: &Source, placement: &Placement, pad: &Pad) -> Result<Vec<Shape>> {
    let spin = pad.rotation_mdeg;
    let offset = pad.drill.map_or([0, 0], |d| rotate(d.offset, spin));
    let hole = placement.pad_at(pad);
    let center = [hole[0] + offset[0], hole[1] + offset[1]];
    let place = |local: Point| {
        let turned = rotate(local, spin);
        [center[0] + turned[0], center[1] + turned[1]]
    };
    let [w, h] = pad.size;
    let mut shapes = match &pad.shape {
        PadShape::Circle => vec![Shape::Disc {
            center,
            radius: w.max(h) / 2,
        }],
        PadShape::Oval => {
            let radius = w.min(h) / 2;
            let reach = (w.max(h) / 2 - radius).max(0);
            let axis = if w >= h { [reach, 0] } else { [0, reach] };
            let turned = rotate(axis, spin);
            vec![Shape::Capsule {
                a: [center[0] - turned[0], center[1] - turned[1]],
                b: [center[0] + turned[0], center[1] + turned[1]],
                radius,
            }]
        }
        PadShape::Rect => vec![rectangle_shape(pad.size, &place)],
        PadShape::RoundRect { .. } => {
            let r = pad.shape.corner_radius(pad.size)?;
            if r <= 0 {
                vec![rectangle_shape(pad.size, &place)]
            } else {
                let mut shapes = vec![
                    rectangle_shape([w, h - 2 * r], &place),
                    rectangle_shape([w - 2 * r, h], &place),
                ];
                for corner in [[1, 1], [-1, 1], [1, -1], [-1, -1]] {
                    shapes.push(Shape::Disc {
                        center: place([corner[0] * (w / 2 - r), corner[1] * (h / 2 - r)]),
                        radius: r,
                    });
                }
                shapes
            }
        }
        PadShape::Custom => match pad_anchor(source, pad) {
            Anchor::Circle => vec![Shape::Disc {
                center,
                radius: w.max(h) / 2,
            }],
            Anchor::Rect | Anchor::Unread => vec![rectangle_shape(pad.size, &place)],
        },
    };
    if matches!(pad.shape, PadShape::Custom) {
        shapes.extend(pad_primitives(source, pad, &place)?);
    }
    Ok(shapes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Anchor {
    Rect,
    Circle,
    Unread,
}

fn pad_anchor(source: &Source, pad: &Pad) -> Anchor {
    let named = source
        .child_named(pad.node, "options")
        .and_then(|options| source.child_named(options, "anchor"))
        .and_then(|anchor| source.node(anchor))
        .and_then(|node| node.text(1));
    match named {
        Some("circle") => Anchor::Circle,
        Some("rect") => Anchor::Rect,
        _ => Anchor::Unread,
    }
}

fn rectangle_shape(size: Point, place: &impl Fn(Point) -> Point) -> Shape {
    let [w, h] = size;
    Shape::Polygon {
        points: [
            [-w / 2, -h / 2],
            [w / 2, -h / 2],
            [w / 2, h / 2],
            [-w / 2, h / 2],
        ]
        .into_iter()
        .map(place)
        .collect(),
    }
}

fn primitive_width(source: &Source, item: usize) -> Result<i64> {
    if source.child_named(item, "width").is_some() {
        return Ok(read_scalar(source, item, "width")?.max(0));
    }
    match source.child_named(item, "stroke") {
        Some(stroke) => Ok(read_scalar(source, stroke, "width")?.max(0)),
        None => Ok(0),
    }
}

fn outline_shapes(local: &[Point], radius: i64, place: &impl Fn(Point) -> Point) -> Vec<Shape> {
    let points: Vec<Point> = local.iter().map(|p| place(*p)).collect();
    let mut out = Vec::new();
    if points.len() >= 3 {
        out.push(Shape::Polygon {
            points: points.clone(),
        });
    }
    if radius > 0 || points.len() < 3 {
        for pair in points.windows(2) {
            out.push(Shape::Capsule {
                a: pair[0],
                b: pair[1],
                radius,
            });
        }
        if let (Some(first), Some(last)) = (points.first(), points.last())
            && points.len() > 2
        {
            out.push(Shape::Capsule {
                a: *last,
                b: *first,
                radius,
            });
        }
    }
    out
}

fn pad_primitives(
    source: &Source,
    pad: &Pad,
    place: &impl Fn(Point) -> Point,
) -> Result<Vec<Shape>> {
    let Some(primitives) = source.child_named(pad.node, "primitives") else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in source.children(primitives) {
        let Some(kind) = source.node(item).and_then(Node::head) else {
            continue;
        };
        let radius = primitive_width(source, item)? / 2;
        match kind {
            "gr_poly" => out.extend(outline_shapes(&read_pts(source, item)?, radius, place)),
            "gr_rect" => {
                let [x0, y0] = read_xy(source, item, "start")?;
                let [x1, y1] = read_xy(source, item, "end")?;
                let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
                out.extend(outline_shapes(&corners, radius, place));
            }
            "gr_line" => out.push(Shape::Capsule {
                a: place(read_xy(source, item, "start")?),
                b: place(read_xy(source, item, "end")?),
                radius,
            }),
            "gr_circle" => {
                let center = read_xy(source, item, "center")?;
                let edge = read_xy(source, item, "end")?;
                let span = (((edge[0] - center[0]) as f64).hypot((edge[1] - center[1]) as f64))
                    .ceil() as i64;
                out.push(Shape::Disc {
                    center: place(center),
                    radius: span + radius,
                });
            }
            "gr_arc" => {
                let sampled = arc_points(
                    read_xy(source, item, "start")?,
                    read_xy(source, item, "mid")?,
                    read_xy(source, item, "end")?,
                );
                out.extend(swept(&sampled, radius, 0, place));
            }
            "gr_curve" => {
                let sampled = flatten_curve(source, item, pad)?;
                out.extend(swept(&sampled, radius, CURVE_TOLERANCE, place));
            }
            other => {
                return Err(format!(
                    "{}: pad {:?} builds its outline from ({other} ...), whose copper this codec keeps without interpreting it, so this board's islands cannot be reconstructed without understating that pad",
                    source.where_is(item),
                    pad.number
                ));
            }
        }
    }
    Ok(out)
}

fn arc_shapes(arc: &ArcTrack) -> Vec<Shape> {
    let radius = arc.width / 2;
    let points = arc_points(arc.start, arc.mid, arc.end);
    points
        .windows(2)
        .map(|pair| Shape::Capsule {
            a: pair[0],
            b: pair[1],
            radius,
        })
        .collect()
}

fn swept(
    sampled: &[Point],
    radius: i64,
    floor: i64,
    place: &impl Fn(Point) -> Point,
) -> Vec<Shape> {
    sampled
        .windows(2)
        .map(|pair| {
            let half = (((pair[1][0] - pair[0][0]) as f64).hypot((pair[1][1] - pair[0][1]) as f64)
                / 2.)
                .ceil() as i64;
            Shape::Capsule {
                a: place(pair[0]),
                b: place(pair[1]),
                radius: radius + half.max(floor + 1),
            }
        })
        .collect()
}

fn curve_control_points(source: &Source, item: usize, pad: &Pad) -> Result<[Point; 4]> {
    let points = read_pts(source, item)?;
    let count = points.len();
    points.as_slice().try_into().map_err(|_| {
        format!(
            "{}: pad {:?} draws a (gr_curve ...) of {count} points, not the four control points of a cubic Bézier, so its copper cannot be bounded without understating that pad",
            source.where_is(item),
            pad.number
        )
    })
}

fn curve_deviation(p: &[[f64; 2]; 4]) -> f64 {
    let reach = |q: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        let x = q[0] - (2. * a[0] + b[0]) / 3.;
        let y = q[1] - (2. * a[1] + b[1]) / 3.;
        x.hypot(y)
    };
    0.75 * reach(p[1], p[0], p[3]).max(reach(p[2], p[3], p[0]))
}

fn split_curve(p: &[[f64; 2]; 4]) -> ([[f64; 2]; 4], [[f64; 2]; 4]) {
    let mid = |a: [f64; 2], b: [f64; 2]| [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
    let (ab, bc, cd) = (mid(p[0], p[1]), mid(p[1], p[2]), mid(p[2], p[3]));
    let (abc, bcd) = (mid(ab, bc), mid(bc, cd));
    let centre = mid(abc, bcd);
    ([p[0], ab, abc, centre], [centre, bcd, cd, p[3]])
}

pub fn flatten_bezier(control: [Point; 4]) -> Result<Vec<Point>> {
    let as_float = control.map(|p| [p[0] as f64, p[1] as f64]);
    let round = |p: [f64; 2]| [p[0].round() as i64, p[1].round() as i64];
    let mut out = vec![control[0]];
    let mut stack = vec![(as_float, 0u32)];
    while let Some((piece, depth)) = stack.pop() {
        let deviation = curve_deviation(&piece);
        if deviation <= CURVE_TOLERANCE as f64 {
            out.push(round(piece[3]));
            continue;
        }
        if depth >= MAX_CURVE_DEPTH {
            return Err(format!(
                "a cubic Bézier still {deviation:.0} nm from its chord after {MAX_CURVE_DEPTH} subdivisions, past the {CURVE_TOLERANCE} nm flatness this codec guarantees"
            ));
        }
        let (first, second) = split_curve(&piece);
        stack.push((second, depth + 1));
        stack.push((first, depth + 1));
    }
    Ok(out)
}

fn flatten_curve(source: &Source, item: usize, pad: &Pad) -> Result<Vec<Point>> {
    let control = curve_control_points(source, item, pad)?;
    flatten_bezier(control).map_err(|why| {
        format!(
            "{}: pad {:?} draws {why}, so its copper cannot be modelled without understating that pad",
            source.where_is(item),
            pad.number
        )
    })
}

fn arc_points(start: Point, mid: Point, end: Point) -> Vec<Point> {
    let (ax, ay) = (start[0] as f64, start[1] as f64);
    let (bx, by) = (mid[0] as f64, mid[1] as f64);
    let (cx, cy) = (end[0] as f64, end[1] as f64);
    let determinant = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if determinant.abs() < 1.0 {
        return vec![start, mid, end];
    }
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    let ux = (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / determinant;
    let uy = (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / determinant;
    let radius = ((ax - ux).powi(2) + (ay - uy).powi(2)).sqrt();
    let angle = |x: f64, y: f64| (y - uy).atan2(x - ux);
    let (mut from, through, mut to) = (angle(ax, ay), angle(bx, by), angle(cx, cy));
    let two_pi = std::f64::consts::TAU;
    let normalise = |value: f64| ((value % two_pi) + two_pi) % two_pi;
    let span_through = normalise(through - from);
    let span_to = normalise(to - from);
    if span_through > span_to {
        std::mem::swap(&mut from, &mut to);
    }
    let sweep = normalise(to - from);
    let mut out = Vec::with_capacity(ARC_SEGMENTS + 1);
    for step in 0..=ARC_SEGMENTS {
        let theta = from + sweep * (step as f64) / (ARC_SEGMENTS as f64);
        out.push([
            (ux + radius * theta.cos()).round() as i64,
            (uy + radius * theta.sin()).round() as i64,
        ]);
    }
    out
}
