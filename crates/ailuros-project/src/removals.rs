//! `assembly/removals.json`: the removal steps of the assembly, as the versioned UTF-8 JSON source
//! `ailuros.removals/1` (05).
//!
//! A removal names the occurrence that leaves and the straight steps it leaves along, in order.
//! The assembly's mates and where they place every occurrence travel in `assembly/scene.json`
//! ([`crate::scene`]); this file holds only the path out, so a check of it is repeated against
//! the design as it stands each time, never against a pose copied here. No mesh travels here
//! either: a view derives what it draws from the parts' own sources.
//!
//! **The format, version 1.** One object:
//!
//! | key | value |
//! | --- | --- |
//! | `schema` | `"ailuros.removals/1"` |
//! | `removals` | by `name` ascending: `name` (1 to 64 bytes, unique), `placement` (the scene id of the assembly's placement), `moving` (the slot path of the leaving occurrence below it, 1 to 16 ids), `steps` |
//!
//! A step is `{ "along": [3 decimals], "distance_mm": decimal }`: a direction in the assembly's
//! frame, any length but not zero, and how far along it the occurrence moves, above 0 and at most
//! [`MAX_DISTANCE_MM`]. A removal holds 1 to [`MAX_STEPS`] steps. Decimals are exact strings, as
//! typed. A reader refuses an unknown key and a newer schema by name, so a later version is
//! preserved untouched rather than half read.

use lince_ailuros_package::manifest::Role;
use serde_json::{Map, Value, json};

use lince_scene::doc::{Decimal, SlotPath};
use lince_scene::ids::SlotId;

use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId};

/// The schema version 1 declares.
pub const SCHEMA: &str = "ailuros.removals/1";
/// Where the removal steps travel in a package.
pub const PATH: &str = "assembly/removals.json";
/// The most removals one file holds.
pub const MAX_REMOVALS: usize = 64;
/// The most steps one removal holds.
pub const MAX_STEPS: usize = 16;
/// The farthest one step moves, millimetres.
pub const MAX_DISTANCE_MM: f64 = 100_000.0;
/// The deepest slot path a leaving occurrence has.
const MAX_DEPTH: usize = 16;
/// The longest removal name, bytes.
const MAX_NAME: usize = 64;

/// One straight step: a direction in the assembly's frame and how far, millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub along: [Decimal; 3],
    pub distance_mm: Decimal,
}

impl Step {
    /// The unit direction, or why there is none.
    pub fn direction(&self) -> Result<[f64; 3], Error> {
        let v = self.along.map(Decimal::to_f64);
        let length = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        if !length.is_finite() || length <= 0.0 {
            return Err(Error::Refused(
                "a removal step runs along a direction that is not zero".to_owned(),
            ));
        }
        Ok(v.map(|x| x / length))
    }
}

/// The ordered steps one occurrence leaves the assembly by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    pub name: String,
    /// The assembly's placement.
    pub placement: SlotId,
    /// The leaving occurrence, below that placement.
    pub moving: SlotPath,
    pub steps: Vec<Step>,
}

/// Every removal of the project, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removals {
    pub removals: Vec<Removal>,
}

impl Removals {
    /// The removals `bytes` hold, or none when the project has no file yet.
    pub fn read_or_empty(bytes: Option<&[u8]>) -> Result<Removals, Error> {
        match bytes {
            Some(bytes) => read(bytes),
            None => Ok(Removals::default()),
        }
    }

    /// The removal named `name`.
    pub fn get(&self, name: &str) -> Option<&Removal> {
        self.removals.iter().find(|r| r.name == name)
    }

    /// `removal` kept under its name, replacing one of the same name; checked whole.
    pub fn put(&mut self, removal: Removal) -> Result<(), Error> {
        check(&removal, "the removal")?;
        match self.removals.iter_mut().find(|r| r.name == removal.name) {
            Some(held) => *held = removal,
            None => {
                if self.removals.len() >= MAX_REMOVALS {
                    return Err(Error::Refused(format!(
                        "{PATH} holds at most {MAX_REMOVALS} removals"
                    )));
                }
                self.removals.push(removal);
            }
        }
        self.removals.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(())
    }

