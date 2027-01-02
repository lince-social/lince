use super::*;
use lince_components::lynx::Coat;
use lince_content::image::{ImageFit, ImageKey};
use lince_iridescence::{Motion, PixelMap, render};
use std::rc::Weak;

#[derive(Clone)]
pub(super) struct Surface(Rc<Layers>);
struct Layers {
    base: ImageKey,
    over: Option<ImageKey>,
    front: Cell<bool>,
    initialized: Cell<bool>,
    nodes: RefCell<Vec<(NodeIdx, Option<NodeIdx>)>>,
}
impl Surface {
    pub fn new(w: &mut World, size: usize, animate: bool) -> Self {
        let dim = [size as u32; 2];
        Self(Rc::new(Layers {
            base: w.image_canvas(dim),
            over: animate.then(|| w.image_canvas(dim)),
            front: Cell::new(false),
            initialized: Cell::new(false),
            nodes: RefCell::default(),
        }))
    }
    pub fn attach(&self, w: &mut World, parent: NodeIdx, side: f32, radius: f32) -> NodeIdx {
        let bounds = LayoutStyle::default().fixed(side, side);
        let clip = w.node(
            parent,
            NodeKind::Box,
            LayoutStyle {
                dir: lince_content::style::Dir::Free,
                ..bounds.clip()
            },
            Visual {
                radius,
                ..Visual::NONE
            },
        );
        let base = w.image(clip, bounds, Visual::NONE, self.0.base, ImageFit::Fill);
        w.rows.semantics.remove(&base);
        let top = self.0.over.map(|key| {
            let top = w.image(clip, bounds, Visual::NONE, key, ImageFit::Fill);
            w.rows.semantics.remove(&top);
            let alpha = f32::from(self.0.front.get());
            opacity(w, top, [alpha, alpha], 0);
            top
        });
        self.0.nodes.borrow_mut().push((clip, top));
        let surface = self.clone();
        w.on_cleanup(move |_| surface.0.nodes.borrow_mut().retain(|(n, _)| *n != clip));
        clip
    }
    pub fn show(&self, w: &mut World, side: usize, pixels: Arc<[u8]>, ms: u64) {
        let layers = &self.0;
        let mut key = layers.base;
        if let Some(over) = layers.over
            && layers.initialized.replace(true)
        {
            let next = !layers.front.get();
            layers.front.set(next);
            if next {
                key = over
            }
            let end = f32::from(next);
            let start = if ms == 0 { end } else { 1. - end };
            for (_, node) in layers.nodes.borrow().iter() {
                if let Some(n) = node {
                    opacity(w, *n, [start, end], ms)
                }
            }
        }
        w.set_image_pixels(key, [side as u32; 2], pixels);
    }
    fn visible(&self, w: &mut World) -> bool {
        self.0.nodes.borrow().iter().any(|(n, _)| {
            visible(w, *n)
                && w.item_demand(w.rows.item[*n as usize]).0 == lince_content::vocab::Lod::Live
        })
    }
}
fn opacity(w: &mut World, node: NodeIdx, opacity: [f32; 2], ms: u64) {
    use lince_content::world::Ease;
    w.ease(
        node,
        Some(Ease {
            from: Ease::PLACE,
            to: Ease::PLACE,
            opacity,
            omega: (7200. / ms.max(1) as f32).clamp(1., 120.),
            epoch: w.now_ns,
            reach: 0.,
        }),
    );
}

