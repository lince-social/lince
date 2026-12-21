//! `assembly/scene.json`: the design's definitions and placements, and the physical units
//! installed at them, as the versioned UTF-8 JSON source `ailuros.scene/1` (Package, 01).
//!
//! **Who writes it.** The session keeps the scene in its journal ([`crate::session::Edit::Scene`])
//! and restages this file in the same guarded edit, from the document as the edit leaves it: the
//! file is always the encoding of the design the session holds, never a second description of
//! it. Opening a snapshot reads it back into the journal's document, which is validated whole
//! before anything else is opened.
//!
//! **The format, version 1.** One object:
//!
//! | key | value |
//! | --- | --- |
//! | `schema` | `"ailuros.scene/1"` |
//! | `document`, `root` | the document's and its root instance's scene ids |
//! | `calibration` | `{ "canvas": decimal, "magnification": decimal }`: metres per canvas unit, and the presentation magnification |
//! | `definitions` | design revisions, by key ascending: `key`, `part` (the object it is a revision of), `name`, `kind`, `source` (always `null`), `requires`, `local_only`, `slots` |
//! | `placements` | placements in this configuration, by slot ascending: `slot`, `definition`, `pose`, `parent`, `record`, `unit_metres`, `overrides`, `hidden`, `installation`, `earlier`, `wear`, `ratings`, and `mates` and `harness` when it holds them |
//!
//! A `kind` is `{"part": {}}`, `{"material": {"grade": text}}`, `{"unit": {"symbol": text}}` or
//! `{"device": {"revision": integer from 1, "ports": [port]}}` (02).
//! A slot is `{ "slot", "definition", "pose", "parent" }`; an override `{ "path": [slot ids],
//! "pose" }`; `hidden` a list of slot paths. A **pose** is `{ "cell": [3 integers], "offset":
//! [3 binary], "typed": [3 decimals or null], "rotation": [4 binary], "scale": binary }`, in metres
//! from the frame's origin. An **installation** (an interval of one serialized unit at that
//! placement) is `{ "unit": serial, "from": instant, "to": instant or null, "calibration": pose
//! or null }`; `earlier` lists the intervals that ended there before it, and `wear` the readings
//! `{ "unit", "at", "quantity", "value": decimal, "symbol" }` taken there; `ratings` the measured
//! ratings `{ "unit", "at", "quantity", "value": decimal, "symbol", "source" }` taken there. A
//! placement written before `ratings` existed holds none, so an absent `ratings` reads as empty.
//!
//! **Mates and harnesses (05).** A placement's `mates` pair occurrences below it, in the order of
//! the occurrences they pair, as the journal holds them: `{ "a": side, "b": side, "kind":
//! "fixed" | "revolute" | "prismatic" | "cylindrical" | "planar" | "spherical" | "keyed",
//! "tolerance": { "linear": decimal metres, "angular": decimal degrees }, "limits": { "lower":
//! decimal, "upper": decimal }, "ratings": [bounded] }`. A side is `{ "path": [slot ids],
//! "frame": { "name", "pose" }, "envelope": null | { "measured": { "min": [3 decimals], "max": [3
//! decimals], "source" } } | { "modelled": definition key } }`: the paired local frame, posed in
//! that occurrence's own frame. A limit is in the joint's own unit: metres for a slide, degrees
//! for a turn. A `harness` is `{ "ends": [[end, end]], "length": decimal metres, "shield": bool,
//! "rating": null | bounded }`, an end `{ "path": [slot ids], "port": port id, "cavity" }`, and a
//! bounded value `{ "value": decimal, "unit", "source", "revision": integer from 1 }`. A
//! placement that holds no mate writes no `mates` and one with no harness no `harness`, so a
//! scene written before 05 reads and writes byte for byte as it did. Where the mated occurrences
//! stand is solved from these inputs ([`lince_scene::doc::solve`]); the solved poses travel as
//! the placement's `overrides`. No mesh travels here: a view derives what it draws from the
//! parts' own sources.
//!
//! **Devices and placement keys (02).** A device's `ports` are its typed interface, by port id
//! ascending: `{ "id", "name", "signal", "kind" }`, where `kind` is `{"signal": {"direction":
//! "input" | "output"}}`, `{"terminal": {"domain": "electrical" | "thermal" | "rotation" |
//! "translation" | "hydraulic"}}` or `{"stream": {"direction", "format"}}`. A port's stored
//! direction is the one its kind carries, so it is not written twice. A placement's `key` is its
//! local placement key (`"head-test"`), the name `assembly/bindings.json` binds its ports by; it
//! is written only when the placement holds one, so a scene with no key and no device reads and
//! writes byte for byte as it did before 02, and an absent `key` reads as none.
//!
//! **Precision is kept exactly.** A scene id is the 32 lowercase hex digits of
//! `00000000-0000-0000-0000-000000000000`. A typed value is an exact decimal string (`"0.0250"`
//! keeps its four digits); a binary value is the shortest decimal string that reads back to the
//! same `f64`, so a pose survives the round trip bit for bit. Instants are integers.
//!
//! **What version 1 cannot carry is refused by name, never dropped**: a behavior-model
//! definition, a definition published by another document, behavior selections, mounts,
//! supports, walls, relations, exact part histories and the canvas link. A
//! save that would leave one behind writes nothing; an edit that would add one is refused before
//! it is applied. A reader refuses an unknown key, an unknown kind and a newer schema, so a later
//! version is preserved untouched rather than half read.

