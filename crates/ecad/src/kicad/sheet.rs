//! `.kicad_sch` schematics and the connected-terminal partition they define.
//!
//! The partition is built from pin anchors, junctions, labels and hierarchy, and
//! is keyed by persistent pin identity — the symbol UUID plus the pin number —
//! never by label text or by coordinates. A wire that touches a pin anchor
//! connects; two wires that cross without a junction do not. Global labels with
//! the same text join everywhere; local labels join only inside one sheet
//! instance, so a module placed twice keeps distinct local nets while sharing a
//! global supply.
use crate::kicad::library_table::{LibraryTable, TableKind};
use crate::kicad::project::{ProjectFile, SheetRef};
use crate::kicad::sexpr::{Atom, Node, Rewrite, Source, Span};
use crate::kicad::symbol::{
    ElectricalType, Property, Symbol, SymbolLibrary, read_at, read_flag, read_pts, read_symbol,
    read_version,
};
use crate::kicad::{
    GENERATOR, Identities, SHEET_VERSION, is_uuid, mdeg_to_deg, nm_to_mm, version_support,
};
use crate::{Point, Result};
use std::collections::{BTreeMap, BTreeSet};

mod routes;
pub use routes::WireRoutes;

/// Maximum symbol instances on one sheet.
pub const MAX_INSTANCES: usize = 8192;
/// Maximum wire and bus segments on one sheet.
pub const MAX_WIRES: usize = 65_536;
/// Maximum labels on one sheet.
pub const MAX_LABELS: usize = 16_384;
/// Maximum depth of a sheet hierarchy.
pub const MAX_SHEET_DEPTH: usize = 32;

/// A terminal identity that survives renaming, moving and rerouting: the sheet
/// instance path, the symbol UUID and the pin number.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PinId {
    /// Sheet instance path. `/` is the root sheet.
    pub path: String,
    /// UUID of the symbol instance, or of the sub-sheet for a sheet pin.
    pub symbol: String,
    /// Pin number, or the port name for a sheet pin.
    pub number: String,
}
impl PinId {
    /// A pin on the root sheet.
    pub fn root(symbol: &str, number: &str) -> Self {
        Self {
            path: "/".into(),
            symbol: symbol.into(),
            number: number.into(),
        }
    }
}

/// Which kind of label an item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LabelKind {
    /// `label`: joins only inside one sheet instance.
    Local,
    /// `global_label`: joins across the whole design by text.
    Global,
    /// `hierarchical_label`: joins to the matching pin of the parent's sheet symbol.
    Hierarchical,
}
impl LabelKind {
    /// The KiCad head symbol for this kind of label.
    pub fn head(self) -> &'static str {
        match self {
            Self::Local => "label",
            Self::Global => "global_label",
            Self::Hierarchical => "hierarchical_label",
        }
    }
    /// Read a KiCad head symbol.
    pub fn parse(head: &str) -> Option<Self> {
        match head {
            "label" => Some(Self::Local),
            "global_label" => Some(Self::Global),
            "hierarchical_label" => Some(Self::Hierarchical),
            _ => None,
        }
    }
}

/// A placed symbol.
#[derive(Clone, Debug)]
pub struct SymbolInstance {
    /// `lib_id`, for example `Ailuros:R_Test`.
    pub lib_id: String,
    /// Stable identity.
    pub uuid: String,
    /// `Reference` property, for example `R1`.
    pub reference: String,
    /// `Value` property.
    pub value: String,
    /// `Footprint` property, when assigned.
    pub footprint: Option<String>,
    /// Which unit of a multi-unit symbol.
    pub unit: u32,
    /// Placement anchor in sheet nanometres.
    pub at: Point,
    /// Placement rotation in millidegrees. KiCad allows quarter turns only here.
    pub rotation_mdeg: i32,
    /// `x` or `y` when the placement is mirrored.
    pub mirror: Option<String>,
    /// Every property in file order.
    pub properties: Vec<Property>,
    /// Per-pin UUIDs the sheet assigns, keyed by pin number.
    pub pin_uuids: BTreeMap<String, String>,
    /// The `instances` block, which maps a sheet path to a reference and unit.
    pub instances: Vec<InstancePath>,
    /// Pre-order index of the `(symbol ...)` node.
    pub node: usize,
}

impl SymbolInstance {
    /// An order selected by a guarded substitution. A partial pair must
    /// not silently revert the bill of materials to the footprint label.
    pub fn component_order(&self) -> Result<Option<(&str, &str)>> {
        let mut record = None;
        let mut code = None;
        for property in &self.properties {
            let field = match property.key.as_str() {
                "Ailuros Record" => &mut record,
                "Ailuros Order" => &mut code,
                _ => continue,
            };
            if property.value.trim().is_empty() || field.replace(property.value.as_str()).is_some() {
                return Err(format!("{} has an empty or repeated {}", self.reference, property.key));
            }
        }
        match (record, code) {
            (Some(id), Some(code)) => Ok(Some((id, code))),
            (None, None) => Ok(None),
            _ => Err(format!("{} needs both its component record and order code", self.reference)),
        }
    }
}

/// One entry of a symbol's `instances` block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstancePath {
    /// Project name.
    pub project: String,
    /// Sheet instance path, for example `/<root-uuid>`.
    pub path: String,
    /// Reference designator in that instance.
    pub reference: String,
    /// Unit in that instance.
    pub unit: u32,
}

/// A wire or bus segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireSeg {
    /// First endpoint.
    pub a: Point,
    /// Second endpoint.
    pub b: Point,
    /// Stable identity.
    pub uuid: String,
    /// True for a `bus`, false for a `wire`.
    pub bus: bool,
    /// Pre-order index of the node.
    pub node: usize,
}

/// A junction dot, which joins everything whose geometry passes through it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Junction {
    /// Position.
    pub at: Point,
    /// Stable identity.
    pub uuid: String,
    /// Pre-order index of the node.
    pub node: usize,
}

/// A label of any kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelItem {
    /// Label text, which names a net but never identifies a terminal.
    pub text: String,
    /// Anchor point.
    pub at: Point,
    /// Rotation in millidegrees.
    pub rotation_mdeg: i32,
    /// Which kind of label.
    pub kind: LabelKind,
    /// Stable identity.
    pub uuid: String,
    /// Pre-order index of the node.
    pub node: usize,
}

/// A deliberately unconnected terminal marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoConnect {
    /// Position.
    pub at: Point,
    /// Stable identity.
    pub uuid: String,
    /// Pre-order index of the node.
    pub node: usize,
}

