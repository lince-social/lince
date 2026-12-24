use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::vocab::{FileMode, FileScope, ItemId};
use lince_content::world::{ShellEvent, World};
use lince_files::drop;
use lince_files::runs::place;
use lince_life::karma::firmware::{NEW_AILUROS_PROJECT, OPEN_AILUROS_PROJECT};
use lince_scene::{Content, Text, Value};

use crate::adding::NewItem;

#[derive(Default)]
struct Asking(RefCell<Vec<ItemId>>);

impl Asking {
    fn answered(&self, item: ItemId) -> bool {
        let mut asking = self.0.borrow_mut();
        let before = asking.len();
        asking.retain(|i| *i != item);
        asking.len() != before
    }
}

fn castle(title: &str, settings: Vec<(Text, Value)>) -> NewItem {
    NewItem {
        placement: crate::adding::new_placement(
            Content::Native {
                kind: Text::from(super::ENTRY.kind),
            },
            [0.0, 0.0],
            super::ENTRY.size,
            title,
        ),
        area: None,
        settings,
    }
}

fn blank() -> NewItem {
    castle(super::ENTRY.name, Vec::new())
}

fn opened(source: &str, name: &str) -> Result<NewItem, &'static str> {
    if !place::is_place(source) {
        return Err("The picker answered with no file to read.");
    }
    if !drop::is_project(name) {
        return Err("Choose a .ailuros project file to open it as an Ailuros project.");
    }
    Ok(castle(name, super::opening::chosen(source, name)))
}

pub(crate) fn install(w: &mut World) {
    let asking = Rc::new(Asking::default());
    let root = w.rt.root();
    let new = w.rt.event_name(NEW_AILUROS_PROJECT);
    let open = w.rt.event_name(OPEN_AILUROS_PROJECT);
    w.within(root, |w| {
        w.listen(new, |w, msg| {
            if let Some(karma) = msg
                .payload
                .downcast_ref::<u64>()
                .and_then(|i| ItemId::try_from(*i).ok())
            {
                crate::store::add_near(w, vec![blank()], karma);
            }
        });
        let a = asking.clone();
        w.listen(open, move |w, msg| {
            let Some(karma) = msg
                .payload
                .downcast_ref::<u64>()
                .and_then(|i| ItemId::try_from(*i).ok())
            else {
                return;
            };
            {
                let mut waiting = a.0.borrow_mut();
                waiting.retain(|i| w.items.contains_key(i));
                if !waiting.contains(&karma) {
                    waiting.push(karma);
                }
            }
            if w.pick_file(karma, FileMode::Read, FileScope::File, false).is_none() {
                a.answered(karma);
                w.notices.push(Arc::from(lince_content::files::NO_PICKER));
            }
        });
    });
    w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
        ShellEvent::FileGranted { item, grants } if asking.answered(*item) => {
            let Some(grant) = grants.iter().find(|g| g.scope == FileScope::File) else {
                return;
            };
            match opened(&grant.source, &grant.name) {
                Ok(project) => {
                    crate::store::add_near(w, vec![project], *item);
                }
                Err(why) => w.notices.push(Arc::from(why)),
            }
        }
        ShellEvent::FileRefused { item, reason } if asking.answered(*item) => {
            if &**reason != lince_content::files::CANCELLED {
                w.notices.push(Arc::from(&**reason));
            }
        }
        _ => {}
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn karma_places_a_blank_project_and_opens_a_granted_ailuros() {
        let kind = |item: &NewItem| match &item.placement.content {
            Content::Native { kind } => kind.to_string(),
            _ => String::new(),
        };
        let new = blank();
        assert_eq!(kind(&new), super::super::ENTRY.kind);
        assert!(new.settings.is_empty());

        let place = "file:0123456789abcdef0123456789abcdef";
        let open = opened(place, "Head.ailuros").expect("a project");
        assert_eq!(kind(&open), super::super::ENTRY.kind);
        assert_eq!(open.settings, super::super::opening::chosen(place, "Head.ailuros"));
        assert!(opened(place, "notes.txt").unwrap_err().contains(".ailuros"));
        assert!(opened("/home/u/Head.ailuros", "Head.ailuros").is_err());
    }
}
