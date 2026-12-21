//! `.kicad_mod` footprints, and the identical `footprint` grammar that boards
//! embed as a placement.
//!
//! Pad geometry is typed in full — kind, shape, centre, rotation, size, drill with
//! its offset, and the layer set — which replaces the single-diameter circular pad
//! assumption the first circular-pad reader carried. Millimetre text becomes
//! integer nanometres on read and KiCad's shortest millimetre spelling on write,
//! so an untouched file saves byte for byte. Geometry this codec cannot reason
//! about is refused by [`Footprint::check_supported`] with its source location,
//! before any edit.
use crate::kicad::sexpr::{Atom, Node, Source};
use crate::kicad::symbol::{
    Property, read_at, read_flag, read_pts, read_scalar, read_version, read_xy,
};
use crate::kicad::{FOOTPRINT_VERSION, mdeg_to_deg, mm_to_nm, nm_to_mm, version_support};
use crate::{Point, Result};

/// Maximum pads on one footprint.
pub const MAX_PADS: usize = 4096;
/// Maximum graphic items on one footprint.
pub const MAX_GRAPHICS: usize = 16_384;

/// How a pad attaches to the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PadKind {
    /// Plated through hole, present on every copper layer it lists.
    ThruHole,
    /// Surface mount, present on one copper layer.
    Smd,
    /// Edge connector or test point with no hole.
    Connect,
    /// Unplated hole, mechanical only.
    NpThruHole,
}
impl PadKind {
    /// The KiCad spelling.
    pub fn name(self) -> &'static str {
        match self {
            Self::ThruHole => "thru_hole",
            Self::Smd => "smd",
            Self::Connect => "connect",
            Self::NpThruHole => "np_thru_hole",
        }
    }
    /// Read a KiCad spelling.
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
    /// Whether this kind conducts. An unplated hole does not.
    pub fn conducts(self) -> bool {
        !matches!(self, Self::NpThruHole)
    }
}

/// The outline of a pad.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PadShape {
    /// `circle`: a disc of diameter `size.x`.
    Circle,
    /// `rect`: an axis-aligned rectangle of `size`, before rotation.
    Rect,
    /// `oval`: a stadium of `size`.
    Oval,
    /// `roundrect`: a rectangle with rounded corners. The ratio keeps its original
    /// text so the value round trips exactly.
    RoundRect {
        /// `roundrect_rratio` as written, when present.
        ratio: Option<String>,
    },
    /// `custom`: a primitive-defined outline. Readable, never edited.
    Custom,
}
impl PadShape {
    /// The KiCad spelling.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Circle => "circle",
            Self::Rect => "rect",
            Self::Oval => "oval",
            Self::RoundRect { .. } => "roundrect",
            Self::Custom => "custom",
        }
    }
    /// Corner radius on KiCad's integer nanometre grid. Keep the original
    /// decimal in the source. Never use the default for a malformed field.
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
        // Quantize only once, after multiplication by the shorter side.
        Ok(((scaled / unit) as i64).min(side / 2))
    }
}

/// The hole of a pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrillHole {
    /// A round hole of this diameter in nanometres.
    Circle(i64),
    /// A slot of this width and height in nanometres.
    Oval(Point),
}

/// A pad hole and where it sits inside the pad. KiCad writes the offset as a
/// separate `(offset ...)` child, which is why it is a field here rather than a
/// payload of the variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drill {
    /// Hole geometry.
    pub hole: DrillHole,
    /// The land's centre relative to the pad position, in nanometres, in the pad's own frame:
    /// KiCad drills the hole at the pad position and moves the copper by this offset turned
    /// with the pad (measured with `kicad-cli pcb export gerbers` and `drill`).
    pub offset: Point,
}
impl Drill {
    /// The largest hole dimension, used for clearance questions.
    pub fn extent(&self) -> i64 {
        match self.hole {
            DrillHole::Circle(d) => d,
            DrillHole::Oval([w, h]) => w.max(h),
        }
    }
}

