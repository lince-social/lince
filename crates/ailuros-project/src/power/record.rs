use serde::{Deserialize, Serialize};

use lince_ailuros_package::manifest::Role;

use super::timeline::Timeline;
use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId};

pub const PATH: &str = "bench/power.json";
pub const SCHEMA: &str = "lince.bench-power/1";

const MAX_ROWS: usize = 4096;
const MAX_SOURCE: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub part: String,
    pub pin: String,
}

impl Pin {
    pub fn label(&self) -> String {
        format!("{}.{}", self.part, self.pin)
    }

    pub fn parse(label: &str) -> Result<Pin, Error> {
        let label = label.trim();
        match label.rsplit_once('.') {
            Some((part, pin)) if !part.trim().is_empty() && !pin.trim().is_empty() => Ok(Pin {
                part: part.trim().to_owned(),
                pin: pin.trim().to_owned(),
            }),
            _ => Err(Error::Refused(format!(
                "{label:?} is not a terminal: write it as the part and the pin, such as J1.2"
            ))),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stated {
    Measured,
    Estimated,
}

impl Stated {
    pub fn estimate(self) -> super::Estimate {
        match self {
            Stated::Measured => super::Estimate::Measured,
            Stated::Estimated => super::Estimate::Estimated,
        }
    }
}

const MAX_POINTS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TempPoint {
    pub celsius: f64,
    pub factor: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thermal {
    pub points: Vec<TempPoint>,
    pub source: String,
}

impl Thermal {
    pub fn factor(&self, celsius: f64) -> Option<f64> {
        let first = self.points.first()?;
        let last = self.points.last()?;
        if !(celsius >= first.celsius && celsius <= last.celsius) {
            return None;
        }
        if let Some(exact) = self.points.iter().find(|p| p.celsius == celsius) {
            return Some(exact.factor);
        }
        self.points.windows(2).find_map(|pair| {
            let (a, b) = (pair[0], pair[1]);
            (celsius > a.celsius && celsius < b.celsius).then(|| {
                a.factor + (b.factor - a.factor) * (celsius - a.celsius) / (b.celsius - a.celsius)
            })
        })
    }

    pub fn text(&self) -> String {
        let points: Vec<String> = self
            .points
            .iter()
            .map(|p| format!("{} °C ×{}", p.celsius, p.factor))
            .collect();
        format!("{} ({})", points.join(", "), self.source)
    }

    fn validate(&self, what: &str) -> Result<(), Error> {
        if self.points.is_empty() || self.points.len() > MAX_POINTS {
            return Err(refuse(format!(
                "{what}: a temperature table states 1 to {MAX_POINTS} points"
            )));
        }
        for pair in self.points.windows(2) {
            if !(pair[0].celsius < pair[1].celsius) {
                return Err(refuse(format!(
                    "{what}: a temperature table rises, each temperature once"
                )));
            }
        }
        for p in &self.points {
            let sane = p.celsius.is_finite() && (-273.15..=1000.0).contains(&p.celsius);
            if !sane || !(p.factor.is_finite() && p.factor > 0.0) {
                return Err(refuse(format!(
                    "{what}: {} °C ×{} is not a temperature and a positive factor",
                    p.celsius, p.factor
                )));
            }
        }
        source_text(&self.source).map(|_| ())
    }
}

pub fn parse_thermal(text: &str, source: &str) -> Result<Thermal, Error> {
    let points = text
        .split(',')
        .filter(|part| !part.trim().is_empty())
        .map(|part| {
            let words: Vec<&str> = part.split_whitespace().collect();
            let [celsius, "C" | "°C", factor] = words.as_slice() else {
                return Err(refuse(format!(
                    "{:?} is not a temperature point: write a temperature and a factor, such as \
                     0 C 0.8",
                    part.trim()
                )));
            };
            let number = |s: &str| {
                s.parse::<f64>()
                    .map_err(|_| refuse(format!("{s} is not a number")))
            };
            Ok(TempPoint {
                celsius: number(celsius)?,
                factor: number(factor)?,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let thermal = Thermal {
        points,
        source: source_text(source)?,
    };
    thermal.validate("the table")?;
    Ok(thermal)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Figure {
    pub value: f64,
    pub basis: Stated,
    pub source: String,
    #[serde(default)]
    pub temperature: Option<Thermal>,
}

impl Figure {
    pub fn new(value: f64, (basis, source): (Stated, &str), temperature: Option<Thermal>) -> Figure {
        Figure {
            value,
            basis,
            source: source.trim().to_owned(),
            temperature,
        }
    }

    pub fn at(&self, ambient: Option<f64>, what: &str) -> Result<(f64, Option<String>), String> {
        let Some(celsius) = ambient else {
            return Ok((self.value, None));
        };
        match &self.temperature {
            None => Ok((
                self.value,
                Some(format!(
                    "{what}: its temperature dependence is unknown, so its stated value is used \
                     at {celsius} °C"
                )),
            )),
            Some(table) => table.factor(celsius).map(|f| (self.value * f, None)).ok_or_else(|| {
                format!(
                    "{what} is unknown at {celsius} °C: its temperature table covers {} °C to {} \
                     °C",
                    table.points.first().map_or(f64::NAN, |p| p.celsius),
                    table.points.last().map_or(f64::NAN, |p| p.celsius)
                )
            }),
        }
    }

    pub fn text(&self, unit: &str) -> String {
        let basis = match self.basis {
            Stated::Measured => "measured",
            Stated::Estimated => "estimated",
        };
        let temperature = self.temperature.as_ref().map_or_else(
            || "temperature dependence unknown".to_owned(),
            |t| format!("with temperature {}", t.text()),
        );
        format!("{} {unit} ({basis}, {}; {temperature})", self.value, self.source)
    }

    fn validate(&self, what: &str) -> Result<(), Error> {
        if !(self.value.is_finite() && self.value >= 0.0) {
            return Err(refuse(format!("{what}: {} is not a figure", self.value)));
        }
        source_text(&self.source)?;
        if let Some(table) = &self.temperature {
            table.validate(what)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    #[default]
    External,
    Battery,
}

impl SourceKind {
    pub fn label(self) -> &'static str {
        match self {
            SourceKind::External => "external supply",
            SourceKind::Battery => "removable battery",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Supply {
    pub plus: Pin,
    pub minus: Pin,
    pub volts: f64,
    pub source: String,
    pub revision: u32,
    #[serde(default)]
    pub kind: SourceKind,
    #[serde(default)]
    pub max_amps: Option<Figure>,
    #[serde(default)]
    pub usable_wh: Option<Figure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConverterKind {
    Linear,
    Switching,
}

impl ConverterKind {
    pub fn label(self) -> &'static str {
        match self {
            ConverterKind::Linear => "linear",
            ConverterKind::Switching => "switching",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Converter {
    pub part: String,
    pub kind: ConverterKind,
    pub input: Pin,
    pub input_return: Pin,
    pub output: Pin,
    pub output_return: Pin,
    pub volts: f64,
    #[serde(default)]
    pub efficiency: Option<Figure>,
    #[serde(default)]
    pub idle_amps: Option<Figure>,
    #[serde(default)]
    pub startup_amps: Option<Figure>,
    #[serde(default)]
    pub max_amps: Option<Figure>,
    pub source: String,
    pub revision: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContactOhms {
    pub hole: String,
    pub ohms: f64,
    pub basis: Stated,
    pub source: String,
    pub revision: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConductorKind {
    Jumper,
    Cable,
}

impl ConductorKind {
    pub fn label(self) -> &'static str {
        match self {
            ConductorKind::Jumper => "jumper",
            ConductorKind::Cable => "cable",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Conductor {
    pub part: String,
    pub kind: ConductorKind,
    #[serde(default)]
    pub lead: Option<Pin>,
    pub ohms: f64,
    pub basis: Stated,
    pub source: String,
    pub revision: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopperOhms {
    pub board: String,
    pub uuid: String,
    pub ohms: f64,
    pub basis: Stated,
    pub source: String,
    pub revision: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardCopper {
    pub board: String,
    pub copper_um: f64,
    pub plating_um: f64,
    pub material: String,
    pub resistivity_ohm_m: f64,
    pub reference_c: f64,
    pub alpha_per_k: f64,
    pub basis: Stated,
    pub source: String,
    pub revision: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathEstimate {
    pub board: String,
    pub net: String,
    pub from: Pin,
    pub to: Pin,
    pub ohms: f64,
    pub basis: Stated,
    pub source: String,
    pub revision: u32,
}

impl PathEstimate {
    pub fn what(&self) -> String {
        format!(
            "estimated path {} → {} (net {})",
            self.from.label(),
            self.to.label(),
            self.net
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PadContact {
    pub board: String,
    pub pin: Pin,
    pub ohms: f64,
    pub basis: Stated,
    pub source: String,
    pub revision: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Load {
    pub supply: Pin,
    #[serde(rename = "return")]
    pub ret: Pin,
    pub amps: f64,
    #[serde(default)]
    pub min_volts: Option<f64>,
    pub source: String,
    pub revision: u32,
    #[serde(default)]
    pub idle_amps: Option<Figure>,
    #[serde(default)]
    pub startup_amps: Option<Figure>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerRecord {
    pub schema: String,
    #[serde(default)]
    pub supply: Option<Supply>,
    #[serde(default)]
    pub contacts: Vec<ContactOhms>,
    #[serde(default)]
    pub loads: Vec<Load>,
    #[serde(default)]
    pub conductors: Vec<Conductor>,
    #[serde(default)]
    pub copper: Vec<CopperOhms>,
    #[serde(default)]
    pub converters: Vec<Converter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boards: Vec<BoardCopper>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<PathEstimate>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pad_contacts: Vec<PadContact>,
    #[serde(default, skip_serializing_if = "Timeline::is_empty")]
    pub timeline: Timeline,
}

impl Default for PowerRecord {
    fn default() -> PowerRecord {
        PowerRecord {
            schema: SCHEMA.to_owned(),
            supply: None,
            contacts: Vec::new(),
            loads: Vec::new(),
            conductors: Vec::new(),
            copper: Vec::new(),
            converters: Vec::new(),
            boards: Vec::new(),
            paths: Vec::new(),
            pad_contacts: Vec::new(),
            timeline: Timeline::default(),
        }
    }
}

pub(super) fn refuse(why: String) -> Error {
    Error::Refused(format!("{PATH}: {why}"))
}

pub(super) fn source_text(source: &str) -> Result<String, Error> {
    let source = source.trim();
    if source.is_empty() {
        return Err(refuse(
            "a value needs its source: the meter, datasheet or estimate it came from".to_owned(),
        ));
    }
    if source.chars().count() > MAX_SOURCE || source.chars().any(char::is_control) {
        return Err(refuse(format!(
            "a source is one line of at most {MAX_SOURCE} characters"
        )));
    }
    Ok(source.to_owned())
}

fn pin_ok(pin: &Pin) -> bool {
    let fine = |s: &str| !s.trim().is_empty() && !s.chars().any(char::is_control);
    fine(&pin.part) && fine(&pin.pin)
}

impl PowerRecord {
    pub fn read(bytes: Option<&[u8]>) -> Result<PowerRecord, Error> {
        let Some(bytes) = bytes else {
            return Ok(PowerRecord::default());
        };
        let record: PowerRecord = serde_json::from_slice(bytes)
            .map_err(|e| refuse(format!("does not read: {e}")))?;
        if record.schema != SCHEMA {
            return Err(refuse(format!(
                "declares {:?}; this build reads {SCHEMA}",
                record.schema
            )));
        }
        record.validate()?;
        Ok(record)
    }

    pub fn bytes(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let mut out =
            serde_json::to_vec_pretty(self).map_err(|e| refuse(format!("cannot be written: {e}")))?;
        out.push(b'\n');
        Ok(out)
    }

    pub fn validate(&self) -> Result<(), Error> {
        if [
            self.contacts.len(),
            self.loads.len(),
            self.conductors.len(),
            self.copper.len(),
            self.converters.len(),
            self.boards.len(),
            self.paths.len(),
            self.pad_contacts.len(),
        ]
        .into_iter()
            .any(|n| n > MAX_ROWS)
        {
            return Err(refuse(format!(
                "states more than {MAX_ROWS} contacts or loads"
            )));
        }
        if let Some(s) = &self.supply {
            if !(s.volts.is_finite() && s.volts > 0.0) {
                return Err(refuse(format!("a supply of {} V is no supply", s.volts)));
            }
            if !pin_ok(&s.plus) || !pin_ok(&s.minus) || s.plus == s.minus {
                return Err(refuse(
                    "the supply's two leads are two different terminals".to_owned(),
                ));
            }
            source_text(&s.source)?;
            if let Some(max) = &s.max_amps {
                max.validate("the source's current limit")?;
            }
            match (s.kind, &s.usable_wh) {
                (SourceKind::External, Some(_)) => {
                    return Err(refuse(
                        "an external supply stores no energy of its own; state a removable \
                         battery to give a usable energy"
                            .to_owned(),
                    ));
                }
                (_, Some(energy)) => energy.validate("the battery's usable energy")?,
                (_, None) => (),
            }
        }
        let mut holes = std::collections::BTreeSet::new();
        for c in &self.contacts {
            if c.hole.trim().is_empty() || !holes.insert(c.hole.as_str()) {
                return Err(refuse(format!(
                    "contact {:?} is stated twice or names no hole",
                    c.hole
                )));
            }
            if !(c.ohms.is_finite() && c.ohms > 0.0) {
                return Err(refuse(format!(
                    "contact {}: {} Ω is not a contact resistance",
                    c.hole, c.ohms
                )));
            }
            source_text(&c.source)?;
        }
        let mut parts = std::collections::BTreeSet::new();
        for l in &self.loads {
            if !pin_ok(&l.supply) || !pin_ok(&l.ret) {
                return Err(refuse(format!(
                    "load {}: its supply and return are two terminals",
                    l.supply.label()
                )));
            }
            if l.supply == l.ret || !parts.insert(l.supply.part.as_str()) {
                return Err(refuse(format!(
                    "load {} is stated twice, or enters and leaves by one pin",
                    l.supply.part
                )));
            }
            if !(l.amps.is_finite() && l.amps >= 0.0) {
                return Err(refuse(format!(
                    "load {}: {} A is not a demand",
                    l.supply.part, l.amps
                )));
            }
            if l.min_volts.is_some_and(|v| !(v.is_finite() && v > 0.0)) {
                return Err(refuse(format!(
                    "load {}: its least rail voltage is not a voltage",
                    l.supply.part
                )));
            }
            source_text(&l.source)?;
            for (figure, what) in [(&l.idle_amps, "idle draw"), (&l.startup_amps, "startup peak")] {
                if let Some(figure) = figure {
                    figure.validate(&format!("load {}: its {what}", l.supply.part))?;
                }
            }
        }
        let mut names = std::collections::BTreeSet::new();
        for c in &self.conductors {
            let name = c.part.trim();
            if name.is_empty() || name.chars().any(char::is_control) || !names.insert(name) {
                return Err(refuse(format!(
                    "conductor {:?} is stated twice or has no name",
                    c.part
                )));
            }
            if !(c.ohms.is_finite() && c.ohms > 0.0) {
                return Err(refuse(format!(
                    "{} {name}: {} Ω is not a conductor's resistance",
                    c.kind.label(),
                    c.ohms
                )));
            }
            match (c.kind, &c.lead) {
                (ConductorKind::Jumper, Some(_)) => {
                    return Err(refuse(format!(
                        "jumper {name} joins two contacts the layout places; only a cable \
                         carries a supply lead"
                    )));
                }
                (_, Some(lead)) if !pin_ok(lead) => {
                    return Err(refuse(format!("cable {name}: its lead is no terminal")));
                }
                _ => (),
            }
            source_text(&c.source)?;
        }
        let mut items = std::collections::BTreeSet::new();
        for c in &self.copper {
            let fine = |s: &str| !s.trim().is_empty() && !s.chars().any(char::is_control);
            if !fine(&c.board) || !fine(&c.uuid) || !items.insert((&c.board, &c.uuid)) {
                return Err(refuse(format!(
                    "copper {} in {} is stated twice or not named",
                    c.uuid, c.board
                )));
            }
            if !(c.ohms.is_finite() && c.ohms > 0.0) {
                return Err(refuse(format!(
                    "copper {}: {} Ω is not a resistance",
                    c.uuid, c.ohms
                )));
            }
            source_text(&c.source)?;
        }
        let mut converters = std::collections::BTreeSet::new();
        for c in &self.converters {
            let name = c.part.trim();
            if name.is_empty() || name.chars().any(char::is_control) || !converters.insert(name) {
                return Err(refuse(format!(
                    "converter {:?} is stated twice or has no name",
                    c.part
                )));
            }
            if parts.contains(name) {
                return Err(refuse(format!(
                    "{name} is stated as a load and as a converter; a converter's input is \
                     followed as its own consumer"
                )));
            }
            let pins = [&c.input, &c.input_return, &c.output, &c.output_return];
            if pins.iter().any(|p| !pin_ok(p) || p.part != name) {
                return Err(refuse(format!(
                    "converter {name}: its input, input return, output and output return are \
                     pins of {name}"
                )));
            }
            if c.input == c.input_return || c.output == c.output_return || c.input == c.output {
                return Err(refuse(format!(
                    "converter {name}: its input, its output and their returns are different pins"
                )));
            }
            if !(c.volts.is_finite() && c.volts > 0.0) {
                return Err(refuse(format!(
                    "converter {name}: {} V is not an output voltage",
                    c.volts
                )));
            }
            match (c.kind, &c.efficiency) {
                (ConverterKind::Switching, None) => {
                    return Err(refuse(format!(
                        "switching converter {name}: state its efficiency; its conversion loss \
                         follows from it"
                    )));
                }
                (ConverterKind::Switching, Some(e)) => {
                    e.validate(&format!("converter {name}: its efficiency"))?;
                    if !(e.value > 0.0 && e.value <= 1.0) {
                        return Err(refuse(format!(
                            "converter {name}: an efficiency of {} is not a fraction of one",
                            e.value
                        )));
                    }
                }
                (ConverterKind::Linear, Some(_)) => {
                    return Err(refuse(format!(
                        "linear converter {name}: its loss follows from its input voltage and \
                         its current, so it states no efficiency"
                    )));
                }
                (ConverterKind::Linear, None) => (),
            }
            for (figure, what) in [
                (&c.idle_amps, "idle draw"),
                (&c.startup_amps, "startup peak"),
                (&c.max_amps, "output limit"),
            ] {
                if let Some(figure) = figure {
                    figure.validate(&format!("converter {name}: its {what}"))?;
                }
            }
            source_text(&c.source)?;
        }
        let named = |s: &str| !s.trim().is_empty() && !s.chars().any(char::is_control);
        let mut boards = std::collections::BTreeSet::new();
        for b in &self.boards {
            if !named(&b.board) || !named(&b.material) || !boards.insert(b.board.as_str()) {
                return Err(refuse(format!(
                    "the copper of board {:?} is stated twice, or names no board or material",
                    b.board
                )));
            }
            let positive = |v: f64| v.is_finite() && v > 0.0;
            if !positive(b.copper_um)
                || !positive(b.plating_um)
                || !positive(b.resistivity_ohm_m)
                || !b.reference_c.is_finite()
                || !b.alpha_per_k.is_finite()
            {
                return Err(refuse(format!(
                    "the copper of {}: its thickness, plating and resistivity are positive and \
                     its reference temperature and coefficient are numbers",
                    b.board
                )));
            }
            source_text(&b.source)?;
        }
        let mut paths = std::collections::BTreeSet::new();
        for p in &self.paths {
            if !named(&p.board)
                || !named(&p.net)
                || !pin_ok(&p.from)
                || !pin_ok(&p.to)
                || p.from == p.to
                || !paths.insert((&p.board, &p.from, &p.to))
            {
                return Err(refuse(format!(
                    "{} on {} is stated twice, or does not join two pads of a net",
                    p.what(),
                    p.board
                )));
            }
            if !(p.ohms.is_finite() && p.ohms > 0.0) {
                return Err(refuse(format!(
                    "{}: {} Ω is not a resistance",
                    p.what(),
                    p.ohms
                )));
            }
            source_text(&p.source)?;
        }
        let mut pads = std::collections::BTreeSet::new();
        for c in &self.pad_contacts {
            if !named(&c.board) || !pin_ok(&c.pin) || !pads.insert((&c.board, &c.pin)) {
                return Err(refuse(format!(
                    "the contact on pad {} of {} is stated twice or not named",
                    c.pin.label(),
                    c.board
                )));
            }
            if !(c.ohms.is_finite() && c.ohms > 0.0) {
                return Err(refuse(format!(
                    "the contact on pad {}: {} Ω is not a contact resistance",
                    c.pin.label(),
                    c.ohms
                )));
            }
            source_text(&c.source)?;
        }
        self.timeline.validate(self)
    }

    pub fn board_copper(&self, board: &str) -> Option<&BoardCopper> {
        self.boards.iter().find(|b| b.board == board)
    }

    pub fn set_board_copper(&mut self, copper: BoardCopper) -> Result<Option<BoardCopper>, Error> {
        let board = copper.board.trim().to_owned();
        let before = self.board_copper(&board).cloned();
        let mut next = self.clone();
        next.boards.retain(|b| b.board != board);
        next.boards.push(BoardCopper {
            board: board.clone(),
            material: copper.material.trim().to_owned(),
            source: source_text(&copper.source)?,
            revision: before.as_ref().map_or(1, |b| b.revision.saturating_add(1)),
            ..copper
        });
        next.boards.sort_by(|a, b| a.board.cmp(&b.board));
        next.validate()?;
        *self = next;
        Ok(before)
    }

    pub fn paths_of(&self, board: &str, net: &str) -> Vec<&PathEstimate> {
        self.paths
            .iter()
            .filter(|p| p.board == board && p.net == net)
            .collect()
    }

    pub fn set_path(
        &mut self,
        (board, net): (&str, &str),
        from: Pin,
        to: Pin,
        ohms: f64,
        stated: (Stated, &str),
    ) -> Result<Option<f64>, Error> {
        let same = |p: &PathEstimate| {
            p.board == board
                && ((p.from == from && p.to == to) || (p.from == to && p.to == from))
        };
        let before = self.paths.iter().find(|p| same(p)).map(|p| (p.ohms, p.revision));
        let row = PathEstimate {
            board: board.to_owned(),
            net: net.trim().to_owned(),
            from: from.clone(),
            to: to.clone(),
            ohms,
            basis: stated.0,
            source: source_text(stated.1)?,
            revision: before.map_or(1, |(_, r)| r.saturating_add(1)),
        };
        let mut next = self.clone();
        next.paths.retain(|p| !same(p));
        next.paths.push(row);
        next.paths.sort_by(|a, b| {
            (&a.board, &a.net, &a.from, &a.to).cmp(&(&b.board, &b.net, &b.from, &b.to))
        });
        next.validate()?;
        *self = next;
        Ok(before.map(|(ohms, _)| ohms))
    }

    pub fn replace_paths(&mut self, board: &str, net: &str) -> Result<Vec<PathEstimate>, Error> {
        let (gone, kept): (Vec<PathEstimate>, Vec<PathEstimate>) = self
            .paths
            .iter()
            .cloned()
            .partition(|p| p.board == board && p.net == net);
        if gone.is_empty() {
            return Err(refuse(format!(
                "net {net} of {board} has no estimated path to replace"
            )));
        }
        self.paths = kept;
        Ok(gone)
    }

    pub fn pad_contact(&self, board: &str, pin: &Pin) -> Option<&PadContact> {
        self.pad_contacts
            .iter()
            .find(|c| c.board == board && &c.pin == pin)
    }

    pub fn set_pad_contact(
        &mut self,
        board: &str,
        pin: Pin,
        ohms: f64,
        stated: (Stated, &str),
    ) -> Result<Option<f64>, Error> {
        let before = self.pad_contact(board, &pin).map(|c| (c.ohms, c.revision));
        let row = PadContact {
            board: board.to_owned(),
            pin: pin.clone(),
            ohms,
            basis: stated.0,
            source: source_text(stated.1)?,
            revision: before.map_or(1, |(_, r)| r.saturating_add(1)),
        };
        let mut next = self.clone();
        next.pad_contacts
            .retain(|c| !(c.board == board && c.pin == pin));
        next.pad_contacts.push(row);
        next.pad_contacts
            .sort_by(|a, b| (&a.board, &a.pin).cmp(&(&b.board, &b.pin)));
        next.validate()?;
        *self = next;
        Ok(before.map(|(ohms, _)| ohms))
    }

    pub fn converter(&self, part: &str) -> Option<&Converter> {
        self.converters.iter().find(|c| c.part == part)
    }

    pub fn set_converter(&mut self, converter: Converter) -> Result<&Converter, Error> {
        let part = converter.part.trim().to_owned();
        let revision = self
            .converter(&part)
            .map_or(1, |c| c.revision.saturating_add(1));
        let mut next = self.clone();
        next.converters.retain(|c| c.part != part);
        next.converters.push(Converter {
            part: part.clone(),
            source: source_text(&converter.source)?,
            revision,
            ..converter
        });
        next.converters.sort_by(|a, b| a.part.cmp(&b.part));
        next.validate()?;
        *self = next;
        self.converter(&part)
            .ok_or_else(|| refuse(format!("converter {part} was not kept")))
    }

    pub fn set_source_limits(
        &mut self,
        max_amps: Option<Figure>,
        usable_wh: Option<Figure>,
    ) -> Result<&Supply, Error> {
        let mut next = self.clone();
        let supply = next.supply.as_mut().ok_or_else(|| {
            refuse("no source is stated: state the supply or battery first".to_owned())
        })?;
        if max_amps.is_some() {
            supply.max_amps = max_amps;
        }
        if usable_wh.is_some() {
            supply.usable_wh = usable_wh;
        }
        supply.revision = supply.revision.saturating_add(1);
        next.validate()?;
        *self = next;
        self.supply
            .as_ref()
            .ok_or_else(|| refuse("the source was not kept".to_owned()))
    }

    pub fn set_load_draws(
        &mut self,
        part: &str,
        idle_amps: Option<Figure>,
        startup_amps: Option<Figure>,
    ) -> Result<&Load, Error> {
        let mut next = self.clone();
        let load = next
            .loads
            .iter_mut()
            .find(|l| l.supply.part == part)
            .ok_or_else(|| {
                refuse(format!(
                    "{part} is no stated load: state its pins and demand first"
                ))
            })?;
        if idle_amps.is_some() {
            load.idle_amps = idle_amps;
        }
        if startup_amps.is_some() {
            load.startup_amps = startup_amps;
        }
        load.revision = load.revision.saturating_add(1);
        next.validate()?;
        *self = next;
        self.load_of(part)
            .ok_or_else(|| refuse(format!("load {part} was not kept")))
    }

    pub fn conductor(&self, part: &str) -> Option<&Conductor> {
        self.conductors.iter().find(|c| c.part == part)
    }

    pub fn cables_of(&self, lead: &Pin) -> Vec<&Conductor> {
        self.conductors
            .iter()
            .filter(|c| c.lead.as_ref() == Some(lead))
            .collect()
    }

    pub fn copper_of(&self, board: &str, uuid: &str) -> Option<&CopperOhms> {
        self.copper
            .iter()
            .find(|c| c.board == board && c.uuid == uuid)
    }

    pub fn set_conductor(
        &mut self,
        part: &str,
        kind: ConductorKind,
        lead: Option<Pin>,
        ohms: f64,
        stated: (Stated, &str),
    ) -> Result<Option<f64>, Error> {
        let part = part.trim();
        let before = self.conductor(part).map(|c| (c.ohms, c.revision));
        let row = Conductor {
            part: part.to_owned(),
            kind,
            lead,
            ohms,
            basis: stated.0,
            source: source_text(stated.1)?,
            revision: before.map_or(1, |(_, r)| r.saturating_add(1)),
        };
        let mut next = self.clone();
        next.conductors.retain(|c| c.part != part);
        next.conductors.push(row);
        next.conductors.sort_by(|a, b| a.part.cmp(&b.part));
        next.validate()?;
        *self = next;
        Ok(before.map(|(ohms, _)| ohms))
    }

    pub fn set_copper(
        &mut self,
        board: &str,
        uuid: &str,
        ohms: f64,
        stated: (Stated, &str),
    ) -> Result<Option<f64>, Error> {
        let before = self.copper_of(board, uuid).map(|c| (c.ohms, c.revision));
        let row = CopperOhms {
            board: board.to_owned(),
            uuid: uuid.trim().to_owned(),
            ohms,
            basis: stated.0,
            source: source_text(stated.1)?,
            revision: before.map_or(1, |(_, r)| r.saturating_add(1)),
        };
        let mut next = self.clone();
        next.copper.retain(|c| !(c.board == board && c.uuid == row.uuid));
        next.copper.push(row);
        next.copper
            .sort_by(|a, b| (&a.board, &a.uuid).cmp(&(&b.board, &b.uuid)));
        next.validate()?;
        *self = next;
        Ok(before.map(|(ohms, _)| ohms))
    }

    pub fn contact(&self, hole: &str) -> Option<&ContactOhms> {
        self.contacts.iter().find(|c| c.hole == hole)
    }

    pub fn load_of(&self, part: &str) -> Option<&Load> {
        self.loads.iter().find(|l| l.supply.part == part)
    }

    pub fn set_supply(
        &mut self,
        plus: Pin,
        minus: Pin,
        volts: f64,
        source: &str,
    ) -> Result<&Supply, Error> {
        self.set_source(SourceKind::External, plus, minus, volts, source)
    }

    pub fn set_source(
        &mut self,
        kind: SourceKind,
        plus: Pin,
        minus: Pin,
        volts: f64,
        source: &str,
    ) -> Result<&Supply, Error> {
        let revision = self.supply.as_ref().map_or(1, |s| s.revision.saturating_add(1));
        let (max_amps, usable_wh) = match &self.supply {
            Some(s) if s.kind == kind => (s.max_amps.clone(), s.usable_wh.clone()),
            _ => (None, None),
        };
        let mut next = self.clone();
        next.supply = Some(Supply {
            plus,
            minus,
            volts,
            source: source_text(source)?,
            revision,
            kind,
            max_amps,
            usable_wh,
        });
        next.validate()?;
        *self = next;
        self.supply
            .as_ref()
            .ok_or_else(|| refuse("the supply was not kept".to_owned()))
    }

    pub fn set_contact(
        &mut self,
        hole: &str,
        ohms: f64,
        basis: Stated,
        source: &str,
    ) -> Result<Option<f64>, Error> {
        let hole = hole.trim();
        let before = self.contact(hole).map(|c| (c.ohms, c.revision));
        let row = ContactOhms {
            hole: hole.to_owned(),
            ohms,
            basis,
            source: source_text(source)?,
            revision: before.map_or(1, |(_, r)| r.saturating_add(1)),
        };
        let mut next = self.clone();
        next.contacts.retain(|c| c.hole != hole);
        next.contacts.push(row);
        next.contacts.sort_by(|a, b| a.hole.cmp(&b.hole));
        next.validate()?;
        *self = next;
        Ok(before.map(|(ohms, _)| ohms))
    }

    pub fn declare_load(
        &mut self,
        supply: Pin,
        ret: Pin,
        amps: f64,
        min_volts: Option<f64>,
        source: &str,
    ) -> Result<&Load, Error> {
        let part = supply.part.clone();
        let before = self.load_of(&part);
        let revision = before.map_or(1, |l| l.revision.saturating_add(1));
        let idle_amps = before.and_then(|l| l.idle_amps.clone());
        let startup_amps = before.and_then(|l| l.startup_amps.clone());
        let mut next = self.clone();
        next.loads.retain(|l| l.supply.part != part);
        next.loads.push(Load {
            supply,
            ret,
            amps,
            min_volts,
            source: source_text(source)?,
            revision,
            idle_amps,
            startup_amps,
        });
        next.loads.sort_by(|a, b| a.supply.part.cmp(&b.supply.part));
        next.validate()?;
        *self = next;
        self.load_of(&part)
            .ok_or_else(|| refuse(format!("load {part} was not kept")))
    }
}

pub static BENCH_POWER: Family = Family {
    id: "bench-power",
    directory: "bench/",
    extensions: &["power.json"],
    role: Role::Source,
    operations: &[
        "read",
        "set-supply",
        "set-contact-resistance",
        "declare-load",
        "set-conductor-resistance",
        "replace-copper-estimate",
        "set-source-limits",
        "state-converter",
        "set-load-draws",
        "set-board-copper",
        "state-estimated-path",
        "replace-estimated-path",
        "set-pad-contact",
        "state-phase",
        "remove-phase",
        "state-load-range",
        "state-capacity-range",
        "state-degraded-pack",
    ],
};

pub struct BenchPower;

impl SourceHandler for BenchPower {
    fn family(&self) -> &'static Family {
        &BENCH_POWER
    }

    fn validate(&self, _path: &str, bytes: &[u8]) -> Result<(), Error> {
        PowerRecord::read(Some(bytes)).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let object = ObjectRef::new(project.clone(), Vec::new(), Discipline::Bench, key.clone())?;
        if !matches!(key, ObjectKey::Source { .. }) {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "the bench power record resolves itself".to_owned(),
            });
        }
        PowerRecord::read(Some(bytes))?;
        Ok(Resolved {
            object,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match PowerRecord::read(Some(bytes)) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}
