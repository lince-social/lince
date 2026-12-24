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
const FOLDER: &str = "showoff-offline-package";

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

struct Kept {
    status: Signal<Arc<str>>,
    shown: Signal<bool>,
    showcase: Arc<Mutex<Showcase>>,
    busy: Arc<AtomicBool>,
}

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
