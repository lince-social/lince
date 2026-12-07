//! The Laboratory's observed captures (Workspace stage 098): the registered views stage 098's
//! "Refresh an observed layer" castle reads on its schedule, written into a folder the person
//! names as two cameras would deliver them. Each press writes `manifest.json` again with the
//! current time and the views' images (16 × 16 px of one grey): the front camera at 60 and the
//! side camera at 120, then the front changed to 200, then the side changed to 30, then the side
//! camera lost. A further button replays a day of minute updates through the layer's history.

use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// The field naming the folder the captures are written into.
pub const FOLDER: &str = "Capture folder";
/// The buttons, in the order a run presses them.
pub const WRITE: &str = "Write observed captures";
pub const CHANGE_FRONT: &str = "Change the front view";
pub const CHANGE_SIDE: &str = "Change the side view";
pub const LOSE_SIDE: &str = "Lose the side view";
pub const DAY: &str = "Compact a day of minute updates";

/// The grey levels of the front and side views for each button (`None`: the camera is lost).
pub fn levels(button: &str) -> (u8, Option<u8>) {
    match button {
        CHANGE_FRONT => (200, Some(120)),
        CHANGE_SIDE => (200, Some(30)),
        LOSE_SIDE => (200, None),
        _ => (60, Some(120)),
    }
}

fn replace(folder: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let mut f = tempfile::NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
    f.write_all(bytes)
        .and_then(|_| f.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    f.persist(folder.join(name)).map_err(|e| e.to_string())?;
    Ok(())
}

fn png(level: u8) -> Result<Vec<u8>, String> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageLuma8(image::GrayImage::from_pixel(16, 16, image::Luma([level])))
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// Writes the views for `button` into `folder`: the status line.
pub fn write(folder: &str, button: &str) -> String {
    match write_views(Path::new(folder), button) {
        Ok(text) => text,
        Err(e) => format!("Observed captures: {e}"),
    }
}

fn write_views(folder: &Path, button: &str) -> Result<String, String> {
    if !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (front, side) = levels(button);
    let mut views = vec![("front", front)];
    if let Some(side) = side {
        views.push(("side", side));
    }
    let mut manifest = Vec::new();
    for (camera, level) in &views {
        let image = format!("{camera}-{level}.png");
        replace(folder, &image, &png(*level)?)?;
        manifest.push(serde_json::json!({
            "camera": camera,
            "frame": "Observed surface",
            "unix_seconds": now,
            "image": image,
        }));
    }
    let text = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    replace(folder, "manifest.json", &text)?;
    Ok(format!(
        "Observed captures: {} written at {now}",
        views
            .iter()
            .map(|(camera, level)| format!("{camera} {level}"))
            .collect::<Vec<_>>()
            .join(" and ")
    ))
}
