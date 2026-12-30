mod art;
mod commons;
mod desk;
mod matter;
mod motion;
mod showoff;
mod studio;
mod village;

use crate::store::{self, ComponentKinds, Entry};
use art::*;
use lince_content::{
    image::ImageFit,
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::World,
};
use lince_controls::{
    look,
    slider::{self, SliderDef},
};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{rc::Rc, sync::Arc};

pub(crate) const ENTRY: Entry = Entry {
    kind: "laboratory.practice",
    name: "Practice bench",
    description: "Explore a private, editable example with measured results and its own notebook.",
    size: [1010., 710.],
    group: StoreGroup::Castles,
};
pub(crate) const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "practice.seeded",
    seed_ops: |_, _| Vec::new(),
};

trait Lesson: Clone + Default + PartialEq + Serialize + DeserializeOwned + 'static {
    const NAME: &'static str;
    const TABS: &'static [&'static str];
    fn show(&self, ui: &mut Screen<Self>);
    fn cue(&self, _previous: &Self, _page: usize) -> bool {
        false
    }
    fn clock(&self, _page: usize) -> Option<Clock> {
        None
    }
    fn seek(&mut self, _page: usize, _tick: u16) {}
}
#[derive(Clone, Copy, PartialEq)]
struct Clock {
    label: &'static str,
    first: u16,
    last: u16,
    tick: u16,
    ms: u64,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Visit<T> {
    page: usize,
    model: T,
}
#[derive(Clone, PartialEq)]
struct History<T> {
    now: Visit<T>,
    past: Vec<Visit<T>>,
    future: Vec<Visit<T>>,
}
impl<T: Lesson> History<T> {
    fn commit(&mut self, mut next: Visit<T>) {
        next.page = next.page.min(T::TABS.len() - 1);
        if next == self.now {
            return;
        }
        if self.past.len() >= 64 {
            self.past.remove(0);
        }
        self.past.push(std::mem::replace(&mut self.now, next));
        self.future.clear();
    }
    fn travel(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.future, &mut self.past)
        } else {
            (&mut self.past, &mut self.future)
        };
        if let Some(v) = from.pop() {
            to.push(std::mem::replace(&mut self.now, v));
        }
    }
}
struct Session<T> {
    history: Signal<History<T>>,
    playing: Signal<bool>,
}
impl<T> Copy for Session<T> {}
impl<T> Clone for Session<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: Lesson> Session<T> {
    fn edit(self, w: &mut World, f: impl FnOnce(&mut Visit<T>)) {
        w.set(self.playing, false);
        if let Some(mut h) = w.peek(self.history) {
            let mut next = h.now.clone();
            f(&mut next);
            if h.now != next {
                if next.model.cue(&h.now.model, next.page) {
                    chime(w);
                }
                h.commit(next);
                w.set(self.history, h);
            }
        }
    }
    fn seek(self, w: &mut World, page: usize, tick: u16) {
        if let Some(mut h) = w.peek(self.history)
            && h.now.page == page
        {
            let previous = h.now.model.clone();
            h.now.model.seek(page, tick);
            if w.peek(self.playing) == Some(true) && h.now.model.cue(&previous, page) {
                chime(w);
            }
            w.set(self.history, h);
        }
    }
}
fn value<'a>(settings: &'a [(Text, Value)], key: &str) -> &'a str {
    settings
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(t) if &**k == key => Some(&**t),
            _ => None,
        })
        .unwrap_or("")
}
fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    if kind != ENTRY.kind {
        return false;
    }
    match value(settings, "practice.lesson") {
        "Village" => bind::<village::House>(w, item, title, settings, pid),
        "Matter" => bind::<matter::Sample>(w, item, title, settings, pid),
        "Motion" => bind::<motion::Clip>(w, item, title, settings, pid),
        "Studio" => bind::<studio::Builder>(w, item, title, settings, pid),
        "Desk" => bind::<desk::Desk>(w, item, title, settings, pid),
        "Showoff" => bind::<showoff::Tour>(w, item, title, settings, pid),
        _ => bind::<commons::Order>(w, item, title, settings, pid),
    }
    true
}
fn bind<T: Lesson>(w: &mut World, item: ItemId, title: &str, settings: &[(Text, Value)], pid: Pid) {
    let inputs: Arc<str> = value(settings, "practice.inputs").into();
    let initial = Visit {
        page: 0,
        model: serde_json::from_str(&inputs).unwrap_or_default(),
    };
    let now = serde_json::from_str::<Visit<T>>(value(settings, "practice.progress"))
        .ok()
        .filter(|v| v.page < T::TABS.len())
        .unwrap_or_else(|| initial.clone());
    let scope = w.kept_scope(item);
    let history = w.within(scope, |w| {
        w.signal(History {
            now,
            past: vec![],
            future: vec![],
        })
    });
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w, _| {
            let Some(h) = w.peek(history) else {
                return vec![];
            };
            vec![
                ("practice.lesson".into(), Value::Text(T::NAME.into())),
                ("practice.inputs".into(), Value::Text(inputs.clone())),
                (
                    "practice.progress".into(),
                    Value::Text(serde_json::to_string(&h.now).unwrap_or_default().into()),
                ),
            ]
        }),
    );
    w.add_item(
        item,
        title,
        Rc::new(move |w, item, root| {
            if w.is_inert(item) {
                look::heading(w, root, T::NAME);
                return;
            }
            mount(w, item, root, history, initial.clone());
        }),
    );
}

