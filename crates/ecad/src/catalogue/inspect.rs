use super::{Capability, Context, Entry, hex, plain_relative, read_bounded};
use crate::library::{self, BYTE_LIMIT, Manifest, Mapping};
use crate::{Id, Part, Result, Role};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const MODEL_LIMIT: u64 = 8 << 20;
const MODELS: usize = 8;
const PINS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Permission {
    Allowed,
    Denied,
    NotStated,
}

impl Permission {
    pub(crate) fn read(value: Option<&str>) -> Self {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("yes" | "true" | "allowed" | "1") => Self::Allowed,
            Some("no" | "false" | "denied" | "0") => Self::Denied,
            _ => Self::NotStated,
        }
    }
    pub fn says(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Denied => "denied",
            Self::NotStated => "not stated",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rights {
    pub license: Option<String>,
    pub local_use: Permission,
    pub redistribute: Permission,
}

impl Rights {
    pub fn describe(&self) -> String {
        format!(
            "{} · local use {} · redistribution {}",
            self.license.as_deref().unwrap_or("license not stated"),
            self.local_use.says(),
            self.redistribute.says()
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArtifactKind {
    Symbol,
    Footprint,
    Model3d,
    Simulation,
}

impl ArtifactKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Symbol => "symbol",
            Self::Footprint => "footprint",
            Self::Model3d => "3D model",
            Self::Simulation => "simulation model",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Presence {
    Present { bytes: u64, sha256: String },
    Missing,
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub kind: ArtifactKind,
    pub reference: String,
    pub path: String,
    pub presence: Presence,
    pub rights: Rights,
}

impl Artifact {
    pub fn label(&self) -> String {
        let name = if self.path.is_empty() {
            &self.reference
        } else {
            &self.path
        };
        format!("{} {name}", self.kind.name())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelPin {
    Mapped(String),
    Missing,
    NoModel,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinRow {
    pub terminal: Id,
    pub symbol_pin: String,
    pub name: String,
    pub kind: String,
    pub pad: Option<String>,
    pub role: Option<Role>,
    pub model_pin: ModelPin,
    #[serde(default)]
    pub pins: Vec<String>,
    #[serde(default)]
    pub pads: Vec<String>,
    #[serde(default)]
    pub unit: Option<u8>,
    #[serde(default)]
    pub unused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MappingSource {
    Field,
    SameNumber,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimModel {
    pub device: String,
    pub name: Option<String>,
    pub library: Option<String>,
    pub declared_pins: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inspection {
    pub artifacts: Vec<Artifact>,
    pub pins: Vec<PinRow>,
    pub mapping: MappingSource,
    pub unmapped_pads: Vec<String>,
    pub simulation: Option<SimModel>,
    pub import: std::result::Result<(), String>,
    pub notices: Vec<String>,
}

impl Inspection {
    pub fn artifacts_of(&self, kind: ArtifactKind) -> impl Iterator<Item = &Artifact> {
        self.artifacts.iter().filter(move |a| a.kind == kind)
    }
    fn present(&self, kind: ArtifactKind) -> bool {
        self.artifacts_of(kind)
            .any(|a| matches!(a.presence, Presence::Present { .. }))
    }
    pub fn offers(&self, capability: Capability) -> bool {
        match capability {
            Capability::Symbol => self.present(ArtifactKind::Symbol),
            Capability::Footprint => self.present(ArtifactKind::Footprint),
            Capability::Model3d => self.present(ArtifactKind::Model3d),
            Capability::Simulation => {
                self.simulation
                    .as_ref()
                    .is_some_and(|s| s.library.is_none() || self.present(ArtifactKind::Simulation))
                    && !self.pins.is_empty()
                    && self
                        .pins
                        .iter()
                        .filter(|p| !p.unused)
                        .all(|p| matches!(p.model_pin, ModelPin::Mapped(_)))
            }
            Capability::Importable => self.import.is_ok(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Loaded {
    pub kind: ArtifactKind,
    pub path: String,
    pub bytes: Vec<u8>,
}

fn load(
    kind: ArtifactKind,
    reference: &str,
    root: &Path,
    rel: &str,
    limit: u64,
    rights: &Rights,
) -> (Artifact, Option<Vec<u8>>) {
    let artifact = |presence: Presence| Artifact {
        kind,
        reference: reference.to_string(),
        path: rel.to_string(),
        presence,
        rights: rights.clone(),
    };
    const OUTSIDE: &str = "path leaves its library root";
    if !plain_relative(rel) {
        return (artifact(Presence::Refused(OUTSIDE.into())), None);
    }
    let Ok(base) = root.canonicalize() else {
        return (artifact(Presence::Missing), None);
    };
    let real = match base.join(rel).canonicalize() {
        Ok(real) if real.starts_with(&base) => real,
        Ok(_) => return (artifact(Presence::Refused(OUTSIDE.into())), None),
        Err(_) => return (artifact(Presence::Missing), None),
    };
    match read_bounded(&real, limit) {
        Ok(Some(bytes)) => {
            let presence = Presence::Present {
                bytes: bytes.len() as u64,
                sha256: hex(&Sha256::digest(&bytes)),
            };
            (artifact(presence), Some(bytes))
        }
        Ok(None) => (artifact(Presence::Missing), None),
        Err(e) => (artifact(Presence::Refused(e)), None),
    }
}

fn split_ref(reference: &str) -> Result<(&str, &str)> {
    let refuse = || format!("{reference:?} is not a Library:Name reference");
    let (lib, name) = reference.split_once(':').ok_or_else(refuse)?;
    let plain =
        |s: &str| !s.is_empty() && !s.starts_with('.') && !s.contains(['/', '\\', '\0', ':']);
    if plain(lib) && plain(name) {
        Ok((lib, name))
    } else {
        Err(refuse())
    }
}

struct SymbolPin {
    number: String,
    name: String,
    kind: String,
    unit: u8,
}
struct SymbolInfo {
    pins: Vec<SymbolPin>,
    properties: BTreeMap<String, String>,
    duplicate: Option<String>,
}

fn read_symbol(text: &str, wanted: &str) -> Result<SymbolInfo> {
    let root = library::parse(text)?;
    if root.get(0)? != "kicad_symbol_lib" {
        return Err("not a KiCad symbol library".into());
    }
    let mut found = root
        .children("symbol")
        .filter(|s| s.get(1).ok() == Some(wanted));
    let symbol = found
        .next()
        .ok_or_else(|| format!("symbol {wanted} absent from its library"))?;
    if found.next().is_some() {
        return Err(format!("symbol {wanted} is ambiguous"));
    }
    if symbol.children("extends").next().is_some() {
        return Err(format!(
            "symbol {wanted} derives from another symbol (unsupported)"
        ));
    }
    let mut properties = BTreeMap::new();
    for p in symbol.children("property") {
        if let (Ok(k), Ok(v)) = (p.get(1), p.get(2)) {
            properties.insert(k.to_string(), v.to_string());
        }
    }
    let mut pins = Vec::new();
    let mut seen = BTreeSet::new();
    let mut duplicate = None;
    for unit in std::iter::once(symbol).chain(symbol.children("symbol")) {
        let drawn = unit_of(unit, wanted);
        for pin in unit.children("pin") {
            let number = pin.child("number")?.get(1)?.to_string();
            let name = pin
                .child("name")
                .and_then(|n| n.get(1))
                .unwrap_or("~")
                .to_string();
            let kind = pin.get(1)?.to_string();
            if !seen.insert(number.clone()) {
                if duplicate.is_none() {
                    duplicate = Some(number);
                }
                continue;
            }
            pins.push(SymbolPin {
                number,
                name,
                kind,
                unit: drawn,
            });
            if pins.len() > PINS {
                return Err("too many symbol pins".into());
            }
        }
    }
    Ok(SymbolInfo {
        pins,
        properties,
        duplicate,
    })
}

fn unit_of(node: &library::S, symbol: &str) -> u8 {
    node.get(1)
        .ok()
        .and_then(|name| {
            let (unit, _style) = name
                .strip_prefix(symbol)?
                .strip_prefix('_')?
                .split_once('_')?;
            unit.parse().ok()
        })
        .unwrap_or(0)
}

struct FootprintInfo {
    pads: Vec<String>,
    models: Vec<String>,
}

fn read_footprint(text: &str, wanted: &str) -> Result<FootprintInfo> {
    let root = library::parse(text)?;
    if root.get(0)? != "footprint" || root.get(1)? != wanted {
        return Err(format!("not the KiCad footprint {wanted}"));
    }
    let mut pads = Vec::new();
    for pad in root.children("pad") {
        let number = pad.get(1)?.to_string();
        if !pads.contains(&number) {
            pads.push(number);
        }
    }
    let models = root
        .children("model")
        .filter_map(|m| m.get(1).ok().map(String::from))
        .collect();
    Ok(FootprintInfo { pads, models })
}

pub(super) fn model_path(path: &str) -> Option<String> {
    let rest = match path.strip_prefix("${") {
        Some(after) => {
            let (var, rest) = after.split_once('}')?;
            let known =
                var == "KISYS3DMOD" || (var.starts_with("KICAD") && var.ends_with("3DMODEL_DIR"));
            if !known {
                return None;
            }
            rest.strip_prefix('/')?
        }
        None => path,
    };
    plain_relative(rest).then(|| rest.to_string())
}

fn pairs(text: &str, what: &str) -> Result<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for pair in text.split_whitespace() {
        let (from, to) = pair
            .split_once('=')
            .filter(|(a, b)| !a.is_empty() && !b.is_empty())
            .ok_or_else(|| format!("{what} entry {pair:?} is not pin=terminal"))?;
        if map.insert(from.to_string(), to.to_string()).is_some() {
            return Err(format!("{what} maps symbol pin {from} twice"));
        }
        if map.len() > PINS {
            return Err(format!("{what} is too long"));
        }
    }
    Ok(map)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Association {
    pins: Vec<String>,
    pads: Vec<String>,
}

fn associations(text: &str) -> Result<Vec<Association>> {
    let mut out = Vec::new();
    let mut pins = BTreeSet::new();
    let mut pads = BTreeSet::new();
    for token in text.split_whitespace() {
        let (left, right) = token
            .split_once('=')
            .ok_or_else(|| format!("pin map entry {token:?} is not pins=pads"))?;
        if right.is_empty() {
            return Err(format!("pin map entry {token:?} names no pad"));
        }
        if right.contains('=') {
            return Err(format!("pin map entry {token:?} has more than one ="));
        }
        let from: Vec<&str> = if left.is_empty() {
            Vec::new()
        } else {
            left.split('+').collect()
        };
        let to: Vec<&str> = right.split(',').collect();
        if from.iter().chain(&to).any(|name| name.is_empty()) {
            return Err(format!("pin map entry {token:?} has an empty pin or pad name"));
        }
        for pin in &from {
            if !pins.insert(*pin) {
                return Err(format!("pin map names symbol pin {pin} twice"));
            }
        }
        for pad in &to {
            if !pads.insert(*pad) {
                return Err(format!("pin map names pad {pad} twice"));
            }
        }
        if pins.len() > PINS || pads.len() > PINS {
            return Err("pin map is too long".into());
        }
        out.push(Association {
            pins: from.into_iter().map(String::from).collect(),
            pads: to.into_iter().map(String::from).collect(),
        });
    }
    Ok(out)
}

fn subckt_pins(text: &str, name: &str) -> Option<Vec<String>> {
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix('+') {
            if let Some(last) = lines.last_mut() {
                last.push(' ');
                last.push_str(rest);
            }
            continue;
        }
        lines.push(line.to_string());
    }
    lines.iter().find_map(|line| {
        let mut words = line.split_whitespace();
        if !words.next()?.eq_ignore_ascii_case(".subckt")
            || !words.next()?.eq_ignore_ascii_case(name)
        {
            return None;
        }
        Some(
            words
                .take_while(|w| !w.contains('=') && !w.eq_ignore_ascii_case("params:"))
                .map(String::from)
                .collect(),
        )
    })
}

fn role(kind: &str, name: &str, references: &[String]) -> Option<Role> {
    let reference = references.iter().any(|r| r.eq_ignore_ascii_case(name));
    Some(match kind {
        "input" => Role::Input,
        "output" => Role::Output,
        "passive" => Role::Passive,
        "power_in" if reference => Role::Reference,
        "power_in" => Role::Supply,
        "power_out" if reference => Role::ReferenceSource,
        "power_out" => Role::PowerSource,
        _ => return None,
    })
}

fn natural(number: &str) -> (u8, u64, String) {
    match number.parse::<u64>() {
        Ok(n) => (0, n, String::new()),
        Err(_) => (1, 0, number.to_string()),
    }
}

fn license(rights: &Rights) -> &str {
    rights.license.as_deref().unwrap_or("license not stated")
}

type Source = Option<(String, String)>;

#[derive(Default)]
struct Found {
    artifacts: Vec<Artifact>,
    loaded: Vec<Loaded>,
    problems: Vec<String>,
}

impl Found {
    fn source(
        &mut self,
        kind: ArtifactKind,
        reference: &str,
        root: &Path,
        rel: impl Fn(&str, &str) -> String,
        rights: &Rights,
    ) -> Source {
        let (lib, name) = match split_ref(reference) {
            Ok(v) => v,
            Err(e) => {
                self.artifacts.push(Artifact {
                    kind,
                    reference: reference.to_string(),
                    path: String::new(),
                    presence: Presence::Refused(e.clone()),
                    rights: rights.clone(),
                });
                self.problems.push(format!("{}: {e}", kind.name()));
                return None;
            }
        };
        let path = rel(lib, name);
        let (artifact, bytes) = load(kind, reference, root, &path, BYTE_LIMIT as u64, rights);
        self.artifacts.push(artifact);
        let Some(bytes) = bytes else {
            self.problems
                .push(format!("{} {path} unavailable", kind.name()));
            return None;
        };
        match String::from_utf8(bytes) {
            Ok(text) => {
                self.loaded.push(Loaded {
                    kind,
                    path,
                    bytes: text.as_bytes().to_vec(),
                });
                Some((name.to_string(), text))
            }
            Err(_) => {
                self.problems
                    .push(format!("{} {path} is not UTF-8", kind.name()));
                None
            }
        }
    }
}

fn import_part(
    entry: &Entry,
    cx: &Context<'_>,
    pins: &[PinRow],
    symbol: &Source,
    footprint: &Source,
    problems: &[String],
) -> Result<(Manifest, Part)> {
    if let Some(first) = problems.first() {
        return Err(first.clone());
    }
    let (symbol_name, symbol_text) = symbol.as_ref().ok_or("symbol unavailable")?;
    let (footprint_name, footprint_text) = footprint.as_ref().ok_or("footprint unavailable")?;
    let manifest = Manifest {
        library: format!("{}/{}/{}", cx.name, entry.library, entry.key),
        revision: entry
            .revision
            .clone()
            .unwrap_or_else(|| cx.revision.to_string()),
        symbol: symbol_name.clone(),
        footprint: footprint_name.clone(),
        license: format!(
            "symbol {} · footprint {}",
            license(&entry.rights.symbol),
            license(&entry.rights.footprint)
        ),
        mappings: pins
            .iter()
            .map(|p| Mapping {
                terminal: p.terminal,
                pins: p.pins.clone(),
                pads: p.pads.clone(),
                role: p.role.clone().unwrap_or(Role::Passive),
                required: true,
                model_pin: match &p.model_pin {
                    ModelPin::Mapped(m) => Some(m.clone()),
                    _ => None,
                },
                unused: p.unused,
                unit: p.unit,
            })
            .collect(),
    };
    let part = library::import(&manifest, symbol_text, footprint_text)?;
    Ok((manifest, part))
}

pub(crate) fn inspect(
    entry: &Entry,
    cx: &Context<'_>,
) -> (Inspection, Result<(Manifest, Part)>, Vec<Loaded>) {
    let mut found = Found::default();
    let mut notices = Vec::new();
    if entry.revision.is_none() {
        notices.push(format!(
            "revision not stated: pinned to the catalogue file {}",
            cx.revision
        ));
    }
    for u in &entry.unreadable {
        notices.push(format!("parameter {u}"));
    }

    let symbol = found.source(
        ArtifactKind::Symbol,
        &entry.symbol,
        &cx.roots.symbols,
        |lib, _| format!("{lib}.kicad_sym"),
        &entry.rights.symbol,
    );
    let symbol_info = match &symbol {
        Some((name, text)) => match read_symbol(text, name) {
            Ok(info) => Some(info),
            Err(e) => {
                found.problems.push(e);
                None
            }
        },
        None => None,
    };
    let footprint = found.source(
        ArtifactKind::Footprint,
        &entry.footprint,
        &cx.roots.footprints,
        |lib, name| format!("{lib}.pretty/{name}.kicad_mod"),
        &entry.rights.footprint,
    );
    let footprint_info = match &footprint {
        Some((name, text)) => match read_footprint(text, name) {
            Ok(info) => Some(info),
            Err(e) => {
                found.problems.push(e);
                None
            }
        },
        None => None,
    };

    if let Some(info) = &footprint_info {
        if info.models.len() > MODELS {
            notices.push(format!(
                "the footprint names {} 3D models: only the first {MODELS} are read",
                info.models.len()
            ));
        }
        for path in info.models.iter().take(MODELS) {
            match model_path(path) {
                Some(rel) => {
                    let (artifact, bytes) = load(
                        ArtifactKind::Model3d,
                        path,
                        &cx.roots.models,
                        &rel,
                        MODEL_LIMIT,
                        &entry.rights.model,
                    );
                    found.artifacts.push(artifact);
                    if let Some(bytes) = bytes {
                        found.loaded.push(Loaded {
                            kind: ArtifactKind::Model3d,
                            path: rel,
                            bytes,
                        });
                    }
                }
                None => found.artifacts.push(Artifact {
                    kind: ArtifactKind::Model3d,
                    reference: path.clone(),
                    path: String::new(),
                    presence: Presence::Refused("model path outside the library roots".into()),
                    rights: entry.rights.model.clone(),
                }),
            }
        }
    }

    let mut simulation = None;
    let mut model_map: Option<BTreeMap<String, String>> = None;
    let properties = symbol_info.as_ref().map(|s| &s.properties);
    if let Some(props) = properties
        && let Some(device) = props.get("Sim.Device")
    {
        let name = props.get("Sim.Name").cloned();
        let library = props.get("Sim.Library").cloned();
        let mut declared = match device.to_ascii_uppercase().as_str() {
            "R" | "C" | "L" => Some(vec!["+".to_string(), "-".to_string()]),
            "D" => Some(vec!["A".to_string(), "K".to_string()]),
            _ => None,
        };
        if let Some(rel) = &library {
            let (artifact, bytes) = load(
                ArtifactKind::Simulation,
                rel,
                &cx.roots.simulation,
                rel,
                BYTE_LIMIT as u64,
                &entry.rights.simulation,
            );
            found.artifacts.push(artifact);
            if let Some(bytes) = bytes {
                if device.eq_ignore_ascii_case("SUBCKT") {
                    let text = String::from_utf8_lossy(&bytes);
                    declared = name.as_deref().and_then(|n| subckt_pins(&text, n));
                    if declared.is_none() {
                        notices.push(format!(
                            "simulation model {rel}: subcircuit {} not found",
                            name.as_deref().unwrap_or("(unnamed)")
                        ));
                    }
                }
                found.loaded.push(Loaded {
                    kind: ArtifactKind::Simulation,
                    path: rel.clone(),
                    bytes,
                });
            }
        }
        model_map = Some(match props.get("Sim.Pins").map(|t| pairs(t, "Sim.Pins")) {
            Some(Ok(map)) => map,
            Some(Err(e)) => {
                notices.push(e);
                BTreeMap::new()
            }
            None => {
                notices.push("Sim.Pins not stated: no symbol pin is mapped to the model".into());
                BTreeMap::new()
            }
        });
        simulation = Some(SimModel {
            device: device.clone(),
            name,
            library,
            declared_pins: declared,
        });
    } else if symbol_info.is_some() {
        notices.push("no simulation model declared".into());
    }

    let explicit = match entry.pin_map.as_deref().map(associations) {
        Some(Ok(list)) => Some(list),
        Some(Err(e)) => {
            found.problems.push(e);
            Some(Vec::new())
        }
        None => None,
    };
    let mapping = if explicit.is_some() {
        MappingSource::Field
    } else {
        MappingSource::SameNumber
    };
    let pads: &[String] = footprint_info
        .as_ref()
        .map(|f| f.pads.as_slice())
        .unwrap_or_default();
    let mut pins = Vec::new();
    if let Some(info) = &symbol_info {
        let by_number: BTreeMap<&str, &SymbolPin> =
            info.pins.iter().map(|p| (p.number.as_str(), p)).collect();
        let units: BTreeSet<u8> = info
            .pins
            .iter()
            .map(|p| p.unit)
            .filter(|u| *u != 0)
            .collect();
        let mut terminals: Vec<(Vec<String>, Vec<String>)> = Vec::new();
        match &explicit {
            Some(list) => {
                for a in list {
                    let mut kept = Vec::new();
                    for p in &a.pins {
                        if by_number.contains_key(p.as_str()) {
                            kept.push(p.clone());
                        } else {
                            notices.push(format!(
                                "pin map names symbol pin {p}, which the symbol lacks"
                            ));
                        }
                    }
                    if kept.is_empty() && !a.pins.is_empty() {
                        continue;
                    }
                    terminals.push((kept, a.pads.clone()));
                }
                for p in &info.pins {
                    if !list.iter().any(|a| a.pins.contains(&p.number)) {
                        terminals.push((vec![p.number.clone()], Vec::new()));
                    }
                }
            }
            None => {
                for p in &info.pins {
                    terminals.push((vec![p.number.clone()], vec![p.number.clone()]));
                }
            }
        }
        terminals.sort_by_key(|(numbers, stated)| match numbers.first() {
            Some(first) => (false, natural(first)),
            None => (true, natural(stated.first().map_or("", String::as_str))),
        });
        if let Some(d) = &info.duplicate {
            found.problems.push(format!(
                "symbol pin {d} appears more than once (alternate body styles are not supported)"
            ));
        }
        for (i, (numbers, stated)) in terminals.into_iter().enumerate() {
            let unused = numbers.is_empty();
            let label = if unused {
                format!("={}", stated.join(","))
            } else {
                numbers.join("+")
            };
            let drawn: Vec<&SymbolPin> = numbers
                .iter()
                .filter_map(|n| by_number.get(n.as_str()).copied())
                .collect();
            let role_of = |p: &SymbolPin| role(&p.kind, &p.name, &cx.profile.reference_pins);
            let row_role = match drawn.first() {
                Some(first) => role_of(*first),
                None => Some(Role::Passive),
            };
            if drawn.iter().skip(1).any(|p| role_of(*p) != row_role) {
                found.problems.push(format!(
                    "terminal {label}: its symbol pins have different roles"
                ));
            }
            let model_pin = match &model_map {
                None => ModelPin::NoModel,
                Some(_) if unused => ModelPin::NoModel,
                Some(map) => {
                    let mut mapped = numbers.iter().filter_map(|n| map.get(n));
                    match mapped.next() {
                        None => ModelPin::Missing,
                        Some(m) => {
                            if mapped.any(|other| other != m) {
                                found.problems.push(format!(
                                    "terminal {label}: its symbol pins map to different model \
                                     pins"
                                ));
                            }
                            ModelPin::Mapped(m.clone())
                        }
                    }
                }
            };
            if explicit.is_some() && footprint_info.is_some() {
                for d in stated.iter().filter(|d| !pads.contains(*d)) {
                    found
                        .problems
                        .push(format!("pin map names pad {d}, which the footprint lacks"));
                }
            }
            let (name, kind) = match drawn.first() {
                Some(first) => (first.name.clone(), first.kind.clone()),
                None => (
                    format!("unused {}", stated.first().map_or("", String::as_str)),
                    "unused".to_string(),
                ),
            };
            let unit = drawn
                .iter()
                .map(|p| p.unit)
                .find(|u| *u != 0)
                .filter(|_| units.len() > 1);
            if unit.is_some() && drawn.iter().any(|p| p.unit != 0 && Some(p.unit) != unit) {
                found.problems.push(format!(
                    "terminal {label}: its symbol pins are drawn in different units"
                ));
            }
            pins.push(PinRow {
                terminal: i as Id + 1,
                symbol_pin: numbers.first().cloned().unwrap_or_default(),
                name,
                kind,
                pad: stated.iter().find(|d| pads.contains(*d)).cloned(),
                role: row_role,
                model_pin,
                pins: numbers,
                pads: stated,
                unit,
                unused,
            });
        }
        for from in model_map.iter().flat_map(|m| m.keys()) {
            if !by_number.contains_key(from.as_str()) {
                notices.push(format!(
                    "Sim.Pins names symbol pin {from}, which the symbol lacks"
                ));
            }
        }
    }
    let declared = simulation
        .as_ref()
        .and_then(|s: &SimModel| s.declared_pins.as_ref());
    for p in &pins {
        match &p.model_pin {
            ModelPin::Missing => notices.push(format!(
                "symbol pin {} ({}) has no model pin",
                p.symbol_pin, p.name
            )),
            ModelPin::Mapped(m) => {
                if declared.is_some_and(|d| !d.contains(m)) {
                    notices.push(format!(
                        "symbol pin {} maps to model pin {m}, which the model does not declare",
                        p.symbol_pin
                    ));
                }
            }
            ModelPin::NoModel => {}
        }
        if p.role.is_none() {
            found.problems.push(format!(
                "pin {} ({}): {} pins are not supported",
                p.symbol_pin, p.name, p.kind
            ));
        }
        if explicit.is_some() && !p.unused && p.pads.is_empty() {
            found
                .problems
                .push(format!("symbol pin {} is not in the pin map", p.symbol_pin));
        } else if p.pad.is_none() {
            found.problems.push(if p.unused {
                format!("unused contact ={} has no pad", p.pads.join(","))
            } else {
                format!("symbol pin {} has no pad", p.symbol_pin)
            });
        }
    }
    for d in declared.into_iter().flatten() {
        if !pins
            .iter()
            .any(|p| matches!(&p.model_pin, ModelPin::Mapped(m) if m == d))
        {
            notices.push(format!("model pin {d} has no symbol pin"));
        }
    }
    let unmapped_pads: Vec<String> = pads
        .iter()
        .filter(|pad| !pins.iter().any(|p| p.pads.contains(*pad)))
        .cloned()
        .collect();
    for pad in &unmapped_pads {
        found
            .problems
            .push(format!("footprint pad {pad:?} has no symbol pin"));
    }

    for a in &found.artifacts {
        let what = a.label();
        match &a.presence {
            Presence::Missing => notices.push(format!("{what}: file missing")),
            Presence::Refused(e) => notices.push(format!("{what}: {e}")),
            Presence::Present { .. } => {}
        }
        if a.rights.license.is_none() {
            notices.push(format!("{what}: license not stated"));
        }
        if a.rights.local_use != Permission::Allowed {
            notices.push(format!("{what}: local use {}", a.rights.local_use.says()));
        }
        if a.rights.redistribute != Permission::Allowed {
            notices.push(format!(
                "{what}: redistribution {}",
                a.rights.redistribute.says()
            ));
        }
    }

    let imported = import_part(entry, cx, &pins, &symbol, &footprint, &found.problems);
    let import = match &imported {
        Ok(_) => Ok(()),
        Err(e) => {
            notices.push(format!("not importable: {e}"));
            Err(e.clone())
        }
    };
    let inspection = Inspection {
        artifacts: found.artifacts,
        pins,
        mapping,
        unmapped_pads,
        simulation,
        import,
        notices,
    };
    (inspection, imported, found.loaded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_paths_stay_below_the_model_root() {
        assert_eq!(
            model_path("${KICAD8_3DMODEL_DIR}/Lib.3dshapes/R.wrl").as_deref(),
            Some("Lib.3dshapes/R.wrl")
        );
        assert_eq!(
            model_path("Lib.3dshapes/R.step").as_deref(),
            Some("Lib.3dshapes/R.step")
        );
        for refused in [
            "/usr/share/kicad/R.wrl",
            "${HOME}/R.wrl",
            "${KICAD8_3DMODEL_DIR}/../R.wrl",
            "${KICAD8_3DMODEL_DIR}",
        ] {
            assert_eq!(model_path(refused), None, "{refused}");
        }
    }

    #[test]
    fn subcircuit_terminals_are_read_with_continuations() {
        let lib = "* x\n.SUBCKT amp IN+ IN-\n+ OUT VCC params: gain=1\n.ends\n";
        assert_eq!(
            subckt_pins(lib, "AMP"),
            Some(["IN+", "IN-", "OUT", "VCC"].map(String::from).to_vec())
        );
        assert_eq!(subckt_pins(lib, "other"), None);
    }

    #[test]
    fn pin_pairs_and_references() {
        let map = pairs("1=+ 2=-", "Sim.Pins").unwrap();
        assert_eq!(map.get("2").map(String::as_str), Some("-"));
        assert!(pairs("1=+ 1=-", "Sim.Pins").is_err());
        assert!(pairs("1+", "Sim.Pins").is_err());
        assert!(split_ref("Lib:Name").is_ok());
        for bad in ["Lib", "../x:y", "Lib:a/b", ":Name", "Lib:"] {
            assert!(split_ref(bad).is_err(), "{bad}");
        }
        let refs = ["GND".to_string()];
        assert_eq!(role("power_in", "gnd", &refs), Some(Role::Reference));
        assert_eq!(role("power_in", "VCC", &refs), Some(Role::Supply));
        assert_eq!(role("open_collector", "DIS", &refs), None);
    }

    fn strings(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn the_pin_map_states_explicit_associations() {
        assert_eq!(
            associations("1=1 2=2").unwrap(),
            [
                Association {
                    pins: strings(&["1"]),
                    pads: strings(&["1"]),
                },
                Association {
                    pins: strings(&["2"]),
                    pads: strings(&["2"]),
                },
            ]
        );
        let split = associations(" 1=1\t3+5=3,5,EP  =4 ").unwrap();
        assert_eq!(split.len(), 3);
        assert_eq!(
            split[1],
            Association {
                pins: strings(&["3", "5"]),
                pads: strings(&["3", "5", "EP"]),
            }
        );
        assert_eq!(
            split[2],
            Association {
                pins: Vec::new(),
                pads: strings(&["4"]),
            }
        );
        assert!(associations("").unwrap().is_empty());

        for (map, refusal) in [
            ("3=3 3=5", "symbol pin 3 twice"),
            ("3+3=3", "symbol pin 3 twice"),
            ("1=1 2=1", "pad 1 twice"),
            ("3+5=3,EP =EP", "pad EP twice"),
            ("1=", "names no pad"),
            ("=", "names no pad"),
            ("1=1,", "empty pin or pad name"),
            ("+5=5", "empty pin or pad name"),
            ("1+=1", "empty pin or pad name"),
            ("12", "is not pins=pads"),
            ("1=2=3", "more than one ="),
        ] {
            let why = associations(map).unwrap_err();
            assert!(why.contains(refusal), "{map}: {why}");
        }
    }

    #[test]
    fn a_sub_symbol_names_its_unit() {
        let unit = |text: &str| unit_of(&library::parse(text).unwrap(), "U_Test");
        assert_eq!(unit("(symbol \"U_Test_2_1\")"), 2);
        assert_eq!(unit("(symbol \"U_Test_0_1\")"), 0);
        assert_eq!(unit("(symbol \"U_Test\")"), 0);
        assert_eq!(unit("(symbol \"Other_1_1\")"), 0);
    }
}
