//! Export one accepted B43 revision and review its delivered copper, solder masks, drills,
//! assembly and IPC records.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_ecad::{
    Document,
    fabrication::{Files, export, read_netlist},
    fabrication_review::compare,
};
use std::{cell::RefCell, path::PathBuf, rc::Rc};
fn review(doc: &Document, dir: &std::path::Path) -> Result<String, String> {
    use std::io::Read;
    let mut files = Files::new();
    // Every file the review reads: both copper artworks, both solder masks, the drills, the
    // assembly lists, and the IPC records this panel checks itself. A name missing here reaches
    // `compare` as "missing or oversized", so the list is the reader's own requirement.
    for name in [
        "top.gbr",
        "bottom.gbr",
        "mask-top.gbr",
        "mask-bottom.gbr",
        "plated.xnc",
        "placement.csv",
        "bom.csv",
        "netlist.d356",
    ] {
        let mut text = String::new();
        std::fs::File::open(dir.join(name))
            .map_err(|e| e.to_string())?
            .take(4 * 1024 * 1024 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        files.insert(name.to_string(), text);
    }
    let checked = compare(doc, &files)?;
    let ipc = read_netlist(&files["netlist.d356"])?;
    if ipc.len() != checked.terminals {
        return Err("IPC terminal count differs".into());
    }
    for (&instance, i) in &doc.design().instances {
        for (&terminal, t) in &doc.design().parts[&i.part].terminals {
            let pin = doc
                .design()
                .select(lince_ecad::Pin { instance, terminal })
                .ok_or("missing terminal")?;
            let name = pin
                .net
                .map_or("N/C", |id| doc.design().nets[&id].name.as_str());
            if ipc
                .get(&(i.label.clone(), t.pin.clone()))
                .map(String::as_str)
                != Some(name)
            {
                return Err(format!("IPC mismatch on {} pin {}", i.label, t.pin));
            }
        }
    }
    Ok(format!(
        "{} plated holes and tools · {} BOM placements · {} terminals · {} mask openings · {} copper nets match design and IPC",
        checked.holes, checked.packages, checked.terminals, checked.mask_openings, checked.nets
    ))
}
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
                let doc =
                    Document::reopen(include_bytes!("../../../../ecad/tests/fixtures/b43.json"))?;
                if name == "Read exported netlist" {
                    let dir = b.out.as_ref().ok_or("Export a board revision first")?;
                    review(&doc, dir)
                } else {
                    let files = export(&doc, doc.revision())?;
                    let dir = tempfile::Builder::new()
                        .prefix("lince-board-rev1-")
                        .tempdir()
                        .map_err(|e| e.to_string())?;
                    for (n, text) in &files {
                        std::fs::write(dir.path().join(n), text).map_err(|e| e.to_string())?;
                    }
                    let checked = review(&doc, dir.path())?;
                    let path = dir.keep();
                    let msg = format!(
                        "Revision {} · {} files · {checked} · {}",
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
