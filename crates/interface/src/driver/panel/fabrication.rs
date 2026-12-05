//! Export one accepted B43 revision and independently reopen its delivered IPC records.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_ecad::{
    Document,
    fabrication::{export, read_netlist},
};
use std::{cell::RefCell, path::PathBuf, rc::Rc};
#[derive(Default)]
pub struct Bench {
    out: Option<PathBuf>,
    status: String,
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    look::label(w, body, look::TITLE, look::INK, "B43 board fabrication");
    let row = look::wrap_row(w, body);
    for name in ["Export B43 revision", "Read exported netlist"] {
        let b = b.clone();
        look::button(w, row, name, move |w| {
            let mut b = b.borrow_mut();
            let result = (|| -> Result<String, String> {
                if name == "Read exported netlist" {
                    let dir = b.out.as_ref().ok_or("Export a board revision first")?;
                    let bytes = std::fs::read_to_string(dir.join("netlist.d356"))
                        .map_err(|e| e.to_string())?;
                    let nets = read_netlist(&bytes)?;
                    Ok(format!("Recovered {} terminals from IPC-D-356", nets.len()))
                } else {
                    let doc = Document::reopen(include_bytes!(
                        "../../../../ecad/tests/fixtures/b43.json"
                    ))?;
                    let files = export(&doc, doc.revision())?;
                    let dir = tempfile::Builder::new()
                        .prefix("lince-board-rev1-")
                        .tempdir()
                        .map_err(|e| e.to_string())?;
                    for (n, text) in &files {
                        std::fs::write(dir.path().join(n), text).map_err(|e| e.to_string())?;
                    }
                    let path = dir.keep();
                    let msg = format!(
                        "Revision {} · {} files · {}",
                        doc.revision(),
                        files.len(),
                        path.display()
                    );
                    b.out = Some(path);
                    Ok(msg)
                }
            })();
            b.status = result.unwrap_or_else(|e| e);
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
    look::paragraph(w, body, look::BODY, look::INK, &b.borrow().status);
}
