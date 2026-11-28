use crate::{Request, request};
use lince_content::{
    bus::{MutationId, Reply}, image::ImageFit, media::MediaSource, reactive::{RtExt, Signal},
    rows::NodeIdx, runs::RunState, style::{LayoutStyle, Sizing, Visual},
    vocab::{FileMode, FileScope, ItemId}, world::{Builder, ShellEvent, World},
};
use lince_controls::look;
use serde::{Serialize, Deserialize};
use std::{rc::Rc, sync::Arc};

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub source: String,
    pub file: bool,
    pub paused: bool,
    pub position_ms: u64,
    pub muted: bool,
}

pub enum Action { Pause(bool), Mute(bool), Seek(u64), Position }
pub struct Playback {
    pub picture: Option<MediaSource>,
    pub command: Box<dyn Fn(Action) -> u64 + Send + Sync>,
}

fn control(w: &mut World, id: Option<MutationId>) -> Option<Arc<Playback>> {
    let state = w.run_state(id?)?;
    state.progress()?.partial.as_ref().and_then(Reply::get::<Arc<Playback>>).cloned()
}

pub struct Panel {
    item: ItemId,
    pub settings: Signal<Settings>,
    run: Signal<Option<MutationId>>,
    status: Signal<Arc<str>>,
}
impl Panel {
    pub fn new(w: &mut World, item: ItemId, saved: Settings) -> Rc<Self> {
        let resume = !saved.source.is_empty() && !saved.paused;
        let panel = Rc::new(Self { item, settings: w.signal(saved), run: w.signal(None), status: w.signal("Choose a Signal or media file".into()) });
        let picked = panel.clone();
        w.on_shell(Rc::new(move |w, evt| match evt {
            ShellEvent::FileGranted { item: owner, grants } if *owner == item => {
                if let Some(file) = grants.first() { picked.open(w, file.source.to_string(), true); }
            }
            ShellEvent::FileRefused { item: owner, reason } if *owner == item => w.set(picked.status, reason.as_ref().into()),
            _ => {}
        }));
        if resume { panel.play(w); }
        panel
    }

    pub fn stop(&self, w: &mut World) {
        if let Some(id) = w.get(self.run) { w.forget_run(id); }
        w.set(self.run, None);
    }

    fn open(&self, w: &mut World, source: String, file: bool) {
        if source.trim().is_empty() { return w.set(self.status, "Choose a source".into()); }
        let muted = w.get(self.settings).muted;
        w.set(self.settings, Settings { source: source.trim().into(), file, muted, ..Settings::default() });
        self.play(w);
    }

    fn play(&self, w: &mut World) {
        self.stop(w);
        let s = w.get(self.settings);
        let id = request(w, self.item, Request::Video(s));
        w.set(self.run, Some(id));
        w.set(self.status, "Opening source…".into());
        let status = self.status;
        let run = self.run;
        w.on_run_end(id, move |w, state| {
            if w.peek(run) == Some(Some(id)) {
                w.set(status, match state { RunState::Failed(e) => e.clone(), _ => "Source closed".into() });
                w.set(run, None);
            }
            w.forget_run(id);
        });
    }

