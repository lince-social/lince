//! A game session lasts until Stop, restart or removal. Losing focus releases held keys.
use lince_content::{
    image::ImageFit,
    media::MediaSource,
    reactive::{RtExt, Signal},
    rows::{Action, NodeKind, Role, Semantics},
    style::{LayoutStyle, Sizing, Visual},
    world::{Builder, World},
};
use lince_controls::look;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
    sync::Arc,
};

pub trait Player {
    fn video(&self) -> &MediaSource;
    fn key(&self, down: bool, key: u8);
    fn pause(&self, paused: bool);
}
pub type Start = fn(&mut World, Signal<Arc<str>>) -> Result<Box<dyn Player>, String>;
fn key(symbol: u32) -> Option<u8> {
    Some(match symbol {
        0xff52 | 119 | 87 => 0xad,
        0xff54 | 115 | 83 => 0xaf,
        0xff51 => 0xac,
        0xff53 => 0xae,
        65 | 97 => b',',
        68 | 100 => b'.',
        0xffe3 | 0xffe4 => 0x9d,
        0xffe1 | 0xffe2 => 0xb6,
        0xffe9 | 0xffea => 0xb8,
        32 => b' ',
        0xff0d => 13,
        0xff1b => 27,
        49..=55 => symbol as u8,
        89 | 121 => b'y',
        78 | 110 => b'n',
        0xff08 => 127,
        _ => return None,
    })
}
pub struct Game {
    player: RefCell<Option<Box<dyn Player>>>,
    held: RefCell<BTreeSet<u32>>,
    paused: Cell<bool>,
    changed: Signal<()>,
    status: Signal<Arc<str>>,
    start: Start,
    credits: &'static [(&'static str, &'static str, &'static str)],
}
impl Game {
    pub fn new(
        w: &mut World,
        start: Start,
        credits: &'static [(&'static str, &'static str, &'static str)],
    ) -> Rc<Self> {
        Rc::new(Self {
            player: Default::default(),
            held: Default::default(),
            paused: Cell::new(false),
            changed: w.signal(()),
            status: w.signal("Start a local game".into()),
            start,
            credits,
        })
    }
    fn release(&self) {
        let held = std::mem::take(&mut *self.held.borrow_mut());
        if let Some(player) = &*self.player.borrow() {
            for k in held.into_iter().filter_map(key) {
                player.key(false, k);
            }
        }
    }
    pub fn builder(self: &Rc<Self>) -> Builder {
        let state = self.clone();
        Rc::new(move |w, item, root| {
            let frame = crate::parts::sand_frame(w, root, "Freedoom");
            let row = crate::parts::row(w, frame);
            let c = state.clone();
            crate::parts::button(w, row, "Start / restart", false, move |w| {
                c.release();
                c.player.take();
                c.paused.set(false);
                match (c.start)(w, c.status) {
                    Ok(player) => {
                        c.player.replace(Some(player));
                        w.set(c.status, "Starting Freedoom…".into());
                    }
                    Err(e) => w.set(c.status, e.into()),
                }
                w.notify(c.changed.id);
            });
            let c = state.clone();
            crate::parts::button(w, row, "Pause / resume", false, move |w| {
                if c.player.borrow().is_none() {
                    return;
                }
                c.release();
                let paused = !c.paused.get();
                c.paused.set(paused);
                if let Some(player) = &*c.player.borrow() {
                    player.pause(paused);
                }
                w.set(c.status, if paused { "Paused" } else { "Playing" }.into());
            });
            let c = state.clone();
            crate::parts::button(w, row, "Stop", false, move |w| {
                c.release();
                c.player.take();
                w.set(c.status, "Stopped".into());
                w.notify(c.changed.id);
            });
            let licences = crate::parts::credits_button(w, row);
            let holder = w.node(
                frame,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.)),
                Visual::NONE,
            );
            let root = holder;
            let c = state.clone();
            w.effect(move |w| {
                w.get(c.changed);
                let padding =
                    lince_controls::theme::number(w, lince_controls::theme::Token::Padding) * 10.
                        / 8.;
                let width = (w.item_size(item)[0] - 2. * padding).max(16.);
                let layout = LayoutStyle::default().fixed(width, width / 1.6);
                let screen = if let Some(player) = &*c.player.borrow() {
                    w.media(
                        root,
                        layout,
                        Visual::NONE,
                        player.video(),
                        ImageFit::Contain,
                    )
                } else {
                    w.node(
                        root,
                        NodeKind::Box,
                        layout,
                        Visual {
                            fill: 0xff000000,
                            ..Visual::NONE
                        },
                    )
                };
                w.semantics(
                    screen,
                    Semantics {
                        role: Role::Image,
                        name: Some("Freedoom game screen".into()),
                        ..Default::default()
                    },
                );
                look::tip(
                    w,
                    screen,
                    "Click the game to play. Escape opens its menu. Tab leaves the game.",
                    false,
                );
                let h = w.rows.handlers.entry(screen).or_default();
                h.focusable = true;
                h.click = Some(Action::Fn(Rc::new(|w, n| w.set_focus(Some(n)))));
                let p = c.clone();
                h.key = Some(Rc::new(move |_, _, symbol, repeat| {
                    let Some(k) = key(symbol) else { return false };
                    if p.paused.get() {
                        return false;
                    }
                    let binding = p.player.borrow();
                    let Some(player) = binding.as_ref() else {
                        return false;
                    };
                    if !repeat && p.held.borrow_mut().insert(symbol) {
                        player.key(true, k);
                    }
                    true
                }));
                let p = c.clone();
                h.key_release = Some(Rc::new(move |_, _, symbol| {
                    let removed = p.held.borrow_mut().remove(&symbol);
                    if let Some(k) = key(symbol)
                        && removed
                        && !p.held.borrow().iter().any(|&s| key(s) == Some(k))
                        && let Some(player) = p.player.borrow().as_ref()
                    {
                        player.key(false, k);
                    }
                }));
                w.hit_dirty.insert(item);
                let p = c.clone();
                w.effect(move |w| {
                    if w.focus_tracked() != Some(screen) {
                        p.release();
                    }
                });
                let p = c.clone();
                w.on_cleanup(move |_| p.release());
            });
            look::paragraph(
                w,
                frame,
                look::STATUS,
                look::INK,
                "Arrows / WASD: move · Ctrl: fire · Space: use · Shift: run\nEnter: choose · Escape: menu · Tab: release focus · No sound",
            );
            let status = state.status;
            let n = w.bound_label(
                frame,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::STATUS, look::INK),
                move |w| w.get(status),
            );
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    name: Some("Freedoom".into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
            crate::parts::credits_area(w, frame, licences, state.credits);
        })
    }
}
