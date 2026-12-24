use std::fmt;

use lince_scene::Pid;
use lince_scene::ids::{RevisionId as SceneRevisionId, SlotId};

use crate::{Error, ProjectId, RevisionId};

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectRef {
    pub project: ProjectId,
    pub occurrence: Vec<SlotId>,
    pub discipline: Discipline,
    pub key: ObjectKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Discipline {
    Requirements,
    Assembly,
    Mechanical,
    Materials,
    Electronics,
    Bench,
    Firmware,
    Logic,
    Experiments,
    Evidence,
    Release,
}

pub const DISCIPLINES: [Discipline; 11] = [
    Discipline::Requirements,
    Discipline::Assembly,
    Discipline::Mechanical,
    Discipline::Materials,
    Discipline::Electronics,
    Discipline::Bench,
    Discipline::Firmware,
    Discipline::Logic,
    Discipline::Experiments,
    Discipline::Evidence,
    Discipline::Release,
];

pub fn directory(d: Discipline) -> &'static str {
    match d {
        Discipline::Requirements => "requirements/",
        Discipline::Assembly => "assembly/",
        Discipline::Mechanical => "mechanical/",
        Discipline::Materials => "materials/",
        Discipline::Electronics => "electronics/",
        Discipline::Bench => "bench/",
        Discipline::Firmware => "firmware/",
        Discipline::Logic => "logic/",
        Discipline::Experiments => "experiments/",
        Discipline::Evidence => "evidence/",
        Discipline::Release => "release/",
    }
}

pub fn discipline_of(path: &str) -> Option<Discipline> {
    DISCIPLINES
        .into_iter()
        .find(|d| path.starts_with(directory(*d)))
}

impl Discipline {
    pub fn id(self) -> &'static str {
        directory(self).trim_end_matches('/')
    }

    pub fn from_id(id: &str) -> Option<Discipline> {
        DISCIPLINES.into_iter().find(|d| d.id() == id)
    }
}

impl fmt::Display for Discipline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ObjectKey {
    SheetPin {
        sheet_path: String,
        symbol: String,
        pin: String,
    },
    BoardPad {
        board: String,
        footprint: String,
        pad: String,
    },
    Contact {
        hole: String,
    },
    Conductor {
        part: String,
    },
    Copper {
        board: String,
        uuid: String,
    },
    Definition(SceneRevisionId),
    Placement(SlotId),
    Unit {
        serial: String,
    },
    Port {
        occurrence: String,
        port: String,
    },
    Source {
        path: String,
    },
    Experiment {
        id: String,
    },
    Result {
        experiment: String,
        digest: String,
    },
    Dependency {
        id: String,
    },
    Criterion {
        requirement: String,
        criterion: String,
    },
}

impl ObjectKey {
    pub fn is_identity(&self) -> bool {
        true
    }

