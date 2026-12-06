use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_ecad::powered::Lamp;
use std::{cell::RefCell, rc::Rc};
#[derive(Default)]
pub struct Bench {
    lamp: Option<Lamp>,
    error: String,
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    if b.borrow().lamp.is_none() {
        let mut s = b.borrow_mut();
        match Lamp::new(72) {
            Ok(l) => s.lamp = Some(l),
            Err(e) => s.error = format!("{e:?}"),
        }
    }
    let s = b.borrow();
    look::label(w, body, look::TITLE, look::INK, "B44 powered lamp");
    look::label(w, body, look::TITLE, 0xffcb5aff, "● Authored glow");
    if let Some(r) = s.lamp.as_ref().and_then(|l| l.read().ok()) {
        let level = (45. + 210. * r.brightness) as u32;
        look::label(
            w,
            body,
            look::TITLE,
            (level << 24) | (level << 16) | 0x4aff,
            if r.brightness > 0. {
                "● Powered lamp lit"
            } else {
                "○ Powered lamp dark"
            },
        );
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "{} ms · gate {:.3} V · load {:.3} V / {:.3} mA · {:.3} W · supply available {}",
                r.ns / 1_000_000,
                r.gate_v,
                r.volts,
                1000. * r.amps,
                r.watts,
                r.available
            ),
        );
    }
    if !s.error.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, &s.error);
    }
    let row = look::wrap_row(w, body);
    for a in [
        "Pass movement sensor",
        "Advance 20 ms",
        "Open or close return",
        "Toggle supply",
        "Use 200 ohm load",
    ] {
        let b = b.clone();
        look::button(w, row, a, move |w| {
            let mut s = b.borrow_mut();
            if let Some(l) = s.lamp.as_mut() {
                let run = (|| {
                    match a {
                        "Open or close return" => l.return_path(!l.return_closed)?,
                        "Toggle supply" => l.supply(!l.supply_on)?,
                        "Use 200 ohm load" => l.load(200.)?,
                        _ => {}
                    }
                    for i in 0..20 {
                        l.step(a == "Pass movement sensor" && i == 0)?;
                    }
                    Ok::<_, lince_network_solver::Error>(())
                })();
                s.error = run.err().map_or(String::new(), |e| format!("{e:?}"));
            }
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
}
