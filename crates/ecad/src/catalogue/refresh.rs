//! A library part pinned, forked locally and refreshed against its source (Workspace stage 114,
//! D09.3, DEB.7, ELB.T04).
//!
//! A [`Fork`] holds the pinned imported revision (the part's locally permitted closure, every file
//! with its hash) and a local layer over it: the same comparable fields, which local edits change.
//! The fields are the symbol and footprint (names and file hashes), the license, every catalogue
//! field, and per terminal its pads, further symbol pins, unit, role, requirement, model pin and
//! whether it is unused. A terminal is identified by its first symbol pin number, the source's
//! stable id (`=` and its first pad for a contact with no symbol pin); its name is shown, never
//! matched, so a renamed pin keeps its terminal and a renumbered one is reported, not remapped by
//! name.
//!
//! A refresh compares three revisions as an overlay over the held document revision: the pinned
//! source, the upstream update and the local layer. Only fields that differ are listed, each with
//! its outcome: taken from upstream, kept local, changed alike, or a conflict the user settles.
//! Nothing is applied until [`Fork::accept`] writes the merged part as one document revision; the
//! fork is then pinned to the upstream revision with the merged fields as its local layer.
//! [`Fork::undo`] applies the guarded inverse as a new revision and restores the fork.
use super::{ArtifactKind, Field, Package, PinRow};
use crate::library::{self, Manifest, Mapping};
use crate::{Document, Id, Part, Pin, Result, Role};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const SCHEMA: u16 = 1;
/// A saved fork's size limit: its pinned closure and its local layer.
const FORK_LIMIT: usize = 34 << 20;

/// A terminal's mapped attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PinField {
    /// Its package contacts, joined by `,`: one pad reads as before.
    Pad,
    Role,
    Required,
    ModelPin,
    /// Every symbol pin, joined by `+`; stated only for a terminal on more than one.
    Pins,
    /// The symbol unit it is drawn in; stated only for a split symbol.
    Unit,
    /// `yes` for a package contact left unused by design; stated only then.
    Unused,
}

impl PinField {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pad => "pad",
            Self::Role => "role",
            Self::Required => "required",
            Self::ModelPin => "model pin",
            Self::Pins => "pins",
            Self::Unit => "unit",
            Self::Unused => "unused",
        }
    }
}

/// One comparable field of a part definition.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Key {
    /// The symbol's name in its library file.
    Symbol,
    /// The footprint's name.
    Footprint,
    /// The SHA-256 of the symbol library file.
    SymbolFile,
    /// The SHA-256 of the footprint file.
    FootprintFile,
    License,
    /// A catalogue field, by its configured name.
    Field(String),
    /// An attribute of the terminal whose first symbol pin has this number; for a contact left
    /// unused, `=` and its first pad (`=4`), which no pin number collides with.
    Pin(String, PinField),
}

impl Key {
    pub fn describe(&self) -> String {
        match self {
            Self::Symbol => "symbol".into(),
            Self::Footprint => "footprint".into(),
            Self::SymbolFile => "symbol file".into(),
            Self::FootprintFile => "footprint file".into(),
            Self::License => "license".into(),
            Self::Field(name) => format!("field {name}"),
            Self::Pin(pin, field) => match pin.strip_prefix('=') {
                Some(pad) => format!("unused contact {pad} {}", field.name()),
                None => format!("pin {pin} {}", field.name()),
            },
        }
    }
    /// Fields that follow the source revision's files; they are not forked locally.
    fn source(&self) -> bool {
        matches!(
            self,
            Self::Symbol | Self::Footprint | Self::SymbolFile | Self::FootprintFile
        )
    }
    fn file(&self) -> bool {
        matches!(self, Self::SymbolFile | Self::FootprintFile)
    }
}

/// A map with structured keys, saved as a list of pairs.
mod as_pairs {
    use super::Key;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::collections::BTreeMap;

    pub fn serialize<S: Serializer>(
        map: &BTreeMap<Key, String>,
        s: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        s.collect_seq(map.iter())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<BTreeMap<Key, String>, D::Error> {
        let pairs: Vec<(Key, String)> = Vec::deserialize(d)?;
        Ok(pairs.into_iter().collect())
    }
}

/// One revision of a part definition: its comparable fields (an absent key is not stated or not
/// mapped) and its pins' names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Definition {
    #[serde(with = "as_pairs")]
    pub fields: BTreeMap<Key, String>,
    /// Symbol pin number → its name in the symbol file. Shown, never matched.
    pub names: BTreeMap<String, String>,
}

impl Definition {
    fn name(&self, pin: &str) -> &str {
        self.names.get(pin).map_or("unnamed", String::as_str)
    }
}

fn role_name(role: &Role) -> &'static str {
    match role {
        Role::Passive => "Passive",
        Role::Input => "Input",
        Role::Output => "Output",
        Role::PowerSource => "PowerSource",
        Role::Supply => "Supply",
        Role::ReferenceSource => "ReferenceSource",
        Role::Reference => "Reference",
    }
}

fn parse_role(name: &str) -> Option<Role> {
    Some(match name {
        "Passive" => Role::Passive,
        "Input" => Role::Input,
        "Output" => Role::Output,
        "PowerSource" => Role::PowerSource,
        "Supply" => Role::Supply,
        "ReferenceSource" => Role::ReferenceSource,
        "Reference" => Role::Reference,
        _ => return None,
    })
}

fn manifest_of(p: &Package) -> Result<&Manifest> {
    p.manifest
        .as_ref()
        .ok_or_else(|| match &p.inspection.import {
            Err(e) => format!("not importable: {e}"),
            Ok(()) => "without a manifest".to_string(),
        })
}