    /// The bytes of `assembly/removals.json`.
    pub fn write(&self) -> Result<Vec<u8>, Error> {
        let mut sorted = self.removals.clone();
        sorted.sort_by(|a, b| a.name.cmp(&b.name));
        for (i, r) in sorted.iter().enumerate() {
            check(r, &format!("removals[{i}]"))?;
            if i > 0 && sorted[i - 1].name == r.name {
                return Err(bad(&format!("removals[{i}]"), format!("repeats the name {:?}", r.name)));
            }
        }
        let removals: Vec<Value> = sorted
            .iter()
            .map(|r| {
                json!({
                    "name": r.name,
                    "placement": r.placement.to_string(),
                    "moving": r.moving.iter().map(ToString::to_string).collect::<Vec<_>>(),
                    "steps": r.steps.iter().map(|s| json!({
                        "along": s.along.map(|d| d.to_string()),
                        "distance_mm": s.distance_mm.to_string(),
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let mut text = serde_json::to_string_pretty(&json!({
            "schema": SCHEMA,
            "removals": removals,
        }))
        .map_err(|why| Error::Refused(format!("{PATH} could not be written: {why}")))?;
        text.push('\n');
        Ok(text.into_bytes())
    }
}

/// The removals `assembly/removals.json` holds, validated whole. Every refusal names the key.
pub fn read(bytes: &[u8]) -> Result<Removals, Error> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|why| bad("the file", format!("is not JSON: {why}")))?;
    let top = object(&value, "the file")?;
    match top.get("schema").and_then(Value::as_str) {
        Some(SCHEMA) => {}
        Some(other) => {
            return Err(Error::Unsupported {
                what: PATH.to_owned(),
                reason: format!(
                    "it declares {other:?}; this build reads {SCHEMA} only and keeps a newer file \
                     exactly as it arrived"
                ),
            });
        }
        None => return Err(bad("schema", "is missing".to_owned())),
    }
    only(top, "the file", &["schema", "removals"])?;
    let all = list(field(top, "removals")?, "removals")?;
    if all.len() > MAX_REMOVALS {
        return Err(bad("removals", format!("holds more than {MAX_REMOVALS}")));
    }
    let mut out = Removals::default();
    for (i, one) in all.iter().enumerate() {
        let at = format!("removals[{i}]");
        let o = object(one, &at)?;
        only(o, &at, &["name", "placement", "moving", "steps"])?;
        let name = field(o, "name")?
            .as_str()
            .ok_or_else(|| bad(&format!("{at}.name"), "is not text".to_owned()))?
            .to_owned();
        let moving = list(field(o, "moving")?, &format!("{at}.moving"))?
            .iter()
            .enumerate()
            .map(|(k, v)| slot(v, &format!("{at}.moving[{k}]")))
            .collect::<Result<Vec<_>, _>>()?;
        let mut steps = Vec::new();
        for (k, s) in list(field(o, "steps")?, &format!("{at}.steps"))?
            .iter()
            .enumerate()
        {
            let s_at = format!("{at}.steps[{k}]");
            let so = object(s, &s_at)?;
            only(so, &s_at, &["along", "distance_mm"])?;
            let along_at = format!("{s_at}.along");
            let along = list(field(so, "along")?, &along_at)?;
            let [x, y, z] = along else {
                return Err(bad(&along_at, format!("holds {} values, not 3", along.len())));
            };
            steps.push(Step {
                along: [
                    decimal(x, &format!("{along_at}[0]"))?,
                    decimal(y, &format!("{along_at}[1]"))?,
                    decimal(z, &format!("{along_at}[2]"))?,
                ],
                distance_mm: decimal(field(so, "distance_mm")?, &format!("{s_at}.distance_mm"))?,
            });
        }
        let removal = Removal {
            name,
            placement: slot(field(o, "placement")?, &format!("{at}.placement"))?,
            moving,
            steps,
        };
        check(&removal, &at)?;
        if let Some(last) = out.removals.last()
            && last.name >= removal.name
        {
            return Err(bad(
                &at,
                format!("is {:?}: removals are unique and by name ascending", removal.name),
            ));
        }
        out.removals.push(removal);
    }
    Ok(out)
}

/// What every removal must be, wherever it comes from.
fn check(r: &Removal, at: &str) -> Result<(), Error> {
    if r.name.is_empty()
        || r.name.len() > MAX_NAME
        || r.name.trim() != r.name
        || r.name.chars().any(char::is_control)
    {
        return Err(bad(
            &format!("{at}.name"),
            format!("is {:?}: a name is 1 to {MAX_NAME} bytes, trimmed", r.name),
        ));
    }
    if r.placement.is_nil() {
        return Err(bad(&format!("{at}.placement"), "names no placement".to_owned()));
    }
    if r.moving.is_empty() || r.moving.len() > MAX_DEPTH || r.moving.iter().any(|s| s.is_nil()) {
        return Err(bad(
            &format!("{at}.moving"),
            format!("names 1 to {MAX_DEPTH} slots below the placement"),
        ));
    }
    if r.steps.is_empty() || r.steps.len() > MAX_STEPS {
        return Err(bad(
            &format!("{at}.steps"),
            format!("holds 1 to {MAX_STEPS} steps"),
        ));
    }
    for (k, s) in r.steps.iter().enumerate() {
        let s_at = format!("{at}.steps[{k}]");
        s.direction()
            .map_err(|_| bad(&format!("{s_at}.along"), "is the zero direction".to_owned()))?;
        let d = s.distance_mm.to_f64();
        if d.is_nan() || d <= 0.0 || d > MAX_DISTANCE_MM {
            return Err(bad(
                &format!("{s_at}.distance_mm"),
                format!("is {}: a step runs above 0 and at most {MAX_DISTANCE_MM} mm", s.distance_mm),
            ));
        }
    }
    Ok(())
}

fn slot(value: &Value, at: &str) -> Result<SlotId, Error> {
    let text = value
        .as_str()
        .ok_or_else(|| bad(at, "is not a scene id".to_owned()))?;
    crate::objects::parse_pid(at, text).map(SlotId)
}

fn decimal(value: &Value, at: &str) -> Result<Decimal, Error> {
    let text = value
        .as_str()
        .ok_or_else(|| bad(at, "is not a decimal string".to_owned()))?;
    crate::scene::parse_decimal(text)
        .ok_or_else(|| bad(at, format!("is {text:?}, not an exact decimal")))
}

fn list<'a>(value: &'a Value, at: &str) -> Result<&'a [Value], Error> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| bad(at, "is not a list".to_owned()))
}

fn object<'a>(value: &'a Value, at: &str) -> Result<&'a Map<String, Value>, Error> {
    value
        .as_object()
        .ok_or_else(|| bad(at, "is not an object".to_owned()))
}

fn field<'a>(o: &'a Map<String, Value>, key: &str) -> Result<&'a Value, Error> {
    o.get(key).ok_or_else(|| bad(key, "is missing".to_owned()))
}

