//! **Add Rust firmware** on the selected controller, its target and pin map in the Inspector, and
//! its five results shown apart (`institute/trails/final/ailuros/14-firmware.lingua`, the first Rust
//! implementation checkbox).
//!
//! **The project is the `.ailuros`.** `Add Rust firmware` stages a `no_std` Cargo project for the
//! ESP32-C3 under `firmware/<folder>/` ([`lince_ailuros::firmware::members`]) as editable sources,
//! and records which placement it belongs to in `firmware/controllers.json`. Only a controller
//! takes one: a placement whose design carries a connector with a `gpio` contact (Ailuros 02,
//! [`lince_ailuros_project::connectors::is_controller`]). Nothing already there is overwritten, and
//! nothing is compiled, run, installed or enrolled.
//!
//! **Target and pins.** `Select target` rewrites `target.json` and `board.json` for a catalogue
//! board; an S3 profile is listed with the reason it keeps its ESP-IDF path. `Wired build` and
//! `Radio build` set the transport. `Map pin` edits the selected signal in `pins.json` and `src/main.rs` together. A conflict is
//! explained by its signal before anything is staged. A wired build must name an actual net of the
//! project's sheet for every pin (`Wired build check`).
//!
//! **Five results, apart.** `Host tests`, `Target build`, `Simulation`, `Installation` and
//! `Enrollment` each show their own result against the firmware sources as they stand now: not
//! run, passed, failed, or stale once a source changed after it ran.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros::firmware::{self as fw, Controller, Controllers, Results, Stage};
use lince_ailuros::profile::{self, Chip};
use lince_ailuros::project::c3::{PinBindings, TargetDescriptor};
use lince_ailuros::project::revision;
use lince_ailuros_project::ProjectId;
use lince_ailuros_project::connectors::{self, Connectors};
use lince_ailuros_project::objects::ObjectKey;
use lince_ailuros_project::session::Session;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, Shared, caption, describe, group, row_button};

mod board;

/// Validate the physical assignment and keep every board input that the
/// paired controller uses, even though only firmware is sent to Cargo.
pub(super) fn verified_wiring<'a>(
    session: &'a Session,
    controller: &Controller,
) -> Result<Vec<&'a str>, String> {
    board::ready_for_target(session, controller)?;
    Ok(board::wiring_inputs(session, controller))
}

/// A logic port may use a controller only after following the assignment
/// all the way to the fitted part. Keep the same dependencies for routing,
/// a later adoption review and an inspection of the saved connections.
pub(super) fn wired_signals(
    session: &Session,
    controller: &Controller,
    inputs: &mut super::studies::Inputs,
) -> Result<PinBindings, String> {
    let (target, _, pins) = target_and_pins(session, controller)?;
    if target.transport != "wired" {
        return Err("Choose a wired controller for a physical logic connection.".into());
    }
    inputs.add(session, fw::PATH)?;
    for member in [
        "target.json",
        "board.json",
        "pins.json",
        "src/main.rs",
        revision::REVISION,
    ] {
        inputs.add(session, &controller.path(member))?;
    }
    for path in verified_wiring(session, controller)? {
        inputs.add(session, path)?;
    }
    Ok(pins)
}

pub(crate) mod build;
pub(super) mod knob;
pub(super) mod on_circuit;
pub(crate) mod origin;

/// The results this window holds for each firmware project, by project and folder. The jobs
/// that produce them record here; the Inspector only reads.
#[derive(Default)]
struct Firmware {
    results: RefCell<Vec<(ProjectId, String, Results)>>,
}

fn firmware(w: &mut World) -> Rc<Firmware> {
    if let Some(found) = w.ext::<Firmware>() {
        return found;
    }
    let made = Rc::new(Firmware::default());
    w.set_ext(made.clone());
    made
}

/// The firmware projects of the open project.
fn controllers(session: &Session) -> Result<Controllers, String> {
    Controllers::read(session.bytes_of(fw::PATH))
}