use std::collections::BTreeMap;

use lince_scene::doc::mount::{
    Attachment, Bounded, Envelope, Frame, Harness, HarnessEnd, Installation, Limits, Mate, MateKind,
    RatingReading, Service, Tolerance, Wear,
};
use lince_scene::doc::{
    Calibration, Decimal, Definition, DefinitionKind, Direction, Document, FrameUnit, Interface,
    Override, Placement, Port, PortKind, Pose, Slot, SlotPath, TerminalKind,
};
use lince_scene::ids::{DocumentId, ObjectId, OccurrenceId, PortId, RecordId, RevisionId, SlotId};
use lince_scene::model::{Text, WorldPos};
use lince_scene::pid::Pid;
use serde_json::{Map, Value, json};

use crate::Error;

/// The schema version 1 declares.
pub const SCHEMA: &str = "ailuros.scene/1";
/// Where the scene travels in a package.
pub const PATH: &str = "assembly/scene.json";

/// Whether a design holds nothing: no definition, no placement.
pub fn is_blank(doc: &Document) -> bool {
    doc.definitions.is_empty() && doc.placements.is_empty()
}

/// The bytes of `assembly/scene.json` for `doc`, or the construct version 1 cannot carry.
pub fn write(doc: &Document) -> Result<Vec<u8>, Error> {
    if doc.canvas.is_some() {
        return Err(cannot(
            "the canvas link",
            "it names items of this desktop, which another machine does not have",
        ));
    }
    let mut definitions = Vec::with_capacity(doc.definitions.len());
    for (key, definition) in &doc.definitions {
        definitions.push(definition_json(*key, definition)?);
    }
    let mut placements = Vec::with_capacity(doc.placements.len());
    for (slot, placement) in &doc.placements {
        placements.push(placement_json(*slot, placement)?);
    }
    let value = json!({
        "schema": SCHEMA,
        "document": doc.id.to_string(),
        "root": doc.root.to_string(),
        "calibration": {
            "canvas": doc.calibration.canvas.to_string(),
            "magnification": doc.calibration.magnification.to_string(),
        },
        "definitions": definitions,
        "placements": placements,
    });
    let mut text = serde_json::to_string_pretty(&value)
        .map_err(|why| Error::Refused(format!("{PATH} could not be written: {why}")))?;
    text.push('\n');
    Ok(text.into_bytes())
}

/// The document `assembly/scene.json` describes, validated whole. Every refusal names the key.
pub fn read(bytes: &[u8]) -> Result<Document, Error> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|why| bad("the file", format!("is not JSON: {why}")))?;
    let top = object(&value, "the file")?;
    match top.get("schema").and_then(Value::as_str) {
        Some(SCHEMA) => {}
        Some(other) => {
            return Err(Error::Unsupported {
                what: PATH.to_owned(),
                reason: format!(
                    "it declares {other:?}; this build reads {SCHEMA} only and keeps a newer \
                     scene exactly as it arrived"
                ),
            });
        }
        None => return Err(bad("schema", "is missing".to_owned())),
    }
    only(
        top,
        "the file",
        &[
            "schema",
            "document",
            "root",
            "calibration",
            "definitions",
            "placements",
        ],
    )?;
    let calibration = object(field(top, "calibration")?, "calibration")?;
    only(calibration, "calibration", &["canvas", "magnification"])?;
    let mut doc = Document {
        id: DocumentId(pid(field(top, "document")?, "document")?),
        root: OccurrenceId(pid(field(top, "root")?, "root")?),
        canvas: None,
        calibration: Calibration {
            canvas: decimal(field(calibration, "canvas")?, "calibration.canvas")?,
            magnification: decimal(
                field(calibration, "magnification")?,
                "calibration.magnification",
            )?,
        },
        definitions: BTreeMap::new(),
        placements: BTreeMap::new(),
    };
    for (i, one) in list(field(top, "definitions")?, "definitions")?
        .iter()
        .enumerate()
    {
        let at = format!("definitions[{i}]");
        let (key, definition) = read_definition(one, &at)?;
        if doc.definitions.insert(key, definition).is_some() {
            return Err(bad(&at, format!("repeats the key {key}")));
        }
    }
    for (i, one) in list(field(top, "placements")?, "placements")?
        .iter()
        .enumerate()
    {
        let at = format!("placements[{i}]");
        let (slot, placement) = read_placement(one, &at)?;
        if doc.placements.insert(slot, placement).is_some() {
            return Err(bad(&at, format!("repeats the slot {slot}")));
        }
    }
    doc.validate().map_err(|why| Error::Unsupported {
        what: PATH.to_owned(),
        reason: format!("it reads, and the design it describes is invalid: {why:?}"),
    })?;
    Ok(doc)
}

/// The same design with no physical unit: no installation, no earlier interval, no wear. What a
/// fork starts from, because cloning a design creates no physical stock.
pub fn without_units(doc: &Document) -> Document {
    let mut out = doc.clone();
    for placement in out.placements.values_mut() {
        placement.installation = None;
        placement.service = Service::default();
    }
    out
}

