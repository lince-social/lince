//! Editable B43 board on the Laboratory bench. Findings refer to the exact
//! document revision used by the synchronous rule pass.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_ecad::{
    Design, Document, Pin, Result,
    rules::{Limits, Object, check},
};
use std::{cell::RefCell, rc::Rc};

const SUPPLY: Pin = Pin {
    instance: 3,
    terminal: 1,
};
type Board = Rc<RefCell<Document>>;

pub fn fixture() -> Result<Board> {
    Document::reopen(include_bytes!(
        "../../../../../ecad/tests/fixtures/b43.json"
    ))
    .map(|doc| Rc::new(RefCell::new(doc)))
}

fn apply(
    w: &mut World,
    row: NodeIdx,
    doc: &Board,
    changed: Signal<u64>,
    label: &str,
    f: impl Fn(&mut Design) -> Result<()> + 'static,
) {
    let doc = doc.clone();
    let revision = doc.borrow().revision();
    look::button(w, row, label, move |w| {
        let mut board = doc.borrow_mut();
        if board.edit(revision, |d| f(d)).is_ok() {
            w.set(changed, board.revision());
        }
    });
}
pub fn show(w: &mut World, body: NodeIdx, doc: &Board, changed: Signal<u64>) {
    let board = doc.borrow();
    let limits = Limits {
        clearance: 200_000,
        min_width: 200_000,
        min_drill: 250_000,
        min_ring: 100_000,
        edge: 300_000,
    };
    look::label(w, body, look::TITLE, look::INK, "B43 board rules");
    let row = look::wrap_row(w, body);
    if board
        .design()
        .select(SUPPLY)
        .is_some_and(|s| s.net == Some(1))
    {
        apply(w, row, doc, changed, "Disconnect supply", |d| {
            d.disconnect(SUPPLY);
            Ok(())
        });
    } else {
        apply(w, row, doc, changed, "Reconnect supply", |d| {
            d.connect(SUPPLY, 1)
        });
    }
    match check(&board, limits, &[]) {
        Ok(report) if report.passes(&board, limits) => {
            look::label(w, body, look::BODY, look::INK, "All board rules passed");
        }
        Ok(report) => {
            for f in report.findings {
                let sources = f
                    .objects
                    .iter()
                    .map(|o| match o {
                        Object::Copper(id) => format!("Copper {id}"),
                        Object::Pin(pin) => board
                            .design()
                            .select(*pin)
                            .map(|s| {
                                format!(
                                    "U{} pin {} · pad {}",
                                    pin.instance, s.symbol_pin, s.footprint_pad
                                )
                            })
                            .unwrap_or_else(|| format!("{pin:?}")),
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut text = format!(
                    "{:?} · {sources} · ({}, {}) nm",
                    f.rule, f.location[0], f.location[1]
                );
                if let (Some(value), Some(limit)) = (f.measured_nm, f.limit_nm) {
                    text.push_str(&format!(" · {value:.1} nm against {limit} nm"));
                }
                look::paragraph(w, body, look::BODY, look::INK, &text);
            }
        }
        Err(e) => {
            look::paragraph(w, body, look::BODY, look::INK, &e);
        }
    }
}
