//! `.kicad_pcb` boards: layers, placements, copper and rules, plus the physical
//! copper partition.
//!
//! Placements carry an arbitrary rotation in millidegrees and a side taken from
//! the footprint's `layer`, which replaces the quarter-turn placement assumption
//! of the schema 1 graph. KiCad stores a back-side footprint with its contents
//! already mirrored, so the local-to-board transform is a translation and a
//! rotation; `mirror` reports the side flip rather than applying a second one.
//!
//! [`BoardFile::islands`] groups copper that physically touches, independent of
//! every net name, so [`BoardFile::compare`] can report a short between
//! differently named nets and an open inside one net. Two pieces touch only when
//! they share a copper layer; a via contributes the whole span between the two
//! layers it names. A custom pad counts as its anchor shape together with every
//! `(primitives ...)` it draws, because the anchor alone understates its copper
//! and an understatement is what misses a short. The anchor is the shape
//! `(options (anchor rect|circle))` names; an anchor spelling this codec cannot
//! read keeps the full rectangle of the pad's `(size ...)`, which over-states
//! either anchor. A `gr_curve` primitive is a cubic Bézier, which
//! [`flatten_bezier`] subdivides to [`CURVE_TOLERANCE`] before it is swept chord
//! by chord, so a curved pad is modelled and never refused. Custom design rules live in
//! their own `.kicad_dru` beside the board; see [`crate::kicad::rules`]. A board
//! may also carry inline `(rule ...)` forms, which [`BoardFile::rules`] reports.
use crate::kicad::footprint::{Footprint, Pad, PadShape, read_footprint};
use crate::kicad::sexpr::{Atom, Node, Rewrite, Source};
use crate::kicad::sheet::{PinId, SheetGraph};
use crate::kicad::symbol::{read_at, read_pts, read_scalar, read_version, read_xy};
use crate::kicad::{BOARD_VERSION, Side, is_uuid, nm_to_mm, rotate, version_support};
use crate::{Point, Result};
use std::collections::{BTreeMap, BTreeSet};

/// Maximum copper pieces indexed for the physical partition.
pub const MAX_COPPER_PIECES: usize = 20_000;
/// Maximum grid cells the copper index may occupy.
pub const MAX_INDEX_CELLS: usize = 2_000_000;
/// Index cell size in nanometres.
pub const INDEX_CELL: i64 = 1_000_000;
/// Segments an arc is approximated by. The approximation is inscribed, so a
/// reported touch is never invented by the discretisation.
pub const ARC_SEGMENTS: usize = 32;
/// How far a flattened `gr_curve` chord may stray from the cubic Bézier it replaces, in
/// nanometres. Every chord [`flatten_bezier`] emits holds this; the capsule laid along it is then
/// inflated by at least this much, so the modelled copper **contains** the curve.
pub const CURVE_TOLERANCE: i64 = 1_000;
/// How deep a `gr_curve` may be subdivided before this codec gives up on bounding it: at most
/// `2^MAX_CURVE_DEPTH` chords. A curve still off its chord by more than [`CURVE_TOLERANCE`] at
/// that depth refuses the board by name rather than being modelled smaller than it is.
pub const MAX_CURVE_DEPTH: u32 = 10;
/// Maximum footprint placements on one board.
pub const MAX_PLACEMENTS: usize = 8192;

/// One stackup layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    /// Numeric layer id.
    pub id: i64,
    /// Canonical name, for example `F.Cu`.
    pub name: String,
    /// Layer type, for example `signal` or `user`.
    pub kind: String,
    /// Optional display name.
    pub user_name: Option<String>,
}
impl Layer {
    /// Whether this layer carries copper.
    pub fn is_copper(&self) -> bool {
        self.name.ends_with(".Cu")
    }
}

/// A pad on the board, identified by the placement UUID and the pad number.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PadRef {
    /// Placement UUID.
    pub footprint: String,
    /// Pad number.
    pub pad: String,
}

