//! Choosing the recordings an Area plays at its boundary.
use crate::practice::{self, PlaybackStarted, Ticket};
use crate::{Library, Request, request};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, Role, Semantics},
    runs::RunState,
    style::{LayoutStyle, Sizing},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use std::{rc::Rc, sync::Arc};

#[derive(Clone, PartialEq)]
pub struct Sounds {
    pub enabled: bool,
    pub enter: Arc<str>,
    pub leave: Arc<str>,
    pub gain: f32,
}
impl Default for Sounds {
    fn default() -> Self {
        Self {
            enabled: false,
            enter: "".into(),
            leave: "".into(),
            gain: 0.7,
        }
    }
}

pub fn controls(w: &mut World, parent: NodeIdx, item: ItemId, state: Signal<Sounds>) {
    let paths: Signal<Vec<String>> = w.signal(Vec::new());
    let note: Signal<Arc<str>> = w.signal("".into());
    let refresh = Rc::new(move |w: &mut World| {
        let id = request(w, item, Request::Library);
        w.on_run_end(id, move |w, end| {
            if w.rt.signal_alive(paths.id) {
                if let Some(list) = end.reply().and_then(|r| r.get::<Library>()) {
                    w.set(paths, list.paths.clone());
                }
                if let RunState::Failed(e) = end {
                    w.set(note, e.clone());
                }
            }
            w.forget_run(id);
        });
    });
    (refresh)(w);
    look::label(w, parent, look::SECTION, look::INK, "Sound on crossing");
    castle_button(
        w,
        parent,
        "Enable sound area",
        move |w| {
            if w.get(state).enabled {
                "Disable sound area"
            } else {
                "Enable sound area"
            }
            .into()
        },
        move |w| {
            let mut sounds = w.get(state);
            let enable = !sounds.enabled;
            if enable && !w.operation_allowed(practice::ENABLE) {
                return;
            }
            sounds.enabled = enable;
            w.set(state, sounds);
            if enable && let Some(ticket) = Ticket::for_item(w, item) {
                ticket.report(w, practice::ENABLE);
            }
        },
    );
    look::keyed(
        w,
        parent,
        move |w| {
            if w.get(state).enabled {
                vec![()]
            } else {
                Vec::new()
            }
        },
        move |w, parent, _: &()| {
            let on = look::stack(w, parent);
            sounds(w, on, item, state, paths, note);
            let refresh = refresh.clone();
            castle_button(
                w,
                on,
                "Refresh recordings",
                |_| "Refresh recordings".into(),
                move |w| refresh(w),
            );
            let line = w.bound_label(
                on,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::STATUS, look::INK),
                move |w| w.get(note),
            );
            w.semantics(
                line,
                Semantics {
                    role: Role::Label,
                    name: Some("Boundary sound status".into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
            on
        },
    );
}

/// The old Castle button (`castle_feed::button`): padding 8 × 4, at least 30 high, the 14 px
/// label from its left; its label kept current by `label`, its accessible name `name`.
fn castle_button(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.bound_label(
        parent,
        LayoutStyle::default()
            .pad_xy(look::BUTTON_PAD[0], 4.)
            .min_h(look::BUTTON_MIN_H),
        look::text(look::BODY, look::INK),
        label,
    );
    w.set_visual(b, look::button_visual());
    look::make_button(w, b, Some(name.into()), f);
    b
}

/// What an enabled sound area offers: the paths for entering and leaving, and the volume.
fn sounds(
    w: &mut World,
    parent: NodeIdx,
    item: ItemId,
    state: Signal<Sounds>,
    paths: Signal<Vec<String>>,
    note: Signal<Arc<str>>,
) {
    look::label(
        w,
        parent,
        look::STATUS,
        look::INK,
        "Choose a recording path. Empty means silent.",
    );
    for enter in [true, false] {
        let title = if enter { "On enter" } else { "On leave" };
        look::label(w, parent, look::BODY, look::INK, title);
        let now = {
            let s = w.get(state);
            if enter { s.enter } else { s.leave }
        };
        let field = w.field(
            parent,
            LayoutStyle::default().w(Sizing::Fill(1.)).pad(6.),
            look::field_visual(),
            look::text(look::INPUT, look::INK),
            lince_content::world::FieldBinding::Local,
            false,
        );
        w.semantics(
            field,
            Semantics {
                role: Role::TextInput,
                name: Some(title.into()),
                ..Default::default()
            },
        );
        if let Some(fs) = w.fields.get_mut(&field) {
            fs.field.max_chars = 180;
        }
        if !now.is_empty() {
            w.set_field_text(field, &now);
        }
        w.effect(move |w| {
            let s = w.get(state);
            let path = if enter { s.enter } else { s.leave };
            w.untrack(|w| {
                if w.focus_tracked() != Some(field)
                    && w.field_text(field).is_some_and(|t| t != &*path)
                {
                    w.set_field_text(field, &path);
                }
            });
        });
        let assign = Rc::new(move |w: &mut World, chosen: Arc<str>| {
            if !w.operation_allowed(practice::ASSIGN) {
                return;
            }
            let mut s = w.get(state);
            if (if enter { &s.enter } else { &s.leave }) == &chosen {
                return;
            }
            if enter {
                s.enter = chosen.clone();
            } else {
                s.leave = chosen.clone();
            }
            w.set(state, s);
            if enter
                && chosen.as_ref() == practice::SAMPLE
                && let Some(ticket) = Ticket::for_item(w, item)
            {
                ticket.report(w, practice::ASSIGN);
            }
        });
        let typed = assign.clone();
        w.effect(move |w| {
            let Some(text) = w.field_value(field).map(|(t, _)| t.trim().to_string()) else {
                return;
            };
            if !text.is_empty() && !w.get(paths).iter().any(|p| *p == text) {
                return;
            }
            w.untrack(|w| {
                let s = w.get(state);
                if *(if enter { s.enter } else { s.leave }) != *text {
                    typed(w, text.into());
                }
            });
        });
        let list = look::column(w, parent, 6.);
        look::keyed(
            w,
            list,
            move |w| {
                let q = w
                    .field_value(field)
                    .map(|(t, _)| t.trim().to_ascii_lowercase())
                    .unwrap_or_default();
                let found: Vec<Option<String>> = w
                    .get(paths)
                    .into_iter()
                    .filter(|p| p.to_ascii_lowercase().contains(&q))
                    .take(8)
                    .map(Some)
                    .collect();
                if found.is_empty() { vec![None] } else { found }
            },
            move |w, list, path: &Option<String>| {
                let Some(path) = path else {
                    return look::paragraph(
                        w,
                        list,
                        look::STATUS,
                        look::INK,
                        "Record a take in Recorder Castle, or refresh the recordings list.",
                    );
                };
                let chosen = Arc::<str>::from(path.as_str());
                let shown = chosen.clone();
                let assign = assign.clone();
                castle_button(
                    w,
                    list,
                    &format!(
                        "Assign {} sound · {path}",
                        if enter { "enter" } else { "leave" }
                    ),
                    move |_| shown.clone(),
                    move |w| assign(w, chosen.clone()),
                )
            },
        );
        let row = w.node(
            parent,
            lince_content::rows::NodeKind::Box,
            LayoutStyle::wrap().w(Sizing::Fill(1.)).gaps(6., 6.).align(
                lince_content::style::Align::Start,
                lince_content::style::Align::Centre,
            ),
            lince_content::style::Visual::NONE,
        );
        let preview = castle_button(
            w,
            row,
            "Preview",
            |_| "Preview".into(),
            move |w| {
                let s = w.get(state);
                let path = if enter { s.enter } else { s.leave };
                if !path.is_empty() && w.operation_allowed(practice::PREVIEW) {
                    let ticket = (enter && path.as_ref() == practice::SAMPLE)
                        .then(|| Ticket::for_item(w, item))
                        .flatten();
                    play(w, item, &path, s.gain, note, ticket);
                }
            },
        );
        w.semantics(
            preview,
            Semantics {
                role: Role::Button,
                name: Some(
                    if enter {
                        "Preview enter sound"
                    } else {
                        "Preview leave sound"
                    }
                    .into(),
                ),
                ..Default::default()
            },
        );
        let clear = castle_button(
            w,
            row,
            "Clear",
            |_| "Clear".into(),
            move |w| {
                let mut s = w.get(state);
                if enter {
                    s.enter = "".into()
                } else {
                    s.leave = "".into()
                }
                w.set(state, s);
            },
        );
        w.semantics(
            clear,
            Semantics {
                role: Role::Button,
                name: Some(
                    if enter {
                        "Clear enter sound"
                    } else {
                        "Clear leave sound"
                    }
                    .into(),
                ),
                ..Default::default()
            },
        );
    }
    let gain = f64::from(w.get(state).gain);
    let volume = w.signal(gain);
    w.effect(move |w| {
        let v = (w.get(volume) as f32).clamp(0., 1.);
        w.untrack(|w| {
            let mut s = w.get(state);
            if s.gain.to_bits() != v.to_bits() {
                s.gain = v;
                w.set(state, s);
            }
        });
    });
    lince_controls::slider::slider(
        w,
        parent,
        "Sound volume",
        lince_controls::slider::SliderDef::new(0., 1., 0.01, 2, ""),
        volume,
    );
}

pub fn preview(w: &mut World, item: ItemId, path: &str, gain: f32, note: Signal<Arc<str>>) {
    play(w, item, path, gain, note, None);
}
fn play(
    w: &mut World,
    item: ItemId,
    path: &str,
    gain: f32,
    note: Signal<Arc<str>>,
    ticket: Option<Ticket>,
) {
    let id = request(
        w,
        item,
        Request::Preview {
            path: path.to_owned(),
            gain,
            effects: None,
        },
    );
    let reported = Rc::new(std::cell::Cell::new(false));
    let observer = ticket.clone().map(|ticket| {
        let reported = reported.clone();
        w.scope(|w| {
            w.effect(move |w| {
                let playing = w
                    .run_state(id)
                    .and_then(|s| s.progress()?.partial.clone())
                    .is_some_and(|r| r.get::<PlaybackStarted>().is_some());
                if playing && !reported.replace(true) {
                    w.untrack(|w| ticket.report(w, practice::PREVIEW));
                }
            })
        })
        .0
    });
    w.on_run_end(id, move |w, end| {
        if let Some(scope) = observer
            && w.rt.scope_alive(scope)
        {
            w.dispose(scope);
        }
        if !reported.get()
            && matches!(end,RunState::Done(Some(r)) if r.get::<PlaybackStarted>().is_some())
            && let Some(ticket) = ticket
        {
            ticket.report(w, practice::PREVIEW);
        }
        if let RunState::Failed(e) = end
            && w.rt.signal_alive(note.id)
        {
            w.set(note, e.clone());
        }
        w.forget_run(id);
    });
}
