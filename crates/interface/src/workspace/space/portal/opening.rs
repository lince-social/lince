use super::*;
use lince_content::{
    rows::{NodeIdx, NodeKind},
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
    let [left, top, width, _] = opening.rect;
    let index = opening.index;
    let e = &opening.entry;
    if let Some((_, stage)) = opening.local.filter(|_| !h.flat.get()) {
        w.untrack(|w| w.within(w.rt.root(), |w| crate::spaces::declare_pending(w, stage)));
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

pub(super) fn return_view(w: &mut World, root: NodeIdx, source: Pid, door: Entrance) {
    w.set_layout(root, Layout::column().w(Fill(1.)).h(Fill(1.)).pad(6.));
    w.set_visual(
        root,
        Visual {
            fill: look::SAND_FILL,
            border: 1.,
            border_colour: look::BORDER,
            ..Visual::NONE
        },
    );
    let [lat, lon] = door.site;
    plaque(
        w,
        root,
        Layout::row().w(Fill(1.)).h(Fixed(48.)),
        "Earth",
        "↩  Return to Earth".into(),
        Some([lat, lon, 1.68]),
        "F",
        move |w| {
            if let Some(h) = host(w, source) {
                if h.arrive(w, &door) {
                    crate::workspace::show(w, source);
                } else {
                    w.notices.push("The return point is blocked.".into());
                }
            }
        },
    );
}
