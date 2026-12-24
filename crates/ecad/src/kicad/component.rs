use crate::catalogue::{Unit, format_value, parse_value};
use crate::kicad::edit::{self, Change, Edit, Target};
use crate::kicad::footprint::{FootprintFile, PadKind, PadShape};
use crate::kicad::library_table::{LibraryTable, TableKind};
use crate::kicad::sexpr::{Source, write};
use crate::kicad::sheet::{SheetFile, Transform};
use crate::kicad::symbol::{
    DraftProperty, ElectricalType, PinDraft, SymbolDraft, SymbolLibrary, definition_node,
};
use crate::kicad::{FOOTPRINT_VERSION, GENERATOR, Identities, SHEET_VERSION, mm_to_nm, nm_to_mm};
mod draft;

use crate::library::{self, Manifest, Mapping};
use crate::{MAX_COORD, Point, Result, Role};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

pub const LIBRARY: &str = "Ailuros";
pub const PIN_PITCH: i64 = 2_540_000;
pub const PIN_LENGTH: i64 = 2_540_000;
pub const MAX_DRAWN_PINS: usize = 256;
pub const MAX_SKETCHED_PADS: usize = 256;
const NAME_CHARS: usize = 64;
pub const PREVIEW_AT: Point = [50_800_000, 50_800_000];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PinSide {
    Left,
    Right,
    Top,
    Bottom,
}
impl PinSide {
    pub const ALL: [PinSide; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
    pub fn parse(text: &str) -> Result<Self> {
        let wanted = text.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|side| side.name() == wanted)
            .ok_or_else(|| {
                format!("pin side {text:?} is not one of left, right, top or bottom")
            })
    }
    pub fn orientation_mdeg(self) -> i32 {
        match self {
            Self::Left => 0,
            Self::Right => 180_000,
            Self::Top => 270_000,
            Self::Bottom => 90_000,
        }
    }
}

pub const PIN_TYPES: [(ElectricalType, Role); 5] = [
    (ElectricalType::Passive, Role::Passive),
    (ElectricalType::Input, Role::Input),
    (ElectricalType::Output, Role::Output),
    (ElectricalType::PowerIn, Role::Supply),
    (ElectricalType::PowerOut, Role::PowerSource),
];

