use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::{MANIFEST_NAME, Manifest};
use lince_ailuros_package::read::Directory;
use lince_ailuros_package::write::Expectation;
use lince_ailuros_project::RevisionId;
use lince_ailuros_project::session::{Alternatives, Session};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, Shared, drafts, install, project, row_button, shared_of};

pub(crate) struct Conflicts {
    revision: RevisionId,
    root: PathBuf,
    name: String,
    list: Vec<Alternatives>,
    kept: Vec<Alternatives>,
    taken: Vec<String>,
}

pub(crate) struct FolderGrants(Box<dyn Fn(&str, bool) -> Result<PathBuf, String>>);

pub(crate) fn install_grants(w: &mut World, grants: crate::carry::GrantsSlot) {
    w.set_ext(Rc::new(FolderGrants(Box::new(
        move |source: &str, write: bool| -> Result<PathBuf, String> {
            let grants = grants.get().ok_or("the file grants are not open yet")?;
            folder_path(grants, source, write)
        },
    ))));
}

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

pub(crate) fn folder_of(w: &World, source: &str, write: bool) -> Result<PathBuf, String> {
    let grants = w.ext::<FolderGrants>().ok_or(
        "this program does not turn a folder grant into a folder here, so nothing can be \
         unpacked or opened from a folder",
    )?;
    (grants.0)(source, write)
}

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

pub(crate) fn unpack_into(
    shared: &Shared,
    revision: &RevisionId,
    root: &Path,
    name: &str,
) -> Result<String, String> {
    write_keeping(shared, revision, root, name, &[])
}

fn write_keeping(
    shared: &Shared,
    revision: &RevisionId,
    root: &Path,
    name: &str,
    kept: &[Alternatives],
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
    let written =
        shared
            .session
            .borrow()
            .unpack_revision_keeping(revision, root, expect.clone(), kept);
    if let Err(e) = written {
        let why = e.to_string();
        let listed = shared
            .session
            .borrow()
            .unpack_conflicts(revision, root, expect);
        return match listed {
            Ok(list) if !list.is_empty() => {
                let count = list.len();
                let kept = kept.iter().filter(|k| list.contains(k)).cloned().collect();
                *shared.conflicts.borrow_mut() = Some(Conflicts {
                    revision: revision.clone(),
                    root: root.to_path_buf(),
                    name: name.to_owned(),
                    list,
                    kept,
                    taken: Vec::new(),
                });
                Err(format!(
                    "{why} · {count} file(s) changed outside Lince: choose Keep Lince's or Take \
                     outside for each under Unpack conflicts"
                ))
            }
            _ => Err(why),
        };
    }
    *shared.conflicts.borrow_mut() = None;
    Ok(format!(
        "Unpacked revision {revision} into {name} · {}",
        match holds {
            Some((_, before)) => format!("it held revision {before}"),
            None => "it held no project".to_owned(),
        }
    ))
}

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
    shared.changed(w);
    view.say(w, said);
}

pub(crate) fn open_granted(w: &mut World, view: &Rc<Castle>, source: &str, name: &str) {
    let said = folder_of(w, source, false)
        .and_then(|root| open_folder(w, view, &root, name))
        .unwrap_or_else(|why| why);
    view.say(w, said);
}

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

pub(crate) fn conflicts(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let v = view.clone();
    look::status(w, section, "Unpack conflicts", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        Arc::from(conflicts_text(shared.conflicts.borrow().as_ref()))
    });
    let host = look::column(w, section, 2.);
    let keys = view.clone();
    let built = view.clone();
    look::keyed(
        w,
        host,
        move |w| {
            let Some(shared) = keys.shared(w) else {
                return Vec::new();
            };
            let _ = w.get(shared.turn);
            let held = shared.conflicts.borrow();
            let paths: Vec<String> = held
                .iter()
                .flat_map(|c| c.list.iter().map(|one| one.path.clone()))
                .collect();
            paths
        },
        move |w, parent, path: &String| {
            let row = look::wrap_row(w, parent);
            let (v, p) = (built.clone(), path.clone());
            row_button(w, row, "Keep Lince's", &format!("Keep Lince's {path}"), move |w| {
                keep(w, &v, &p)
            });
            let (v, p) = (built.clone(), path.clone());
            row_button(w, row, "Take outside", &format!("Take outside {path}"), move |w| {
                take(w, &v, &p)
            });
            row
        },
    );
}

