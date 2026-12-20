//! `.kicad_sym` symbol libraries, and the identical `symbol` grammar that
//! schematics embed under `lib_symbols`.
//!
//! Pins, properties, graphic items and `extends` relationships are typed. Every
//! other construct inside a symbol is kept as [`Graphic::Other`], which names it
//! and keeps its node, so nothing is dropped and an editor can explain what it
//! cannot touch. Authoring a new symbol gives it a fresh UUID; a symbol read from
//! a file keeps the UUID it already had.
use crate::kicad::sexpr::{Atom, Node, Rewrite, Source};
use crate::kicad::{
    Identities, SYMBOL_VERSION, deg_to_mdeg, mdeg_to_deg, mm_to_nm, nm_to_mm, version_support,
};
use crate::{Point, Result};

/// Maximum symbols in one library.
pub const MAX_SYMBOLS: usize = 4096;
/// Maximum pins on one symbol.
pub const MAX_PINS: usize = 1024;
/// Maximum depth of an `extends` chain.
pub const MAX_EXTENDS: usize = 8;

/// A pin's electrical role, which the rule checks read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ElectricalType {
    /// `input`.
    Input,
    /// `output`.
    Output,
    /// `bidirectional`.
    Bidirectional,
    /// `tri_state`.
    TriState,
    /// `passive`.
    Passive,
    /// `free`.
    Free,
    /// `unspecified`.
    Unspecified,
    /// `power_in`.
    PowerIn,
    /// `power_out`.
    PowerOut,
    /// `open_collector`.
    OpenCollector,
    /// `open_emitter`.
    OpenEmitter,
    /// `no_connect`.
    NoConnect,
}
impl ElectricalType {
    /// The KiCad spelling.
    pub fn name(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
            Self::Bidirectional => "bidirectional",
            Self::TriState => "tri_state",
            Self::Passive => "passive",
            Self::Free => "free",
            Self::Unspecified => "unspecified",
            Self::PowerIn => "power_in",
            Self::PowerOut => "power_out",
            Self::OpenCollector => "open_collector",
            Self::OpenEmitter => "open_emitter",
            Self::NoConnect => "no_connect",
        }
    }
    /// Read a KiCad spelling.
    pub fn parse(text: &str, whence: &str) -> Result<Self> {
        Ok(match text {
            "input" => Self::Input,
            "output" => Self::Output,
            "bidirectional" => Self::Bidirectional,
            "tri_state" => Self::TriState,
            "passive" => Self::Passive,
            "free" => Self::Free,
            "unspecified" => Self::Unspecified,
            "power_in" => Self::PowerIn,
            "power_out" => Self::PowerOut,
            "open_collector" => Self::OpenCollector,
            "open_emitter" => Self::OpenEmitter,
            "no_connect" => Self::NoConnect,
            other => {
                return Err(format!(
                    "{whence}: pin electrical type {other:?} is outside the KiCad set"
                ));
            }
        })
    }
    /// True when the pin is declared as deliberately unconnected.
    pub fn is_no_connect(self) -> bool {
        self == Self::NoConnect
    }
}

/// A symbol property, which is where `Reference`, `Value` and `Footprint` live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    /// Property key, for example `Reference`.
    pub key: String,
    /// Property value, for example `R1`.
    pub value: String,
    /// Anchor in symbol-local nanometres.
    pub at: Point,
    /// Text rotation in millidegrees.
    pub rotation_mdeg: i32,
    /// Whether the property is hidden on the sheet.
    pub hidden: bool,
    /// Pre-order index of the `(property ...)` node.
    pub node: usize,
}

/// One symbol pin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolPin {
    /// Pin number, the persistent part of a terminal identity.
    pub number: String,
    /// Pin name, which may be `~` for unnamed.
    pub name: String,
    /// Electrical role.
    pub electrical: ElectricalType,
    /// Graphic style, for example `line`.
    pub style: String,
    /// Connection point in symbol-local nanometres. This is the anchor a wire has
    /// to touch, not the body end of the pin.
    pub at: Point,
    /// Direction the pin points, in millidegrees.
    pub orientation_mdeg: i32,
    /// Pin length in nanometres.
    pub length: i64,
    /// Whether the pin is hidden.
    pub hidden: bool,
    /// The unit it is drawn in, from its nested unit symbol `Name_U_S`; 0 for a pin every unit
    /// shares.
    pub unit: u32,
    /// The configurable functions it may take instead, `(alternate "NAME" type style)`.
    pub alternates: Vec<(String, ElectricalType)>,
    /// Pre-order index of the `(pin ...)` node.
    pub node: usize,
}

