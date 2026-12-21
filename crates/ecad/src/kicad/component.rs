//! A new component drawn in the project library (09, **New component**).
//!
//! A builder draws the symbol body, adds numbered pins on its four sides, sketches the pads of
//! the package on a measured outline, enters the package limits with their units, maps every
//! pin to the pad it lands on, may link a solid the project already carries, and previews the
//! symbol placed on a new sheet. Only then is the library edit accepted, and it is one KiCad
//! change set ([`ComponentDraft::edits`]): the symbol joins the project's `Ailuros.kicad_sym`,
//! the footprint becomes `Ailuros.pretty/<name>.kicad_mod`, and a project that has no library
//! table yet gets one registering the `Ailuros` nickname. Nothing is written while the draft is
//! drawn.
//!
//! **The terminal map is KiCad's own.** A symbol pin reaches the package contact whose pad number
//! equals its pin number; that is the pin map KiCad, the board and [`crate::library`] read, so
//! nothing beside the two library files has to travel with the part. [`ComponentDraft::map`] draws
//! a pin onto a pad by giving the pin that pad's number, one pin per pad. A pin or a pad left
//! without a partner is a finding with its location in the authored text
//! ([`crate::library::unmapped`]), and a draft with any finding is refused before it can reach the
//! library: a part with a dangling contact never leaves the editor.
//!
//! **A terminal is one function on as many pins and pads as the package needs**
//! ([`ComponentDraft::terminals`]), each written the way KiCad itself reads it:
//!
//! - a split symbol draws each pin in a unit, `Name_U_1` ([`ComponentDraft::set_unit`]);
//! - a repeated ground or an exposed thermal pad lands on the function through a hidden passive
//!   pin stacked under the visible one at its connection point, numbered for its pad
//!   ([`ComponentDraft::join`]), so a sheet joins them with no wire and KiCad's board gives every
//!   one of those pads the same net;
//! - a configurable pin lists its other functions as KiCad `alternate`s
//!   ([`ComponentDraft::add_alternate`]);
//! - a contact left open by design is named in the hidden [`UNUSED_PROPERTY`]
//!   ([`ComponentDraft::mark_unused`]);
//! - the behavior model's port of each function is the variant's terminal map
//!   ([`MODEL_PINS_PROPERTY`]).
//!
//! [`local_part`] reads the same five back from the two library files alone.
//!
//! **A leaded part needs no footprint.** Its leads, measured on the part
//! ([`ComponentDraft::add_lead`]), are its package contacts: each pin lands on the lead of its
//! number, as on a pad. A draft with leads and no pads is accepted as its symbol alone, naming no
//! footprint and stating its leads in [`LEADS_PROPERTY`]; [`local_part`] reads it back as a part a
//! breadboard seats by those leads ([`lead_part`]), and a board refuses it until a land pattern is
//! drawn. Pads sketched beside leads are the optional land pattern, and every lead needs one.
//!
//! **The body sits where it was measured.** A linked solid is aligned on the footprint by a place
//! and a quarter turn ([`ComponentDraft::align_body`]). A 04 part's bounding box is compared edge
//! by edge with the measured outline, and a body standing more than [`ALIGN_TOLERANCE`] off it, or
//! sunk into the board, is a finding. [`ComponentDraft::reserve_space`] keeps room to place and
//! remove the part: a courtyard on `F.CrtYd` around the lands, the outline and the body, and a
//! height kept free above it that must clear the body's top.
//!
//! **Every number is exact.** Lengths are typed in millimetres and read by
//! [`crate::kicad::mm_to_nm`], which refuses anything finer than a nanometre rather than rounding
//! it. The body is a whole number of 2.54 mm pin pitches, so every pin's connection point lands on
//! KiCad's 1.27 mm connection grid and a wire drawn to it cannot miss. A limit is refused without
//! its unit, and in any unit but its own.
//!
//! **The preview is read back, not drawn from the draft.** [`ComponentDraft::preview`] embeds the
//! symbol in a new sheet, places it through the same codec a sheet edit uses, reopens the bytes
//! and reports the pin anchors, the body and the connected groups the sheet reader finds. Two pins
//! the sheet would join are reported as a short before the library is touched.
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

/// The project library nickname every new component joins.
pub const LIBRARY: &str = "Ailuros";
/// The distance between neighbouring pins on a side of the body, and the unit the body is drawn
/// in: 2.54 mm.
pub const PIN_PITCH: i64 = 2_540_000;
/// The length of every drawn pin: 2.54 mm.
pub const PIN_LENGTH: i64 = 2_540_000;
/// The most pins one drawn symbol carries.
pub const MAX_DRAWN_PINS: usize = 256;
/// The most pads one sketched package carries.
pub const MAX_SKETCHED_PADS: usize = 256;
/// The longest component name, pin or pad number and pin name, in characters.
const NAME_CHARS: usize = 64;
/// Where the preview places the symbol on its new sheet: (50.8, 50.8) mm, on the grid.
pub const PREVIEW_AT: Point = [50_800_000, 50_800_000];

