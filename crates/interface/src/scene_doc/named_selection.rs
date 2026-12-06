//! The Showoff's two panels on the one store (stage 013; the workspace components'
//! `scene::named_selection`): the Program's part.
//!
//! "Open the two panels" starts a new store in the Program's data directory holding
//! `lince_journal::model::selections::panels`: two placements of a panel, each with a support
//! whose source has 12 faces with stable ids and one named selection. "Name the picked face"
//! takes the triangle typed as a pick of panel A's buffers as they stand and saves the stable id
//! of the face there, with the source revision and the face's centroid as its last pose: one
//! `DocOp::Support` accepted by the store through the same edit path as every other edit, its
//! inverse kept for undo (D02.8). "Reorder the source of Panel A" and "Split the selected face
//! in its source" are source edits of the same kind; a repair is an explicit edit onto a face
//! the user chooses among those offered, nearest the last pose first.
//!
//! The store's change sets feed the incremental engine (`Selections::follow`), and every
//! command asks it for every named selection's resolution: the "What recomputed" line is its
//! log, so it shows that a source edit runs that source and the selections on it, and nothing
//! else.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use lince_journal::model::accept::Shared;
use lince_journal::model::selections::{
    self as sel, Query, Resolution, Source, State as Resolved, Why,
};
use lince_journal::model::{Edit, ModelStore, Selections};
use lince_scene::doc::{self, Cardinality, DocOp, Document, NamedSelection, SourceEdit};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_workspace::scene::named_selection as view;

/// The undo steps the panels keep.
const UNDO_STEPS: usize = 16;
/// How far "Reorder the source of Panel A" turns the faces' order.
const REORDER_BY: u32 = 5;

/// What a session keeps of the panels.
#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    /// The store's change sets, which feed the engine.
    changes: Option<Receiver<Shared>>,
    selections: Selections,
    /// The selected named selection: its support and its name.
    selected: Option<(SlotId, Text)>,
    /// The inverses of the accepted edits, newest last, and of the undone ones.
    undo: Vec<Vec<DocOp>>,
    redo: Vec<Vec<DocOp>>,
    /// What the engine recomputed for the last command that recomputed anything.
    recomputed: Option<String>,
    /// What the section shows, as the engine answered after the last command.
    shown: view::View,
    /// Why the panels could not be opened.
    note: Option<String>,
}

fn document(s: &State) -> Result<&Document, String> {
    s.store
        .as_ref()
        .map(ModelStore::document)
        .ok_or_else(|| view::NO_PANELS.to_string())
}

/// The placements with a support, from left to right: "Panel A", "Panel B", …
fn supports(doc: &Document) -> Vec<SlotId> {
    let mut out: Vec<(f64, SlotId)> = doc
        .placements
        .iter()
        .filter(|(_, p)| p.support.is_some())
        .map(|(slot, p)| (p.pose.metres()[0], *slot))
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    out.into_iter().map(|(_, slot)| slot).collect()
}

/// "Panel A" for the leftmost support, then "Panel B", …
fn support_name(doc: &Document, slot: SlotId) -> String {
    let at = supports(doc).iter().position(|s| *s == slot);
    match at.and_then(|i| u8::try_from(i).ok()).filter(|i| *i < 26) {
        Some(i) => format!("Panel {}", char::from(b'A' + i)),
        None => slot.to_string(),
    }
}

/// The text identity of a named selection: its support's id and its name (an API edge).
fn key(slot: SlotId, name: &str) -> String {
    format!("{slot}/{name}")
}

/// A length in metres to the millimetre, without trailing zeros.
fn number(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_string()
    } else {
        text.to_string()
    }
}

fn point(p: [f64; 3]) -> String {
    p.map(number).join(", ")
}