pub(super) struct Player {
    surface: Surface,
    size: usize,
    recipe: RefCell<Recipe>,
    motion: RefCell<Motion>,
    interval: u64,
}
pub(super) fn visible(w: &World, n: NodeIdx) -> bool {
    w.layout_bounds(n)
        .is_some_and(|(_, b)| b[2] > 0. && b[3] > 0.)
}
impl Player {
    fn draw(self: &Rc<Self>, w: &mut World, first: bool) {
        let weak = Rc::downgrade(self);
        if !first && !self.surface.visible(w) {
            w.after(1000000000, move |w| {
                if let Some(player) = weak.upgrade() {
                    player.draw(w, false)
                }
            });
            return;
        }
        let size = self.size;
        let mut r = self.recipe.borrow_mut();
        let mut motion = self.motion.borrow_mut();
        let interval = if self.interval == 3000 && motion.active() == 0 {
            4500
        } else {
            self.interval
        };
        if !first {
            motion.advance(&mut r, interval)
        }
        let frame = motion.sample(&r);
        drop(motion);
        drop(r);
        w.job(
            move || render(&frame, &PixelMap::Square(size)),
            move |w, pixels| {
                if let Some(p) = weak.upgrade() {
                    p.surface.show(w, size, pixels, interval);
                    if interval > 0 {
                        w.after(if first { 1 } else { interval * 1000000 }, move |w| {
                            if let Some(p) = weak.upgrade() {
                                p.draw(w, false)
                            }
                        });
                    }
                }
            },
        );
    }
}
pub(super) fn canvas(
    w: &mut World,
    parent: NodeIdx,
    side: f32,
    size: usize,
    radius: f32,
) -> (NodeIdx, ImageKey) {
    let key = w.image_canvas([size as u32; 2]);
    let clip = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::default().fixed(side, side).clip(),
        Visual {
            radius,
            ..Visual::NONE
        },
    );
    let node = w.image(
        clip,
        LayoutStyle::default().fixed(side, side),
        Visual::NONE,
        key,
        ImageFit::Fill,
    );
    w.rows.semantics.remove(&node);
    (node, key)
}
pub(super) fn thumbnail(w: &mut World, parent: NodeIdx, r: &Recipe, side: f32, round: bool) {
    let size = ((side as usize) * 2).clamp(32, 384);
    let (_, key) = canvas(w, parent, side, size, if round { side * 0.5 } else { 6. });
    let frame = r.frame();
    let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let a = alive.clone();
    w.on_cleanup(move |_| a.store(false, std::sync::atomic::Ordering::Relaxed));
    w.job(
        move || {
            if alive.load(std::sync::atomic::Ordering::Relaxed) {
                render(&frame, &PixelMap::Square(size))
            } else {
                Arc::from([])
            }
        },
        move |w, pixels| w.set_image_pixels(key, [size as u32; 2], pixels),
    );
}
pub(in crate::session) fn attach(w: &mut World, parent: NodeIdx, id: &str, side: f32, radius: f32) {
    let Some(h) = w.ext::<Hub>() else { return };
    if id.is_empty() || id == "automatic" || !id.starts_with('r') {
        return;
    }
    let item = w.rows.item[parent as usize];
    h.load(w, item, id);
    let uid = id.to_owned();
    let per = h.clone();
    let current = w.memo(move |w| {
        w.get(per.changed);
        (
            per.current(&uid).portrait,
            per.media.borrow().get(&uid).cloned(),
        )
    });
    w.effect(move |w| {
        let play = h.allowed(w);
        let (recipe, picture) = w.read(current);
        w.untrack(|w| {
            let Some(r) = recipe else {
                if let Some(bytes) = picture {
                    media::show(w, parent, side, bytes, play)
                }
                return;
            };
            let live = r.live && play;
            let size = if side <= 40. {
                64
            } else if side <= 80. {
                128
            } else {
                256
            };
            let fast = h.library.borrow().expensive;
            let hash = format!(
                "{}-{size}-{live}-{fast}",
                serde_json::to_string(&r).unwrap_or_default()
            );
            let existing = h.portraits.borrow().get(&hash).and_then(Weak::upgrade);
            let first = existing.is_none();
            let player = existing.unwrap_or_else(|| {
                let player = Rc::new(Player {
                    surface: Surface::new(w, size, live),
                    size,
                    motion: RefCell::new(Motion::new(r.seed)),
                    recipe: RefCell::new(r.applied()),
                    interval: if !live {
                        0
                    } else if fast {
                        1000
                    } else {
                        3000
                    },
                });
                let mut cache = h.portraits.borrow_mut();
                cache.retain(|_, p| p.strong_count() > 0);
                cache.insert(hash, Rc::downgrade(&player));
                player
            });
            player.surface.attach(w, parent, side, radius);
            if first {
                player.draw(w, true)
            }
            w.on_cleanup(move |_| drop(player));
        });
    });
}