/// The side of the body a pin leaves from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PinSide {
    /// Left edge, pins counted from the top.
    Left,
    /// Right edge, pins counted from the top.
    Right,
    /// Top edge, pins counted from the left.
    Top,
    /// Bottom edge, pins counted from the left.
    Bottom,
}
impl PinSide {
    /// The four sides.
    pub const ALL: [PinSide; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];
    /// How a builder writes it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
    /// Read a side as a builder writes it, in any case.
    pub fn parse(text: &str) -> Result<Self> {
        let wanted = text.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|side| side.name() == wanted)
            .ok_or_else(|| {
                format!("pin side {text:?} is not one of left, right, top or bottom")
            })
    }
    /// KiCad's pin angle: the direction from the connection point into the body, in symbol
    /// coordinates where y grows upwards.
    pub fn orientation_mdeg(self) -> i32 {
        match self {
            Self::Left => 0,
            Self::Right => 180_000,
            Self::Top => 270_000,
            Self::Bottom => 90_000,
        }
    }
}

/// The pin roles a terminal can carry today, and the terminal role each one becomes. A KiCad pin
/// type outside these five has no terminal role in [`crate::library::import`] yet, so it is
/// refused by name instead of being imported as something else.
pub const PIN_TYPES: [(ElectricalType, Role); 5] = [
    (ElectricalType::Passive, Role::Passive),
    (ElectricalType::Input, Role::Input),
    (ElectricalType::Output, Role::Output),
    (ElectricalType::PowerIn, Role::Supply),
    (ElectricalType::PowerOut, Role::PowerSource),
];

/// Read a pin type as KiCad spells it, refusing one with no terminal role.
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

/// The importer role a KiCad pin type takes: [`PIN_TYPES`], `Passive` for any other.
pub(crate) fn role_of(electrical: ElectricalType) -> Role {
    PIN_TYPES
        .iter()
        .find(|(e, _)| *e == electrical)
        .map_or(Role::Passive, |(_, role)| role.clone())
}

/// One drawn pin.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrawnPin {
    /// Pin number: the pad it lands on.
    pub number: String,
    /// Pin name, `~` when unnamed.
    pub name: String,
    /// Electrical role.
    pub electrical: ElectricalType,
    /// The side it leaves from.
    pub side: PinSide,
    /// Its place on that side, from the top or from the left, starting at zero.
    pub slot: usize,
    /// The unit of a split symbol it is drawn in, from 1.
    pub unit: u8,
    /// The visible pin this one is stacked under, when it lands one more pad of that pin's
    /// function: hidden, passive, at the same unit, side and place.
    pub stacked_on: Option<String>,
    /// The configurable functions it may take instead: name and electrical role.
    pub alternates: Vec<(String, ElectricalType)>,
}
impl DrawnPin {
    /// The connection point in symbol nanometres (y up) for a body of `body` centred on the
    /// origin: one pin length outside the edge, one pitch per slot from the corner.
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

/// One sketched pad, in footprint nanometres with y down and the origin at the anchor.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SketchedPad {
    /// Pad number, which the pin landing on it carries.
    pub number: String,
    /// Plated through hole or surface land.
    pub kind: PadKind,
    /// Land shape.
    pub shape: PadShape,
    /// Centre.
    pub at: Point,
    /// Width and height of the land.
    pub size: Point,
    /// Drill diameter of a through hole.
    pub drill: Option<i64>,
    /// A contact left unconnected by design: no pin lands on it and no check asks for it.
    pub unused: bool,
}
impl SketchedPad {
    /// The layers KiCad writes for this kind: every copper and mask layer for a through hole, the
    /// front copper, mask and paste for a surface land.
    pub fn layers(&self) -> &'static [&'static str] {
        match self.kind {
            PadKind::Smd => &["F.Cu", "F.Mask", "F.Paste"],
            _ => &["*.Cu", "*.Mask"],
        }
    }
    /// The land's corners: `[min, max]`.
    pub fn extent(&self) -> [Point; 2] {
        let [hw, hh] = [self.size[0] / 2, self.size[1] / 2];
        [
            [self.at[0] - hw, self.at[1] - hh],
            [self.at[0] + hw, self.at[1] + hh],
        ]
    }
}

/// One lead of a leaded package, in footprint nanometres with y down and the origin at the
/// anchor, as measured on the part: a package contact a breadboard socket or a plated hole takes.
/// A lead is the part as bought, not a land on a board, so a leaded part with leads and no pads
/// is tested on a breadboard with no footprint at all ([`ComponentDraft::add_lead`]); PCB pads
/// stay optional until a board needs them.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lead {
    /// Lead number, which the symbol pin landing on it carries.
    pub number: String,
    /// Where the lead leaves the body.
    pub at: Point,
    /// The lead's measured diameter, or the width of a flat lead.
    pub diameter: i64,
}

