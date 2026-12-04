//! The Layout panel's side in the Program (the components' `layout_panel`): the exact size typed for
//! an item is carried out on the Stage thread — the placement resized from its top-left corner,
//! the size saved as one action of the Program's undo range (`Adder::resize`).

use std::rc::Rc;

use lince_content::world::World;
use lince_wire::ItemId;
use lince_workspace::layout_panel::{Host, LayoutPanel};

use crate::adding::Adder;

/// Carries the panel's sizes to the Stage.
struct Resizer {
    adder: Adder,
}

impl Host for Resizer {
    fn resize(&self, _w: &mut World, item: ItemId, size: [f32; 2]) -> bool {
        self.adder.resize(item, size)
    }
}

/// Gives the components' Layout panel what carries out its sizes.
pub fn install(w: &mut World, adder: &Adder) {
    LayoutPanel::of(w).set_host(Rc::new(Resizer {
        adder: adder.clone(),
    }));
}
