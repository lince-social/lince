use super::*;
use lince_ailuros_project::acceptance::campaign::component::{
    self as model, Claim, Reading, Setup, Variant, supplier,
};
fn value(s: &str, field: &str) -> Result<f64, String> {
    s.parse()
        .ok()
        .filter(|v: &f64| v.is_finite())
        .ok_or_else(|| format!("{field} needs a finite number in the requirement unit."))
}

fn setup([instrument, calibration, load, conditions]: [String; 4]) -> Setup {
    Setup {
        instrument,
        calibration,
        load,
        conditions,
    }
}
fn freeze(s: &mut Session, form: [String; 14]) -> Result<String, String> {
    let [
        id,
        requirement,
        library,
        part,
        instrument,
        calibration,
        load,
        conditions,
        fit,
        held_out,
        prediction_source,
        y,
        tol,
        u,
    ] = form;
    let claim = Claim {
        id,
        project: s.project().0.clone(),
        requirement: model::requirement(s, &requirement)?,
        variant: Variant::select(s, &library, &part)?,
        setup: setup([instrument, calibration, load, conditions]),
        fit: fit
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect(),
        held_out,
        prediction_source,
        prediction: value(&y, "Prediction")?,
        tolerance: value(&tol, "Comparison tolerance")?,
        uncertainty: value(&u, "Uncertainty budget")?,
    };
    claim.freeze(s)
}

pub(super) fn controls(w: &mut World, p: NodeIdx, v: &Rc<Castle>) {
    section(w, p, v, "Component claims", |w, p, v| {
        caption(
            w,
            p,
            "Each claim names one variant and operating point. Separate fit identities with semicolons. Reserve an unseen unit or setting before recording a reading.",
        );
        let form = fields(
            w,
            p,
            [
                ("Component claim", "", 140.),
                ("Physical requirement", "", 155.),
                ("Variant library", "electronics/Ailuros.kicad_sym", 238.),
                ("Variant symbol", "", 160.),
                ("Agreed instrument", "", 145.),
                ("Calibration record", "", 182.),
                ("Agreed load", "", 172.),
                ("Agreed conditions", "", 200.),
                ("Fitting sample IDs", "", 195.),
                ("Held-out sample ID", "", 165.),
                ("Prediction source", "", 185.),
                ("Expected reading", "", 110.),
                ("Comparison tolerance", "", 120.),
                ("Uncertainty budget", "", 120.),
            ],
        );
        show(w, p, v, "Claim criterion", move |w, s| {
            let r = model::requirement(s, &string(w, form[1]))?;
            Ok(format!("{} · {}", r.line(), r.statement))
        });
        let row = look::wrap_row(w, p);
        action(w, row, v, "Freeze component claim", move |w, s| {
            freeze(s, values(w, form))
        });
        let [id] = fields(w, p, [("Inspect component claim", "", 168.)]);
        show(w, p, v, "Component comparisons", move |w, s| {
            model::report(s, &string(w, id))
        });
        show(w, p, v, "Claim history", move |_, s| {
            let list = ids(s, model::CLAIMS)
                .map(|id| {
                    model::open(s, id)
                        .map(|(c, _)| {
                            format!(
                                "{} · {} · {} · {}",
                                c.id, c.requirement.id, c.variant.part, c.held_out
                            )
                        })
                        .unwrap_or_else(|e| e)
                })
                .collect::<Vec<String>>();
            Ok(list.join("\n"))
        });
        section(w, p, v, "Held-out reading", move |w, p, v| {
            let data = fields(
                w,
                p,
                [
                    ("Reading ID", "", 110.),
                    ("Observer", "", 140.),
                    ("Observation time", "", 165.),
                    ("Observed sample ID", "", 165.),
                    ("Actual instrument", "", 150.),
                    ("Calibration used", "", 160.),
                    ("Applied load", "", 155.),
                    ("Actual conditions", "", 180.),
                    ("Reading unit", "", 82.),
                    ("Measured reading", "", 100.),
                    ("Absolute uncertainty", "", 118.),
                ],
            );
            let row = look::wrap_row(w, p);
            action(w, row, v, "Keep physical reading", move |w, s| {
                let (_, claim) = model::open(s, &string(w, id))?;
                let [
                    id,
                    operator,
                    recorded,
                    sample,
                    instrument,
                    calibration,
                    load,
                    conditions,
                    unit,
                    y,
                    u,
                ] = values(w, data);
                let r = Reading {
                    id,
                    claim,
                    operator,
                    recorded,
                    sample,
                    actual: setup([instrument, calibration, load, conditions]),
                    unit,
                    value: value(&y, "Measurement")?,
                    uncertainty: value(&u, "Measurement uncertainty")?,
                };
                r.record(s)
            });
        });
    });

    section(w, p, v, "Supplier model review", |w, p, v| {
        caption(
            w,
            p,
            "Choose a published supplier import and the current dependency decision for its source digest. Custom adoption checks the local copy and its reuse terms again.",
        );
        let form = fields(
            w,
            p,
            [
                ("Supplier review", "", 126.),
                ("Imported model file", "experiments/", 238.),
                ("Model dependency", "", 142.),
                ("Model owner", "", 140.),
                ("Custom reviewer", "", 140.),
            ],
        );
        let row = look::wrap_row(w, p);
        let proposal = Rc::new(RefCell::new(None::<supplier::Review>));
        for (label, commit) in [
            ("Review supplier model", false),
            ("Accept for Custom", true),
        ] {
            let proposal = proposal.clone();
            action(w, row, v, label, move |w, s| {
                let [id, file, dependency, owner, by] = values(w, form);
                let review = supplier::Review::prepare(s, &id, &file, &dependency, &owner, &by)?;
                if !commit {
                    let text = review.text();
                    proposal.replace(Some(review));
                    return Ok(text);
                }
                if proposal.take().as_ref() != Some(&review) {
                    return Err(
                        "Review this exact model and rights decision before accepting it.".into(),
                    );
                }
                review.record(s)
            });
        }
        show(w, p, v, "Custom model adoption", |_, s| {
            supplier::custom(s)?;
            Ok(format!(
                "{} supplier reviews · selected supplier models have no outstanding conversion or ownership review.",
                ids(s, supplier::ROOT).count()
            ))
        });
    });
}
