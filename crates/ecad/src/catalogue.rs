//! A read-only parts catalogue (Workspace stage 113, D11a.6, DEB.7): a KiCad database library
//! file (`.kicad_dbl`, format version 0) naming the tables, key, symbol and footprint columns and
//! the configurable fields of a local SQLite file; a [`Profile`] giving those fields typed meaning
//! (parameter units and tolerances, revision, pin map, per-artifact rights); bounded, paged
//! typed-parameter search; and the inert inspection and import of a part's symbol, footprint, 3D
//! model and simulation model artifacts with its pin mapping and rights shown.
//!
//! Every foreign input is bounded: the library file, each field (1,024 characters), the rows a
//! query scans (4,096), the parts it inspects (256), each part file (1 MiB for symbols, footprints
//! and simulation models, 8 MiB for 3D models) and the S-expression depth and tokens of
//! [`crate::library`]. Part files are read only below their configured library roots. The SQLite
//! file is opened read-only with `query_only` and an untrusted schema; the catalogue is never
//! written. Symbols and footprints become [`Part`]s only through [`crate::library::import`].
//!
//! A fetched part's closure is pinned and forked locally by [`Fork`] and refreshed against an
//! upstream revision in a three-way [`Review`] (stage 114).
//!
//! A library a person grants is opened from a local copy of its folder ([`mirror`]): a database
//! library as it is, a KiCad symbol library through an index of its own. No sample library ships
//! here: the Lince parts sample is test input (`crates/ecad/fixtures/parts/`).
mod closure;
pub mod component;
mod inspect;
pub mod mirror;
mod quantity;
mod refresh;

pub use closure::{Package, PackedFile};
pub use inspect::{
    Artifact, ArtifactKind, Inspection, MappingSource, ModelPin, Permission, PinRow, Presence,
    Rights, SimModel,
};
pub use quantity::{
    Distribution, Quantity, Unit, format_value, parse_tolerance, parse_value,
    uniform_standard_uncertainty,
};
pub use refresh::{
    Accepted, Change, Choice, Definition, Fork, Key, LocalEdit, Outcome, PinField, Pinned, Review,
};

use crate::library::Manifest;
use crate::{Design, Id, Instance, Part, Result, Role};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{
    AssertSqlSafe, Connection, Row, Sqlite, SqliteConnection, sqlite::SqliteConnectOptions,
};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// The library file's size limit.
const DBL_LIMIT: u64 = 1 << 20;
/// The profile's size limit.
const PROFILE_LIMIT: usize = 64 << 10;
/// Characters kept of one field; a longer value is [`Field::Oversized`].
pub const FIELD_CHARS: usize = 1024;
/// Rows one query scans across its libraries.
pub const SCAN_LIMIT: usize = 4096;
/// Parts one query inspects for a role or capability filter.
pub const INSPECT_LIMIT: usize = 256;
/// Hits on one page.
pub const PAGE_LIMIT: usize = 64;
/// Hits on a page when the query names no limit.
pub const PAGE: usize = 16;

/// The configured field names of one artifact's rights.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct RightsFields {
    pub license: String,
    pub local_use: String,
    pub redistribute: String,
}

impl RightsFields {
    fn named(prefix: &str) -> Self {
        Self {
            license: format!("{prefix} License"),
            local_use: format!("{prefix} Local Use"),
            redistribute: format!("{prefix} Redistribution"),
        }
    }
}

/// A typed parameter: the field holding its value, its unit, and the field holding its tolerance.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct ParameterField {
    /// The library it applies to; every library when absent.
    #[serde(default)]
    pub library: Option<String>,
    pub field: String,
    pub unit: Unit,
    #[serde(default)]
    pub tolerance: Option<String>,
}

