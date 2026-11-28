//! Named events one tool emits for another tool, or for the Program, that no tool's own Program
//! side hears (P-87). Tool crates never depend on each other, so what one asks of another goes
//! through the root as a named event and the Program carries it:
//!
//! - **Karma's firmware setup** (`lince_tools_life::karma::firmware`): "Choose project folder"
//!   ("choose-folder") opens the interface's file picker in its folder mode for the castle, and
//!   the folder granted is answered with "folder-chosen"; "Edit firmware" and "Firmware
//!   resources" ("open-file" with a path as text) open the file in the code editor, through the
//!   grant of the folder the user chose.
//! - **"Open Video Castle"** ("open-signal-video") and **"Open Simulation"** ("open-simulation"):
//!   neither castle is on the new core yet, and the Program says so in a line.
//! - **A query the Protein Castle's editor ran for Boards' assertion view** ("query-run"): the
//!   view takes it (Records' own listener saves a Protein Area's).
//! - **A file moved or renamed in the file explorer** ("file-moved"): sent on as
//!   `lince_tool_hosts::SOURCE_MOVED`, a shape whoever shows files can hear without depending on
//!   the file tools.
//!
//! "trust-open" is heard by `trust.rs`, the explorer's "open-file" by `files.rs`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use engine::file_grants::{FileGrants, GrantToken};
use lince_content::reactive::RtExt;
use lince_content::vocab::{FileMode, FileScope, ItemId};
use lince_content::world::{ShellEvent, World};
use lince_tools_files::explorer::{self, Moved, OpenFile};
use lince_tools_life::karma::{firmware, sim};
use lince_tools_records::protein;

/// The Cell's file grants, set once the backend is open: a granted folder's path is read from
/// them, on the Content thread (a lookup in a table, no file work).
pub type GrantsSlot = Arc<OnceLock<FileGrants>>;

pub const NO_VIDEO: &str = "The Video Castle is not available yet.";
pub const NO_SIMULATION: &str = "The Simulation Castle is not available yet.";
pub const CHOOSE_FIRST: &str = "Choose the project folder with \"Choose project folder\" first: its files open through that choice.";
pub const NOT_TEXT: &str = "The chosen folder's path is not readable text.";
pub const NOT_READY: &str = "The Cell is not open yet. Choose the folder again in a moment.";

/// A folder chosen for a castle: the grant's source and the folder's path.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Chosen {
    item: ItemId,
    source: Arc<str>,
    path: PathBuf,
}

struct Carried {
    grants: GrantsSlot,
    /// The folder each castle last chose, while its item exists.
    folders: RefCell<Vec<Chosen>>,
    /// Castles whose folder choice is open in the picker.
    asking: RefCell<Vec<ItemId>>,
}

impl Carried {
    /// Whether `item` was waiting for its folder; it no longer is.
    fn answered(&self, item: ItemId) -> bool {
        let mut asking = self.asking.borrow_mut();
        let before = asking.len();
        asking.retain(|i| *i != item);
        asking.len() != before
    }
}

/// The path behind a grant's source (`file:<32 hexadecimal digits>`, nothing after it).
fn granted_path(grants: &FileGrants, source: &str) -> Option<PathBuf> {
    let token = GrantToken::parse(source.strip_prefix("file:")?)?;
    Some(grants.grant(token)?.path)
}

/// The place of the file at `path` inside one of the chosen folders: the folder's source and the
/// path under it, with `/` between its parts. The longest folder that holds it wins.
fn place_in(folders: &[Chosen], path: &Path) -> Option<String> {
    let (folder, inside) = folders.iter().filter_map(|f| path.strip_prefix(&f.path).ok().map(|inside| (f, inside))).min_by_key(|(_, inside)| inside.components().count())?;
    let mut place = String::from(&*folder.source);
    for part in inside.components() {
        let std::path::Component::Normal(name) = part else { return None };
        place.push('/');
        place.push_str(name.to_str()?);
    }
    Some(place)
}

/// "folder-chosen" as the firmware setup reads it: `{"for": the item, "path"}`.
fn folder_chosen(item: ItemId, path: &str) -> Arc<str> {
    Arc::from(serde_json::json!({ "for": u64::from(item), "path": path }).to_string())
}