/// The selected controller and its firmware project: `Err` says what to show instead.
fn current(shared: &Shared) -> Result<(String, Controller), String> {
    let (id, object) = super::devices::placement(shared)?;
    let session = shared.session.borrow();
    match controllers(&session)?.of(&id) {
        Some(controller) => Ok((id, controller.clone())),
        None => Err(format!(
            "none · {} has no Rust firmware; press Add Rust firmware",
            describe(&object)
        )),
    }
}

/// The bytes of `file` in `controller`'s firmware project.
fn member(session: &Session, controller: &Controller, file: &str) -> Result<Vec<u8>, String> {
    let path = controller.path(file);
    session
        .bytes_of(&path)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| format!("{path} is missing from the project"))
}

/// Stages `files` as editable sources and lists them in Project contents.
fn stage(shared: &Shared, files: Vec<(String, Vec<u8>)>, what: &str) -> Result<(), String> {
    {
        let mut session = shared.session.borrow_mut();
        stage_in(&mut session, files, what)?;
    }
    *shared.work.contents.borrow_mut() = super::project::staged_contents(&shared.session.borrow());
    Ok(())
}

fn stage_in(session: &mut Session, files: Vec<(String, Vec<u8>)>, what: &str) -> Result<(), String> {
    for (path, bytes) in files {
        session
            .stage_source(&path, bytes, lince_ailuros_package::Role::Source)
            .map_err(|e| super::refusal(what, &e))?;
    }
    Ok(())
}

/// Gives placement `slot`, named `id` and described as `described`, a new Rust firmware project in
/// `session`: the whole of what `Add Rust firmware` does to the project. Refused, with nothing
/// staged, when the placement is not a controller (its design carries no connector with a `gpio`
/// contact, Ailuros 02), already has a project, or any of its files already exists.
fn add_in(
    session: &mut Session,
    slot: lince_scene::ids::SlotId,
    id: &str,
    described: &str,
) -> Result<Controller, String> {
    add_application(session,slot,id,described,fw::Application::Sensor)
}

fn add_application(
    session:&mut Session,slot:lince_scene::ids::SlotId,id:&str,described:&str,application:fw::Application,
)->Result<Controller,String>{
    let set = Connectors::read_or_empty(session.bytes_of(connectors::PATH))
        .map_err(|e| super::refusal("Add Rust firmware", &e))?;
    if !connectors::is_controller(session.scene(), &set, slot) {
        return Err(format!(
            "{described} is not a controller: no connector of its design has a gpio contact. \
             Define one with Define connector first"
        ));
    }
    let mut all = controllers(session)?;
    let controller = all.add(id, described)?.clone();
    let files = application.members(&controller, profile::C3_BOARD)?;
    if let Some((path, _)) = files.iter().find(|(path, _)| session.bytes_of(path).is_some()) {
        return Err(format!(
            "{path} already exists, and existing work is never overwritten"
        ));
    }
    let mut staged = files;
    staged.push((fw::PATH.to_owned(), all.bytes()?));
    stage_in(session, staged, "Add Rust firmware")?;
    Ok(controller)
}

/// The digest of `controller`'s firmware sources as they stand. What a build kept under `build/`
/// is its output, not a source, so staging it leaves its own result current; so are the device
/// records Karma gives back ([`fw::origin::is_device_record`]).
fn sources_now(session: &Session, controller: &Controller) -> String {
    let prefix = controller.path("");
    let outputs = controller.path(fw::record::BUILD);
    fw::sources(
        session
            .sources()
            .iter()
            .filter(|(path, _)| path.starts_with(&prefix) && !path.starts_with(&outputs))
            .filter(|(path, _)| !fw::origin::is_device_record(&path[prefix.len()..]))
            .map(|(path, staged)| (path.as_str(), staged.bytes.as_slice())),
    )
}

/// The target and pin map of `controller`, read and validated.
pub(super) fn target_and_pins(
    session: &Session,
    controller: &Controller,
) -> Result<(TargetDescriptor, Chip, PinBindings), String> {
    let target = TargetDescriptor::read(&member(session, controller, "target.json")?)?;
    let chip = Chip::parse(&target.chip)?;
    let pins = PinBindings::read(&member(session, controller, "pins.json")?, chip)?;
    Ok((target, chip, pins))
}

