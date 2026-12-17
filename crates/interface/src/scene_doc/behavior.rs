//! The Showoff's sensor devices on the one store (stage 006; the workspace components'
//! `scene::behavior`): the Program's part.
//!
//! "Open the sensor devices" starts a new store in the Program's data directory holding
//! `lince_scene::doc::sensor_devices`: the presence sensor of fixture B42, published by a library
//! document with its two inert behavior models, placed twice, each occurrence selecting another
//! model. Choosing a model or applying parameters is one `DocOp::Select` of the selected
//! occurrence, accepted by the store through the same edit path as every other edit; its
//! inverse, known from its ops, is kept for undo and applied as a new edit (D02.8). "Reopen the
//! sensor devices offline" opens the store again and reads nothing else: the library is not
//! here, and every selection, revision and provenance comes back from the store. "Update the
//! source of the selected model" brings a newer revision of the model as the source would
//! publish it: the selection stays on the revision it chose and reads stale.
//!
//! Nothing here runs a model: there is no evaluator to start.
//!
//! **Required parameters are outside this view.** A model may take a parameter with no default
//! (Ailuros Behavior: "a required input with no default. Keep a missing value unresolved"), and
//! `BehaviorModel::defaults` gives only the parameters that have one. Choosing such a model
//! here is refused by the document, naming the parameters it still needs, and no value is
//! invented to get past it; "Apply parameters" edits an existing selection and so cannot supply
//! one first. Authoring a value for a required parameter belongs to the project library editor,
//! which asks for it before the selection is made. The B42 fixture gives every parameter a
//! default, so this boundary never blocks the Showoff's own devices.

use std::path::Path;

use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{
    self, Behavior, DefinitionKind, Direction, DocOp, Document, Occurrence, Provenance, Status,
};
use lince_scene::ids::RevisionId;
use lince_scene::model::Text;
use lince_workspace::scene::behavior as view;

/// The undo steps the devices keep.
const UNDO_STEPS: usize = 16;

/// What a session keeps of the sensor devices.
#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    selected: Option<Occurrence>,
    /// The inverses of the accepted edits, newest last, and of the undone ones.
    undo: Vec<Vec<DocOp>>,
    redo: Vec<Vec<DocOp>>,
    /// Why the devices could not be opened.
    note: Option<String>,
}

