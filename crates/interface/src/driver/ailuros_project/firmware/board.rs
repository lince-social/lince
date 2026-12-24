//! **Board binding**: the selected controller occurrence bound to the verified board revision, and
//! each source assignment followed to its connector (`institute/trails/final/ailuros/14-firmware.lingua`,
//! "Bind the selected occurrence to the verified board revision, pin map, bus, clock, memory and
//! voltage domains. Follow a source assignment through the package pin, pad and net to its
//! connector. Explain conflicts before compiling").
//!
//! **Bind board.** The builder records what the board in hand and its documents say: its printed
//! revision, module, the symbol standing for it on the project's sheet, the connector its pads
//! reach, flash and PSRAM, crystal and CPU clocks, the supply domains, the buses the board itself
//! wires, each pad (GPIO, package pin, pad name, domain, connector pin, what the board does with
//! it), the buses the firmware drives with their pin-map signals, and the source all of it was
//! read from with its revision. Nothing is filled in for them: "No purchase or pin assignment is
//! assumed". The record is staged as `firmware/<folder>/revision.json`
//! ([`lince_ailuros::project::revision`]) for this occurrence, with the board and chip
//! `target.json` builds for: the same record a build is bound to, refused by before compiling and
//! named in the artifact.
//!
//! **Follow a source assignment.** A pin-map signal is followed from its GPIO to the package pin
//! the record gives its pad, through the project library part of the bound symbol to its pad(s),
//! to the net that symbol pin is on in the project's own sheet, and through the pad's number to
//! the contact of the controller design's connector (Ailuros 02). Choosing **Follow** selects that
//! symbol pin for every view.
//!
//! **Conflicts before compiling.** `Conflicts before compiling` lists every disagreement in one
//! sentence each: those [`revision::conflicts`] finds against the target, the board profile and
//! the pin map, and those the project adds: a package pin the symbol lacks, a net other than the
//! mapped one, a pad no connector contact carries, a connector pin the record names differently, a
//! contact that is not a GPIO contact, a domain above a contact's voltage limit. Karma's compile
//! refuses the same record before any job starts (`c3::build_request`).
//!
//! **Open Cargo project in IDE** opens the project's `Cargo.toml` and every Rust source of it as
//! IDE tabs read from the project, with no file grant.

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros::firmware::Controller;
use lince_ailuros::profile::BoardProfile;
use lince_ailuros::project::c3::PinBindings;
use lince_ailuros::project::revision::{
    self, REVISION, Revision, parse_board_buses, parse_buses, parse_domains, parse_pads,
};
use lince_ailuros_project::ProjectId;
use lince_ailuros_project::connectors::{self, Connectors, Contact, Role};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::Session;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::component::{local_part, local_part_with_sources};
use lince_scene::ids::SlotId;

use super::super::{Castle, Shared, caption, group};
use super::{current, member, stage_in, target_and_pins};

/// What the builder typed in the binding form, field by field.
#[derive(Clone, Debug, Default)]
struct Typed {
    revision: String,
    module: String,
    symbol: String,
    connector: String,
    flash_bytes: String,
    psram_bytes: String,
    crystal_hz: String,
    cpu_hz: String,
    domains: String,
    board_buses: String,
    pads: String,
    buses: String,
    source: String,
    evidence_revision: String,
}

fn number(what: &str, text: &str) -> Result<u32, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("{what} `{}` is not a whole number", text.trim()))
}

