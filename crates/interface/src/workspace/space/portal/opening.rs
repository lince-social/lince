use super::*;
use lince_content::{
    rows::{NodeIdx, NodeKind, Role, Semantics},
    style::{
        Align, Dir, LayoutStyle as Layout,
        Sizing::{Fill, Fit, Fixed},
        Visual,
    },
};
use lince_controls::{
    icon::{Icon, glyph},
    look,
};

pub(super) const RETURN_SIZE: [f32; 2] = [364., 464.];

fn plaque(
    w: &mut World,
    parent: NodeIdx,
    layout: Layout,
    title: &str,
    name: String,
    coords: Option<[f64; 3]>,
    key: &str,
    on_enter: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let row = w.node(
        parent,
        NodeKind::Box,
        Layout {
            dir: Dir::Row,
            ..layout
        }
        .align(Align::Centre, Align::Centre)
        .pad_xy(10., 6.)
        .gap(9.),
        Visual {
            fill: look::SAND_FILL,
            border_colour: look::BORDER,
            border: 1.,
            radius: 6.,
            ..Visual::NONE
        },
    );
    look::make_button(w, row, Some(name.into()), on_enter);
    glyph(w, row, Icon::Forward, 16., look::INK);
    let info = w.node(
        row,
        NodeKind::Box,
        Layout::column().w(Fill(1.)).gap(2.),
        Visual::NONE,
    );
    let label = title.chars().take(20).collect::<String>();
    look::label(w, info, 14., look::INK, &label);
    if let Some(xyz) = coords {
        let line = look::row(w, info, 9.);
        for (axis, value) in ["X", "Y", "Z"].into_iter().zip(xyz) {
            let number = if value.fract().abs() < 1e-6 {
                format!("{value:.0}")
            } else {
                format!("{value:.4}")
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_owned()
            };
            look::label(w, line, 11., look::MUTED, &format!("{axis} {number}"));
        }
    }
    let cap = w.node(
        row,
        NodeKind::Box,
        Layout::row()
            .pad_xy(6., 2.)
            .align(Align::Centre, Align::Centre),
        Visual {
            fill: look::CONTROL_FILL,
            border: 1.,
            border_colour: look::BORDER,
            radius: 4.,
            ..Visual::NONE
        },
    );
    look::label(w, cap, 12., look::INK, key);
    row
}

fn aperture(f: &Frame, e: &Entrance, v: &View, [width, height]: [f32; 2]) -> Option<[f32; 4]> {
    let focal = height as f64 * 0.5 / (v.fov.to_radians() * 0.5).tan();
    let project = |x, y| {
        let p = f.site.apply(V::new(x, y, 0.));
        (p.z < -0.04).then(|| {
            [
                width * 0.5 - (p.x * focal / p.z) as f32,
                height * 0.5 + (p.y * focal / p.z) as f32,
            ]
        })
    };
    let half = e.width * 0.5;
    let mut left = f32::NEG_INFINITY;
    let mut right = f32::INFINITY;
    let mut top = f32::NEG_INFINITY;
    let mut bottom = f32::INFINITY;
    for y in [0., e.height] {
        let a = project(-half, y)?[0];
        let b = project(half, y)?[0];
        left = left.max(a.min(b));
        right = right.min(a.max(b));
    }
    for x in [-half, half] {
        let a = project(x, 0.)?[1];
        let b = project(x, e.height)?[1];
        top = top.max(a.min(b));
        bottom = bottom.min(a.max(b));
    }
    (right > 0.
        && left < width
        && bottom > 0.
        && top < height
        && right - left > 18.
        && bottom - top > 22.)
        .then_some([left + 3., top + 3., right - left - 6., bottom - top - 6.])
}

pub(in crate::workspace::space) fn single_door(h: &Surface, screen: [f32; 2]) -> Option<usize> {
    let s = h.data.borrow();
    let view = h.camera.borrow();
    let frames = h.doors.frames.borrow();
    let mut matches = frames.iter().filter_map(|f| {
        let e = s.globe.entrances.get(f.index)?;
        let centre = f.site.apply(V::Y * (0.5 * e.height));
        if centre.length() > e.reveal.max(12.) {
            return None;
        }
        aperture(f, e, &view, screen).map(|_| f.index)
    });
    let only = matches.next()?;
    matches.next().is_none().then_some(only)
}

fn free(x: f32, y: f32) -> Layout {
    Layout {
        free_pos: [x, y],
        ..Layout::column()
    }
}

fn image_size([width, height]: [f32; 2]) -> [u32; 2] {
    let factor = (680. / width.max(height)).min(1.4);
    [width, height].map(|a| (factor * a).round().clamp(16., 680.) as u32)
}

fn local_lens(h: &Surface, e: &Entrance, index: usize) -> f64 {
    let scale = h.doors.lenses.borrow().get(&index).copied().unwrap_or(1.);
    (scale * e.arrival[2]).clamp(1.68, e.radius.max(1.68))
}