/// A port on a sub-sheet symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetPort {
    /// Port name, which must match a hierarchical label in the child sheet.
    pub name: String,
    /// Electrical role.
    pub electrical: ElectricalType,
    /// Anchor in the parent sheet's nanometres.
    pub at: Point,
    /// Rotation in millidegrees.
    pub rotation_mdeg: i32,
    /// Stable identity.
    pub uuid: String,
    /// Pre-order index of the node.
    pub node: usize,
}

/// A placed sub-sheet.
#[derive(Clone, Debug)]
pub struct SubSheet {
    /// Stable identity. This is the component of the child's instance path.
    pub uuid: String,
    /// Anchor in sheet nanometres.
    pub at: Point,
    /// Width and height in nanometres.
    pub size: Point,
    /// `Sheetname` property.
    pub name: String,
    /// `Sheetfile` property: the child `.kicad_sch` by relative path.
    pub file: String,
    /// Ports.
    pub ports: Vec<SheetPort>,
    /// Pre-order index of the `(sheet ...)` node.
    pub node: usize,
}

/// One entry of the sheet's `sheet_instances` block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetInstance {
    /// Sheet instance path.
    pub path: String,
    /// Page number as written.
    pub page: String,
    /// Pre-order index of the node.
    pub node: usize,
}

/// The connected-terminal partition of a design.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SheetGraph {
    /// Connected terminals, one set per electrical group, ordered by their
    /// smallest terminal identity.
    pub groups: Vec<BTreeSet<PinId>>,
    /// Group index to net name, for groups a label names.
    pub names: BTreeMap<usize, String>,
    /// Group index to every net name its labels give it, one entry per label text, never joined:
    /// a global label by its own text, a local or hierarchical label qualified by its
    /// sheet instance path (`/FB` on the root sheet or `/<sheet-uuid>/FB` below it).
    /// A local `FB` and a global `FB` must stay distinct even on the root sheet.
    pub net_names: BTreeMap<usize, BTreeSet<String>>,
    /// Terminals that touch no wire and carry no label.
    pub dangling: Vec<PinId>,
    /// Visible terminals with only their own hidden pads at the same
    /// anchor. Keep those pads joined for netlist and footprint parity.
    pub unwired_stacks: Vec<PinId>,
    /// Terminals marked deliberately unconnected.
    pub open: Vec<PinId>,
}
impl SheetGraph {
    /// The group holding a terminal.
    pub fn group_of(&self, pin: &PinId) -> Option<usize> {
        self.groups.iter().position(|g| g.contains(pin))
    }
    /// The net name of a terminal.
    pub fn name_of(&self, pin: &PinId) -> Option<&str> {
        self.names.get(&self.group_of(pin)?).map(String::as_str)
    }
    /// Logical terminals with no connection to another terminal. A stack
    /// can have several physical pads and still be one unwired pin.
    pub fn not_connected(&self) -> impl Iterator<Item = &PinId> {
        self.dangling
            .iter()
            .chain(&self.unwired_stacks)
            .chain(self.groups.iter().filter(|net| net.len() == 1).flatten())
    }
    /// Total connected terminals.
    pub fn terminals(&self) -> usize {
        self.groups.iter().map(BTreeSet::len).sum()
    }
}

/// A parsed `.kicad_sch`.
#[derive(Clone, Debug)]
pub struct SheetFile {
    source: Source,
    version: u32,
    generator: Option<String>,
    writable: bool,
    uuid: String,
    paper: Option<String>,
    lib_symbols: Vec<Symbol>,
    symbols: Vec<SymbolInstance>,
    wires: Vec<WireSeg>,
    junctions: Vec<Junction>,
    labels: Vec<LabelItem>,
    no_connects: Vec<NoConnect>,
    sheets: Vec<SubSheet>,
    sheet_instances: Vec<SheetInstance>,
}

