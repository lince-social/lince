//! Bounded, data-only KiCad symbol and footprint import. Symbol pins, package contacts, board
//! pads and model terminals are associated explicitly by an attributed revision's manifest: none
//! of those associations is one-to-one.
//!
//! Geometry is typed. A pad becomes a [`Land`] with its [`Hole`] and [`LayerSet`]; `rect`,
//! `oval`, `roundrect` and polygon pads keep their real sizes. Unsupported geometry is refused
//! with its source location before any lossy edit, and an unmapped contact is reported by
//! [`unmapped`] as a precise finding rather than an opaque coverage error.
use crate::{
    Contact, Hole, Id, Land, LayerSet, MAX_OUTLINE, Part, Result, Role, Side, Terminal,
};
use serde::{Deserialize, Serialize};
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(crate) const BYTE_LIMIT: usize = 1 << 20;

/// What a logical terminal associates: its symbol pins, its package contacts,
/// its board pads and its model terminal. None of these is one-to-one.
#[derive(Clone, Debug, Serialize)]
pub struct Mapping {
    pub terminal: Id,
    pub pins: Vec<String>,
    pub pads: Vec<String>,
    pub role: Role,
    pub required: bool,
    pub model_pin: Option<String>,
    /// An intentionally unused package contact: it has no symbol pin and no check asks for it.
    pub unused: bool,
    /// The symbol unit this terminal is drawn in, when the symbol is split.
    pub unit: Option<u8>,
}
#[derive(Deserialize)]
struct MappingRecord {
    terminal: Id,
    #[serde(default)]
    pin: Option<String>,
    #[serde(default)]
    pad: Option<String>,
    #[serde(default)]
    pins: Vec<String>,
    #[serde(default)]
    pads: Vec<String>,
    role: Role,
    required: bool,
    #[serde(default)]
    model_pin: Option<String>,
    #[serde(default)]
    unused: bool,
    #[serde(default)]
    unit: Option<u8>,
}
impl<'de> Deserialize<'de> for Mapping {
    /// A manifest written before schema 2 names one pin and one pad; they become the first
    /// element of each association.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let r = MappingRecord::deserialize(d)?;
        let join = |one: Option<String>, mut many: Vec<String>| {
            if many.is_empty() {
                many.extend(one.filter(|v| !v.is_empty()));
            }
            many
        };
        Ok(Mapping {
            terminal: r.terminal,
            pins: join(r.pin, r.pins),
            pads: join(r.pad, r.pads),
            role: r.role,
            required: r.required,
            model_pin: r.model_pin,
            unused: r.unused,
            unit: r.unit,
        })
    }
}
impl Mapping {
    /// The schema-1 association: one symbol pin on one package contact.
    pub fn one_to_one(
        terminal: Id,
        pin: &str,
        pad: &str,
        role: Role,
        required: bool,
        model_pin: Option<String>,
    ) -> Self {
        Self {
            terminal,
            pins: vec![pin.to_owned()],
            pads: vec![pad.to_owned()],
            role,
            required,
            model_pin,
            unused: false,
            unit: None,
        }
    }
    /// The first symbol pin, empty for an intentionally unused contact.
    pub fn pin(&self) -> &str {
        self.pins.first().map_or("", String::as_str)
    }
    /// The first package contact.
    pub fn pad(&self) -> &str {
        self.pads.first().map_or("", String::as_str)
    }
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Manifest {
    pub library: String,
    pub revision: String,
    pub symbol: String,
    pub footprint: String,
    pub license: String,
    pub mappings: Vec<Mapping>,
}

/// One KiCad S-expression node; the catalogue importer reads properties, pins and models with it.
#[derive(Debug)]
pub(crate) enum S {
    Atom(String),
    List(Vec<S>),
}
impl S {
    pub(crate) fn list(&self) -> &[S] {
        match self {
            Self::List(l) => l,
            _ => &[],
        }
    }
    pub(crate) fn atom(&self) -> Option<&str> {
        match self {
            Self::Atom(a) => Some(a),
            _ => None,
        }
    }
    pub(crate) fn get(&self, index: usize) -> Result<&str> {
        self.list()
            .get(index)
            .and_then(S::atom)
            .ok_or_else(|| "missing KiCad field".to_string())
    }
    pub(crate) fn children<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a S> {
        self.list()
            .iter()
            .filter(move |i| i.get(0).ok() == Some(key))
    }
    pub(crate) fn child(&self, key: &str) -> Result<&S> {
        let mut items = self.list().iter().filter(|i| i.get(0).ok() == Some(key));
        let first = items.next().ok_or_else(|| format!("missing {key}"))?;
        if items.next().is_some() {
            return Err(format!("duplicate {key}"));
        }
        Ok(first)
    }
    fn maybe(&self, key: &str) -> Option<&S> {
        self.list().iter().find(|i| i.get(0).ok() == Some(key))
    }
}
/// The bounded view of one KiCad source the importer and the catalogue read. The text is read
/// once by the shared lossless reader, [`crate::kicad::sexpr::Source`], the same one the KiCad
/// codec edits with, and only then narrowed to this tree of decoded atoms: there is one KiCad
/// reader in `lince-ecad`, and one answer to what a quoted string, an escape or a number is.
/// This view keeps its own tighter bounds (1 MiB, 65,536 nodes, 32 levels), so a catalogue row
/// can never ask more of it than the importer was sized for.
pub(crate) fn parse(input: &str) -> Result<S> {
    view(bounded(input)?.root(), 1)
}
fn bounded(input: &str) -> Result<crate::kicad::sexpr::Source> {
    if input.len() > BYTE_LIMIT {
        return Err("KiCad byte limit".into());
    }
    let source = crate::kicad::sexpr::Source::parse("KiCad source", input.as_bytes())?;
    if source.root().size() > 65_536 {
        return Err("KiCad token limit".into());
    }
    Ok(source)
}
/// One node of the shared reader's tree as the importer's view, refusing past 32 levels.
fn view(node: &crate::kicad::sexpr::Node, depth: usize) -> Result<S> {
    use crate::kicad::sexpr::Node;
    match node {
        Node::Atom(atom) => Ok(S::Atom(atom.text().to_owned())),
        Node::List(items) => {
            if depth > 32 {
                return Err("KiCad depth limit".into());
            }
            items
                .iter()
                .map(|item| view(item, depth + 1))
                .collect::<Result<Vec<_>>>()
                .map(S::List)
        }
    }
}
/// Millimetres to nanometres, exactly: see [`crate::exact_nm`], which refuses a value that
/// would need rounding or would overflow before any lossy edit is proposed.
fn nm(v: &str) -> Result<i64> {
    crate::exact_nm(v)
}
/// A rotation in thousandths of a degree from an exact source decimal.
fn mdeg(v: &str) -> Result<i32> {
    let unsigned = v.strip_prefix('-').unwrap_or(v);
    let (whole, frac) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || !whole.bytes().all(|c| c.is_ascii_digit())
        || frac.len() > 3
        || !frac.bytes().all(|c| c.is_ascii_digit())
    {
        return Err("expected exact degrees to millidegree precision".into());
    }
    let value = whole
        .parse::<i32>()
        .ok()
        .and_then(|x| x.checked_mul(1000))
        .and_then(|x| {
            x.checked_add(frac.parse::<i32>().unwrap_or(0) * 10i32.pow(3 - frac.len() as u32))
        })
        .ok_or("rotation overflow")?;
    Ok(if v.starts_with('-') { -value } else { value })
}
/// Where `needle` first stands in `text`, as a one-based line and column. Every refusal below
/// names the offending object and this location before any lossy edit is proposed.
fn locate(text: &str, needle: &str) -> String {
    match text.find(needle) {
        None => "an unlocated source position".to_string(),
        Some(at) => {
            let line = text[..at].matches('\n').count() + 1;
            let column = at - text[..at].rfind('\n').map_or(0, |n| n + 1) + 1;
            format!("line {line} column {column}")
        }
    }
}
/// Use the parsed nodes, including escaped or bare names and arbitrary whitespace.
/// The symbol library can contain many parts with the same pin numbers.
fn located(input: &str, symbol: Option<&str>) -> Result<(S, BTreeMap<String, String>)> {
    let source = bounded(input)?;
    let tree = view(source.root(), 1)?;
    let mut fields = Vec::new();
    if let Some(name) = symbol {
        for top in source.children_named(0, "symbol") {
            if source.node(top).and_then(|n| n.text(1)) != Some(name) {
                continue;
            }
            for unit in std::iter::once(top).chain(source.children_named(top, "symbol")) {
                fields.extend(source.children_named(unit, "pin").into_iter()
                    .filter_map(|ix| source.child_named(ix, "number")));
            }
        }
        fields.sort_unstable();
    } else {
        fields = source.children_named(0, "pad");
    }
    // Visit each byte at most once, even with thousands of contacts.
    let (mut offset, mut line, mut start) = (0, 1, 0);
    let mut sites = BTreeMap::new();
    for ix in fields {
        let Some(name) = source.node(ix).and_then(|n| n.text(1)) else { continue };
        let at = source.span(ix).ok_or("missing KiCad source position")?.start;
        for (dx, byte) in input.as_bytes()[offset..at].iter().enumerate() {
            if *byte == b'\n' {
                line += 1;
                start = offset + dx + 1;
            }
        }
        offset = at;
        sites.insert(name.to_owned(), format!("line {line} column {}", at - start + 1));
    }
    Ok((tree, sites))
}
fn site<'a>(sites: &'a BTreeMap<String, String>, name: &str) -> Result<&'a str> {
    sites.get(name).map(String::as_str)
        .ok_or_else(|| format!("missing source position for contact {name}"))
}
/// Whether a pin is hidden: `(hide yes)`, or the bare `hide` older files write.
fn hidden(pin: &S) -> bool {
    pin.list().iter().any(|item| match item {
        S::Atom(word) => word == "hide",
        S::List(_) => item.get(0).ok() == Some("hide") && item.get(1).ok() != Some("no"),
    })
}
fn pin_role(kind: &str, role: &Role) -> bool {
    matches!(
        (kind, role),
        ("input", Role::Input)
            | ("output", Role::Output)
            | ("power_in", Role::Supply | Role::Reference)
            | ("power_out", Role::PowerSource | Role::ReferenceSource)
            | (
                "passive",
                Role::Passive | Role::PowerSource | Role::ReferenceSource
            )
    )
}

