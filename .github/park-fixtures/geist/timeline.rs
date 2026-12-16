//! Copies of the prepared native timeline share the original geometry.
//! Keep depth and transform x and y in camera space into nonoverlapping tiles.
use super::*;
use lince_stage::stage::{DISPLAY_REJECTED, spatial::DISPLAY_LIMIT};
use std::{cell::Cell, rc::Rc, sync::{OnceLock,atomic::Ordering}};
mod live;
pub(crate) mod playback;
pub(crate) use live::{Live,Picture};

static MODEL: OnceLock<Vec<u8>> = OnceLock::new();

struct Admission {
    requested: usize,
    admitted: usize,
    peak: usize,
    excessive: Option<Arc<ScaleView>>,
}

static LIMIT: OnceLock<Admission> = OnceLock::new();

fn tile(view: &Arc<ScaleView>, copies: usize) -> Arc<ScaleView> {
    compose(std::slice::from_ref(view),copies)
}

fn compose(views:&[Arc<ScaleView>],copies:usize)->Arc<ScaleView> {
    let view = &views[0];
    if copies == 1 { return view.clone(); }
    let cols = (copies as f64).sqrt().ceil() as usize;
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
        for i in views[n%views.len()].instances.iter() {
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

pub(super) fn expand(mut scene: Timeline, capture:&Capture) -> Timeline {
    let mode = std::env::var("LINCE_GEIST_DISPLAY");
    if !matches!(mode.as_deref(),Ok("motion" | "live" | "workflow")) { return scene; }
    if mode.as_deref()==Ok("live") && let Evidence::Learning(r) = &capture.report.evidence
        && let Some(bytes) = &r.artifact {
        assert!(MODEL.set(bytes.clone()).is_ok());
    }
    let requested:usize = match std::env::var("GEIST_COPIES").as_deref() {
        Ok("10") => 10,
        Ok("100") => 100,
        _ => 1,
    };
    // Use the same limit for both arms. A sparse opening frame cannot
    // conceal the most complex frame later in a construction timeline.
    let largest = scene.frames.iter().flat_map(|f| [&f.main,&f.alternate])
        .max_by_key(|v|v.instances.len()).expect("nonempty prepared timeline");
    let peak = largest.instances.len();
    let copies = requested.min(DISPLAY_LIMIT / peak.max(1));
    assert!(copies > 0, "A single scene exceeds Stage capacity");
    let excessive = (copies < requested).then(||tile(largest, copies + 1));
    assert!(LIMIT.set(Admission{ requested, admitted:copies, peak, excessive }).is_ok());
    let passive = std::env::var("GEIST_SIDE").as_deref() == Ok("passive");
    for frame in &mut scene.frames {
        // Preserve the main camera even for a cutaway normally shown closer.
        let source = if passive {
            Arc::new(ScaleView { instances:frame.alternate.instances.clone(), ..(*frame.main).clone() })
        } else {
            frame.main.clone()
        };
        frame.main = tile(&source,copies);
        if mode.as_deref()==Ok("workflow") { frame.alternate = tile(&frame.alternate,copies); }
    }
    scene
}

struct Controls {
    timeline: Arc<Timeline>,
    layer: NodeIdx,
    position: Signal<f64>,
    alternate: Signal<bool>,
    changed: Cell<u64>,
    live: Signal<Option<Arc<Picture>>>,
    controlled: bool,
    playback: std::cell::RefCell<playback::Playback>,
    clicks: Cell<u64>,
    // Native button time, requested sample, drawn sample, Content turn, draw time.
    activations: std::cell::RefCell<Vec<[u64;5]>>,
    final_samples: Cell<u64>,
}

pub(super) fn attach(w: &mut World, layer: NodeIdx, position: Signal<f64>, alternate: Signal<bool>, timeline: Arc<Timeline>) {
    // A measurement must never pin the last picture after its view closes.
    if !matches!(std::env::var("LINCE_GEIST_DISPLAY").as_deref(),Ok("motion"|"live"|"proxy"|"workflow")) { return; }
    if let Some(view) = LIMIT.get().and_then(|a|a.excessive.as_ref()) {
        // The ordinary Stage owner must actually refuse the next whole copy.
        w.update_scale_view(layer, view.clone());
    }
    let live = w.signal(None::<Arc<Picture>>);
    w.set_ext(Rc::new(Controls { timeline, layer, position, alternate, changed: Cell::new(0),
        live, clicks: Cell::new(0), final_samples:Cell::new(0),
        controlled:std::env::var("LINCE_GEIST_DISPLAY").as_deref()==Ok("live"),
        playback:Default::default(),
        activations:std::cell::RefCell::new(Vec::with_capacity(120)) }));
}

pub(super) fn picture(w:&mut World,fallback:Arc<ScaleView>)->Arc<ScaleView> {
    let Some(c) = w.ext::<Controls>() else { return fallback; };
    c.changed.set(lince_content::DISPLAY_TURN.load(Ordering::Relaxed));
    if c.playback.borrow().can_paint(c.clicks.get() as usize,c.controlled)
        && let Some(a)=c.activations.borrow_mut().last_mut() && a[4]==0 {
        a[2]=w.peek(c.position).unwrap_or_default() as u64;
        a[3]=c.changed.get();
        a[4]=lince_wire::now_ns();
    }
    if let Some(p) = w.get(c.live) { return p.image.clone(); }
    if w.peek(c.position).unwrap_or_default() as usize + 1 == c.timeline.frames.len() {
        c.final_samples.set(c.final_samples.get()+1);
    }
    fallback
}

pub(crate) fn selected(w:&mut World, alternate:bool, after:u64) -> Result<(u64,Arc<ScaleView>),String> {
    let c = w.ext::<Controls>().ok_or("Laboratory timeline closed")?;
    let changed = c.changed.get();
    if changed<=after || w.peek(c.alternate)!=Some(alternate) {
        return Err("Waiting for the selected view".into());
    }
    let index = w.peek(c.position).ok_or("No timeline position")? as usize;
    let frame = c.timeline.frames.get(index).ok_or("Invalid timeline position")?;
    Ok((changed,if alternate {frame.alternate.clone()} else {frame.main.clone()}))
}

pub(super) fn caption(w:&mut World,fallback:Arc<str>)->Arc<str> {
    w.ext::<Controls>().and_then(|c|w.get(c.live)).map_or(fallback,|p|p.caption.clone())
}

pub(super) fn pressed(w: &World, delta: f64) {
    if delta == 1. && let Some(c) = w.ext::<Controls>()
        && w.peek(c.position).unwrap_or_default() < (c.timeline.frames.len()-1) as f64 {
        c.clicks.set(c.clicks.get() + 1);
        let next=w.peek(c.position).unwrap_or_default() as u64 + 1;
        c.activations.borrow_mut().push([lince_wire::now_ns(),next,0,0,0]);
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
    let admission = LIMIT.get().ok_or("Unprepared playback")?;
    Ok(serde_json::json!({
        "requested":admission.requested, "admitted":admission.admitted,
        "peak_per_copy":admission.peak, "limit":DISPLAY_LIMIT,
        "rejected_instances":DISPLAY_REJECTED.load(Ordering::Acquire),
        "samples":counts.len(), "presses":c.clicks.get(), "main":t.main, "alternate":t.alternate,
        "activations":c.activations.borrow().as_slice(),
        "held_for_input":c.playback.borrow().held,
        "final_samples":c.final_samples.get(),
        "triangles_min":counts.iter().map(|r|r.1).min(),
        "triangles_max":counts.iter().map(|r|r.1).max(),
        "instances_min":counts.iter().map(|r|r.0).min(),
        "instances_max":counts.iter().map(|r|r.0).max(),
    }))
}

type Region = (u32,[f32;4]);

pub(crate) fn regions(w: &mut World) -> Result<(u32,Vec<Region>), String> {
    use lince_content::{rows::NIL,style::Overflow};
    let layer = w.ext::<Controls>().ok_or("No study")?.layer;
    let (item,slot,bounds) = w.region_of(layer).ok_or("No camera region")?;
    let mut clips = vec![(slot,bounds)];
    let mut ancestor = w.rows.parent[layer as usize];
    while ancestor!=NIL {
        if w.layout_of(ancestor).overflow != [Overflow::Visible;2]
            && let Some((_,slot,bounds))=w.region_of(ancestor)
        {
            clips.push((slot,bounds));
        }
        ancestor = w.rows.parent[ancestor as usize];
    }
    Ok((item,clips))
}

pub(crate) fn advance(w: &mut World, at: usize, picture:Option<Arc<Picture>>, issued:usize) {
    if let Some(c) = w.ext::<Controls>() {
        let shown = lince_stage::stage::DISPLAY_PRESENTED_TURN.load(Ordering::Acquire);
        let action = c.playback.borrow_mut().update(
            issued, &c.activations.borrow(), shown, picture.is_some(),
        );
        if action == playback::Update::Hold { return; }
        if picture.is_some() { w.set(c.live,picture); }
        if action == playback::Update::Advance {
            w.set(c.position, at as f64);
        }
    }
}

pub(crate) fn show(w: &mut World, proxy: Option<Arc<ScaleView>>) -> Result<u64, String> {
    let c = w.ext::<Controls>().ok_or("Timeline detached")?;
    let frame = proxy.unwrap_or_else(|| c.timeline.frames[(c.timeline.start + 1) % c.timeline.frames.len()].main.clone());
    w.update_scale_view(c.layer, frame);
    Ok(lince_content::DISPLAY_TURN.load(std::sync::atomic::Ordering::Relaxed))
}