fn definition_json(key: RevisionId, d: &Definition) -> Result<Value, Error> {
    let what = format!("definition {key} ({})", d.name);
    let kind = match &d.kind {
        DefinitionKind::Part => json!({ "part": {} }),
        DefinitionKind::Material { grade } => json!({ "material": { "grade": &**grade } }),
        DefinitionKind::Unit { symbol } => json!({ "unit": { "symbol": &**symbol } }),
        DefinitionKind::Device { interface } => json!({ "device": interface_json(interface) }),
        DefinitionKind::Behavior(_) => {
            return Err(cannot(
                &what,
                "a behavior model travels as its own ailuros.behavior/1 file, not in the scene",
            ));
        }
    };
    if d.source.is_some() {
        return Err(cannot(
            &what,
            "it is published by another document, which version 1 does not resolve",
        ));
    }
    let slots: Vec<Value> = d
        .slots
        .iter()
        .map(|(slot, s)| {
            json!({
                "slot": slot.to_string(),
                "definition": s.definition.to_string(),
                "pose": pose_json(&s.pose),
                "parent": s.parent.map(|p| p.to_string()),
            })
        })
        .collect();
    Ok(json!({
        "key": key.to_string(),
        "part": d.part.to_string(),
        "name": &*d.name,
        "kind": kind,
        "source": Value::Null,
        "requires": d.requires.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "local_only": d.local_only,
        "slots": slots,
    }))
}

fn interface_json(interface: &Interface) -> Value {
    let ports: Vec<Value> = interface
        .ports
        .iter()
        .map(|port| {
            let kind = match &port.kind {
                PortKind::Signal(way) => json!({ "signal": { "direction": way_word(*way) } }),
                PortKind::Terminal(domain) => json!({ "terminal": { "domain": domain.word() } }),
                PortKind::Stream { direction, format } => json!({
                    "stream": { "direction": way_word(*direction), "format": &**format }
                }),
            };
            json!({
                "id": port.id.to_string(),
                "name": &*port.name,
                "signal": &*port.signal,
                "kind": kind,
            })
        })
        .collect();
    json!({ "revision": interface.revision, "ports": ports })
}

fn way_word(way: Direction) -> &'static str {
    match way {
        Direction::Input => "input",
        Direction::Output => "output",
    }
}

fn placement_json(slot: SlotId, p: &Placement) -> Result<Value, Error> {
    let unsupported = [
        (!p.behaviors.is_empty(), "behavior selections"),
        (p.mount.is_some(), "a mount"),
        (p.support.is_some(), "a support"),
        (p.wall.is_some(), "a wall"),
        (!p.relations.is_empty(), "relations to its parent"),
        (p.shape.is_some(), "an exact part history"),
    ];
    if let Some((_, held)) = unsupported.iter().find(|(holds, _)| *holds) {
        return Err(cannot(
            &format!("placement {slot}"),
            &format!("it holds {held}, which version 1 has no encoding for"),
        ));
    }
    let overrides: Vec<Value> = p
        .overrides
        .iter()
        .map(|o| json!({ "path": path_json(&o.path), "pose": pose_json(&o.pose) }))
        .collect();
    let wear: Vec<Value> = p
        .service
        .wear
        .iter()
        .map(|w| {
            json!({
                "unit": &*w.unit,
                "at": w.at,
                "quantity": &*w.quantity,
                "value": w.value.to_string(),
                "symbol": &*w.symbol,
            })
        })
        .collect();
    let ratings: Vec<Value> = p
        .service
        .ratings
        .iter()
        .map(|r| {
            json!({
                "unit": &*r.unit,
                "at": r.at,
                "quantity": &*r.quantity,
                "value": r.value.to_string(),
                "symbol": &*r.symbol,
                "source": &*r.source,
            })
        })
        .collect();
    let mut out = json!({
        "slot": slot.to_string(),
        "definition": p.definition.to_string(),
        "pose": pose_json(&p.pose),
        "parent": p.parent.map(|s| s.to_string()),
        "record": p.record.map(|r| r.to_string()),
        "unit_metres": p.unit.map(|u| u.metres.to_string()),
        "overrides": overrides,
        "hidden": p.hidden.iter().map(|path| path_json(path)).collect::<Vec<_>>(),
        "installation": p.installation.as_ref().map(installation_json),
        "earlier": p.service.earlier.iter().map(installation_json).collect::<Vec<_>>(),
        "wear": wear,
        "ratings": ratings,
    });
    // Written only when held, so a scene with neither reads back byte for byte as before 05.
    if let Some(o) = out.as_object_mut() {
        if !p.mates.is_empty() {
            o.insert(
                "mates".to_owned(),
                Value::Array(p.mates.iter().map(mate_json).collect()),
            );
        }
        if let Some(harness) = &p.harness {
            o.insert("harness".to_owned(), harness_json(harness));
        }
        // Written only when held, so a scene with no key reads back byte for byte as before 02.
        if let Some(key) = &p.key {
            o.insert("key".to_owned(), Value::from(&**key));
        }
    }
    Ok(out)
}

fn mate_json(m: &Mate) -> Value {
    json!({
        "a": attachment_json(&m.a),
        "b": attachment_json(&m.b),
        "kind": m.kind.word(),
        "tolerance": {
            "linear": m.tolerance.linear.to_string(),
            "angular": m.tolerance.angular.to_string(),
        },
        "limits": {
            "lower": m.limits.lower.to_string(),
            "upper": m.limits.upper.to_string(),
        },
        "ratings": m.ratings.iter().map(bounded_json).collect::<Vec<_>>(),
    })
}