fn optional(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// `Bind board`: the verified revision read from `typed` and staged beside the controller's
/// `target.json`, whose board and chip it takes. Refused, with nothing staged, when a field does
/// not read or the record is not verified.
fn bind_in(
    session: &mut Session,
    controller: &Controller,
    typed: &Typed,
) -> Result<Revision, String> {
    let (target, _, _) = target_and_pins(session, controller)?;
    let record = Revision {
        schema: revision::REVISION_SCHEMA.to_owned(),
        board: target.board.clone(),
        revision: typed.revision.trim().to_owned(),
        module: typed.module.trim().to_owned(),
        chip: target.chip.clone(),
        evidence: typed.source.trim().to_owned(),
        evidence_revision: number("Controller evidence revision", &typed.evidence_revision)?,
        crystal_hz: number("Crystal", &typed.crystal_hz)?,
        cpu_hz: number("CPU clock", &typed.cpu_hz)?,
        flash_bytes: number("Flash", &typed.flash_bytes)?,
        psram_bytes: if typed.psram_bytes.trim().is_empty() {
            0
        } else {
            number("PSRAM", &typed.psram_bytes)?
        },
        domains: parse_domains(&typed.domains)?,
        buses: parse_board_buses(&typed.board_buses)?,
        pads: parse_pads(&typed.pads)?,
        firmware_buses: parse_buses(&typed.buses)?,
        symbol: optional(&typed.symbol),
        connector: optional(&typed.connector),
    };
    let bytes = record.bytes()?;
    stage_in(session, vec![(controller.path(REVISION), bytes)], "Bind board")?;
    Ok(record)
}

/// The controller's verified revision, `None` before `Bind board`.
fn revision_of(session: &Session, controller: &Controller) -> Result<Option<Revision>, String> {
    match session.bytes_of(&controller.path(REVISION)) {
        Some(bytes) => Revision::parse(bytes).map(Some),
        None => Ok(None),
    }
}

/// Follow the library names on this sheet occurrence. An equally named
/// symbol in a different library cannot stand in for the one fitted.
fn fitted_part(session: &Session, symbol: &str) -> Result<(String, String), String> {
    let parts = super::super::circuit::sheet(session)?.parts()?;
    let mut found = parts.into_iter().filter(|part| part.reference == symbol);
    let part = found
        .next()
        .ok_or_else(|| format!("No sheet part named {symbol}."))?;
    if found.next().is_some() {
        return Err(format!("More than one sheet part is named {symbol}."));
    }
    Ok((part.symbol, part.footprint))
}

/// One source assignment followed to its connector.
#[derive(Clone, Debug, PartialEq)]
struct Hop {
    signal: String,
    gpio: u8,
    package_pin: String,
    /// The bound symbol's pin, for the shared selection.
    pin: ObjectRef,
    /// The pad(s) of that pin in the project library part, empty when the part is not local.
    pads: Vec<String>,
    /// The net the symbol pin is on in the project's sheet.
    net: Option<String>,
    /// The connector and its contact the first pad's number reaches.
    contact: Option<(String, Contact)>,
    /// What disagrees along the way, one sentence each.
    conflicts: Vec<String>,
}

/// Follows `signal` of `pins` through `bound` on the project in `session`, for the occurrence at
/// `slot`. `Err` when it cannot be followed at all: no such signal, a GPIO the record lists no pad
/// for, no sheet symbol recorded, or no such symbol pin on the sheet.
fn follow(
    session: &Session,
    project: &ProjectId,
    slot: SlotId,
    bound: &Revision,
    pins: &PinBindings,
    signal: &str,
) -> Result<Hop, String> {
    let pin = pins
        .by_signal
        .get(signal)
        .ok_or_else(|| format!("{signal} is no signal of the pin map"))?;
    let pad = bound
        .pads
        .iter()
        .find(|pad| pad.gpio == pin.gpio)
        .ok_or_else(|| revision::unlisted(signal, pin.gpio, &bound.label()))?;
    let package_pin = pad.package_pin.to_string();
    let symbol = bound.symbol.as_deref().ok_or(
        "Record the sheet symbol that stands for this board, so its pins can be followed on the \
         project's sheet",
    )?;
    // The project's sheet, flattened through every sub-sheet: the bound symbol's pin by its
    // designator, wherever it is placed.
    let sheet = super::super::circuit::sheet(session)?;
    let terminal = sheet
        .terminal(&format!("{symbol}.{package_pin}"))
        .map_err(|why| {
            format!("{signal} comes out on package pin {package_pin} of {symbol}: {why}")
        })?
        .clone();
    let mut conflicts = Vec::new();
    // Match both qualified identifiers, including the footprint the
    // occurrence actually uses. A library default can differ from it.
    let pads: Vec<String> = match fitted_part(session, symbol).and_then(|(lib, footprint)| {
        local_part(
            &super::super::circuit::kicad_files(session),
            &lib,
            &footprint,
        )
    }) {
        Ok(part) => part
            .terminals
            .values()
            .find(|t| t.pin == package_pin || t.pins.contains(&package_pin))
            .map(|t| t.pads().into_iter().map(str::to_owned).collect())
            .unwrap_or_default(),
        Err(why) => {
            conflicts.push(format!("{symbol}'s part reaches no pad: {why}"));
            Vec::new()
        }
    };
    if pads.is_empty() && conflicts.is_empty() {
        conflicts.push(format!(
            "Package pin {package_pin} of {} lands on no pad of its part",
            symbol
        ));
    }
    // The net, from the project's own sheet.
    let net = sheet.graph().name_of(&terminal).map(str::to_owned);
    match (&net, &pin.net) {
        (Some(on), Some(mapped)) if on != mapped => conflicts.push(format!(
            "{signal} is mapped to {mapped}, but {} pin {package_pin} is on {on}",
            symbol
        )),
        (None, _) => conflicts.push(format!(
            "{} pin {package_pin} joins no named net of the project's sheet",
            symbol
        )),
        _ => {}
    }
    // The connector contact, from the controller design's connectors.
    let doc = session.scene();
    let set = Connectors::read_or_empty(session.bytes_of(connectors::PATH))
        .map_err(|e| e.to_string())?;
    let design = doc
        .placements
        .get(&slot)
        .map(|p| p.definition)
        .ok_or("the selected occurrence is not in the design")?;
    let own: Vec<_> = set
        .of(design)
        .into_iter()
        .filter(|c| bound.connector.as_ref().is_none_or(|name| *name == c.name))
        .collect();
    // Stacked pins share a logical terminal, but its first pad need
    // not be the contact of the selected package pin.
    let landed = pads
        .iter()
        .find(|name| name.as_str() == package_pin.as_str());
    if landed.is_none() && !pads.is_empty() {
        conflicts.push(format!(
            "No pad of {symbol} matches package pin {package_pin}."
        ));
    }
    let contact = match (own.as_slice(), landed) {
        ([], _) => {
            conflicts.push(match &bound.connector {
                Some(name) => format!("The controller's design has no connector {name}"),
                None => "The controller's design has no connector; define one (Ailuros 02)"
                    .to_owned(),
            });
            None
        }
        ([_, _, ..], _) => {
            conflicts.push(
                "The controller's design has several connectors; name in the board revision the \
                 one its pads reach"
                    .to_owned(),
            );
            None
        }
        ([_], None) => None,
        ([connector], Some(pad)) => {
            let found = pad
                .parse::<u32>()
                .ok()
                .and_then(|n| connector.contacts.iter().find(|c| c.number == n));
            match found {
                Some(contact) => Some((connector.name.clone(), contact.clone())),
                None => {
                    conflicts.push(format!(
                        "Pad {pad} is no contact of connector {}",
                        connector.name
                    ));
                    None
                }
            }
        }
    };
    if let Some((connector, contact)) = &contact {
        if contact.role != Role::Gpio {
            conflicts.push(format!(
                "{signal} reaches contact {} of {connector}, which is a {} contact, not gpio",
                contact.number,
                contact.role.word()
            ));
        }
        if let Some(label) = &pad.connector
            && *label != format!("{connector}.{}", contact.number)
        {
            conflicts.push(format!(
                "{} brings GPIO{} out to {label}, but on the project's sheet its pad reaches \
                 contact {} of {connector}",
                bound.label(),
                pin.gpio,
                contact.number
            ));
        }
        if let Some(domain) = bound.domains.get(&pad.domain) {
            for limit in contact.limits.iter().filter(|l| l.quantity == "voltage") {
                let Some((rated, allowed)) = limit.volts() else {
                    conflicts.push(format!(
                        "{signal} needs a voltage range in volts on contact {} of {connector}, found {limit}",
                        contact.number
                    ));
                    continue;
                };
                let value = lince_ailuros_project::scene::parse_decimal(&domain.to_string())
                    .ok_or_else(|| format!("Unreadable domain {} at {domain} V", pad.domain))?;
                if lince_scene::doc::behavior::compare(value, rated).is_gt() {
                    let rated = rated.to_f64();
                    conflicts.push(format!(
                        "{signal} drives {domain} V from domain {} into contact {} of \
                         {connector}, rated {rated} V",
                        pad.domain, contact.number
                    ));
                } else if !allowed.holds(value) {
                    conflicts.push(format!(
                        "{signal} drives {domain} V from domain {} below the minimum {} V on contact {} of {connector}",
                        pad.domain, allowed.min.0, contact.number
                    ));
                }
            }
        }
    }
    let pin_ref = ObjectRef::new(
        project.clone(),
        Vec::new(),
        Discipline::Electronics,
        ObjectKey::SheetPin {
            sheet_path: terminal.path.clone(),
            symbol: terminal.symbol.clone(),
            pin: terminal.number.clone(),
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(Hop {
        signal: signal.to_owned(),
        gpio: pin.gpio,
        package_pin,
        pin: pin_ref,
        pads,
        net,
        contact,
        conflicts,
    })
}

/// One followed assignment in a line.
fn hop_line(hop: &Hop, symbol: &str) -> String {
    format!(
        "{} → GPIO{} → {symbol} package pin {} → pad {} → net {} → {}",
        hop.signal,
        hop.gpio,
        hop.package_pin,
        if hop.pads.is_empty() {
            "unknown".to_owned()
        } else {
            hop.pads.join("+")
        },
        hop.net.as_deref().unwrap_or("none"),
        match &hop.contact {
            Some((connector, contact)) => format!(
                "{connector} contact {} ({}, {})",
                contact.number,
                contact.port,
                contact.role.word()
            ),
            None => "no connector contact".to_owned(),
        }
    )
}

/// Every conflict of the controller at `slot`, explained before compiling: the record against
/// the project ([`revision::conflicts`], what a build refuses) and each assignment followed on
/// the project's sheet and connectors.
fn explain(
    session: &Session,
    project: &ProjectId,
    slot: SlotId,
    controller: &Controller,
) -> Result<Vec<String>, String> {
    let Some(bound) = revision_of(session, controller)? else {
        return Err(NOT_BOUND.to_owned());
    };
    let (target, _, pins) = target_and_pins(session, controller)?;
    let profile: BoardProfile = serde_json::from_slice(&member(session, controller, "board.json")?)
        .map_err(|e| format!("board.json does not read: {e}"))?;
    profile.validate()?;
    let (_, mut found) = revision::conflicts(&profile, &target, &pins, &bound)?;
    for signal in pins.by_signal.keys() {
        match follow(session, project, slot, &bound, &pins, signal) {
            Ok(hop) => found.extend(hop.conflicts),
            Err(why) => {
                if !found.contains(&why) {
                    found.push(why);
                }
            }
        }
    }
    Ok(found)
}

/// The Cargo worker can read the frozen firmware tree. It cannot see
/// the project's net list, library pads or connector assignments. Check
/// those while the project is open, before dispatch and before adoption.
pub(super) fn ready_for_target(session: &Session, controller: &Controller) -> Result<(), String> {
    let (target, _, pins) = target_and_pins(session, controller)?;
    let main = super::member(session, controller, "src/main.rs")?;
    lince_ailuros::project::c3::pins::check(&main, &pins)?;
    if pins.nets().is_empty() && revision_of(session, controller)?.is_none() {
        // The unbound starter is still useful for a bench build. The
        // resulting artifact has no board revision and cannot be installed.
        return Ok(());
    }
    if target.transport == "wired" {
        let nets = super::super::circuit::net_names(session)?;
        pins.wired(&nets)?;
    }
    let local = controller.placement.rsplit('/').next().unwrap_or_default();
    let slot = session.scene().placements.keys().copied()
        .find(|slot| slot.to_string() == local)
        .ok_or("The controller placement is absent from this project.")?;
    let conflicts = explain(session, session.project(), slot, controller)?;
    if !conflicts.is_empty() {
        return Err(conflicts.join(" · "));
    }
    Ok(())
}

/// These local inputs support a board assignment, but are not compiler
/// inputs. Only their identities and digests enter the build history.
pub(super) fn wiring_inputs<'a>(session: &'a Session, controller: &Controller) -> Vec<&'a str> {
    if session.bytes_of(&controller.path(REVISION)).is_none() {
        return Vec::new();
    }
    let mut bound_files =
        std::collections::BTreeSet::from(["electronics/sym-lib-table".to_owned()]);
    if let Ok(Some(bound)) = revision_of(session, controller)
        && let Some(reference) = &bound.symbol
        && let Ok((symbol, footprint)) = fitted_part(session, reference)
    {
        let files = super::super::circuit::kicad_files(session);
        if let Ok((_, lib, pads)) = local_part_with_sources(&files, &symbol, &footprint) {
            bound_files.insert(format!("electronics/{lib}"));
            if let Some(path) = pads {
                bound_files.insert("electronics/fp-lib-table".to_owned());
                bound_files.insert(format!("electronics/{path}"));
            }
        }
    }
    session
        .sources()
        .keys()
        .map(String::as_str)
        .filter(|path| {
            matches!(
                *path,
                connectors::PATH | lince_ailuros_project::scene::PATH | lince_ailuros::firmware::PATH
            ) || (path.starts_with("electronics/")
                && (path.ends_with(".kicad_sch") || path.ends_with(".kicad_pro")))
                || bound_files.contains(*path)
        })
        .collect()
}

/// What the answers say before `Bind board`.
const NOT_BOUND: &str = "no verified board revision yet · record the board in hand and press Bind \
                         board";

/// The selected controller: its slot and firmware project.
fn selected(shared: &Shared) -> Result<(SlotId, Controller), String> {
    let (_, controller) = current(shared)?;
    let (_, object) = super::super::devices::placement(shared)?;
    let ObjectKey::Placement(slot) = object.key else {
        return Err("the selection is not a placement".to_owned());
    };
    Ok((slot, controller))
}

/// The board binding controls and answers, mounted with the firmware controls.
pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Board binding (verified revision)");
    let seen: Signal<u64> = w.signal(0);
    let bump = move |w: &mut World| {
        let next = w.get(seen) + 1;
        w.set(seen, next);
    };
    let field = |w: &mut World, row: NodeIdx, name: &str, width: f32| {
        caption(w, row, name);
        look::input(
            w,
            row,
            LayoutStyle::default().w(Sizing::Fixed(width)),
            name,
            "",
            256,
        )
    };
    let row = look::wrap_row(w, section);
    let printed = field(w, row, "Board revision", 60.);
    let module = field(w, row, "Module", 140.);
    let symbol = field(w, row, "Sheet symbol", 60.);
    let connector = field(w, row, "Connector", 60.);
    let row = look::wrap_row(w, section);
    let flash = field(w, row, "Flash (bytes)", 100.);
    let psram = field(w, row, "PSRAM (bytes)", 100.);
    let crystal = field(w, row, "Crystal (Hz)", 100.);
    let cpu = field(w, row, "CPU clock (Hz)", 100.);
    let row = look::wrap_row(w, section);
    let domains = field(w, row, "Supply domains (VDD3P3_CPU 3.3; …)", 240.);
    let board_buses = field(w, row, "Board's own buses (flash 12-17; …)", 240.);
    let row = look::wrap_row(w, section);
    let pads = field(
        w,
        row,
        "Pads (GPIO package-pin pad domain connector-pin|- [board use]; …)",
        480.,
    );
    let row = look::wrap_row(w, section);
    let buses = field(w, row, "Firmware buses (i2c0 i2c scl=scl sda=sda; …)", 240.);
    let source = field(w, row, "Controller evidence source", 200.);
    let evidence = field(w, row, "Controller evidence revision", 40.);
    {
        let v = view.clone();
        look::button(w, row, "Bind board", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = Typed {
                revision: look::field_text(w, printed),
                module: look::field_text(w, module),
                symbol: look::field_text(w, symbol),
                connector: look::field_text(w, connector),
                flash_bytes: look::field_text(w, flash),
                psram_bytes: look::field_text(w, psram),
                crystal_hz: look::field_text(w, crystal),
                cpu_hz: look::field_text(w, cpu),
                domains: look::field_text(w, domains),
                board_buses: look::field_text(w, board_buses),
                pads: look::field_text(w, pads),
                buses: look::field_text(w, buses),
                source: look::field_text(w, source),
                evidence_revision: look::field_text(w, evidence),
            };
            let said = match current(&shared) {
                Ok((_, controller)) => {
                    let bound = bind_in(&mut shared.session.borrow_mut(), &controller, &typed);
                    match bound {
                        Ok(bound) => {
                            shared.changed(w);
                            format!("Bound this occurrence to {}.", bound.line())
                        }
                        Err(why) => format!("No board was bound: {why}"),
                    }
                }
                Err(why) => why,
            };
            bump(w);
            v.say(w, said);
        });
    }
    let row = look::wrap_row(w, section);
    let signal = field(w, row, "Follow signal", 120.);
    {
        let v = view.clone();
        look::button(w, row, "Follow", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, signal);
            let followed = selected(&shared).and_then(|(slot, controller)| {
                let session = shared.session.borrow();
                let bound = revision_of(&session, &controller)?.ok_or(NOT_BOUND)?;
                let (_, _, pins) = target_and_pins(&session, &controller)?;
                let hop = follow(&session, &shared.project, slot, &bound, &pins, typed.trim())?;
                Ok((hop_line(&hop, bound.symbol.as_deref().unwrap_or("")), hop))
            });
            match followed {
                Ok((line, hop)) => {
                    let said = if hop.conflicts.is_empty() {
                        format!("{line}. Selected the symbol pin.")
                    } else {
                        format!("{line}. Selected the symbol pin. {}", hop.conflicts.join(" "))
                    };
                    shared.select(w, Some(hop.pin));
                    v.say(w, said);
                }
                Err(why) => v.say(w, format!("Nothing was followed: {why}")),
            }
            bump(w);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Open Cargo project in IDE", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (_, controller) = match current(&shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, why),
            };
            let files = cargo_files(&shared.session.borrow(), &controller);
            if files.is_empty() {
                return v.say(w, format!("{} holds no Cargo project.", controller.path("")));
            }
            for (path, name) in &files {
                crate::ide::open_tab(w, &super::super::members::key(&shared.project, path), name);
            }
            v.say(
                w,
                format!(
                    "Opened the Cargo project in the IDE: {}. Read from this project with no file \
                     grant; saving there stages it here.",
                    files
                        .iter()
                        .map(|(path, _)| path.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Board revision", move |w| {
            let _ = w.get(seen);
            let Some(shared) = v.shared(w) else {
                return Arc::from("none · no project opened");
            };
            let _ = w.get(shared.turn);
            let answer = current(&shared).and_then(|(_, controller)| {
                revision_of(&shared.session.borrow(), &controller)
            });
            Arc::from(match answer {
                Ok(Some(bound)) => bound.line(),
                Ok(None) => NOT_BOUND.to_owned(),
                Err(why) => why,
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Conflicts before compiling", move |w| {
            let _ = w.get(seen);
            let Some(shared) = v.shared(w) else {
                return Arc::from("none · no project opened");
            };
            let _ = w.get(shared.turn);
            let answer = selected(&shared).and_then(|(slot, controller)| {
                explain(&shared.session.borrow(), &shared.project, slot, &controller)
            });
            Arc::from(match answer {
                Ok(found) if found.is_empty() => "none · the board revision, the pin map, the \
                                                  sheet and the connector agree"
                    .to_owned(),
                Ok(found) => found.join("\n"),
                Err(why) => why,
            })
        });
    }
}

/// The Cargo project's manifest and Rust sources in the session, as (path, tab name).
fn cargo_files(session: &Session, controller: &Controller) -> Vec<(String, String)> {
    let root = controller.path("");
    let mut files: Vec<(String, String)> = session
        .sources()
        .keys()
        .filter_map(|path| {
            let inside = path.strip_prefix(&root)?;
            (inside == "Cargo.toml" || (inside.starts_with("src/") && inside.ends_with(".rs")))
                .then(|| (path.clone(), inside.to_owned()))
        })
        .collect();
    files.sort_by_key(|(_, inside)| inside != "Cargo.toml");
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::experiment::selected::Sheet;
    use lince_ailuros::project::c3::{Pin, PinRole};
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;

    const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
    );

    /// `Define connector` J1 on `design` with `contacts`, as Ailuros 02 records it.
    fn define(session: &mut Session, design: lince_scene::ids::RevisionId, contacts: &str) {
        use lince_ailuros_project::connectors::{Change, Connector, Exact, Frame, Gender};
        let zero = Exact(lince_scene::doc::Decimal {
            mantissa: 0,
            scale: 0,
        });
        let evidence = connectors::Evidence {
            source: "controller user guide".to_owned(),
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
            contacts: connectors::parse_contacts(contacts, &evidence).expect("the contacts read"),
        }));
        let preview = session.preview(&edit).expect("the edit previews");
        session.apply(preview).expect("the connector is defined");
    }

    fn typed(pads: &str) -> Typed {
        Typed {
            revision: "1.0".into(),
            module: "ESP32-C3-MINI-1".into(),
            symbol: "J1".into(),
            connector: String::new(),
            flash_bytes: "4194304".into(),
            psram_bytes: String::new(),
            crystal_hz: "40000000".into(),
            cpu_hz: "160000000".into(),
            domains: "VDD3P3_CPU 3.3".into(),
            board_buses: String::new(),
            pads: pads.into(),
            buses: String::new(),
            source: "board silkscreen".into(),
            evidence_revision: "1".into(),
        }
    }

    fn stage_test_pins(session: &mut Session, controller: &Controller, pins: &PinBindings) {
        let bytes = pins.bytes(lince_ailuros::profile::Chip::Esp32C3).unwrap();
        stage_in(session, vec![(controller.path("pins.json"), bytes)], "Map pin").unwrap();
    }

    fn bound_divider() -> (
        Session,
        Controller,
        PinBindings,
        lince_scene::ids::RevisionId,
    ) {
        use super::super::build;
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).unwrap();
        let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        let project = session.project().clone();
        let (design, placed) =
            super::super::super::placements::place_in(&mut session, &project, None, "Fixture", 1)
                .unwrap();
        let ObjectKey::Definition(design) = design.key else { panic!("design") };
        let ObjectKey::Placement(slot) = placed[0].key else { panic!("slot") };
        define(&mut session, design, "1 IO4 gpio; 2 IO3 gpio; 3 IO8 gpio");
        let controller = super::super::add_in(&mut session, slot, &slot.to_string(), "Monitor").unwrap();
        let mut pins = lince_ailuros::project::c3::starter_bindings();
        // Use the example only for the pin, pad and net identities. No hardware is connected.
        let sheet = Sheet::of(&session).unwrap();
        for (signal, number) in [("sensor", 2), ("sensor_present", 1), ("indicator", 3)] {
            let terminal = sheet.resolve(&format!("J1.{number}")).unwrap();
            let display = sheet.display(&terminal);
            let label = display.rsplit_once('(').unwrap().1.strip_suffix(')').unwrap();
            pins.by_signal.get_mut(signal).unwrap().net = Some(label.into());
        }
        assert_eq!(pins.by_signal["sensor"].net.as_deref(), Some("SENSE"));
        stage_test_pins(&mut session, &controller, &pins);
        assert_eq!(build::spec(&session, &controller).unwrap_err(), NOT_BOUND);
        bind_in(&mut session, &controller, &typed(
            "4 1 GPIO4 VDD3P3_CPU J1.1; 3 2 GPIO3 VDD3P3_CPU J1.2; 8 3 GPIO8 VDD3P3_CPU J1.3",
        )).unwrap();
        (session, controller, pins, design)
    }

    #[test]
    fn target_evidence_tracks_the_fitted_footprint_and_its_tables() {
        use super::super::build;
        let (mut session, controller, _, _) = bound_divider();
        let source = super::super::sources_now(&session, &controller);
        let frozen = build::target_digest(&session, &controller, &source);
        let used = super::super::verified_wiring(&session, &controller).unwrap();
        let pads = "electronics/Ailuros.pretty/J1_Test.kicad_mod";
        let other = "electronics/Ailuros.pretty/R_Test.kicad_mod";
        for path in [
            "electronics/sym-lib-table",
            "electronics/fp-lib-table",
            "electronics/Ailuros.kicad_sym",
            "electronics/divider.kicad_sch",
            "electronics/divider.kicad_pro",
            pads,
        ] {
            assert!(used.contains(&path), "{path}");
        }
        assert!(!used.contains(&other));
        let mut unrelated = session.bytes_of(other).unwrap().to_vec();
        unrelated.push(b'\n');
        stage_in(&mut session, vec![(other.into(), unrelated)], "R1 package").unwrap();
        assert_eq!(build::target_digest(&session, &controller, &source), frozen);

        // The pads still connect. A change to their size alone must retire
        // the prior board evidence, even with byte-identical Rust sources.
        let before = std::str::from_utf8(session.bytes_of(pads).unwrap()).unwrap();
        let resized = before.replacen("(size 1.8 1.8)", "(size 1.9 1.9)", 1);
        assert_ne!(resized, before);
        stage_in(
            &mut session,
            vec![(pads.into(), resized.into_bytes())],
            "J1 pad",
        )
        .unwrap();
        assert_eq!(super::super::sources_now(&session, &controller), source);
        assert_ne!(build::target_digest(&session, &controller, &source), frozen);
        assert!(
            build::spec(&session, &controller)
                .unwrap()
                .read
                .keys()
                .all(|p| p.starts_with("firmware/"))
        );

        // The symbol library still suggests J1_Test. The actual occurrence
        // now chooses a resistor footprint, with no pad for the third pin.
        let sheet = "electronics/divider.kicad_sch";
        let before = std::str::from_utf8(session.bytes_of(sheet).unwrap()).unwrap();
        let replaced = before.replacen(
            r#""Footprint" "Ailuros:J1_Test""#,
            r#""Footprint" "Ailuros:R_Test""#,
            1,
        );
        assert_ne!(replaced, before);
        stage_in(
            &mut session,
            vec![(sheet.into(), replaced.into_bytes())],
            "Swap footprint",
        )
        .unwrap();
        let why = build::spec(&session, &controller).unwrap_err();
        assert!(why.contains("J1") && why.contains("no pad"), "{why}");
        assert!(super::super::verified_wiring(&session, &controller).is_err());
    }

    #[test]
    fn contact_limits_in_millivolts_bind_the_entire_controller_domain_check() {
        let (mut session, controller, _, design) = bound_divider();
        for (rating, why) in [
            ("3300 mV range=3300..3300", None),
            ("3299 mV range=0..3299", Some("rated 3.299 V")),
            ("3.4 V range=3.301..3.5", Some("below the minimum 3.301 V")),
            ("3300 mA range=0..3300", Some("needs a voltage range")),
            ("3.3 V range=3.3..3.3", None),
        ] {
            define(
                &mut session,
                design,
                &format!("1 IO4 gpio; 2 IO3 gpio voltage={rating}; 3 IO8 gpio"),
            );
            let result = ready_for_target(&session, &controller);
            if let Some(expected) = why {
                let refusal = result.unwrap_err();
                assert!(refusal.contains(expected), "{rating} · {refusal}");
            } else {
                result.unwrap();
            }
        }
    }

    #[test]
    fn logic_pin_evidence_tracks_the_fitted_controller_and_rechecks_conflicting_contacts() {
        use super::super::wired_signals;
        use crate::driver::ailuros_project::studies::Inputs;
        let (mut session, controller, pins, design) = bound_divider();
        let mut before = Inputs::default();
        let linked = wired_signals(&session, &controller, &mut before).unwrap();
        assert_eq!(linked, pins);
        assert_eq!(linked.by_signal["sensor_present"].gpio, 4);
        assert_eq!(linked.by_signal["indicator"].gpio, 8);
        for file in [
            "src/main.rs",
            "pins.json",
            "board.json",
            "target.json",
            REVISION,
        ] {
            assert!(before.0.contains_key(&controller.path(file)), "{file}");
        }
        for file in [
            connectors::PATH,
            "electronics/Ailuros.pretty/J1_Test.kicad_mod",
        ] {
            assert!(before.0.contains_key(file), "{file}");
        }
        before.ensure(&session).unwrap();

        // The GPIO, net name, direction and controller source all still
        // match, but the fitted connector can no longer take that drive.
        define(
            &mut session,
            design,
            "1 IO4 gpio; 2 IO3 gpio; 3 IO8 gpio voltage=1800 mV range=0..1800",
        );
        assert_eq!(target_and_pins(&session, &controller).unwrap().2, pins);
        let stale = before.ensure(&session).unwrap_err();
        assert!(stale.contains(connectors::PATH), "{stale}");
        let why = wired_signals(&session, &controller, &mut Inputs::default()).unwrap_err();
        assert!(
            why.contains("indicator") && why.contains("rated 1.8 V"),
            "{why}"
        );

        define(&mut session, design, "1 IO4 gpio; 2 IO3 gpio; 3 IO8 gpio");
        let mut after = Inputs::default();
        assert_eq!(
            wired_signals(&session, &controller, &mut after).unwrap(),
            pins
        );
        after.ensure(&session).unwrap();
    }

    #[test]
    fn target_request_checks_the_sheet_and_rejects_a_late_connector_change() {
        use super::super::build;
        let (mut session, controller, mut pins, design) = bound_divider();
        let accepted = build::spec(&session, &controller).unwrap();
        assert!(accepted.read.keys().all(|p| p.starts_with("firmware/")));
        let source = super::super::sources_now(&session, &controller);
        let frozen = build::target_digest(&session, &controller, &source);
        // The compiler files have not changed, but the installed contact no longer qualifies.
        define(&mut session, design, "1 IO4 gpio; 2 IO3 gpio voltage=1.8 V range=0..1.8; 3 IO8 gpio");
        assert_eq!(source, super::super::sources_now(&session, &controller));
        assert_ne!(frozen, build::target_digest(&session, &controller, &source));
        let refusal = build::spec(&session, &controller).unwrap_err();
        assert!(refusal.contains("rated 1.8 V"), "{refusal}");
        build::host_tests_spec(&session, &controller).unwrap();
        define(&mut session, design, "1 IO4 gpio; 2 IO3 gpio; 3 IO8 gpio");
        build::spec(&session, &controller).unwrap();
        // An existing name on a different pad and an absent name are distinct errors.
        for (name, why) in [("VIN", "but J1 pin 2 is on SENSE"), ("MISSED", "which the sheet does not have")] {
            pins.by_signal.get_mut("sensor").unwrap().net = Some(name.into());
            stage_test_pins(&mut session, &controller, &pins);
            let refusal = build::spec(&session, &controller).unwrap_err();
            assert!(refusal.contains(why), "{name}: {refusal}");
        }
    }

    /// Ailuros 14 on the published divider: its J1 stands for the controller board on the sheet.
    /// A placement becomes a controller once its design's J1 has a GPIO contact (02); `Add Rust
    /// firmware` gives it a project; the pin map puts `sensor` on GPIO3 and net SENSE; `Bind board`
    /// records GPIO3's pad on package pin 2, brought out to J1.2. Followed by hand: J1 pin 2 → pad
    /// 2 of J1_Test (the library lists pin 2 → pad 2) → SENSE (the sheet names J1.2 SENSE) →
    /// contact 2 of J1, a GPIO contact. No conflict. Then every disagreement is explained before
    /// compiling: GPIO3 on the pin carrying VIN lands on another net and a supply contact; a record
    /// naming J1.3 for a pad that reaches J1.2; a 1.8 V contact rating below the 3.3 V domain; a
    /// GPIO the record lists no pad for; a record without evidence is not staged.
    #[test]
    fn firmware_board_binding_follows_a_source_assignment_to_its_connector() {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("it opens");
        let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("a project");
        let project = session.project().clone();
        let (design, placed) =
            super::super::super::placements::place_in(&mut session, &project, None, "Board", 1)
                .expect("a placement");
        let ObjectKey::Definition(design) = design.key else {
            panic!("a design")
        };
        let ObjectKey::Placement(slot) = placed[0].key else {
            panic!("a placement")
        };
        define(&mut session, design, "1 VIN supply; 2 IO3 gpio; 3 RET return");
        let id = slot.to_string();
        let controller = super::super::add_in(&mut session, slot, &id, "Board").expect("added");
        let pins = PinBindings {
            by_signal: std::collections::BTreeMap::from([(
                "sensor".to_owned(),
                Pin {
                    gpio: 3,
                    net: Some("SENSE".to_owned()),
                    role: PinRole::Analog,
                },
            )]),
        };
        let chip = lince_ailuros::profile::Chip::Esp32C3;
        stage_in(
            &mut session,
            vec![(controller.path("pins.json"), pins.bytes(chip).unwrap())],
            "Map pin",
        )
        .unwrap();
        assert_eq!(explain(&session, &project, slot, &controller), Err(NOT_BOUND.to_owned()));

        let sense = "3 2 GPIO3 VDD3P3_CPU J1.2";
        let mut unsourced = typed(sense);
        unsourced.source.clear();
        assert!(
            bind_in(&mut session, &controller, &unsourced)
                .unwrap_err()
                .contains("is not verified")
        );
        assert!(session.bytes_of(&controller.path(REVISION)).is_none(), "nothing staged");

        let bound = bind_in(&mut session, &controller, &typed(sense)).expect("bound");
        assert_eq!((bound.board.as_str(), bound.chip.as_str()), ("esp32-c3-devkitm-1", "esp32c3"));
        assert_eq!(revision_of(&session, &controller).unwrap(), Some(bound.clone()));
        let hop = follow(&session, &project, slot, &bound, &pins, "sensor").expect("followed");
        assert_eq!(
            hop_line(&hop, "J1"),
            "sensor → GPIO3 → J1 package pin 2 → pad 2 → net SENSE → J1 contact 2 (IO3, gpio)"
        );
        assert!(hop.conflicts.is_empty(), "{:?}", hop.conflicts);
        let sheet = Sheet::of(&session).unwrap();
        assert_eq!(sheet.selected(&hop.pin), Some(sheet.resolve("J1.2").unwrap()));
        assert_eq!(explain(&session, &project, slot, &controller), Ok(Vec::new()));

        // GPIO3 on the J1 pin that carries VIN, as the sheet itself says.
        let vin = ["1", "3"]
            .into_iter()
            .map(|n| sheet.resolve(&format!("J1.{n}")).unwrap())
            .find(|t| sheet.display(t).ends_with("(VIN)"))
            .expect("the divider's VIN reaches J1");
        let on_vin = format!("3 {0} GPIO3 VDD3P3_CPU J1.{0}", vin.pin);
        bind_in(&mut session, &controller, &typed(&on_vin)).expect("bound");
        let found = explain(&session, &project, slot, &controller).unwrap();
        assert!(
            found.iter().any(|c| c == &format!(
                "sensor is mapped to SENSE, but J1 pin {} is on VIN",
                vin.pin
            )),
            "{found:?}"
        );
        assert!(
            found.iter().any(|c| c.contains(&format!(
                "reaches contact {} of J1, which is a ",
                vin.pin
            )) && c.ends_with("contact, not gpio")),
            "{found:?}"
        );
        assert_eq!(found.len(), 2, "{found:?}");

        // The record names another connector pin than the one the sheet's pad reaches.
        bind_in(&mut session, &controller, &typed("3 2 GPIO3 VDD3P3_CPU J1.3")).unwrap();
        let found = explain(&session, &project, slot, &controller).unwrap();
        assert_eq!(
            found,
            [
                "esp32-c3-devkitm-1 1.0 brings GPIO3 out to J1.3, but on the project's sheet its \
                 pad reaches contact 2 of J1"
            ]
        );

        // A contact rated below the domain.
        bind_in(&mut session, &controller, &typed(sense)).unwrap();
        define(
            &mut session,
            design,
            "1 VIN supply; 2 IO3 gpio voltage=1.8 V range=0..1.8; 3 RET return",
        );
        let found = explain(&session, &project, slot, &controller).unwrap();
        assert_eq!(
            found,
            ["sensor drives 3.3 V from domain VDD3P3_CPU into contact 2 of J1, rated 1.8 V"]
        );

        // A GPIO the record lists no pad for cannot be followed; it is the conflict itself,
        // explained once.
        bind_in(&mut session, &controller, &typed("4 2 GPIO4 VDD3P3_CPU J1.2")).unwrap();
        let found = explain(&session, &project, slot, &controller).unwrap();
        assert_eq!(
            found,
            ["Signal `sensor` uses GPIO3, which `esp32-c3-devkitm-1 1.0` lists no pad for"]
        );

        // The Cargo project opens manifest first, then its Rust sources.
        let files = cargo_files(&session, &controller);
        assert_eq!(files[0].1, "Cargo.toml");
        assert!(files.iter().any(|(_, name)| name == "src/main.rs"), "{files:?}");
    }
}