/// The key of a terminal: its first symbol pin, or `=` and its first pad for a contact with no
/// symbol pin.
fn terminal_key(map: &Mapping) -> String {
    if map.pins.is_empty() {
        format!("={}", map.pad())
    } else {
        map.pin().to_owned()
    }
}

/// The key of an inspected terminal, as [`terminal_key`] names its mapping.
fn row_key(row: &PinRow) -> String {
    if row.unused {
        let pad = row.pads.first().or(row.pad.as_ref());
        format!("={}", pad.map_or("", String::as_str))
    } else {
        row.symbol_pin.clone()
    }
}

/// Every association of `mappings` as fields, losslessly; returns each terminal's key with its
/// id, in the importer's order.
fn terminal_fields(
    mappings: &[Mapping],
    fields: &mut BTreeMap<Key, String>,
) -> Result<Vec<(String, Id)>> {
    let mut seen = BTreeSet::new();
    let mut order = Vec::with_capacity(mappings.len());
    for map in mappings {
        let key = terminal_key(map);
        if !seen.insert(key.clone()) {
            return Err(format!("terminal {key} is mapped twice"));
        }
        order.push((key.clone(), map.terminal));
        let at = |field| Key::Pin(key.clone(), field);
        fields.insert(at(PinField::Pad), map.pads.join(","));
        fields.insert(at(PinField::Role), role_name(&map.role).to_string());
        fields.insert(
            at(PinField::Required),
            String::from(if map.required { "yes" } else { "no" }),
        );
        if let Some(model) = &map.model_pin {
            fields.insert(at(PinField::ModelPin), model.clone());
        }
        if map.pins.len() > 1 {
            fields.insert(at(PinField::Pins), map.pins.join("+"));
        }
        if let Some(unit) = map.unit {
            fields.insert(at(PinField::Unit), unit.to_string());
        }
        if map.unused {
            fields.insert(at(PinField::Unused), "yes".to_string());
        }
    }
    Ok(order)
}

/// A package's definition, and its terminals' keys with their ids in the importer's order.
fn definition(p: &Package) -> Result<(Definition, Vec<(String, Id)>)> {
    let m = manifest_of(p)?;
    let mut fields = BTreeMap::new();
    fields.insert(Key::Symbol, m.symbol.clone());
    fields.insert(Key::Footprint, m.footprint.clone());
    fields.insert(Key::License, m.license.clone());
    for (kind, key) in [
        (ArtifactKind::Symbol, Key::SymbolFile),
        (ArtifactKind::Footprint, Key::FootprintFile),
    ] {
        let file = p
            .file(kind)
            .ok_or_else(|| format!("the {} is not in the closure", kind.name()))?;
        fields.insert(key, file.sha256.clone());
    }
    for (name, value) in &p.entry.fields {
        let text = match value {
            Field::Value(v) => v.clone(),
            Field::Empty => continue,
            Field::Unavailable => "(column unavailable)".to_string(),
            Field::Oversized => "(longer than 1,024 characters)".to_string(),
        };
        fields.insert(Key::Field(name.clone()), text);
    }
    let order = terminal_fields(&m.mappings, &mut fields)?;
    let names = p
        .inspection
        .pins
        .iter()
        .map(|r| (row_key(r), r.name.clone()))
        .collect();
    Ok((Definition { fields, names }, order))
}

/// The importer's manifest for a definition's fields with these terminal ids.
fn manifest(
    identity: &str,
    revision: String,
    fields: &BTreeMap<Key, String>,
    ids: &BTreeMap<String, Id>,
) -> Result<Manifest> {
    let get = |key: Key| {
        fields
            .get(&key)
            .cloned()
            .ok_or_else(|| format!("{} not stated", key.describe()))
    };
    let mut mappings = Vec::with_capacity(ids.len());
    for (pin, id) in ids {
        let at = |field| Key::Pin(pin.clone(), field);
        let role = get(at(PinField::Role))?;
        let unused_key = pin.starts_with('=');
        let pins: Vec<String> = match fields.get(&at(PinField::Pins)) {
            Some(all) => all.split('+').map(String::from).collect(),
            None if unused_key => Vec::new(),
            None => vec![pin.clone()],
        };
        if !unused_key && pins.first() != Some(pin) {
            return Err(format!(
                "pin {pin}: its pins {} do not start with it",
                pins.join("+")
            ));
        }
        let unit = match fields.get(&at(PinField::Unit)) {
            Some(unit) => Some(
                unit.parse::<u8>()
                    .map_err(|_| format!("pin {pin}: {unit} is not a symbol unit"))?,
            ),
            None => None,
        };
        mappings.push(Mapping {
            terminal: *id,
            pins,
            pads: get(at(PinField::Pad))?
                .split(',')
                .map(String::from)
                .collect(),
            role: parse_role(&role).ok_or_else(|| format!("pin {pin}: unknown role {role}"))?,
            required: get(at(PinField::Required))? == "yes",
            model_pin: fields.get(&at(PinField::ModelPin)).cloned(),
            unused: fields
                .get(&at(PinField::Unused))
                .is_some_and(|v| v == "yes"),
            unit,
        });
    }
    Ok(Manifest {
        library: identity.to_string(),
        revision,
        symbol: get(Key::Symbol)?,
        footprint: get(Key::Footprint)?,
        license: get(Key::License)?,
        mappings,
    })
}

/// The text of the file of `kind` whose hash is `sha256`, from the first package holding it.
fn file_text<'a>(packages: &[&'a Package], kind: ArtifactKind, sha256: &str) -> Result<&'a str> {
    let file = packages
        .iter()
        .copied()
        .find_map(|p: &'a Package| p.file(kind).filter(|f| f.sha256 == sha256))
        .ok_or_else(|| format!("the {} {sha256} is in no held closure", kind.name()))?;
    std::str::from_utf8(&file.bytes).map_err(|e| e.to_string())
}