/// A graphic item inside a symbol body. Unknown constructs become
/// [`Graphic::Other`] rather than being dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Graphic {
    /// `(rectangle (start ...) (end ...))`.
    Rectangle {
        /// First corner.
        start: Point,
        /// Opposite corner.
        end: Point,
    },
    /// `(circle (center ...) (radius ...))`.
    Circle {
        /// Centre.
        center: Point,
        /// Radius in nanometres.
        radius: i64,
    },
    /// `(arc (start ...) (mid ...) (end ...))`.
    Arc {
        /// Start point.
        start: Point,
        /// A point on the arc.
        mid: Point,
        /// End point.
        end: Point,
    },
    /// `(polyline (pts (xy ...) ...))`.
    Polyline {
        /// Vertices.
        points: Vec<Point>,
    },
    /// `(text "..." (at ...))`.
    Text {
        /// Literal text.
        text: String,
        /// Anchor.
        at: Point,
    },
    /// Anything else, kept by name and node so it can be preserved and explained.
    Other {
        /// Head symbol of the construct.
        construct: String,
        /// Pre-order index of the node.
        node: usize,
    },
}
impl Graphic {
    /// The head symbol of the construct this graphic came from.
    pub fn construct(&self) -> &str {
        match self {
            Self::Rectangle { .. } => "rectangle",
            Self::Circle { .. } => "circle",
            Self::Arc { .. } => "arc",
            Self::Polyline { .. } => "polyline",
            Self::Text { .. } => "text",
            Self::Other { construct, .. } => construct,
        }
    }
}

/// One symbol definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    /// Symbol name. Inside a schematic this is `Nickname:Name`.
    pub name: String,
    /// The symbol this one derives from, when it declares `(extends ...)`.
    pub extends: Option<String>,
    /// Stable identity, present when the file carries one.
    pub uuid: Option<String>,
    /// Properties in file order.
    pub properties: Vec<Property>,
    /// Every pin of every unit, in file order.
    pub pins: Vec<SymbolPin>,
    /// Graphic items of every unit.
    pub graphics: Vec<Graphic>,
    /// Names of the nested unit symbols, for example `R_Test_1_1`.
    pub units: Vec<String>,
    /// Pre-order index of the `(symbol ...)` node.
    pub node: usize,
}
impl Symbol {
    /// One property by key.
    pub fn property(&self, key: &str) -> Option<&Property> {
        self.properties.iter().find(|p| p.key == key)
    }
    /// One pin by number.
    pub fn pin(&self, number: &str) -> Option<&SymbolPin> {
        self.pins.iter().find(|p| p.number == number)
    }
    /// The part of the name after the library nickname.
    pub fn short_name(&self) -> &str {
        self.name
            .split_once(':')
            .map(|(_, n)| n)
            .unwrap_or(&self.name)
    }
}

