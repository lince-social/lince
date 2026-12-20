//! Ailuros: device access for external Signals (K108–K116). Each device may update only its
//! granted Signal; access starts disabled.
//!
//! The devices are a live list ([`DEVICES`], K116 changed): read while the panel is open. Saving,
//! enabling and disabling are changes answered by their own receipts (K115 changed). Issuing a
//! token is a question, because its answer is a secret: the token is kept only while the castle
//! exists, never in a row, never saved (K113).
//!
//! **Add to an Ailuros project** (Ailuros 03, the shortest usable path): an enrolled device, or a
//! purchased USB camera of the computer running the Workspace, is added from here to a placement
//! of an Ailuros project open in this window, under the device profile the person selects. The
//! projects are reached through [`BenchProjects`], which the project side sets when a project
//! opens; the binding is staged there, present and inactive. Adding enables nothing, issues
//! nothing and keeps no camera index or path.

pub mod drive;
pub mod service;

use super::{Kept as Castle, Panels, firmware, plain, say};
use crate::actions::LifeAction;
use crate::civil;
use crate::form::{self, Texts};
use crate::runs::Ask;
use lince_content::bus::{RecordId, SubId};
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, INK, MUTED};
use serde_json::{Value as J, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The live list of devices: one row per device, whose `life_data` is `{"name", "revision", "uid",
/// "public_key", "signal_uid", "enabled": bool, "expired": bool, "credential_epoch",
/// "cooldown_seconds", "minimum", "maximum", "expires_at" (RFC 3339), "last_sequence",
/// "last_received" (RFC 3339, or null)}`. One more row, without a name, carries `{"audience": the
/// server's identity, "streams": [{"signal_uid", "revision", "value_type", "source_url"}]}`.
pub const DEVICES: &str = "karma.devices";
/// Saves a device's access, sent on the device it edits (none: an enrolment): `{"revision": n or
/// null, "name", "public_key", "signal_slug", "enabled": bool, "cooldown_seconds": n, "minimum",
/// "maximum", "expires_at"}` (K112).
pub const SAVE: &str = "karma.save-device";
/// Enables or disables the device it is sent on: `{"revision", "enabled": bool}` (K113).
pub const ENABLE: &str = "karma.enable-device";
/// A new access token for the device it is asked on: the form is `{"revision"}`; the answer is
/// `{"token"}` (K113).
pub const ISSUE: &str = "karma.issue-token";

const NOTE: &str = "Each device can update only its granted Signal. Access starts disabled. Use an access token or signed requests; private keys stay on the device.";
const WAITING: &str = "Waiting for Lince to confirm device access…";
const CONFIRMED: &str = "Device access confirmed by Lince";
const CAPTIONS: [&str; 7] = [
    "Device name",
    "Optional device public key · P-256 compressed SEC1, lowercase hex",
    "Signal slug · existing or new",
    "Minimum seconds between readings (1–86400)",
    "Minimum accepted value",
    "Maximum accepted value",
    "Access expiry · RFC3339 date and time",
];
const SIGNAL: usize = 2;
/// Ninety days, in ms: a new device's access term (K111).
pub(super) const TERM_MS: i64 = 90 * civil::DAY;

/// An instant as RFC 3339 in UTC, to the second.
pub fn rfc3339_utc(ms: i64) -> String {
    let (y, mo, d) = civil::civil_from_days(ms.div_euclid(civil::DAY));
    format!("{y:04}-{mo:02}-{d:02}T{}+00:00", civil::hh_mm_ss(ms, 0))
}

/// A unit Karma Castle adds to an Ailuros project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Adding {
    /// An enrolled device of the live list: a microcontroller publishing to its Signal.
    Device(Choice),
    /// A purchased USB camera, by the name the computer running the Workspace lists it under.
    Camera(String),
}

impl Adding {
    /// Its name, as Karma or the computer gives it.
    pub fn name(&self) -> &str {
        match self {
            Adding::Device(choice) => &choice.name,
            Adding::Camera(name) => name,
        }
    }
}

/// A placement of an open Ailuros project that a unit can be added to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// The project's identity.
    pub project: String,
    /// The placement, as the project's `bench/devices.json` names it.
    pub placement: String,
    /// The line the choice shows: project, placement, the unit installed there and its binding.
    pub line: String,
}

/// A device profile the person selects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileChoice {
    pub id: String,
    pub line: String,
}