/// Installs the listeners; `grants` is set when the backend is open.
pub fn install(w: &mut World, grants: GrantsSlot) {
    let carried = Rc::new(Carried { grants, folders: RefCell::default(), asking: RefCell::default() });
    let root = w.rt.root();
    let open_file = w.rt.event_name(firmware::OPEN_FILE);
    let choose = w.rt.event_name(firmware::CHOOSE_FOLDER);
    let chosen = w.rt.event_name(firmware::FOLDER_CHOSEN);
    let open_video = w.rt.event_name(firmware::OPEN_SIGNAL_VIDEO);
    let open_simulation = w.rt.event_name(sim::OPEN_SIMULATION);
    let ran = w.rt.event_name(protein::QUERY_RUN);
    let moved = w.rt.event_name(explorer::FILE_MOVED);
    let source_moved = w.rt.event_name(lince_tool_hosts::SOURCE_MOVED);
    w.within(root, |w| {
        // A file named by its path (the explorer's own "open-file" carries an `OpenFile`, which
        // `files.rs` places): opened through the grant of the folder chosen for a castle.
        let c = carried.clone();
        w.listen(open_file, move |w, msg| {
            let Some(path) = msg.payload.downcast_ref::<Arc<str>>() else { return };
            let place = place_in(&c.folders.borrow(), Path::new(&**path));
            match place {
                Some(place) => {
                    let name: Arc<str> = lince_tools_files::runs::place::name_of(&place).into();
                    w.emit(root, open_file, Rc::new(OpenFile { place: Arc::from(place), name }));
                }
                None => w.notices.push(Arc::from(CHOOSE_FIRST)),
            }
        });
        // The picker's folder mode, for the castle that asks: reading and writing, since the
        // setup creates the starter project there.
        let c = carried.clone();
        w.listen(choose, move |w, msg| {
            let Some(item) = msg.payload.downcast_ref::<u64>().and_then(|i| ItemId::try_from(*i).ok()) else { return };
            c.folders.borrow_mut().retain(|f| w.items.contains_key(&f.item));
            if w.pick_file(item, FileMode::ReadWrite, FileScope::Folder, false).is_none() {
                return w.notices.push(Arc::from(lince_content::files::NO_PICKER));
            }
            let mut asking = c.asking.borrow_mut();
            if !asking.contains(&item) {
                asking.push(item);
            }
        });
        w.listen(open_video, |w, _| w.notices.push(Arc::from(NO_VIDEO)));
        w.listen(open_simulation, |w, _| w.notices.push(Arc::from(NO_SIMULATION)));
        // Boards' assertion view lists its own Protein, not one of a subscription the castle can
        // issue again: it takes the query here, and its settings save it.
        w.listen(ran, |w, msg| {
            let Some(run) = msg.payload.downcast_ref::<protein::QueryRun>() else { return };
            if let Some(b) = w.ext::<crate::boards::Installed>() {
                b.boards.set_assertion_query(w, run.owner, run.query.clone());
            }
        });
        w.listen(moved, move |w, msg| {
            if let Some(m) = msg.payload.downcast_ref::<Moved>() {
                w.emit(root, source_moved, Rc::new(lince_tool_hosts::SourceMoved { from: m.from.clone(), to: m.to.clone() }));
            }
        });
        // The picker's answer for a castle that asked for its folder.
        let c = carried.clone();
        w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
            ShellEvent::FileGranted { item, grants } if c.answered(*item) => {
                let Some(grant) = grants.iter().find(|g| g.scope == FileScope::Folder) else { return };
                let Some(table) = c.grants.get() else { return w.notices.push(Arc::from(NOT_READY)) };
                let Some(path) = granted_path(table, &grant.source) else { return };
                let Some(text) = path.to_str().map(str::to_owned) else { return w.notices.push(Arc::from(NOT_TEXT)) };
                let mut folders = c.folders.borrow_mut();
                folders.retain(|f| f.item != *item);
                folders.push(Chosen { item: *item, source: Arc::from(&*grant.source), path });
                drop(folders);
                w.emit(root, chosen, Rc::new(folder_chosen(*item, &text)));
            }
            ShellEvent::FileRefused { item, reason } if c.answered(*item) => {
                if &**reason != lince_content::files::CANCELLED {
                    w.notices.push(Arc::from(&**reason));
                }
            }
            _ => {}
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chosen(item: ItemId, source: &str, path: &str) -> Chosen {
        Chosen { item, source: Arc::from(source), path: PathBuf::from(path) }
    }

    #[test]
    fn a_path_opens_through_the_folder_chosen_that_holds_it() {
        let folders = [chosen(1, "file:aa", "/home/u/fw"), chosen(2, "file:bb", "/home/u/fw/nested")];
        assert_eq!(place_in(&folders, Path::new("/home/u/fw/main/main.c")).as_deref(), Some("file:aa/main/main.c"));
        // The folder nearest the file is the one whose grant names it.
        assert_eq!(place_in(&folders, Path::new("/home/u/fw/nested/resources.json")).as_deref(), Some("file:bb/resources.json"));
        // The folder itself is its grant's source.
        assert_eq!(place_in(&folders, Path::new("/home/u/fw")).as_deref(), Some("file:aa"));
    }

    #[test]
    fn a_path_outside_every_chosen_folder_has_no_place() {
        let folders = [chosen(1, "file:aa", "/home/u/fw")];
        assert_eq!(place_in(&folders, Path::new("/home/u/other/main.c")), None);
        assert_eq!(place_in(&folders, Path::new("/home/u/fw-2/main.c")), None, "a name that only starts alike is another folder");
        assert_eq!(place_in(&folders, Path::new("/home/u/fw/../secret")), None, "no step out of the folder");
        assert_eq!(place_in(&[], Path::new("/home/u/fw/main.c")), None);
    }

    #[test]
    fn a_chosen_folder_is_answered_as_the_setup_reads_it() {
        let text = folder_chosen(7, "/home/u/fw");
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!((v["for"].as_u64(), v["path"].as_str()), (Some(7), Some("/home/u/fw")));
    }

    #[test]
    fn a_grants_source_reads_only_as_a_whole_token() {
        let grants = FileGrants::with_data_folder(PathBuf::from("/nonexistent"));
        assert_eq!(granted_path(&grants, "file:00112233445566778899aabbccddeeff"), None, "an unknown grant");
        assert_eq!(granted_path(&grants, "file:00112233445566778899aabbccddeeff/inside"), None);
        assert_eq!(granted_path(&grants, "00112233445566778899aabbccddeeff"), None);
    }
}
