//! Ailuros 15 in the Assembly: **System** and **Plan exchange** (the first Rust implementation
//! checkbox of `institute/trails/final/ailuros/15-computing.lingua`).
//!
//! **System** joins the inventory of 03 to the power limits of 12 and the device identities of 14
//! ([`lince_ailuros_project::system::inventory`]) and shows the current host, the installed
//! modules and the service assignments. `State host` names the computer the project runs on;
//! `Link power part` says which part of `bench/power.json` a placement's module is; `Assign
//! service` and `Remove service` say where each service runs and which modules it needs. All of it
//! is kept in `assembly/system.json`, one guarded, undoable edit each.
//!
//! `Describe part` describes a module as an independently replaceable part — a host, removable
//! storage, a display, a sensor head, a network adapter or a drive controller — with its
//! processor architecture, usable memory, boot dependencies, storage capacity, drivers, link
//! capabilities and whether it keeps running when the host stops; a field left empty stays
//! unknown and is shown so. With the host offline, `Unavailable while offline` takes down every
//! part that stops with it and says which parts nobody knows about.
//!
//! **Plan exchange** proposes a replacement: the outgoing placement, the incoming unit and its
//! profile, and why. `Unavailable while offline` previews, for the typed placement and before
//! anything is taken offline, what stops: its observations, every module the power network feeds
//! through it and every service that runs on or needs any of them
//! ([`lince_ailuros_project::system::offline`]).

pub(crate) mod exchange;
mod discovery;
mod services;

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::session::Session;
use lince_ailuros_project::system::{
    self, Exchange, HOST, Host, Inventory, Part, PartKind, Service, SystemRecord,
};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::power::{self as power_view, stage};
use super::{Castle, Shared, caption, group};

fn system_of(session: &Session) -> Result<SystemRecord, String> {
    SystemRecord::read(session.bytes_of(system::PATH)).map_err(|e| e.to_string())
}

fn keep(session: &mut Session, record: &SystemRecord, what: &str) -> Result<(), String> {
    let bytes = record.bytes().map_err(|e| e.to_string())?;
    stage(session, system::PATH, bytes, what)
}

/// A project may narrow the existing local receiver permission. It can
/// never confer permission on a connection or identify an unknown unit.
pub(super) fn allows_observation(session:&Session, placement:&str, unit:&str, enrolled:Option<&str>, kind:&str)->Result<(),String>{
    let requirements=system_of(session)?.sockets;
    if let Some(socket)=requirements.iter().find(|s|s.placement==placement){
        if socket.identity!=unit && Some(socket.identity.as_str())!=enrolled {
            return Err(format!("The unit at {placement} differs from the intended identity. Review Module requirements."));
        }
        if !socket.permitted.contains(kind) {
            return Err(format!("The project does not permit {kind} at {placement}. Review Module requirements."));
        }
    }
    Ok(())
}

/// The record and the joined inventory `session` holds now.
pub(crate) fn inventory_in(session: &Session) -> Result<(SystemRecord, Inventory), String> {
    let record = system_of(session)?;
    let inventory = system::inventory(session, &record).map_err(|e| e.to_string())?;
    Ok((record, inventory))
}

/// The inventory entry of the module bound at `placement`, as System shows it.
pub(crate) fn module_in(session: &Session, placement: &str) -> Result<system::Module, String> {
    let (_, inventory) = inventory_in(session)?;
    inventory
        .module(placement.trim())
        .cloned()
        .ok_or_else(|| format!("the assembly has no module at {:?}", placement.trim()))
}

/// States the host the project runs on.
pub(crate) fn set_host_in(
    session: &mut Session,
    name: &str,
    architecture: &str,
    os: &str,
) -> Result<String, String> {
    let mut record = system_of(session)?;
    record
        .set_host(Host {
            name: name.to_owned(),
            architecture: architecture.to_owned(),
            os: os.to_owned(),
        })
        .map_err(|e| e.to_string())?;
    keep(session, &record, "State host")?;
    Ok(format!("Host stated: {}", system::host_line(&record)))
}