fn attachment_json(a: &Attachment) -> Value {
    let envelope = match &a.envelope {
        None => Value::Null,
        Some(Envelope::Measured { min, max, source }) => json!({
            "measured": {
                "min": min.map(|d| d.to_string()),
                "max": max.map(|d| d.to_string()),
                "source": &**source,
            }
        }),
        Some(Envelope::Modelled(key)) => json!({ "modelled": key.to_string() }),
    };
    json!({
        "path": path_json(&a.path),
        "frame": { "name": &*a.frame.name, "pose": pose_json(&a.frame.pose) },
        "envelope": envelope,
    })
}

fn bounded_json(b: &Bounded) -> Value {
    json!({
        "value": b.value.to_string(),
        "unit": &*b.unit,
        "source": &*b.source,
        "revision": b.revision,
    })
}

fn harness_json(h: &Harness) -> Value {
    let end = |e: &HarnessEnd| {
        json!({
            "path": path_json(&e.path),
            "port": e.port.to_string(),
            "cavity": &*e.cavity,
        })
    };
    json!({
        "ends": h.ends.iter().map(|[x, y]| json!([end(x), end(y)])).collect::<Vec<_>>(),
        "length": h.length.to_string(),
        "shield": h.shield,
        "rating": h.rating.as_ref().map(bounded_json),
    })
}

fn installation_json(i: &Installation) -> Value {
    json!({
        "unit": &*i.unit,
        "from": i.from,
        "to": i.to,
        "calibration": i.calibration.as_ref().map(pose_json),
    })
}

fn path_json(path: &[SlotId]) -> Value {
    Value::Array(path.iter().map(|s| Value::from(s.to_string())).collect())
}

/// A binary value as the shortest decimal text that reads back to the same `f64`.
fn binary(x: f64) -> Value {
    Value::from(format!("{x:?}"))
}

fn pose_json(pose: &Pose) -> Value {
    json!({
        "cell": pose.at.cell,
        "offset": pose.at.offset.map(binary),
        "typed": pose.typed.map(|d| d.map(|d| d.to_string())),
        "rotation": pose.rotation.map(binary),
        "scale": binary(pose.scale),
    })
}

fn read_definition(value: &Value, at: &str) -> Result<(RevisionId, Definition), Error> {
    let o = object(value, at)?;
    only(
        o,
        at,
        &[
            "key",
            "part",
            "name",
            "kind",
            "source",
            "requires",
            "local_only",
            "slots",
        ],
    )?;
    let key = RevisionId(pid(field(o, "key")?, &format!("{at}.key"))?);
    let kind = read_kind(field(o, "kind")?, &format!("{at}.kind"))?;
    if !field(o, "source")?.is_null() {
        return Err(bad(
            &format!("{at}.source"),
            "names another document, which version 1 does not resolve".to_owned(),
        ));
    }
    let requires = list(field(o, "requires")?, &format!("{at}.requires"))?
        .iter()
        .enumerate()
        .map(|(i, v)| pid(v, &format!("{at}.requires[{i}]")).map(RevisionId))
        .collect::<Result<Vec<_>, _>>()?;
    let mut slots = BTreeMap::new();
    for (i, one) in list(field(o, "slots")?, &format!("{at}.slots"))?
        .iter()
        .enumerate()
    {
        let slot_at = format!("{at}.slots[{i}]");
        let s = object(one, &slot_at)?;
        only(s, &slot_at, &["slot", "definition", "pose", "parent"])?;
        let id = SlotId(pid(field(s, "slot")?, &format!("{slot_at}.slot"))?);
        let slot = Slot {
            definition: RevisionId(pid(
                field(s, "definition")?,
                &format!("{slot_at}.definition"),
            )?),
            pose: read_pose(field(s, "pose")?, &format!("{slot_at}.pose"))?,
            parent: optional(field(s, "parent")?, |v| {
                pid(v, &format!("{slot_at}.parent")).map(SlotId)
            })?,
        };
        if slots.insert(id, slot).is_some() {
            return Err(bad(&slot_at, format!("repeats the slot {id}")));
        }
    }
    let local_only = field(o, "local_only")?
        .as_bool()
        .ok_or_else(|| bad(&format!("{at}.local_only"), "is not true or false".to_owned()))?;
    Ok((
        key,
        Definition {
            part: ObjectId(pid(field(o, "part")?, &format!("{at}.part"))?),
            name: text(field(o, "name")?, &format!("{at}.name"))?,
            kind,
            source: None,
            requires,
            local_only,
            slots,
        },
    ))
}

fn read_kind(value: &Value, at: &str) -> Result<DefinitionKind, Error> {
    let o = object(value, at)?;
    let Some((name, body)) = o.iter().next().filter(|_| o.len() == 1) else {
        return Err(bad(at, "names exactly one kind".to_owned()));
    };
    let body_at = format!("{at}.{name}");
    let body = object(body, &body_at)?;
    match name.as_str() {
        "part" => {
            only(body, &body_at, &[])?;
            Ok(DefinitionKind::Part)
        }
        "material" => {
            only(body, &body_at, &["grade"])?;
            Ok(DefinitionKind::Material {
                grade: text(field(body, "grade")?, &format!("{body_at}.grade"))?,
            })
        }
        "unit" => {
            only(body, &body_at, &["symbol"])?;
            Ok(DefinitionKind::Unit {
                symbol: text(field(body, "symbol")?, &format!("{body_at}.symbol"))?,
            })
        }
        "device" => {
            only(body, &body_at, &["revision", "ports"])?;
            Ok(DefinitionKind::Device {
                interface: read_interface(body, &body_at)?,
            })
        }
        other => Err(bad(
            at,
            format!("is {other:?}, not a part, a material, a unit or a device"),
        )),
    }
}

