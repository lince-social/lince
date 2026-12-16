//! Drawing an Area with the pointer in edit mode (`01` §3.3; the components' parity AR1–AR12).
//!
//! While a drawing tool is in hand (`Areas::tool`, taken in the edit panel's Areas tab), one
//! element covers the output above the canvas and below the panel: its whole box is a value
//! region, so the Stage follows the drag and reports where the pointer is as fractions of the
//! output (`Begin`, `Move`, `End`). A Square or a Circle is dragged from one corner — both sides
//! as long as the drag's longer one —, a Drawn outline follows the pointer (a sample every 3 px,
//! thinned to 128 points). The shape shows as strokes while it is drawn. On release the Area is
//! asked for like any other ([`Areas::create`]): its centre as an offset from the view's centre,
//! screen px divided by the canvas's zoom, which is where the additions' path puts it; the tool
//! is put down. A drag shorter than 8 px makes nothing. Escape, leaving edit mode or showing
//! another workspace puts the tool down, and what was being drawn goes.
//!
//! The element is declared when a tool is first taken and hidden while there is none: with no
//! tool in hand nothing here runs and the canvas takes every press.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics, ValueHandler, ValueSpec};
use lince_content::style::{Dir, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::{CoverRect, ItemId, Pose, Visible, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, Stroke, World};
use lince_wire::ValuePhase;
use lince_workspace::areas::{self as ui, Areas, NewArea, Outline, Spec, Tool};

/// The element's title.
pub const TITLE: &str = "Area drawing";
/// The line of the shape being drawn: the theme's accent (a reference, resolved by Content).
const LINE: u32 = lince_controls::look::ACCENT;
/// The surface's fill while a tool is in hand: none, as the old interface drew only the shape.
const VEIL: u32 = 0;
/// Between two samples of a drawn outline, in screen px.
const SAMPLE_PX: f32 = 3.0;
/// The element's stacking layer: above the canvas, below the corner controls and the panel.
const LAYER: u8 = layer::CORNER - 1;

/// What is being drawn, in screen px of the element.
#[derive(Default)]
struct Drawing {
    points: Vec<[f32; 2]>,
    active: bool,
}

/// A Square's or a Circle's box from the drag: its top-left corner and its side.
fn regular_box(start: [f32; 2], end: [f32; 2]) -> ([f32; 2], f32) {
    let (centre, side) = ui::regular(start, end);
    ([centre[0] - side * 0.5, centre[1] - side * 0.5], side)
}

/// The strokes of the shape being drawn with `tool`.
fn preview(tool: Tool, points: &[[f32; 2]]) -> Vec<Stroke> {
    let (Some(&start), Some(&end)) = (points.first(), points.last()) else {
        return Vec::new();
    };
    let line: Vec<[f32; 2]> = match tool {
        Tool::Square | Tool::Circle => {
            let (corner, side) = regular_box(start, end);
            let outline = if tool == Tool::Square {
                Outline::Square
            } else {
                Outline::Circle
            };
            outline
                .points([side, side])
                .into_iter()
                .map(|p| [corner[0] + p[0], corner[1] + p[1]])
                .collect()
        }
        Tool::Drawn => points.to_vec(),
    };
    if line.len() < 2 {
        return Vec::new();
    }
    (0..line.len())
        .map(|i| Stroke {
            a: line[i],
            b: line[(i + 1) % line.len()],
            width: 2.0,
            colour: LINE,
        })
        .collect()
}

/// The Area a finished drag asks for: `screen` is the element's size, `zoom` the canvas's.
/// `Err`: why there is none.
pub(crate) fn finished(
    tool: Tool,
    points: &[[f32; 2]],
    screen: [f32; 2],
    zoom: f64,
) -> Result<NewArea, &'static str> {
    const TOO_SMALL: &str = "Nothing drawn: drag further to make an Area.";
    let (Some(&start), Some(&end)) = (points.first(), points.last()) else {
        return Err(TOO_SMALL);
    };
    let (centre, size, outline) = match tool {
        Tool::Square | Tool::Circle => {
            let (centre, side) = ui::regular(start, end);
            if side < ui::MIN_DRAWN_PX {
                return Err(TOO_SMALL);
            }
            (
                centre,
                [side, side],
                if tool == Tool::Square {
                    Outline::Square
                } else {
                    Outline::Circle
                },
            )
        }
        Tool::Drawn => {
            let wide = points.iter().any(|p| {
                (p[0] - start[0]).abs() >= ui::MIN_DRAWN_PX
                    || (p[1] - start[1]).abs() >= ui::MIN_DRAWN_PX
            });
            if !wide {
                return Err(TOO_SMALL);
            }
            ui::drawn(points, ui::MIN_DRAWN_PX)
                .ok_or("Use at least three points. The outline cannot cross or touch itself.")?
        }
    };
    let at = [
        f64::from(centre[0] - screen[0] * 0.5) / zoom,
        f64::from(centre[1] - screen[1] * 0.5) / zoom,
    ];
    let size = [
        (f64::from(size[0]) / zoom) as f32,
        (f64::from(size[1]) / zoom) as f32,
    ];
    if !size.iter().all(|s| s.is_finite() && ui::SIDE.contains(s)) {
        return Err("An Area's sides are 1 to 100000 units: zoom in or out and draw again.");
    }
    Ok(NewArea {
        spec: Spec::new(outline),
        at,
        size,
    })
}