/// A definition imported as a [`Part`] from the files of `packages`.
fn part_of(
    identity: &str,
    revision: String,
    fields: &BTreeMap<Key, String>,
    ids: &BTreeMap<String, Id>,
    packages: &[&Package],
) -> Result<Part> {
    let m = manifest(identity, revision, fields, ids)?;
    let sha = |key: Key| {
        fields
            .get(&key)
            .cloned()
            .ok_or_else(|| format!("{} not stated", key.describe()))
    };
    let symbol = file_text(packages, ArtifactKind::Symbol, &sha(Key::SymbolFile)?)?;
    let footprint = file_text(packages, ArtifactKind::Footprint, &sha(Key::FootprintFile)?)?;
    library::import(&m, symbol, footprint)
}

/// "3", or "3 + local" when the local layer differs from the source revision.
fn revision_label(source: &str, forked: bool) -> String {
    if forked {
        format!("{source} + local")
    } else {
        source.to_string()
    }
}

fn same(a: &Part, b: &Part) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}

/// How a field that differs compares across the three revisions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    /// Only upstream changed it.
    Upstream,
    /// Only the local layer changed it.
    Local,
    /// Both changed it to the same value.
    Alike,
    /// Both changed it differently: the user chooses.
    Conflict,
}

impl Outcome {
    pub fn says(self) -> &'static str {
        match self {
            Self::Upstream => "taken from upstream",
            Self::Local => "kept local",
            Self::Alike => "changed alike on both sides",
            Self::Conflict => "conflict",
        }
    }
    fn default_choice(self) -> Option<Choice> {
        match self {
            Self::Upstream | Self::Alike => Some(Choice::Upstream),
            Self::Local => Some(Choice::Local),
            Self::Conflict => None,
        }
    }
}

/// Which side's value a field takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Upstream,
    Local,
}

impl Choice {
    pub fn name(self) -> &'static str {
        match self {
            Self::Upstream => "upstream",
            Self::Local => "local",
        }
    }
}

/// `None` when the field is the same in all three; the outcome otherwise.
fn compare(
    base: Option<&String>,
    local: Option<&String>,
    upstream: Option<&String>,
) -> Option<Outcome> {
    if local == upstream {
        (local != base).then_some(Outcome::Alike)
    } else if upstream == base {
        Some(Outcome::Local)
    } else if local == base {
        Some(Outcome::Upstream)
    } else {
        Some(Outcome::Conflict)
    }
}

/// One field that differs, with its three values, its outcome and the value chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub key: Key,
    pub base: Option<String>,
    pub upstream: Option<String>,
    pub local: Option<String>,
    pub outcome: Outcome,
    /// `None` for a conflict not yet settled.
    pub choice: Option<Choice>,
}

impl Change {
    fn show<'a>(&self, value: &'a Option<String>) -> &'a str {
        match value.as_deref() {
            None => "none",
            Some(v) if self.key.file() => v.get(..19).unwrap_or(v),
            Some(v) => v,
        }
    }
    /// "pin 1 model pin: pinned none · upstream A · local K · conflict: choose upstream or local".
    pub fn describe(&self) -> String {
        let decision = match (self.outcome, self.choice) {
            (Outcome::Conflict, None) => "conflict: choose upstream or local".to_string(),
            (Outcome::Conflict, Some(c)) => format!("conflict settled: {} chosen", c.name()),
            (o, Some(c)) if Some(c) != o.default_choice() => {
                format!("{}, overridden: {} chosen", o.says(), c.name())
            }
            (o, _) => o.says().to_string(),
        };
        format!(
            "{}: pinned {} · upstream {} · local {} · {decision}",
            self.key.describe(),
            self.show(&self.base),
            self.show(&self.upstream),
            self.show(&self.local)
        )
    }
}

/// Terminals matched across a refresh by symbol pin number: the ids each upstream pin takes, the
/// pins upstream adds (fresh ids, never a removed terminal's) and the pinned pins it removes.
#[derive(Debug, PartialEq, Eq)]
struct Correspondence {
    ids: BTreeMap<String, Id>,
    added: Vec<String>,
    removed: Vec<(String, Id)>,
}

fn correspond(pinned: &BTreeMap<String, Id>, upstream: &[String]) -> Result<Correspondence> {
    let mut next = pinned.values().copied().max().unwrap_or(0);
    let mut ids = BTreeMap::new();
    let mut added = Vec::new();
    for pin in upstream {
        let id = match pinned.get(pin) {
            Some(id) => *id,
            None => {
                next = next.checked_add(1).ok_or("terminal ids exhausted")?;
                added.push(pin.clone());
                next
            }
        };
        if ids.insert(pin.clone(), id).is_some() {
            return Err(format!("upstream maps symbol pin {pin} twice"));
        }
    }
    let removed = pinned
        .iter()
        .filter(|(pin, _)| !ids.contains_key(*pin))
        .map(|(pin, id)| (pin.clone(), *id))
        .collect();
    Ok(Correspondence {
        ids,
        added,
        removed,
    })
}

/// A removed pin whose name an added pin carries: reported, never remapped by the name.
fn same_names(
    removed: &[(String, Id)],
    added: &[String],
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut out = Vec::new();
    for (old, id) in removed {
        let Some(name) = before.get(old) else {
            continue;
        };
        for new in added {
            if after.get(new) == Some(name) {
                out.push(format!(
                    "pin {old} ({name}, terminal {id}) was removed and pin {new} ({name}) added: \
                     a shared name is not a shared terminal, so nothing is remapped"
                ));
            }
        }
    }
    out
}

/// A local change to the fork's layer.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LocalEdit {
    /// Maps a symbol pin to a model terminal, or clears it.
    ModelPin {
        pin: String,
        model_pin: Option<String>,
    },
    Pad {
        pin: String,
        pad: String,
    },
    Role {
        pin: String,
        role: Role,
    },
    /// Sets or clears a catalogue field locally.
    Field {
        name: String,
        value: Option<String>,
    },
}

