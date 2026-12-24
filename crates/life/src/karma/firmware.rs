use super::{Kept as Castle, Panels, plain};
use crate::form::{self, Asked, Latest, Texts};
use crate::runs::Ask;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, MUTED};
use serde_json::{Value as J, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub const FIRMWARE: &str = "karma.firmware";
pub const OPEN_FILE: &str = "open-file";
pub const OPEN_SIGNAL_VIDEO: &str = "open-signal-video";
pub const NEW_AILUROS_PROJECT: &str = "new-ailuros-project";
pub const OPEN_AILUROS_PROJECT: &str = "open-ailuros-project";
pub const CHOOSE_FOLDER: &str = "choose-folder";
pub const FOLDER_CHOSEN: &str = "folder-chosen";

pub const KEYS: [&str; 20] = [
    "port",
    "project",
    "name",
    "slug",
    "server",
    "ssid",
    "password",
    "ca",
    "time",
    "pins",
    "width",
    "height",
    "fps",
    "quality",
    "workflow",
    "value",
    "interval",
    "custom_name",
    "custom_settings",
    "custom_output",
];
const CAPTIONS: [&str; 20] = [
    "Selected serial port",
    "Editable firmware project folder",
    "Device name",
    "Signal slug",
    "Destination Cell HTTPS origin",
    "Wi-Fi SSID",
    "Wi-Fi password",
    "Custom CA PEM (empty uses firmware CA bundle)",
    "Time server",
    "Verified camera pin map JSON",
    "Frame width",
    "Frame height",
    "Frames per second",
    "JPEG quality (10–63)",
    "Workflow: camera, scalar or custom",
    "Scalar sample value",
    "Scalar interval seconds",
    "Custom workflow name",
    "Custom workflow settings JSON",
    "Custom Signal output: scalar or jpeg",
];
const DEFAULTS: [&str; 20] = [
    "",
    "",
    "ESP camera",
    "esp-camera",
    "",
    "",
    "",
    "",
    "pool.ntp.org",
    "",
    "320",
    "240",
    "5",
    "12",
    "camera",
    "12.5",
    "60",
    "scalar-demo",
    r#"{"value":"12.5","interval_seconds":60}"#,
    "scalar",
];
const PORT: usize = 0;
const PROJECT: usize = 1;
const PASSWORD: usize = 6;
const PINS: usize = 9;
const WORKFLOW: usize = 14;
const ADVANCED: usize = 7;
const MAX_CHARS: usize = 4_096;
const MAX_PORTS: usize = 128;

const INTRO: &str = "USB setup, Wi-Fi video, then wall USB power. The selected Cell receives the Signal. Firmware keys stay on the ESP.";
const START: &str = "Choose a serial device and an empty project folder. Initial unconfigured firmware permits provisioning; later hold BOOT for two seconds while it is running, then release.";
const NO_SELECTION: &str =
    "Inspect the installed firmware, then enroll or select its device above.";
const RUNNING: &str = "Local operation running; SDK preparation may take time on first use…";
const CANCELLING: &str = "Cancellation requested. A hardware write may need cable recovery.";
const CANCELLED: &str = "Local operation cancelled. The ESP may already have stored configuration; inspect it and review access before enabling.";
const MOVED: &str = "Device or project selection changed during the operation; inspect and compile again before proceeding.";
const ADVANCED_NOTE: &str = "Choose hardware through the project board.json. Confirm its wiring before provisioning. Supply CameraPins JSON with data[8], xclk, pclk, vsync, href, sda, scl, pwdn and reset. Use -1 only for absent power/reset pins. Memory and clock settings follow the board profile when compiling.";
const CREDITS: [&str; 10] = [
    "Iroh",
    "ESP iroh provider and DNS adapter",
    "Rustls",
    "RustCrypto Rustls provider",
    "Serialport",
    "ESP-IDF 5.5.2",
    "ESP32 camera driver 2.1.0",
    "ESP WebSocket Client 1.6.1",
    "ESP JPEG 1.3.1",
    "TJpgDec R0.03",
];

pub struct ProjectRecords(pub fn(&mut World, &J) -> Result<String, String>);

#[derive(Clone, Debug, Default, PartialEq)]
struct Actions {
    install: Option<Arc<str>>,
    enroll: Option<Arc<str>>,
    enable: Option<Arc<str>>,
    project: Option<Arc<str>>,
}

impl Actions {
    fn take(&mut self, answer: &J) {
        let Some(record) = answer.get("action") else {
            return;
        };
        let line: Arc<str> = format!(
            "authorized by {} · evidence: {} · {}",
            form::jstr(record, "authorized"),
            form::jstr(record, "evidence"),
            form::jstr(record, "at")
        )
        .into();
        match form::jstr(record, "action") {
            "install" => self.install = Some(line),
            "enroll" => self.enroll = Some(line),
            "enable" => self.enable = Some(line),
            _ => {}
        }
    }

    const NOT_IN_A_PROJECT: &str = "Not part of a project: these records stay in Karma, and \
                                    no record enables anything.";

    fn placed(&mut self, said: Result<String, String>) {
        self.project = Some(
            match said {
                Ok(line) => format!("Part of a project: {line}. No record enables anything."),
                Err(why) => format!("{} ({why})", Self::NOT_IN_A_PROJECT),
            }
            .into(),
        );
    }

    fn lines(&self) -> String {
        let one = |name: &str, kept: &Option<Arc<str>>, missing: &str| match kept {
            Some(line) => format!("{name}: {line}"),
            None => format!("{name}: not done here · {missing}"),
        };
        [
            self.project
                .as_deref()
                .unwrap_or(Self::NOT_IN_A_PROJECT)
                .to_owned(),
            one(
                "Installed image",
                &self.install,
                "Install compiled firmware, after Probe and Compile",
            ),
            one(
                "Enrolled unit",
                &self.enroll,
                "Enroll device, after Inspect; installing enrolls nothing",
            ),
            one(
                "Enabled access",
                &self.enable,
                "Enable access, on the selected device; enrolling enables nothing",
            ),
        ]
        .join("\n")
    }
}

type Boards = Vec<(Arc<str>, Arc<str>)>;

#[derive(Default)]
struct Learnt {
    probe: J,
    identity: J,
    artifact: J,
    port: J,
    device: Option<(u64, i64, Rc<J>)>,
    confirmed_pins: bool,
    actions: Actions,
    seen: [Arc<str>; 3],
}

pub(super) struct Kept {
    texts: Rc<Texts>,
    learnt: RefCell<Learnt>,
    status: Signal<Arc<str>>,
    selection: Signal<Arc<str>>,
    actions: Signal<Arc<str>>,
    ports: Signal<Rc<Vec<Arc<str>>>>,
    boards: Signal<Rc<Boards>>,
    advanced: Signal<bool>,
    credits: Signal<bool>,
    step: Latest,
    started: RefCell<[Arc<str>; 2]>,
}

impl Kept {
    pub(super) fn new(w: &mut World) -> Kept {
        Kept {
            texts: Texts::new(w, &DEFAULTS),
            learnt: RefCell::new(Learnt::default()),
            status: w.signal(Arc::from(START)),
            selection: w.signal(Arc::from(NO_SELECTION)),
            actions: w.signal(Arc::from(Actions::default().lines())),
            ports: w.signal(Rc::new(Vec::new())),
            boards: w.signal(Rc::new(Vec::new())),
            advanced: w.signal(false),
            credits: w.signal(false),
            step: Latest::new(w),
            started: RefCell::new(Default::default()),
        }
    }
}

fn status(w: &mut World, k: &Castle, msg: impl Into<Arc<str>>) {
    w.set(k.firmware.status, msg.into());
}

pub(super) fn select(w: &mut World, k: &Rc<Castle>, r: &form::Row) {
    k.firmware.learnt.borrow_mut().device = Some((r.id, r.revision, r.data.clone()));
    w.set(
        k.firmware.selection,
        format!(
            "Selected device {}. Inspect its firmware before provisioning.",
            form::jstr(&r.data, "uid")
        )
        .into(),
    );
}

fn forget_stale(k: &Castle) {
    let f = &k.firmware;
    let now = [f.texts.get(PORT), f.texts.get(PROJECT), f.texts.get(PINS)];
    let mut l = f.learnt.borrow_mut();
    if now[0] != l.seen[0] {
        l.identity = J::Null;
        l.probe = J::Null;
        l.device = None;
        l.confirmed_pins = false;
        l.actions = Actions::default();
    }
    if now[1] != l.seen[1] {
        l.artifact = J::Null;
        l.confirmed_pins = false;
    }
    if now[2] != l.seen[2] {
        l.confirmed_pins = false;
    }
    l.seen = now;
}

fn request(w: &mut World, cx: &Panels, op: &str, board: Option<&str>) -> J {
    let k = &cx.k;
    let f = &k.firmware;
    forget_stale(k);
    let l = f.learnt.borrow();
    let values: serde_json::Map<String, J> = KEYS
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != PASSWORD)
        .map(|(i, key)| ((*key).to_string(), J::String(f.texts.get(i).to_string())))
        .collect();
    let rows = w.untrack(|w| form::rows(w, k.ailuros.sub));
    let device =
        l.device.as_ref().map(
            |(id, revision, data)| match rows.iter().find(|r| r.id == *id) {
                Some(r) => json!({ "revision": r.revision, "data": &*r.data }),
                None => json!({ "revision": revision, "data": &**data }),
            },
        );
    let mut form = json!({
        "op": op,
        "port": &*f.texts.get(PORT),
        "project": &*f.texts.get(PROJECT),
        "values": values,
        "probe": l.probe,
        "identity": l.identity,
        "artifact": l.artifact,
        "port": l.port,
        "device": device,
        "confirmed_pins": l.confirmed_pins,
    });
    if let Some(b) = board {
        form["board"] = J::String(b.to_string());
    }
    if op == "provision" {
        form["password"] = J::String(f.texts.get(PASSWORD).to_string());
    }
    form
}

