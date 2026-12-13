//! The Laboratory's city region download (Workspace stage 086): the regional acquisition of the
//! map's Navigation panel (`lince_map::region::prepare`) on a bounded real-city definition, with
//! its tiles served from a local map source in a scratch directory, so that the interruption and
//! the resume land on the same tiles every run and no tile server is contacted.
//!
//! The centre of Florianópolis is acquired from zoom 0 to 14. Some of the finest source tiles
//! carry only buildings, which the map leaves out: their detail is unknown. The acquisition is
//! interrupted after a few tiles, one of its verified checkpoints is damaged on disk, and it is
//! retried with the same choices: only the tiles without a sound checkpoint are fetched again.
//! The completed directory is published under its own name, outside the evictable cache, with
//! its coverage as ranges of cube-face cells and a cost card of bytes per square kilometre for
//! each level; it is then opened as an offline pack.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use lince_map::region::{Definition, Progress, prepare};
use lince_map::region_cover::{cost_card, cover};
use lince_map::{Bounds, Settings, Tile, TileStore};

/// The panel's button.
pub const BENCH: &str = "City region download";
/// The status while the run is under way.
pub const WORKING: &str = "City region download: acquiring the centre of Florianópolis…";
/// The status when the run's thread could not start.
pub const NO_THREAD: &str = "City region download: the run could not start.";

const INTERRUPT_AFTER: u64 = 6;
const NAME: &str = "florianopolis-centre";

fn area() -> Bounds {
    Bounds {
        west: -48.5600,
        south: -27.6000,
        east: -48.5300,
        north: -27.5800,
    }
}

fn definition() -> Definition {
    Definition {
        dataset: "Florianópolis centre".into(),
        source: "Lince local source fixture".into(),
        date: "2026-12-06".into(),
        license: "CC0-1.0".into(),
        credits: "Lince".into(),
        coverage: area(),
        min_zoom: 0,
        max_zoom: 14,
    }
}

/// A vector tile with one empty layer of this name.
fn tile_bytes(layer: &str) -> Vec<u8> {
    let mut body = vec![0x0a, layer.len() as u8];
    body.extend_from_slice(layer.as_bytes());
    body.extend_from_slice(&[0x28, 0x80, 0x20, 0x78, 0x02]);
    let mut out = vec![0x1a, body.len() as u8];
    out.extend(body);
    out
}

/// Whether the source holds only buildings for this tile (its detail unknown to the map).
fn buildings_only(t: Tile) -> bool {
    t.z == 14 && (t.x + t.y) % 2 == 1
}

/// The run: the status line and the lines under it. Blocks its thread (call it off the Content
/// thread).
pub fn showcase() -> (String, Vec<String>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => return (format!("{BENCH}: {e}"), Vec::new()),
    };
    let mut lines = Vec::new();
    match runtime.block_on(run(&mut lines)) {
        Ok(status) => (status, lines),
        Err(e) => (format!("{BENCH}: {e}"), lines),
    }
}

fn store(cache: &Path) -> Result<Arc<TileStore>, String> {
    TileStore::new(
        Settings {
            storage_megabytes: 64,
            ..Settings::default()
        },
        cache,
    )
}

