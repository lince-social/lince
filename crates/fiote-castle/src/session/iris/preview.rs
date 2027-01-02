use super::*;
use lince_components::lynx::{Coat, Painter};
use portraits::Surface;
use std::sync::Mutex;

type Pixels = Arc<[u8]>;
#[derive(Default)]
struct Renderer {
    painter: Painter,
    previous: Option<(Frame, usize, Pixels)>,
    material: Option<(Frame, Placement, Coat)>,
}
#[derive(Default)]
pub(super) struct Workers {
    renderer: RefCell<Arc<Mutex<Renderer>>>,
    prepared: Cell<bool>,
    prior: RefCell<Option<Images>>,
    warming: Cell<bool>,
}
impl Workers {
    pub(super) fn current_coat(&self) -> Option<Coat> {
        self.renderer.borrow().try_lock().ok()?.painter.coat.clone()
    }
    pub fn clear(&self) {
        self.renderer.take();
        self.prepared.set(false);
        self.warming.set(false);
        self.prior.take();
    }
}
#[derive(Clone, Default)]
pub(super) struct Views {
    pub square: Option<Surface>,
    pub lynx: Option<Surface>,
    pub avatar: Option<Surface>,
    pub side: usize,
    pub previews: Vec<(NodeIdx, &'static str)>,
}
#[derive(Clone)]
struct Images {
    frame: Frame,
    square: Pixels,
    outlined: Option<Pixels>,
    coat: Pixels,
    side: usize,
}
impl Images {
    fn show(&self, w: &mut World, views: &Views, ms: u64) {
        if let Some(v) = &views.square {
            v.show(
                w,
                self.side,
                self.outlined.as_ref().unwrap_or(&self.square).clone(),
                ms,
            );
        }
        if (views.square.is_none() || self.outlined.is_some())
            && let Some(v) = &views.avatar
        {
            v.show(w, self.side, self.square.clone(), ms)
        }
        if let Some(v) = &views.lynx {
            v.show(w, self.side, self.coat.clone(), ms)
        }
    }
}
fn outline(pixels: &mut [u8], p: &Placement, side: usize) {
    let mut mask = vec![false; side * side];
    let size = (side * p.scale as usize / 100)
        .clamp(256, 1024)
        .next_power_of_two();
    let map = p.project(size);
    for &n in data::mask(size).iter() {
        let [x, y] = map(n).map(|x| (x * (side - 1) as f32).round() as usize);
        mask[y * side + x] = true;
    }
    let mut filled = mask.clone();
    for i in side + 1..side * (side - 1) - 1 {
        filled[i] |= (mask[i - 1] && mask[i + 1]) || (mask[i - side] && mask[i + side]);
    }
    for (i, c) in pixels.chunks_exact_mut(4).enumerate() {
        let neighbors = [
            i.saturating_sub(side),
            i.saturating_sub(1),
            (i + 1).min(mask.len() - 1),
            (i + side).min(mask.len() - 1),
        ];
        if neighbors.into_iter().any(|j| filled[j] != filled[i]) {
            c[..3].fill(if filled[i] { 255 } else { 8 });
        } else if !filled[i] {
            for v in &mut c[..3] {
                *v = (*v as u16 * 3 / 5) as u8
            }
        }
    }
}
struct Task {
    frame: Frame,
    place: Placement,
    side: usize,
    cached: Option<Pixels>,
    show: bool,
    mapping: bool,
    drag: bool,
    live: bool,
    zoom: f32,
    angle: f32,
    lie: bool,
}
impl Renderer {
    fn draw(&mut self, t: Task) -> Images {
        let Task {
            frame,
            place,
            side,
            cached,
            show,
            mapping,
            drag,
            live,
            zoom,
            angle,
            lie,
        } = t;
        let mut square = cached.or_else(|| {
            self.previous
                .as_ref()
                .filter(|(f, n, _)| *f == frame && *n == side)
                .map(|p| p.2.clone())
        });
        let n = if live {
            side.div_ceil(32) * 32
        } else {
            (side * 2).clamp(512, 1024).div_ceil(128) * 128
        };
        let mut coat = self
            .material
            .as_ref()
            .filter(|(f, p, c)| {
                *f == frame
                    && p.x == place.x
                    && p.y == place.y
                    && p.scale == place.scale
                    && p.angle == place.angle
                    && c.side == n
            })
            .map(|(_, _, c)| c.clone());
        if show && !drag && coat.is_none() {
            let (image, next) =
                data::paired(&frame, &place, n, if square.is_none() { side } else { 0 });
            square.get_or_insert(image);
            self.material = Some((frame.clone(), place.clone(), next.clone()));
            coat = Some(next);
        }
        let square = square.unwrap_or_else(|| render(&frame, &PixelMap::Square(side)));
        self.previous = Some((frame.clone(), side, square.clone()));
        let mut body = vec![];
        if show {
            let mut coat = coat.unwrap_or_else(|| {
                let mut tex = vec![0; side * side * 4];
                let project = place.project(side);
                for (i, p) in tex.chunks_exact_mut(4).enumerate() {
                    let [x, y] = project(i).map(|v| (v * (side - 1) as f32) as usize);
                    let k = (y * side + x) * 4;
                    p.copy_from_slice(&square[k..k + 4]);
                }
                Coat {
                    previous: None,
                    pixels: tex.into(),
                    side,
                    eyes: lince_iridescence::rgb(place.eyes),
                }
            });
            coat.eyes = lince_iridescence::rgb(place.eyes);
            self.painter.coat = Some(coat);
            self.painter.zoom = zoom;
            body.resize(4 * side * side, 0);
            self.painter.preview(lie, angle, side, &mut body);
        }
        let outlined = mapping.then(|| {
            let mut pixels = square.clone();
            outline(Arc::make_mut(&mut pixels), &place, side);
            pixels
        });
        Images {
            frame,
            square,
            outlined,
            coat: body.into(),
            side,
        }
    }
}

impl Studio {
    pub(super) fn present(self: &Rc<Self>, w: &mut World, views: Views) {
        let e = self.state.borrow();
        let frame = e.draft.recipe.frame();
        let prior = self.workers.prior.borrow();
        if let Some(images) = prior.as_ref().filter(|i| {
            i.frame == frame
                && i.outlined.is_some() == e.mapping
                && (views.lynx.is_none() || !i.coat.is_empty())
        }) {
            images.show(w, &views, 0);
        } else if lince_iridescence::backend() == "Preparing" && !self.workers.warming.replace(true)
        {
            let s = self.clone();
            let serial = self.serial.get();
            let mut task = Task {
                frame,
                place: e.draft.placement.clone(),
                side: 0,
                cached: None,
                show: true,
                mapping: e.mapping,
                drag: true,
                live: false,
                zoom: e.zoom,
                angle: e.angle,
                lie: e.lie,
            };
            w.job(
                move || {
                    let (side, pixels) = lince_iridescence::first_preview(&task.frame);
                    task.cached = Some(pixels);
                    task.side = side;
                    Renderer::default().draw(task)
                },
                move |w, image| {
                    if s.serial.get() != serial {
                        return;
                    }
                    s.workers.warming.set(false);
                    let e = s.state.borrow();
                    if s.active(w)
                        && e.route == Route::Edit
                        && e.draft.recipe.frame() == image.frame
                        && e.mapping == image.outlined.is_some()
                        && s.workers.prior.borrow().is_none()
                        && let Some(target) = s.canvases.borrow().as_ref()
                    {
                        image.show(w, target, 0);
                    }
                },
            );
        }
        drop(prior);
        drop(e);
        self.canvases.replace(Some(views));
        self.start.set(0);
        self.render(w)
    }
    pub(super) fn render(self: &Rc<Self>, w: &mut World) {
        self.generation.set(self.generation.get() + 1);
        if self.busy.get() {
            return;
        }
        self.paint(w);
    }
    fn paint(self: &Rc<Self>, w: &mut World) {
        let Some(views) = self.canvases.borrow().clone() else {
            return;
        };
        if self.busy.replace(true) {
            return;
        }
        let token = self.generation.get();
        if w.item_demand(self.item).0 != lince_content::vocab::Lod::Live {
            self.busy.set(false);
            self.start.set(0);
            let s = self.clone();
            w.after(700000000, move |w| {
                if s.active(w) && s.generation.get() == token {
                    s.paint(w)
                }
            });
            return;
        }
        let mut e = self.state.borrow_mut();
        let live = e.playing && e.sweep.is_none() && e.placing.is_none();
        let fast = w.ext::<Hub>().is_some_and(|h| h.library.borrow().expensive);
        let gpu = lince_iridescence::backend() != "CPU";
        let interval = if !gpu {
            1200
        } else if fast {
            240
        } else if e.draft.motion.active() == 0 {
            1000
        } else {
            560
        };
        let first = self.start.get() == 0;
        if live && !first {
            let ms = (w.now_ns.saturating_sub(self.start.get()) / 1_000_000).min(2000);
            let d = &mut e.draft;
            d.motion.advance(&mut d.recipe, ms);
        }
        self.start.set(if live { w.now_ns } else { 0 });
        let side = if live {
            views.side.min(if !gpu {
                144
            } else if fast {
                432
            } else {
                304
            })
        } else {
            views.side
        };
        let d = &e.draft;
        let mut frame = d.recipe.frame();
        if live && !first {
            let mut ahead = d.clone();
            ahead.motion.advance(&mut ahead.recipe, interval);
            frame = ahead.motion.sample(&ahead.recipe)
        }
        let cached = e
            .sweep
            .as_ref()
            .filter(|s| s.size == side)
            .and_then(|s| s.ready.get(&d.recipe.settings[s.index].value))
            .cloned();
        let task = Task {
            frame,
            place: d.placement.clone(),
            side,
            cached,
            show: views.lynx.is_some(),
            mapping: e.mapping,
            drag: e.sweep.is_some() || e.placing.is_some(),
            live,
            zoom: e.zoom,
            angle: e.angle,
            lie: e.lie,
        };
        drop(e);
        w.notify(self.values.id);
        let renderer = self.workers.renderer.borrow().clone();
        let s = self.clone();
        let started = w.now_ns;
        w.job(
            move || renderer.lock().unwrap().draw(task),
            move |w, images| {
                s.busy.set(false);
                if !s.active(w) {
                    return;
                }
                if token != s.generation.get() {
                    s.paint(w);
                    return;
                }
                let duration = interval.max(w.now_ns.saturating_sub(started) / 250000);
                images.show(w, &views, if live { duration } else { 0 });
                for &(node, name) in &views.previews {
                    if !w.rows.semantics.contains_key(&node) {
                        w.semantics(
                            node,
                            Semantics {
                                role: Role::Image,
                                name: Some(name.into()),
                                ..Default::default()
                            },
                        );
                    }
                }
                s.workers.prior.replace(Some(images));
                if live {
                    let s = s.clone();
                    w.after(if first { 1 } else { duration * 1_000_000 }, move |w| {
                        if s.active(w) && s.generation.get() == token {
                            s.paint(w)
                        }
                    });
                }
                s.prefetch(w);
                w.notify(s.values.id);
            },
        );
    }
    pub(super) fn begin_sweep(self: &Rc<Self>, w: &mut World, index: usize) {
        self.sync_motion(w);
        let mut e = self.state.borrow_mut();
        if e.sweep.is_some() {
            return;
        }
        let Some(v) = self.canvases.borrow().clone() else {
            return;
        };
        let mut ready = BTreeMap::new();
        if let Some(img) = &*self.workers.prior.borrow()
            && img.side == v.side
            && !e.mapping
            && !e.playing
            && !self.busy.get()
        {
            ready.insert(e.draft.recipe.settings[index].value, img.square.clone());
        }
        e.sweep = Some(Sweep {
            index,
            before: e.draft.clone(),
            size: v.side,
            ready,
        });
        drop(e);
        self.start.set(0);
        w.notify(self.prepared.id);
        let s = self.clone();
        w.after(1, move |w| {
            if s.active(w) {
                s.prefetch(w)
            }
        });
    }
    fn prefetch(self: &Rc<Self>, w: &mut World) {
        if self.workers.prepared.get()
            || self.busy.get()
            || w.item_demand(self.item).0 != lince_content::vocab::Lod::Live
        {
            return;
        }
        let e = self.state.borrow();
        let Some(sweep) = &e.sweep else { return };
        let index = sweep.index;
        let Some(next) = e.draft.recipe.settings[index]
            .sweep()
            .find(|i| !sweep.ready.contains_key(i))
        else {
            return;
        };
        let mut frame = e.draft.recipe.frame();
        frame.weights[index] = next as f32;
        let size = sweep.size;
        let before = sweep.before.clone();
        drop(e);
        let s = self.clone();
        self.workers.prepared.set(true);
        w.job(
            move || render(&frame, &PixelMap::Square(size)),
            move |w, pixels| {
                s.workers.prepared.set(false);
                if !s.active(w) {
                    return;
                }
                let mut e = s.state.borrow_mut();
                if let Some(cache) = &mut e.sweep
                    && cache.index == index
                    && cache.size == size
                    && cache.before == before
                {
                    cache.ready.insert(next, pixels);
                    w.notify(s.prepared.id);
                }
                drop(e);
                s.prefetch(w);
            },
        );
    }
    pub(super) fn end_sweep(self: &Rc<Self>, w: &mut World, cancel: bool) {
        let mut e = self.state.borrow_mut();
        let Some(sweep) = e.sweep.take() else { return };
        if cancel {
            e.draft = sweep.before
        } else {
            e.remember(sweep.before)
        }
        drop(e);
        self.key_edit.set(None);
        w.notify(self.prepared.id);
        self.render(w);
    }
    pub(super) fn cancel_sweep(&self, w: &mut World) -> bool {
        let mut e = self.state.borrow_mut();
        if let Some(s) = e.sweep.take() {
            e.draft = s.before;
            drop(e);
            self.repaint(w);
            true
        } else {
            false
        }
    }
}
