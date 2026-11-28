//! What the Stage says about the canvas, kept for the pages that read it: the selection and
//! whether edit mode is on (`ShellEvent::Selection`, `ShellEvent::Mode`). One listener for the
//! crate, made once; a page reads the signals only while it is built.

use lince_content::reactive::{RtExt, Signal};
use lince_content::vocab::ItemId;
use lince_content::world::{ShellEvent, World};
use std::rc::Rc;

pub struct Selection {
    /// The selected items, in the order they were selected.
    pub items: Signal<Vec<ItemId>>,
    /// Edit mode is on.
    pub edit: Signal<bool>,
}

impl Selection {
    /// Made once, in the scope that outlives every page.
    pub fn install(w: &mut World) -> Rc<Selection> {
        let s = Rc::new(Selection { items: w.signal(Vec::new()), edit: w.signal(false) });
        let heard = s.clone();
        w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
            ShellEvent::Selection { items, .. } => w.set(heard.items, items.clone()),
            ShellEvent::Mode { edit } => w.set(heard.edit, *edit),
            _ => {}
        }));
        s
    }

    /// The first selected item that still exists, tracked on the selection.
    pub fn first(&self, w: &mut World) -> Option<ItemId> {
        let items = w.get(self.items);
        items.into_iter().find(|i| w.items.contains_key(i))
    }
}
