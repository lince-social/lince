pub mod fiotes;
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

#[derive(Clone, Copy, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Intent {
    Audio,
    Video,
    Screen,
    Join,
}
#[derive(Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Start {
    pub thread: u64,
    pub person: u64,
    pub intent: Intent,
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub inputs: Option<Inputs>,
}

#[derive(Clone, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Inputs {
    pub microphone: Option<String>,
    pub camera: Option<String>,
    pub screen: Option<u64>,
}

impl Start {
    /// Only native button presses can use the traditional default-device path.
    pub fn reviewed(&self) -> Result<Vec<Command>,String> {
        let inputs = self.inputs.as_ref().ok_or("Choose explicit call inputs")?;
        let named = |value: &str| !value.trim().is_empty() && value.len() <= 256;
        match (self.intent,&inputs.microphone,&inputs.camera,inputs.screen) {
            (Intent::Audio, Some(mic), None, None) if named(mic) =>
                Ok(vec![Command::Mic(Some(mic.clone()))]),
            (Intent::Video, Some(mic), Some(camera), None) if named(mic) && named(camera) =>
                Ok(vec![Command::Mic(Some(mic.clone())), Command::Camera(camera.clone())]),
            (Intent::Screen, None, None, Some(id)) => Ok(vec![Command::Screen(Some(id))]),
            (Intent::Join, None, None, None) => Ok(vec![]),
            _ => Err("Choose exactly the devices the call will use".into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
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
    /// This guest's input on another participant's shared Park window, from its tile (stage 026):
    /// sent only when that host lets this device operate it, applied by the host only then.
    Remote {
        tile: String,
        input: RemoteInput,
    },
}

/// A guest's input on a shared window's tile. Points are in ten-thousandths of the picture,
/// across and down; keys are keysyms with Shift (1), Ctrl (2), Alt (4) and logo (8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub enum RemoteInput {
    Click { at: [u16; 2] },
    Wheel { at: [u16; 2], steps: [i8; 2] },
    Key { keysym: u32, mods: u32 },
}

/// Keysyms a shared window's tile leaves to the interface: Tab, Shift+Tab and Escape move the
/// focus on, and modifiers alone travel with the next key.
fn kept_by_interface(keysym: u32) -> bool {
    matches!(keysym, 0xff09 | 0xfe20 | 0xff1b | 0xffe1..=0xffee | 0xfe03)
}

/// Where point `p` of media node `n` (its own logical px) falls on its picture of `size`, fitted
/// whole inside the node: in ten-thousandths, or `None` off the picture.
fn picture_point(w: &World, n: NodeIdx, size: [u32; 2], p: [f32; 2]) -> Option<[u16; 2]> {
    let b = w.rows.lbox.get(n as usize)?;
    let (sw, sh) = (size[0] as f32, size[1] as f32);
    if b.w <= 0. || b.h <= 0. || sw <= 0. || sh <= 0. {
        return None;
    }
    let s = (b.w / sw).min(b.h / sh);
    let f = [
        (p[0] - (b.w - sw * s) * 0.5) / (sw * s),
        (p[1] - (b.h - sh * s) * 0.5) / (sh * s),
    ];
    f.iter().all(|v| (0.0..=1.0).contains(v)).then(|| {
        [
            (f[0] * 10_000.).round() as u16,
            (f[1] * 10_000.).round() as u16,
        ]
    })
}

/// A remote participant's shared window tile takes this guest's clicks, wheel and keys and sends
/// them to its host as [`Command::Remote`]; the host decides whether they apply.
fn operable(w: &mut World, panel: Rc<Panel>, n: NodeIdx, tile: &Tile) {
    let size = tile.source.size();
    let last = Rc::new(std::cell::Cell::new([5_000u16, 5_000]));
    let (press_panel, press_tile, press_last) = (panel.clone(), tile.name.clone(), last.clone());
    let (wheel_panel, wheel_tile) = (panel.clone(), tile.name.clone());
    let key_tile = tile.name.clone();
    let h = w.rows.handlers.entry(n).or_default();
    h.focusable = true;
    h.press = Some(Rc::new(
        move |w: &mut World, n: NodeIdx, p: [f32; 2], _clicks: u8, _mods: lince_wire::Mods| {
            if let Some(at) = picture_point(w, n, size, p) {
                press_last.set(at);
                press_panel.send(
                    w,
                    Command::Remote {
                        tile: press_tile.clone(),
                        input: RemoteInput::Click { at },
                    },
                );
            }
        },
    ));
    h.wheel = Some(Rc::new(
        move |w: &mut World, _n: NodeIdx, steps: [f32; 2]| {
            let step = |v: f32| v.round().clamp(-10., 10.) as i8;
            let steps = [step(steps[0]), step(steps[1])];
            if steps != [0, 0] {
                wheel_panel.send(
                    w,
                    Command::Remote {
                        tile: wheel_tile.clone(),
                        input: RemoteInput::Wheel {
                            at: last.get(),
                            steps,
                        },
                    },
                );
            }
        },
    ));
    h.key_mods = Some(Rc::new(
        move |w: &mut World, _n: NodeIdx, keysym: u32, mods: lince_wire::Mods, _repeat: bool| {
            if kept_by_interface(keysym) {
                return false;
            }
            panel.send(
                w,
                Command::Remote {
                    tile: key_tile.clone(),
                    input: RemoteInput::Key {
                        keysym,
                        mods: mods.0 & 0xf,
                    },
                },
            );
            true
        },
    ));
    look::tip(
        w,
        n,
        "Shared window: click, scroll or type here to operate it once its host lets you",
        false,
    );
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
    pub fiotes: Option<fiotes::Controls>,
    pub send: Arc<dyn Fn(Command) -> bool + Send + Sync>,
    pub devices: Vec<(String, Command)>,
    pub tiles: Vec<Tile>,
    pub participants: Vec<String>,
    pub operable: Vec<String>,
}

type Selection = Rc<dyn Fn(&World) -> Option<(u64,u64)>>;

fn valid_input(input: &RemoteInput) -> bool {
    let inside = |at:&[u16;2]| at.iter().all(|&n| n <= 10000);
    match input {
        RemoteInput::Click {at} => inside(at),
        RemoteInput::Wheel {at,steps} => inside(at) && *steps != [0,0] &&
            steps.iter().all(|n| (-10..=10).contains(n)),
        RemoteInput::Key {keysym,mods} => *keysym != 0 && !kept_by_interface(*keysym) && *mods <= 15,
    }
}
pub struct Panel {
    pub run: Signal<Option<MutationId>>,
    pub note: Signal<Arc<str>>,
    waiting: std::cell::RefCell<Vec<Command>>,
}
impl Panel {
    pub fn register(self: &Rc<Self>, w: &mut World, item: ItemId, selection: Option<Selection>) {
        if let Some(selected) = selection.clone() {
            let panel = self.clone();
            crate::mounted::register(w,item,"call-start",move |w, start:&Start, apply| {
                if selected(w) != Some((start.thread,start.person)) || w.peek(panel.run) != Some(None) {
                    return Err("Choose the current thread and Person outside an active call".into());
                }
                start.reviewed()?;
                if apply { panel.start(w,item,Some(start.clone())); }
                Ok(serde_json::json!([start.thread,start.person]))
            });
        }
        let panel = self.clone();
        crate::mounted::register(w,item,"call",move |w, command:&Command, apply| {
            let active = w.peek(panel.run).flatten().ok_or("Open the call or preview first")?;
            let destination = selection.as_ref().map(|selected| selected(w)
                .ok_or("Call selection is unavailable")).transpose()?;
            let api = panel.controls(w).ok_or("Wait for media controls")?;
            let allowed = match command {
                Command::Mic(None) | Command::Speaker(None) | Command::Screen(None) => false,
                Command::Mic(Some(_)) | Command::Speaker(Some(_)) | Command::Screen(Some(_)) |
                Command::Application(_) | Command::Camera(_) =>
                    api.devices.iter().any(|(_,op)| op == command),
                Command::Volume(level) => *level <= 100,
                Command::End | Command::Leave => destination.is_some(),
                Command::Remote {tile,input} => destination.is_some() && valid_input(input) &&
                    api.operable.contains(tile) && api.tiles.iter().any(|t| t.name == *tile),
                Command::Pattern | Command::Devices | Command::StopMic | Command::StopCamera |
                Command::StopScreen | Command::StopAudio | Command::System => true,
            };
            if !allowed { return Err("This input, device or shared window is unavailable".into()); }
            if apply && !(api.send)(command.clone()) { return Err("Call control queue is full".into()); }
            let tile = match command {
                Command::Remote {tile,..} => api.tiles.iter().find(|t| t.name == *tile).map(|t| t.serial),
                _ => None,
            };
            Ok(serde_json::json!([active,destination,tile,api.devices]))
        });
    }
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
    pub fn controls(&self, w: &mut World) -> Option<Controls> {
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
                    |w, parent, name| look::paragraph(w, parent, look::BODY, look::INK, name),
                );
                if !preview {
                    fiotes::show(w, root, p.clone());
                }
                let tiles = look::column(w, root, 4.);
                let read = p.clone();
                let panel = p.clone();
                look::keyed(
                    w,
                    tiles,
                    move |w| read.controls(w).map(|c| c.tiles).unwrap_or_default(),
                    move |w, parent, tile: &Tile| {
                        let col = look::column(w, parent, 2.);
                        look::label(w, col, look::SMALL, look::INK, &tile.name);
                        let media = w.media(
                            col,
                            LayoutStyle::default()
                                .w(Sizing::Fill(1.))
                                .h(Sizing::Fixed(180.)),
                            Visual::NONE,
                            &tile.source,
                            ImageFit::Contain,
                        );
                        if tile.name.ends_with("/screen") && !tile.name.starts_with("local/") {
                            operable(w, panel.clone(), media, tile);
                        }
                        col
                    },
                );
                root
            },
        );
    }
}
