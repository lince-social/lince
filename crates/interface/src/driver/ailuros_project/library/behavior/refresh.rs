//! A published revision is a candidate until the builder chooses where to
//! use it. Never replace a shared file or rewrite a corrected footprint.
use crate::driver::{
    ailuros_project::{Castle, studies::records},
    experiment::view::live,
};
use lince_ailuros_project::{
    Generation, ProjectId,
    objects::ObjectRef,
    session::{Edit, Session},
    sources::ModelSelection,
};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use lince_mixed_signal::behavior;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
struct Review {
    project: ProjectId,
    at: Generation,
    old: ModelSelection,
    new: ModelSelection,
    generated: Vec<String>,
    verdicts: Vec<ObjectRef>,
    detail: String,
}

fn describe(list: impl IntoIterator<Item = String>) -> String {
    let all = list.into_iter().collect::<Vec<_>>();
    if all.is_empty() {
        "none".into()
    } else {
        all.join(", ")
    }
}

fn review(s: &Session, occurrence: &str, file: &str) -> Result<Review, String> {
    let (_, all) = live::selections(s)?;
    let old = all
        .iter()
        .find(|sel| sel.occurrence == occurrence)
        .ok_or("Choose one occurrence from Placed models.")?
        .clone();
    let base = live::definition(s, &old)?;
    if !file.starts_with("experiments/") || file == old.file {
        return Err("Choose a separately published revision under experiments/.".into());
    }
    let source = s.require_current(file)?;
    if source.role != lince_ailuros_package::manifest::Role::Source {
        return Err("Publish the behavior as a project source first.".into());
    }
    let d = behavior::parse(&source.bytes).map_err(|e| format!("{file} · {e}"))?;
    if d.id != base.id || d.revision == base.revision {
        return Err(format!(
            "Choose a new revision of {}. This placement uses {}.",
            base.id, base.revision
        ));
    }
    if d.interface != base.interface
        || d.ports != base.ports
        || d.evaluator != base.evaluator
        || d.analyses != base.analyses
        || d.parameters != base.parameters
        || d.controls != base.controls
        || d.trigger != base.trigger
    {
        return Err("The interface, inputs or evaluator changed. Review the component and its pin map first.".into());
    }
    let mut new = old.clone();
    new.model_revision = d.revision.clone();
    new.file = file.into();
    new.digest = source.digest.clone();
    if all.iter().any(|other| {
        other.model == new.model
            && other.model_revision == new.model_revision
            && other.digest != new.digest
    }) {
        return Err(
            "That model revision already identifies different bytes. Publish a distinct revision."
                .into(),
        );
    }
    let reference = live::review_selection(s, &new, d.clone())?;
    let (generated, verdicts) = s.model_impact(&new).map_err(|e| e.to_string())?;
    let retained = describe(
        all.iter()
            .filter(|sel| sel.model == old.model && sel.occurrence != old.occurrence)
            .map(|sel| format!("{} · {}", sel.occurrence, sel.model_revision)),
    );
    let tables = describe(d.tables.iter().map(|(name, t)| {
        format!(
            "{name} · {} to {} · {:?}",
            t.input_unit, t.output_unit, t.points
        )
    }));
    let detail = format!(
        "{reference} · {occurrence} · {} · {} revision {} → {} revision {}\n\
         Keep the local package and pin map · other placements unchanged · {retained}\n\
         Tables · {tables}\nLimits · {:?} → {:?}\nOrigin · {} · {} · reuse terms {}\n\
         Recompute · {}\nReview verdicts · {}\nDigest · {} → {}",
        new.variant,
        old.file,
        old.model_revision,
        new.file,
        new.model_revision,
        base.limits,
        d.limits,
        d.provenance.origin,
        d.provenance.validation,
        d.provenance.reuse_terms.as_deref().unwrap_or("undeclared"),
        describe(generated.iter().cloned()),
        describe(verdicts.iter().map(ObjectRef::to_text)),
        old.digest,
        new.digest,
    );
    Ok(Review {
        project: s.project().clone(),
        at: s.generation(),
        old,
        new,
        generated,
        verdicts,
        detail,
    })
}

impl Review {
    fn adopt(self, s: &mut Session, occurrence: &str, file: &str) -> Result<String, String> {
        if self != review(s, occurrence, file)? {
            return Err(
                "The revision, placement or its impact changed. Preview the update again.".into(),
            );
        }
        let edit = Edit::Model {
            occurrence: occurrence.into(),
            selection: self.new,
        };
        let p = s.preview(&edit).map_err(|e| e.to_string())?;
        if !p.is_clean() {
            return Err(format!(
                "Resolve the model conflicts first · {:?}",
                p.conflicts
            ));
        }
        s.apply(p).map_err(|e| e.to_string())?;
        Ok(format!(
            "Applied to {occurrence} only. Recompute · {}",
            describe(self.generated)
        ))
    }
}