/// A symbol pin or a package contact the manifest never names, with its source location.
/// A board edit needs this before it can ask for a connection that does not exist.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Unmapped {
    pub what: &'static str,
    pub name: String,
    pub at: String,
}

/// The symbol pins and package contacts of this revision, by name, with their nodes.
fn surfaces<'a>(
    manifest: &Manifest,
    symbol: &'a S,
    footprint: &'a S,
) -> Result<(BTreeMap<&'a str, &'a S>, BTreeMap<&'a str, &'a S>)> {
    let mut symbols = symbol
        .children("symbol")
        .filter(|s| s.get(1).ok() == Some(manifest.symbol.as_str()));
    let unit = symbols.next().ok_or("symbol absent")?;
    if symbols.next().is_some() || unit.children("extends").next().is_some() {
        return Err("ambiguous or derived symbol".into());
    }
    let mut pins = BTreeMap::new();
    for part in std::iter::once(unit).chain(unit.children("symbol")) {
        for pin in part.children("pin") {
            if pins.insert(pin.child("number")?.get(1)?, pin).is_some() {
                return Err("ambiguous symbol pin".into());
            }
        }
    }
    let mut pads = BTreeMap::new();
    for pad in footprint.children("pad") {
        if pads.insert(pad.get(1)?, pad).is_some() {
            return Err("stacked pads unsupported".into());
        }
    }
    Ok((pins, pads))
}