/// What the fork is pinned to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pinned {
    /// The part's identity: catalogue, library and key.
    pub source: String,
    pub revision: String,
    /// `sha256:` of the catalogue file when the revision was fetched.
    pub catalogue_revision: String,
    /// Each file of the closure: kind, path, SHA-256.
    pub files: Vec<(ArtifactKind, String, String)>,
}

/// A library part pinned to an imported revision with a local layer over it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fork {
    schema: u16,
    pinned: Package,
    base: Definition,
    local: Definition,
    /// Terminal key (its first symbol pin number, `=` and its first pad for an unused contact)
    /// → terminal id; stable across refreshes.
    ids: BTreeMap<String, Id>,
    /// Bumped by every local edit, accept and undo; a review of another version is stale.
    version: u64,
}

impl Fork {
    /// Pins an imported revision; the local layer starts equal to it.
    pub fn new(pinned: Package) -> Result<Self> {
        pinned.verify()?;
        let (base, order) = definition(&pinned)?;
        let fork = Self {
            schema: SCHEMA,
            local: base.clone(),
            base,
            ids: order.into_iter().collect(),
            pinned,
            version: 0,
        };
        fork.part()?;
        Ok(fork)
    }

    fn identity(&self) -> &str {
        self.pinned
            .manifest
            .as_ref()
            .map_or("", |m| m.library.as_str())
    }

    fn source_revision(&self) -> &str {
        self.pinned
            .manifest
            .as_ref()
            .map_or("", |m| m.revision.as_str())
    }

    pub fn pinned(&self) -> &Package {
        &self.pinned
    }

    pub fn pin(&self) -> Pinned {
        Pinned {
            source: self.identity().to_string(),
            revision: self.source_revision().to_string(),
            catalogue_revision: self.pinned.catalogue_revision.clone(),
            files: self
                .pinned
                .files
                .iter()
                .map(|f| (f.kind, f.path.clone(), f.sha256.clone()))
                .collect(),
        }
    }

    /// The pinned revision's definition.
    pub fn base(&self) -> &Definition {
        &self.base
    }

    /// The local layer.
    pub fn local(&self) -> &Definition {
        &self.local
    }

