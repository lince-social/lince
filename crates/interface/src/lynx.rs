mod animation;
mod companion;
pub(crate) use companion::{binding, connect, install, switched};
mod rules;
mod window;

use animation::Studio;
use lince_components::lynx::{Action, Command, Lynx, Mode, Objects, Palette, Posture, Rules};
use lince_content::{
    image::ImageFit,
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{LayoutStyle, Sizing, Visual},
    text::keys::keysym,
    vocab::ItemId,
    world::World,
};
use lince_controls::{
    look,
    theme::{self, Token},
};
use lince_scene::{Pid, Text, Value};
use lince_wire::Wake;
use serde_json::{Value as Json, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

pub const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: "lynx",
    name: "Lynx",
    description: "A low-poly lynx that rests, explores and plays. Choose its habits or direct it through Geist.",
    size: [590., 590.],
    group: lince_workspace::model::StoreGroup::Sands,
};

const KEY: &str = "lynx.behavior";

struct Runtime {
    coat: Option<lince_components::lynx::Coat>,
    fade: Option<(Instant, u64)>,
    lynx: Lynx,
    palette: Palette,
    last: Option<Instant>,
}

impl Runtime {
    fn tick(&mut self, now: Instant) {
        if let Some(last) = self.last.replace(now) {
            self.lynx.advance(now.saturating_duration_since(last));
        } else {
            self.last = None;
        }
    }
}

struct Animal {
    state: Mutex<Runtime>,
    revision: AtomicU64,
}

#[derive(Default)]
struct Residents(RefCell<BTreeMap<ItemId, Weak<Handle>>>);

struct Handle {
    body: Arc<Animal>,
    identity: Pid,
    pid: Pid,
    window: bool,
    link: companion::Link,
    saved: RefCell<Text>,
    signal: Cell<Option<Signal<(Mode, bool)>>>,
    wake: RefCell<Option<Arc<Wake>>>,
}

pub(crate) enum Change {
    Configure(Rules),
    Act(Command),
}