/// A placed footprint.
#[derive(Clone, Debug)]
pub struct Placement {
    /// `Nickname:Name` of the library footprint.
    pub lib_id: String,
    /// Stable identity.
    pub uuid: String,
    /// Anchor in board nanometres.
    pub at: Point,
    /// Rotation in millidegrees. Any angle is allowed.
    pub rotation_mdeg: i32,
    /// Anchor copper layer as written.
    pub layer: String,
    /// Which side the placement sits on.
    pub side: Side,
    /// True when the placement is flipped to the back. KiCad has already applied
    /// the flip to the stored pad coordinates.
    pub mirror: bool,
    /// `(path ...)`: the schematic symbol instance this placement answers to.
    pub path: Option<String>,
    /// Whether the builder locked it: KiCad 7 and 8 write a bare `locked` after the name, later
    /// versions `(locked yes)`. An update from the sheet does not move, replace or remove it.
    pub locked: bool,
    /// The footprint content, with typed pad geometry.
    pub footprint: Footprint,
    /// Net name per pad number, from each pad's `(net ...)`.
    pub nets: BTreeMap<String, String>,
    /// Pre-order index of the `(footprint ...)` node.
    pub node: usize,
}
impl Placement {
    /// The reference designator.
    pub fn reference(&self) -> Option<&str> {
        self.footprint.property("Reference")
    }
    /// The symbol UUID this placement cross-probes to.
    pub fn symbol_uuid(&self) -> Option<&str> {
        self.path.as_deref()?.rsplit('/').next()
    }
    /// A pad's position in board nanometres: the hole's centre where it has one. A drill offset
    /// moves the land, not this point.
    pub fn pad_at(&self, pad: &Pad) -> Point {
        let spun = rotate(pad.at, self.rotation_mdeg);
        [self.at[0] + spun[0], self.at[1] + spun[1]]
    }
}

/// A straight copper track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    /// Start point.
    pub start: Point,
    /// End point.
    pub end: Point,
    /// Track width in nanometres.
    pub width: i64,
    /// The single layer this track occupies.
    pub layer: String,
    /// Net name as written.
    pub net: Option<String>,
    /// Whether the track is locked against moving, pushing and removal: `(locked yes)`, or the
    /// bare `locked` older files write.
    pub locked: bool,
    /// Stable identity.
    pub uuid: String,
    /// Pre-order index of the node.
    pub node: usize,
}

/// A curved copper track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArcTrack {
    /// Start point.
    pub start: Point,
    /// A point on the arc.
    pub mid: Point,
    /// End point.
    pub end: Point,
    /// Track width in nanometres.
    pub width: i64,
    /// The single layer this track occupies.
    pub layer: String,
    /// Net name as written.
    pub net: Option<String>,
    /// Whether the arc is locked.
    pub locked: bool,
    /// Stable identity.
    pub uuid: String,
    /// Pre-order index of the node.
    pub node: usize,
}

/// A via.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Via {
    /// Centre.
    pub at: Point,
    /// Annular pad diameter in nanometres.
    pub size: i64,
    /// Hole diameter in nanometres.
    pub drill: i64,
    /// The two layers the via names, which bound its physical span.
    pub layers: Vec<String>,
    /// Net name as written.
    pub net: Option<String>,
    /// Whether the via is locked against moving, pushing and removal.
    pub locked: bool,
    /// Stable identity.
    pub uuid: String,
    /// Pre-order index of the node.
    pub node: usize,
}