    pub fn kind(&self) -> &'static str {
        match self {
            ObjectKey::SheetPin { .. } => "sheet-pin",
            ObjectKey::BoardPad { .. } => "board-pad",
            ObjectKey::Contact { .. } => "contact",
            ObjectKey::Conductor { .. } => "conductor",
            ObjectKey::Copper { .. } => "copper",
            ObjectKey::Definition(_) => "definition",
            ObjectKey::Placement(_) => "placement",
            ObjectKey::Unit { .. } => "unit",
            ObjectKey::Port { .. } => "port",
            ObjectKey::Source { .. } => "source",
            ObjectKey::Experiment { .. } => "experiment",
            ObjectKey::Result { .. } => "result",
            ObjectKey::Dependency { .. } => "dependency",
            ObjectKey::Criterion { .. } => "criterion",
        }
    }

    pub fn components(&self) -> Vec<(&'static str, String)> {
        match self {
            ObjectKey::SheetPin {
                sheet_path,
                symbol,
                pin,
            } => vec![
                ("sheet_path", sheet_path.clone()),
                ("symbol", symbol.clone()),
                ("pin", pin.clone()),
            ],
            ObjectKey::BoardPad {
                board,
                footprint,
                pad,
            } => vec![
                ("board", board.clone()),
                ("footprint", footprint.clone()),
                ("pad", pad.clone()),
            ],
            ObjectKey::Contact { hole } => vec![("hole", hole.clone())],
            ObjectKey::Conductor { part } => vec![("part", part.clone())],
            ObjectKey::Copper { board, uuid } => {
                vec![("board", board.clone()), ("uuid", uuid.clone())]
            }
            ObjectKey::Definition(revision) => vec![("definition", revision.to_string())],
            ObjectKey::Placement(slot) => vec![("placement", slot.to_string())],
            ObjectKey::Unit { serial } => vec![("serial", serial.clone())],
            ObjectKey::Port { occurrence, port } => {
                vec![("occurrence", occurrence.clone()), ("port", port.clone())]
            }
            ObjectKey::Source { path } => vec![("path", path.clone())],
            ObjectKey::Experiment { id } => vec![("id", id.clone())],
            ObjectKey::Result { experiment, digest } => vec![
                ("experiment", experiment.clone()),
                ("digest", digest.clone()),
            ],
            ObjectKey::Dependency { id } => vec![("id", id.clone())],
            ObjectKey::Criterion {
                requirement,
                criterion,
            } => vec![
                ("requirement", requirement.clone()),
                ("criterion", criterion.clone()),
            ],
        }
    }

    fn nil_component(&self) -> Option<&'static str> {
        match self {
            ObjectKey::Definition(revision) if revision.is_nil() => Some("definition"),
            ObjectKey::Placement(slot) if slot.is_nil() => Some("placement"),
            _ => None,
        }
    }
}

impl fmt::Display for ObjectKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.kind())?;
        let mut first = true;
        for (_, value) in self.components() {
            f.write_str(if first { "(" } else { ", " })?;
            first = false;
            f.write_str(&value)?;
        }
        if !first {
            f.write_str(")")?;
        }
        Ok(())
    }
}

impl ObjectRef {
    pub fn new(
        project: ProjectId,
        occurrence: Vec<SlotId>,
        discipline: Discipline,
        key: ObjectKey,
    ) -> Result<ObjectRef, Error> {
        if project.0.trim().is_empty() {
            return Err(Error::Refused("the project identity is empty".to_owned()));
        }
        if let Some(index) = occurrence.iter().position(|slot| slot.is_nil()) {
            return Err(Error::Refused(format!(
                "occurrence slot {index} of the path is nil"
            )));
        }
        if let Some(field) = key.nil_component() {
            return Err(Error::Refused(format!(
                "the {field} identity of a {} reference is nil",
                key.kind()
            )));
        }
        for (field, value) in key.components() {
            if value.trim().is_empty() {
                return Err(Error::Refused(format!(
                    "the {field} of a {} reference is empty; a label, screen coordinate or array \
                     offset cannot identify a part",
                    key.kind()
                )));
            }
        }
        Ok(ObjectRef {
            project,
            occurrence,
            discipline,
            key,
        })
    }

    pub fn source(project: &ProjectId, path: &str) -> Result<ObjectRef, Error> {
        let discipline = discipline_of(path).ok_or_else(|| {
            Error::Refused(format!(
                "{path} is not under one of the eleven version 1 directories"
            ))
        })?;
        ObjectRef::new(
            project.clone(),
            Vec::new(),
            discipline,
            ObjectKey::Source {
                path: path.to_owned(),
            },
        )
    }

    pub fn result(project: &ProjectId, experiment: &str, digest: &str) -> Result<ObjectRef, Error> {
        ObjectRef::new(
            project.clone(),
            Vec::new(),
            Discipline::Experiments,
            ObjectKey::Result {
                experiment: experiment.to_owned(),
                digest: digest.to_owned(),
            },
        )
    }

    pub fn path(&self) -> Option<&str> {
        match &self.key {
            ObjectKey::Source { path } => Some(path.as_str()),
            _ => None,
        }
    }

    pub fn occurrence_path(&self) -> String {
        self.occurrence
            .iter()
            .map(|slot| slot.to_string())
            .collect::<Vec<_>>()
            .join("/")
    }