/// Links `placement`'s module to the power part `part`, which `bench/power.json` must state.
pub(crate) fn link_power_in(
    session: &mut Session,
    placement: &str,
    part: &str,
) -> Result<String, String> {
    let power = lince_ailuros_project::power::record::PowerRecord::read(
        session.bytes_of(lince_ailuros_project::power::record::PATH),
    )
    .map_err(|e| e.to_string())?;
    let part = part.trim();
    let stated = power.load_of(part).is_some()
        || power.converter(part).is_some()
        || power.supply.as_ref().is_some_and(|s| s.plus.part == part);
    if !stated {
        return Err(format!(
            "{part} is no load, converter or source of bench/power.json: state it in the Power \
             section first"
        ));
    }
    let mut record = system_of(session)?;
    record
        .link_power(placement, part)
        .map_err(|e| e.to_string())?;
    keep(session, &record, "Link power part")?;
    Ok(format!("{} is power part {part}.", placement.trim()))
}

/// Assigns `service` to run on `runs_on` ([`HOST`] or a module's placement), needing the modules
/// at `needs` (placements separated by commas).
pub(crate) fn assign_in(
    session: &mut Session,
    service: &str,
    runs_on: &str,
    needs: &str,
) -> Result<String, String> {
    let (mut record, inventory) = inventory_in(session)?;
    let known = |p: &str| p == HOST || inventory.module(p).is_some();
    let runs_on = runs_on.trim();
    if !known(runs_on) {
        return Err(format!(
            "{runs_on:?} is neither the host nor a module of the assembly"
        ));
    }
    let needs: Vec<String> = needs
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect();
    if let Some(unknown) = needs.iter().find(|n| !known(n)) {
        return Err(format!("{unknown:?} is no module of the assembly"));
    }
    record
        .assign(Service {
            service: service.to_owned(),
            runs_on: runs_on.to_owned(),
            needs,
        })
        .map_err(|e| e.to_string())?;
    keep(session, &record, "Assign service")?;
    Ok(format!("Services: {}", system::services_line(&record)))
}

/// Removes `service`.
pub(crate) fn unassign_in(session: &mut Session, service: &str) -> Result<String, String> {
    let mut record = system_of(session)?;
    record.unassign(service).map_err(|e| e.to_string())?;
    keep(session, &record, "Remove service")?;
    Ok(format!("Services: {}", system::services_line(&record)))
}

/// What stops while the module at `placement` (or the host) is offline.
pub(crate) fn offline_in(session: &Session, placement: &str) -> Result<Vec<String>, String> {
    let (record, inventory) = inventory_in(session)?;
    let power = lince_ailuros_project::power::record::PowerRecord::read(
        session.bytes_of(lince_ailuros_project::power::record::PATH),
    )
    .map_err(|e| e.to_string())?;
    let account = power_view::account_in(session, None);
    let account = match &account {
        Ok(a) => Ok(a),
        Err(why) => Err(why.as_str()),
    };
    system::offline(&record, &inventory, &power, account, placement).map_err(|e| e.to_string())
}

/// Proposes taking `outgoing`'s module out for `unit` of `profile`, and answers the proposal with
/// what would stop while it is offline.
pub(crate) fn plan_in(
    session: &mut Session,
    outgoing: &str,
    unit: &str,
    profile: &str,
    reason: &str,
) -> Result<String, String> {
    let (mut record, inventory) = inventory_in(session)?;
    if inventory.module(outgoing.trim()).is_none() {
        return Err(format!(
            "the assembly has no module at {:?} to exchange",
            outgoing.trim()
        ));
    }
    record
        .plan(Exchange {
            outgoing: outgoing.trim().to_owned(),
            incoming_unit: unit.trim().to_owned(),
            incoming_profile: profile.trim().to_owned(),
            reason: reason.trim().to_owned(),
        })
        .map_err(|e| e.to_string())?;
    keep(session, &record, "Plan exchange")?;
    let lost = offline_in(session, outgoing)?;
    Ok(format!(
        "Planned: {} · unavailable while offline: {}",
        system::exchange_line(&record, &inventory),
        lost.join(" · ")
    ))
}

