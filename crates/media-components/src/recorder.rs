use crate::practice::{self, PlaybackStarted, PlaybackStopped, Ticket};
use crate::{
    Finish, Library, Request,
    dsp::{Distortion, Effects},
    request,
};
use lince_content::{
    bus::MutationId,
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    runs::RunState,
    style::{LayoutStyle, Sizing},
    vocab::ItemId,
    world::{Builder, World},
};
use lince_controls::look;
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
};

/// The old text editor's text size (the take's name, the search).
const EDITOR: f32 = 22.0;
const READY: &str = "Ready · saves in Lince/recordings · up to 120 seconds";

/// A wrapping row of the old Recorder: 6 between controls and between lines.
fn row6(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        lince_content::rows::NodeKind::Box,
        LayoutStyle::wrap().w(Sizing::Fill(1.)).gaps(6., 6.).align(
            lince_content::style::Align::Start,
            lince_content::style::Align::Centre,
        ),
        lince_content::style::Visual::NONE,
    )
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub name: String,
    pub selected: String,
    pub effects: BTreeMap<String, Effects>,
}

pub struct Panel {
    item: ItemId,
    pub settings: Signal<Settings>,
    paths: Signal<Arc<[String]>>,
    status: Signal<Arc<str>>,
    recording: Signal<Option<MutationId>>,
    playing: Signal<Option<MutationId>>,
    practice_play: RefCell<Option<(MutationId, Ticket)>>,
    acknowledged: Cell<Option<MutationId>>,
    stop_requested: Cell<Option<MutationId>>,
}

impl Panel {
    pub fn new(w: &mut World, item: ItemId, mut saved: Settings) -> Rc<Self> {
        saved.name = saved.name.chars().take(180).collect();
        saved.effects.retain(|k, v| k.len() <= 200 && v.valid());
        let panel = Rc::new(Self {
            item,
            settings: w.signal(saved),
            paths: w.signal(Arc::from([])),
            status: w.signal(READY.into()),
            recording: w.signal(None),
            playing: w.signal(None),
            practice_play: Default::default(),
            acknowledged: Cell::new(None),
            stop_requested: Cell::new(None),
        });
        let p = panel.clone();
        w.effect(move |w| {
            if let Some(id) = w.get(p.playing)
                && w.run_state(id)
                    .and_then(|s| s.progress()?.partial.clone())
                    .is_some_and(|r| r.get::<PlaybackStarted>().is_some())
            {
                w.untrack(|w| p.started(w, id));
            }
        });
        panel.send(w, Request::Library);
        panel
    }

    fn revise(&self, w: &mut World, edit: impl FnOnce(&mut Settings)) {
        let mut settings = w.get(self.settings);
        edit(&mut settings);
        w.set(self.settings, settings);
    }

    fn effect(&self, w: &mut World, edit: impl FnOnce(&mut Effects)) {
        self.revise(w, |s| {
            if !s.selected.is_empty() {
                edit(s.effects.entry(s.selected.clone()).or_default());
            }
        });
    }

    fn started(&self, w: &mut World, id: MutationId) {
        if self.acknowledged.get() == Some(id) {
            return;
        }
        if let Some((current, ticket)) = self.practice_play.borrow().as_ref()
            && *current == id
        {
            self.acknowledged.set(Some(id));
            ticket.report(w, practice::PLAY);
        }
    }