/// Read a `(symbol ...)` node. Shared by `.kicad_sym` and the `lib_symbols` block
/// of a `.kicad_sch`.
pub fn read_symbol(source: &Source, index: usize) -> Result<Symbol> {
    let node = source
        .node(index)
        .ok_or_else(|| format!("{}: no symbol node {index}", source.file()))?;
    let name = node
        .text(1)
        .ok_or_else(|| format!("{}: symbol has no name", source.where_is(index)))?
        .to_string();
    let mut symbol = Symbol {
        name,
        extends: node
            .child("extends")
            .and_then(|n| n.text(1))
            .map(str::to_string),
        uuid: source.uuid(index).map(str::to_string),
        properties: Vec::new(),
        pins: Vec::new(),
        graphics: Vec::new(),
        units: Vec::new(),
        node: index,
    };
    read_body(source, index, &mut symbol, 0)?;
    if symbol.pins.len() > MAX_PINS {
        return Err(format!(
            "{}: symbol {:?} declares {} pins, above the {MAX_PINS} limit",
            source.where_is(index),
            symbol.name,
            symbol.pins.len()
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    for pin in &symbol.pins {
        if !seen.insert(pin.number.clone()) {
            return Err(format!(
                "{}: symbol {:?} repeats pin number {:?}; a terminal identity would be ambiguous",
                source.where_is(pin.node),
                symbol.name,
                pin.number
            ));
        }
    }
    Ok(symbol)
}

fn read_body(source: &Source, index: usize, out: &mut Symbol, unit: u32) -> Result<()> {
    for child in source.children(index) {
        let node = source
            .node(child)
            .ok_or_else(|| format!("{}: lost node {child}", source.file()))?;
        let Some(head) = node.head() else { continue };
        match head {
            "property" => out.properties.push(read_property(source, child)?),
            "pin" => {
                let mut pin = read_pin(source, child)?;
                pin.unit = unit;
                out.pins.push(pin);
            }
            "symbol" => {
                let name = node.text(1).unwrap_or_default().to_string();
                // `Name_U_S`: U is the unit, 0 for what every unit shares.
                let number = name
                    .rsplit('_')
                    .nth(1)
                    .and_then(|u| u.parse::<u32>().ok())
                    .unwrap_or(0);
                out.units.push(name);
                read_body(source, child, out, number)?;
            }
            "rectangle" => out.graphics.push(Graphic::Rectangle {
                start: read_xy(source, child, "start")?,
                end: read_xy(source, child, "end")?,
            }),
            "circle" => out.graphics.push(Graphic::Circle {
                center: read_xy(source, child, "center")?,
                radius: read_scalar(source, child, "radius")?,
            }),
            "arc" => out.graphics.push(Graphic::Arc {
                start: read_xy(source, child, "start")?,
                mid: read_xy(source, child, "mid")?,
                end: read_xy(source, child, "end")?,
            }),
            "polyline" => out.graphics.push(Graphic::Polyline {
                points: read_pts(source, child)?,
            }),
            "text" => out.graphics.push(Graphic::Text {
                text: node.text(1).unwrap_or_default().to_string(),
                at: read_at(source, child)?.0,
            }),
            // Declarations, not geometry; they stay in the bytes untouched.
            "extends" | "uuid" | "pin_names" | "pin_numbers" | "in_bom" | "on_board"
            | "exclude_from_sim" | "power" | "embedded_fonts" => {}
            other => out.graphics.push(Graphic::Other {
                construct: other.to_string(),
                node: child,
            }),
        }
    }
    Ok(())
}

fn read_property(source: &Source, index: usize) -> Result<Property> {
    let node = source
        .node(index)
        .ok_or_else(|| format!("{}: lost property {index}", source.file()))?;
    let key = node
        .text(1)
        .ok_or_else(|| format!("{}: property has no key", source.where_is(index)))?
        .to_string();
    let value = node
        .text(2)
        .ok_or_else(|| format!("{}: property {key:?} has no value", source.where_is(index)))?
        .to_string();
    let (at, rotation_mdeg) = match source.child_named(index, "at") {
        Some(_) => read_at(source, index)?,
        None => ([0, 0], 0),
    };
    Ok(Property {
        key,
        value,
        at,
        rotation_mdeg,
        hidden: read_flag(source, index, "hide"),
        node: index,
    })
}

fn read_pin(source: &Source, index: usize) -> Result<SymbolPin> {
    let node = source
        .node(index)
        .ok_or_else(|| format!("{}: lost pin {index}", source.file()))?;
    let at = source.where_is(index);
    let electrical = ElectricalType::parse(
        node.text(1)
            .ok_or_else(|| format!("{at}: pin has no electrical type"))?,
        &at,
    )?;
    let style = node
        .text(2)
        .ok_or_else(|| format!("{at}: pin has no graphic style"))?
        .to_string();
    let (position, orientation_mdeg) = read_at(source, index)?;
    Ok(SymbolPin {
        number: node
            .child("number")
            .and_then(|n| n.text(1))
            .ok_or_else(|| format!("{at}: pin has no (number ...)"))?
            .to_string(),
        name: node
            .child("name")
            .and_then(|n| n.text(1))
            .unwrap_or("~")
            .to_string(),
        electrical,
        style,
        at: position,
        orientation_mdeg,
        length: read_scalar(source, index, "length").unwrap_or(0),
        hidden: read_flag(source, index, "hide"),
        unit: 0,
        alternates: node
            .children("alternate")
            .filter_map(|a| {
                let name = a.text(1)?.to_string();
                let kind = ElectricalType::parse(a.text(2)?, &at).ok()?;
                Some((name, kind))
            })
            .collect(),
        node: index,
    })
}

/// Read an `(at x y [angle])` child, in nanometres and millidegrees.
pub fn read_at(source: &Source, index: usize) -> Result<(Point, i32)> {
    let at = source
        .child_named(index, "at")
        .ok_or_else(|| format!("{}: construct has no (at ...)", source.where_is(index)))?;
    let node = source
        .node(at)
        .ok_or_else(|| format!("{}: lost (at ...)", source.file()))?;
    let whence = source.where_is(at);
    let x = mm_to_nm(
        node.text(1)
            .ok_or_else(|| format!("{whence}: (at ...) has no x"))?,
        &whence,
    )?;
    let y = mm_to_nm(
        node.text(2)
            .ok_or_else(|| format!("{whence}: (at ...) has no y"))?,
        &whence,
    )?;
    let angle = match node.text(3) {
        Some(text) => deg_to_mdeg(text, &whence)?,
        None => 0,
    };
    Ok(([x, y], angle))
}

/// Read a two-number child such as `(start x y)`.
pub fn read_xy(source: &Source, index: usize, head: &str) -> Result<Point> {
    let child = source
        .child_named(index, head)
        .ok_or_else(|| format!("{}: construct has no ({head} ...)", source.where_is(index)))?;
    let node = source
        .node(child)
        .ok_or_else(|| format!("{}: lost ({head} ...)", source.file()))?;
    let whence = source.where_is(child);
    Ok([
        mm_to_nm(
            node.text(1)
                .ok_or_else(|| format!("{whence}: ({head} ...) has no x"))?,
            &whence,
        )?,
        mm_to_nm(
            node.text(2)
                .ok_or_else(|| format!("{whence}: ({head} ...) has no y"))?,
            &whence,
        )?,
    ])
}

/// Read a single-number child such as `(radius r)` or `(width w)`.
pub fn read_scalar(source: &Source, index: usize, head: &str) -> Result<i64> {
    let child = source
        .child_named(index, head)
        .ok_or_else(|| format!("{}: construct has no ({head} ...)", source.where_is(index)))?;
    let node = source
        .node(child)
        .ok_or_else(|| format!("{}: lost ({head} ...)", source.file()))?;
    let whence = source.where_is(child);
    mm_to_nm(
        node.text(1)
            .ok_or_else(|| format!("{whence}: ({head} ...) has no value"))?,
        &whence,
    )
}

/// Read a `(pts (xy ...) ...)` child.
pub fn read_pts(source: &Source, index: usize) -> Result<Vec<Point>> {
    let pts = source
        .child_named(index, "pts")
        .ok_or_else(|| format!("{}: construct has no (pts ...)", source.where_is(index)))?;
    let mut out = Vec::new();
    for xy in source.children_named(pts, "xy") {
        let node = source
            .node(xy)
            .ok_or_else(|| format!("{}: lost (xy ...)", source.file()))?;
        let whence = source.where_is(xy);
        out.push([
            mm_to_nm(
                node.text(1)
                    .ok_or_else(|| format!("{whence}: (xy ...) has no x"))?,
                &whence,
            )?,
            mm_to_nm(
                node.text(2)
                    .ok_or_else(|| format!("{whence}: (xy ...) has no y"))?,
                &whence,
            )?,
        ]);
    }
    Ok(out)
}

/// Read a `(flag yes)` child, also accepting the bare `flag` spelling.
pub fn read_flag(source: &Source, index: usize, head: &str) -> bool {
    if let Some(child) = source.child_named(index, head)
        && let Some(node) = source.node(child)
    {
        return !matches!(node.text(1), Some("no"));
    }
    source
        .node(index)
        .map(|n| {
            n.items()
                .iter()
                .skip(1)
                .any(|i| matches!(i, Node::Atom(a) if !a.quoted() && a.text() == head))
        })
        .unwrap_or(false)
}

/// A symbol to author.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolDraft {
    /// Symbol name, without a library nickname.
    pub name: String,
    /// Reference prefix, for example `R`.
    pub reference: String,
    /// Default value, for example `1k`.
    pub value: String,
    /// Optional body rectangle in symbol-local nanometres.
    pub body: Option<(Point, Point)>,
    /// Hide pin names on the sheet.
    pub hide_pin_names: bool,
    /// Hide pin numbers on the sheet.
    pub hide_pin_numbers: bool,
    /// Pins to draw.
    pub pins: Vec<PinDraft>,
    /// Further properties after `Reference` and `Value`, in order: the footprint a symbol names,
    /// a package limit. Each is written hidden when `hidden` is set.
    pub properties: Vec<DraftProperty>,
}
/// One further property of an authored symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftProperty {
    /// Property key, for example `Footprint`.
    pub key: String,
    /// Property value, for example `Ailuros:J1_Test`.
    pub value: String,
    /// Whether the property is hidden on the sheet.
    pub hidden: bool,
}
/// A pin to author.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinDraft {
    /// Pin number.
    pub number: String,
    /// Pin name, `~` for unnamed.
    pub name: String,
    /// Electrical role.
    pub electrical: ElectricalType,
    /// Connection point in symbol-local nanometres.
    pub at: Point,
    /// Direction in millidegrees.
    pub orientation_mdeg: i32,
    /// Pin length in nanometres.
    pub length: i64,
    /// The unit of a split symbol it is drawn in, from 1.
    pub unit: u8,
    /// The configurable functions it may take instead: name and electrical role.
    pub alternates: Vec<(String, ElectricalType)>,
    /// Hidden: a further pin stacked under a visible one at the same connection point, which is
    /// how KiCad lands one function on several pads.
    pub hidden: bool,
}