pub(crate) fn controls(w: &mut World, host: NodeIdx, v: &Rc<Castle>) {
    records::section(w, host, v, "Review a model revision", |w, body, v| {
        records::show(w, body, v, "Placed models", |_, s| {
            let (_, all) = live::selections(s)?;
            Ok(describe(all.into_iter().map(|sel| {
                format!(
                    "{} · {} · {} · revision {}",
                    sel.occurrence, sel.variant, sel.file, sel.model_revision
                )
            })))
        });
        let fields = records::fields(
            w,
            body,
            [
                ("Placement to update", "", 180.),
                ("Published model file", "experiments/", 290.),
            ],
        );
        let pending = w.signal(None::<Review>);
        let row = look::wrap_row(w, body);
        records::action(w, row, v, "Preview model update", move |w, s| {
            w.set(pending, None);
            let [which, file] = records::values(w, fields);
            let check = review(s, &which, &file)?;
            w.set(pending, Some(check));
            Ok("Review the affected studies, source and reuse terms before adopting.".into())
        });
        records::action(w, row, v, "Reject model update", move |w, _| {
            w.set(pending, None);
            Ok("Kept the current placement and model.".into())
        });
        records::action(w, row, v, "Adopt model update", move |w, s| {
            let [which, file] = records::values(w, fields);
            let check = w.get(pending).ok_or("Preview a model update first.")?;
            w.set(pending, None);
            check.adopt(s, &which, &file)
        });
        records::show(w, body, v, "Model update impact", move |w, s| {
            let Some(check) = w.get(pending) else {
                return Ok("No pending changes.".into());
            };
            if &check.project != s.project() || check.at != s.generation() {
                return Err("The project changed. Preview again.".into());
            }
            Ok(check.detail)
        });
    });
}

#[cfg(test)]
mod tests {
    use super::super::{Family, author, link, read_back};
    use super::*;
    use crate::driver::{
        ailuros_project::{bench::samples, sheet},
        experiment::{
            Which,
            selected::{Sheet, Terminal},
        },
    };
    use lince_ailuros_project::bindings::Binding;
    use lince_ecad::kicad::component::LibraryFiles;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn apply(s: &mut Session, e: Edit) {
        let p = s.preview(&e).unwrap();
        s.apply(p).unwrap();
    }

    fn read(s: &Session, reference: &str) -> f64 {
        let mut live = live::Live::build(
            s,
            Which::AsDrawn,
            &BTreeMap::from([(live::SUPPLY_V.into(), 5.)]),
        )
        .unwrap();
        let (path, symbol) = Sheet::of(s)
            .unwrap()
            .hierarchy
            .by_reference(reference)
            .remove(0);
        live.observe(
            Terminal {
                path,
                symbol,
                pin: "2".into(),
            },
            None,
        )
        .unwrap();
        live.meter().unwrap().unwrap()
    }

