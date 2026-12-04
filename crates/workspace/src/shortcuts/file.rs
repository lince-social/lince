//! The interface configuration file as the components show it (parity SK78–SK80): `interface.lingua`
//! holds the bindings, Mod and the window layout; the Program watches it, reads it again when it
//! changes elsewhere, and keeps the last accepted settings when it does not read.
//!
//! [`Interface`] is a World extension the Program feeds: the file's status, the accepted
//! revision and the active window layout ([`super::layout::Values`]). The bindings themselves
//! stay in `Model::bindings`. What the user asks of the file — read it now, save the window
//! layout — goes to the Program through [`Host`].

use super::layout::Values;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub const TITLE: &str = "Interface configuration";
pub const READ_NOW: &str = "Read configuration now";
/// What the status says of a file that vanished.
pub const MISSING: &str =
    "The selected interface configuration is missing. Last accepted settings remain active.";

/// Where the file stands (SK80).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Status {
    /// No file is watched: a run without a data directory, or before the Program said.
    #[default]
    NotSelected,
    /// A read is running.
    Reading,
    /// The file is read and watched.
    Watched,
    /// There is no file yet; its folder is watched and Save creates it.
    NotSaved,
    /// The file does not read: the last accepted settings stay, with the reason.
    Kept(Arc<str>),
    /// The file was read, but changes made elsewhere are not noticed: the reason.
    Unwatched(Arc<str>),
}

impl Status {
    /// The status line.
    pub fn line(&self) -> String {
        match self {
            Status::NotSelected => "Interface preferences apply to this session; no configuration file is selected.".into(),
            Status::Reading => "Reading the selected configuration…".into(),
            Status::Watched => "External edits are watched. Valid replacements apply atomically; open drafts remain available for review.".into(),
            Status::NotSaved => "No interface configuration has been saved yet. The selected directory is watched; normal Save creates the file.".into(),
            Status::Kept(error) => format!("Last accepted settings remain active: {error}"),
            Status::Unwatched(error) => format!("Configuration watching is unavailable: {error}"),
        }
    }
}

/// The Program's side of the file.
pub trait Host {
    /// Read the file again now, whatever the watcher saw.
    fn read_now(&self, w: &mut World);
    /// Write the window layout into the file, keeping its other fields; the Program then sets
    /// [`Interface::layout`] and says "Saved." or why not in a notice.
    fn save_layout(&self, w: &mut World, values: Values);
}

/// The file's state for the components, a World extension ([`Interface::of`]).
pub struct Interface {
    pub status: Signal<Status>,
    /// 1 at start, one more each time new contents are accepted (SK80).
    pub revision: Signal<u64>,
    /// The active window layout: the accepted file's, or the defaults.
    pub layout: Signal<Values>,
    host: RefCell<Option<Rc<dyn Host>>>,
}

impl std::fmt::Debug for Interface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Interface")
            .field("hosted", &self.host.borrow().is_some())
            .finish_non_exhaustive()
    }
}

impl Interface {
    /// The program's one; made at the first call, in a scope of its own under the root, so its
    /// signals outlive every item's rows.
    pub fn of(w: &mut World) -> Rc<Interface> {
        if let Some(i) = w.ext::<Interface>() {
            return i;
        }
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let i = w.within(scope, |w| {
            Rc::new(Interface {
                status: w.signal(Status::NotSelected),
                revision: w.signal(1),
                layout: w.signal(Values::default()),
                host: RefCell::new(None),
            })
        });
        w.set_ext(i.clone());
        i
    }

    pub fn set_host(&self, host: Rc<dyn Host>) {
        *self.host.borrow_mut() = Some(host);
    }

    fn host(&self) -> Option<Rc<dyn Host>> {
        self.host.borrow().clone()
    }

    /// Asks the Program to read the file now; `false` without a Program behind the components.
    pub fn read_now(&self, w: &mut World) -> bool {
        let Some(host) = self.host() else {
            return false;
        };
        host.read_now(w);
        true
    }

    /// Asks the Program to save the window layout; `false` without a Program behind the components.
    pub fn save_layout(&self, w: &mut World, values: Values) -> bool {
        let Some(host) = self.host() else {
            return false;
        };
        host.save_layout(w, values);
        true
    }
}

/// "Interface configuration" under `page`: the status line, the accepted revision and "Read
/// configuration now" (SK80).
pub fn section(w: &mut World, page: NodeIdx) {
    let file = Interface::of(w);
    look::label(w, page, BODY, INK, TITLE);
    let status = file.status;
    look::status(w, page, "Interface configuration status", move |w| {
        w.with(status, |s| s.line()).into()
    });
    let row = look::row(w, page, 8.0);
    let revision = file.revision;
    look::value_label(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fit),
        SMALL,
        MUTED,
        "Accepted revision",
        move |w| format!("Accepted revision: {}", w.get(revision)).into(),
    );
    look::button(w, row, READ_NOW, move |w| {
        file.read_now(w);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_status_has_its_line() {
        assert!(
            Status::NotSaved
                .line()
                .starts_with("No interface configuration has been saved yet.")
        );
        assert_eq!(
            Status::Kept(MISSING.into()).line(),
            format!("Last accepted settings remain active: {MISSING}")
        );
        assert_eq!(
            Status::Unwatched("no inotify".into()).line(),
            "Configuration watching is unavailable: no inotify"
        );
        assert_eq!(Status::default(), Status::NotSelected);
    }
}
