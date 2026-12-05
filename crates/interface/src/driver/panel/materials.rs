//! Inspect the licensed local pack, its eligibility and the user's explicit choice.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_specimen::properties::pack::{Choice, Kind, Pack, Resolution};
use std::{cell::RefCell, rc::Rc};

pub struct Bench {
    pack: Result<Pack, String>,
    kelvin: f64,
    choice: Option<Choice>,
}
impl Default for Bench {
    fn default() -> Self {
        Self {
            pack: Pack::import(include_bytes!(
                "../../../../specimen/tests/data/offline-materials.json"
            )),
            kelvin: 293.,
            choice: None,
        }
    }
}
pub fn show(w: &mut World, body: NodeIdx, bench: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    let borrowed = bench.borrow();
    let pack = match &borrowed.pack {
        Ok(p) => p,
        Err(e) => {
            look::paragraph(w, body, look::BODY, look::INK, e);
            return;
        }
    };
    let pressure = 101325.;
    look::label(w, body, look::TITLE, look::INK, "Material evidence");
    let row = look::wrap_row(w, body);
    for (label, t) in [("293 K", 293.), ("400 K", 400.)] {
        let bench = bench.clone();
        look::button(w, row, label, move |w| {
            let mut b = bench.borrow_mut();
            b.kelvin = t;
            b.choice = None;
            let rev = w.get(changed);
            w.set(changed, rev + 1);
        });
    }
    let state = match pack.resolve("fixture solid", Kind::Density, borrowed.kelvin, pressure) {
        Resolution::Conflict(_) => "Conflicting density measurements",
        Resolution::Supported(_) => "Supported density",
        Resolution::OutOfDomain(_) => "Outside evidence conditions",
        Resolution::Incomplete => "No density evidence",
    };
    look::label(w, body, look::BODY, look::INK, state);
    for c in pack.inspect() {
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "{} · {} revision {} · {} · retrieved {} · {} · {:?} K · {:?} Pa · {:?}",
                c.id,
                c.source,
                c.source_revision,
                c.license,
                c.retrieved,
                c.method,
                c.kelvin,
                c.pressure_pa,
                c.value.si()
            ),
        );
        if let Ok(choice) = pack.choose(&pack.revision, &c.id, borrowed.kelvin, pressure) {
            let bench = bench.clone();
            look::button(w, body, &format!("Choose {}", c.id), move |w| {
                bench.borrow_mut().choice = Some(choice.clone());
                let rev = w.get(changed);
                w.set(changed, rev + 1);
            });
        }
    }
    if let Some(choice) = &borrowed.choice {
        look::label(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "Selected {} from pack {}",
                choice.evidence.id, choice.pack_revision
            ),
        );
    }
}