    pub fn label(&self) -> String {
        let mut out = format!("{}:{}", self.project, self.discipline);
        if !self.occurrence.is_empty() {
            out.push('@');
            out.push_str(&self.occurrence_path());
        }
        out.push('/');
        out.push_str(&self.key.to_string());
        out
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from(TEXT_VERSION);
        for field in [
            escape(&self.project.0),
            escape(&self.occurrence_path()),
            escape(self.discipline.id()),
            escape(self.key.kind()),
        ] {
            out.push(FIELD);
            out.push_str(&field);
        }
        for (_, value) in self.key.components() {
            out.push(FIELD);
            out.push_str(&escape(&value));
        }
        out
    }

    pub fn from_text(text: &str) -> Result<ObjectRef, Error> {
        let fields: Vec<&str> = text.split(FIELD).collect();
        let [
            version,
            project,
            occurrence,
            discipline,
            kind,
            components @ ..,
        ] = fields.as_slice()
        else {
            return Err(Error::Refused(format!(
                "a reference reads \
                 `{TEXT_VERSION}|<project>|<occurrence>|<discipline>|<kind>|<key components>`; \
                 this line carries {} of those five leading fields",
                fields.len()
            )));
        };
        if *version != TEXT_VERSION {
            return Err(Error::Refused(format!(
                "the text form version is {version:?}, which this reader does not know; it reads \
                 {TEXT_VERSION:?}"
            )));
        }
        let project = ProjectId(unescape("project", project)?);
        let occurrence = occurrence_from_text(occurrence)?;
        let named = unescape("discipline", discipline)?;
        let discipline = Discipline::from_id(&named).ok_or_else(|| {
            Error::Refused(format!(
                "the discipline of a reference is {named:?}, which is not one of the eleven"
            ))
        })?;
        let key = key_from_text(&unescape("kind", kind)?, components)?;
        ObjectRef::new(project, occurrence, discipline, key)
    }
}

const TEXT_VERSION: &str = "ref1";

const FIELD: char = '|';

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '|' => out.push_str("%7C"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape(field: &str, text: &str) -> Result<String, Error> {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'%' {
            out.push(bytes[at]);
            at += 1;
            continue;
        }
        let digits = bytes.get(at + 1..at + 3).ok_or_else(|| {
            Error::Refused(format!(
                "the {field} of a reference ends in a half-written escape"
            ))
        })?;
        let (Some(high), Some(low)) = (hex(digits[0]), hex(digits[1])) else {
            return Err(Error::Refused(format!(
                "the {field} of a reference carries the escape `%{}`, which is not two hex digits",
                String::from_utf8_lossy(digits)
            )));
        };
        out.push(high << 4 | low);
        at += 3;
    }
    String::from_utf8(out).map_err(|_| {
        Error::Refused(format!(
            "the {field} of a reference is not UTF-8 once its escapes are read"
        ))
    })
}

fn hex(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

fn occurrence_from_text(text: &str) -> Result<Vec<SlotId>, Error> {
    let text = unescape("occurrence path", text)?;
    if text.is_empty() {
        return Ok(Vec::new());
    }
    text.split('/')
        .enumerate()
        .map(|(index, part)| {
            Ok(SlotId(parse_pid(
                &format!("occurrence slot {index}"),
                part,
            )?))
        })
        .collect()
}

pub(crate) fn parse_pid(field: &str, text: &str) -> Result<Pid, Error> {
    const WIDTHS: [usize; 5] = [8, 4, 4, 4, 12];
    let refuse = || {
        Error::Refused(format!(
            "the {field} of a reference is {text:?}, not a scene id of the form \
             00000000-0000-0000-0000-000000000000"
        ))
    };
    let groups: Vec<&str> = text.split('-').collect();
    if groups.len() != WIDTHS.len() {
        return Err(refuse());
    }
    let mut value: u128 = 0;
    for (group, width) in groups.iter().zip(WIDTHS) {
        if group.len() != width
            || !group
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(refuse());
        }
        value = value << (width * 4) | u128::from_str_radix(group, 16).map_err(|_| refuse())?;
    }
    Ok(Pid(value))
}