fn mount<T: Lesson>(
    w: &mut World,
    item: ItemId,
    root: NodeIdx,
    history: Signal<History<T>>,
    initial: Visit<T>,
) {
    let s = Session {
        history,
        playing: w.signal(false),
    };
    let panel = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .pad(14.)
            .gap(12.)
            .clip(),
        look::panel_visual(),
    );
    let head = look::wrap_row(w, panel);
    let title = look::heading(w, head, T::NAME);
    w.rows.handlers.entry(title).or_default().drag = true;
    let page = w.memo(move |w| w.get(history).now.page);
    for (i, &name) in T::TABS.iter().enumerate() {
        let tab = look::button(w, head, name, move |w| {
            w.set(s.playing, false);
            if let Some(mut h) = w.peek(history) {
                h.now.page = i;
                w.set(history, h);
            }
        });
        look::bind_button_selection(w, tab, move |w| w.read(page) == i);
    }
    for (label, redo) in [("Undo", false), ("Redo", true)] {
        let btn = look::button(w, head, label, move |w| {
            w.set(s.playing, false);
            if let Some(mut h) = w.peek(history) {
                h.travel(redo);
                w.set(history, h);
            }
        });
        look::bind_action_style(w, btn, look::ActionStyle::Normal, move |w| {
            let h = w.get(history);
            if redo {
                h.future.is_empty()
            } else {
                h.past.is_empty()
            }
        });
    }
    look::button(w, head, "Reset", move |w| {
        s.edit(w, |v| *v = initial.clone())
    });
    let body = w.node(
        panel,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(14.),
        Visual::NONE,
    );
    let left = scroll(w, body, 0.346);
    let right = scroll(w, body, 0.654);
    let lower = look::column(w, panel, 4.);
    let note = w.signal(Arc::<str>::from(""));
    let image = w.image_canvas(SIZE);
    let view = w.memo(move |w| w.get(history).now);
    w.effect(move |w| {
        let v = w.read(view);
        w.untrack(|w| {
            let row = look::wrap_row(w, left);
            let mut ui = Screen {
                w,
                s,
                item,
                page: v.page,
                left,
                right,
                row,
                note,
                image,
            };
            v.model.show(&mut ui);
            look::value_label(
                w,
                left,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::SMALL,
                look::MUTED,
                "Practice tools",
                move |w| w.get(note),
            );
        });
    });
    let clock = w.memo(move |w| {
        let v = w.read(view);
        v.model.clock(v.page)
    });
    let bounds = w.memo(move |w| {
        w.read(clock)
            .map(|c| (w.read(page), c.first, c.last, c.label))
    });
    w.effect(move |w| {
        let Some((p, first, last, label)) = w.read(bounds) else {
            return;
        };
        w.untrack(|w| {
            let r = look::wrap_row(w, lower);
            look::button(w, r, "Play", move |w| {
                if let Some(c) = w.read(clock)
                    && c.tick >= last
                {
                    s.seek(w, p, first);
                }
                w.set(s.playing, true);
            });
            look::button(w, r, "Pause", move |w| w.set(s.playing, false));
            for (label, n) in [
                ("First", -65535),
                ("Previous", -1),
                ("Step", 1),
                ("End", 65535),
            ] {
                look::button(w, r, label, move |w| {
                    w.set(s.playing, false);
                    if let Some(c) = w.read(clock) {
                        s.seek(
                            w,
                            p,
                            (c.tick as i32 + n).clamp(first as i32, last as i32) as u16,
                        );
                    }
                });
            }
            let tick = w.read(clock).map_or(first, |c| c.tick);
            let spot = w.signal(tick as f64);
            let _ = slider::slider(
                w,
                lower,
                label,
                SliderDef::new(first.into(), last.into(), 1., 0, ""),
                spot,
            );
            w.effect(move |w| {
                if let Some(c) = w.read(clock) {
                    w.set(spot, c.tick as f64);
                }
            });
            w.effect(move |w| {
                let tick = w.get(spot) as u16;
                if let Some(c) = w.untrack(|w| w.read(clock))
                    && c.tick != tick
                {
                    w.set(s.playing, false);
                    s.seek(w, p, tick);
                }
            });
        });
    });
    w.effect(move |w| {
        if !w.get(s.playing) {
            return;
        }
        let Some(c) = w.read(clock) else { return };
        if c.tick >= c.last {
            w.set(s.playing, false);
            return;
        }
        let p = w.read(page);
        let timer = w.after(c.ms * 1_000_000, move |w| s.seek(w, p, c.tick + 1));
        w.on_cleanup(move |w| w.cancel_timer(timer));
    });
}
fn scroll(w: &mut World, parent: NodeIdx, weight: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(weight))
            .h(Sizing::Fill(1.))
            .gap(9.)
            .pad(4.)
            .scroll_y(),
        Visual::NONE,
    )
}

