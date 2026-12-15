//! Copies of the prepared native timeline share the original geometry.
//! Keep depth and transform x and y in camera space into nonoverlapping tiles.
use super::*;
use std::{cell::Cell, rc::Rc};

fn tile(view: &Arc<ScaleView>, copies: usize) -> Arc<ScaleView> {
    if copies == 1 { return view.clone(); }
    let cols = if copies == 10 { 4 } else { 10 };
    let rows = copies.div_ceil(cols);
    let projection = view.projection;
    let axis = |i: usize| Vec3::new(projection[0][i], projection[1][i], projection[2][i]);
    let (right, down, forward) = (axis(0), axis(1), axis(3));
    let right = right / right.dot(right);
    let down = down / down.dot(down);
    let eye = Vec3::from_array(view.off);
    let mut instances = Vec::with_capacity(view.instances.len() * copies);
    for n in 0..copies {
        let tx = (2 * (n % cols) + 1) as f32 / cols as f32 - 1.;
        let ty = (2 * (n / cols) + 1) as f32 / rows as f32 - 1.;
        let offset = right * tx + down * ty;
        for i in view.instances.iter() {
            let mut draw = i.clone();
            draw.index = instances.len() as u32;
            draw.cell = view.cell;
            for c in 0..4 {
                let translation = c == 3;
                let mut p = Vec3::from_array(std::array::from_fn(|k| {
                    i.model[k*4+c] + if translation {
                        (i.cell[k] - view.cell[k]) as f32 * 64. - view.off[k]
                    } else { 0. }
                }));
                let z = p.dot(forward);
                p = (p - forward * z) * (1. / cols as f32) + (forward + offset) * z;
                if translation { p = p + eye; }
                for (k, v) in [p.x,p.y,p.z].into_iter().enumerate() {
                    draw.model[k*4+c] = v;
                }
            }
            instances.push(draw);
        }
    }
    Arc::new(ScaleView { instances: instances.into(), ..(**view).clone() })
}

pub(super) fn expand(mut scene: Timeline) -> Timeline {
    if std::env::var("LINCE_GEIST_DISPLAY").as_deref() != Ok("motion") { return scene; }
    let copies = match std::env::var("GEIST_COPIES").as_deref() {
        Ok("10") => 10,
        Ok("100") => 100,
        _ => 1,
    };
    let passive = std::env::var("GEIST_SIDE").as_deref() == Ok("passive");
    for frame in &mut scene.frames {
        frame.main = tile(if passive { &frame.alternate } else { &frame.main }, copies);
    }
    scene
}

struct Controls {
    timeline: Arc<Timeline>,
    layer: NodeIdx,
    position: Signal<f64>,
    clicks: Cell<u64>,
}

pub(super) fn attach(w: &mut World, layer: NodeIdx, position: Signal<f64>, timeline: Arc<Timeline>) {
    w.set_ext(Rc::new(Controls { timeline, layer, position, clicks: Cell::new(0) }));
}

pub(super) fn pressed(w: &World, delta: f64) {
    if delta == 1. && let Some(c) = w.ext::<Controls>() {
        c.clicks.set(c.clicks.get() + 1);
    }
}

pub(crate) fn info(w: &mut World) -> Result<serde_json::Value, String> {
    let c = w.ext::<Controls>().ok_or("Laboratory timeline is not mounted")?;
    let t = &c.timeline;
    let counts = t.frames.iter().map(|f| {
        let instances = f.main.instances.len();
        let triangles = f.main.instances.iter().map(|i| i.mesh.indices.len()/3).sum::<usize>();
        (instances,triangles)
    }).collect::<Vec<_>>();
    Ok(serde_json::json!({
        "samples":counts.len(), "presses":c.clicks.get(), "main":t.main, "alternate":t.alternate,
        "triangles_min":counts.iter().map(|r|r.1).min(),
        "triangles_max":counts.iter().map(|r|r.1).max(),
        "instances_min":counts.iter().map(|r|r.0).min(),
        "instances_max":counts.iter().map(|r|r.0).max(),
    }))
}

pub(crate) fn advance(w: &mut World, at: usize) {
    if let Some(c) = w.ext::<Controls>() {
        w.set(c.position, (at % (c.timeline.frames.len() - 1)) as f64);
    }
}

pub(crate) fn show(w: &mut World, proxy: Option<Arc<ScaleView>>) -> Result<u64, String> {
    let c = w.ext::<Controls>().ok_or("Timeline detached")?;
    let frame = proxy.unwrap_or_else(|| c.timeline.frames[(c.timeline.start + 1) % c.timeline.frames.len()].main.clone());
    w.update_scale_view(c.layer, frame);
    Ok(lince_content::DISPLAY_TURN.load(std::sync::atomic::Ordering::Relaxed))
}
