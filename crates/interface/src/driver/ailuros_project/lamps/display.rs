//! The room's light outputs are views of existing placements. Rendering and
//! following an output never start, wake or replace its electrical group.
use super::super::{
    Castle,
    library::draw::{Canvas, blank_png},
};
use super::{Lens, Shared, selected_copy};
use lince_content::{
    image::ImageFit,
    reactive::RtExt,
    rows::NodeIdx,
    style::{LayoutStyle, Visual},
    world::World,
};
use lince_controls::look;
use std::rc::Rc;
use std::sync::Arc;

const SIZE: [u32; 2] = [88, 82];
const PAGE: usize = 8;
const OUTLINE: [u8; 4] = [128, 152, 173, 255];

fn draw(shape: &Lens, on: bool, selected: bool) -> Arc<[u8]> {
    let mut c = Canvas::new(SIZE);
    let flat = matches!(shape, Lens::Disc | Lens::Part{..});
    for y in 0..82 {
        for x in 0..88 {
            let u = (x - 44) as f64;
            let v = (y - 40) as f64;
            let r = match shape {
                Lens::Bar => (u.abs() - 20.).max(0.).hypot(v) / 10.,
                Lens::Dome => u.hypot(v.min(0.)) / 23.0 + v.max(0.) / 10.,
                Lens::Sphere | Lens::Disc => u.hypot(v) / 22.,
                Lens::Part{..} if shape.contains(x, y) => 0.7,
                Lens::Part{..} if [(1,0),(-1,0),(0,1),(0,-1)].into_iter()
                    .any(|(i,j)| shape.contains(x+i,y+j)) => 1.04,
                Lens::Part{..} => continue,
            };
            let colour = if r <= 1. {
                let z = (1. - r * r).sqrt();
                let light = if flat {
                    0.72
                } else {
                    (0.15 + z * 0.7 - (u + v) * 0.008).clamp(0., 1.)
                };
                if on {
                    [
                        255,
                        (136. + 108. * light) as u8,
                        (25. + 156. * light) as u8,
                        255,
                    ]
                } else {
                    [
                        (30. + 32. * light) as u8,
                        (35. + 39. * light) as u8,
                        (42. + 49. * light) as u8,
                        255,
                    ]
                }
            } else if r <= 1.06 {
                OUTLINE
            } else if on {
                let halo = (-3.6 * (r - 1.)).exp();
                [
                    (24. + 122. * halo) as u8,
                    (27. + 69. * halo) as u8,
                    (31. + 11. * halo) as u8,
                    255,
                ]
            } else {
                continue;
            };
            c.plot(x, y, colour);
        }
    }
    if on {
        for i in 0..8 {
            let a = i as f64 * std::f64::consts::FRAC_PI_4;
            let point = |r: f64| {
                [
                    44 + (r * a.cos()).round() as i64,
                    40 + (r * a.sin()).round() as i64,
                ]
            };
            c.line(point(33.), point(37.), [255, 210, 109, 255]);
        }
    } else {
        c.line([39, 40], [49, 40], OUTLINE);
    }
    if selected {
        c.rect([0, 0], [87, 81], [117, 217, 238, 255], false)
    }
    c.done()
}

pub(crate) fn follow(shared: &Shared, index: usize, w: &mut World) -> Result<String, String> {
    select_pin(shared, index, w, false)
}

pub(super) fn select_pin(shared: &Shared, index: usize, w: &mut World, timing: bool) -> Result<String, String> {
    let copy = shared
        .work
        .room
        .borrow()
        .placements
        .get(index)
        .cloned()
        .ok_or("This light has left the room")?;
    let source = shared.work.lamps.borrow().source.clone();
    if shared.work.detail.entered().is_some_and(|i| i != index) {
        return Err("Return from the inspected light before following another one".into());
    }
    let Some(source) = source else {
        shared.select(w, Some(copy));
        return Ok(format!("Selected example light {}", index + 1));
    };
    let terminal = source.terminal(&shared.session.borrow(), &copy, timing)?;
    shared.work.detail.inspect(index);
    shared.select(w, Some(terminal));
    let [battery, r, c, series, led, driver] = &source.components;
    if timing {
        return Ok(format!("Light {} · {r} selected at the timing input of {driver} · {c} stores the charge", index+1));
    }
    Ok(format!(
        "Light {} · {led} selected · {driver} and {r}, {c} set the period · {series} limits current · supplied by {battery}",
        index + 1
    ))
}