fn conflicts_text(conflicts: Option<&Conflicts>) -> String {
    let Some(c) = conflicts else {
        return "no unpack conflicts".to_owned();
    };
    let mut out = vec![format!(
        "{} file(s) in {} changed outside Lince; revision {} is not written there until each is \
         chosen",
        c.list.len(),
        c.name,
        c.revision
    )];
    for one in &c.list {
        let chosen = if c.kept.contains(one) {
            " · chosen: Lince's"
        } else if c.taken.contains(&one.path) {
            " · chosen: outside, written back after the next save"
        } else {
            ""
        };
        out.push(format!("{}{chosen}", compared(one)));
    }
    out.join("\n")
}

pub(crate) fn compared(one: &Alternatives) -> String {
    let ours = match &one.diverged.ours {
        Some(digest) => format!("sha256 {digest}"),
        None => "deleted in this revision".to_owned(),
    };
    let theirs = match &one.diverged.theirs {
        Some(digest) => format!("sha256 {digest}"),
        None => "deleted outside Lince".to_owned(),
    };
    let head = format!(
        "{} · Lince's: {ours} · outside: {theirs}{}",
        one.path,
        reviewed(one)
    );
    fn text(bytes: &Option<Vec<u8>>) -> Option<&str> {
        bytes
            .as_deref()
            .and_then(|b| std::str::from_utf8(b).ok())
            .filter(|t| !t.contains('\0'))
    }
    match (text(&one.ours), text(&one.theirs)) {
        (Some(ours), Some(theirs)) => format!("{head}\n{}", line_diff(ours, theirs)),
        _ if one.ours.is_some() && one.theirs.is_some() => {
            format!("{head} · not text: compared by digest")
        }
        _ => head,
    }
}

pub(crate) fn reviewed(one: &Alternatives) -> String {
    let Some(review) = &one.review else {
        return String::new();
    };
    let conflicts: Vec<String> = review
        .conflicts
        .iter()
        .map(|c| format!("{} {}: base {}, Lince's {}, outside {}", c.object, c.field, c.base, c.local, c.incoming))
        .chain(review.removed_conflicts.iter().map(|o| format!("{o} deleted on one side, changed on the other")))
        .collect();
    format!(
        " · three-way against the folder's revision: {} field(s) reconcile, {} added outside, {} \
         added here, {}",
        review.reconciled.len(),
        review.added_incoming.len(),
        review.added_local.len(),
        if conflicts.is_empty() {
            "no conflict".to_owned()
        } else {
            format!("{} conflict(s) to decide: {}", conflicts.len(), conflicts.join("; "))
        }
    )
}

fn line_diff(ours: &str, theirs: &str) -> String {
    let a: Vec<&str> = ours.lines().collect();
    let b: Vec<&str> = theirs.lines().collect();
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let removed = &a[head..a.len() - tail];
    let added = &b[head..b.len() - tail];
    if removed.is_empty() && added.is_empty() {
        return "  the lines agree; the bytes differ in line endings or the last newline".to_owned();
    }
    let mut out = vec![format!("  @@ line {}", head + 1)];
    out.extend(removed.iter().map(|line| format!("  - {line}")));
    out.extend(added.iter().map(|line| format!("  + {line}")));
    out.join("\n")
}

enum Kept {
    Missing(String),
    Waiting(Vec<String>),
    AfterSave,
    Write(RevisionId, PathBuf, String, Vec<Alternatives>),
}

fn keep(w: &mut World, view: &Rc<Castle>, path: &str) {
    let Some(shared) = view.shared(w) else { return };
    let next = {
        let mut held = shared.conflicts.borrow_mut();
        match held.as_mut() {
            None => Kept::Missing("No unpack conflict is open.".to_owned()),
            Some(c) => match c.list.iter().find(|one| one.path == path).cloned() {
                None => Kept::Missing(format!("{path} is not among the unpack conflicts.")),
                Some(one) => {
                    if !c.kept.contains(&one) {
                        c.kept.push(one);
                    }
                    let left: Vec<String> = c
                        .list
                        .iter()
                        .filter(|a| !c.kept.contains(a) && !c.taken.contains(&a.path))
                        .map(|a| a.path.clone())
                        .collect();
                    if !left.is_empty() {
                        Kept::Waiting(left)
                    } else if !c.taken.is_empty() {
                        Kept::AfterSave
                    } else {
                        Kept::Write(c.revision.clone(), c.root.clone(), c.name.clone(), c.kept.clone())
                    }
                }
            },
        }
    };
    let said = match next {
        Kept::Missing(why) => why,
        Kept::Waiting(left) => format!(
            "Kept Lince's {path}; still to choose: {}",
            left.join(", ")
        ),
        Kept::AfterSave => format!(
            "Kept Lince's {path}; it is written with the revision the next save makes, with the \
             outside versions taken"
        ),
        Kept::Write(revision, root, name, kept) => {
            match write_keeping(&shared, &revision, &root, &name, &kept) {
                Ok(said) => format!("Kept Lince's {path} · {said}"),
                Err(why) => format!("Keep Lince's {path} was refused: {why}"),
            }
        }
    };
    shared.changed(w);
    view.say(w, said);
}