fn read_interface(body: &Map<String, Value>, at: &str) -> Result<Interface, Error> {
    let revision_at = format!("{at}.revision");
    let revision = field(body, "revision")?
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| *n >= 1)
        .ok_or_else(|| bad(&revision_at, "is not an integer from 1".to_owned()))?;
    let mut ports = Vec::new();
    for (i, one) in list(field(body, "ports")?, &format!("{at}.ports"))?
        .iter()
        .enumerate()
    {
        let port_at = format!("{at}.ports[{i}]");
        let o = object(one, &port_at)?;
        only(o, &port_at, &["id", "name", "signal", "kind"])?;
        let kind = read_port_kind(field(o, "kind")?, &format!("{port_at}.kind"))?;
        ports.push(Port {
            id: PortId(pid(field(o, "id")?, &format!("{port_at}.id"))?),
            name: text(field(o, "name")?, &format!("{port_at}.name"))?,
            direction: kind.direction(),
            signal: text(field(o, "signal")?, &format!("{port_at}.signal"))?,
            kind,
        });
    }
    Ok(Interface { revision, ports })
}

fn read_port_kind(value: &Value, at: &str) -> Result<PortKind, Error> {
    let o = object(value, at)?;
    let Some((name, body)) = o.iter().next().filter(|_| o.len() == 1) else {
        return Err(bad(at, "names exactly one port kind".to_owned()));
    };
    let body_at = format!("{at}.{name}");
    let body = object(body, &body_at)?;
    let way = |body: &Map<String, Value>| -> Result<Direction, Error> {
        let way_at = format!("{body_at}.direction");
        match field(body, "direction")?.as_str() {
            Some("input") => Ok(Direction::Input),
            Some("output") => Ok(Direction::Output),
            _ => Err(bad(&way_at, "is not \"input\" or \"output\"".to_owned())),
        }
    };
    match name.as_str() {
        "signal" => {
            only(body, &body_at, &["direction"])?;
            Ok(PortKind::Signal(way(body)?))
        }
        "terminal" => {
            only(body, &body_at, &["domain"])?;
            let domain_at = format!("{body_at}.domain");
            let word = field(body, "domain")?.as_str();
            TerminalKind::ALL
                .into_iter()
                .find(|k| Some(k.word()) == word)
                .map(PortKind::Terminal)
                .ok_or_else(|| bad(&domain_at, "is not a terminal domain".to_owned()))
        }
        "stream" => {
            only(body, &body_at, &["direction", "format"])?;
            Ok(PortKind::Stream {
                direction: way(body)?,
                format: text(field(body, "format")?, &format!("{body_at}.format"))?,
            })
        }
        other => Err(bad(
            at,
            format!("is {other:?}, not a signal, a terminal or a stream"),
        )),
    }
}

