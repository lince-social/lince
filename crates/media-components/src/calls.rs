use lince_content::{
    bus::MutationId,
    image::ImageFit,
    media::MediaSource,
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    runs::RunState,
    style::{LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use serde::{Deserialize, Serialize};
use std::{rc::Rc, sync::Arc};

/// The device choices' room, the previews' share of the width, and their black (a media node's
/// backdrop, which no theme changes: the old `Color::BLACK`).
const CHOICES_HEIGHT: f32 = 170.;
const PREVIEW_SHARE: f32 = 0.47;
const BACKDROP: u32 = 0xff000000;

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Intent {
    Audio,
    Video,
    Screen,
    Join,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Start {
    pub thread: u64,
    pub person: u64,
    pub intent: Intent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Devices,
    Mic(Option<String>),
    Speaker(Option<String>),
    Camera(String),
    Screen(Option<u64>),
    Application(u32),
    System,
    StopMic,
    StopCamera,
    StopScreen,
    StopAudio,
    Volume(u8),
    Pattern,
    Leave,
    End,
}
#[derive(Clone)]
pub struct Tile {
    pub name: String,
    pub serial: u64,
    pub source: MediaSource,
}
impl PartialEq for Tile {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.serial == other.serial
    }
}
#[derive(Clone)]
pub struct Controls {
    pub send: Arc<dyn Fn(Command) -> bool + Send + Sync>,
    pub devices: Vec<(String, Command)>,
    pub tiles: Vec<Tile>,
    pub participants: Vec<String>,
}
pub struct Panel {
    pub run: Signal<Option<MutationId>>,
    pub note: Signal<Arc<str>>,
    waiting: std::cell::RefCell<Vec<Command>>,
}
impl Panel {
    pub fn new(w: &mut World) -> Rc<Self> {
        Rc::new(Self {
            run: w.signal(None),
            note: w.signal("".into()),
            waiting: Default::default(),
        })
    }

    /// The old "Local media test" under its frame (`communication::populate`): its 13 px note,
    /// the sources row (with "Licenses and credits"), the stops and volumes, the 13 px status, the
    /// device choices (at most 170 high), and the camera and screen previews side by side, each
    /// 47 % of the width at 16 : 9 on black. A press opens the local preview when it is not open
    /// yet; its command follows once the controls are there.
    pub fn preview(self: &Rc<Self>, w: &mut World, body: NodeIdx, owner: ItemId) {
        look::paragraph(
            w,
            body,
            look::SMALL,
            look::INK,
            "Choose a source to preview. Closing this panel stops capture.",
        );
        let controls = look::wrap_row(w, body);
        let sources = [
            ("Find devices", Command::Devices),
            ("Test video texture", Command::Pattern),
            ("Default microphone", Command::Mic(None)),
            ("Default camera", Command::Camera("0".into())),
            ("Choose screen", Command::Screen(None)),
            ("System audio", Command::System),
            ("Test speakers", Command::Speaker(None)),
        ];
        let stops = [
            ("Stop microphone", Command::StopMic),
            ("Stop camera", Command::StopCamera),
            ("Stop screen", Command::StopScreen),
            ("Stop shared audio", Command::StopAudio),
            ("Volume 0%", Command::Volume(0)),
            ("Volume 50%", Command::Volume(50)),
            ("Volume 100%", Command::Volume(100)),
        ];
        for (label, command) in sources {
            let p = self.clone();
            look::button(w, controls, label, move |w| {
                p.ask(w, owner, command.clone())
            });
        }
        let row = look::wrap_row(w, body);
        for (label, command) in stops {
            let p = self.clone();
            look::button(w, row, label, move |w| p.ask(w, owner, command.clone()));
        }
        let (run, note) = (self.run, self.note);
        look::status(w, body, "Media preview status", move |w| {
            let said = w
                .get(run)
                .and_then(|i| w.run_state(i))
                .and_then(|s| s.progress()?.note.clone())
                .unwrap_or_else(|| w.get(note));
            if said.is_empty() {
                "Ready".into()
            } else {
                said
            }
        });
        let mut l = LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .scroll_y()
            .gap(look::PANEL_GAP);
        l.max[1] = CHOICES_HEIGHT;
        let choices = w.node(body, NodeKind::Scroll, l, Visual::NONE);
        let read = self.clone();
        let use_it = self.clone();
        look::keyed(
            w,
            choices,
            move |w| read.controls(w).map(|c| c.devices).unwrap_or_default(),
            move |w, parent, (label, command)| {
                let p = use_it.clone();
                let cmd = command.clone();
                look::button(w, parent, label, move |w| p.send(w, cmd.clone()))
            },
        );
        let width = (w.item_size(owner)[0] - 2. * look::PANEL_PAD) * PREVIEW_SHARE;
        let side = LayoutStyle::row()
            .w(Sizing::Fill(PREVIEW_SHARE * 100.))
            .h(Sizing::Fixed((width * 9. / 16.).max(100.)));
        let videos = look::wrap_row(w, body);
        for (name, tile) in [("Camera preview", "Camera"), ("Screen preview", "Screen")] {
            let screen = w.node(
                videos,
                NodeKind::Box,
                side,
                Visual {
                    fill: BACKDROP,
                    ..Visual::NONE
                },
            );
            look::tip(w, screen, name, false);
            let read = self.clone();
            look::keyed(
                w,
                screen,
                move |w| {
                    read.controls(w)
                        .map(|c| c.tiles.into_iter().filter(|t| t.name == tile).collect())
                        .unwrap_or_default()
                },
                |w, parent, t: &Tile| {
                    w.media(
                        parent,
                        LayoutStyle::default()
                            .w(Sizing::Fill(1.))
                            .h(Sizing::Fill(1.)),
                        Visual::NONE,
                        &t.source,
                        ImageFit::Contain,
                    )
                },
            );
        }
        crate::credits::credits(w, controls, body, crate::credits::COMMUNICATION);
        let p = self.clone();
        w.effect(move |w| {
            let Some(api) = p.controls(w) else { return };
            let waiting: Vec<Command> = p.waiting.borrow_mut().drain(..).collect();
            for command in waiting {
                if !(api.send)(command) {
                    w.untrack(|w| w.set(p.note, "Media controls are busy. Try again".into()));
                }
            }
        });
    }

    /// Command `command` from the preview: sent now, or once the preview it opens is there.
    fn ask(&self, w: &mut World, owner: ItemId, command: Command) {
        if self.controls(w).is_some() {
            return self.send(w, command);
        }
        self.waiting.borrow_mut().push(command);
        self.start(w, owner, None);
    }

    pub fn start(&self, w: &mut World, owner: ItemId, start: Option<Start>) {
        if w.get(self.run).is_some() {
            return;
        }
        let thread = start.as_ref().map(|s| s.thread);
        let body = serde_json::to_string(&start).expect("call ids are integers");
        let id = w.run(Some(owner), thread, &format!("media.call {body}"));
        w.set(self.run, Some(id));
        w.set(self.note, "Opening media controls…".into());
        let run = self.run;
        let note = self.note;
        w.on_run_end(id, move |w, end| {
            if w.rt.signal_alive(run.id) && w.peek(run) == Some(Some(id)) {
                w.set(run, None);
                w.set(
                    note,
                    match end {
                        RunState::Failed(e) => e.clone(),
                        _ => "Media session closed".into(),
                    },
                );
            }
            w.forget_run(id);
        });
    }
    fn controls(&self, w: &mut World) -> Option<Controls> {
        let id = w.get(self.run)?;
        let state = w.run_state(id)?;
        state
            .progress()?
            .partial
            .as_ref()?
            .get::<Controls>()
            .cloned()
    }
    fn send(&self, w: &mut World, command: Command) {
        if let Some(api) = self.controls(w)
            && !(api.send)(command)
        {
            w.set(self.note, "Media controls are busy. Try again".into());
        }
    }
    pub fn show(self: &Rc<Self>, w: &mut World, parent: NodeIdx, preview: bool) {
        let run = self.run;
        let note = self.note;
        look::status(w, parent, "Media session", move |w| {
            w.get(run)
                .and_then(|i| w.run_state(i))
                .and_then(|s| s.progress()?.note.clone())
                .unwrap_or_else(|| w.get(note))
        });
        let p = self.clone();
        let host = look::column(w, parent, 3.);
        look::keyed(
            w,
            host,
            move |w| w.get(run).into_iter().collect(),
            move |w, parent, _: &MutationId| {
                let root = look::column(w, parent, 3.);
                let commands = [
                    vec![
                        ("Select devices", Command::Devices),
                        ("Default microphone", Command::Mic(None)),
                        ("Mute", Command::StopMic),
                    ],
                    vec![
                        ("Default camera", Command::Camera("0".into())),
                        ("Camera off", Command::StopCamera),
                    ],
                    vec![
                        ("Choose screen", Command::Screen(None)),
                        ("Stop sharing screen", Command::StopScreen),
                    ],
                    vec![
                        ("System audio", Command::System),
                        ("Stop shared audio", Command::StopAudio),
                    ],
                    vec![
                        ("Default speaker", Command::Speaker(None)),
                        ("Volume 0%", Command::Volume(0)),
                        ("50%", Command::Volume(50)),
                        ("100%", Command::Volume(100)),
                    ],
                    if preview {
                        vec![
                            ("Test video texture", Command::Pattern),
                            ("Close preview", Command::Leave),
                        ]
                    } else {
                        vec![
                            ("Leave", Command::Leave),
                            ("End for everyone", Command::End),
                        ]
                    },
                ];
                for line in commands {
                    let row = look::row(w, root, 4.);
                    for (label, command) in line {
                        let panel = p.clone();
                        look::button(w, row, label, move |w| panel.send(w, command.clone()));
                    }
                }
                let options = look::column(w, root, 2.);
                let read = p.clone();
                let use_it = p.clone();
                look::keyed(
                    w,
                    options,
                    move |w| read.controls(w).map(|c| c.devices).unwrap_or_default(),
                    move |w, parent, (label, command)| {
                        let p = use_it.clone();
                        let cmd = command.clone();
                        look::button(w, parent, label, move |w| p.send(w, cmd.clone()))
                    },
                );
                let rows = look::column(w, root, 2.);
                let read = p.clone();
                look::keyed(
                    w,
                    rows,
                    move |w| read.controls(w).map(|c| c.participants).unwrap_or_default(),
                    |w, parent, name| look::label(w, parent, look::BODY, look::INK, name),
                );
                let tiles = look::column(w, root, 4.);
                let read = p.clone();
                look::keyed(
                    w,
                    tiles,
                    move |w| read.controls(w).map(|c| c.tiles).unwrap_or_default(),
                    |w, parent, tile| {
                        let col = look::column(w, parent, 2.);
                        look::label(w, col, look::SMALL, look::INK, &tile.name);
                        w.media(
                            col,
                            LayoutStyle::default()
                                .w(Sizing::Fill(1.))
                                .h(Sizing::Fixed(180.)),
                            Visual::NONE,
                            &tile.source,
                            ImageFit::Contain,
                        );
                        col
                    },
                );
                root
            },
        );
    }
}
