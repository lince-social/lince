//! Closing this loop is a separate native study. Neither opening its
//! evidence nor running the network solver executes the external library.
use super::*;
use app::studies::{Field, Inputs};
use lince_ailuros_project::fmi::thermal::feedback::{Feedback, Reviewed, Sample, inspect};

const PRODUCER: &str = concat!(
    "lince-interface ",
    env!("CARGO_PKG_VERSION"),
    " · M6 Joule/1"
);

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Connection {
    alpha_per_k: f64,
    archive: String,
    comparison: String,
    path: String,
}

fn evidence(s: &Session, key: &Key) -> Result<Field<Series>, String> {
    let source = key.result::<Series>(s)?;
    let plan = source.data.verify()?;
    if source.producer != trial::PRODUCER
        || !source.points.is_empty()
        || key.read::<Plan>(s)? != plan
        || plan.sequence != Sequence::Both
        || !source.data.current()
        || !source.data.accepted()
        || source.inputs != key.inputs(s, plan.first()?.settings.source.recording.clone())?
    {
        return Err(
            "Complete the held and switched comparison sequence within tolerance first".into(),
        );
    }
    Ok(source)
}

fn traces(series: &Series) -> Vec<&Trace> {
    series.runs.iter().map(|r| &r.trace).collect()
}

fn inputs(s: &Session, key: &Key, src: &Key, comparison: &Field<Series>) -> Result<Inputs, String> {
    let mut inputs = key.inputs(s, [src.output()])?;
    inputs.include(&comparison.inputs)?;
    Ok(inputs)
}

fn prepare(
    w: &mut World,
    view: &Castle,
    s: &Session,
    form: Form,
    alpha: NodeIdx,
) -> Result<(Key, Connection, Reviewed, Field<Series>), String> {
    let source = form.key(w)?;
    let fb = Key::new("fmi-feedback", &source.id)?;
    let model = view.external.candidate()?;
    let map = form.mapping(w)?;
    let path = inspect(&model.model, &map)?;
    let comparison = evidence(s, &source)?;
    let exp = &comparison.data.runs[0].experiment;
    if exp.sha256 != model.digest
        || map != exp.map
        || exp.settings != form.settings(w, s)?
        || records::string(w, form.sequence) != "both"
    {
        return Err(format!(
            "Load the compared connection and select the reviewed model SHA-256 {}",
            exp.sha256
        ));
    }
    let alpha_per_k = forms::positive(&records::string(w, alpha))?;
    let reviewed = Reviewed::new(&model.model, &map, &traces(&comparison.data), alpha_per_k)?;
    let connection = Connection {
        alpha_per_k,
        archive: model.digest.clone(),
        comparison: s.sources()[&source.output()].digest.clone(),
        path,
    };
    Ok((fb, connection, reviewed, comparison))
}

fn summary(label: &str, p: &Sample) -> String {
    format!(
        "{label} · {:.9} K · {:.9} Ω · {:.9} V · {:.9} W · {:.9} J stored",
        p.kelvin, p.ohms, p.rail_v, p.watts, p.stored_j
    )
}

pub(super) fn controls(w: &mut World, parent: NodeIdx, v: &Rc<Castle>, form: Form) {
    let section = app::group(w, parent, "Temperature-dependent wire");
    look::paragraph(
        w,
        section,
        look::SMALL,
        look::MUTED,
        "First compare both loads with a source-available model at the default settings. Review the return path, then solve the wire and insulated body together at 25 ms reporting intervals. The external model remains a one-way reference.",
    );
    let row = look::wrap_row(w, section);
    let alpha = forms::input(w, row, "Resistance coefficient per K", "0.0039", 110.);
    let display = v.clone();
    app::value(w, section, "Return path", move |w| {
        let _ = w.get(display.attached);
        let _ = w.get(display.external.version);
        Arc::from(
            display
                .external
                .candidate()
                .and_then(|m| inspect(&m.model, &form.mapping(w)?))
                .unwrap_or_else(|e| e),
        )
    });
    action(w, row, v, "Review thermal feedback", move |w, v, shared| {
        let (key, c, _, _) = prepare(w, v, &shared.session.borrow(), form, alpha)?;
        app::apply_edit(w, v, shared, "Review thermal feedback", key.edit(&c)?);
        Ok(())
    });
    action(w, row, v, "Close thermal feedback", move |w, v, shared| {
        let s = shared.session.borrow();
        let (key, c, r, comparison) = prepare(w, v, &s, form, alpha)?;
        if key.read::<Connection>(&s)? != c {
            return Err("Review the changed return path, comparison or coefficient first".into());
        }
        let inputs = inputs(&s, &key, &form.key(w)?, &comparison)?;
        drop(s);
        jobs::submit(w, v, shared, "Thermal feedback", 30_000, move || {
            key.produce(inputs, PRODUCER, r.solve()?, vec![])
        });
        Ok(())
    });
    records::show(
        w,
        section,
        v,
        "Joint electrothermal solution",
        move |w, s| {
            let name = forms::text(w, form.name);
            let key = Key::new("fmi-feedback", name.trim())?;
            let source = Key::new("fmi", name.trim())?;
            let c = key.read::<Connection>(s)?;
            let comparison = evidence(s, &source)?;
            if c.comparison != s.sources()[&source.output()].digest
                || c.archive != comparison.data.runs[0].experiment.sha256
            {
                return Err("Review thermal feedback again for the new comparison".into());
            }
            let field = key.result::<Feedback>(s)?;
            if field.producer != PRODUCER
                || !field.points.is_empty()
                || field.inputs != inputs(s, &key, &source, &comparison)?
            {
                return Err("Review the producer and inputs of this feedback result".into());
            }
            let solution = field.data;
            Reviewed::audit(&traces(&comparison.data), c.alpha_per_k, &solution)?;
            let edge = solution
                .switched
                .iter()
                .find(|p| p.at_ns == comparison.data.runs[0].trace.settings.origin_ns + 350_000_000)
                .ok_or("Missing switch boundary")?;
            Ok(format!(
                "{} · {} · α {} per K\n{}\n{}\n{}",
                c.path,
                PRODUCER,
                c.alpha_per_k,
                summary(
                    "Held at 1 s",
                    solution.held.last().ok_or("Missing final sample")?
                ),
                summary("Switched at 350 ms", edge),
                summary(
                    "Switched at 1 s",
                    solution.switched.last().ok_or("Missing final sample")?
                )
            ))
        },
    );
}