/// A copper zone with its filled polygons: a copper pour, or a rule area (keepout) when
/// [`Zone::keepout`] is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    /// Net name as written.
    pub net: Option<String>,
    /// Declared layers.
    pub layers: Vec<String>,
    /// Filled polygons, each on one layer.
    pub polygons: Vec<(String, Vec<Point>)>,
    /// The outline the zone was drawn with, `(polygon (pts ...))`; empty when it states none.
    pub outline: Vec<Point>,
    /// What a rule area forbids inside its outline; `None` for a copper pour.
    pub keepout: Option<Keepout>,
    /// How the pour is filled, as stored, with KiCad's defaults for what it leaves out.
    pub settings: PourSettings,
    /// Fill priority: a higher one is filled first and a lower one keeps clear of it.
    pub priority: u32,
    /// Whether the zone is locked.
    pub locked: bool,
    /// Stable identity.
    pub uuid: String,
    /// Pre-order index of the node.
    pub node: usize,
}

impl Zone {
    /// The copper layers of `copper` this zone covers: its declared layers, with KiCad's
    /// `*.Cu`, `F&B.Cu` and `In*.Cu` wildcards resolved.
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

/// What a rule area forbids, each `true` when KiCad writes it `not_allowed`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keepout {
    /// No track may cross it.
    pub tracks: bool,
    /// No via may stand in it.
    pub vias: bool,
    /// No pad may stand in it.
    pub pads: bool,
    /// No copper pour may fill it.
    pub copperpour: bool,
    /// No footprint may stand in it.
    pub footprints: bool,
}

/// How a pour joins the pads of its own net.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadConnection {
    /// Through thermal relief spokes across a gap (KiCad's default).
    Thermal,
    /// Solid copper up to the pad (`connect_pads yes`).
    Solid,
    /// Not at all: a gap all round (`connect_pads no`).
    None,
    /// Thermal reliefs on plated through-hole pads, solid on surface pads
    /// (`connect_pads thru_hole_only`).
    ThruHoleThermal,
}

/// A pour's fill settings, nanometres.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PourSettings {
    /// Gap kept to copper of other nets, `(connect_pads (clearance c))`.
    pub clearance: i64,
    /// The thinnest copper the fill keeps, `(min_thickness t)`.
    pub min_thickness: i64,
    /// The gap a thermal relief leaves round a pad, `(fill (thermal_gap g))`.
    pub thermal_gap: i64,
    /// The width of each thermal spoke, `(fill (thermal_bridge_width w))`.
    pub thermal_bridge_width: i64,
    /// How the pour joins its own pads.
    pub connection: PadConnection,
}

impl Default for PourSettings {
    /// KiCad 10's defaults for a new zone: 0.5 mm clearance, 0.25 mm minimum width, 0.5 mm
    /// thermal gap and spokes, thermal reliefs.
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

/// A board graphic, which is where the `Edge.Cuts` outline lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphicItem {
    /// Head symbol, for example `gr_line`.
    pub construct: String,
    /// Layer name.
    pub layer: String,
    /// Points in file order: two for a line or rectangle, three for an arc.
    pub points: Vec<Point>,
    /// Stable identity, when present.
    pub uuid: Option<String>,
    /// Pre-order index of the node.
    pub node: usize,
}

/// A custom design rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesignRule {
    /// Rule name.
    pub name: String,
    /// `(condition ...)` expression, as written.
    pub condition: Option<String>,
    /// `(constraint ...)` clauses, serialized as written.
    pub constraints: Vec<String>,
    /// Pre-order index of the node.
    pub node: usize,
}

/// A reference to one copper item.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ItemRef {
    /// A pad.
    Pad(PadRef),
    /// A track segment, by UUID.
    Segment(String),
    /// An arc track, by UUID.
    Arc(String),
    /// A via, by UUID.
    Via(String),
    /// A zone fill, by zone UUID and layer.
    Zone(String, String),
}

/// A set of copper that physically touches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Island {
    /// Pads this island reaches.
    pub pads: BTreeSet<PadRef>,
    /// Net names written on the items in this island, which may disagree.
    pub nets: BTreeSet<String>,
    /// Copper layers this island occupies.
    pub layers: BTreeSet<String>,
    /// Every item in the island.
    pub items: Vec<ItemRef>,
}