    pub fn ids(&self) -> &BTreeMap<String, Id> {
        &self.ids
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// The local layer's differences from the pinned revision, in words.
    pub fn local_changes(&self) -> Vec<String> {
        let keys: BTreeSet<&Key> = self
            .base
            .fields
            .keys()
            .chain(self.local.fields.keys())
            .collect();
        keys.into_iter()
            .filter(|k| self.base.fields.get(*k) != self.local.fields.get(*k))
            .map(|k| {
                let show = |v: Option<&String>| v.map_or("none", String::as_str).to_string();
                format!(
                    "{}: pinned {} → local {}",
                    k.describe(),
                    show(self.base.fields.get(k)),
                    show(self.local.fields.get(k))
                )
            })
            .collect()
    }

    fn part_with(&self, local: &Definition) -> Result<Part> {
        part_of(
            self.identity(),
            revision_label(self.source_revision(), local.fields != self.base.fields),
            &local.fields,
            &self.ids,
            &[&self.pinned],
        )
    }

    /// The part the local layer makes of the pinned files.
    pub fn part(&self) -> Result<Part> {
        self.part_with(&self.local)
    }

    /// Checks that `part_id` in the document is this fork's part.
    fn holds(&self, doc: &Document, part_id: Id) -> Result<()> {
        match doc.design().parts.get(&part_id) {
            Some(p) if p.library == self.identity() => Ok(()),
            Some(p) => Err(format!(
                "part {part_id} is {}, not {}",
                p.library,
                self.identity()
            )),
            None => Err(format!("the document has no part {part_id}")),
        }
    }

    /// Changes the local layer and writes the part it makes into the document as one revision;
    /// every instance of the part sees it. Returns the document revision.
    pub fn edit(&mut self, doc: &mut Document, part_id: Id, edit: LocalEdit) -> Result<u64> {
        self.edit_all(doc, part_id, [edit])
    }

    /// Validate the complete pin permutation before writing either revision.
    /// Changing a fully mapped footprint one pin at a time cannot work because
    /// every intermediate state would leave one pad unbound and one duplicated.
    pub fn edit_all(
        &mut self,
        doc: &mut Document,
        part_id: Id,
        edits: impl IntoIterator<Item = LocalEdit>,
    ) -> Result<u64> {
        let version = self.version.checked_add(1).ok_or("fork revision overflow")?;
        let mut local = self.local.clone();
        let mut touched = BTreeSet::new();
        for edit in edits {
            self.apply_local(&mut local, &mut touched, edit)?;
        }
        if touched.is_empty() {
            return Err("choose at least one fork edit".into());
        }
        let part = self.part_with(&local)?;
        self.holds(doc, part_id)?;
        let expected = doc.revision();
        doc.edit(expected, move |d| {
            d.parts.insert(part_id, part);
            Ok(())
        })?;
        self.local = local;
        self.version = version;
        Ok(doc.revision())
    }

    fn apply_local(
        &self,
        local: &mut Definition,
        touched: &mut BTreeSet<Key>,
        edit: LocalEdit,
    ) -> Result<()> {
        let (key, value) = match edit {
            LocalEdit::ModelPin { pin, model_pin } => {
                (Key::Pin(pin, PinField::ModelPin), model_pin)
            }
            LocalEdit::Pad { pin, pad } => (Key::Pin(pin, PinField::Pad), Some(pad)),
            LocalEdit::Role { pin, role } => (
                Key::Pin(pin, PinField::Role),
                Some(role_name(&role).to_string()),
            ),
            LocalEdit::Field { name, value } => {
                if name.trim().is_empty() {
                    return Err("choose a named catalogue field".into());
                }
                (Key::Field(name), value)
            }
        };
        if let Key::Pin(pin, _) = &key
            && !self.ids.contains_key(pin)
        {
            return Err(format!("the part has no symbol pin {pin}"));
        }
        if !touched.insert(key.clone()) {
            return Err(format!("duplicate edit to {}", key.describe()));
        }
        match value
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
        {
            Some(v) => {
                local.fields.insert(key, v);
            }
            None => {
                local.fields.remove(&key);
            }
        }
        Ok(())
    }

    /// Compares the pinned revision, `upstream` (the same part fetched again) and the local layer,
    /// over the document's current revision. Nothing changes until [`Fork::accept`].
    pub fn review(&self, upstream: &Package, doc: &Document, part_id: Id) -> Result<Review> {
        upstream.verify()?;
        let identity = self.identity().to_string();
        let up_manifest =
            manifest_of(upstream).map_err(|e| format!("the upstream revision is {e}"))?;
        if up_manifest.library != identity {
            return Err(format!(
                "the upstream part is {}, not {identity}: a matching name does not make it the \
                 same part",
                up_manifest.library
            ));
        }
        let upstream_revision = up_manifest.revision.clone();
        self.holds(doc, part_id)?;
        let (up, order) = definition(upstream)?;
        let order: Vec<String> = order.into_iter().map(|(pin, _)| pin).collect();
        let c = correspond(&self.ids, &order)?;
        let removed: BTreeSet<&str> = c.removed.iter().map(|(p, _)| p.as_str()).collect();
        let added: BTreeSet<&str> = c.added.iter().map(String::as_str).collect();

        let mut notices = Vec::new();
        let mut changes = Vec::new();
        let keys: BTreeSet<&Key> = self
            .base
            .fields
            .keys()
            .chain(self.local.fields.keys())
            .chain(up.fields.keys())
            .collect();
        for key in keys {
            let (b, l, u) = (
                self.base.fields.get(key),
                self.local.fields.get(key),
                up.fields.get(key),
            );
            if let Key::Pin(pin, _) = key
                && (removed.contains(pin.as_str()) || added.contains(pin.as_str()))
            {
                if removed.contains(pin.as_str()) && l != b {
                    notices.push(format!(
                        "the local {} is dropped: pin {pin} was removed upstream",
                        key.describe()
                    ));
                }
                continue;
            }
            let Some(outcome) = compare(b, l, u) else {
                continue;
            };
            changes.push(Change {
                key: key.clone(),
                base: b.cloned(),
                upstream: u.cloned(),
                local: l.cloned(),
                outcome,
                choice: outcome.default_choice(),
            });
        }

        let added_lines = c
            .added
            .iter()
            .map(|p| {
                format!(
                    "pin {p} ({}) added upstream as terminal {}",
                    up.name(p),
                    c.ids.get(p).copied().unwrap_or_default()
                )
            })
            .collect();
        let removed_lines = c
            .removed
            .iter()
            .map(|(p, id)| {
                format!(
                    "pin {p} ({}) removed upstream: terminal {id} leaves the part",
                    self.base.name(p)
                )
            })
            .collect();
        let renamed = c
            .ids
            .iter()
            .filter(|(p, _)| {
                self.ids.contains_key(*p) && self.base.names.get(*p) != up.names.get(*p)
            })
            .map(|(p, id)| {
                format!(
                    "pin {p} renamed {} → {} upstream: still terminal {id}, matched by its \
                     number, not its name",
                    self.base.name(p),
                    up.name(p)
                )
            })
            .collect();
        notices.extend(same_names(
            &c.removed,
            &c.added,
            &self.base.names,
            &up.names,
        ));

        // A removed terminal still connected in the document blocks the accept.
        let design = doc.design();
        let mut blocked = Vec::new();
        for (pin, terminal) in &c.removed {
            for (instance, inst) in design.instances.iter().filter(|(_, i)| i.part == part_id) {
                let at = Pin {
                    instance: *instance,
                    terminal: *terminal,
                };
                for net in design.nets.values().filter(|n| n.pins.contains(&at)) {
                    blocked.push(format!(
                        "pin {pin} was removed upstream but {}'s terminal {terminal} is on net \
                         {}: disconnect it first",
                        inst.label, net.name
                    ));
                }
                for (name, _) in design
                    .modules
                    .values()
                    .flat_map(|m| m.ports.iter())
                    .filter(|(_, p)| **p == at)
                {
                    blocked.push(format!(
                        "pin {pin} was removed upstream but {}'s terminal {terminal} is module \
                         port {name}: remove the port first",
                        inst.label
                    ));
                }
            }
        }

        Ok(Review {
            changes,
            terminal_decision_pending: !c.added.is_empty() && !c.removed.is_empty(),
            added: added_lines,
            removed: removed_lines,
            renamed,
            notices,
            upstream_revision,
            blocked,
            declared: upstream
                .inspection
                .simulation
                .as_ref()
                .and_then(|s| s.declared_pins.clone()),
            upstream: upstream.clone(),
            upstream_fields: up.fields,
            upstream_names: up.names,
            ids: c.ids,
            identity,
            part_id,
            placements: doc
                .design()
                .instances
                .iter()
                .filter(|(_, i)| i.part == part_id)
                .map(|(id, _)| *id)
                .collect(),
            unaffected: doc
                .design()
                .instances
                .iter()
                .filter(|(_, i)| i.part != part_id)
                .map(|(id, _)| *id)
                .collect(),
            expected: doc.revision(),
            fork_version: self.version,
        })
    }

    /// Writes the review's merged part into the document as one revision (refused while a
    /// conflict is unsettled, the merged mapping is invalid, or the document or the fork changed
    /// since the review), then pins the fork to the upstream revision with the merged fields as
    /// its local layer.
    pub fn accept(&mut self, review: Review, doc: &mut Document) -> Result<Accepted> {
        let version = self.version.checked_add(1).ok_or("fork revision overflow")?;
        if review.fork_version != self.version {
            return Err("the fork changed since this review: compare again".into());
        }
        let problems = review.problems();
        if !problems.is_empty() {
            return Err(problems.join("; "));
        }
        let part = review.preview()?;
        let fields = review.merged().ok_or("a conflict is not settled")?;
        let previous = doc
            .design()
            .parts
            .get(&review.part_id)
            .cloned()
            .ok_or_else(|| format!("the document has no part {}", review.part_id))?;
        let (part_id, written) = (review.part_id, part.clone());
        doc.edit(review.expected, move |d| {
            d.parts.insert(part_id, written);
            Ok(())
        })?;
        let previous_fork = Box::new(self.clone());
        self.base = Definition {
            fields: review.upstream_fields,
            names: review.upstream_names.clone(),
        };
        self.local = Definition {
            fields,
            names: review.upstream_names,
        };
        self.pinned = review.upstream;
        self.ids = review.ids;
        self.version = version;
        Ok(Accepted {
            revision: doc.revision(),
            part,
            previous,
            part_id,
            fork_version: self.version,
            previous_fork,
        })
    }

    /// Undoes an accepted refresh: the guarded inverse, as a new document revision, applied only
    /// while the part and the fork are as the accept left them. Returns the document revision.
    pub fn undo(&mut self, accepted: Accepted, doc: &mut Document) -> Result<u64> {
        let version = self.version.checked_add(1).ok_or("fork revision overflow")?;
        let current = doc
            .design()
            .parts
            .get(&accepted.part_id)
            .ok_or_else(|| format!("the document has no part {}", accepted.part_id))?;
        if self.version != accepted.fork_version || !same(current, &accepted.part) {
            return Err("the part changed since this refresh was accepted: undo refused".into());
        }
        let (part_id, previous) = (accepted.part_id, accepted.previous);
        let expected = doc.revision();
        doc.edit(expected, move |d| {
            d.parts.insert(part_id, previous);
            Ok(())
        })?;
        *self = *accepted.previous_fork;
        self.version = version;
        Ok(doc.revision())
    }

    /// The payload the persistence owner stores.
    pub fn save(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > FORK_LIMIT {
            return Err("fork exceeds its save budget".into());
        }
        Ok(bytes)
    }

    /// Reopens a saved fork offline: its closure's hashes, its pinned definition and its part are
    /// checked.
    pub fn reopen(data: &[u8]) -> Result<Self> {
        if data.len() > FORK_LIMIT {
            return Err("fork exceeds its decode limit".into());
        }
        let fork: Self = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        if fork.schema != SCHEMA {
            return Err("unsupported fork schema".into());
        }
        fork.pinned.verify()?;
        let (base, order) = definition(&fork.pinned)?;
        if base != fork.base {
            return Err("the fork's pinned definition does not match its closure".into());
        }
        let pins: BTreeSet<&str> = order.iter().map(|(p, _)| p.as_str()).collect();
        let ids: BTreeSet<&str> = fork.ids.keys().map(String::as_str).collect();
        if pins != ids {
            return Err("the fork's terminals do not match its pinned pins".into());
        }
        fork.part()?;
        Ok(fork)
    }
}

/// A three-way comparison held over one document revision: an overlay, discarded by dropping it.
#[derive(Clone, Debug)]
pub struct Review {
    /// Every field that differs, in key order.
    pub changes: Vec<Change>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub renamed: Vec<String>,
    /// Dropped local edits and same-named pins that are not remapped.
    pub notices: Vec<String>,
    pub upstream_revision: String,
    terminal_decision_pending: bool,
    blocked: Vec<String>,
    declared: Option<Vec<String>>,
    upstream: Package,
    upstream_fields: BTreeMap<Key, String>,
    upstream_names: BTreeMap<String, String>,
    ids: BTreeMap<String, Id>,
    identity: String,
    part_id: Id,
    /// The occurrences of this part, and every other occurrence in the document.
    placements: Vec<Id>,
    unaffected: Vec<Id>,
    expected: u64,
    fork_version: u64,
}

/// What adopting this review invalidates: the placements of the refreshed part, the results that
/// must be computed again, and the placements nothing touches. The third list is what makes
/// "recompute only the studies whose inputs changed" testable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Affected {
    pub placements: Vec<Id>,
    pub results: Vec<String>,
    pub unaffected: Vec<Id>,
}