/// The firmware controls and answers, mounted in the Inspector.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Rust firmware");
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Add Rust firmware", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (id, object) = match super::devices::placement(&shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, why),
            };
            let ObjectKey::Placement(slot) = object.key else {
                return v.say(w, format!("{} is not a placement", describe(&object)));
            };
            let added = add_in(&mut shared.session.borrow_mut(), slot, &id, &describe(&object));
            match added {
                Ok(controller) => {
                    *shared.work.contents.borrow_mut() =
                        super::project::staged_contents(&shared.session.borrow());
                    shared.changed(w);
                    v.say(
                        w,
                        format!(
                            "Added a Rust firmware project for {} in {}: a no_std Cargo project \
                             for the ESP32-C3 with a wired starter pin map. Nothing was compiled, \
                             installed or enrolled.",
                            describe(&object),
                            controller.path("")
                        ),
                    );
                }
                Err(why) => v.say(w, format!("No firmware was added: {why}")),
            }
        });
    }
    for (label,app) in [("Add isolated controller",fw::Application::Isolated),("Add paired drive target",fw::Application::Paired)] {
        let v=view.clone();
        look::button(w,row,label,move |w|{
            let Some(shared)=v.shared(w) else{return v.say(w,"Open an assembly first.")};
            let added=super::devices::placement(&shared).and_then(|(id,object)|{
                let ObjectKey::Placement(slot)=object.key else{return Err("Choose a controller placement.".into())};
                add_application(&mut shared.session.borrow_mut(),slot,&id,&describe(&object),app)
            });
            match added {
                Ok(controller)=>{
                    *shared.work.contents.borrow_mut()=super::project::staged_contents(&shared.session.borrow());
                    shared.changed(w);
                    v.say(w,format!("Added {app:?} Rust sources in {}. Review and wire the pin map before the separate build and installation steps.",controller.path("")));
                }
                Err(e)=>v.say(w,e)
            }
        });
    }
    for (label, transport) in [("Wired build", "wired"), ("Radio build", "radio")] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let said = set_transport(&shared, transport);
            shared.changed(w);
            v.say(w, said);
        });
    }
    {
        // The project's entry point as an IDE tab read from this project, with no file grant;
        // saving there stages it here (`members`).
        let v = view.clone();
        look::button(w, row, "Edit in IDE · main.rs", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (_, controller) = match current(&shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, why),
            };
            let path = controller.path("src/main.rs");
            if let Err(why) = member(&shared.session.borrow(), &controller, "src/main.rs") {
                return v.say(w, format!("Nothing was opened: {why}"));
            }
            crate::ide::open_tab(w, &super::members::key(&shared.project, &path), "main.rs");
            v.say(
                w,
                format!(
                    "Opened {path} in the IDE, read from this project with no file grant. Saving \
                     there stages it here; Save revision writes it."
                ),
            );
        });
    }
    let info = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::status(w, info, "Firmware project", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none · no project opened");
            };
            let _ = w.get(shared.turn);
            let (_, controller) = match current(&shared) {
                Ok(found) => found,
                Err(why) => return Arc::from(why),
            };
            let session = shared.session.borrow();
            let prefix = controller.path("");
            let files = session
                .sources()
                .keys()
                .filter(|path| path.starts_with(&prefix))
                .count();
            Arc::from(match target_and_pins(&session, &controller) {
                Ok((target, _, _)) => format!(
                    "{prefix} · {files} file(s) · board {} · chip {} · target {} · {} transport",
                    target.board, target.chip, target.target, target.transport
                ),
                Err(why) => format!("{prefix} · {files} file(s) · unreadable: {why}"),
            })
        });
    }
    targets(w, section, view);
    pin_map(w, section, view);
    results(w, section, view);
    board::controls(w, body, view);
    build::controls(w, body, view);
    let exported = group(w, body, "Firmware folder (export, and Karma's records back)");
    origin::controls(w, exported, view);
    knob::controls(w, body, view);
    on_circuit::controls(w, body, view);
}

