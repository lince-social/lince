//! The Laboratory's "Possess Bracket assembly 1" (Workspace stage 047, POS.T01 and POS.T02): one
//! of the bracket assembly's two placements of one shared definition, possessed for placement
//! (`crate::possession`).
//!
//! The first press makes a store of `lince_scene::doc::bracket_assembly` in a temporary folder.
//! "Forward", "Turn left" and "Turn right" are the profile's intents, each held half a second
//! and released; the lines show the accepted pose beside the proposed one and the other copy.
//! "Cancel possession" drops the preview; "Commit placement" publishes the final pose as one
//! edit; "Undo placement" applies its inverse; "Reopen store" reads the store back from disk.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_journal::model::ModelStore;
use lince_scene::doc::{self, BracketAssembly};
use lince_scene::ids::SlotId;

use crate::possession::{Committed, Possession, Profile, reopen, said};

/// The button that possesses the first copy.
pub const POSSESS: &str = "Possess Bracket assembly 1";
/// How long a press holds its intent, in seconds.
const PRESS: f64 = 0.5;

/// How the panel shows a status line and the lines under it.
pub type Show = Rc<dyn Fn(&mut World, &str, Vec<String>)>;

struct Session {
    store: Option<ModelStore>,
    path: PathBuf,
    first: SlotId,
    second: SlotId,
    possession: Option<Possession>,
    committed: Option<Committed>,
    commits: u32,
    /// Removed after the store is closed.
    _dir: tempfile::TempDir,
}

impl Session {
    fn open() -> Result<Session, String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let path = dir.path().join("bracket");
        let (example, BracketAssembly { first, second, .. }) = doc::bracket_assembly();
        let store = ModelStore::create_dir(&path, example).map_err(|e| e.to_string())?;
        Ok(Session {
            store: Some(store),
            path,
            first,
            second,
            possession: None,
            committed: None,
            commits: 0,
            _dir: dir,
        })
    }

    fn pose_of(&self, slot: SlotId) -> String {
        self.store
            .as_ref()
            .and_then(|s| s.document().placements.get(&slot))
            .map_or_else(|| "not in the document".to_string(), |p| said(&p.pose))
    }

    fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        match &self.possession {
            Some(p) => {
                out.push(format!(
                    "Possessing Bracket assembly 1 · {} steps through the profile's form",
                    p.steps()
                ));
                out.push(format!(
                    "Bracket assembly 1 · accepted {} · proposed {}",
                    said(&p.accepted()),
                    said(&p.proposed())
                ));
            }
            None => out.push(format!(
                "Bracket assembly 1 · accepted {} · not possessed",
                self.pose_of(self.first)
            )),
        }
        out.push(format!(
            "Bracket assembly 2 · {} · the other copy of the shared definition",
            self.pose_of(self.second)
        ));
        if let Some(store) = &self.store {
            out.push(format!(
                "Store · {} receipts · revision {}",
                store.receipts().count(),
                store.revision().short()
            ));
        }
        out
    }
}

type Shared = Rc<RefCell<Option<Session>>>;

/// Runs `action` on the session (made on first use) and shows its outcome.
fn act(w: &mut World, s: &Shared, show: &Show, action: fn(&mut Session) -> Result<String, String>) {
    let shown = {
        let mut held = s.borrow_mut();
        if held.is_none() {
            match Session::open() {
                Ok(new) => *held = Some(new),
                Err(why) => {
                    drop(held);
                    show(w, &format!("{POSSESS}: {why}"), Vec::new());
                    return;
                }
            }
        }
        match held.as_mut() {
            Some(session) => {
                let said = action(session).unwrap_or_else(|why| why);
                Some((said, session.lines()))
            }
            None => None,
        }
    };
    if let Some((status, lines)) = shown {
        show(w, &status, lines);
    }
}

fn possess(s: &mut Session) -> Result<String, String> {
    let store = s.store.as_ref().ok_or("the store is closed")?;
    let profile = Profile::authored();
    s.possession = Some(Possession::enter(store, s.first, &profile)?);
    Ok(format!(
        "Possessing Bracket assembly 1 with {}: move and turn it, then commit or cancel",
        profile.name
    ))
}