/// The camera list's answer: the names, or why there are none.
pub type Cameras = Box<dyn FnOnce(&mut World, Result<Vec<String>, String>)>;

/// The Ailuros projects open in this window, reached from Karma Castle. Set by the project side.
pub struct BenchProjects {
    /// Every device profile, in the order the choice offers them.
    pub profiles: fn() -> Vec<ProfileChoice>,
    /// Every placement of every open project.
    pub targets: fn(&mut World) -> Vec<Target>,
    /// Lists the cameras of the computer running the Workspace for the castle `item`.
    pub cameras: fn(&mut World, lince_content::vocab::ItemId, Cameras),
    /// Binds the unit to the target under the profile id; answers what the person is told.
    pub bind: fn(&mut World, &Target, &str, &Adding) -> Result<String, String>,
}

/// What Add to an Ailuros project holds while the panel shows it.
pub(super) struct Add {
    /// The unit being added; `None` closes the choice.
    unit: Signal<Option<Adding>>,
    /// The profile id selected for it.
    profile: Signal<Option<Arc<str>>>,
    /// The placements of the open projects, read when the choice opens or is refreshed.
    targets: Signal<Arc<[Target]>>,
    /// The cameras the computer listed, and what the last listing said.
    cameras: Signal<Arc<[String]>>,
    listed: Signal<Arc<str>>,
    /// What the last binding said.
    said: Signal<Arc<str>>,
}

impl Add {
    fn new(w: &mut World) -> Add {
        Add {
            unit: w.signal(None),
            profile: w.signal(None),
            targets: w.signal(Arc::from(Vec::new())),
            cameras: w.signal(Arc::from(Vec::new())),
            listed: w.signal(Arc::from("")),
            said: w.signal(Arc::from("")),
        }
    }
}

pub(super) struct Kept {
    pub(super) open: Signal<bool>,
    pub(super) sub: SubId,
    editing: Signal<bool>,
    /// The device the editor edits: its Record, revision and whether it is enabled.
    target: Cell<Option<(RecordId, i64, bool)>>,
    texts: Rc<Texts>,
    /// The token issued for a device while this castle exists (K113).
    token: RefCell<Option<(RecordId, Arc<str>)>>,
    /// Counts issued tokens, for the rows that offer to copy one.
    issued: Signal<u32>,
    /// Add to an Ailuros project.
    add: Add,
}

impl Kept {
    pub(super) fn new(w: &mut World) -> Kept {
        Kept {
            open: w.signal(false),
            sub: w.own_sub(),
            editing: w.signal(false),
            target: Cell::new(None),
            texts: Texts::new(w, &["", "", "", "60", "0", "100", ""]),
            token: RefCell::new(None),
            issued: w.signal(0),
            add: Add::new(w),
        }
    }
}

/// A device's line (K110): "{name} · disabled (or expired, or enabled) · {n}s cooldown · {min} to {max}".
pub fn device_line(r: &form::Row) -> String {
    let d = &r.data;
    let state = if !form::jbool(d, "enabled") {
        "disabled"
    } else if form::jbool(d, "expired") {
        "expired"
    } else {
        "enabled"
    };
    format!(
        "{} · {state} · {}s cooldown · {} to {}",
        r.name,
        form::jint(d, "cooldown_seconds").unwrap_or(0),
        form::jstr(d, "minimum"),
        form::jstr(d, "maximum")
    )
}

/// A device's two detail lines (K110).
pub fn device_details(d: &J) -> [String; 2] {
    [
        format!(
            "Device {} · Signal {} · access generation {} · sequence {}",
            form::jstr(d, "uid"),
            form::jstr(d, "signal_uid"),
            form::jint(d, "credential_epoch").unwrap_or(0),
            form::jint(d, "last_sequence").unwrap_or(0)
        ),
        format!(
            "Last accepted reading: {} · expires: {}",
            d.get("last_received").and_then(J::as_str).unwrap_or("none"),
            form::jstr(d, "expires_at")
        ),
    ]
}