    fn send(self: &Rc<Self>, w: &mut World, op: Request) {
        let recording = matches!(op, Request::Record { .. });
        let playing = matches!(op, Request::Preview { .. });
        if playing && !w.operation_allowed(practice::PLAY) {
            return;
        }
        let sample = matches!(&op,Request::Preview{path,effects:None,..} if path==practice::SAMPLE);
        if recording && w.get(self.recording).is_some() {
            return;
        }
        if playing && let Some(id) = w.get(self.playing) {
            w.forget_run(id);
        }
        let id = request(w, self.item, op);
        if recording {
            w.set(self.recording, Some(id));
        }
        if playing {
            self.practice_play.replace(if sample {
                Ticket::for_item(w, self.item).map(|t| (id, t))
            } else {
                None
            });
            self.stop_requested.set(None);
            w.set(self.playing, Some(id));
            w.set(self.status, "Playing recording".into());
        }
        let panel = self.clone();
        w.on_run_end(id, move |w, state| {
            if recording { w.set(panel.recording, None); }
            if playing {
                if w.peek(panel.playing)!=Some(Some(id)) {w.forget_run(id);return;}
                if state.reply().is_some_and(|r|r.get::<PlaybackStarted>().is_some()) && matches!(state,RunState::Done(_)) {
                    panel.started(w,id);
                }
                if matches!(state,RunState::Done(Some(reply)) if reply.get::<PlaybackStopped>().is_some())
                    && panel.stop_requested.get()==Some(id)
                    && let Some((current,ticket))=panel.practice_play.borrow().as_ref() && *current==id {
                    ticket.report(w,practice::STOP);
                }
                panel.practice_play.take();panel.stop_requested.set(None);w.set(panel.playing,None);
            }
            if let Some(list) = state.reply().and_then(|r| r.get::<Library>()) {
                w.set(panel.paths, Arc::from(list.paths.as_slice()));
                if let Some(selected) = &list.selected {
                    panel.revise(w, |s| s.selected.clone_from(selected));
                }
                if w.get(panel.status).as_ref() != READY || list.message != "Recordings refreshed" {
                    w.set(panel.status, list.message.as_str().into());
                }
            } else {
                let message = match state {
                    RunState::Failed(e) => e.clone(),
                    RunState::Stopped(_) => "Stopped".into(),
                    RunState::Done(Some(reply)) if reply.get::<PlaybackStopped>().is_some() => "Stopped".into(),
                    _ => "Playback finished".into(),
                };
                w.set(panel.status, message);
            }
            w.forget_run(id);
        });
    }

