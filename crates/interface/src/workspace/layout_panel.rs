use std::rc::Rc;

use lince_content::world::World;
use lince_wire::ItemId;
use lince_workspace::layout_panel::{Host, LayoutPanel};

use crate::adding::Adder;

struct Resizer {
    adder: Adder,
}

impl Host for Resizer {
    fn resize(&self, _w: &mut World, item: ItemId, size: [f32; 2]) -> bool {
        self.adder.resize(item, size)
    }
}

pub fn install(w: &mut World, adder: &Adder) {
    LayoutPanel::of(w).set_host(Rc::new(Resizer {
        adder: adder.clone(),
    }));
}
