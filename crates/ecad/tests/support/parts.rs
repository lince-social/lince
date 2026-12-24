#![allow(dead_code, reason = "each test that includes the sample uses only part of it")]

use lince_ecad::Result;
use lince_ecad::catalogue::{Profile, Roots, mirror};
use std::path::{Path, PathBuf};

macro_rules! sample {
    ($root:literal: $($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../../fixtures/", $root, "/", $path)))),*]
    };
}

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

pub const SQL: &str = include_str!("../../fixtures/parts/parts.sql");

pub const PROFILE: &str = include_str!("../../fixtures/parts/lince-profile.json");

pub const UPSTREAM_FILES: &[(&str, &str)] =
    sample!["parts-upstream": "symbols/Lince_Passive.kicad_sym"];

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

pub async fn build(dir: &Path) -> Result<PathBuf> {
    write(dir, FILES)?;
    mirror::write_rows(&dir.join("parts.sqlite"), SQL).await?;
    Ok(dir.join("parts.kicad_dbl"))
}

pub async fn upstream(dir: &Path) -> Result<()> {
    write(dir, UPSTREAM_FILES)?;
    mirror::write_rows(&dir.join("parts.sqlite"), UPSTREAM_SQL).await
}

pub fn roots(dir: &Path) -> Roots {
    Roots::under(dir)
}