impl Review {
    /// A number disappearing while another appears is ambiguous, including
    /// when the two names match. Only a separate terminal is safe without an
    /// explicit mapping. Discard the review to retain the original pin set.
    pub fn needs_terminal_decision(&self) -> bool {
        self.terminal_decision_pending
    }

    /// Confirm fresh identities for added pins only in this review. Existing
    /// connections to removed pins remain blockers until separately resolved.
    pub fn confirm_distinct_terminals(&mut self) -> bool {
        std::mem::take(&mut self.terminal_decision_pending)
    }

    fn terminal_warning(&self) -> Option<&'static str> {
        self.needs_terminal_decision().then_some(
            "Pin numbers changed. Choose Use distinct terminals to leave the new pins unconnected, or discard the update.",
        )
    }

    /// Every affected placement and the verdicts the adoption invalidates, before adoption.
    /// Only a field actually taken from upstream invalidates anything: a rejected change leaves
    /// its results standing.
    pub fn affected(&self) -> Affected {
        let mut results = BTreeSet::new();
        if !self.added.is_empty() || !self.removed.is_empty() {
            for topic in ["schematic", "fit", "routing", "electrical rules", "simulation"] {
                results.insert(topic.to_owned());
            }
        }
        for change in self
            .changes
            .iter()
            .filter(|c| c.choice == Some(Choice::Upstream) && c.upstream != c.base)
        {
            match &change.key {
                Key::Footprint | Key::FootprintFile => {
                    results.insert("fit".to_string());
                    results.insert("routing".to_string());
                }
                Key::Symbol | Key::SymbolFile => {
                    results.insert("schematic".to_string());
                }
                Key::Pin(_, PinField::Pad) => {
                    results.insert("fit".to_string());
                    results.insert("routing".to_string());
                }
                Key::Pin(_, PinField::ModelPin) => {
                    results.insert("simulation".to_string());
                }
                Key::Pin(_, PinField::Role | PinField::Required | PinField::Unused) => {
                    results.insert("electrical rules".to_string());
                }
                Key::Pin(_, PinField::Pins) => {
                    results.insert("schematic".to_string());
                    results.insert("electrical rules".to_string());
                }
                Key::Pin(_, PinField::Unit) => {
                    results.insert("schematic".to_string());
                }
                Key::Field(name) => {
                    results.insert(format!("field {name}"));
                }
                Key::License => (),
            }
        }
        Affected {
            placements: self.placements.clone(),
            results: results.into_iter().collect(),
            unaffected: self.unaffected.clone(),
        }
    }
    pub fn change(&self, key: &Key) -> Option<&Change> {
        self.changes.iter().find(|c| c.key == *key)
    }

    pub fn conflicts(&self) -> impl Iterator<Item = &Change> {
        self.changes
            .iter()
            .filter(|c| c.outcome == Outcome::Conflict)
    }

    /// Conflicts not yet settled.
    pub fn unresolved(&self) -> impl Iterator<Item = &Change> {
        self.changes.iter().filter(|c| c.choice.is_none())
    }

    /// Chooses a side for a changed field: settles a conflict, or overrides an outcome.
    pub fn choose(&mut self, key: &Key, choice: Choice) -> Result<()> {
        let change = self
            .changes
            .iter_mut()
            .find(|c| c.key == *key)
            .ok_or_else(|| format!("{} did not change", key.describe()))?;
        if choice == Choice::Local && key.source() && change.local != change.upstream {
            return Err(format!(
                "the {} follows the source revision: it is not forked locally",
                key.describe()
            ));
        }
        change.choice = Some(choice);
        Ok(())
    }

    /// The merged fields, once every conflict is settled.
    fn merged(&self) -> Option<BTreeMap<Key, String>> {
        let mut fields = self.upstream_fields.clone();
        for c in &self.changes {
            let value = match c.choice? {
                Choice::Upstream => &c.upstream,
                Choice::Local => &c.local,
            };
            match value {
                Some(v) => {
                    fields.insert(c.key.clone(), v.clone());
                }
                None => {
                    fields.remove(&c.key);
                }
            }
        }
        Some(fields)
    }

    /// The merged part, unpublished.
    pub fn preview(&self) -> Result<Part> {
        if let Some(why) = self.terminal_warning() {
            return Err(why.into());
        }
        let fields = self.merged().ok_or_else(|| {
            let open: Vec<String> = self.unresolved().map(|c| c.key.describe()).collect();
            format!("choose upstream or local for {}", open.join(", "))
        })?;
        part_of(
            &self.identity,
            revision_label(&self.upstream_revision, fields != self.upstream_fields),
            &fields,
            &self.ids,
            &[&self.upstream],
        )
    }

    /// Why the review cannot be accepted yet; empty when it can.
    pub fn problems(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .unresolved()
            .map(|c| format!("choose upstream or local for {}", c.key.describe()))
            .collect();
        if let Some(why) = self.terminal_warning() {
            out.push(why.into());
        }
        out.extend(self.blocked.iter().cloned());
        if let Some(fields) = self.merged() {
            let mut by_model: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            for (key, value) in &fields {
                if let Key::Pin(pin, PinField::ModelPin) = key {
                    by_model
                        .entry(value.as_str())
                        .or_default()
                        .push(pin.as_str());
                }
            }
            for (model, pins) in &by_model {
                if pins.len() > 1 {
                    out.push(format!(
                        "model pin {model} is mapped from pins {}",
                        pins.join(" and ")
                    ));
                }
                if self
                    .declared
                    .as_ref()
                    .is_some_and(|d| !d.iter().any(|x| x.as_str() == *model))
                {
                    out.push(format!(
                        "model pin {model} (pin {}) is not a terminal of the upstream model",
                        pins.join(", ")
                    ));
                }
            }
            if out.is_empty()
                && let Err(e) = self.preview()
            {
                out.push(format!("the merged part does not import: {e}"));
            }
        }
        out
    }
}

