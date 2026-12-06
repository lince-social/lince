use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_ecad::equivalent::{Equivalent, OperatingPoint};
use std::{cell::RefCell, rc::Rc};
#[derive(Default)]
pub struct Bench {
    model: Option<Equivalent>,
    report: String,
    busy: bool,
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    look::label(w, body, look::TITLE, look::INK, "B44 lamp port equivalent");
    look::paragraph(
        w,
        body,
        look::BODY,
        look::INK,
        "LAMP+ / LAMP− · 5 V supply · gate conducting and return closed · 50–400 Ω · 20–100 ms at 1 ms intervals",
    );
    let row = look::wrap_row(w, body);
    for (name, load) in [
        ("Compare 75 Ω", 75.),
        ("Compare 150 Ω", 150.),
        ("Try 10 Ω", 10.),
    ] {
        let b = b.clone();
        look::button(w, row, name, move |w| {
            let mut s = b.borrow_mut();
            if s.busy {
                return;
            }
            s.busy = true;
            let cached = s.model.take();
            let b = b.clone();
            w.job(move||{let model=cached.map_or_else(Equivalent::identify,Ok)?;let result=model.compare(OperatingPoint::fixture(load)).map(|(r,d)|format!("Detailed {:.6} V / {:.6} A · equivalent {:.6} V / {:.6} A · Rth {:.6} Ω · max ΔV {:.3e} V · detailed 20 time steps, equivalent one port evaluation",d.volts,d.amps,r.volts,r.amps,model.series_ohm,model.max_v_error)).unwrap_or_else(|e|e);Ok::<_,String>((model,result))},move|w,result|{let mut s=b.borrow_mut();s.busy=false;match result{Ok((m,v))=>{s.model=Some(m);s.report=v},Err(e)=>s.report=e}let n=w.get(changed);w.set(changed,n+1);});
        });
    }
    look::paragraph(w, body, look::BODY, look::INK, &b.borrow().report);
}
