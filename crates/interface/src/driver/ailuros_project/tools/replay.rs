//! Second-installation exercise. The opened CSV remains a reference.
//! This view has no path to the physical tool or device dispatchers.
use super::{Castle, JobKind, JobSpec, Jobs, Landed, Reply, Running, experiment_worker};
use crate::driver::ailuros_project::{Shared, caption, project, studies::records};
use lince_ailuros_project::{
    jobs::Outcome,
    session::{Session, WorkState},
    study::divider::{
        self, ARCHIVE, COMPARISON, Comparison, GENERATED, RECIPE, REFERENCE, Reference, Values,
    },
};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use lince_worker::tool::ngspice::{self, Command};
use std::{rc::Rc, sync::Arc};

const ID: &str = "repeat-divider-op";
const KIND: JobKind = JobKind::Ngspice;
const PROBES: [&str; 2] = ["v(sense)", "i(vtest)"];
#[derive(Default)]
pub(in crate::driver::ailuros_project) enum Here {
    #[default]
    None,
    Waiting(u64),
    Stopped(String),
    Finished {
        result: lince_ailuros_project::objects::ObjectRef,
        digest: String,
    },
}

fn deck(r: &Reference) -> String {
    ngspice::deck(
        &r.elements(),
        &[
            Command::Op,
            Command::Print(PROBES.map(str::to_owned).to_vec()),
            Command::Quit,
        ],
    )
}
fn begin(s: &mut Session, jobs: &dyn Jobs) -> Result<Running, String> {
    s.offer(jobs);
    let r = Reference::read(s)?;
    if !s.has(KIND.id()) {
        return Err("Simulator unavailable. Select, verify and self-test ngspice in Tools.".into());
    }
    if jobs.provider_key(KIND).is_none() {
        return Err("Select a verified local simulator before repeating.".into());
    }
    let generated = deck(&r);
    divider::stage_deck(s, &generated)?;
    let mut read = r.inputs;
    read.insert(
        GENERATED.into(),
        s.require_current(GENERATED)?.digest.clone(),
    );
    // Deliberately request a fresh answer each time. The original evidence
    // and a previous repeat are both available for inspection without this job.
    let spec = JobSpec::new(
        KIND,
        read,
        serde_json::json!({
            "experiment":ID,"deck":GENERATED,"deck_text":generated,"print":PROBES,
            "analysis":"operating-point","input":RECIPE,
            "absolute_tolerance":r.limits,"expected":r.expected,
        }),
    );
    s.run(spec, jobs).map_err(|e| e.to_string())
}
fn observed(outcome: &Outcome) -> Result<(Values, String, String), String> {
    let Outcome::Completed {
        outputs,
        tool: Some(tool),
        ..
    } = outcome
    else {
        return Err(outcome
            .refusal()
            .unwrap_or_else(|| "The tool was not identified.".into()));
    };
    let version = tool
        .version
        .as_deref()
        .filter(|v| ngspice::BATCH.reviewed.contains(v))
        .ok_or("Missing or unreviewed simulator version.")?;
    let sha = tool
        .provider
        .as_deref()
        .and_then(|v| v.strip_prefix("sha256:"))
        .filter(|v| lince_ailuros_package::manifest::is_digest(v))
        .ok_or("Missing simulator SHA-256.")?;
    if tool.id != "ngspice" || !tool.self_tested {
        return Err("The selected simulator was not verified.".into());
    }
    let printed = std::str::from_utf8(
        outputs
            .get("print.txt")
            .ok_or("Missing simulator observations.")?,
    )
    .map_err(|e| e.to_string())?;
    let values = ngspice::read_print(printed)?;
    let one = |name: &str| -> Result<f64, String> {
        let count = printed
            .lines()
            .filter_map(|l| l.split_once('='))
            .filter(|(n, _)| n.trim().eq_ignore_ascii_case(name))
            .count();
        if count != 1 {
            return Err(format!(
                "Expected one {name} observation. Received {count}."
            ));
        }
        ngspice::printed(&values, name).ok_or_else(|| format!("Missing {name} observation."))
    };
    Ok((
        Values {
            sense_v: one(PROBES[0])?,
            source_a: one(PROBES[1])?,
        },
        version.into(),
        sha.into(),
    ))
}

