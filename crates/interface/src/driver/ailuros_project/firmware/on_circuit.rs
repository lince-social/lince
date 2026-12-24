//! **Run on the project's circuit**: the selected controller's program on its own pin map and the
//! project's own sheet (`institute/trails/final/ailuros/14-firmware.lingua`, "Move the reusable
//! execution … Connect the selected terminals through `lince-mixed-signal` … on one timeline …
//! Replaying a checkpoint must restore the CPU and circuit together").
//!
//! **The selected terminals.** Every signal of the controller's pin map (Inspector, `Map pin`:
//! signal → GPIO → net) is coupled to its net of the project's checked circuit
//! ([`crate::driver::experiment::checked::Checked`], compiled from the session's own sheet with the
//! builder's reference net) through [`lince_ailuros::project::coupled`], which attaches them to
//! the network as a `lince-mixed-signal` part. The builder names the reference and the
//! controller's supply net; a part with no model, a net the circuit does not hold or a signal
//! with no net is refused by name before anything runs.
//!
//! **The program.** The controller's own program built for the RV32I subset
//! (`firmware/<folder>/build/emulation.elf`, `Build for emulation`) when the project holds one,
//! else its target image (`build/head.elf`), else the bench program; each is checked against the
//! RV32I subset first, and a C3 RV32IMC build is refused with the instruction it cannot run.
//!
//! **One timeline in the shared selection.** Each entry that names a net is a row of that net's
//! sheet pin, and an entry with no net names the controller's placement: choosing a row selects
//! it in every view ([`super::super::object_row`], [`Shared::select`]). A selection made anywhere
//! marks the entries on its net, or of its controller, with `◆`.
//!
//! **Contention and I²C.** Two drivers fighting over a net are a named contention row. `Watch
//! I²C` names the SCL and SDA signals (input or open-drain, so read back); the levels their
//! receivers read are then decoded on the timeline. `Wait` lets device time pass while the
//! program waits at `wfi`, so a builder can step a bus by hand with the stimulus buttons.
//!
//! **Checkpoints** keep the CPU and the circuit together; restoring puts both back, with the
//! timeline. Everything here is a simulation at the Laboratory quantum.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros::project::c3::{DEBUG_ELF, PinBindings, emulation};
use lince_ailuros::project::counter;
use lince_ailuros::project::coupled::{Checkpoint, Coupled, Entry, What, Wiring};
use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::Session;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_mixed_signal::i2c::Event as I2cEvent;
use lince_network_solver::Node;

use super::super::{Castle, Shared, caption, group, object_row};
use super::{current, target_and_pins};
use crate::driver::experiment::checked::Checked;
use crate::driver::experiment::selected::Sheet;

/// How many of the latest entries the timeline shows.
const SHOWN: usize = 24;

/// The project's circuit as the run reads it: the coupling's wiring, and what names its nets.
struct Circuit {
    wiring: Wiring,
    sheet: Sheet,
    checked: Checked,
}

