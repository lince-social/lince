//! The Showoff's two writers of one model document (stage 005d; the workspace components'
//! `scene::second_writer`): the Program's part.
//!
//! "Open two writers" starts a new store of `lince_scene::doc::bracket_assembly` in the
//! Program's data directory, and two drafts over its revision: this side's (the local operator)
//! and the second writer's (another actor). A move is queued in a draft and seen by no one else
//! (`lince_journal::model::Overlay`). "Publish both sides" publishes this side's draft, then the
//! second writer's, each edit through the store's field-level acceptance: a move whose reads
//! still hold lands though the other side's landed first; a move of a pose the other side wrote
//! since is kept in its draft as a conflict, beside the entry that changed it.
//!
//! "Disconnect the second writer" stands for losing its authority: its draft is saved to its
//! file after every move and is not published. "Reconnect" reads the draft back from the file,
//! as a restarted writer would, and publishes it: it applies when nothing it read changed.
//!
//! A subscriber of the store keeps one row per placement (its pose) and updates the rows each
//! change set names: the section counts both.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use lince_journal::model::accept::Shared;
use lince_journal::model::{Edit, Kind, ModelStore, Overlay, Published, Why};
use lince_scene::doc::{self, BracketAssembly, Coordinate, Decimal, DocOp, Pose};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_scene::pid::Pid;
use lince_workspace::scene::second_writer::{self as view, Writer};

/// How far a move takes a Bracket along X, in millimetres.
const STEP_MM: i128 = 100;

/// The two drafts' files, in the store's folder.
const THIS_DRAFT: &str = "this-side.draft";
const SECOND_DRAFT: &str = "second-writer.draft";

/// What a session keeps of the two writers.
#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    /// The Brackets' placements, in the order the section names them.
    brackets: Option<[SlotId; 2]>,
    this: Option<Overlay>,
    second: Option<Overlay>,
    /// The second writer's actor.
    actor: Option<Pid>,
    /// The second writer cannot reach the authority.
    offline: bool,
    /// The subscriber: change sets as they come, and one row per placement.
    changes: Option<mpsc::Receiver<Shared>>,
    rows: HashMap<SlotId, Pose>,
    change_sets: usize,
    rows_updated: usize,
}

