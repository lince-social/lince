use super::*;
use lince_content::{
    image::{ImageFit, ImageKey},
    text::keys::keysym,
    vocab::{FileMode, FileScope, Mods, ValuePhase},
};
use lince_controls::{
    icon::Icon,
    slider::{SliderDef, editable_slider},
    theme::{self, Token},
};
use lince_iridescence::{Frame, GROUPS, Motion, ORDER, PixelMap, WEIGHTS, render};
use std::collections::VecDeque;

mod controls;
mod data;
mod gallery;
mod library;
mod media;
mod portraits;
mod preview;
#[cfg(test)]
mod tests;
mod ui;
pub(super) use data::Hub;
pub use data::{
    Appearance, LIBRARY, Library, PREFIX, Preset, Recipe, Request, Response, SCHEMA, install,
};
use data::{Placement, request};
pub(super) use portraits::attach;
use portraits::thumbnail;
pub use portraits::{dress, resting};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Menu,
    Original,
    Edit,
    Library,
    Save,
    Remove(usize),
    Rename(usize),
    Apply,
    Help(usize),
    Range(usize),
    Color(usize),
    Gallery,
    Inspect(usize, usize),
    Review,
    Camera,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Both,
    Square,
    Lynx,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination {
    Profile,
    Lynx,
    Both,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Palette {
    Fixed,
    Random,
    Theme,
}
#[derive(Clone, PartialEq)]
struct Draft {
    recipe: Recipe,
    placement: Placement,
    motion: Motion,
    palette: Palette,
    randomize: bool,
    auto: bool,
    preset: Option<String>,
}
impl Draft {
    fn new(recipe: Recipe, placement: Placement) -> Self {
        Self {
            motion: Motion::new(recipe.seed),
            recipe,
            placement,
            palette: Palette::Fixed,
            randomize: false,
            auto: false,
            preset: None,
        }
    }
    fn shuffle(&mut self, colors: &[u32]) {
        let r = &mut self.recipe;
        let n = if self.auto {
            fastrand::usize(1..=8)
        } else {
            r.colors.len()
        };
        r.colors = if self.palette == Palette::Theme {
            let mut c = colors.to_vec();
            fastrand::shuffle(&mut c);
            c.truncate(n);
            c
        } else {
            (0..n).map(|_| fastrand::u32(0..0x1000000)).collect()
        };
        self.motion.constrain(r);
    }
    fn fresh(&mut self, colors: &[u32]) {
        let seed = fastrand::u32(..);
        self.recipe.seed = seed;
        self.recipe.drift = 0.;
        self.motion = Motion::new(seed);
        if self.palette != Palette::Fixed || self.auto {
            self.shuffle(colors)
        }
        if self.randomize {
            self.recipe.randomize()
        }
    }
}
struct Sweep {
    index: usize,
    before: Draft,
    ready: BTreeMap<i8, Arc<[u8]>>,
    size: usize,
}
struct Edit {
    draft: Draft,
    undo: Vec<Draft>,
    redo: Vec<Draft>,
    route: Route,
    focus: Focus,
    actor: String,
    name: String,
    fiote: bool,
    destination: Destination,
    playing: bool,
    angle: f32,
    zoom: f32,
    lie: bool,
    mapping: bool,
    placing: Option<Draft>,
    filters: String,
    group: Option<usize>,
    folded: BTreeSet<usize>,
    rail: bool,
    undone: Vec<gallery::Batch>,
    count: usize,
    loop_ms: Option<u64>,
    keep: bool,
    batches: VecDeque<gallery::Batch>,
    next_batch: usize,
    origin: Option<usize>,
    restore: Option<Draft>,
    page: usize,
    sweep: Option<Sweep>,
    media: media::Source,
    inspect: [f32; 2],
}
impl Default for Edit {
    fn default() -> Self {
        Self {
            draft: Draft::new(Recipe::default(), Placement::default()),
            undo: vec![],
            redo: vec![],
            route: Route::Menu,
            focus: Focus::Both,
            actor: String::new(),
            name: String::new(),
            fiote: false,
            destination: Destination::Profile,
            playing: false,
            angle: -0.78,
            zoom: 1.,
            lie: false,
            mapping: false,
            placing: None,
            filters: String::new(),
            group: None,
            folded: (1..GROUPS.len()).chain([101]).collect(),
            rail: false,
            undone: vec![],
            count: 5,
            loop_ms: None,
            keep: false,
            batches: VecDeque::new(),
            next_batch: 1,
            origin: None,
            restore: None,
            page: 0,
            sweep: None,
            media: Default::default(),
            inspect: [0.5; 2],
        }
    }
}
impl Edit {
    fn remember(&mut self, before: Draft) {
        if self.draft != before {
            self.undo.push(before);
            self.redo.clear()
        }
    }
    fn step(&mut self, redo: bool) {
        let (a, b) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(d) = a.pop() {
            b.push(std::mem::replace(&mut self.draft, d));
            self.playing = false;
        }
    }
    fn target(&self, owner: &str) -> String {
        if self.fiote {
            self.actor.clone()
        } else {
            owner.to_owned()
        }
    }
}
pub(super) struct Studio {
    item: ItemId,
    pub(super) open: Signal<bool>,
    layout: Signal<()>,
    values: Signal<()>,
    note: Signal<Arc<str>>,
    state: RefCell<Edit>,
    canvases: RefCell<Option<preview::Views>>,
    generation: Cell<u64>,
    busy: Cell<bool>,
    serial: Cell<u64>,
    focus: Cell<Option<NodeIdx>>,
    last_click: Cell<(usize, u64)>,
    prepared: Signal<()>,
    workers: preview::Workers,
    start: Cell<u64>,
    key_edit: Cell<Option<usize>>,
    gallery: Cell<u64>,
}
impl Studio {
    pub(super) fn new(w: &mut World, item: ItemId) -> Rc<Self> {
        Rc::new(Self {
            item,
            open: w.signal(false),
            layout: w.signal(()),
            values: w.signal(()),
            note: w.signal("".into()),
            state: RefCell::default(),
            canvases: RefCell::default(),
            generation: Cell::new(0),
            serial: Cell::new(0),
            busy: Cell::new(false),
            focus: Cell::new(None),
            last_click: Cell::new((usize::MAX, 0)),
            prepared: w.signal(()),
            workers: Default::default(),
            start: Cell::new(0),
            key_edit: Cell::new(None),
            gallery: Cell::new(0),
        })
    }
    fn message(&self, w: &mut World, s: impl Into<Arc<str>>) {
        if w.rt.signal_alive(self.note.id) {
            w.set(self.note, s.into())
        }
    }
    fn active(&self, w: &World) -> bool {
        w.peek(self.open) == Some(true)
    }
    fn repaint(&self, w: &mut World) {
        w.notify(self.layout.id);
    }
    fn sync_motion(&self, w: &World) {
        let start = self.start.replace(w.now_ns);
        let mut e = self.state.borrow_mut();
        if start != 0 && e.playing && e.sweep.is_none() {
            let ms = (w.now_ns.saturating_sub(start) / 1_000_000).min(2000);
            let d = &mut e.draft;
            d.motion.advance(&mut d.recipe, ms);
        }
    }
    fn navigate(&self, w: &mut World, route: Route) {
        self.sync_motion(w);
        self.start.set(0);
        let mut e = self.state.borrow_mut();
        if route != Route::Edit {
            e.playing = false
        }
        if route != Route::Gallery {
            e.loop_ms = None
        }
        e.placing = None;
        if e.sweep.take().is_some() {
            self.key_edit.take();
        }
        if route != Route::Camera {
            e.media.stop()
        }
        e.route = route;
        drop(e);
        self.message(w, "");
        self.repaint(w)
    }
    fn change(&self, w: &mut World, f: impl FnOnce(&mut Draft)) {
        let mut e = self.state.borrow_mut();
        let before = e.draft.clone();
        f(&mut e.draft);
        e.remember(before);
        drop(e);
        self.repaint(w)
    }
    fn history(&self, w: &mut World, redo: bool) {
        let mut e = self.state.borrow_mut();
        if e.route == Route::Gallery {
            e.history(redo)
        } else {
            e.step(redo)
        }
        drop(e);
        self.repaint(w)
    }
    fn launch(self: &Rc<Self>, w: &mut World, id: &str, name: &str, fiote: bool, lynx: bool) {
        let Some(h) = w.ext::<Hub>() else { return };
        let me = h.owner.borrow().clone();
        if me.is_empty() {
            h.load(w, self.item, "");
            w.notices
                .push("Loading your profile. Try again in a moment.".into());
            return;
        }
        let actor = if lynx { &me } else { id };
        if !h.looks.borrow().contains_key(actor) {
            let s = self.clone();
            let (id, name) = (actor.to_string(), name.to_string());
            request(
                w,
                self.item,
                Request::Load(id.clone()),
                move |w, res| match res {
                    Ok(r) if r.owner == *h.owner.borrow() && w.rt.signal_alive(s.open.id) => {
                        h.accept(w, r);
                        s.launch(w, &id, &name, fiote, lynx)
                    }
                    Err(err) => w.notices.push(err),
                    _ => {}
                },
            );
            return;
        }
        let appearance = h.current(actor);
        let own = h.current(&me);
        let other = actor != me && !fiote;
        let recipe = if lynx {
            appearance.coat.or(appearance.portrait)
        } else {
            appearance.portrait
        };
        if other && recipe.is_none() {
            w.notices.push("This person has no shared pattern.".into());
            return;
        }
        let mut draft = Draft::new(recipe.unwrap_or_default(), own.placement);
        if !h
            .looks
            .borrow()
            .get(actor)
            .is_some_and(|c| c.portrait.is_some() || lynx && c.coat.is_some())
        {
            draft.palette = Palette::Random
        }
        self.focus.set(w.untrack(|w| w.focus_tracked()));
        self.state.replace(Edit {
            actor: actor.to_owned(),
            name: name.into(),
            fiote,
            draft,
            route: if lynx || other {
                Route::Edit
            } else {
                Route::Menu
            },
            destination: if lynx {
                Destination::Lynx
            } else {
                Destination::Profile
            },
            ..Default::default()
        });
        self.serial.set(self.serial.get() + 1);
        self.message(w, "");
        w.set(self.open, true);
        self.repaint(w);
    }
    pub(super) fn close(&self, w: &mut World) {
        if !self.active(w) {
            return;
        }
        self.serial.set(self.serial.get() + 1);
        self.generation.set(self.generation.get() + 1);
        self.canvases.take();
        self.state.take();
        self.workers.clear();
        w.set(self.open, false);
        if let Some(n) = self.focus.take()
            && w.rows.is_live(n)
        {
            w.set_focus(Some(n))
        }
    }
    fn back(&self, w: &mut World) {
        let (route, repeat) = {
            let e = self.state.borrow();
            (e.route, e.loop_ms.is_some())
        };
        {
            let mut e = self.state.borrow_mut();
            if let Some(saved) = e.placing.take() {
                e.draft = saved;
                drop(e);
                self.repaint(w);
                return;
            }
        }
        if self.cancel_sweep(w) {
            return;
        }
        if matches!(route, Route::Edit | Route::Gallery) {
            let mut e = self.state.borrow_mut();
            if e.rail {
                e.rail = false;
                drop(e);
                self.repaint(w);
                return;
            }
            if e.focus != Focus::Both {
                e.focus = Focus::Both;
                drop(e);
                self.repaint(w);
                return;
            }
        }
        if repeat {
            self.state.borrow_mut().loop_ms = None;
            self.repaint(w);
            return;
        }
        match route {
            Route::Edit | Route::Menu => self.close(w),
            Route::Remove(_) | Route::Rename(_) => self.navigate(w, Route::Library),
            Route::Inspect(..) => self.navigate(w, Route::Gallery),
            Route::Camera | Route::Review | Route::Original => {
                self.state.borrow_mut().media = Default::default();
                self.navigate(w, Route::Menu)
            }
            _ => self.navigate(w, Route::Edit),
        }
    }
    pub(super) fn shortcut(self: &Rc<Self>, w: &mut World, ks: u32, mods: Mods) -> bool {
        let route = self.state.borrow().route;
        if ks == keysym::ESCAPE {
            self.back(w);
            return true;
        }
        if mods.has(Mods::CTRL) || mods.has(Mods::SUPER) {
            if matches!(route, Route::Edit | Route::Gallery)
                && matches!(ks, 0x5a | 0x7a | 0x59 | 0x79)
            {
                self.history(w, mods.has(Mods::SHIFT) || matches!(ks, 0x59 | 0x79));
                return true;
            }
        }
        if let Route::Inspect(batch, index) = route
            && w.untrack(|w| w.focus_tracked())
                .is_none_or(|n| w.rows.handlers.get(&n).is_none_or(|h| h.value.is_none()))
            && matches!(ks, keysym::LEFT | keysym::RIGHT)
        {
            self.browse(w, batch, index, ks == keysym::RIGHT);
            return true;
        }
        false
    }
    pub(super) fn mount(self: &Rc<Self>, w: &mut World, layers: NodeIdx, frame: NodeIdx) {
        if let Some(h) = w.ext::<Hub>() {
            h.load(w, self.item, "");
        }
        let s = self.clone();
        let base = w.layout_of(frame);
        w.effect(move |w| {
            let open = w.get(s.open);
            w.untrack(|w| {
                w.set_layout(
                    frame,
                    if open {
                        LayoutStyle::default().fixed(0., 0.).clip()
                    } else {
                        base
                    },
                )
            });
            if !open {
                return;
            }
            let studio = s.clone();
            w.effect(move |w| {
                w.get(studio.layout);
                let size = w.item_size(studio.item);
                if w.item_demand(studio.item).0 != lince_content::vocab::Lod::Live {
                    studio.start.set(0);
                    studio.canvases.take();
                    studio.generation.set(studio.generation.get() + 1);
                    studio.gallery.set(studio.gallery.get() + 1);
                    let mut e = studio.state.borrow_mut();
                    e.media.stop();
                    if let Some(sweep) = e.sweep.take() {
                        e.remember(sweep.before)
                    }
                    if let Some(saved) = e.placing.take() {
                        e.remember(saved)
                    }
                    return;
                }
                w.untrack(|w| {
                    studio.canvases.take();
                    studio.generation.set(studio.generation.get() + 1);
                    studio.display(w, layers, size);
                });
            });
        });
        let s = self.clone();
        w.on_cleanup(move |w| {
            s.state.borrow_mut().media.stop();
            s.close(w)
        });
    }
}

pub fn png(r: &Recipe) -> Result<Vec<u8>, image::ImageError> {
    use image::ImageEncoder;
    let pixels = render(&r.frame(), &PixelMap::Square(1024));
    let mut bytes = vec![];
    image::codecs::png::PngEncoder::new(&mut bytes).write_image(
        &pixels,
        1024,
        1024,
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(bytes)
}
pub(super) fn profile(
    p: &Rc<Panel>,
    w: &mut World,
    face: NodeIdx,
    id: &str,
    name: &str,
    fiote: bool,
) {
    if w.ext::<Hub>().is_none() {
        return;
    }
    if let Some(h) = w.ext::<Hub>()
        && h.looks.borrow().contains_key(id)
    {
        h.refresh(w, p.item, id);
    }
    let (s, id, name) = (p.studio.clone(), id.to_owned(), name.to_owned());
    look::make_button(
        w,
        face,
        Some(format!("Picture of {name}").into()),
        move |w| s.launch(w, &id, &name, fiote, false),
    );
}
pub(super) fn account(p: &Rc<Panel>, w: &mut World, foot: NodeIdx) {
    let Some(h) = w.ext::<Hub>() else { return };
    let panel = p.clone();
    let shell = look::row(w, foot, 6.);
    let me = w.memo(move |w| {
        w.get(h.changed);
        h.owner.borrow().clone()
    });
    w.effect(move |w| {
        let uid = w.read(me);
        if uid.is_empty() {
            return;
        }
        w.untrack(|w| {
            let face = faces::face(w, shell, &uid, "My profile", "", 0, false, 30.);
            let p = panel.clone();
            look::make_button(w, face, Some("My profile".into()), move |w| {
                p.open_actor(w, &uid, false)
            });
        });
    });
    let studio = p.studio.clone();
    icon_plain(w, foot, Icon::Paintbrush, "My lynx", move |w| {
        studio.launch(w, "", "My lynx", false, true)
    });
}
pub(super) fn preferences(w: &mut World, parent: NodeIdx, item: ItemId) {
    if w.ext::<Hub>().is_none() {
        return;
    }
    let group = settings::parts::section(w, parent, "Appearance");
    ui::preferences(w, group, item);
}

pub(super) fn people(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, id: &str, all: &[Value]) {
    if w.ext::<Hub>().is_none() {
        return;
    }
    let Some(actor) = all.iter().find(|r| r["id"] == id) else {
        return;
    };
    let users = all
        .iter()
        .filter(|r| r["kind"] == "user" && r["fiote"] != true && r["organ"] == actor["organ"])
        .collect::<Vec<_>>();
    let Some(index) = users.iter().position(|r| r["id"] == id) else {
        return;
    };
    let n = users.len();
    if n < 2 {
        return;
    }
    let row = look::wrap_row(w, parent);
    let prev = text(users[(index + n - 1) % n], "id").to_string();
    let next = text(users[(index + 1) % n], "id").to_string();
    let keys = |p: &Rc<Panel>, w: &mut World, node| {
        let (a, b, p) = (prev.clone(), next.clone(), p.clone());
        look::on_key(w, node, move |w, _, k, _| {
            match k {
                keysym::LEFT => p.open_actor(w, &a, false),
                keysym::RIGHT => p.open_actor(w, &b, false),
                _ => return false,
            }
            true
        })
    };
    let people = p.clone();
    let left = prev.clone();
    let right = next.clone();
    let previous = icon_plain(w, row, Icon::Previous, "Previous person", move |w| {
        people.open_actor(w, &left, false)
    });
    keys(p, w, previous);
    ui::label(w, row, &format!("{} / {n}", index + 1));
    let offset = index.saturating_sub(2).min(n.saturating_sub(5));
    for r in users.into_iter().skip(offset).take(5) {
        let (id, name) = (text(r, "id"), text(r, "name"));
        let face = faces::face(w, row, id, name, "", 0, false, 30.);
        p.actor_link(w, face, id, name, false);
        keys(p, w, face);
    }
    let people = p.clone();
    let next = icon_plain(w, row, Icon::Next, "Next person", move |w| {
        people.open_actor(w, &right, false)
    });
    keys(p, w, next);
}
