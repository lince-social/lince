//! The Laboratory's observed layer (Workspace stage 097): Model once over a bounded window of a
//! camera, an observed layer adopted for an explicit target, a result of an old calibration
//! generation rejected, and the target reopened with its attribution and no frames.
//!
//! `lince_journal::model::observation::fixture` on a new store in a scratch directory: a room
//! with an authored table, a ceiling camera looking straight down and two synthetic frames made in
//! code (the empty room, then a simple object on the floor). No recording, camera or model provider
//! is used: the model is the implemented difference-of-frames detector. Uncalibrated, the run
//! gives an image-space region only; calibrated, a ground proxy with its uncertainty, capture time
//! and coverage; an auto-exposure change gives nothing. The camera is calibrated again, so the
//! earlier result is refused; a new run is adopted through the room's furnishing delegation, the
//! proxy moved by hand, and the store, the desk and the attribution reopened. Every file left is
//! searched for a frame's pixels. Nothing is kept: the scratch directory goes with the run.

mod promotion;
pub use promotion::controls;

use std::path::{Path, PathBuf};

use lince_journal::model::ModelStore;
use lince_journal::model::delegation::{Desk, Operation};
use lince_journal::model::observation::{
    self, Blobs, Camera, Frame, Layer, Observed, Task, VisionModel, fixture,
};
use lince_scene::doc::{Coordinate, Decimal};
use lince_scene::ids::SlotId;

/// The panel's button.
pub const TITLE: &str = "Model once";
/// The status while the run is under way.
pub const WORKING: &str = "Model once: observing the room through the ceiling camera…";
/// The status when the run's thread could not start.
pub const NO_THREAD: &str = "Model once: the run could not start.";

const OPERATOR: &str = "Local operator";
const AGENT: &str = "Fiote";

/// The run: the status line and the lines under it. Blocks its thread (call it off the Content
/// thread).
pub fn showcase() -> (String, Vec<String>) {
    let mut lines = Vec::new();
    let dir = match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(e) => return (format!("{TITLE}: {e}"), lines),
    };
    match run(dir.path(), &mut lines) {
        Ok(status) => (status, lines),
        Err(e) => (format!("{TITLE}: {e}"), lines),
    }
}

