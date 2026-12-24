use crate::kicad::sexpr::{Atom, Node, Source};
use crate::kicad::symbol::{
    Property, read_at, read_flag, read_pts, read_scalar, read_version, read_xy,
};
use crate::kicad::{FOOTPRINT_VERSION, mdeg_to_deg, mm_to_nm, nm_to_mm, version_support};
use crate::{Point, Result};

pub const MAX_PADS: usize = 4096;
pub const MAX_GRAPHICS: usize = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PadKind {
    ThruHole,
    Smd,
    Connect,
    NpThruHole,
}
impl PadKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::ThruHole => "thru_hole",
            Self::Smd => "smd",
            Self::Connect => "connect",
            Self::NpThruHole => "np_thru_hole",
        }
    }
    pub fn parse(text: &str, whence: &str) -> Result<Self> {
        Ok(match text {
            "thru_hole" => Self::ThruHole,
            "smd" => Self::Smd,
            "connect" => Self::Connect,
            "np_thru_hole" => Self::NpThruHole,
            other => {
                return Err(format!(
                    "{whence}: pad kind {other:?} is outside the KiCad set (thru_hole, smd, connect, np_thru_hole)"
                ));
            }
        })
    }
    pub fn conducts(self) -> bool {
        !matches!(self, Self::NpThruHole)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PadShape {
    Circle,
    Rect,
    Oval,
    RoundRect {
        ratio: Option<String>,
    },
    Custom,
}
impl PadShape {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Circle => "circle",
            Self::Rect => "rect",
            Self::Oval => "oval",
            Self::RoundRect { .. } => "roundrect",
            Self::Custom => "custom",
        }
    }
    pub fn corner_radius(&self, size: [i64; 2]) -> Result<i64> {
        let side = size[0].min(size[1]);
        if side <= 0 {
            return Err("a land needs positive dimensions".into());
        }
        let ratio = match self {
            Self::Circle | Self::Oval => return Ok(side / 2),
            Self::Rect => return Ok(0),
            Self::Custom => return Err("a custom pad needs its original outline".into()),
            Self::RoundRect { ratio } => ratio.as_deref().unwrap_or("0.25"),
        };
        let invalid = || format!("corner ratio {ratio:?} must be a decimal from 0 to 0.5");
        let (whole, decimals) = ratio.split_once('.').unwrap_or((ratio, ""));
        if whole.is_empty() || !whole.bytes().all(|d| d == b'0')
            || !decimals.bytes().all(|d| d.is_ascii_digit())
        {
            return Err(invalid());
        }
        let digits = decimals.trim_end_matches('0');
        if digits.is_empty() {
            return Ok(0);
        }
        let scale = u32::try_from(digits.len()).map_err(|_| invalid())?;
        let unit = i128::from(10).checked_pow(scale).ok_or_else(invalid)?;
        let fraction = digits.parse::<i128>().map_err(|_| invalid())?;
        if fraction > unit / 2 {
            return Err(invalid());
        }
        let scaled = fraction.checked_mul(i128::from(side))
            .and_then(|n| n.checked_add(unit / 2))
            .ok_or_else(|| format!("corner ratio {ratio:?} exceeds the supported precision"))?;
        Ok(((scaled / unit) as i64).min(side / 2))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrillHole {
    Circle(i64),
    Oval(Point),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drill {
    pub hole: DrillHole,
    pub offset: Point,
}
impl Drill {
    pub fn extent(&self) -> i64 {
        match self.hole {
            DrillHole::Circle(d) => d,
            DrillHole::Oval([w, h]) => w.max(h),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pad {
    pub number: String,
    pub kind: PadKind,
    pub shape: PadShape,
    pub at: Point,
    pub rotation_mdeg: i32,
    pub size: Point,
    pub drill: Option<Drill>,
    pub layers: Vec<String>,
    pub uuid: Option<String>,
    pub node: usize,
}
impl Pad {
    pub fn spans_all_copper(&self) -> bool {
        self.layers.iter().any(|l| l == "*.Cu")
    }
    pub fn copper_layers(&self, board: &[String]) -> Vec<String> {
        if !self.kind.conducts() {
            return Vec::new();
        }
        if self.spans_all_copper() {
            return board.to_vec();
        }
        self.layers
            .iter()
            .filter(|l| l.ends_with(".Cu"))
            .cloned()
            .collect()
    }
    pub fn enclosing_radius(&self) -> i64 {
        let [w, h] = self.size;
        match self.shape {
            PadShape::Circle => w.max(h) / 2,
            _ => {
                let half = [(w / 2) as f64, (h / 2) as f64];
                (half[0].hypot(half[1])).ceil() as i64
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FpGraphic {
    Line {
        start: Point,
        end: Point,
        width: i64,
        layer: String,
    },
    Rect {
        start: Point,
        end: Point,
        layer: String,
        filled: bool,
    },
    Circle {
        center: Point,
        end: Point,
        layer: String,
    },
    Arc {
        start: Point,
        mid: Point,
        end: Point,
        width: i64,
        layer: String,
    },
    Poly {
        points: Vec<Point>,
        layer: String,
    },
    Text {
        kind: String,
        text: String,
        at: Point,
        layer: String,
    },
    Other {
        construct: String,
        node: usize,
    },
}

#[derive(Clone, Debug)]
pub struct Footprint {
    pub name: String,
    pub version: Option<u32>,
    pub generator: Option<String>,
    pub layer: String,
    pub attr: Vec<String>,
    pub properties: Vec<Property>,
    pub pads: Vec<Pad>,
    pub graphics: Vec<FpGraphic>,
    pub node: usize,
}
impl Footprint {
    pub fn pad(&self, number: &str) -> Option<&Pad> {
        self.pads.iter().find(|p| p.number == number)
    }
    pub fn property(&self, key: &str) -> Option<&str> {
        self.properties
            .iter()
            .find(|p| p.key == key)
            .map(|p| p.value.as_str())
    }
    pub fn check_supported(&self, source: &Source) -> Result<()> {
        for pad in &self.pads {
            let at = source.where_is(pad.node);
            if pad.kind.conducts() && pad.copper_layers(&[]).is_empty() && !pad.spans_all_copper() {
                return Err(format!(
                    "{at}: pad {:?} claims no copper layer, so its connectivity is undefined",
                    pad.number
                ));
            }
            if pad.size[0] <= 0 || pad.size[1] <= 0 {
                return Err(format!(
                    "{at}: pad {:?} has a non-positive size",
                    pad.number
                ));
            }
        }
        for graphic in &self.graphics {
            if let FpGraphic::Other { construct, node } = graphic
                && matches!(construct.as_str(), "zone" | "group")
            {
                return Err(format!(
                    "{}: footprint carries ({construct} ...), whose copper this codec does not model",
                    source.where_is(*node)
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct FootprintFile {
    source: Source,
    writable: bool,
    footprint: Footprint,
}
impl FootprintFile {
    pub fn parse(file: &str, bytes: &[u8]) -> Result<Self> {
        let source = Source::parse(file, bytes)?;
        if source.kind() != "footprint" {
            return Err(format!(
                "{file}: root construct {:?} is not footprint",
                source.kind()
            ));
        }
        let version = read_version(&source, "footprint")?;
        let writable = version_support(file, "footprint", version, FOOTPRINT_VERSION)?;
        let footprint = read_footprint(&source, 0)?;
        footprint.check_supported(&source)?;
        Ok(Self {
            source,
            writable,
            footprint,
        })
    }
    pub fn source(&self) -> &Source {
        &self.source
    }
    pub fn bytes(&self) -> &[u8] {
        self.source.bytes()
    }
    pub fn footprint(&self) -> &Footprint {
        &self.footprint
    }
    pub fn writable(&self) -> bool {
        self.writable
    }
}

pub fn read_footprint(source: &Source, index: usize) -> Result<Footprint> {
    let node = source
        .node(index)
        .ok_or_else(|| format!("{}: no footprint node {index}", source.file()))?;
    let name = node
        .text(1)
        .ok_or_else(|| format!("{}: footprint has no name", source.where_is(index)))?
        .to_string();
    let version = source
        .child_named(index, "version")
        .and_then(|i| source.node(i))
        .and_then(|n| n.text(1))
        .and_then(|t| t.parse::<u32>().ok());
    let generator = source
        .child_named(index, "generator")
        .and_then(|i| source.node(i))
        .and_then(|n| n.text(1))
        .map(str::to_string);
    let layer = source
        .child_named(index, "layer")
        .and_then(|i| source.node(i))
        .and_then(|n| n.text(1))
        .ok_or_else(|| {
            format!(
                "{}: footprint {name:?} has no (layer ...)",
                source.where_is(index)
            )
        })?
        .to_string();
    let mut attr = Vec::new();
    if let Some(a) = source.child_named(index, "attr")
        && let Some(n) = source.node(a)
    {
        attr = n
            .items()
            .iter()
            .skip(1)
            .filter_map(|i| match i {
                Node::Atom(atom) => Some(atom.text().to_string()),
                Node::List(_) => None,
            })
            .collect();
    }
    let pad_nodes = source.children_named(index, "pad");
    if pad_nodes.len() > MAX_PADS {
        return Err(format!(
            "{}: footprint {name:?} has {} pads, above the {MAX_PADS} limit",
            source.where_is(index),
            pad_nodes.len()
        ));
    }
    let mut pads = Vec::new();
    for pad in pad_nodes {
        pads.push(read_pad(source, pad)?);
    }
    let mut properties = Vec::new();
    for property in source.children_named(index, "property") {
        let pnode = source
            .node(property)
            .ok_or_else(|| format!("{}: lost property", source.file()))?;
        let key = pnode
            .text(1)
            .ok_or_else(|| format!("{}: property has no key", source.where_is(property)))?
            .to_string();
        let value = pnode.text(2).unwrap_or_default().to_string();
        let (at, rotation_mdeg) = match source.child_named(property, "at") {
            Some(_) => read_at(source, property)?,
            None => ([0, 0], 0),
        };
        properties.push(Property {
            key,
            value,
            at,
            rotation_mdeg,
            hidden: read_flag(source, property, "hide"),
            node: property,
        });
    }
    let mut graphics = Vec::new();
    for child in source.children(index) {
        let gnode = source
            .node(child)
            .ok_or_else(|| format!("{}: lost node {child}", source.file()))?;
        let Some(head) = gnode.head() else { continue };
        let layer_of = |head: &str| -> Result<String> {
            source
                .child_named(child, "layer")
                .and_then(|i| source.node(i))
                .and_then(|n| n.text(1))
                .map(str::to_string)
                .ok_or_else(|| {
                    format!(
                        "{}: ({head} ...) has no (layer ...)",
                        source.where_is(child)
                    )
                })
        };
        match head {
            "pad"
            | "property"
            | "version"
            | "generator"
            | "generator_version"
            | "layer"
            | "attr"
            | "uuid"
            | "descr"
            | "tags"
            | "tedit"
            | "path"
            | "sheetname"
            | "sheetfile"
            | "autoplace_cost90"
            | "autoplace_cost180"
            | "solder_mask_margin"
            | "solder_paste_margin"
            | "solder_paste_ratio"
            | "clearance"
            | "zone_connect"
            | "thermal_width"
            | "thermal_gap"
            | "at"
            | "embedded_fonts"
            | "model" => {}
            "fp_line" => graphics.push(FpGraphic::Line {
                start: read_xy(source, child, "start")?,
                end: read_xy(source, child, "end")?,
                width: stroke_width(source, child)?,
                layer: layer_of("fp_line")?,
            }),
            "fp_rect" => graphics.push(FpGraphic::Rect {
                start: read_xy(source, child, "start")?,
                end: read_xy(source, child, "end")?,
                layer: layer_of("fp_rect")?,
                filled: read_flag(source, child, "fill"),
            }),
            "fp_circle" => graphics.push(FpGraphic::Circle {
                center: read_xy(source, child, "center")?,
                end: read_xy(source, child, "end")?,
                layer: layer_of("fp_circle")?,
            }),
            "fp_arc" => graphics.push(FpGraphic::Arc {
                start: read_xy(source, child, "start")?,
                mid: read_xy(source, child, "mid")?,
                end: read_xy(source, child, "end")?,
                width: stroke_width(source, child)?,
                layer: layer_of("fp_arc")?,
            }),
            "fp_poly" => graphics.push(FpGraphic::Poly {
                points: read_pts(source, child)?,
                layer: layer_of("fp_poly")?,
            }),
            "fp_text" => graphics.push(FpGraphic::Text {
                kind: gnode.text(1).unwrap_or_default().to_string(),
                text: gnode.text(2).unwrap_or_default().to_string(),
                at: read_at(source, child)?.0,
                layer: layer_of("fp_text")?,
            }),
            other => graphics.push(FpGraphic::Other {
                construct: other.to_string(),
                node: child,
            }),
        }
        if graphics.len() > MAX_GRAPHICS {
            return Err(format!(
                "{}: footprint {name:?} exceeds the {MAX_GRAPHICS} graphic item limit",
                source.where_is(index)
            ));
        }
    }
    Ok(Footprint {
        name,
        version,
        generator,
        layer,
        attr,
        properties,
        pads,
        graphics,
        node: index,
    })
}

fn stroke_width(source: &Source, index: usize) -> Result<i64> {
    if let Some(stroke) = source.child_named(index, "stroke") {
        return read_scalar(source, stroke, "width");
    }
    read_scalar(source, index, "width")
}

pub fn read_pad(source: &Source, index: usize) -> Result<Pad> {
    let node = source
        .node(index)
        .ok_or_else(|| format!("{}: no pad node {index}", source.file()))?;
    let at = source.where_is(index);
    let number = node
        .text(1)
        .ok_or_else(|| format!("{at}: pad has no number"))?
        .to_string();
    let kind = PadKind::parse(
        node.text(2)
            .ok_or_else(|| format!("{at}: pad {number:?} has no kind"))?,
        &at,
    )?;
    let shape_text = node
        .text(3)
        .ok_or_else(|| format!("{at}: pad {number:?} has no shape"))?;
    let shape = match shape_text {
        "circle" => PadShape::Circle,
        "rect" => PadShape::Rect,
        "oval" => PadShape::Oval,
        "roundrect" => {
            let bad = |reason: &str| format!("{at}: pad {number:?}: {reason}");
            let mut fields = node.children("roundrect_rratio");
            let ratio = if let Some(field) = fields.next() {
                if fields.next().is_some() || field.items().len() != 2 {
                    return Err(bad("expected one corner ratio"));
                }
                Some(field.text(1).ok_or_else(|| bad("missing corner ratio"))?.to_owned())
            } else {
                None
            };
            PadShape::RoundRect { ratio }
        }
        "custom" => PadShape::Custom,
        other => {
            return Err(format!(
                "{at}: pad {number:?} shape {other:?} is outside the KiCad set (circle, rect, oval, roundrect, custom)"
            ));
        }
    };
    let (position, rotation_mdeg) = read_at(source, index)?;
    let size = read_xy(source, index, "size")?;
    if matches!(shape, PadShape::RoundRect { .. }) {
        shape.corner_radius(size).map_err(|why| format!("{at}: pad {number:?}: {why}"))?;
    } else if node.child("roundrect_rratio").is_some() {
        return Err(format!("{at}: pad {number:?}: only a roundrect has a corner ratio"));
    }
    let drill = match source.child_named(index, "drill") {
        Some(d) => Some(read_drill(source, d, &number)?),
        None => None,
    };
    if drill.is_some() && matches!(kind, PadKind::Smd | PadKind::Connect) {
        return Err(format!(
            "{at}: pad {number:?} is {} yet declares a drill",
            kind.name()
        ));
    }
    if drill.is_none() && matches!(kind, PadKind::ThruHole | PadKind::NpThruHole) {
        return Err(format!(
            "{at}: pad {number:?} is {} yet declares no drill",
            kind.name()
        ));
    }
    let layers = source
        .child_named(index, "layers")
        .and_then(|i| source.node(i))
        .map(|n| {
            n.items()
                .iter()
                .skip(1)
                .filter_map(|i| match i {
                    Node::Atom(atom) => Some(atom.text().to_string()),
                    Node::List(_) => None,
                })
                .collect::<Vec<_>>()
        })
        .ok_or_else(|| format!("{at}: pad {number:?} has no (layers ...)"))?;
    Ok(Pad {
        number,
        kind,
        shape,
        at: position,
        rotation_mdeg,
        size,
        drill,
        layers,
        uuid: source.uuid(index).map(str::to_string),
        node: index,
    })
}

fn read_drill(source: &Source, index: usize, number: &str) -> Result<Drill> {
    let node = source
        .node(index)
        .ok_or_else(|| format!("{}: lost drill", source.file()))?;
    let at = source.where_is(index);
    let items = node.items();
    let oval = matches!(items.get(1), Some(Node::Atom(a)) if !a.quoted() && a.text() == "oval");
    let first = if oval { 2 } else { 1 };
    let value = |slot: usize| -> Result<i64> {
        let text = match items.get(slot) {
            Some(Node::Atom(a)) => a.text(),
            _ => {
                return Err(format!("{at}: pad {number:?} drill is missing a dimension"));
            }
        };
        mm_to_nm(text, &at)
    };
    let hole = if oval {
        DrillHole::Oval([value(first)?, value(first + 1)?])
    } else {
        DrillHole::Circle(value(first)?)
    };
    let offset = match source.child_named(index, "offset") {
        Some(_) => read_xy(source, index, "offset")?,
        None => [0, 0],
    };
    match hole {
        DrillHole::Circle(d) if d <= 0 => {
            return Err(format!("{at}: pad {number:?} drill is not positive"));
        }
        DrillHole::Oval([w, h]) if w <= 0 || h <= 0 => {
            return Err(format!("{at}: pad {number:?} slot is not positive"));
        }
        _ => {}
    }
    Ok(Drill { hole, offset })
}

pub fn pad_node(pad: &Pad, net: Option<&str>) -> Node {
    let num = |value: i64| Node::Atom(Atom::number(nm_to_mm(value)));
    let mut items = vec![
        Node::Atom(Atom::symbol("pad")),
        Node::Atom(Atom::string(pad.number.clone())),
        Node::Atom(Atom::symbol(pad.kind.name())),
        Node::Atom(Atom::symbol(pad.shape.name())),
    ];
    let mut at = vec![num(pad.at[0]), num(pad.at[1])];
    if pad.rotation_mdeg != 0 {
        at.push(Node::Atom(Atom::number(mdeg_to_deg(pad.rotation_mdeg))));
    }
    items.push(Node::list("at", at));
    items.push(Node::list("size", vec![num(pad.size[0]), num(pad.size[1])]));
    if let Some(drill) = &pad.drill {
        let mut fields = Vec::new();
        match drill.hole {
            DrillHole::Circle(d) => fields.push(num(d)),
            DrillHole::Oval([w, h]) => {
                fields.push(Node::Atom(Atom::symbol("oval")));
                fields.push(num(w));
                fields.push(num(h));
            }
        }
        if drill.offset != [0, 0] {
            fields.push(Node::list(
                "offset",
                vec![num(drill.offset[0]), num(drill.offset[1])],
            ));
        }
        items.push(Node::list("drill", fields));
    }
    items.push(Node::list(
        "layers",
        pad.layers
            .iter()
            .map(|l| Node::Atom(Atom::string(l.clone())))
            .collect(),
    ));
    if let PadShape::RoundRect { ratio: Some(ratio) } = &pad.shape {
        items.push(Node::list(
            "roundrect_rratio",
            vec![Node::Atom(Atom::number(ratio.clone()))],
        ));
    }
    if let Some(net) = net {
        items.push(Node::list("net", vec![Node::Atom(Atom::string(net))]));
    }
    if let Some(uuid) = &pad.uuid {
        items.push(Node::list(
            "uuid",
            vec![Node::Atom(Atom::string(uuid.clone()))],
        ));
    }
    Node::List(items)
}
