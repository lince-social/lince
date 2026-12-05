//! The Lince parts fixture of Workspace stage 113, shipped in the binary so the catalogue can be
//! explored without a network: a KiCad database library over a SQLite file with four libraries
//! (resistors, a polarized LED, a dual op amp, a pin header), their KiCad symbol and footprint
//! files, two 3D models and two SPICE models. Everything was authored for Lince under MIT; the
//! rights columns are fixture declarations. Deliberate gaps: the resistors' Power column is
//! absent, the 3D models' redistribution is not stated, the LED's cathode has no model pin and
//! its model may not be passed on, the header's square pin 1 is a land the importer does not
//! take and its 3D model file is missing, and R-100K-0805 states no revision.
use super::{Profile, Roots};
use crate::Result;
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use std::path::{Path, PathBuf};

macro_rules! fixture {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../../fixtures/parts/", $path)))),*]
    };
}

/// The fixture's files, by their path below its directory.
pub const FILES: &[(&str, &str)] = fixture![
    "parts.kicad_dbl",
    "symbols/Lince_Passive.kicad_sym",
    "symbols/Lince_Active.kicad_sym",
    "symbols/Lince_Connector.kicad_sym",
    "footprints/Lince_Round.pretty/R_0805_Round.kicad_mod",
    "footprints/Lince_Round.pretty/LED_0603_Round.kicad_mod",
    "footprints/Lince_Round.pretty/DIP-8_Round.kicad_mod",
    "footprints/Lince_Connector.pretty/PinHeader_1x02.kicad_mod",
    "3dmodels/Lince_Round.3dshapes/R_0805_Round.wrl",
    "3dmodels/Lince_Round.3dshapes/LED_0603_Round.wrl",
    "spice/LED_Red.lib",
    "spice/OpAmp_Dual.lib",
];

/// The catalogue's rows, as SQL.
pub const SQL: &str = include_str!("../../fixtures/parts/parts.sql");

/// What the fixture's fields mean.
pub const PROFILE: &str = include_str!("../../fixtures/parts/profile.json");

pub fn profile() -> Result<Profile> {
    Profile::from_json(PROFILE)
}

/// Writes the fixture into `dir` (a scratch directory) and builds its SQLite file; returns the
/// library file's path. The library roots are [`Roots::under`] `dir`.
pub async fn build(dir: &Path) -> Result<PathBuf> {
    for (rel, text) in FILES {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
    }
    let opts = SqliteConnectOptions::new()
        .filename(dir.join("parts.sqlite"))
        .create_if_missing(true);
    let mut db = SqliteConnection::connect_with(&opts)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::raw_sql(SQL)
        .execute(&mut db)
        .await
        .map_err(|e| e.to_string())?;
    db.close().await.map_err(|e| e.to_string())?;
    Ok(dir.join("parts.kicad_dbl"))
}

/// The fixture's library roots below `dir`.
pub fn roots(dir: &Path) -> Roots {
    Roots::under(dir)
}
