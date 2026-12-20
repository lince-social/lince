//! Results that arrived after their inputs moved on (Ailuros Authoring, dependency tracking). A
//! superseded result is kept against its own inputs and never replaces the newer one; this module
//! is the one place every job's landing hands it over and the one "Inspect" action that shows it.
//!
//! - [`kept`]: a landing that got `Landed::Superseded` records the result for its project. The
//!   KiCad check calls it (`tools.rs`); the experiment's study and selected runs and the firmware
//!   build call it the same way.
//! - [`controls`]: `Inspect` shows `Session::inspect_result` of the last kept result: the files that
//!   moved since, the fields that changed, the stale results it consumed, the newer result and
//!   the exact input bytes the journal kept for that run.
//! - [`described`]: that text, for a builder.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::ObjectRef;
use lince_ailuros_project::session::Inspection;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, Shared};

/// The last superseded result of each project, and what `Inspect` last said about it.
#[derive(Default)]
struct Kept {
    results: RefCell<BTreeMap<ProjectId, ObjectRef>>,
    said: RefCell<BTreeMap<ProjectId, String>>,
}

impl Kept {
    fn of(w: &mut World) -> Rc<Kept> {
        if let Some(k) = w.ext::<Kept>() {
            return k;
        }
        let kept = Rc::new(Kept::default());
        w.set_ext(kept.clone());
        kept
    }
}

/// Records `result`, which landed superseded, as the one `Inspect` shows for `shared`'s project.
/// Call it from any landing that got `Landed::Superseded { result, .. }`.
pub(crate) fn kept(w: &mut World, shared: &Rc<Shared>, result: &ObjectRef) {
    let kept = Kept::of(w);
    kept.results
        .borrow_mut()
        .insert(shared.project.clone(), result.clone());
    kept.said.borrow_mut().remove(&shared.project);
    shared.changed(w);
}

/// One inspection in words: where the result ran, what moved since, the newer result, and the
/// input bytes it read.
pub(crate) fn described(i: &Inspection) -> String {
    let list = |items: Vec<String>| {
        if items.is_empty() {
            "none".to_owned()
        } else {
            items.join(", ")
        }
    };
    let e = &i.evidence;
    let inputs: Vec<String> = i
        .inputs
        .iter()
        .map(|(path, bytes)| format!("{path} ({} byte(s))", bytes.len()))
        .collect();
    format!(
        "{} · {} · ran at revision {} · draft generation {} · read {} file(s) · moved since: {} \
         · fields changed: {} · stale inputs: {} · newer result: {} · input bytes kept: {} · not \
         kept: {}",
        i.result,
        if i.current {
            "current"
        } else {
            "superseded, kept against its own inputs"
        },
        e.revision
            .as_ref()
            .map_or_else(|| "unsaved".to_owned(), |r| r.to_string()),
        e.generation,
        e.read.len(),
        list(i.moved.clone()),
        list(i.changed_fields.iter().map(ToString::to_string).collect()),
        list(i.stale_inputs.iter().map(ToString::to_string).collect()),
        i.newer
            .as_ref()
            .map_or_else(|| "none yet".to_owned(), ToString::to_string),
        list(inputs),
        list(i.missing.clone()),
    )
}

/// `Inspect` and what it showed, in `section`.
pub(crate) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let v = view.clone();
    look::button(w, row, "Inspect", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open or start a project before inspecting a result.");
        };
        let kept = Kept::of(w);
        let result = kept.results.borrow().get(&shared.project).cloned();
        let said = match result {
            None => {
                "Nothing to inspect: no result has arrived after its inputs changed.".to_owned()
            }
            Some(result) => match shared.session.borrow().inspect_result(&result) {
                Ok(inspection) => described(&inspection),
                Err(e) => format!("{result} cannot be inspected: {e}"),
            },
        };
        kept.said
            .borrow_mut()
            .insert(shared.project.clone(), said.clone());
        shared.changed(w);
        v.say(w, said);
    });
    let v = view.clone();
    look::status(w, section, "Superseded result", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let kept = Kept::of(w);
        let said = kept.said.borrow().get(&shared.project).cloned();
        let result = kept.results.borrow().get(&shared.project).cloned();
        Arc::from(match (said, result) {
            (Some(said), _) => said,
            (None, Some(result)) => format!("{result} arrived late · press Inspect"),
            (None, None) => "none · every result landed on current inputs".to_owned(),
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::jobs::JobKind;
    use lince_ailuros_project::session::Evidence;
    use lince_ailuros_project::{Generation, RevisionId};

    #[test]
    fn a_late_result_is_described_against_its_own_inputs_and_names_the_newer_one() {
        let project = ProjectId("p".into());
        let at = |path: &str| ObjectRef::source(&project, path).expect("a source");
        let sheet = "electronics/divider.kicad_sch";
        let (late, newer) = (at("experiments/late.json"), at("experiments/newer.json"));
        let mut inputs = BTreeMap::new();
        inputs.insert(sheet.to_owned(), b"(kicad_sch)".to_vec());
        let inspection = Inspection {
            result: late.clone(),
            evidence: Evidence {
                target: at("experiments/divider.json"),
                kind: JobKind::NativeDc,
                read: [(sheet.to_owned(), "abc".to_owned())].into_iter().collect(),
                fields: BTreeMap::new(),
                derived: BTreeMap::new(),
                consumes: Default::default(),
                settings: serde_json::json!({}),
                revision: Some(RevisionId("r7".into())),
                generation: Generation(3),
                sources: None,
            },
            current: false,
            newer: Some(newer.clone()),
            moved: vec![sheet.to_owned()],
            changed_fields: Vec::new(),
            stale_inputs: Vec::new(),
            inputs,
            missing: vec!["experiments/cache.bin".to_owned()],
        };
        let text = described(&inspection);
        for part in [
            "superseded, kept against its own inputs".to_owned(),
            "ran at revision r7 · draft generation 3 · read 1 file(s)".to_owned(),
            format!("moved since: {sheet}"),
            "fields changed: none".to_owned(),
            format!("newer result: {newer}"),
            format!("input bytes kept: {sheet} (11 byte(s))"),
            "not kept: experiments/cache.bin".to_owned(),
        ] {
            assert!(text.contains(&part), "{part} in {text}");
        }
        assert!(text.starts_with(&late.to_string()), "{text}");
        // A current result without a newer one, run on an unsaved draft.
        let current = Inspection {
            current: true,
            newer: None,
            moved: Vec::new(),
            evidence: Evidence {
                revision: None,
                ..inspection.evidence.clone()
            },
            ..inspection
        };
        let text = described(&current);
        assert!(text.contains(" · current · ran at revision unsaved"), "{text}");
        assert!(text.contains("moved since: none") && text.contains("newer result: none yet"));
    }
}