/// The setup a device's firmware needs (K114), as JSON text.
pub fn setup_json(audience: &str, d: &J) -> String {
    let signal = form::jstr(d, "signal_uid");
    json!({
        "audience": audience,
        "device": form::jstr(d, "uid"),
        "signal": signal,
        "key_epoch": form::jint(d, "credential_epoch").unwrap_or(0),
        "last_sequence": form::jint(d, "last_sequence").unwrap_or(0),
        "cooldown_seconds": form::jint(d, "cooldown_seconds").unwrap_or(0),
        "path": "/ailuros/readings",
        "stream_path": format!("/ailuros/streams/{signal}"),
    })
    .to_string()
}

/// One enrolled device as a placement's device choice offers it (Ailuros 03 **Bind device**): its
/// row, its identity, its access state and the stream Karma lists for its Signal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub record: RecordId,
    pub revision: i64,
    pub name: String,
    pub uid: String,
    pub signal: String,
    /// The stream configured for the Signal, as `(value_type, reads an upstream URL)`; `None`
    /// when the list carries none for it.
    pub stream: Option<(String, bool)>,
    pub enabled: bool,
    pub expired: bool,
}

impl Choice {
    /// The line the device choice shows: the device's own line, then what its Signal streams.
    pub fn line(&self, row: &form::Row) -> String {
        let stream = match &self.stream {
            Some((kind, false)) => format!("streams {kind}"),
            Some((kind, true)) => format!("streams {kind} from an upstream URL"),
            None => "no stream configured".to_owned(),
        };
        format!("{} · Signal {} · {stream}", device_line(row), self.signal)
    }
}

/// The devices of the live list ([`DEVICES`]) a placement can choose from, each with the stream
/// its Signal is configured as. The nameless row carries the streams and is not a device.
pub fn choices(rows: &[form::Row]) -> Vec<Choice> {
    let streams: Vec<&J> = rows
        .iter()
        .filter(|r| r.data.get("audience").is_some())
        .flat_map(|r| form::jlist(&r.data, "streams"))
        .collect();
    rows.iter()
        .filter(|r| r.data.get("audience").is_none() && !r.name.is_empty())
        .map(|r| {
            let d = &r.data;
            let signal = form::jstr(d, "signal_uid").to_owned();
            let stream = streams
                .iter()
                .find(|s| form::jstr(s, "signal_uid") == signal)
                .map(|s| {
                    (
                        form::jstr(s, "value_type").to_owned(),
                        !form::jstr(s, "source_url").is_empty(),
                    )
                });
            Choice {
                record: r.id,
                revision: r.revision,
                name: r.name.to_string(),
                uid: form::jstr(d, "uid").to_owned(),
                signal,
                stream,
                enabled: form::jbool(d, "enabled"),
                expired: form::jbool(d, "expired"),
            }
        })
        .collect()
}

/// Sends a change of a device's access (K115 changed): it says it waits, then that Lince
/// confirmed, or the refusal; `done` runs when it is accepted.
pub(super) fn send(
    w: &mut World,
    k: &Rc<Castle>,
    record: Option<RecordId>,
    action: LifeAction,
    done: impl FnOnce(&mut World, &Rc<Castle>) + 'static,
) {
    let id = w.action(record, &action.json());
    say(w, k, WAITING);
    let k = k.clone();
    w.on_receipt(id, move |w, result| {
        if !w.rt_ref().signal_alive(k.status.id) {
            return;
        }
        match result {
            Ok(()) => {
                say(w, &k, CONFIRMED);
                done(w, &k);
            }
            Err(reason) => say(w, &k, plain(&reason)),
        }
    });
}

