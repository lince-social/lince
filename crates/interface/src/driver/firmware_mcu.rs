//! Run two isolated ESP32-C3 GPIO profiles from one pinned RV32 ELF in a bounded worker.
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
    description: "Run two isolated ESP32-C3 GPIO profiles from one pinned RV32 ELF in a bounded worker.",
    size: [660., 450.],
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
            let panel = look::column(w, parent, 6.);
            let row = look::row(w, panel, 5.);
            let h = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(20., look::INK),
                "Simulated firmware devices",
            );
            w.rows.handlers.entry(h).or_default().drag = true;
            look::button(w, row, "Remove", move |w| w.remove(&[item]));
            controls(w, panel, cfg);
        }),
    );
    true
}
use lince_laboratory::firmware_mcu::{self as m, Request};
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
    let elf = look::input(
        w,
        p,
        LayoutStyle::default(),
        "ELF32 hex (blank for GPIO fixture)",
        &initial.elf_hex,
        32768,
    );
    let hash = look::input(
        w,
        p,
        LayoutStyle::default(),
        "Pinned BLAKE3 (required for custom ELF)",
        &initial.digest,
        64,
    );
    let status = w.signal(Arc::<str>::from(
        "GPIO3 low/high → GPIO2 · UART0 · 25 ns/instruction fixture timing",
    ));
    let busy = w.signal(false);
    // The same, for an image load the IDE delivers outside the Content thread's signals.
    let running = Arc::new(AtomicBool::new(false));
    let launching = running.clone();
    look::button(w, p, "Power-cycle and run two occurrences", move |w| {
        if w.get(busy) {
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
        w.set(cfg, c);
        w.set(busy, true);
        launching.store(true, Ordering::Release);
        w.set(status, "Launching two confined devices…".into());
        let posted = w.poster();
        let finished = launching.clone();
        std::thread::spawn(move || {
            let run = || -> Result<String, String> {
                let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
                let image_hash = m::image_hash(&data);
                let mut lines = vec![format!("ESP32-C3 RV32 GPIO profile · BLAKE3 {image_hash}")];
                for pin3 in [false, true] {
                    let q = Request {
                        image_hash: image_hash.clone(),
                        pin3,
                        instructions: 4096,
                    };
                    let x = m::capture(tmp.path(), &data, &q)?;
                    let ns = u64::from(x.retired) * 25;
                    lines.push(format!("GPIO3 {} · PC {:08x} · {} · UART {:02x?} · pad {:?} · {:.4}× fixture real time",u8::from(pin3),x.pc,if x.halted{"breakpoint"}else{"instruction budget"},x.uart,x.edges.iter().map(|e|(e.ns,e.volts)).take(12).collect::<Vec<_>>(),ns as f64/x.wall_ns.max(1) as f64));
                }
                Ok(lines.join("\n"))
            };
            let s = run().unwrap_or_else(|e| e);
            finished.store(false, Ordering::Release);
            posted.post(move |w| {
                w.set(status, s.into());
                w.set(busy, false);
            });
        });
    });
    // Stage 123: the device admits image loads from one IDE document, the one that compiled an
    // image last; a load replaces the pinned image and its digest at an idle boundary, and the
    // next power cycle runs it.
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
    look::value_label(
        w,
        p,
        LayoutStyle::default(),
        look::BODY,
        look::INK,
        "Firmware device results",
        move |w| w.get(status),
    );
}
