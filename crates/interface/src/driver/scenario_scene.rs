//! The Laboratory's "Show in scene" (Workspace stage 105a, SCV.T01 and SCV.T02): fixture B56's
//! scenario, a shed planned on the plot, drawn beside the accepted scene
//! (`crate::operations::scene`).
//!
//! "Show in scene", beside the delay preview, makes the accepted scene on a new store in a
//! temporary folder and the scenario over it. "Scenario time", a slider, and "Earlier" and
//! "Later" move through the scenario's delivery dates: the lines are the occurrences at that
//! date, each with its style (ghost, moved, removed or accepted). "As visitor" shows what a
//! principal without the scenario's grant sees; "As planner" goes back. "Keep Shed foundation"
//! publishes that part's edit alone as one proposal with one receipt; "Discard the rest" drops
//! the scenario and compares the accepted revision before and after.

use super::spatial_sample::{Scene, cube};
use crate::operations::scene::{Shown, Style};
use lince_wire::scale::ScaleView;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_controls::slider::{self, SliderDef};

use crate::operations::scene::{KEPT_PART, PLANNER, ScenarioScene, TITLE, VISITOR};

/// The button beside the delay preview.
pub const SHOW: &str = "Show in scene";
/// The slider through the scenario's dates.
pub const TIME: &str = "Scenario time";
/// The last position of the slider: B56 delivers on three dates.
const LAST: f64 = 3.0;

/// How the panel shows a status line and the lines under it.
pub type Show = Rc<dyn Fn(&mut World, &str, Vec<String>)>;

/// The scenario on show, and who is looking.
struct Session {
    scene: ScenarioScene,
    picture: Signal<Option<Arc<ScaleView>>>,
    principal: &'static str,
    /// The temporary folder of the store; removed after the store is closed.
    _dir: tempfile::TempDir,
}

fn open(picture: Signal<Option<Arc<ScaleView>>>) -> Result<Session, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let scene = ScenarioScene::plan(&dir.path().join("b56"))?;
    Ok(Session {
        picture,
        scene,
        principal: PLANNER,
        _dir: dir,
    })
}

fn position(v: f64) -> usize {
    v.round().clamp(0.0, LAST) as usize
}

/// Shows the scene at `at`, with `said` as the status line when given.
fn refresh(
    w: &mut World,
    session: &Rc<RefCell<Option<Session>>>,
    at: usize,
    show: &Show,
    said: Option<String>,
) {
    let shown = match session.borrow().as_ref() {
        None => return,
        Some(s) => {
            let rows = s.scene.view(s.principal, at);
            w.set(s.picture, rows.as_deref().ok().map(render));
            rows.and_then(|_| s.scene.lines(s.principal, at))
        }
    };
    match shown {
        Ok((status, lines)) => show(w, &said.unwrap_or(status), lines),
        Err(why) => show(w, &format!("{SHOW}: {why}"), Vec::new()),
    }
}

