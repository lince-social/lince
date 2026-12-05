use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_network_solver::{
    policy::Policy,
    transition::{Boundary, Fidelity},
};
use std::{cell::RefCell, rc::Rc};
#[derive(Default)]
pub struct Bench {
    owner: Option<Policy>,
    message: String,
    cached: Option<String>,
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    if b.borrow().owner.is_none() {
        let mut s = b.borrow_mut();
        match Policy::new(75) {
            Ok(p) => s.owner = Some(p),
            Err(e) => s.message = format!("{e:?}"),
        }
    }
    let s = b.borrow();
    look::label(w, body, look::TITLE, look::INK, "B44 adaptive RC timer");
    if let Some(p) = &s.owner {
        let o = p.observe();
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "{:?} · {:?} · {:.6} V · {} ns · work {} · {} switches · paused {}",
                o.effective,
                o.reason,
                o.state.storage,
                o.state.time_ns,
                o.work,
                p.history().len(),
                o.paused
            ),
        );
    }
    if let Some(c) = &s.cached {
        look::paragraph(w, body, look::BODY, look::INK, c);
    }
    if !s.message.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, &s.message);
    }
    let row = look::wrap_row(w, body);
    for a in [
        "High pressure",
        "Low pressure",
        "Threshold band",
        "Require detailed steps",
        "Pin reduced",
        "Clear pin",
        "Peak budget one",
        "Peak budget five",
        "Step 5 ms",
        "Observe only",
        "Reopen offline",
    ] {
        let b = b.clone();
        look::button(w, row, a, move |w| {
            let mut s = b.borrow_mut();
            let Some(p) = s.owner.as_mut() else { return };
            let o = p.observe();
            let mut d = p.demand();
            let result = (|| -> Result<(), String> {
                match a {
                    "High pressure" => {
                        d.automatic = true;
                        d.pressure_percent = 90;
                    }
                    "Low pressure" => {
                        d.automatic = true;
                        d.pressure_percent = 45;
                    }
                    "Threshold band" => {
                        d.automatic = true;
                        d.pressure_percent = 70;
                    }
                    "Require detailed steps" => d.detailed_steps = !d.detailed_steps,
                    "Pin reduced" => d.pinned = Some(Fidelity::Reduced),
                    "Clear pin" => d.pinned = None,
                    "Peak budget one" => d.peak_slots = 1,
                    "Peak budget five" => d.peak_slots = 5,
                    "Step 5 ms" => {
                        p.advance(o.state.time_ns.saturating_add(5_000_000))
                            .map_err(|e| format!("{e:?}"))?;
                        return Ok(());
                    }
                    "Observe only" => {
                        s.cached = Some(format!(
                            "Viewer · {:.5} V at {} ns",
                            o.state.storage, o.state.time_ns
                        ));
                        return Ok(());
                    }
                    "Reopen offline" => {
                        let original = o.state;
                        let bytes = serde_json::to_vec(&(
                            1u8,
                            "series-rc/1",
                            original.writer,
                            original.revision,
                            original.time_ns,
                            original.storage,
                            original.deadline_ns,
                            original.delivered,
                        ))
                        .map_err(|e| e.to_string())?;
                        let (
                            format,
                            model,
                            writer,
                            revision,
                            time_ns,
                            storage,
                            deadline_ns,
                            delivered,
                        ): (
                            u8,
                            String,
                            u64,
                            u64,
                            u64,
                            f64,
                            Option<u64>,
                            u64,
                        ) = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                        if format != 1 || model != "series-rc/1" {
                            return Err("Unsupported offline model".into());
                        }
                        let restored = Policy::restore(
                            lince_network_solver::policy::Observation {
                                state: Boundary {
                                    writer,
                                    revision,
                                    time_ns,
                                    storage,
                                    deadline_ns,
                                    delivered,
                                },
                                ..o
                            },
                            d,
                            p.last_switch(),
                            75,
                        )
                        .map_err(|e| format!("{e:?}"))?;
                        *p = restored;
                        return Ok(());
                    }
                    _ => {}
                }
                p.configure(d).map_err(|e| format!("{e:?}"))?;
                Ok(())
            })();
            s.message = result.err().unwrap_or_default();
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
}