/// The symbol property a leaded package's leads are saved under, `number:x,y,diameter` in mm per
/// lead: `1:0,0,0.6;2:10.16,0,0.6`.
pub const LEADS_PROPERTY: &str = "Ailuros Leads";
/// The most leads one package carries.
pub const MAX_LEADS: usize = 256;
/// What a leaded part's [`crate::Part`] names as its footprint: it has none.
pub const LEADS_ONLY: &str = "leads only, no footprint";

/// The leads as [`LEADS_PROPERTY`] saves them.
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

/// Read [`LEADS_PROPERTY`] back, refusing a malformed, repeated, non-positive or overlapping lead
/// by name with `whence`.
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

/// A lead read from typed text, each length in millimetres.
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

/// Whether `lead` can join `leads`: a number of its own, within the count, and not touching
/// another lead, which would join two contacts.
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

/// The measured outline of the package body, in footprint nanometres.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outline {
    /// Width and height as measured.
    pub size: Point,
    /// Where the body's centre sits relative to the footprint anchor.
    pub centre: Point,
}
impl Outline {
    /// The body's corners: `[min, max]`.
    pub fn extent(&self) -> [Point; 2] {
        let [hw, hh] = [self.size[0] / 2, self.size[1] / 2];
        [
            [self.centre[0] - hw, self.centre[1] - hh],
            [self.centre[0] + hw, self.centre[1] + hh],
        ]
    }
}

/// How far an aligned body may stand off the measured outline at any edge before the two
/// disagree: 0.25 mm, the courtyard excess IPC-7351 gives a nominal part.
pub const ALIGN_TOLERANCE: i64 = 250_000;
/// The largest assembly clearance a courtyard takes around the part: 5 mm.
pub const MAX_CLEARANCE: i64 = 5_000_000;
/// The grid a courtyard's corners are rounded outwards to: 0.01 mm.
pub const COURTYARD_GRID: i64 = 10_000;
/// The footprint property a 04 part's pose on the footprint is saved under, since KiCad's own
/// `model` pose belongs to a STEP file it reads.
pub const BODY_POSE_PROPERTY: &str = "Ailuros Body Pose";
/// The footprint property the height kept free to fit and remove the part is saved under.
pub const REMOVAL_PROPERTY: &str = "Ailuros Removal";

/// Where the linked package body sits on the footprint.
///
/// The body's own frame has x to the right, y away from the viewer in plan and z up from the
/// board, as 04 builds a part on its base plane. It is turned about z by whole quarter turns,
/// anticlockwise seen from above, then moved by `offset`: x and y in footprint coordinates (y
/// grows downwards, as for pads and the outline) and z up from the board surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BodyPose {
    /// The body origin's place relative to the footprint anchor, nm.
    pub offset: [i64; 3],
    /// Quarter turns about z, 0 to 3.
    pub quarter_turns: u8,
    /// The body's bounding box in its own frame, `[x, y, z]` each `[lo, hi]` nm, when Lince can
    /// measure the solid (a 04 part rebuilt by `lince-world`). `None` for a STEP file, whose
    /// extent Lince does not read: its pose is then exactly what the builder entered.
    pub extent: Option<[[i64; 2]; 3]>,
}
impl BodyPose {
    /// The aligned body's footprint on the board, `[min, max]` in footprint nm, when its extent
    /// is known.
    pub fn footprint(&self) -> Option<[Point; 2]> {
        let [x, y, _] = self.extent?;
        let mut lo = [i64::MAX; 2];
        let mut hi = [i64::MIN; 2];
        for corner in [[x[0], y[0]], [x[0], y[1]], [x[1], y[0]], [x[1], y[1]]] {
            let [tx, ty] = turn(corner, self.quarter_turns);
            // The body frame's y points away in plan; the footprint's y grows downwards.
            let p = [tx + self.offset[0], self.offset[1] - ty];
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
        Some([lo, hi])
    }
    /// The body's lowest and highest points above the board, nm, when its extent is known.
    pub fn heights(&self) -> Option<[i64; 2]> {
        let [_, _, z] = self.extent?;
        Some([z[0] + self.offset[2], z[1] + self.offset[2]])
    }
    /// The turn in degrees.
    pub fn degrees(&self) -> u16 {
        u16::from(self.quarter_turns) * 90
    }
}

/// `p` turned by `quarter_turns` anticlockwise about the origin, y pointing away in plan.
fn turn([x, y]: Point, quarter_turns: u8) -> Point {
    match quarter_turns % 4 {
        0 => [x, y],
        1 => [-y, x],
        2 => [-x, -y],
        _ => [y, -x],
    }
}

/// The space kept free around the part to place it and take it out again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reserve {
    /// How far the courtyard stands outside the lands, the measured outline and the aligned
    /// body, nm.
    pub clearance: i64,
    /// The height above the board kept free over the courtyard to fit and remove the part, nm:
    /// the part lifted clear, a mating plug pulled, a tool or a finger reaching it.
    pub removal: i64,
}

