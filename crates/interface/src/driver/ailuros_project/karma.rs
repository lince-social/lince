//! The Karma Castle's way into Ailuros (01, the authoring-path inventory): **New Ailuros
//! project** places a blank Ailuros Project beside Karma, and **Open .ailuros** asks for one file
//! to read and opens it as a project through the same settings a Files drop uses once "Open as
//! Ailuros project" was chosen ([`super::opening::chosen`]). The Castle's own bounded reader then
//! validates the bytes on mount, exactly as for Open and a drop, so nothing is read here.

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

/// The Karma Castles waiting for the picker to answer "Open .ailuros".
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

/// The Ailuros Project Castle titled `title`, starting with `settings`.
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

/// A blank Ailuros Project: no source and nothing offered, so it shows New project and Open.
fn blank() -> NewItem {
    castle(super::ENTRY.name, Vec::new())
}

/// The Ailuros Project for a granted `.ailuros` the builder chose to open, or why not.
fn opened(source: &str, name: &str) -> Result<NewItem, &'static str> {
    if !place::is_place(source) {
        return Err("The picker answered with no file to read.");
    }
    if !drop::is_project(name) {
        return Err("Choose a .ailuros project file to open it as an Ailuros project.");
    }
    Ok(castle(name, super::opening::chosen(source, name)))
}

/// Hears Karma's two Ailuros events and the picker's answer. Once per World.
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

    /// New places the Ailuros Project Castle with no settings; Open places it with the granted
    /// place as the source it opens through, named by the file, and refuses a file that is no
    /// project and an answer that is no place.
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