/// Compiles the session's own sheet with `reference` as node 0, and names the node of every net
/// the pin map and the supply use. Refused when a part has no model, since the circuit would then
/// not be the one drawn.
fn circuit(
    session: &Session,
    pins: &PinBindings,
    reference: &str,
    supply: &str,
) -> Result<Circuit, String> {
    let sheet = Sheet::of(session)?;
    let ground = sheet
        .resolve(reference)
        .map_err(|why| format!("Reference net: {why}"))?;
    let checked = Checked::of(&sheet, &ground)?;
    if !checked.unsupported.is_empty() {
        return Err(format!(
            "the project's circuit has parts with no model, so it is not the circuit drawn: {}",
            checked
                .unsupported
                .iter()
                .map(|u| u.line(&sheet))
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    let mut nets: BTreeMap<String, Node> = BTreeMap::new();
    let named = pins
        .by_signal
        .values()
        .filter_map(|pin| pin.net.clone())
        .chain([reference.to_owned(), supply.to_owned()]);
    for net in named {
        let terminal = sheet.resolve(&net)?;
        let node = checked
            .node(&terminal)
            .ok_or_else(|| format!("{net} joins no modelled part of the project's circuit"))?;
        nets.insert(net, node);
    }
    if nets[reference] == nets[supply] {
        return Err(format!(
            "{reference} and {supply} are one node; the supply must stand apart from the reference"
        ));
    }
    let wiring = Wiring {
        elements: checked.elements.clone(),
        reference: nets[reference],
        supply: nets[supply],
        nets,
    };
    Ok(Circuit {
        wiring,
        sheet,
        checked,
    })
}

/// One run: the coupled controller, its circuit, and what it is of.
struct Run {
    project: ProjectId,
    controller: ObjectRef,
    image: String,
    circuit: Circuit,
    coupled: Coupled,
    checkpoint: Option<Checkpoint>,
}

impl Run {
    /// The object an entry names: the sheet pin of its net, or the controller's placement.
    fn object_of(&self, entry: &Entry) -> ObjectRef {
        let net = entry.what.net().map(str::to_owned).or_else(|| {
            let signal = entry.what.signal()?;
            self.coupled
                .couplings()
                .iter()
                .find(|c| c.signal == signal)
                .map(|c| c.net.clone())
        });
        net.and_then(|net| self.circuit.sheet.resolve(&net).ok())
            .and_then(|terminal| {
                ObjectRef::new(
                    self.project.clone(),
                    Vec::new(),
                    Discipline::Electronics,
                    ObjectKey::SheetPin {
                        sheet_path: terminal.path,
                        symbol: terminal.symbol,
                        pin: terminal.pin,
                    },
                )
                .ok()
            })
            .unwrap_or_else(|| self.controller.clone())
    }

    /// Whether `selected` is this entry's object, or a pin on the entry's net.
    fn marks(&self, entry: &Entry, selected: &ObjectRef) -> bool {
        let object = self.object_of(entry);
        if &object == selected {
            return true;
        }
        let Some(net) = entry.what.net() else {
            return false;
        };
        let on = self.circuit.wiring.nets.get(net).copied();
        self.circuit
            .sheet
            .selected(selected)
            .and_then(|terminal| self.circuit.checked.node(&terminal))
            .is_some_and(|node| Some(node) == on)
    }
}

type Controller = lince_ailuros::firmware::Controller;

/// A project simulation belongs to one controller occurrence, even if the
/// firmware sources were copied. A fresh session has no running CPUs.
#[derive(Default)]
pub(in crate::driver::ailuros_project) struct Runs {
    selected: Option<ObjectRef>,
    devices: BTreeMap<ObjectRef, Device>,
}

impl Runs {
    /// Selecting a timeline net leaves its controller active. Selecting
    /// another placement must never dispatch an event to the earlier CPU.
    pub(in crate::driver::ailuros_project) fn select(&mut self, object: &ObjectRef) {
        if matches!(object.key, ObjectKey::Placement(_)) {
            self.selected = self.devices.contains_key(object).then(|| object.clone());
        }
    }

    fn opened(&mut self, device: Device) {
        let at = device.run.controller.clone();
        self.selected = Some(at.clone());
        self.devices.insert(at, device);
    }

    fn selected(&self) -> Option<&Device> {
        self.devices.get(self.selected.as_ref()?)
    }

    fn selected_mut(&mut self) -> Option<&mut Device> {
        self.devices.get_mut(self.selected.as_ref()?)
    }
}

/// Prefer a built emulator program. A stale build is a reason to rebuild,
/// never a reason to silently fall back to a different image.
fn program<'a>(
    session: &'a Session,
    controller: &Controller,
) -> Result<(String, &'a [u8]), String> {
    let emulated = controller.path(&format!("build/{}", emulation::ELF));
    let built = controller.path(&format!("build/{DEBUG_ELF}"));
    for (path, label) in [(&emulated, "RV32I program"), (&built, "image")] {
        if session.sources().contains_key(path) {
            let file = session.require_current(path)?;
            if file.role != lince_ailuros_package::Role::Derived {
                return Err(format!("{path} has no build inputs · rebuild the program"));
            }
            return Ok((format!("the project's {label} {path}"), &file.bytes));
        }
    }
    Ok((
        format!("the bench program (no program is built at {emulated} yet)"),
        counter::ELF,
    ))
}

struct Device {
    run: Run,
    firmware: Controller,
    sources: String,
    image_digest: String,
    sheet: BTreeMap<String, String>,
    checked: Cell<Option<u64>>,
}

impl Device {
    fn bind(
        run: Run,
        session: &Session,
        firmware: Controller,
        bytes: &[u8],
    ) -> Result<Self, String> {
        let mut sheet = BTreeMap::new();
        for path in run.circuit.sheet.members() {
            let file = session.require_current(&path)?;
            sheet.insert(path, file.digest.clone());
        }
        // Each behavior link pins an exact file, including all its ports.
        // A model edit can change the network without touching a sheet.
        for (_, _, path, digest) in run.circuit.checked.model_inputs() {
            if session.require_current(path)?.digest != digest {
                return Err(format!("the circuit's linked model changed at {path}"));
            }
            sheet.insert(path.to_owned(), digest.to_owned());
        }
        Ok(Self {
            sources: super::sources_now(session, &firmware),
            image_digest: lince_ailuros_project::session::sha256_hex(bytes),
            checked: Cell::new(None),
            run,
            firmware,
            sheet,
        })
    }

    fn check(&self, session: &Session) -> Result<(), String> {
        if &self.run.project != session.project()
            || session.resolve(&self.run.controller).is_err()
            || super::controllers(session)?.of(&self.firmware.placement) != Some(&self.firmware)
        {
            return Err("the controller or its firmware binding changed".to_owned());
        }
        let version = session.member_version();
        if self.checked.get() != Some(version) {
            self.check_inputs(session)?;
            self.checked.set(Some(version));
        }
        Ok(())
    }

    fn check_inputs(&self, session: &Session) -> Result<(), String> {
        if super::sources_now(session, &self.firmware) != self.sources {
            return Err("the firmware sources or pin map changed".to_owned());
        }
        if Sheet::root_path(session)? != self.run.circuit.sheet.path {
            return Err("the circuit's root sheet changed".to_owned());
        }
        for (path, expected) in &self.sheet {
            if &session.require_current(path)?.digest != expected {
                return Err(format!("the circuit changed at {path}"));
            }
        }
        let (image, bytes) = program(session, &self.firmware)?;
        if image != self.run.image
            || lince_ailuros_project::session::sha256_hex(bytes) != self.image_digest
        {
            return Err("the program changed".to_owned());
        }
        Ok(())
    }
}

/// `Run on project circuit`: the selected controller's program coupled to the project's circuit.
fn start(shared: &Shared, reference: &str, supply: &str) -> Result<(Device, String), String> {
    let (_, controller) = current(shared)?;
    let (_, object) = super::super::devices::placement(shared)?;
    let session = shared.session.borrow();
    let (_, _, pins) = target_and_pins(&session, &controller)?;
    let circuit = circuit(&session, &pins, reference.trim(), supply.trim())?;
    let (image, bytes) = program(&session, &controller)?;
    let coupled = Coupled::new(&circuit.wiring, &pins, bytes)
        .map_err(|why| format!("{image} was not run: {why}"))?;
    let said = format!(
        "Running {image} on the project's circuit: {}. Reference {reference}; supply {supply}, \
         3.3 V from the controller unless the sheet sources it.",
        coupled
            .couplings()
            .iter()
            .map(|c| format!("{} (GPIO{}, {:?}) on {}", c.signal, c.gpio, c.role, c.net))
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok((
        Device::bind(Run {
            project: shared.project.clone(),
            controller: object,
            image,
            circuit,
            coupled,
            checkpoint: None,
        }, &session, controller, bytes)?,
        said,
    ))
}

/// One timeline entry as a row says it.
fn entry_text(entry: &Entry) -> String {
    let level = |level: &Option<bool>| match level {
        Some(true) => "high",
        Some(false) => "low",
        None => "released",
    };
    let what = match &entry.what {
        What::Stimulus { net, level: l } => {
            format!("input event · test source drives {net} {}", level(l))
        }
        What::Request => "request · the program is asked for a sample".to_owned(),
        What::Sampled {
            pc,
            instruction,
            signal,
            net,
            volts,
        } => format!(
            "sampled · {instruction} at {pc:#010x} reads {signal} on {net} at {}",
            volts.map_or("an undetermined input".to_owned(), |v| format!("{v:.4} V"))
        ),
        What::Conversion {
            signal,
            register,
            counts,
        } => match counts {
            Some(counts) => format!("conversion · {signal} {counts} counts"),
            None => format!("conversion · {signal} register {register:#x}, not a reading"),
        },
        What::Transmitted { pc, byte } => {
            format!("byte · {byte:02x} written to UART0 at {pc:#010x}")
        }
        What::Output {
            pc,
            instruction,
            signal,
            net,
            level: l,
        } => format!(
            "output edge · {instruction} at {pc:#010x} drives {signal} on {net} {}",
            level(l)
        ),
        What::Input {
            signal,
            net,
            level: l,
        } => {
            format!("receiver · {signal} reads {net} {}", level(l))
        }
        What::Net { net, volts } => format!("circuit response · {net} at {volts:.4} V"),
        What::Contention { net, high, low } => {
            format!("contention · {net}: {high} drives it high against {low} driving it low")
        }
        What::I2c { scl, sda, event } => {
            let said = match event {
                I2cEvent::Start => "start".to_owned(),
                I2cEvent::Address { address, read, ack } => format!(
                    "address {address:#04x} {} {}",
                    if *read { "read" } else { "write" },
                    if *ack { "acknowledged" } else { "not acknowledged" }
                ),
                I2cEvent::Byte { value, ack } => format!(
                    "byte {value:#04x} {}",
                    if *ack { "acknowledged" } else { "not acknowledged" }
                ),
                I2cEvent::Stop => "stop".to_owned(),
                I2cEvent::Unknown => "a line is undetermined".to_owned(),
                I2cEvent::Incomplete => "transaction cut short".to_owned(),
            };
            format!("I²C on {scl}/{sda} · {said}")
        }
    };
    format!("{} ns · {what}", entry.ns)
}

/// The run on the project's circuit, mounted with the firmware controls.
pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Run on project circuit (simulation)");
    let row = look::wrap_row(w, section);
    let field = |w: &mut World, row: NodeIdx, name: &str, initial: &str| {
        caption(w, row, name);
        look::input(
            w,
            row,
            LayoutStyle::default().w(Sizing::Fixed(90.)),
            name,
            initial,
            64,
        )
    };
    let reference = field(w, row, "Reference net", "GND");
    let supply = field(w, row, "Supply net", "+3V3");
    {
        let v = view.clone();
        look::button(w, row, "Run on project circuit", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (r, s) = (look::field_text(w, reference), look::field_text(w, supply));
            let said = match start(&shared, &r, &s) {
                Ok((run, said)) => {
                    shared.firmware_runs.borrow_mut().opened(run);
                    shared.changed(w);
                    said
                }
                Err(why) => format!("Nothing was run: {why}"),
            };
            v.say(w, said);
        });
    }
    let row = look::wrap_row(w, section);
    let net = field(w, row, "Stimulus net", "");
    for (label, level) in [
        ("Drive net high", Some(true)),
        ("Drive net low", Some(false)),
        ("Release net", None),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let typed = look::field_text(w, net);
            let said = with_run(w, &v, |run| {
                let net = typed.trim();
                run.coupled.stimulate(net, level)?;
                Ok(format!("{label}: {net} now at {:.4} V.", run.coupled.volts(net)?))
            });
            v.say(w, said);
        });
    }
    let row = look::wrap_row(w, section);
    let pass = field(w, row, "Let time pass (µs)", "10");
    {
        let v = view.clone();
        look::button(w, row, "Wait", move |w| {
            let typed = look::field_text(w, pass);
            let said = with_run(w, &v, |run| {
                let micros: f64 = typed
                    .trim()
                    .parse()
                    .ok()
                    .filter(|us: &f64| us.is_finite() && *us >= 0.)
                    .ok_or_else(|| format!("`{typed}` is not a number of microseconds"))?;
                let until = run.coupled.now() + (micros * 1_000.).round() as u64;
                run.coupled.wait(until)?;
                Ok(format!(
                    "The program waited at wfi while the circuit ran on to {until} ns."
                ))
            });
            v.say(w, said);
        });
    }
    let scl = field(w, row, "SCL signal", "scl");
    let sda = field(w, row, "SDA signal", "sda");
    {
        let v = view.clone();
        look::button(w, row, "Watch I²C", move |w| {
            let (c, d) = (look::field_text(w, scl), look::field_text(w, sda));
            let said = with_run(w, &v, |run| {
                run.coupled.watch_i2c(c.trim(), d.trim())?;
                Ok(format!(
                    "Decoding {c} and {d} as I²C from the levels their receivers read, from {} ns.",
                    run.coupled.now()
                ))
            });
            v.say(w, said);
        });
    }
    let row = look::wrap_row(w, section);
    let actions: [(&'static str, fn(&mut Run) -> Result<String, String>); 3] = [
        ("Request sample on circuit", |run| {
            run.coupled.request()?;
            Ok("The program answered on the project's circuit; see the timeline.".to_owned())
        }),
        ("Save circuit checkpoint", |run| {
            run.checkpoint = Some(run.coupled.checkpoint());
            Ok(format!(
                "Saved the CPU and the circuit together at {} ns.",
                run.coupled.mcu().ns()
            ))
        }),
        ("Restore circuit checkpoint", |run| {
            let Some(checkpoint) = run.checkpoint.clone() else {
                return Err("save a checkpoint of this run first".to_owned());
            };
            run.coupled.restore(&checkpoint)?;
            Ok(format!(
                "Restored the CPU and the circuit together to {} ns.",
                run.coupled.mcu().ns()
            ))
        }),
    ];
    for (label, act) in actions {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let said = with_run(w, &v, act);
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Circuit run", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none · no project opened");
            };
            let _ = w.get(shared.turn);
            let devices = shared.firmware_runs.borrow();
            let Some(device) = devices.selected() else {
                return Arc::from("none · select a controller with Rust firmware and press Run on project circuit");
            };
            let run = &device.run;
            let status = match device.check(&shared.session.borrow()) {
                Ok(()) => "Simulation".to_owned(),
                Err(why) => format!("Stale simulation · {why} · run again"),
            };
            Arc::from(format!(
                "{status} · {} · {} · {} instructions retired · {} timeline entries",
                device.firmware.placement,
                run.image,
                run.coupled.mcu().retired(),
                run.coupled.timeline().len()
            ))
        });
    }
    caption(
        w,
        section,
        &format!(
            "Timeline (device ns, one instruction = {} ns Laboratory quantum; ◆ marks the \
             selection)",
            counter::QUANTUM_NS
        ),
    );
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
            let selected = shared.selected();
            let devices = shared.firmware_runs.borrow();
            let Some(device) = devices.selected() else {
                return Vec::new();
            };
            let run = &device.run;
            let all = run.coupled.timeline();
            let from = all.len().saturating_sub(SHOWN);
            all[from..]
                .iter()
                .enumerate()
                .map(|(i, entry)| {
                    let marked = selected.as_ref().is_some_and(|s| run.marks(entry, s));
                    format!(
                        "{}\u{1f}{}\u{1f}{}{}",
                        from + i,
                        run.object_of(entry).to_text(),
                        if marked { "◆ " } else { "" },
                        entry_text(entry)
                    )
                })
                .collect()
        },
        move |w, parent, key: &String| {
            // Two controllers can produce identical rows at the same index.
            // Keep the pin or placement in the key so a reused row still selects
            // the controller that produced it.
            let mut parts = key.splitn(3, '\u{1f}').skip(1);
            let object = parts.next().and_then(|id| id.parse::<ObjectRef>().ok());
            let text = parts.next().unwrap_or(key.as_str());
            let Some(object) = object else {
                return look::paragraph(w, parent, look::SMALL, look::MUTED, text);
            };
            let (v, chosen) = (built.clone(), object.clone());
            object_row(w, parent, "Timeline entry", text, &object, move |w| {
                let Some(shared) = v.shared(w) else {
                    return;
                };
                let line = super::super::describe(&chosen);
                shared.select(w, Some(chosen.clone()));
                v.say(w, format!("Selected {line} from the timeline."));
            })
        },
    );
}