/// Describes a module as a replaceable part, from the typed fields: `kind` as [`PartKind::id`]
/// names it, memory in MiB, storage in GiB, boot dependencies, drivers and links separated by
/// `;`, `keeps_running` as `yes`, `no` or empty for unknown. An empty field stays unknown.
pub(crate) fn describe_in(
    session: &mut Session,
    [placement, kind, architecture, memory_mib, boot, storage_gib, drivers, links, keeps, source]: &[String; 10],
) -> Result<String, String> {
    let size = |text: &str, name: &str, unit: f64| -> Result<Option<u64>, String> {
        if text.trim().is_empty() {
            return Ok(None);
        }
        match text.trim().parse::<f64>() {
            Ok(v) if v.is_finite() && v > 0.0 && v * unit < 1.8e19 => Ok(Some((v * unit).round() as u64)),
            _ => Err(format!("{name}: {text:?} is not a positive size")),
        }
    };
    let list = |text: &str| -> Vec<String> {
        text.split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let keeps_running = match keeps.trim() {
        "" => None,
        "yes" => Some(true),
        "no" => Some(false),
        other => return Err(format!("Keeps running: {other:?} is not yes, no or empty")),
    };
    let part = Part {
        placement: placement.trim().to_owned(),
        kind: PartKind::parse(kind).map_err(|e| e.to_string())?,
        architecture: Some(architecture.trim().to_owned()).filter(|a| !a.is_empty()),
        memory_bytes: size(memory_mib, "Memory (MiB)", 1_048_576.0)?,
        boot: list(boot),
        storage_bytes: size(storage_gib, "Storage (GiB)", 1_073_741_824.0)?,
        drivers: list(drivers),
        links: list(links),
        keeps_running,
        source: source.clone(),
    };
    let mut record = system_of(session)?;
    record.describe(part.clone()).map_err(|e| e.to_string())?;
    keep(session, &record, "Describe part")?;
    let described = record
        .parts
        .iter()
        .find(|p| p.placement == part.placement)
        .map_or_else(String::new, Part::text);
    Ok(format!("{}: {described}", part.placement))
}

/// Withdraws the proposal.
pub(crate) fn withdraw_in(session: &mut Session) -> Result<String, String> {
    let mut record = system_of(session)?;
    record.withdraw();
    keep(session, &record, "Withdraw exchange")?;
    Ok("The exchange is withdrawn.".to_owned())
}

/// The `Installed modules` line.
pub(crate) fn modules_line(inventory: &Inventory) -> String {
    if inventory.modules.is_empty() {
        return "no module: bind a device, record its firmware or link a power part".to_owned();
    }
    inventory
        .modules
        .iter()
        .map(system::Module::line)
        .collect::<Vec<_>>()
        .join(" | ")
}

fn field(w: &mut World, row: NodeIdx, name: &str, initial: &str, width: f32) -> NodeIdx {
    let column = look::column(w, row, 2.);
    caption(w, column, name);
    look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        initial,
        200,
    )
}

/// Says `said` and, when it is an answer, has every view read the project again.
fn done(w: &mut World, view: &Castle, shared: &Shared, said: Result<String, String>) {
    match said {
        Ok(said) => {
            *shared.work.contents.borrow_mut() =
                super::project::staged_contents(&shared.session.borrow());
            shared.changed(w);
            view.say(w, said);
        }
        Err(why) => view.say(w, why),
    }
}

/// Track the text itself. Typing a placement to preview an outage does
/// not edit the project and therefore never advances the project revision.
fn preview_text(w: &mut World, field: NodeIdx) -> Arc<str> {
    w.field_value(field).map(|(value, _)| value).unwrap_or_default()
}

/// A status line read from the project as it stands.
fn line(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    name: &str,
    read: impl Fn(&mut World, &Session) -> String + 'static,
) {
    let v = view.clone();
    look::status(w, section, name, move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let session = shared.session.borrow();
        Arc::from(read(w, &*session))
    });
}

/// A button that changes the project.
fn act(
    w: &mut World,
    row: NodeIdx,
    view: &Rc<Castle>,
    label: &str,
    run: impl Fn(&mut World, &mut Session) -> Result<String, String> + 'static,
) {
    let v = view.clone();
    look::button(w, row, label, move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open or start a project first.");
        };
        let said = run(w, &mut *shared.session.borrow_mut());
        done(w, &v, &shared, said);
    });
}