/// An accepted refresh, kept for its undo.
#[derive(Debug)]
pub struct Accepted {
    /// The document revision the accept wrote.
    pub revision: u64,
    pub part: Part,
    pub previous: Part,
    part_id: Id,
    fork_version: u64,
    previous_fork: Box<Fork>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> String {
        v.to_string()
    }

    #[test]
    fn each_field_takes_the_side_that_changed_it() {
        let (a, b, c) = (s("a"), s("b"), s("c"));
        assert_eq!(compare(Some(&a), Some(&a), Some(&a)), None);
        assert_eq!(
            compare(Some(&a), Some(&a), Some(&b)),
            Some(Outcome::Upstream)
        );
        assert_eq!(compare(Some(&a), Some(&b), Some(&a)), Some(Outcome::Local));
        assert_eq!(compare(Some(&a), Some(&b), Some(&b)), Some(Outcome::Alike));
        assert_eq!(
            compare(Some(&a), Some(&b), Some(&c)),
            Some(Outcome::Conflict)
        );
        assert_eq!(compare(None, Some(&b), Some(&c)), Some(Outcome::Conflict));
        assert_eq!(compare(None, None, Some(&c)), Some(Outcome::Upstream));
        assert_eq!(compare(Some(&a), None, Some(&a)), Some(Outcome::Local));
    }