fn document(s: &State) -> Result<&Document, String> {
    s.store
        .as_ref()
        .map(ModelStore::document)
        .ok_or_else(|| view::NO_DEVICES.to_string())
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

/// Every occurrence of a device in the document, placement by placement, depth first.
fn devices(doc: &Document) -> Vec<Occurrence> {
    doc.placements
        .keys()
        .filter_map(|slot| doc.occurrences(*slot).ok())
        .flatten()
        .filter(|o| {
            doc.shown(o)
                .and_then(|d| doc.definitions.get(&d))
                .is_some_and(|d| d.interface().is_some())
        })
        .collect()
}

/// A decimal as typed: an optional minus, digits, and at most one point.
pub(super) fn decimal(text: &str) -> Option<doc::Decimal> {
    let text = text.trim();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    if !whole
        .chars()
        .chain(fraction.chars())
        .all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let scale = u8::try_from(fraction.len())
        .ok()
        .filter(|s| *s <= doc::MAX_SCALE)?;
    let mut mantissa: i128 = 0;
    for b in whole.bytes().chain(fraction.bytes()) {
        mantissa = mantissa
            .checked_mul(10)?
            .checked_add(i128::from(b - b'0'))?;
    }
    Some(doc::Decimal {
        mantissa: if negative { -mantissa } else { mantissa },
        scale,
    })
}

/// Accepts `ops` as one edit.
fn accept(s: &mut State, ops: Vec<DocOp>) -> Result<(), String> {
    let store = s.store.as_mut().ok_or(view::NO_DEVICES)?;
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

/// The selected occurrence selects `to`, as one user edit, after the document's own check.
fn select(s: &mut State, to: Behavior) -> Result<(), String> {
    let doc = document(s)?;
    let o = s.selected.clone().ok_or(view::SELECT_FIRST)?;
    doc.selectable(&o, &to).map_err(|e| e.to_string())?;
    let ops = vec![DocOp::Select {
        slot: o.placement,
        path: o.path.clone(),
        from: doc.behavior(&o).cloned(),
        to: Some(to),
    }];
    record(s, ops)
}

/// A new store of the sensor devices in `dir`, in place of the one there.
pub(super) fn open_example(s: &mut State, dir: &Path) -> Result<String, String> {
    // The store there is closed first: it holds the folder's lock.
    *s = State::default();
    let opened = (|| {
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let (doc, ids) = doc::sensor_devices();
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
            let found = devices(doc);
            let kept = found.iter().filter(|o| doc.behavior(o).is_some()).count();
            s.selected = found.first().cloned();
            s.store = Some(store);
            Ok(view::reopened(kept))
        }
        view::Action::Select { key: wanted } => {
            let doc = document(s)?;
            let found = devices(doc)
                .into_iter()
                .find(|o| key(o) == **wanted)
                .ok_or(view::NO_OCCURRENCE)?;
            s.selected = Some(found);
            Ok(view::EDITING.into())
        }
        view::Action::Choose { revision } => {
            let doc = document(s)?;
            let o = s.selected.clone().ok_or(view::SELECT_FIRST)?;
            let device = doc.shown(&o).ok_or(view::NO_OCCURRENCE)?;
            let (key, definition) = doc
                .models(device)
                .into_iter()
                .find(|r| r.to_string() == **revision)
                .and_then(|r| Some((r, doc.definitions.get(&r)?)))
                .ok_or(view::NO_MODEL)?;
            let model = definition.behavior_model().ok_or(view::NO_MODEL)?;
            let to = Behavior {
                model: definition.part,
                revision: key,
                parameters: model.defaults(),
            };
            select(s, to)?;
            Ok(view::CHOSEN.into())
        }
        view::Action::Parameters { values } => {
            let doc = document(s)?;
            let o = s.selected.clone().ok_or(view::SELECT_FIRST)?;
            let mut to = doc.behavior(&o).cloned().ok_or(view::NO_MODEL)?;
            if values.len() != to.parameters.len() {
                return Err(view::NOT_A_VALUE.into());
            }
            for (p, text) in to.parameters.iter_mut().zip(values) {
                p.value = decimal(text).ok_or(view::NOT_A_VALUE)?;
            }
            select(s, to)?;
            Ok(view::APPLIED.into())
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
        view::Action::UpdateSource => {
            let doc = document(s)?;
            let o = s.selected.clone().ok_or(view::SELECT_FIRST)?;
            let selected = doc.behavior(&o).ok_or(view::NO_MODEL)?;
            let newest = doc.newest(selected.model).ok_or(view::NO_MODEL)?;
            let mut definition = doc
                .definitions
                .get(&newest)
                .cloned()
                .ok_or(view::NO_MODEL)?;
            if let DefinitionKind::Behavior(model) = &mut definition.kind {
                model.version += 1;
            }
            // The source's publication, not the user's edit: it has no undo step.
            accept(
                s,
                vec![DocOp::Define {
                    key: RevisionId::generate(),
                    definition,
                }],
            )?;
            Ok(view::UPDATED.into())
        }
    }
}

/// The name of an occurrence: its placement's definition's name and ordinal, then the names of
/// the slots below it: "Presence sensor 1".
fn name(doc: &Document, o: &Occurrence) -> String {
    let Some((index, top)) = doc
        .placements
        .iter()
        .enumerate()
        .find(|(_, (slot, _))| **slot == o.placement)
        .map(|(i, (_, p))| (i, p))
    else {
        return key(o);
    };
    let named = |key: &RevisionId| {
        doc.definitions
            .get(key)
            .map(|d| d.name.to_string())
            .unwrap_or_default()
    };
    let mut out = format!("{} {}", named(&top.definition), index + 1);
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
        out.push_str(" / ");
        out.push_str(&named(&held.definition));
    }
    out
}

fn provenance(p: Provenance) -> &'static str {
    match p {
        Provenance::Authored => "authored specification",
        Provenance::Imported => "imported data",
        Provenance::Calibrated => "empirical calibration",
        Provenance::Reduced => "analytical reduction",
        Provenance::Derived => "numerical derivation",
    }
}

fn selected_view(doc: &Document, o: &Occurrence) -> Option<view::Selected> {
    let device_key = doc.shown(o)?;
    let device = doc.definitions.get(&device_key)?;
    let interface = device.interface()?;
    let ports: Vec<String> = interface
        .ports
        .iter()
        .map(|p| {
            let way = match p.direction {
                Direction::Input => "input",
                Direction::Output => "output",
            };
            format!("{} ({way}, {})", p.name, p.signal)
        })
        .collect();
    let chosen = doc.behavior(o);
    let held = chosen.and_then(|b| Some((b, doc.definitions.get(&b.revision)?)));
    let model = held.and_then(|(_, d)| d.behavior_model());
    let status = match doc.behavior_status(o) {
        Status::Unselected => "no model selected".to_string(),
        Status::Current => "current".to_string(),
        Status::Stale { newer } => {
            let (version, name) = doc
                .definitions
                .get(&newer)
                .and_then(|d| Some((d.behavior_model()?.version, d.name.to_string())))
                .unwrap_or_default();
            format!("stale: version {version} of {name} came from the source")
        }
    };
    let choices = doc
        .models(device_key)
        .into_iter()
        .filter_map(|r| {
            let d = doc.definitions.get(&r)?;
            let m = d.behavior_model()?;
            let candidate = Behavior {
                model: d.part,
                revision: r,
                parameters: m.defaults(),
            };
            Some(view::Choice {
                name: d.name.clone(),
                revision: r.to_string().into(),
                version: m.version,
                selected: chosen.is_some_and(|b| b.revision == r),
                refused: doc
                    .selectable(o, &candidate)
                    .err()
                    .map(|e| e.to_string().into()),
            })
        })
        .collect();
    let parameters = match (chosen, model) {
        (Some(b), Some(m)) => b
            .parameters
            .iter()
            .filter_map(|p| {
                let spec = m.parameter(&p.name)?;
                Some(view::Parameter {
                    name: p.name.clone(),
                    unit: spec.unit.clone(),
                    value: p.value.to_string().into(),
                    range: format!("{} to {}", spec.min, spec.max).into(),
                })
            })
            .collect(),
        _ => Vec::new(),
    };
    let source = |d: &doc::Definition| match d.source {
        Some(id) => format!("library document {id}"),
        None => "this document".to_string(),
    };
    Some(view::Selected {
        name: name(doc, o).into(),
        key: key(o).into(),
        device: device.name.clone(),
        interface: format!("revision {}: {}", interface.revision, ports.join(", ")).into(),
        model: held.map(|(_, d)| d.name.clone()),
        revision: match (held, model) {
            (Some((b, _)), Some(m)) => format!("version {} · {}", m.version, b.revision).into(),
            _ => "".into(),
        },
        source: held.map(|(_, d)| source(d)).unwrap_or_default().into(),
        provenance: model.map(|m| provenance(m.provenance)).unwrap_or("").into(),
        evaluator: model
            .map(|m| m.evaluator.clone())
            .unwrap_or_else(|| "".into()),
        status: status.into(),
        choices,
        parameters,
    })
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
    let rows = devices(doc)
        .iter()
        .map(|o| view::Row {
            name: name(doc, o).into(),
            key: key(o).into(),
            selected: s.selected.as_ref() == Some(o),
            model: doc
                .behavior(o)
                .and_then(|b| doc.definitions.get(&b.revision))
                .map(|d| d.name.clone())
                .unwrap_or_else(|| "".into()),
        })
        .collect();
    view::View {
        store: Some(view::Store {
            placements: doc.placements.len(),
            revision: store.revision().short().into(),
        }),
        rows,
        selected: s.selected.as_ref().and_then(|o| selected_view(doc, o)),
        can_undo: !s.undo.is_empty(),
        can_redo: !s.redo.is_empty(),
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::Pid;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lince-behavior-{name}-{}-{}",
            std::process::id(),
            Pid::generate()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn choice<'a>(v: &'a view::View, name: &str) -> &'a view::Choice {
        v.selected
            .as_ref()
            .and_then(|s| s.choices.iter().find(|c| &*c.name == name))
            .expect("a choice")
    }

    fn range(v: &view::View) -> String {
        v.selected
            .as_ref()
            .and_then(|s| s.parameters.iter().find(|p| &*p.name == "range"))
            .map(|p| p.value.to_string())
            .expect("a range")
    }

    /// Stage 006's completion check through the Program's part: switch the selected model,
    /// undo, edit one binding, reopen offline; updating the source marks the selection stale.
    #[test]
    fn one_occurrence_switches_its_model_undoes_and_reopens_offline() {
        let dir = scratch("switch");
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
            v.rows
                .iter()
                .map(|r| (&*r.name, &*r.model))
                .collect::<Vec<_>>(),
            [
                ("Presence sensor 1", "Presence in volume"),
                ("Presence sensor 2", "Timed trigger"),
            ]
        );
        assert!(choice(&v, "Presence in volume").selected);
        assert_eq!(range(&v), "2.5");
        let timed = choice(&v, "Timed trigger").revision.clone();
        assert_eq!(
            run(&mut s, &view::Action::Choose { revision: timed }, &dir),
            Ok(view::CHOSEN.to_string())
        );
        let v = view(&s);
        assert_eq!(&*v.rows[0].model, "Timed trigger");
        assert_eq!(&*v.rows[1].model, "Timed trigger");
        assert_eq!(
            run(&mut s, &view::Action::Undo, &dir),
            Ok(view::UNDONE.to_string())
        );
        assert_eq!(&*view(&s).rows[0].model, "Presence in volume");

        assert_eq!(
            run(
                &mut s,
                &view::Action::Parameters {
                    values: vec!["120".into(), "4".into()]
                },
                &dir
            ),
            Ok(view::APPLIED.to_string())
        );
        assert_eq!(range(&view(&s)), "4");
        assert_eq!(
            run(
                &mut s,
                &view::Action::Parameters {
                    values: vec!["120".into(), "11".into()]
                },
                &dir
            ),
            Err("a parameter is within its model's range".to_string())
        );
        assert_eq!(
            run(
                &mut s,
                &view::Action::Parameters {
                    values: vec!["wide".into(), "4".into()]
                },
                &dir
            ),
            Err(view::NOT_A_VALUE.to_string())
        );
        let second = view(&s).rows[1].key.clone();
        run(&mut s, &view::Action::Select { key: second }, &dir).expect("selected");
        assert_eq!(
            range(&view(&s)),
            "2.5",
            "the other occurrence keeps its own"
        );

        assert_eq!(
            run(&mut s, &view::Action::Reopen, &dir),
            Ok(view::reopened(2))
        );
        let v = view(&s);
        assert!(v.rows[0].selected);
        assert_eq!(range(&v), "4");
        let selected = v.selected.expect("selected");
        assert_eq!(&*selected.status, "current");
        assert_eq!(&*selected.provenance, "authored specification");
        assert!(selected.source.starts_with("library document "));
        assert!(selected.interface.starts_with("revision 1: supply (input"));

        assert_eq!(
            run(&mut s, &view::Action::UpdateSource, &dir),
            Ok(view::UPDATED.to_string())
        );
        let v = view(&s);
        assert_eq!(
            &*v.selected.as_ref().expect("selected").status,
            "stale: version 2 of Presence in volume came from the source"
        );
        assert_eq!(range(&v), "4", "the selection is kept");
        let newer = choice(&v, "Presence in volume");
        assert!(!newer.selected);
        assert_eq!(newer.version, 2);
        let newer = newer.revision.clone();
        run(&mut s, &view::Action::Choose { revision: newer }, &dir).expect("chosen");
        assert_eq!(&*view(&s).selected.expect("selected").status, "current");
        drop(s);
        std::fs::remove_dir_all(&dir).expect("removed");
    }
}
