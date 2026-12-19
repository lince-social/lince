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
//!
//! **Version 2** (05, "Describe the fasteners, latch travel, keys, contact surfaces and tools at
//! each connection. Record insertion direction, allowable play and the ordered steps to release a
//! part. Check the path of the tool, fingers, plug and leaving part at each step."). A removal may
//! also hold `release` ([`Release`]): the connection it undoes — `insertion` (the direction the
//! part went in), `play_mm` (the play allowed there), `fasteners` (`name`, `kind`, the `tool` that
//! turns it), `latches` (`name`, `travel_mm`), `keys` and `contacts` (text), `tools` (`name`,
//! `size_mm`: the envelope the tool sweeps, x, y, z) — and its `steps` in order, each an `act`:
//!
//! | `act` | keys | moves |
//! | --- | --- | --- |
//! | `tool` | `fastener`, `at`, `along`, `distance_mm` | the fastener's tool, its tip reaching `at` along `along` over `distance_mm` |
//! | `fingers` | `latch` (or null), `at`, `along`, `distance_mm`, `size_mm` | fingers of that envelope reaching `at`, then pressing the latch by its travel |
//! | `plug` | `plug` (slot path), `along`, `distance_mm` | that occurrence pulled out |
//! | `part` | none | the leaving occurrence along the removal's `steps` |
//!
//! The order is checked whole ([`Release::check`]): the part leaves last and once, and only after
//! every fastener has been undone and every latch pressed, each once, by a tool or fingers the
//! connection names. A file whose removals hold no `release` is written as version 1, byte for
//! byte as before; version 1 refuses `release`.

use lince_ailuros_package::manifest::Role;
use serde_json::{Map, Value, json};

use lince_scene::doc::{Decimal, SlotPath};
use lince_scene::ids::SlotId;

use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId};

/// The schema version 1 declares.
pub const SCHEMA: &str = "ailuros.removals/1";
/// The schema version 2 declares: version 1 and each removal's `release`.
pub const SCHEMA_2: &str = "ailuros.removals/2";
/// The most fasteners, latches, keys, contacts, tools or release steps one connection holds.
pub const MAX_RELEASE: usize = 32;
/// The decimal zero.
const ZERO: Decimal = Decimal {
    mantissa: 0,
    scale: 0,
};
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
    /// The connection the removal undoes and its release steps, in order (version 2).
    pub release: Option<Release>,
}

/// A fastener at the connection and the tool that undoes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fastener {
    pub name: String,
    /// What it is: `M3 × 8 socket cap screw`.
    pub kind: String,
    /// The name of the tool, one of the connection's `tools`.
    pub tool: String,
}

/// A latch and how far it must be pressed to release, millimetres.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Latch {
    pub name: String,
    pub travel_mm: Decimal,
}

/// A tool and the envelope it sweeps, x, y and z millimetres in the assembly's frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    pub name: String,
    pub size_mm: [Decimal; 3],
}

/// One release step: what moves, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// The fastener's tool reaches `at` (its tip) along `along` over `distance_mm`.
    Tool {
        fastener: String,
        at: [Decimal; 3],
        along: [Decimal; 3],
        distance_mm: Decimal,
    },
    /// Fingers of envelope `size_mm` reach `at` along `along` over `distance_mm`, then press
    /// `latch`, when one is named, by its travel.
    Fingers {
        latch: Option<String>,
        at: [Decimal; 3],
        along: [Decimal; 3],
        distance_mm: Decimal,
        size_mm: [Decimal; 3],
    },
    /// The plug occurrence `plug` is pulled `distance_mm` along `along`.
    Plug {
        plug: SlotPath,
        along: [Decimal; 3],
        distance_mm: Decimal,
    },
    /// The leaving occurrence leaves along the removal's steps.
    Part,
}

impl Act {
    pub fn word(&self) -> &'static str {
        match self {
            Act::Tool { .. } => "tool",
            Act::Fingers { .. } => "fingers",
            Act::Plug { .. } => "plug",
            Act::Part => "part",
        }
    }
}

/// The connection a removal undoes and the ordered steps that release the part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// The direction the part went in, in the assembly's frame.
    pub insertion: [Decimal; 3],
    /// The play allowed at the connection, millimetres.
    pub play_mm: Decimal,
    pub fasteners: Vec<Fastener>,
    pub latches: Vec<Latch>,
    pub keys: Vec<String>,
    /// The contact surfaces of the connection, as named.
    pub contacts: Vec<String>,
    pub tools: Vec<Tool>,
    pub steps: Vec<Act>,
}

