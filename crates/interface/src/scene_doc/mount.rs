use std::path::Path;
use std::sync::Arc;

use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::mount::{self as fixture, MountError};
use lince_scene::doc::surface::{Surface, Unresolved, same_faces};
use lince_scene::doc::{
    self, Coordinate, DocOp, Document, Mount, Placement, Pose, from_degrees, mount_at,
    nearest_face, remap,
};
use lince_scene::ids::{RevisionId, SlotId};
use lince_scene::model::Text;
use lince_workspace::scene::mount as view;

const UNDO_STEPS: usize = 16;
const WALL: &str = "Wall";
const SAND: &str = "Sand";

#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    triangulation: u64,
    undo: Vec<Vec<DocOp>>,
    redo: Vec<Vec<DocOp>>,
    note: Option<String>,
}

fn document(s: &State) -> Result<&Document, String> {
    s.store
        .as_ref()
        .map(ModelStore::document)
        .ok_or_else(|| view::NO_STORE.to_string())
}

fn surface(s: &State) -> Surface {
    fixture::wall_surface(s.triangulation)
}

fn named(doc: &Document, name: &str) -> Option<RevisionId> {
    doc.definitions
        .iter()
        .find(|(_, d)| &*d.name == name)
        .map(|(key, _)| *key)
}

fn walls(doc: &Document) -> Vec<SlotId> {
    let Some(part) = named(doc, WALL) else {
        return Vec::new();
    };
    doc.placements
        .iter()
        .filter(|(_, p)| p.definition == part)
        .map(|(slot, _)| *slot)
        .collect()
}

fn sand(doc: &Document) -> Option<SlotId> {
    let part = named(doc, SAND)?;
    doc.placements
        .iter()
        .find(|(_, p)| p.definition == part)
        .map(|(slot, _)| *slot)
}

fn sand_mount(doc: &Document, slot: SlotId) -> Option<Mount> {
    doc.placements.get(&slot).and_then(|p| p.mount)
}

fn wall_name(doc: &Document, slot: SlotId) -> String {
    match walls(doc).iter().position(|w| *w == slot) {
        Some(i) => format!("Wall {}", i + 1),
        None => "removed".into(),
    }
}

fn target_wall(doc: &Document) -> Option<SlotId> {
    let walls = walls(doc);
    sand(doc)
        .and_then(|slot| sand_mount(doc, slot))
        .map(|m| m.support)
        .filter(|w| walls.contains(w))
        .or_else(|| walls.first().copied())
}

fn number(v: f64) -> String {
    let text = format!("{v:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

fn text(v: f64) -> Arc<str> {
    Arc::from(number(v))
}

fn wrap(degrees: f64) -> f64 {
    let d = degrees % 360.0;
    if d > 180.0 {
        d - 360.0
    } else if d <= -180.0 {
        d + 360.0
    } else {
        d
    }
}

fn parse(text: &str) -> Result<f64, String> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| view::NOT_A_NUMBER.to_string())
}