fn number(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

fn metres(v: [f64; 3]) -> String {
    v.map(number).join(", ")
}

fn once(
    store: &ModelStore,
    target: SlotId,
    camera: &Camera,
    window: &[Frame],
) -> Result<Observed, String> {
    let mut model = Blobs::DEFAULT;
    observation::model_once(
        store,
        Some(&mut model as &mut dyn VisionModel),
        &Task {
            target,
            floor: fixture::FLOOR,
            camera,
            window,
        },
    )
    .map_err(|e| e.to_string())
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            files(&path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

fn run(dir: &Path, lines: &mut Vec<String>) -> Result<String, String> {
    let (doc, ids) = fixture::observed_room();
    let store_dir = dir.join("store");
    let mut store = ModelStore::create_dir(&store_dir, doc).map_err(|e| e.to_string())?;
    let mut desk = Desk::default();
    let d = desk
        .furnish(&store, OPERATOR, AGENT, fixture::grant(&ids), 8)
        .map_err(|e| e.to_string())?;
    let mut camera = fixture::camera();
    let [lo, hi] = fixture::FLOOR;
    lines.push(format!(
        "Target · Room floor {} × {} m · {} {} × {} · uncalibrated",
        number(hi[0] - lo[0]),
        number(hi[1] - lo[1]),
        camera.id,
        camera.width,
        camera.height
    ));

    // Uncalibrated: an image-space region, and no spatial output.
    let window = fixture::window();
    let image = once(&store, ids.room, &camera, &window)?;
    let region = image.regions.first().ok_or("no region was observed")?;
    lines.push(format!(
        "Image space · {} at pixels {}, {} to {}, {} · confidence {} · captured at {} µs on {} · no spatial output without a calibration",
        region.label,
        number(region.lo[0]),
        number(region.lo[1]),
        number(region.hi[0]),
        number(region.hi[1]),
        number(region.confidence),
        region.captured_us,
        image.domain
    ));

    // Calibrated: a ground proxy with its uncertainty, capture time and coverage.
    let calibration = fixture::calibration();
    let generation = camera
        .recalibrate(Some(calibration))
        .map_err(|e| e.to_string())?;
    lines.push(format!(
        "Calibrated · generation {generation} · camera at {} m · residual {} px",
        metres(calibration.position),
        number(calibration.residual_px)
    ));
    let old = once(&store, ids.room, &camera, &window)?;
    let row = window
        .get(1)
        .and_then(|f| f.luma.get(30 * 64..31 * 64))
        .map(<[u8]>::to_vec)
        .ok_or("the window has no second frame")?;
    drop(window);
    let proxy = old.proxies.first().ok_or("no proxy was observed")?;
    lines.push(format!(
        "Proxy · {} at {} m · footprint {} × {} m · height unknown · captured at {} µs · σ {} m",
        proxy.label,
        metres(proxy.at.map(|c| c.metres)),
        number(proxy.footprint[0]),
        number(proxy.footprint[1]),
        proxy.captured_us,
        number(proxy.sigma[0])
    ));
    if let Some(c) = old.coverage {
        lines.push(format!(
            "Coverage · floor {} to {} × {} to {} m · {}% unknown",
            number(c.lo[0]),
            number(c.hi[0]),
            number(c.lo[1]),
            number(c.hi[1]),
            number(c.unknown * 100.0)
        ));
    }
    let quiet = once(&store, ids.room, &camera, &fixture::exposure_window())?;
    lines.push(format!(
        "Auto-exposure · the whole image 30 levels brighter · {} objects",
        quiet.regions.len()
    ));

    // Calibrated again: the earlier result is refused.
    let moved = fixture::moved_calibration();
    let generation = camera.recalibrate(Some(moved)).map_err(|e| e.to_string())?;
    lines.push(format!(
        "Recalibrated · generation {generation} · camera at {} m",
        metres(moved.position)
    ));
    match old.adopt(&mut desk, &mut store, &d.id, &camera, ids.proxy_part) {
        Err(why) => lines.push(format!("Rejected · {why}")),
        Ok(_) => return Err("a result of the old generation was adopted".into()),
    }

    // Observed again and adopted.
    let observed = once(&store, ids.room, &camera, &fixture::window())?;
    let layer = observed
        .adopt(&mut desk, &mut store, &d.id, &camera, ids.proxy_part)
        .map_err(|e| e.to_string())?;
    let slot = *layer.slots.first().ok_or("no proxy was adopted")?;
    let entry = layer.receipts.first().map_or(0, |r| r.receipt.seq);
    let at = store
        .document()
        .placements
        .get(&slot)
        .map(|p| p.pose.metres())
        .ok_or("the proxy is missing")?;
    lines.push(format!(
        "Adopted · Observed proxy at {} m · entry {entry} · {AGENT} for {OPERATOR}",
        metres(at)
    ));
    let to = [3_000, 0, 3_100].map(|mantissa| Coordinate::typed(Decimal { mantissa, scale: 3 }));
    let hand = desk
        .native(&mut store, &Operation::Move { target: slot, to })
        .map_err(|e| e.to_string())?;
    lines.push(format!(
        "Entry {} · {OPERATOR} · moved the proxy to {} m by hand",
        hand.receipt.seq,
        metres(to.map(|c| c.metres))
    ));

    // Saved and reopened: the attribution, and no frame in any file.
    let layer_file = dir.join("observed-layer");
    let desk_file = dir.join("delegations");
    layer.save(&layer_file).map_err(|e| e.to_string())?;
    desk.save(&desk_file).map_err(|e| e.to_string())?;
    store.snapshot().map_err(|e| e.to_string())?;
    drop(store);
    let (store, _) = ModelStore::open_dir(&store_dir).map_err(|e| e.to_string())?;
    let read = Layer::open(&layer_file).map_err(|e| e.to_string())?;
    if read != layer || !store.document().placements.contains_key(&slot) {
        return Err("the reopened layer differs".into());
    }
    let mut all = Vec::new();
    files(dir, &mut all).map_err(|e| e.to_string())?;
    let mut frames = 0usize;
    for path in &all {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        if bytes.windows(row.len()).any(|w| w == row.as_slice()) {
            frames = frames.saturating_add(1);
        }
    }
    let o = &read.observed;
    let survey =
        lince_laboratory::geist::site::survey::GroundSurvey::from_layer(&read, &camera, [0.; 3])?;
    for p in &survey.proxies {
        lines.push(format!(
            "Geist · observed {} · east, north, up {} m · 1σ ellipse {:.3} × {:.3} m",
            p.slot,
            metres(p.at_m),
            p.ellipse_m[0],
            p.ellipse_m[1]
        ));
    }
    lines.push(format!(
        "Reopened · {} {} · {} · window {} to {} µs · generation {} · {} proxy · {} of {} files hold a frame",
        o.model.name,
        o.model.version,
        o.camera,
        o.window[0],
        o.window[1],
        o.calibration.map_or_else(|| "none".to_string(), |g| g.to_string()),
        read.slots.len(),
        frames,
        all.len()
    ));
    if frames != 0 {
        return Err("a frame was kept".into());
    }
    Ok(format!(
        "{TITLE}: 1 object observed, the old generation rejected, adopted and reopened with its attribution and no frames"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The showcase end to end, the card's check among it.
    #[test]
    fn a_layer_is_observed_adopted_and_reopened_without_frames() {
        let (status, lines) = showcase();
        assert_eq!(
            status,
            "Model once: 1 object observed, the old generation rejected, adopted and reopened with its attribution and no frames",
            "{lines:?}"
        );
        let expected = [
            "Target · Room floor 4 × 5 m · ceiling camera 64 × 48 · uncalibrated",
            "Image space · object at pixels 40, 28 to 48, 36 · confidence 1 · captured at 118333 µs on ceiling camera clock · no spatial output without a calibration",
            "Calibrated · generation 1 · camera at 2, 3, 2.5 m · residual 0.3 px",
            "Coverage · floor 0 to 4 × 0.7 to 4.3 m · 28% unknown",
            "Auto-exposure · the whole image 30 levels brighter · 0 objects",
            "Recalibrated · generation 2 · camera at 2.2, 3, 2.5 m",
            "Rejected · it was made under calibration generation 1; the camera is at 2",
            "Adopted · Observed proxy at 3.1, 0, 3.1 m · entry 1 · Fiote for Local operator",
            "Entry 2 · Local operator · moved the proxy to 3, 0, 3.1 m by hand",
        ];
        for line in expected {
            assert!(lines.iter().any(|l| l == line), "{line} in {lines:?}");
        }
        assert!(lines.iter().any(|l| l.starts_with(
            "Proxy · object at 2.9, 0, 3.1 m · footprint 0.6 × 0.6 m · height unknown · captured at 118333 µs · σ "
        )));
        assert!(lines.iter().any(|l| l.starts_with(
            "Reopened · difference blobs 1 · ceiling camera · window 0 to 100000 µs · generation 2 · 1 proxy · 0 of "
        )));
    }
}