fn press(s: &mut Session, forward: f64, turn: f64) -> Result<String, String> {
    let p = s
        .possession
        .as_mut()
        .ok_or("Possess Bracket assembly 1 first")?;
    p.press(forward, turn, PRESS)?;
    Ok(format!(
        "Bracket assembly 1 proposed at {}; accepted at {}",
        said(&p.proposed()),
        said(&p.accepted())
    ))
}

fn cancel(s: &mut Session) -> Result<String, String> {
    let p = s.possession.take().ok_or("nothing is possessed")?;
    let pose = p.cancel();
    Ok(format!(
        "Cancelled: Bracket assembly 1 stays at {}; nothing written",
        said(&pose)
    ))
}

fn commit(s: &mut Session) -> Result<String, String> {
    let p = s.possession.take().ok_or("nothing is possessed")?;
    let store = s.store.as_mut().ok_or("the store is closed")?;
    s.commits = s.commits.saturating_add(1);
    let done = p.commit(store, &format!("possess-commit-{}", s.commits))?;
    let text = format!(
        "Committed Bracket assembly 1 at {} as one edit (receipt {})",
        said(&done.to),
        done.receipt.request
    );
    s.committed = Some(done);
    Ok(text)
}

fn undo(s: &mut Session) -> Result<String, String> {
    let done = s.committed.take().ok_or("no placement to undo")?;
    let store = s.store.as_mut().ok_or("the store is closed")?;
    done.undo(store)?;
    Ok(format!(
        "Undid the placement: Bracket assembly 1 back at {}",
        said(&done.from)
    ))
}

fn reopen_store(s: &mut Session) -> Result<String, String> {
    s.possession = None;
    s.committed = None;
    // The store holds its folder's lock: closed before it is opened again.
    s.store = None;
    s.store = Some(reopen(&s.path)?);
    Ok(format!(
        "Reopened the store: Bracket assembly 1 at {}; Bracket assembly 2 at {}",
        s.pose_of(s.first),
        s.pose_of(s.second)
    ))
}

/// The possession controls, in a row of their own in `frame`.
pub(super) fn controls(w: &mut World, frame: NodeIdx, show: Show) {
    let session: Shared = Rc::new(RefCell::new(None));
    let row = look::wrap_row(w, frame);
    let (s, sh) = (session.clone(), show.clone());
    let entry = look::button(w, row, POSSESS, move |w| act(w, &s, &sh, possess));
    let actions: [(&str, fn(&mut Session) -> Result<String, String>); 7] = [
        ("Forward", |s| press(s, 1.0, 0.0)),
        ("Turn left", |s| press(s, 0.0, 1.0)),
        ("Turn right", |s| press(s, 0.0, -1.0)),
        ("Cancel possession", cancel),
        ("Commit placement", commit),
        ("Undo placement", undo),
        ("Reopen store", reopen_store),
    ];
    for (name, action) in actions {
        let (s, sh) = (session.clone(), show.clone());
        look::button(w, row, name, move |w| {
            let active = || s.borrow().as_ref().is_some_and(|v| v.possession.is_some());
            let was_active = active();
            act(w, &s, &sh, action);
            if was_active && !active() {
                w.set_focus(Some(entry));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{
        harness::{StageDouble, headless_content},
        rows::Role,
        vocab::Lod,
    };

    #[test]
    fn leaving_placement_returns_focus_to_the_entry_control() {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1800., 500.]);
        stage.w().add_item(
            1,
            "Placement",
            Rc::new(|w, _, parent| controls(w, parent, Rc::new(|_, _, _| {}))),
        );
        stage.place(1, [0., 0.], [1700., 400.], Lod::Live);
        stage.attach();
        let entry = stage.find(Role::Button, POSSESS).unwrap();
        for exit in ["Cancel possession", "Commit placement"] {
            stage.click(Role::Button, POSSESS).unwrap();
            stage.click(Role::Button, "Forward").unwrap();
            stage.click(Role::Button, exit).unwrap();
            assert_eq!(stage.w().focus, Some((1, entry)));
        }
    }
}