    fn transport(self: &Rc<Self>, w: &mut World, root: NodeIdx) {
        let row = look::row(w, root, 4.);
        let panel = self.clone();
        let s = self.settings;
        look::bound_button(w, row, "Pause or resume", move |w| if w.get(s).paused { "Resume" } else { "Pause" }.into(), move |w| {
            let mut saved = w.get(s);
            let id = w.get(panel.run);
            saved.paused = !saved.paused;
            if let Some(play) = control(w, id) { saved.position_ms = (play.command)(Action::Pause(saved.paused)); }
            let signal = !saved.file;
            let resume = !saved.paused;
            w.set(s, saved);
            if signal && !resume { panel.stop(w); w.set(panel.status, "Paused".into()); }
            if resume && (id.is_none() || signal) { panel.play(w); }
        });
        let run = self.run;
        look::bound_button(w, row, "Mute sound", move |w| if w.get(s).muted { "Unmute" } else { "Mute" }.into(), move |w| {
            let mut saved = w.get(s);
            saved.muted = !saved.muted;
            let id = w.get(run);
            if let Some(play) = control(w, id) { (play.command)(Action::Mute(saved.muted)); }
            w.set(s, saved);
        });
        let seek = look::input(w, row, LayoutStyle::default().w(Sizing::Fixed(90.)), "Position in seconds", "0", 12);
        let status = self.status;
        look::button(w, row, "Seek", move |w| {
            let Some(t) = w.field_text(seek).and_then(|s| s.parse::<f64>().ok()).filter(|s| s.is_finite() && *s >= 0.) else {
                return w.set(status, "Enter a position in seconds".into());
            };
            let mut saved = w.get(s);
            saved.position_ms = (t * 1000.) as u64;
            let id = w.get(run);
            if let Some(play) = control(w, id) { (play.command)(Action::Seek(saved.position_ms)); }
            w.set(s, saved);
        });
        look::status(w, root, "Playback status", move |w| {
            w.get(run).and_then(|id| w.run_state(id)).and_then(|s| s.progress()?.note.clone()).unwrap_or_else(|| w.get(status))
        });
        let host = look::column(w, root, 0.);
        w.effect(move |w| {
            let id = w.get(run);
            let playback = control(w, id);
            if let Some(source) = playback.as_ref().and_then(|p| p.picture.as_ref()) {
                w.media(host, LayoutStyle::default().w(Sizing::Fill(1.)).h(Sizing::Fixed(245.)), Visual::NONE, source, ImageFit::Contain);
            }
        });
    }

    pub fn builder(self: &Rc<Self>) -> Builder {
        let panel = self.clone();
        Rc::new(move |w, _, root| {
            let saved = w.get(panel.settings);
            let source = look::input(w, root, LayoutStyle::default().w(Sizing::Fill(1.)), "Signal slug or media URL", &saved.source, 4096);
            let row = look::row(w, root, 4.);
            for (label, file) in [("Open Signal", false), ("Open media URL", true)] {
                let p = panel.clone();
                look::button(w, row, label, move |w| { let s = look::field_text(w, source); p.open(w, s, file); });
            }
            let item = panel.item;
            look::button(w, row, "Choose file", move |w| { w.pick_file(item, FileMode::Read, FileScope::File, true); });
            panel.transport(w, root);
            let url = look::input(w, root, LayoutStyle::default().w(Sizing::Fill(1.)), "Upstream WebSocket address (optional)", "", 2048);
            let row = look::row(w, root, 4.);
            for (label, kind) in [("Store JPEG", Some("jpeg")), ("Store scalar", Some("scalar")), ("Disable stream", None)] {
                let p = panel.clone();
                look::button(w, row, label, move |w| {
                    let signal = look::field_text(w, source);
                    let upstream = look::field_text(w, url);
                    p.stop(w);
                    let id = request(w, p.item, Request::Configure { signal, kind: kind.map(str::to_owned), url: (!upstream.trim().is_empty()).then(|| upstream.trim().to_owned()) });
                    let status = p.status;
                    w.on_run_end(id, move |w, end| {
                        w.set(status, match end { RunState::Failed(e) => e.clone(), _ => "Signal configuration saved".into() });
                        w.forget_run(id);
                    });
                });
            }
        })
    }

    pub fn resource(w: &mut World, item: ItemId, parent:NodeIdx, json:&str, position_ms:u64) {
        let panel=Self::new(w,item,Settings {source:format!("resource:{json}"),file:true,paused:true,position_ms,..Settings::default()});
        let still=look::column(w,parent,0.);
        let run=panel.run;let resource=json.to_owned();
        w.effect(move|w|{
            if !w.get(run).and_then(|id|control(w,Some(id))).is_some_and(|p|p.picture.is_some())
                && let Some(preview)=w.ext::<lince_tool_hosts::SourcePreview>(){(preview.0)(w,still,&resource);}
        });
        panel.transport(w,parent);
        w.on_cleanup(move |w| panel.stop(w));
    }

    /// The calling component's preview scope owns playback and stops it immediately when closed.
    pub fn attachment(w: &mut World, item: ItemId, parent: NodeIdx, source: String) {
        let panel = Self::new(w, item, Settings { source, file: true, ..Default::default() });
        panel.transport(w, parent);
        w.on_cleanup(move |w| panel.stop(w));
    }
}