fn unit(v: [Decimal; 3]) -> Option<[f64; 3]> {
    let v = v.map(Decimal::to_f64);
    let length = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    (length.is_finite() && length > 0.0).then(|| v.map(|x| x / length))
}

fn positive(d: Decimal) -> bool {
    let v = d.to_f64();
    v.is_finite() && v > 0.0 && v <= MAX_DISTANCE_MM
}

fn named(what: &str, name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_NAME || name.trim() != name || name.chars().any(char::is_control) {
        return Err(format!("{what} {name:?} needs a name of 1 to {MAX_NAME} bytes, trimmed"));
    }
    Ok(())
}

impl Release {
    /// The tool that undoes `fastener`.
    pub fn tool_of(&self, fastener: &str) -> Option<&Tool> {
        let f = self.fasteners.iter().find(|f| f.name == fastener)?;
        self.tools.iter().find(|t| t.name == f.tool)
    }

    /// The latch named `name`.
    pub fn latch(&self, name: &str) -> Option<&Latch> {
        self.latches.iter().find(|l| l.name == name)
    }

    /// Everything the connection and its order must be, or the first thing that is not, by name.
    pub fn check(&self) -> Result<(), String> {
        unit(self.insertion).ok_or("the insertion direction is zero")?;
        let play = self.play_mm.to_f64();
        if !(play.is_finite() && (0.0..=MAX_DISTANCE_MM).contains(&play)) {
            return Err(format!("the allowable play {} mm is not from 0", self.play_mm));
        }
        for (what, n) in [
            ("fasteners", self.fasteners.len()),
            ("latches", self.latches.len()),
            ("keys", self.keys.len()),
            ("contact surfaces", self.contacts.len()),
            ("tools", self.tools.len()),
            ("release steps", self.steps.len()),
        ] {
            if n > MAX_RELEASE {
                return Err(format!("a connection holds at most {MAX_RELEASE} {what}"));
            }
        }
        for text in self.keys.iter().chain(&self.contacts) {
            if text.trim().is_empty() || text.trim() != text || text.len() > 256 {
                return Err(format!("a key or contact surface {text:?} is 1 to 256 bytes, trimmed"));
            }
        }
        let mut seen: Vec<&str> = Vec::new();
        for t in &self.tools {
            named("the tool", &t.name)?;
            if seen.contains(&t.name.as_str()) {
                return Err(format!("the tool {} is named twice", t.name));
            }
            seen.push(&t.name);
            if !t.size_mm.iter().all(|d| positive(*d)) {
                return Err(format!("the tool {} needs an envelope above 0 mm on x, y and z", t.name));
            }
        }
        let mut seen: Vec<&str> = Vec::new();
        for f in &self.fasteners {
            named("the fastener", &f.name)?;
            if f.kind.trim().is_empty() {
                return Err(format!("say what the fastener {} is", f.name));
            }
            if seen.contains(&f.name.as_str()) {
                return Err(format!("the fastener {} is named twice", f.name));
            }
            seen.push(&f.name);
            if !self.tools.iter().any(|t| t.name == f.tool) {
                return Err(format!(
                    "the fastener {} is undone by {:?}, which is not among the tools",
                    f.name, f.tool
                ));
            }
        }
        let mut seen: Vec<&str> = Vec::new();
        for l in &self.latches {
            named("the latch", &l.name)?;
            if seen.contains(&l.name.as_str()) {
                return Err(format!("the latch {} is named twice", l.name));
            }
            seen.push(&l.name);
            if !positive(l.travel_mm) {
                return Err(format!("the latch {} needs a travel above 0 mm", l.name));
            }
        }
        // The order: each fastener undone and each latch pressed once, before the part leaves,
        // which it does last and once.
        let mut undone: Vec<&str> = Vec::new();
        let mut pressed: Vec<&str> = Vec::new();
        let last = self.steps.len().checked_sub(1);
        for (k, act) in self.steps.iter().enumerate() {
            let n = k + 1;
            let path = |at: &[Decimal; 3], along: &[Decimal; 3], distance: &Decimal| {
                if at.iter().any(|d| !d.to_f64().is_finite()) || unit(*along).is_none() {
                    return Err(format!("release step {n} needs a point and a direction that is not zero"));
                }
                if !positive(*distance) {
                    return Err(format!("release step {n} runs above 0 and at most {MAX_DISTANCE_MM} mm"));
                }
                Ok(())
            };
            match act {
                Act::Tool { fastener, at, along, distance_mm } => {
                    path(at, along, distance_mm)?;
                    if self.tool_of(fastener).is_none() {
                        return Err(format!("release step {n} undoes {fastener:?}, which is not among the fasteners"));
                    }
                    if undone.contains(&fastener.as_str()) {
                        return Err(format!("release step {n} undoes {fastener} a second time"));
                    }
                    undone.push(fastener);
                }
                Act::Fingers { latch, at, along, distance_mm, size_mm } => {
                    path(at, along, distance_mm)?;
                    if !size_mm.iter().all(|d| positive(*d)) {
                        return Err(format!("release step {n} needs a finger envelope above 0 mm on x, y and z"));
                    }
                    if let Some(latch) = latch {
                        if self.latch(latch).is_none() {
                            return Err(format!("release step {n} presses {latch:?}, which is not among the latches"));
                        }
                        if pressed.contains(&latch.as_str()) {
                            return Err(format!("release step {n} presses {latch} a second time"));
                        }
                        pressed.push(latch);
                    }
                }
                Act::Plug { plug, along, distance_mm } => {
                    path(&[ZERO; 3], along, distance_mm)?;
                    if plug.is_empty() || plug.len() > MAX_DEPTH || plug.iter().any(|s| s.is_nil()) {
                        return Err(format!("release step {n} names no plug occurrence"));
                    }
                }
                Act::Part => {
                    if Some(k) != last {
                        return Err(format!("release step {n} takes the part out, so it must be the last"));
                    }
                    if let Some(f) = self.fasteners.iter().find(|f| !undone.contains(&f.name.as_str())) {
                        return Err(format!("the part cannot leave while {} ({}) still holds it: undo it with {} first", f.name, f.kind, f.tool));
                    }
                    if let Some(l) = self.latches.iter().find(|l| !pressed.contains(&l.name.as_str())) {
                        return Err(format!("the part cannot leave while the latch {} still holds it: press it {} mm first", l.name, l.travel_mm));
                    }
                }
            }
        }
        if !matches!(self.steps.last(), Some(Act::Part)) {
            return Err("the release ends with the part leaving: add a part step last".into());
        }
        Ok(())
    }