    #[test]
    fn terminals_correspond_by_number_and_a_shared_name_is_only_reported() {
        let pinned = BTreeMap::from([(s("1"), 1), (s("2"), 2), (s("3"), 3)]);
        // Pin 3 renumbered to 5 upstream; pin 4 is new.
        let c = correspond(&pinned, &[s("1"), s("2"), s("4"), s("5")]).unwrap();
        assert_eq!(
            c,
            Correspondence {
                ids: BTreeMap::from([(s("1"), 1), (s("2"), 2), (s("4"), 4), (s("5"), 5)]),
                added: vec![s("4"), s("5")],
                removed: vec![(s("3"), 3)],
            }
        );
        let before = BTreeMap::from([(s("1"), s("K")), (s("2"), s("A")), (s("3"), s("NC"))]);
        let after = BTreeMap::from([
            (s("1"), s("K")),
            (s("2"), s("A")),
            (s("4"), s("TH")),
            (s("5"), s("NC")),
        ]);
        let notes = same_names(&c.removed, &c.added, &before, &after);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].starts_with("pin 3 (NC, terminal 3) was removed and pin 5 (NC) added"));
        assert!(correspond(&pinned, &[s("1"), s("1")]).is_err());
    }

    #[test]
    fn a_removed_terminal_id_is_never_reused() {
        let pinned = BTreeMap::from([(s("1"), 1), (s("2"), 7)]);
        let c = correspond(&pinned, &[s("1"), s("3")]).unwrap();
        assert_eq!(c.ids.get("3"), Some(&8));
        assert_eq!(c.removed, vec![(s("2"), 7)]);
    }

    #[test]
    fn roles_round_trip_by_name() {
        for role in [
            Role::Passive,
            Role::Input,
            Role::Output,
            Role::PowerSource,
            Role::Supply,
            Role::ReferenceSource,
            Role::Reference,
        ] {
            assert_eq!(parse_role(role_name(&role)), Some(role));
        }
        assert_eq!(parse_role("Ground"), None);
    }

    fn mapping(terminal: Id, pins: &[&str], pads: &[&str], unit: Option<u8>) -> Mapping {
        Mapping {
            terminal,
            pins: pins.iter().map(|p| s(p)).collect(),
            pads: pads.iter().map(|p| s(p)).collect(),
            role: if pins.is_empty() {
                Role::Passive
            } else {
                Role::Reference
            },
            required: true,
            model_pin: None,
            unused: pins.is_empty(),
            unit,
        }
    }

    #[test]
    fn associations_survive_the_definition_fields() {
        let mappings = vec![
            mapping(1, &["1"], &["1"], Some(1)),
            mapping(3, &["3", "5"], &["3", "5", "EP"], Some(2)),
            mapping(4, &[], &["4"], None),
        ];
        let mut fields = BTreeMap::new();
        let order = terminal_fields(&mappings, &mut fields).unwrap();
        assert_eq!(order, [(s("1"), 1), (s("3"), 3), (s("=4"), 4)]);
        let field = |pin: &str, f: PinField| fields.get(&Key::Pin(s(pin), f)).cloned();
        assert_eq!(field("1", PinField::Pad), Some(s("1")), "one pad reads as before");
        assert_eq!(field("1", PinField::Pins), None, "one pin needs no list");
        assert_eq!(field("3", PinField::Pad), Some(s("3,5,EP")));
        assert_eq!(field("3", PinField::Pins), Some(s("3+5")));
        assert_eq!(field("3", PinField::Unit), Some(s("2")));
        assert_eq!(field("3", PinField::Unused), None);
        assert_eq!(field("=4", PinField::Unused), Some(s("yes")));
        assert_eq!(field("=4", PinField::Pad), Some(s("4")));
        assert_eq!(
            Key::Pin(s("=4"), PinField::Unused).describe(),
            "unused contact 4 unused"
        );
        assert_eq!(Key::Pin(s("3"), PinField::Pins).describe(), "pin 3 pins");

        for (key, value) in [
            (Key::Symbol, "U_Test"),
            (Key::Footprint, "U_Test"),
            (Key::License, "CC-BY-4.0"),
        ] {
            fields.insert(key, s(value));
        }
        let ids: BTreeMap<String, Id> = order.into_iter().collect();
        let back = manifest("Ailuros", s("1"), &fields, &ids).unwrap();
        assert_eq!(
            serde_json::to_value(&back.mappings).unwrap(),
            serde_json::to_value(&mappings).unwrap(),
            "pins, pads, unit and unused all come back"
        );

        // Two unused contacts never collide; one symbol pin on two terminals does.
        let open = [mapping(4, &[], &["4"], None), mapping(6, &[], &["6"], None)];
        assert!(terminal_fields(&open, &mut BTreeMap::new()).is_ok());
        let twice = [
            mapping(1, &["1"], &["1"], None),
            mapping(2, &["1", "2"], &["2"], None),
        ];
        assert!(terminal_fields(&twice, &mut BTreeMap::new()).is_err());
    }

    #[test]
    fn a_structured_key_map_saves_as_pairs() {
        let d = Definition {
            fields: BTreeMap::from([
                (Key::Symbol, s("LED")),
                (Key::Pin(s("1"), PinField::ModelPin), s("K")),
                (Key::Field(s("Revision")), s("1")),
            ]),
            names: BTreeMap::from([(s("1"), s("K"))]),
        };
        let text = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<Definition>(&text).unwrap(), d);
    }
}