/// `Wired build` and `Radio build`: the transport of the selected controller's target.
fn set_transport(shared: &Shared, transport: &str) -> String {
    let (_, controller) = match current(shared) {
        Ok(found) => found,
        Err(why) => return why,
    };
    let rewritten = (|| {
        let session = shared.session.borrow();
        let mut target = TargetDescriptor::read(&member(&session, &controller, "target.json")?)?;
        target.transport = transport.to_owned();
        target.bytes()
    })();
    let bytes = match rewritten {
        Ok(bytes) => bytes,
        Err(why) => return format!("The transport was not changed: {why}"),
    };
    match stage(shared, vec![(controller.path("target.json"), bytes)], "Set transport") {
        Ok(()) => format!(
            "{} now builds for a {transport} transport.{}",
            controller.path(""),
            if transport == "radio" {
                " A radio build pulls in the vendor stack and needs its own dependency review."
            } else {
                " A wired build names an actual net of the sheet for every pin."
            }
        ),
        Err(why) => why,
    }
}

/// The catalogue's boards, each selectable as the target or listed with why it is not one.
fn targets(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    caption(w, section, "Firmware targets");
    let host = look::column(w, section, 2.);
    let keys = view.clone();
    let built = view.clone();
    look::keyed(
        w,
        host,
        move |w| {
            let Some(shared) = keys.shared(w) else {
                return Vec::new();
            };
            let _ = w.get(shared.turn);
            if current(&shared).is_err() {
                return Vec::new();
            }
            fw::targets()
                .into_iter()
                .map(|(id, usable)| match usable {
                    Ok(chip) => format!(
                        "{id}\u{1f}{id} · {} · {}",
                        chip.id(),
                        profile::architecture(chip).target
                    ),
                    Err(why) => format!("!{why}"),
                })
                .collect()
        },
        move |w, parent, key| {
            let Some((id, line)) = key.split_once('\u{1f}') else {
                let shown = key.strip_prefix('!').unwrap_or(key.as_str());
                return look::paragraph(w, parent, look::SMALL, look::MUTED, shown);
            };
            let (v, board) = (built.clone(), id.to_owned());
            row_button(w, parent, "Select target", line, move |w| {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open or start a project first.");
                };
                let said = select_target(&shared, &board);
                shared.changed(w);
                v.say(w, said);
            })
        },
    );
}

/// `Select target`: the selected controller's firmware builds for catalogue board `board`.
fn select_target(shared: &Shared, board: &str) -> String {
    let (_, controller) = match current(shared) {
        Ok(found) => found,
        Err(why) => return why,
    };
    let rewritten = (|| {
        let session = shared.session.borrow();
        let current = member(&session, &controller, "target.json")?;
        let transport = TargetDescriptor::read(&current)?.transport;
        fw::retarget(&current, board, &transport)
    })();
    let (target, profile) = match rewritten {
        Ok(found) => found,
        Err(why) => return format!("The target was not changed: {why}"),
    };
    let files = vec![
        (controller.path("target.json"), target),
        (controller.path("board.json"), profile),
    ];
    match stage(shared, files, "Select target") {
        Ok(()) => format!(
            "{} now targets {board}. Results from before this change are stale.",
            controller.path("")
        ),
        Err(why) => why,
    }
}