/// The System and Plan exchange sections of the Assembly.
pub(crate) fn controls(w: &mut World, column: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, column, "System");
    let row = look::wrap_row(w, section);
    let host = field(w, row, "Host name", "", 140.);
    let arch = field(w, row, "Host architecture", std::env::consts::ARCH, 80.);
    let os = field(w, row, "Host system", std::env::consts::OS, 80.);
    act(w, row, view, "State host", move |w, s| {
        let [name, arch, os] = [host, arch, os].map(|f| look::field_text(w, f));
        set_host_in(s, &name, &arch, &os)
    });
    let row = look::wrap_row(w, section);
    let placement = field(w, row, "Module placement", "", 120.);
    let part = field(w, row, "Power part", "", 70.);
    act(w, row, view, "Link power part", move |w, s| {
        let [placement, part] = [placement, part].map(|f| look::field_text(w, f));
        link_power_in(s, &placement, &part)
    });
    let row = look::wrap_row(w, section);
    let service = field(w, row, "Service", "", 140.);
    let runs_on = field(w, row, "Runs on (host or placement)", HOST, 120.);
    let needs = field(w, row, "Needs (placements)", "", 160.);
    act(w, row, view, "Assign service", move |w, s| {
        let [service, runs_on, needs] = [service, runs_on, needs].map(|f| look::field_text(w, f));
        assign_in(s, &service, &runs_on, &needs)
    });
    act(w, row, view, "Remove service", move |w, s| {
        unassign_in(s, &look::field_text(w, service))
    });
    let row = look::wrap_row(w, section);
    let described = [
        ("Part placement", 100.),
        ("Kind", 120.),
        ("Architecture", 80.),
        ("Memory (MiB)", 70.),
        ("Boots from", 120.),
        ("Storage (GiB)", 70.),
        ("Drivers", 140.),
        ("Links", 160.),
        ("Keeps running (yes/no)", 60.),
        ("Description source", 160.),
    ]
    .map(|(name, width)| field(w, row, name, "", width));
    act(w, row, view, "Describe part", move |w, s| {
        let typed = described.map(|f| look::field_text(w, f));
        describe_in(s, &typed)
    });
    line(w, section, view, "Current host", |_, session| {
        system_of(session).map_or_else(|why| why, |r| system::host_line(&r))
    });
    line(w, section, view, "Installed modules", |_, session| {
        inventory_in(session).map_or_else(|why| why, |(_, i)| modules_line(&i))
    });
    line(w, section, view, "Module at placement", move |w, session| {
        let typed = preview_text(w, placement);
        if typed.trim().is_empty() {
            return "type a module placement to see its inventory entry".to_owned();
        }
        module_in(session, &typed).map_or_else(|why| why, |m| m.line())
    });
    line(w, section, view, "Service assignments", |_, session| {
        system_of(session).map_or_else(|why| why, |r| system::services_line(&r))
    });

    exchange::controls(w, column, view);
    discovery::controls(w, column, view);
    let section = group(w, column, "Plan exchange");
    let row = look::wrap_row(w, section);
    let outgoing = field(w, row, "Outgoing placement", "", 120.);
    let unit = field(w, row, "Incoming unit", "", 100.);
    let profile = field(w, row, "Incoming profile", "", 140.);
    let reason = field(w, row, "Reason", "", 200.);
    act(w, row, view, "Plan exchange", move |w, s| {
        let [outgoing, unit, profile, reason] =
            [outgoing, unit, profile, reason].map(|f| look::field_text(w, f));
        plan_in(s, &outgoing, &unit, &profile, &reason)
    });
    act(w, row, view, "Withdraw exchange", |_, s| withdraw_in(s));
    line(w, section, view, "Proposed replacement", |_, session| {
        inventory_in(session).map_or_else(|why| why, |(r, i)| system::exchange_line(&r, &i))
    });
    line(w, section, view, "Unavailable while offline", move |w, session| {
        let typed = preview_text(w, outgoing);
        let placement = if typed.trim().is_empty() {
            match system_of(session).ok().and_then(|r| r.exchange) {
                Some(x) => x.outgoing,
                None => return "type the placement to take offline, or plan an exchange".into(),
            }
        } else {
            typed.to_string()
        };
        match offline_in(session, &placement) {
            Ok(lost) => format!("{}: {}", placement.trim(), lost.join(" · ")),
            Err(why) => why,
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::Role;
    use lince_ailuros_project::bench::{JumperDoc, LayoutDoc};
    use lince_ailuros_project::power::record::{
        self, Converter, ConverterKind, Figure, Pin, PowerRecord, SourceKind, Stated,
    };
    use lince_ailuros_project::session::Seed;
    use serde_json::json;

    /// The bench of 12's account: battery J1 on strips 1 and 6, the regulator U2 from strip 3 to
    /// strip 4, the head's supply U3 across strips 4 and 5, the camera's U1 across 3 and 5.
    const CONTACTS: &str = "part,pin,socket\nJ1,1,A1\nJ1,2,A6\nW1,1,B1\nW1,2,B3\nW2,1,B5\n\
                            W2,2,B6\nU1,1,C3\nU1,2,C5\nU2,1,D3\nU2,2,D5\nU2,3,D4\nU3,1,E4\n\
                            U3,2,E5\n";

    fn pin(label: &str) -> Pin {
        Pin::parse(label).unwrap()
    }

    /// A project of the builder's own: the bench, its power record, the camera and the head
    /// bound in 03, and the head's firmware installed and enrolled in 14.
    fn computer() -> Session {
        let (mut session, _) =
            Session::new_project("Computer", Seed::Experiment).expect("a project");
        let mut layout = LayoutDoc::strips("power", 6, "ABCDE", 2_540_000).unwrap();
        for (id, part) in [(1, "W1"), (2, "W2")] {
            let jumper = JumperDoc {
                part: part.to_owned(),
                bends: Vec::new(),
                rgb: [200, 0, 0],
            };
            layout.define_jumper(id, jumper).unwrap();
        }
        let mut power = PowerRecord::default();
        power
            .set_source(SourceKind::Battery, pin("J1.1"), pin("J1.2"), 5.0, "pack label")
            .unwrap();
        for hole in [
            "A1", "B1", "B3", "C3", "D3", "C5", "D5", "B5", "B6", "A6", "D4", "E4", "E5",
        ] {
            power.set_contact(hole, 0.01, Stated::Measured, "meter").unwrap();
        }
        for part in ["W1", "W2"] {
            power
                .set_conductor(part, record::ConductorKind::Jumper, None, 0.01, (Stated::Measured, "meter"))
                .unwrap();
        }
        power
            .declare_load(pin("U1.1"), pin("U1.2"), 0.5, Some(4.8), "camera datasheet")
            .unwrap();
        power
            .declare_load(pin("U3.1"), pin("U3.2"), 0.2, None, "head datasheet")
            .unwrap();
        power
            .set_converter(Converter {
                part: "U2".to_owned(),
                kind: ConverterKind::Linear,
                input: pin("U2.1"),
                input_return: pin("U2.2"),
                output: pin("U2.3"),
                output_return: pin("U2.2"),
                volts: 3.3,
                efficiency: None,
                idle_amps: None,
                startup_amps: None,
                max_amps: Some(Figure::new(0.25, (Stated::Measured, "regulator datasheet"), None)),
                source: "regulator datasheet".to_owned(),
                revision: 0,
            })
            .unwrap();
        let devices = json!({
            "schema": "lince.bench-devices/2",
            "bindings": [
                {
                    "placement": "cam", "profile": "usb-camera", "camera": "USB Camera",
                    "unit": "A", "kind": "camera", "session": 1, "retention": "nothing"
                },
                {
                    "placement": "head", "profile": "esp32c3", "device": "e_1", "signal": "r_e_1",
                    "unit": "T", "kind": "scalar", "session": 1, "retention": "nothing"
                }
            ],
            "interfaces": [
                {
                    "placement": "cam", "kind": "camera", "content_type": "image/jpeg",
                    "max_age_ms": 100, "max_frame": [1920, 1080]
                },
                {
                    "placement": "head", "kind": "scalar", "content_type": "text/decimal",
                    "max_age_ms": 2000
                }
            ]
        });
        let installation = json!({
            "schema": "ailuros.firmware-installation/1",
            "project": "project-1",
            "placement": "head",
            "folder": "head",
            "revision": "rev-1",
            "board_revision": { "label": "head-c3 r2", "sha384": "cd".repeat(48) },
            "artifact_fingerprint": "f1",
            "chip": "esp32c3",
            "device_mac": "aa:bb",
            "images": [[0, "ab".repeat(48)]],
            "started": "app_main started",
            "authorized": "probed",
            "evidence": "written",
            "at": "t"
        });
        let enrollment = json!({
            "schema": "ailuros.firmware-enrollment/1",
            "project": "project-1",
            "placement": "head",
            "folder": "head",
            "revision": "rev-1",
            "board_revision": { "label": "head-c3 r2", "sha384": "cd".repeat(48) },
            "device_uid": "e_1",
            "device_revision": 3,
            "public_key": "pk",
            "authorized": "this Cell",
            "evidence": "saved",
            "at": "t"
        });
        let json = |v: &serde_json::Value| serde_json::to_vec_pretty(v).unwrap();
        for (path, bytes) in [
            ("bench/layout.json", layout.write().unwrap()),
            ("bench/contacts.csv", CONTACTS.as_bytes().to_vec()),
            (record::PATH, power.bytes().unwrap()),
            ("bench/devices.json", json(&devices)),
            ("firmware/head/installation.json", json(&installation)),
            ("firmware/head/enrollment.json", json(&enrollment)),
        ] {
            session.stage_source(path, bytes, Role::Source).unwrap();
        }
        session
    }

    /// 15, "Join the inventory from 03 to the power limits in 12 and device identities in 14.
    /// Add **System** and **Plan exchange** to the assembly. Show the current host, installed
    /// modules, service assignments and proposed replacement. Preview unavailable functions
    /// before taking a unit offline."
    ///
    /// The builder's route: State host; Link power part cam → U1, head → U3, reg → U2; Assign
    /// service "capture" on the host needing cam, "readings" on the host needing head, "loop" on
    /// head; Plan exchange of reg. Worked by hand from the bench: U3 is fed only through U2, so
    /// with reg offline the head loses power, its scalar readings stop, "readings" (needs head)
    /// and "loop" (runs on head) stop, and the camera, U1 fed straight from the battery, keeps
    /// "capture". With the host offline, every service on the host stops and "loop" keeps
    /// running on the head.
    #[test]
    fn join_the_inventory_and_preview_an_exchange() {
        let mut session = computer();
        let said = set_host_in(&mut session, "desk computer", "riscv64", "linux").unwrap();
        assert!(said.contains("desk computer (riscv64 linux)"), "{said}");
        for (placement, part) in [("cam", "U1"), ("head", "U3"), ("reg", "U2")] {
            link_power_in(&mut session, placement, part).unwrap();
        }
        assert!(link_power_in(&mut session, "cam", "U9").is_err(), "U9 is not in 12");

        // The joined inventory: 03's binding, 14's identities and 12's limits per placement.
        let head = module_in(&session, "head").unwrap();
        assert_eq!(head.binding.as_ref().unwrap().unit, "T");
        assert_eq!(head.installations[0].1.device_mac, "aa:bb");
        assert_eq!(head.enrollments[0].1.device_uid, "e_1");
        let line = head.line();
        for said in [
            "unit T (esp32c3, Karma device e_1, signal r_e_1, session 1)",
            "expects scalar readings text/decimal at most 2000 ms old",
            "installed f1 on esp32c3 aa:bb (firmware/head/installation.json)",
            "power U3: load drawing 0.2 A, least rail unknown, idle draw unknown",
        ] {
            assert!(line.contains(said), "{said} in {line}");
        }
        let reg = module_in(&session, "reg").unwrap();
        assert!(reg.line().contains("no device bound"));
        assert!(reg.line().contains("linear converter holding 3.3 V, output limit 0.25 A"));

        assert!(assign_in(&mut session, "capture", HOST, "cam").is_ok());
        assert!(assign_in(&mut session, "readings", HOST, "head").is_ok());
        assert!(assign_in(&mut session, "loop", "head", "").is_ok());
        assert!(assign_in(&mut session, "ghost", "nowhere", "").is_err());
        let (record, inventory) = inventory_in(&session).unwrap();
        assert_eq!(
            system::services_line(&record),
            "capture runs on host, needs cam · loop runs on head · readings runs on host, needs head"
        );
        assert_eq!(inventory.modules.len(), 3);

        // The preview comes before anything is planned, and again with the plan.
        let lost = offline_in(&session, "reg").unwrap();
        assert_eq!(
            lost,
            [
                "head: loses power through U2 (reg)",
                "head: its scalar readings (text/decimal) stop",
                "service loop: runs on head",
                "service readings: needs head",
            ]
        );
        let said = plan_in(&mut session, "reg", "SN-7", "esp32c3", "the regulator runs hot");
        let said = said.unwrap();
        assert!(said.contains("reg: no bound unit out, unit SN-7 (esp32c3) in"), "{said}");
        assert!(said.contains("service readings: needs head"), "{said}");
        let (record, inventory) = inventory_in(&session).unwrap();
        let line = system::exchange_line(&record, &inventory);
        assert!(line.contains("because the regulator runs hot"), "{line}");
        assert!(line.contains("the placement states no expected interface"), "{line}");
        // A camera placement planned with a scalar head says the interface must change.
        plan_in(&mut session, "cam", "B", "esp32c3", "trial").unwrap();
        let (record, inventory) = inventory_in(&session).unwrap();
        let line = system::exchange_line(&record, &inventory);
        assert!(line.contains("observes scalar readings where the placement expects camera"));

        let lost = offline_in(&session, HOST).unwrap();
        assert_eq!(lost, ["service capture: runs on host", "service readings: runs on host"]);
        let lost = offline_in(&session, "cam").unwrap();
        assert_eq!(lost, ["cam: its camera frames (image/jpeg) stop", "service capture: needs cam"]);

        // Kept with the project.
        let kept = SystemRecord::read(session.bytes_of(system::PATH)).unwrap();
        assert_eq!(kept, record);
        assert_eq!(kept.host.as_ref().unwrap().architecture, "riscv64");
        withdraw_in(&mut session).unwrap();
        assert!(system_of(&session).unwrap().exchange.is_none());
    }

    fn typed(fields: [&str; 10]) -> [String; 10] {
        fields.map(str::to_owned)
    }

    /// Boot, power and host dependencies can cross each other. The independent
    /// controller keeps its own loop, but its upload requires the sensor head.
    #[test]
    fn a_missing_boot_card_reaches_the_regulator_and_the_host_alias() {
        let mut s = computer();
        for row in [
            ["desk", "host", "riscv64", "1024", "sd", "", "", "", "", "manual"],
            ["sd", "removable-storage", "", "", "", "64", "", "", "no", "label"],
            ["reg", "drive-controller", "", "", "own firmware", "", "", "", "", "manual"],
            ["head", "sensor-head", "", "", "own firmware", "", "", "", "yes", "manual"],
            ["loop", "drive-controller", "", "", "own firmware", "", "", "", "yes", "manual"],
        ] {
            describe_in(&mut s, &typed(row)).unwrap();
        }
        link_power_in(&mut s, "reg", "U2").unwrap();
        link_power_in(&mut s, "head", "U3").unwrap();
        for (name, host, needs) in [
            ("Cell", HOST, ""),
            ("Workspace", "desk", ""),
            ("Telemetry", "reg", ""),
            ("Upload", "loop", "head"),
            ("Independent", "loop", ""),
        ] {
            assign_in(&mut s, name, host, needs).unwrap();
        }
        let before = s.bytes_of(system::PATH).unwrap().to_owned();
        let outage = offline_in(&s, "sd").unwrap();
        for line in [
            "desk: cannot boot without sd",
            "reg: whether it keeps running without the host is unknown",
            "head: loses power through U2 (reg)",
            "service Cell: runs on host",
            "service Workspace: runs on desk",
            "service Telemetry: runs on reg",
            "service Upload: needs head",
        ] {
            assert!(outage.iter().any(|m| m == line), "{line} absent from {outage:?}");
        }
        assert!(!outage.iter().any(|m| m.contains("Independent")));
        assert_eq!(offline_in(&s, "desk").unwrap(), offline_in(&s, HOST).unwrap());
        assert_eq!(s.bytes_of(system::PATH).unwrap(), &before[..]);
    }

    /// 15, "Describe a host, removable storage, display, sensor head, network adapter and drive
    /// controllers as independently replaceable parts. Record processor architecture, usable
    /// memory, boot dependencies, storage capacity, drivers, link capabilities and which parts
    /// can keep running when the host stops."
    ///
    /// The builder's route: Describe part for each of the six, then the preview with the host
    /// offline. Worked by hand: 8192 MiB is 8 GiB and 64 GiB is 64 GiB; the head and the drive
    /// controller hold their own firmware and keep running, the display and the storage stop
    /// with the host, the adapter's behaviour is unstated and so said as unknown. The head's
    /// "readings" service runs on the host and stops; its "loop" runs on the head and continues.
    #[test]
    fn describe_replaceable_parts_and_what_keeps_running_without_the_host() {
        let mut session = computer();
        for (placement, part) in [("head", "U3"), ("reg", "U2")] {
            link_power_in(&mut session, placement, part).unwrap();
        }
        let rows = [
            ["desk", "host", "riscv64", "8192", "sd", "", "", "USB 2.0 480 Mbit/s", "", "board manual"],
            ["sd", "removable-storage", "none", "", "", "64", "", "SDIO", "no", "card label"],
            ["screen", "display", "none", "", "desk", "", "drm-panel", "HDMI 1.4", "no", "manual"],
            ["head", "sensor-head", "riscv32", "0.390625", "own firmware", "4", "", "UART 115200; Wi-Fi 802.11n", "yes", "datasheet"],
            ["nic", "network-adapter", "", "", "desk", "", "r8152", "USB 2.0; Ethernet 100 Mbit/s", "", "box"],
            ["drives", "drive-controller", "riscv32", "", "own firmware", "", "", "CAN 500 kbit/s", "yes", "datasheet"],
        ];
        for row in rows {
            describe_in(&mut session, &typed(row)).unwrap();
        }
        let line = module_in(&session, "desk").unwrap().line();
        for said in [
            "host · architecture riscv64 · memory 8 GiB · boots from sd · storage unknown",
            "links USB 2.0 480 Mbit/s",
            "whether it keeps running without the host is unknown",
        ] {
            assert!(line.contains(said), "{said} in {line}");
        }
        let head = module_in(&session, "head").unwrap().line();
        assert!(head.contains("memory 400 KiB · boots from own firmware · storage 4 GiB"), "{head}");
        assert!(head.contains("links UART 115200, Wi-Fi 802.11n · keeps running"), "{head}");
        assert!(head.contains("unit T (esp32c3"), "joined with 03: {head}");
        let nic = module_in(&session, "nic").unwrap().line();
        assert!(nic.contains("network-adapter · architecture unknown · memory unknown"), "{nic}");
        assert_eq!(inventory_in(&session).unwrap().1.modules.len(), 8, "cam and reg too");

        // Refusals: an unknown kind, a size of nothing, a yes-or-no that is neither.
        let mut bad = rows[0];
        bad[1] = "toaster";
        assert!(describe_in(&mut session, &typed(bad)).is_err());
        let mut bad = rows[0];
        bad[3] = "0";
        assert!(describe_in(&mut session, &typed(bad)).is_err());
        let mut bad = rows[0];
        bad[8] = "maybe";
        assert!(describe_in(&mut session, &typed(bad)).is_err());

        assign_in(&mut session, "readings", HOST, "head").unwrap();
        assign_in(&mut session, "loop", "head", "").unwrap();
        let lost = offline_in(&session, HOST).unwrap();
        assert_eq!(
            lost,
            [
                "nic: whether it keeps running without the host is unknown",
                "screen: stops when the host stops",
                "sd: stops when the host stops",
                "service readings: runs on host",
            ]
        );
        // Taking the described host part offline is the same as the host.
        let by_part = offline_in(&session, "desk").unwrap();
        assert!(by_part.contains(&"screen: stops when the host stops".to_owned()));
        let kept = SystemRecord::read(session.bytes_of(system::PATH)).unwrap();
        assert_eq!(kept.parts.len(), 6);
        assert_eq!(kept.parts.iter().find(|p| p.placement == "sd").unwrap().storage_bytes, Some(64 << 30));
    }
}