fn read_placement(value: &Value, at: &str) -> Result<(SlotId, Placement), Error> {
    let o = object(value, at)?;
    only(
        o,
        at,
        &[
            "slot",
            "definition",
            "pose",
            "parent",
            "record",
            "unit_metres",
            "overrides",
            "hidden",
            "installation",
            "earlier",
            "wear",
            "ratings",
            "mates",
            "harness",
            "key",
        ],
    )?;
    let slot = SlotId(pid(field(o, "slot")?, &format!("{at}.slot"))?);
    let mut placement = Placement::new(
        RevisionId(pid(field(o, "definition")?, &format!("{at}.definition"))?),
        read_pose(field(o, "pose")?, &format!("{at}.pose"))?,
    );
    placement.parent = optional(field(o, "parent")?, |v| {
        pid(v, &format!("{at}.parent")).map(SlotId)
    })?;
    placement.record = optional(field(o, "record")?, |v| {
        pid(v, &format!("{at}.record")).map(RecordId)
    })?;
    placement.unit = optional(field(o, "unit_metres")?, |v| {
        decimal(v, &format!("{at}.unit_metres")).map(|metres| FrameUnit { metres })
    })?;
    for (i, one) in list(field(o, "overrides")?, &format!("{at}.overrides"))?
        .iter()
        .enumerate()
    {
        let o_at = format!("{at}.overrides[{i}]");
        let ov = object(one, &o_at)?;
        only(ov, &o_at, &["path", "pose"])?;
        placement.overrides.push(Override {
            path: read_path(field(ov, "path")?, &format!("{o_at}.path"))?,
            pose: read_pose(field(ov, "pose")?, &format!("{o_at}.pose"))?,
        });
    }
    for (i, one) in list(field(o, "hidden")?, &format!("{at}.hidden"))?
        .iter()
        .enumerate()
    {
        placement
            .hidden
            .push(read_path(one, &format!("{at}.hidden[{i}]"))?);
    }
    placement.installation = optional(field(o, "installation")?, |v| {
        read_installation(v, &format!("{at}.installation"))
    })?;
    for (i, one) in list(field(o, "earlier")?, &format!("{at}.earlier"))?
        .iter()
        .enumerate()
    {
        placement
            .service
            .earlier
            .push(read_installation(one, &format!("{at}.earlier[{i}]"))?);
    }
    for (i, one) in list(field(o, "wear")?, &format!("{at}.wear"))?
        .iter()
        .enumerate()
    {
        let w_at = format!("{at}.wear[{i}]");
        let w = object(one, &w_at)?;
        only(w, &w_at, &["unit", "at", "quantity", "value", "symbol"])?;
        placement.service.wear.push(Wear {
            unit: text(field(w, "unit")?, &format!("{w_at}.unit"))?,
            at: instant(field(w, "at")?, &format!("{w_at}.at"))?,
            quantity: text(field(w, "quantity")?, &format!("{w_at}.quantity"))?,
            value: decimal(field(w, "value")?, &format!("{w_at}.value"))?,
            symbol: text(field(w, "symbol")?, &format!("{w_at}.symbol"))?,
        });
    }
    let ratings: &[Value] = match o.get("ratings") {
        Some(ratings) => list(ratings, &format!("{at}.ratings"))?,
        None => &[],
    };
    for (i, one) in ratings.iter().enumerate() {
        let r_at = format!("{at}.ratings[{i}]");
        let r = object(one, &r_at)?;
        only(
            r,
            &r_at,
            &["unit", "at", "quantity", "value", "symbol", "source"],
        )?;
        placement.service.ratings.push(RatingReading {
            unit: text(field(r, "unit")?, &format!("{r_at}.unit"))?,
            at: instant(field(r, "at")?, &format!("{r_at}.at"))?,
            quantity: text(field(r, "quantity")?, &format!("{r_at}.quantity"))?,
            value: decimal(field(r, "value")?, &format!("{r_at}.value"))?,
            symbol: text(field(r, "symbol")?, &format!("{r_at}.symbol"))?,
            source: text(field(r, "source")?, &format!("{r_at}.source"))?,
        });
    }
    // A placement written before 05 holds neither: absent reads as none.
    if let Some(mates) = o.get("mates") {
        let mates_at = format!("{at}.mates");
        for (i, one) in list(mates, &mates_at)?.iter().enumerate() {
            placement
                .mates
                .push(read_mate(one, &format!("{mates_at}[{i}]"))?);
        }
    }
    if let Some(harness) = o.get("harness") {
        placement.harness = optional(harness, |v| read_harness(v, &format!("{at}.harness")))?;
    }
    // A placement written before 02 holds no key: absent reads as none.
    if let Some(key) = o.get("key") {
        placement.key = Some(text(key, &format!("{at}.key"))?);
    }
    Ok((slot, placement))
}

fn read_mate(value: &Value, at: &str) -> Result<Mate, Error> {
    let o = object(value, at)?;
    only(o, at, &["a", "b", "kind", "tolerance", "limits", "ratings"])?;
    let kind_at = format!("{at}.kind");
    let word = field(o, "kind")?
        .as_str()
        .ok_or_else(|| bad(&kind_at, "is not text".to_owned()))?;
    let kind = MateKind::ALL
        .into_iter()
        .find(|k| k.word() == word)
        .ok_or_else(|| {
            bad(
                &kind_at,
                format!(
                    "is {word:?}, not one of {}",
                    MateKind::ALL.map(MateKind::word).join(", ")
                ),
            )
        })?;
    let t_at = format!("{at}.tolerance");
    let t = object(field(o, "tolerance")?, &t_at)?;
    only(t, &t_at, &["linear", "angular"])?;
    let l_at = format!("{at}.limits");
    let l = object(field(o, "limits")?, &l_at)?;
    only(l, &l_at, &["lower", "upper"])?;
    let ratings = list(field(o, "ratings")?, &format!("{at}.ratings"))?
        .iter()
        .enumerate()
        .map(|(i, v)| read_bounded(v, &format!("{at}.ratings[{i}]")))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Mate {
        a: read_attachment(field(o, "a")?, &format!("{at}.a"))?,
        b: read_attachment(field(o, "b")?, &format!("{at}.b"))?,
        kind,
        tolerance: Tolerance {
            linear: decimal(field(t, "linear")?, &format!("{t_at}.linear"))?,
            angular: decimal(field(t, "angular")?, &format!("{t_at}.angular"))?,
        },
        limits: Limits {
            lower: decimal(field(l, "lower")?, &format!("{l_at}.lower"))?,
            upper: decimal(field(l, "upper")?, &format!("{l_at}.upper"))?,
        },
        ratings,
    })
}

fn read_attachment(value: &Value, at: &str) -> Result<Attachment, Error> {
    let o = object(value, at)?;
    only(o, at, &["path", "frame", "envelope"])?;
    let f_at = format!("{at}.frame");
    let f = object(field(o, "frame")?, &f_at)?;
    only(f, &f_at, &["name", "pose"])?;
    let envelope = optional(field(o, "envelope")?, |v| {
        read_envelope(v, &format!("{at}.envelope"))
    })?;
    Ok(Attachment {
        path: read_path(field(o, "path")?, &format!("{at}.path"))?,
        frame: Frame {
            name: text(field(f, "name")?, &format!("{f_at}.name"))?,
            pose: read_pose(field(f, "pose")?, &format!("{f_at}.pose"))?,
        },
        envelope,
    })
}