/// `Map pin` with its four fields, the pin map and the wired-build check.
fn pin_map(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    caption(w, section, "Pin map");
    let row = look::wrap_row(w, section);
    let fields = [
        ("Signal", "sensor", 64usize),
        ("GPIO", "3", 3),
        ("Pin role", "analog", 16),
        ("Firmware net", "", 128),
    ]
    .map(|(name, initial, max)| {
        let column = look::column(w, row, 2.);
        caption(w, column, name);
        look::input(
            w,
            column,
            LayoutStyle::default().w(Sizing::Fixed(120.)),
            name,
            initial,
            max,
        )
    });
    {
        let v = view.clone();
        look::button(w, row, "Map pin", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [signal, gpio, role, net] = fields.map(|f| look::field_text(w, f));
            let said = map_pin(&shared, &signal, &gpio, &role, &net);
            shared.changed(w);
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Mapped pins", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none · no project opened");
            };
            let _ = w.get(shared.turn);
            let (_, controller) = match current(&shared) {
                Ok(found) => found,
                Err(why) => return Arc::from(why),
            };
            let session = shared.session.borrow();
            Arc::from(match target_and_pins(&session, &controller) {
                Ok((_, _, pins)) if pins.is_empty() => "no pin is mapped".to_owned(),
                Ok((_, _, pins)) => pins
                    .by_signal
                    .iter()
                    .map(|(signal, pin)| {
                        format!(
                            "{signal} · GPIO{} · {} · {}",
                            pin.gpio,
                            fw::role_word(pin.role),
                            match &pin.net {
                                Some(net) => format!("net {net}"),
                                None => "no net".to_owned(),
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                Err(why) => format!("unreadable: {why}"),
            })
        });
    }
    let v = view.clone();
    look::status(w, section, "Wired build check", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("none · no project opened");
        };
        let _ = w.get(shared.turn);
        let (_, controller) = match current(&shared) {
            Ok(found) => found,
            Err(why) => return Arc::from(why),
        };
        let session = shared.session.borrow();
        // The sheet's actual nets (Ailuros 10). Without a readable net list a wired build is
        // refused, and the reason the list could not be read is said with it.
        let nets = super::circuit::net_names(&session);
        Arc::from(match target_and_pins(&session, &controller) {
            Ok((target, _, pins)) => match fw::wired(&target, &pins, nets.as_ref().ok()) {
                Ok(()) if target.transport == "radio" => {
                    "radio build · not held to the sheet's nets · the vendor radio stack needs its \
                     own dependency review"
                        .to_owned()
                }
                Ok(()) => "every pin is on an actual net of the sheet".to_owned(),
                Err(why) => match &nets {
                    Err(no_nets) => format!("not ready · {why} · {no_nets}"),
                    Ok(_) => format!("not ready · {why}"),
                },
            },
            Err(why) => format!("not ready · {why}"),
        })
    });
}

/// `Map pin`: one signal of the selected controller's pin map, conflicts explained first.
fn map_pin(shared: &Shared, signal: &str, gpio: &str, role: &str, net: &str) -> String {
    let (_, controller) = match current(shared) {
        Ok(found) => found,
        Err(why) => return why,
    };
    let Ok(number) = gpio.trim().trim_start_matches("GPIO").parse::<u8>() else {
        return format!("`{gpio}` is not a GPIO number");
    };
    let result = (|| {
        let role = fw::role(role)?;
        let mut session = shared.session.borrow_mut();
        let (_, chip, _) = target_and_pins(&session, &controller)?;
        let pins = member(&session, &controller, "pins.json")?;
        let net = (!net.trim().is_empty()).then_some(net);
        let bytes = fw::map_pin(&pins, chip, signal, number, role, net)?;
        apply_pins(&mut session, &controller, bytes)
    })();
    if let Err(why) = result {
        return format!("The pin map was not changed: {why}");
    }
    *shared.work.contents.borrow_mut() = super::project::staged_contents(&shared.session.borrow());
    format!("Mapped {signal} to GPIO{number}. Results from before this change are stale.")
}

/// One edit, including undo and redo. A refused assignment changes neither file.
fn apply_pins(session: &mut Session, controller: &Controller, bytes: Vec<u8>) -> Result<(), String> {
    use lince_ailuros_project::session::Edit;
    let (_, chip, old) = target_and_pins(session, controller)?;
    let new = PinBindings::read(&bytes, chip)?;
    let main = member(session, controller, "src/main.rs")?;
    let mapped = lince_ailuros::project::c3::pins::remap(&main, &old, &new)?;
    let mut changes = vec![Edit::Source { path: controller.path("pins.json"), bytes }];
    if main != mapped {
        changes.push(Edit::Source { path: controller.path("src/main.rs"), bytes: mapped });
    }
    let preview = session.preview(&Edit::Batch(changes)).map_err(|e| e.to_string())?;
    session.apply(preview).map_err(|e| e.to_string())?;
    Ok(())
}