/// The unit each symbol pin of this revision is drawn in, read from the name of the unit symbol
/// that holds it (`U_Test_2_1` is unit 2, body style 1). Unit 0 is drawn in every unit.
fn pin_units<'a>(manifest: &Manifest, symbol: &'a S) -> BTreeMap<&'a str, u8> {
    let mut units = BTreeMap::new();
    for top in symbol
        .children("symbol")
        .filter(|s| s.get(1).ok() == Some(manifest.symbol.as_str()))
    {
        for part in top.children("symbol") {
            let unit = part
                .get(1)
                .ok()
                .and_then(|name| name.strip_prefix(manifest.symbol.as_str()))
                .and_then(|rest| rest.strip_prefix('_'))
                .and_then(|rest| rest.split_once('_'))
                .and_then(|(unit, _style)| unit.parse::<u8>().ok());
            for pin in part.children("pin") {
                if let (Some(unit), Ok(number)) = (unit, pin.child("number").and_then(|n| n.get(1))) {
                    units.insert(number, unit);
                }
            }
        }
    }
    units
}

/// Every symbol pin and package contact this manifest leaves unmapped, each with its source
/// location. An empty list is the only state in which a part may reach the board.
pub fn unmapped(
    manifest: &Manifest,
    symbol_file: &str,
    footprint_file: &str,
) -> Result<Vec<Unmapped>> {
    let (root, pin_sites) = located(symbol_file, Some(&manifest.symbol))?;
    let (footprint, pad_sites) = located(footprint_file, None)?;
    if root.get(0)? != "kicad_symbol_lib" || footprint.get(0)? != "footprint" {
        return Err("wrong KiCad library or footprint".into());
    }
    let symbol = &root;
    let (pins, pads) = surfaces(manifest, symbol, &footprint)?;
    let named_pins: BTreeSet<&str> = manifest
        .mappings
        .iter()
        .flat_map(|m| m.pins.iter().map(String::as_str))
        .collect();
    let named_pads: BTreeSet<&str> = manifest
        .mappings
        .iter()
        .flat_map(|m| m.pads.iter().map(String::as_str))
        .collect();
    let mut findings = Vec::new();
    for name in pins.keys().filter(|n| !named_pins.contains(*n)) {
        findings.push(Unmapped {
            what: "symbol pin",
            name: (*name).to_owned(),
            at: site(&pin_sites, name)?.to_owned(),
        });
    }
    for name in pads.keys().filter(|n| !named_pads.contains(*n)) {
        findings.push(Unmapped {
            what: "package contact",
            name: (*name).to_owned(),
            at: site(&pad_sites, name)?.to_owned(),
        });
    }
    for name in named_pins.iter().filter(|n| !pins.contains_key(*n)) {
        findings.push(Unmapped {
            what: "mapped symbol pin absent from the library",
            name: (*name).to_owned(),
            at: locate(symbol_file, &manifest.symbol),
        });
    }
    for name in named_pads.iter().filter(|n| !pads.contains_key(*n)) {
        findings.push(Unmapped {
            what: "mapped package contact absent from the library",
            name: (*name).to_owned(),
            at: locate(footprint_file, &manifest.footprint),
        });
    }
    Ok(findings)
}

