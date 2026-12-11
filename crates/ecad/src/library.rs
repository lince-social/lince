//! Bounded, data-only KiCad symbol and footprint import. Pin numbers and pad
//! numbers are independently mapped by an attributed revision's manifest.
use crate::{Id, MAX_COORD, Part, Result, Role, Side, Terminal};
use serde::{Deserialize, Serialize};
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use std::{collections::BTreeMap, path::Path};

pub(crate) const BYTE_LIMIT: usize = 1 << 20;
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Mapping {
    pub terminal: Id,
    pub pin: String,
    pub pad: String,
    pub role: Role,
    pub required: bool,
    pub model_pin: Option<String>,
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
}
pub(crate) fn parse(input: &str) -> Result<S> {
    if input.len() > BYTE_LIMIT {
        return Err("KiCad byte limit".into());
    }
    let mut chars = input.chars().peekable();
    let mut stack = vec![Vec::new()];
    let mut nodes = 0;
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        nodes += 1;
        if nodes > 65536 {
            return Err("KiCad token limit".into());
        }
        let item = match c {
            '(' => {
                if stack.len() >= 32 {
                    return Err("KiCad depth limit".into());
                }
                stack.push(Vec::new());
                continue;
            }
            ')' => {
                if stack.len() == 1 {
                    return Err("unexpected ')'".into());
                }
                S::List(stack.pop().unwrap())
            }
            '"' => {
                let mut s = String::new();
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => s.push(chars.next().ok_or("unfinished escape")?),
                        Some(v) => s.push(v),
                        None => return Err("unfinished string".into()),
                    }
                }
                S::Atom(s)
            }
            _ => {
                let mut s = String::from(c);
                while chars
                    .peek()
                    .is_some_and(|v| !v.is_whitespace() && !matches!(v, '(' | ')' | '"'))
                {
                    s.push(chars.next().unwrap());
                }
                S::Atom(s)
            }
        };
        stack.last_mut().unwrap().push(item);
    }
    if stack.len() != 1 || stack[0].len() != 1 {
        return Err("expected one complete expression".into());
    }
    Ok(stack.pop().unwrap().pop().unwrap())
}
fn nm(v: &str) -> Result<i64> {
    let unsigned = v.strip_prefix('-').unwrap_or(v);
    let (whole, frac) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || !whole.bytes().all(|c| c.is_ascii_digit())
        || frac.len() > 6
        || !frac.bytes().all(|c| c.is_ascii_digit())
    {
        return Err("expected exact millimetres to nanometre precision".into());
    }
    let value = whole
        .parse::<i64>()
        .ok()
        .and_then(|x| x.checked_mul(1_000_000))
        .and_then(|x| {
            x.checked_add(frac.parse::<i64>().unwrap_or(0) * 10i64.pow(6 - frac.len() as u32))
        })
        .ok_or("dimension overflow")?;
    if value > MAX_COORD {
        return Err("out of board frame".into());
    }
    Ok(if v.starts_with('-') { -value } else { value })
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
pub fn import(manifest: &Manifest, symbol_file: &str, footprint_file: &str) -> Result<Part> {
    let root = parse(symbol_file)?;
    let footprint = parse(footprint_file)?;
    if root.get(0)? != "kicad_symbol_lib"
        || footprint.get(0)? != "footprint"
        || footprint.get(1)? != manifest.footprint
    {
        return Err("wrong KiCad library or footprint".into());
    }
    let mut symbols = root
        .children("symbol")
        .filter(|s| s.get(1).ok() == Some(manifest.symbol.as_str()));
    let symbol = symbols.next().ok_or("symbol absent")?;
    if symbols.next().is_some() || symbol.children("extends").next().is_some() {
        return Err("ambiguous or derived symbol".into());
    }
    let mut pins = BTreeMap::new();
    for unit in std::iter::once(symbol).chain(symbol.children("symbol")) {
        for pin in unit.children("pin") {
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
                | "model"
        ) {
            return Err(format!("unsupported footprint item {}", item.get(0)?));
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
        let pin = pins.remove(m.pin.as_str()).ok_or("unmapped symbol pin")?;
        let pad = pads
            .remove(m.pad.as_str())
            .ok_or("unmapped footprint pad")?;
        if !pin_role(pin.get(1)?, &m.role) {
            return Err("incompatible pin role".into());
        }
        if pad.get(3)? != "circle" {
            return Err(format!(
                "pad {} uses {} geometry, only circular lands supported",
                m.pad,
                pad.get(3)?
            ));
        }
        for item in pad.list().iter().skip(4) {
            if !matches!(item.get(0)?, "at" | "size" | "drill" | "layers" | "uuid") {
                return Err("unsupported pad field".into());
            }
        }
        let size = pad.child("size")?;
        let diameter = nm(size.get(1)?)?;
        if diameter != nm(size.get(2)?)? {
            return Err("non-circular pad".into());
        }
        let layers = pad.child("layers")?;
        let copper = layers
            .list()
            .iter()
            .skip(1)
            .filter_map(S::atom)
            .filter(|x| x.ends_with(".Cu"))
            .collect::<Vec<_>>();
        let (side, drill) = match (pad.get(2)?, copper.as_slice()) {
            ("smd", ["F.Cu"]) => (Side::Top, 0),
            ("smd", ["B.Cu"]) => (Side::Bottom, 0),
            ("thru_hole", ["*.Cu"]) => {
                let d = pad.child("drill")?;
                if d.list().len() != 2 {
                    return Err("slotted or offset drill unsupported".into());
                }
                (Side::Both, nm(d.get(1)?)?)
            }
            _ => return Err("unsupported pad or layer stack".into()),
        };
        if side != Side::Both && pad.children("drill").next().is_some() {
            return Err("unexpected SMD drill".into());
        }
        let at = pad.child("at")?;
        let pin_at = pin.child("at")?;
        let t = Terminal {
            symbol_at: [nm(pin_at.get(1)?)?, nm(pin_at.get(2)?)?],
            label: pin.child("name")?.get(1)?.into(),
            pin: m.pin.clone(),
            pad: m.pad.clone(),
            model_pin: m.model_pin.clone(),
            role: m.role.clone(),
            required: m.required,
            offset: [nm(at.get(1)?)?, nm(at.get(2)?)?],
            diameter,
            drill,
            side,
        };
        if part.terminals.insert(m.terminal, t).is_some() {
            return Err("duplicate terminal mapping".into());
        }
    }
    if !pins.is_empty() || !pads.is_empty() {
        return Err("incomplete terminal coverage".into());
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