pub(crate) fn ids(w: &World) -> Vec<ItemId> {
    w.ext::<Residents>()
        .map(|residents| {
            residents
                .0
                .borrow()
                .iter()
                .filter_map(|(id, h)| {
                    (h.strong_count() > 0 && w.items.contains_key(id) && !w.is_inert(*id))
                        .then_some(*id)
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn inspect(w: &World, item: ItemId) -> Option<Json> {
    let handle = find(w, item)?;
    let body = handle.body.state.lock().unwrap();
    let lynx = &body.lynx;
    let scene = lynx.scene();
    let age = body.last.map_or(0., |t| t.elapsed().as_secs_f64());
    let wait = lynx
        .decision_in()
        .map(|s| if lynx.paused() { s } else { (s - age).max(0.) });
    Some(json!({
        "rules":rules::encode(lynx.rules()),
        "companion":handle.link.inspect(),
        "motion":lynx.motion().name(),
        "queued":lynx.pending().map(|cmd|json!({"action":cmd.action.name(),"target":cmd.target,"object":cmd.object})),
        "contact":lynx.contact().map(Action::name),
        "paused":lynx.paused(),"visible":body.last.is_some(),"style":lynx.style(),
        "home":[0.,0.],"position":scene.position,"heading":scene.heading,
        "gaze":scene.gaze,"next_decision_seconds":wait,
        "objects":scene.objects.positions().iter().enumerate().map(|(i,point)|json!({
            "index":i,"position":point,"active":scene.active==Some(i as u8),
            "height":if scene.active==Some(i as u8){scene.lift}else{0.},
            "visible":scene.show_objects
        })).collect::<Vec<_>>(),
        "revision":handle.body.revision.load(Ordering::Acquire)
    }))
}

fn find(w: &World, item: ItemId) -> Option<Rc<Handle>> {
    w.ext::<Residents>()?.0.borrow().get(&item)?.upgrade()
}

pub(crate) fn review(
    w: &World,
    item: ItemId,
    op: &str,
    args: &Json,
) -> Result<(Change, String, u64), String> {
    let handle = find(w, item).ok_or("Choose a live Lynx placement")?;
    let state = handle.body.state.lock().unwrap();
    let change = rules::parse(op, args, &state.lynx)?;
    Ok((
        change,
        handle.identity.ulid(),
        handle.body.revision.load(Ordering::Acquire),
    ))
}

pub(crate) fn apply(w: &mut World, item: ItemId, change: Change) -> Result<(), String> {
    find(w, item)
        .ok_or("The lynx is no longer here")?
        .change(w, change)
        .map_err(str::to_owned)
}

pub(crate) fn describe() -> Json {
    rules::describe()
}

impl Handle {
    fn change(&self, w: &mut World, change: Change) -> Result<(), &'static str> {
        let mut state = self.body.state.lock().unwrap();
        state.tick(Instant::now());
        match change {
            Change::Configure(rules) => {
                state.lynx.configure(rules)?;
                *self.saved.borrow_mut() = rules::encode(rules).to_string().into();
            }
            Change::Act(cmd) => state.lynx.act(cmd)?,
        }
        let status = (state.lynx.rules().mode, state.lynx.paused());
        self.body.revision.fetch_add(1, Ordering::Release);
        drop(state);
        if let Some(wake) = &*self.wake.borrow() {
            wake.notify();
        }
        if let Some(signal) = self.signal.get() {
            w.set(signal, status);
        }
        Ok(())
    }

    fn click(&self, w: &mut World, choice: Choice) {
        let state = self.body.state.lock().unwrap();
        let mut rules = state.lynx.rules();
        let change = match choice {
            Choice::Preset(mode) => {
                rules.mode = mode;
                rules.pose = match mode {
                    Mode::Quiet => Posture::Sit,
                    Mode::Static | Mode::Directed => {
                        state.lynx.motion().posture().unwrap_or(rules.pose)
                    }
                    _ => Posture::Stand,
                };
                Change::Configure(rules)
            }
            Choice::Action(action) => {
                let action = match action {
                    Action::Pause if state.lynx.paused() => Action::Resume,
                    other => other,
                };
                if rules.mode == Mode::Static
                    && let Some(pose) = Posture::ALL.iter().find(|p| Action::from(**p) == action)
                {
                    rules.pose = *pose;
                    Change::Configure(rules)
                } else {
                    Change::Act(action.into())
                }
            }
        };
        drop(state);
        if let Err(reason) = self.change(w, change) {
            w.notices.push(reason.into());
        }
    }
}

#[derive(Clone, Copy)]
enum Choice {
    Preset(Mode),
    Action(Action),
}

fn build(w: &mut World, item: ItemId, root: NodeIdx, handle: &Rc<Handle>) {
    let dressed = handle.clone();
    lince_fiote_castle::session::iris::dress(w, item, move |_, mut coat, ms| {
        let mut state = dressed.body.state.lock().unwrap();
        if state.coat.is_none() && coat.is_none() {
            return;
        }
        state.fade = None;
        if ms > 0
            && let Some(new) = &mut coat
            && let Some(old) = state.coat.as_ref().filter(|old| old.side == new.side)
        {
            new.previous = Some((old.pixels.clone(), 0));
            state.fade = Some((Instant::now(), ms));
        }
        state.coat = coat;
        drop(state);
        dressed.body.revision.fetch_add(1, Ordering::Release);
        if let Some(wake) = &*dressed.wake.borrow() {
            wake.notify();
        }
    });
    let themed = handle.clone();
    w.effect(move |w| {
        let palette = lince_components::look::lynx_palette(w, Some(item));
        let mut state = themed.body.state.lock().unwrap();
        if state.palette != palette {
            state.palette = palette;
            themed.body.revision.fetch_add(1, Ordering::Release);
            drop(state);
            if let Some(wake) = &*themed.wake.borrow() {
                wake.notify();
            }
        }
    });
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .pad(look::CASTLE_PAD)
            .gap(look::CASTLE_GAP)
            .clip(),
        look::sand_visual(),
    );
    companion::header(w, frame, item, handle);
    let studio = if let Some(studio) = w.ext::<Studio>() {
        studio
    } else {
        let Ok(studio) = Studio::start() else {
            w.notices.push("Could not start the lynx renderer".into());
            return;
        };
        let studio = Rc::new(studio);
        w.set_ext(studio.clone());
        studio
    };
    let video = studio.video(handle.body.clone(),handle.window);
    *handle.wake.borrow_mut() = Some(studio.wake.clone());
    let state = handle.body.state.lock().unwrap();
    let status = w.signal((state.lynx.rules().mode, state.lynx.paused()));
    drop(state);
    handle.signal.set(Some(status));
    let old = handle.clone();
    w.on_cleanup(move |_| {
        old.signal.set(None);
        old.wake.borrow_mut().take();
        old.body.state.lock().unwrap().last = None;
    });
    let picture = w.media(
        frame,
        LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.)),
        if handle.window {
            Visual::NONE
        } else {
            Visual {
                fill: theme::mixed(Token::SandBackground, Token::SandInk, 6),
                radius: look::RADIUS,
                ..Visual::NONE
            }
        },
        &video,
        ImageFit::Contain,
    );
    let send = handle.clone();
    let send = Rc::new(move |w: &mut World, action| send.click(w, Choice::Action(action)));
    let resident = handle.clone();
    look::make_button(
        w,
        picture,
        Some("Open Xeno beside Lynx".into()),
        move |w| companion::open(w, item, &resident, false),
    );
    let turn = send.clone();
    w.rows.handlers.entry(picture).or_default().wheel = Some(Rc::new(move |w, _, [x, y]| {
        let by = if x.abs() > y.abs() { x } else { y };
        if by != 0. {
            turn(w, if by > 0. { Action::Right } else { Action::Left });
        }
    }));
    let keys = send.clone();
    look::on_key(w, picture, move |w, _, key, _| {
        let action = match key {
            keysym::LEFT => Action::Left,
            keysym::RIGHT => Action::Right,
            keysym::SPACE => Action::Pause,
            keysym::UP => Action::Jump,
            _ => return false,
        };
        keys(w, action);
        true
    });
    if handle.window {
        return;
    }
    let row = look::wrap_row(w, frame);
    for (mode, title, description) in [
        (
            Mode::Home,
            "Home",
            "Stay close to home and occasionally walk the perimeter",
        ),
        (Mode::Roam, "Roam", "Explore beyond the home perimeter"),
        (
            Mode::Quiet,
            "Quiet",
            "Alternate sitting and lying down, without walking or playing",
        ),
        (
            Mode::Static,
            "Static",
            "Hold one pose with animation off. Choose Stand, Sit or Lie down",
        ),
        (
            Mode::Directed,
            "Directed",
            "Wait for your commands or a Geist",
        ),
    ] {
        let h = handle.clone();
        let b = look::bound_button(
            w,
            row,
            title,
            move |w| {
                if w.get(status).0 == mode {
                    format!("✓ {title}").into()
                } else {
                    title.into()
                }
            },
            move |w| h.click(w, Choice::Preset(mode)),
        );
        look::tip(w, b, description, false);
    }
    let row = look::wrap_row(w, frame);
    let pause = send.clone();
    look::bound_button(
        w,
        row,
        "Pause or resume the lynx",
        move |w| {
            if w.get(status).1 {
                "Resume".into()
            } else {
                "Pause".into()
            }
        },
        move |w| pause(w, Action::Pause),
    );
    for controls in [
        &[
            ("Stand", "Stand", Action::Stand),
            ("Sit", "Sit", Action::Sit),
            ("Lie down", "Lie down", Action::Lie),
            ("Walk", "Walk", Action::Walk),
            ("Swat", "Swat", Action::Swat),
            ("Jump", "Jump", Action::Jump),
            ("Reach", "Reach up", Action::Reach),
        ][..],
        &[
            ("↶", "Turn left", Action::Left),
            ("↷", "Turn right", Action::Right),
            (
                "Style",
                "Cycle through White, Ghost and Black",
                Action::Style,
            ),
            ("Push", "Push with a paw", Action::Push),
            ("Pull", "Pull with a paw", Action::Pull),
            ("Mind +", "Move the ball away by mind", Action::MindPush),
            ("Mind −", "Draw the ball closer by mind", Action::MindPull),
            ("Sequence", "Play the sequence", Action::Play),
        ][..],
    ] {
        let group = if controls[0].2 == Action::Stand {
            row
        } else {
            look::wrap_row(w, frame)
        };
        for &(caption, name, action) in controls {
            let play = send.clone();
            let button = look::named_button(w, group, caption, name, move |w| play(w, action));
            look::tip(w, button, name, false);
        }
    }
}

pub fn declare(w: &mut World, item: ItemId, title: &str, settings: &[(Text, Value)], pid: Pid) {
    let residents = w.ext::<Residents>().unwrap_or_else(|| {
        let list = Rc::new(Residents::default());
        w.set_ext(list.clone());
        list
    });
    let profile = rules::restore(settings).unwrap_or_else(|why| {
        w.notices
            .push(format!("Using default lynx behavior. {why}").into());
        Rules::default()
    });
    let mut lynx = Lynx::new(profile, Pid::generate().0 as u32).expect("validated rules");
    if let Some((_, Value::Text(style))) = settings
        .iter()
        .find(|(key, _)| key.as_ref() == "lynx.style")
    {
        lynx.set_style(style);
    }
    let handle = Rc::new(Handle {
        body: Arc::new(Animal {
            state: Mutex::new(Runtime {
                coat: None,
                fade: None,
                lynx,
                last: None,
                palette: Palette::default(),
            }),
            revision: AtomicU64::new(0),
        }),
        identity: Pid::generate(),
        pid,
        window: settings
            .iter()
            .any(|(k, v)| k.as_ref() == "lynx.window" && matches!(v, Value::Bool(true))),
        link: companion::Link::new(w, item, settings),
        saved: RefCell::new(rules::encode(profile).to_string().into()),
        signal: Cell::new(None),
        wake: RefCell::new(None),
    });
    let mut list = residents.0.borrow_mut();
    list.retain(|_, h| h.strong_count() != 0);
    list.insert(item, Rc::downgrade(&handle));
    drop(list);
    let builder = handle.clone();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| build(w, item, root, &builder)),
    );
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            let mut settings = handle.link.saved();
            settings.extend([
                (KEY.into(), Value::Text(handle.saved.borrow().clone())),
                (
                    "lynx.style".into(),
                    Value::Text(handle.body.state.lock().unwrap().lynx.style().into()),
                ),
            ]);
            settings
        }),
    );
}