fn finish(s: &mut Session, jobs: &dyn Jobs, mut reply: Reply) -> Result<Here, String> {
    let spec = s
        .pending_spec(&reply.running)
        .filter(|p| p.settings["experiment"] == ID && p.kind == KIND)
        .ok_or("The reply no longer belongs to this repeat.")?
        .clone();
    s.offer(jobs);
    let read = observed(&reply.outcome);
    if let Err(why) = &read
        && matches!(&reply.outcome, Outcome::Completed { .. })
    {
        // A tool that omitted a channel did not reproduce this experiment.
        reply.outcome = Outcome::Failed(why.clone());
    }
    let landing = s.deliver(reply).map_err(|e| e.to_string())?;
    let (values, version, sha) = read?;
    let result = match landing {
        Landed::Current { result } => result,
        Landed::Stale { reason } => return Err(reason),
        Landed::Superseded { .. } => {
            return Err("The inputs changed during the repeat. Ask again.".into());
        }
    };
    let r = Reference::read(s)?;
    let generated = deck(&r);
    if spec.settings["deck_text"].as_str() != Some(generated.as_str()) {
        return Err("The checked deck has changed. Repeat from the current sheet.".into());
    }
    Comparison::record(s, values, &version, &sha, generated.as_bytes())?;
    Ok(Here::Finished {
        result,
        digest: s.require_current(COMPARISON)?.digest.clone(),
    })
}

fn update(w: &mut World, shared: &Shared) {
    *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
    shared.changed(w);
}
fn follow(w: &mut World, shared: &Rc<Shared>, run: Running) {
    *shared.replay.borrow_mut() = Here::Waiting(run.id);
    *shared.running.borrow_mut() = Some(run.clone());
    let shared = shared.clone();
    experiment_worker::on_reply(w, run.id, move |w, reply| {
        if shared.running.borrow().as_ref() != Some(&run) {
            return;
        }
        shared.running.borrow_mut().take();
        let runner = super::runner(w);
        let status = finish(&mut shared.session.borrow_mut(), runner.as_ref(), reply);
        *shared.replay.borrow_mut() = status.unwrap_or_else(Here::Stopped);
        update(w, &shared);
    });
}
pub(super) fn resume(w: &mut World, shared: &Rc<Shared>, run: &Running) -> bool {
    if !shared
        .session
        .borrow()
        .pending_spec(run)
        .is_some_and(|p| p.kind == KIND && p.settings["experiment"] == ID)
    {
        return false;
    }
    follow(w, shared, run.clone());
    true
}
pub(super) fn stopped(shared: &Shared, run: &Running) {
    if matches!(&*shared.replay.borrow(),Here::Waiting(id) if *id==run.id) {
        *shared.replay.borrow_mut() =
            Here::Stopped("Stopped. No new comparison was adopted.".into());
    }
}