pub fn pin_type(text: &str) -> Result<ElectricalType> {
    let electrical = ElectricalType::parse(text.trim(), "pin type")?;
    if PIN_TYPES.iter().any(|(e, _)| *e == electrical) {
        Ok(electrical)
    } else {
        Err(format!(
            "pin type {} has no terminal role in this library yet; use one of {}",
            electrical.name(),
            PIN_TYPES
                .iter()
                .map(|(e, _)| e.name())
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }
}

pub(crate) fn role_of(electrical: ElectricalType) -> Role {
    PIN_TYPES
        .iter()
        .find(|(e, _)| *e == electrical)
        .map_or(Role::Passive, |(_, role)| role.clone())
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrawnPin {
    pub number: String,
    pub name: String,
    pub electrical: ElectricalType,
    pub side: PinSide,
    pub slot: usize,
    pub unit: u8,
    pub stacked_on: Option<String>,
    pub alternates: Vec<(String, ElectricalType)>,
}
impl DrawnPin {
    pub fn connection(&self, body: Point) -> Point {
        let [hw, hh] = [body[0] / 2, body[1] / 2];
        let along = (self.slot as i64 + 1) * PIN_PITCH;
        match self.side {
            PinSide::Left => [-hw - PIN_LENGTH, hh - along],
            PinSide::Right => [hw + PIN_LENGTH, hh - along],
            PinSide::Top => [-hw + along, hh + PIN_LENGTH],
            PinSide::Bottom => [-hw + along, -hh - PIN_LENGTH],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SketchedPad {
    pub number: String,
    pub kind: PadKind,
    pub shape: PadShape,
    pub at: Point,
    pub size: Point,
    pub drill: Option<i64>,
    pub unused: bool,
}
impl SketchedPad {
    pub fn layers(&self) -> &'static [&'static str] {
        match self.kind {
            PadKind::Smd => &["F.Cu", "F.Mask", "F.Paste"],
            _ => &["*.Cu", "*.Mask"],
        }
    }
    pub fn extent(&self) -> [Point; 2] {
        let [hw, hh] = [self.size[0] / 2, self.size[1] / 2];
        [
            [self.at[0] - hw, self.at[1] - hh],
            [self.at[0] + hw, self.at[1] + hh],
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lead {
    pub number: String,
    pub at: Point,
    pub diameter: i64,
}

pub const LEADS_PROPERTY: &str = "Ailuros Leads";
pub const MAX_LEADS: usize = 256;
pub const LEADS_ONLY: &str = "leads only, no footprint";

pub fn leads_text(leads: &[Lead]) -> String {
    leads
        .iter()
        .map(|l| {
            format!(
                "{}:{},{},{}",
                l.number,
                nm_to_mm(l.at[0]),
                nm_to_mm(l.at[1]),
                nm_to_mm(l.diameter)
            )
        })
        .collect::<Vec<_>>()
        .join(";")
}

pub fn parse_leads(text: &str, whence: &str) -> Result<Vec<Lead>> {
    let mut out: Vec<Lead> = Vec::new();
    for entry in text.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let malformed = || format!("{whence}: lead {entry:?} is not written number:x,y,diameter");
        let (number, rest) = entry.split_once(':').ok_or_else(malformed)?;
        let numbers: Vec<&str> = rest.split(',').map(str::trim).collect();
        let [x, y, d] = numbers.as_slice() else {
            return Err(malformed());
        };
        let lead = new_lead(number, x, y, d).map_err(|why| format!("{whence}: {why}"))?;
        check_lead(&out, &lead).map_err(|why| format!("{whence}: {why}"))?;
        out.push(lead);
    }
    Ok(out)
}

fn new_lead(number: &str, x: &str, y: &str, diameter: &str) -> Result<Lead> {
    let number = plain("lead number", number)?;
    let at = [length("lead x", x)?, length("lead y", y)?];
    let diameter = length("lead diameter", diameter)?;
    if diameter <= 0 {
        return Err(format!("lead {number} needs a diameter above zero"));
    }
    if at
        .iter()
        .any(|v| v.abs().saturating_add(diameter) > MAX_COORD / 4)
    {
        return Err(format!("lead {number} lies outside the drawable frame"));
    }
    Ok(Lead {
        number,
        at,
        diameter,
    })
}

fn check_lead(leads: &[Lead], lead: &Lead) -> Result<()> {
    if leads.iter().any(|l| l.number == lead.number) {
        return Err(format!(
            "lead {} is already measured; every lead has a number of its own",
            lead.number
        ));
    }
    if leads.len() >= MAX_LEADS {
        return Err(format!("a leaded package carries at most {MAX_LEADS} leads"));
    }
    if let Some(other) = leads.iter().find(|l| {
        let [dx, dy] = [(l.at[0] - lead.at[0]) as f64, (l.at[1] - lead.at[1]) as f64];
        (dx * dx + dy * dy).sqrt() < (l.diameter + lead.diameter) as f64 / 2.
    }) {
        return Err(format!(
            "lead {} would touch lead {}: two leads in one place would join two contacts",
            lead.number, other.number
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outline {
    pub size: Point,
    pub centre: Point,
}
impl Outline {
    pub fn extent(&self) -> [Point; 2] {
        let [hw, hh] = [self.size[0] / 2, self.size[1] / 2];
        [
            [self.centre[0] - hw, self.centre[1] - hh],
            [self.centre[0] + hw, self.centre[1] + hh],
        ]
    }
}

pub const ALIGN_TOLERANCE: i64 = 250_000;
pub const MAX_CLEARANCE: i64 = 5_000_000;
pub const COURTYARD_GRID: i64 = 10_000;
pub const BODY_POSE_PROPERTY: &str = "Ailuros Body Pose";
pub const REMOVAL_PROPERTY: &str = "Ailuros Removal";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BodyPose {
    pub offset: [i64; 3],
    pub quarter_turns: u8,
    pub extent: Option<[[i64; 2]; 3]>,
}
impl BodyPose {
    pub fn footprint(&self) -> Option<[Point; 2]> {
        let [x, y, _] = self.extent?;
        let mut lo = [i64::MAX; 2];
        let mut hi = [i64::MIN; 2];
        for corner in [[x[0], y[0]], [x[0], y[1]], [x[1], y[0]], [x[1], y[1]]] {
            let [tx, ty] = turn(corner, self.quarter_turns);
            let p = [tx + self.offset[0], self.offset[1] - ty];
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
        Some([lo, hi])
    }
    pub fn heights(&self) -> Option<[i64; 2]> {
        let [_, _, z] = self.extent?;
        Some([z[0] + self.offset[2], z[1] + self.offset[2]])
    }
    pub fn degrees(&self) -> u16 {
        u16::from(self.quarter_turns) * 90
    }
}

fn turn([x, y]: Point, quarter_turns: u8) -> Point {
    match quarter_turns % 4 {
        0 => [x, y],
        1 => [-y, x],
        2 => [-x, -y],
        _ => [y, -x],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reserve {
    pub clearance: i64,
    pub removal: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LimitKind {
    Power,
    Voltage,
    Current,
    Temperature,
}
impl LimitKind {
    pub const ALL: [LimitKind; 4] = [Self::Power, Self::Voltage, Self::Current, Self::Temperature];
    pub fn name(self) -> &'static str {
        match self {
            Self::Power => "power",
            Self::Voltage => "voltage",
            Self::Current => "current",
            Self::Temperature => "maximum temperature",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Power => "Limit Power",
            Self::Voltage => "Limit Voltage",
            Self::Current => "Limit Current",
            Self::Temperature => "Limit Temperature",
        }
    }
    fn unit(self) -> Option<Unit> {
        match self {
            Self::Power => Some(Unit::Watt),
            Self::Voltage => Some(Unit::Volt),
            Self::Current => Some(Unit::Ampere),
            Self::Temperature => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    pub kind: LimitKind,
    pub value: f64,
    pub text: String,
}

pub fn parse_limit(kind: LimitKind, text: &str) -> Result<Limit> {
    let t = text.trim();
    match kind.unit() {
        Some(unit) => {
            if !t.ends_with(unit.symbol()) {
                return Err(format!(
                    "the {} limit {t:?} needs its unit, {}: for example 250 m{}",
                    kind.name(),
                    unit.symbol(),
                    unit.symbol()
                ));
            }
            let value = parse_value(t, unit)
                .map_err(|why| format!("the {} limit was not read: {why}", kind.name()))?;
            if value <= 0.0 {
                return Err(format!(
                    "the {} limit {t:?} must be above zero",
                    kind.name()
                ));
            }
            Ok(Limit {
                kind,
                value,
                text: format_value(value, unit),
            })
        }
        None => {
            let number = t
                .strip_suffix("°C")
                .or_else(|| t.strip_suffix('C'))
                .map(str::trim)
                .ok_or_else(|| {
                    format!(
                        "the {} limit {t:?} needs its unit, °C: for example 85 °C",
                        kind.name()
                    )
                })?;
            let value: f64 = number
                .parse()
                .map_err(|_| format!("the {} limit {t:?} is not a number", kind.name()))?;
            if !value.is_finite() || value < -273.15 {
                return Err(format!(
                    "the {} limit {t:?} lies below absolute zero",
                    kind.name()
                ));
            }
            Ok(Limit {
                kind,
                value,
                text: format!("{number} °C"),
            })
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub pin: String,
    pub name: String,
    pub pad: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalMap {
    pub links: Vec<Link>,
    pub open_pins: Vec<String>,
    pub open_pads: Vec<String>,
    pub unused_pads: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryFiles {
    pub symbols: String,
    pub footprints: String,
    pub register_symbols: bool,
    pub register_footprints: bool,
}
impl LibraryFiles {
    pub fn resolve(sym_table: Option<&[u8]>, fp_table: Option<&[u8]>) -> Result<Self> {
        let one = |kind: TableKind, bytes: Option<&[u8]>| -> Result<(String, bool)> {
            let fallback = kind
                .ailuros_uri()
                .trim_start_matches("${KIPRJMOD}/")
                .to_string();
            let Some(bytes) = bytes else {
                return Ok((fallback, true));
            };
            let table = LibraryTable::parse(kind.file(), bytes)?;
            let Some(entry) = table.entry(LIBRARY) else {
                return Ok((fallback, true));
            };
            let path = table.resolve(entry, Path::new(""))?;
            let mut parts = Vec::new();
            for component in path.components() {
                match component {
                    Component::Normal(part) => parts.push(part.to_str().ok_or_else(|| {
                        format!("{}: the {LIBRARY} library path is not UTF-8", kind.file())
                    })?),
                    Component::CurDir => {}
                    _ => {
                        return Err(format!(
                            "{}: the {LIBRARY} library does not resolve inside the project",
                            kind.file()
                        ));
                    }
                }
            }
            Ok((parts.join("/"), false))
        };
        let (symbols, register_symbols) = one(TableKind::Symbol, sym_table)?;
        let (footprints, register_footprints) = one(TableKind::Footprint, fp_table)?;
        if !symbols.ends_with(".kicad_sym") {
            return Err(format!(
                "sym-lib-table resolves {LIBRARY} to {symbols:?}, which is not a .kicad_sym library"
            ));
        }
        Ok(Self {
            symbols,
            footprints,
            register_symbols,
            register_footprints,
        })
    }
    pub fn footprint_file(&self, name: &str) -> String {
        format!("{}/{name}.kicad_mod", self.footprints)
    }
}

mod primitive;
pub use primitive::Primitive;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentDraft {
    pub name: String,
    pub reference: String,
    pub nominal: Option<String>,
    pub primitive: Option<Primitive>,
    pub body: Point,
    pub pins: Vec<DrawnPin>,
    pub pads: Vec<SketchedPad>,
    pub leads: Vec<Lead>,
    pub outline: Option<Outline>,
    pub limits: Vec<Limit>,
    pub solid: Option<String>,
    pub model: Option<ModelLink>,
    pub pose: Option<BodyPose>,
    pub reserve: Option<Reserve>,
}

pub const MODEL_PROPERTY: &str = "Ailuros Model";
pub const MODEL_PINS_PROPERTY: &str = "Ailuros Model Pins";
pub const MODEL_DIGEST_PROPERTY: &str = "Ailuros Model Digest";
pub const UNUSED_PROPERTY: &str = "Ailuros Unused Pads";
pub const MAX_UNITS: u8 = 16;
pub const MAX_ALTERNATES: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftTerminal {
    pub function: String,
    pub electrical: ElectricalType,
    pub unit: Option<u8>,
    pub pins: Vec<String>,
    pub pads: Vec<String>,
    pub alternates: Vec<(String, ElectricalType)>,
    pub port: Option<String>,
    pub unused: bool,
}
impl DraftTerminal {
    pub fn line(&self) -> String {
        if self.unused {
            return format!("unused: pad {} left open by design", self.pads.join("+"));
        }
        let mut out = format!("{} {}", self.function, self.electrical.name());
        if let Some(unit) = self.unit {
            out.push_str(&format!(", unit {unit}"));
        }
        out.push_str(&format!(": pin{} {}", plural(self.pins.len()), self.pins.join("+")));
        if self.pins.len() > 1 {
            out.push_str(&format!(" ({} stacked)", self.pins[1..].join("+")));
        }
        out.push_str(&if self.pads.is_empty() {
            " → no pad".to_string()
        } else {
            format!(" → pad{} {}", plural(self.pads.len()), self.pads.join("+"))
        });
        if !self.alternates.is_empty() {
            out.push_str(&format!(
                " · also {}",
                self.alternates
                    .iter()
                    .map(|(name, kind)| format!("{name} {}", kind.name()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if let Some(port) = &self.port {
            out.push_str(&format!(" · model port {port}"));
        }
        out
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelLink {
    pub file: String,
    pub revision: String,
    pub digest: String,
    pub ports: Vec<(String, String)>,
}
impl ModelLink {
    pub fn map_text(&self) -> String {
        self.ports
            .iter()
            .map(|(pin, port)| format!("{pin}={port}"))
            .collect::<Vec<_>>()
            .join(",")
    }
}

fn pin_order(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        (Ok(_), Err(_)) => std::cmp::Ordering::Less,
        (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

fn mapping(terminal: u64, t: DraftTerminal) -> Mapping {
    Mapping {
        terminal,
        pads: if t.unused { t.pads } else { t.pins.clone() },
        role: if t.unused { Role::Passive } else { role_of(t.electrical) },
        required: !t.unused,
        model_pin: t.port,
        unused: t.unused,
        unit: t.unit,
        pins: t.pins,
    }
}

pub const SOLID_PROPERTY: &str = "Ailuros Solid";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolidKind {
    Step,
    Part,
}

pub fn solid_kind(path: &str) -> Option<SolidKind> {
    let rest = path.strip_prefix("mechanical/")?;
    if rest.split('/').any(|part| part.is_empty() || part == "." || part == "..")
        || path.contains(['"', '\\'])
    {
        return None;
    }
    let lower = rest.to_ascii_lowercase();
    if lower.ends_with(".step") || lower.ends_with(".stp") {
        Some(SolidKind::Step)
    } else if lower.ends_with(".json") && !rest.contains('/') {
        Some(SolidKind::Part)
    } else {
        None
    }
}

fn plain(what: &str, text: &str) -> Result<String> {
    let t = text.trim();
    if t.is_empty() {
        return Err(format!("the {what} is empty"));
    }
    if t.chars().count() > NAME_CHARS {
        return Err(format!("the {what} {t:?} is longer than {NAME_CHARS} characters"));
    }
    if let Some(bad) = t
        .chars()
        .find(|c| c.is_control() || matches!(c, '"' | '\\' | ':' | '/' | '(' | ')'))
    {
        return Err(format!(
            "the {what} {t:?} contains {bad:?}, which a KiCad library name cannot carry"
        ));
    }
    Ok(t.to_string())
}

fn site(text: &str, needle: &str) -> String {
    match text.find(needle) {
        None => "an unlocated position".to_string(),
        Some(at) => {
            let line = text[..at].matches('\n').count() + 1;
            let column = at - text[..at].rfind('\n').map_or(0, |n| n + 1) + 1;
            format!("line {line} column {column}")
        }
    }
}

fn length(what: &str, text: &str) -> Result<i64> {
    let t = text.trim().trim_end_matches("mm").trim();
    mm_to_nm(t, what)
}

impl ComponentDraft {
    pub fn new(name: &str, reference: &str) -> Result<Self> {
        let name = plain("component name", name)?;
        let reference = reference.trim();
        if reference.is_empty()
            || reference.len() > 8
            || !reference.chars().all(|c| c.is_ascii_alphabetic())
        {
            return Err(format!(
                "the reference prefix {reference:?} must be one to eight letters, such as J, R or U"
            ));
        }
        Ok(Self {
            name,
            reference: reference.to_string(),
            nominal: None,
            primitive: None,
            body: [2 * PIN_PITCH, 2 * PIN_PITCH],
            pins: Vec::new(),
            pads: Vec::new(),
            leads: Vec::new(),
            outline: None,
            limits: Vec::new(),
            solid: None,
            model: None,
            pose: None,
            reserve: None,
        })
    }

    pub fn capacity(body: Point, side: PinSide) -> usize {
        let edge = match side {
            PinSide::Left | PinSide::Right => body[1],
            PinSide::Top | PinSide::Bottom => body[0],
        };
        usize::try_from(edge / PIN_PITCH - 1).unwrap_or(0)
    }

    pub fn draw_body(&mut self, width: &str, height: &str) -> Result<()> {
        let body = [length("body width", width)?, length("body height", height)?];
        for (what, value) in [("width", body[0]), ("height", body[1])] {
            if value < 2 * PIN_PITCH || value % PIN_PITCH != 0 || value > MAX_COORD / 4 {
                return Err(format!(
                    "the body {what} {} mm is not a whole number of 2.54 mm pin pitches of at least \
                     5.08 mm; a pin off that grid could not be reached by a wire",
                    nm_to_mm(value)
                ));
            }
        }
        for side in PinSide::ALL {
            let used = self
                .pins
                .iter()
                .filter(|p| p.side == side)
                .map(|p| p.slot + 1)
                .max()
                .unwrap_or(0);
            if used > Self::capacity(body, side) {
                return Err(format!(
                    "a body of {} × {} mm holds {} pin(s) on its {} side, and {used} are drawn there",
                    nm_to_mm(body[0]),
                    nm_to_mm(body[1]),
                    Self::capacity(body, side),
                    side.name()
                ));
            }
        }
        self.body = body;
        Ok(())
    }

    pub fn add_pin(&mut self, number: &str, name: &str, kind: &str, side: &str) -> Result<()> {
        let number = plain("pin number", number)?;
        let name = if name.trim().is_empty() {
            "~".to_string()
        } else {
            plain("pin name", name)?
        };
        let electrical = pin_type(kind)?;
        let side = PinSide::parse(side)?;
        if self.pins.iter().any(|p| p.number == number) {
            return Err(format!(
                "pin {number} is already drawn; every pin has a number of its own"
            ));
        }
        if self.pins.len() >= MAX_DRAWN_PINS {
            return Err(format!("a drawn symbol holds at most {MAX_DRAWN_PINS} pins"));
        }
        let slot = self.free_slot(1, side);
        if slot >= Self::capacity(self.body, side) {
            return Err(format!(
                "the {} side of a {} × {} mm body holds {} pin(s); draw a larger body first",
                side.name(),
                nm_to_mm(self.body[0]),
                nm_to_mm(self.body[1]),
                Self::capacity(self.body, side)
            ));
        }
        self.pins.push(DrawnPin {
            number,
            name,
            electrical,
            side,
            slot,
            unit: 1,
            stacked_on: None,
            alternates: Vec::new(),
        });
        Ok(())
    }

    fn free_slot(&self, unit: u8, side: PinSide) -> usize {
        let taken: BTreeSet<usize> = self
            .pins
            .iter()
            .filter(|p| p.side == side && p.unit == unit && p.stacked_on.is_none())
            .map(|p| p.slot)
            .collect();
        (0..).find(|s| !taken.contains(s)).unwrap_or(0)
    }

    pub fn remove_pin(&mut self, number: &str) -> Result<()> {
        let number = number.trim();
        let before = self.pins.len();
        self.pins
            .retain(|p| p.number != number && p.stacked_on.as_deref() != Some(number));
        if self.pins.len() == before {
            return Err(format!("no pin {number} is drawn"));
        }
        Ok(())
    }

    fn host(&self, number: &str) -> Result<&DrawnPin> {
        let number = number.trim();
        let pin = self
            .pins
            .iter()
            .find(|p| p.number == number)
            .ok_or_else(|| format!("no pin {number} is drawn"))?;
        match &pin.stacked_on {
            None => Ok(pin),
            Some(host) => self
                .pins
                .iter()
                .find(|p| &p.number == host)
                .ok_or_else(|| format!("pin {number} is stacked under pin {host}, which is gone")),
        }
    }

    pub fn set_unit(&mut self, pin: &str, unit: &str) -> Result<String> {
        let host = self.host(pin)?.number.clone();
        let unit: u8 = unit
            .trim()
            .parse()
            .ok()
            .filter(|u| (1..=MAX_UNITS).contains(u))
            .ok_or_else(|| {
                format!("unit {:?} is not a whole number from 1 to {MAX_UNITS}", unit.trim())
            })?;
        let side = self.host(&host)?.side;
        if self.host(&host)?.unit == unit {
            return Ok(format!("pin {host} is already drawn in unit {unit}"));
        }
        let slot = self.free_slot(unit, side);
        if slot >= Self::capacity(self.body, side) {
            return Err(format!(
                "the {} side of unit {unit} is full; draw a larger body first",
                side.name()
            ));
        }
        for p in self
            .pins
            .iter_mut()
            .filter(|p| p.number == host || p.stacked_on.as_deref() == Some(host.as_str()))
        {
            p.unit = unit;
            p.slot = slot;
        }
        Ok(format!(
            "pin {host} is now drawn in unit {unit}, place {} of its {} side",
            slot + 1,
            side.name()
        ))
    }

    pub fn add_alternate(&mut self, pin: &str, name: &str, kind: &str) -> Result<String> {
        let host = self.host(pin)?.number.clone();
        if host != pin.trim() {
            return Err(format!(
                "pin {} is stacked under pin {host}; give the alternate to pin {host}",
                pin.trim()
            ));
        }
        let name = plain("alternate name", name)?;
        let electrical = ElectricalType::parse(kind.trim(), "alternate type")?;
        let target = self
            .pins
            .iter_mut()
            .find(|p| p.number == host)
            .ok_or_else(|| format!("no pin {host} is drawn"))?;
        if target.name == name || target.alternates.iter().any(|(n, _)| *n == name) {
            return Err(format!("pin {host} already takes the function {name}"));
        }
        if target.alternates.len() >= MAX_ALTERNATES {
            return Err(format!("a pin lists at most {MAX_ALTERNATES} alternates"));
        }
        target.alternates.push((name.clone(), electrical));
        Ok(format!(
            "pin {host} {} may also be configured as {name} ({})",
            target.name,
            electrical.name()
        ))
    }

    pub fn join(&mut self, pad: &str, pin: &str) -> Result<String> {
        let pad = pad.trim();
        match self.pads.iter().find(|p| p.number == pad) {
            Some(sketched) if sketched.unused => {
                return Err(format!(
                    "pad {pad} is marked unused; clear that before landing a function on it"
                ));
            }
            Some(_) => {}
            None if self.leads.iter().any(|l| l.number == pad) => {}
            None => return Err(format!("no pad {pad} is sketched and no lead {pad} is measured")),
        }
        if let Some(other) = self.pins.iter().find(|p| p.number == pad) {
            return Err(format!(
                "pad {pad} already carries pin {} {}; one pin lands on one pad",
                other.number, other.name
            ));
        }
        if self.pins.len() >= MAX_DRAWN_PINS {
            return Err(format!("a drawn symbol holds at most {MAX_DRAWN_PINS} pins"));
        }
        let host = self.host(pin)?.clone();
        self.pins.push(DrawnPin {
            number: pad.to_string(),
            name: host.name.clone(),
            electrical: ElectricalType::Passive,
            side: host.side,
            slot: host.slot,
            unit: host.unit,
            stacked_on: Some(host.number.clone()),
            alternates: Vec::new(),
        });
        let pads: Vec<String> = self
            .terminal(&host.number)
            .map(|t| t.pads)
            .unwrap_or_default();
        Ok(format!(
            "pad {pad} now lands on {} with pin {}: a hidden pin {pad} is stacked under it, so \
             pads {} are one terminal",
            host.name,
            host.number,
            pads.join(", ")
        ))
    }

    pub fn mark_unused(&mut self, pad: &str, unused: bool) -> Result<String> {
        let pad = pad.trim();
        if unused && let Some(pin) = self.pins.iter().find(|p| p.number == pad) {
            return Err(format!(
                "pin {} {} lands on pad {pad}; remove or remap it before leaving the pad open",
                pin.number, pin.name
            ));
        }
        let target = self
            .pads
            .iter_mut()
            .find(|p| p.number == pad)
            .ok_or_else(|| format!("no pad {pad} is sketched"))?;
        target.unused = unused;
        Ok(if unused {
            format!("pad {pad} is left unconnected by design")
        } else {
            format!("pad {pad} needs a pin again")
        })
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per field of the pad row a builder fills in, read as typed"
    )]
    pub fn add_pad(
        &mut self,
        number: &str,
        kind: &str,
        shape: &str,
        x: &str,
        y: &str,
        width: &str,
        height: &str,
        drill: &str,
    ) -> Result<()> {
        self.add_pad_with_ratio(number, kind, shape, x, y, width, height, drill, "0.25")
    }

    #[allow(clippy::too_many_arguments, reason = "one field per dimension of the pad row")]
    pub fn add_pad_with_ratio(
        &mut self,
        number: &str,
        kind: &str,
        shape: &str,
        x: &str,
        y: &str,
        width: &str,
        height: &str,
        drill: &str,
        corner_ratio: &str,
    ) -> Result<()> {
        let number = plain("pad number", number)?;
        if self.pads.iter().any(|p| p.number == number) {
            return Err(format!(
                "pad {number} is already sketched; every pad has a number of its own"
            ));
        }
        if self.pads.len() >= MAX_SKETCHED_PADS {
            return Err(format!(
                "a sketched package holds at most {MAX_SKETCHED_PADS} pads"
            ));
        }
        let kind = match kind.trim() {
            "thru_hole" => PadKind::ThruHole,
            "smd" => PadKind::Smd,
            other => {
                return Err(format!(
                    "pad kind {other:?} is not drawn here; use thru_hole or smd"
                ));
            }
        };
        let shape = match shape.trim() {
            "rect" => PadShape::Rect,
            "circle" => PadShape::Circle,
            "oval" => PadShape::Oval,
            "roundrect" => PadShape::RoundRect {
                ratio: Some(corner_ratio.trim().to_string()),
            },
            other => {
                return Err(format!(
                    "pad shape {other:?} is not drawn here; use rect, circle, oval or roundrect"
                ));
            }
        };
        let at = [length("pad x", x)?, length("pad y", y)?];
        let size = [length("pad width", width)?, length("pad height", height)?];
        if size.iter().any(|v| *v <= 0) {
            return Err(format!("pad {number} needs a land wider and taller than zero"));
        }
        if matches!(shape, PadShape::Circle) && size[0] != size[1] {
            return Err(format!(
                "pad {number} is a circle, which has one diameter, not {} × {} mm",
                nm_to_mm(size[0]),
                nm_to_mm(size[1])
            ));
        }
        let drill = match (kind, drill.trim()) {
            (PadKind::Smd, "") => None,
            (PadKind::Smd, _) => {
                return Err(format!(
                    "pad {number} is a surface land, which takes no drill"
                ));
            }
            (_, "") => {
                return Err(format!(
                    "pad {number} is a through hole and needs its drill diameter"
                ));
            }
            (_, text) => {
                let d = length("pad drill", text)?;
                if d <= 0 || d >= size[0].min(size[1]) {
                    return Err(format!(
                        "pad {number}: a {} mm drill leaves no copper ring on a {} × {} mm land",
                        nm_to_mm(d),
                        nm_to_mm(size[0]),
                        nm_to_mm(size[1])
                    ));
                }
                Some(d)
            }
        };
        let pad = SketchedPad {
            number,
            kind,
            shape,
            at,
            size,
            drill,
            unused: false,
        };
        let [lo, hi] = pad.extent();
        if [lo, hi]
            .iter()
            .flatten()
            .any(|v| v.abs() > MAX_COORD / 4)
        {
            return Err(format!("pad {} lies outside the drawable frame", pad.number));
        }
        let radius = pad.shape.corner_radius(pad.size)
            .map_err(|why| format!("pad {}: {why}", pad.number))?;
        for other in &self.pads {
            let reach = 2 * (radius + other.shape.corner_radius(other.size)?);
            let gap = |i: usize| {
                let centres = 2 * (pad.at[i] - other.at[i]).abs();
                i128::from((centres - (pad.size[i] + other.size[i] - reach)).max(0))
            };
            if gap(0).pow(2) + gap(1).pow(2) <= i128::from(reach).pow(2) {
                return Err(format!(
                    "pad {} would touch pad {}: their copper would join two contacts",
                    pad.number, other.number
                ));
            }
        }
        self.pads.push(pad);
        Ok(())
    }

    pub fn remove_pad(&mut self, number: &str) -> Result<()> {
        let before = self.pads.len();
        self.pads.retain(|p| p.number != number.trim());
        if self.pads.len() == before {
            return Err(format!("no pad {} is sketched", number.trim()));
        }
        Ok(())
    }

    pub fn add_lead(&mut self, number: &str, x: &str, y: &str, diameter: &str) -> Result<()> {
        let lead = new_lead(number, x, y, diameter)?;
        check_lead(&self.leads, &lead)?;
        self.leads.push(lead);
        Ok(())
    }

    pub fn pads_at_leads(
        &mut self,
        shape: &str,
        width: &str,
        height: &str,
        drill: &str,
    ) -> Result<()> {
        self.pads_at_leads_with_ratio(shape, width, height, drill, "0.25")
    }

    pub fn pads_at_leads_with_ratio(
        &mut self,
        shape: &str,
        width: &str,
        height: &str,
        drill: &str,
        corner_ratio: &str,
    ) -> Result<()> {
        if self.leads.is_empty() {
            return Err("measure the leads before sketching pads at their centres".into());
        }
        if !self.pads.is_empty() {
            return Err("remove the existing pads before sketching a new pattern".into());
        }
        let hole = mm_to_nm(drill, "drill")?;
        let mut plated = self.clone();
        for lead in &self.leads {
            if lead.diameter >= hole {
                return Err(format!(
                    "pad {} needs a drill larger than the {} mm lead",
                    lead.number, nm_to_mm(lead.diameter)
                ));
            }
            let [x, y] = lead.at.map(nm_to_mm);
            plated.add_pad_with_ratio(
                &lead.number, "thru_hole", shape, &x, &y, width, height, drill, corner_ratio,
            )?;
        }
        self.pads = plated.pads;
        Ok(())
    }

    pub fn remove_lead(&mut self, number: &str) -> Result<()> {
        let before = self.leads.len();
        self.leads.retain(|l| l.number != number.trim());
        if self.leads.len() == before {
            return Err(format!("no lead {} is measured", number.trim()));
        }
        Ok(())
    }

    pub fn measure_outline(&mut self, width: &str, height: &str, x: &str, y: &str) -> Result<()> {
        let size = [
            length("outline width", width)?,
            length("outline height", height)?,
        ];
        if size.iter().any(|v| *v <= 0) {
            return Err("a measured outline is wider and taller than zero".to_string());
        }
        let centre = [length("outline x", x)?, length("outline y", y)?];
        let outline = Outline { size, centre };
        if outline
            .extent()
            .iter()
            .flatten()
            .any(|v| v.abs() > MAX_COORD / 4)
        {
            return Err("the measured outline lies outside the drawable frame".to_string());
        }
        self.outline = Some(outline);
        Ok(())
    }

    pub fn set_limit(&mut self, kind: LimitKind, text: &str) -> Result<()> {
        let limit = parse_limit(kind, text)?;
        self.limits.retain(|l| l.kind != kind);
        self.limits.push(limit);
        self.limits.sort_by_key(|l| l.kind);
        Ok(())
    }

    pub fn link_solid(&mut self, path: &str) -> Result<SolidKind> {
        let path = path.trim();
        let kind = solid_kind(path).ok_or_else(|| {
            format!(
                "{path:?} is neither a STEP solid under mechanical/ nor a 04 part \
                 mechanical/<name>.json in this project"
            )
        })?;
        if self.solid.as_deref() != Some(path) {
            self.pose = None;
        }
        self.solid = Some(path.to_string());
        Ok(kind)
    }

    pub fn align_body(
        &mut self,
        extent: Option<[[i64; 2]; 3]>,
        x: &str,
        y: &str,
        z: &str,
        turn: &str,
    ) -> Result<BodyPose> {
        let solid = self.solid.as_deref().ok_or(
            "no solid is linked: link the package body with Link solid before aligning it",
        )?;
        let offset = [
            length("body x", x)?,
            length("body y", y)?,
            length("body z", z)?,
        ];
        let degrees = turn
            .trim()
            .trim_end_matches('°')
            .trim_end_matches("deg")
            .trim();
        let quarter_turns = match degrees {
            "0" => 0,
            "90" => 1,
            "180" => 2,
            "270" => 3,
            other => {
                return Err(format!(
                    "the body turn {other:?} is not 0, 90, 180 or 270 degrees; a package body \
                     sits square on its footprint"
                ));
            }
        };
        if let Some(e) = &extent
            && e.iter().any(|[lo, hi]| lo >= hi)
        {
            return Err(format!("{solid} has an empty bounding box, so it has no body to align"));
        }
        let pose = BodyPose {
            offset,
            quarter_turns,
            extent,
        };
        let far = |v: &i64| v.abs() > MAX_COORD / 4;
        if offset.iter().any(far)
            || pose.footprint().is_some_and(|f| f.iter().flatten().any(far))
            || pose.heights().is_some_and(|h| h.iter().any(far))
        {
            return Err("the aligned body lies outside the drawable frame".to_string());
        }
        self.pose = Some(pose);
        Ok(pose)
    }

    pub fn reserve_space(&mut self, clearance: &str, removal: &str) -> Result<Reserve> {
        let clearance = length("assembly clearance", clearance)?;
        if !(0..=MAX_CLEARANCE).contains(&clearance) {
            return Err(format!(
                "an assembly clearance is 0 to {} mm",
                nm_to_mm(MAX_CLEARANCE)
            ));
        }
        let removal = length("removal height", removal)?;
        if removal <= 0 || removal > MAX_COORD / 4 {
            return Err(
                "the removal height is how far above the board stays free to lift the part out; \
                 it is above zero and inside the drawable frame"
                    .to_string(),
            );
        }
        let reserve = Reserve { clearance, removal };
        self.reserve = Some(reserve);
        Ok(reserve)
    }

    pub fn courtyard(&self) -> Option<[Point; 2]> {
        let reserve = self.reserve?;
        let mut boxes: Vec<[Point; 2]> = self.pads.iter().map(SketchedPad::extent).collect();
        boxes.extend(self.outline.as_ref().map(Outline::extent));
        boxes.extend(self.pose.as_ref().and_then(BodyPose::footprint));
        let lo = boxes
            .iter()
            .map(|b| b[0])
            .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1])])?;
        let hi = boxes
            .iter()
            .map(|b| b[1])
            .reduce(|a, b| [a[0].max(b[0]), a[1].max(b[1])])?;
        let c = reserve.clearance;
        let g = COURTYARD_GRID;
        Some([
            [(lo[0] - c).div_euclid(g) * g, (lo[1] - c).div_euclid(g) * g],
            [
                -((-(hi[0] + c)).div_euclid(g) * g),
                -((-(hi[1] + c)).div_euclid(g) * g),
            ],
        ])
    }

    pub fn dimensions(&self) -> String {
        let mm = nm_to_mm;
        if self.pads.is_empty() {
            if self.leads.is_empty() {
                return "no pads sketched and no leads measured".to_string();
            }
            let mut leads: Vec<&Lead> = self.leads.iter().collect();
            leads.sort_by(|a, b| pin_order(&a.number, &b.number));
            let mut parts = vec![format!(
                "leads {}",
                leads
                    .iter()
                    .map(|l| format!(
                        "{} at ({}, {}) mm, {} mm thick",
                        l.number,
                        mm(l.at[0]),
                        mm(l.at[1]),
                        mm(l.diameter)
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            )];
            let steps: Vec<String> = leads
                .windows(2)
                .map(|w| {
                    let [dx, dy] = [w[1].at[0] - w[0].at[0], w[1].at[1] - w[0].at[1]];
                    let d = ((dx as f64).powi(2) + (dy as f64).powi(2)).sqrt().round() as i64;
                    format!("{}→{} {} mm", w[0].number, w[1].number, mm(d))
                })
                .collect();
            if !steps.is_empty() {
                parts.push(format!("pitch {}", steps.join(", ")));
            }
            parts.push("no footprint: a breadboard takes the leads".to_string());
            return parts.join(" · ");
        }
        let mut pads: Vec<&SketchedPad> = self.pads.iter().collect();
        pads.sort_by(|a, b| pin_order(&a.number, &b.number));
        let mut parts = vec![
            pads.iter()
                .map(|p| {
                    format!(
                        "{} {} {} × {} mm at ({}, {}){}",
                        p.number,
                        p.shape.name(),
                        mm(p.size[0]),
                        mm(p.size[1]),
                        mm(p.at[0]),
                        mm(p.at[1]),
                        if matches!(p.shape, PadShape::RoundRect { .. }) {
                            match p.shape.corner_radius(p.size) {
                                Ok(r) => format!(" with {} mm corner radius", mm(r)),
                                Err(e) => format!(" · {e}"),
                            }
                        } else {
                            String::new()
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join(", "),
        ];
        let steps: Vec<String> = pads
            .windows(2)
            .map(|w| {
                let [dx, dy] = [w[1].at[0] - w[0].at[0], w[1].at[1] - w[0].at[1]];
                let d = ((dx as f64).powi(2) + (dy as f64).powi(2)).sqrt().round() as i64;
                format!("{}→{} {} mm", w[0].number, w[1].number, mm(d))
            })
            .collect();
        if !steps.is_empty() {
            parts.push(format!("pitch {}", steps.join(", ")));
        }
        let lo = pads
            .iter()
            .map(|p| p.extent()[0])
            .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1])]);
        let hi = pads
            .iter()
            .map(|p| p.extent()[1])
            .reduce(|a, b| [a[0].max(b[0]), a[1].max(b[1])]);
        if let (Some(lo), Some(hi)) = (lo, hi) {
            parts.push(format!(
                "lands span {} × {} mm",
                mm(hi[0] - lo[0]),
                mm(hi[1] - lo[1])
            ));
        }
        match (&self.solid, &self.pose) {
            (Some(solid), Some(pose)) => parts.push(match (pose.footprint(), pose.heights()) {
                (Some([a, b]), Some([z0, z1])) => format!(
                    "body {solid} turned {}° over ({}, {})–({}, {}) mm, {} to {} mm above the \
                     board",
                    pose.degrees(),
                    mm(a[0]),
                    mm(a[1]),
                    mm(b[0]),
                    mm(b[1]),
                    mm(z0),
                    mm(z1)
                ),
                _ => format!(
                    "body {solid} turned {}° at ({}, {}, {}) mm as entered; Lince does not \
                     measure a STEP file",
                    pose.degrees(),
                    mm(pose.offset[0]),
                    mm(pose.offset[1]),
                    mm(pose.offset[2])
                ),
            }),
            (Some(solid), None) => parts.push(format!("body {solid} not aligned yet")),
            (None, _) => {}
        }
        if let (Some(reserve), Some([a, b])) = (self.reserve, self.courtyard()) {
            parts.push(format!(
                "courtyard ({}, {})–({}, {}) mm with {} mm clearance, {} mm kept free above",
                mm(a[0]),
                mm(a[1]),
                mm(b[0]),
                mm(b[1]),
                mm(reserve.clearance),
                mm(reserve.removal)
            ));
        }
        parts.join(" · ")
    }

    fn body_findings(&self, out: &mut Vec<String>) {
        let mm = nm_to_mm;
        if let Some(solid) = &self.solid
            && self.pose.is_none()
        {
            out.push(format!(
                "the body {solid} is linked but not aligned on the footprint: enter its place and \
                 turn and press Align body"
            ));
        }
        let Some(pose) = &self.pose else { return };
        if let (Some(outline), Some([a, b])) = (&self.outline, pose.footprint()) {
            let [lo, hi] = outline.extent();
            for (edge, body, measured) in [
                ("left", a[0], lo[0]),
                ("top", a[1], lo[1]),
                ("right", b[0], hi[0]),
                ("bottom", b[1], hi[1]),
            ] {
                if (body - measured).abs() > ALIGN_TOLERANCE {
                    out.push(format!(
                        "the aligned body's {edge} edge is at {} mm and the measured outline's at \
                         {} mm, {} mm apart (more than {} mm): move or turn it with Align body",
                        mm(body),
                        mm(measured),
                        mm((body - measured).abs()),
                        mm(ALIGN_TOLERANCE)
                    ));
                }
            }
        }
        if let Some([bottom, top]) = pose.heights() {
            if bottom < 0 {
                out.push(format!(
                    "the aligned body sinks {} mm into the board: raise it with Body Z",
                    mm(-bottom)
                ));
            }
            if let Some(reserve) = self.reserve
                && reserve.removal < top
            {
                out.push(format!(
                    "the {} mm kept free above the board is lower than the body's top at {} mm: \
                     the part cannot be lifted out; reserve at least its height",
                    mm(reserve.removal),
                    mm(top)
                ));
            }
        }
    }

    fn terminal_findings(&self, out: &mut Vec<String>) {
        let units: BTreeSet<u8> = self.pins.iter().map(|p| p.unit).collect();
        if let Some(last) = units.last() {
            for unit in 1..*last {
                if !units.contains(&unit) {
                    out.push(format!(
                        "unit {unit} draws no pin while unit {last} does: KiCad numbers units \
                         without gaps, so move a pin into unit {unit} with Set unit"
                    ));
                }
            }
        }
        for pad in self.pads.iter().filter(|p| p.unused) {
            if let Some(pin) = self.pins.iter().find(|p| p.number == pad.number) {
                out.push(format!(
                    "pad {} is marked unused, yet pin {} {} lands on it",
                    pad.number, pin.number, pin.name
                ));
            }
        }
    }

    pub fn variant_ports(&self, map: &str) -> Result<Vec<(String, String)>> {
        let mut out: Vec<(String, String)> = Vec::new();
        for pair in map.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (pin, port) = pair
                .split_once('=')
                .map(|(a, b)| (a.trim(), b.trim()))
                .filter(|(a, b)| !a.is_empty() && !b.is_empty())
                .ok_or_else(|| {
                    format!("terminal map entry {pair:?} is not written pin=port, such as 1=VIN")
                })?;
            match self.pins.iter().find(|p| p.number == pin) {
                None => {
                    return Err(format!(
                        "terminal map names pin {pin}, which {} does not draw",
                        self.name
                    ));
                }
                Some(DrawnPin {
                    stacked_on: Some(host),
                    ..
                }) => {
                    return Err(format!(
                        "terminal map names pin {pin}, which is stacked under pin {host} and \
                         shares its port; name pin {host}"
                    ));
                }
                Some(_) => {}
            }
            if out.iter().any(|(p, _)| p == pin) {
                return Err(format!("terminal map names pin {pin} twice"));
            }
            if let Some((other, _)) = out.iter().find(|(_, q)| q == port) {
                return Err(format!(
                    "terminal map puts pins {other} and {pin} on the same port {port}"
                ));
            }
            out.push((pin.to_string(), port.to_string()));
        }
        if let Some(open) = self
            .pins
            .iter()
            .filter(|p| p.stacked_on.is_none())
            .find(|p| !out.iter().any(|(pin, _)| *pin == p.number))
        {
            return Err(format!(
                "pin {} is drawn but the terminal map names no port for it",
                open.number
            ));
        }
        out.sort_by(|(a, _), (b, _)| pin_order(a, b));
        Ok(out)
    }

    pub fn link_model(&mut self, link: Option<ModelLink>) {
        if link.is_some() {
            self.primitive = None;
        }
        self.model = link;
    }

    pub fn map(&mut self, pin: &str, pad: &str) -> Result<String> {
        let (pin, pad) = (pin.trim(), pad.trim());
        match self.pads.iter().find(|p| p.number == pad) {
            None if self.leads.iter().any(|l| l.number == pad) => {}
            None => return Err(format!("no pad {pad} is sketched and no lead {pad} is measured")),
            Some(p) if p.unused => {
                return Err(format!(
                    "pad {pad} is marked unused; clear that before landing a pin on it"
                ));
            }
            Some(_) => {}
        }
        let index = self
            .pins
            .iter()
            .position(|p| p.number == pin)
            .ok_or_else(|| format!("no pin {pin} is drawn"))?;
        if pin == pad {
            return Ok(format!("pin {pin} already lands on pad {pad}"));
        }
        if let Some(other) = self.pins.iter().find(|p| p.number == pad) {
            return Err(format!(
                "pad {pad} already carries pin {} {}; one pin lands on one pad",
                other.number, other.name
            ));
        }
        for p in &mut self.pins {
            if p.stacked_on.as_deref() == Some(pin) {
                p.stacked_on = Some(pad.to_string());
            }
        }
        self.pins[index].number = pad.to_string();
        Ok(format!(
            "pin {} now lands on pad {pad} and is numbered {pad}",
            self.pins[index].name
        ))
    }

    pub fn terminal_map(&self) -> TerminalMap {
        let pads: BTreeSet<&str> = self.pads.iter().map(|p| p.number.as_str()).collect();
        let pins: BTreeSet<&str> = self.pins.iter().map(|p| p.number.as_str()).collect();
        let mut map = TerminalMap::default();
        for pin in &self.pins {
            if pads.contains(pin.number.as_str()) {
                map.links.push(Link {
                    pin: pin.number.clone(),
                    name: pin.name.clone(),
                    pad: pin.number.clone(),
                });
            } else {
                map.open_pins.push(pin.number.clone());
            }
        }
        for pad in &self.pads {
            if pad.unused {
                map.unused_pads.push(pad.number.clone());
            } else if !pins.contains(pad.number.as_str()) {
                map.open_pads.push(pad.number.clone());
            }
        }
        map
    }

    pub fn terminals(&self) -> Vec<DraftTerminal> {
        let pads: BTreeSet<&str> = self.pads.iter().map(|p| p.number.as_str()).collect();
        let split = self.pins.iter().any(|p| p.unit > 1);
        let mut out = Vec::new();
        for host in self.pins.iter().filter(|p| p.stacked_on.is_none()) {
            let pins: Vec<String> = std::iter::once(host)
                .chain(
                    self.pins
                        .iter()
                        .filter(|p| p.stacked_on.as_deref() == Some(host.number.as_str())),
                )
                .map(|p| p.number.clone())
                .collect();
            out.push(DraftTerminal {
                function: host.name.clone(),
                electrical: host.electrical,
                unit: split.then_some(host.unit),
                pads: pins
                    .iter()
                    .filter(|n| pads.contains(n.as_str()))
                    .cloned()
                    .collect(),
                pins,
                alternates: host.alternates.clone(),
                port: self.model.as_ref().and_then(|m| {
                    m.ports
                        .iter()
                        .find(|(pin, _)| *pin == host.number)
                        .map(|(_, port)| port.clone())
                }),
                unused: false,
            });
        }
        for pad in self.pads.iter().filter(|p| p.unused) {
            out.push(DraftTerminal {
                function: "unused".to_string(),
                electrical: ElectricalType::NoConnect,
                unit: None,
                pins: Vec::new(),
                pads: vec![pad.number.clone()],
                alternates: Vec::new(),
                port: None,
                unused: true,
            });
        }
        out
    }

    pub fn terminal(&self, number: &str) -> Option<DraftTerminal> {
        let number = number.trim();
        self.terminals()
            .into_iter()
            .find(|t| t.pins.iter().chain(&t.pads).any(|n| n == number))
    }

    pub fn symbol_draft(&self) -> SymbolDraft {
        let [hw, hh] = [self.body[0] / 2, self.body[1] / 2];
        let mut properties = vec![DraftProperty {
            key: "Footprint".to_string(),
            value: if self.pads.is_empty() {
                String::new()
            } else {
                format!("{LIBRARY}:{}", self.name)
            },
            hidden: true,
        }];
        if !self.leads.is_empty() {
            properties.push(DraftProperty {
                key: LEADS_PROPERTY.to_string(),
                value: leads_text(&self.leads),
                hidden: true,
            });
        }
        for limit in &self.limits {
            properties.push(DraftProperty {
                key: limit.kind.key().to_string(),
                value: limit.text.clone(),
                hidden: true,
            });
        }
        if let Some(solid) = &self.solid {
            properties.push(DraftProperty {
                key: SOLID_PROPERTY.to_string(),
                value: solid.clone(),
                hidden: true,
            });
        }
        if let Some(device) = self.primitive {
            device.properties(&mut properties);
        }
        if let Some(model) = &self.model {
            properties.push(DraftProperty {
                key: MODEL_PROPERTY.to_string(),
                value: format!("{}#{}", model.file, model.revision),
                hidden: true,
            });
            properties.push(DraftProperty {
                key: MODEL_PINS_PROPERTY.to_string(),
                value: model.map_text(),
                hidden: true,
            });
            if !model.digest.is_empty() {
                properties.push(DraftProperty {
                    key: MODEL_DIGEST_PROPERTY.to_string(),
                    value: model.digest.clone(),
                    hidden: true,
                });
            }
        }
        let unused: Vec<&str> = self
            .pads
            .iter()
            .filter(|p| p.unused)
            .map(|p| p.number.as_str())
            .collect();
        if !unused.is_empty() {
            properties.push(DraftProperty {
                key: UNUSED_PROPERTY.to_string(),
                value: unused.join(","),
                hidden: true,
            });
        }
        SymbolDraft {
            name: self.name.clone(),
            reference: self.reference.clone(),
            value: self.nominal.clone().unwrap_or_else(|| self.name.clone()),
            body: Some(([-hw, hh], [hw, -hh])),
            hide_pin_names: false,
            hide_pin_numbers: false,
            pins: self
                .pins
                .iter()
                .map(|p| PinDraft {
                    number: p.number.clone(),
                    name: p.name.clone(),
                    electrical: p.electrical,
                    at: p.connection(self.body),
                    orientation_mdeg: p.side.orientation_mdeg(),
                    length: PIN_LENGTH,
                    unit: p.unit,
                    alternates: p.alternates.clone(),
                    hidden: p.stacked_on.is_some(),
                })
                .collect(),
            properties,
        }
    }

    pub fn footprint_text(&self) -> String {
        let mm = nm_to_mm;
        let mut top = self.pads.iter().map(|p| p.at[1]).min().unwrap_or(0);
        let mut bottom = self.pads.iter().map(|p| p.at[1]).max().unwrap_or(0);
        if let Some(outline) = &self.outline {
            let [lo, hi] = outline.extent();
            top = top.min(lo[1]);
            bottom = bottom.max(hi[1]);
        }
        let through = self.pads.iter().any(|p| p.kind == PadKind::ThruHole);
        let mut out = format!(
            "(footprint \"{name}\"\n  (version {FOOTPRINT_VERSION})\n  (generator \"{GENERATOR}\")\n  (layer \"F.Cu\")\n",
            name = self.name
        );
        if let Some(outline) = &self.outline {
            out.push_str(&format!(
                "  (descr \"Measured outline {} x {} mm\")\n",
                mm(outline.size[0]),
                mm(outline.size[1])
            ));
        }
        out.push_str(&format!(
            "  (property \"Reference\" \"REF**\" (at 0 {} 0) (layer \"F.SilkS\")\n    (effects (font (size 1 1) (thickness 0.15))))\n",
            mm(top - 2_000_000)
        ));
        out.push_str(&format!(
            "  (property \"Value\" \"{}\" (at 0 {} 0) (layer \"F.Fab\")\n    (effects (font (size 1 1) (thickness 0.15))))\n",
            self.name,
            mm(bottom + 2_000_000)
        ));
        let hidden = |key: &str, value: String| {
            format!(
                "  (property \"{key}\" \"{value}\" (at 0 0 0) (layer \"F.Fab\") (hide yes)\n    (effects (font (size 1 1) (thickness 0.15))))\n"
            )
        };
        if let (Some(solid), Some(pose)) = (&self.solid, &self.pose)
            && solid_kind(solid) == Some(SolidKind::Part)
        {
            out.push_str(&hidden(
                BODY_POSE_PROPERTY,
                format!(
                    "x {} y {} z {} mm, turn {}",
                    mm(pose.offset[0]),
                    mm(pose.offset[1]),
                    mm(pose.offset[2]),
                    pose.degrees()
                ),
            ));
        }
        if let Some(reserve) = &self.reserve {
            out.push_str(&hidden(
                REMOVAL_PROPERTY,
                format!("{} mm", mm(reserve.removal)),
            ));
        }
        out.push_str(if through {
            "  (attr through_hole)\n"
        } else {
            "  (attr smd)\n"
        });
        if let Some(outline) = &self.outline {
            let [lo, hi] = outline.extent();
            out.push_str(&format!(
                "  (fp_rect (start {} {}) (end {} {})\n    (stroke (width 0.1) (type default)) (fill no) (layer \"F.Fab\"))\n",
                mm(lo[0]),
                mm(lo[1]),
                mm(hi[0]),
                mm(hi[1])
            ));
        }
        if let Some([lo, hi]) = self.courtyard() {
            out.push_str(&format!(
                "  (fp_rect (start {} {}) (end {} {})\n    (stroke (width 0.05) (type default)) (fill no) (layer \"F.CrtYd\"))\n",
                mm(lo[0]),
                mm(lo[1]),
                mm(hi[0]),
                mm(hi[1])
            ));
        }
        for pad in &self.pads {
            let layers = pad
                .layers()
                .iter()
                .map(|l| format!("\"{l}\""))
                .collect::<Vec<_>>()
                .join(" ");
            out.push_str(&format!(
                "  (pad \"{}\" {} {} (at {} {}) (size {} {})\n    ",
                pad.number,
                pad.kind.name(),
                pad.shape.name(),
                mm(pad.at[0]),
                mm(pad.at[1]),
                mm(pad.size[0]),
                mm(pad.size[1])
            ));
            if let Some(drill) = pad.drill {
                out.push_str(&format!("(drill {}) ", mm(drill)));
            }
            out.push_str(&format!("(layers {layers})"));
            if let PadShape::RoundRect { ratio: Some(ratio) } = &pad.shape {
                out.push_str(&format!(" (roundrect_rratio {ratio})"));
            }
            out.push_str(")\n");
        }
        if let Some(solid) = &self.solid
            && solid_kind(solid) == Some(SolidKind::Step)
        {
            let pose = self.pose.unwrap_or(BodyPose {
                offset: [0, 0, 0],
                quarter_turns: 0,
                extent: None,
            });
            out.push_str(&format!(
                "  (model \"${{KIPRJMOD}}/../{solid}\"\n    (offset (xyz {} {} {})) (scale (xyz 1 1 1)) (rotate (xyz 0 0 {})))\n",
                mm(pose.offset[0]),
                mm(-pose.offset[1]),
                mm(pose.offset[2]),
                pose.degrees()
            ));
        }
        let trimmed = out.trim_end_matches('\n').to_string();
        format!("{trimmed})\n")
    }

    fn symbol_text(&self) -> Result<String> {
        let mut library = SymbolLibrary::blank(&format!("{LIBRARY}.kicad_sym"))?;
        let mut ids = Identities::seeded(&self.name);
        library.add_symbol(&self.symbol_draft(), &mut ids)?;
        String::from_utf8(library.bytes().to_vec()).map_err(|e| e.to_string())
    }

    pub fn manifest(&self) -> Manifest {
        Manifest {
            library: LIBRARY.to_string(),
            revision: "draft".to_string(),
            symbol: self.name.clone(),
            footprint: self.name.clone(),
            license: "project".to_string(),
            mappings: self
                .terminals()
                .into_iter()
                .enumerate()
                .map(|(i, t)| mapping(i as u64 + 1, t))
                .collect(),
        }
    }

    pub fn findings(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.primitive_findings(&mut out);
        if self.pins.is_empty() {
            out.push("the symbol has no pins: add one with Add pin".to_string());
        }
        if self.pads.is_empty() && self.leads.is_empty() {
            out.push(
                "the package has no contacts: measure its leads with Add lead to test a leaded \
                 part on a breadboard, or sketch its pads with Add pad for a board"
                    .to_string(),
            );
        }
        if !self.pads.is_empty() && self.outline.is_none() {
            out.push(
                "the package body is not measured: enter its measured outline before its pads \
                 are trusted to fit"
                    .to_string(),
            );
        }
        self.body_findings(&mut out);
        self.terminal_findings(&mut out);
        self.lead_findings(&mut out);
        if self.pins.is_empty() || (self.pads.is_empty() && self.leads.is_empty()) {
            return out;
        }
        let symbol = match self.symbol_text() {
            Ok(text) => text,
            Err(why) => {
                out.push(format!("the symbol cannot be written: {why}"));
                return out;
            }
        };
        if self.pads.is_empty() {
            self.model_findings(&mut out);
            if out.is_empty() {
                let file = format!("{LIBRARY}.kicad_sym");
                let read = SymbolLibrary::parse(&file, symbol.as_bytes()).and_then(|library| {
                    let drawn = library
                        .symbol(&self.name)
                        .ok_or_else(|| format!("{file} has no symbol {}", self.name))?;
                    lead_part(&format!("{LIBRARY}:{}", self.name), drawn, &file)
                });
                if let Err(why) = read {
                    out.push(format!("the library reader refuses the part: {why}"));
                }
            }
            return out;
        }
        let footprint = self.footprint_text();
        let manifest = self.manifest();
        match library::unmapped(&manifest, &symbol, &footprint) {
            Ok(open) => {
                for finding in open {
                    out.push(match finding.what {
                        "package contact" => format!(
                            "pad {} at {} of the footprint has no pin: map a pin onto it",
                            finding.name, finding.at
                        ),
                        "mapped package contact absent from the library" => format!(
                            "pin {} at {} of the symbol lands on no pad: pad {} is not sketched, \
                             so map the pin onto a pad",
                            finding.name,
                            site(&symbol, &format!("(number \"{}\"", finding.name)),
                            finding.name
                        ),
                        other => format!("{other} {} at {}", finding.name, finding.at),
                    });
                }
            }
            Err(why) => out.push(format!("the terminal map cannot be read: {why}")),
        }
        self.model_findings(&mut out);
        if out.is_empty()
            && let Err(why) = library::import(&manifest, &symbol, &footprint)
        {
            out.push(format!("the library reader refuses the part: {why}"));
        }
        out
    }

    fn model_findings(&self, out: &mut Vec<String>) {
        if let Some(model) = &self.model
            && let Err(why) = self.variant_ports(&model.map_text())
        {
            out.push(format!(
                "the behavior model {} no longer fits the drawn pins: {why}; press Behavior again",
                model.file
            ));
        }
    }

    fn lead_findings(&self, out: &mut Vec<String>) {
        if self.leads.is_empty() {
            return;
        }
        for pin in &self.pins {
            if !self.leads.iter().any(|l| l.number == pin.number) {
                out.push(format!(
                    "pin {} {} lands on no lead: measure lead {} with Add lead, or map the pin \
                     onto a measured lead",
                    pin.number, pin.name, pin.number
                ));
            }
        }
        for lead in &self.leads {
            if !self.pins.iter().any(|p| p.number == lead.number) {
                out.push(format!(
                    "lead {} has no pin: draw pin {} or join the lead to a pin's function",
                    lead.number, lead.number
                ));
            }
            if self.pads.is_empty() {
                continue;
            }
            match self
                .pads
                .iter()
                .find(|p| p.number == lead.number && !p.unused)
            {
                None => out.push(format!(
                    "lead {} has no pad under it: a board takes this part only with a pad for \
                     every lead",
                    lead.number
                )),
                Some(pad) if pad.at != lead.at => out.push(format!(
                    "lead {} at ({}, {}) mm and pad {} at ({}, {}) mm disagree: a pad sits \
                     under its lead",
                    lead.number,
                    nm_to_mm(lead.at[0]),
                    nm_to_mm(lead.at[1]),
                    pad.number,
                    nm_to_mm(pad.at[0]),
                    nm_to_mm(pad.at[1])
                )),
                Some(_) => {}
            }
        }
    }

    pub fn edits(&self, files: &LibraryFiles, ids: &mut Identities) -> Result<Vec<Edit>> {
        let findings = self.findings();
        if !findings.is_empty() {
            return Err(format!(
                "{} is not accepted: {}",
                self.name,
                findings.join("; ")
            ));
        }
        let mut edits = vec![Edit {
            file: files.symbols.clone(),
            target: Target::Root,
            change: Change::AddLibrarySymbol {
                draft: self.symbol_draft(),
                uuid: ids.next(),
            },
        }];
        let footprint = !self.pads.is_empty();
        if footprint {
            edits.push(Edit {
                file: files.footprint_file(&self.name),
                target: Target::Root,
                change: Change::AddLibraryFootprint {
                    text: self.footprint_text(),
                },
            });
        }
        for (needed, kind) in [
            (files.register_symbols, TableKind::Symbol),
            (files.register_footprints && footprint, TableKind::Footprint),
        ] {
            if needed {
                edits.push(Edit {
                    file: kind.file().to_string(),
                    target: Target::Root,
                    change: Change::RegisterLibrary { kind },
                });
            }
        }
        Ok(edits)
    }

    pub fn preview(&self, project: &str) -> Result<SheetPreview> {
        if self.pins.is_empty() {
            return Err(format!(
                "{} has no pins yet, so a sheet would have nothing to connect",
                self.name
            ));
        }
        let mut ids = Identities::seeded(&format!("{project}/{}/preview", self.name));
        let lib_id = format!("{LIBRARY}:{}", self.name);
        let mut embedded = self.symbol_draft();
        embedded.name = lib_id.clone();
        let file = "preview.kicad_sch".to_string();
        let text = format!(
            "(kicad_sch (version {SHEET_VERSION}) (generator \"{GENERATOR}\")\n  (uuid \"{}\") (paper \"A4\")\n  (lib_symbols\n    {})\n  (sheet_instances (path \"/\" (page \"1\"))))\n",
            ids.next(),
            write(&definition_node(&embedded, None))
        );
        let mut files = BTreeMap::from([(file.clone(), Source::parse(&file, text.as_bytes())?)]);
        let reference = format!("{}1", self.reference);
        let units: BTreeSet<u8> = self.pins.iter().map(|p| p.unit).collect();
        let step = self.body[0] + 4 * PIN_LENGTH;
        let placements: Vec<Edit> = units
            .iter()
            .enumerate()
            .map(|(i, unit)| Edit {
                file: file.clone(),
                target: Target::Root,
                change: Change::AddSymbol {
                    lib_id: lib_id.clone(),
                    footprint: None,
                    reference: reference.clone(),
                    value: self.nominal.clone().unwrap_or_else(|| self.name.clone()),
                    at: [PREVIEW_AT[0] + i as i64 * step, PREVIEW_AT[1]],
                    rotation_mdeg: 0,
                    unit: *unit,
                    uuid: ids.next(),
                },
            })
            .collect();
        let staged = edit::apply(&mut files, &placements)?;
        let bytes = staged
            .bytes
            .get(&file)
            .ok_or_else(|| format!("{file}: the preview placed nothing"))?;
        let sheet = SheetFile::parse(&file, bytes)?;
        let instances: Vec<_> = sheet
            .symbols()
            .iter()
            .filter(|s| s.reference == reference)
            .collect();
        let instance = *instances
            .first()
            .ok_or_else(|| format!("{file}: {reference} is missing after reopen"))?;
        let definition = sheet
            .lib_symbols()
            .iter()
            .find(|s| s.name == instance.lib_id)
            .ok_or_else(|| format!("{file}: {lib_id} is not embedded after reopen"))?;
        let pads: BTreeSet<&str> = self.pads.iter().map(|p| p.number.as_str()).collect();
        let mut body = Vec::new();
        let mut pins = Vec::new();
        for instance in instances.iter().copied() {
            let transform =
                Transform::of(instance.rotation_mdeg, instance.mirror.as_deref(), &file)?;
            let place = |p: Point| {
                let local = transform.apply(p);
                [instance.at[0] + local[0], instance.at[1] + local[1]]
            };
            if let Some([start, end]) = definition.graphics.iter().find_map(|g| match g {
                crate::kicad::symbol::Graphic::Rectangle { start, end } => Some([*start, *end]),
                _ => None,
            }) {
                body.push([place(start), place(end)]);
            }
            for (number, anchor, electrical) in sheet.pin_anchors(instance)? {
                pins.push(PreviewPin {
                    name: definition
                        .pin(&number)
                        .map_or_else(|| "~".to_string(), |p| p.name.clone()),
                    pad: pads.contains(number.as_str()).then(|| number.clone()),
                    unit: instance.unit,
                    number,
                    anchor,
                    electrical,
                });
            }
        }
        let terminals = self.terminals();
        let graph = sheet.graph()?;
        let shorted = graph
            .groups
            .iter()
            .filter(|g| g.len() > 1)
            .map(|g| g.iter().map(|p| p.number.clone()).collect::<Vec<String>>())
            .filter(|numbers| {
                !terminals
                    .iter()
                    .any(|t| numbers.iter().all(|n| t.pins.contains(n)))
            })
            .collect();
        Ok(SheetPreview {
            lib_id,
            reference,
            at: instance.at,
            pins,
            body,
            shorted,
            sheet: bytes.clone(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewPin {
    pub number: String,
    pub name: String,
    pub electrical: ElectricalType,
    pub anchor: Point,
    pub pad: Option<String>,
    pub unit: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetPreview {
    pub lib_id: String,
    pub reference: String,
    pub at: Point,
    pub pins: Vec<PreviewPin>,
    pub body: Vec<[Point; 2]>,
    pub shorted: Vec<Vec<String>>,
    pub sheet: Vec<u8>,
}

pub fn library_contents(files: &BTreeMap<String, Vec<u8>>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (name, bytes) in files {
        if name.ends_with(".kicad_sym") {
            match SymbolLibrary::parse(name, bytes) {
                Ok(library) => {
                    for symbol in library.symbols() {
                        out.push((
                            name.clone(),
                            format!("symbol {} ({} pins)", symbol.name, symbol.pins.len()),
                        ));
                    }
                }
                Err(why) => out.push((name.clone(), format!("unreadable: {why}"))),
            }
        } else if name.ends_with(".kicad_mod") {
            match FootprintFile::parse(name, bytes) {
                Ok(file) => out.push((
                    name.clone(),
                    format!(
                        "footprint {} ({} pads)",
                        file.footprint().name,
                        file.footprint().pads.len()
                    ),
                )),
                Err(why) => out.push((name.clone(), format!("unreadable: {why}"))),
            }
        }
    }
    out
}

fn own_library(
    files: &BTreeMap<String, Vec<u8>>,
    kind: TableKind,
    nickname: &str,
) -> Result<String> {
    let what = match kind {
        TableKind::Symbol => "symbol",
        TableKind::Footprint => "footprint",
    };
    let bytes = files
        .get(kind.file())
        .ok_or_else(|| format!("the project has no {}", kind.file()))?;
    let table = LibraryTable::parse(kind.file(), bytes)?;
    let entry = table.entry(nickname).ok_or_else(|| {
        format!(
            "{what} library {nickname:?} is not in the project's {}; only the project's own \
             libraries are read",
            kind.file()
        )
    })?;
    let path = table.resolve(entry, Path::new(""))?;
    path.to_str()
        .map(str::to_string)
        .ok_or_else(|| format!("{}: the {nickname} library path is not UTF-8", kind.file()))
}

pub fn local_symbol(files:&BTreeMap<String,Vec<u8>>,id:&str)->Result<(String,crate::kicad::symbol::Symbol,String)>{
    let (nickname,name)=split_id(id)?;
    let path=own_library(files,TableKind::Symbol,nickname)?;
    let bytes=utf8(files,&path)?.as_bytes();
    let library=SymbolLibrary::parse(&path,bytes)?;
    let symbol=library.symbol(name).ok_or_else(||format!("Missing symbol {id}"))?.clone();
    let definition=crate::kicad::symbol::definition_text(&path,bytes,name)?;
    Ok((path,symbol,definition))
}

pub fn local_footprint(
    files: &BTreeMap<String, Vec<u8>>,
    footprint: &str,
) -> Result<(String, FootprintFile)> {
    let (nickname, name) = split_id(footprint)?;
    let dir = own_library(files, TableKind::Footprint, nickname)?;
    let file = format!("{dir}/{name}.kicad_mod");
    let parsed = FootprintFile::parse(&file, utf8(files, &file)?.as_bytes())?;
    Ok((file, parsed))
}

fn split_id(lib_id: &str) -> Result<(&str, &str)> {
    lib_id
        .split_once(':')
        .ok_or_else(|| format!("{lib_id:?} names no library"))
}

fn utf8<'a>(files: &'a BTreeMap<String, Vec<u8>>, name: &str) -> Result<&'a str> {
    let bytes = files
        .get(name)
        .ok_or_else(|| format!("the project has no {name}"))?;
    std::str::from_utf8(bytes).map_err(|e| format!("{name}: not UTF-8 ({e})"))
}

pub fn local_part(
    files: &BTreeMap<String, Vec<u8>>,
    lib_id: &str,
    footprint: &str,
) -> Result<crate::Part> {
    local_part_with_sources(files, lib_id, footprint).map(|(part, _, _)| part)
}

pub fn local_part_with_sources(
    files: &BTreeMap<String, Vec<u8>>,
    lib_id: &str,
    footprint: &str,
) -> Result<(crate::Part, String, Option<String>)> {
    if footprint.trim().is_empty() {
        let (nickname, name) = split_id(lib_id)?;
        let file = own_library(files, TableKind::Symbol, nickname)?;
        let library = SymbolLibrary::parse(&file, utf8(files, &file)?.as_bytes())?;
        let symbol = library
            .symbol(name)
            .ok_or_else(|| format!("{file} has no symbol {name}"))?;
        return Ok((lead_part(lib_id, symbol, &file)?, file, None));
    }
    let (symbol_nickname, symbol_name) = split_id(lib_id)?;
    let (footprint_nickname, footprint_name) = split_id(footprint)?;
    let symbol_file = own_library(files, TableKind::Symbol, symbol_nickname)?;
    let footprint_dir = own_library(files, TableKind::Footprint, footprint_nickname)?;
    let footprint_file = format!("{footprint_dir}/{footprint_name}.kicad_mod");
    let symbol_text = utf8(files, &symbol_file)?;
    let footprint_text = utf8(files, &footprint_file)?;
    let library = SymbolLibrary::parse(&symbol_file, symbol_text.as_bytes())?;
    let symbol = library
        .symbol(symbol_name)
        .ok_or_else(|| format!("{symbol_file} has no symbol {symbol_name}"))?;
    let mappings = symbol_terminals(symbol, &symbol_file)
        .map_err(|why| format!("{lib_id} {why}"))?
        .into_iter()
        .enumerate()
        .map(|(i, t)| mapping(i as u64 + 1, t))
        .collect();
    let manifest = Manifest {
        library: lib_id.to_string(),
        revision: "project".to_string(),
        symbol: symbol_name.to_string(),
        footprint: footprint_name.to_string(),
        license: "project".to_string(),
        mappings,
    };
    let open = library::unmapped(&manifest, symbol_text, footprint_text)?;
    if !open.is_empty() {
        let findings: Vec<String> = open
            .iter()
            .map(|f| match f.what {
                "package contact" => format!(
                    "pad {} at {} of {footprint_file} has no symbol pin",
                    f.name, f.at
                ),
                "mapped package contact absent from the library" => format!(
                    "pin {} of {symbol_name} in {symbol_file} lands on no pad: {footprint_file} \
                     has no pad {}",
                    f.name, f.name
                ),
                other => format!("{other} {} at {}", f.name, f.at),
            })
            .collect();
        return Err(format!(
            "{symbol_name} cannot be placed on a board: {}",
            findings.join("; ")
        ));
    }
    let part = library::import(&manifest, symbol_text, footprint_text)
        .map_err(|why| format!("{symbol_name} cannot be placed on a board: {why}"))?;
    Ok((part, symbol_file, Some(footprint_file)))
}

pub fn lead_part(
    lib_id: &str,
    symbol: &crate::kicad::symbol::Symbol,
    file: &str,
) -> Result<crate::Part> {
    let name = symbol.short_name().to_string();
    let text = symbol
        .property(LEADS_PROPERTY)
        .map(|p| p.value.as_str())
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| {
            format!(
                "{name} in {file} names no footprint and measures no leads, so neither a board nor \
                 a breadboard can take it"
            )
        })?;
    let leads = parse_leads(text, &format!("{LEADS_PROPERTY} of {name} in {file}"))?;
    let lead_of = |number: &str| {
        leads.iter().find(|l| l.number == number).ok_or_else(|| {
            format!("pin {number} of {name} in {file} lands on no lead: {LEADS_PROPERTY} measures no lead {number}")
        })
    };
    let through = |lead: &Lead| {
        (
            crate::Land::Circle {
                diameter: lead.diameter,
            },
            crate::Hole::Round {
                diameter: lead.diameter,
            },
        )
    };
    let mut part = crate::Part {
        library: lib_id.to_string(),
        version: "project".to_string(),
        symbol: name.clone(),
        footprint: LEADS_ONLY.to_string(),
        license: "project".to_string(),
        terminals: BTreeMap::new(),
    };
    let mut landed = BTreeSet::new();
    for (index, t) in symbol_terminals(symbol, file)?.into_iter().enumerate() {
        if t.unused {
            return Err(format!(
                "{name} in {file} leaves pad {} unused, and a leaded part with no footprint has \
                 no pads",
                t.pads.join("+")
            ));
        }
        let host = t
            .pins
            .first()
            .ok_or_else(|| format!("{name} in {file}: terminal {} has no pin", t.function))?;
        let first = lead_of(host)?;
        let symbol_at = symbol.pin(host).map(|p| p.at).unwrap_or([0, 0]);
        let mut extra = Vec::new();
        for number in &t.pins[1..] {
            let lead = lead_of(number)?;
            let (land, hole) = through(lead);
            extra.push(crate::Contact {
                pad: lead.number.clone(),
                offset: lead.at,
                land,
                hole,
                layers: crate::LayerSet::for_side(&crate::Side::Both),
                rotation_mdeg: 0,
            });
        }
        landed.extend(t.pins.iter().cloned());
        let (land, hole) = through(first);
        part.terminals.insert(
            index as crate::Id + 1,
            crate::Terminal {
                label: t.function.clone(),
                symbol_at,
                pin: host.clone(),
                pad: first.number.clone(),
                pins: t.pins.clone(),
                extra,
                model_pin: t.port.clone(),
                role: role_of(t.electrical),
                required: true,
                offset: first.at,
                diameter: first.diameter,
                drill: first.diameter,
                side: crate::Side::Both,
                land,
                hole,
                layers: crate::LayerSet::for_side(&crate::Side::Both),
                rotation_mdeg: 0,
                unused: false,
                unit: t.unit,
            },
        );
    }
    if let Some(open) = leads.iter().find(|l| !landed.contains(&l.number)) {
        return Err(format!(
            "lead {} of {name} in {file} has no symbol pin: draw pin {} or join it to a function",
            open.number, open.number
        ));
    }
    part.validate()
        .map_err(|why| format!("{name} in {file} is not a part the bench can take: {why}"))?;
    Ok(part)
}

pub fn footprint_of(symbol: &crate::kicad::symbol::Symbol, lib_id: &str) -> String {
    match symbol.property("Footprint").map(|p| p.value.trim()) {
        Some(named) if !named.is_empty() => named.to_string(),
        _ if symbol
            .property(LEADS_PROPERTY)
            .is_some_and(|p| !p.value.trim().is_empty()) =>
        {
            String::new()
        }
        _ => lib_id.to_string(),
    }
}

pub fn symbol_terminals(
    symbol: &crate::kicad::symbol::Symbol,
    file: &str,
) -> Result<Vec<DraftTerminal>> {
    let split = symbol.pins.iter().any(|p| p.unit > 1);
    let ports: Vec<(String, String)> = symbol
        .property(MODEL_PINS_PROPERTY)
        .map(|p| {
            p.value
                .split(',')
                .filter_map(|pair| pair.split_once('='))
                .map(|(pin, port)| (pin.trim().to_string(), port.trim().to_string()))
                .collect()
        })
        .unwrap_or_default();
    let mut groups: Vec<((u32, Point), Vec<&crate::kicad::symbol::SymbolPin>)> = Vec::new();
    let mut seen = BTreeSet::new();
    for pin in &symbol.pins {
        if !seen.insert(pin.number.as_str()) {
            continue;
        }
        let key = (pin.unit, pin.at);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, pins)) => pins.push(pin),
            None => groups.push((key, vec![pin])),
        }
    }
    let mut out = Vec::new();
    for (_, mut pins) in groups {
        if let Some(visible) = pins.iter().position(|p| !p.hidden) {
            let host = pins.remove(visible);
            pins.insert(0, host);
        }
        let host = pins[0];
        if !PIN_TYPES.iter().any(|(e, _)| *e == host.electrical) {
            return Err(format!(
                "pin {} in {file}: its pin type takes no terminal role",
                host.number
            ));
        }
        let numbers: Vec<String> = pins.iter().map(|p| p.number.clone()).collect();
        out.push(DraftTerminal {
            function: host.name.clone(),
            electrical: host.electrical,
            unit: split.then(|| u8::try_from(host.unit).unwrap_or(u8::MAX)),
            pads: numbers.clone(),
            pins: numbers,
            alternates: host.alternates.clone(),
            port: ports
                .iter()
                .find(|(pin, _)| *pin == host.number)
                .map(|(_, port)| port.clone()),
            unused: false,
        });
    }
    if let Some(unused) = symbol.property(UNUSED_PROPERTY) {
        for pad in unused.value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            out.push(DraftTerminal {
                function: "unused".to_string(),
                electrical: ElectricalType::NoConnect,
                unit: None,
                pins: Vec::new(),
                pads: vec![pad.to_string()],
                alternates: Vec::new(),
                port: None,
                unused: true,
            });
        }
    }
    Ok(out)
}

pub fn local_terminal(
    files: &BTreeMap<String, Vec<u8>>,
    lib_id: &str,
    number: &str,
) -> Result<Option<DraftTerminal>> {
    let (nickname, name) = split_id(lib_id)?;
    let file = own_library(files, TableKind::Symbol, nickname)?;
    let library = SymbolLibrary::parse(&file, utf8(files, &file)?.as_bytes())?;
    let symbol = library
        .symbol(name)
        .ok_or_else(|| format!("{file} has no symbol {name}"))?;
    Ok(symbol_terminals(symbol, &file)?
        .into_iter()
        .find(|t| t.pins.iter().chain(&t.pads).any(|n| n == number)))
}

pub fn local_parts(files: &BTreeMap<String, Vec<u8>>) -> Vec<(String, Result<crate::Part>)> {
    let Some(bytes) = files.get(TableKind::Symbol.file()) else {
        return Vec::new();
    };
    let table = match LibraryTable::parse(TableKind::Symbol.file(), bytes) {
        Ok(table) => table,
        Err(why) => return vec![(TableKind::Symbol.file().to_string(), Err(why))],
    };
    let mut out = Vec::new();
    for entry in table.entries() {
        let Ok(symbol_file) = own_library(files, TableKind::Symbol, &entry.name) else {
            continue;
        };
        let Some(bytes) = files.get(&symbol_file) else {
            continue;
        };
        let library = match SymbolLibrary::parse(&symbol_file, bytes) {
            Ok(library) => library,
            Err(why) => {
                out.push((symbol_file, Err(why)));
                continue;
            }
        };
        for symbol in library.symbols() {
            let lib_id = format!("{}:{}", entry.name, symbol.name);
            let footprint = footprint_of(symbol, &lib_id);
            out.push((symbol.name.clone(), local_part(files, &lib_id, &footprint)));
        }
    }
    out
}

pub fn terminal_line(t: &crate::Terminal) -> String {
    let land = match t.land() {
        crate::Land::Circle { diameter } => format!("circle {} mm", nm_to_mm(diameter)),
        crate::Land::Rect { size } => {
            format!("rect {} × {} mm", nm_to_mm(size[0]), nm_to_mm(size[1]))
        }
        crate::Land::Oval { size } => {
            format!("oval {} × {} mm", nm_to_mm(size[0]), nm_to_mm(size[1]))
        }
        crate::Land::RoundRect { size, .. } => {
            format!("roundrect {} × {} mm", nm_to_mm(size[0]), nm_to_mm(size[1]))
        }
        crate::Land::Polygon { outline } => format!("polygon of {} corners", outline.len()),
    };
    let hole = match t.hole() {
        crate::Hole::None => "surface land".to_string(),
        crate::Hole::Round { diameter } => format!("drill {} mm", nm_to_mm(diameter)),
        crate::Hole::Slot { size, .. } => {
            format!("slot {} × {} mm", nm_to_mm(size[0]), nm_to_mm(size[1]))
        }
    };
    let who = if t.unused {
        "unused".to_string()
    } else {
        format!("pin {}", t.pin)
    };
    format!("{who} → pad {}: {land}, {hole}", t.pads().join("+"))
}