pub(crate) fn controls(w: &mut World, parent: NodeIdx, v: &Rc<Castle>) {
    let row = look::wrap_row(w, parent);
    let (keys, items) = (v.clone(), v.clone());
    look::keyed(
        w,
        row,
        move |w| {
            let Some(s) = keys.shared(w) else {
                return vec![];
            };
            let _ = w.get(s.turn);
            let count = s
                .work
                .lamps
                .borrow()
                .len()
                .min(s.work.room.borrow().placements.len());
            let first = selected_copy(&s)
                .or(s.work.detail.entered())
                .filter(|i| *i < count)
                .unwrap_or(0)
                / PAGE
                * PAGE;
            (first..count.min(first + PAGE)).collect()
        },
        move |w, row, &index| {
            let parent = look::column(w, row, 2.);
            let image = w.image_from_bytes(Arc::<[u8]>::from(blank_png(SIZE)));
            let n = w.image(
                parent,
                LayoutStyle::default().fixed(SIZE[0] as f32, SIZE[1] as f32),
                Visual::NONE,
                image,
                ImageFit::Fill,
            );
            let label = format!("Light output {}", index + 1);
            let view = items.clone();
            look::make_button(w, n, Some(Arc::from(label.as_str())), move |w| {
                let Some(shared) = view.shared(w) else { return };
                let message = follow(&shared, index, w).unwrap_or_else(|e| e);
                view.say(w, message)
            });
            look::tip(w, n, "Follow this light to its timing circuit", false);
            let view = items.clone();
            let last = std::cell::RefCell::new(None);
            w.effect(move |w| {
                let Some(shared) = view.shared(w) else { return };
                let _ = w.get(shared.turn);
                let _ = w.get(shared.work.view_edges);
                let selected = super::acted_on(&shared) == Some(index);
                let lamps = shared.work.lamps.borrow();
                let lens = lamps.lens_of(Some(index));
                let lit = lamps.shown(index).unwrap_or(false);
                if !last.borrow().as_ref().is_some_and(|(previous, on, chosen)| {
                    previous == lens && *on == lit && *chosen == selected
                }) {
                    w.set_image_pixels(image, SIZE, draw(lens, lit, selected));
                    last.replace(Some((lens.clone(), lit, selected)));
                }
            });
            let view = items.clone();
            look::status(w, parent, &format!("Light {}", index + 1), move |w| {
                let Some(s) = view.shared(w) else {
                    return Arc::from("No room");
                };
                let _ = w.get(s.turn);
                let _ = w.get(s.work.view_edges);
                let lamps = s.work.lamps.borrow();
                let state = if lamps.shown(index) == Some(true) {
                    "on"
                } else {
                    "off"
                };
                let held = if lamps.frozen(index) == Some(true) {
                    " · held"
                } else {
                    ""
                };
                Arc::from(format!("{} · {state}{held} · {}", index + 1, lamps.lens_of(Some(index)).name()))
            });
            parent
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_indicator_has_a_distinct_off_and_selection_state() {
        let mut images = std::collections::BTreeSet::new();
        for shape in [Lens::Dome, Lens::Sphere, Lens::Disc, Lens::Bar] {
            for on in [true, false] {
                for selected in [true, false] {
                    let pixels = draw(&shape, on, selected);
                    assert_eq!(pixels.len(), 88 * 82 * 4);
                    assert!(images.insert(pixels));
                }
            }
        }
    }
}
