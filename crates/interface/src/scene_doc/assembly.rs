//! The Showoff's bracket assembly on the one store (stage 005c; the workspace components'
//! `scene::assembly`): the Program's part.
//!
//! "Try the bracket example" (and "Open the bracket assembly") starts a new store in the
//! Program's data directory holding `lince_scene::doc::bracket_assembly`: an assembly definition
//! whose slots place a bracket and a screw turned a quarter, placed twice. Every edit is one edit
//! accepted by the store; its inverse, known from its ops, is kept for undo and applied as a new
//! edit (D02.8). Turning an occurrence inside a placement writes a local override of that
//! occurrence (R0126); turning a placement moves it. "Reopen" opens the store again and resolves
//! every occurrence by its slot path.
//!
//! A placement links to the one selected Room member: the document's link names the canvas row,
//! and the canvas row is given the occurrence's identity as a setting
//! ([`bridge::OCCURRENCE_KEY`]), so each holds the other's id. What the link reads of the canvas
//! is the few rows the journal hands over ([`bridge::Rows`]). The copies of the whole desktop
//! scene the journal made since the link on the Stage's lane, which every request of the link
//! and of a drag goes through, are counted to show they stay at zero; the copies other parts of
//! the Program ask for on their own lanes (an agent's canvas request, a Castle's capture) are not
//! the link's. A drag of the linked item moves the placement, as a binary position that is not
//! presented as exact (M3.R3). Canvas units and metres convert through the document's own canvas
//! calibration (stage 007), one centimetre to the canvas unit unless it was changed.

use std::path::Path;

use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{
    self, CanvasLink, Coordinate, DocOp, Document, Occurrence, Placement, from_degrees, to_degrees,
};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_scene::{Pid, Value};
use lince_workspace::scene::assembly as view;
use lince_workspace::scene::bridge::{ALREADY_BOUND, NO_CANVAS};

use super::bridge;

/// The undo steps the assembly keeps.
const UNDO_STEPS: usize = 16;

/// What a session keeps of the assembly.
#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    selected: Option<Occurrence>,
    /// The inverses of the accepted edits, newest last, and of the undone ones.
    undo: Vec<Vec<DocOp>>,
    redo: Vec<Vec<DocOp>>,
    /// The journal's copies of the desktop scene for the Stage's lane when the link was made,
    /// and when the canvas was last read since.
    copies_at_link: Option<u64>,
    copies_now: Option<u64>,
    /// The linked canvas item is the canvas selection (the Program follows the Stage's).
    pub(super) canvas_selected: bool,
    /// Why the example's assembly could not be opened.
    note: Option<String>,
}

/// What a command leaves for the canvas besides moves: the canvas placement to select, and the
/// occurrence identity to give a canvas placement.
#[derive(Default)]
pub(super) struct Effects {
    pub(super) select: Option<Pid>,
    pub(super) mark: Option<(Pid, Value)>,
}

fn document(s: &State) -> Result<&Document, String> {
    s.store
        .as_ref()
        .map(ModelStore::document)
        .ok_or_else(|| view::NO_ASSEMBLY.to_string())
}

/// The canvas placement the assembly is linked to.
pub(super) fn linked(s: &State) -> Option<Pid> {
    s.store
        .as_ref()
        .and_then(|store| store.document().canvas)
        .map(|link| link.placement)
}

/// Selects the linked placement; whether the selection changed.
pub(super) fn select_linked(s: &mut State) -> bool {
    let Some(link) = s.store.as_ref().and_then(|store| store.document().canvas) else {
        return false;
    };
    let top = Occurrence::top(link.slot);
    if s.selected.as_ref() == Some(&top) {
        return false;
    }
    s.selected = Some(top);
    true
}

/// The text identity of an occurrence: its placement's id and its slots' ids (an API edge).
fn key(o: &Occurrence) -> String {
    let mut out = o.placement.to_string();
    for slot in &o.path {
        out.push('/');
        out.push_str(&slot.to_string());
    }
    out
}