    #[test]
    fn family_update() {
        let (mut s, mut ids) = samples::blank_divider();
        let base = author(Family::Potentiometer, "10 kΩ", behavior::EVALUATORS[0]).unwrap();
        apply(
            &mut s,
            Edit::Source {
                path: base.file.clone(),
                bytes: base.bytes.clone(),
            },
        );
        let mut part = samples::authored(
            "LocalTrack",
            "RV",
            &[("1", "0"), ("2", "7.62"), ("3", "15.24")],
            ["2.54", "15.24", "0", "7.62"],
        );
        // Local correction to the package, independent of the supplier's law.
        part.measure_outline("3.20", "16.00", "0", "7.62").unwrap();
        let binding = link(&base, &part, "1=VIN,2=SENSE,3=RET").unwrap();
        part.link_model(Some(binding));
        let files = LibraryFiles::resolve(
            s.bytes_of("electronics/sym-lib-table"),
            s.bytes_of("electronics/fp-lib-table"),
        )
        .unwrap();
        let edits = part.edits(&files, &mut ids).unwrap();
        apply(
            &mut s,
            Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
        );
        let package = s
            .sources()
            .keys()
            .find(|p| p.ends_with("/LocalTrack.kicad_mod"))
            .unwrap()
            .clone();
        let corrected = s.bytes_of(&package).unwrap().to_vec();
        let mut uses = Vec::new();
        for (reference, x, hole) in [("RV1", 101_600_000, "A1"), ("RV2", 127_000_000, "A11")] {
            let place = sheet::place(
                &s,
                "Ailuros:LocalTrack",
                reference,
                "10k",
                [x, 50_800_000],
                &mut ids,
            )
            .unwrap();
            apply(&mut s, Edit::Sheet(place));
            for (pin, net) in [("1", "VIN"), ("2", reference), ("3", "RET")] {
                let label = sheet::label(&s, &format!("{reference}.{pin}"), net, &mut ids).unwrap();
                apply(&mut s, Edit::Sheet(label));
            }
            samples::seat_at(&mut s, &mut ids, reference, hole).unwrap();
            let (_, uuid) = Sheet::of(&s)
                .unwrap()
                .hierarchy
                .by_reference(reference)
                .remove(0);
            let (path, id) = s
                .sources()
                .iter()
                .find_map(|(path, staged)| {
                    if !path.starts_with("assembly/") {
                        return None;
                    }
                    let b = Binding::read(&staged.bytes).ok()?;
                    (b.symbol_uuid == Some(uuid.clone()) && b.pin.as_deref() == Some("2"))
                        .then(|| (path.clone(), b.occurrence))
                })
                .unwrap();
            uses.push((path, id));
        }
        let mut candidates = Vec::new();
        for (revision, midpoint) in [("2", 0.75), ("3", 0.1)] {
            let mut doc: serde_json::Value = serde_json::from_slice(&base.bytes).unwrap();
            doc["revision"] = json!(revision);
            doc["provenance"]["origin"] = json!("upstream characterization");
            doc["limits"]["taper"] = json!("sampled");
            doc["tables"] = json!({"taper":{"input_unit":"1","output_unit":"1","points":[[0,0],[0.5,midpoint],[1,1]]}});
            doc["elements"][0]["ohms"] =
                json!(["mul", "track", ["sub", 1, ["lookup", "taper", "position"]]]);
            doc["elements"][1]["ohms"] = json!(["mul", "track", ["lookup", "taper", "position"]]);
            let candidate = read_back(&base.definition.id, &doc).unwrap();
            let path = format!("experiments/{}-r{revision}.json", base.definition.id);
            apply(
                &mut s,
                Edit::Source {
                    path: path.clone(),
                    bytes: candidate.bytes,
                },
            );
            candidates.push(path);
        }
        let results = ["experiments/left.tsv", "experiments/right.tsv"];
        for (i, reference) in ["RV1", "RV2"].into_iter().enumerate() {
            let initial = read(&s, reference);
            assert!((initial - 2.5).abs() < 1e-6);
            s.stage_derived(
                results[i],
                format!("{initial} V").into_bytes(),
                vec![base.file.clone(), uses[i].0.clone()],
                "wiper 1".into(),
            )
            .unwrap();
        }
        let left = &uses[0].1;
        let right = &uses[1].1;
        let original = live::selections(&s).unwrap();
        let reject = review(&s, left, &candidates[0]).unwrap();
        assert!(reject.detail.contains(right) && reject.detail.contains("0.75"));
        assert_eq!(reject.generated, [results[0]]);
        // Dropping a review rejects it. Changing its destination cannot apply it either.
        assert!(reject.adopt(&mut s, right, &candidates[0]).is_err());
        assert_eq!(live::selections(&s).unwrap(), original);
        assert!(s.stale_derivations().is_empty());
        let accept = review(&s, left, &candidates[1]).unwrap();
        assert_eq!(accept.generated, [results[0]]);
        accept.adopt(&mut s, left, &candidates[1]).unwrap();
        assert_eq!(
            s.stale_derivations().into_keys().collect::<Vec<_>>(),
            [results[0]]
        );
        assert_eq!(s.bytes_of(&package).unwrap(), corrected);
        let unchanged = s.require_current(results[1]).unwrap().clone();
        let updated = read(&s, "RV1");
        assert!((updated - 0.5).abs() < 1e-6);
        assert!((read(&s, "RV2") - 2.5).abs() < 1e-6);
        s.stage_derived(
            results[0],
            format!("{updated} V").into_bytes(),
            vec![candidates[1].clone(), uses[0].0.clone()],
            "wiper 1".into(),
        )
        .unwrap();
        assert_eq!(s.require_current(results[1]).unwrap(), &unchanged);
        assert!(s.stale_derivations().is_empty());
    }
}
