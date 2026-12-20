//! A local copy of a parts library a person grants (Ailuros 09, "Turn the parts catalogue into a
//! working library"): which files of the granted folder the copy needs, asked for in rounds, so the
//! catalogue opens the copy and never reads the person's folder by a path.
//!
//! **The folder.** It is laid out as [`Roots::under`] says (`symbols/`, `footprints/`,
//! `3dmodels/`, `spice/`) and the library is named by one file in it:
//!
//! - a KiCad database library, `<name>.kicad_dbl` at the folder's root, over the SQLite file its
//!   connection string names: a supplier's catalogue, or a team's;
//! - a KiCad symbol library, `symbols/<Nickname>.kicad_sym`, with the footprints its symbols name
//!   in `footprints/<Library>.pretty/`: a personal library, or the library of another project.
//!   [`open`] indexes it into a database library of its own ([`INDEX`]): one row per symbol, its
//!   `Footprint`, `Value`, `Description`, `Datasheet` and keywords as fields, its revision the
//!   SHA-256 of the symbol library file. A symbol library states no rights, so the index states
//!   local use allowed for each of its files (keeping a copy of a library one already holds is
//!   local use) and leaves redistribution not stated, so nothing is ever passed on on its behalf.
//!
//! An optional [`PROFILE_FILE`] beside it gives the fields typed meaning ([`Profile`]); without it
//! the default profile applies.
//!
//! **The rounds** ([`wanted`]): 1, the named file and the profile; 2, for a database library, the
//! SQLite file it names; 3, every symbol library and footprint the rows name; 4, every 3D model
//! those footprints name and every SPICE file those symbols declare. A file the folder does not
//! hold is a missing artifact the inspection reports, never an error, except the named file and
//! the database. Every path asked for is a plain relative path below the folder, and a library
//! naming more than [`MAX_FILES`] files is refused.
use super::{
    Catalogue, DBL_LIMIT, DblFile, Profile, Roots, SCAN_LIMIT, hex, inspect, plain_relative,
    read_bounded, sqlite_path,
};
use crate::Result;
use crate::library::{self, BYTE_LIMIT};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The profile beside a library, read when the folder holds one.
pub const PROFILE_FILE: &str = "lince-profile.json";
/// The most files one copy asks for.
pub const MAX_FILES: usize = 1024;
/// The stem of the database library [`open`] writes for a symbol library, in the copy only.
pub const INDEX: &str = "lince-index";

/// What names a library in its folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Named {
    /// A `.kicad_dbl` at the folder's root.
    Database(String),
    /// `symbols/<nickname>.kicad_sym`.
    Symbols { file: String, nickname: String },
}

impl Named {
    /// `parts.kicad_dbl`, or `Personal.kicad_sym` / `symbols/Personal.kicad_sym`.
    pub fn read(file: &str) -> Result<Self> {
        let file = file.trim();
        if let Some(stem) = file.strip_suffix(".kicad_dbl") {
            if stem.is_empty() || stem.contains('/') || !plain_relative(file) {
                return Err(format!(
                    "{file:?}: a database library is one .kicad_dbl file at the folder's root"
                ));
            }
            return Ok(Self::Database(file.to_owned()));
        }
        if let Some(stem) = file.strip_suffix(".kicad_sym") {
            let nickname = stem.strip_prefix("symbols/").unwrap_or(stem);
            if nickname.is_empty()
                || nickname.contains('/')
                || nickname.contains(':')
                || !plain_relative(nickname)
            {
                return Err(format!(
                    "{file:?}: a symbol library is one .kicad_sym file in the folder's symbols/"
                ));
            }
            return Ok(Self::Symbols {
                file: format!("symbols/{nickname}.kicad_sym"),
                nickname: nickname.to_owned(),
            });
        }
        Err(format!(
            "{file:?} names no library: name a .kicad_dbl database library or a .kicad_sym symbol \
             library"
        ))
    }

    /// The file's path below the folder.
    pub fn file(&self) -> &str {
        match self {
            Self::Database(file) | Self::Symbols { file, .. } => file,
        }
    }
}

/// The profile beside the library in `dir`, or the default one when there is none.
pub fn profile(dir: &Path) -> Result<Profile> {
    match read_bounded(&dir.join(PROFILE_FILE), 64 << 10)? {
        None => Ok(Profile::default()),
        Some(bytes) => {
            let text = std::str::from_utf8(&bytes)
                .map_err(|_| format!("{PROFILE_FILE} is not UTF-8 text"))?;
            Profile::from_json(text).map_err(|e| format!("{PROFILE_FILE}: {e}"))
        }
    }
}