fn run(w: &mut World, cx: &Rc<Panels>, op: &'static str, board: Option<Arc<str>>) {
    let k = &cx.k;
    let f = &k.firmware;
    if w.untrack(|w| f.step.waiting(w)) {
        return;
    }
    let form = request(w, cx, op, board.as_deref());
    *f.started.borrow_mut() = [f.texts.get(PORT), f.texts.get(PROJECT)];
    if !matches!(op, "boards" | "confirm-pins") {
        status(w, k, RUNNING);
    }
    let id = f.step.ask(w, cx.item, None, Ask::new(FIRMWARE, form));
    let c = cx.clone();
    w.on_run_end(id, move |w, state| {
        let f = &c.k.firmware;
        if !f.step.alive(w) || f.step.id(w) != Some(id) {
            return;
        }
        let outcome: Result<J, String> = form::with_asked(Some(state), |a| match a {
            Asked::Answer(v) => Ok(v.clone()),
            Asked::Failed(why) => Err(plain(why).to_string()),
            _ => Err(CANCELLED.to_string()),
        });
        f.step.clear(w);
        match outcome {
            Err(why) => status(w, &c.k, why),
            Ok(_) if *f.started.borrow() != [f.texts.get(PORT), f.texts.get(PROJECT)] => {
                status(w, &c.k, MOVED)
            }
            Ok(answer) => learn(w, &c, &answer),
        }
    });
}

