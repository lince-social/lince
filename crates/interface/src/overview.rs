use lince_stage::host::Host;
use lince_stage::shell::Shell;
use lince_stage::shell::placements::{ContentRef, pl_flags};
use lince_stage::stage::Stage;
use lince_wire::ItemId;

const PREVIEW_W: f64 = 900.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub stage: u8,
    pub boxes: Vec<(ItemId, [f64; 4])>,
    pub content: Option<[f64; 4]>,
}

pub fn held<H: Host>(stage: &Stage<H>, stages: &[u8]) -> Vec<Held> {
    let shell = stage.shell();
    let pl = &shell.placements;
    let mut out: Vec<(u8, Vec<(u32, ItemId, [f64; 4])>)> =
        stages.iter().map(|&s| (s, Vec::new())).collect();
    for row in 0..pl.len() as usize {
        if pl.flags[row] & (pl_flags::HIDDEN | pl_flags::REMOVED | pl_flags::PRESENTATION) != 0 {
            continue;
        }
        let ContentRef::Native(item) = pl.content[row] else {
            continue;
        };
        let Some(slot) = out.iter_mut().find(|(s, _)| *s == pl.workspace[row]) else {
            continue;
        };
        let b = [pl.bx0[row], pl.by0[row], pl.bx1[row], pl.by1[row]];
        if stage.item_pid(item).is_some()
            && b[2] > b[0]
            && b[3] > b[1]
            && b.iter().all(|v| v.is_finite())
        {
            slot.1.push((pl.z_rank[row], item, b));
        }
    }
    out.into_iter()
        .map(|(s, mut v)| {
            v.sort_by_key(|(z, ..)| *z);
            Held {
                stage: s,
                boxes: v.into_iter().map(|(_, item, b)| (item, b)).collect(),
                content: content(shell, s),
            }
        })
        .collect()
}

fn content(shell: &Shell, ws: u8) -> Option<[f64; 4]> {
    let pl = &shell.placements;
    let mut out: Option<[f64; 4]> = None;
    for &r in &shell.workspaces.get(usize::from(ws))?.z_list {
        if pl.flags[r as usize] & (pl_flags::HIDDEN | pl_flags::REMOVED | pl_flags::PRESENTATION)
            != 0
        {
            continue;
        }
        let b = pl.bounds(r);
        out = Some(match out {
            Some(o) => [
                o[0].min(b.x0),
                o[1].min(b.y0),
                o[2].max(b.x1),
                o[3].max(b.y1),
            ],
            None => [b.x0, b.y0, b.x1, b.y1],
        });
    }
    out.filter(|c| c.iter().all(|v| v.is_finite()))
}

pub fn fit(boxes: &[[f64; 4]], preview_h: f64) -> Vec<[f32; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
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
        .map(|b| {
            [
                ((ox + (b[0] - x0) * s) / PREVIEW_W) as f32,
                ((oy + (b[1] - y0) * s) / preview_h) as f32,
                ((b[2] - b[0]) * s / PREVIEW_W) as f32,
                ((b[3] - b[1]) * s / preview_h) as f32,
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_fit_the_preview_whole_and_centred() {
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        let r = fit(
            &[
                [0.0, 0.0, 1_000.0, 1_000.0],
                [1_000.0, 500.0, 2_000.0, 1_000.0],
            ],
            180.0,
        );
        assert!(close(r[0], [0.3, 0.0, 0.2, 1.0]), "{:?}", r[0]);
        assert!(close(r[1], [0.5, 0.5, 0.2, 0.5]), "{:?}", r[1]);
        let r = fit(&[[-5_000.0, 0.0, 5_000.0, 100.0]], 180.0);
        assert!(close(r[0], [0.0, 0.475, 1.0, 0.05]), "{:?}", r[0]);
    }

    #[test]
    fn the_content_covers_every_shown_row_and_the_boxes_the_saved_ones() {
        use lince_content::vocab::Visible;
        use lince_scene::Pid;
        use lince_stage::harness::{NullStageConfig, spawn_null};
        use lince_stage::host::null::NullHost;
        use lince_stage::shell::placements::{Authority, Pose};
        fn row(
            s: &mut Stage<NullHost>,
            ws: u8,
            centre: [f64; 2],
            half: [f32; 2],
            saved: bool,
        ) -> ItemId {
            let item = s
                .add_item(
                    ws,
                    Pose::flat(centre[0], centre[1]),
                    [half[0], half[1], 0.0],
                    0,
                    Authority::Authored,
                )
                .expect("a row");
            if saved {
                s.set_item_pid(item, Pid::generate());
            }
            item
        }
        let (stage_ends, _content, dynamics) = lince_wire::channels().expect("rings");
        std::mem::forget(dynamics);
        let (stage, _grants, (held, a, b, low, high)) =
            spawn_null(NullStageConfig::default(), stage_ends, |s| {
                let (a, b) = (s.add_workspace(), s.add_workspace());
                let low = row(s, a, [0.0, 0.0], [100.0, 50.0], true);
                let high = row(s, a, [300.0, 0.0], [50.0, 50.0], true);
                row(s, a, [-500.0, 200.0], [10.0, 10.0], false);
                let hidden = row(s, a, [5_000.0, 5_000.0], [10.0, 10.0], true);
                s.set_visible(hidden, Visible::Shown(false));
                (held(s, &[a, b]), a, b, low, high)
            })
            .expect("the null host starts");
        stage.stop().expect("a clean stop");
        assert_eq!(
            held,
            [
                Held {
                    stage: a,
                    boxes: vec![
                        (low, [-100.0, -50.0, 100.0, 50.0]),
                        (high, [250.0, -50.0, 350.0, 50.0])
                    ],
                    content: Some([-510.0, -50.0, 350.0, 210.0])
                },
                Held {
                    stage: b,
                    boxes: Vec::new(),
                    content: None
                },
            ]
        );
    }
}