/// The files the copy in `dir` still needs, after the ones in `tried` were asked for (present or
/// not); empty once the copy is whole. `file` names the library ([`Named::read`]).
pub async fn wanted(dir: &Path, file: &str, tried: &BTreeSet<String>) -> Result<Vec<String>> {
    let named = Named::read(file)?;
    let fresh = |paths: BTreeSet<String>| -> Result<Vec<String>> {
        let out: Vec<String> = paths.into_iter().filter(|p| !tried.contains(p)).collect();
        if tried.len() + out.len() > MAX_FILES {
            return Err(format!(
                "the library names more than {MAX_FILES} files; open a smaller one"
            ));
        }
        Ok(out)
    };
    let first = fresh(BTreeSet::from([
        named.file().to_owned(),
        PROFILE_FILE.to_owned(),
    ]))?;
    if !first.is_empty() {
        return Ok(first);
    }
    let held = |rel: &str| -> Result<Vec<u8>> {
        read_bounded(&dir.join(rel), DBL_LIMIT.max(BYTE_LIMIT as u64))?
            .ok_or_else(|| format!("the folder holds no {rel}"))
    };
    // Round 3's references: every symbol and footprint the library's rows name.
    let mut references: BTreeSet<(String, String)> = BTreeSet::new();
    match &named {
        Named::Database(dbl) => {
            let bytes = held(dbl)?;
            let parsed: DblFile = serde_json::from_slice(&bytes)
                .map_err(|e| format!("database library {dbl}: {e}"))?;
            let database = database_of(&parsed)?;
            let second = fresh(BTreeSet::from([database.clone()]))?;
            if !second.is_empty() {
                return Ok(second);
            }
            if !dir.join(&database).is_file() {
                return Err(format!(
                    "the folder holds no {database}, the database {dbl} names"
                ));
            }
            let mut cat = Catalogue::open(&dir.join(dbl), profile(dir)?, Roots::under(dir)).await?;
            let mut room = SCAN_LIMIT;
            for li in 0..cat.libraries.len() {
                if room == 0 {
                    break;
                }
                let rows = cat.rows(li, None, room).await?;
                room -= rows.len();
                references.extend(rows.into_iter().map(|e| (e.symbol, e.footprint)));
            }
            cat.close().await?;
        }
        Named::Symbols { file, nickname } => {
            let bytes = held(file)?;
            for row in symbol_rows(text_of(&bytes, file)?, nickname)? {
                references.insert((format!("{nickname}:{}", row.name), row.footprint));
            }
        }
    }
    let mut third = BTreeSet::new();
    for (symbol, footprint) in &references {
        if let Some((lib, _)) = split(symbol) {
            third.insert(format!("symbols/{lib}.kicad_sym"));
        }
        if let Some((lib, name)) = split(footprint) {
            third.insert(format!("footprints/{lib}.pretty/{name}.kicad_mod"));
        }
    }
    let wanted_third = fresh(third.clone())?;
    if !wanted_third.is_empty() {
        return Ok(wanted_third);
    }
    // Round 4: what the symbol libraries and footprints present in the copy name in turn.
    let mut fourth = BTreeSet::new();
    for rel in &third {
        let Ok(Some(bytes)) = read_bounded(&dir.join(rel), BYTE_LIMIT as u64) else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let Ok(root) = library::parse(text) else {
            continue;
        };
        if rel.starts_with("symbols/") {
            for symbol in root.children("symbol") {
                for p in symbol.children("property") {
                    if p.get(1).ok() == Some("Sim.Library")
                        && let Ok(path) = p.get(2)
                        && plain_relative(path)
                    {
                        fourth.insert(format!("spice/{path}"));
                    }
                }
            }
        } else {
            for m in root.children("model") {
                if let Some(path) = m.get(1).ok().and_then(inspect::model_path) {
                    fourth.insert(format!("3dmodels/{path}"));
                }
            }
        }
    }
    fresh(fourth)
}

/// Opens the copy in `dir` as a catalogue, read-only: the database library itself, or the index
/// [`open`] writes for a symbol library.
pub async fn open(dir: &Path, file: &str) -> Result<Catalogue> {
    let dbl = match Named::read(file)? {
        Named::Database(dbl) => dir.join(dbl),
        Named::Symbols { file, nickname } => index(dir, &file, &nickname).await?,
    };
    Catalogue::open(&dbl, profile(dir)?, Roots::under(dir)).await
}

/// Runs authored SQL against a library's SQLite file, creating the file when it is absent: how a
/// library's rows are written from text a person can review. Lince's catalogue only ever reads.
pub async fn write_rows(database: &Path, sql: &str) -> Result<()> {
    let opts = SqliteConnectOptions::new()
        .filename(database)
        .create_if_missing(true);
    let mut db = SqliteConnection::connect_with(&opts)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_owned()))
        .execute(&mut db)
        .await
        .map_err(|e| e.to_string())?;
    db.close().await.map_err(|e| e.to_string())
}

/// The SQLite file a database library names, below its own folder.
fn database_of(file: &DblFile) -> Result<String> {
    let rel = sqlite_path(&file.source, Path::new(""))?;
    rel.to_str()
        .map(str::to_owned)
        .ok_or_else(|| "the database's name is not UTF-8".to_owned())
}

/// `Library:Name`, both plain names.
fn split(reference: &str) -> Option<(&str, &str)> {
    let (lib, name) = reference.split_once(':')?;
    let plain = |s: &str| !s.is_empty() && !s.contains('/') && plain_relative(s);
    (plain(lib) && plain(name)).then_some((lib, name))
}

