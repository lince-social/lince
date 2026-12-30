use super::{ac_sweep, avr_gpio, bus_trace, hdl_part, instrument, offline_circuit, rf_ports};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use std::{cell::RefCell, rc::Rc};

pub(crate) fn mount(w: &mut World, parent: NodeIdx) {
    let panels = [
        avr_gpio::PANEL,
        hdl_part::PANEL,
        ac_sweep::PANEL,
        rf_ports::PANEL,
        offline_circuit::PANEL,
    ];
    let benches = panels.map(|_| Rc::new(RefCell::new(instrument::Bench::default())));
    let bus = Rc::new(RefCell::new(bus_trace::Bench::default()));
    let revision = w.signal(0_u64);
    let selected = w.signal(None::<usize>);
    let row = look::wrap_row(w, parent);
    look::button(w, row, "I²C", move |w| w.set(selected, None));
    for (index, panel) in panels.iter().enumerate() {
        look::button(w, row, panel.title, move |w| w.set(selected, Some(index)));
    }
    w.effect(move |w| {
        let i = w.get(selected);
        w.get(revision);
        w.untrack(|w| match i {
            None => bus_trace::show(w, parent, &bus, revision),
            Some(i) => panels[i].show(w, parent, &benches[i], revision),
        });
    });
}