fn list(faces: &[u32]) -> String {
    faces
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Accepts `ops` as one edit.
fn accept(s: &mut State, ops: Vec<DocOp>) -> Result<(), String> {
    let store = s.store.as_mut().ok_or(view::NO_PANELS)?;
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

/// Keeps `store`, its change sets and an engine fed from its document.
fn attach(s: &mut State, mut store: ModelStore) {
    s.changes = Some(store.subscribe());
    s.selections = Selections::new();
    s.selections.feed_all(store.document());
    s.store = Some(store);
}

/// A new store of the two panels in `dir`, in place of the one there.
fn open_example(s: &mut State, dir: &Path) -> Result<String, String> {
    // The store there is closed first: it holds the folder's lock.
    *s = State::default();
    let opened = (|| {
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let (doc, _) = sel::panels();
        ModelStore::create_dir(dir, doc).map_err(|e| e.to_string())
    })();
    match opened {
        Ok(store) => {
            attach(s, store);
            Ok(view::READY.into())
        }
        Err(e) => {
            s.note = Some(e.clone());
            Err(e)
        }
    }
}

pub(super) fn run(s: &mut State, action: &view::Action, dir: &Path) -> Result<String, String> {
    let said = act(s, action, dir);
    refresh(s);
    said
}

fn act(s: &mut State, action: &view::Action, dir: &Path) -> Result<String, String> {
    match action {
        view::Action::Open => open_example(s, dir),
        view::Action::Reopen => {
            *s = State::default();
            if !dir.join("chunks").is_dir() {
                return Err(view::NOTHING_TO_REOPEN.into());
            }
            let (store, _) = ModelStore::open_dir(dir).map_err(|e| e.to_string())?;
            let doc = store.document();
            doc.validate().map_err(|e| e.to_string())?;
            let kept = doc
                .placements
                .values()
                .filter_map(|p| p.support.as_ref())
                .map(|support| support.named.len())
                .sum();
            attach(s, store);
            Ok(view::reopened(kept))
        }
        view::Action::Name { triangle, name } => {
            let triangle: usize = triangle
                .trim()
                .parse()
                .map_err(|_| view::NOT_A_TRIANGLE.to_string())?;
            let name = name.trim();
            if name.is_empty() {
                return Err(view::NO_NAME.into());
            }
            let doc = document(s)?;
            let panel = supports(doc).first().copied().ok_or(view::NO_PANELS)?;
            let op = sel::name_faces(doc, panel, name, &[triangle], Cardinality::One)?;
            let face = match &op {
                DocOp::Support { to: Some(to), .. } => {
                    to.named(name).and_then(|n| n.faces.first().copied())
                }
                _ => None,
            }
            .unwrap_or_default();
            record(s, vec![op])?;
            s.selected = Some((panel, Text::from(name)));
            Ok(view::named(name, triangle, face))
        }
        view::Action::Select { key: wanted } => {
            let doc = document(s)?;
            let found = supports(doc)
                .into_iter()
                .flat_map(|slot| {
                    doc.placements[&slot]
                        .support
                        .iter()
                        .flat_map(|support| support.named.iter())
                        .map(move |n| (slot, n.name.clone()))
                        .collect::<Vec<_>>()
                })
                .find(|(slot, name)| key(*slot, name) == **wanted)
                .ok_or(view::NO_SELECTION)?;
            s.selected = Some(found);
            Ok(view::EDITING.into())
        }
        view::Action::Reorder => {
            let doc = document(s)?;
            let panel = supports(doc).first().copied().ok_or(view::NO_PANELS)?;
            let op = sel::revise(doc, panel, SourceEdit::Reorder { by: REORDER_BY })?;
            record(s, vec![op])?;
            Ok(view::REORDERED.into())
        }
        view::Action::Split => {
            let (slot, name) = s.selected.clone().ok_or(view::SELECT_FIRST)?;
            let resolution = s
                .selections
                .resolve(slot, &name)
                .ok_or(view::NO_SELECTION)?;
            let face = resolution
                .resolved()
                .and_then(|faces| faces.iter().next())
                .ok_or(view::REPAIR_FIRST)?;
            let doc = document(s)?;
            let support = support_name(doc, slot);
            let op = sel::revise(doc, slot, SourceEdit::Split { face })?;
            record(s, vec![op])?;
            Ok(view::split(face, &support))
        }
        view::Action::Repair { face } => {
            let (slot, name) = s.selected.clone().ok_or(view::SELECT_FIRST)?;
            let doc = document(s)?;
            let op = sel::repair(doc, slot, &name, &[*face])?;
            record(s, vec![op])?;
            Ok(view::repaired(&name, *face))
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

/// What a resolution says in a row: "face 7 · triangle 9", "8 faces · 6, 8, …", "needs
/// repair: … (face 7)".
fn state_text(resolution: &Resolution, source: Option<&Source>) -> String {
    match &resolution.state {
        Resolved::Resolved(faces) => {
            let ids: Vec<u32> = faces.iter().collect();
            match ids.as_slice() {
                [only] => {
                    let triangle = source
                        .and_then(|s| s.triangle(*only))
                        .map_or_else(|| "none".to_string(), |t| t.to_string());
                    format!("face {only} · triangle {triangle}")
                }
                _ => format!("{} faces · {}", ids.len(), list(&ids)),
            }
        }
        Resolved::Unresolved { face, why, .. } => {
            format!("needs repair: {} (face {face})", why.says())
        }
    }
}

/// The selected named selection's details.
fn selected_view(
    doc: &Document,
    slot: SlotId,
    held: &NamedSelection,
    resolution: &Resolution,
    source: Option<&Source>,
) -> view::Selected {
    let support = support_name(doc, slot);
    let faces = match held.faces.as_slice() {
        [only] => format!("face {only}"),
        many => format!("faces {}", list(many)),
    };
    let cardinality = match held.cardinality {
        Cardinality::One => "one face",
        Cardinality::Many => "any number of faces",
    };
    let correspondence = resolution
        .faces
        .iter()
        .map(|(face, change)| format!("face {face}: {}", sel::change_name(*change)))
        .collect::<Vec<_>>()
        .join(", ");
    let revision = source.map_or(0, Source::revision);
    let state = match &resolution.state {
        Resolved::Resolved(_) => format!(
            "resolved at revision {revision}: {}",
            state_text(resolution, source)
        ),
        Resolved::Unresolved { why, .. } => {
            let kept = if *why == Why::SplitForOne || *why == Why::Ambiguous {
                " · kept as it was, never remapped"
            } else {
                " · kept as it was"
            };
            format!("{}{kept}", state_text(resolution, source))
        }
    };
    let local = held.last.metres();
    let last = match doc.frame(slot) {
        Ok(frame) => format!(
            "{} in {support} · {} in the root frame",
            point(local),
            point(frame.apply(local))
        ),
        Err(_) => format!("{} in {support}", point(local)),
    };
    view::Selected {
        name: held.name.clone(),
        support: support.clone().into(),
        stored: format!(
            "{faces} · {cardinality} · resolved at revision {}",
            held.revision
        )
        .into(),
        correspondence: correspondence.into(),
        state: state.into(),
        resolved: resolution.resolved().is_some(),
        last: last.into(),
        candidates: resolution
            .candidates()
            .iter()
            .enumerate()
            .map(|(i, face)| view::Candidate {
                face: *face,
                nearest: i == 0,
            })
            .collect(),
    }
}

/// Feeds the engine what the store accepted, asks it for every resolution, and keeps what the
/// section shows.
fn refresh(s: &mut State) {
    let note = s.note.as_deref().map(Arc::from);
    let Some(store) = s.store.as_ref() else {
        s.shown = view::View {
            note,
            ..view::View::default()
        };
        return;
    };
    let doc = store.document();
    if let Some(changes) = &s.changes {
        while let Ok(change) = changes.try_recv() {
            s.selections.follow(doc, &change);
        }
    }
    let all = s.selections.resolve_all();
    let log = s.selections.take_log();
    if !log.is_empty() {
        let ran: Vec<(SlotId, Text)> = log
            .iter()
            .filter_map(|e| match e.query {
                Query::Resolve(id) => s.selections.named(id).cloned(),
                Query::Source(_) => None,
            })
            .collect();
        let mut line = log
            .iter()
            .map(|e| {
                let what = match e.query {
                    Query::Source(slot) => format!("Source of {}", support_name(doc, slot)),
                    Query::Resolve(id) => s
                        .selections
                        .named(id)
                        .map(|(_, name)| name.to_string())
                        .unwrap_or_default(),
                };
                format!("{what} {}", sel::outcome_name(e.outcome))
            })
            .collect::<Vec<_>>()
            .join(" · ");
        let kept: Vec<&str> = all
            .iter()
            .filter(|(slot, name, _)| !ran.iter().any(|(r, n)| r == slot && n == name))
            .map(|(_, name, _)| &**name)
            .collect();
        if !kept.is_empty() {
            line.push_str(" · kept: ");
            line.push_str(&kept.join(", "));
        }
        s.recomputed = Some(format!("What recomputed: {line}"));
    }
    let mut sources = Vec::new();
    let mut rows = Vec::new();
    let mut selected = None;
    for slot in supports(doc) {
        let source = s.selections.source(slot);
        let support = support_name(doc, slot);
        if let Some(source) = &source {
            sources.push(view::Source {
                name: support.clone().into(),
                revision: source.revision(),
                faces: source.faces(),
            });
        }
        let held = doc.placements[&slot]
            .support
            .as_ref()
            .map(|support| support.named.as_slice())
            .unwrap_or_default();
        for n in held {
            let Some((_, _, r)) = all
                .iter()
                .find(|(sl, name, _)| *sl == slot && *name == n.name)
            else {
                continue;
            };
            let is_selected = s
                .selected
                .as_ref()
                .is_some_and(|(sl, name)| *sl == slot && *name == n.name);
            if is_selected {
                selected = Some(selected_view(doc, slot, n, r, source.as_deref()));
            }
            rows.push(view::Row {
                key: key(slot, &n.name).into(),
                name: n.name.clone(),
                support: support.clone().into(),
                selected: is_selected,
                state: state_text(r, source.as_deref()).into(),
            });
        }
    }
    // What the view asked of the sources is not this command's recomputation.
    s.selections.take_log();
    s.shown = view::View {
        store: Some(view::Store {
            supports: sources.len(),
            revision: store.revision().short().into(),
        }),
        sources,
        rows,
        selected,
        recomputed: s.recomputed.as_deref().map(Arc::from),
        can_undo: !s.undo.is_empty(),
        can_redo: !s.redo.is_empty(),
        note,
    };
}

pub(super) fn view(s: &State) -> view::View {
    s.shown.clone()
}

/// Whether the section's named selection on `slot` called `name` is kept in the store: for the
/// session's tests.
#[cfg(test)]
fn held<'a>(s: &'a State, slot: SlotId, name: &str) -> Option<&'a NamedSelection> {
    s.store
        .as_ref()?
        .document()
        .placements
        .get(&slot)?
        .support
        .as_ref()?
        .named(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::Pid;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lince-named-selection-{name}-{}-{}",
            std::process::id(),
            Pid::generate()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn row<'a>(v: &'a view::View, name: &str) -> &'a view::Row {
        v.rows
            .iter()
            .find(|r| &*r.name == name)
            .expect("a named selection")
    }

    /// Stage 013's completion check through the Program's part: a picked face named and kept by
    /// its stable id, the same selection after a harmless reorder (only panel A's source and its
    /// selections recompute), an ambiguous split kept unresolved with its last pose, a repair
    /// from it, undo, and a reopen from the store alone.
    #[test]
    fn a_named_face_outlasts_a_reorder_and_is_repaired_after_an_ambiguous_split() {
        let dir = scratch("check");
        let mut s = State::default();
        assert_eq!(
            run(&mut s, &view::Action::Reopen, &dir),
            Err(view::NOTHING_TO_REOPEN.to_string())
        );
        assert_eq!(
            run(&mut s, &view::Action::Open, &dir),
            Ok(view::READY.to_string())
        );
        let v = view(&s);
        assert_eq!(
            v.sources.iter().map(view::source_line).collect::<Vec<_>>(),
            [
                "Panel A source: revision 0 · 12 faces",
                "Panel B source: revision 0 · 12 faces"
            ]
        );
        assert_eq!(
            &*row(&v, sel::UPPER_BAND).state,
            "6 faces · 6, 7, 8, 9, 10, 11"
        );
        assert_eq!(&*row(&v, sel::BACK_FACE).state, "face 4 · triangle 4");

        let name = |triangle: &str, name: &str| view::Action::Name {
            triangle: triangle.into(),
            name: name.into(),
        };
        assert_eq!(
            run(&mut s, &name("twelve", "Handle face"), &dir),
            Err(view::NOT_A_TRIANGLE.to_string())
        );
        assert_eq!(
            run(&mut s, &name("7", " "), &dir),
            Err(view::NO_NAME.to_string())
        );
        assert_eq!(
            run(&mut s, &name("7", "Handle face"), &dir),
            Ok(view::named("Handle face", 7, 7))
        );
        let v = view(&s);
        assert_eq!(
            view::row_line(row(&v, "Handle face")),
            "Handle face on Panel A: face 7 · triangle 7"
        );
        let panel = supports(document(&s).expect("open"))[0];
        assert_eq!(
            held(&s, panel, "Handle face").map(|n| n.faces.clone()),
            Some(vec![7])
        );

        assert_eq!(
            run(&mut s, &view::Action::Reorder, &dir),
            Ok(view::REORDERED.to_string())
        );
        let v = view(&s);
        assert_eq!(
            view::row_line(row(&v, "Handle face")),
            "Handle face on Panel A: face 7 · triangle 9"
        );
        assert_eq!(
            v.recomputed.as_deref(),
            Some(
                "What recomputed: Source of Panel A ran · Handle face ran, unchanged · Upper band ran, unchanged · kept: Back face"
            )
        );
        let selected = v.selected.expect("selected");
        assert_eq!(
            &*selected.state,
            "resolved at revision 1: face 7 · triangle 9"
        );
        assert_eq!(&*selected.correspondence, "face 7: unchanged");

        assert_eq!(
            run(&mut s, &view::Action::Split, &dir),
            Ok(view::split(7, "Panel A"))
        );
        let v = view(&s);
        assert_eq!(
            view::row_line(row(&v, "Handle face")),
            "Handle face on Panel A: needs repair: ambiguous split: a one-face selection cannot choose among the pieces (face 7)"
        );
        assert_eq!(
            &*row(&v, sel::UPPER_BAND).state,
            "8 faces · 6, 8, 9, 10, 11, 12, 13, 14"
        );
        let selected = v.selected.expect("selected");
        assert_eq!(
            &*selected.last,
            "-0.467, 0.267, 0 in Panel A · -0.467, 1.267, -2 in the root frame"
        );
        assert_eq!(&*selected.correspondence, "face 7: split");
        assert_eq!(selected.candidates.first().map(|c| c.face), Some(12));
        assert_eq!(selected.candidates.len(), 3);
        assert!(!selected.resolved);
        assert_eq!(
            held(&s, panel, "Handle face").map(|n| (n.faces.clone(), n.revision)),
            Some((vec![7], 0)),
            "never remapped silently"
        );
        assert_eq!(
            run(&mut s, &view::Action::Split, &dir),
            Err(view::REPAIR_FIRST.to_string())
        );

        assert_eq!(
            run(&mut s, &view::Action::Repair { face: 12 }, &dir),
            Ok(view::repaired("Handle face", 12))
        );
        let v = view(&s);
        assert_eq!(
            view::row_line(row(&v, "Handle face")),
            "Handle face on Panel A: face 12 · triangle 9"
        );
        assert_eq!(
            &*v.selected.as_ref().expect("selected").last,
            "-0.422, 0.222, 0 in Panel A · -0.422, 1.222, -2 in the root frame"
        );
        assert_eq!(
            run(&mut s, &view::Action::Undo, &dir),
            Ok(view::UNDONE.to_string())
        );
        assert!(
            row(&view(&s), "Handle face")
                .state
                .starts_with("needs repair")
        );
        assert_eq!(
            run(&mut s, &view::Action::Redo, &dir),
            Ok(view::REDONE.to_string())
        );

        assert_eq!(
            run(&mut s, &view::Action::Reopen, &dir),
            Ok(view::reopened(3))
        );
        let v = view(&s);
        assert_eq!(
            view::row_line(row(&v, "Handle face")),
            "Handle face on Panel A: face 12 · triangle 9"
        );
        assert_eq!(v.sources[0].revision, 2);
        drop(s);
        std::fs::remove_dir_all(&dir).expect("removed");
    }
}
