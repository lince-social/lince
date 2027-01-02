use super::*;
use lince_components::lynx::Coat;
pub use lince_iridescence::{Recipe, SCHEMA};
use serde::{Deserialize, Serialize};

pub const PREFIX: &str = "xeno.iridescence ";
pub const LIBRARY: &str = "lince.social.iridescence.v1";
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub x: i16,
    pub y: i16,
    pub scale: u16,
    pub angle: i16,
    pub eyes: u32,
}
impl Default for Placement {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            scale: 100,
            angle: 0,
            eyes: 0x616aeb,
        }
    }
}
impl Placement {
    pub fn valid(&self) -> bool {
        self.x.unsigned_abs() <= 100
            && self.y.unsigned_abs() <= 100
            && (5..=250).contains(&self.scale)
            && self.angle.unsigned_abs() <= 180
            && self.eyes <= 0xffffff
    }
    pub fn project(&self, side: usize) -> impl Fn(usize) -> [f32; 2] + use<> {
        let (s, c) = (self.angle as f32).to_radians().sin_cos();
        let scale = self.scale as f32 / 100.;
        let dx = 0.5 + self.x as f32 / 200.;
        let dy = 0.5 + self.y as f32 / 200.;
        move |i| {
            let u = ((i % side) as f32 + 0.5) / side as f32 - 0.5;
            let v = ((i / side) as f32 + 0.5) / side as f32 - 0.5;
            [dx + scale * (u * c - v * s), dy + scale * (u * s + v * c)]
                .map(|x| 1. - (x.rem_euclid(2.) - 1.).abs())
        }
    }
}
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Appearance {
    pub portrait: Option<Recipe>,
    pub coat: Option<Recipe>,
    pub placement: Placement,
}
impl Appearance {
    pub fn valid(&self) -> bool {
        self.portrait
            .iter()
            .chain(self.coat.iter())
            .all(Recipe::valid)
            && self.placement.valid()
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub recipe: Recipe,
    pub placement: Placement,
}
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Library {
    pub entries: Vec<Preset>,
    pub animate: Option<bool>,
    pub expensive: bool,
    pub revision: u64,
}
impl Library {
    pub fn valid(&self) -> bool {
        let mut ids = BTreeSet::new();
        self.entries.iter().all(|p| {
            p.id.len() == 16
                && p.id.bytes().all(|b| b.is_ascii_hexdigit())
                && ids.insert(&p.id)
                && !p.name.trim().is_empty()
                && p.name.chars().count() <= 64
                && p.recipe.valid()
                && p.placement.valid()
        })
    }
}
#[derive(Clone, Deserialize, Serialize)]
pub enum Request {
    Load(String),
    Library {
        owner: String,
        library: Library,
    },
    Apply {
        owner: String,
        target: String,
        value: Appearance,
    },
    Export {
        key: String,
        recipe: Recipe,
    },
    Media(String),
    Upload {
        owner: String,
        bytes: String,
    },
}
#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub owner: String,
    pub target: String,
    pub appearance: Appearance,
    pub library: Option<Library>,
    pub picture: Option<Arc<[u8]>>,
    pub path: Option<std::path::PathBuf>,
}