fn learn(w: &mut World, cx: &Rc<Panels>, a: &J) {
    let k = &cx.k;
    let f = &k.firmware;
    if let Some(list) = a.get("boards").and_then(J::as_array) {
        w.set(
            f.boards,
            Rc::new(
                list.iter()
                    .map(|b| {
                        (
                            Arc::from(form::jstr(b, "id")),
                            Arc::from(form::jstr(b, "label")),
                        )
                    })
                    .collect(),
            ),
        );
    }
    if let Some(list) = a.get("ports").and_then(J::as_array) {
        w.set(
            f.ports,
            Rc::new(
                list.iter()
                    .filter_map(J::as_str)
                    .take(MAX_PORTS)
                    .map(Arc::from)
                    .collect(),
            ),
        );
    }
    if let Some(pins) = a.get("pins").and_then(J::as_str) {
        f.texts.set(w, PINS, pins);
        let mut l = f.learnt.borrow_mut();
        l.confirmed_pins = false;
        l.artifact = J::Null;
    }
    if let Some(kind) = a.get("workflow").and_then(J::as_str) {
        f.texts.set(w, WORKFLOW, kind);
    }
    if let Some(written) = a.get("password_written").and_then(J::as_str)
        && &*f.texts.get(PASSWORD) == written
    {
        f.texts.set(w, PASSWORD, "");
    }
    {
        let mut l = f.learnt.borrow_mut();
        for (key, slot) in [("probe", 0), ("identity", 1), ("artifact", 2)] {
            if let Some(v) = a.get(key) {
                match slot {
                    0 => l.probe = v.clone(),
                    1 => l.identity = v.clone(),
                    _ => l.artifact = v.clone(),
                }
            }
        }
        if let Some(on) = a.get("confirmed_pins").and_then(J::as_bool) {
            l.confirmed_pins = on;
        }
        if let Some(port) = a.get("port") {
            l.port = port.clone();
        }
        l.actions.take(a);
        if let Some(sel) = a.get("selected")
            && let Some(id) = sel
                .get("id")
                .and_then(J::as_str)
                .and_then(|t| t.parse::<u64>().ok())
        {
            l.device = Some((
                id,
                form::jint(sel, "revision").unwrap_or(0),
                Rc::new(sel.get("data").cloned().unwrap_or(J::Null)),
            ));
        }
        l.seen = [f.texts.get(PORT), f.texts.get(PROJECT), f.texts.get(PINS)];
    }
    if let Some(record) = a.get("project_record").filter(|r| !r.is_null()) {
        let said = match (record.get("refused"), w.ext::<ProjectRecords>()) {
            (Some(_), _) => Err(format!(
                "its folder's origin did not read: {}",
                form::jstr(record, "refused")
            )),
            (None, Some(stage)) => (stage.0)(w, record),
            (None, None) => Err("no Ailuros project can be reached from here".to_owned()),
        };
        f.learnt.borrow_mut().actions.placed(said);
    }
    let lines = f.learnt.borrow().actions.lines();
    w.set(f.actions, Arc::from(lines));
    if let Some(sel) = a.get("selected") {
        w.set(
            f.selection,
            format!(
                "Selected device {}. Inspect its firmware before provisioning.",
                sel.get("data").map_or("", |d| form::jstr(d, "uid"))
            )
            .into(),
        );
    }
    if let Some(s) = a.get("status").and_then(J::as_str) {
        status(w, k, s);
    }
}