/// What a package limit bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LimitKind {
    /// Dissipated power, in watts.
    Power,
    /// Voltage across the package, in volts.
    Voltage,
    /// Current through a contact, in amperes.
    Current,
    /// Highest operating temperature, in degrees Celsius.
    Temperature,
}
impl LimitKind {
    /// The four limits.
    pub const ALL: [LimitKind; 4] = [Self::Power, Self::Voltage, Self::Current, Self::Temperature];
    /// How a builder reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Power => "power",
            Self::Voltage => "voltage",
            Self::Current => "current",
            Self::Temperature => "maximum temperature",
        }
    }
    /// The symbol property it is saved under.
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

/// One package limit: its value in the coherent SI unit and the text it is saved as.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    /// What it bounds.
    pub kind: LimitKind,
    /// Watts, volts, amperes or degrees Celsius.
    pub value: f64,
    /// The value with its unit, as saved: `250 mW`, `85 °C`.
    pub text: String,
}

/// Read a limit with its unit. A bare number, another unit, a non-positive electrical limit or a
/// temperature below absolute zero is refused.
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

/// One link of the terminal map: a pin and the pad it lands on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// Pin number, which is the pad number.
    pub pin: String,
    /// Pin name.
    pub name: String,
    /// The pad.
    pub pad: String,
}

/// The terminal map as drawn: every link, and every pin and pad left without a partner.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalMap {
    /// Pins that land on a pad.
    pub links: Vec<Link>,
    /// Pin numbers that name no pad.
    pub open_pins: Vec<String>,
    /// Pad numbers no pin names.
    pub open_pads: Vec<String>,
    /// Pad numbers left unconnected by design.
    pub unused_pads: Vec<String>,
}

/// Where a project keeps its library, project-relative inside the KiCad project directory, and
/// which tables still have to register the nickname.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryFiles {
    /// The symbol library, `Ailuros.kicad_sym` unless the table resolves the nickname elsewhere.
    pub symbols: String,
    /// The footprint folder, `Ailuros.pretty` unless the table resolves the nickname elsewhere.
    pub footprints: String,
    /// Whether `sym-lib-table` is missing or lacks the nickname.
    pub register_symbols: bool,
    /// Whether `fp-lib-table` is missing or lacks the nickname.
    pub register_footprints: bool,
}
impl LibraryFiles {
    /// Resolve the nickname through the project's own tables, when it has them.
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
    /// The footprint file a component of this name is saved as.
    pub fn footprint_file(&self, name: &str) -> String {
        format!("{}/{name}.kicad_mod", self.footprints)
    }
}

mod primitive;
pub use primitive::Primitive;

/// The new component, as drawn so far.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentDraft {
    /// Symbol and footprint name.
    pub name: String,
    /// Reference prefix, for example `J`.
    pub reference: String,
    /// Optional initial sheet Value for a parameter bound to the symbol.
    pub nominal: Option<String>,
    pub primitive: Option<Primitive>,
    /// Body width and height, whole pin pitches.
    pub body: Point,
    /// Drawn pins, in the order they were added.
    pub pins: Vec<DrawnPin>,
    /// Sketched pads, in the order they were added: the optional land pattern a board takes.
    pub pads: Vec<SketchedPad>,
    /// The leads of a leaded package as measured, in the order they were added: the contacts a
    /// breadboard takes with no footprint ([`ComponentDraft::add_lead`]).
    pub leads: Vec<Lead>,
    /// The measured package outline.
    pub outline: Option<Outline>,
    /// Package limits, at most one of each kind.
    pub limits: Vec<Limit>,
    /// A solid of the project linked as the package's 3D body: a `mechanical/` STEP member or a
    /// 04 part's feature history ([`SolidKind`]).
    pub solid: Option<String>,
    /// The behavior model this variant selects, with the variant's own terminal map onto its
    /// ports.
    pub model: Option<ModelLink>,
    /// Where the linked solid sits on the footprint, once aligned ([`ComponentDraft::align_body`]).
    pub pose: Option<BodyPose>,
    /// The space kept free for assembly and removal ([`ComponentDraft::reserve_space`]).
    pub reserve: Option<Reserve>,
}

/// The symbol property a component's behavior model is saved under: `file#revision`.
pub const MODEL_PROPERTY: &str = "Ailuros Model";
/// The symbol property the variant's own terminal map is saved under: `1=VIN,2=SENSE,3=RET`.
pub const MODEL_PINS_PROPERTY: &str = "Ailuros Model Pins";
/// The symbol property pinning the linked model file's exact bytes: their lowercase hexadecimal
/// SHA-256, the digest the package manifest records for the same member. A file edited while it
/// keeps its revision no longer matches it.
pub const MODEL_DIGEST_PROPERTY: &str = "Ailuros Model Digest";
/// The symbol property naming the package contacts left unconnected by design: `4,6`.
pub const UNUSED_PROPERTY: &str = "Ailuros Unused Pads";
/// The most units a drawn symbol is split into.
pub const MAX_UNITS: u8 = 16;
/// The most other functions one configurable pin lists.
pub const MAX_ALTERNATES: usize = 16;

