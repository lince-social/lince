//! Overview's items (P-46; Elements' spec, `overview_items`): when Overview opens, the Stage lists
//! what each saved workspace it holds shows — its saved placements, bottom to top, with their
//! boxes (an Area's cards are its result, not the user's placements, unless the user changed one);
//! the Content thread names them and fits each workspace's boxes into its preview, keeping their
//! proportions. Program windows are not listed yet: Overview opens an item by its item id.

use lince_stage::host::Host;
use lince_stage::shell::placements::{ContentRef, pl_flags};
use lince_stage::stage::Stage;
use lince_wire::ItemId;

/// The tools' preview of a workspace: 900 × `PREVIEW_H` px (`lince_tools_workspace::overview`).
const PREVIEW_W: f64 = 900.0;

/// A Stage workspace and its saved placements, bottom to top, each with its box (x0, y0, x1, y1,
/// world units).
pub type Held = (u8, Vec<(ItemId, [f64; 4])>);

/// On the Stage thread: what each of `stages` shows, in one pass over the placement table. A
/// hidden or removed placement, one of no size and an item that is no saved placement are left
/// out.
pub fn held<H: Host>(stage: &Stage<H>, stages: &[u8]) -> Vec<Held> {
    let pl = &stage.shell().placements;
    let mut out: Vec<(u8, Vec<(u32, ItemId, [f64; 4])>)> = stages.iter().map(|&s| (s, Vec::new())).collect();
    for row in 0..pl.len() as usize {
        if pl.flags[row] & (pl_flags::HIDDEN | pl_flags::REMOVED) != 0 {
            continue;
        }
        let ContentRef::Native(item) = pl.content[row] else { continue };
        let Some(slot) = out.iter_mut().find(|(s, _)| *s == pl.workspace[row]) else { continue };
        let b = [pl.bx0[row], pl.by0[row], pl.bx1[row], pl.by1[row]];
        if stage.item_pid(item).is_some() && b[2] > b[0] && b[3] > b[1] && b.iter().all(|v| v.is_finite()) {
            slot.1.push((pl.z_rank[row], item, b));
        }
    }
    out.into_iter()
        .map(|(s, mut v)| {
            v.sort_by_key(|(z, ..)| *z);
            (s, v.into_iter().map(|(_, item, b)| (item, b)).collect())
        })
        .collect()
}

/// Each box as fractions of the preview (`preview_h` px high, 900 wide): the boxes' bounds fitted
/// whole and centred, proportions kept.
pub fn fit(boxes: &[[f64; 4]], preview_h: f64) -> Vec<[f32; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for b in boxes {
        x0 = x0.min(b[0]);
        y0 = y0.min(b[1]);
        x1 = x1.max(b[2]);
        y1 = y1.max(b[3]);
    }
    let (w, h) = ((x1 - x0).max(1e-9), (y1 - y0).max(1e-9));
    let s = (PREVIEW_W / w).min(preview_h / h);
    let (ox, oy) = ((PREVIEW_W - w * s) / 2.0, (preview_h - h * s) / 2.0);
    boxes
        .iter()
        .map(|b| [((ox + (b[0] - x0) * s) / PREVIEW_W) as f32, ((oy + (b[1] - y0) * s) / preview_h) as f32, ((b[2] - b[0]) * s / PREVIEW_W) as f32, ((b[3] - b[1]) * s / preview_h) as f32])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A workspace's boxes fill its preview's height or width, centred, their proportions kept.
    #[test]
    fn boxes_fit_the_preview_whole_and_centred() {
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        // 2,000 × 1,000 units into 900 × 180: the height limits (scale 0.18), 360 px wide, centred.
        let r = fit(&[[0.0, 0.0, 1_000.0, 1_000.0], [1_000.0, 500.0, 2_000.0, 1_000.0]], 180.0);
        assert!(close(r[0], [0.3, 0.0, 0.2, 1.0]), "{:?}", r[0]);
        assert!(close(r[1], [0.5, 0.5, 0.2, 0.5]), "{:?}", r[1]);
        // A wide workspace: the width limits (scale 0.09), 9 px high, centred.
        let r = fit(&[[-5_000.0, 0.0, 5_000.0, 100.0]], 180.0);
        assert!(close(r[0], [0.0, 0.475, 1.0, 0.05]), "{:?}", r[0]);
    }
}