fn access(runner: &dyn Jobs) -> String {
    let capabilities = runner.capabilities();
    [
        (JobKind::CargoBuild, "Compiler"),
        (KIND, "Simulator"),
        (JobKind::KicadNetlist, "Board checks"),
    ]
    .map(|(kind, name)| {
        let c = capabilities.iter().find(|c| c.id == kind.id());
        if c.is_some_and(|x| x.available) {
            format!("{name} · {} available", kind.id())
        } else {
            format!(
                "{name} · {} unavailable · {}",
                kind.id(),
                c.and_then(|x| x.reason.as_deref())
                    .unwrap_or("select a local installation")
            )
        }
    })
    .join("\n")
}
fn archive(s: &Session) -> String {
    let mut lines = vec![];
    for path in [divider::SHEET, RECIPE, REFERENCE, ARCHIVE] {
        let Some(member) = s.sources().get(path) else {
            lines.push(format!("Missing {path}"));
            continue;
        };
        lines.push(format!(
            "{} · {} · SHA-256 {}",
            path,
            member.role.as_str(),
            member.digest
        ));
        if path != divider::SHEET && member.bytes.len() <= 4096 {
            lines.push(String::from_utf8_lossy(&member.bytes).trim().to_owned());
        }
    }
    match Reference::read(s) {
        Ok(r) => {
            lines.push(format!(
                "{} · {} · saved {} · expected {} · limits {} V, {} A",
                r.producer,
                r.launcher.as_deref().unwrap_or("no launcher pin"),
                r.archived.label(),
                r.expected.label(),
                r.limits.sense_v,
                r.limits.source_a
            ));
            if s.bytes_of(COMPARISON).is_some() {
                lines.push(match Comparison::open(s, deck(&r).as_bytes()) {
                    Ok(c) => format!("Recorded comparison · {}", c.describe()),
                    Err(why) => format!("Earlier comparison · {why}"),
                });
            }
        }
        Err(e) => lines.push(format!("Repeat unavailable · {e}")),
    }
    lines.join("\n")
}
fn verdict(here: &Here, s: &Session, runner: &dyn Jobs) -> Result<String, String> {
    match here {
        Here::None => {
            Ok("No repeat on this installation. Opening or inspecting runs no tool.".into())
        }
        Here::Waiting(_) => Ok("Repeat running. Waiting for both observations.".into()),
        Here::Stopped(why) => Ok(format!("No current comparison · {why}")),
        Here::Finished { result, digest } => {
            let inspection = s.inspect_result(result).map_err(|e| e.to_string())?;
            let e = &inspection.evidence;
            if !inspection.current
                || s.work_of(&e.target).state != WorkState::Current
                || !runner
                    .capabilities()
                    .iter()
                    .any(|c| c.id == KIND.id() && c.available)
                || runner.provider_key(KIND).as_deref() != e.settings["_provider"].as_str()
                || &s.require_current(COMPARISON)?.digest != digest
            {
                return Err(
                    "Earlier repeat. Review the inputs and the local simulator, then repeat again."
                        .into(),
                );
            }
            let r = Reference::read(s)?;
            let c = Comparison::open(s, deck(&r).as_bytes())?;
            Ok(format!("Repeated here · {}", c.describe()))
        }
    }
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    records::section(
        w,
        section,
        view,
        "Repeat packaged experiment",
        |w, parent, v| {
            caption(
                w,
                parent,
                "Open the saved Divider example or its shared archive. Inspect the source and observations offline. To repeat, select a local ngspice installation, verify it against a trusted reference and run its self-test. No compiler is needed for this passive circuit.",
            );
            records::show(w, parent, v, "Local experiment tools", |w, _| {
                Ok(access(super::runner(w).as_ref()))
            });
            records::show(w, parent, v, "Archived experiment", |_, s| Ok(archive(s)));
            let row = look::wrap_row(w, parent);
            records::action(w, row, v, "Refresh local tools", |w, s| {
                let jobs = super::runner(w);
                s.offer(jobs.as_ref());
                Ok("Local capabilities refreshed. No job started.".into())
            });
            let repeat = v.clone();
            look::button(w, row, "Repeat divider operating point", move |w| {
                let Some(shared) = repeat.shared(w) else {
                    return repeat.say(w, "Open a project first.");
                };
                if shared.running.borrow().is_some() {
                    return repeat.say(w, "Wait for or stop the current job.");
                }
                let runner = super::runner(w);
                let dispatch = begin(&mut shared.session.borrow_mut(), runner.as_ref());
                match dispatch {
                    Ok(run) => {
                        shared.owner.set(Some(repeat.item));
                        follow(w, &shared, run);
                        repeat.say(
                            w,
                            "Requested a fresh operating point for the checked divider.",
                        );
                    }
                    Err(why) => {
                        *shared.replay.borrow_mut() = Here::Stopped(why.clone());
                        repeat.say(w, format!("Repeat unavailable · {why}"));
                    }
                }
                update(w, &shared);
            });
            let v = v.clone();
            look::status(w, parent, "Repeated observations", move |w| {
                let Some(shared) = v.shared(w) else {
                    return Arc::from("Open a project first.");
                };
                let _ = w.get(shared.turn);
                let jobs = super::runner(w);
                let answer = verdict(
                    &shared.replay.borrow(),
                    &shared.session.borrow(),
                    jobs.as_ref(),
                );
                Arc::from(answer.unwrap_or_else(|why| format!("No current comparison · {why}")))
            });
            caption(
                w,
                parent,
                "These are simulation results. They grant no authority to power, program or operate a device. Record any physical trial independently against its own limits.",
            );
        },
    );
}

#[cfg(test)]
mod tests;
