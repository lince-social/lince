//! The "Offline package" section of the edit panel's Workspaces tab: Workspace stage 020's exhibit
//! in the Laboratory's Showoff workspace (and every other workspace).
//!
//! "Export the scene package" exports the supplied scene's profile (`lince_world::package`): the
//! bracket assembly scene, the parts library its washer comes from and the payloads its objects
//! and ground use, to level 1, for the people the scene is shared with. The private workshop notes
//! and the jig's private surface are left out whole. Both forms are written: the packed form (a
//! header-first table of hash, offset and length sorted by hash, then the blobs) and the
//! directory form. "Inspect the package" maps the pack, verifies every blob and compares the two
//! forms. "Open it with the network off" reopens both through a gate that refuses every request,
//! with the packed form standing behind it as the peer, and counts what reached it. "Remove a
//! required payload" opens a copy without the ground's coarsest tile and shows what is missing and
//! what to do, then opens it with the network on. "Locate one payload" reads the pack's index by
//! ranges and one payload with one range read. "Interrupt and resume a transfer" fetches the pack
//! over a connection that drops, then resumes.
//!
//! The documents are the one store's own chunks (`lince_journal::model::tree`), so the reopened
//! scene hashes to the revision it was exported at. Each step runs in a thread of its own; when it
//! ends its report replaces the status. The package is written in the Program's data directory
//! (`showoff-offline-package`); each export replaces it.
//!
//! The section is hosted by the edit panel through `lince_component_hosts::OfflinePackagePage`.

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use lince_journal::model::tree::{Revision, Tree, load};
use lince_scene::doc::Document;
use lince_world::package::scenario::Showcase;
use lince_world::package::{DocumentForm, Hash};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub const HEADING: &str = "Offline package";
pub const CLOSE: &str = "Close offline package";
pub const STATUS: &str = "Offline package status";
pub const EXPORT: &str = "Export the scene package";
pub const INSPECT: &str = "Inspect the package";
pub const OPEN: &str = "Open it with the network off";
pub const REMOVE: &str = "Remove a required payload";
pub const LOCATE: &str = "Locate one payload";
pub const TRANSFER: &str = "Interrupt and resume a transfer";
const ABOUT: &str = "A scene carried offline: its profile's permitted dependency closure exported to a Workspace package, packed as a table of hash, offset and length sorted by hash followed by the blobs, and reopened with the network off.";
const READY: &str = "Export the scene package to write both forms.";
const BUSY: &str = "Still running: wait for this step to finish.";
const NO_THREAD: &str = "The step could not start.";
/// The package's folder in the Program's data directory.
const FOLDER: &str = "showoff-offline-package";

/// The one store's content-addressed tree: how a package carries a model document.
pub(crate) struct OneStore;

impl DocumentForm for OneStore {
    fn chunks(&self, doc: &Document) -> (Hash, Vec<(Hash, Vec<u8>)>) {
        let mut tree = Tree::of(doc);
        let (revision, chunks) = tree.chunks(doc, &|_: &Hash| false);
        (revision.0, chunks)
    }

    fn load(
        &self,
        get: &dyn Fn(&Hash) -> io::Result<Vec<u8>>,
        revision: &Hash,
    ) -> Result<Document, String> {
        load(get, &Revision(*revision))
            .map(|(doc, _)| doc)
            .map_err(|e| e.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Export,
    Inspect,
    Open,
    Remove,
    Locate,
    Transfer,
}

impl Step {
    /// What the status says while the step runs.
    fn working(self) -> &'static str {
        match self {
            Step::Export => "Exporting the scene package…",
            Step::Inspect => "Inspecting the package…",
            Step::Open => "Opening the package with the network off…",
            Step::Remove => "Removing a required payload…",
            Step::Locate => "Locating one payload…",
            Step::Transfer => "Transferring the package…",
        }
    }

    /// The first words of its report: the scenario's own, which the driver case waits for.
    #[cfg(test)]
    fn done(self) -> &'static str {
        use lince_world::package::scenario::{
            EXPORTED, INSPECTED, LOCATED, OPENED, REMOVED, TRANSFERRED,
        };
        match self {
            Step::Export => EXPORTED,
            Step::Inspect => INSPECTED,
            Step::Open => OPENED,
            Step::Remove => REMOVED,
            Step::Locate => LOCATED,
            Step::Transfer => TRANSFERRED,
        }
    }
}

/// What the section keeps across its builds.
struct Kept {
    status: Signal<Arc<str>>,
    shown: Signal<bool>,
    showcase: Arc<Mutex<Showcase>>,
    busy: Arc<AtomicBool>,
}

