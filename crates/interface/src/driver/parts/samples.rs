//! The Lince parts sample, as regression input only: the case driver places it in a case's own
//! HOME before the program starts (a `library` line of the case's head), where the case grants its
//! folder through the file picker like any library a person keeps. Nothing in Lince opens it on
//! its own: the Workspace opens what a person grants.
//!
//! The files are the ones `lince-ecad`'s tests read (`crates/ecad/fixtures/parts/`): a KiCad
//! database library over SQL rows, with its profile, symbol and footprint libraries, 3D models
//! and SPICE models. The upstream release (`crates/ecad/fixtures/parts-upstream/`) is the same
//! library with its LED at revision 2: the LED's pins renamed, its `Sim.Pins` swapped, a new
//! forward voltage and datasheet.

use std::path::Path;

use lince_ecad::catalogue::mirror;

macro_rules! sample {
    ($root:literal: $($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../../../../ecad/fixtures/", $root, "/", $path)))),*]
    };
}

/// The file that names the sample library in its folder.
pub(crate) const FILE: &str = "parts.kicad_dbl";

/// The sample's files, by their path below its folder.
const FILES: &[(&str, &str)] = sample!["parts":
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

/// The sample's rows, as SQL.
const SQL: &str = include_str!("../../../../ecad/fixtures/parts/parts.sql");

/// The files the upstream release replaces.
const UPSTREAM_FILES: &[(&str, &str)] =
    sample!["parts-upstream": "symbols/Lince_Passive.kicad_sym"];

/// The upstream release's row update.
const UPSTREAM_SQL: &str = include_str!("../../../../ecad/fixtures/parts-upstream/rows.sql");

fn write(dir: &Path, files: &[(&str, &str)]) -> Result<(), String> {
    for (rel, text) in files {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// Places the sample library in `dir` (made when absent), its SQLite file written from its rows;
/// with `upstream`, as its upstream release. Blocks its thread.
pub(crate) fn place(dir: &Path, upstream: bool) -> Result<(), String> {
    if dir.join(FILE).exists() {
        return Err(format!("{} already holds a library", dir.display()));
    }
    write(dir, FILES)?;
    if upstream {
        write(dir, UPSTREAM_FILES)?;
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let database = dir.join("parts.sqlite");
    runtime.block_on(async {
        mirror::write_rows(&database, SQL).await?;
        if upstream {
            mirror::write_rows(&database, UPSTREAM_SQL).await?;
        }
        Ok::<(), String>(())
    })
}

/// Inputs to the placed library, including the generated SQLite bytes. Only
/// fixture names enter the report. A replacement has the upstream digest.
pub(crate) fn manifest(dir: &Path, upstream: bool) -> Result<Vec<(String, String)>, String> {
    use crate::driver::verification::{file_sha256, sha256};
    let mut files = std::collections::BTreeMap::from_iter(FILES.iter().copied());
    files.insert("parts.sql", SQL);
    if upstream {
        files.extend(UPSTREAM_FILES.iter().copied());
        files.insert("rows.sql", UPSTREAM_SQL);
    }
    let mut read: Vec<_> = files.into_iter()
        .map(|(name, bytes)| (format!("parts/{name}"), sha256(bytes.as_bytes())))
        .collect();
    read.push(("parts/parts.sqlite".into(), file_sha256(&dir.join("parts.sqlite"))?));
    Ok(read)
}

/// The sample placed in a scratch directory and opened as a library copy, as the Workspace keeps
/// one: for the tests of the showcases that read the libraries a person opened.
#[cfg(test)]
pub(crate) fn copy(upstream: bool) -> Result<super::LibraryCopy, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    place(dir.path(), upstream)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let (catalogue, revision) = runtime.block_on(async {
        let cat = mirror::open(dir.path(), FILE).await?;
        let named = (cat.name.clone(), cat.revision.clone());
        cat.close().await?;
        Ok::<_, String>(named)
    })?;
    Ok(super::LibraryCopy {
        folder: if upstream { "parts-r2" } else { "parts" }.into(),
        file: FILE.into(),
        dir: std::sync::Arc::new(dir),
        catalogue,
        revision,
    })
}