fn accept(s: &mut State, ops: Vec<DocOp>) -> Result<(), String> {
    let store = s.store.as_mut().ok_or(view::NO_STORE)?;
    store
        .accept(&Edit {
            request: Text::from(nucleus::new_uid("request")),
            actor: None,
            ops,
        })
        .map_err(|e| e.to_string())?;
    if store.snapshot_due() {
        store.snapshot().map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn record(s: &mut State, ops: Vec<DocOp>) -> Result<(), String> {
    let inverse = doc::inverses(&ops);
    accept(s, ops)?;
    if s.undo.len() == UNDO_STEPS {
        s.undo.remove(0);
    }
    s.undo.push(inverse);
    s.redo.clear();
    Ok(())
}

fn refreshed(doc: &Document, mount: Mount) -> Result<Mount, String> {
    let last = doc.mounted_pose(&mount).map_err(|e| e.to_string())?;
    Ok(Mount { last, ..mount })
}

fn mount_error(e: MountError) -> String {
    match e {
        MountError::Unresolved(Unresolved::NotOnFace) => view::OFF_THE_FACE.into(),
        e => e.to_string(),
    }
}

pub(super) fn open_example(s: &mut State, dir: &Path) -> Result<String, String> {
    *s = State::default();
    let opened = (|| {
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let (doc, _) = fixture::wall_and_sand();
        ModelStore::create_dir(dir, doc).map_err(|e| e.to_string())
    })();
    match opened {
        Ok(store) => {
            s.store = Some(store);
            s.triangulation = 1;
            Ok(view::READY.into())
        }
        Err(e) => {
            s.note = Some(e.clone());
            Err(e)
        }
    }
}

fn supports<'a>(doc: &Document, surface: &'a Surface) -> Vec<(SlotId, &'a Surface)> {
    walls(doc).into_iter().map(|w| (w, surface)).collect()
}

pub(super) fn run(s: &mut State, action: &view::Action, dir: &Path) -> Result<String, String> {
    match action {
        view::Action::Open => open_example(s, dir),
        view::Action::Reopen => {
            *s = State::default();
            if !dir.join("chunks").is_dir() {
                return Err(view::NOTHING_TO_REOPEN.into());
            }
            let (store, _) = ModelStore::open_dir(dir).map_err(|e| e.to_string())?;
            let doc = store.document();
            let held = sand(doc).and_then(|slot| sand_mount(doc, slot));
            let said = match held {
                None => view::REOPENED_FREE.to_string(),
                Some(m) if m.attached => {
                    let face = fixture::wall_surface(m.revision).name(m.face);
                    view::reopened_attached(&face, &wall_name(doc, m.support))
                }
                Some(_) => view::REOPENED_WAITING.to_string(),
            };
            s.triangulation = held.map_or(1, |m| m.revision.max(1));
            s.store = Some(store);
            Ok(said)
        }
        view::Action::Mount => {
            let doc = document(s)?;
            let slot = sand(doc).ok_or(view::NO_SAND)?;
            if sand_mount(doc, slot).is_some() {
                return Err(view::ALREADY_MOUNTED.into());
            }
            let pose = doc.frame(slot).map_err(|e| e.to_string())?;
            let surface = surface(s);
            let (support, face) =
                nearest_face(doc, &pose, &supports(doc, &surface)).ok_or(view::NO_FACE)?;
            let mount = mount_at(doc, &pose, support, &surface, face).map_err(mount_error)?;
            let said = view::mounted(&surface.name(face), &wall_name(doc, support));
            record(
                s,
                vec![DocOp::Mount {
                    slot,
                    from: None,
                    to: Some(mount),
                }],
            )?;
            Ok(said)
        }
        view::Action::Place { at, offset, turn } => {
            let values = [parse(&at[0])?, parse(&at[1])?, parse(offset)?, parse(turn)?];
            if values[2] < 0.0 {
                return Err(view::NOT_A_DISTANCE.into());
            }
            let doc = document(s)?;
            let slot = sand(doc).ok_or(view::NO_SAND)?;
            let held = sand_mount(doc, slot).ok_or(view::NOT_MOUNTED)?;
            if !held.attached {
                return Err(view::REPAIR_FIRST.into());
            }
            let next = Mount {
                at: [values[0], values[1]],
                offset: values[2],
                turn: wrap(values[3]),
                ..held
            };
            if !surface(s).contains(next.face, next.chart.point(next.at, 0.0)) {
                return Err(view::OFF_THE_FACE.into());
            }
            let next = refreshed(doc, next)?;
            record(
                s,
                vec![DocOp::Mount {
                    slot,
                    from: Some(held),
                    to: Some(next),
                }],
            )?;
            Ok(view::PLACED.into())
        }
        view::Action::TurnWall { degrees } => {
            let degrees = parse(degrees)?;
            let doc = document(s)?;
            let wall = target_wall(doc).ok_or(view::NO_WALL)?;
            let carries = !doc.mounted_on(wall).is_empty();
            let from = doc
                .placements
                .get(&wall)
                .map(|p| p.pose)
                .ok_or(view::NO_WALL)?;
            let to = from.turned_to(from_degrees([0.0, degrees, 0.0]));
            record(
                s,
                vec![DocOp::Move {
                    slot: wall,
                    from,
                    to,
                }],
            )?;
            Ok(if carries {
                view::TURNED
            } else {
                view::TURNED_ALONE
            }
            .into())
        }
        view::Action::Retriangulate => {
            let doc = document(s)?;
            let old = surface(s);
            let new = fixture::wall_surface(old.revision.saturating_add(1));
            let correspondence = same_faces(&old, &new);
            let (before, after) = (old.triangles.len(), new.triangles.len());
            let walls = walls(doc);
            let held = sand(doc).and_then(|slot| {
                sand_mount(doc, slot)
                    .filter(|m| m.attached && walls.contains(&m.support))
                    .map(|m| (slot, m))
            });
            let (ops, said) = match held {
                None => (Vec::new(), view::retriangulated_free(before, after)),
                Some((slot, m)) => match remap(&m, &new, &correspondence) {
                    Ok(next) => {
                        let next = refreshed(doc, next)?;
                        let said = view::retriangulated(before, after, &new.name(next.face));
                        let op = DocOp::Mount {
                            slot,
                            from: Some(m),
                            to: Some(next),
                        };
                        (vec![op], said)
                    }
                    Err(why) => {
                        let last = doc.frame(slot).map_err(|e| e.to_string())?;
                        let said = view::retriangulated_lost(before, after, &why.to_string());
                        let op = DocOp::Mount {
                            slot,
                            from: Some(m),
                            to: Some(m.detached(last)),
                        };
                        (vec![op], said)
                    }
                },
            };
            let revision = new.revision;
            if !ops.is_empty() {
                record(s, ops)?;
            }
            s.triangulation = revision;
            Ok(said)
        }
        view::Action::Remove => {
            let doc = document(s)?;
            let wall = target_wall(doc).ok_or(view::NO_WALL)?;
            let was = doc.placements.get(&wall).cloned().ok_or(view::NO_WALL)?;
            let mut ops = Vec::new();
            for slot in doc.mounted_on(wall) {
                let held = sand_mount(doc, slot).ok_or(view::NO_SAND)?;
                let last = doc.frame(slot).map_err(|e| e.to_string())?;
                ops.push(DocOp::Mount {
                    slot,
                    from: Some(held),
                    to: Some(held.detached(last)),
                });
            }
            let detached = !ops.is_empty();
            ops.push(DocOp::Remove { slot: wall, was });
            record(s, ops)?;
            Ok(if detached {
                view::REMOVED
            } else {
                view::REMOVED_FREE
            }
            .into())
        }
        view::Action::PutBack => {
            let doc = document(s)?;
            let part = named(doc, WALL).ok_or(view::NO_WALL)?;
            let pose = sand(doc)
                .and_then(|slot| sand_mount(doc, slot))
                .filter(|m| !m.attached)
                .map_or_else(
                    || Pose::at(fixture::WALL_AT.map(Coordinate::binary)),
                    |m| m.support_pose(),
                );
            record(
                s,
                vec![DocOp::Place {
                    slot: SlotId::generate(),
                    placement: Placement::new(part, pose),
                }],
            )?;
            Ok(view::PUT_BACK_DONE.into())
        }
        view::Action::Repair => {
            let doc = document(s)?;
            let slot = sand(doc).ok_or(view::NO_SAND)?;
            let held = sand_mount(doc, slot).ok_or(view::NOT_MOUNTED)?;
            if held.attached {
                return Err(view::NOTHING_TO_REPAIR.into());
            }
            let surface = surface(s);
            let supports = supports(doc, &surface);
            if supports.is_empty() {
                return Err(view::NO_WALL.into());
            }
            let (support, face) = nearest_face(doc, &held.last, &supports).ok_or(view::NO_FACE)?;
            let repaired =
                mount_at(doc, &held.last, support, &surface, face).map_err(mount_error)?;
            let repaired = refreshed(doc, repaired)?;
            let said = view::repaired(&surface.name(face), &wall_name(doc, support));
            record(
                s,
                vec![DocOp::Mount {
                    slot,
                    from: Some(held),
                    to: Some(repaired),
                }],
            )?;
            Ok(said)
        }
        view::Action::Undo | view::Action::Redo => {
            let undo = matches!(action, view::Action::Undo);
            let steps = if undo { &mut s.undo } else { &mut s.redo };
            let ops = steps.pop().ok_or(if undo {
                view::NOTHING_TO_UNDO
            } else {
                view::NOTHING_TO_REDO
            })?;
            let inverse = doc::inverses(&ops);
            if let Err(e) = accept(s, ops.clone()) {
                let steps = if undo { &mut s.undo } else { &mut s.redo };
                steps.push(ops);
                return Err(e);
            }
            if undo {
                s.redo.push(inverse);
            } else {
                s.undo.push(inverse);
            }
            Ok(if undo { view::UNDONE } else { view::REDONE }.into())
        }
    }
}

fn turn_about_y(pose: &Pose) -> f64 {
    let [_, y, _, w] = pose.rotation;
    wrap((2.0 * y.atan2(w)).to_degrees())
}

pub(super) fn view(s: &State) -> view::View {
    let note = s.note.as_deref().map(Arc::from);
    let Some(store) = &s.store else {
        return view::View {
            note,
            ..view::View::default()
        };
    };
    let doc = store.document();
    let surface = surface(s);
    let slot = sand(doc);
    let mount = slot.and_then(|slot| sand_mount(doc, slot)).map(|m| {
        let present = doc.placements.contains_key(&m.support);
        let reason = (!m.attached).then(|| {
            if present {
                Unresolved::NotOnFace.to_string()
            } else {
                Unresolved::SupportRemoved.to_string()
            }
        });
        let support = if present {
            wall_name(doc, m.support)
        } else {
            "removed".to_string()
        };
        view::Mounted {
            support: support.into(),
            face: surface.name(m.face).into(),
            at: m.at.map(text),
            offset: text(m.offset),
            side: m.side.word().into(),
            turn: text(m.turn),
            revision: m.revision,
            attached: m.attached,
            reason: reason.map(Arc::from),
            retained: m.last.metres().map(text),
        }
    });
    let sand_at = slot
        .and_then(|slot| doc.frame(slot).ok())
        .map(|p| p.metres().map(text));
    let content = slot
        .and_then(|slot| doc.placements.get(&slot)?.record)
        .map(|r| Arc::<str>::from(r.to_string()));
    let wall = target_wall(doc);
    let wall_turn = wall
        .and_then(|w| doc.placements.get(&w))
        .map(|p| number(turn_about_y(&p.pose)))
        .unwrap_or_default();
    view::View {
        store: Some(view::Store {
            placements: doc.placements.len(),
            revision: store.revision().short().into(),
            triangles: surface.triangles.len(),
            triangulation: surface.revision,
        }),
        mount,
        sand: sand_at,
        content,
        wall: wall.is_some(),
        wall_turn: wall_turn.into(),
        can_undo: !s.undo.is_empty(),
        can_redo: !s.redo.is_empty(),
        note,
    }
}

#[cfg(test)]
mod tests;
