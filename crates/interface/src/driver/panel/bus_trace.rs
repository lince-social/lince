use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_mixed_signal::{
    i2c::{Capture, Event, decode},
    i2c_fixture,
};
use std::{cell::RefCell, io::Read, path::PathBuf, rc::Rc};
#[derive(Default)]
pub struct Bench {
    trace: Option<Result<Capture, String>>,
    vcd: bool,
    file: Option<PathBuf>,
    message: String,
    running: bool,
    saved: Option<Capture>,
}
fn receiver(address: u8, pull: bool, firmware: bool) -> Result<(Capture, String), String> {
    let reference = i2c_fixture::run(address, pull)?;
    let (trace, source) = if firmware {
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let cancel = lince_worker::Cancel::new().map_err(|e| e.to_string())?;
        let actual =
            lince_laboratory::firmware_mcu::bus_capture(tmp.path(), address, pull, &cancel)?;
        let relative = |trace: &Capture| {
            let zero = trace.samples().next().map_or(0, |s| s.ns);
            trace
                .samples()
                .map(|sample| (sample.ns - zero, sample.scl, sample.sda))
                .collect::<Vec<_>>()
        };
        if relative(&actual) != relative(&reference) {
            return Err("Firmware receiver timing differs from the 100 kHz stimulus".into());
        }
        (actual, "RV32I GPIO4/5 · all relative edge times match")
    } else {
        (reference, "100 kHz stimulus")
    };
    if trace.truncated {
        return Err("Incomplete capture".into());
    }
    let events = decode(trace.samples())
        .into_iter()
        .map(|(_, e)| e)
        .collect::<Vec<_>>();
    let detail = if !pull {
        if trace
            .samples()
            .any(|s| s.sda == lince_mixed_signal::Logic::High)
            || events
                .iter()
                .any(|e| matches!(e, Event::Address { ack: true, .. }))
        {
            return Err("Unexpected SDA high or ACK with no pull-up".into());
        }
        "No SDA high · no ACKed transaction"
    } else if address == 0x48 {
        if events
            != [
                Event::Start,
                Event::Address {
                    address,
                    read: false,
                    ack: true,
                },
                Event::Byte {
                    value: 0xa5,
                    ack: true,
                },
                Event::Stop,
            ]
        {
            return Err(format!("Unexpected receiver sequence {events:?}"));
        }
        "0x48 ACK · 0xa5 ACK · STOP"
    } else {
        if events
            != [
                Event::Start,
                Event::Address {
                    address,
                    read: false,
                    ack: false,
                },
                Event::Stop,
            ]
        {
            return Err(format!("Unexpected receiver sequence {events:?}"));
        }
        "0x49 NACK · STOP"
    };
    Ok((trace, format!("{source} · {detail}")))
}

pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    look::label(w, body, look::TITLE, look::INK, "Open-drain I²C · 100 kHz");
    let row = look::wrap_row(w, body);
    for (label, addr, pull, firmware) in [
        ("Capture 0x48", 0x48, true, false),
        ("Capture 0x49", 0x49, true, false),
        ("Remove SDA pull-up", 0x48, false, false),
        ("RV32 write 0x48", 0x48, true, true),
        ("RV32 write 0x49", 0x49, true, true),
        ("RV32 missing pull-up", 0x48, false, true),
    ] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            if b.borrow().running {
                return;
            }
            b.borrow_mut().running = true;
            let reply = b.clone();
            crate::study_waiter::wait(
                w,
                move || receiver(addr, pull, firmware),
                move |w, result| {
                    let mut b = reply.borrow_mut();
                    b.running = false;
                    b.vcd = false;
                    b.trace = Some(result.map(|(trace, message)| {
                        b.message = message;
                        trace
                    }));
                    drop(b);
                    if let Some(n) = w.peek(changed) {
                        w.set(changed, n + 1);
                    }
                },
            );
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
    let state = b.borrow();
    if state.running {
        look::label(
            w,
            body,
            look::BODY,
            look::INK,
            "Capturing electrical receivers…",
        );
        return;
    }
    let Some(trace) = &state.trace else { return };
    let trace = match trace {
        Ok(c) => c,
        Err(e) => {
            look::paragraph(w, body, look::BODY, look::INK, e);
            return;
        }
    };
    for (ns, event) in decode(trace.samples()) {
        look::label(
            w,
            body,
            look::BODY,
            look::INK,
            &format!("{ns} ns · {event:?}"),
        );
    }
    for action in ["Export VCD", "Reopen VCD"] {
        let b = b.clone();
        look::button(w, body, action, move |w| {
            let mut bench = b.borrow_mut();
            let result = (|| -> Result<String, String> {
                if action == "Export VCD" {
                    let trace = bench
                        .trace
                        .as_ref()
                        .and_then(|r| r.as_ref().ok())
                        .ok_or("no capture")?;
                    let mut file = tempfile::Builder::new()
                        .prefix("lince-i2c-")
                        .suffix(".vcd")
                        .tempfile()
                        .map_err(|e| e.to_string())?;
                    trace
                        .write_vcd(file.as_file_mut())
                        .map_err(|e| e.to_string())?;
                    let (_, path) = file.keep().map_err(|e| e.to_string())?;
                    let status = format!("Saved {}", path.display());
                    bench.saved = Some(trace.clone());
                    bench.file = Some(path);
                    Ok(status)
                } else {
                    let mut bytes = Vec::new();
                    std::fs::File::open(bench.file.as_ref().ok_or("Export a VCD first")?)
                        .map_err(|e| e.to_string())?
                        .take(2 * 1024 * 1024 + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|e| e.to_string())?;
                    let read = Capture::read_vcd(&bytes)?;
                    let saved = bench.saved.as_ref().ok_or("No previous recording")?;
                    if saved.truncated != read.truncated
                        || !saved.samples().eq(read.samples())
                        || decode(saved.samples()) != decode(read.samples())
                    {
                        return Err(
                            "Saved and reopened receiver edges or decoded events differ".into()
                        );
                    }
                    let count = read.samples().count();
                    bench.trace = Some(Ok(read));
                    Ok(format!(
                        "Reopened electrical trace · {count} samples and all decoded events match"
                    ))
                }
            })();
            bench.message = result.unwrap_or_else(|e| e);
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
    if !state.message.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, &state.message);
    }
    let b = b.clone();
    look::button(w, body, "Show VCD", move |w| {
        b.borrow_mut().vcd = true;
        let n = w.get(changed);
        w.set(changed, n + 1);
    });
    if state.vcd {
        let mut bytes = Vec::new();
        if trace.write_vcd(&mut bytes).is_ok() {
            look::paragraph(
                w,
                body,
                look::BODY,
                look::INK,
                &String::from_utf8_lossy(&bytes),
            );
        }
    }
}
