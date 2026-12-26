mod xtensa;
use crate::store::{ComponentKinds, Entry};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
const KIND: &str = "laboratory.firmware_mcu";
const KEY: &str = "firmware_mcu.definition.v1";
pub(crate) const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Simulated firmware devices",
    description: "Run isolated RV32I ELF profiles or a local ESP32-S3 flash in a confined MCU worker.",
    size: [830., 640.],
    group: StoreGroup::Castles,
};
pub(crate) const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "firmware_mcu.seeded",
    seed_ops: |_, _| Vec::new(),
};
fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let data: Config = settings
        .iter()
        .find_map(|(k, v)| {
            if k.as_ref() == KEY
                && let Value::Text(s) = v
            {
                serde_json::from_str(s).ok()
            } else {
                None
            }
        })
        .unwrap_or_default();
    let scope = w.kept_scope(item);
    let cfg = w.within(scope, |w| w.signal(data));
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w, _| {
            w.peek(cfg)
                .and_then(|c| serde_json::to_string(&c).ok())
                .map(|s| vec![(KEY.into(), Value::Text(s.into()))])
                .unwrap_or_default()
        }),
    );
    w.add_item(
        item,
        title,
        Rc::new(move |w, item, parent| {
            let panel = look::castle_frame(w, parent, "");
            let row = look::row(w, panel, look::COLUMN_GAP);
            let h = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::TITLE, look::INK),
                "Simulated firmware devices",
            );
            w.rows.handlers.entry(h).or_default().drag = true;
            let remove = look::button(w, row, "Remove", move |w| w.remove(&[item]));
            look::bind_action_style(w, remove, look::ActionStyle::Destructive, |_| false);
            let body = look::form_body(w, panel);
            if !w.is_inert(item) {
                xtensa::controls(w, body);
            }
            controls(w, body, cfg);
        }),
    );
    true
}
use lince_laboratory::firmware_mcu::{self as m, Action};
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
struct Config {
    elf_hex: String,
    digest: String,
}
fn image(c: &Config) -> Result<Vec<u8>, String> {
    if c.elf_hex.trim().is_empty() {
        let b = m::fixture();
        if !c.digest.is_empty() && c.digest != m::image_hash(&b) {
            return Err("Fixture digest differs".into());
        }
        return Ok(b);
    }
    let s = c.elf_hex.trim().as_bytes();
    if s.len() % 2 != 0 || s.len() > 32768 {
        return Err("Expected at most 16 KiB of ELF as hex pairs".into());
    }
    let data: Vec<u8> = s
        .chunks_exact(2)
        .map(|p| {
            std::str::from_utf8(p)
                .ok()
                .and_then(|p| u8::from_str_radix(p, 16).ok())
                .ok_or("invalid ELF hex pair")
        })
        .collect::<Result<_, _>>()?;
    if m::image_hash(&data) != c.digest {
        return Err("Custom ELF requires its matching BLAKE3 digest".into());
    }
    Ok(data)
}
fn controls(w: &mut World, p: NodeIdx, cfg: Signal<Config>) {
    let initial = w.get(cfg);
    look::paragraph(w, p, look::LEAD, look::INK, m::TARGET);
    let elf = look::field(
        w,
        p,
        "ELF32 hex (blank for GPIO fixture)",
        &initial.elf_hex,
        32768,
    );
    let hash = look::field(
        w,
        p,
        "Pinned BLAKE3 (required for custom ELF)",
        &initial.digest,
        64,
    );
    look::paragraph(
        w,
        p,
        look::SMALL,
        look::MUTED,
        "Lab I/O 0x7ff00000 · +0/+4 ADC12 · +8 timer period in 25 ns ticks · +12 counter · +16 PWM compare /4096 · +20 output. WFI waits for the timer.",
    );
    let adc = look::field(w, p, "ADC0 volts for devices 1 and 2", "1 2", 42);
    let status = w.signal(Arc::<str>::from(
        "Power-cycle initializes RAM. Reset retains RAM. Snapshots include registers and timer phase.",
    ));
    let busy = w.signal(false);
    let powered = w.signal(false);
    let captured = w.signal(false);
    let running = Arc::new(AtomicBool::new(false));
    let devices = Rc::new(RefCell::new(None::<[m::Device; 2]>));
    let snapshots = Rc::new(RefCell::new(None::<[m::Device; 2]>));
    let row = look::wrap_row(w, p);
    let load = look::button(w, row, "Load SRAM and PWM example", move |w| {
        if !w.get(busy) {
            let bytes = m::state_fixture();
            let text = bytes.iter().map(|v| format!("{v:02x}")).collect::<String>();
            w.set_field_text(elf, &text);
            w.set_field_text(hash, &m::image_hash(&bytes));
            w.set(
                status,
                "Power-cycle to run. x3 counts warm starts and x4 holds the ADC sample.".into(),
            );
        }
    });
    look::bind_action_style(w, load, look::ActionStyle::Normal, move |w| w.get(busy));
    let saved = snapshots.clone();
    let current = devices.clone();
    let snapshot = look::button(w, row, "Snapshot both", move |w| {
        if !w.get(busy) && current.borrow().is_some() {
            *saved.borrow_mut() = current.borrow().clone();
            w.set(captured, true);
            w.set(status, "Both snapshots retained in this session".into());
        }
    });
    look::bind_action_style(w, snapshot, look::ActionStyle::Normal, move |w| {
        w.get(busy) || !w.get(powered)
    });
    let row = look::wrap_row(w, p);
    for (label, action, instructions, restore) in [
        (
            "Power-cycle and run two occurrences",
            Action::PowerCycle,
            4096,
            false,
        ),
        (
            "Power-cycle and pause after four instructions",
            Action::PowerCycle,
            4,
            false,
        ),
        ("Reset and run", Action::Reset, 4096, false),
        ("Step", Action::Resume, 1, false),
        ("Continue", Action::Resume, 4096, false),
        ("Resume snapshots", Action::Resume, 4096, true),
    ] {
        let launching = running.clone();
        let devices = devices.clone();
        let snapshots = snapshots.clone();
        let needs_state = !matches!(action, Action::PowerCycle);
        let available = if restore { captured } else { powered };
        let disabled = move |w: &mut World| w.get(busy) || (needs_state && !w.get(available));
        let style = if !needs_state && instructions == 4096 {
            look::ActionStyle::Primary
        } else {
            look::ActionStyle::Normal
        };
        let button = look::button(w, row, label, move |w| {
            if disabled(w) {
                return;
            }
            let c = Config {
                elf_hex: look::field_text(w, elf),
                digest: look::field_text(w, hash),
            };
            let data = match image(&c) {
                Ok(v) => v,
                Err(e) => {
                    w.set(status, e.into());
                    return;
                }
            };
            let volts = look::field_text(w, adc)
                .split_whitespace()
                .map(|v| v.parse::<f64>().unwrap_or(f64::NAN))
                .collect::<Vec<_>>();
            if volts.len() != 2 || volts.iter().any(|v| !(0.0..=3.3).contains(v)) {
                w.set(status, "Enter two voltages in 0–3.3 V".into());
                w.set_focus(Some(adc));
                return;
            }
            let previous = if restore {
                snapshots.borrow().clone()
            } else {
                devices.borrow().clone()
            };
            let publish = devices.clone();
            w.set(busy, true);
            launching.store(true, Ordering::Release);
            w.set(status, "Launching two confined devices…".into());
            let finished = launching.clone();
            crate::study_waiter::wait(
                w,
                move || -> Result<_, String> {
                    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
                    let cancel = lince_worker::Cancel::new().map_err(|e| e.to_string())?;
                    let mut lines = vec![format!("{label} · flash {}", m::image_hash(&data))];
                    let mut next = Vec::new();
                    for (i, v) in volts.into_iter().enumerate() {
                        let snapshot = previous.as_ref().map(|p| &p[i]);
                        let frame = m::execute(
                            tmp.path(),
                            &data,
                            m::Slice {
                                occurrence: i as u64 + 1,
                                action,
                                snapshot,
                                instructions,
                                pin3: i == 1,
                                adc: [v, 0.],
                            },
                            &cancel,
                        )?;
                        let d = frame.device;
                        let offset = match action {
                            Action::Resume => snapshot.map_or(0, |s| s.ns),
                            _ => 0,
                        };
                        lines.push(format!(
                        "Device {} · GPIO3 {} · {} ns · PC {:08x} · {} · {} retired · {:.4}× real time\nADC {} · PWM {}/4096 · x3 {} · x4 {} · RAM {} · UART {:02x?}",
                        d.occurrence, i, d.ns, d.pc, if d.halted {"breakpoint"} else {"paused"},
                        frame.retired, (d.ns - offset) as f64 / frame.wall_ns.max(1) as f64,
                        frame.adc[0], d.duty, d.registers[3], d.registers[4], &d.ram_hash()[..16],
                        &frame.uart[..frame.uart.len().min(16)],
                    ));
                        for edge in frame.edges.iter().take(8) {
                            lines.push(format!(
                                "GPIO2 · retired {} ns · circuit {} ns · {:.5} V",
                                edge.ns, edge.circuit_ns, edge.volts
                            ));
                        }
                        next.push(d);
                    }
                    let pair: [m::Device; 2] = next.try_into().map_err(|_| "missing occurrence")?;
                    Ok((pair, lines.join("\n")))
                },
                move |w, result| {
                    finished.store(false, Ordering::Release);
                    if w.peek(status).is_none() {
                        return;
                    }
                    let text = match result {
                        Ok((pair, text)) => {
                            *publish.borrow_mut() = Some(pair);
                            w.set(powered, true);
                            w.set(cfg, c);
                            text
                        }
                        Err(e) => e,
                    };
                    w.set(status, text.into());
                    w.set(busy, false);
                },
            );
        });
        look::bind_action_style(w, button, style, disabled);
    }
    let admitted: Rc<RefCell<Option<Arc<str>>>> = Rc::default();
    look::button(
        w,
        p,
        "Admit image loads from the last compiled document",
        move |w| {
            let Some((source, name)) = w
                .ext::<lince_ide::firmware::Offers>()
                .and_then(|o| o.latest())
            else {
                w.set(status, "Compile a firmware source in the IDE first".into());
                return;
            };
            if w.ext::<lince_ide::firmware::Targets>().is_none() {
                w.set_ext(Rc::new(lince_ide::firmware::Targets::default()));
            }
            let Some(targets) = w.ext::<lince_ide::firmware::Targets>() else {
                return;
            };
            if let Some(before) = admitted.borrow_mut().replace(source.clone()) {
                targets.disconnect(&before);
            }
            let running = running.clone();
            let poster = w.poster();
            let loaded = name.clone();
            targets.connect(source, move |image| {
                if running.load(Ordering::Acquire) {
                    return Err("The devices are running: load at the next idle boundary".into());
                }
                let data = image.elf().to_vec();
                let hex: String = data.iter().map(|b| format!("{b:02x}")).collect();
                let digest = m::image_hash(&data);
                let name = loaded.clone();
                poster.post(move |w: &mut World| {
                    if w.peek(status).is_none() {
                        return;
                    }
                    w.set_field_text(elf, &hex);
                    w.set_field_text(hash, &digest);
                    w.set(
                        status,
                        format!(
                            "Loaded the image of {name} at the device boundary · BLAKE3 {digest} · power-cycle to run it"
                        )
                        .into(),
                    );
                });
                Ok(())
            });
            w.set(status, format!("Admitted image loads from {name}").into());
        },
    );
    look::live_output(
        w,
        p,
        "Firmware device results",
        look::text(look::BODY, look::INK),
        move |w| w.get(status),
    );
}