/// The panel (K108–K109), built while it is open.
pub(super) fn panel(w: &mut World, parent: NodeIdx, cx: &Rc<Panels>) {
    let k = cx.k.clone();
    let (sub, item) = (k.ailuros.sub, cx.item);
    form::open_rows(w, item, sub, DEVICES, "");
    w.on_cleanup(move |w| form::close_rows(w, sub));
    let frame = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        super::PANEL_FRAME,
    );
    crate::form::title(w, frame, "Ailuros Signals");
    let row = look::row(w, frame, 8.0);
    let k1 = k.clone();
    look::button(w, row, "Enroll device", move |w| {
        let a = &k1.ailuros;
        let expiry = rfc3339_utc(k1.clock.now_ms() + TERM_MS);
        a.target.set(None);
        a.texts.set_all(w, &["", "", "", "60", "0", "100", &expiry]);
        w.set(a.editing, true);
    });
    look::button(w, row, "Refresh access", move |w| {
        form::close_rows(w, sub);
        form::open_rows(w, item, sub, DEVICES, "");
    });
    let k0 = k.clone();
    look::button(w, row, "List USB cameras", move |w| list_cameras(w, &k0, item));
    form::note(w, frame, NOTE);
    service::panel(w, frame);
    drive::panel(w,frame);
    let k2 = k.clone();
    let rows = w.memo(move |w| Rc::new(form::rows(w, k2.ailuros.sub)));
    let k3 = k.clone();
    look::status(w, frame, "Server identity", move |w| {
        if let Some(why) = form::rows_refusal(w, k3.ailuros.sub) {
            return format!("Could not read device access: {}", plain(&why)).into();
        }
        match w.read(rows).iter().find_map(|r| {
            r.data
                .get("audience")
                .and_then(J::as_str)
                .map(str::to_string)
        }) {
            Some(audience) if !audience.is_empty() => format!("Server identity: {audience}").into(),
            _ => "".into(),
        }
    });
    let k4 = k.clone();
    form::part(
        w,
        frame,
        4.0,
        {
            let k = k.clone();
            move |w| w.get(k.ailuros.editing).then_some(())
        },
        move |w, slot, ()| editor(w, slot, &k4),
    );
    cameras(w, frame, &k);
    let k5 = k.clone();
    form::part(
        w,
        frame,
        4.0,
        {
            let k = k.clone();
            move |w| w.get(k.ailuros.add.unit)
        },
        move |w, slot, unit| adding(w, slot, &k5, &unit),
    );
    let list = look::column(w, frame, 4.0);
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("devices".into()),
            ..Default::default()
        },
    );
    let c = cx.clone();
    w.effect(move |w| {
        let all = w.read(rows);
        let _ = w.get(c.k.ailuros.issued);
        let c = c.clone();
        w.untrack(|w| {
            let audience: Arc<str> = all
                .iter()
                .find_map(|r| r.data.get("audience").and_then(J::as_str))
                .unwrap_or("")
                .into();
            let offered = choices(&all);
            for r in all.iter().filter(|r| r.data.get("audience").is_none()) {
                let choice = offered.iter().find(|o| o.record == r.id).cloned();
                device(w, list, &c, r, &audience, choice);
            }
        });
    });
}

/// One device (K110) with its buttons.
fn device(
    w: &mut World,
    list: NodeIdx,
    cx: &Rc<Panels>,
    r: &form::Row,
    audience: &Arc<str>,
    choice: Option<Choice>,
) {
    let k = &cx.k;
    let (id, revision, enabled) = (r.id, r.revision, form::jbool(&r.data, "enabled"));
    let col = look::column(w, list, 2.0);
    w.semantics(
        col,
        Semantics {
            role: Role::ListItem,
            ..Default::default()
        },
    );
    look::label(w, col, look::BODY, INK, &device_line(r));
    let row = look::row(w, col, 8.0);
    let (k1, r1) = (k.clone(), r.clone());
    look::button(w, row, "Edit access", move |w| {
        let (a, d) = (&k1.ailuros, &r1.data);
        a.target
            .set(Some((r1.id, r1.revision, form::jbool(d, "enabled"))));
        let cooldown = form::jint(d, "cooldown_seconds").unwrap_or(0).to_string();
        a.texts.set_all(
            w,
            &[
                &r1.name,
                form::jstr(d, "public_key"),
                form::jstr(d, "signal_uid"),
                &cooldown,
                form::jstr(d, "minimum"),
                form::jstr(d, "maximum"),
                form::jstr(d, "expires_at"),
            ],
        );
        w.set(a.editing, true);
    });
    let (k2, r2) = (k.clone(), r.clone());
    look::button(w, row, "Use for firmware setup", move |w| {
        firmware::select(w, &k2, &r2)
    });
    if let Some(choice) = choice {
        let k7 = k.clone();
        look::button(w, row, "Add to Ailuros project", move |w| {
            open_add(w, &k7, Adding::Device(choice.clone()))
        });
    }
    let (k3, d3, audience) = (k.clone(), r.data.clone(), audience.clone());
    look::button(w, row, "Copy setup", move |w| {
        w.copy_text(&setup_json(&audience, &d3));
        say(
            w,
            &k3,
            "Endpoint setup copied; add your public HTTPS server address in firmware",
        );
    });
    let (k4, item) = (k.clone(), cx.item);
    look::button(w, row, "Issue token", move |w| {
        say(w, &k4, WAITING);
        let k = k4.clone();
        form::ask_then(
            w,
            item,
            Some(id),
            Ask::new(ISSUE, json!({ "revision": revision })),
            move |w, answer| {
                if !w.rt_ref().signal_alive(k.status.id) {
                    return;
                }
                match answer.map(|v| form::jstr(v, "token").to_string()) {
                    Ok(token) if !token.is_empty() => {
                        *k.ailuros.token.borrow_mut() = Some((id, token.into()));
                        let n = w.peek(k.ailuros.issued).unwrap_or(0);
                        w.set(k.ailuros.issued, n.wrapping_add(1));
                        say(
                            w,
                            &k,
                            "Access token issued; copy it before closing this castle",
                        );
                    }
                    Ok(_) => say(w, &k, "Device response unavailable; refresh to retry"),
                    Err(why) => say(w, &k, why),
                }
            },
        );
    });
    if k.ailuros
        .token
        .borrow()
        .as_ref()
        .is_some_and(|(device, _)| *device == id)
    {
        let k5 = k.clone();
        look::button(w, row, "Copy issued token", move |w| {
            let token = k5
                .ailuros
                .token
                .borrow()
                .as_ref()
                .filter(|(device, _)| *device == id)
                .map(|(_, t)| t.clone());
            if let Some(token) = token {
                w.copy_text(&token);
                say(w, &k5, "Access token copied");
            }
        });
    }
    let k6 = k.clone();
    look::button(
        w,
        row,
        if enabled { "Disable" } else { "Enable" },
        move |w| {
            send(
                w,
                &k6,
                Some(id),
                LifeAction::change(ENABLE, json!({ "revision": revision, "enabled": !enabled })),
                |_, _| {},
            )
        },
    );
    for line in device_details(&r.data) {
        look::paragraph(w, col, look::SMALL, MUTED, &line);
    }
}