/// Every occurrence of the document, placement by placement, depth first.
fn all(doc: &Document) -> Result<Vec<Occurrence>, String> {
    let mut out = Vec::new();
    for slot in doc.placements.keys() {
        out.extend(doc.occurrences(*slot).map_err(|e| e.to_string())?);
    }
    Ok(out)
}

/// A number as the inspector shows it: at most six decimals, no trailing zeros.
fn number(v: f64) -> String {
    let text = format!("{v:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

/// Accepts `ops` as one edit.
fn accept(s: &mut State, ops: Vec<DocOp>) -> Result<(), String> {
    let store = s.store.as_mut().ok_or(view::NO_ASSEMBLY)?;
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

/// Accepts `ops` as one user edit: its inverse becomes the newest undo step.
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

/// A new store of the bracket assembly in `dir`, in place of the one there.
pub(super) fn open_example(s: &mut State, dir: &Path) -> Result<String, String> {
    // The store there is closed first: it holds the folder's lock.
    *s = State::default();
    let opened = (|| {
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let (doc, ids) = doc::bracket_assembly();
        let store = ModelStore::create_dir(dir, doc).map_err(|e| e.to_string())?;
        Ok::<_, String>((store, ids.first))
    })();
    match opened {
        Ok((store, first)) => {
            s.store = Some(store);
            s.selected = Some(Occurrence::top(first));
            Ok(view::READY.into())
        }
        Err(e) => {
            s.note = Some(e.clone());
            Err(e)
        }
    }
}

/// Where the linked item stands now for the linked placement's pose: a move of the canvas item
/// when the placement moved (undo, redo).
fn follow(s: &State, canvas: Option<&bridge::Canvas>, moves: &mut Vec<bridge::Move>) {
    let (Ok(doc), Some(canvas)) = (document(s), canvas) else {
        return;
    };
    let Some(link) = doc.canvas else { return };
    let Ok(pose) = doc.frame(link.slot) else {
        return;
    };
    let t = bridge::Target {
        placement: link.placement,
        room: link.room,
    };
    let at = pose.metres().map(|m| doc.calibration.canvas_units(m));
    if let Ok(Some(mv)) = bridge::place(canvas, t, at) {
        moves.push(mv);
    }
}

pub(super) fn run(
    s: &mut State,
    action: &view::Action,
    dir: &Path,
    canvas: Option<&bridge::Canvas>,
    moves: &mut Vec<bridge::Move>,
    fx: &mut Effects,
) -> Result<String, String> {
    observe(s, canvas);
    match action {
        view::Action::Open => open_example(s, dir),
        view::Action::Reopen => {
            *s = State::default();
            if !dir.join("chunks").is_dir() {
                return Err(view::NOTHING_TO_REOPEN.into());
            }
            let (store, _) = ModelStore::open_dir(dir).map_err(|e| e.to_string())?;
            let doc = store.document();
            let occurrences = all(doc)?;
            for o in &occurrences {
                doc.resolve(o).map_err(|e| e.to_string())?;
            }
            s.selected = occurrences.first().cloned();
            s.store = Some(store);
            observe(s, canvas);
            Ok(view::reopened(occurrences.len()))
        }
        view::Action::Select { key: wanted } => {
            let doc = document(s)?;
            let found = all(doc)?
                .into_iter()
                .find(|o| key(o) == **wanted)
                .ok_or(view::NO_OCCURRENCE)?;
            if found.path.is_empty()
                && let Some(link) = doc.canvas.filter(|l| l.slot == found.placement)
            {
                fx.select = Some(link.placement);
            }
            s.selected = Some(found);
            Ok(view::EDITING.into())
        }
        view::Action::Turn { degrees } => {
            let mut turn = [0.0; 3];
            for (value, text) in turn.iter_mut().zip(degrees) {
                *value = text
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .ok_or(view::NOT_A_TURN)?;
            }
            let doc = document(s)?;
            let o = s.selected.clone().ok_or(view::SELECT_FIRST)?;
            let resolved = doc.resolve(&o).map_err(|e| e.to_string())?;
            let to = resolved.own.turned_to(from_degrees(turn));
            let (ops, said) = if o.path.is_empty() {
                (
                    vec![DocOp::Move {
                        slot: o.placement,
                        from: resolved.own,
                        to,
                    }],
                    view::TURNED,
                )
            } else {
                let from = doc
                    .placements
                    .get(&o.placement)
                    .and_then(|p| p.override_of(&o.path))
                    .copied();
                (
                    vec![DocOp::Override {
                        slot: o.placement,
                        path: o.path.clone(),
                        from,
                        to: Some(to),
                    }],
                    view::TURNED_LOCALLY,
                )
            };
            record(s, ops)?;
            Ok(said.into())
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
            follow(s, canvas, moves);
            Ok(if undo { view::UNDONE } else { view::REDONE }.into())
        }
        view::Action::Link => {
            let canvas = canvas.ok_or(NO_CANVAS)?;
            let doc = document(s)?;
            let o = s.selected.clone().ok_or(view::SELECT_FIRST)?;
            if !o.path.is_empty() {
                return Err(view::LINK_A_PLACEMENT.into());
            }
            if doc.canvas.is_some() {
                return Err(ALREADY_BOUND.into());
            }
            let t = bridge::selected_member(canvas)?;
            let here = bridge::local(canvas, t)?;
            let from = doc
                .placements
                .get(&o.placement)
                .map(|p| p.pose)
                .ok_or(view::NO_OCCURRENCE)?;
            let calibration = doc.calibration;
            let to = from.moved_to(here.map(|u| Coordinate::binary(calibration.metres(u))));
            let ops = vec![
                DocOp::Move {
                    slot: o.placement,
                    from,
                    to,
                },
                DocOp::Link {
                    from: None,
                    to: Some(CanvasLink {
                        slot: o.placement,
                        room: t.room,
                        placement: t.placement,
                    }),
                },
            ];
            let id = doc.id;
            record(s, ops)?;
            s.copies_at_link = canvas.copies;
            s.copies_now = canvas.copies;
            s.canvas_selected = true;
            fx.mark = Some((
                t.placement,
                Value::List(std::sync::Arc::from([
                    Value::Pid(id.pid()),
                    Value::Pid(o.placement.pid()),
                ])),
            ));
            Ok(view::LINKED.into())
        }
    }
}

/// Notes the desktop-scene copies the journal has made for the Stage's lane, as the canvas was
/// read for this command: the count a link must leave unchanged. A store linked before this
/// session (reopened) counts from the first read.
fn observe(s: &mut State, canvas: Option<&bridge::Canvas>) {
    let Some(copies) = canvas.and_then(|c| c.copies) else {
        return;
    };
    if linked(s).is_none() {
        return;
    }
    if s.copies_at_link.is_none() {
        s.copies_at_link = Some(copies);
    }
    s.copies_now = Some(copies);
}

/// The linked item was moved on the canvas: the linked placement takes its new place on the
/// axes that moved, as one edit. Whether it moved.
pub(super) fn dragged(s: &mut State, canvas: &bridge::Canvas) -> Result<bool, String> {
    observe(s, Some(canvas));
    let Ok(doc) = document(s) else {
        return Ok(false);
    };
    let Some(link) = doc.canvas else {
        return Ok(false);
    };
    let t = bridge::Target {
        placement: link.placement,
        room: link.room,
    };
    let Ok(now) = bridge::local(canvas, t) else {
        // The rows of the linked item were not asked for (another document's command).
        return Ok(false);
    };
    let from = doc
        .placements
        .get(&link.slot)
        .map(|p| p.pose)
        .ok_or(view::NO_OCCURRENCE)?;
    let calibration = doc.calibration;
    let mut metres = from.coordinates();
    let mut moved = false;
    for (axis, coordinate) in metres.iter_mut().enumerate() {
        if (now[axis] - calibration.canvas_units(coordinate.metres)).abs() > bridge::IN_PLACE {
            *coordinate = Coordinate::binary(calibration.metres(now[axis]));
            moved = true;
        }
    }
    if !moved {
        return Ok(false);
    }
    record(
        s,
        vec![DocOp::Move {
            slot: link.slot,
            from,
            to: from.moved_to(metres),
        }],
    )?;
    Ok(true)
}

/// The name of a placement: its definition's and its ordinal among the document's placements.
fn placement_name(doc: &Document, index: usize, p: &Placement) -> String {
    let name = doc
        .definitions
        .get(&p.definition)
        .map(|d| d.name.to_string())
        .unwrap_or_default();
    format!("{name} {}", index + 1)
}

/// "Bracket assembly 1 / Screw".
fn path_name(doc: &Document, o: &Occurrence) -> String {
    let Some((index, top)) = doc
        .placements
        .iter()
        .enumerate()
        .find(|(_, (slot, _))| **slot == o.placement)
        .map(|(i, (_, p))| (i, p))
    else {
        return key(o);
    };
    let mut out = placement_name(doc, index, top);
    let mut definition = top.definition;
    for slot in &o.path {
        let Some(held) = doc
            .definitions
            .get(&definition)
            .and_then(|d| d.slots.get(slot))
        else {
            break;
        };
        definition = held.definition;
        let name = doc
            .definitions
            .get(&held.definition)
            .map(|d| d.name.to_string())
            .unwrap_or_default();
        out.push_str(" / ");
        out.push_str(&name);
    }
    out
}

/// What an occurrence's frame parent is called.
fn parent_name(doc: &Document, o: &Occurrence) -> String {
    let Some(top) = doc.placements.get(&o.placement) else {
        return String::new();
    };
    let Some((last, prefix)) = o.path.split_last() else {
        return match top.parent {
            Some(parent) => path_name(doc, &Occurrence::top(parent)),
            None => "the document's root".into(),
        };
    };
    let holder = Occurrence {
        placement: o.placement,
        path: prefix.to_vec(),
    };
    let parent: Option<SlotId> =
        lince_scene::doc::slot_at(doc, top.definition, &o.path).and_then(|s| s.parent);
    match parent {
        Some(slot) if slot != *last => path_name(doc, &holder.child(slot)),
        _ => path_name(doc, &holder),
    }
}

pub(super) fn view(s: &State) -> view::View {
    let note = s.note.as_deref().map(std::sync::Arc::from);
    let Some(store) = &s.store else {
        return view::View {
            note,
            ..view::View::default()
        };
    };
    let doc = store.document();
    let occurrences = all(doc).unwrap_or_default();
    let rows = occurrences
        .iter()
        .map(|o| view::Row {
            path: path_name(doc, o).into(),
            key: key(o).into(),
            selected: s.selected.as_ref() == Some(o),
            overridden: doc.resolve(o).is_ok_and(|r| r.overridden),
        })
        .collect();
    let selected = s.selected.as_ref().and_then(|o| {
        let resolved = doc.resolve(o).ok()?;
        let definition = doc
            .definitions
            .get(&resolved.definition)
            .map(|d| d.name.to_string())
            .unwrap_or_default();
        let link = o.path.is_empty().then(|| match doc.canvas {
            Some(l) if l.slot == o.placement => view::Link::Linked {
                placement: bridge::uid(l.placement).into(),
            },
            Some(_) => view::Link::Elsewhere,
            None => view::Link::Free,
        });
        Some(view::Selected {
            path: path_name(doc, o).into(),
            definition: definition.into(),
            key: key(o).into(),
            parent: parent_name(doc, o).into(),
            metres: resolved.pose.metres().map(|m| number(m).into()),
            turn: to_degrees(resolved.own.rotation).map(|d| number(d).into()),
            scale: number(resolved.own.scale).into(),
            overridden: resolved.overridden,
            link,
        })
    });
    let linked = doc.canvas.is_some();
    view::View {
        store: Some(view::Store {
            placements: doc.placements.len(),
            occurrences: occurrences.len(),
            revision: store.revision().short().into(),
        }),
        rows,
        selected,
        can_undo: !s.undo.is_empty(),
        can_redo: !s.redo.is_empty(),
        copies: match (s.copies_at_link, s.copies_now) {
            (Some(at), Some(now)) if linked => Some(now.saturating_sub(at)),
            _ => None,
        },
        canvas_selected: linked.then_some(s.canvas_selected),
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lince-assembly-{name}-{}-{}",
            std::process::id(),
            Pid::generate()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn act(s: &mut State, dir: &Path, action: view::Action) -> Result<String, String> {
        run(
            s,
            &action,
            dir,
            None,
            &mut Vec::new(),
            &mut Effects::default(),
        )
    }

    #[test]
    fn the_screw_of_one_occurrence_turns_locally_undoes_and_reopens() {
        let dir = scratch("turn");
        let mut s = State::default();
        assert_eq!(
            act(&mut s, &dir, view::Action::Reopen),
            Err(view::NOTHING_TO_REOPEN.to_string())
        );
        assert_eq!(
            act(&mut s, &dir, view::Action::Open),
            Ok(view::READY.to_string())
        );
        let v = view(&s);
        assert_eq!(v.rows.len(), 6);
        assert_eq!(
            v.rows.iter().map(|r| &*r.path).collect::<Vec<_>>(),
            [
                "Bracket assembly 1",
                "Bracket assembly 1 / Bracket",
                "Bracket assembly 1 / Screw",
                "Bracket assembly 2",
                "Bracket assembly 2 / Bracket",
                "Bracket assembly 2 / Screw",
            ]
        );
        let screw = v.rows[2].key.clone();
        let other = v.rows[5].key.clone();
        assert_eq!(
            act(&mut s, &dir, view::Action::Select { key: screw.clone() }),
            Ok(view::EDITING.to_string())
        );
        let selected = view(&s).selected.expect("selected");
        assert_eq!(
            selected.turn.iter().map(|t| &**t).collect::<Vec<_>>(),
            ["90", "0", "0"]
        );
        assert_eq!(&*selected.parent, "Bracket assembly 1 / Bracket");
        assert_eq!(
            act(
                &mut s,
                &dir,
                view::Action::Turn {
                    degrees: ["90".into(), "0".into(), "45".into()]
                }
            ),
            Ok(view::TURNED_LOCALLY.to_string())
        );
        let selected = view(&s).selected.expect("selected");
        assert!(selected.overridden);
        assert_eq!(&*selected.turn[2], "45");
        act(&mut s, &dir, view::Action::Select { key: other }).expect("selected");
        assert_eq!(&*view(&s).selected.expect("selected").turn[2], "0");
        assert_eq!(
            act(&mut s, &dir, view::Action::Undo),
            Ok(view::UNDONE.to_string())
        );
        assert!(view(&s).can_redo);
        let reopened = act(&mut s, &dir, view::Action::Reopen).expect("reopened");
        assert_eq!(reopened, view::reopened(6));
        act(&mut s, &dir, view::Action::Select { key: screw }).expect("selected");
        let selected = view(&s).selected.expect("selected");
        assert!(!selected.overridden);
        assert_eq!(&*selected.turn[2], "0");
        assert_eq!(
            act(
                &mut s,
                &dir,
                view::Action::Turn {
                    degrees: ["a".into(), "0".into(), "0".into()]
                }
            ),
            Err(view::NOT_A_TURN.to_string())
        );
        assert_eq!(
            act(&mut s, &dir, view::Action::Link),
            Err(NO_CANVAS.to_string())
        );
        drop(s);
        std::fs::remove_dir_all(&dir).expect("removed");
    }

    #[test]
    fn a_link_takes_the_rows_of_the_selected_room_member_and_follows_its_drag() {
        use lince_scene::{Content, Placement as Row, Room, RoomMember, RoomRole, WorldPos};
        let dir = scratch("link");
        let mut s = State::default();
        act(&mut s, &dir, view::Action::Open).expect("opened");
        let (ws, room, item) = (Pid::generate(), Pid::generate(), Pid::generate());
        let mut rows = bridge::Rows::default();
        rows.rooms.insert(
            room,
            Room {
                pid: room,
                workspace: ws,
                name: "Workshop".into(),
                home: WorldPos::from_units([100.0, 0.0, 0.0]),
                home_orient: lince_scene::IDENTITY,
                ambient: [1.0; 4],
                parent: None,
            },
        );
        let mut p = Row::new(
            item,
            ws,
            Content::Native {
                kind: "square".into(),
            },
            WorldPos::from_units([350.0, 0.0, 0.0]),
            [100.0, 100.0],
        );
        p.room = Some(RoomMember {
            room,
            role: RoomRole::Content,
        });
        rows.placements.insert(item, p);
        let mut canvas = bridge::Canvas {
            active: Some(ws),
            selected: vec![Some(item)],
            scene: Some(rows),
            attached: Vec::new(),
            copies: Some(7),
        };
        let mut fx = Effects::default();
        let said = run(
            &mut s,
            &view::Action::Link,
            &dir,
            Some(&canvas),
            &mut Vec::new(),
            &mut fx,
        );
        assert_eq!(said, Ok(view::LINKED.to_string()));
        assert_eq!(linked(&s), Some(item));
        assert!(matches!(fx.mark, Some((pid, Value::List(_))) if pid == item));
        let v = view(&s);
        assert_eq!(v.copies, Some(0));
        assert_eq!(v.canvas_selected, Some(true));
        let first = document(&s).expect("open").canvas.expect("linked").slot;
        let pose = document(&s).expect("open").placements[&first].pose;
        assert_eq!(pose.metres(), [2.5, 0.0, 0.0]);

        if let Some(rows) = canvas.scene.as_mut() {
            rows.placements.get_mut(&item).expect("the item").pos =
                WorldPos::from_units([400.0, 0.0, 0.0]);
        }
        assert_eq!(dragged(&mut s, &canvas), Ok(true));
        let pose = document(&s).expect("open").placements[&first].pose;
        assert_eq!(pose.metres(), [3.0, 0.0, 0.0]);
        assert_eq!(pose.typed, [None; 3], "a pointer's value is not exact");
        assert_eq!(dragged(&mut s, &canvas), Ok(false), "in place");

        let mut moves = Vec::new();
        let undone = run(
            &mut s,
            &view::Action::Undo,
            &dir,
            Some(&canvas),
            &mut moves,
            &mut Effects::default(),
        );
        assert_eq!(undone, Ok(view::UNDONE.to_string()));
        assert_eq!(moves.len(), 1, "the canvas item goes back");
        assert_eq!(moves[0].pos.to_units(), [350.0, 0.0, 0.0]);
        let mut fx = Effects::default();
        run(
            &mut s,
            &view::Action::Select {
                key: key(&Occurrence::top(first)).into(),
            },
            &dir,
            Some(&canvas),
            &mut Vec::new(),
            &mut fx,
        )
        .expect("selected");
        assert_eq!(fx.select, Some(item), "the canvas item is selected with it");

        // Dragged N times: the Stage's lane made no copy of the desktop scene, and the line
        // says so; a copy on that lane would show.
        for n in 1..=10 {
            if let Some(rows) = canvas.scene.as_mut() {
                rows.placements.get_mut(&item).expect("the item").pos =
                    WorldPos::from_units([400.0 + f64::from(n) * 10.0, 0.0, 0.0]);
            }
            assert_eq!(dragged(&mut s, &canvas), Ok(true));
        }
        assert_eq!(view(&s).copies, Some(0));
        canvas.copies = Some(8);
        assert_eq!(dragged(&mut s, &canvas), Ok(false));
        assert_eq!(
            view(&s).copies,
            Some(1),
            "a copy made since the link is counted"
        );

        drop(s);
        std::fs::remove_dir_all(&dir).expect("removed");
    }
}

#[cfg(test)]
mod journal_tests {
    use super::*;
    use lince_journal::{Journal, Options, Sender};
    use lince_scene::{
        Batch, Content, NewPlacement, NewWorkspace, Placement as Row, PlacementValue, Room,
        RoomMember, RoomRole, SceneOp, Workspace, WorldPos, ZAt,
    };
    use std::time::Duration;

    #[test]
    fn linked_bracket_drags_read_only_the_member_and_room_on_the_stage_lane() {
        let temp = tempfile::tempdir().unwrap();
        let model = temp.path().join("model");
        let (journal, _, mut lanes) = Journal::open(temp.path(), Options::default()).unwrap();
        let (stage, other) = lanes.split_at_mut(1);
        let stage = &mut stage[0];
        let (ws, room, item) = (Pid::generate(), Pid::generate(), Pid::generate());
        let mut ops = vec![
            SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: Workspace::new(ws, "Showoff", 0),
                settings: vec![],
            })),
            SceneOp::AddRoom {
                room: Box::new(Room {
                    pid: room,
                    workspace: ws,
                    name: crate::driver::showoff::ROOM.into(),
                    home: WorldPos::from_units([100., 0., 0.]),
                    home_orient: lince_scene::IDENTITY,
                    ambient: [1.; 4],
                    parent: None,
                }),
                settings: vec![],
            },
        ];
        for pid in [item, Pid::generate()] {
            let mut placement = Row::new(
                pid,
                ws,
                Content::Native {
                    kind: "square".into(),
                },
                WorldPos::from_units([350., 0., 0.]),
                [100.; 2],
            );
            placement.room = Some(RoomMember {
                room,
                role: RoomRole::Content,
            });
            if pid == item {
                placement.summary.title = crate::driver::showoff::BRACKET_TITLE.into();
            }
            ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
                placement,
                at: ZAt::Top,
                area: None,
                settings: vec![(
                    "unrelated".into(),
                    Value::Text("stay in the journal".into()),
                )],
            })));
        }
        stage.push(Batch { group: 0, ops });
        let timeout = Duration::from_secs(5);
        let canvas = |sender: &mut Sender, wanted: Vec<Pid>, showoff| {
            let rows = bridge::ask_rows(sender, wanted, showoff)
                .unwrap()
                .recv_timeout(timeout)
                .unwrap();
            assert_eq!(rows.placements.keys().copied().collect::<Vec<_>>(), [item]);
            assert_eq!(rows.rooms.keys().copied().collect::<Vec<_>>(), [room]);
            assert!(!rows.settings.contains_key(&(item, "unrelated".into())));
            bridge::Canvas {
                active: Some(ws),
                selected: vec![Some(item)],
                scene: Some(rows),
                attached: Vec::new(),
                copies: Some(sender.scene_copies()),
            }
        };
        let mut s = State::default();
        open_example(&mut s, &model).unwrap();
        let initial = canvas(stage, vec![], Some(ws));
        let mut fx = Effects::default();
        run(
            &mut s,
            &view::Action::Link,
            &model,
            Some(&initial),
            &mut vec![],
            &mut fx,
        )
        .unwrap();
        let (pid, mark) = fx.mark.unwrap();
        assert_eq!(pid, item);
        stage.push(Batch::one(SceneOp::Setting {
            pid,
            key: bridge::OCCURRENCE_KEY.into(),
            value: Some(mark.clone()),
        }));
        let slot = document(&s).unwrap().canvas.unwrap().slot;
        // A different sender is allowed to request a complete scene.
        assert_eq!(
            other[0]
                .read_scene()
                .recv_timeout(timeout)
                .unwrap()
                .placements
                .len(),
            2
        );
        assert_eq!(other[0].scene_copies(), 1);
        for n in 1..=32 {
            let x = 350. + 25. * f64::from(n);
            stage.push(Batch::one(SceneOp::SetPlacement {
                pid: item,
                value: PlacementValue::Pos(WorldPos::from_units([x, 0., 0.])),
            }));
            let live = canvas(stage, vec![item], None);
            assert_eq!(
                live.scene.as_ref().unwrap().settings[&(item, bridge::OCCURRENCE_KEY.into())],
                mark
            );
            assert!(dragged(&mut s, &live).unwrap());
            assert!(!dragged(&mut s, &live).unwrap());
            let moved = document(&s).unwrap().placements[&slot].pose;
            assert_eq!(moved.metres(), [(x - 100.) / 100., 0., 0.]);
            assert_eq!(view(&s).copies, Some(0));
        }
        assert_eq!(stage.scene_copies(), 0);
        assert_eq!(s.store.as_ref().unwrap().seen(), 33);
        drop(lanes);
        journal.close();
    }
}