/// What kind of difference the board shows against the sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiscrepancyKind {
    /// Terminals the sheet connects that the copper leaves apart.
    Open,
    /// Copper that joins terminals the sheet keeps on differently named nets.
    Short,
    /// A terminal the sheet connects that no copper leaves at all.
    Unrouted,
}

/// One difference between intended connection and physical copper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discrepancy {
    /// Which kind.
    pub kind: DiscrepancyKind,
    /// The pads involved.
    pub pads: Vec<PadRef>,
    /// The net names involved, from the sheet.
    pub nets: Vec<String>,
}

/// A parsed `.kicad_pcb`.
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
    /// Parse a board.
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

    /// The parsed source.
    pub fn source(&self) -> &Source {
        &self.source
    }
    /// The bytes to save.
    pub fn bytes(&self) -> &[u8] {
        self.source.bytes()
    }
    /// Declared format version.
    pub fn version(&self) -> u32 {
        self.version
    }
    /// Declared generator.
    pub fn generator(&self) -> Option<&str> {
        self.generator.as_deref()
    }
    /// False when the file is newer than this codec.
    pub fn writable(&self) -> bool {
        self.writable
    }
    /// Every declared layer.
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }
    /// Pre-order index of the `(setup ...)` block, kept opaque.
    pub fn setup(&self) -> Option<usize> {
        self.setup
    }
    /// Footprint placements.
    pub fn placements(&self) -> &[Placement] {
        &self.placements
    }
    /// Track segments.
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }
    /// Arc tracks.
    pub fn arcs(&self) -> &[ArcTrack] {
        &self.arcs
    }
    /// Vias.
    pub fn vias(&self) -> &[Via] {
        &self.vias
    }
    /// Copper zones.
    pub fn zones(&self) -> &[Zone] {
        &self.zones
    }
    /// Board graphics, including the `Edge.Cuts` outline.
    pub fn graphics(&self) -> &[GraphicItem] {
        &self.graphics
    }
    /// Custom design rules.
    pub fn rules(&self) -> &[DesignRule] {
        &self.rules
    }
    /// The board outline graphics.
    pub fn edge_cuts(&self) -> Vec<&GraphicItem> {
        self.graphics
            .iter()
            .filter(|g| g.layer == "Edge.Cuts")
            .collect()
    }
    /// Copper layer names in stackup order, from the front face down: `F.Cu`, then `In1.Cu`,
    /// `In2.Cu` … by number, then `B.Cu`. KiCad 10 numbers its layers F.Cu 0, B.Cu 2, In1.Cu 4 …,
    /// so the layer ids alone do not give that order.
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
    /// A placement by UUID.
    pub fn placement(&self, uuid: &str) -> Option<&Placement> {
        self.placements.iter().find(|p| p.uuid == uuid)
    }
    /// The board position of a pad.
    pub fn pad_position(&self, pad: &PadRef) -> Option<Point> {
        let placement = self.placement(&pad.footprint)?;
        Some(placement.pad_at(placement.footprint.pad(&pad.pad)?))
    }
    /// The side a pad's placement sits on.
    pub fn pad_side(&self, pad: &PadRef) -> Option<Side> {
        Some(self.placement(&pad.footprint)?.side)
    }

    /// The schematic terminal a pad answers to, through the placement's `(path ...)`.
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

    /// The pad a schematic terminal answers to. The inverse of [`Self::cross_probe`].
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

    /// The physical copper partition: everything that touches, across pads,
    /// segments, arcs, vias and zone fills, independent of net names.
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
        // Bucket by index cell so only nearby pieces are compared.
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

    /// Every piece of copper on `copper`: each pad, track, arc, via and zone fill with the
    /// layers it occupies and the shapes it covers.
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

    /// The copper layers a via physically spans: every copper layer between the
    /// two it names, inclusive.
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

    /// Differences between the intended partition and the physical copper. A
    /// board whose copper index exceeds its bounds yields no findings here;
    /// [`Self::compare_checked`] reports that as an error instead.
    pub fn compare(&self, sheet: &SheetGraph) -> Vec<Discrepancy> {
        self.compare_checked(sheet).unwrap_or_default()
    }

    /// [`Self::compare`] with the copper index error surfaced.
    pub fn compare_checked(&self, sheet: &SheetGraph) -> Result<Vec<Discrepancy>> {
        self.compare_pads(sheet, |pin| self.cross_probe_pin(pin))
    }

    /// Use the complete hierarchy for root-qualified paths and multi-unit parts.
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

        // Which sheet net a pad belongs to, by persistent terminal identity.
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

        // Identical local labels in two sheet instances do not connect them.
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

        // An open is one intended net whose pads land in more than one island; a
        // pad alone in its island with no track at all is unrouted.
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

    /// Remove a via by UUID.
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

    /// Remove a segment by UUID.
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

    /// Add a track segment.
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