/// Opens Add to an Ailuros project for `unit`, reading the open projects' placements.
fn open_add(w: &mut World, k: &Rc<Castle>, unit: Adding) {
    let a = &k.ailuros.add;
    let Some(projects) = w.ext::<BenchProjects>() else {
        return say(
            w,
            k,
            "Open an Ailuros project in this window first: a unit is added to a placement of an \
             open project",
        );
    };
    let targets: Arc<[Target]> = Arc::from((projects.targets)(w));
    w.set(a.targets, targets);
    w.set(a.said, Arc::from(""));
    say(
        w,
        k,
        format!(
            "Adding {}: select its profile, then the placement where its unit is installed",
            unit.name()
        ),
    );
    w.set(a.unit, Some(unit));
}

/// Asks the computer running the Workspace for its cameras.
fn list_cameras(w: &mut World, k: &Rc<Castle>, item: lince_content::vocab::ItemId) {
    let Some(projects) = w.ext::<BenchProjects>() else {
        return say(
            w,
            k,
            "Open an Ailuros project in this window first: a USB camera is added to one of its \
             placements",
        );
    };
    w.set(k.ailuros.add.listed, Arc::from("Listing this computer's cameras…"));
    let kept = k.clone();
    (projects.cameras)(
        w,
        item,
        Box::new(move |w, answer| {
            if !w.rt_ref().signal_alive(kept.ailuros.add.listed.id) {
                return;
            }
            let a = &kept.ailuros.add;
            match answer {
                Ok(names) => {
                    let said = if names.is_empty() {
                        "This computer lists no camera".to_owned()
                    } else {
                        format!("This computer lists {} camera(s)", names.len())
                    };
                    w.set(a.cameras, Arc::from(names));
                    w.set(a.listed, Arc::from(said));
                }
                Err(why) => {
                    w.set(a.cameras, Arc::from(Vec::new()));
                    w.set(
                        a.listed,
                        Arc::from(format!("The cameras could not be listed: {}", plain(&why))),
                    );
                }
            }
        }),
    );
}

/// The cameras of the computer running the Workspace, once listed, each offered to a project.
fn cameras(w: &mut World, parent: NodeIdx, k: &Rc<Castle>) {
    let a = &k.ailuros.add;
    let listed = a.listed;
    look::status(w, parent, "USB cameras", move |w| w.get(listed));
    let list = look::column(w, parent, 2.0);
    let names = a.cameras;
    let k1 = k.clone();
    look::keyed(
        w,
        list,
        move |w| w.get(names).to_vec(),
        move |w, parent, name: &String| {
            let row = look::row(w, parent, 8.0);
            look::label(w, row, look::BODY, INK, name);
            let (k, name) = (k1.clone(), name.clone());
            look::button(w, row, "Add to Ailuros project", move |w| {
                open_add(w, &k, Adding::Camera(name.clone()))
            });
            row
        },
    );
}