/// What the catalogue's configurable fields mean to Lince. Every name is a field name of the
/// library file (its `fields[].name`), not a column.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Profile {
    pub parameters: Vec<ParameterField>,
    pub revision: String,
    pub datasheet: String,
    /// The field holding explicit terminal associations, `PINS=PADS` each: `1=1 2=3`, symbol
    /// pins joined by `+` and pads by `,` (`3+5=3,5,EP`), no pin for an unused contact (`=4`);
    /// KiCad's same-number convention otherwise.
    pub pin_map: String,
    /// Power pins with these names are references (ground), the others supplies.
    pub reference_pins: Vec<String>,
    pub symbol_rights: RightsFields,
    pub footprint_rights: RightsFields,
    pub model_rights: RightsFields,
    pub simulation_rights: RightsFields,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            parameters: Vec::new(),
            revision: "Revision".into(),
            datasheet: "Datasheet".into(),
            pin_map: "Pin Map".into(),
            reference_pins: ["GND", "VSS", "0V"].map(String::from).to_vec(),
            symbol_rights: RightsFields::named("Symbol"),
            footprint_rights: RightsFields::named("Footprint"),
            model_rights: RightsFields::named("3D Model"),
            simulation_rights: RightsFields::named("Sim Model"),
        }
    }
}

impl Profile {
    pub fn from_json(text: &str) -> Result<Self> {
        if text.len() > PROFILE_LIMIT {
            return Err("catalogue profile larger than 64 KiB".into());
        }
        let profile: Self =
            serde_json::from_str(text).map_err(|e| format!("catalogue profile: {e}"))?;
        if profile.parameters.len() > 64 || profile.reference_pins.len() > 64 {
            return Err("catalogue profile names too many fields".into());
        }
        Ok(profile)
    }
    fn rights(&self, kind: ArtifactKind) -> &RightsFields {
        match kind {
            ArtifactKind::Symbol => &self.symbol_rights,
            ArtifactKind::Footprint => &self.footprint_rights,
            ArtifactKind::Model3d => &self.model_rights,
            ArtifactKind::Simulation => &self.simulation_rights,
        }
    }
}

/// Where a part's files are read from. KiCad's 3D model variables (`${KICAD8_3DMODEL_DIR}` and
/// the like) name `models`; `Sim.Library` paths are below `simulation`.
#[derive(Clone, Debug)]
pub struct Roots {
    pub symbols: PathBuf,
    pub footprints: PathBuf,
    pub models: PathBuf,
    pub simulation: PathBuf,
}

impl Roots {
    /// `symbols/`, `footprints/`, `3dmodels/` and `spice/` below `dir`.
    pub fn under(dir: &Path) -> Self {
        Self {
            symbols: dir.join("symbols"),
            footprints: dir.join("footprints"),
            models: dir.join("3dmodels"),
            simulation: dir.join("spice"),
        }
    }
}

#[derive(Deserialize)]
struct DblFile {
    meta: DblMeta,
    name: String,
    #[serde(default)]
    description: String,
    source: DblSource,
    libraries: Vec<DblLibrary>,
}
#[derive(Deserialize)]
struct DblMeta {
    version: u32,
}
#[derive(Deserialize)]
struct DblSource {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    dsn: String,
    #[serde(default)]
    connection_string: String,
}
#[derive(Deserialize)]
struct DblLibrary {
    name: String,
    table: String,
    key: String,
    symbols: String,
    footprints: String,
    #[serde(default)]
    fields: Vec<DblField>,
    #[serde(default)]
    properties: BTreeMap<String, String>,
}
#[derive(Deserialize)]
struct DblField {
    column: String,
    name: String,
    #[serde(default)]
    visible_in_chooser: bool,
}

/// A configured field: its name and the column it reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FieldSpec {
    pub name: String,
    pub column: String,
    pub visible_in_chooser: bool,
}

