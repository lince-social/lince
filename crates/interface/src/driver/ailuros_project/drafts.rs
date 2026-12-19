//! Drafts that outlive the program (Ailuros Authoring, drafts and recovery).
//!
//! **A draft lives in a home of its own.** Every project the Castle starts or opens keeps its
//! journal and `draft.json` in a home under the application's data directory ([`home_for`]),
//! not in a scratch directory deleted with the session. After a crash the home is still there.
//!
//! **Recover draft** ([`controls`]) reopens the newest home that holds work the archives do not:
//! edits since the last export, or a save that was in progress. A home with neither is
//! clean: its revisions are in the archives it wrote, so it is removed instead of offered. A home
//! a session of this program already uses is never touched. The recovered draft says which
//! derived caches were dropped (a run makes them again) and, when a save was in progress, that
//! saving is refused until `Reconcile` has compared the destination with that save.
//!
//! Without a data directory (unit tests) the session keeps a scratch home, as before.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_package::Limits;
use lince_ailuros_project::session::{Recovered, Session};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use lince_ailuros_project::ProjectId;

use super::{Castle, install, project, refusal, sessions, shared_of};

/// The state file a session writes in its home (the project crate's `drafts::STATE`).
const STATE: &str = "draft.json";

/// The folder under the data directory that holds every draft home.
const DRAFTS: [&str; 2] = ["ailuros", "drafts"];

/// Where draft homes are kept: `None` when the program has no data directory of its own.
fn root() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let mut at = utils::config::lince_data_dir()?;
    for part in DRAFTS {
        at.push(part);
    }
    Some(at)
}

/// A new home for a session of `project`, made now: `None` when there is no data directory.
/// Each session has its own, so two sessions never share a journal.
pub(crate) fn home_for(project: &str) -> Result<Option<PathBuf>, String> {
    let Some(root) = root() else {
        return Ok(None);
    };
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let home = root.join(format!(
        "{}.{nanos}.{}",
        folder_name(project),
        std::process::id()
    ));
    std::fs::create_dir_all(&home)
        .map_err(|e| format!("the draft home {} could not be made: {e}", home.display()))?;
    Ok(Some(home))
}

/// A project name as one folder name: letters, digits, `-` and `_` kept, anything else `_`.
fn folder_name(project: &str) -> String {
    let name: String = project
        .chars()
        .take(64)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() {
        "project".to_owned()
    } else {
        name
    }
}

/// `from` forked as the new project `name`, its draft kept in a home of its own like a started or
/// opened project's, so edits to a fork or an opened example survive a crash. A name already open
/// here is refused before any home is made, so no draft is left that no view shows. `what` names
/// the press in a refusal.
pub(crate) fn forked(w: &World, from: &Session, name: &str, what: &str) -> Result<Session, String> {
    if shared_of(w, &ProjectId(name.to_owned())).is_some() {
        return Err(format!(
            "A project named {name} is already open here. Type another name, then press {what} \
             again."
        ));
    }
    match home_for(name)? {
        Some(home) => from.fork_in(&home, name).map_err(|e| {
            discard(&home);
            refusal(what, &e)
        }),
        None => from.fork(name).map_err(|e| refusal(what, &e)),
    }
}

/// Removes a home a session could not be made in, so it is never offered for recovery.
pub(crate) fn discard(home: &Path) {
    let _ = std::fs::remove_dir_all(home);
}

/// A session closed cleanly: its home is removed when it holds nothing an archive does not, and
/// kept otherwise. Only a home under the drafts folder is ever removed.
pub(crate) fn closed(session: &Session) {
    let Some(root) = root() else { return };
    let home = session.home();
    if !home.starts_with(&root) || home == root {
        return;
    }
    if session.head().unsaved.is_empty() && session.pending_save().is_none() {
        discard(home);
    }
}

/// One kept home: where it is and the project display name its state file names.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KeptHome {
    pub(crate) home: PathBuf,
    pub(crate) display: String,
}

