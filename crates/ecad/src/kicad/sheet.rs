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

pub const MAX_INSTANCES: usize = 8192;
pub const MAX_WIRES: usize = 65_536;
pub const MAX_LABELS: usize = 16_384;
pub const MAX_SHEET_DEPTH: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PinId {
    pub path: String,
    pub symbol: String,
    pub number: String,
}
impl PinId {
    pub fn root(symbol: &str, number: &str) -> Self {
        Self {
            path: "/".into(),
            symbol: symbol.into(),
            number: number.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LabelKind {
    Local,
    Global,
    Hierarchical,
}
impl LabelKind {
    pub fn head(self) -> &'static str {
        match self {
            Self::Local => "label",
            Self::Global => "global_label",
            Self::Hierarchical => "hierarchical_label",
        }
    }
    pub fn parse(head: &str) -> Option<Self> {
        match head {
            "label" => Some(Self::Local),
            "global_label" => Some(Self::Global),
            "hierarchical_label" => Some(Self::Hierarchical),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SymbolInstance {
    pub lib_id: String,
    pub uuid: String,
    pub reference: String,
    pub value: String,
    pub footprint: Option<String>,
    pub unit: u32,
    pub at: Point,
    pub rotation_mdeg: i32,
    pub mirror: Option<String>,
    pub properties: Vec<Property>,
    pub pin_uuids: BTreeMap<String, String>,
    pub instances: Vec<InstancePath>,
    pub node: usize,
}

impl SymbolInstance {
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstancePath {
    pub project: String,
    pub path: String,
    pub reference: String,
    pub unit: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireSeg {
    pub a: Point,
    pub b: Point,
    pub uuid: String,
    pub bus: bool,
    pub node: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Junction {
    pub at: Point,
    pub uuid: String,
    pub node: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelItem {
    pub text: String,
    pub at: Point,
    pub rotation_mdeg: i32,
    pub kind: LabelKind,
    pub uuid: String,
    pub node: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoConnect {
    pub at: Point,
    pub uuid: String,
    pub node: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetPort {
    pub name: String,
    pub electrical: ElectricalType,
    pub at: Point,
    pub rotation_mdeg: i32,
    pub uuid: String,
    pub node: usize,
}

#[derive(Clone, Debug)]
pub struct SubSheet {
    pub uuid: String,
    pub at: Point,
    pub size: Point,
    pub name: String,
    pub file: String,
    pub ports: Vec<SheetPort>,
    pub node: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetInstance {
    pub path: String,
    pub page: String,
    pub node: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SheetGraph {
    pub groups: Vec<BTreeSet<PinId>>,
    pub names: BTreeMap<usize, String>,
    pub net_names: BTreeMap<usize, BTreeSet<String>>,
    pub dangling: Vec<PinId>,
    pub unwired_stacks: Vec<PinId>,
    pub open: Vec<PinId>,
}
impl SheetGraph {
    pub fn group_of(&self, pin: &PinId) -> Option<usize> {
        self.groups.iter().position(|g| g.contains(pin))
    }
    pub fn name_of(&self, pin: &PinId) -> Option<&str> {
        self.names.get(&self.group_of(pin)?).map(String::as_str)
    }
    pub fn not_connected(&self) -> impl Iterator<Item = &PinId> {
        self.dangling
            .iter()
            .chain(&self.unwired_stacks)
            .chain(self.groups.iter().filter(|net| net.len() == 1).flatten())
    }
    pub fn terminals(&self) -> usize {
        self.groups.iter().map(BTreeSet::len).sum()
    }
}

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
    pub fn uuid(&self) -> &str {
        &self.uuid
    }
    pub fn paper(&self) -> Option<&str> {
        self.paper.as_deref()
    }
    pub fn lib_symbols(&self) -> &[Symbol] {
        &self.lib_symbols
    }
    pub fn symbols(&self) -> &[SymbolInstance] {
        &self.symbols
    }
    pub fn wires(&self) -> &[WireSeg] {
        &self.wires
    }
    pub fn junctions(&self) -> &[Junction] {
        &self.junctions
    }
    pub fn labels(&self) -> &[LabelItem] {
        &self.labels
    }
    pub fn no_connects(&self) -> &[NoConnect] {
        &self.no_connects
    }
    pub fn sheets(&self) -> &[SubSheet] {
        &self.sheets
    }
    pub fn sheet_instances(&self) -> &[SheetInstance] {
        &self.sheet_instances
    }
    pub fn symbol_by_uuid(&self, uuid: &str) -> Option<&SymbolInstance> {
        self.symbols.iter().find(|s| s.uuid == uuid)
    }
    pub fn symbol_by_reference(&self, reference: &str) -> Option<&SymbolInstance> {
        self.symbols.iter().find(|s| s.reference == reference)
    }
    pub fn reference_of(&self, uuid: &str) -> Option<&str> {
        self.symbol_by_uuid(uuid).map(|s| s.reference.as_str())
    }
    pub fn display(&self, pin: &PinId) -> String {
        match self.reference_of(&pin.symbol) {
            Some(reference) => format!("{reference}.{}", pin.number),
            None => format!("{}.{}", pin.symbol, pin.number),
        }
    }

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

    pub fn graph(&self) -> Result<SheetGraph> {
        let mut builder = GraphBuilder::default();
        self.contribute(&mut builder, "/")?;
        Ok(builder.finish())
    }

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedSymbol {
    pub lib_id: String,
    pub reference: String,
    pub value: String,
    pub at: Point,
    pub rotation_mdeg: i32,
    pub unit: u8,
    pub footprint: Option<String>,
    pub uuid: String,
    pub project: String,
    pub path: String,
}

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

pub fn label_node(kind: LabelKind, text: &str, at: Point, rotation_mdeg: i32, uuid: &str) -> Node {
    let num = |v: i64| Node::Atom(Atom::number(nm_to_mm(v)));
    let justify = match rotation_mdeg.rem_euclid(360_000) {
        180_000 => "right",
        _ => "left",
    };
    let mut fields = vec![Node::Atom(Atom::string(text))];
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transform {
    pub x1: i64,
    pub y1: i64,
    pub x2: i64,
    pub y2: i64,
}
impl Transform {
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

pub fn flatten(files: &BTreeMap<String, SheetFile>, root: &str) -> Result<SheetGraph> {
    let mut builder = GraphBuilder::default();
    let mut stack = vec![(root.to_string(), "/".to_string(), 0usize)];
    let mut visited: BTreeSet<String> = BTreeSet::new();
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

pub fn blank(project: &str) -> (ProjectFile, SheetFile) {
    let mut ids = Identities::fresh();
    blank_seeded(project, &mut ids)
}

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

pub fn blank_files(project: &str, ids: &mut Identities) -> Result<BTreeMap<String, Vec<u8>>> {
    blank_files_for_root(project, &ids.next())
}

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

pub fn span_of(source: &Source, node: usize) -> Option<Span> {
    source.span(node)
}