/// One library of the catalogue: one table.
#[derive(Clone, Debug, Serialize)]
pub struct Library {
    pub name: String,
    pub table: String,
    pub key: String,
    pub symbols: String,
    pub footprints: String,
    pub fields: Vec<FieldSpec>,
    pub description: Option<String>,
    pub rows: u64,
    /// Configured fields whose column the table lacks: shown, never guessed.
    pub unavailable: Vec<String>,
    #[serde(skip)]
    columns: BTreeSet<String>,
}

/// One field of one row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Field {
    Value(String),
    /// NULL or blank: not stated.
    Empty,
    /// The configured column does not exist.
    Unavailable,
    /// Longer than [`FIELD_CHARS`].
    Oversized,
}

impl Field {
    pub fn text(&self) -> Option<&str> {
        match self {
            Field::Value(v) => Some(v),
            _ => None,
        }
    }
}

/// Where a typed parameter came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub catalogue: String,
    /// The row's revision, or the catalogue file's hash when the row states none.
    pub revision: String,
    pub library: String,
    pub key: String,
    pub field: String,
    pub tolerance_field: Option<String>,
    pub datasheet: Option<String>,
}

/// A typed parameter read from the catalogue. A rating is a datasheet claim, not a simulated
/// failure mechanism.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Parameter {
    pub name: String,
    pub nominal: Quantity,
    /// Absent when the source states no spread.
    pub standard_uncertainty: Option<f64>,
    pub distribution: Distribution,
    pub provenance: Provenance,
}

impl Parameter {
    /// "10 kΩ ± 57.735 Ω (uniform)" or "1 MHz (spread not stated)".
    pub fn describe(&self) -> String {
        match self.standard_uncertainty {
            Some(u) => format!(
                "{} ± {} (standard uncertainty, uniform)",
                self.nominal,
                format_value(u, self.nominal.unit)
            ),
            None => format!("{} (spread not stated)", self.nominal),
        }
    }
}

/// Rights of each artifact, as the row states them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRights {
    pub symbol: Rights,
    pub footprint: Rights,
    pub model: Rights,
    pub simulation: Rights,
}

impl ArtifactRights {
    pub fn of(&self, kind: ArtifactKind) -> &Rights {
        match kind {
            ArtifactKind::Symbol => &self.symbol,
            ArtifactKind::Footprint => &self.footprint,
            ArtifactKind::Model3d => &self.model,
            ArtifactKind::Simulation => &self.simulation,
        }
    }
}

/// One catalogue row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub library: String,
    pub key: String,
    pub revision: Option<String>,
    /// KiCad references, `Library:Name`.
    pub symbol: String,
    pub footprint: String,
    pub description: Option<String>,
    pub datasheet: Option<String>,
    pub pin_map: Option<String>,
    pub fields: Vec<(String, Field)>,
    pub parameters: Vec<Parameter>,
    /// Typed parameters that could not be read, and why.
    pub unreadable: Vec<String>,
    pub rights: ArtifactRights,
}

impl Entry {
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|(n, _)| n == name).map(|(_, f)| f)
    }
    pub fn parameter(&self, name: &str) -> Option<&Parameter> {
        self.parameters.iter().find(|p| p.name == name)
    }
}

/// A typed-parameter range; either end may be open.
#[derive(Clone, Debug)]
pub struct Range {
    pub name: String,
    pub min: Option<Quantity>,
    pub max: Option<Quantity>,
}

/// What a part offers once its files are inspected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    Symbol,
    Footprint,
    Model3d,
    /// A declared simulation model with its file present and every pin mapped. Its presence does
    /// not assert validated accuracy.
    Simulation,
    /// Accepted by [`crate::library::import`].
    Importable,
}

#[derive(Clone, Debug, Default)]
pub struct Query {
    pub library: Option<String>,
    /// A case-insensitive substring of the key, references, description or any field.
    pub text: Option<String>,
    pub parameter: Option<Range>,
    /// A case-insensitive substring of the footprint reference (the package).
    pub footprint: Option<String>,
    /// A logical terminal role the part must have.
    pub role: Option<Role>,
    pub capabilities: Vec<Capability>,
    pub offset: usize,
    /// [`PAGE`] when 0; at most [`PAGE_LIMIT`].
    pub limit: usize,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub entry: Entry,
    pub inspection: Inspection,
}