/// The element's builder: a veil over the output that is one value region.
fn surface(areas: Rc<Areas>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        let track = w.node(
            root,
            NodeKind::Box,
            LayoutStyle {
                dir: Dir::Free,
                ..LayoutStyle::default()
            }
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
            Visual {
                fill: VEIL,
                ..Visual::NONE
            },
        );
        w.semantics(
            track,
            Semantics {
                role: Role::Group,
                name: Some("Area drawing surface".into()),
                ..Default::default()
            },
        );
        let start = w.label(
            track,
            LayoutStyle::default(),
            lince_controls::look::text(lince_controls::look::SMALL, LINE),
            "",
        );
        let drawing = Rc::new(RefCell::new(Drawing::default()));
        let (a, d) = (areas.clone(), drawing.clone());
        let on_drag: ValueHandler = Rc::new(move |w: &mut World, n, f: [f32; 2], phase| {
            let Some(tool) = w.peek(a.tool).flatten() else {
                return;
            };
            let screen = w.items.get(&item).map_or([0.0, 0.0], |i| i.size);
            let p = [f[0] * screen[0], f[1] * screen[1]];
            let mut d = d.borrow_mut();
            match phase {
                ValuePhase::Begin => {
                    d.points.clear();
                    d.points.push(p);
                    d.active = true;
                    if tool == Tool::Drawn {
                        show_start(w, start, Some(p));
                    }
                }
                ValuePhase::Move if d.active => match tool {
                    Tool::Drawn => ui::sample(&mut d.points, p, SAMPLE_PX),
                    Tool::Square | Tool::Circle => {
                        d.points.truncate(1);
                        d.points.push(p);
                    }
                },
                ValuePhase::End if d.active => {
                    d.active = false;
                    match tool {
                        Tool::Drawn => ui::sample(&mut d.points, p, 0.01),
                        Tool::Square | Tool::Circle => {
                            d.points.truncate(1);
                            d.points.push(p);
                        }
                    }
                    let asked = finished(tool, &d.points, screen, a.zoom());
                    d.points.clear();
                    drop(d);
                    w.set_strokes(n, Rc::from(Vec::new()));
                    show_start(w, start, None);
                    match asked {
                        Ok(area) => {
                            if a.create(w, area) {
                                w.set(a.tool, None);
                            }
                        }
                        Err(why) => w.set(a.notice, Arc::from(why)),
                    }
                    return;
                }
                _ => return,
            }
            let strokes: Rc<[Stroke]> = preview(tool, &d.points).into();
            w.set_strokes(n, strokes);
        });
        let h = w.rows.handlers.entry(track).or_default();
        h.value = Some((
            ValueSpec {
                axes: [true, true],
                steps: [0, 0],
                thumb: None,
            },
            on_drag,
        ));
        h.focusable = true;
        w.hit_dirty.insert(item);
        let a = areas.clone();
        w.rows.handlers.entry(track).or_default().key =
            Some(Rc::new(move |w: &mut World, _n, ks, _repeat| {
                if ks == keysym::ESCAPE {
                    w.set(a.tool, None);
                    w.set(a.notice, Arc::from(""));
                    return true;
                }
                false
            }));
        let (a, d) = (areas.clone(), drawing);
        w.effect(move |w| {
            if w.get(a.tool).is_none() {
                let mut d = d.borrow_mut();
                d.points.clear();
                d.active = false;
                w.untrack(|w| {
                    w.set_strokes(track, Rc::from(Vec::new()));
                    show_start(w, start, None);
                });
            }
        });
    })
}