pub(super) fn request(
    w: &mut World,
    item: ItemId,
    req: Request,
    done: impl FnOnce(&mut World, Result<Response, Arc<str>>) + 'static,
) {
    let spec = match serde_json::to_string(&req) {
        Ok(s) if s.len() < 4 * 1024 * 1024 => s,
        _ => return done(w, Err("The appearance library is too large.".into())),
    };
    let run = w.run(Some(item), None, &format!("{PREFIX}{spec}"));
    w.on_run_end(run, move |w, state| {
        let result = match state {
            RunState::Done(Some(r)) => r
                .get::<Response>()
                .cloned()
                .ok_or_else(|| Arc::from("No appearance received.")),
            RunState::Failed(e) => Err(e.clone()),
            _ => Err("Appearance request stopped.".into()),
        };
        w.forget_run(run);
        done(w, result);
    });
}
pub(in crate::session) struct Hub {
    pub owner: RefCell<String>,
    pub library: RefCell<Library>,
    pub looks: RefCell<BTreeMap<String, Appearance>>,
    pub media: RefCell<BTreeMap<String, Arc<[u8]>>>,
    pub changed: Signal<()>,
    pub prefs: Signal<()>,
    pub loading: RefCell<BTreeSet<String>>,
    pub epoch: Cell<u64>,
    pub(super) wardrobe: RefCell<std::rc::Weak<super::portraits::Watchers>>,
    pub(super) portraits: RefCell<BTreeMap<String, std::rc::Weak<super::portraits::Player>>>,
}
pub fn install(w: &mut World) {
    if w.ext::<Hub>().is_some() {
        return;
    }
    let h = Hub {
        media: RefCell::default(),
        owner: RefCell::default(),
        library: RefCell::default(),
        looks: RefCell::default(),
        changed: w.signal(()),
        prefs: w.signal(()),
        loading: RefCell::default(),
        epoch: Cell::new(0),
        wardrobe: RefCell::default(),
        portraits: RefCell::default(),
    };
    w.set_ext(Rc::new(h));
    w.set_ext(Rc::new(lince_sync::access::DefaultPortrait {
        draft: Rc::new(move |w, parent, picture, clear| {
            let recipe = Recipe::default();
            let value = w.signal(serde_json::to_value(&recipe).unwrap());
            let view = look::column(w, parent, 6.);
            w.effect(move |w| {
                if w.get(picture).is_none() && !w.get(clear) {
                    let row = look::row(w, view, 10.);
                    if let Some(recipe) = Recipe::read(&w.get(value)) {
                        w.untrack(|w| thumbnail(w, row, &recipe, 72., true))
                    }
                    look::button(w, row, "Shuffle picture", move |w| {
                        w.set(value, serde_json::to_value(Recipe::default()).unwrap())
                    });
                } else {
                    look::button(w, view, "Use generated picture", move |w| {
                        w.set(picture, None);
                        w.set(clear, false)
                    });
                }
            });
            value
        }),
        refresh: Rc::new(|w, item, id| {
            if let Some(h) = w.ext::<Hub>() {
                h.refresh(w, item, id)
            }
        }),
    }));
}
impl Hub {
    pub fn refresh(self: &Rc<Self>, w: &mut World, item: ItemId, id: &str) {
        let h = self.clone();
        let epoch = self.epoch.get();
        request(w, item, Request::Load(id.into()), move |w, res| {
            if epoch == h.epoch.get()
                && w.rt.signal_alive(h.changed.id)
                && let Ok(response) = res
            {
                h.accept(w, response)
            }
        });
    }
    pub fn load(self: &Rc<Self>, w: &mut World, item: ItemId, target: &str) {
        if target.is_empty()
            && self
                .looks
                .borrow()
                .contains_key(self.owner.borrow().as_str())
            || self.looks.borrow().contains_key(target)
            || !self.loading.borrow_mut().insert(target.into())
        {
            return;
        }
        let epoch = self.epoch.get();
        let h = self.clone();
        let key = target.to_owned();
        request(w, item, Request::Load(key.clone()), move |w, res| {
            if h.epoch.get() != epoch || !w.rt.signal_alive(h.changed.id) {
                return;
            }
            h.loading.borrow_mut().remove(&key);
            match res {
                Ok(response) => h.accept(w, response),
                Err(e) => {
                    if key.is_empty() {
                        w.notices.push(e)
                    }
                }
            }
        });
    }
    pub fn accept(&self, w: &mut World, response: Response) {
        let Response {
            owner,
            target,
            appearance,
            library,
            picture,
            ..
        } = response;
        if !self.owner.borrow().is_empty() && *self.owner.borrow() != owner {
            return;
        }
        *self.owner.borrow_mut() = owner;
        if let Some(lib) = library
            && lib.revision >= self.library.borrow().revision
        {
            let mut current = self.library.borrow_mut();
            let updated = current.animate != lib.animate || current.expensive != lib.expensive;
            *current = lib;
            drop(current);
            if updated {
                w.notify(self.prefs.id);
            }
        }
        if !target.is_empty()
            && (self.looks.borrow().get(&target) != Some(&appearance)
                || self.media.borrow().get(&target) != picture.as_ref())
        {
            if let Some(photo) = picture {
                self.media.borrow_mut().insert(target.clone(), photo);
            } else {
                self.media.borrow_mut().remove(&target);
            }
            self.looks.borrow_mut().insert(target, appearance);
            w.notify(self.changed.id);
        }
    }
    pub fn current(&self, id: &str) -> Appearance {
        self.looks.borrow().get(id).cloned().unwrap_or_default()
    }
    pub fn allowed(&self, w: &mut World) -> bool {
        w.get(self.prefs);
        self.library
            .borrow()
            .animate
            .unwrap_or_else(|| !w.ext::<ReducedMotion>().is_some_and(|r| (r.0)(w)))
    }
    pub fn reset(&self, w: &mut World) {
        self.epoch.set(self.epoch.get() + 1);
        self.media.borrow_mut().clear();
        self.looks.borrow_mut().clear();
        self.loading.borrow_mut().clear();
        self.owner.borrow_mut().clear();
        self.wardrobe.take();
        self.portraits.borrow_mut().clear();
        self.library.replace(Library::default());
        w.notify(self.changed.id);
        w.notify(self.prefs.id);
    }
    pub fn save(
        self: &Rc<Self>,
        w: &mut World,
        item: ItemId,
        mut lib: Library,
        done: impl FnOnce(&mut World, Result<(), Arc<str>>) + 'static,
    ) {
        let hub = self.clone();
        let epoch = self.epoch.get();
        lib.revision = lib.revision.saturating_add(1);
        request(
            w,
            item,
            Request::Library {
                owner: self.owner.borrow().clone(),
                library: lib,
            },
            move |w, res| {
                if epoch != hub.epoch.get() || !w.rt.signal_alive(hub.changed.id) {
                    return;
                }
                let result = res.map(|v| hub.accept(w, v));
                done(w, result);
            },
        );
    }
}
pub(super) fn mask(side: usize) -> Arc<[usize]> {
    static MASK: std::sync::OnceLock<std::sync::Mutex<BTreeMap<usize, Arc<[usize]>>>> =
        std::sync::OnceLock::new();
    MASK.get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(side)
        .or_insert_with(|| lince_components::lynx::coat_mask(side).into())
        .clone()
}
pub(super) fn atlas(frame: &lince_iridescence::Frame, place: &Placement, side: usize) -> Coat {
    paired(frame, place, side, 0).1
}
pub(super) fn paired(
    frame: &lince_iridescence::Frame,
    place: &Placement,
    side: usize,
    square: usize,
) -> (Arc<[u8]>, Coat) {
    use lince_iridescence::{PixelMap, render, rgb};
    let mask = mask(side);
    type Projection = ((usize, i16, i16, u16, i16), Arc<[u32]>);
    static UV: std::sync::Mutex<VecDeque<Projection>> = std::sync::Mutex::new(VecDeque::new());
    let key = (side, place.x, place.y, place.scale, place.angle);
    let points = {
        let mut cache = UV.lock().unwrap();
        let points = if let Some(n) = cache.iter().position(|(k, _)| *k == key) {
            cache.remove(n).unwrap().1
        } else {
            let project = place.project(side);
            mask.iter().map(|i| PixelMap::point(project(*i))).collect()
        };
        cache.push_front((key, points.clone()));
        cache.truncate(4);
        points
    };
    let samples = if square == 0 {
        PixelMap::Surface(points)
    } else {
        PixelMap::Pair(square, points)
    };
    let pixels = render(frame, &samples);
    let (image, body) = pixels.split_at(4 * square * square);
    let mut map = vec![0; side * side * 4];
    for (&i, pixel) in mask.iter().zip(body.chunks_exact(4)) {
        map[i * 4..i * 4 + 4].copy_from_slice(pixel)
    }
    (
        image.into(),
        Coat {
            side,
            previous: None,
            pixels: map.into(),
            eyes: rgb(place.eyes),
        },
    )
}