#[derive(Clone, Debug)]
pub struct Page {
    pub hits: Vec<Hit>,
    pub matches: usize,
    pub scanned: usize,
    /// The scan or inspection limit stopped the query: more may match.
    pub truncated: bool,
}

/// A fetched part: its row, its inspection, and the part 066's importer made of it (or why not).
#[derive(Debug)]
pub struct Fetched {
    pub entry: Entry,
    pub inspection: Inspection,
    pub part: Result<Part>,
    manifest: Option<Manifest>,
    loaded: Vec<inspect::Loaded>,
    catalogue: String,
    catalogue_revision: String,
}

impl Fetched {
    /// The locally permitted closure: every present file whose local use is allowed, the others
    /// listed as withheld with their reason.
    pub fn package(&self) -> Package {
        closure::package(self)
    }
}

/// What the importer reads beside a row.
pub(crate) struct Context<'a> {
    pub name: &'a str,
    pub revision: &'a str,
    pub profile: &'a Profile,
    pub roots: &'a Roots,
}

/// An open catalogue. Its connection is read-only.
pub struct Catalogue {
    pub name: String,
    pub description: String,
    /// `sha256:` of the SQLite file when it was opened.
    pub revision: String,
    pub libraries: Vec<Library>,
    profile: Profile,
    roots: Roots,
    db: SqliteConnection,
}

/// Quotes an SQL identifier.
fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// A relative path made only of ordinary names.
pub(crate) fn plain_relative(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.contains('\0')
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Reads at most `limit` bytes; `None` when the file does not exist.
pub(crate) fn read_bounded(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!("larger than {limit} bytes"));
    }
    Ok(Some(bytes))
}