/// Add to an Ailuros project, while a unit is being added: its profile, then its placement.
fn adding(w: &mut World, parent: NodeIdx, k: &Rc<Castle>, unit: &Adding) {
    let a = &k.ailuros.add;
    let col = form::section(w, parent, "Add to an Ailuros project");
    let what = match unit {
        Adding::Device(choice) => format!(
            "{} · Karma device {} on Signal {} · a microcontroller of its own",
            choice.name, choice.uid, choice.signal
        ),
        Adding::Camera(name) => {
            format!("{name} · a USB camera of the computer running the Workspace")
        }
    };
    look::paragraph(w, col, look::BODY, INK, &format!("Adding {what}"));
    let Some(projects) = w.ext::<BenchProjects>() else {
        form::note(w, col, "No Ailuros project is open in this window.");
        return;
    };
    let row = look::wrap_row(w, col);
    for profile in (projects.profiles)() {
        let (k, id) = (k.clone(), Arc::<str>::from(profile.id.as_str()));
        look::button(w, row, &profile.line, move |w| {
            w.set(k.ailuros.add.profile, Some(id.clone()));
        });
    }
    let (chosen, all) = (a.profile, projects.profiles);
    look::status(w, col, "Selected profile", move |w| {
        let id = w.get(chosen);
        match id.and_then(|id| all().into_iter().find(|p| *p.id == *id)) {
            Some(profile) => Arc::from(profile.line),
            None => Arc::from("none · select the profile of the unit being added"),
        }
    });
    let row = look::row(w, col, 8.0);
    let k1 = k.clone();
    look::button(w, row, "Refresh placements", move |w| {
        if let Some(projects) = w.ext::<BenchProjects>() {
            let targets: Arc<[Target]> = Arc::from((projects.targets)(w));
            w.set(k1.ailuros.add.targets, targets);
        }
    });
    let k2 = k.clone();
    look::button(w, row, "Close", move |w| {
        w.set(k2.ailuros.add.unit, None);
        w.set(k2.ailuros.add.profile, None);
    });
    let list = look::column(w, col, 2.0);
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("placements".into()),
            ..Default::default()
        },
    );
    let (targets, k3) = (a.targets, k.clone());
    look::keyed(
        w,
        list,
        move |w| w.get(targets).to_vec(),
        move |w, parent, target: &Target| {
            let row = look::row(w, parent, 8.0);
            let (k, placement) = (k3.clone(), target.clone());
            look::button(w, row, "Bind here", move |w| bind_here(w, &k, &placement));
            look::label(w, row, look::SMALL, INK, &target.line);
            row
        },
    );
    let said = a.said;
    look::status(w, col, "Added", move |w| w.get(said));
}

/// Binds the unit being added to `target` under the selected profile.
fn bind_here(w: &mut World, k: &Rc<Castle>, target: &Target) {
    let a = &k.ailuros.add;
    let Some(projects) = w.ext::<BenchProjects>() else {
        return w.set(a.said, Arc::from("No Ailuros project is open in this window"));
    };
    let Some(unit) = w.peek(a.unit).flatten() else {
        return;
    };
    let Some(profile) = w.peek(a.profile).flatten() else {
        return w.set(
            a.said,
            Arc::from("Select the unit's profile first: it decides what the unit is bound as"),
        );
    };
    let said = match (projects.bind)(w, target, &profile, &unit) {
        Ok(said) => said,
        Err(why) => format!("{} was not added: {why}", unit.name()),
    };
    let targets: Arc<[Target]> = Arc::from((projects.targets)(w));
    w.set(a.targets, targets);
    w.set(a.said, Arc::from(said.as_str()));
    say(w, k, said);
}