/// The `(segment ...)` node for a track.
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

/// Whether a track, via or zone is locked: `(locked yes)` as KiCad 8 and later write it, or
/// the bare `locked` token of older files.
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

/// A piece of copper on one or more layers.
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

/// A copper outline. A rectangle, a rounded rectangle and a custom pad all become
/// polygons; an oval pad and a track become capsules; a circular pad and a via
/// become discs.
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
    /// The same shape grown by `by` all round: a disc or a capsule exactly, a polygon not at
    /// all (it is returned unchanged), so a clearance is tested by growing the round one of two
    /// shapes.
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
    /// Whether this shape comes within `gap` of `other`: one of the two grown by `gap` touches
    /// the other. Two polygons are tested by their corners and edges grown into capsules, which
    /// is exact for the convex lands a board carries.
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
            // Exact crossing test: compare cross products instead of dividing.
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

/// The copper one pad covers, as the union of shapes the partition tests against each other.
///
/// A custom pad is its anchor shape *and* every primitive it draws: `(primitives ...)` is local
/// geometry in the pad's own frame, and the anchor alone is a strict understatement of such a
/// pad's copper. An understatement is the dangerous direction here, because the copper it drops
/// is exactly the copper a short would travel along. Where a primitive is only approximated the
/// approximation covers it, never the reverse; one this codec cannot bound refuses the board by
/// name rather than shrinking the pad.
///
/// A board stores a pad's angle as its orientation **on the board**, not inside its footprint,
/// and `(drill … (offset …))` moves the copper off the pad position, which stays the hole's
/// centre: `kicad-cli pcb export gerbers` flashes a pad written without an angle in a footprint
/// at 30° unturned, and flashes the land of `(drill 1 (offset 0.6 0.3))` 0.6 mm right of and
/// 0.3 mm below the drill hit it writes at the pad position.
pub(crate) fn pad_shapes(source: &Source, placement: &Placement, pad: &Pad) -> Result<Vec<Shape>> {
    let spin = pad.rotation_mdeg;
    let offset = pad.drill.map_or([0, 0], |d| rotate(d.offset, spin));
    let hole = placement.pad_at(pad);
    let center = [hole[0] + offset[0], hole[1] + offset[1]];
    // A point of the pad's own frame, on the board: turned by the pad's board angle, then carried
    // to the land centre. A back-side placement is already stored mirrored.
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
        // A rounded rectangle exactly: the two rectangles its straight sides bound, crossed, and
        // a disc of the corner radius at each corner, so copper that only reaches the cut-away
        // corner does not touch it. KiCad's radius is the ratio of the shorter side, 0.25 when
        // the file states none.
        PadShape::RoundRect { .. } => {
            let ratio = pad.shape.ratio().unwrap_or(0.25).clamp(0.0, 0.5);
            let r = (w.min(h) as f64 * ratio).round() as i64;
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
        // A custom pad's anchor is the shape its `(options (anchor ...))` names. A circular
        // anchor is a disc of the pad's size, which is exact; a rectangular one, and any spelling
        // this codec does not know, stay the full rectangle, which over-states a round anchor and
        // so can only report a touch early.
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

/// The anchor shape a custom pad names in `(options (anchor rect|circle) ...)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Anchor {
    /// `(anchor rect)`: the rectangle of the pad's `(size ...)`, exactly.
    Rect,
    /// `(anchor circle)`: a disc of the pad's `(size ...)`.
    Circle,
    /// No `(options ...)`, no `(anchor ...)`, or a spelling this codec does not know. The pad
    /// keeps the full rectangle of its size, which contains either anchor, so the pad is
    /// over-stated rather than under-stated and a touch is only ever reported early.
    Unread,
}

/// Read a custom pad's anchor shape. Nothing is guessed: an anchor this codec cannot read leaves
/// the pad over-stated, which is the safe direction, and never shrinks it.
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

/// The axis-aligned rectangle of `size` about a pad's own origin, placed on the board.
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

/// The stroke width a primitive is drawn with, in nanometres: `(width w)` as the pad primitives
/// of every KiCad version write it, or the `(stroke (width w))` the graphic forms use. A
/// primitive with neither is filled geometry and strokes nothing.
fn primitive_width(source: &Source, item: usize) -> Result<i64> {
    if source.child_named(item, "width").is_some() {
        return Ok(read_scalar(source, item, "width")?.max(0));
    }
    match source.child_named(item, "stroke") {
        Some(stroke) => Ok(read_scalar(source, stroke, "width")?.max(0)),
        None => Ok(0),
    }
}

/// The shapes a closed outline covers: its interior, and a capsule of half the stroke width along
/// every edge, which is how far the stroke reaches outside the geometry it is drawn on. The
/// interior of an outline that is not filled is copper this pad may not carry, and claiming it
/// over-states the pad; that is the safe direction, where dropping it could hide a short.
fn outline_shapes(local: &[Point], radius: i64, place: &impl Fn(Point) -> Point) -> Vec<Shape> {
    let points: Vec<Point> = local.iter().map(|p| place(*p)).collect();
    let mut out = Vec::new();
    if points.len() >= 3 {
        out.push(Shape::Polygon {
            points: points.clone(),
        });
    }
    // With no stroke the filled contour already carries its own boundary; an outline of fewer
    // than three vertices has no interior, so its edges are all there is of it.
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

/// The copper a custom pad's `(primitives ...)` carry, in board nanometres.
///
/// `gr_poly` and `gr_rect` are their contour with their stroke, `gr_line` a capsule of half its
/// width, `gr_circle` a disc out to its stroke's outer edge, `gr_arc` the inscribed polyline
/// [`arc_points`] samples with every chord inflated by half its own length, which covers the
/// bulge the chord cuts off, and `gr_curve` the flattened polyline [`flatten_curve`] subdivides,
/// treated the same way. Any other construct is refused with its file, line and pad number: this
/// codec keeps it without interpreting it, and a pad silently modelled smaller than it is can
/// only hide a short.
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
            // A cubic Bézier, flattened to a polyline whose chords hold `CURVE_TOLERANCE`, then
            // swept exactly as the arc's polyline is: every chord's capsule is inflated by half
            // its own length, and never by less than the tolerance the flattening guarantees, so
            // the union contains the stroked curve in full.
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

/// The copper a sampled polyline sweeps with a stroke of `radius`: one capsule per chord,
/// inflated by half that chord's own length so the bulge the chord cuts off is covered, and never
/// by less than `floor` — the flattening tolerance, where the sampling guarantees one. A chord
/// shorter than twice the tolerance would otherwise be inflated by less than the curve can stray
/// from it. The `+ 1` absorbs the nanometre rounding of the chord's own endpoints.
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

/// The four control points of one `(gr_curve (pts (xy ...) (xy ...) (xy ...) (xy ...)) ...)`.
///
/// The format states four points for a cubic Bézier and KiCad writes them start, first control,
/// second control, end — `GetStart`, `GetBezierC1`, `GetBezierC2`, `GetEnd` — which is the de
/// Casteljau order this codec reads them in. A curve of any other point count is refused with its
/// file, line and pad number rather than guessed at.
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

/// How far a cubic Bézier can stray from the straight chord between its endpoints, in nanometres.
///
/// With `A = P1 - (2 P0 + P3) / 3` and `C = P2 - (P0 + 2 P3) / 3`, the curve and that chord
/// differ by exactly `3 t (1 - t) [(1 - t) A + t C]`, and `3 t (1 - t) <= 3/4` on `[0, 1]`, so
/// `(3/4) max(|A|, |C|)` bounds the difference at every `t`. It is a bound on the distance to the
/// chord *segment*, not merely to the line through it, because the subtracted point is the
/// segment's own linear interpolation.
fn curve_deviation(p: &[[f64; 2]; 4]) -> f64 {
    let reach = |q: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        let x = q[0] - (2. * a[0] + b[0]) / 3.;
        let y = q[1] - (2. * a[1] + b[1]) / 3.;
        x.hypot(y)
    };
    0.75 * reach(p[1], p[0], p[3]).max(reach(p[2], p[3], p[0]))
}

/// One de Casteljau split at the midpoint: the two halves of a cubic Bézier.
fn split_curve(p: &[[f64; 2]; 4]) -> ([[f64; 2]; 4], [[f64; 2]; 4]) {
    let mid = |a: [f64; 2], b: [f64; 2]| [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
    let (ab, bc, cd) = (mid(p[0], p[1]), mid(p[1], p[2]), mid(p[2], p[3]));
    let (abc, bcd) = (mid(ab, bc), mid(bc, cd));
    let centre = mid(abc, bcd);
    ([p[0], ab, abc, centre], [centre, bcd, cd, p[3]])
}

/// Flatten a cubic Bézier, given as its four control points in nanometres, into the polyline this
/// codec models a `gr_curve` with.
///
/// Recursive subdivision at the midpoint. Each half is tested against `curve_deviation`, the
/// exact `(3/4) max(|A|, |C|)` bound on how far a cubic strays from the chord between its own
/// endpoints: a half within [`CURVE_TOLERANCE`] of that chord becomes the chord, and nothing
/// else does.
///
/// **The bound this guarantees:** every point of the curve lies within [`CURVE_TOLERANCE`]
/// nanometres of the returned polyline, and the polyline is at most `2^MAX_CURVE_DEPTH` chords
/// long. A curve still outside the tolerance at that depth is an error naming its residual rather
/// than a polyline that would understate the pad.
pub fn flatten_bezier(control: [Point; 4]) -> Result<Vec<Point>> {
    let as_float = control.map(|p| [p[0] as f64, p[1] as f64]);
    let round = |p: [f64; 2]| [p[0].round() as i64, p[1].round() as i64];
    let mut out = vec![control[0]];
    let mut stack = vec![(as_float, 0u32)];
    // The halves are pushed second-then-first, so the polyline comes out in curve order.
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

/// One `gr_curve` of a custom pad as the polyline above, in the pad's own nanometres, with the
/// file, line and pad number on every refusal: this codec never models a pad smaller than it is,
/// and an understated pad can hide a short.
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

/// Sample an arc given by three points into an inscribed polyline.
fn arc_points(start: Point, mid: Point, end: Point) -> Vec<Point> {
    let (ax, ay) = (start[0] as f64, start[1] as f64);
    let (bx, by) = (mid[0] as f64, mid[1] as f64);
    let (cx, cy) = (end[0] as f64, end[1] as f64);
    let determinant = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if determinant.abs() < 1.0 {
        // Collinear within a nanometre: a straight chord is exact enough.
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