/// A parsed `.kicad_sym`.
#[derive(Clone, Debug)]
pub struct SymbolLibrary {
    source: Source,
    version: u32,
    generator: Option<String>,
    writable: bool,
    symbols: Vec<Symbol>,
}

impl SymbolLibrary {
    /// Parse a symbol library.
    pub fn parse(file: &str, bytes: &[u8]) -> Result<Self> {
        let source = Source::parse(file, bytes)?;
        if source.kind() != "kicad_symbol_lib" {
            return Err(format!(
                "{file}: root construct {:?} is not kicad_symbol_lib",
                source.kind()
            ));
        }
        let version = read_version(&source, "kicad_symbol_lib")?;
        let writable = version_support(file, "kicad_symbol_lib", version, SYMBOL_VERSION)?;
        let generator = source
            .child_named(0, "generator")
            .and_then(|i| source.node(i))
            .and_then(|n| n.text(1))
            .map(str::to_string);
        let nodes = source.children_named(0, "symbol");
        if nodes.len() > MAX_SYMBOLS {
            return Err(format!(
                "{file}: {} symbols exceeds the {MAX_SYMBOLS} limit",
                nodes.len()
            ));
        }
        let mut symbols = Vec::new();
        for index in nodes {
            let symbol = read_symbol(&source, index)?;
            if symbols.iter().any(|s: &Symbol| s.name == symbol.name) {
                return Err(format!(
                    "{}: duplicate symbol name {:?}",
                    source.where_is(index),
                    symbol.name
                ));
            }
            symbols.push(symbol);
        }
        Ok(Self {
            source,
            version,
            generator,
            writable,
            symbols,
        })
    }

