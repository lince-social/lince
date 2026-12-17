//! The inert inspection of one catalogue row: its symbol, footprint, 3D model and simulation model
//! files read bounded from their library roots and hashed, never executed; its pins with their
//! pads, logical roles and model pins; the rights of each artifact; and everything missing or
//! unsupported said explicitly. A part whose pins or lands the importer cannot take stays
//! inspectable.
use super::{Capability, Context, Entry, hex, plain_relative, read_bounded};
use crate::library::{self, BYTE_LIMIT, Manifest, Mapping};
use crate::{Id, Part, Result, Role};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// One 3D model file's size limit.
const MODEL_LIMIT: u64 = 8 << 20;
/// 3D models one footprint may name.
const MODELS: usize = 8;
/// Pins one symbol may have.
const PINS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Permission {
    Allowed,
    Denied,
    NotStated,
}

impl Permission {
    /// "yes", "true", "allowed" or "1"; "no", "false", "denied" or "0"; anything else is not
    /// stated. Downloadable is not redistributable.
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

/// One artifact's rights, separately for keeping it locally and passing it on.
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

/// One file a part depends on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub kind: ArtifactKind,
    /// As the catalogue or the file names it (`Library:Name`, a model path).
    pub reference: String,
    /// Below its library root; empty when the reference could not be resolved.
    pub path: String,
    pub presence: Presence,
    pub rights: Rights,
}

impl Artifact {
    /// The artifact's kind and path (or reference).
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
    /// The part declares a model but not this pin's terminal in it.
    Missing,
    /// The part declares no model.
    NoModel,
}

/// One logical terminal: symbol pin, pad, role and model pin, each from its own source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinRow {
    pub terminal: Id,
    pub symbol_pin: String,
    pub name: String,
    /// KiCad's electrical type.
    pub kind: String,
    pub pad: Option<String>,
    /// `None` for an electrical type the importer does not take.
    pub role: Option<Role>,
    pub model_pin: ModelPin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MappingSource {
    /// The catalogue's pin map field.
    Field,
    /// KiCad's convention: a pin goes to the pad with its number.
    SameNumber,
}

/// A simulation model as the symbol declares it (`Sim.Device`, `Sim.Name`, `Sim.Library`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimModel {
    pub device: String,
    pub name: Option<String>,
    pub library: Option<String>,
    /// The terminals the device or subcircuit declares; `None` when they could not be read.
    pub declared_pins: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inspection {
    pub artifacts: Vec<Artifact>,
    pub pins: Vec<PinRow>,
    pub mapping: MappingSource,
    pub unmapped_pads: Vec<String>,
    pub simulation: Option<SimModel>,
    /// Whether [`crate::library::import`] accepts the part, and why not.
    pub import: std::result::Result<(), String>,
    /// Everything missing, unstated or unsupported, in words.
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
                        .all(|p| matches!(p.model_pin, ModelPin::Mapped(_)))
            }
            Capability::Importable => self.import.is_ok(),
        }
    }
}

/// A file read for the closure.
#[derive(Debug)]
pub(crate) struct Loaded {
    pub kind: ArtifactKind,
    pub path: String,
    pub bytes: Vec<u8>,
}

/// Reads one artifact below `root`.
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

/// `Library:Name`, both plain file names.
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
            pins.push(SymbolPin { number, name, kind });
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

/// A footprint's model path below the 3D model root: after one of KiCad's 3D model variables, or
/// plain relative. Absolute paths and other variables are refused.
fn model_path(path: &str) -> Option<String> {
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

/// `a=b c=d` pairs (KiCad's `Sim.Pins`, the catalogue's pin map).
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

/// The terminals of `.subckt name ...` in a SPICE library, continuation lines joined.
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

/// The logical role of a KiCad electrical type; power pins named as references are references.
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

/// A symbol or footprint read as text: its name in the file and its text.
type Source = Option<(String, String)>;

/// What the inspection has read so far.
#[derive(Default)]
struct Found {
    artifacts: Vec<Artifact>,
    loaded: Vec<Loaded>,
    /// Reasons the importer cannot take the part.
    problems: Vec<String>,
}

impl Found {
    /// Reads a `Library:Name` artifact of `kind` at `rel(lib, name)` below `root`, as text.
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
                pins: vec![p.symbol_pin.clone()],
                pads: vec![p.pad.clone().unwrap_or_default()],
                role: p.role.clone().unwrap_or(Role::Passive),
                required: true,
                model_pin: match &p.model_pin {
                    ModelPin::Mapped(m) => Some(m.clone()),
                    _ => None,
                },
                unused: false,
                unit: None,
            })
            .collect(),
    };
    let part = library::import(&manifest, symbol_text, footprint_text)?;
    Ok((manifest, part))
}

/// Inspects a row's files; the import result is 066's importer over them.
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

    // 3D models, as the footprint names them.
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

    // The simulation model the symbol declares, and its pins.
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

    // Pins, pads and model pins.
    let explicit = match entry.pin_map.as_deref().map(|t| pairs(t, "pin map")) {
        Some(Ok(map)) => Some(map),
        Some(Err(e)) => {
            found.problems.push(e);
            Some(BTreeMap::new())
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
        let mut order: Vec<&SymbolPin> = info.pins.iter().collect();
        order.sort_by_key(|p| natural(&p.number));
        for (i, p) in order.into_iter().enumerate() {
            let candidate = match &explicit {
                Some(map) => map.get(&p.number).cloned(),
                None => Some(p.number.clone()),
            };
            let pad = candidate.filter(|pad| pads.contains(pad));
            let model_pin = match &model_map {
                None => ModelPin::NoModel,
                Some(map) => map
                    .get(&p.number)
                    .map_or(ModelPin::Missing, |m| ModelPin::Mapped(m.clone())),
            };
            pins.push(PinRow {
                terminal: i as Id + 1,
                symbol_pin: p.number.clone(),
                name: p.name.clone(),
                kind: p.kind.clone(),
                pad,
                role: role(&p.kind, &p.name, &cx.profile.reference_pins),
                model_pin,
            });
        }
        if let Some(d) = &info.duplicate {
            found.problems.push(format!(
                "symbol pin {d} appears more than once (alternate body styles are not supported)"
            ));
        }
        for (map, what) in [(&explicit, "pin map"), (&model_map, "Sim.Pins")] {
            for from in map.iter().flat_map(|m| m.keys()) {
                if !info.pins.iter().any(|p| p.number == *from) {
                    notices.push(format!(
                        "{what} names symbol pin {from}, which the symbol lacks"
                    ));
                }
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
        if p.pad.is_none() {
            found
                .problems
                .push(format!("symbol pin {} has no pad", p.symbol_pin));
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
        .filter(|pad| !pins.iter().any(|p| p.pad.as_ref() == Some(*pad)))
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
}