fn viewpoint(
    h: &Surface,
    at: [f64; 2],
    height: f64,
    size: [u32; 2],
    radius: f64,
) -> Option<(View, Option<earth::Plan>)> {
    let mut view = h.destination(
        at[0],
        at[1],
        height,
        if height >= 100. {
            Travel::Orbit
        } else if height > 1.68 {
            Travel::Fly
        } else {
            Travel::Walk
        },
    )?;
    view.fov = 52.;
    let mut plan = earth::Plan::above(
        &h.data.borrow(),
        &view,
        size[0] as f64 / size[1] as f64,
        h.height(at[0], at[1]),
        size[1] as f64,
    );
    if let Some(plan) = &mut plan {
        plan.range = plan.range.min(radius.hypot(plan.clearance));
    }
    Some((view, plan))
}

pub(in crate::workspace::space) fn views(h: &Surface) -> Vec<earth::Plan> {
    let data = h.data.borrow();
    h.doors
        .frames
        .borrow()
        .iter()
        .filter(|f| f.local.is_some_and(|(pid, _)| pid == h.pid))
        .filter_map(|f| {
            let e = data.globe.entrances.get(f.index)?;
            viewpoint(
                h,
                [e.arrival[0], e.arrival[1]],
                local_lens(h, e, f.index),
                [380, 516],
                e.radius,
            )?
            .1
        })
        .take(2)
        .collect()
}

fn paint(
    w: &mut World,
    node: NodeIdx,
    h: &Rc<Surface>,
    at: [f64; 2],
    height: f64,
    size: [u32; 2],
    radius: f64,
    background: bool,
) -> bool {
    let Some((view, plan)) = viewpoint(h, at, height, size, radius) else {
        return false;
    };
    let (mix, range) = {
        let m = h.earth.borrow();
        (m.city_mix, m.range)
    };
    if background && w.item_demand(h.item).0 == lince_wire::Lod::Hidden {
        h.stream(w, plan.as_ref());
    }
    h.earth
        .borrow_mut()
        .set_mix(&h.data.borrow().globe, plan.as_ref());
    let layer = render::scene_pass(h, &view, size, false, plan.as_ref(), false);
    let detailed = {
        let mut m = h.earth.borrow_mut();
        let globe = m.style_for(&h.data.borrow().globe);
        let detailed = plan.as_ref().is_none_or(|p| {
            p.patches.iter().take(4).all(|&patch| {
                let city = earth::painted(&globe, patch.at(0.5, 0.5));
                let level = patch.z.min(if city { 14 } else { 12 });
                m.image(patch, city)
                    .is_some_and(|(tile, _)| tile.z >= level)
            })
        });
        m.city_mix = mix;
        m.range = range;
        detailed
    };
    w.update_scale_view(node, layer);
    detailed
}

#[derive(Clone, PartialEq)]
pub(in crate::workspace::space) struct Opening {
    index: usize,
    entry: Entrance,
    rect: [f32; 4],
    local: Option<(Pid, u8)>,
    coordinates: bool,
}

pub(in crate::workspace::space) fn visible(h: &Surface, screen: [f32; 2]) -> Vec<Opening> {
    let data = h.data.borrow();
    let view = h.camera.borrow();
    h.doors
        .frames
        .borrow()
        .iter()
        .filter_map(|f| {
            let e = data.globe.entrances.get(f.index)?;
            let dist = f.site.apply(V::Y * (e.height * 0.5)).length();
            if dist > e.reveal.max(12.) {
                return None;
            }
            Some(Opening {
                index: f.index,
                entry: e.clone(),
                rect: aperture(f, e, &view, screen)?.map(f32::round),
                local: f.local.filter(|_| !h.editing.get()),
                coordinates: e.organ.is_empty() || f.shapes.is_some(),
            })
        })
        .collect()
}