    fn controls(self: &Rc<Self>, w: &mut World, root: NodeIdx) {
        let parent = w.node(
            root,
            lince_content::rows::NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(14.)
                .gap(8.)
                .clip(),
            look::castle_visual(),
        );
        look::block_input(w, parent);
        w.part_key(parent, "geist-authority");
        let panel = self.clone();
        crate::mounted::register(w, self.item, "recorder", move |w, op:&Request, apply| {
            let saved = w.peek(panel.settings).ok_or("Recorder closed")?;
            let recording = w.peek(panel.recording).flatten();
            let playing = w.peek(panel.playing).flatten();
            match op {
                Request::Library => {}
                Request::Record { .. } if recording.is_none() => {}
                Request::Preview { path, .. } | Request::Apply { path, .. }
                    if *path == saved.selected && w.peek(panel.paths).is_some_and(|p| p.contains(path))
                        && (!matches!(op, Request::Preview { .. }) || w.operation_allowed(practice::PLAY)) => {}
                _ => return Err("Choose an available take or finish the current recording".into()),
            }
            if apply { panel.send(w,op.clone()); }
            Ok(serde_json::json!([recording, playing, saved.selected]))
        });
        look::label(w, parent, 24., look::INK, "Recorder Castle");
        look::label(
            w,
            parent,
            look::STATUS,
            look::INK,
            "MIC INPUT  ·  TRACK FX  ·  WAV LIBRARY",
        );
        look::label(w, parent, look::SMALL, look::INK, "Next take name");
        let name = w.get(self.settings).name;
        let field = w.field(
            parent,
            LayoutStyle::default().w(Sizing::Fill(1.)).pad(6.),
            look::field_visual(),
            look::text(EDITOR, look::INK),
            lince_content::world::FieldBinding::Local,
            false,
        );
        w.semantics(
            field,
            lince_content::rows::Semantics {
                role: lince_content::rows::Role::TextInput,
                name: Some("Name your next recording".into()),
                ..Default::default()
            },
        );
        if let Some(fs) = w.fields.get_mut(&field) {
            fs.field.max_chars = 180;
        }
        if !name.is_empty() {
            w.set_field_text(field, &name);
        }
        let panel = self.clone();
        w.effect(move |w| {
            if let Some((text, _)) = w.field_value(field) {
                w.untrack(|w| panel.revise(w, |s| s.name = text.to_string()));
            }
        });
        let row = row6(w, parent);
        let panel = self.clone();
        let recording = self.recording;
        look::bound_button(
            w,
            row,
            "Record or stop and save",
            move |w| {
                if w.get(recording).is_some() {
                    "■ Stop & save"
                } else {
                    "● Record"
                }
                .into()
            },
            move |w| {
                if let Some(id) = w.get(panel.recording) {
                    if let Some(state) = w.run_state(id)
                        && let Some(control) = state
                            .progress()
                            .and_then(|p| p.partial.as_ref())
                            .and_then(|r| r.get::<Finish>())
                    {
                        (control.0)();
                    }
                } else {
                    let name = w.get(panel.settings).name;
                    panel.send(w, Request::Record { name, microphone: None });
                }
            },
        );
        let panel = self.clone();
        look::button(w, row, "▶ Preview FX", move |w| {
            let s = w.get(panel.settings);
            let fx = s.effects.get(&s.selected).copied().unwrap_or_default();
            panel.send(
                w,
                Request::Preview {
                    path: s.selected,
                    effects: Some(fx),
                    gain: 1.,
                },
            );
        });
        let p = self.clone();
        look::button(w, row, "■ Stop playback", move |w| p.stop_playback(w));
        let discard = w.node(
            row,
            lince_content::rows::NodeKind::Box,
            LayoutStyle::row(),
            lince_content::style::Visual::NONE,
        );
        w.effect(move |w| {
            if w.get(recording).is_some() {
                look::button(w, discard, "Discard take", move |w| {
                    if let Some(id) = w.get(recording) {
                        w.stop(id);
                    }
                });
            }
        });
        let status = self.status;
        let line = w.bound_label(
            parent,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            look::text(look::SMALL, look::INK),
            move |w| {
                w.get(recording)
                    .and_then(|id| w.run_state(id))
                    .and_then(|s| s.progress()?.note.clone())
                    .unwrap_or_else(|| w.get(status))
            },
        );
        w.semantics(
            line,
            lince_content::rows::Semantics {
                role: lince_content::rows::Role::Label,
                name: Some("Recorder status".into()),
                live: Some(lince_content::rows::Live::Polite),
                ..Default::default()
            },
        );
        let scroll = w.node(
            parent,
            lince_content::rows::NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .gap(6.)
                .scroll_y(),
            lince_content::style::Visual::NONE,
        );
        let settings = self.settings;
        let panel = self.clone();
        let fx = look::column(w, scroll, 6.);
        look::keyed(
            w,
            fx,
            move |w| vec![w.get(settings).selected],
            move |w, parent, path: &String| {
                let root = look::column(w, parent, 6.);
                look::label(w, root, look::SECTION, look::INK, "TRACK FX · selected recording");
                if path.is_empty() {
                    look::paragraph(
                        w,
                        root,
                        look::SMALL,
                        look::INK,
                        "Record or select a take below to shape its sound.",
                    );
                } else {
                    look::paragraph(w, root, look::SMALL, look::INK, path);
                    panel.effects(w, root);
                }
                root
            },
        );
        let list = look::column(w, scroll, 6.);
        look::label(w, list, look::SECTION, look::INK, "Recordings");
        let panel = self.clone();
        look::button(w, list, "Refresh recordings", move |w| {
            panel.send(w, Request::Library)
        });
        let query = w.field(
            list,
            LayoutStyle::default().w(Sizing::Fill(1.)).pad(6.),
            look::field_visual(),
            look::text(EDITOR, look::INK),
            lince_content::world::FieldBinding::Local,
            false,
        );
        w.semantics(
            query,
            lince_content::rows::Semantics {
                role: lince_content::rows::Role::TextInput,
                name: Some("Find a recording".into()),
                ..Default::default()
            },
        );
        if let Some(fs) = w.fields.get_mut(&query) {
            fs.field.max_chars = 180;
        }
        let paths = self.paths;
        let panel = self.clone();
        let choices = look::column(w, list, 6.);
        look::keyed(
            w,
            choices,
            move |w| {
                let query = w
                    .field_value(query)
                    .map(|(s, _)| s.trim().to_lowercase())
                    .unwrap_or_default();
                let found: Vec<String> = w
                    .get(paths)
                    .iter()
                    .filter(|s| s.to_lowercase().contains(&query))
                    .take(8)
                    .cloned()
                    .collect();
                if found.is_empty() {
                    vec![String::new()]
                } else {
                    found
                }
            },
            move |w, parent, path: &String| {
                if path.is_empty() {
                    return look::paragraph(
                        w,
                        parent,
                        look::SMALL,
                        look::INK,
                        "No matching recordings yet.",
                    );
                }
                let choose = path.clone();
                let panel2 = panel.clone();
                let shown = path.clone();
                look::bound_button(
                    w,
                    parent,
                    path,
                    move |w| {
                        if w.get(settings).selected == shown {
                            format!("● {shown}").into()
                        } else {
                            shown.as_str().into()
                        }
                    },
                    move |w| panel2.revise(w, |s| s.selected.clone_from(&choose)),
                )
            },
        );
    }