async fn run(lines: &mut Vec<String>) -> Result<String, String> {
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let cache = scratch.path().join("cache");
    let parent = scratch.path().join("packs");
    let destination = parent.join(NAME);
    let tiles = definition().tiles()?;
    let km2 = cover(area(), 14)?.area_km2;
    lines.push(format!(
        "Region · {} · {:.4}, {:.4} to {:.4}, {:.4} · zoom 0–14 · {} tiles · {km2:.2} km²",
        definition().dataset,
        area().west,
        area().south,
        area().east,
        area().north,
        tiles.len()
    ));

    // The local source: every tile of the pyramid, some of the finest with buildings only.
    let first = store(&cache)?;
    let root = cache.join(first.settings().source_id());
    for t in &tiles {
        let dir = root.join(t.z.to_string()).join(t.x.to_string());
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let layer = if buildings_only(*t) {
            "buildings"
        } else {
            "roads"
        };
        std::fs::write(dir.join(format!("{}.pbf", t.y)), tile_bytes(layer))
            .map_err(|e| e.to_string())?;
    }

    // Interrupted after a few tiles.
    let cancel = Arc::new(AtomicBool::new(false));
    let (stop, count) = (cancel.clone(), AtomicU64::new(0));
    let progress = Arc::new(Progress {
        wake: Some(Arc::new(move || {
            // The first wake announces the total; each later one is a tile done.
            if count.fetch_add(1, Ordering::Relaxed) >= INTERRUPT_AFTER {
                stop.store(true, Ordering::Relaxed);
            }
        })),
        ..Progress::default()
    });
    let interrupted = prepare(
        first,
        definition(),
        destination.clone(),
        cancel,
        progress.clone(),
    )
    .await;
    let done = progress.completed.load(Ordering::Relaxed);
    let why = match interrupted {
        Ok(_) => return Err("the acquisition finished before its interruption".into()),
        Err(e) => e,
    };
    let checkpoints: Vec<_> = std::fs::read_dir(&parent)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".lince-region-resume-")
        })
        .flat_map(|e| std::fs::read_dir(e.path()).into_iter().flatten())
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    lines.push(format!(
        "Interrupted after {done} of {} tiles · {why} · {} verified checkpoints kept · nothing published: {}",
        tiles.len(),
        checkpoints.len(),
        !destination.exists()
    ));
    let damaged = checkpoints
        .iter()
        .min()
        .ok_or("the interruption kept no checkpoint")?;
    std::fs::write(
        damaged,
        b"not the tile that was verified here, damaged on disk",
    )
    .map_err(|e| e.to_string())?;
    lines.push("One checkpoint damaged on disk".into());

    // Retried with the same choices.
    let second = store(&cache)?;
    let manifest = prepare(
        second.clone(),
        definition(),
        destination.clone(),
        Arc::new(AtomicBool::new(false)),
        Arc::new(Progress::default()),
    )
    .await?;
    // Count alone cannot distinguish a refetched good checkpoint from a
    // missing tile that was skipped. Compare the individual source reads.
    let mut resumed = Vec::new();
    for t in &tiles {
        let key = format!("{}-{}-{}.tile", t.z, t.x, t.y);
        let intact = checkpoints
            .iter()
            .any(|p| p != damaged && p.ends_with(&key));
        let loaded = second.progress(std::slice::from_ref(t)).completed == 1;
        if loaded == intact {
            return Err(format!(
                "Unexpected regional retry for {key} (loaded {loaded})"
            ));
        }
        if loaded {
            resumed.push(format!("{}/{}/{}", t.z, t.x, t.y));
        }
    }
    let fetched = resumed.len();
    let unknown = tiles.iter().filter(|t| buildings_only(**t)).count();
    lines.push(format!(
        "Resumed with the same choices · {fetched} tiles fetched again ({} without a checkpoint, 1 damaged) · {} files published",
        fetched.saturating_sub(1),
        manifest.files.len()
    ));
    lines.push(format!(
        "Local source reads on retry · {}",
        resumed.join(", ")
    ));
    lines.push(format!(
        "Published and pinned {NAME} outside the cache: {} · cost {}",
        destination.exists() && !destination.starts_with(&cache),
        cost_card(&manifest)
    ));

    // The coverage it keeps, and the pack opened offline.
    let evidence: serde_json::Value = serde_json::from_slice(
        &std::fs::read(destination.join("coverage.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let ranges = evidence["cube_cover"]["ranges"]
        .as_array()
        .map_or(0, Vec::len);
    let missing = evidence["missing_source_tiles"]
        .as_array()
        .map_or(0, Vec::len);
    lines.push(format!(
        "Coverage · cube-face cells at level {} in {ranges} ranges · {missing} source tiles of unknown detail · pinned {}",
        evidence["cube_cover"]["level"], evidence["pinned"]
    ));
    drop(second);
    // Reopen with neither the local source nor its evictable cache present.
    std::fs::remove_dir_all(&cache).map_err(|e| e.to_string())?;
    let opened = lince_map::pack::manifest(&destination)?;
    let mut verified = 0;
    let mut absent = 0;
    for t in &tiles {
        let path = format!("{}/{}/{}.pbf", t.z, t.x, t.y);
        match lince_map::pack::read_tile(&destination, &path)? {
            Some(_) if !buildings_only(*t) => verified += 1,
            None if buildings_only(*t) => absent += 1,
            _ => return Err(format!("Unexpected offline coverage at {path}")),
        }
    }
    lines.push(format!(
        "Opened offline · {} · {verified} tiles verified · {absent} without a tile, shown as unknown",
        opened.dataset
    ));
    Ok(format!(
        "{BENCH}: interrupted after {done} of {} tiles, resumed fetching {fetched}, published and pinned with {unknown} tiles of unknown detail",
        tiles.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regional_resume_reads_only_missing_and_damaged_ids_then_opens_without_source() {
        let (status, lines) = showcase();
        assert!(
            status.contains("interrupted after 6 of 21 tiles, resumed fetching 16"),
            "{status}"
        );
        let report = lines.join("\n");
        assert!(report.contains("6 verified checkpoints kept · nothing published: true"));
        assert!(report.contains("18 tiles verified · 3 without a tile, shown as unknown"));
        let cost = report
            .split_once("· cost ")
            .unwrap()
            .1
            .lines()
            .next()
            .unwrap();
        let levels = cost.split("; ").collect::<Vec<_>>();
        assert_eq!(levels.len(), 15);
        let area_km2 = cover(area(), 14).unwrap().area_km2;
        for (z, level) in levels.into_iter().enumerate() {
            let count = definition()
                .tiles()
                .unwrap()
                .into_iter()
                .filter(|t| t.z as usize == z && !buildings_only(*t))
                .count();
            let bytes = count * tile_bytes("roads").len();
            assert_eq!(
                level,
                format!("z{z}: {bytes} bytes, {:.1} B/km²", bytes as f64 / area_km2)
            );
        }
    }
}