fn take(w: &mut World, view: &Rc<Castle>, path: &str) {
    let Some(shared) = view.shared(w) else { return };
    let chosen = shared
        .conflicts
        .borrow()
        .as_ref()
        .and_then(|c| c.list.iter().find(|one| one.path == path).cloned());
    let Some(one) = chosen else {
        return view.say(w, format!("{path} is not among the unpack conflicts."));
    };
    let taken = shared
        .session
        .borrow_mut()
        .take_theirs(std::slice::from_ref(&one));
    if let Err(e) = taken {
        return view.say(w, format!("Take outside {path} was refused: {e}"));
    }
    *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
    let name = {
        let mut held = shared.conflicts.borrow_mut();
        let c = held.as_mut().expect("the conflict was just read");
        if !c.taken.contains(&one.path) {
            c.taken.push(one.path.clone());
        }
        c.kept.retain(|k| k.path != one.path);
        c.name.clone()
    };
    shared.changed(w);
    if shared.destination.borrow().is_some() {
        view.say(
            w,
            format!("Took the outside {path} into the draft; saving, then writing back into {name}"),
        );
        project::publish(w, view, &shared, false);
    } else {
        view.say(
            w,
            format!(
                "Took the outside {path} into the draft · press Save revision: once saved, it is \
                 written back into {name}"
            ),
        );
    }
}

pub(crate) fn after_save(shared: &Shared) -> Option<String> {
    let (root, name, kept) = {
        let held = shared.conflicts.borrow();
        let c = held.as_ref().filter(|c| !c.taken.is_empty())?;
        (c.root.clone(), c.name.clone(), c.kept.clone())
    };
    let revision = shared.session.borrow().base().cloned()?;
    Some(match write_keeping(shared, &revision, &root, &name, &kept) {
        Ok(said) => format!("written back: {said}"),
        Err(why) => format!("not written back: {why}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::{SaveOutcome, Seed};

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

    #[test]
    fn an_outside_edit_is_shown_both_ways_and_a_file_changed_again_is_not_overwritten() {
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
        session
            .unpack_revision(&revision, &root, Expectation::absent())
            .expect("unpacked");
        let sheet = root.join("electronics/Head.kicad_sch");
        let edit = |from: &str, to: &str| {
            let text = std::fs::read_to_string(&sheet).expect("the sheet");
            assert!(text.contains(from), "{text}");
            std::fs::write(&sheet, text.replacen(from, to, 1)).expect("edited outside");
        };
        edit("(paper \"A4\")", "(paper \"A3\")");
        let expect = || Expectation::at("Head", &revision.0);
        assert!(session.unpack_revision(&revision, &root, expect()).is_err());
        let shown = session
            .unpack_conflicts(&revision, &root, expect())
            .expect("listed");
        assert_eq!(shown.len(), 1, "{shown:?}");
        let text = compared(&shown[0]);
        assert!(text.starts_with("electronics/Head.kicad_sch · Lince's: sha256 "), "{text}");
        assert!(text.contains("\n  - ") && text.contains("A4") && text.contains("\n  + "), "{text}");
        assert!(text.contains("A3"), "{text}");
        assert!(shown[0].review.is_some(), "{shown:?}");
        assert!(text.contains("three-way against the folder's revision: "), "{text}");
        assert!(text.contains("no conflict"), "{text}");

        edit("(paper \"A3\")", "(paper \"A5\")");
        assert!(
            session
                .unpack_revision_keeping(&revision, &root, expect(), &shown)
                .is_err()
        );
        assert!(std::fs::read_to_string(&sheet).expect("kept").contains("A5"));

        let now = session
            .unpack_conflicts(&revision, &root, expect())
            .expect("listed again");
        session.take_theirs(&now).expect("taken");
        let next = match session
            .save_revision(&dir.path().join("Head-2.ailuros"), Expectation::absent())
            .expect("saved")
        {
            SaveOutcome::Saved { revision, .. } => revision,
            other => panic!("expected a saved revision, got {other:?}"),
        };
        session
            .unpack_revision(&next, &root, expect())
            .expect("written back over the taken file");
        assert_eq!(held(&root), Ok(Some(("Head".to_owned(), next.0.clone()))));
    }
}