/// The installation or enrollment Karma gave back to the project ([`origin`]), as evidence for the
/// board revision the project describes now ([`fw::origin::standing`]): passed on that very
/// revision, stale on any other, moving to Custom included, even when the same source builds.
/// `None` when no such record is kept, or for another stage.
fn device_evidence(session: &Session, controller: &Controller, stage: Stage) -> Option<String> {
    let file = match stage {
        Stage::Installation => fw::origin::INSTALLATION_FILE,
        Stage::Enrollment => fw::origin::ENROLLMENT_FILE,
        _ => return None,
    };
    let bytes = session.bytes_of(&controller.path(file))?;
    let record = match fw::origin::ProjectRecord::read(bytes) {
        Ok(record) => record,
        Err(why) => return Some(format!("unreadable · {why}")),
    };
    let current = match session.bytes_of(&controller.path(revision::REVISION)) {
        None => None,
        Some(bytes) => match revision::Revision::parse(bytes).and_then(|r| r.bound()) {
            Ok(bound) => Some(bound),
            Err(why) => return Some(format!("stale · the board revision does not read: {why}")),
        },
    };
    Some(match fw::origin::standing(&record, current.as_ref()) {
        Ok(line) => format!("passed · {line}"),
        Err(why) => format!("stale · {why}"),
    })
}

/// The five results of the selected controller's firmware, each on its own line.
fn results(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    caption(w, section, "Firmware results");
    for stage in Stage::ALL {
        let v = view.clone();
        look::status(w, section, stage.name(), move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none · no project opened");
            };
            let _ = w.get(shared.turn);
            let (_, controller) = match current(&shared) {
                Ok(found) => found,
                Err(why) => return Arc::from(why),
            };
            if let Some(line) = device_evidence(&shared.session.borrow(), &controller, stage) {
                return Arc::from(line);
            }
            let now = {
                let session = shared.session.borrow();
                let source = sources_now(&session, &controller);
                if stage == Stage::TargetBuild {
                    build::target_digest(&session, &controller, &source)
                } else {
                    source
                }
            };
            let kept = firmware(w);
            let results = kept.results.borrow();
            let line = results
                .iter()
                .find(|(project, folder, _)| *project == shared.project && *folder == controller.folder)
                .map(|(_, _, results)| results.line(stage, &now))
                .unwrap_or_else(|| Results::default().line(stage, &now));
            if stage == Stage::Simulation
                && let Some(note) = emulator_note(&shared.session.borrow(), &controller)
            {
                return Arc::from(format!("{line} · {note}"));
            }
            Arc::from(line)
        });
    }
}