/// The access editor (K111–K112).
fn editor(w: &mut World, parent: NodeIdx, k: &Rc<Castle>) {
    let a = &k.ailuros;
    let col = form::section(w, parent, "Device access");
    let enrolling = a.target.get().is_none();
    for (i, caption) in CAPTIONS.into_iter().enumerate() {
        if i == SIGNAL && !enrolling {
            look::label(w, col, look::SMALL, MUTED, "Granted Signal UID");
            look::label(w, col, look::SMALL, INK, &a.texts.get(SIGNAL));
            continue;
        }
        a.texts.input(w, col, i, caption, 128);
    }
    let row = look::row(w, col, 8.0);
    let k1 = k.clone();
    look::button(w, row, "Save access", move |w| {
        let a = &k1.ailuros;
        let Ok(cooldown) = a.texts.trimmed(3).parse::<i64>() else {
            return say(w, &k1, "Cooldown must be an integer number of seconds");
        };
        let target = a.target.get();
        let form = json!({
            "revision": target.map(|t| t.1),
            "name": &*a.texts.get(0),
            "public_key": &*a.texts.get(1),
            "signal_slug": &*a.texts.get(SIGNAL),
            "enabled": target.is_some_and(|t| t.2),
            "cooldown_seconds": cooldown,
            "minimum": &*a.texts.get(4),
            "maximum": &*a.texts.get(5),
            "expires_at": &*a.texts.get(6),
        });
        send(
            w,
            &k1,
            target.map(|t| t.0),
            LifeAction::change(SAVE, form),
            |w, k| w.set(k.ailuros.editing, false),
        );
    });
    let k2 = k.clone();
    look::button(w, row, "Close editor", move |w| {
        w.set(k2.ailuros.editing, false)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_read_as_the_product_writes_them() {
        let data = json!({"uid": "e_1", "signal_uid": "r_s", "enabled": true, "expired": false, "credential_epoch": 2, "cooldown_seconds": 60, "minimum": "0", "maximum": "100", "expires_at": "2030-01-01T00:00:00+00:00", "last_sequence": 9, "last_received": null});
        let row = |d: J| form::Row {
            id: 1,
            name: "Porch".into(),
            slug: "".into(),
            head: "".into(),
            revision: 3,
            data: Rc::new(d),
        };
        assert_eq!(
            device_line(&row(data.clone())),
            "Porch · enabled · 60s cooldown · 0 to 100"
        );
        let mut expired = data.clone();
        expired["expired"] = J::Bool(true);
        assert_eq!(
            device_line(&row(expired.clone())),
            "Porch · expired · 60s cooldown · 0 to 100"
        );
        expired["enabled"] = J::Bool(false);
        assert_eq!(
            device_line(&row(expired)),
            "Porch · disabled · 60s cooldown · 0 to 100",
            "disabled comes first"
        );
        assert_eq!(
            device_details(&data),
            [
                "Device e_1 · Signal r_s · access generation 2 · sequence 9".to_string(),
                "Last accepted reading: none · expires: 2030-01-01T00:00:00+00:00".to_string()
            ]
        );
        let setup: J = serde_json::from_str(&setup_json("aud", &data)).unwrap_or(J::Null);
        assert_eq!(
            (
                setup["audience"].as_str(),
                setup["path"].as_str(),
                setup["stream_path"].as_str(),
                setup["key_epoch"].as_i64()
            ),
            (
                Some("aud"),
                Some("/ailuros/readings"),
                Some("/ailuros/streams/r_s"),
                Some(2)
            ),
            "K114"
        );
        assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00+00:00");
        // Ailuros 03: the device choice pairs each device with its Signal's stream, from the
        // nameless row the product adds after the devices.
        let audience = form::Row {
            id: 2,
            name: "".into(),
            slug: "".into(),
            head: "".into(),
            revision: 0,
            data: Rc::new(json!({"audience": "aud", "streams": [
                {"signal_uid": "r_s", "revision": 1, "value_type": "jpeg", "source_url": ""}
            ]})),
        };
        let mut scalar = data.clone();
        scalar["signal_uid"] = J::from("r_t");
        let offered = choices(&[row(data.clone()), row(scalar), audience]);
        assert_eq!(offered.len(), 2, "the audience row is not a device");
        assert_eq!(offered[0].stream, Some(("jpeg".to_string(), false)));
        assert_eq!(offered[0].uid, "e_1");
        assert_eq!(offered[1].stream, None, "no stream is listed for r_t");
        assert_eq!(
            rfc3339_utc(TERM_MS + 3_723_000),
            "1970-04-01T01:02:03+00:00"
        );
    }
}