/// Every home under `root` with a readable state file, newest first.
fn kept_in(root: &Path) -> Vec<KeptHome> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<(std::time::SystemTime, KeptHome)> = entries
        .flatten()
        .filter_map(|entry| {
            let home = entry.path();
            let state = home.join(STATE);
            let modified = std::fs::metadata(&state).and_then(|m| m.modified()).ok()?;
            let text = std::fs::read(&state).ok()?;
            let value: serde_json::Value = serde_json::from_slice(&text).ok()?;
            let project = value["project"].as_str()?;
            let display = value["display"].as_str().unwrap_or(project).to_owned();
            Some((modified, KeptHome { home, display }))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, kept)| kept).collect()
}

/// The process a home was made by, from its folder name (`<project>.<nanos>.<pid>`), when that
/// process is another one still running here: its journal is in use and is never reopened.
fn running_elsewhere(home: &Path) -> Option<u32> {
    let pid: u32 = home.file_name()?.to_str()?.rsplit('.').next()?.parse().ok()?;
    (pid != std::process::id() && Path::new(&format!("/proc/{pid}")).exists()).then_some(pid)
}

/// The homes no session of this program, and no other running program, uses now.
fn waiting(w: &mut World) -> Vec<KeptHome> {
    let Some(root) = root() else {
        return Vec::new();
    };
    let used: Vec<PathBuf> = sessions(w)
        .open
        .borrow()
        .values()
        .map(|session| session.borrow().home().to_path_buf())
        .collect();
    kept_in(&root)
        .into_iter()
        .filter(|kept| !used.contains(&kept.home) && running_elsewhere(&kept.home).is_none())
        .collect()
}

/// What a recovered draft holds beyond its archives, or `None` when it is clean.
fn worth(session: &Session, recovered: &Recovered) -> Option<String> {
    let head = session.head();
    if head.unsaved.is_empty() && recovered.pending.is_none() {
        return None;
    }
    Some(described(session, recovered))
}

/// The recovered draft in words: its unsaved sources, the caches dropped, the save in progress.
pub(crate) fn described(session: &Session, recovered: &Recovered) -> String {
    let head = session.head();
    let list = |items: &[String]| {
        if items.is_empty() {
            "none".to_owned()
        } else {
            items.join(", ")
        }
    };
    format!(
        "Recovered the draft of {} · {} source(s) edited since {}: {} · derived cache(s) \
         dropped, made again by the next run: {} · {}{}",
        recovered.opened.display,
        head.unsaved.len(),
        head.exported
            .as_ref()
            .map_or_else(|| "it was started".to_owned(), |r| format!("revision {r}")),
        list(&head.unsaved),
        list(&recovered.dropped),
        match &recovered.pending {
            Some(pending) => format!(
                "a save of revision {} was in progress{}: saving is refused until it is \
                 reconciled. Press Reconcile and choose the file it was going to",
                pending.revision,
                pending
                    .sha256
                    .as_ref()
                    .map_or_else(|| " before its bytes were written".to_owned(), |d| {
                        format!(" with digest {d}")
                    })
            ),
            None => "no save was in progress".to_owned(),
        },
        if recovered.notices.is_empty() {
            String::new()
        } else {
            format!(" · the journal said: {}", recovered.notices.join("; "))
        }
    )
}

/// `Recover draft`: the newest home with work the archives do not hold, reopened and installed.
fn recover(w: &mut World, view: &Rc<Castle>) -> String {
    let mut cleaned = 0usize;
    let mut skipped: Vec<String> = Vec::new();
    for kept in waiting(w) {
        let (session, recovered) = match Session::recover_in(&kept.home, Limits::DEFAULT) {
            Ok(found) => found,
            Err(e) => {
                skipped.push(format!("{}: {e}", kept.display));
                continue;
            }
        };
        let id = session.project().clone();
        if shared_of(w, &id).is_some() {
            skipped.push(format!("{} is already open here", kept.display));
            continue;
        }
        let Some(said) = worth(&session, &recovered) else {
            drop(session);
            discard(&kept.home);
            cleaned += 1;
            continue;
        };
        let shared = install(w, view, session, id);
        *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
        *shared.unreconciled.borrow_mut() =
            recovered.pending.as_ref().map(|p| p.revision.clone());
        {
            let mut held = view.kept.borrow_mut();
            held.source = None;
            held.pending = None;
            held.name = Some(recovered.opened.display.clone());
        }
        shared.changed(w);
        return format!("{said}{}", tail(cleaned, &skipped));
    }
    format!("No draft to recover: every kept draft is in its archives{}", tail(cleaned, &skipped))
}

