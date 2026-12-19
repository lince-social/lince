//! The Lince parts sample library, as test input only: a KiCad database library over a SQLite file
//! with four libraries (resistors, a polarized LED, a dual op amp, a pin header), their KiCad
//! symbol and footprint files, two 3D models and two SPICE models. Everything was authored for
//! Lince under MIT; the rights columns are sample declarations. Deliberate gaps: the resistors'
//! Power column is absent, the 3D models' redistribution is not stated, the LED's cathode has no
//! model pin and its model may not be passed on, the header's square pin 1 is a land the importer
//! does not take and its 3D model file is missing, and R-100K-0805 states no revision.
//!
//! Its files live in `crates/ecad/fixtures/parts/`; its upstream update (stage 114) in
//! `crates/ecad/fixtures/parts-upstream/`. Nothing of it ships: a test includes this module by path
//! (`#[path = "support/parts.rs"] mod fixture;`), and the interface's regression cases place the
//! same files in their own HOME.
#![allow(dead_code, reason = "each test that includes the sample uses only part of it")]

use lince_ecad::Result;
use lince_ecad::catalogue::{Profile, Roots, mirror};
use std::path::{Path, PathBuf};

macro_rules! sample {
    ($root:literal: $($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../../fixtures/", $root, "/", $path)))),*]
    };
}

/// The sample's files, by their path below its folder.
pub const FILES: &[(&str, &str)] = sample!["parts":
    "parts.kicad_dbl",
    "lince-profile.json",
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

/// What the sample's fields mean.
pub const PROFILE: &str = include_str!("../../fixtures/parts/lince-profile.json");

/// Stage 114's upstream update: the files it replaces, by their path below the folder.
pub const UPSTREAM_FILES: &[(&str, &str)] =
    sample!["parts-upstream": "symbols/Lince_Passive.kicad_sym"];

/// Stage 114's upstream update of the LED's row (`Diodes`/`LED-RED-0603`, revision 2).
pub const UPSTREAM_SQL: &str = include_str!("../../fixtures/parts-upstream/rows.sql");

pub fn profile() -> Result<Profile> {
    Profile::from_json(PROFILE)
}

fn write(dir: &Path, files: &[(&str, &str)]) -> Result<()> {
    for (rel, text) in files {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Writes the sample into `dir` (a scratch directory) and builds its SQLite file; returns the
/// library file's path. The library roots are [`Roots::under`] `dir`.
pub async fn build(dir: &Path) -> Result<PathBuf> {
    write(dir, FILES)?;
    mirror::write_rows(&dir.join("parts.sqlite"), SQL).await?;
    Ok(dir.join("parts.kicad_dbl"))
}

/// Publishes stage 114's upstream update into a sample [`build`] wrote in `dir`, as the source
/// would: the symbol library replaced (the LED's pins renamed, its `Sim.Pins` swapped) and the
/// row updated in the SQLite file. Lince's catalogue only ever reads it.
pub async fn upstream(dir: &Path) -> Result<()> {
    write(dir, UPSTREAM_FILES)?;
    mirror::write_rows(&dir.join("parts.sqlite"), UPSTREAM_SQL).await
}

/// The sample's library roots below `dir`.
pub fn roots(dir: &Path) -> Roots {
    Roots::under(dir)
}
