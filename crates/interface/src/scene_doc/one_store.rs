use std::path::Path;
use std::time::Instant;

use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{self, Coordinate, Decimal, DocOp, Document};
use lince_scene::model::Text;
use lince_workspace::scene::one_store as view;

const PLACEMENTS: usize = 10_000;
const DEFINITIONS: usize = 100;

#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    last_write: Option<view::Write>,
    armed: bool,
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