fn key_from_text(kind: &str, components: &[&str]) -> Result<ObjectKey, Error> {
    match kind {
        "sheet-pin" => {
            let [sheet_path, symbol, pin] =
                key_fields(kind, &["sheet_path", "symbol", "pin"], components)?;
            Ok(ObjectKey::SheetPin {
                sheet_path,
                symbol,
                pin,
            })
        }
        "board-pad" => {
            let [board, footprint, pad] =
                key_fields(kind, &["board", "footprint", "pad"], components)?;
            Ok(ObjectKey::BoardPad {
                board,
                footprint,
                pad,
            })
        }
        "contact" => {
            let [hole] = key_fields(kind, &["hole"], components)?;
            Ok(ObjectKey::Contact { hole })
        }
        "conductor" => {
            let [part] = key_fields(kind, &["part"], components)?;
            Ok(ObjectKey::Conductor { part })
        }
        "copper" => {
            let [board, uuid] = key_fields(kind, &["board", "uuid"], components)?;
            Ok(ObjectKey::Copper { board, uuid })
        }
        "definition" => {
            let [revision] = key_fields(kind, &["definition"], components)?;
            Ok(ObjectKey::Definition(SceneRevisionId(parse_pid(
                "definition",
                &revision,
            )?)))
        }
        "placement" => {
            let [slot] = key_fields(kind, &["placement"], components)?;
            Ok(ObjectKey::Placement(SlotId(parse_pid("placement", &slot)?)))
        }
        "unit" => {
            let [serial] = key_fields(kind, &["serial"], components)?;
            Ok(ObjectKey::Unit { serial })
        }
        "port" => {
            let [occurrence, port] = key_fields(kind, &["occurrence", "port"], components)?;
            Ok(ObjectKey::Port { occurrence, port })
        }
        "source" => {
            let [path] = key_fields(kind, &["path"], components)?;
            Ok(ObjectKey::Source { path })
        }
        "experiment" => {
            let [id] = key_fields(kind, &["id"], components)?;
            Ok(ObjectKey::Experiment { id })
        }
        "result" => {
            let [experiment, digest] = key_fields(kind, &["experiment", "digest"], components)?;
            Ok(ObjectKey::Result { experiment, digest })
        }
        "dependency" => {
            let [id] = key_fields(kind, &["id"], components)?;
            Ok(ObjectKey::Dependency { id })
        }
        "criterion" => {
            let [requirement, criterion] =
                key_fields(kind, &["requirement", "criterion"], components)?;
            Ok(ObjectKey::Criterion {
                requirement,
                criterion,
            })
        }
        other => Err(Error::Refused(format!(
            "the key of a reference is a {other:?}, which is not a kind this version names"
        ))),
    }
}

fn key_fields<const N: usize>(
    kind: &str,
    names: &[&str; N],
    components: &[&str],
) -> Result<[String; N], Error> {
    if components.len() != N {
        return Err(Error::Refused(format!(
            "a {kind} reference has the key fields {}; this line carries {} of them",
            names.join(", "),
            components.len()
        )));
    }
    let mut out = [const { String::new() }; N];
    for (index, (name, raw)) in names.iter().zip(components).enumerate() {
        out[index] = unescape(name, raw)?;
    }
    Ok(out)
}

impl fmt::Display for ObjectRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_text())
    }
}

impl std::str::FromStr for ObjectRef {
    type Err = Error;

    fn from_str(text: &str) -> Result<ObjectRef, Error> {
        ObjectRef::from_text(text)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub object: ObjectRef,
    pub revision: Option<RevisionId>,
    pub kind: &'static str,
    pub value: Option<Quantity>,
    pub links: Vec<Link>,
}

impl Resolved {
    pub fn missing(&self) -> Vec<&Link> {
        self.links
            .iter()
            .filter(|link| matches!(link, Link::Missing { .. }))
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quantity {
    pub value: f64,
    pub unit: String,
    pub text: String,
}

impl Quantity {
    pub fn new(value: f64, unit: &str) -> Quantity {
        Quantity {
            value,
            unit: unit.to_owned(),
            text: format!("{value} {unit}"),
        }
    }

    pub fn displayed(value: f64, unit: &str, text: &str) -> Quantity {
        Quantity {
            value,
            unit: unit.to_owned(),
            text: text.to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    To {
        relation: &'static str,
        object: ObjectRef,
    },
    Missing {
        relation: &'static str,
        reason: String,
        editor: &'static str,
    },
}

impl Link {
    pub fn relation(&self) -> &'static str {
        match self {
            Link::To { relation, .. } | Link::Missing { relation, .. } => relation,
        }
    }
}