/// What the Simulation line adds when no emulator speaks for the target image (Ailuros 14,
/// existing projects: "A missing emulator must leave source editing and host tests available"):
/// the chip, the reason, and that host tests, the target build and the IDE never wait on one.
/// `None` when an emulator does, or when the target does not read.
fn emulator_note(session: &Session, controller: &Controller) -> Option<String> {
    let (target, _, _) = target_and_pins(session, controller).ok()?;
    let why = lince_ailuros::project::c3::emulation::emulator_for(&target.chip).err()?;
    Some(format!(
        "no emulator for the {} image: {why}. Run host tests, Build target and Edit in IDE stay \
         available; Build for emulation runs only the portable half",
        target.chip
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_package::write::Expectation;
    use lince_ailuros_project::session::{SaveOutcome, Seed};
    use lince_scene::ids::SlotId;

    /// Two real placements of one part design, through `placements::place_in` (`Place in
    /// Workspace`), and their slots.
    fn two_placements(session: &mut Session) -> (lince_scene::ids::RevisionId, [SlotId; 2]) {
        let project = session.project().clone();
        let (design, placed) =
            super::super::placements::place_in(session, &project, None, "Head", 2)
                .expect("the placements are published");
        let ObjectKey::Definition(design) = design.key else {
            panic!("a design reference")
        };
        let slot = |object: &lince_ailuros_project::objects::ObjectRef| match object.key {
            ObjectKey::Placement(slot) => slot,
            _ => panic!("a placement reference"),
        };
        (design, [slot(&placed[0]), slot(&placed[1])])
    }

    /// `Define connector` on `design`, as Ailuros 02 records it: J1 with a GPIO contact, which
    /// makes every placement of the design a controller.
    fn give_gpio(session: &mut Session, design: lince_scene::ids::RevisionId) {
        use lince_ailuros_project::connectors::{Change, Connector, Evidence, Exact, Frame, Gender};
        let zero = Exact(lince_scene::doc::Decimal {
            mantissa: 0,
            scale: 0,
        });
        let evidence = Evidence {
            source: "controller datasheet".to_owned(),
            revision: 1,
        };
        let edit = lince_ailuros_project::session::Edit::Connector(Change::Define(Connector {
            design,
            name: "J1".to_owned(),
            gender: Gender::Plug,
            keyed: true,
            mechanics: Default::default(),
            terms: Default::default(),
            frame: Frame {
                origin: [zero; 3],
                turn: [zero; 3],
            },
            contacts: connectors::parse_contacts("1 IO9 gpio; 2 GND return", &evidence)
                .expect("the contacts read"),
        }));
        let preview = session.preview(&edit).expect("the edit previews");
        session.apply(preview).expect("the connector is defined");
    }

    /// Ailuros 14, Add Rust firmware on a controller placement: a placement whose design has no
    /// GPIO contact is refused with nothing staged; once its design has one (02, `Define
    /// connector`) the Cargo project is staged under `firmware/head/` as editable sources, a
    /// second add and an existing folder are refused with nothing staged, the target and pin edits
    /// stage only what they change, and the whole project saves and reopens byte for byte with its
    /// controller record.
    #[test]
    fn firmware_add_rust_project() {
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let (design, [slot, other_slot]) = two_placements(&mut session);
        let placement = slot.to_string();
        let plain = add_in(&mut session, slot, &placement, "Head").expect_err("not a controller");
        assert!(plain.contains("is not a controller"), "{plain}");
        assert!(session.bytes_of(fw::PATH).is_none(), "nothing staged");
        give_gpio(&mut session, design);
        let controller =
            add_in(&mut session, slot, &placement, "Head").expect("firmware is added");
        assert_eq!(controller.folder, "head");
        for file in ["Cargo.toml", "Cargo.lock", "src/main.rs", "target.json", "pins.json"] {
            let staged = session
                .sources()
                .get(&controller.path(file))
                .unwrap_or_else(|| panic!("{file} is staged"));
            assert_eq!(staged.role, lince_ailuros_package::Role::Source, "{file}");
        }
        let again =
            add_in(&mut session, slot, &placement, "Head").expect_err("one project a placement");
        assert!(again.contains("already has"), "{again}");

        // An existing folder is never overwritten, and a refused add stages nothing.
        let other = other_slot.to_string();
        session
            .stage_source("firmware/head-2/Cargo.toml", b"[package]\n".to_vec(), lince_ailuros_package::Role::Source)
            .expect("a hand-made file");
        let before = session.bytes_of(fw::PATH).map(<[u8]>::to_vec);
        let refused =
            add_in(&mut session, other_slot, &other, "Head").expect_err("head-2 is taken");
        assert!(refused.contains("never overwritten"), "{refused}");
        assert_eq!(session.bytes_of(fw::PATH).map(<[u8]>::to_vec), before);
        assert!(session.bytes_of("firmware/head-2/pins.json").is_none());

        // The target and the pins, as the Inspector edits them, with the sources digest moving.
        let digest = sources_now(&session, &controller);
        let (target, chip, _) = target_and_pins(&session, &controller).expect("readable");
        assert_eq!((target.transport.as_str(), chip), ("wired", Chip::Esp32C3));
        let pins = member(&session, &controller, "pins.json").unwrap();
        let mapped = fw::map_pin(&pins, chip, "indicator", 9, lince_ailuros::project::c3::PinRole::Output, Some("LED"))
            .expect("GPIO9 is free");
        let main = member(&session, &controller, "src/main.rs").unwrap();
        apply_pins(&mut session, &controller, mapped.clone()).expect("staged");
        let updated = String::from_utf8(member(&session, &controller, "src/main.rs").unwrap()).unwrap();
        assert!(updated.contains("let pin_indicator = peripherals.GPIO9; // output"));
        assert!(!updated.contains("peripherals.GPIO8"));
        session.undo().unwrap();
        assert_eq!(member(&session, &controller, "pins.json").unwrap(), pins);
        assert_eq!(member(&session, &controller, "src/main.rs").unwrap(), main);
        assert_eq!(sources_now(&session, &controller), digest);
        session.redo().unwrap();
        assert_eq!(member(&session, &controller, "src/main.rs").unwrap(), updated.as_bytes());
        assert_ne!(sources_now(&session, &controller), digest, "results go stale");
        let (_, _, pins) = target_and_pins(&session, &controller).unwrap();
        assert_eq!(pins.by_signal["indicator"].gpio, 9);
        assert!(fw::wired(&target, &pins, None).unwrap_err().contains("no net list"));

        let dir = tempfile::tempdir().expect("a scratch directory");
        let path = dir.path().join("Bench.ailuros");
        let outcome = session
            .save_revision(&path, Expectation::absent())
            .expect("the save");
        assert!(matches!(outcome, SaveOutcome::Saved { .. }), "{outcome:?}");
        let saved: Vec<(String, Vec<u8>)> = session
            .sources()
            .iter()
            .filter(|(p, _)| p.starts_with("firmware/"))
            .map(|(p, s)| (p.clone(), s.bytes.clone()))
            .collect();
        drop(session);
        let mut archive = Archive::open_path(&path).expect("the archive opens");
        let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
        drop(archive);
        let read: Vec<(String, Vec<u8>)> = reopened
            .sources()
            .iter()
            .filter(|(p, _)| p.starts_with("firmware/"))
            .map(|(p, s)| (p.clone(), s.bytes.clone()))
            .collect();
        assert_eq!(read, saved, "every firmware file reads back byte for byte");
        assert_eq!(
            controllers(&reopened).unwrap().of(&placement),
            Some(&controller)
        );
        assert_eq!(member(&reopened, &controller, "pins.json").unwrap(), mapped);
    }

    /// 14, existing projects: "A missing emulator must leave source editing and host tests
    /// available." No emulator speaks for the builder's C3 image. The Simulation line says so for
    /// the target it reads, and an IDE save, the host tests and the target build go on, each asked
    /// of the edited source. Emulation alone waits on an emulator.
    #[test]
    fn a_missing_emulator_leaves_editing_host_tests_and_the_target_build() {
        use lince_ailuros::project::c3::emulation;
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let (design, [slot, _]) = two_placements(&mut session);
        give_gpio(&mut session, design);
        let controller =
            add_in(&mut session, slot, &slot.to_string(), "Head").expect("firmware is added");

        let (target, _, _) = target_and_pins(&session, &controller).expect("the target reads");
        assert_eq!(target.chip, "esp32c3");
        let missing = emulation::emulator_for(&target.chip).expect_err("no emulator for a C3");
        let note = emulator_note(&session, &controller).expect("the Simulation line says so");
        assert!(note.contains("esp32c3") && note.contains(&missing), "{note}");
        assert!(note.contains("Run host tests") && note.contains("Edit in IDE"), "{note}");

        // Edit in IDE: its save stages the edit in the project, with Undo.
        let path = controller.path("src/sample.rs");
        let edited = super::super::members::text_in(&session, &path).expect("the source reads")
            + "\n// edited with no emulator\n";
        assert!(super::super::members::stage_in(&mut session, &path, &edited).expect("staged"));
        assert_eq!(session.bytes_of(&path), Some(edited.as_bytes()));

        // The host tests and the target build are asked of the edited source.
        let host = build::host_tests_spec(&session, &controller).expect("host tests stay");
        assert_eq!(host.settings["files"][&path], edited.as_str());
        let built = build::spec(&session, &controller).expect("the target build stays");
        assert_eq!(built.settings["files"][&path], edited.as_str());

        // The emulator of the portable half speaks for its own chip only.
        emulation::emulator_for(emulation::EMULATED).expect("the RV32I subset is emulated");
    }
}
