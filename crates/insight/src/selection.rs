//! What the Stage says about the canvas, kept for the pages that read it: the selection, whether
//! edit mode is on, and the element whose control the pointer or the keyboard is on
//! (`ShellEvent::Selection`, `ShellEvent::Mode`, `ShellEvent::Tooltip`). One listener for the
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
    /// The element whose control the pointer is over, or the keyboard is on: the Stage tells
    /// Content of a control with help text entered and left, and of nothing else under the
    /// pointer. Dropped when edit mode ends (IN3).
    pub hovered: Signal<Option<ItemId>>,
}

impl Selection {
    /// Made once, in the scope that outlives every page.
    pub fn install(w: &mut World) -> Rc<Selection> {
        let s = Rc::new(Selection {
            items: w.signal(Vec::new()),
            edit: w.signal(false),
            hovered: w.signal(None),
        });
        let heard = s.clone();
        w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
            ShellEvent::Selection { items, .. } => w.set(heard.items, items.clone()),
            ShellEvent::Mode { edit } => {
                w.set(heard.edit, *edit);
                if !*edit {
                    w.set(heard.hovered, None);
                }
            }
            ShellEvent::Tooltip { item, on: true, .. } => w.set(heard.hovered, Some(*item)),
            ShellEvent::Tooltip {
                item, on: false, ..
            } => {
                if w.peek(heard.hovered).flatten() == Some(*item) {
                    w.set(heard.hovered, None);
                }
            }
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
