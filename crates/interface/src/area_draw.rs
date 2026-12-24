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

pub const TITLE: &str = "Area drawing";
const LINE: u32 = lince_controls::look::ACCENT;
const VEIL: u32 = 0;
const SAMPLE_PX: f32 = 3.0;
const LAYER: u8 = layer::CORNER - 1;

#[derive(Default)]
struct Drawing {
    points: Vec<[f32; 2]>,
    active: bool,
}

fn regular_box(start: [f32; 2], end: [f32; 2]) -> ([f32; 2], f32) {
    let (centre, side) = ui::regular(start, end);
    ([centre[0] - side * 0.5, centre[1] - side * 0.5], side)
}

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