fn number(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

impl State {
    /// Takes the change sets that arrived and updates the rows they name.
    fn drain(&mut self) {
        let Some(changes) = &self.changes else { return };
        while let Ok(change) = changes.try_recv() {
            self.change_sets += 1;
            for op in &change.ops {
                if let DocOp::Move { slot, to, .. } = op {
                    self.rows.insert(*slot, *to);
                    self.rows_updated += 1;
                }
            }
        }
    }

    fn draft(&mut self, writer: Writer) -> Option<&mut Overlay> {
        match writer {
            Writer::This => self.this.as_mut(),
            Writer::Second => self.second.as_mut(),
        }
    }

    /// The name of the writer of the entry at `seq`.
    fn writer_of(&self, seq: u64) -> Writer {
        let actor = self
            .store
            .as_ref()
            .and_then(|s| s.receipt_at(seq))
            .and_then(|r| r.actor);
        match actor {
            Some(a) if Some(a) == self.actor => Writer::Second,
            _ => Writer::This,
        }
    }
}

pub(super) fn view(s: &State) -> view::View {
    let (Some(store), Some(brackets)) = (&s.store, s.brackets) else {
        return view::View::default();
    };
    let x = |slot: SlotId| s.rows.get(&slot).map(|p| p.metres()[0]).unwrap_or_default();
    let mut sides = Vec::new();
    let mut kept = Vec::new();
    for (writer, draft) in [(Writer::This, &s.this), (Writer::Second, &s.second)] {
        let Some(draft) = draft else { continue };
        sides.push(view::Side {
            writer,
            queued: draft.queue().len(),
            base: draft.base(),
            offline: writer == Writer::Second && s.offline,
        });
        for k in draft.kept() {
            let Why::Changed(changed) = &k.why else {
                continue;
            };
            let Some(first) = changed.first() else {
                continue;
            };
            kept.push(view::Kept {
                writer,
                what: describe(&brackets, &k.edit).into(),
                read: first.seen,
                by: first.by,
                by_writer: s.writer_of(first.by),
            });
        }
    }
    view::View {
        store: Some(view::Store {
            revision: store.revision().short().into(),
            entries: store.seen(),
            xs: brackets.map(|slot| number(x(slot)).into()),
            change_sets: s.change_sets,
            rows_updated: s.rows_updated,
        }),
        sides,
        kept,
    }
}

/// What a kept edit does, in words: "move of Bracket assembly 1 to 0.2 m".
fn describe(brackets: &[SlotId; 2], edit: &Edit) -> String {
    let moved = edit.ops.iter().find_map(|op| match op {
        DocOp::Move { slot, to, .. } => Some((*slot, to.metres()[0])),
        _ => None,
    });
    match moved {
        Some((slot, x)) => {
            let name = brackets
                .iter()
                .position(|b| *b == slot)
                .and_then(|i| view::BRACKETS.get(i))
                .copied()
                .unwrap_or("a placement");
            format!("move of {name} to {} m", number(x))
        }
        None => "an edit".into(),
    }
}

/// A move of the placement in `slot` one step further along X, from where `doc` has it.
fn step(doc: &doc::Document, slot: SlotId, actor: Option<Pid>) -> Result<Edit, String> {
    let from = doc.placements.get(&slot).ok_or(view::NO_WRITERS)?.pose;
    let mut metres = from.coordinates();
    metres[0] = match metres[0].typed.and_then(|d| d.rescale(3)) {
        Some(d) => Coordinate::typed(Decimal {
            mantissa: d.mantissa + STEP_MM,
            scale: 3,
        }),
        None => Coordinate::binary(metres[0].metres + STEP_MM as f64 / 1_000.0),
    };
    Ok(Edit {
        request: Text::from(nucleus::new_uid("request")),
        actor,
        ops: vec![DocOp::Move {
            slot,
            from,
            to: from.moved_to(metres),
        }],
    })
}

fn path(dir: &Path, writer: Writer) -> PathBuf {
    dir.join(match writer {
        Writer::This => THIS_DRAFT,
        Writer::Second => SECOND_DRAFT,
    })
}

/// Saves the second writer's draft while it cannot reach the authority.
fn keep_offline(s: &State, dir: &Path) -> Result<(), String> {
    match (&s.second, s.offline) {
        (Some(draft), true) => draft
            .save(&path(dir, Writer::Second))
            .map_err(|e| e.to_string()),
        _ => Ok(()),
    }
}

fn open(s: &mut State, dir: &Path) -> Result<String, String> {
    // The store there is closed first: it holds the folder's lock.
    *s = State::default();
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let (example, BracketAssembly { first, second, .. }) = doc::bracket_assembly();
    let mut store = ModelStore::create_dir(dir, example).map_err(|e| e.to_string())?;
    let actor = Some(Pid::generate());
    s.rows = store
        .document()
        .placements
        .iter()
        .map(|(slot, p)| (*slot, p.pose))
        .collect();
    s.changes = Some(store.subscribe());
    s.this = Some(Overlay::hold(&store, Kind::Draft, None));
    s.second = Some(Overlay::hold(&store, Kind::Draft, actor));
    s.actor = actor;
    s.brackets = Some([first, second]);
    s.store = Some(store);
    Ok(view::READY.into())
}

/// Publishes one draft; its outcome.
fn publish(s: &mut State, writer: Writer) -> Result<Published, String> {
    let mut draft = match writer {
        Writer::This => s.this.take(),
        Writer::Second => s.second.take(),
    }
    .ok_or(view::NO_WRITERS)?;
    let result = match s.store.as_mut() {
        Some(store) => draft.publish(store).map_err(|e| e.to_string()),
        None => Err(view::NO_WRITERS.to_string()),
    };
    match writer {
        Writer::This => s.this = Some(draft),
        Writer::Second => s.second = Some(draft),
    }
    result
}

pub(super) fn run(s: &mut State, action: &view::Action, dir: &Path) -> Result<String, String> {
    let said = match action {
        view::Action::Open => open(s, dir),
        view::Action::Move { writer, placement } => {
            let slot = *s
                .brackets
                .ok_or(view::NO_WRITERS)?
                .get(*placement)
                .ok_or(view::NO_WRITERS)?;
            let actor = match writer {
                Writer::This => None,
                Writer::Second => s.actor,
            };
            let draft = s.draft(*writer).ok_or(view::NO_WRITERS)?;
            let edit = step(draft.document(), slot, actor)?;
            draft.push(edit).map_err(|e| e.to_string())?;
            keep_offline(s, dir)?;
            Ok(view::queued(*writer, *placement))
        }
        view::Action::Publish => {
            let queued = |d: &Option<Overlay>| d.as_ref().map_or(0, |d| d.queue().len());
            let waiting = s.offline && queued(&s.second) > 0;
            if queued(&s.this) == 0 && (s.offline || queued(&s.second) == 0) {
                if s.store.is_none() {
                    return Err(view::NO_WRITERS.into());
                }
                return Err(view::NOTHING_TO_PUBLISH.into());
            }
            let mut accepted = 0;
            let mut kept = 0;
            for writer in [Writer::This, Writer::Second] {
                if writer == Writer::Second && s.offline {
                    continue;
                }
                let published = publish(s, writer)?;
                accepted += published.accepted.len();
                kept += published.kept.len();
            }
            // Both connected drafts now hold the store's document with every side's moves.
            if let Some(store) = &s.store {
                if let Some(draft) = s.this.as_mut() {
                    draft.rehold(store);
                }
                if let Some(draft) = s.second.as_mut().filter(|_| !s.offline) {
                    draft.rehold(store);
                }
            }
            Ok(view::published(accepted, kept, waiting))
        }
        view::Action::Disconnect => {
            if s.second.is_none() {
                return Err(view::NO_WRITERS.into());
            }
            s.offline = true;
            keep_offline(s, dir)?;
            Ok(view::DISCONNECTED.into())
        }
        view::Action::Reconnect => {
            if !s.offline {
                return Err(view::ALREADY_CONNECTED.into());
            }
            let store = s.store.as_ref().ok_or(view::NO_WRITERS)?;
            // Read back from its file, as a restarted writer finds it.
            let draft =
                Overlay::load(&path(dir, Writer::Second), store).map_err(|e| e.to_string())?;
            s.second = Some(draft);
            s.offline = false;
            let published = publish(s, Writer::Second)?;
            let _ = std::fs::remove_file(path(dir, Writer::Second));
            Ok(view::reconnected(
                published.accepted.len(),
                published.kept.len(),
            ))
        }
        view::Action::DiscardKept => {
            if s.store.is_none() {
                return Err(view::NO_WRITERS.into());
            }
            for draft in [s.this.as_mut(), s.second.as_mut()].into_iter().flatten() {
                draft.drop_kept();
            }
            keep_offline(s, dir)?;
            Ok(view::DISCARDED.into())
        }
    };
    s.drain();
    said
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::doc::Field;
    use std::sync::Arc;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lince-005d-{name}-{}-{}",
            std::process::id(),
            Pid::generate().ulid()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn mv(writer: Writer, placement: usize) -> view::Action {
        view::Action::Move { writer, placement }
    }

    /// The laboratory's showcase end to end: moves of different Brackets from each side both
    /// land; moves of the same Bracket give one accepted move and one kept draft in the conflict
    /// view; a draft made offline applies on reconnecting; the subscriber updates one row per
    /// accepted move.
    #[test]
    fn two_writers_land_apart_conflict_together_and_reconnect() {
        let dir = scratch("second-writer");
        let mut s = State::default();
        assert_eq!(
            run(&mut s, &view::Action::Publish, &dir),
            Err(view::NO_WRITERS.to_string())
        );
        assert_eq!(
            run(&mut s, &view::Action::Open, &dir),
            Ok(view::READY.into())
        );

        run(&mut s, &mv(Writer::This, 0), &dir).expect("queued");
        run(&mut s, &mv(Writer::Second, 1), &dir).expect("queued");
        let v = view(&s);
        assert_eq!(
            v.store.as_ref().map(|st| st.entries),
            Some(0),
            "nothing published"
        );
        assert_eq!(
            run(&mut s, &view::Action::Publish, &dir),
            Ok(view::published(2, 0, false))
        );
        let v = view(&s);
        let store = v.store.expect("a store");
        assert_eq!(store.xs, [Arc::from("0.1"), Arc::from("0.6")]);
        assert_eq!((store.change_sets, store.rows_updated), (2, 2));

        run(&mut s, &mv(Writer::This, 0), &dir).expect("queued");
        run(&mut s, &mv(Writer::Second, 0), &dir).expect("queued");
        assert_eq!(
            run(&mut s, &view::Action::Publish, &dir),
            Ok(view::published(1, 1, false))
        );
        let v = view(&s);
        assert_eq!(v.kept.len(), 1);
        assert_eq!(v.kept[0].writer, Writer::Second);
        assert_eq!(v.kept[0].by_writer, Writer::This);
        assert_eq!(&*v.kept[0].what, "move of Bracket assembly 1 to 0.2 m");
        assert!(
            s.second
                .as_ref()
                .is_some_and(|d| d.kept().iter().all(|k| match &k.why {
                    Why::Changed(c) => c.iter().all(|c| matches!(c.field, Field::Pose(_))),
                    Why::Refused(_) => false,
                }))
        );
        assert_eq!(
            run(&mut s, &view::Action::DiscardKept, &dir),
            Ok(view::DISCARDED.into())
        );

        run(&mut s, &view::Action::Disconnect, &dir).expect("offline");
        run(&mut s, &mv(Writer::Second, 1), &dir).expect("queued offline");
        run(&mut s, &mv(Writer::This, 0), &dir).expect("queued");
        assert_eq!(
            run(&mut s, &view::Action::Publish, &dir),
            Ok(view::published(1, 0, true))
        );
        assert_eq!(
            run(&mut s, &view::Action::Reconnect, &dir),
            Ok(view::reconnected(1, 0))
        );
        let store = view(&s).store.expect("a store");
        assert_eq!(store.xs, [Arc::from("0.3"), Arc::from("0.7")]);
        assert_eq!(store.rows_updated, store.change_sets, "one row per move");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
