use lince_content::reactive::{RtExt, Signal};
use lince_content::vocab::ItemId;
use lince_content::world::{ShellEvent, World};
use std::rc::Rc;

pub struct Selection {
    pub items: Signal<Vec<ItemId>>,
    pub edit: Signal<bool>,
    pub hovered: Signal<Option<ItemId>>,
}

impl Selection {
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

    pub fn first(&self, w: &mut World) -> Option<ItemId> {
        let items = w.get(self.items);
        items.into_iter().find(|i| w.items.contains_key(i))
    }
}