    /// "■ Stop playback": ends what plays, or what is about to.
    fn stop_playback(&self, w: &mut World) {
        if !w.operation_allowed(practice::STOP) {
            return;
        }
        let Some(id) = w.get(self.playing) else {
            return;
        };
        let Some(RunState::Running(progress)) = w.run_state(id) else {
            return;
        };
        if let Some(started) = progress
            .partial
            .as_ref()
            .and_then(|r| r.get::<PlaybackStarted>())
        {
            self.stop_requested.set(Some(id));
            (started.0)();
        } else {
            w.stop(id);
        }
    }

    fn effects(self: &Rc<Self>, w: &mut World, root: NodeIdx) {
        let settings = self.settings;
        let panel = self.clone();
        let row = row6(w, root);
        look::toggle(
            w,
            row,
            move |w| {
                let s = w.get(settings);
                if s.effects.get(&s.selected).is_some_and(|fx| fx.enabled) {
                    "FX ON"
                } else {
                    "FX BYPASS"
                }
                .into()
            },
            move |w| panel.effect(w, |fx| fx.enabled = !fx.enabled),
        );
        for (label, distortion) in [
            ("Overdrive", Distortion::Overdrive),
            ("Fuzz", Distortion::Fuzz),
            ("Bit crush", Distortion::BitCrush),
        ] {
            let panel = self.clone();
            look::bound_button(
                w,
                row,
                label,
                move |w| {
                    let s = w.get(settings);
                    if s.effects
                        .get(&s.selected)
                        .copied()
                        .unwrap_or_default()
                        .distortion
                        == distortion
                    {
                        format!("● {label}").into()
                    } else {
                        label.into()
                    }
                },
                move |w| panel.effect(w, |fx| fx.distortion = distortion),
            );
        }
        type Param = fn(&mut Effects) -> &mut f32;
        for (name, param) in [
            ("Drive", (|fx: &mut Effects| &mut fx.drive) as Param),
            ("Tone", |fx| &mut fx.tone),
            ("Bit crush", |fx| &mut fx.crush),
            ("Wet / dry", |fx| &mut fx.mix),
            ("Output level", |fx| &mut fx.level),
        ] {
            let now = {
                let s = w.get(settings);
                let mut fx = s.effects.get(&s.selected).copied().unwrap_or_default();
                f64::from(*param(&mut fx))
            };
            let value = w.signal(now);
            let panel = self.clone();
            w.effect(move |w| {
                let v = w.get(value) as f32;
                if v.is_finite() {
                    w.untrack(|w| {
                        let s = w.get(settings);
                        let mut fx = s.effects.get(&s.selected).copied().unwrap_or_default();
                        if param(&mut fx).to_bits() != v.clamp(0., 1.).to_bits() {
                            panel.effect(w, |fx| *param(fx) = v.clamp(0., 1.));
                        }
                    });
                }
            });
            lince_controls::slider::slider(
                w,
                root,
                name,
                lince_controls::slider::SliderDef::new(0., 1., 0.01, 2, ""),
                value,
            );
        }
        let row = row6(w, root);
        let panel = self.clone();
        look::button(w, row, "Save FX for sound areas", move |w| {
            let s = w.get(settings);
            let fx = s.effects.get(&s.selected).copied().unwrap_or_default();
            panel.send(
                w,
                Request::Apply {
                    path: s.selected,
                    effects: fx,
                },
            );
        });
        let panel = self.clone();
        look::button(w, row, "Reset FX", move |w| {
            panel.effect(w, |fx| *fx = Effects::default())
        });
        look::paragraph(
            w,
            root,
            look::STATUS,
            look::INK,
            "Preview hears these controls. Save FX updates the WAV; the original take is kept.",
        );
    }

    pub fn builder(self: &Rc<Self>) -> Builder {
        let panel = self.clone();
        Rc::new(move |w, _, root| panel.controls(w, root))
    }
}