fn tail(cleaned: usize, skipped: &[String]) -> String {
    let mut out = String::new();
    if cleaned > 0 {
        out.push_str(&format!(
            " · {cleaned} clean draft(s) removed: their revisions are in their archives"
        ));
    }
    if !skipped.is_empty() {
        out.push_str(&format!(" · left as they are: {}", skipped.join("; ")));
    }
    out
}

/// `Recover draft` and `Recoverable drafts`, beside New project and Open.
pub(crate) fn controls(w: &mut World, row: NodeIdx, section: NodeIdx, view: &Rc<Castle>) {
    let v = view.clone();
    look::button(w, row, "Recover draft", move |w| {
        let said = recover(w, &v);
        v.say(w, said);
    });
    let v = view.clone();
    look::status(w, section, "Recoverable drafts", move |w| {
        if let Some(shared) = v.shared(w) {
            let _ = w.get(shared.turn);
        }
        let waiting = waiting(w);
        Arc::from(if waiting.is_empty() {
            "none kept".to_owned()
        } else {
            format!(
                "{} kept · newest: {}",
                waiting.len(),
                waiting
                    .iter()
                    .map(|kept| kept.display.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::Seed;

    #[test]
    fn a_draft_home_survives_its_session_and_comes_back_with_what_it_held() {
        let dir = tempfile::tempdir().expect("a folder");
        let home = dir.path().join(format!("{}.1.1", folder_name("Head / bench")));
        assert!(home.ends_with("Head___bench.1.1"));
        std::fs::create_dir_all(&home).expect("a home");
        {
            let (session, _) = Session::new_project_in(&home, "Head", Seed::Sheet)
                .expect("a project in its own home");
            drop(session);
        }
        // The session is gone and its home is not: the state file names the project.
        let kept = kept_in(dir.path());
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].display.as_str(), kept[0].home.as_path()), ("Head", home.as_path()));
        let (session, recovered) =
            Session::recover_in(&home, Limits::DEFAULT).expect("the draft comes back");
        assert_eq!(recovered.opened.display, "Head");
        let text = described(&session, &recovered);
        assert!(text.starts_with("Recovered the draft of Head · "), "{text}");
        assert!(text.contains("no save was in progress"), "{text}");
        // Nothing is beyond the archives only when nothing was edited and nothing is pending.
        assert_eq!(
            worth(&session, &recovered).is_some(),
            !session.head().unsaved.is_empty()
        );
        // A folder without a readable state file is not a draft.
        std::fs::create_dir_all(dir.path().join("stray")).expect("a folder");
        assert_eq!(kept_in(dir.path()).len(), 1);
        assert_eq!(root(), None, "unit tests keep scratch homes");

        // An opened example is a fork: its draft is kept in a home of its own too, and comes
        // back from it with the copy's own identity and the example's sources.
        use super::super::{EXAMPLE, EXAMPLE_NAME, validated};
        let example =
            validated(EXAMPLE.to_vec(), EXAMPLE_NAME).expect("the embedded example opens");
        let copy_home = dir.path().join(format!("{}.2.1", folder_name("Divider copy")));
        std::fs::create_dir_all(&copy_home).expect("a home");
        {
            let copy = example
                .session
                .fork_in(&copy_home, "Divider copy")
                .expect("a copy in its own home");
            assert_eq!(copy.home(), copy_home.as_path());
            drop(copy);
        }
        let kept = kept_in(dir.path());
        let found = kept.iter().any(|k| k.home == copy_home && k.display == "Divider copy");
        assert!(found, "{kept:?}");
        let (copy, recovered) =
            Session::recover_in(&copy_home, Limits::DEFAULT).expect("the copy comes back");
        assert_eq!(copy.project().0, "Divider copy");
        assert_ne!(copy.project(), example.session.project());
        assert_eq!(recovered.pending, None);
        assert!(
            copy.sources().keys().any(|p| p.ends_with(".kicad_sch")),
            "the example's sheet is in the recovered copy"
        );
        // A home made by this very process is never taken for another program's.
        let ours = dir.path().join(format!("Head.1.{}", std::process::id()));
        assert_eq!(running_elsewhere(&ours), None);
    }
}