/// Shows "Start" at `at` (12 px accent text on the panel background), or hides it.
fn show_start(w: &mut World, start: NodeIdx, at: Option<[f32; 2]>) {
    match at {
        Some(p) => {
            w.set_layout(
                start,
                LayoutStyle {
                    free_pos: p,
                    ..LayoutStyle::default()
                },
            );
            w.set_visual(
                start,
                Visual {
                    fill: lince_controls::look::PANEL,
                    ..Visual::NONE
                },
            );
            w.set_text(start, Arc::from("Start"));
        }
        None => {
            w.set_visual(start, Visual::NONE);
            w.set_text(start, Arc::from(""));
        }
    }
}

/// Follows the tool in hand: with one, the drawing element shows over the workspace the first
/// output shows (declared at the first tool, placed anew when the workspace is another); with
/// none it is hidden. Lives in the Areas' scope: called once, from [`crate::areas::install`].
pub fn install(w: &mut World, areas: Rc<Areas>) {
    let made: std::cell::Cell<Option<(ItemId, u8)>> = std::cell::Cell::new(None);
    let a = areas.clone();
    w.effect(move |w| {
        let tool = w.get(a.tool);
        let a = a.clone();
        let made = &made;
        w.untrack(move |w| match (tool, made.get()) {
            (Some(_), now) => {
                let ws = a.shown();
                let item =
                    now.map_or_else(|| w.alloc_item().unwrap_or_else(ui::spare_item), |(i, _)| i);
                if now.is_none_or(|(_, at)| at != ws) {
                    w.declare(
                        item,
                        TITLE,
                        surface(a.clone()),
                        DeclareAt {
                            workspace: ws,
                            pose: Pose::flat(0.0, 0.0),
                            size: [1280.0, 720.0],
                            layer: LAYER,
                        },
                    );
                    w.fill(item, Some(CoverRect::Output));
                    made.set(Some((item, ws)));
                }
                w.set_visible(item, Visible::Shown(true));
            }
            (None, Some((item, _))) => w.set_visible(item, Visible::Shown(false)),
            (None, None) => {}
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Square dragged on a canvas zoomed to 2: its side and its offset from the view's centre
    /// are the screen's halved; a slip of the hand makes nothing.
    #[test]
    fn a_dragged_square_is_asked_for_in_units_from_the_views_centre() {
        let screen = [1000.0, 600.0];
        let area = finished(Tool::Square, &[[500.0, 300.0], [700.0, 400.0]], screen, 2.0)
            .expect("an Area");
        assert_eq!(area.spec.outline, Outline::Square);
        assert_eq!(area.size, [100.0, 100.0]);
        assert_eq!(
            area.at,
            [50.0, 50.0],
            "the square's centre is 100 px right and down of the output's"
        );
        assert!(finished(Tool::Circle, &[[500.0, 300.0], [503.0, 302.0]], screen, 1.0).is_err());
        assert!(finished(Tool::Square, &[], screen, 1.0).is_err());
    }

    /// A drawn outline becomes its bounding box and the outline inside it; one that crosses
    /// itself is refused with the reason.
    #[test]
    fn a_drawn_outline_is_asked_for_as_its_box() {
        let screen = [1000.0, 600.0];
        let area = finished(
            Tool::Drawn,
            &[
                [400.0, 200.0],
                [600.0, 200.0],
                [600.0, 400.0],
                [400.0, 400.0],
            ],
            screen,
            1.0,
        )
        .expect("an Area");
        assert_eq!((area.at, area.size), ([0.0, 0.0], [200.0, 200.0]));
        assert!(matches!(area.spec.outline, Outline::Drawn(ref p) if p.len() == 4));
        let bow = finished(
            Tool::Drawn,
            &[
                [400.0, 200.0],
                [600.0, 400.0],
                [600.0, 200.0],
                [400.0, 400.0],
            ],
            screen,
            1.0,
        );
        assert_eq!(
            bow.err(),
            Some("Use at least three points. The outline cannot cross or touch itself.")
        );
    }

    /// While it is drawn, a Circle shows as its 64 sides inside the square the drag spans, and
    /// a drawn outline as its line closed back to its start.
    #[test]
    fn the_shape_shows_while_it_is_drawn() {
        let circle = preview(Tool::Circle, &[[100.0, 100.0], [200.0, 150.0]]);
        assert_eq!(circle.len(), 64);
        assert!(
            circle
                .iter()
                .all(|s| (99.9..=200.1).contains(&s.a[0]) && (99.9..=200.1).contains(&s.a[1]))
        );
        assert_eq!(
            preview(Tool::Drawn, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]).len(),
            3
        );
        assert!(preview(Tool::Drawn, &[[0.0, 0.0]]).is_empty());
    }
}