pub(in crate::workspace::space) fn mounted(
    w: &mut World,
    parent: NodeIdx,
    h: &Rc<Surface>,
    opening: &Opening,
    screen: [f32; 2],
) {
    let [left, top, width, height] = opening.rect;
    let index = opening.index;
    let e = &opening.entry;
    if let Some((pid, stage)) = opening.local
        && width >= 50.
        && height >= 60.
    {
        let inset = w.node(
            parent,
            NodeKind::Box,
            free(left, top).fixed(width, height).clip(),
            Visual {
                fill: look::SAND_FILL,
                ..Visual::NONE
            },
        );
        if let Some(child) = host(w, pid) {
            let size = image_size([width, height]);
            let node = w.scale_layer(inset, size);
            w.set_layout(node, Layout::default().w(Fill(1.)).h(Fill(1.)));
            let [a, b, _] = e.arrival;
            let range = e.radius;
            let other = pid != h.pid;
            let owner = h.clone();
            look::make_button(
                w,
                node,
                Some(format!("Focus {}", e.name).into()),
                move |w| owner.enter(w, index),
            );
            let owner = h.clone();
            let entry = e.clone();
            let readiness = Cell::new(None);
            w.effect(move |w| {
                w.get(owner.generation);
                if other {
                    w.get(child.generation);
                }
                let distance = local_lens(&owner, &entry, index);
                let ready = paint(w, node, &child, [a, b], distance, size, range, other);
                if readiness.replace(Some(ready)) != Some(ready) {
                    let name = if ready {
                        format!("Focus {}", entry.name)
                    } else {
                        format!("Open {} · limited detail", entry.name)
                    };
                    w.semantics(
                        node,
                        Semantics {
                            role: Role::Button,
                            name: Some(name.into()),
                            ..Default::default()
                        },
                    );
                }
            });
            let owner = h.clone();
            w.rows.handlers.entry(node).or_default().wheel = Some(Rc::new(move |w, _, [_, dy]| {
                let mut lenses = owner.doors.lenses.borrow_mut();
                let lens = lenses.entry(index).or_insert(1.);
                *lens = (*lens * 2_f64.powf(f64::from(dy) * 0.22)).clamp(0.08, 12.);
                drop(lenses);
                owner.refresh(w);
            }));
        } else {
            let aspect = width / height;
            let span = (e.radius as f32 * 2.).min(820.);
            let dy = span / (1. + aspect * aspect).sqrt();
            let dx = dy * aspect;
            w.untrack(|w| {
                w.within(w.rt.root(), |w| crate::spaces::declare_pending(w, stage));
            });
            w.portal_part(
                inset,
                index as u32,
                stage,
                [
                    e.arrival[0] as f32 - dx * 0.5,
                    e.arrival[1] as f32 - dy * 0.5,
                    dx,
                    dy,
                ],
            );
        }
    }
    let coords = opening.coordinates.then_some(e.arrival);
    let span = if e.arrival.iter().any(|a| a.fract().abs() > 0.00001) {
        276.
    } else {
        205.
    };
    let x = (left + (width - span) * 0.5).clamp(4., (screen[0] - span - 4.).max(4.));
    let y = (top - 60.).clamp(6., (screen[1] - 58.).max(6.));
    let owner = h.clone();
    plaque(
        w,
        parent,
        free(x, y).w(Fixed(span)).h(Fit),
        &e.name,
        format!("Enter {}  ·  F", e.name),
        coords,
        "F",
        move |w| owner.enter(w, index),
    );
}

pub(super) fn return_view(
    w: &mut World,
    root: NodeIdx,
    item: ItemId,
    source: Pid,
    stage: u8,
    door: Entrance,
    workspaces: Signal<Vec<lince_workspace::model::WorkspaceRow>>,
) {
    w.set_layout(
        root,
        Layout::column().w(Fill(1.)).h(Fill(1.)).pad(9.).gap(8.),
    );
    w.set_visual(
        root,
        Visual {
            fill: look::SAND_FILL,
            border: 1.,
            border_colour: look::BORDER,
            radius: 9.,
            ..Visual::NONE
        },
    );
    let [lat, lon] = door.site;
    let (depth, reveal, radius) = (door.depth, door.reveal, door.radius);
    let go = move |w: &mut World| {
        if let Some(h) = host(w, source) {
            if h.arrive(w, &door) {
                crate::workspace::show(w, source);
            } else {
                w.notices.push("The return point is blocked.".into());
            }
        }
    };
    let enter = go.clone();
    plaque(
        w,
        root,
        Layout::row().w(Fill(1.)).h(Fit),
        "Earth",
        "↩  Return to Earth".into(),
        Some([lat, lon, 1.68]),
        "↵",
        enter,
    );
    let slot = w.node(
        root,
        NodeKind::Box,
        Layout::column().w(Fill(1.)).h(Fill(1.)).clip(),
        Visual {
            fill: look::PANEL,
            ..Visual::NONE
        },
    );
    let zoom = w.signal(14_000_000_f64);
    w.effect(move |w| {
        let (level, scale) = w.item_demand(item);
        let active = w.with(workspaces, |rows| {
            rows.iter().any(|r| r.active && r.stage == Some(stage))
        });
        if !active
            || level == lince_wire::Lod::Hidden
            || depth == 0
            || reveal * f64::from(scale) < 3.
        {
            return;
        }
        let Some(h) = host(w, source) else {
            return;
        };
        w.get(h.generation);
        if !h.previews.get() {
            return;
        }
        let size = [432, 480];
        let node = w.scale_layer(slot, size);
        w.set_layout(node, Layout::default().w(Fill(1.)).h(Fill(1.)));
        let height = w.get(zoom);
        paint(w, node, &h, [lat, lon], height, size, radius, true);
        let go = go.clone();
        look::make_button(w, node, Some("Enter Earth".into()), go);
        w.rows.handlers.entry(node).or_default().wheel = Some(Rc::new(move |w, _, [_, dy]| {
            let scale = w.get(zoom);
            w.set(
                zoom,
                (scale * 2_f64.powf(f64::from(dy) * 0.45)).clamp(120., 24_000_000.),
            );
        }));
    });
}