/// Installs the section's builder for the edit panel's Workspaces tab; `data` is the Program's
/// data directory.
pub fn install(w: &mut World, data: &Path) {
    let root = w.rt.root();
    let (status, shown) = w.within(root, |w| {
        (w.signal(Arc::<str>::from(READY)), w.signal(false))
    });
    let folder: PathBuf = data.join(FOLDER);
    let kept = Rc::new(Kept {
        status,
        shown,
        showcase: Arc::new(Mutex::new(Showcase::new(&folder, Box::new(OneStore)))),
        busy: Arc::new(AtomicBool::new(false)),
    });
    w.set_ext(Rc::new(lince_component_hosts::OfflinePackagePage(Rc::new(
        move |w: &mut World, parent: NodeIdx| section(w, parent, &kept),
    ))));
}

/// Collapsed, one button; open, the steps and the status.
fn section(w: &mut World, parent: NodeIdx, kept: &Rc<Kept>) {
    let holder = look::column(w, parent, 6.0);
    let kept = kept.clone();
    w.effect(move |w| {
        let shown = kept.shown;
        if !w.get(shown) {
            w.untrack(|w| {
                look::button(w, holder, HEADING, move |w| w.set(shown, true));
            });
            return;
        }
        let k = kept.clone();
        w.untrack(|w| draw(w, holder, &k));
    });
}

fn draw(w: &mut World, holder: NodeIdx, kept: &Rc<Kept>) {
    let shown = kept.shown;
    look::heading(w, holder, HEADING);
    look::button(w, holder, CLOSE, move |w| w.set(shown, false));
    look::paragraph(w, holder, SMALL, MUTED, ABOUT);
    for (name, step) in [
        (EXPORT, Step::Export),
        (INSPECT, Step::Inspect),
        (OPEN, Step::Open),
        (REMOVE, Step::Remove),
        (LOCATE, Step::Locate),
        (TRANSFER, Step::Transfer),
    ] {
        let k = kept.clone();
        look::button(w, holder, name, move |w| run(w, &k, step));
    }
    let status = kept.status;
    look::status(w, holder, STATUS, move |w| w.get(status));
}

/// Starts a step in a thread of its own; its report comes back as the status.
fn run(w: &mut World, kept: &Kept, step: Step) {
    if kept.busy.swap(true, Ordering::AcqRel) {
        w.set(kept.status, Arc::from(BUSY));
        return;
    }
    w.set(kept.status, Arc::from(step.working()));
    let (poster, showcase, busy, status) = (
        w.poster(),
        kept.showcase.clone(),
        kept.busy.clone(),
        kept.status,
    );
    let started = std::thread::Builder::new()
        .name("lince-offline-package".into())
        .spawn(move || {
            let text = perform(&showcase, step);
            busy.store(false, Ordering::Release);
            poster.post(move |w: &mut World| w.set(status, Arc::from(text.as_str())));
        });
    if started.is_err() {
        kept.busy.store(false, Ordering::Release);
        w.set(kept.status, Arc::from(NO_THREAD));
    }
}

/// Runs a step and says what it did.
fn perform(showcase: &Mutex<Showcase>, step: Step) -> String {
    let mut s = showcase.lock().unwrap_or_else(PoisonError::into_inner);
    match step {
        Step::Export => s.export(),
        Step::Inspect => s.inspect(),
        Step::Open => s.open_offline(),
        Step::Remove => s.remove_required(),
        Step::Locate => s.locate(),
        Step::Transfer => s.transfer(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_step_says_it_is_working_and_done_with_its_own_words() {
        let steps = [
            Step::Export,
            Step::Inspect,
            Step::Open,
            Step::Remove,
            Step::Locate,
            Step::Transfer,
        ];
        let working = steps.map(Step::working);
        let done = steps.map(Step::done);
        for (i, a) in working.iter().enumerate() {
            assert!(a.ends_with('…'));
            assert!(working[i + 1..].iter().all(|b| b != a));
            assert!(
                done.iter().all(|d| !a.starts_with(d)),
                "a case tells them apart"
            );
        }
        for (i, d) in done.iter().enumerate() {
            assert!(
                done[i + 1..]
                    .iter()
                    .all(|e| !e.starts_with(d) && !d.starts_with(e))
            );
        }
    }

    #[test]
    fn the_section_runs_every_step_in_a_scratch_folder() {
        let scratch = tempfile::tempdir().expect("scratch");
        let showcase = Mutex::new(Showcase::new(scratch.path(), Box::new(OneStore)));
        for step in [
            Step::Export,
            Step::Inspect,
            Step::Open,
            Step::Remove,
            Step::Locate,
            Step::Transfer,
        ] {
            let report = perform(&showcase, step);
            assert!(report.starts_with(step.done()), "{report}");
        }
    }
}