/// Refuses a key this version does not know: a later version's field is never silently dropped.
fn only(o: &Map<String, Value>, at: &str, known: &[&str]) -> Result<(), Error> {
    match o.keys().find(|key| !known.contains(&key.as_str())) {
        Some(key) => Err(bad(
            at,
            format!("holds {key:?}, which {SCHEMA} does not define"),
        )),
        None => Ok(()),
    }
}

fn bad(at: &str, why: String) -> Error {
    Error::Unsupported {
        what: PATH.to_owned(),
        reason: format!("{at} {why}"),
    }
}

/// The source family of `assembly/removals.json`.
pub static FAMILY: Family = Family {
    id: "assembly-removals",
    directory: "assembly/",
    extensions: &["/removals.json"],
    role: Role::Source,
    operations: &["read", "save-removal"],
};

/// `assembly/removals.json`, read through [`read`]: writable only when it reads whole as version
/// 1, so a newer or broken file is preserved exactly and never half rewritten.
pub struct RemovalsSource;

impl SourceHandler for RemovalsSource {
    fn family(&self) -> &'static Family {
        &FAMILY
    }

    fn validate(&self, _path: &str, bytes: &[u8]) -> Result<(), Error> {
        read(bytes).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let ObjectKey::Source { .. } = key else {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "the removal steps resolve as the file itself only".to_owned(),
            });
        };
        read(bytes)?;
        Ok(Resolved {
            object: ObjectRef::new(
                project.clone(),
                Vec::new(),
                Discipline::Assembly,
                key.clone(),
            )?,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match read(bytes) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}