    /// An empty project library.
    pub fn blank(file: &str) -> Result<Self> {
        let text = format!(
            "(kicad_symbol_lib (version {SYMBOL_VERSION}) (generator \"{}\"))\n",
            crate::kicad::GENERATOR
        );
        Self::parse(file, text.as_bytes())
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
    /// Every symbol.
    pub fn symbols(&self) -> &[Symbol] {
        &self.symbols
    }
    /// One symbol by name, accepting a `Nickname:Name` spelling.
    pub fn symbol(&self, name: &str) -> Option<&Symbol> {
        let short = name.split_once(':').map(|(_, n)| n).unwrap_or(name);
        self.symbols
            .iter()
            .find(|s| s.name == name || s.short_name() == short)
    }

    /// The pins of a symbol with its `extends` chain resolved. A derived symbol
    /// inherits the pins of its base unless it declares its own.
    pub fn resolved_pins(&self, name: &str) -> Result<Vec<SymbolPin>> {
        let mut current = self
            .symbol(name)
            .ok_or_else(|| format!("{}: no symbol {name:?}", self.source.file()))?;
        let mut hops = 0;
        let mut seen = std::collections::BTreeSet::new();
        loop {
            if !current.pins.is_empty() {
                break;
            }
            let Some(base) = current.extends.clone() else {
                break;
            };
            hops += 1;
            if hops > MAX_EXTENDS || !seen.insert(base.clone()) {
                return Err(format!(
                    "{}: symbol {name:?} extends a cycle or a chain deeper than {MAX_EXTENDS}",
                    self.source.where_is(current.node)
                ));
            }
            current = self.symbol(&base).ok_or_else(|| {
                format!(
                    "{}: symbol {name:?} extends unknown symbol {base:?}",
                    self.source.where_is(current.node)
                )
            })?;
        }
        Ok(current.pins.clone())
    }

    /// Author a new symbol with a fresh UUID. Returns that UUID. Refuses to
    /// replace an existing symbol, so an existing symbol always keeps its own
    /// identity.
    pub fn add_symbol(&mut self, draft: &SymbolDraft, ids: &mut Identities) -> Result<String> {
        self.check_draft(draft)?;
        let uuid = ids.next();
        self.source.rewrite(&[Rewrite::Append {
            parent: 0,
            node: definition_node(draft, Some(&uuid)),
        }])?;
        let file = self.source.file().to_string();
        let bytes = self.source.bytes().to_vec();
        *self = Self::parse(&file, &bytes)?;
        Ok(uuid)
    }

    /// Refuse a draft this library cannot take: a read-only file, an empty or taken name, too
    /// many symbols or pins, an empty or repeated pin number, or a property key that is empty or
    /// repeats one the symbol already writes. [`SymbolLibrary::add_symbol`] and the staged library
    /// edit of [`crate::kicad::edit`] both ask this first.
    pub fn check_draft(&self, draft: &SymbolDraft) -> Result<()> {
        if !self.writable {
            return Err(format!(
                "{}: library version {} is newer than this codec; it stays read-only",
                self.source.file(),
                self.version
            ));
        }
        if draft.name.trim().is_empty() {
            return Err(format!("{}: a symbol needs a name", self.source.file()));
        }
        if self.symbol(&draft.name).is_some() {
            return Err(format!(
                "{}: symbol {:?} already exists; editing it would change its identity",
                self.source.file(),
                draft.name
            ));
        }
        if self.symbols.len() >= MAX_SYMBOLS {
            return Err(format!(
                "{}: symbol limit {MAX_SYMBOLS} reached",
                self.source.file()
            ));
        }
        if draft.pins.len() > MAX_PINS {
            return Err(format!(
                "{}: symbol {:?} would carry {} pins, above the {MAX_PINS} limit",
                self.source.file(),
                draft.name,
                draft.pins.len()
            ));
        }
        let mut numbers = std::collections::BTreeSet::new();
        for pin in &draft.pins {
            if pin.number.trim().is_empty() || !numbers.insert(&pin.number) {
                return Err(format!(
                    "{}: symbol {:?} has an empty or repeated pin number {:?}",
                    self.source.file(),
                    draft.name,
                    pin.number
                ));
            }
        }
        let mut keys: std::collections::BTreeSet<&str> =
            ["Reference", "Value"].into_iter().collect();
        for property in &draft.properties {
            if property.key.trim().is_empty() || !keys.insert(property.key.as_str()) {
                return Err(format!(
                    "{}: symbol {:?} has an empty or repeated property {:?}",
                    self.source.file(),
                    draft.name,
                    property.key
                ));
            }
        }
        Ok(())
    }
}

/// The text of `name`'s definition in the symbol library `bytes` (`file`), as another library
/// copies it ([`copied_definition`]). A derived symbol is refused: copying it alone would lose the
/// base it extends.
pub fn definition_text(file: &str, bytes: &[u8], name: &str) -> Result<String> {
    // Read as a tree only: a copy needs the definition, not this codec's write support for the
    // library it comes from.
    let source = Source::parse(file, bytes)?;
    if source.kind() != "kicad_symbol_lib" {
        return Err(format!("{file} is not a KiCad symbol library"));
    }
    let node = source
        .children_named(0, "symbol")
        .into_iter()
        .filter_map(|index| source.node(index))
        .find(|node| node.text(1) == Some(name))
        .ok_or_else(|| format!("{file} holds no symbol {name:?}"))?;
    if node.child("extends").is_some() {
        return Err(format!(
            "{file}: {name} derives from another symbol, and a copy of it alone would lose its base"
        ));
    }
    Ok(crate::kicad::sexpr::write(node))
}

/// A symbol definition (`text`, one `(symbol ...)`) as a project library keeps a copy of it:
/// named `name`, its nested units renamed with it (`Old_1_1` → `name_1_1`), without the identity
/// of the library it came from, and its `Footprint` property naming `footprint`, hidden.
pub fn copied_definition(text: &str, name: &str, footprint: &str) -> Result<Node> {
    if name.trim().is_empty() || name.contains(':') || name.contains('/') {
        return Err(format!(
            "{name:?} cannot name a library symbol: it needs a name without ':' or '/'"
        ));
    }
    let source = Source::parse("copied symbol", text.as_bytes())?;
    let root = source.root();
    if root.head() != Some("symbol") {
        return Err("the copied definition is not one (symbol ...)".to_owned());
    }
    if root.child("extends").is_some() {
        return Err("the copied definition derives from another symbol".to_owned());
    }
    let old = root
        .text(1)
        .ok_or("the copied definition has no name")?
        .to_owned();
    let old_short = old.split_once(':').map_or(old.as_str(), |(_, n)| n).to_owned();
    let hidden_footprint = Node::list(
        "property",
        vec![
            Node::Atom(Atom::string("Footprint")),
            Node::Atom(Atom::string(footprint)),
            Node::list(
                "at",
                vec![
                    Node::Atom(Atom::number("0")),
                    Node::Atom(Atom::number("0")),
                    Node::Atom(Atom::number("0")),
                ],
            ),
            Node::list("hide", vec![Node::Atom(Atom::symbol("yes"))]),
            Node::list(
                "effects",
                vec![Node::list(
                    "font",
                    vec![Node::list(
                        "size",
                        vec![
                            Node::Atom(Atom::number("1.27")),
                            Node::Atom(Atom::number("1.27")),
                        ],
                    )],
                )],
            ),
        ],
    );
    let mut items = vec![Node::Atom(Atom::symbol("symbol")), Node::Atom(Atom::string(name))];
    let mut placed_footprint = false;
    for item in root.items().iter().skip(2) {
        match item.head() {
            Some("uuid") => {}
            Some("property") if item.text(1) == Some("Footprint") => {
                if !placed_footprint {
                    items.push(hidden_footprint.clone());
                    placed_footprint = true;
                }
            }
            Some("symbol") => {
                let unit = item.text(1).unwrap_or_default();
                let suffix = unit
                    .strip_prefix(old_short.as_str())
                    .and_then(|rest| rest.strip_prefix('_'))
                    .ok_or_else(|| {
                        format!("unit {unit:?} of {old:?} is not named {old_short}_<unit>_<style>")
                    })?;
                let mut unit_items = item.items().to_vec();
                unit_items[1] = Node::Atom(Atom::string(format!("{name}_{suffix}")));
                items.push(Node::List(unit_items));
            }
            _ => items.push(item.clone()),
        }
    }
    if !placed_footprint {
        // Properties come before the nested units, as KiCad writes them.
        let at = items
            .iter()
            .skip(2)
            .position(|n| n.head() == Some("symbol"))
            .map_or(items.len(), |i| i + 2);
        items.insert(at, hidden_footprint);
    }
    Ok(Node::List(items))
}

/// The `(symbol ...)` definition of a draft. In a `.kicad_sym` it carries `uuid` and the plain
/// name; inside a sheet's `lib_symbols` KiCad names it `Nickname:Name` and gives it no identity of
/// its own. Either way the nested unit is named from the part after the nickname, `Name_1_1`,
/// which is how KiCad names it in both places.
pub fn definition_node(draft: &SymbolDraft, uuid: Option<&str>) -> Node {
    let num = |value: i64| Node::Atom(Atom::number(nm_to_mm(value)));
    let effects = Node::list(
        "effects",
        vec![Node::list(
            "font",
            vec![Node::list("size", vec![num(1_270_000), num(1_270_000)])],
        )],
    );
    let property = |key: &str, value: &str, y: i64| {
        Node::list(
            "property",
            vec![
                Node::Atom(Atom::string(key)),
                Node::Atom(Atom::string(value)),
                Node::list("at", vec![num(0), num(y), Node::Atom(Atom::number("0"))]),
                effects.clone(),
            ],
        )
    };
    let hidden_property = |key: &str, value: &str| {
        Node::list(
            "property",
            vec![
                Node::Atom(Atom::string(key)),
                Node::Atom(Atom::string(value)),
                Node::list("at", vec![num(0), num(0), Node::Atom(Atom::number("0"))]),
                Node::list("hide", vec![Node::Atom(Atom::symbol("yes"))]),
                effects.clone(),
            ],
        )
    };
    let flag = |head: &str| {
        Node::list(
            head,
            vec![Node::list("hide", vec![Node::Atom(Atom::symbol("yes"))])],
        )
    };
    let mut items = vec![Node::Atom(Atom::string(draft.name.clone()))];
    if draft.hide_pin_names {
        items.push(flag("pin_names"));
    }
    if draft.hide_pin_numbers {
        items.push(flag("pin_numbers"));
    }
    items.push(Node::list("in_bom", vec![Node::Atom(Atom::symbol("yes"))]));
    items.push(Node::list(
        "on_board",
        vec![Node::Atom(Atom::symbol("yes"))],
    ));
    if let Some(uuid) = uuid {
        items.push(Node::list("uuid", vec![Node::Atom(Atom::string(uuid))]));
    }
    items.push(property("Reference", &draft.reference, 2_540_000));
    items.push(property("Value", &draft.value, -2_540_000));
    for extra in &draft.properties {
        items.push(if extra.hidden {
            hidden_property(&extra.key, &extra.value)
        } else {
            property(&extra.key, &extra.value, 0)
        });
    }
    let short = draft
        .name
        .split_once(':')
        .map_or(draft.name.as_str(), |(_, name)| name);
    // One nested unit symbol per unit, each with the body and its own pins.
    let units: std::collections::BTreeSet<u8> =
        draft.pins.iter().map(|p| p.unit.max(1)).chain([1]).collect();
    for number in units {
        let mut unit = vec![Node::Atom(Atom::string(format!("{short}_{number}_1")))];
        if let Some((start, end)) = draft.body {
            unit.push(Node::list(
                "rectangle",
                vec![
                    Node::list("start", vec![num(start[0]), num(start[1])]),
                    Node::list("end", vec![num(end[0]), num(end[1])]),
                    Node::list(
                        "stroke",
                        vec![
                            Node::list("width", vec![num(254_000)]),
                            Node::list("type", vec![Node::Atom(Atom::symbol("default"))]),
                        ],
                    ),
                    Node::list(
                        "fill",
                        vec![Node::list("type", vec![Node::Atom(Atom::symbol("none"))])],
                    ),
                ],
            ));
        }
        for pin in draft.pins.iter().filter(|p| p.unit.max(1) == number) {
            let mut fields = vec![
                Node::Atom(Atom::symbol("pin")),
                Node::Atom(Atom::symbol(pin.electrical.name())),
                Node::Atom(Atom::symbol("line")),
                Node::list(
                    "at",
                    vec![
                        num(pin.at[0]),
                        num(pin.at[1]),
                        Node::Atom(Atom::number(mdeg_to_deg(pin.orientation_mdeg))),
                    ],
                ),
                Node::list("length", vec![num(pin.length)]),
            ];
            if pin.hidden {
                fields.push(Node::list("hide", vec![Node::Atom(Atom::symbol("yes"))]));
            }
            fields.push(Node::list(
                "name",
                vec![Node::Atom(Atom::string(pin.name.clone()))],
            ));
            fields.push(Node::list(
                "number",
                vec![Node::Atom(Atom::string(pin.number.clone()))],
            ));
            for (name, kind) in &pin.alternates {
                fields.push(Node::list(
                    "alternate",
                    vec![
                        Node::Atom(Atom::string(name.clone())),
                        Node::Atom(Atom::symbol(kind.name())),
                        Node::Atom(Atom::symbol("line")),
                    ],
                ));
            }
            unit.push(Node::List(fields));
        }
        items.push(Node::List(
            std::iter::once(Node::Atom(Atom::symbol("symbol")))
                .chain(unit)
                .collect(),
        ));
    }
    Node::List(
        std::iter::once(Node::Atom(Atom::symbol("symbol")))
            .chain(items)
            .collect(),
    )
}

/// Read a dated `(version ...)` from the root of a KiCad source.
pub fn read_version(source: &Source, construct: &str) -> Result<u32> {
    let index = source
        .child_named(0, "version")
        .ok_or_else(|| format!("{}: {construct} has no (version ...)", source.file()))?;
    source
        .node(index)
        .and_then(|n| n.text(1))
        .and_then(|t| t.parse::<u32>().ok())
        .ok_or_else(|| {
            format!(
                "{}: {construct} (version ...) is not an integer",
                source.where_is(index)
            )
        })
}
