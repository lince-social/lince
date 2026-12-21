//! Optional local implementation. Inspecting any saved result is passive.
use super::*;
use crate::driver::ailuros_project::tools::External;
use chip::jobs::{Record, Request, Step};

pub(super) fn input(s: &Session, id: &str) -> Result<(StudyConfig, Plan, Versions), String> {
    let k = Key::new(Physical::KIND, id)?;
    let c = k.read::<StudyConfig>(s)?;
    let r = k.result::<Mapping>(s)?;
    let proof = c.case.check(s)?;
    let process = Process::read(s, &c.choice.process)?;
    let mut required = k.inputs(s, [])?;
    required.include(&proof.inputs)?;
    required.include(&Inputs(process.freeze(s, &c.choice, false)?.0))?;
    required.add(s, &c.choice.constraints)?;
    let lib = Library::read(&source(s, &process.asset(&c.choice, View::Logic)?.member)?)?;
    let clock = Clock::parse(chip::text(s, &c.choice.constraints)?)?;
    let plan = gates::map(lib, &c.choice, clock, proof.origins)?;
    let path = chip::product(id, "layout", "mapped.v")?;
    let net = s
        .sources()
        .get(&path)
        .ok_or_else(|| format!("Missing {path}."))?;
    if r.inputs != required
        || r.producer != "registered-pixel-map/1"
        || r.data.pairs != 65536
        || r.data.plan != plan
        || net.bytes.as_slice() != plan.netlist()?.as_bytes()
        || net.inputs != required.paths()
        || net.producer.as_ref() != Some(&r.producer)
    {
        return Err("Map the current verified kernel again.".into());
    }
    required.add(s, &k.output())?;
    Ok((c, plan, Versions(required.0)))
}
pub(super) fn prepare(s: &Session, id: &str, stage: Step) -> Result<Request, String> {
    let (c, plan, inputs) = input(s, id)?;
    Request::prepare(s, id, &c.choice, &plan, inputs, stage)
}
fn launch(w: &mut World, s: &Session, id: &str, step: Step) -> Result<Job, String> {
    let request = prepare(s, id, step)?;
    let runner = External::select(w, request.adapter())?;
    dispatch(request, runner)
}
pub(super) fn dispatch(request: Request, runner: External) -> Result<Job, String> {
    if runner.adapter.id != request.adapter() {
        return Err("The selected program does not serve this stage.".into());
    }
    Ok(Box::new(move || {
        let result = request.execute(runner.pin(), runner.fingerprint()?, |args| {
            runner.run(args, Default::default())
        })?;
        let r = result.record;
        Ok(studies::Generated {
            path: r.step.report(&r.study)?,
            bytes: serde_json::to_vec_pretty(&r).map_err(|e| e.to_string())?,
            inputs: Inputs(r.inputs.0),
            producer: r.producer,
            files: result.files.into_iter().collect(),
        })
    }))
}
fn summary(s: &Session, id: &str, step: Step) -> String {
    let r = match Record::read(s, id, &step) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let state = match prepare(s, id, step).and_then(|job| job.review(s)) {
        Ok(record) if record.outcome.passed() => "current".into(),
        Ok(_) => "findings open".into(),
        Err(e) => format!("historical · {e}"),
    };
    format!(
        "{} · {state} · {} V · {} °C · process {} · RC model {}\n{}\n{}\n{}",
        r.operating.corner,
        r.operating.voltage,
        r.operating.temperature_c,
        r.operating.process_factor,
        r.operating.extraction,
        r.producer,
        r.outcome.describe(),
        r.products.0.keys().cloned().collect::<Vec<_>>().join("\n")
    )
}
pub(super) fn controls(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, f: forms::Form<9>) {
    section(w, panel, v, "Layout and timing", move |w, panel, v| {
        caption(
            w,
            panel,
            "Map first. OpenROAD uses the first selected corner for layout and extraction. Time the same routed design at each named point with OpenSTA. All required paths need setup and hold coverage. No exceptions in this clock model.",
        );
        let [corner] = fields(w, panel, [("Timing corner", "typical", 160.)]);
        let row = look::wrap_row(w, panel);
        for (timing, label) in [
            (false, "Place, route and extract"),
            (true, "Analyze this corner"),
        ] {
            let view = v.clone();
            look::button(w, row, label, move |w| {
                let Some(shared) = view.shared(w) else {
                    return view.say(w, "Open a project first.");
                };
                let step = if timing {
                    Step::Timing(string(w, corner))
                } else {
                    Step::Route
                };
                let id = string(w, f.id);
                let result = launch(w, &shared.session.borrow(), &id, step);
                match result {
                    Ok(job) => studies::jobs::submit(w, &view, &shared, label, 1_800_000, job),
                    Err(e) => view.say(w, e),
                }
            });
        }
        show(
            w,
            panel,
            v,
            "Routed design and timing coverage",
            move |w, s| {
                let id = string(w, f.id);
                let c = Key::new(Physical::KIND, &id)?.read::<StudyConfig>(s)?;
                c.choice.check()?;
                let mut rows = vec![summary(s, &id, Step::Route)];
                for name in c.choice.corners {
                    rows.push(summary(s, &id, Step::Timing(name)));
                }
                Ok(rows.join("\n"))
            },
        );
    });
}