    /// The connection and its release order as a builder and 19's drawing read them.
    pub fn text(&self) -> String {
        let v = |p: &[Decimal; 3]| format!("({}, {}, {})", p[0], p[1], p[2]);
        let list = |items: Vec<String>| if items.is_empty() { "none".to_owned() } else { items.join(", ") };
        let steps: Vec<String> = self
            .steps
            .iter()
            .enumerate()
            .map(|(k, act)| {
                let what = match act {
                    Act::Tool { fastener, at, along, distance_mm } => format!(
                        "undo {fastener} with {} at {} along {} over {distance_mm} mm",
                        self.tool_of(fastener).map_or("?", |t| t.name.as_str()),
                        v(at),
                        v(along)
                    ),
                    Act::Fingers { latch, at, along, distance_mm, size_mm } => format!(
                        "fingers {} × {} × {} mm reach {} along {} over {distance_mm} mm{}",
                        size_mm[0],
                        size_mm[1],
                        size_mm[2],
                        v(at),
                        v(along),
                        latch.as_ref().map_or(String::new(), |l| format!(
                            " and press {l} {} mm",
                            self.latch(l).map_or(ZERO, |l| l.travel_mm)
                        ))
                    ),
                    Act::Plug { plug, along, distance_mm } => format!(
                        "pull plug {} along {} {distance_mm} mm",
                        plug.iter().map(ToString::to_string).collect::<Vec<_>>().join("/"),
                        v(along)
                    ),
                    Act::Part => "take the part out".to_owned(),
                };
                format!("{}. {what}", k + 1)
            })
            .collect();
        format!(
            "inserted along {}, play {} mm · fasteners {} · latches {} · keys {} · contacts {} · \
             tools {} · release: {}",
            v(&self.insertion),
            self.play_mm,
            list(self.fasteners.iter().map(|f| format!("{} {} by {}", f.name, f.kind, f.tool)).collect()),
            list(self.latches.iter().map(|l| format!("{} {} mm", l.name, l.travel_mm)).collect()),
            list(self.keys.clone()),
            list(self.contacts.clone()),
            list(self.tools.iter().map(|t| format!("{} {} × {} × {} mm", t.name, t.size_mm[0], t.size_mm[1], t.size_mm[2])).collect()),
            steps.join("; ")
        )
    }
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
                let mut one = json!({
                    "name": r.name,
                    "placement": r.placement.to_string(),
                    "moving": r.moving.iter().map(ToString::to_string).collect::<Vec<_>>(),
                    "steps": r.steps.iter().map(|s| json!({
                        "along": s.along.map(|d| d.to_string()),
                        "distance_mm": s.distance_mm.to_string(),
                    })).collect::<Vec<_>>(),
                });
                if let (Some(release), Some(o)) = (&r.release, one.as_object_mut()) {
                    o.insert("release".to_owned(), release_json(release));
                }
                one
            })
            .collect();
        let schema = if sorted.iter().any(|r| r.release.is_some()) {
            SCHEMA_2
        } else {
            SCHEMA
        };
        let mut text = serde_json::to_string_pretty(&json!({
            "schema": schema,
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
    let version_2 = match top.get("schema").and_then(Value::as_str) {
        Some(SCHEMA) => false,
        Some(SCHEMA_2) => true,
        Some(other) => {
            return Err(Error::Unsupported {
                what: PATH.to_owned(),
                reason: format!(
                    "it declares {other:?}; this build reads {SCHEMA} and {SCHEMA_2} only and \
                     keeps a newer file exactly as it arrived"
                ),
            });
        }
        None => return Err(bad("schema", "is missing".to_owned())),
    };
    only(top, "the file", &["schema", "removals"])?;
    let all = list(field(top, "removals")?, "removals")?;
    if all.len() > MAX_REMOVALS {
        return Err(bad("removals", format!("holds more than {MAX_REMOVALS}")));
    }
    let mut out = Removals::default();
    for (i, one) in all.iter().enumerate() {
        let at = format!("removals[{i}]");
        let o = object(one, &at)?;
        if version_2 {
            only(o, &at, &["name", "placement", "moving", "steps", "release"])?;
        } else {
            only(o, &at, &["name", "placement", "moving", "steps"])?;
        }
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
        let release = match o.get("release") {
            None => None,
            Some(value) => Some(read_release(value, &format!("{at}.release"))?),
        };
        let removal = Removal {
            name,
            placement: slot(field(o, "placement")?, &format!("{at}.placement"))?,
            moving,
            steps,
            release,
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
    if let Some(release) = &r.release {
        release
            .check()
            .map_err(|why| bad(&format!("{at}.release"), format!("is refused: {why}")))?;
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

fn release_json(r: &Release) -> Value {
    let v = |p: &[Decimal; 3]| p.map(|d| d.to_string());
    let steps: Vec<Value> = r
        .steps
        .iter()
        .map(|act| match act {
            Act::Tool { fastener, at, along, distance_mm } => json!({
                "act": "tool", "fastener": fastener, "at": v(at), "along": v(along),
                "distance_mm": distance_mm.to_string(),
            }),
            Act::Fingers { latch, at, along, distance_mm, size_mm } => json!({
                "act": "fingers", "latch": latch, "at": v(at), "along": v(along),
                "distance_mm": distance_mm.to_string(), "size_mm": v(size_mm),
            }),
            Act::Plug { plug, along, distance_mm } => json!({
                "act": "plug", "plug": plug.iter().map(ToString::to_string).collect::<Vec<_>>(),
                "along": v(along), "distance_mm": distance_mm.to_string(),
            }),
            Act::Part => json!({ "act": "part" }),
        })
        .collect();
    json!({
        "insertion": v(&r.insertion),
        "play_mm": r.play_mm.to_string(),
        "fasteners": r.fasteners.iter().map(|f| json!({
            "name": f.name, "kind": f.kind, "tool": f.tool,
        })).collect::<Vec<_>>(),
        "latches": r.latches.iter().map(|l| json!({
            "name": l.name, "travel_mm": l.travel_mm.to_string(),
        })).collect::<Vec<_>>(),
        "keys": r.keys,
        "contacts": r.contacts,
        "tools": r.tools.iter().map(|t| json!({
            "name": t.name, "size_mm": v(&t.size_mm),
        })).collect::<Vec<_>>(),
        "steps": steps,
    })
}

fn text_of(value: &Value, at: &str) -> Result<String, Error> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| bad(at, "is not text".to_owned()))
}

fn triple_of(value: &Value, at: &str) -> Result<[Decimal; 3], Error> {
    let all = list(value, at)?;
    let [x, y, z] = all else {
        return Err(bad(at, format!("holds {} values, not 3", all.len())));
    };
    Ok([
        decimal(x, &format!("{at}[0]"))?,
        decimal(y, &format!("{at}[1]"))?,
        decimal(z, &format!("{at}[2]"))?,
    ])
}

fn read_release(value: &Value, at: &str) -> Result<Release, Error> {
    let o = object(value, at)?;
    only(
        o,
        at,
        &["insertion", "play_mm", "fasteners", "latches", "keys", "contacts", "tools", "steps"],
    )?;
    fn items<'a>(o: &'a Map<String, Value>, at: &str, key: &str) -> Result<&'a [Value], Error> {
        list(field(o, key)?, &format!("{at}.{key}"))
    }
    let mut fasteners = Vec::new();
    for (k, f) in items(o, at, "fasteners")?.iter().enumerate() {
        let f_at = format!("{at}.fasteners[{k}]");
        let fo = object(f, &f_at)?;
        only(fo, &f_at, &["name", "kind", "tool"])?;
        fasteners.push(Fastener {
            name: text_of(field(fo, "name")?, &format!("{f_at}.name"))?,
            kind: text_of(field(fo, "kind")?, &format!("{f_at}.kind"))?,
            tool: text_of(field(fo, "tool")?, &format!("{f_at}.tool"))?,
        });
    }
    let mut latches = Vec::new();
    for (k, l) in items(o, at, "latches")?.iter().enumerate() {
        let l_at = format!("{at}.latches[{k}]");
        let lo = object(l, &l_at)?;
        only(lo, &l_at, &["name", "travel_mm"])?;
        latches.push(Latch {
            name: text_of(field(lo, "name")?, &format!("{l_at}.name"))?,
            travel_mm: decimal(field(lo, "travel_mm")?, &format!("{l_at}.travel_mm"))?,
        });
    }
    let texts = |key: &str| -> Result<Vec<String>, Error> {
        items(o, at, key)?
            .iter()
            .enumerate()
            .map(|(k, t)| text_of(t, &format!("{at}.{key}[{k}]")))
            .collect()
    };
    let mut tools = Vec::new();
    for (k, t) in items(o, at, "tools")?.iter().enumerate() {
        let t_at = format!("{at}.tools[{k}]");
        let to = object(t, &t_at)?;
        only(to, &t_at, &["name", "size_mm"])?;
        tools.push(Tool {
            name: text_of(field(to, "name")?, &format!("{t_at}.name"))?,
            size_mm: triple_of(field(to, "size_mm")?, &format!("{t_at}.size_mm"))?,
        });
    }
    let mut steps = Vec::new();
    for (k, s) in items(o, at, "steps")?.iter().enumerate() {
        let s_at = format!("{at}.steps[{k}]");
        let so = object(s, &s_at)?;
        let act = text_of(field(so, "act")?, &format!("{s_at}.act"))?;
        let key = |name: &str| format!("{s_at}.{name}");
        steps.push(match act.as_str() {
            "tool" => {
                only(so, &s_at, &["act", "fastener", "at", "along", "distance_mm"])?;
                Act::Tool {
                    fastener: text_of(field(so, "fastener")?, &key("fastener"))?,
                    at: triple_of(field(so, "at")?, &key("at"))?,
                    along: triple_of(field(so, "along")?, &key("along"))?,
                    distance_mm: decimal(field(so, "distance_mm")?, &key("distance_mm"))?,
                }
            }
            "fingers" => {
                only(so, &s_at, &["act", "latch", "at", "along", "distance_mm", "size_mm"])?;
                Act::Fingers {
                    latch: match field(so, "latch")? {
                        Value::Null => None,
                        other => Some(text_of(other, &key("latch"))?),
                    },
                    at: triple_of(field(so, "at")?, &key("at"))?,
                    along: triple_of(field(so, "along")?, &key("along"))?,
                    distance_mm: decimal(field(so, "distance_mm")?, &key("distance_mm"))?,
                    size_mm: triple_of(field(so, "size_mm")?, &key("size_mm"))?,
                }
            }
            "plug" => {
                only(so, &s_at, &["act", "plug", "along", "distance_mm"])?;
                Act::Plug {
                    plug: list(field(so, "plug")?, &key("plug"))?
                        .iter()
                        .enumerate()
                        .map(|(i, v)| slot(v, &format!("{s_at}.plug[{i}]")))
                        .collect::<Result<Vec<_>, _>>()?,
                    along: triple_of(field(so, "along")?, &key("along"))?,
                    distance_mm: decimal(field(so, "distance_mm")?, &key("distance_mm"))?,
                }
            }
            "part" => {
                only(so, &s_at, &["act"])?;
                Act::Part
            }
            other => {
                return Err(bad(
                    &key("act"),
                    format!("is {other:?}: a release step is tool, fingers, plug or part"),
                ));
            }
        });
    }
    Ok(Release {
        insertion: triple_of(field(o, "insertion")?, &format!("{at}.insertion"))?,
        play_mm: decimal(field(o, "play_mm")?, &format!("{at}.play_mm"))?,
        fasteners,
        latches,
        keys: texts("keys")?,
        contacts: texts("contacts")?,
        tools,
        steps,
    })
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