pub(crate) fn hex(digest: &[u8]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn file_revision(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("catalogue: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 << 10];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(format!("sha256:{}", hex(&hasher.finalize())))
}

/// The SQLite file a KiCad ODBC connection string names (`Driver={SQLite3};Database=...`),
/// below the library file's directory; `${CWD}` is that directory.
fn sqlite_path(source: &DblSource, dir: &Path) -> Result<PathBuf> {
    if source.kind != "odbc" {
        return Err(format!("unsupported catalogue source {:?}", source.kind));
    }
    if source.connection_string.trim().is_empty() {
        return Err(if source.dsn.is_empty() {
            "the catalogue names no database".into()
        } else {
            "a DSN needs an ODBC driver manager: give a SQLite connection string".into()
        });
    }
    let mut driver = None;
    let mut database = None;
    for pair in source.connection_string.split(';') {
        if let Some((k, v)) = pair.split_once('=') {
            let v = v.trim().trim_start_matches('{').trim_end_matches('}');
            if k.trim().eq_ignore_ascii_case("driver") {
                driver = Some(v.to_string());
            } else if k.trim().eq_ignore_ascii_case("database") {
                database = Some(v.to_string());
            }
        }
    }
    if !driver.is_some_and(|d| d.to_ascii_lowercase().contains("sqlite")) {
        return Err("only SQLite catalogues are read".into());
    }
    let database = database.ok_or("the connection string names no database")?;
    let rel = database
        .strip_prefix("${CWD}/")
        .unwrap_or(&database)
        .to_string();
    if !plain_relative(&rel) {
        return Err("the catalogue database must be below its library file".into());
    }
    Ok(dir.join(rel))
}

impl Catalogue {
    /// Opens a KiCad database library file and its SQLite file, read-only.
    pub async fn open(dbl: &Path, profile: Profile, roots: Roots) -> Result<Self> {
        let bytes = read_bounded(dbl, DBL_LIMIT)?.ok_or("database library file absent")?;
        let file: DblFile =
            serde_json::from_slice(&bytes).map_err(|e| format!("database library: {e}"))?;
        if file.meta.version != 0 {
            return Err(format!(
                "unsupported database library version {}",
                file.meta.version
            ));
        }
        if file.libraries.is_empty() || file.libraries.len() > 64 {
            return Err("a catalogue has 1 to 64 libraries".into());
        }
        let path = sqlite_path(&file.source, dbl.parent().unwrap_or(Path::new(".")))?;
        let revision = file_revision(&path)?;
        let opts = SqliteConnectOptions::new()
            .filename(&path)
            .read_only(true)
            .pragma("trusted_schema", "OFF")
            .pragma("query_only", "ON");
        let mut db = SqliteConnection::connect_with(&opts)
            .await
            .map_err(|e| e.to_string())?;
        let mut libraries = Vec::new();
        for l in file.libraries {
            if l.fields.len() > 128 {
                return Err(format!("library {}: too many fields", l.name));
            }
            let names: Vec<(String,)> = sqlx::query_as("SELECT name FROM pragma_table_info(?)")
                .bind(l.table.clone())
                .fetch_all(&mut db)
                .await
                .map_err(|e| e.to_string())?;
            let columns: BTreeSet<String> = names.into_iter().map(|(n,)| n).collect();
            if columns.is_empty() {
                return Err(format!("library {}: table {} absent", l.name, l.table));
            }
            for required in [&l.key, &l.symbols, &l.footprints] {
                if !columns.contains(required) {
                    return Err(format!("library {}: column {required} absent", l.name));
                }
            }
            let mut unavailable = Vec::new();
            let fields = l
                .fields
                .iter()
                .map(|f| {
                    if !columns.contains(&f.column) {
                        unavailable.push(format!("{} (column {})", f.name, f.column));
                    }
                    FieldSpec {
                        name: f.name.clone(),
                        column: f.column.clone(),
                        visible_in_chooser: f.visible_in_chooser,
                    }
                })
                .collect();
            let description = match l.properties.get("description") {
                Some(c) if columns.contains(c) => Some(c.clone()),
                Some(c) => {
                    unavailable.push(format!("description (column {c})"));
                    None
                }
                None => None,
            };
            let (rows,): (i64,) = sqlx::query_as(AssertSqlSafe(format!(
                "SELECT count(*) FROM {}",
                ident(&l.table)
            )))
            .fetch_one(&mut db)
            .await
            .map_err(|e| e.to_string())?;
            libraries.push(Library {
                name: l.name,
                table: l.table,
                key: l.key,
                symbols: l.symbols,
                footprints: l.footprints,
                fields,
                description,
                rows: rows.max(0) as u64,
                unavailable,
                columns,
            });
        }
        Ok(Self {
            name: file.name,
            description: file.description,
            revision,
            libraries,
            profile,
            roots,
            db,
        })
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    pub async fn close(self) -> Result<()> {
        self.db.close().await.map_err(|e| e.to_string())
    }

    fn context(&self) -> Context<'_> {
        Context {
            name: &self.name,
            revision: &self.revision,
            profile: &self.profile,
            roots: &self.roots,
        }
    }

    /// Up to `limit` rows of library `li` in key order, or the row whose key is `key`.
    async fn rows(&mut self, li: usize, key: Option<&str>, limit: usize) -> Result<Vec<Entry>> {
        let lib = &self.libraries[li];
        let mut columns: Vec<&str> = vec![
            lib.key.as_str(),
            lib.symbols.as_str(),
            lib.footprints.as_str(),
        ];
        let extra = lib
            .fields
            .iter()
            .map(|f| f.column.as_str())
            .chain(lib.description.as_deref());
        for c in extra {
            if lib.columns.contains(c) && !columns.contains(&c) {
                columns.push(c);
            }
        }
        let select = columns
            .iter()
            .map(|c| format!("substr(CAST({} AS TEXT),1,{})", ident(c), FIELD_CHARS + 1))
            .collect::<Vec<_>>()
            .join(",");
        let filter = if key.is_some() {
            format!("WHERE CAST({} AS TEXT)=?", ident(&lib.key))
        } else {
            String::new()
        };
        let sql = format!(
            "SELECT {select} FROM {} {filter} ORDER BY {} LIMIT ?",
            ident(&lib.table),
            ident(&lib.key)
        );
        let mut query = sqlx::query::<Sqlite>(AssertSqlSafe(sql));
        if let Some(k) = key {
            query = query.bind(k.to_string());
        }
        let found = query
            .bind(limit as i64)
            .fetch_all(&mut self.db)
            .await
            .map_err(|e| e.to_string())?;
        let mut entries = Vec::with_capacity(found.len());
        for row in &found {
            let mut values = Vec::with_capacity(columns.len());
            for i in 0..columns.len() {
                values.push(
                    row.try_get::<Option<String>, _>(i)
                        .map_err(|e| e.to_string())?,
                );
            }
            entries.push(self.entry(lib, &columns, &values)?);
        }
        Ok(entries)
    }

    fn entry(&self, lib: &Library, columns: &[&str], values: &[Option<String>]) -> Result<Entry> {
        let value_of = |column: &str| -> Field {
            match columns.iter().position(|c| *c == column) {
                None => Field::Unavailable,
                Some(i) => match &values[i] {
                    None => Field::Empty,
                    Some(v) if v.chars().count() > FIELD_CHARS => Field::Oversized,
                    Some(v) if v.trim().is_empty() => Field::Empty,
                    Some(v) => Field::Value(v.trim().to_string()),
                },
            }
        };
        let key = value_of(&lib.key)
            .text()
            .map(String::from)
            .ok_or_else(|| format!("library {}: a row without a key", lib.name))?;
        let fields: Vec<(String, Field)> = lib
            .fields
            .iter()
            .map(|f| (f.name.clone(), value_of(&f.column)))
            .collect();
        let named = |name: &str| -> Option<String> {
            fields
                .iter()
                .find(|(n, _)| n == name)
                .and_then(|(_, f)| f.text())
                .map(String::from)
        };
        let p = &self.profile;
        let rights_of = |kind: ArtifactKind| {
            let names = p.rights(kind);
            Rights {
                license: named(&names.license),
                local_use: Permission::read(named(&names.local_use).as_deref()),
                redistribute: Permission::read(named(&names.redistribute).as_deref()),
            }
        };
        let rights = ArtifactRights {
            symbol: rights_of(ArtifactKind::Symbol),
            footprint: rights_of(ArtifactKind::Footprint),
            model: rights_of(ArtifactKind::Model3d),
            simulation: rights_of(ArtifactKind::Simulation),
        };
        let revision = named(&p.revision);
        let datasheet = named(&p.datasheet);
        let pin_map = named(&p.pin_map);
        let mut parameters = Vec::new();
        let mut unreadable = Vec::new();
        for spec in &p.parameters {
            if spec.library.as_ref().is_some_and(|l| *l != lib.name) {
                continue;
            }
            let text = match fields.iter().find(|(n, _)| *n == spec.field) {
                None => {
                    unreadable.push(format!("{}: no such field", spec.field));
                    continue;
                }
                Some((_, Field::Unavailable)) => {
                    unreadable.push(format!("{}: column unavailable", spec.field));
                    continue;
                }
                Some((_, Field::Oversized)) => {
                    unreadable.push(format!("{}: value too long", spec.field));
                    continue;
                }
                Some((_, Field::Empty)) => continue,
                Some((_, Field::Value(v))) => v.clone(),
            };
            let nominal = match parse_value(&text, spec.unit) {
                Ok(v) => v,
                Err(e) => {
                    unreadable.push(format!("{}: {e}", spec.field));
                    continue;
                }
            };
            let spread = spec.tolerance.as_deref().and_then(|t| named(t));
            let (standard_uncertainty, distribution) = match spread {
                Some(t) => match parse_tolerance(&t, nominal, spec.unit) {
                    Ok(half) => (
                        Some(uniform_standard_uncertainty(half)),
                        Distribution::Uniform,
                    ),
                    Err(e) => {
                        unreadable.push(format!(
                            "{}: {e}",
                            spec.tolerance.clone().unwrap_or_default()
                        ));
                        (None, Distribution::Unknown)
                    }
                },
                None => (None, Distribution::Unknown),
            };
            parameters.push(Parameter {
                name: spec.field.clone(),
                nominal: Quantity::new(nominal, spec.unit),
                standard_uncertainty,
                distribution,
                provenance: Provenance {
                    catalogue: self.name.clone(),
                    revision: revision.clone().unwrap_or_else(|| self.revision.clone()),
                    library: lib.name.clone(),
                    key: key.clone(),
                    field: spec.field.clone(),
                    tolerance_field: spec.tolerance.clone(),
                    datasheet: datasheet.clone(),
                },
            });
        }
        Ok(Entry {
            library: lib.name.clone(),
            key,
            revision,
            symbol: value_of(&lib.symbols)
                .text()
                .unwrap_or_default()
                .to_string(),
            footprint: value_of(&lib.footprints)
                .text()
                .unwrap_or_default()
                .to_string(),
            description: lib
                .description
                .as_deref()
                .and_then(|c| value_of(c).text().map(String::from)),
            datasheet,
            pin_map,
            fields,
            parameters,
            unreadable,
            rights,
        })
    }

    /// The unit a range must be given in.
    fn range_unit(&self, range: &Range, library: Option<&str>) -> Result<Unit> {
        let spec = self
            .profile
            .parameters
            .iter()
            .find(|p| {
                p.field == range.name
                    && (p.library.is_none() || library.is_none() || p.library.as_deref() == library)
            })
            .ok_or_else(|| format!("no typed parameter named {}", range.name))?;
        for end in [range.min, range.max].into_iter().flatten() {
            if end.unit != spec.unit {
                return Err(format!(
                    "incompatible unit: {} is in {}, the query is in {}",
                    range.name,
                    spec.unit.symbol(),
                    end.unit.symbol()
                ));
            }
        }
        Ok(spec.unit)
    }

    fn matches_fields(entry: &Entry, query: &Query) -> bool {
        if let Some(text) = &query.text {
            let needle = text.to_lowercase();
            let hay = [
                Some(entry.key.as_str()),
                Some(entry.symbol.as_str()),
                Some(entry.footprint.as_str()),
                entry.description.as_deref(),
            ]
            .into_iter()
            .flatten()
            .chain(entry.fields.iter().filter_map(|(_, f)| f.text()));
            if !hay.into_iter().any(|h| h.to_lowercase().contains(&needle)) {
                return false;
            }
        }
        if let Some(fp) = &query.footprint
            && !entry.footprint.to_lowercase().contains(&fp.to_lowercase())
        {
            return false;
        }
        if let Some(range) = &query.parameter {
            let Some(p) = entry.parameter(&range.name) else {
                return false;
            };
            let v = p.nominal.value;
            if range.min.is_some_and(|m| v < m.value) || range.max.is_some_and(|m| v > m.value) {
                return false;
            }
        }
        true
    }

    /// Searches the catalogue. Field and typed-parameter filters run over the scanned rows; a
    /// role or capability filter inspects each candidate's files. Every hit on the page is
    /// inspected so it shows its revision, provenance, rights, dependencies and missing assets.
    pub async fn search(&mut self, query: &Query) -> Result<Page> {
        let limit = if query.limit == 0 { PAGE } else { query.limit };
        if limit > PAGE_LIMIT {
            return Err(format!("a page holds at most {PAGE_LIMIT} hits"));
        }
        if let Some(name) = &query.library
            && !self.libraries.iter().any(|l| l.name == *name)
        {
            return Err(format!("no library {name}"));
        }
        if let Some(range) = &query.parameter {
            self.range_unit(range, query.library.as_deref())?;
        }
        let inspecting = query.role.is_some() || !query.capabilities.is_empty();
        let mut matches: Vec<(Entry, Option<Inspection>)> = Vec::new();
        let (mut scanned, mut inspected, mut truncated) = (0usize, 0usize, false);
        'libraries: for li in 0..self.libraries.len() {
            if query
                .library
                .as_ref()
                .is_some_and(|n| *n != self.libraries[li].name)
            {
                continue;
            }
            let room = SCAN_LIMIT - scanned;
            if room == 0 {
                truncated = true;
                break;
            }
            let rows = self.rows(li, None, room).await?;
            scanned += rows.len();
            if (rows.len() as u64) < self.libraries[li].rows {
                truncated = true;
            }
            for entry in rows {
                if !Self::matches_fields(&entry, query) {
                    continue;
                }
                if !inspecting {
                    matches.push((entry, None));
                    continue;
                }
                inspected += 1;
                if inspected > INSPECT_LIMIT {
                    truncated = true;
                    break 'libraries;
                }
                let inspection = inspect::inspect(&entry, &self.context()).0;
                let role_ok = query
                    .role
                    .as_ref()
                    .is_none_or(|r| inspection.pins.iter().any(|p| p.role.as_ref() == Some(r)));
                if role_ok && query.capabilities.iter().all(|c| inspection.offers(*c)) {
                    matches.push((entry, Some(inspection)));
                }
            }
        }
        let total = matches.len();
        let hits = matches
            .into_iter()
            .skip(query.offset)
            .take(limit)
            .map(|(entry, inspection)| {
                let inspection =
                    inspection.unwrap_or_else(|| inspect::inspect(&entry, &self.context()).0);
                Hit { entry, inspection }
            })
            .collect();
        Ok(Page {
            hits,
            matches: total,
            scanned,
            truncated,
        })
    }

    /// Fetches one part by library and key: its row, its inspection and its import.
    pub async fn fetch(&mut self, library: &str, key: &str) -> Result<Fetched> {
        let li = self
            .libraries
            .iter()
            .position(|l| l.name == library)
            .ok_or_else(|| format!("no library {library}"))?;
        let mut rows = self.rows(li, Some(key), 2).await?;
        if rows.len() != 1 {
            return Err(if rows.is_empty() {
                format!("no part {key} in {library}")
            } else {
                format!("part key {key} is ambiguous in {library}")
            });
        }
        let entry = rows.remove(0);
        let (inspection, imported, loaded) = inspect::inspect(&entry, &self.context());
        let (part, manifest) = match imported {
            Ok((manifest, part)) => (Ok(part), Some(manifest)),
            Err(e) => (Err(e), None),
        };
        Ok(Fetched {
            entry,
            inspection,
            part,
            manifest,
            loaded,
            catalogue: self.name.clone(),
            catalogue_revision: self.revision.clone(),
        })
    }
}

/// Places an imported part in a design: the part under `part_id` (refused if another part is
/// there) and one instance of it under `instance_id`. The caller's [`crate::Document::edit`]
/// validates the result.
pub fn place(
    design: &mut Design,
    part_id: Id,
    part: Part,
    instance_id: Id,
    instance: Instance,
) -> Result<()> {
    if instance.part != part_id {
        return Err("the instance names another part".into());
    }
    if design.instances.contains_key(&instance_id) {
        return Err("instance id in use".into());
    }
    if let Some(existing) = design.parts.get(&part_id)
        && serde_json::to_value(existing).ok() != serde_json::to_value(&part).ok()
    {
        return Err("part id holds another part".into());
    }
    design.parts.insert(part_id, part);
    design.instances.insert(instance_id, instance);
    Ok(())
}