/// "Show in scene" in `row`; the slider and the other controls in rows of their own in `frame`.
pub(super) fn controls(w: &mut World, row: NodeIdx, frame: NodeIdx, show: Show) {
    let session: Rc<RefCell<Option<Session>>> = Rc::new(RefCell::new(None));
    let time: Signal<f64> = w.signal(0.0);
    let picture = w.signal(None::<Arc<ScaleView>>);
    look::keyed(
        w,
        frame,
        move |w| w.get(picture).map(|_| ()).into_iter().collect(),
        move |w, parent, _| {
            let layer = w.scale_layer(parent, SIZE);
            w.effect(move |w| {
                if let Some(scene) = w.get(picture) {
                    w.update_scale_view(layer, scene)
                }
            });
            layer
        },
    );

    let (s, sh) = (session.clone(), show.clone());
    look::button(w, row, SHOW, move |w| match open(picture) {
        Ok(new) => {
            *s.borrow_mut() = Some(new);
            w.set(time, 0.0);
            let said = format!(
                "{SHOW}: {TITLE} planned in a scenario, 5 parts on 3 delivery dates; drag {TIME}"
            );
            refresh(w, &s, 0, &sh, Some(said));
        }
        Err(why) => {
            *s.borrow_mut() = None;
            w.set(picture, None);
            sh(w, &format!("{SHOW}: {why}"), Vec::new())
        }
    });

    let line = look::row(w, frame, 6.0);
    for (name, step) in [("Earlier", -1.0), ("Later", 1.0)] {
        look::button(w, line, name, move |w| {
            let v = w.peek(time).unwrap_or(0.0);
            w.set(time, (v + step).clamp(0.0, LAST));
        });
    }
    for (name, principal) in [("As visitor", VISITOR), ("As planner", PLANNER)] {
        let (s, sh) = (session.clone(), show.clone());
        look::button(w, line, name, move |w| {
            if let Some(open) = s.borrow_mut().as_mut() {
                open.principal = principal;
            }
            let at = position(w.peek(time).unwrap_or(0.0));
            refresh(w, &s, at, &sh, None);
        });
    }
    let (s, sh) = (session.clone(), show.clone());
    look::button(w, line, &format!("Keep {KEPT_PART}"), move |w| {
        let kept = match s.borrow_mut().as_mut() {
            None => return,
            Some(open) if open.principal == PLANNER => open.scene.keep(KEPT_PART),
            Some(_) => return,
        };
        let said = kept.unwrap_or_else(|why| format!("Keep: {why}"));
        let at = position(w.peek(time).unwrap_or(0.0));
        refresh(w, &s, at, &sh, Some(said));
    });
    let (s, sh) = (session.clone(), show.clone());
    look::button(w, line, "Discard the rest", move |w| {
        let said = match s.borrow_mut().as_mut() {
            None => return,
            Some(open) if open.principal == PLANNER => open.scene.discard(),
            Some(_) => return,
        };
        let at = position(w.peek(time).unwrap_or(0.0));
        refresh(w, &s, at, &sh, Some(said));
    });

    let _ = slider::slider(w, frame, TIME, SliderDef::new(0.0, LAST, 1.0, 0, ""), time);
    w.effect(move |w| {
        let v = w.get(time);
        w.untrack(|w| refresh(w, &session, position(v), &show, None));
    });
}

const SIZE: [u32; 2] = [640, 360];

/// B56 positions use Y for height. Only the authorized rows supply geometry.
fn render(rows: &[Shown]) -> Arc<ScaleView> {
    let mut scene = Scene::default();
    for row in rows {
        let [x, z, y] = row.at;
        let (size, lift, base) = match row.name.as_str() {
            "Plot" => ([15., 12., 0.2], -0.28, 0xff668861),
            "Old fence" => ([0.15, 3.2, 1.25], 0.625, 0xff659eae),
            "Water tank" => ([1.55, 1.55, 1.8], 0.9, 0xffefb560),
            "Shed foundation" => ([4.5, 3.55, 0.3], 0., 0xffb6afa3),
            "Shed floor" => ([4.2, 3.1, 0.24], 0., 0xff7299b6),
            "Shed wall north" | "Shed wall south" => ([4.2, 0.16, 2.76], 0.12, 0xffbbcccd),
            "Shed roof" => ([4.55, 3.65, 0.26], 0., 0xff878fae),
            _ => continue,
        };
        let tint = match row.style {
            Style::Ghost => 0x80f5d075,
            Style::Removed => 0xff5659cc,
            Style::Moved => 0xff56c8fe,
            Style::Accepted => base,
        };
        let centre = if row.name == "Plot" {
            [x + 1., y + 2., z + lift]
        } else {
            [x, y, z + lift]
        };
        scene.add(cube(), centre, size, tint);
        if let Some([u, h, v]) = row.from {
            scene.add(cube(), [u, v, h + lift], size, base);
            scene.line([u, v, h + lift], [x, y, z + lift], 0.105, tint);
        }
        if row.style == Style::Removed {
            for dx in [-0.62, 0.62] {
                scene.line(
                    [x - dx, y, z + 1.36],
                    [x + dx, y, z + 2.6],
                    0.14,
                    0xff4545ff,
                );
            }
        }
    }
    scene.view(SIZE, [8., 17., 11.], [1., 2., 0.6], 0.76)
}