/// One pad.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pad {
    /// Pad number as text. `""` is a mechanical pad with no terminal.
    pub number: String,
    /// How the pad attaches.
    pub kind: PadKind,
    /// Outline.
    pub shape: PadShape,
    /// Centre in footprint-local nanometres.
    pub at: Point,
    /// Pad orientation in millidegrees. Inside a board this is the pad's angle **on the
    /// board**, which already includes the placement's own; in a `.kicad_mod`, whose footprint
    /// stands at 0°, the two are the same.
    pub rotation_mdeg: i32,
    /// Width and height in nanometres.
    pub size: Point,
    /// Hole, when the pad has one.
    pub drill: Option<Drill>,
    /// Layer set as written, including wildcards such as `*.Cu`.
    pub layers: Vec<String>,
    /// Stable identity when the file carries one.
    pub uuid: Option<String>,
    /// Pre-order index of the `(pad ...)` node.
    pub node: usize,
}
impl Pad {
    /// Whether the layer set claims every copper layer.
    pub fn spans_all_copper(&self) -> bool {
        self.layers.iter().any(|l| l == "*.Cu")
    }
    /// The copper layers this pad occupies, resolving `*.Cu` against `board`.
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
    /// The radius of a disc that contains the pad, for bounded proximity tests.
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

/// A footprint graphic item. Unknown constructs are kept by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FpGraphic {
    /// `fp_line`.
    Line {
        /// Start point.
        start: Point,
        /// End point.
        end: Point,
        /// Stroke width in nanometres.
        width: i64,
        /// Layer name.
        layer: String,
    },
    /// `fp_rect`.
    Rect {
        /// First corner.
        start: Point,
        /// Opposite corner.
        end: Point,
        /// Layer name.
        layer: String,
        /// Whether the rectangle is filled.
        filled: bool,
    },
    /// `fp_circle`.
    Circle {
        /// Centre.
        center: Point,
        /// A point on the circumference.
        end: Point,
        /// Layer name.
        layer: String,
    },
    /// `fp_arc`.
    Arc {
        /// Start point.
        start: Point,
        /// A point on the arc.
        mid: Point,
        /// End point.
        end: Point,
        /// Stroke width in nanometres.
        width: i64,
        /// Layer name.
        layer: String,
    },
    /// `fp_poly`.
    Poly {
        /// Vertices.
        points: Vec<Point>,
        /// Layer name.
        layer: String,
    },
    /// `fp_text`.
    Text {
        /// Text kind, for example `reference`.
        kind: String,
        /// Literal text.
        text: String,
        /// Anchor.
        at: Point,
        /// Layer name.
        layer: String,
    },
    /// Anything else.
    Other {
        /// Head symbol of the construct.
        construct: String,
        /// Pre-order index of the node.
        node: usize,
    },
}

/// A parsed footprint, either a standalone `.kicad_mod` or a board placement.
#[derive(Clone, Debug)]
pub struct Footprint {
    /// Library name or `Nickname:Name` on a board.
    pub name: String,
    /// Declared format version, when the construct carries one.
    pub version: Option<u32>,
    /// Declared generator.
    pub generator: Option<String>,
    /// Anchor copper layer: `F.Cu` or `B.Cu`.
    pub layer: String,
    /// `attr` flags, for example `through_hole` or `smd`.
    pub attr: Vec<String>,
    /// Properties, which is where `Reference` and `Value` live.
    pub properties: Vec<Property>,
    /// Pads in file order.
    pub pads: Vec<Pad>,
    /// Graphic items.
    pub graphics: Vec<FpGraphic>,
    /// Pre-order index of the `(footprint ...)` node.
    pub node: usize,
}
impl Footprint {
    /// One pad by number.
    pub fn pad(&self, number: &str) -> Option<&Pad> {
        self.pads.iter().find(|p| p.number == number)
    }
    /// The value of a property.
    pub fn property(&self, key: &str) -> Option<&str> {
        self.properties
            .iter()
            .find(|p| p.key == key)
            .map(|p| p.value.as_str())
    }
    /// Refuse geometry whose meaning this codec cannot preserve through an edit.
    /// Reports the first offending construct with its file and line.
    ///
    /// A custom pad is read, not refused: its `(primitives ...)` are local geometry in the pad's
    /// own frame, which [`crate::kicad::edit`] mirrors with the rest of the footprint when a
    /// placement changes face. The typed `size` of such a pad describes its anchor alone, so a
    /// reader that needs the real copper extent has to read the primitives themselves.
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

/// A parsed standalone `.kicad_mod`.
#[derive(Clone, Debug)]
pub struct FootprintFile {
    source: Source,
    writable: bool,
    footprint: Footprint,
}
impl FootprintFile {
    /// Parse a `.kicad_mod`.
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
    /// The parsed source.
    pub fn source(&self) -> &Source {
        &self.source
    }
    /// The bytes to save.
    pub fn bytes(&self) -> &[u8] {
        self.source.bytes()
    }
    /// The footprint.
    pub fn footprint(&self) -> &Footprint {
        &self.footprint
    }
    /// False when the file is newer than this codec.
    pub fn writable(&self) -> bool {
        self.writable
    }
}

/// Read a `(footprint ...)` node, standalone or embedded in a board.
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

/// Read a `(pad ...)` node.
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

/// Build a `(pad ...)` node from typed geometry, in KiCad field order.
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
