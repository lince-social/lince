pub mod catalogue;
pub mod equivalent;
pub mod fabrication;
pub mod fabrication_review;
pub mod functional;
mod geometry;
pub mod kicad;
pub mod library;
pub mod powered;
pub mod prototype;
pub mod routing;
pub mod rules;
pub mod wiring;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

pub type Id = u64;
pub type Point = [i64; 2];
pub type Result<T> = std::result::Result<T, String>;
pub const MAX_COORD: i64 = 1_000_000_000;
pub const VALUE: &str = "Value";
pub const MAX_PROPERTIES: usize = 64;
pub const MAX_PROPERTY_BYTES: usize = 256;
pub const MAX_OUTLINE: usize = 64;
pub const SCHEMA: u16 = 2;
pub(crate) fn valid_point(p: Point) -> bool {
    p.iter().all(|x| (-MAX_COORD..=MAX_COORD).contains(x))
}

pub fn exact_nm(text: &str) -> Result<i64> {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, frac) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || !whole.bytes().all(|c| c.is_ascii_digit())
        || !frac.bytes().all(|c| c.is_ascii_digit())
    {
        return Err(format!("{text:?} is not an exact decimal in millimetres"));
    }
    if frac.len() > 6 {
        return Err(format!(
            "{text:?} would need rounding to reach nanometre precision; the original bytes stay intact"
        ));
    }
    let value = whole
        .parse::<i64>()
        .ok()
        .and_then(|x| x.checked_mul(1_000_000))
        .and_then(|x| {
            x.checked_add(frac.parse::<i64>().unwrap_or(0) * 10i64.pow(6 - frac.len() as u32))
        })
        .ok_or_else(|| format!("{text:?} overflows the nanometre coordinate domain"))?;
    if value > MAX_COORD {
        return Err(format!(
            "{text:?} lies outside the ±{MAX_COORD} nm board frame"
        ));
    }
    Ok(if text.starts_with('-') { -value } else { value })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Passive,
    Input,
    Output,
    PowerSource,
    Supply,
    ReferenceSource,
    Reference,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Side {
    Top,
    Bottom,
    Both,
}
impl Side {
    pub fn flipped(&self) -> Side {
        match self {
            Side::Top => Side::Bottom,
            Side::Bottom => Side::Top,
            Side::Both => Side::Both,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Land {
    Circle { diameter: i64 },
    Rect { size: Point },
    Oval { size: Point },
    RoundRect { size: Point, radius: i64 },
    Polygon { outline: Vec<Point> },
}
impl Default for Land {
    fn default() -> Self {
        Land::Circle { diameter: 0 }
    }
}
impl Land {
    pub fn is_unset(&self) -> bool {
        *self == Land::default()
    }
    pub fn extent(&self) -> Point {
        match self {
            Land::Circle { diameter } => [*diameter, *diameter],
            Land::Rect { size } | Land::Oval { size } | Land::RoundRect { size, .. } => *size,
            Land::Polygon { outline } => {
                let span = |k: usize| {
                    let low = outline.iter().map(|p| p[k]).min().unwrap_or(0);
                    let high = outline.iter().map(|p| p[k]).max().unwrap_or(0);
                    high.saturating_sub(low)
                };
                [span(0), span(1)]
            }
        }
    }
    pub fn min_extent(&self) -> i64 {
        let [w, h] = self.extent();
        w.min(h)
    }
    pub fn outline(&self) -> Vec<Point> {
        let arc = |out: &mut Vec<Point>, cx: f64, cy: f64, r: f64, from: f64, span: f64, steps| {
            for i in 0..=steps {
                let a = from + span * i as f64 / steps as f64;
                out.push([
                    (cx + r * a.cos()).round() as i64,
                    (cy + r * a.sin()).round() as i64,
                ]);
            }
        };
        let mut out = Vec::new();
        match self {
            Land::Circle { diameter } => arc(&mut out, 0., 0., *diameter as f64 / 2., 0., 2. * PI, 16),
            Land::Rect { size } => {
                let [w, h] = [size[0] / 2, size[1] / 2];
                out = vec![[-w, -h], [w, -h], [w, h], [-w, h]];
            }
            Land::Oval { size } => {
                let [w, h] = *size;
                let r = w.min(h) as f64 / 2.;
                let d = (w.max(h) - w.min(h)) as f64 / 2.;
                if w >= h {
                    arc(&mut out, d, 0., r, -PI / 2., PI, 8);
                    arc(&mut out, -d, 0., r, PI / 2., PI, 8);
                } else {
                    arc(&mut out, 0., d, r, 0., PI, 8);
                    arc(&mut out, 0., -d, r, PI, PI, 8);
                }
            }
            Land::RoundRect { size, radius } => {
                let (w, h) = (size[0] as f64 / 2., size[1] as f64 / 2.);
                let r = (*radius as f64).clamp(0., w.min(h));
                for (cx, cy, from) in [
                    (w - r, -(h - r), -PI / 2.),
                    (w - r, h - r, 0.),
                    (-(w - r), h - r, PI / 2.),
                    (-(w - r), -(h - r), PI),
                ] {
                    arc(&mut out, cx, cy, r, from, PI / 2., 4);
                }
            }
            Land::Polygon { outline } => out = outline.clone(),
        }
        out.dedup();
        if out.len() > 1 && out.first() == out.last() {
            out.pop();
        }
        out
    }
    pub fn valid(&self) -> bool {
        let positive = |s: &Point| s.iter().all(|v| (1..=MAX_COORD).contains(v));
        match self {
            Land::Circle { diameter } => (1..=MAX_COORD).contains(diameter),
            Land::Rect { size } | Land::Oval { size } => positive(size),
            Land::RoundRect { size, radius } => {
                positive(size) && (0..=size[0].min(size[1]) / 2).contains(radius)
            }
            Land::Polygon { outline } => {
                (3..=MAX_OUTLINE).contains(&outline.len())
                    && outline.iter().copied().all(valid_point)
                    && self.extent().iter().all(|v| *v > 0)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Hole {
    #[default]
    None,
    Round {
        diameter: i64,
    },
    Slot {
        size: Point,
        offset: Point,
    },
}
impl Hole {
    pub fn drill(&self) -> i64 {
        match self {
            Hole::None => 0,
            Hole::Round { diameter } => *diameter,
            Hole::Slot { size, .. } => size[0].min(size[1]),
        }
    }
    pub fn routed(&self) -> bool {
        matches!(self, Hole::Slot { size, .. } if size[0] != size[1])
    }
    pub fn through(&self) -> bool {
        self.drill() > 0
    }
    pub fn valid(&self) -> bool {
        match self {
            Hole::None => true,
            Hole::Round { diameter } => (1..=MAX_COORD).contains(diameter),
            Hole::Slot { size, offset } => {
                size.iter().all(|v| (1..=MAX_COORD).contains(v)) && valid_point(*offset)
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerSet {
    pub copper: Vec<String>,
    pub mask: Vec<String>,
    pub paste: Vec<String>,
}
impl LayerSet {
    pub fn for_side(side: &Side) -> Self {
        let face = |p: &str| vec![format!("{p}.Cu")];
        match side {
            Side::Both => Self {
                copper: vec!["*.Cu".into()],
                mask: vec!["*.Mask".into()],
                paste: Vec::new(),
            },
            Side::Top => Self {
                copper: face("F"),
                mask: vec!["F.Mask".into()],
                paste: vec!["F.Paste".into()],
            },
            Side::Bottom => Self {
                copper: face("B"),
                mask: vec!["B.Mask".into()],
                paste: vec!["B.Paste".into()],
            },
        }
    }
    pub fn side(&self) -> Side {
        match self.copper.as_slice() {
            [one] if one == "F.Cu" => Side::Top,
            [one] if one == "B.Cu" => Side::Bottom,
            _ => Side::Both,
        }
    }
    pub fn flipped(&self) -> Self {
        let swap = |names: &Vec<String>| {
            names
                .iter()
                .map(|n| match n.split_once('.') {
                    Some(("F", rest)) => format!("B.{rest}"),
                    Some(("B", rest)) => format!("F.{rest}"),
                    _ => n.clone(),
                })
                .collect()
        };
        Self {
            copper: swap(&self.copper),
            mask: swap(&self.mask),
            paste: swap(&self.paste),
        }
    }
    pub fn is_unset(&self) -> bool {
        self.copper.is_empty()
    }
    pub fn valid(&self) -> bool {
        let names = |v: &Vec<String>| {
            v.len() <= 64
                && v.iter().all(|n| {
                    !n.trim().is_empty()
                        && n.len() <= 32
                        && n.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"*._-".contains(&c))
                })
        };
        !self.copper.is_empty()
            && names(&self.copper)
            && names(&self.mask)
            && names(&self.paste)
            && self.copper.iter().all(|n| n.ends_with(".Cu"))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    pub pad: String,
    pub offset: Point,
    pub land: Land,
    pub hole: Hole,
    pub layers: LayerSet,
    pub rotation_mdeg: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct ContactRef<'a> {
    pub pad: &'a str,
    pub offset: Point,
    pub land: &'a Land,
    pub hole: &'a Hole,
    pub layers: &'a LayerSet,
    pub rotation_mdeg: i32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Terminal {
    pub label: String,
    pub symbol_at: Point,
    pub pin: String,
    pub pad: String,
    pub pins: Vec<String>,
    pub extra: Vec<Contact>,
    pub model_pin: Option<String>,
    pub role: Role,
    pub required: bool,
    pub offset: Point,
    pub diameter: i64,
    pub drill: i64,
    pub side: Side,
    pub land: Land,
    pub hole: Hole,
    pub layers: LayerSet,
    pub rotation_mdeg: i32,
    pub unused: bool,
    pub unit: Option<u8>,
}
impl Default for Terminal {
    fn default() -> Self {
        Self {
            label: String::new(),
            symbol_at: [0, 0],
            pin: String::new(),
            pad: String::new(),
            pins: Vec::new(),
            extra: Vec::new(),
            model_pin: None,
            role: Role::Passive,
            required: false,
            offset: [0, 0],
            diameter: 0,
            drill: 0,
            side: Side::Top,
            land: Land::default(),
            hole: Hole::None,
            layers: LayerSet::default(),
            rotation_mdeg: 0,
            unused: false,
            unit: None,
        }
    }
}
#[derive(Deserialize)]
struct TerminalRecord {
    label: String,
    symbol_at: Point,
    pin: String,
    pad: String,
    #[serde(default)]
    pins: Vec<String>,
    #[serde(default)]
    extra: Vec<Contact>,
    #[serde(default)]
    model_pin: Option<String>,
    role: Role,
    required: bool,
    offset: Point,
    diameter: i64,
    drill: i64,
    side: Side,
    #[serde(default)]
    land: Option<Land>,
    #[serde(default)]
    hole: Option<Hole>,
    #[serde(default)]
    layers: Option<LayerSet>,
    #[serde(default)]
    rotation_mdeg: i32,
    #[serde(default)]
    unused: bool,
    #[serde(default)]
    unit: Option<u8>,
}
impl<'de> Deserialize<'de> for Terminal {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let r = TerminalRecord::deserialize(d)?;
        let mut t = Terminal {
            label: r.label,
            symbol_at: r.symbol_at,
            pin: r.pin,
            pad: r.pad,
            pins: r.pins,
            extra: r.extra,
            model_pin: r.model_pin,
            role: r.role,
            required: r.required,
            offset: r.offset,
            diameter: r.diameter,
            drill: r.drill,
            side: r.side,
            land: r.land.unwrap_or_default(),
            hole: r.hole.unwrap_or_default(),
            layers: r.layers.unwrap_or_default(),
            rotation_mdeg: r.rotation_mdeg,
            unused: r.unused,
            unit: r.unit,
        };
        t.migrate();
        Ok(t)
    }
}
impl Terminal {
    pub fn migrate(&mut self) {
        match std::mem::take(&mut self.land) {
            Land::Circle { .. } => {
                self.land = Land::Circle {
                    diameter: self.diameter,
                }
            }
            other => {
                self.diameter = other.min_extent();
                self.land = other;
            }
        }
        match std::mem::take(&mut self.hole) {
            Hole::None if self.drill > 0 => {
                self.hole = Hole::Round {
                    diameter: self.drill,
                }
            }
            Hole::Round { .. } => {
                self.hole = Hole::Round {
                    diameter: self.drill,
                }
            }
            other => {
                self.drill = other.drill();
                self.hole = other;
            }
        }
        if self.layers.is_unset() {
            self.layers = LayerSet::for_side(&self.side);
        } else {
            self.side = self.layers.side();
        }
        if self.pins.is_empty() && !self.pin.is_empty() {
            self.pins = vec![self.pin.clone()];
        }
        for c in &mut self.extra {
            if c.land.is_unset() {
                c.land = Land::Circle {
                    diameter: self.diameter,
                };
            }
            if c.layers.is_unset() {
                c.layers = self.layers.clone();
            }
        }
    }
    pub fn land(&self) -> Land {
        if self.land.is_unset() {
            Land::Circle {
                diameter: self.diameter,
            }
        } else {
            self.land.clone()
        }
    }
    pub fn hole(&self) -> Hole {
        match (&self.hole, self.drill) {
            (Hole::None, d) if d > 0 => Hole::Round { diameter: d },
            (h, _) => h.clone(),
        }
    }
    pub fn layers(&self) -> LayerSet {
        if self.layers.is_unset() {
            LayerSet::for_side(&self.side)
        } else {
            self.layers.clone()
        }
    }
    pub fn diameter(&self) -> i64 {
        self.land().min_extent()
    }
    pub fn drill(&self) -> i64 {
        self.hole().drill()
    }
    pub fn symbol_pins(&self) -> Vec<&str> {
        if self.pins.is_empty() {
            if self.pin.is_empty() {
                Vec::new()
            } else {
                vec![self.pin.as_str()]
            }
        } else {
            self.pins.iter().map(String::as_str).collect()
        }
    }
    pub fn contacts(&self) -> Vec<ContactRef<'_>> {
        let mut all = vec![ContactRef {
            pad: &self.pad,
            offset: self.offset,
            land: &self.land,
            hole: &self.hole,
            layers: &self.layers,
            rotation_mdeg: self.rotation_mdeg,
        }];
        all.extend(self.extra.iter().map(|c| ContactRef {
            pad: &c.pad,
            offset: c.offset,
            land: &c.land,
            hole: &c.hole,
            layers: &c.layers,
            rotation_mdeg: c.rotation_mdeg,
        }));
        all
    }
    pub fn pads(&self) -> Vec<&str> {
        self.contacts().into_iter().map(|c| c.pad).collect()
    }
    pub fn resolved_contacts(&self) -> Vec<Contact> {
        let mut all = vec![Contact {
            pad: self.pad.clone(),
            offset: self.offset,
            land: self.land(),
            hole: self.hole(),
            layers: self.layers(),
            rotation_mdeg: self.rotation_mdeg,
        }];
        all.extend(self.extra.iter().cloned());
        all
    }
}
impl Contact {
    pub fn view(&self) -> ContactRef<'_> {
        ContactRef {
            pad: &self.pad,
            offset: self.offset,
            land: &self.land,
            hole: &self.hole,
            layers: &self.layers,
            rotation_mdeg: self.rotation_mdeg,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Part {
    pub library: String,
    pub version: String,
    pub symbol: String,
    pub footprint: String,
    pub license: String,
    pub terminals: BTreeMap<Id, Terminal>,
}
impl Part {
    pub fn migrate(&mut self) {
        for t in self.terminals.values_mut() {
            t.migrate();
        }
    }
    pub fn validate(&self) -> Result<()> {
        if [
            &self.library,
            &self.version,
            &self.symbol,
            &self.footprint,
            &self.license,
        ]
        .iter()
        .any(|v| v.trim().is_empty())
            || self.terminals.is_empty()
            || self.terminals.len() > 512
        {
            return Err("invalid part provenance or terminal count".into());
        }
        let mut pins = BTreeSet::new();
        let mut pads = BTreeSet::new();
        let mut model = BTreeSet::new();
        for (id, t) in &self.terminals {
            let named = t.unused || !t.pin.is_empty();
            let unique_pins = t
                .symbol_pins()
                .into_iter()
                .all(|p| !p.is_empty() && pins.insert(p.to_owned()));
            let unique_pads = t
                .pads()
                .into_iter()
                .all(|p| !p.is_empty() && pads.insert(p.to_owned()));
            if !named
                || t.pad.is_empty()
                || !unique_pins
                || !unique_pads
                || (t.unused && t.required)
                || t.extra.len() > 64
                || t.model_pin
                    .as_ref()
                    .is_some_and(|p| p.is_empty() || !model.insert(p))
                || !valid_point(t.symbol_at)
                || !valid_point(t.offset)
                || !(1..=MAX_COORD).contains(&t.diameter)
                || !(0..=MAX_COORD).contains(&t.drill)
                || (t.side == Side::Both) != (t.drill > 0)
            {
                return Err(format!("invalid pin, pad or model mapping on terminal {id}"));
            }
            let land = t.land();
            let geometry = land.valid()
                && t.hole().valid()
                && t.layers().valid()
                && land.min_extent() == t.diameter
                && t.hole().drill() == t.drill
                && t.layers().side() == t.side
                && (-360_000..=360_000).contains(&t.rotation_mdeg)
                && t.extra.iter().all(|c| {
                    c.land.valid()
                        && c.hole.valid()
                        && c.layers.valid()
                        && valid_point(c.offset)
                        && (-360_000..=360_000).contains(&c.rotation_mdeg)
                });
            if !geometry {
                return Err(format!(
                    "terminal {id} pad {} has unsupported land, hole or layer geometry",
                    t.pad
                ));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Pin {
    pub instance: Id,
    pub terminal: Id,
}
#[derive(Clone, Debug, Serialize)]
pub struct Instance {
    pub part: Id,
    pub module: Id,
    pub label: String,
    pub schematic_at: Point,
    pub board_at: Point,
    pub quarter_turns: u8,
    pub rotation_mdeg: i32,
    #[serde(default, skip_serializing_if = "is_unturned")]
    pub symbol_rotation_mdeg: i32,
    pub mirrored: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, String>,
}
impl Default for Instance {
    fn default() -> Self {
        Self {
            part: 0,
            module: 0,
            label: String::new(),
            schematic_at: [0, 0],
            board_at: [0, 0],
            quarter_turns: 0,
            rotation_mdeg: 0,
            symbol_rotation_mdeg: 0,
            mirrored: false,
            properties: BTreeMap::new(),
        }
    }
}
fn is_unturned(mdeg: &i32) -> bool {
    *mdeg == 0
}
#[derive(Deserialize)]
struct InstanceRecord {
    part: Id,
    module: Id,
    label: String,
    schematic_at: Point,
    board_at: Point,
    #[serde(default)]
    quarter_turns: u8,
    #[serde(default)]
    rotation_mdeg: Option<i32>,
    #[serde(default)]
    symbol_rotation_mdeg: i32,
    #[serde(default)]
    mirrored: bool,
    #[serde(default)]
    properties: BTreeMap<String, String>,
}
impl<'de> Deserialize<'de> for Instance {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let r = InstanceRecord::deserialize(d)?;
        let mut i = Instance {
            part: r.part,
            module: r.module,
            label: r.label,
            schematic_at: r.schematic_at,
            board_at: r.board_at,
            quarter_turns: r.quarter_turns,
            rotation_mdeg: r
                .rotation_mdeg
                .unwrap_or(i32::from(r.quarter_turns) * 90_000),
            symbol_rotation_mdeg: r.symbol_rotation_mdeg,
            mirrored: r.mirrored,
            properties: r.properties,
        };
        i.migrate();
        Ok(i)
    }
}
impl Instance {
    pub fn placed(part: Id, module: Id, label: String, schematic_at: Point, board_at: Point) -> Self {
        Self {
            part,
            module,
            label,
            schematic_at,
            board_at,
            ..Self::default()
        }
    }
    pub fn turned(mut self, quarter_turns: u8) -> Self {
        self.quarter_turns = quarter_turns;
        self.rotation_mdeg = i32::from(quarter_turns) * 90_000;
        self
    }
    pub fn with_value(mut self, value: &str) -> Self {
        self.properties
            .insert(VALUE.to_owned(), value.to_owned());
        self
    }
    pub fn value(&self) -> Option<&str> {
        self.property(VALUE)
    }
    pub fn property(&self, name: &str) -> Option<&str> {
        self.properties.get(name).map(String::as_str)
    }
    pub fn migrate(&mut self) {
        if self.rotation_mdeg == 0 && self.quarter_turns != 0 {
            self.rotation_mdeg = i32::from(self.quarter_turns) * 90_000;
        }
        self.rotation_mdeg = self.rotation_mdeg.rem_euclid(360_000);
        let rounded = (self.rotation_mdeg + 45_000) / 90_000;
        self.quarter_turns = (rounded % 4) as u8;
        self.symbol_rotation_mdeg = self.symbol_rotation_mdeg.rem_euclid(360_000);
    }
    pub fn turned_on_sheet(mut self, mdeg: i32) -> Self {
        self.symbol_rotation_mdeg = mdeg.rem_euclid(360_000);
        self
    }
    pub fn symbol_quarter_turn(&self) -> Result<u8> {
        let normalised = self.symbol_rotation_mdeg.rem_euclid(360_000);
        if normalised % 90_000 != 0 {
            return Err(format!(
                "occurrence {} turns its sheet symbol {} mdeg, which is not a quarter turn; the schematic format admits 0, 90, 180 and 270 only",
                self.label, self.symbol_rotation_mdeg
            ));
        }
        Ok((normalised / 90_000) as u8)
    }
    pub fn quarter_turn(&self) -> Result<u8> {
        if self.rotation_mdeg.rem_euclid(90_000) != 0 {
            return Err(format!(
                "placement {} is turned {} mdeg, not a quarter turn",
                self.label, self.rotation_mdeg
            ));
        }
        Ok((self.rotation_mdeg.rem_euclid(360_000) / 90_000) as u8)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Module {
    pub parent: Option<Id>,
    pub ports: BTreeMap<String, Pin>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Net {
    pub name: String,
    pub pins: BTreeSet<Pin>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Wire {
    pub net: Id,
    pub path: Vec<Point>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Shape {
    Track {
        end: Point,
        width: i64,
        side: Side,
    },
    Via {
        diameter: i64,
        drill: i64,
    },
    Region {
        outline: Vec<Point>,
        side: Side,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Copper {
    pub net: Id,
    pub at: Point,
    pub shape: Shape,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
}
impl Copper {
    pub fn new(net: Id, at: Point, shape: Shape) -> Self {
        Self {
            net,
            at,
            shape,
            uuid: None,
        }
    }
    pub fn fresh_uuid(seed: &[u8]) -> String {
        let digest = <[u8; 32]>::from(<sha2::Sha256 as sha2::Digest>::digest(seed));
        let hex: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
        format!(
            "{}-{}-4{}-{:x}{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[13..16],
            8 + (digest[8] & 3),
            &hex[17..20],
            &hex[20..32]
        )
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Board {
    pub min: Point,
    pub max: Point,
    pub copper: BTreeMap<Id, Copper>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Design {
    pub parts: BTreeMap<Id, Part>,
    pub instances: BTreeMap<Id, Instance>,
    pub modules: BTreeMap<Id, Module>,
    pub nets: BTreeMap<Id, Net>,
    pub wires: BTreeMap<Id, Wire>,
    pub board: Board,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection<'a> {
    pub pin: Pin,
    pub schematic_at: Point,
    pub symbol_pin: &'a str,
    pub footprint_pad: &'a str,
    pub model_pin: Option<&'a str>,
    pub net: Option<Id>,
    pub board_at: Point,
}
impl Design {
    pub fn select(&self, pin: Pin) -> Option<Selection<'_>> {
        let inst = self.instances.get(&pin.instance)?;
        let terminal = self.parts.get(&inst.part)?.terminals.get(&pin.terminal)?;
        Some(Selection {
            pin,
            schematic_at: symbol_at(inst, terminal)?,
            symbol_pin: &terminal.pin,
            footprint_pad: &terminal.pad,
            model_pin: terminal.model_pin.as_deref(),
            net: self
                .nets
                .iter()
                .find_map(|(id, n)| n.pins.contains(&pin).then_some(*id)),
            board_at: pad_at(inst, terminal)?,
        })
    }
    pub fn pad_outline(&self, pin: Pin) -> Option<Vec<Point>> {
        let inst = self.instances.get(&pin.instance)?;
        let t = self.parts.get(&inst.part)?.terminals.get(&pin.terminal)?;
        Some(land_outline(inst, t))
    }
    pub fn slot_at(&self, pin: Pin) -> Option<PlacedSlot> {
        let inst = self.instances.get(&pin.instance)?;
        let t = self.parts.get(&inst.part)?.terminals.get(&pin.terminal)?;
        placed_slot(inst, t)
    }
    pub fn hole_at(&self, pin: Pin) -> Option<Point> {
        let inst = self.instances.get(&pin.instance)?;
        let t = self.parts.get(&inst.part)?.terminals.get(&pin.terminal)?;
        match t.hole() {
            Hole::None => None,
            Hole::Round { .. } => pad_at(inst, t),
            Hole::Slot { .. } => placed_slot(inst, t).map(|s| s.centre),
        }
    }
    pub fn pad_side(&self, pin: Pin) -> Option<Side> {
        let inst = self.instances.get(&pin.instance)?;
        let t = self.parts.get(&inst.part)?.terminals.get(&pin.terminal)?;
        Some(pad_side(inst, t))
    }
    pub fn connect(&mut self, pin: Pin, net: Id) -> Result<()> {
        if self.select(pin).is_none() || !self.nets.contains_key(&net) {
            return Err("unknown pin or net".into());
        }
        self.disconnect(pin);
        self.nets.get_mut(&net).unwrap().pins.insert(pin);
        Ok(())
    }
    pub fn disconnect(&mut self, pin: Pin) {
        for n in self.nets.values_mut() {
            n.pins.remove(&pin);
        }
    }
    pub fn migrate(&mut self) {
        for p in self.parts.values_mut() {
            p.migrate();
        }
        for i in self.instances.values_mut() {
            i.migrate();
        }
    }
    pub fn validate(&self) -> Result<()> {
        let b = &self.board;
        if self.parts.len() > 4096
            || self.instances.len() > 4096
            || self.modules.len() > 256
            || self.nets.len() > 8192
            || self.wires.len() > 16384
            || b.copper.len() > 16384
        {
            return Err("design exceeds bounded subset".into());
        }
        if !valid_point(b.min)
            || !valid_point(b.max)
            || b.min.iter().zip(b.max).any(|(l, h)| *l >= h)
        {
            return Err("invalid rectangular board extent".into());
        }
        for p in self.parts.values() {
            p.validate()?;
        }
        for (id, m) in &self.modules {
            let mut parent = m.parent;
            let mut visited = BTreeSet::from([*id]);
            while let Some(p) = parent {
                if !visited.insert(p) {
                    return Err("module cycle".into());
                }
                parent = self.modules.get(&p).ok_or("unknown parent module")?.parent;
            }
            for (name, pin) in &m.ports {
                if name.is_empty()
                    || self
                        .instances
                        .get(&pin.instance)
                        .is_none_or(|i| i.module != *id)
                    || self.select(*pin).is_none()
                {
                    return Err("invalid exposed module port".into());
                }
            }
        }
        let mut count = 0;
        for i in self.instances.values() {
            let p = self.parts.get(&i.part).ok_or("missing pinned part")?;
            count += p.terminals.len();
            let projected = i.properties.len() <= MAX_PROPERTIES
                && i.properties.iter().all(|(name, value)| {
                    !name.trim().is_empty()
                        && name.len() <= MAX_PROPERTY_BYTES
                        && value.len() <= MAX_PROPERTY_BYTES
                });
            if !projected {
                return Err(format!(
                    "occurrence {} projects an unsupported property set",
                    i.label
                ));
            }
            i.symbol_quarter_turn()?;
            if count > 16384
                || !self.modules.contains_key(&i.module)
                || i.quarter_turns > 3
                || !(-360_000..=360_000).contains(&i.rotation_mdeg)
                || !valid_point(i.board_at)
                || !valid_point(i.schematic_at)
                || p.terminals.values().any(|t| {
                    pad_at(i, t).is_none()
                        || symbol_at(i, t).is_none()
                        || t.contacts()
                            .iter()
                            .any(|c| contact_at(i, c.offset).is_none())
                })
            {
                return Err("invalid instance placement or pin budget".into());
            }
        }
        let mut seen = BTreeSet::new();
        for n in self.nets.values() {
            if n.name.trim().is_empty() {
                return Err("empty net label".into());
            }
            for pin in &n.pins {
                if !seen.insert(pin)
                    || self
                        .instances
                        .get(&pin.instance)
                        .and_then(|i| self.parts.get(&i.part))
                        .is_none_or(|p| !p.terminals.contains_key(&pin.terminal))
                {
                    return Err("unresolved or multiply connected pin".into());
                }
            }
        }
        for w in self.wires.values() {
            if !self.nets.contains_key(&w.net)
                || !(2..=1024).contains(&w.path.len())
                || !w.path.iter().copied().all(valid_point)
            {
                return Err("invalid wire path".into());
            }
        }
        for c in b.copper.values() {
            let valid = match &c.shape {
                Shape::Track { end, width, side } => {
                    valid_point(*end) && (1..=MAX_COORD).contains(width) && side != &Side::Both
                }
                Shape::Via { diameter, drill } => {
                    (1..=MAX_COORD).contains(diameter) && (1..=MAX_COORD).contains(drill)
                }
                Shape::Region { outline, side } => {
                    side != &Side::Both
                        && (3..=MAX_OUTLINE).contains(&outline.len())
                        && outline.iter().copied().all(valid_point)
                        && outline.iter().all(|p| {
                            (0..2).all(|k| c.at[k].checked_add(p[k]).is_some_and(valid_one))
                        })
                }
            };
            if !valid || !valid_point(c.at) || !self.nets.contains_key(&c.net) {
                return Err("invalid copper or net mapping".into());
            }
        }
        Ok(())
    }
}
fn valid_one(v: i64) -> bool {
    (-MAX_COORD..=MAX_COORD).contains(&v)
}
pub(crate) fn symbol_at(i: &Instance, t: &Terminal) -> Option<Point> {
    let [x, y] = turn(t.symbol_at, i.symbol_rotation_mdeg, false)?;
    let p = [
        i.schematic_at[0].checked_add(x)?,
        i.schematic_at[1].checked_add(y)?,
    ];
    valid_point(p).then_some(p)
}
pub(crate) fn turn(p: Point, mdeg: i32, mirrored: bool) -> Option<Point> {
    if !valid_point(p) {
        return None;
    }
    let [x, y] = if mirrored {
        [p[0], p[1].checked_neg()?]
    } else {
        p
    };
    let out = match mdeg.rem_euclid(360_000) {
        0 => [x, y],
        90_000 => [y.checked_neg()?, x],
        180_000 => [x.checked_neg()?, y.checked_neg()?],
        270_000 => [y, x.checked_neg()?],
        mdeg => {
            let (s, c) = (f64::from(mdeg) / 1000.0).to_radians().sin_cos();
            let fx = x as f64 * c - y as f64 * s;
            let fy = x as f64 * s + y as f64 * c;
            if !fx.is_finite() || !fy.is_finite() {
                return None;
            }
            [fx.round() as i64, fy.round() as i64]
        }
    };
    valid_point(out).then_some(out)
}
pub(crate) fn contact_at(i: &Instance, offset: Point) -> Option<Point> {
    let [x, y] = turn(offset, i.rotation_mdeg, i.mirrored)?;
    let p = [i.board_at[0].checked_add(x)?, i.board_at[1].checked_add(y)?];
    valid_point(p).then_some(p)
}
pub(crate) fn pad_at(i: &Instance, t: &Terminal) -> Option<Point> {
    contact_at(i, t.offset)
}
pub(crate) fn contact_side(i: &Instance, c: &Contact) -> Side {
    let side = c.layers.side();
    if i.mirrored { side.flipped() } else { side }
}
pub(crate) fn contact_land_outline(i: &Instance, c: &Contact) -> Vec<Point> {
    contact_outline(i, &c.view(), &c.land)
}
pub(crate) fn contact_hole_at(i: &Instance, c: &Contact) -> Option<Point> {
    match c.hole {
        Hole::None => None,
        Hole::Round { .. } => contact_at(i, c.offset),
        Hole::Slot { .. } => contact_slot(i, c).map(|s| s.centre),
    }
}
pub(crate) fn pad_side(i: &Instance, t: &Terminal) -> Side {
    let side = t.layers().side();
    if i.mirrored { side.flipped() } else { side }
}
pub(crate) fn contact_outline(i: &Instance, c: &ContactRef<'_>, land: &Land) -> Vec<Point> {
    let Some(centre) = contact_at(i, c.offset) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for v in land.outline() {
        let Some(local) = turn(v, c.rotation_mdeg, false) else {
            return Vec::new();
        };
        let Some(turned) = turn(local, i.rotation_mdeg, i.mirrored) else {
            return Vec::new();
        };
        let Some(p) = (0..2)
            .map(|k| centre[k].checked_add(turned[k]).filter(|v| valid_one(*v)))
            .collect::<Option<Vec<_>>>()
        else {
            return Vec::new();
        };
        out.push([p[0], p[1]]);
    }
    out
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedSlot {
    pub centre: Point,
    pub ends: [Point; 2],
    pub width: i64,
    pub length: i64,
    pub axis_mdeg: i32,
}

fn sin_cos(mdeg: i32) -> (f64, f64) {
    match mdeg.rem_euclid(360_000) {
        0 => (0., 1.),
        90_000 => (1., 0.),
        180_000 => (0., -1.),
        270_000 => (-1., 0.),
        other => (f64::from(other) / 1000.).to_radians().sin_cos(),
    }
}

pub(crate) fn placed_slot(i: &Instance, t: &Terminal) -> Option<PlacedSlot> {
    contact_slot(i, t.resolved_contacts().first()?)
}
pub(crate) fn contact_slot(i: &Instance, c: &Contact) -> Option<PlacedSlot> {
    let Hole::Slot { size, offset } = c.hole else {
        return None;
    };
    let pad = contact_at(i, c.offset)?;
    let turn = if i.mirrored {
        i.rotation_mdeg - c.rotation_mdeg
    } else {
        i.rotation_mdeg + c.rotation_mdeg
    };
    let (s, c) = sin_cos(turn);
    let place = |[x, y]: [f64; 2]| {
        let y = if i.mirrored { -y } else { y };
        [x * c - y * s, x * s + y * c]
    };
    let tall = size[1] > size[0];
    let (width, length) = (size[0].min(size[1]), size[0].max(size[1]));
    let centre = place([offset[0] as f64, offset[1] as f64]);
    let axis = place(if tall { [0., 1.] } else { [1., 0.] });
    let half = (length - width) as f64 / 2.;
    let at = |k: f64| -> Option<Point> {
        let p = [0usize, 1].map(|n| {
            (pad[n] as f64 + centre[n] + k * half * axis[n]).round() as i64
        });
        valid_point(p).then_some(p)
    };
    let axis_mdeg = (turn + if tall { 90_000 } else { 0 }).rem_euclid(180_000);
    Some(PlacedSlot {
        centre: at(0.)?,
        ends: [at(-1.)?, at(1.)?],
        width,
        length,
        axis_mdeg,
    })
}
pub(crate) fn land_outline(i: &Instance, t: &Terminal) -> Vec<Point> {
    let land = t.land();
    let contacts = t.contacts();
    contact_outline(i, &contacts[0], &land)
}
#[derive(Clone, Debug, Serialize)]
pub struct Document {
    id: Id,
    schema: u16,
    revision: u64,
    design: Design,
}
impl Document {
    pub fn new(id: Id, mut design: Design) -> Result<Self> {
        design.migrate();
        design.validate()?;
        Ok(Self {
            id,
            schema: SCHEMA,
            revision: 1,
            design,
        })
    }
    pub fn design(&self) -> &Design {
        &self.design
    }
    pub fn id(&self) -> Id {
        self.id
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn schema(&self) -> u16 {
        self.schema
    }
    pub fn edit(
        &mut self,
        expected: u64,
        apply: impl FnOnce(&mut Design) -> Result<()>,
    ) -> Result<Design> {
        if expected != self.revision {
            return Err("stale revision".into());
        }
        let mut next = self.design.clone();
        apply(&mut next)?;
        next.migrate();
        next.validate()?;
        self.revision = self.revision.checked_add(1).ok_or("revision overflow")?;
        Ok(std::mem::replace(&mut self.design, next))
    }
    pub fn save(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err("design exceeds save budget".into());
        }
        Ok(bytes)
    }
    pub fn reopen(data: &[u8]) -> Result<Self> {
        if data.len() > 16 * 1024 * 1024 {
            return Err("design exceeds decode limit".into());
        }
        #[derive(Deserialize)]
        struct Saved {
            id: Id,
            schema: u16,
            revision: u64,
            design: Design,
        }
        let Saved {
            id,
            schema,
            revision,
            design,
        } = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        if schema == 0 || schema > SCHEMA || revision == 0 {
            return Err("unsupported document revision".into());
        }
        let mut doc = Self {
            id,
            schema: SCHEMA,
            revision,
            design,
        };
        doc.design.migrate();
        doc.design.validate()?;
        Ok(doc)
    }
}