type Dress = Rc<dyn Fn(&mut World, Option<Coat>, u64)>;
pub(super) struct Watchers {
    key: (Recipe, Placement, bool, bool),
    listeners: RefCell<Vec<Dress>>,
    current: RefCell<Option<Coat>>,
}
struct Wardrobe {
    recipe: Recipe,
    place: Placement,
    motion: Motion,
    fast: bool,
    live: bool,
    watchers: Weak<Watchers>,
}
impl Wardrobe {
    fn draw(mut self, w: &mut World, first: bool) {
        if self.watchers.strong_count() == 0 {
            return;
        }
        let frame = self.motion.sample(&self.recipe);
        let place = self.place.clone();
        let size = match (self.live, self.fast) {
            (false, _) => 1024,
            (true, true) => 640,
            (true, false) => 320,
        };
        w.job(
            move || data::atlas(&frame, &place, size),
            move |w, coat| {
                let Some(subscribers) = self.watchers.upgrade() else {
                    return;
                };
                let ms = if self.fast { 1000 } else { 3000 };
                subscribers.current.replace(Some(coat.clone()));
                for apply in subscribers.listeners.borrow().clone() {
                    apply(w, Some(coat.clone()), if first { 0 } else { ms });
                }
                if self.live {
                    w.after(if first { 1 } else { ms * 1_000_000 }, move |w| {
                        if self.watchers.strong_count() != 0 {
                            self.motion.advance(&mut self.recipe, ms);
                            self.draw(w, false)
                        }
                    });
                }
            },
        );
    }
}
pub fn dress(w: &mut World, item: ItemId, apply: impl Fn(&mut World, Option<Coat>, u64) + 'static) {
    let Some(h) = w.ext::<Hub>() else { return };
    h.load(w, item, "");
    let apply: Dress = Rc::new(apply);
    let per = h.clone();
    let coat = w.memo(move |w| {
        w.get(per.changed);
        let value = per.current(&per.owner.borrow());
        (value.coat, value.placement)
    });
    w.effect(move |w| {
        let allowed = h.allowed(w);
        if w.item_demand(item).0 != lince_content::vocab::Lod::Live {
            return;
        }
        let (r, place) = w.read(coat);
        let Some(r) = r else {
            apply(w, None, 0);
            return;
        };
        let live = r.live && allowed;
        let fast = h.library.borrow().expensive;
        let key = (r.clone(), place.clone(), live, fast);
        let active = h.wardrobe.borrow().upgrade().filter(|s| s.key == key);
        let watchers = active.unwrap_or_else(|| {
            let watchers = Rc::new(Watchers {
                key,
                listeners: RefCell::default(),
                current: RefCell::default(),
            });
            h.wardrobe.replace(Rc::downgrade(&watchers));
            let worker = Wardrobe {
                motion: Motion::new(r.seed),
                recipe: r.applied(),
                place,
                fast,
                live,
                watchers: Rc::downgrade(&watchers),
            };
            worker.draw(w, true);
            watchers
        });
        let apply = apply.clone();
        if let Some(current) = watchers.current.borrow().clone() {
            apply(w, Some(current), 0)
        }
        watchers.listeners.borrow_mut().push(apply.clone());
        w.on_cleanup(move |_| {
            watchers
                .listeners
                .borrow_mut()
                .retain(|f| !Rc::ptr_eq(f, &apply))
        });
    });
}
pub fn resting(w: &mut World, parent: NodeIdx) {
    use lince_components::lynx::{Frame, Painter};
    use lince_content::style::Align;
    use std::sync::OnceLock;
    const SIDE: usize = 448;
    static POSES: [OnceLock<Arc<[u8]>>; 2] = [const { OnceLock::new() }; 2];
    let centre = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .clip()
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    let item = w.rows.item[centre as usize];
    let lying = w.signal(false);
    let coat = Rc::new(RefCell::new(None));
    let updated = w.signal(());
    let local = coat.clone();
    dress(w, item, move |w, next, ms| {
        if local.borrow().is_none() && next.is_none() {
            return;
        }
        local.replace(next.map(|coat| (coat, ms)));
        w.notify(updated.id);
    });
    let painter = Rc::new(RefCell::new(Painter::default()));
    w.effect(move |w| {
        let [width, height] = w.item_size(item);
        let lie = w.get(lying);
        let edge = (height * if lie { 0.40 } else { 0.30 })
            .min(width * 0.4)
            .min(if lie { 300. } else { 210. });
        let surface = Surface::new(w, SIDE, true);
        let image = surface.attach(w, centre, edge, 0.);
        look::make_button(w, image, Some("Lynx".into()), move |w| w.set(lying, !lie));
        let (current, painter) = (coat.clone(), painter.clone());
        w.effect(move |w| {
            w.get(updated);
            let value = if current.borrow().is_some() {
                "Pattern applied"
            } else {
                "Original coat"
            };
            if w.rows
                .semantics
                .get(&image)
                .and_then(|s| s.value.as_deref())
                != Some(value)
            {
                w.semantics(
                    image,
                    Semantics {
                        role: Role::Button,
                        name: Some("Lynx".into()),
                        value: Some(value.into()),
                        ..Default::default()
                    },
                );
            }
            let pixels = || {
                let mut rgba = vec![0; SIDE * SIDE * 4];
                painter
                    .borrow_mut()
                    .draw(Frame::resting(lie), SIDE, &mut rgba);
                Arc::from(rgba)
            };
            if let Some((coat, ms)) = &*current.borrow() {
                painter.borrow_mut().coat = Some(coat.clone());
                surface.show(w, SIDE, pixels(), *ms);
            } else {
                painter.borrow_mut().coat = None;
                surface.show(
                    w,
                    SIDE,
                    POSES[usize::from(lie)].get_or_init(pixels).clone(),
                    0,
                );
            }
        });
    });
}