fn read_envelope(value: &Value, at: &str) -> Result<Envelope, Error> {
    let o = object(value, at)?;
    let Some((name, body)) = o.iter().next().filter(|_| o.len() == 1) else {
        return Err(bad(at, "names exactly one envelope".to_owned()));
    };
    let body_at = format!("{at}.{name}");
    match name.as_str() {
        "measured" => {
            let m = object(body, &body_at)?;
            only(m, &body_at, &["min", "max", "source"])?;
            let corner = |key: &str| -> Result<[Decimal; 3], Error> {
                let c_at = format!("{body_at}.{key}");
                let items = fixed(field(m, key)?, &c_at, 3)?;
                Ok([
                    decimal(&items[0], &format!("{c_at}[0]"))?,
                    decimal(&items[1], &format!("{c_at}[1]"))?,
                    decimal(&items[2], &format!("{c_at}[2]"))?,
                ])
            };
            Ok(Envelope::Measured {
                min: corner("min")?,
                max: corner("max")?,
                source: text(field(m, "source")?, &format!("{body_at}.source"))?,
            })
        }
        "modelled" => Ok(Envelope::Modelled(RevisionId(pid(body, &body_at)?))),
        other => Err(bad(
            at,
            format!("is {other:?}, not a measured or a modelled envelope"),
        )),
    }
}

fn read_bounded(value: &Value, at: &str) -> Result<Bounded, Error> {
    let o = object(value, at)?;
    only(o, at, &["value", "unit", "source", "revision"])?;
    let r_at = format!("{at}.revision");
    let revision = field(o, "revision")?
        .as_u64()
        .and_then(|r| u32::try_from(r).ok())
        .filter(|r| *r >= 1)
        .ok_or_else(|| bad(&r_at, "is not a revision: a whole number from 1".to_owned()))?;
    Ok(Bounded {
        value: decimal(field(o, "value")?, &format!("{at}.value"))?,
        unit: text(field(o, "unit")?, &format!("{at}.unit"))?,
        source: text(field(o, "source")?, &format!("{at}.source"))?,
        revision,
    })
}

fn read_harness(value: &Value, at: &str) -> Result<Harness, Error> {
    let o = object(value, at)?;
    only(o, at, &["ends", "length", "shield", "rating"])?;
    let end = |v: &Value, e_at: &str| -> Result<HarnessEnd, Error> {
        let e = object(v, e_at)?;
        only(e, e_at, &["path", "port", "cavity"])?;
        Ok(HarnessEnd {
            path: read_path(field(e, "path")?, &format!("{e_at}.path"))?,
            port: PortId(pid(field(e, "port")?, &format!("{e_at}.port"))?),
            cavity: text(field(e, "cavity")?, &format!("{e_at}.cavity"))?,
        })
    };
    let mut ends = Vec::new();
    for (i, pair) in list(field(o, "ends")?, &format!("{at}.ends"))?
        .iter()
        .enumerate()
    {
        let p_at = format!("{at}.ends[{i}]");
        let both = fixed(pair, &p_at, 2)?;
        ends.push([
            end(&both[0], &format!("{p_at}[0]"))?,
            end(&both[1], &format!("{p_at}[1]"))?,
        ]);
    }
    let shield = field(o, "shield")?
        .as_bool()
        .ok_or_else(|| bad(&format!("{at}.shield"), "is not true or false".to_owned()))?;
    Ok(Harness {
        ends,
        length: decimal(field(o, "length")?, &format!("{at}.length"))?,
        shield,
        rating: optional(field(o, "rating")?, |v| {
            read_bounded(v, &format!("{at}.rating"))
        })?,
    })
}

fn read_installation(value: &Value, at: &str) -> Result<Installation, Error> {
    let o = object(value, at)?;
    only(o, at, &["unit", "from", "to", "calibration"])?;
    Ok(Installation {
        unit: text(field(o, "unit")?, &format!("{at}.unit"))?,
        from: instant(field(o, "from")?, &format!("{at}.from"))?,
        to: optional(field(o, "to")?, |v| instant(v, &format!("{at}.to")))?,
        calibration: optional(field(o, "calibration")?, |v| {
            read_pose(v, &format!("{at}.calibration"))
        })?,
    })
}

fn read_path(value: &Value, at: &str) -> Result<SlotPath, Error> {
    list(value, at)?
        .iter()
        .enumerate()
        .map(|(i, v)| pid(v, &format!("{at}[{i}]")).map(SlotId))
        .collect()
}

fn read_pose(value: &Value, at: &str) -> Result<Pose, Error> {
    let o = object(value, at)?;
    only(o, at, &["cell", "offset", "typed", "rotation", "scale"])?;
    let cell_at = format!("{at}.cell");
    let mut cell = [0i64; 3];
    for (i, v) in fixed(field(o, "cell")?, &cell_at, 3)?.iter().enumerate() {
        cell[i] = v
            .as_i64()
            .ok_or_else(|| bad(&format!("{cell_at}[{i}]"), "is not an integer".to_owned()))?;
    }
    let offset_at = format!("{at}.offset");
    let mut offset = [0.0; 3];
    for (i, v) in fixed(field(o, "offset")?, &offset_at, 3)?.iter().enumerate() {
        offset[i] = read_binary(v, &format!("{offset_at}[{i}]"))?;
    }
    let typed_at = format!("{at}.typed");
    let mut typed = [None; 3];
    for (i, v) in fixed(field(o, "typed")?, &typed_at, 3)?.iter().enumerate() {
        typed[i] = optional(v, |v| decimal(v, &format!("{typed_at}[{i}]")))?;
    }
    let rotation_at = format!("{at}.rotation");
    let mut rotation = [0.0; 4];
    for (i, v) in fixed(field(o, "rotation")?, &rotation_at, 4)?
        .iter()
        .enumerate()
    {
        rotation[i] = read_binary(v, &format!("{rotation_at}[{i}]"))?;
    }
    Ok(Pose {
        at: WorldPos { cell, offset },
        typed,
        rotation,
        scale: read_binary(field(o, "scale")?, &format!("{at}.scale"))?,
    })
}

