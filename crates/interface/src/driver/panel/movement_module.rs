use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_ecad::{
    Document,
    functional::{Movement, Package, edit_source},
};
use std::{cell::RefCell, rc::Rc};
#[derive(Default)]
pub struct Bench {
    archive: Option<Package>,
    source: Option<Document>,
    run: Movement,
    message: String,
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    if b.borrow().archive.is_none() {
        let mut s = b.borrow_mut();
        match Package::fixture() {
            Ok(p) => s.archive = Some(p),
            Err(e) => s.message = e,
        }
    }
    let s = b.borrow();
    look::label(w, body, look::TITLE, look::INK, "Movement module");
    look::label(
        w,
        body,
        look::BODY,
        look::INK,
        if s.source.is_some() {
            "Board source open"
        } else {
            "Board source unloaded"
        },
    );
    look::label(
        w,
        body,
        look::BODY,
        look::INK,
        if s.run.high() { "OUT high" } else { "OUT low" },
    );
    look::paragraph(w, body, look::BODY, look::INK, &s.message);
    let row = look::wrap_row(w, body);
    for action in [
        "Pass sensor",
        "Advance 200 ms",
        "Open and probe OUT",
        "Close board",
        "Try hosted edit",
        "Reopen offline",
    ] {
        let b = b.clone();
        look::button(w, row, action, move |w| {
            let mut s = b.borrow_mut();
            let result = (|| -> Result<String, String> {
                let now = s.run.now;
                match action {
                    "Pass sensor" => {
                        s.run.sample(now.saturating_add(100_000_000), -0.05, 1.)?;
                    }
                    "Advance 200 ms" => {
                        s.run.sample(now.saturating_add(200_000_000), 2., 0.)?;
                    }
                    "Close board" => s.source = None,
                    "Try hosted edit" => {
                        let d = s.source.as_mut().ok_or("Open the board first")?;
                        edit_source(d, false, d.revision(), |_| Ok(()))?;
                    }
                    "Reopen offline" => {
                        let bytes = s.archive.as_ref().ok_or("missing package")?.save()?;
                        s.archive = Some(Package::reopen(&bytes)?);
                        s.source = None;
                    }
                    _ => {
                        let p = s.archive.as_ref().ok_or("missing package")?;
                        let d = p.source()?;
                        let hit = p.probe(&d, "out")?;
                        s.source = Some(d);
                        return Ok(format!(
                            "OUT · U{} terminal {} · pad {} · net {:?} · {:?} nm",
                            hit.pin.instance, hit.pin.terminal, hit.pad, hit.net, hit.board_at
                        ));
                    }
                }
                Ok(String::new())
            })();
            s.message = result.unwrap_or_else(|e| e);
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
}