pub(super) fn panel(w: &mut World, parent: NodeIdx, cx: &Rc<Panels>) {
    let k = cx.k.clone();
    let f = &k.firmware;
    let frame = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .gap(look::COLUMN_GAP),
        super::PANEL_FRAME,
    );
    crate::form::title(w, frame, "Install and connect firmware");
    form::note(w, frame, INTRO);
    let step = |w: &mut World, row: NodeIdx, label: &'static str, op: &'static str| {
        let c = cx.clone();
        look::button(w, row, label, move |w| run(w, &c, op, None));
    };
    {
        let row = look::wrap_row(w, frame);
        let (scope, item) = (w.current_scope(), cx.item);
        for (label, event) in [
            ("New Ailuros project", NEW_AILUROS_PROJECT),
            ("Open .ailuros", OPEN_AILUROS_PROJECT),
        ] {
            let event = w.rt.event_name(event);
            look::button(w, row, label, move |w| {
                w.emit(scope, event, Rc::new(u64::from(item)))
            });
        }
    }
    let row = look::wrap_row(w, frame);
    step(w, row, "Find USB devices", "ports");
    step(w, row, "Discover wired and authorized devices", "modules");
    step(w, row, "Probe selected ESP", "probe");
    step(w, row, "Inspect installed firmware", "inspect");
    step(w, row, "Open USB setup", "usb-setup");
    let k1 = k.clone();
    form::part(
        w,
        frame,
        look::COLUMN_GAP,
        {
            let k = k.clone();
            move |w| Some(w.get(k.firmware.ports)).filter(|p| !p.is_empty())
        },
        move |w, slot, ports| {
            for path in ports.iter() {
                let (k, path) = (k1.clone(), path.clone());
                look::button(w, slot, &format!("Select {path}"), move |w| {
                    k.firmware.texts.set(w, PORT, &path)
                });
            }
        },
    );
    for (i, caption) in CAPTIONS.into_iter().enumerate().take(ADVANCED) {
        let field = f.texts.input(w, frame, i, caption, MAX_CHARS);
        if i == PASSWORD {
            if let Some(fs) = w.fields.get_mut(&field) {
                fs.field.secret = true;
                fs.field.max_chars = 32;
            }
            w.semantics(
                field,
                Semantics {
                    role: Role::TextInput,
                    name: Some(caption.into()),
                    secret: true,
                    ..Default::default()
                },
            );
        }
    }
    let project = w.node(
        frame,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .gap(look::COLUMN_GAP),
        Visual::NONE,
    );
    let c = cx.clone();
    form::part(
        w,
        project,
        0.0,
        {
            let k = k.clone();
            move |w| Some(w.get(k.firmware.boards))
        },
        move |w, slot, boards| {
            let row = look::wrap_row(w, slot);
            for (id, label) in boards.iter() {
                let (c, id) = (c.clone(), id.clone());
                look::button(w, row, label, move |w| {
                    run(w, &c, "export", Some(id.clone()))
                });
            }
        },
    );
    if w.peek(f.boards).is_some_and(|b| b.is_empty()) {
        run(w, cx, "boards", None);
    }
    let row = look::wrap_row(w, project);
    let (scope, choose, chosen, open_file, open_video) = (
        w.current_scope(),
        w.rt.event_name(CHOOSE_FOLDER),
        w.rt.event_name(FOLDER_CHOSEN),
        w.rt.event_name(OPEN_FILE),
        w.rt.event_name(OPEN_SIGNAL_VIDEO),
    );
    let item = cx.item;
    look::button(w, row, "Choose project folder", move |w| {
        w.emit(scope, choose, Rc::new(u64::from(item)))
    });
    let k2 = k.clone();
    w.listen(chosen, move |w, msg| {
        let Some(text) = msg.payload.downcast_ref::<Arc<str>>() else { return };
        let Ok(v) = serde_json::from_str::<J>(text) else { return };
        if v.get("for").and_then(J::as_u64) == Some(u64::from(item))
            && let Some(path) = v.get("path").and_then(J::as_str)
        {
            k2.firmware.texts.set(w, PROJECT, path);
            status(w, &k2, "Project folder selected. Create a starter project in an empty folder, or compile an existing one.");
        }
    });
    step(w, row, "Load board profile", "profile");
    for (label, file) in [
        ("Edit firmware", "main/main.c"),
        ("Firmware resources", "resources.json"),
    ] {
        let k3 = k.clone();
        look::button(w, row, label, move |w| {
            let project = k3.firmware.texts.trimmed(PROJECT);
            if project.is_empty() {
                return status(w, &k3, "Create or select an existing firmware project");
            }
            let path: Arc<str> = format!("{}/{file}", project.trim_end_matches('/')).into();
            w.emit(scope, open_file, Rc::new(path));
        });
    }
    {
        let k3 = k.clone();
        look::button(w, row, "Open Cargo project", move |w| {
            let project = k3.firmware.texts.trimmed(PROJECT);
            if project.is_empty() {
                return status(w, &k3, "Create or select an existing firmware project");
            }
            for file in ["Cargo.toml", "src/main.rs"] {
                let path: Arc<str> = format!("{}/{file}", project.trim_end_matches('/')).into();
                w.emit(scope, open_file, Rc::new(path));
            }
        });
    }
    step(w, row, "Review Rust port", "port-review");
    step(w, row, "Write reviewed Rust port", "port");
    step(w, row, "Check board binding", "binding");
    step(w, row, "Compile firmware", "compile");
    step(w, row, "Fetch and build C3", "fetch-c3");
    step(w, row, "Install compiled firmware", "flash");
    let row = look::wrap_row(w, frame);
    step(w, row, "Enroll device and prepare Signal", "enroll");
    step(w, row, "Prepare selected Signal", "prepare");
    step(w, row, "Provision Wi-Fi and destination", "provision");
    step(w, row, "Enable access", "enable");
    step(w, row, "Read device status", "status");
    let k4 = k.clone();
    look::button(w, row, "Open Video Castle", move |w| {
        let signal = k4.firmware.learnt.borrow().device.as_ref().and_then(|d| {
            d.2.get("signal_id")
                .and_then(J::as_str)
                .and_then(|t| t.parse::<u64>().ok())
        });
        match signal {
            Some(signal) => w.emit(scope, open_video, Rc::new(signal)),
            None => status(w, &k4, "Enroll or select a device first"),
        }
    });
    let k9 = k.clone();
    look::value_label(
        w,
        frame,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::SMALL,
        MUTED,
        "Device actions",
        move |w| w.get(k9.firmware.actions),
    );
    let k5 = k.clone();
    look::value_label(
        w,
        frame,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::SMALL,
        MUTED,
        "Selected device",
        move |w| w.get(k5.firmware.selection),
    );
    let tail = look::wrap_row(w, frame);
    let adv = f.advanced;
    let b = look::button(w, tail, "Camera, trust and workflow settings", move |w| {
        let now = w.peek(adv).unwrap_or(false);
        w.set(adv, !now);
    });
    w.effect(move |w| {
        let on = w.get(adv);
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some("Camera, trust and workflow settings".into()),
                expanded: Some(on),
                ..Default::default()
            },
        );
    });
    let k6 = k.clone();
    form::part(
        w,
        frame,
        4.0,
        move |w| w.get(adv).then_some(()),
        move |w, slot, ()| {
            form::note(w, slot, ADVANCED_NOTE);
            for (i, caption) in CAPTIONS.into_iter().enumerate().skip(ADVANCED) {
                k6.firmware.texts.input(w, slot, i, caption, MAX_CHARS);
            }
        },
    );
    step(w, tail, "Confirm camera wiring", "confirm-pins");
    let k7 = k.clone();
    look::button(w, tail, "Cancel local operation", move |w| {
        if let Some(id) = k7
            .firmware
            .step
            .id(w)
            .filter(|_| w.untrack(|w| k7.firmware.step.waiting(w)))
        {
            w.stop(id);
            status(w, &k7, CANCELLING);
        }
    });
    let k8 = k.clone();
    let line = w.bound_label(
        frame,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(look::SMALL, look::INK),
        move |w| w.get(k8.firmware.status),
    );
    w.semantics(
        line,
        Semantics {
            role: Role::Label,
            name: Some("Firmware setup status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let credits = f.credits;
    look::button(w, frame, look::tr(look::Tr::Licenses), move |w| {
        let now = w.peek(credits).unwrap_or(false);
        w.set(credits, !now);
    });
    form::part(
        w,
        frame,
        1.0,
        move |w| w.get(credits).then_some(()),
        |w, slot, ()| {
            let list = w.node(
                slot,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(240.0))
                    .gap(1.0)
                    .scroll_y(),
                Visual::NONE,
            );
            w.semantics(
                list,
                Semantics {
                    role: Role::List,
                    name: Some("Firmware credits".into()),
                    ..Default::default()
                },
            );
            for name in CREDITS {
                look::label(w, list, look::SMALL, MUTED, name);
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_forms_texts_have_a_key_a_caption_and_a_default_each() {
        assert_eq!(KEYS.len(), CAPTIONS.len());
        assert_eq!(KEYS[PORT], "port");
        assert_eq!(KEYS[PROJECT], "project");
        assert_eq!(KEYS[PASSWORD], "password");
        assert_eq!(KEYS[PINS], "pins");
        assert_eq!(KEYS[WORKFLOW], "workflow");
        assert_eq!(
            (DEFAULTS[2], DEFAULTS[3], DEFAULTS[8], DEFAULTS[WORKFLOW]),
            ("ESP camera", "esp-camera", "pool.ntp.org", "camera"),
            "K119, K123"
        );
        assert_eq!(
            CAPTIONS[ADVANCED],
            "Custom CA PEM (empty uses firmware CA bundle)"
        );
    }

    #[test]
    fn installing_enrolling_and_enabling_are_three_actions_and_none_implies_another() {
        let record = |action: &str, authorized: &str, evidence: &str| {
            json!({ "status": "s", "action": {
                "action": action, "authorized": authorized, "evidence": evidence,
                "at": "2026-12-18T10:00:00Z" } })
        };
        let mut actions = Actions::default();
        assert!(actions.lines().contains("Installed image: not done here"));

        actions.take(&record("install", "probed ESP aa:bb", "image f1 written to aa:bb"));
        assert!(actions.install.as_deref().is_some_and(|l| l.contains("image f1 written")));
        assert_eq!((&actions.enroll, &actions.enable), (&None, &None));
        let lines = actions.lines();
        assert!(lines.contains("Enrolled unit: not done here"), "{lines}");
        assert!(lines.contains("Enabled access: not done here"), "{lines}");
        assert!(
            lines.starts_with("Not part of a project: these records stay in Karma"),
            "{lines}"
        );

        let before = actions.clone();
        actions.take(&json!({ "status": "Configuration stored.", "password_written": "x" }));
        actions.take(&json!({ "status": "Wi-Fi connected" }));
        assert_eq!(actions, before);

        actions.take(&record(
            "enroll",
            "this Cell's Karma access",
            "key 02ab saved, access disabled",
        ));
        assert!(actions.enroll.is_some());
        assert_eq!(actions.enable, None);
        assert!(actions.lines().contains("Enabled access: not done here"));

        let (install, enroll) = (actions.install.clone(), actions.enroll.clone());
        actions.take(&record("enable", "this Cell's Karma access", "device e_a enabled"));
        assert!(actions.enable.as_deref().is_some_and(|l| l.contains("device e_a enabled")));
        assert_eq!((actions.install, actions.enroll), (install, enroll));

        let mut fresh = Actions::default();
        fresh.take(&record("enable", "this Cell's Karma access", "device e_b enabled"));
        assert_eq!((&fresh.install, &fresh.enroll), (&None, &None));
    }

    #[test]
    fn a_record_says_whether_its_project_kept_it() {
        let mut actions = Actions::default();
        actions.placed(Ok("staged in project p1 as firmware/head/installation.json".into()));
        let lines = actions.lines();
        assert!(lines.starts_with("Part of a project: staged in project p1"), "{lines}");
        assert!(lines.contains("No record enables anything"), "{lines}");
        actions.placed(Err("this folder was exported from project p2, not the open one".into()));
        let lines = actions.lines();
        assert!(lines.starts_with("Not part of a project"), "{lines}");
        assert!(lines.contains("project p2, not the open one"), "{lines}");
    }
}