/// Runs `act` on this window's run of the open project, or says why there is none.
fn with_run(
    w: &mut World,
    view: &Rc<Castle>,
    act: impl FnOnce(&mut Run) -> Result<String, String>,
) -> String {
    let Some(shared) = view.shared(w) else {
        return "Open or start a project first.".to_owned();
    };
    let mut devices = shared.firmware_runs.borrow_mut();
    let Some(device) = devices.selected_mut() else {
        return "Press Run on project circuit first.".to_owned();
    };
    if let Err(why) = device.check(&shared.session.borrow()) {
        return format!("Stale simulation · {why} · press Run on project circuit again.");
    }
    let said = act(&mut device.run).unwrap_or_else(|why| format!("Refused: {why}"));
    drop(devices);
    shared.changed(w);
    said
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros::project::c3::{Pin, PinRole};
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;

    /// The divider the plan publishes, opened as a builder opens it: VIN, R1 1 kΩ, SENSE, R2 1 kΩ,
    /// RET.
    const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
    );

    fn session() -> Session {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("it opens");
        Session::open(&mut archive, Limits::DEFAULT)
            .expect("a project")
            .0
    }

    fn pins(net: &str) -> PinBindings {
        PinBindings {
            by_signal: BTreeMap::from([(
                "sensor".to_owned(),
                Pin {
                    gpio: 0,
                    net: Some(net.to_owned()),
                    role: PinRole::Analog,
                },
            )]),
        }
    }

    #[test]
    fn controller_selection_keeps_separate_memory_checkpoints_and_circuit_history() {
        let mut session = session();
        let project = session.project().clone();
        let left = Controller { placement: "a".to_owned(), folder: "left".to_owned() };
        let right = Controller { placement: "b".to_owned(), folder: "right".to_owned() };
        let make = |id: &Controller, controller: ObjectRef| {
            let circuit = circuit(&session, &pins("SENSE"), "RET", "VIN").unwrap();
            let (image, bytes) = program(&session, id).unwrap();
            let coupled = Coupled::new(&circuit.wiring, &pins("SENSE"), bytes).unwrap();
            let run = Run {
                project: project.clone(),
                controller,
                image,
                circuit,
                coupled,
                checkpoint: None,
            };
            Device::bind(run, &session, id.clone(), bytes).unwrap()
        };
        let placement = || ObjectRef::new(
            project.clone(), Vec::new(), Discipline::Electronics,
            ObjectKey::Placement(lince_scene::ids::SlotId::generate()),
        ).unwrap();
        let (a, b) = (placement(), placement());
        let mut runs = Runs::default();
        runs.opened(make(&left, a.clone()));
        let first = &mut runs.selected_mut().unwrap().run;
        first.coupled.stimulate("SENSE", Some(true)).unwrap();
        first.coupled.request().unwrap();
        first.checkpoint = Some(first.coupled.checkpoint());
        let high = first.coupled.mcu().uart().to_vec();
        assert_eq!(&high[..2], &[1, 0]);
        let retired = first.coupled.mcu().retired();

        runs.opened(make(&right, b.clone()));
        let second = &mut runs.selected_mut().unwrap().run;
        assert!(second.checkpoint.is_none());
        assert!(second.coupled.mcu().uart().is_empty());
        second.coupled.stimulate("SENSE", Some(false)).unwrap();
        second.coupled.request().unwrap();
        let low = second.coupled.mcu().uart().to_vec();
        assert_eq!(&low[..2], &[1, 0]);
        assert_ne!(low, high);
        runs.select(&a);
        let first = &mut runs.selected_mut().unwrap().run;
        assert_eq!(first.coupled.mcu().retired(), retired);
        assert_eq!(first.coupled.mcu().uart(), high);
        first.coupled.request().unwrap();
        assert_eq!(&first.coupled.mcu().uart()[4..6], &[2, 0]);
        first.coupled.restore(first.checkpoint.as_ref().unwrap()).unwrap();
        assert_eq!(first.coupled.mcu().uart(), high);
        runs.select(&placement());
        assert!(runs.selected().is_none(), "another placement cannot address either CPU");
        runs.select(&b);
        assert_eq!(runs.selected().unwrap().run.coupled.mcu().uart(), low);
        runs.opened(make(&left, a.clone()));
        assert!(runs.selected().unwrap().run.coupled.mcu().uart().is_empty());
        runs.select(&b);
        assert_eq!(runs.selected().unwrap().run.coupled.mcu().uart(), low);
        runs.selected().unwrap().check_inputs(&session).unwrap();
        session.stage_source(
            &right.path("pins.json"), b"{}".to_vec(), lince_ailuros_package::Role::Source,
        ).unwrap();
        assert!(runs.selected().unwrap().check_inputs(&session).unwrap_err().contains("pin map"));
        runs.select(&a);
        runs.selected().unwrap().check_inputs(&session).unwrap();

        // A circuit edit affects both controllers, even though neither
        // program nor the left controller's pin map changed.
        let sheet = "electronics/divider.kicad_sch";
        let mut updated = session.bytes_of(sheet).unwrap().to_vec();
        updated.push(b'\n');
        session.stage_source(sheet, updated, lince_ailuros_package::Role::Source).unwrap();
        let why = runs.selected().unwrap().check_inputs(&session).unwrap_err();
        assert!(why.contains(sheet), "{why}");
    }

    #[test]
    fn a_stale_project_program_cannot_fall_back_to_another_image() {
        let mut session = session();
        let controller = Controller { placement: "a".to_owned(), folder: "head".to_owned() };
        let source = controller.path("src/main.rs");
        let emulated = controller.path(&format!("build/{}", emulation::ELF));
        let target = controller.path(&format!("build/{DEBUG_ELF}"));
        let role = lince_ailuros_package::Role::Source;
        session.stage_source(&source, b"fn main() {}".to_vec(), role).unwrap();
        session.stage_derived(
            &target, counter::ELF.to_vec(), vec!["electronics/divider.kicad_sch".into()],
            "test target/1".into(),
        ).unwrap();
        assert!(program(&session, &controller).unwrap().0.contains(&target));
        session.stage_derived(
            &emulated, counter::ELF.to_vec(), vec![source.clone()], "test emulation/1".into(),
        ).unwrap();
        assert!(program(&session, &controller).unwrap().0.contains(&emulated));
        session.stage_source(&source, b"fn main() { loop {} }".to_vec(), role).unwrap();
        assert!(session.require_current(&target).is_ok());
        let error = program(&session, &controller).unwrap_err();
        assert!(error.contains("Stale result") && error.contains(&emulated), "{error}");
    }

    /// The builder's route below the button: the project's own sheet compiled with RET as the
    /// reference, the controller's 3.3 V on VIN, and the `sensor` signal mapped to SENSE.
    /// Independent answer: two equal resistors halve 3.3 V, so SENSE is 1.65 V. A test source
    /// driving SENSE high through 1 Ω against the divider's 500 Ω Thevenin resistance leaves
    /// 3.3 − 1.65 / 501 V on it, and the bench program reports round(V × 4095 / 3.3) counts as
    /// sequence 1. Every timeline entry that names SENSE selects SENSE's own sheet pin, and a
    /// selection of R2's SENSE pin marks those entries. A net that is not on the sheet is refused
    /// by name, before anything runs.
    #[test]
    fn firmware_runs_on_the_projects_own_circuit_and_its_timeline_selects_the_net() {
        let session = session();
        let refused = circuit(&session, &pins("NOPE"), "RET", "VIN")
            .err()
            .expect("NOPE is no net of the sheet");
        assert!(refused.contains("NOPE"), "{refused}");

        let circuit =
            circuit(&session, &pins("SENSE"), "RET", "VIN").expect("the divider compiles");
        let mut coupled =
            Coupled::new(&circuit.wiring, &pins("SENSE"), counter::ELF).expect("it couples");
        assert!((coupled.volts("SENSE").unwrap() - 1.65).abs() < 1e-4);

        coupled.stimulate("SENSE", Some(true)).expect("SENSE carries the sensor");
        let volts = 3.3 - 1.65 / 501.;
        assert!((coupled.volts("SENSE").unwrap() - volts).abs() < 1e-4);
        coupled.request().expect("the program answers");
        let counts = (volts * 4095. / 3.3).round() as u16;
        let bytes: Vec<u8> = coupled
            .timeline()
            .iter()
            .filter_map(|e| match e.what {
                What::Transmitted { byte, .. } => Some(byte),
                _ => None,
            })
            .collect();
        assert_eq!(bytes, [0x01, 0x00, counts as u8, (counts >> 8) as u8]);

        let project = ProjectId("ailuros-divider".to_owned());
        let controller = ObjectRef::new(
            project.clone(),
            Vec::new(),
            Discipline::Electronics,
            ObjectKey::Placement(lince_scene::ids::SlotId::generate()),
        )
        .expect("a placement is an identity");
        let sense = circuit.sheet.resolve("SENSE").expect("SENSE is a net");
        let run = Run {
            project: project.clone(),
            controller: controller.clone(),
            image: "the bench program".to_owned(),
            circuit,
            coupled,
            checkpoint: None,
        };
        let sampled = run
            .coupled
            .timeline()
            .iter()
            .find(|e| matches!(e.what, What::Sampled { .. }))
            .expect("the program sampled SENSE");
        let object = run.object_of(sampled);
        assert_eq!(
            object.key,
            ObjectKey::SheetPin {
                sheet_path: sense.path.clone(),
                symbol: sense.symbol.clone(),
                pin: sense.pin.clone(),
            }
        );
        assert!(run.marks(sampled, &object));
        let request = run
            .coupled
            .timeline()
            .iter()
            .find(|e| e.what == What::Request)
            .expect("the request is on the timeline");
        assert_eq!(run.object_of(request), controller);
        assert!(!run.marks(request, &object));

        let r2 = run.circuit.sheet.resolve("R2.1").expect("R2 has pin 1");
        let r2_ref = |pin: &str| {
            ObjectRef::new(
                project.clone(),
                Vec::new(),
                Discipline::Electronics,
                ObjectKey::SheetPin {
                    sheet_path: r2.path.clone(),
                    symbol: r2.symbol.clone(),
                    pin: pin.to_owned(),
                },
            )
            .expect("a sheet pin is an identity")
        };
        let on_sense = ["1", "2"]
            .into_iter()
            .map(r2_ref)
            .filter(|pin| run.marks(sampled, pin))
            .count();
        assert_eq!(on_sense, 1, "exactly one of R2's pins is on SENSE");
    }
}