/// The typed geometry of one KiCad pad node.
struct PadGeometry {
    offset: [i64; 2],
    rotation_mdeg: i32,
    land: Land,
    hole: Hole,
    layers: LayerSet,
    side: Side,
}

fn pad_geometry(pad: &S) -> Result<PadGeometry> {
    let refuse = |reason: &str| Err(reason.to_owned());
    for item in pad.list().iter().skip(4) {
        if !matches!(
            item.get(0)?,
            "at" | "size"
                | "drill"
                | "layers"
                | "uuid"
                | "roundrect_rratio"
                | "chamfer_ratio"
                | "chamfer"
                | "primitives"
                | "remove_unused_layers"
                | "zone_connect"
                | "solder_mask_margin"
                | "thermal_bridge_angle"
        ) {
            return refuse(&format!("unsupported pad field {}", item.get(0)?));
        }
    }
    let kind = pad.get(2)?;
    let shape = pad.get(3)?;
    if shape != "roundrect" && pad.maybe("roundrect_rratio").is_some() {
        return refuse("only a roundrect has a corner ratio");
    }
    let size = pad.child("size")?;
    let extent = [nm(size.get(1)?)?, nm(size.get(2)?)?];
    if extent.iter().any(|v| *v <= 0) {
        return refuse("a land has a positive extent on both axes");
    }
    // A chamfer that names a corner cuts the land; read as its plain shape, it would be copper
    // that is not on the board.
    if pad.maybe("chamfer").is_some_and(|c| c.list().len() > 1) {
        return refuse("chamfered corners are not read; refusing before a lossy edit");
    }
    let land = match shape {
        "circle" => {
            if extent[0] != extent[1] {
                return refuse("a circular land has one diameter");
            }
            Land::Circle {
                diameter: extent[0],
            }
        }
        "rect" => Land::Rect { size: extent },
        "oval" => Land::Oval { size: extent },
        "roundrect" => {
            let ratio = if let Some(field) = pad.maybe("roundrect_rratio") {
                if pad.child("roundrect_rratio").is_err() || field.list().len() != 2 {
                    return refuse("expected one corner ratio");
                }
                Some(field.get(1).map_err(|_| "missing corner ratio")?.to_owned())
            } else {
                None
            };
            let shape = crate::kicad::footprint::PadShape::RoundRect { ratio };
            let radius = shape.corner_radius(extent)?;
            Land::RoundRect { size: extent, radius }
        }
        "custom" => {
            let primitives = pad
                .maybe("primitives")
                .ok_or("a custom land needs its outline")?;
            let poly = primitives
                .maybe("gr_poly")
                .ok_or("only a polygon primitive is read")?;
            let mut outline = Vec::new();
            for xy in poly.child("pts")?.children("xy") {
                outline.push([nm(xy.get(1)?)?, nm(xy.get(2)?)?]);
            }
            if !(3..=MAX_OUTLINE).contains(&outline.len()) {
                return refuse("a polygon land takes 3 to 64 vertices");
            }
            Land::Polygon { outline }
        }
        other => {
            return refuse(&format!(
                "{other} geometry is not read; refusing before a lossy edit"
            ));
        }
    };
    let layers = pad.child("layers")?;
    let named = |suffix: &str| -> Vec<String> {
        layers
            .list()
            .iter()
            .skip(1)
            .filter_map(S::atom)
            .filter(|x| x.ends_with(suffix))
            .map(str::to_owned)
            .collect()
    };
    let set = LayerSet {
        copper: named(".Cu"),
        mask: named(".Mask"),
        paste: named(".Paste"),
    };
    if !set.valid() {
        return refuse("the pad names no copper layer");
    }
    let drill = pad.maybe("drill");
    // `(drill … (offset ox oy))` moves the copper, not the hole: KiCad drills at the pad's
    // `(at …)` and flashes the land there plus the offset turned with the pad. A terminal places
    // its land and states its hole relative to the land, so the hole sits at the offset negated.
    let mut copper_offset = [0, 0];
    let hole = match drill {
        None => Hole::None,
        Some(d) => {
            let offset = match d.maybe("offset") {
                None => [0, 0],
                Some(o) => [nm(o.get(1)?)?, nm(o.get(2)?)?],
            };
            copper_offset = offset;
            let back = [-offset[0], -offset[1]];
            if d.get(1)? == "oval" {
                Hole::Slot {
                    size: [nm(d.get(2)?)?, nm(d.get(3)?)?],
                    offset: back,
                }
            } else if offset == [0, 0] {
                Hole::Round {
                    diameter: nm(d.get(1)?)?,
                }
            } else {
                // An offset round hole is a degenerate slot: its extent is its diameter.
                let diameter = nm(d.get(1)?)?;
                Hole::Slot {
                    size: [diameter, diameter],
                    offset: back,
                }
            }
        }
    };
    if !hole.valid() {
        return refuse("the drill has no positive extent");
    }
    let side = set.side();
    match (kind, hole.through(), &side) {
        ("smd", false, Side::Top | Side::Bottom) => (),
        ("smd", true, _) => return refuse("a surface land takes no drill"),
        ("smd", _, Side::Both) => {
            return refuse("a surface land stands on one outer face");
        }
        ("thru_hole", true, Side::Both) => (),
        ("thru_hole", true, _) => {
            return refuse("a through-hole land reaches the copper of both faces");
        }
        ("thru_hole", false, _) => return refuse("a through-hole land needs its drill"),
        (other, _, _) => {
            return refuse(&format!(
                "{other} contacts are not read as terminals; refusing before a lossy edit"
            ));
        }
    }
    let position = pad.child("at")?;
    let kicad_mdeg = match position.list().get(3).and_then(S::atom) {
        None => 0,
        Some(angle) => mdeg(angle)?,
    };
    // KiCad turns a pad counter-clockwise as the footprint is seen from above, which on its
    // y-down numbers is `crate::kicad::rotate`; a land turns the other way on the same numbers
    // (`crate::turn`), so the land's own angle is the KiCad angle negated.
    let at = [nm(position.get(1)?)?, nm(position.get(2)?)?];
    let moved = crate::kicad::rotate(copper_offset, kicad_mdeg);
    Ok(PadGeometry {
        offset: [
            at[0].checked_add(moved[0]).ok_or("pad offset overflow")?,
            at[1].checked_add(moved[1]).ok_or("pad offset overflow")?,
        ],
        rotation_mdeg: kicad_mdeg
            .checked_neg()
            .ok_or("rotation overflow")?
            .rem_euclid(360_000),
        land,
        hole,
        layers: set,
        side,
    })
}