impl SheetFile {
    /// Parse a schematic.
    pub fn parse(file: &str, bytes: &[u8]) -> Result<Self> {
        let source = Source::parse(file, bytes)?;
        if source.kind() != "kicad_sch" {
            return Err(format!(
                "{file}: root construct {:?} is not kicad_sch",
                source.kind()
            ));
        }
        let version = read_version(&source, "kicad_sch")?;
        let writable = version_support(file, "kicad_sch", version, SHEET_VERSION)?;
        let generator = text_child(&source, 0, "generator");
        let uuid = source
            .uuid(0)
            .ok_or_else(|| format!("{file}: kicad_sch has no (uuid ...)"))?
            .to_string();
        if !is_uuid(&uuid) {
            return Err(format!("{file}: sheet identity {uuid:?} is not a UUID"));
        }
        let paper = text_child(&source, 0, "paper");

        let mut lib_symbols = Vec::new();
        if let Some(block) = source.child_named(0, "lib_symbols") {
            for index in source.children_named(block, "symbol") {
                lib_symbols.push(read_symbol(&source, index)?);
            }
        }

        let instance_nodes = source.children_named(0, "symbol");
        if instance_nodes.len() > MAX_INSTANCES {
            return Err(format!(
                "{file}: {} symbol instances exceeds the {MAX_INSTANCES} limit",
                instance_nodes.len()
            ));
        }
        let mut symbols = Vec::new();
        for index in instance_nodes {
            symbols.push(read_instance(&source, index)?);
        }

        let mut wires = Vec::new();
        for (head, bus) in [("wire", false), ("bus", true)] {
            for index in source.children_named(0, head) {
                let pts = read_pts(&source, index)?;
                if pts.len() != 2 {
                    return Err(format!(
                        "{}: ({head} ...) has {} points; this codec models two-point segments",
                        source.where_is(index),
                        pts.len()
                    ));
                }
                wires.push(WireSeg {
                    a: pts[0],
                    b: pts[1],
                    uuid: required_uuid(&source, index, head)?,
                    bus,
                    node: index,
                });
            }
        }
        if wires.len() > MAX_WIRES {
            return Err(format!(
                "{file}: {} segments exceeds the {MAX_WIRES} limit",
                wires.len()
            ));
        }

        let mut junctions = Vec::new();
        for index in source.children_named(0, "junction") {
            junctions.push(Junction {
                at: read_at(&source, index)?.0,
                uuid: required_uuid(&source, index, "junction")?,
                node: index,
            });
        }

        let mut labels = Vec::new();
        for (head, kind) in [
            ("label", LabelKind::Local),
            ("global_label", LabelKind::Global),
            ("hierarchical_label", LabelKind::Hierarchical),
        ] {
            for index in source.children_named(0, head) {
                let node = source
                    .node(index)
                    .ok_or_else(|| format!("{file}: lost {head}"))?;
                let text = node
                    .text(1)
                    .ok_or_else(|| format!("{}: {head} has no text", source.where_is(index)))?
                    .to_string();
                if text.trim().is_empty() {
                    return Err(format!("{}: {head} text is empty", source.where_is(index)));
                }
                let (at, rotation_mdeg) = read_at(&source, index)?;
                labels.push(LabelItem {
                    text,
                    at,
                    rotation_mdeg,
                    kind,
                    uuid: required_uuid(&source, index, head)?,
                    node: index,
                });
            }
        }
        if labels.len() > MAX_LABELS {
            return Err(format!(
                "{file}: {} labels exceeds the {MAX_LABELS} limit",
                labels.len()
            ));
        }

        let mut no_connects = Vec::new();
        for index in source.children_named(0, "no_connect") {
            no_connects.push(NoConnect {
                at: read_at(&source, index)?.0,
                uuid: required_uuid(&source, index, "no_connect")?,
                node: index,
            });
        }

        let mut sheets = Vec::new();
        for index in source.children_named(0, "sheet") {
            sheets.push(read_subsheet(&source, index)?);
        }

        let mut sheet_instances = Vec::new();
        if let Some(block) = source.child_named(0, "sheet_instances") {
            for index in source.children_named(block, "path") {
                let node = source
                    .node(index)
                    .ok_or_else(|| format!("{file}: lost sheet instance path"))?;
                sheet_instances.push(SheetInstance {
                    path: node
                        .text(1)
                        .ok_or_else(|| {
                            format!("{}: sheet instance has no path", source.where_is(index))
                        })?
                        .to_string(),
                    page: node
                        .child("page")
                        .and_then(|n| n.text(1))
                        .unwrap_or_default()
                        .to_string(),
                    node: index,
                });
            }
        }

        Ok(Self {
            source,
            version,
            generator,
            writable,
            uuid,
            paper,
            lib_symbols,
            symbols,
            wires,
            junctions,
            labels,
            no_connects,
            sheets,
            sheet_instances,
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
    /// The sheet's own UUID.
    pub fn uuid(&self) -> &str {
        &self.uuid
    }
    /// Paper size.
    pub fn paper(&self) -> Option<&str> {
        self.paper.as_deref()
    }
    /// Embedded symbol definitions.
    pub fn lib_symbols(&self) -> &[Symbol] {
        &self.lib_symbols
    }
    /// Placed symbols.
    pub fn symbols(&self) -> &[SymbolInstance] {
        &self.symbols
    }
    /// Wire and bus segments.
    pub fn wires(&self) -> &[WireSeg] {
        &self.wires
    }
    /// Junction dots.
    pub fn junctions(&self) -> &[Junction] {
        &self.junctions
    }
    /// Labels of every kind.
    pub fn labels(&self) -> &[LabelItem] {
        &self.labels
    }
    /// Deliberately unconnected markers.
    pub fn no_connects(&self) -> &[NoConnect] {
        &self.no_connects
    }
    /// Placed sub-sheets.
    pub fn sheets(&self) -> &[SubSheet] {
        &self.sheets
    }
    /// The `sheet_instances` block.
    pub fn sheet_instances(&self) -> &[SheetInstance] {
        &self.sheet_instances
    }
    /// A placed symbol by UUID.
    pub fn symbol_by_uuid(&self, uuid: &str) -> Option<&SymbolInstance> {
        self.symbols.iter().find(|s| s.uuid == uuid)
    }
    /// A placed symbol by reference designator.
    pub fn symbol_by_reference(&self, reference: &str) -> Option<&SymbolInstance> {
        self.symbols.iter().find(|s| s.reference == reference)
    }
    /// The reference designator of a symbol UUID, for display only.
    pub fn reference_of(&self, uuid: &str) -> Option<&str> {
        self.symbol_by_uuid(uuid).map(|s| s.reference.as_str())
    }
    /// `Reference.Pin` for a terminal, which is how a person reads it.
    pub fn display(&self, pin: &PinId) -> String {
        match self.reference_of(&pin.symbol) {
            Some(reference) => format!("{reference}.{}", pin.number),
            None => format!("{}.{}", pin.symbol, pin.number),
        }
    }

    /// Where terminal `reference`.`number` connects on this sheet, in sheet nanometres: the pin
    /// anchor a wire or a label must end on to join it. Every unit placed under `reference` is
    /// searched, so a pin of a split symbol is found on the unit that draws it.
    pub fn terminal_at(&self, reference: &str, number: &str) -> Result<Point> {
        let mut placed = false;
        for symbol in self.symbols.iter().filter(|s| s.reference == reference) {
            placed = true;
            if let Some((_, at, _)) = self
                .pin_anchors(symbol)?
                .into_iter()
                .find(|(pin, _, _)| pin == number)
            {
                return Ok(at);
            }
        }
        Err(if placed {
            format!("{reference} has no pin {number:?} on {}", self.source.file())
        } else {
            format!("{} places no symbol {reference}", self.source.file())
        })
    }

    /// The pin anchors of one placed symbol, in sheet nanometres, with the
    /// electrical role each pin declares.
    pub fn pin_anchors(
        &self,
        instance: &SymbolInstance,
    ) -> Result<Vec<(String, Point, ElectricalType)>> {
        let definition = self
            .lib_symbols
            .iter()
            .find(|s| s.name == instance.lib_id)
            .ok_or_else(|| {
                format!(
                    "{}: lib_symbols has no definition for {:?}",
                    self.source.where_is(instance.node),
                    instance.lib_id
                )
            })?;
        let transform = Transform::of(
            instance.rotation_mdeg,
            instance.mirror.as_deref(),
            &self.source.where_is(instance.node),
        )?;
        let mut out = Vec::new();
        // A split symbol's instance carries its own unit's pins and those every unit shares.
        let unit = instance.unit;
        for pin in definition
            .pins
            .iter()
            .filter(|p| p.unit == 0 || p.unit == unit)
        {
            let local = transform.apply(pin.at);
            out.push((
                pin.number.clone(),
                [instance.at[0] + local[0], instance.at[1] + local[1]],
                pin.electrical,
            ));
        }
        Ok(out)
    }

    /// The connected-terminal partition of this sheet alone, treating it as the
    /// root. Use [`flatten`] for a hierarchy.
    pub fn graph(&self) -> Result<SheetGraph> {
        let mut builder = GraphBuilder::default();
        self.contribute(&mut builder, "/")?;
        Ok(builder.finish())
    }

    /// Add this sheet's terminals and connections to a design-wide builder at one
    /// sheet instance path.
    fn contribute(&self, builder: &mut GraphBuilder, path: &str) -> Result<()> {
        for instance in &self.symbols {
            let definition = self.lib_symbols.iter().find(|s| s.name == instance.lib_id);
            for (number, at, electrical) in self.pin_anchors(instance)? {
                let hidden = definition.and_then(|s| s.pin(&number)).is_some_and(|p| p.hidden);
                builder.terminal(
                    PinId {
                        path: path.to_string(),
                        symbol: instance.uuid.clone(),
                        number,
                    },
                    path,
                    at,
                    electrical,
                    hidden,
                );
            }
        }
        for sheet in &self.sheets {
            for port in &sheet.ports {
                builder.terminal(
                    PinId {
                        path: path.to_string(),
                        symbol: sheet.uuid.clone(),
                        number: port.name.clone(),
                    },
                    path,
                    port.at,
                    port.electrical,
                    false,
                );
            }
        }
        for wire in &self.wires {
            if wire.bus {
                // A bus carries named members, not a single terminal group; its
                // geometry is kept but contributes no pin connection here.
                continue;
            }
            builder.wire(path, wire.a, wire.b);
        }
        for junction in &self.junctions {
            builder.mark(path, junction.at);
        }
        for label in &self.labels {
            let scope = match label.kind {
                LabelKind::Global => String::new(),
                LabelKind::Local | LabelKind::Hierarchical => path.to_string(),
            };
            builder.label(path, label.at, scope, label.kind, label.text.clone());
        }
        for nc in &self.no_connects {
            builder.no_connect(path, nc.at);
        }
        Ok(())
    }

    /// Electrical membership of geometric sites, including wire ends,
    /// labels and junctions. Extraction uses exactly the same crossing rule
    /// as the flattened graph. No probe introduces a new site.
    pub(crate) fn site_pins(&self)->Result<BTreeMap<Point,std::sync::Arc<BTreeSet<PinId>>>>{
        let mut b=GraphBuilder::default();
        self.contribute(&mut b,"/")?;
        b.connect();
        let mut groups=BTreeMap::<usize,BTreeSet<PinId>>::new();
        for (pin,site,_) in std::mem::take(&mut b.terminals){
            groups.entry(b.root(site)).or_default().insert(pin);
        }
        let groups=groups.into_iter().map(|(root,g)|(root,std::sync::Arc::new(g))).collect::<BTreeMap<_,_>>();
        let mut out=BTreeMap::new();
        for ((_,point),site) in std::mem::take(&mut b.sites){
            out.insert(point,groups.get(&b.root(site)).cloned().unwrap_or_default());
        }
        Ok(out)
    }

    /// Remove a wire by UUID. The partition changes; nothing else does.
    pub fn remove_wire(&mut self, uuid: &str) -> Result<()> {
        let wire = self
            .wires
            .iter()
            .find(|w| w.uuid == uuid)
            .ok_or_else(|| format!("{}: no wire {uuid}", self.source.file()))?;
        let node = wire.node;
        self.source.rewrite(&[Rewrite::Delete { node }])?;
        self.reload()
    }

    /// Add a wire between two points.
    pub fn add_wire(&mut self, a: Point, b: Point, uuid: &str) -> Result<()> {
        if !is_uuid(uuid) {
            return Err(format!(
                "{}: wire identity {uuid:?} is not a UUID",
                self.source.file()
            ));
        }
        if self.wires.iter().any(|w| w.uuid == uuid) {
            return Err(format!(
                "{}: wire {uuid} already exists",
                self.source.file()
            ));
        }
        self.source.rewrite(&[Rewrite::Append {
            parent: 0,
            node: wire_node(a, b, uuid),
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

/// The `(wire ...)` node for a segment.
pub fn wire_node(a: Point, b: Point, uuid: &str) -> Node {
    let num = |v: i64| Node::Atom(Atom::number(nm_to_mm(v)));
    Node::list(
        "wire",
        vec![
            Node::list(
                "pts",
                vec![
                    Node::list("xy", vec![num(a[0]), num(a[1])]),
                    Node::list("xy", vec![num(b[0]), num(b[1])]),
                ],
            ),
            Node::list(
                "stroke",
                vec![
                    Node::list("width", vec![Node::Atom(Atom::number("0"))]),
                    Node::list("type", vec![Node::Atom(Atom::symbol("default"))]),
                ],
            ),
            Node::list("uuid", vec![Node::Atom(Atom::string(uuid))]),
        ],
    )
}

/// The `(junction ...)` node for a dot.
pub fn junction_node(at: Point, uuid: &str) -> Node {
    let num = |v: i64| Node::Atom(Atom::number(nm_to_mm(v)));
    Node::list(
        "junction",
        vec![
            Node::list("at", vec![num(at[0]), num(at[1])]),
            Node::list("diameter", vec![Node::Atom(Atom::number("0"))]),
            Node::list(
                "color",
                vec![
                    Node::Atom(Atom::number("0")),
                    Node::Atom(Atom::number("0")),
                    Node::Atom(Atom::number("0")),
                    Node::Atom(Atom::number("0")),
                ],
            ),
            Node::list("uuid", vec![Node::Atom(Atom::string(uuid))]),
        ],
    )
}

/// A symbol instance to author onto a sheet. The fields are everything the
/// `(symbol ...)` form needs that the sheet cannot supply on its own; `project`
/// and `path` come from the sheet being written into, so the `(instances ...)`
/// entry names the same sheet instance the existing placements do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedSymbol {
    /// `lib_id`, which must name a definition in the sheet's `lib_symbols`.
    pub lib_id: String,
    /// Reference designator.
    pub reference: String,
    /// Value text.
    pub value: String,
    /// Placement anchor in sheet nanometres.
    pub at: Point,
    /// Placement rotation in millidegrees. Quarter turns only.
    pub rotation_mdeg: i32,
    /// Which unit of a multi-unit symbol.
    pub unit: u8,
    /// The footprint the library definition names (`Nickname:Name`), written as the instance's
    /// hidden `Footprint` property as KiCad copies it on placement; `None` when it names none.
    pub footprint: Option<String>,
    /// Fresh identity.
    pub uuid: String,
    /// Project name for the `(instances ...)` entry.
    pub project: String,
    /// Sheet instance path for the `(instances ...)` entry.
    pub path: String,
}

/// The `(symbol ...)` instance node, in the field order the reference sheet uses:
/// `lib_id`, `at`, `unit`, `uuid`, the `Reference` and `Value` properties, the hidden
/// `Footprint` property when the definition names one, then `instances`. Per-pin
/// `(pin ...)` entries are deliberately omitted — the pin anchors come from
/// `lib_symbols`, and KiCad assigns those identities itself on its next save rather
/// than this codec inventing them.
pub fn symbol_node(placed: &PlacedSymbol) -> Node {
    let num = |v: i64| Node::Atom(Atom::number(nm_to_mm(v)));
    let angle = Node::Atom(Atom::number(mdeg_to_deg(placed.rotation_mdeg)));
    let effects = Node::list(
        "effects",
        vec![Node::list(
            "font",
            vec![Node::list("size", vec![num(1_270_000), num(1_270_000)])],
        )],
    );
    let property = |key: &str, value: &str, offset: i64| {
        Node::list(
            "property",
            vec![
                Node::Atom(Atom::string(key)),
                Node::Atom(Atom::string(value)),
                Node::list(
                    "at",
                    vec![
                        num(placed.at[0]),
                        num(placed.at[1] + offset),
                        Node::Atom(Atom::number("0")),
                    ],
                ),
                effects.clone(),
            ],
        )
    };
    Node::list(
        "symbol",
        vec![
            Node::list(
                "lib_id",
                vec![Node::Atom(Atom::string(placed.lib_id.clone()))],
            ),
            Node::list("at", vec![num(placed.at[0]), num(placed.at[1]), angle]),
            Node::list(
                "unit",
                vec![Node::Atom(Atom::number(placed.unit.to_string()))],
            ),
            Node::list("uuid", vec![Node::Atom(Atom::string(placed.uuid.clone()))]),
            property("Reference", &placed.reference, -2_540_000),
            property("Value", &placed.value, 2_540_000),
        ]
        .into_iter()
        .chain(placed.footprint.as_deref().map(|footprint| {
            Node::list(
                "property",
                vec![
                    Node::Atom(Atom::string("Footprint")),
                    Node::Atom(Atom::string(footprint)),
                    Node::list(
                        "at",
                        vec![
                            num(placed.at[0]),
                            num(placed.at[1]),
                            Node::Atom(Atom::number("0")),
                        ],
                    ),
                    Node::list("hide", vec![Node::Atom(Atom::symbol("yes"))]),
                    effects.clone(),
                ],
            )
        }))
        .chain([Node::list(
                "instances",
                vec![Node::list(
                    "project",
                    vec![
                        Node::Atom(Atom::string(placed.project.clone())),
                        Node::list(
                            "path",
                            vec![
                                Node::Atom(Atom::string(placed.path.clone())),
                                Node::list(
                                    "reference",
                                    vec![Node::Atom(Atom::string(placed.reference.clone()))],
                                ),
                                Node::list(
                                    "unit",
                                    vec![Node::Atom(Atom::number(placed.unit.to_string()))],
                                ),
                            ],
                        ),
                    ],
                )],
            )])
        .collect(),
    )
}

/// The label node for any of the three kinds, in the field order the reference
/// sheet uses. A label turned to face left is justified right, which is how the
/// reference writes its two ends of the same net.
pub fn label_node(kind: LabelKind, text: &str, at: Point, rotation_mdeg: i32, uuid: &str) -> Node {
    let num = |v: i64| Node::Atom(Atom::number(nm_to_mm(v)));
    let justify = match rotation_mdeg.rem_euclid(360_000) {
        180_000 => "right",
        _ => "left",
    };
    let mut fields = vec![Node::Atom(Atom::string(text))];
    // KiCad rejects shape on a local label. Only ports and global labels have one.
    if kind != LabelKind::Local {
        fields.push(Node::list("shape", vec![Node::Atom(Atom::symbol("passive"))]));
    }
    fields.extend([
        Node::list(
            "at",
            vec![
                num(at[0]),
                num(at[1]),
                Node::Atom(Atom::number(mdeg_to_deg(rotation_mdeg))),
            ],
        ),
        Node::list(
            "effects",
            vec![
                Node::list(
                    "font",
                    vec![Node::list("size", vec![num(1_270_000), num(1_270_000)])],
                ),
                Node::list("justify", vec![Node::Atom(Atom::symbol(justify))]),
            ],
        ),
        Node::list("uuid", vec![Node::Atom(Atom::string(uuid))]),
    ]);
    Node::list(kind.head(), fields)
}

/// Refuse a sheet placement angle that is not a quarter turn, naming the angle
/// rather than rounding it. The schematic format admits no other orientation.
pub fn quarter_turn(rotation_mdeg: i32, whence: &str, what: &str) -> Result<i32> {
    let normalised = rotation_mdeg.rem_euclid(360_000);
    match normalised {
        0 | 90_000 | 180_000 | 270_000 => Ok(normalised),
        other => Err(format!(
            "{whence}: {what} angle {} is not a quarter turn; the schematic format admits 0, 90, 180 and 270 only",
            mdeg_to_deg(other)
        )),
    }
}

/// The placement transform from symbol-local to sheet coordinates. KiCad's
/// library frame has Y upwards and the sheet has Y downwards, which is why the
/// identity placement already negates Y.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transform {
    /// Row one, column one.
    pub x1: i64,
    /// Row one, column two.
    pub y1: i64,
    /// Row two, column one.
    pub x2: i64,
    /// Row two, column two.
    pub y2: i64,
}
impl Transform {
    /// The transform for a quarter-turn rotation and an optional mirror.
    pub fn of(rotation_mdeg: i32, mirror: Option<&str>, whence: &str) -> Result<Self> {
        let base = match quarter_turn(rotation_mdeg, whence, "symbol placement")? {
            0 => Self {
                x1: 1,
                y1: 0,
                x2: 0,
                y2: -1,
            },
            90_000 => Self {
                x1: 0,
                y1: -1,
                x2: -1,
                y2: 0,
            },
            180_000 => Self {
                x1: -1,
                y1: 0,
                x2: 0,
                y2: 1,
            },
            270_000 => Self {
                x1: 0,
                y1: 1,
                x2: 1,
                y2: 0,
            },
            other => {
                return Err(format!(
                    "{whence}: symbol placement angle {} is not a quarter turn, which the schematic format does not allow",
                    mdeg_to_deg(other)
                ));
            }
        };
        let flip = match mirror {
            None => return Ok(base),
            Some("x") => Self {
                x1: 1,
                y1: 0,
                x2: 0,
                y2: -1,
            },
            Some("y") => Self {
                x1: -1,
                y1: 0,
                x2: 0,
                y2: 1,
            },
            Some(other) => {
                return Err(format!("{whence}: (mirror {other}) is neither x nor y"));
            }
        };
        Ok(Self {
            x1: flip.x1 * base.x1 + flip.y1 * base.x2,
            y1: flip.x1 * base.y1 + flip.y1 * base.y2,
            x2: flip.x2 * base.x1 + flip.y2 * base.x2,
            y2: flip.x2 * base.y1 + flip.y2 * base.y2,
        })
    }
    /// Apply the transform to a symbol-local point.
    pub fn apply(&self, point: Point) -> Point {
        [
            self.x1 * point[0] + self.y1 * point[1],
            self.x2 * point[0] + self.y2 * point[1],
        ]
    }
}

#[derive(Default)]
struct GraphBuilder {
    sites: BTreeMap<(String, Point), usize>,
    parent: Vec<usize>,
    segments: Vec<(String, Point, Point)>,
    on_wire: BTreeSet<usize>,
    terminals: Vec<(PinId, usize, ElectricalType)>,
    hidden: BTreeSet<PinId>,
    label_sites: Vec<(usize, String, LabelKind, String)>,
    label_text: BTreeMap<usize, BTreeSet<String>>,
    no_connect: BTreeSet<usize>,
    groups_by_key: BTreeMap<(String, LabelKind, String), Vec<usize>>,
}
impl GraphBuilder {
    fn site(&mut self, scope: &str, at: Point) -> usize {
        let key = (scope.to_string(), at);
        if let Some(found) = self.sites.get(&key) {
            return *found;
        }
        let id = self.parent.len();
        self.parent.push(id);
        self.sites.insert(key, id);
        id
    }
    fn root(&mut self, mut index: usize) -> usize {
        while self.parent[index] != index {
            self.parent[index] = self.parent[self.parent[index]];
            index = self.parent[index];
        }
        index
    }
    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.root(a), self.root(b));
        if ra != rb {
            self.parent[ra.max(rb)] = ra.min(rb);
        }
    }
    fn terminal(&mut self, pin: PinId, scope: &str, at: Point, electrical: ElectricalType, hidden: bool) {
        if hidden {
            self.hidden.insert(pin.clone());
        }
        let site = self.site(scope, at);
        self.terminals.push((pin, site, electrical));
    }
    fn wire(&mut self, scope: &str, a: Point, b: Point) {
        let sa = self.site(scope, a);
        let sb = self.site(scope, b);
        self.union(sa, sb);
        self.on_wire.insert(sa);
        self.on_wire.insert(sb);
        self.segments.push((scope.to_string(), a, b));
    }
    fn mark(&mut self, scope: &str, at: Point) {
        self.site(scope, at);
    }
    fn label(&mut self, scope: &str, at: Point, key_scope: String, kind: LabelKind, text: String) {
        let site = self.site(scope, at);
        self.label_sites
            .push((site, key_scope.clone(), kind, text.clone()));
        self.label_text
            .entry(site)
            .or_default()
            .insert(text.clone());
        self.groups_by_key
            .entry((key_scope, kind, text))
            .or_default()
            .push(site);
    }
    fn no_connect(&mut self, scope: &str, at: Point) {
        let site = self.site(scope, at);
        self.no_connect.insert(site);
    }
    /// Join a parent sheet port to the hierarchical labels of its child instance.
    fn bind_port(&mut self, parent_scope: &str, port: Point, child_scope: &str, name: &str) {
        let site = self.site(parent_scope, port);
        let members = self
            .groups_by_key
            .get(&(
                child_scope.to_string(),
                LabelKind::Hierarchical,
                name.to_string(),
            ))
            .cloned()
            .unwrap_or_default();
        for member in members {
            self.union(site, member);
        }
    }
    fn connect(&mut self) {
        // A notable point sitting on a segment joins that segment, which is how a
        // pin anchor, a junction or a wire end touching another wire connects.
        // Two segments crossing at a point nothing marks stay separate.
        let sites: Vec<(String, Point, usize)> = self
            .sites
            .iter()
            .map(|((scope, at), id)| (scope.clone(), *at, *id))
            .collect();
        let segments = std::mem::take(&mut self.segments);
        for (scope, a, b) in &segments {
            let sa = match self.sites.get(&(scope.clone(), *a)) {
                Some(id) => *id,
                None => continue,
            };
            for (site_scope, point, id) in &sites {
                if site_scope != scope || *id == sa {
                    continue;
                }
                if on_segment(*a, *b, *point) {
                    self.union(sa, *id);
                    self.on_wire.insert(*id);
                }
            }
        }
        // Labels of the same kind, scope and text name the same net.
        let keyed = std::mem::take(&mut self.groups_by_key);
        for members in keyed.values() {
            if let Some(first) = members.first() {
                let first = *first;
                for member in members.iter().skip(1) {
                    self.union(first, *member);
                }
            }
        }

    }
    fn finish(mut self)->SheetGraph{
        self.connect();
        // A terminal is connected when something reaches it: a wire through its
        // anchor, a label on its anchor, another terminal at the same anchor, or
        // a sheet port bound through the hierarchy, which shows up as a component
        // holding more than one site.
        let mut component: BTreeMap<usize, usize> = BTreeMap::new();
        for site in 0..self.parent.len() {
            let root = self.root(site);
            *component.entry(root).or_default() += 1;
        }
        let mut at_site: BTreeMap<usize, usize> = BTreeMap::new();
        for (_, site, _) in &self.terminals {
            *at_site.entry(*site).or_default() += 1;
        }

        let mut by_root: BTreeMap<usize, BTreeSet<PinId>> = BTreeMap::new();
        let mut dangling = Vec::new();
        let mut open = Vec::new();
        let mut isolated = BTreeSet::new();
        let terminals = std::mem::take(&mut self.terminals);
        for (pin, site, electrical) in terminals {
            if self.no_connect.contains(&site) || electrical.is_no_connect() {
                open.push(pin);
                continue;
            }
            let root = self.root(site);
            let attached = self.on_wire.contains(&site)
                || self.label_text.contains_key(&site)
                || component.get(&root).copied().unwrap_or(0) > 1;
            if !attached {
                if at_site.get(&site).copied().unwrap_or(0) <= 1 {
                    dangling.push(pin);
                    continue;
                }
                isolated.insert(root);
            }
            by_root.entry(root).or_default().insert(pin);
        }

        let mut names_by_root: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        let mut qualified_by_root: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        let label_sites = std::mem::take(&mut self.label_sites);
        for (site, scope, _, text) in label_sites {
            let root = self.root(site);
            let qualified = if scope.is_empty() {
                text.clone()
            } else {
                format!("{}/{text}", scope.trim_end_matches('/'))
            };
            qualified_by_root.entry(root).or_default().insert(qualified);
            names_by_root.entry(root).or_default().insert(text);
        }

        let mut ordered: Vec<(usize, BTreeSet<PinId>)> = by_root.into_iter().collect();
        ordered.sort_by(|a, b| a.1.iter().next().cmp(&b.1.iter().next()));
        let mut groups = Vec::new();
        let mut names = BTreeMap::new();
        let mut net_names = BTreeMap::new();
        let mut unwired_stacks = Vec::new();
        for (root, pins) in ordered {
            if pins.len() > 1 && isolated.contains(&root) {
                let mut visible = pins.iter().filter(|p| !self.hidden.contains(*p));
                if let Some(pin) = visible.next()
                    && visible.next().is_none()
                    && pins.iter().all(|p| p.symbol == pin.symbol && p.path == pin.path)
                {
                    unwired_stacks.push(pin.clone());
                }
            }
            if let Some(qualified) = qualified_by_root.remove(&root) {
                net_names.insert(groups.len(), qualified);
            }
            if let Some(texts) = names_by_root.get(&root)
                && !texts.is_empty()
            {
                names.insert(
                    groups.len(),
                    texts.iter().cloned().collect::<Vec<_>>().join(" / "),
                );
            }
            groups.push(pins);
        }
        dangling.sort();
        open.sort();
        SheetGraph {
            groups,
            names,
            net_names,
            dangling,
            unwired_stacks,
            open,
        }
    }
}

/// Whether `p` lies on the closed segment `a`-`b`. Integer arithmetic in `i128`,
/// so no rounding decides a connection.
pub(super) fn on_segment(a: Point, b: Point, p: Point) -> bool {
    let cross = (i128::from(b[0] - a[0])) * (i128::from(p[1] - a[1]))
        - (i128::from(b[1] - a[1])) * (i128::from(p[0] - a[0]));
    if cross != 0 {
        return false;
    }
    let dot = (i128::from(p[0] - a[0])) * (i128::from(b[0] - a[0]))
        + (i128::from(p[1] - a[1])) * (i128::from(b[1] - a[1]));
    if dot < 0 {
        return false;
    }
    let length = (i128::from(b[0] - a[0])).pow(2) + (i128::from(b[1] - a[1])).pow(2);
    dot <= length
}

/// Flatten a hierarchy into one partition. Local labels are namespaced by sheet
/// instance path; global labels stay shared. `files` is keyed by the relative
/// path each `Sheetfile` property names, and `root` is the entry sheet.
pub fn flatten(files: &BTreeMap<String, SheetFile>, root: &str) -> Result<SheetGraph> {
    let mut builder = GraphBuilder::default();
    let mut stack = vec![(root.to_string(), "/".to_string(), 0usize)];
    let mut visited: BTreeSet<String> = BTreeSet::new();
    // Ports are bound only after every sheet instance has contributed its labels,
    // because a port joins the hierarchical labels of a child that may not have
    // been read yet.
    let mut bindings: Vec<(String, Point, String, String)> = Vec::new();
    while let Some((file, path, depth)) = stack.pop() {
        if visited.len()>=4096 {return Err("The design exceeds 4096 sheet instances".into())}
        if depth > MAX_SHEET_DEPTH {
            return Err(format!(
                "{file}: sheet hierarchy deeper than {MAX_SHEET_DEPTH} instances at {path}"
            ));
        }
        let sheet = files
            .get(&file)
            .ok_or_else(|| format!("{root}: sheet instance {path} names missing file {file:?}"))?;
        if !visited.insert(path.clone()) {
            return Err(format!(
                "{file}: sheet instance path {path} occurs twice; sheet UUIDs must be unique"
            ));
        }
        sheet.contribute(&mut builder, &path)?;
        for child in &sheet.sheets {
            if child.file == file {
                return Err(format!(
                    "{}: sheet {:?} places its own file, which is a hierarchy cycle",
                    sheet.source.where_is(child.node),
                    child.name
                ));
            }
            let child_path = if path == "/" {
                format!("/{}", child.uuid)
            } else {
                format!("{path}/{}", child.uuid)
            };
            for port in &child.ports {
                bindings.push((path.clone(), port.at, child_path.clone(), port.name.clone()));
            }
            stack.push((child.file.clone(), child_path, depth + 1));
        }
    }
    for (parent_path, at, child_path, name) in bindings {
        builder.bind_port(&parent_path, at, &child_path, &name);
    }
    Ok(builder.finish())
}

/// A blank but valid project: one root sheet, project-local library tables and no
/// board. Identities are fresh, so two blank projects never collide.
pub fn blank(project: &str) -> (ProjectFile, SheetFile) {
    let mut ids = Identities::fresh();
    blank_seeded(project, &mut ids)
}

/// A blank project from an explicit identity source, which makes the authored
/// bytes reproducible.
pub fn blank_seeded(project: &str, ids: &mut Identities) -> (ProjectFile, SheetFile) {
    blank_root(project, ids.next())
}

fn blank_root(project: &str, root: String) -> (ProjectFile, SheetFile) {
    let text = format!(
        "(kicad_sch (version {SHEET_VERSION}) (generator \"{GENERATOR}\")\n  (uuid \"{root}\") (paper \"A4\")\n  (lib_symbols)\n  (sheet_instances (path \"/\" (page \"1\"))))\n"
    );
    let sheet = SheetFile::parse(&format!("{project}.kicad_sch"), text.as_bytes())
        .unwrap_or_else(|why| unreachable!("authored root sheet must parse: {why}"));
    let mut file = ProjectFile::blank(project, &root);
    file.set_sheets(&[SheetRef {
        uuid: root,
        name: "Root".into(),
    }]);
    (file, sheet)
}

/// Every file a blank project needs, keyed by project-relative path: the project,
/// the root sheet and both library tables. No board.
pub fn blank_files(project: &str, ids: &mut Identities) -> Result<BTreeMap<String, Vec<u8>>> {
    blank_files_for_root(project, &ids.next())
}

/// Reconstruct the exact empty editor seed with a known sheet identity.
/// Comparing all five members protects even changes outside the drawn circuit.
pub fn blank_files_for_root(project: &str, root: &str) -> Result<BTreeMap<String, Vec<u8>>> {
    if !crate::kicad::is_uuid(root) {
        return Err("A blank sheet needs a valid root UUID".into());
    }
    let (mut file, sheet) = blank_root(project, root.to_owned());
    let symbols = SymbolLibrary::blank("Ailuros.kicad_sym")?;
    let sym_table = LibraryTable::blank(TableKind::Symbol);
    let fp_table = LibraryTable::blank(TableKind::Footprint);
    file.set(
        &["libraries", "pinned_symbol_libs"],
        crate::kicad::project::Json::Array(vec![crate::kicad::project::Json::string("Ailuros")]),
    )?;
    Ok(BTreeMap::from([
        (format!("{project}.kicad_pro"), file.write()),
        (format!("{project}.kicad_sch"), sheet.bytes().to_vec()),
        ("Ailuros.kicad_sym".to_string(), symbols.bytes().to_vec()),
        (
            TableKind::Symbol.file().to_string(),
            sym_table.bytes().to_vec(),
        ),
        (
            TableKind::Footprint.file().to_string(),
            fp_table.bytes().to_vec(),
        ),
    ]))
}

/// Open a new project for editing. The project metadata uses JSON. Only
/// the sheet, symbol library and library tables accept S-expression edits.
pub fn blank_sources(
    project: &str,
    ids: &mut Identities,
) -> Result<(ProjectFile, BTreeMap<String, Source>)> {
    let mut files = blank_files(project, ids)?;
    let name = format!("{project}.kicad_pro");
    let bytes = files.remove(&name).ok_or_else(|| format!("Missing {name}"))?;
    let metadata = ProjectFile::parse(&name, &bytes)?;
    let sources = files
        .into_iter()
        .map(|(path, bytes)| Source::parse(&path, &bytes).map(|source| (path, source)))
        .collect::<Result<_>>()?;
    Ok((metadata, sources))
}

fn text_child(source: &Source, parent: usize, head: &str) -> Option<String> {
    source
        .child_named(parent, head)
        .and_then(|i| source.node(i))
        .and_then(|n| n.text(1))
        .map(str::to_string)
}

fn required_uuid(source: &Source, index: usize, construct: &str) -> Result<String> {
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

fn read_instance(source: &Source, index: usize) -> Result<SymbolInstance> {
    let at = source.where_is(index);
    let lib_id = text_child(source, index, "lib_id")
        .ok_or_else(|| format!("{at}: symbol instance has no (lib_id ...)"))?;
    let uuid = required_uuid(source, index, "symbol instance")?;
    let (position, rotation_mdeg) = read_at(source, index)?;
    let unit = text_child(source, index, "unit")
        .and_then(|t| t.parse::<u32>().ok())
        .unwrap_or(1);
    let mirror = text_child(source, index, "mirror");
    let mut properties = Vec::new();
    for property in source.children_named(index, "property") {
        let node = source
            .node(property)
            .ok_or_else(|| format!("{at}: lost property"))?;
        let key = node
            .text(1)
            .ok_or_else(|| format!("{}: property has no key", source.where_is(property)))?
            .to_string();
        let value = node.text(2).unwrap_or_default().to_string();
        let (pat, protation) = match source.child_named(property, "at") {
            Some(_) => read_at(source, property)?,
            None => ([0, 0], 0),
        };
        properties.push(Property {
            key,
            value,
            at: pat,
            rotation_mdeg: protation,
            hidden: read_flag(source, property, "hide"),
            node: property,
        });
    }
    let find = |key: &str| {
        properties
            .iter()
            .find(|p| p.key == key)
            .map(|p| p.value.clone())
    };
    let mut pin_uuids = BTreeMap::new();
    for pin in source.children_named(index, "pin") {
        let node = source.node(pin).ok_or_else(|| format!("{at}: lost pin"))?;
        let number = node
            .text(1)
            .ok_or_else(|| format!("{}: sheet pin has no number", source.where_is(pin)))?
            .to_string();
        if let Some(pin_uuid) = source.uuid(pin) {
            pin_uuids.insert(number, pin_uuid.to_string());
        }
    }
    let mut instances = Vec::new();
    if let Some(block) = source.child_named(index, "instances") {
        for project in source.children_named(block, "project") {
            let pnode = source
                .node(project)
                .ok_or_else(|| format!("{at}: lost project instance"))?;
            let name = pnode.text(1).unwrap_or_default().to_string();
            for path in source.children_named(project, "path") {
                let node = source
                    .node(path)
                    .ok_or_else(|| format!("{at}: lost instance path"))?;
                instances.push(InstancePath {
                    project: name.clone(),
                    path: node
                        .text(1)
                        .ok_or_else(|| format!("{}: instance has no path", source.where_is(path)))?
                        .to_string(),
                    reference: node
                        .child("reference")
                        .and_then(|n| n.text(1))
                        .unwrap_or_default()
                        .to_string(),
                    unit: node
                        .child("unit")
                        .and_then(|n| n.text(1))
                        .and_then(|t| t.parse().ok())
                        .unwrap_or(1),
                });
            }
        }
    }
    Ok(SymbolInstance {
        lib_id,
        uuid,
        reference: find("Reference").unwrap_or_default(),
        value: find("Value").unwrap_or_default(),
        footprint: find("Footprint"),
        unit,
        at: position,
        rotation_mdeg,
        mirror,
        properties,
        pin_uuids,
        instances,
        node: index,
    })
}

fn read_subsheet(source: &Source, index: usize) -> Result<SubSheet> {
    let at = source.where_is(index);
    let uuid = required_uuid(source, index, "sheet")?;
    let (position, _) = read_at(source, index)?;
    let size = crate::kicad::symbol::read_xy(source, index, "size")?;
    let mut name = String::new();
    let mut file = String::new();
    for property in source.children_named(index, "property") {
        let node = source
            .node(property)
            .ok_or_else(|| format!("{at}: lost sheet property"))?;
        match node.text(1) {
            Some("Sheetname") => name = node.text(2).unwrap_or_default().to_string(),
            Some("Sheetfile") => file = node.text(2).unwrap_or_default().to_string(),
            _ => {}
        }
    }
    if file.trim().is_empty() {
        return Err(format!("{at}: sheet {name:?} has no Sheetfile property"));
    }
    if file.contains("..") || file.starts_with('/') || file.contains('\\') {
        return Err(format!(
            "{at}: sheet {name:?} Sheetfile {file:?} is absolute or escapes the project"
        ));
    }
    let mut ports = Vec::new();
    for pin in source.children_named(index, "pin") {
        let node = source
            .node(pin)
            .ok_or_else(|| format!("{at}: lost sheet pin"))?;
        let port_name = node
            .text(1)
            .ok_or_else(|| format!("{}: sheet pin has no name", source.where_is(pin)))?
            .to_string();
        let electrical = match node.text(2) {
            Some(text) => ElectricalType::parse(text, &source.where_is(pin))?,
            None => ElectricalType::Passive,
        };
        let (port_at, rotation_mdeg) = read_at(source, pin)?;
        ports.push(SheetPort {
            name: port_name,
            electrical,
            at: port_at,
            rotation_mdeg,
            uuid: required_uuid(source, pin, "sheet pin")?,
            node: pin,
        });
    }
    Ok(SubSheet {
        uuid,
        at: position,
        size,
        name,
        file,
        ports,
        node: index,
    })
}

/// The span of a construct, for a read-only boundary report.
pub fn span_of(source: &Source, node: usize) -> Option<Span> {
    source.span(node)
}
