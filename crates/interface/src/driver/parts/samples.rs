use std::path::Path;

use lince_ecad::catalogue::mirror;

macro_rules! sample {
    ($root:literal: $($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../../../../ecad/fixtures/", $root, "/", $path)))),*]
    };
}

pub(crate) const FILE: &str = "parts.kicad_dbl";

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

const SQL: &str = include_str!("../../../../ecad/fixtures/parts/parts.sql");

const UPSTREAM_FILES: &[(&str, &str)] =
    sample!["parts-upstream": "symbols/Lince_Passive.kicad_sym"];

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