pub fn import(manifest: &Manifest, symbol_file: &str, footprint_file: &str) -> Result<Part> {
    let (root, pin_sites) = located(symbol_file, Some(&manifest.symbol))?;
    let (footprint, pad_sites) = located(footprint_file, None)?;
    if root.get(0)? != "kicad_symbol_lib"
        || footprint.get(0)? != "footprint"
        || footprint.get(1)? != manifest.footprint
    {
        return Err("wrong KiCad library or footprint".into());
    }
    let (mut pins, mut pads) = surfaces(manifest, &root, &footprint)?;
    let units = pin_units(manifest, &root);
    // Reject footprint primitives which could change electrical interpretation.
    for item in footprint.list().iter().skip(2) {
        if !matches!(
            item.get(0)?,
            "pad"
                | "version"
                | "generator"
                | "generator_version"
                | "layer"
                | "descr"
                | "tags"
                | "property"
                | "attr"
                | "uuid"
                | "fp_text"
                | "fp_line"
                | "fp_rect"
                | "fp_circle"
                | "fp_arc"
                | "fp_poly"
                | "model"
        ) {
            return Err(format!(
                "unsupported footprint item {} at {}",
                item.get(0)?,
                locate(footprint_file, &format!("({}", item.get(0)?))
            ));
        }
    }
    if manifest.mappings.len() > 512 {
        return Err("terminal limit".into());
    }
    let mut part = Part {
        library: manifest.library.clone(),
        version: manifest.revision.clone(),
        symbol: manifest.symbol.clone(),
        footprint: manifest.footprint.clone(),
        license: manifest.license.clone(),
        terminals: BTreeMap::new(),
    };
    for m in &manifest.mappings {
        if m.pads.is_empty() {
            return Err(format!(
                "terminal {} names no package contact",
                m.terminal
            ));
        }
        if m.pins.is_empty() && !m.unused {
            return Err(format!(
                "terminal {} names no symbol pin; mark it unused to leave contact {} open",
                m.terminal,
                m.pad()
            ));
        }
        // Every symbol pin of a split function is checked against the declared role, and
        // against the unit the manifest says it is drawn in.
        let mut label = None;
        let mut symbol_at = [0, 0];
        for (index, name) in m.pins.iter().enumerate() {
            let pin = pins.remove(name.as_str())
                .ok_or_else(|| format!("symbol pin {name} is not in this revision"))?;
            let origin = site(&pin_sites, name)?;
            // A further pin may be stacked under the first: hidden, passive and at the first
            // pin's connection point, which is how KiCad lands one function on several pads
            // without a hidden power pin joining a global net of its name.
            let at = pin.child("at")?;
            let stacked = index > 0
                && pin.get(1)? == "passive"
                && hidden(pin)
                && [nm(at.get(1)?)?, nm(at.get(2)?)?] == symbol_at;
            if !stacked && !pin_role(pin.get(1)?, &m.role) {
                return Err(format!(
                    "symbol pin {name} at {} has an incompatible pin role",
                    origin
                ));
            }
            if let Some(stated) = m.unit
                && let Some(&drawn) = units.get(name.as_str())
                && drawn != 0
                && drawn != stated
            {
                return Err(format!(
                    "symbol pin {name} at {} is drawn in unit {drawn}, not in unit {stated} as terminal {} states",
                    origin,
                    m.terminal
                ));
            }
            if label.is_none() {
                label = Some(pin.child("name")?.get(1)?.to_owned());
                let position = pin.child("at")?;
                symbol_at = [nm(position.get(1)?)?, nm(position.get(2)?)?];
            }
        }
        let mut contacts = Vec::new();
        for name in &m.pads {
            let pad = pads.remove(name.as_str())
                .ok_or_else(|| format!("package contact {name} is not in this revision"))?;
            let at = site(&pad_sites, name)?;
            let geometry = pad_geometry(pad).map_err(|why| format!("pad {name} at {at}: {why}"))?;
            contacts.push((name.clone(), geometry));
        }
        let (pad, first) = contacts.remove(0);
        if contacts.iter().any(|(_, g)| g.side != first.side) {
            return Err(format!(
                "terminal {} joins contacts on different faces",
                m.terminal
            ));
        }
        let t = Terminal {
            symbol_at,
            label: label.unwrap_or_else(|| format!("unused {pad}")),
            pin: m.pin().to_owned(),
            pad,
            pins: m.pins.clone(),
            extra: contacts
                .into_iter()
                .map(|(pad, g)| Contact {
                    pad,
                    offset: g.offset,
                    land: g.land,
                    hole: g.hole,
                    layers: g.layers,
                    rotation_mdeg: g.rotation_mdeg,
                })
                .collect(),
            model_pin: m.model_pin.clone(),
            role: m.role.clone(),
            required: m.required && !m.unused,
            offset: first.offset,
            diameter: first.land.min_extent(),
            drill: first.hole.drill(),
            side: first.side,
            land: first.land,
            hole: first.hole,
            layers: first.layers,
            rotation_mdeg: first.rotation_mdeg,
            unused: m.unused,
            unit: m.unit,
        };
        if part.terminals.insert(m.terminal, t).is_some() {
            return Err("duplicate terminal mapping".into());
        }
    }
    if !pins.is_empty() || !pads.is_empty() {
        let findings = unmapped(manifest, symbol_file, footprint_file)?;
        let first = findings
            .first()
            .map(|f| format!("{} {} at {}", f.what, f.name, f.at))
            .unwrap_or_else(|| "an unlocated contact".into());
        return Err(format!(
            "incomplete terminal coverage: {first} is unmapped ({} findings)",
            findings.len()
        ));
    }
    part.validate()?;
    Ok(part)
}

/// Read-only catalogue. All three UTF-8 payloads are bounded before transfer.
/// Schema: parts(library,revision,symbol,manifest,symbol_file,footprint_file).
pub async fn catalogue_part(
    path: &Path,
    library: &str,
    revision: &str,
    symbol: &str,
) -> Result<Part> {
    let opts = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .pragma("trusted_schema", "OFF");
    let mut db = SqliteConnection::connect_with(&opts)
        .await
        .map_err(|e| e.to_string())?;
    let (m,s,f):(String,String,String)=sqlx::query_as("SELECT manifest,symbol_file,footprint_file FROM parts WHERE library=? AND revision=? AND symbol=? AND length(CAST(manifest AS BLOB))<=1048576 AND length(CAST(symbol_file AS BLOB))<=1048576 AND length(CAST(footprint_file AS BLOB))<=1048576")
        .bind(library).bind(revision).bind(symbol).fetch_one(&mut db).await.map_err(|e|e.to_string())?;
    let manifest: Manifest = serde_json::from_str(&m).map_err(|e| e.to_string())?;
    if manifest.library != library || manifest.revision != revision || manifest.symbol != symbol {
        return Err("catalogue revision mismatch".into());
    }
    import(&manifest, &s, &f)
}
