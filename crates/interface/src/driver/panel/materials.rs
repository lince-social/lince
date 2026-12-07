//! Inspect the licensed local pack, its eligibility and the user's explicit choice.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_specimen::properties::pack;
use lince_specimen::properties::pack::{Choice, Kind, Pack, Resolution};
use std::{
    cell::RefCell,
    io::{Read, Write},
    path::PathBuf,
    rc::Rc,
};

pub struct Bench {
    pack: Result<Pack, String>,
    kelvin: f64,
    choice: Option<Choice>,
    path: Option<PathBuf>,
    status: String,
    busy: bool,
}
impl Default for Bench {
    fn default() -> Self {
        Self {
            pack: Pack::import(include_bytes!(
                "../../../../specimen/tests/data/offline-materials.json"
            )),
            kelvin: 293.,
            choice: None,
            path: None,
            status: String::new(),
            busy: false,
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
    let field = look::field(
        w,
        body,
        "Offline pack or saved decision JSON",
        "",
        1024 * 1024,
    );
    if let Some(f) = w.fields.get_mut(&field) {
        f.field.multiline = true;
    }
    for action in ["Import JSON", "Import NIST silicon", "Reopen last decision"] {
        let bench = bench.clone();
        look::button(w, row, action, move |w| {
            let mut b = bench.borrow_mut();
            if b.busy {
                return;
            }
            let text = if action == "Import JSON" {
                Some(look::field_text(w, field).into_bytes())
            } else {
                None
            };
            let file = b.path.clone();
            b.busy = true;
            b.status = "Importing evidence".into();
            let reply = bench.clone();
            crate::study_waiter::wait(
                w,
                move || -> Result<_, String> {
                    let bytes = match (action, text) {
                        (_, Some(bytes)) => bytes,
                        ("Import NIST silicon", _) => {
                            include_bytes!("../../../../specimen/tests/data/nist-silicon.json")
                                .to_vec()
                        }
                        _ => {
                            let mut bytes = Vec::new();
                            std::fs::File::open(file.ok_or("Save a decision first")?)
                                .map_err(|e| e.to_string())?
                                .take(1024 * 1024 + 1)
                                .read_to_end(&mut bytes)
                                .map_err(|e| e.to_string())?;
                            bytes
                        }
                    };
                    super::material_file::import(bytes).and_then(|answer| pack::open(&answer))
                },
                move |w, result| {
                    let mut b = reply.borrow_mut();
                    b.busy = false;
                    match result {
                        Ok((pack, choice)) => {
                            if let Some(c) = &choice {
                                b.kelvin = c.kelvin;
                            }
                            b.pack = Ok(pack);
                            b.choice = choice;
                            b.status = "Offline evidence opened".into();
                        }
                        Err(e) => b.status = e,
                    }
                    let n = w.get(changed);
                    w.set(changed, n + 1);
                },
            );
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
    if !borrowed.status.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, &borrowed.status);
    }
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
    for material in pack
        .inspect()
        .iter()
        .map(|c| c.material.as_str())
        .collect::<std::collections::BTreeSet<_>>()
    {
        let state = match pack.resolve(material, Kind::Density, borrowed.kelvin, pressure) {
            Resolution::Conflict(_) => "Conflicting density measurements",
            Resolution::Supported(_) => "Supported density",
            Resolution::OutOfDomain(_) => "Outside evidence conditions",
            Resolution::Incomplete => "No density evidence",
        };
        look::label(w, body, look::BODY, look::INK, state);
        look::label(w, body, look::BODY, look::INK, material);
    }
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
        if c.conditions_unknown {
            look::label(
                w,
                body,
                look::BODY,
                look::INK,
                "Physical conditions unspecified",
            );
        }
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
        let bench = bench.clone();
        look::button(w, body, "Save evidence decision", move |w| {
            let mut b = bench.borrow_mut();
            let result = (|| -> Result<PathBuf, String> {
                let bytes = pack::save(b.pack.as_ref().map_err(Clone::clone)?, b.choice.as_ref())?;
                let mut file = tempfile::Builder::new()
                    .prefix("lince-material-")
                    .suffix(".json")
                    .tempfile()
                    .map_err(|e| e.to_string())?;
                file.write_all(&bytes).map_err(|e| e.to_string())?;
                Ok(file.keep().map_err(|e| e.to_string())?.1)
            })();
            match result {
                Ok(path) => {
                    b.status = format!("Saved {}", path.display());
                    b.path = Some(path);
                }
                Err(e) => b.status = e,
            }
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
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
