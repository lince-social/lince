use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use lince_map::region::{Definition, Progress, prepare};
use lince_map::region_cover::{cost_card, cover};
use lince_map::{Bounds, Settings, Tile, TileStore};

pub const BENCH: &str = "City region download";
pub const WORKING: &str = "City region download: acquiring the centre of Florianópolis…";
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

fn tile_bytes(layer: &str) -> Vec<u8> {
    let mut body = vec![0x0a, layer.len() as u8];
    body.extend_from_slice(layer.as_bytes());
    body.extend_from_slice(&[0x28, 0x80, 0x20, 0x78, 0x02]);
    let mut out = vec![0x1a, body.len() as u8];
    out.extend(body);
    out
}

fn source_tile(t: Tile) -> Vec<u8> {
    match t.z {
        14 if (t.x + t.y) % 2 == 1 => Vec::new(),
        14 => tile_bytes("buildings"),
        _ => tile_bytes("roads"),
    }
}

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

    let first = store(&cache)?;
    let root = cache.join(first.settings().source_id());
    for t in &tiles {
        let dir = root.join(t.z.to_string()).join(t.x.to_string());
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(format!("{}.pbf", t.y)), source_tile(*t))
            .map_err(|e| e.to_string())?;
    }

    let cancel = Arc::new(AtomicBool::new(false));
    let (stop, count) = (cancel.clone(), AtomicU64::new(0));
    let progress = Arc::new(Progress {
        wake: Some(Arc::new(move || {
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

    let second = store(&cache)?;
    let manifest = prepare(
        second.clone(),
        definition(),
        destination.clone(),
        Arc::new(AtomicBool::new(false)),
        Arc::new(Progress::default()),
    )
    .await?;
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
    let unknown = tiles.iter().filter(|t| source_tile(**t).is_empty()).count();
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
    if missing != unknown {
        return Err("The pack has unexpected gaps".into());
    }
    drop(second);
    std::fs::remove_dir_all(&cache).map_err(|e| e.to_string())?;
    let opened = lince_map::pack::manifest(&destination)?;
    let mut verified = 0;
    let mut absent = 0;
    for t in &tiles {
        let path = format!("{}/{}/{}.pbf", t.z, t.x, t.y);
        match lince_map::pack::read_tile(&destination, &path)? {
            Some(bytes) if !bytes.is_empty() && bytes == source_tile(*t) => verified += 1,
            None if source_tile(*t).is_empty() => absent += 1,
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
            let bytes: usize = definition()
                .tiles()
                .unwrap()
                .into_iter()
                .filter(|t| t.z as usize == z)
                .map(|t| source_tile(*t).len())
                .sum();
            assert_eq!(
                level,
                format!("z{z}: {bytes} bytes, {:.1} B/km²", bytes as f64 / area_km2)
            );
        }
    }
}
