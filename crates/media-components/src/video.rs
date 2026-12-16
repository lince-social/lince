use crate::{Request, request};
use lince_content::{
    bus::{MutationId, Reply},
    image::ImageFit,
    media::MediaSource,
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    runs::RunState,
    style::{LayoutStyle, Sizing, Visual},
    vocab::{FileMode, FileScope, ItemId},
    world::{Builder, ShellEvent, World},
};
use lince_controls::look;
use serde::{Deserialize, Serialize};
use std::{rc::Rc, sync::Arc};

#[derive(Default, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Settings {
    pub source: String,
    pub file: bool,
    pub paused: bool,
    pub position_ms: u64,
    pub muted: bool,
}

/// The old panel frame on a Sand (`sand_panel::frame`): the Sand's own frame (its background,
/// border and roundness), padding 10, 8 between parts, a 20 px title; returns the body.
pub fn sand_frame(w: &mut World, root: NodeIdx, title: &str) -> NodeIdx {
    use lince_content::rows::NodeKind;
    let f = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .pad(look::PANEL_PAD)
            .gap(look::PANEL_GAP)
            .clip(),
        look::sand_visual(),
    );
    look::heading(w, f, title);
    w.node(
        f,
        NodeKind::Box,
        look::column_layout()
            .h(Sizing::Fill(1.))
            .gap(look::PANEL_GAP),
        Visual::NONE,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Action {
    Pause(bool),
    Mute(bool),
    Seek(u64),
    Position,
}
pub struct Playback {
    pub picture: Option<MediaSource>,
    pub command: Box<dyn Fn(Action) -> u64 + Send + Sync>,
}

fn control(w: &mut World, id: Option<MutationId>) -> Option<Arc<Playback>> {
    let state = w.run_state(id?)?;
    state
        .progress()?
        .partial
        .as_ref()
        .and_then(Reply::get::<Arc<Playback>>)
        .cloned()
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
        let panel = Rc::new(Self {
            item,
            settings: w.signal(saved),
            run: w.signal(None),
            status: w.signal("Idle".into()),
        });
        let picked = panel.clone();
        w.on_shell(Rc::new(move |w, evt| match evt {
            ShellEvent::FileGranted {
                item: owner,
                grants,
            } if *owner == item => {
                if let Some(file) = grants.first() {
                    picked.open(w, file.source.to_string(), true);
                }
            }
            ShellEvent::FileRefused {
                item: owner,
                reason,
            } if *owner == item => w.set(picked.status, reason.as_ref().into()),
            _ => {}
        }));
        if resume {
            panel.play(w);
        }
        panel
    }

    pub fn stop(&self, w: &mut World) {
        if let Some(id) = w.get(self.run) {
            w.forget_run(id);
        }
        w.set(self.run, None);
    }

    fn open(&self, w: &mut World, source: String, file: bool) {
        if source.trim().is_empty() {
            return w.set(self.status, "Choose a source".into());
        }
        let muted = w.get(self.settings).muted;
        w.set(
            self.settings,
            Settings {
                source: source.trim().into(),
                file,
                muted,
                ..Settings::default()
            },
        );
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
                w.set(
                    status,
                    match state {
                        RunState::Failed(e) => e.clone(),
                        _ => "Source closed".into(),
                    },
                );
                w.set(run, None);
            }
            w.forget_run(id);
        });
    }

    fn configure(&self, w: &mut World, op: Request) {
        self.stop(w);
        let id = request(w, self.item, op);
        let status = self.status;
        w.on_run_end(id, move |w, end| {
            w.set(status, match end {
                RunState::Failed(e) => e.clone(),
                _ => "Signal configuration saved".into(),
            });
            w.forget_run(id);
        });
    }

    fn register(self: &Rc<Self>, w: &mut World, source: NodeIdx) {
        let panel = self.clone();
        crate::mounted::register(w,self.item,"video",move |w, op:&Request, apply| {
            let saved = w.peek(panel.settings).ok_or("Video Castle closed")?;
            let id = w.peek(panel.run).flatten();
            let selected = w.field_text(source).ok_or("Source field closed")?;
            match op {
                Request::Video(next) if next.source == selected && (!next.file ||
                    saved.file && next.source == saved.source) => {
                    if apply {
                        w.set(panel.settings,next.clone());
                        panel.play(w);
                    }
                }
                Request::Configure {signal, ..} if signal == selected => {
                    if apply { panel.configure(w,op.clone()); }
                }
                _ => return Err("Choose the exact Signal or previously opened file".into()),
            }
            Ok(serde_json::json!([id,saved]))
        });
        let panel = self.clone();
        crate::mounted::register(w,self.item,"playback",move |w, action:&Action, apply| {
            let mut saved = w.peek(panel.settings).ok_or("Video Castle closed")?;
            let run = w.peek(panel.run).flatten().ok_or("Start playback first")?;
            let player = control(w,Some(run)).ok_or("Player is unavailable")?;
            if apply {
                let at = (player.command)(*action);
                match action {
                    Action::Pause(paused) => saved.paused = *paused,
                    Action::Mute(muted) => saved.muted = *muted,
                    Action::Seek(_) | Action::Position => {}
                }
                saved.position_ms = at;
                w.set(panel.settings,saved.clone());
            }
            Ok(serde_json::json!({"run":run, "settings":saved}))
        });
    }

    /// Pauses a playing source, or plays a paused one.
    fn toggle_pause(self: &Rc<Self>, w: &mut World) {
        let s = self.settings;
        let mut saved = w.get(s);
        let id = w.get(self.run);
        saved.paused = !saved.paused;
        if let Some(play) = control(w, id) {
            saved.position_ms = (play.command)(Action::Pause(saved.paused));
        }
        let signal = !saved.file;
        let resume = !saved.paused;
        w.set(s, saved);
        if signal && !resume {
            self.stop(w);
            w.set(self.status, "Paused".into());
        }
        if resume && (id.is_none() || signal) {
            self.play(w);
        }
    }

    fn toggle_mute(&self, w: &mut World) {
        let s = self.settings;
        let mut saved = w.get(s);
        saved.muted = !saved.muted;
        let id = w.get(self.run);
        if let Some(play) = control(w, id) {
            (play.command)(Action::Mute(saved.muted));
        }
        w.set(s, saved);
    }

    /// Moves to the position field `seek` names, in seconds.
    fn seek(&self, w: &mut World, seek: NodeIdx) {
        let Some(t) = w
            .field_text(seek)
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|s| s.is_finite() && *s >= 0.)
        else {
            return w.set(self.status, "Enter a position in seconds".into());
        };
        let s = self.settings;
        let mut saved = w.get(s);
        saved.position_ms = (t * 1000.) as u64;
        let id = w.get(self.run);
        if let Some(play) = control(w, id) {
            (play.command)(Action::Seek(saved.position_ms));
        }
        w.set(s, saved);
    }

    /// How playback stands, in `size` px Ink.
    fn status_line(&self, w: &mut World, parent: NodeIdx, size: f32) {
        let (run, status) = (self.run, self.status);
        let n = w.bound_label(
            parent,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            look::text(size, look::INK),
            move |w| {
                w.get(run)
                    .and_then(|id| w.run_state(id))
                    .and_then(|s| s.progress()?.note.clone())
                    .unwrap_or_else(|| w.get(status))
            },
        );
        w.semantics(
            n,
            lince_content::rows::Semantics {
                role: lince_content::rows::Role::Label,
                name: Some("Playback status".into()),
                live: Some(lince_content::rows::Live::Polite),
                ..Default::default()
            },
        );
    }

    /// The picture, while there is one: `l` gives its box.
    fn screen(&self, w: &mut World, host: NodeIdx, l: LayoutStyle) {
        let run = self.run;
        w.effect(move |w| {
            let id = w.get(run);
            let playback = control(w, id);
            if let Some(source) = playback.as_ref().and_then(|p| p.picture.as_ref()) {
                w.media(host, l, Visual::NONE, source, ImageFit::Contain);
            }
        });
    }

    fn transport(self: &Rc<Self>, w: &mut World, root: NodeIdx) {
        let row = look::wrap_row(w, root);
        let panel = self.clone();
        let s = self.settings;
        look::bound_button(
            w,
            row,
            "Pause or resume",
            move |w| if w.get(s).paused { "Resume" } else { "Pause" }.into(),
            move |w| panel.toggle_pause(w),
        );
        let panel = self.clone();
        look::bound_button(
            w,
            row,
            "Mute sound",
            move |w| if w.get(s).muted { "Unmute" } else { "Mute" }.into(),
            move |w| panel.toggle_mute(w),
        );
        let seek = look::input(
            w,
            row,
            LayoutStyle::default().w(Sizing::Fixed(90.)),
            "Position in seconds",
            "0",
            12,
        );
        let panel = self.clone();
        look::button(w, row, "Seek", move |w| panel.seek(w, seek));
        self.status_line(w, root, look::SMALL);
        let host = look::column(w, root, 0.);
        self.screen(
            w,
            host,
            LayoutStyle::default()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fixed(245.)),
        );
    }

    pub fn builder(self: &Rc<Self>) -> Builder {
        let panel = self.clone();
        Rc::new(move |w, _, root| {
            let body = sand_frame(w, root, "Video Castle");
            w.part_key(body, "geist-authority");
            look::block_input(w, body);
            let saved = w.get(panel.settings);
            let source = look::field(w, body, "Signal slug or video file", &saved.source, 4096);
            panel.register(w,source);
            let row = look::wrap_row(w, body);
            let p = panel.clone();
            look::button(w, row, "Open Signal", move |w| {
                let s = look::field_text(w, source);
                p.open(w, s, false);
            });
            let (p, item) = (panel.clone(), panel.item);
            look::button(w, row, "Open video file / URL", move |w| {
                let s = look::field_text(w, source);
                if s.contains("://") {
                    p.open(w, s, true);
                } else {
                    w.pick_file(item, FileMode::Read, FileScope::File, true);
                }
            });
            let p = panel.clone();
            look::button(w, row, "Mute / unmute", move |w| p.toggle_mute(w));
            let p = panel.clone();
            look::button(w, row, "Pause / resume", move |w| p.toggle_pause(w));
            let seek = look::field(
                w,
                body,
                "Video position (seconds)",
                &(saved.position_ms / 1000).to_string(),
                12,
            );
            let p = panel.clone();
            look::button(w, body, "Seek video", move |w| p.seek(w, seek));
            let setup = look::stack(w, body);
            let url = look::field(w, setup, "Upstream WebSocket URL (optional)", "", 2048);
            let row = look::wrap_row(w, setup);
            panel.status_line(w, body, look::SMALL);
            let viewport = w.node(
                body,
                lince_content::rows::NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .min_h(80.)
                    .align(
                        lince_content::style::Align::Centre,
                        lince_content::style::Align::Centre,
                    )
                    .clip(),
                Visual::NONE,
            );
            panel.screen(
                w,
                viewport,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.)),
            );
            for (label, kind) in [
                ("Use memory frames", Some("jpeg")),
                ("Use memory scalar", Some("scalar")),
                ("Use disk readings", None),
            ] {
                let p = panel.clone();
                look::button(w, row, label, move |w| {
                    let signal = look::field_text(w, source);
                    let upstream = look::field_text(w, url);
                    p.configure(w, Request::Configure {
                        signal,
                        kind: kind.map(str::to_owned),
                        url: (!upstream.trim().is_empty()).then(|| upstream.trim().to_owned()),
                    });
                });
            }
            crate::credits::credits(w, body, body, crate::credits::VIDEO);
        })
    }

    pub fn resource(w: &mut World, item: ItemId, parent: NodeIdx, json: &str, position_ms: u64) {
        let panel = Self::new(
            w,
            item,
            Settings {
                source: format!("resource:{json}"),
                file: true,
                paused: true,
                position_ms,
                ..Settings::default()
            },
        );
        let still = look::column(w, parent, 0.);
        let run = panel.run;
        let resource = json.to_owned();
        w.effect(move |w| {
            if !w
                .get(run)
                .and_then(|id| control(w, Some(id)))
                .is_some_and(|p| p.picture.is_some())
                && let Some(preview) = w.ext::<lince_component_hosts::SourcePreview>()
            {
                (preview.0)(w, still, &resource);
            }
        });
        panel.transport(w, parent);
        w.on_cleanup(move |w| panel.stop(w));
    }

    /// The calling component's preview scope owns playback and stops it immediately when closed.
    pub fn attachment(w: &mut World, item: ItemId, parent: NodeIdx, source: String) {
        let panel = Self::new(
            w,
            item,
            Settings {
                source,
                file: true,
                ..Default::default()
            },
        );
        panel.transport(w, parent);
        w.on_cleanup(move |w| panel.stop(w));
    }
}
