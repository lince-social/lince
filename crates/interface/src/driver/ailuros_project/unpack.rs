//! Unpacked working folders (01-project): a revision written into a folder the builder grants,
//! at the same logical paths, so KiCad, Cargo and other tools keep working on it; and such a
//! folder opened again as the project.
//!
//! **Unpack revision to folder…** (each History row, and the current revision) asks for a read and
//! write grant over one folder, then calls `Session::unpack_revision`. What the folder holds
//! decides the expectation: a folder without a `manifest.json` is `Expectation::absent()`; a
//! folder this project was unpacked into is `Expectation::at(project, the revision it holds)`,
//! read from its `manifest.json`. A folder that holds another project is refused before anything
//! is written. A refusal of the package writer — a member edited outside Lince since, a folder
//! that is not empty — is shown as it is.
//!
//! **Open folder** asks for a read grant over one folder and opens it through the package's
//! bounded directory reader, inspected first, into a draft home of its own ([`super::drafts`]).
//!
//! The folder is named to the session by the path behind its grant ([`FolderGrants`]), resolved by
//! the glue the Content thread installs; a component never sees a path.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::{MANIFEST_NAME, Manifest};
use lince_ailuros_package::read::Directory;
use lince_ailuros_package::write::Expectation;
use lince_ailuros_project::RevisionId;
use lince_ailuros_project::session::Session;
use lince_content::world::World;

use super::{Castle, Shared, drafts, install, project, shared_of};

/// The glue's answer to "which folder does this grant name?", and whether it may be written.
pub(crate) struct FolderGrants(Box<dyn Fn(&str, bool) -> Result<PathBuf, String>>);

/// Install the resolver over the engine's file grants.
pub(crate) fn install_grants(w: &mut World, grants: crate::carry::GrantsSlot) {
    w.set_ext(Rc::new(FolderGrants(Box::new(
        move |source: &str, write: bool| -> Result<PathBuf, String> {
            let grants = grants.get().ok_or("the file grants are not open yet")?;
            folder_path(grants, source, write)
        },
    ))));
}

/// The folder a grant names: a grant of one folder, read and write when `write` asks for it.
pub(crate) fn folder_path(
    grants: &engine::file_grants::FileGrants,
    source: &str,
    write: bool,
) -> Result<PathBuf, String> {
    use engine::file_grants::{GrantToken, Mode, Scope};
    let token = source
        .strip_prefix("file:")
        .filter(|rest| !rest.contains('/'))
        .and_then(GrantToken::parse)
        .ok_or("the choice is not a grant of one folder; choose the folder itself")?;
    let grant = grants
        .grant(token)
        .ok_or("the folder's grant was withdrawn")?;
    if grant.scope != Scope::Folder {
        return Err("the choice grants a file; choose the folder itself".to_owned());
    }
    if write && grant.mode != Mode::ReadWrite {
        return Err("the folder was granted for reading only; unpacking writes into it".to_owned());
    }
    Ok(grant.path)
}

/// The folder behind `source`, through the resolver the Content thread installs.
fn folder_of(w: &World, source: &str, write: bool) -> Result<PathBuf, String> {
    let grants = w.ext::<FolderGrants>().ok_or(
        "this program does not turn a folder grant into a folder here, so nothing can be \
         unpacked or opened from a folder",
    )?;
    (grants.0)(source, write)
}

/// What `root` holds, as the expectation `unpack_revision` checks: nothing for a folder without a
/// `manifest.json`, else the project and revision that manifest names.
pub(crate) fn held(root: &Path) -> Result<Option<(String, String)>, String> {
    match std::fs::read(root.join(MANIFEST_NAME)) {
        Ok(bytes) => {
            let manifest = Manifest::from_json(&bytes)
                .map_err(|e| format!("the folder's {MANIFEST_NAME} does not read: {e}"))?;
            Ok(Some((manifest.project, manifest.revision)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("the folder's {MANIFEST_NAME} could not be read: {e}")),
    }
}

/// Writes `revision` of `shared`'s session into `root`, against what `root` holds now.
pub(crate) fn unpack_into(
    shared: &Shared,
    revision: &RevisionId,
    root: &Path,
    name: &str,
) -> Result<String, String> {
    let holds = held(root)?;
    let expect = match &holds {
        None => Expectation::absent(),
        Some((project, _)) if *project != shared.project.0 => {
            return Err(format!(
                "Not unpacked: {name} holds project {project}, not {}. Choose an empty folder or \
                 one this project was unpacked into.",
                shared.project
            ));
        }
        Some((project, revision)) => Expectation::at(project, revision),
    };
    // The writer's own refusal, as it is.
    shared
        .session
        .borrow()
        .unpack_revision(revision, root, expect)
        .map_err(|e| e.to_string())?;
    Ok(format!(
        "Unpacked revision {revision} into {name} · {}",
        match holds {
            Some((_, before)) => format!("it held revision {before}"),
            None => "it held no project".to_owned(),
        }
    ))
}

/// The revision `Unpack revision to folder…` writes, then the folder grant it asks for.
pub(crate) fn ask(w: &mut World, view: &Rc<Castle>, revision: RevisionId) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project before unpacking a revision.");
    };
    view.say(
        w,
        format!(
            "Choose the folder to unpack revision {} into: an empty one, or one this project was \
             unpacked into.",
            revision
        ),
    );
    *shared.unpacking.borrow_mut() = Some(revision);
    super::pick(w, view.item, super::Ask::UnpackFolder);
}

