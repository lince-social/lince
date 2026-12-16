//! The Showoff's specimen in flat and spatial views on the one store (stage 008; the workspace
//! components' `scene::views`): the Program's part.
//!
//! "Open the specimen" starts a new store in the Program's data directory holding
//! `lince_scene::doc::specimen`: a frame of nanometres with a point fixture one nanometre across
//! and two probes whose x coordinates, as typed, differ by 20 fm. A typed move and a change of
//! the specimen's unit (every child kept where it is, each typed coordinate converted exactly)
//! are each one edit accepted by the store through the same path as every other edit, and undone
//! by accepting its inverse as a new edit (D02.8).
//!
//! What the section reads is computed from the document each time: `lince_world`'s
//! `scale::inspect` builds the document's frame forest once and draws it in two views, an
//! orthographic and a perspective one, both rooted at the specimen's frame and taking their
//! render unit from it (D03.4), both reading the one instance list (D03.3). A pick goes through
//! a view's own projection to the drawn element under it and selects the occurrence — a
//! `SlotId` — it was drawn for. The selection and the unit lengths are shown in are the views'
//! own state: they are kept in a small file beside the store, never in the model, and found again
//! when the store is reopened (03.T07).

use std::path::{Path, PathBuf};

use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{
    self, Coordinate, DISPLAY_UNITS, Decimal, DocOp, Document, FrameUnit, POINT, Specimen,
};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_workspace::scene::views as view;
use lince_world::math::DVec3;
use lince_world::scale::inspect::{self, Inspection};
use lince_world::scale::unit::{length, trim};

use super::behavior::decimal;

/// The undo steps the specimen keeps.
const UNDO_STEPS: usize = 16;

/// What a session keeps of the specimen.
#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    /// The occurrence both views show selected.
    selected: Option<SlotId>,
    /// The display unit lengths are shown in: an index of [`DISPLAY_UNITS`].
    unit: usize,
    /// The inverses of the accepted edits, newest last, and of the undone ones.
    undo: Vec<Vec<DocOp>>,
    redo: Vec<Vec<DocOp>>,
    /// Why the specimen could not be opened.
    note: Option<String>,
}

fn document(s: &State) -> Result<&Document, String> {
    s.store
        .as_ref()
        .map(ModelStore::document)
        .ok_or_else(|| view::NO_SPECIMEN.to_string())
}

