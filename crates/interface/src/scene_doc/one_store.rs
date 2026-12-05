//! The Showoff's model document on the one store (stage 005b; the workspace components'
//! `scene::one_store`): the Program's part.
//!
//! "Fill a grid of 10,000" starts a new store, in an empty folder chosen through the file picker,
//! from the generated document of fixture B45 (`lince_scene::doc::grid`). "Move one placement" moves the
//! next placement by a millimetre as one edit, accepted by the store: applied, appended as one
//! record and acknowledged after its sync; the bytes appended and the time to the
//! acknowledgement are kept for the "Last write" line. "Interrupt the next save" makes the next
//! move stop after half its record, before any sync, and end the writer, as a crash in the
//! middle of a write would; "Reopen the one store" recovers the document from the folder chosen,
//! in this process or a new one. A folder that holds anything is never filled over. All of it
//! runs on the command's worker.

use std::path::Path;
use std::time::Instant;

use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{self, Coordinate, Decimal, DocOp, Document};
use lince_scene::model::Text;
use lince_workspace::scene::one_store as view;

/// The placements and definitions of the generated document.
const PLACEMENTS: usize = 10_000;
const DEFINITIONS: usize = 100;

/// What a session keeps of the one store.
#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    last_write: Option<view::Write>,
    /// The next save is interrupted.
    armed: bool,
    /// Moves made: which placement moves next.
    moves: usize,
}

pub(super) fn view(s: &State) -> view::View {
    view::View {
        store: s.store.as_ref().map(|store| view::Store {
            placements: store.document().placements.len(),
            revision: store.revision().short().into(),
        }),
        last_write: s.last_write,
        armed: s.armed,
    }
}

/// The edit that moves the `n`-th placement to visit a millimetre further along X.
fn nudge(doc: &Document, n: usize) -> Result<Edit, String> {
    let count = doc.placements.len();
    let (slot, placement) = doc
        .placements
        .iter()
        .nth(n.wrapping_mul(7_919) % count.max(1))
        .ok_or(view::NO_STORE)?;
    let from = placement.pose;
    let mut metres = from.coordinates();
    metres[0] = match metres[0].typed.and_then(|d| d.rescale(3)) {
        Some(d) => Coordinate::typed(Decimal {
            mantissa: d.mantissa + 1,
            scale: 3,
        }),
        None => Coordinate::binary(metres[0].metres + 0.001),
    };
    Ok(Edit {
        request: Text::from(nucleus::new_uid("request")),
        actor: None,
        ops: vec![DocOp::Move {
            slot: *slot,
            from,
            to: from.moved_to(metres),
        }],
    })
}

/// Carries out `action`; `dir` is the folder chosen for a Fill or a Reopen.
pub(super) fn run(
    s: &mut State,
    action: &view::Action,
    dir: Option<&Path>,
) -> Result<String, String> {
    match action {
        view::Action::Fill => {
            let dir = dir.ok_or(super::NO_FOLDER)?;
            let used = std::fs::read_dir(dir).map_err(|e| e.to_string())?.next();
            if used.is_some() {
                return Err(view::NOT_EMPTY.into());
            }
            *s = State::default();
            let store = ModelStore::create_dir(dir, doc::grid(PLACEMENTS, DEFINITIONS))
                .map_err(|e| e.to_string())?;
            let said = view::filled(store.document().placements.len(), &store.revision().short());
            s.store = Some(store);
            Ok(said)
        }
        view::Action::Move => {
            let edit = nudge(s.store.as_ref().ok_or(view::NO_STORE)?.document(), s.moves)?;
            s.moves += 1;
            if std::mem::take(&mut s.armed) {
                let store = s.store.take().ok_or(view::NO_STORE)?;
                s.last_write = None;
                let written = store.interrupt(&edit).map_err(|e| e.to_string())?;
                return Ok(view::interrupted(written));
            }
            let store = s.store.as_mut().ok_or(view::NO_STORE)?;
            let start = Instant::now();
            let accepted = store.accept(&edit).map_err(|e| e.to_string())?;
            s.last_write = Some(view::Write {
                bytes: accepted.bytes,
                micros: start.elapsed().as_micros() as u64,
            });
            if store.snapshot_due() {
                store.snapshot().map_err(|e| e.to_string())?;
            }
            Ok(view::MOVED.into())
        }
        view::Action::Interrupt => {
            s.store.as_ref().ok_or(view::NO_STORE)?;
            s.armed = true;
            Ok(view::ARMED.into())
        }
        view::Action::Reopen => {
            let dir = dir.ok_or(super::NO_FOLDER)?;
            // The store open now is closed first: it holds the folder's lock.
            *s = State::default();
            if !dir.join("chunks").is_dir() {
                return Err(view::NOTHING_TO_REOPEN.into());
            }
            let (store, opened) = ModelStore::open_dir(dir).map_err(|e| e.to_string())?;
            let said = view::reopened(
                store.document().placements.len(),
                opened.replayed,
                opened.dropped_bytes,
            );
            s.store = Some(store);
            Ok(said)
        }
    }
}
