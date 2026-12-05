use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_mixed_signal::{
    i2c::{Capture, decode},
    i2c_fixture,
};
use std::{cell::RefCell, io::Read, path::PathBuf, rc::Rc};
#[derive(Default)]
pub struct Bench {
    trace: Option<Result<Capture, String>>,
    vcd: bool,
    file: Option<PathBuf>,
    message: String,
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    look::label(w, body, look::TITLE, look::INK, "Open-drain I²C · 100 kHz");
    let row = look::wrap_row(w, body);
    for (label, addr, pull) in [
        ("Capture 0x48", 0x48, true),
        ("Capture 0x49", 0x49, true),
        ("Remove SDA pull-up", 0x48, false),
    ] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            b.borrow_mut().trace = Some(i2c_fixture::run(addr, pull));
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
    let state = b.borrow();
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
                    bench.file = Some(path);
                    Ok(status)
                } else {
                    let mut bytes = Vec::new();
                    std::fs::File::open(bench.file.as_ref().ok_or("Export a VCD first")?)
                        .map_err(|e| e.to_string())?
                        .take(2 * 1024 * 1024 + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|e| e.to_string())?;
                    bench.trace = Some(Ok(Capture::read_vcd(&bytes)?));
                    Ok("Reopened electrical trace".to_string())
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