struct Screen<'a, T> {
    w: &'a mut World,
    s: Session<T>,
    item: ItemId,
    page: usize,
    left: NodeIdx,
    right: NodeIdx,
    row: NodeIdx,
    note: Signal<Arc<str>>,
    image: lince_content::image::ImageKey,
}
impl<T: Lesson> Screen<'_, T> {
    fn group(&mut self, title: &str) {
        look::heading(self.w, self.left, title);
        self.row = look::wrap_row(self.w, self.left);
    }
    fn hint(&mut self, text: &str) {
        look::paragraph(self.w, self.left, look::BODY, look::INK, text);
        self.row = look::wrap_row(self.w, self.left);
    }
    fn button(&mut self, label: &str, f: impl Fn(&mut T) + 'static) {
        let s = self.s;
        look::button(self.w, self.row, label, move |w| {
            s.edit(w, |v| f(&mut v.model))
        });
    }
    fn go(&mut self, label: &str, dest: usize, f: impl Fn(&mut T) + 'static) {
        let s = self.s;
        look::button(self.w, self.row, label, move |w| {
            s.edit(w, |v| {
                v.page = dest;
                f(&mut v.model)
            })
        });
    }
    fn input(
        &mut self,
        name: &str,
        initial: &str,
        button: &str,
        apply: impl Fn(&mut T, String) + 'static,
    ) {
        let field = look::input(
            self.w,
            self.left,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            name,
            initial,
            80,
        );
        let s = self.s;
        self.row = look::wrap_row(self.w, self.left);
        look::button(self.w, self.row, button, move |w| {
            let typed = look::field_text(w, field);
            s.edit(w, |v| apply(&mut v.model, typed.to_string()));
        });
    }
    fn tool(&mut self, name: &str) {
        if let Some(&entry) = store::KINDS
            .iter()
            .find(|e| e.name == name || e.kind == name)
        {
            let (item, note) = (self.item, self.note);
            let name = entry.name;
            look::button(self.w, self.row, name, move |w| {
                let child = store::native_item(&entry);
                let text = if store::add_beside(w, child, item) {
                    format!("Added {}. Zoom out to see both.", entry.name)
                } else {
                    "There is no room here.".into()
                };
                w.set(note, text.into());
            });
        }
    }
    fn preset(&mut self, name: &str) {
        if let Some(host) = self.w.ext::<lince_component_hosts::WorkspacePresets>() {
            (host.0)(
                self.w,
                self.left,
                &format!("{}.sandbox", name.to_lowercase()),
            );
        }
    }
    fn chart(&mut self, title: &str, art: Art, label: &str, summary: String, caption: &str) {
        look::heading(self.w, self.right, title);
        self.w.image(
            self.right,
            LayoutStyle::default()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fixed(SIZE[1] as f32)),
            Visual::NONE,
            self.image,
            ImageFit::Contain,
        );
        self.w.set_image_pixels(self.image, SIZE, art.finish());
        let text: Arc<str> = summary.into();
        look::value_label(
            self.w,
            self.right,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            look::LEAD,
            look::INK,
            label,
            move |_| text.clone(),
        );
        look::paragraph(self.w, self.right, look::BODY, look::MUTED, caption);
    }
}

fn chime(w: &mut World) {
    let samples = (0..5760)
        .map(|i| {
            let t = i as f32 / 48000.;
            (std::f32::consts::TAU * 760. * t).sin() * (-38. * t).exp()
        })
        .collect::<Vec<_>>();
    let cue = lince_component_hosts::Cue {
        samples: samples.into(),
        rate: 48000,
        gain: 0.18,
    };
    let _ = lince_component_hosts::SoundCue::play(w, &cue);
}