/// A binary value from the decimal text [`binary`] wrote: `str::parse` rounds correctly, so the
/// shortest round-trip text gives back the very same `f64`.
fn read_binary(value: &Value, at: &str) -> Result<f64, Error> {
    let text = value
        .as_str()
        .ok_or_else(|| bad(at, "is not a decimal string".to_owned()))?;
    let x: f64 = text
        .parse()
        .map_err(|_| bad(at, format!("is {text:?}, not a number")))?;
    if !x.is_finite() {
        return Err(bad(at, format!("is {text:?}, not a finite number")));
    }
    Ok(x)
}

/// Interpret the original entry before converting it to any machine quantity.
/// Preserve decimal places in the evidence, including exponent notation.
pub fn parse_amount(s: &str) -> Option<Decimal> {
    let text = s.trim();
    let (number, exponent) = match text.split_once(['e', 'E']) {
        Some((n, e)) => (n, e.parse::<i16>().ok()?),
        None => (text, 0),
    };
    let (sign, digits) = match number.as_bytes().first()? {
        b'-' => ("-", &number[1..]),
        b'+' => ("", &number[1..]),
        _ => ("", number),
    };
    if !digits.as_bytes().first()?.is_ascii_digit() && !digits.starts_with('.') {
        return None;
    }
    if digits == "." || digits.matches('.').count() > 1 {
        return None;
    }
    let leading = if digits.starts_with('.') { "0" } else { "" };
    let mut value = parse_decimal(&format!(
        "{sign}{leading}{}",
        digits.strip_suffix('.').unwrap_or(digits)
    ))?;
    let scale = i16::from(value.scale).checked_sub(exponent)?;
    if scale < 0 {
        let power = u32::try_from(scale.checked_neg()?).ok()?;
        value.mantissa = value.mantissa.checked_mul(10i128.checked_pow(power)?)?;
        value.scale = 0;
    } else {
        value.scale = u8::try_from(scale).ok()?;
    }
    (value.scale <= lince_scene::doc::MAX_SCALE).then_some(value)
}

/// An exact decimal from its text: an optional `-`, digits, and optionally `.` and more digits.
/// The digits after the point are its scale, so `"0.0250"` keeps four.
pub fn parse_decimal(text: &str) -> Option<Decimal> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || (unsigned.contains('.') && fraction.is_empty())
    {
        return None;
    }
    let scale = u8::try_from(fraction.len()).ok()?;
    let mut mantissa: i128 = 0;
    for b in whole.bytes().chain(fraction.bytes()) {
        mantissa = mantissa
            .checked_mul(10)?
            .checked_add(i128::from(b - b'0'))?;
    }
    Some(Decimal {
        mantissa: if negative { -mantissa } else { mantissa },
        scale,
    })
}

fn decimal(value: &Value, at: &str) -> Result<Decimal, Error> {
    let text = value
        .as_str()
        .ok_or_else(|| bad(at, "is not a decimal string".to_owned()))?;
    parse_decimal(text).ok_or_else(|| bad(at, format!("is {text:?}, not an exact decimal")))
}

fn instant(value: &Value, at: &str) -> Result<u64, Error> {
    value
        .as_u64()
        .ok_or_else(|| bad(at, "is not an instant: a whole number from 0".to_owned()))
}

fn text(value: &Value, at: &str) -> Result<Text, Error> {
    value
        .as_str()
        .map(Text::from)
        .ok_or_else(|| bad(at, "is not text".to_owned()))
}

fn pid(value: &Value, at: &str) -> Result<Pid, Error> {
    let text = value
        .as_str()
        .ok_or_else(|| bad(at, "is not a scene id".to_owned()))?;
    crate::objects::parse_pid(at, text)
}

fn optional<T>(
    value: &Value,
    read: impl FnOnce(&Value) -> Result<T, Error>,
) -> Result<Option<T>, Error> {
    if value.is_null() {
        Ok(None)
    } else {
        read(value).map(Some)
    }
}

fn fixed<'a>(value: &'a Value, at: &str, n: usize) -> Result<&'a [Value], Error> {
    let items = list(value, at)?;
    if items.len() != n {
        return Err(bad(at, format!("holds {} values, not {n}", items.len())));
    }
    Ok(items)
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

fn cannot(what: &str, why: &str) -> Error {
    Error::Unsupported {
        what: format!("{what} in {PATH}"),
        reason: format!(
            "{why}; nothing was written, and the design is intact (version 1 carries parts, \
             materials, units, slots, placements, overrides, hidden occurrences, Record bindings, \
             mates, harnesses and installed units with their history)"
        ),
    }
}