/// A read and write folder grant arrived for `Unpack revision to folder…`.
pub(crate) fn unpack_granted(w: &mut World, view: &Rc<Castle>, source: &str, name: &str) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project before unpacking a revision.");
    };
    let Some(revision) = shared.unpacking.borrow_mut().take() else {
        return view.say(w, "No revision was chosen to unpack. Press Unpack revision to folder….");
    };
    let said = folder_of(w, source, true)
        .and_then(|root| unpack_into(&shared, &revision, &root, name))
        .unwrap_or_else(|why| why);
    view.say(w, said);
}

/// A read folder grant arrived for `Open folder`: the folder is inspected, then opened.
pub(crate) fn open_granted(w: &mut World, view: &Rc<Castle>, source: &str, name: &str) {
    let said = folder_of(w, source, false)
        .and_then(|root| open_folder(w, view, &root, name))
        .unwrap_or_else(|why| why);
    view.say(w, said);
}

/// Opens the project unpacked under `root` into `view`, in a draft home of its own.
fn open_folder(w: &mut World, view: &Rc<Castle>, root: &Path, name: &str) -> Result<String, String> {
    let mut folder = Directory::new(root.to_path_buf())
        .map_err(|e| format!("{name} is not a folder this reader opens: {e}"))?;
    let inspected = Session::inspect(&mut folder, Limits::DEFAULT)
        .map_err(|e| format!("{name} was refused before opening: {e}"))?;
    if shared_of(w, &inspected.project).is_some() {
        return Err(format!(
            "{name} holds {}, which is already open here: its draft and its views are kept, and \
             nothing was opened.",
            inspected.project
        ));
    }
    let home = drafts::home_for(name)?;
    let opened = match &home {
        Some(home) => Session::open_in(home, &mut folder, Limits::DEFAULT),
        None => Session::open(&mut folder, Limits::DEFAULT),
    };
    let (session, opened) = match opened {
        Ok(found) => found,
        Err(e) => {
            if let Some(home) = &home {
                drafts::discard(home);
            }
            return Err(format!("{name} could not be opened: {e}"));
        }
    };
    let shared = install(w, view, session, opened.project.clone());
    let mut contents = project::contents_of(&inspected);
    project::mark_read_only(&mut contents, &shared.session.borrow());
    *shared.work.contents.borrow_mut() = contents;
    *shared.unavailable.borrow_mut() = inspected.unavailable.clone();
    {
        let mut kept = view.kept.borrow_mut();
        kept.source = None;
        kept.pending = None;
        kept.name = Some(opened.display.clone());
    }
    shared.changed(w);
    Ok(format!(
        "Opened {} from the folder {name} · revision {} · unavailable on open: {}",
        opened.display,
        inspected.revision,
        project::unavailable_line(&inspected.unavailable)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::{SaveOutcome, Seed};

    /// An empty folder holds nothing, so the first unpack expects nothing; the folder then names
    /// the revision it holds, the next unpack expects exactly that, and the folder opens as that
    /// revision. A manifest that does not read is said, never guessed.
    #[test]
    fn a_folder_names_what_it_holds_and_opens_as_that_revision() {
        let dir = tempfile::tempdir().expect("a scratch directory");
        let (mut session, _) = Session::new_project("Head", Seed::Sheet).expect("a project");
        let archive = dir.path().join("Head.ailuros");
        let revision = match session
            .save_revision(&archive, Expectation::absent())
            .expect("the save")
        {
            SaveOutcome::Saved { revision, .. } => revision,
            other => panic!("expected a saved revision, got {other:?}"),
        };
        let root = dir.path().join("unpacked");
        std::fs::create_dir_all(&root).expect("a folder");
        assert_eq!(held(&root), Ok(None), "an empty folder holds nothing");
        session
            .unpack_revision(&revision, &root, Expectation::absent())
            .expect("unpacked into an empty folder");
        assert_eq!(held(&root), Ok(Some(("Head".to_owned(), revision.0.clone()))));
        session
            .unpack_revision(&revision, &root, Expectation::at("Head", &revision.0))
            .expect("unpacked again over the revision it holds");
        let mut folder = Directory::new(root.clone()).expect("a folder source");
        let (opened, _) = Session::open(&mut folder, Limits::DEFAULT).expect("it opens");
        assert_eq!(opened.base(), Some(&revision));
        std::fs::write(root.join(MANIFEST_NAME), b"not json").expect("a damaged manifest");
        assert!(held(&root).is_err());
    }
}