fn text_of<'a>(bytes: &'a [u8], rel: &str) -> Result<&'a str> {
    std::str::from_utf8(bytes).map_err(|_| format!("{rel} is not UTF-8 text"))
}

/// One symbol of a symbol library, as its index row holds it.
struct SymbolRow {
    name: String,
    footprint: String,
    value: String,
    description: String,
    datasheet: String,
    keywords: String,
}

/// The library's symbols, at most [`SCAN_LIMIT`].
fn symbol_rows(text: &str, nickname: &str) -> Result<Vec<SymbolRow>> {
    let root = library::parse(text)?;
    if root.get(0)? != "kicad_symbol_lib" {
        return Err(format!("symbols/{nickname}.kicad_sym is not a KiCad symbol library"));
    }
    let mut rows = Vec::new();
    for symbol in root.children("symbol") {
        if rows.len() == SCAN_LIMIT {
            return Err(format!(
                "symbols/{nickname}.kicad_sym holds more than {SCAN_LIMIT} symbols"
            ));
        }
        let property = |key: &str| {
            symbol
                .children("property")
                .find(|p| p.get(1).ok() == Some(key))
                .and_then(|p| p.get(2).ok())
                .map(str::to_owned)
                .unwrap_or_default()
        };
        let description = match property("Description") {
            d if d.is_empty() => property("ki_description"),
            d => d,
        };
        rows.push(SymbolRow {
            name: symbol.get(1)?.to_owned(),
            footprint: property("Footprint"),
            value: property("Value"),
            description,
            datasheet: property("Datasheet"),
            keywords: property("ki_keywords"),
        });
    }
    if rows.is_empty() {
        return Err(format!("symbols/{nickname}.kicad_sym holds no symbol"));
    }
    Ok(rows)
}

/// Writes the database library that indexes the symbol library `file` into the copy in `dir`:
/// [`INDEX`]`.kicad_dbl` over [`INDEX`]`.sqlite`, rebuilt from the library on every open. Returns
/// the database library's path.
async fn index(dir: &Path, file: &str, nickname: &str) -> Result<PathBuf> {
    let bytes = read_bounded(&dir.join(file), BYTE_LIMIT as u64)?
        .ok_or_else(|| format!("the folder holds no {file}"))?;
    let rows = symbol_rows(text_of(&bytes, file)?, nickname)?;
    let revision = format!("sha256:{}", hex(&Sha256::digest(&bytes)));
    let profile = profile(dir)?;
    let database = dir.join(format!("{INDEX}.sqlite"));
    match std::fs::remove_file(&database) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    let opts = SqliteConnectOptions::new()
        .filename(&database)
        .create_if_missing(true);
    let mut db = SqliteConnection::connect_with(&opts)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::raw_sql(
        "CREATE TABLE symbols(name TEXT PRIMARY KEY, symbol TEXT, footprint TEXT, value TEXT, \
         description TEXT, datasheet TEXT, keywords TEXT, revision TEXT, local_use TEXT)",
    )
    .execute(&mut db)
    .await
    .map_err(|e| e.to_string())?;
    for row in &rows {
        sqlx::query::<sqlx::Sqlite>("INSERT OR IGNORE INTO symbols VALUES (?,?,?,?,?,?,?,?,?)")
            .bind(row.name.clone())
            .bind(format!("{nickname}:{}", row.name))
            .bind(row.footprint.clone())
            .bind(row.value.clone())
            .bind(row.description.clone())
            .bind(row.datasheet.clone())
            .bind(row.keywords.clone())
            .bind(revision.clone())
            .bind("yes")
            .execute(&mut db)
            .await
            .map_err(|e| e.to_string())?;
    }
    db.close().await.map_err(|e| e.to_string())?;
    let field = |column: &str, name: &str| {
        json!({
            "column": column, "name": name, "visible_on_add": false,
            "visible_in_chooser": true, "show_name": true, "inherit_properties": false
        })
    };
    let mut fields = vec![
        field("value", "Value"),
        field("description", "Description"),
        field("datasheet", profile.datasheet.as_str()),
        field("keywords", "Keywords"),
        field("revision", profile.revision.as_str()),
    ];
    for rights in [
        &profile.symbol_rights,
        &profile.footprint_rights,
        &profile.model_rights,
        &profile.simulation_rights,
    ] {
        fields.push(field("local_use", rights.local_use.as_str()));
    }
    let dbl = json!({
        "meta": { "version": 0 },
        "name": nickname,
        "description": format!("the symbol library {file}, indexed by Lince"),
        "source": {
            "type": "odbc",
            "dsn": "",
            "username": "",
            "password": "",
            "timeout_seconds": 2,
            "connection_string": format!("Driver={{SQLite3}};Database=${{CWD}}/{INDEX}.sqlite")
        },
        "libraries": [{
            "name": nickname,
            "table": "symbols",
            "key": "name",
            "symbols": "symbol",
            "footprints": "footprint",
            "properties": { "description": "description" },
            "fields": fields
        }]
    });
    let path = dir.join(format!("{INDEX}.kicad_dbl"));
    std::fs::write(&path, dbl.to_string()).map_err(|e| e.to_string())?;
    Ok(path)
}