/// One terminal of a component: a logical function, the symbol pins that carry it, the package
/// contacts it lands on and the model port it drives. [`ComponentDraft::manifest`] hands these to
/// the library reader as they are, and [`local_part`] reads the same back from KiCad's files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftTerminal {
    /// The function: the visible pin's name, or `unused` for a contact left open by design.
    pub function: String,
    /// The visible pin's type.
    pub electrical: ElectricalType,
    /// The unit of a split symbol it is drawn in; `None` while the symbol has one unit.
    pub unit: Option<u8>,
    /// The visible pin first, then the pins stacked under it. Empty for an unused contact.
    pub pins: Vec<String>,
    /// The sketched package contacts it lands on.
    pub pads: Vec<String>,
    /// The visible pin's configurable functions.
    pub alternates: Vec<(String, ElectricalType)>,
    /// The behavior model's port it drives, when a model is linked.
    pub port: Option<String>,
    /// A package contact left unconnected by design.
    pub unused: bool,
}
impl DraftTerminal {
    /// The terminal as the editor lists it:
    /// `GND power_in, unit 2: pins 3+5 (5 stacked) → pads 3+5 · model port RET`.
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

/// The behavior model a variant selects. The terminal map is the variant's, written on the
/// component, not read from the model: it is what the model's declared port order is checked
/// against.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelLink {
    /// The project member holding the `ailuros.behavior/1` model, `experiments/<id>.json`.
    pub file: String,
    /// The exact model revision selected. A newer revision does not replace it.
    pub revision: String,
    /// The lowercase hexadecimal SHA-256 of the model file's bytes when it was linked, the digest
    /// the package manifest records for that member: it pins the file, so an edit that keeps the
    /// revision is caught. Empty only on a link read from a component written before the pin.
    pub digest: String,
    /// Symbol pin number and model port, in pin-number order.
    pub ports: Vec<(String, String)>,
}
impl ModelLink {
    /// The terminal map as it is written: `1=VIN,2=SENSE,3=RET`.
    pub fn map_text(&self) -> String {
        self.ports
            .iter()
            .map(|(pin, port)| format!("{pin}={port}"))
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// Pin numbers in the order a package counts them: numerically where they are numbers, then by
/// text (`1, 2, 10, A1`).
fn pin_order(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        (Ok(_), Err(_)) => std::cmp::Ordering::Less,
        (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

/// A terminal as the library reader takes it: each pin lands on the pad of its number, and an
/// unused contact names its pad alone.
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

/// The symbol property a linked solid is saved under, so the library keeps the link after reopen
/// whatever the solid is.
pub const SOLID_PROPERTY: &str = "Ailuros Solid";

/// What a linked solid is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolidKind {
    /// A STEP file, `mechanical/*.step` or `*.stp`: KiCad reads it as the footprint's 3D model.
    Step,
    /// A 04 part, `mechanical/<name>.json`: its feature history (`ailuros.features/1`). KiCad
    /// cannot read it, so the footprint names no 3D model for it: the measured outline stays the
    /// body KiCad shows until 04 exports accepted solids as STEP.
    Part,
}

/// What `path` would be as a linked solid: a STEP file or a 04 part directly under
/// `mechanical/`, a name with no empty, `.` or `..` segment and no quote or backslash. `None` for
/// anything else. Whether a `.json` member really is a feature history is the caller's to read.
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

/// Where `needle` first stands in `text`, as a one-based line and column.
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
    /// A new component with a 5.08 × 5.08 mm body, no pins, no pads, no outline and no limits.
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

    /// How many pins a side of a body this size holds.
    pub fn capacity(body: Point, side: PinSide) -> usize {
        let edge = match side {
            PinSide::Left | PinSide::Right => body[1],
            PinSide::Top | PinSide::Bottom => body[0],
        };
        usize::try_from(edge / PIN_PITCH - 1).unwrap_or(0)
    }

    /// Draw the body `width` × `height` mm. Both are whole pin pitches of 2.54 mm, so every
    /// pin lands on KiCad's connection grid, and the body still holds every pin already drawn.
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

    /// Add a pin on `side`, in the first free place along it.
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

    /// The first place along `side` of `unit` no visible pin takes.
    fn free_slot(&self, unit: u8, side: PinSide) -> usize {
        let taken: BTreeSet<usize> = self
            .pins
            .iter()
            .filter(|p| p.side == side && p.unit == unit && p.stacked_on.is_none())
            .map(|p| p.slot)
            .collect();
        (0..).find(|s| !taken.contains(s)).unwrap_or(0)
    }

    /// Remove a pin by number, with the pins stacked under it.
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

    /// The visible pin a pin number belongs to: itself, or the pin it is stacked under.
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

    /// Draw pin `pin` in unit `unit` of a split symbol, in the first free place on its side
    /// there; the pins stacked under it move with it. Units are numbered from 1.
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

    /// Give pin `pin` one more function it may be configured to: `name`, of KiCad pin type
    /// `kind` (any type KiCad knows, since a configured function is chosen on the sheet).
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

    /// Land pad `pad` on the function of pin `pin`: a hidden passive pin numbered `pad` is
    /// stacked under `pin` at its connection point, which is how KiCad joins a repeated ground or
    /// an exposed thermal pad to one function.
    pub fn join(&mut self, pad: &str, pin: &str) -> Result<String> {
        let pad = pad.trim();
        // A leaded part lands a further lead the same way a land pattern lands a further pad.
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

    /// Mark pad `pad` as left unconnected by design, or clear the mark: no pin lands on it and no
    /// check asks for its connection.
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

    /// Sketch a pad. `kind` is `thru_hole` or `smd`; `shape` is `rect`, `circle`, `oval` or
    /// `roundrect`; lengths are millimetres. A through hole needs a drill smaller than its land,
    /// a surface land takes none, a circle has one diameter, and no two lands may touch.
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

    /// Use the chosen ratio both when checking for contact and in the saved footprint.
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
            // Each supported land is an axis-aligned rectangle expanded by a
            // disc. Compare the inset rectangles in doubled nanometres to keep
            // odd dimensions exact even where just the cut corners overlap.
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

    /// Remove a pad by number.
    pub fn remove_pad(&mut self, number: &str) -> Result<()> {
        let before = self.pads.len();
        self.pads.retain(|p| p.number != number.trim());
        if self.pads.len() == before {
            return Err(format!("no pad {} is sketched", number.trim()));
        }
        Ok(())
    }

    /// Measure a lead of a leaded package: number `number` leaving the body at (`x`, `y`) mm from
    /// the anchor, `diameter` mm thick. The pin of the same number lands on it, as on a pad. A
    /// leaded part with leads and no pads needs no footprint: the breadboard takes its leads.
    pub fn add_lead(&mut self, number: &str, x: &str, y: &str, diameter: &str) -> Result<()> {
        let lead = new_lead(number, x, y, diameter)?;
        check_lead(&self.leads, &lead)?;
        self.leads.push(lead);
        Ok(())
    }

    /// Sketch a board land pattern only on request. The measured leads
    /// set the centres and contact numbers. The builder supplies the pad
    /// dimensions and the drill, and still has to specify the body outline.
    pub fn pads_at_leads(
        &mut self,
        shape: &str,
        width: &str,
        height: &str,
        drill: &str,
    ) -> Result<()> {
        self.pads_at_leads_with_ratio(shape, width, height, drill, "0.25")
    }

    /// Apply the same corner treatment to all the measured leads.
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

    /// Remove a lead by number.
    pub fn remove_lead(&mut self, number: &str) -> Result<()> {
        let before = self.leads.len();
        self.leads.retain(|l| l.number != number.trim());
        if self.leads.len() == before {
            return Err(format!("no lead {} is measured", number.trim()));
        }
        Ok(())
    }

    /// Record the body as measured: `width` × `height` mm with its centre at (`x`, `y`) mm from
    /// the footprint anchor.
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

    /// Enter one package limit, replacing an earlier one of the same kind.
    pub fn set_limit(&mut self, kind: LimitKind, text: &str) -> Result<()> {
        let limit = parse_limit(kind, text)?;
        self.limits.retain(|l| l.kind != kind);
        self.limits.push(limit);
        self.limits.sort_by_key(|l| l.kind);
        Ok(())
    }

    /// Link a solid the project carries as the package's 3D body: a STEP file, or a 04 part
    /// (`mechanical/<name>.json`). Returns what it is.
    pub fn link_solid(&mut self, path: &str) -> Result<SolidKind> {
        let path = path.trim();
        let kind = solid_kind(path).ok_or_else(|| {
            format!(
                "{path:?} is neither a STEP solid under mechanical/ nor a 04 part \
                 mechanical/<name>.json in this project"
            )
        })?;
        // A pose belongs to the body it was entered for: another solid starts unaligned.
        if self.solid.as_deref() != Some(path) {
            self.pose = None;
        }
        self.solid = Some(path.to_string());
        Ok(kind)
    }

    /// Align the linked solid on the footprint: turned by `turn` degrees (0, 90, 180 or 270,
    /// anticlockwise seen from above) and moved to (`x`, `y`) mm from the anchor, `z` mm above the
    /// board. `extent` is the body's bounding box in its own frame, nm, when the caller could
    /// measure the solid; `None` for a STEP file. Refused with no solid linked, and for a body
    /// that would sit outside the drawable frame.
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

    /// Reserve the space to place and remove the part: a courtyard `clearance` mm outside the
    /// lands, the measured outline and the aligned body, and `removal` mm above the board kept
    /// free over it. The courtyard is written on `F.CrtYd`, the removal height as
    /// [`REMOVAL_PROPERTY`].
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

    /// The courtyard KiCad keeps other parts out of: every land, the measured outline and the
    /// aligned body, grown by the reserved clearance and rounded outwards to
    /// [`COURTYARD_GRID`]. `None` until space is reserved or while nothing is drawn.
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

    /// The land pattern's dimensions in one line: the lands in number order, the step from each
    /// to the next, the span, and the body and courtyard where they are known.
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

    /// What the aligned body and the reserved space say against each other and against the
    /// measured outline, as findings.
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

    /// What keeps the terminal map from being KiCad's own: a unit with no pin between drawn ones,
    /// and a contact marked unused that a pin lands on.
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

    /// The variant's terminal map `pin=port,…` read against the drawn terminals, in pin-number
    /// order. Every terminal is named once by its visible pin, onto a port no other terminal
    /// takes; a pin stacked under another shares that pin's port and is not named. A pin that is
    /// not drawn, an empty side or a malformed pair is refused by name.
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

    /// Select a behavior model for this variant, or none.
    pub fn link_model(&mut self, link: Option<ModelLink>) {
        if link.is_some() {
            self.primitive = None;
        }
        self.model = link;
    }

    /// Map `pin` onto `pad`: the pin takes the pad's number, which is how KiCad joins them. One
    /// pin per pad.
    pub fn map(&mut self, pin: &str, pad: &str) -> Result<String> {
        let (pin, pad) = (pin.trim(), pad.trim());
        match self.pads.iter().find(|p| p.number == pad) {
            // A leaded part's pin lands on a measured lead the same way.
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
        // The pins stacked under this one follow it to its new number.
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

    /// The terminal map as drawn.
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

    /// Every terminal, in the order its visible pin was drawn, then every contact left unused:
    /// the explicit map of functions, symbol pins, package contacts and model ports.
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

    /// The terminal a pin or pad number belongs to.
    pub fn terminal(&self, number: &str) -> Option<DraftTerminal> {
        let number = number.trim();
        self.terminals()
            .into_iter()
            .find(|t| t.pins.iter().chain(&t.pads).any(|n| n == number))
    }

    /// The symbol as the library will hold it.
    pub fn symbol_draft(&self) -> SymbolDraft {
        let [hw, hh] = [self.body[0] / 2, self.body[1] / 2];
        // A leaded part with no land pattern names no footprint; its leads are its contacts.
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

    /// The footprint as `Ailuros.pretty/<name>.kicad_mod` will hold it, in the layout of the
    /// Record's `J1_Test`: the measured outline on the fabrication layer and its measurement in
    /// the description, then one pad per line pair.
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
        // Hidden properties: a 04 body's pose, which KiCad's `model` cannot carry, and the height
        // kept free above the courtyard.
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
        // Only a STEP solid becomes KiCad's 3D model; a 04 part is named on the symbol alone.
        if let Some(solid) = &self.solid
            && solid_kind(solid) == Some(SolidKind::Step)
        {
            // KiCad's model frame has y up, the footprint's y down.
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
        // Close the footprint on the last line, as the Record writes it.
        let trimmed = out.trim_end_matches('\n').to_string();
        format!("{trimmed})\n")
    }

    /// The symbol alone in a library of its own: what [`crate::library`] reads to check the part.
    fn symbol_text(&self) -> Result<String> {
        let mut library = SymbolLibrary::blank(&format!("{LIBRARY}.kicad_sym"))?;
        let mut ids = Identities::seeded(&self.name);
        library.add_symbol(&self.symbol_draft(), &mut ids)?;
        String::from_utf8(library.bytes().to_vec()).map_err(|e| e.to_string())
    }

    /// The explicit terminal map the library reader checks: one terminal per function, its
    /// visible pin and the pins stacked under it each joined to the pad of its number, with the
    /// role its visible pin's type carries, its unit and its model port; then one unused terminal
    /// per contact left open by design.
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

    /// Everything that keeps this draft out of the library, each finding with its object and,
    /// for a pin or pad without a partner, its line in the authored text. Empty when the part can
    /// be accepted.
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
        // The outline is what a land pattern is checked against; leads alone need no footprint.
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
            // A leaded part with no footprint: read it back exactly as the bench will.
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

    /// A linked behavior model whose terminal map no longer fits the drawn pins.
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

    /// What keeps a leaded package's leads from being its contacts, as findings: a pin with no
    /// lead, a lead with no pin, and, once a land pattern is sketched as well, a lead with no pad
    /// under it.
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

    /// The one change set that accepts this component into the project library at `files`.
    /// Refused while any finding stands.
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
        // A leaded part with no land pattern is accepted with no footprint at all.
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

    /// Place the symbol on a new sheet of `project` and read it back.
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
        // Every unit of a split symbol under the one reference, side by side, a body and four
        // pin lengths apart, so each stays on the connection grid.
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
            // One body rectangle is drawn in every unit; each placement shows its own.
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
        // Pins joined with no wire are a short, unless they are one terminal's stacked pins.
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

/// One pin of the previewed placement, as the sheet reader found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewPin {
    /// Pin number.
    pub number: String,
    /// Pin name.
    pub name: String,
    /// Electrical role.
    pub electrical: ElectricalType,
    /// Where a wire must touch it, in sheet nanometres (y down).
    pub anchor: Point,
    /// The pad it lands on, when one is sketched.
    pub pad: Option<String>,
    /// The unit placement it belongs to.
    pub unit: u32,
}

/// The symbol placed on a new sheet and read back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetPreview {
    /// `Ailuros:<name>`.
    pub lib_id: String,
    /// The reference it was placed as.
    pub reference: String,
    /// Its anchor on the sheet.
    pub at: Point,
    /// Every pin the sheet reader resolves, unit by unit, in file order.
    pub pins: Vec<PreviewPin>,
    /// The body rectangles, one per unit placed, in sheet nanometres.
    pub body: Vec<[Point; 2]>,
    /// Pin numbers the sheet would join with no wire: a short in the drawing.
    pub shorted: Vec<Vec<String>>,
    /// The new sheet's bytes.
    pub sheet: Vec<u8>,
}

/// Every symbol and footprint a project's KiCad files hold, for the library listing: the file and
/// a line naming the symbol with its pin count or the footprint with its pad count. A file that
/// does not parse is listed with its refusal.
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

/// The project library `nickname` names in the project's own `kind` table, as a path inside the
/// project. A nickname the table does not hold is refused: a supplier or global library is never
/// consulted, so a part reads the same with none installed.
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

/// Resolve a symbol via the project's library table, with its exact file and
/// definition. The definition alone identifies a revision even if another
/// symbol is added to the same library file.
pub fn local_symbol(files:&BTreeMap<String,Vec<u8>>,id:&str)->Result<(String,crate::kicad::symbol::Symbol,String)>{
    let (nickname,name)=split_id(id)?;
    let path=own_library(files,TableKind::Symbol,nickname)?;
    let bytes=utf8(files,&path)?.as_bytes();
    let library=SymbolLibrary::parse(&path,bytes)?;
    let symbol=library.symbol(name).ok_or_else(||format!("Missing symbol {id}"))?.clone();
    let definition=crate::kicad::symbol::definition_text(&path,bytes,name)?;
    Ok((path,symbol,definition))
}

/// The project's own footprint `Nickname:Name`: the file it lives in and its contents, read
/// from the project's files alone.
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

/// `Nickname:Name` split in two, refused when it names no library.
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

/// One part of the project's own library as a board uses it: the symbol `lib_id` and the
/// footprint `footprint` (both `Nickname:Name`), read from the project's files alone, each pin
/// joined to the pad of its number as KiCad joins them, and imported by the bounded reader.
///
/// Every contact must be accounted for first. A pad no pin lands on, or a pin with no pad, is
/// refused with the object and its line in its own file, so the part never reaches a board with
/// an open contact.
///
/// An empty `footprint` is a leaded part with no land pattern: its contacts are the leads its
/// symbol states ([`lead_part`]), which a breadboard takes and no board does.
pub fn local_part(
    files: &BTreeMap<String, Vec<u8>>,
    lib_id: &str,
    footprint: &str,
) -> Result<crate::Part> {
    local_part_with_sources(files, lib_id, footprint).map(|(part, _, _)| part)
}

/// The same projection with the exact project-local symbol and footprint files
/// selected by the two library tables. A leaded part can have no footprint.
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

/// A leaded part with no footprint, `lib_id`, from its library symbol alone (`file`): each
/// terminal of [`symbol_terminals`] on the leads [`LEADS_PROPERTY`] measures, every pin on the
/// lead of its number, its first lead the terminal's contact and the leads of the pins stacked
/// under it its further contacts. A lead is a contact through the surface it goes into, as wide as
/// it is thick; it has no land of its own. A symbol that states no leads, a pin with no lead, a
/// lead with no pin and a contact left unused are refused by name.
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

/// The footprint a library symbol `lib_id` names, as the sheet and the bench read it: its
/// `Footprint` property; empty for a leaded part that states its leads and no footprint; else the
/// footprint of its own name, the convention **New component** writes.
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

/// The terminals a library symbol states, read the way KiCad joins its pins: pins of one unit at
/// one connection point are one terminal, named by its visible pin, the hidden ones stacked under
/// it; each pin lands on the pad of its number; [`UNUSED_PROPERTY`] names the contacts left open
/// by design and [`MODEL_PINS_PROPERTY`] each function's model port.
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
    // Group by unit and connection point, in the order the first pin of each appears.
    let mut groups: Vec<((u32, Point), Vec<&crate::kicad::symbol::SymbolPin>)> = Vec::new();
    let mut seen = BTreeSet::new();
    for pin in &symbol.pins {
        // A pin repeated in another body style is the same pin.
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
        // The visible pin names the function; a group with none takes its first pin.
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

/// The terminal of the project's own symbol `lib_id` (`Nickname:Name`) that pin or pad `number`
/// belongs to, read from the project's files alone: what every view shows when one pin or one pad
/// of a placed part is selected. `None` when no terminal of the symbol names that number.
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

/// Every symbol of the project's own library, checked as [`local_part`] checks it, with the
/// footprint [`footprint_of`] reads (none for a leaded part that states only its leads). Listed
/// by symbol name, each with its part or its refusal. Empty
/// when the project has no symbol table.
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

/// One terminal as the editor shows it: `pin 1 → pad 1: rect 1.8 × 1.8 mm, drill 1 mm`.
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