/// Accepts `ops` as one edit.
fn accept(s: &mut State, ops: Vec<DocOp>) -> Result<(), String> {
    let store = s.store.as_mut().ok_or(view::NO_SPECIMEN)?;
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

/// The views' own state, kept beside the store: `<store>.views`.
fn presentation(dir: &Path) -> PathBuf {
    dir.with_extension("views")
}

/// Writes the selection and the display unit beside the store (view state, not the model).
fn save_presentation(s: &State, dir: &Path) -> Result<(), String> {
    let mut text = String::new();
    if let Some(slot) = s.selected {
        text.push_str(&format!("selected {slot}\n"));
    }
    let unit = DISPLAY_UNITS.get(s.unit).map_or("nm", |(name, _)| *name);
    text.push_str(&format!("unit {unit}\n"));
    std::fs::write(presentation(dir), text).map_err(|e| e.to_string())
}

/// Reads the selection and the display unit kept beside the store, resolved in `doc`.
fn load_presentation(dir: &Path, doc: &Document) -> (Option<SlotId>, usize) {
    let Ok(text) = std::fs::read_to_string(presentation(dir)) else {
        return (None, 0);
    };
    let mut selected = None;
    let mut unit = 0;
    for line in text.lines() {
        if let Some(key) = line.strip_prefix("selected ") {
            selected = doc
                .placements
                .keys()
                .find(|slot| slot.to_string() == key)
                .copied();
        } else if let Some(name) = line.strip_prefix("unit ") {
            unit = DISPLAY_UNITS
                .iter()
                .position(|(n, _)| *n == name)
                .unwrap_or(0);
        }
    }
    (selected, unit)
}

/// The display unit shown, by name and unit.
fn display(s: &State) -> (&'static str, FrameUnit) {
    DISPLAY_UNITS
        .get(s.unit)
        .copied()
        .unwrap_or(DISPLAY_UNITS[0])
}

/// A placement's name: its definition's.
fn name(doc: &Document, slot: SlotId) -> String {
    doc.placements
        .get(&slot)
        .and_then(|p| doc.definitions.get(&p.definition))
        .map(|d| d.name.to_string())
        .unwrap_or_else(|| slot.to_string())
}

/// Both views of the specimen in `doc`.
fn seen(doc: &Document, ids: &Specimen) -> Inspection {
    inspect::inspect(doc, ids, &inspect::specimen_views(doc, ids, DVec3::ZERO))
}

/// A new store of the specimen in `dir`, in place of the one there.
pub(super) fn open_example(s: &mut State, dir: &Path) -> Result<String, String> {
    // The store there is closed first: it holds the folder's lock.
    *s = State::default();
    let opened = (|| {
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let views = presentation(dir);
        if views.exists() {
            std::fs::remove_file(&views).map_err(|e| e.to_string())?;
        }
        let (doc, _) = doc::specimen();
        ModelStore::create_dir(dir, doc).map_err(|e| e.to_string())
    })();
    match opened {
        Ok(store) => {
            s.store = Some(store);
            Ok(view::READY.into())
        }
        Err(e) => {
            s.note = Some(e.clone());
            Err(e)
        }
    }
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
            doc.validate().map_err(|e| e.to_string())?;
            let (selected, unit) = load_presentation(dir, doc);
            let said = view::reopened(selected.map(|slot| name(doc, slot)).as_deref());
            s.selected = selected;
            s.unit = unit;
            s.store = Some(store);
            Ok(said)
        }
        view::Action::PickAt {
            view: v,
            at,
            revision,
        } => {
            if !at.iter().all(|u| (0.0..=1.0).contains(u)) {
                return Err(view::NOTHING_PICKED.into());
            }
            let store = s.store.as_ref().ok_or(view::NO_SPECIMEN)?;
            if store.revision().short().as_str() != revision.as_ref() {
                return Err("The specimen changed. Pick it again.".into());
            }
            let doc = store.document();
            let ids = Specimen::find(doc).ok_or(view::NO_SPECIMEN)?;
            let seen = seen(doc, &ids);
            let picked = seen.pick_ray(*v, *at).ok_or(view::NOTHING_PICKED)?;
            let said = view::picked(&name(doc, picked), &seen.shots[*v].name);
            s.selected = Some(picked);
            save_presentation(s, dir)?;
            Ok(said)
        }
        view::Action::Pick { view: v, key } => {
            let doc = document(s)?;
            let ids = Specimen::find(doc).ok_or(view::NO_SPECIMEN)?;
            let slot = ids
                .occurrences()
                .into_iter()
                .find(|slot| slot.to_string() == **key)
                .ok_or(view::NO_OCCURRENCE)?;
            let seen = seen(doc, &ids);
            let shot = seen.shots.get(*v).ok_or(view::NO_VIEW)?;
            let at = seen.pixel_of(*v, slot).ok_or(view::NOT_DRAWN)?;
            let picked = seen.pick(*v, at).ok_or(view::NOTHING_PICKED)?;
            let said = view::picked(&name(doc, picked), &shot.name);
            s.selected = Some(picked);
            save_presentation(s, dir)?;
            Ok(said)
        }
        view::Action::Show { unit } => {
            let at = DISPLAY_UNITS
                .iter()
                .position(|(n, _)| *n == &**unit)
                .ok_or(view::NO_UNIT)?;
            document(s)?;
            s.unit = at;
            save_presentation(s, dir)?;
            Ok(view::shown_in(unit))
        }
        view::Action::Type { x } => {
            let doc = document(s)?;
            let slot = s.selected.ok_or(view::SELECT_FIRST)?;
            let from = doc
                .placements
                .get(&slot)
                .map(|p| p.pose)
                .ok_or(view::NO_OCCURRENCE)?;
            let typed = decimal(x).ok_or(view::NOT_A_NUMBER)?;
            let (_, unit) = display(s);
            let value = doc::convert(typed, unit, doc.pose_unit(slot)).ok_or(view::NOT_EXACT)?;
            let [_, y, z] = from.coordinates();
            let ops = vec![DocOp::Move {
                slot,
                from,
                to: from.moved_to([Coordinate::typed(value), y, z]),
            }];
            record(s, ops)?;
            Ok(view::TYPED.into())
        }
        view::Action::Reexpress { metres } => {
            let doc = document(s)?;
            let ids = Specimen::find(doc).ok_or(view::NO_SPECIMEN)?;
            let unit = FrameUnit::of(
                decimal(metres)
                    .filter(|d| d.mantissa > 0)
                    .ok_or(view::NOT_A_UNIT)?,
            );
            if !unit.valid() {
                return Err(view::NOT_A_UNIT.into());
            }
            let ops = doc::reexpress(doc, ids.specimen, unit).map_err(|e| e.to_string())?;
            record(s, ops)?;
            Ok(view::REEXPRESSED.into())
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

/// A coordinate in display unit `to`: its typed decimal converted exactly, else its binary value
/// scaled (not exact).
fn shown(c: &Coordinate, from: FrameUnit, to: FrameUnit) -> String {
    match c.typed.and_then(|d| doc::convert(d, from, to)) {
        Some(d) => d.to_string(),
        None => trim(c.metres * from.to_metres() / to.to_metres()),
    }
}

/// `a − b`, exactly.
fn difference(a: Decimal, b: Decimal) -> Option<Decimal> {
    let scale = a.scale.max(b.scale);
    let (a, b) = (a.rescale(scale)?, b.rescale(scale)?);
    Some(Decimal {
        mantissa: a.mantissa.checked_sub(b.mantissa)?,
        scale,
    })
}

/// "{x, y} px", a decimal each.
fn pixel(p: [f32; 2]) -> String {
    format!("({:.1}, {:.1}) px", p[0], p[1])
}

/// Each view's lines: its root and render unit, the point fixture as it draws it, and where it
/// draws the selection; then the one instance list both read.
fn view_lines(doc: &Document, seen: &Inspection, selected: Option<SlotId>) -> Vec<view::ViewLines> {
    let size = POINT.to_f64();
    let mut out: Vec<view::ViewLines> = seen
        .shots
        .iter()
        .enumerate()
        .map(|(i, shot)| {
            let mut lines = vec![format!(
                "{} in {}: render unit {}",
                shot.name,
                shot.root,
                shot.picture.unit.text()
            )];
            if let (Some(drawn), Some(error)) = (seen.point_drawn(i), seen.point_error(i)) {
                let verdict = if seen.point_true_size(i) {
                    "within"
                } else {
                    "not within"
                };
                lines.push(format!(
                    "{} draws Point fixture {} across, {verdict} a thousandth of its {} (off by at most {:.1e} m)",
                    shot.name,
                    length(drawn),
                    length(size),
                    error.max((drawn - size).abs()),
                ));
            }
            if let Some(slot) = selected {
                lines.push(match seen.pixel_of(i, slot) {
                    Some(p) => format!(
                        "{} draws the selection, {}, at {}",
                        shot.name,
                        name(doc, slot),
                        pixel(p)
                    ),
                    None => format!(
                        "{} does not draw the selection, {}",
                        shot.name,
                        name(doc, slot)
                    ),
                });
            }
            let picture = lince_world::scale::render::Layer::default().snapshot(
                &shot.picture, &seen.frames.frames, shot.lens,
                |key| selected.is_some_and(|slot| seen.occurrence(key) == Some(slot)),
            );
            lines.push(format!("Cell {} · near plane {}", length(64. * picture.metres_per_unit),
                length(picture.near as f64 * picture.metres_per_unit)));
            let selection_at = selected.and_then(|slot| {
                let pixel = seen.pixel_of(i, slot)?;
                let at = std::array::from_fn(|k| 0.5 + pixel[k] / picture.size[k] as f32);
                (at.iter().all(|v| (0.0..=1.0).contains(v)) && seen.pick_ray(i, at) == Some(slot))
                    .then_some(at)
            });
            view::ViewLines {
                picture,
                selection_at,
                name: shot.name.as_str().into(),
                lines: lines.into_iter().map(std::sync::Arc::from).collect(),
            }
        })
        .collect();
    let (common, same) = seen.shared(0, 1);
    if same
        && common > 0
        && let Some(last) = out.last_mut()
    {
        last.lines.push(
            format!(
                "Both views read one instance list: {common} entries the same bit for bit, each view with its own origin."
            )
            .into(),
        );
    }
    out
}

/// What the source keeps of each probe's x, in the unit shown, beside what four decimals show;
/// and the probes' difference, exactly.
fn source_lines(doc: &Document, ids: &Specimen, to: (&str, FrameUnit)) -> Vec<String> {
    let (unit_name, unit) = to;
    let mut exact = Vec::new();
    let mut lines = Vec::new();
    for probe in ids.probes {
        let Some(p) = doc.placements.get(&probe) else {
            continue;
        };
        let from = doc.pose_unit(probe);
        let [x, _, _] = p.pose.coordinates();
        let Some(value) = x.typed.and_then(|d| doc::convert(d, from, unit)) else {
            continue;
        };
        exact.push(value);
        lines.push(format!(
            "{} x in the source: {value} {unit_name} as typed; {} {unit_name} at four decimals",
            name(doc, probe),
            trim(x.metres * from.to_metres() / unit.to_metres()),
        ));
    }
    if let [a, b] = exact.as_slice()
        && let Some(d) = difference(*b, *a)
    {
        lines.push(format!(
            "{} and {} differ by {d} {unit_name} in the source.",
            name(doc, ids.probes[0]),
            name(doc, ids.probes[1]),
        ));
    }
    lines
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
    let into = |lines: Vec<String>| -> Vec<std::sync::Arc<str>> {
        lines.into_iter().map(std::sync::Arc::from).collect()
    };
    let units: Vec<std::sync::Arc<str>> = DISPLAY_UNITS
        .iter()
        .map(|(n, _)| std::sync::Arc::from(*n))
        .collect();
    let (unit_name, unit) = display(s);
    let Some(ids) = Specimen::find(doc) else {
        return view::View {
            store: Some(view::Store {
                placements: doc.placements.len(),
                revision: store.revision().short().into(),
            }),
            units,
            unit: unit_name.into(),
            note,
            ..view::View::default()
        };
    };
    let seen = seen(doc, &ids);
    let occurrences = ids
        .occurrences()
        .iter()
        .filter_map(|slot| {
            let p = doc.placements.get(slot)?;
            let from = doc.pose_unit(*slot);
            let [x, y, z] = p.pose.coordinates().map(|c| shown(&c, from, unit));
            let parent = p
                .parent
                .map_or_else(|| "the root".to_string(), |parent| name(doc, parent));
            Some(view::Occurrence {
                name: name(doc, *slot).into(),
                key: slot.to_string().into(),
                selected: s.selected == Some(*slot),
                line: format!(
                    "{} in {parent}: at ({x}, {y}, {z}) {unit_name}",
                    name(doc, *slot)
                )
                .into(),
                x: x.into(),
            })
        })
        .collect();
    let specimen_unit = doc
        .placements
        .get(&ids.specimen)
        .map(|p| p.frame_unit().metres.to_string())
        .unwrap_or_default();
    view::View {
        store: Some(view::Store {
            placements: doc.placements.len(),
            revision: store.revision().short().into(),
        }),
        views: view_lines(doc, &seen, s.selected),
        occurrences,
        units,
        unit: unit_name.into(),
        source: into(source_lines(doc, &ids, (unit_name, unit))),
        specimen_unit: specimen_unit.into(),
        can_undo: !s.undo.is_empty(),
        can_redo: !s.redo.is_empty(),
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::Pid;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lince-views-{name}-{}-{}",
            std::process::id(),
            Pid::generate()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn has(lines: &[std::sync::Arc<str>], text: &str) -> bool {
        lines.iter().any(|l| l.contains(text))
    }

    fn all_lines(v: &view::View) -> Vec<std::sync::Arc<str>> {
        v.views.iter().flat_map(|x| x.lines.clone()).collect()
    }

    fn key_of(v: &view::View, name: &str) -> std::sync::Arc<str> {
        v.occurrences
            .iter()
            .find(|o| &*o.name == name)
            .map(|o| o.key.clone())
            .expect("listed")
    }

    /// Stage 008's showcase through the Program's part: both views draw the point fixture at its
    /// true size with the specimen's render unit; picking Probe B in either view selects it in
    /// both; the probes stay distinct in the source in every display unit, through a typed edit,
    /// a unit change and their undo; reopening finds the selection and the display unit.
    #[test]
    fn the_specimen_keeps_its_selection_and_its_exact_values_through_views_edits_and_a_reopen() {
        let dir = scratch("specimen");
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
        assert_eq!(v.occurrences.len(), 3);
        let lines = all_lines(&v);
        assert!(has(
            &lines,
            "Orthographic view in Specimen: render unit 1 nm (1,000,000,000 per metre), GPU cell 64 nm, near plane 0.5 nm"
        ));
        assert!(has(
            &lines,
            "Perspective view in Specimen: render unit 1 nm"
        ));
        assert!(has(
            &lines,
            "Orthographic view draws Point fixture 1 nm across, within a thousandth of its 1 nm"
        ));
        assert!(has(
            &lines,
            "Perspective view draws Point fixture 1 nm across, within a thousandth of its 1 nm"
        ));
        assert!(has(
            &lines,
            "Both views read one instance list: 3 entries the same bit for bit"
        ));
        assert!(has(
            &v.source,
            "Probe A x in the source: 0.4 nm as typed; 0.4 nm at four decimals"
        ));
        assert!(has(
            &v.source,
            "Probe B x in the source: 0.40002 nm as typed; 0.4 nm at four decimals"
        ));
        assert!(has(
            &v.source,
            "Probe A and Probe B differ by 0.00002 nm in the source."
        ));

        // Pick Probe B in the orthographic view, then in the perspective view: the same.
        let b = key_of(&v, "Probe B");
        for (i, said) in [
            "Picked Probe B in the orthographic view.",
            "Picked Probe B in the perspective view.",
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(
                run(
                    &mut s,
                    &view::Action::Pick {
                        view: i,
                        key: b.clone()
                    },
                    &dir
                ),
                Ok(said.to_string())
            );
            let v = view(&s);
            assert!(
                v.occurrences
                    .iter()
                    .any(|o| o.selected && &*o.name == "Probe B")
            );
            let lines = all_lines(&v);
            assert!(has(
                &lines,
                "Orthographic view draws the selection, Probe B, at"
            ));
            assert!(has(
                &lines,
                "Perspective view draws the selection, Probe B, at"
            ));
        }

        // Shown in picometres, exactly.
        assert_eq!(
            run(&mut s, &view::Action::Show { unit: "pm".into() }, &dir),
            Ok(view::shown_in("pm"))
        );
        let v = view(&s);
        assert!(has(
            &v.source,
            "Probe B x in the source: 400.02 pm as typed"
        ));
        assert!(has(&v.source, "differ by 0.02 pm in the source."));
        let x = v
            .occurrences
            .iter()
            .find(|o| o.selected)
            .map(|o| o.x.clone())
            .expect("selected");
        assert_eq!(&*x, "400.02");

        // A typed move of 10 fm, then a unit change of the specimen: still distinct and exact.
        assert_eq!(
            run(&mut s, &view::Action::Type { x: "400.03".into() }, &dir),
            Ok(view::TYPED.to_string())
        );
        assert!(has(&view(&s).source, "differ by 0.03 pm in the source."));
        assert_eq!(
            run(
                &mut s,
                &view::Action::Reexpress {
                    metres: "0.000000000001".into()
                },
                &dir
            ),
            Ok(view::REEXPRESSED.to_string())
        );
        let v = view(&s);
        assert!(has(
            &all_lines(&v),
            "Orthographic view in Specimen: render unit 0.001 nm"
        ));
        assert!(has(
            &all_lines(&v),
            "Perspective view draws Point fixture 1 nm across, within a thousandth"
        ));
        assert!(has(
            &v.source,
            "Probe B x in the source: 400.03 pm as typed"
        ));
        assert_eq!(
            run(
                &mut s,
                &view::Action::Reexpress {
                    metres: "0.000000003".into()
                },
                &dir
            )
            .map_err(|e| e.contains("no exact decimal")),
            Err(true)
        );
        assert_eq!(
            run(&mut s, &view::Action::Undo, &dir),
            Ok(view::UNDONE.to_string())
        );
        assert_eq!(
            run(&mut s, &view::Action::Undo, &dir),
            Ok(view::UNDONE.to_string())
        );
        let v = view(&s);
        assert!(has(
            &v.source,
            "Probe B x in the source: 400.02 pm as typed"
        ));
        assert!(has(
            &all_lines(&v),
            "Orthographic view in Specimen: render unit 1 nm"
        ));

        // Reopened: only the store and the views' own file are read.
        assert_eq!(
            run(&mut s, &view::Action::Reopen, &dir),
            Ok(view::reopened(Some("Probe B")))
        );
        let v = view(&s);
        assert_eq!(&*v.unit, "pm");
        assert!(
            v.occurrences
                .iter()
                .any(|o| o.selected && &*o.name == "Probe B")
        );
        assert!(has(&v.source, "differ by 0.02 pm in the source."));
        assert!(has(
            &all_lines(&v),
            "Perspective view draws the selection, Probe B, at"
        ));
        drop(s);
        std::fs::remove_dir_all(&dir).expect("removed");
        std::fs::remove_file(presentation(&dir)).expect("removed");
    }
}
