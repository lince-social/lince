//! **Run on the project's circuit**: the selected controller's program on its own pin map and the
//! project's own sheet (`institute/trails/ailuros/14-firmware.lingua`, "Move the reusable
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

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros::project::c3::{DEBUG_ELF, PinBindings, emulation};
use lince_ailuros::project::counter;
use lince_ailuros::project::coupled::{Checkpoint, Coupled, Entry, What, Wiring};
use lince_ailuros_project::ProjectId;
use lince_mixed_signal::i2c::Event as I2cEvent;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::Session;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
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

/// The window's run on the project circuit, a World extension.
#[derive(Default)]
struct OnCircuit {
    run: RefCell<Option<Run>>,
}

fn on_circuit(w: &mut World) -> Rc<OnCircuit> {
    if let Some(found) = w.ext::<OnCircuit>() {
        return found;
    }
    let made = Rc::new(OnCircuit::default());
    w.set_ext(made.clone());
    made
}

/// `Run on project circuit`: the selected controller's program coupled to the project's circuit.
fn start(shared: &Shared, reference: &str, supply: &str) -> Result<(Run, String), String> {
    let (_, controller) = current(shared)?;
    let (_, object) = super::super::devices::placement(shared)?;
    let session = shared.session.borrow();
    let (_, _, pins) = target_and_pins(&session, &controller)?;
    let circuit = circuit(&session, &pins, reference.trim(), supply.trim())?;
    // The controller's own program built for the Laboratory's RV32I subset (`Build for
    // emulation`) first; then the target image, which a C3 RV32IMC build fails by instruction.
    let emulated = controller.path(&format!("build/{}", emulation::ELF));
    let built = controller.path(&format!("build/{DEBUG_ELF}"));
    let (image, bytes): (String, Vec<u8>) = match (
        session.bytes_of(&emulated),
        session.bytes_of(&built),
    ) {
        (Some(bytes), _) => (format!("the project's RV32I program {emulated}"), bytes.to_vec()),
        (None, Some(bytes)) => (format!("the project's image {built}"), bytes.to_vec()),
        (None, None) => (
            format!("the bench program (no program is built at {emulated} yet)"),
            counter::ELF.to_vec(),
        ),
    };
    let coupled = Coupled::new(&circuit.wiring, &pins, &bytes)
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
        Run {
            project: shared.project.clone(),
            controller: object,
            image,
            circuit,
            coupled,
            checkpoint: None,
        },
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
    let seen: Signal<u64> = w.signal(0);
    let bump = move |w: &mut World| {
        let next = w.get(seen) + 1;
        w.set(seen, next);
    };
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
                    *on_circuit(w).run.borrow_mut() = Some(run);
                    said
                }
                Err(why) => format!("Nothing was run: {why}"),
            };
            bump(w);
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
            bump(w);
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
            bump(w);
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
            bump(w);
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
            bump(w);
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Circuit run", move |w| {
            let _ = w.get(seen);
            let Some(shared) = v.shared(w) else {
                return Arc::from("none · no project opened");
            };
            let _ = w.get(shared.turn);
            let state = on_circuit(w);
            let run = state.run.borrow();
            Arc::from(match run.as_ref() {
                Some(run) if run.project == shared.project => format!(
                    "{} · {} instructions retired · {} timeline entries",
                    run.image,
                    run.coupled.mcu().retired(),
                    run.coupled.timeline().len()
                ),
                _ => "none · select a controller with Rust firmware and press Run on project \
                      circuit"
                    .to_owned(),
            })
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
            let _ = w.get(seen);
            let Some(shared) = keys.shared(w) else {
                return Vec::new();
            };
            let _ = w.get(shared.turn);
            let selected = shared.selected();
            let state = on_circuit(w);
            let run = state.run.borrow();
            let Some(run) = run.as_ref().filter(|r| r.project == shared.project) else {
                return Vec::new();
            };
            let all = run.coupled.timeline();
            let from = all.len().saturating_sub(SHOWN);
            all[from..]
                .iter()
                .enumerate()
                .map(|(i, entry)| {
                    let marked = selected.as_ref().is_some_and(|s| run.marks(entry, s));
                    format!(
                        "{}\u{1f}{}{}",
                        from + i,
                        if marked { "◆ " } else { "" },
                        entry_text(entry)
                    )
                })
                .collect()
        },
        move |w, parent, key: &String| {
            let (index, text) = key.split_once('\u{1f}').unwrap_or(("", key.as_str()));
            let object = {
                let state = on_circuit(w);
                let run = state.run.borrow();
                index.parse::<usize>().ok().and_then(|i| {
                    let run = run.as_ref()?;
                    run.coupled.timeline().get(i).map(|e| run.object_of(e))
                })
            };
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
    let state = on_circuit(w);
    let mut run = state.run.borrow_mut();
    match run.as_mut() {
        Some(run) if run.project == shared.project => {
            act(run).unwrap_or_else(|why| format!("Refused: {why}"))
        }
        _ => "Press Run on project circuit first.".to_owned(),
    }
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
        "/../../institute/trails/ailuros/examples/Divider.ailuros"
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
