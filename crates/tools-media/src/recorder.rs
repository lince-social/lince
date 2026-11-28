use crate::practice::{self,Ticket,PlaybackStarted,PlaybackStopped};
use crate::{dsp::{Distortion, Effects}, Finish, Library, Request, request};
use lince_content::{
    bus::MutationId, reactive::{RtExt, Signal}, rows::NodeIdx, runs::RunState,
    style::{LayoutStyle, Sizing}, vocab::ItemId, world::{Builder, World},
};
use lince_controls::look;
use serde::{Deserialize, Serialize};
use std::{cell::{Cell,RefCell},collections::BTreeMap, rc::Rc, sync::Arc};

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
    practice_play:RefCell<Option<(MutationId,Ticket)>>,
    acknowledged:Cell<Option<MutationId>>,
    stop_requested:Cell<Option<MutationId>>,
}

impl Panel {
    pub fn new(w: &mut World, item: ItemId, mut saved: Settings) -> Rc<Self> {
        saved.name = saved.name.chars().take(180).collect();
        saved.effects.retain(|k, v| k.len() <= 200 && v.valid());
        let panel = Rc::new(Self { item, settings: w.signal(saved), paths: w.signal(Arc::from([])),
            status: w.signal("Ready · up to 120 seconds".into()), recording: w.signal(None), playing: w.signal(None),practice_play:Default::default(),
            acknowledged:Cell::new(None),stop_requested:Cell::new(None) });
        let p=panel.clone();
        w.effect(move |w| {
            if let Some(id)=w.get(p.playing) &&
                w.run_state(id).and_then(|s|s.progress()?.partial.clone()).is_some_and(|r|r.get::<PlaybackStarted>().is_some()){
                w.untrack(|w|p.started(w,id));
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
        self.revise(w, |s| if !s.selected.is_empty() {
            edit(s.effects.entry(s.selected.clone()).or_default());
        });
    }

    fn started(&self,w:&mut World,id:MutationId) {
        if self.acknowledged.get()==Some(id){return;}
        if let Some((current,ticket))=self.practice_play.borrow().as_ref() && *current==id {
            self.acknowledged.set(Some(id));ticket.report(w,practice::PLAY);
        }
    }

    fn send(self: &Rc<Self>, w: &mut World, op: Request) {
        let recording = matches!(op, Request::Record { .. });
        let playing = matches!(op, Request::Preview { .. });
        if playing && !w.operation_allowed(practice::PLAY){return;}
        let sample=matches!(&op,Request::Preview{path,effects:None,..} if path==practice::SAMPLE);
        if recording && w.get(self.recording).is_some() { return; }
        if playing && let Some(id) = w.get(self.playing) { w.forget_run(id); }
        let id = request(w, self.item, op);
        if recording { w.set(self.recording, Some(id)); }
        if playing {
            self.practice_play.replace(if sample {Ticket::for_item(w,self.item).map(|t|(id,t))} else {None});
            self.stop_requested.set(None);
            w.set(self.playing, Some(id)); w.set(self.status, "Playing recording".into()); }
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
                w.set(panel.status, list.message.as_str().into());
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

    fn controls(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        let name = w.get(self.settings).name;
        let field = look::input(w, parent, LayoutStyle::default().w(Sizing::Fill(1.)), "Next take name", &name, 180);
        let panel = self.clone();
        w.effect(move |w| if let Some((text, _)) = w.field_value(field) {
            w.untrack(|w| panel.revise(w, |s| s.name = text.to_string()));
        });
        let row = look::row(w, parent, 6.);
        let panel = self.clone();
        let recording = self.recording;
        look::bound_button(w, row, "Record or stop and save", move |w| {
            if w.get(recording).is_some() { "Stop & save" } else { "Record microphone" }.into()
        }, move |w| {
            if let Some(id) = w.get(panel.recording) {
                if let Some(state) = w.run_state(id)
                    && let Some(control) = state.progress().and_then(|p| p.partial.as_ref()).and_then(|r| r.get::<Finish>()) {
                    (control.0)();
                }
            } else {
                let name = w.get(panel.settings).name;
                panel.send(w, Request::Record { name });
            }
        });
        look::button(w, row, "Discard take", move |w| if let Some(id) = w.get(recording) { w.stop(id); });
        let status = self.status;
        look::status(w, parent, "Recorder status", move |w| {
            w.get(recording).and_then(|id| w.run_state(id)).and_then(|s| s.progress()?.note.clone()).unwrap_or_else(|| w.get(status))
        });
        let panel = self.clone();
        look::button(w, parent, "Refresh recordings", move |w| panel.send(w, Request::Library));
        let query = look::input(w, parent, LayoutStyle::default().w(Sizing::Fill(1.)), "Find a recording", "", 180);
        let paths = self.paths;
        let panel = self.clone();
        let choices = look::column(w, parent, 3.);
        look::keyed(w, choices, move |w| {
            let query = w.field_value(query).map(|(s, _)| s.trim().to_lowercase()).unwrap_or_default();
            w.get(paths).iter().filter(|s| s.to_lowercase().contains(&query)).take(8).cloned().collect()
        }, move |w, parent, path: &String| {
            let choose = path.clone();
            let panel = panel.clone();
            look::button(w, parent, path, move |w| panel.revise(w, |s| s.selected.clone_from(&choose)))
        });
        let settings = self.settings;
        let panel = self.clone();
        let host = look::column(w, parent, 6.);
        look::keyed(w, host, move |w| {
            let path = w.get(settings).selected;
            (!path.is_empty()).then_some(path).into_iter().collect()
        }, move |w, parent, path: &String| {
            let root = look::column(w, parent, 4.);
            look::heading(w, root, path);
            panel.effects(w, root);
            root
        });
    }

    fn effects(self: &Rc<Self>, w: &mut World, root: NodeIdx) {
        let settings = self.settings;
        let panel = self.clone();
        look::toggle(w, root, move |w| {
            let s = w.get(settings);
            if s.effects.get(&s.selected).is_some_and(|fx| fx.enabled) { "Effects on" } else { "Effects off" }.into()
        }, move |w| panel.effect(w, |fx| fx.enabled = !fx.enabled));
        let row = look::row(w, root, 4.);
        for (label, distortion) in [("Overdrive", Distortion::Overdrive), ("Fuzz", Distortion::Fuzz), ("Bit crush", Distortion::BitCrush)] {
            let panel = self.clone();
            look::bound_button(w, row, label, move |w| {
                let s = w.get(settings);
                if s.effects.get(&s.selected).copied().unwrap_or_default().distortion == distortion {
                    format!("● {label}").into()
                } else { label.into() }
            }, move |w| panel.effect(w, |fx| fx.distortion = distortion));
        }
        type Param = fn(&mut Effects) -> &mut f32;
        for (name, param) in [("Drive", (|fx: &mut Effects| &mut fx.drive) as Param), ("Tone", |fx| &mut fx.tone),
            ("Crush", |fx| &mut fx.crush), ("Mix", |fx| &mut fx.mix), ("Level", |fx| &mut fx.level)] {
            let row = look::row(w, root, 4.);
            look::status(w, row, name, move |w| {
                let s = w.get(settings);
                let mut fx = s.effects.get(&s.selected).copied().unwrap_or_default();
                format!("{name} {:.0}%", *param(&mut fx) * 100.).into()
            });
            for (label, delta) in [("−", -0.05), ("+", 0.05)] {
                let panel = self.clone();
                look::button(w, row, label, move |w| panel.effect(w, |fx| {
                    let value = param(fx);
                    *value = (*value + delta).clamp(0., 1.);
                }));
            }
        }
        let row = look::row(w, root, 4.);
        for (label, operation) in [("Play saved", 0), ("Preview effects", 1), ("Apply effects", 2)] {
            let panel = self.clone();
            look::button(w, row, label, move |w| {
                let s = w.get(settings);
                let fx = s.effects.get(&s.selected).copied().unwrap_or_default();
                let op = if operation == 2 { Request::Apply { path: s.selected, effects: fx } }
                    else { Request::Preview { path: s.selected, effects: (operation == 1).then_some(fx), gain: 1. } };
                panel.send(w, op);
            });
        }
        let p=self.clone();
        look::button(w,row,"Stop playback",move |w| {
            if !w.operation_allowed(practice::STOP){return;}
            let Some(id)=w.get(p.playing) else{return};
            let Some(RunState::Running(progress))=w.run_state(id) else{return};
            if let Some(started)=progress.partial.as_ref().and_then(|r|r.get::<PlaybackStarted>()) {
                p.stop_requested.set(Some(id));(started.0)();
            } else {
                // Cancels a file read or a device request that has not started playback.
                w.stop(id);
            }
        });
    }

    pub fn builder(self: &Rc<Self>) -> Builder {
        let panel = self.clone();
        Rc::new(move |w, _, root| panel.controls(w, root))
    }
}
