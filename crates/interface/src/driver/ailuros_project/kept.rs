//! **Kept results** (`Verification.lingua`, "Store the recipe, read set, fixture digest, build and
//! provider identities, input order, random seed when used, expected and observed values, first
//! divergence and supporting artifact digests. Use the existing source, evidence and derived roles
//! for results the builder elects to save. Keep test-run reports outside the design. Redact local
//! grants and private inputs. Reopen without tools and follow a decision to its inputs.").
//!
//! | Sentence | Where |
//! | --- | --- |
//! | Store the recipe … artifact digests | [`kept`]: one `lince.kept-result/1` record per result — the job's kind and settings (the recipe), its read set and the order its inputs were handed over, the read set's digest (the fixture), this build and the evaluator that answered, the seed when the settings name one, the expected and observed values and the first divergence where the experiment states them ([`values`]), and every output by SHA-256 |
//! | Existing roles, for results the builder elects | `Keep result` (the selected check's current result, as `Cite as evidence` takes it) stages the record **derived** under `evidence/kept/`, naming its inputs and producer, so a reopened project rebuilds its dependency on them; nothing is kept unless asked |
//! | Test-run reports outside the design | the drive report's own `reproduce` records ([`crate::driver::verification::reproduce`]) are written only where `--report` says; nothing here reads or stages them |
//! | Redact local grants and private inputs | [`crate::driver::verification::redact`] over the whole record before it is staged; the pointers it redacted are listed in the record |
//! | Reopen without tools and follow a decision to its inputs | `Cite kept result` records the kept member as a decision's evidence; `Follow decision` ([`trail`]) reads the decision, each piece of evidence and each input it read, current, moved or gone, from the reopened sources alone — no tool, no ledger, no cache |
//!
//! A result's outputs are seen where the Castle solves it ([`run_local`], which the native check
//! and the circuit studies go through); a result this Castle did not see solved is refused by
//! name, never kept with values made up.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_package::Role;
use lince_ailuros_project::Error;
use lince_ailuros_project::dependencies::{Change as DependencyChange, Decision};
use lince_ailuros_project::jobs::{self, JobSpec, Landed};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Edit, Local, Session};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use serde_json::{Value, json};

use super::{Castle, Shared, apply_edit};
use crate::driver::verification;

/// Where kept results are staged.
pub(crate) const DIRECTORY: &str = "evidence/kept/";
/// The record's schema.
pub(crate) const SCHEMA: &str = "lince.kept-result/1";
/// How many results' outputs are held for keeping.
const HELD: usize = 32;

thread_local! {
    /// The outputs of the results this Castle solved, newest last.
    static OUTPUTS: RefCell<Vec<(ObjectRef, BTreeMap<String, Vec<u8>>)>> =
        const { RefCell::new(Vec::new()) };
}

/// [`Session::run_local`], holding the outputs of a result that lands current so it can be kept.
pub(crate) fn run_local(
    session: &mut Session,
    spec: JobSpec,
    solve: impl FnOnce(&BTreeMap<String, Vec<u8>>) -> Result<BTreeMap<String, Vec<u8>>, Error>,
) -> Result<Local, Error> {
    let mut produced: Option<BTreeMap<String, Vec<u8>>> = None;
    let local = session.run_local(spec, |inputs| {
        let outputs = solve(inputs)?;
        produced = Some(outputs.clone());
        Ok(outputs)
    })?;
    if let (Some(outputs), Local::Landed(Landed::Current { result })) = (produced, &local) {
        OUTPUTS.with(|held| {
            let mut held = held.borrow_mut();
            held.retain(|(r, _)| r != result);
            held.push((result.clone(), outputs));
            while held.len() > HELD {
                held.remove(0);
            }
        });
    }
    Ok(local)
}

/// The outputs held for `result`.
fn outputs_of(result: &ObjectRef) -> Option<BTreeMap<String, Vec<u8>>> {
    OUTPUTS.with(|held| {
        held.borrow()
            .iter()
            .find(|(r, _)| r == result)
            .map(|(_, outputs)| outputs.clone())
    })
}

/// One result, ready to stage.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Kept {
    pub(crate) path: String,
    pub(crate) bytes: Vec<u8>,
    pub(crate) inputs: Vec<String>,
    pub(crate) producer: String,
}

/// The expected and observed values and the first divergence, where the experiment states them.
///
/// - The native implementation check: expected is the sheet as drawn (its path and digest), every
///   implementation's wiring is observed, and the first divergence is the first implementation
///   that differs from the sheet.
/// - A circuit study: its results and conditions are observed; nothing independent is expected
///   until `Compare study with ngspice` asks for it, which is said.
/// - Anything else: each output as it reads, nothing expected.
fn values(experiment: &str, outputs: &BTreeMap<String, Vec<u8>>) -> (Value, Value, Value) {
    let parsed = |name: &str| {
        outputs
            .get(name)
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
    };
    if let (Some(drawn), Some(wired)) = (parsed("as-drawn.json"), parsed("as-wired.json")) {
        let divergence = wired
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| a["differences"].as_array().is_some_and(|d| !d.is_empty()))
            .map(|a| {
                json!({
                    "implementation": format!(
                        "{} · {}",
                        a["kind"].as_str().unwrap_or("?"),
                        a["source"].as_str().unwrap_or("?")
                    ),
                    "difference": a["differences"][0],
                })
            })
            .unwrap_or(Value::Null);
        return (
            json!({
                "as_drawn": drawn,
                "rule": "every implementation joins the sheet's terminals as drawn",
            }),
            wired,
            divergence,
        );
    }
    if experiment.starts_with("circuit-study") {
        let study = parsed("operating-point.json").or_else(|| parsed("events.json"));
        if let Some(study) = study {
            return (
                json!({ "none": "no independent answer was asked: Compare study with ngspice asks one" }),
                json!({
                    "conditions": study["conditions"],
                    "results": study["results"],
                    "gaps": study["gaps"],
                }),
                Value::Null,
            );
        }
    }
    let observed: BTreeMap<&String, Value> = outputs
        .iter()
        .map(|(name, bytes)| {
            let value = serde_json::from_slice::<Value>(bytes)
                .unwrap_or_else(|_| json!({ "bytes": bytes.len() }));
            (name, value)
        })
        .collect();
    (
        json!({ "none": "this experiment states no expected value" }),
        json!(observed),
        Value::Null,
    )
}

/// A path segment from an experiment id.
fn slug(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' })
        .collect()
}

/// The record of `result`, refused unless it is current and this Castle saw its outputs.
pub(crate) fn kept(session: &Session, result: &ObjectRef) -> Result<Kept, String> {
    let ObjectKey::Result { experiment, .. } = &result.key else {
        return Err(format!("{result} is not a result"));
    };
    let inspection = session.inspect_result(result).map_err(|e| e.to_string())?;
    if !inspection.current {
        return Err(format!(
            "{result} is not current: only a result that holds now is kept; Inspect shows what \
             moved"
        ));
    }
    let outputs = outputs_of(result).ok_or_else(|| {
        format!(
            "{result} was not solved in this Castle, so its values are not at hand: run it again, \
             then keep it"
        )
    })?;
    let evidence = &inspection.evidence;
    let read = &evidence.read;
    let fixture = jobs::read_digest(read);
    let (expected, observed, divergence) = values(experiment, &outputs);
    let seed = evidence
        .settings
        .pointer("/seed")
        .or_else(|| evidence.settings.pointer("/parameters/seed"))
        .cloned()
        .unwrap_or(Value::Null);
    let artifacts: BTreeMap<&String, String> = outputs
        .iter()
        .map(|(name, bytes)| (name, verification::sha256(bytes)))
        .collect();
    let kind = evidence.kind;
    let mut record = json!({
        "schema": SCHEMA,
        "result": result.to_string(),
        "experiment": experiment,
        "recipe": { "kind": kind.id(), "settings": evidence.settings },
        "read": read,
        "input_order": read.keys().collect::<Vec<_>>(),
        "fixture": fixture,
        "revision": evidence.revision.as_ref().map(|r| r.to_string()),
        "generation": evidence.generation.0,
        "build": verification::build(),
        "provider": {
            "kind": kind.id(),
            "model": kind.model(),
            "native": kind.native(),
            "tool": kind.tool(),
        },
        "seed": seed,
        "expected": expected,
        "observed": observed,
        "first_divergence": divergence,
        "artifacts": artifacts,
    });
    let redacted = verification::redact(&mut record);
    record["redacted"] = json!(redacted);
    let bytes = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
    let short: String = fixture.chars().take(12).collect();
    Ok(Kept {
        path: format!("{DIRECTORY}{}-{short}.json", slug(experiment)),
        bytes,
        inputs: read.keys().cloned().collect(),
        producer: format!(
            "{} {} · {}",
            env!("CARGO_PKG_NAME"),
            env!("CARGO_PKG_VERSION"),
            kind.model()
        ),
    })
}

/// Stages `kept` derived: `Ok(true)` when new, `Ok(false)` when the same record is already kept.
/// Another record at its path is refused, since evidence never changes.
pub(crate) fn keep(session: &mut Session, kept: &Kept) -> Result<bool, String> {
    if let Some(bytes) = session.bytes_of(&kept.path) {
        return if bytes == kept.bytes.as_slice() {
            Ok(false)
        } else {
            Err(format!(
                "{} is already kept with other values, and evidence never changes",
                kept.path
            ))
        };
    }
    session
        .stage_derived(
            &kept.path,
            kept.bytes.clone(),
            kept.inputs.clone(),
            kept.producer.clone(),
        )
        .map_err(|e| e.to_string())?;
    Ok(true)
}

/// The reference a decision cites for a kept member.
pub(crate) fn reference(session: &Session, path: &str) -> Result<ObjectRef, String> {
    ObjectRef::new(
        session.project().clone(),
        Vec::new(),
        Discipline::Evidence,
        ObjectKey::Source {
            path: path.to_owned(),
        },
    )
    .map_err(|e| e.to_string())
}

/// One kept member followed to its inputs, from the sources alone.
pub(crate) fn followed(session: &Session, path: &str) -> String {
    let Some(staged) = session.sources().get(path) else {
        return format!("{path} is not in this revision");
    };
    if staged.role != Role::Derived {
        return format!("{path} is not a kept result: it is not derived");
    }
    let Ok(record) = serde_json::from_slice::<Value>(&staged.bytes) else {
        return format!("{path} does not read as a kept result");
    };
    if record["schema"] != json!(SCHEMA) {
        return format!("{path} is not a {SCHEMA} record");
    }
    let inputs: Vec<String> = record["read"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(input, digest)| {
            let digest = digest.as_str().unwrap_or("");
            let short: String = digest.chars().take(12).collect();
            let now = match session.sources().get(input) {
                None => "gone".to_owned(),
                Some(s) if s.digest == digest => "current".to_owned(),
                Some(s) => format!("moved to {}", s.digest.chars().take(12).collect::<String>()),
            };
            format!("{input} {short} {now}")
        })
        .collect();
    let divergence = match &record["first_divergence"] {
        Value::Null => "no divergence".to_owned(),
        other => format!("first divergence {other}"),
    };
    let fixture: String = record["fixture"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(12)
        .collect();
    format!(
        "{path} · {} by {} at fixture {fixture} · build {} · {divergence} · inputs: {}",
        record["experiment"].as_str().unwrap_or("?"),
        staged.producer.as_deref().unwrap_or("?"),
        record["build"]["version"].as_str().unwrap_or("?"),
        inputs.join("; ")
    )
}

/// A decision followed to its inputs: each piece of evidence, whether the verified review holds
/// it now, and, for a kept result, each input it read.
pub(crate) fn trail(session: &Session, item: &str) -> String {
    let Some(decision) = session.review().decision(item) else {
        return format!("{item} has no recorded decision");
    };
    let verified = session.verified_review();
    let held = verified
        .decision(item)
        .map(|d| d.evidence.clone())
        .unwrap_or_default();
    let mut lines = vec![format!(
        "Decision on {item}: {} by {} · {} piece(s) of evidence",
        if decision.accepted { "accepted" } else { "refused" },
        decision.recorded_by,
        decision.evidence.len()
    )];
    for evidence in &decision.evidence {
        let holds = if held.contains(evidence) {
            "holds"
        } else {
            "does not hold now"
        };
        let line = match &evidence.key {
            ObjectKey::Source { path } if path.starts_with(DIRECTORY) => {
                format!("{holds} · {}", followed(session, path))
            }
            ObjectKey::Result { .. } => match session.inspect_result(evidence) {
                Ok(inspection) => format!(
                    "{holds} · {evidence} · inputs: {}{}",
                    inspection
                        .evidence
                        .read
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", "),
                    if inspection.moved.is_empty() {
                        String::new()
                    } else {
                        format!(" · moved: {}", inspection.moved.join(", "))
                    }
                ),
                Err(_) => format!(
                    "{holds} · {evidence} · a result of a session that has ended: keep a result \
                     to follow it after reopening"
                ),
            },
            _ => format!("{holds} · {evidence}"),
        };
        lines.push(line);
    }
    lines.join("\n")
}

/// The kept member the selection names.
fn selected_kept(shared: &Shared) -> Option<String> {
    match shared.selected()?.key {
        ObjectKey::Source { path } if path.starts_with(DIRECTORY) => Some(path),
        _ => None,
    }
}

/// `Keep result`, `Cite kept result`, `Follow decision` and the value `Kept result`, beside the
/// Dependencies commands; `id` is their `Dependency id` field.
pub(crate) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, id: NodeIdx) {
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Keep result", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let prepared = (|| -> Result<Kept, String> {
                let target = shared.selected().ok_or(
                    "nothing is selected: select the check whose current result is kept (Run \
                     native check selects its own)",
                )?;
                let session = shared.session.borrow();
                let result = super::openness::holding(&session, &target)?;
                kept(&session, &result)
            })();
            let kept = match prepared {
                Ok(kept) => kept,
                Err(why) => return v.say(w, format!("Keep result was refused: {why}")),
            };
            let staged = keep(&mut shared.session.borrow_mut(), &kept);
            let selected = reference(&shared.session.borrow(), &kept.path);
            match staged {
                Ok(new) => {
                    if let Ok(object) = selected {
                        shared.select(w, Some(object));
                    }
                    shared.changed(w);
                    v.say(
                        w,
                        format!(
                            "{} {} · derived from {} input(s) · Cite kept result records it for a \
                             decision",
                            if new { "Kept as" } else { "Already kept as" },
                            kept.path,
                            kept.inputs.len()
                        ),
                    );
                }
                Err(why) => v.say(w, format!("Keep result was refused: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Cite kept result", move |w| {
            let typed = look::field_text(w, id);
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let prepared = (|| -> Result<(String, ObjectRef, Decision), String> {
                let item = super::openness::named(&shared, &typed)?;
                let path = selected_kept(&shared)
                    .ok_or("select a kept result first: Keep result selects the one it keeps")?;
                let session = shared.session.borrow();
                let object = reference(&session, &path)?;
                let decision = super::openness::cited(&session, &item, &object)?;
                Ok((item, object, decision))
            })();
            let (item, object, decision) = match prepared {
                Ok(prepared) => prepared,
                Err(why) => return v.say(w, format!("Cite kept result was refused: {why}")),
            };
            apply_edit(
                w,
                &v,
                &shared,
                "Cite kept result",
                Edit::Dependency(DependencyChange::Record(Box::new(decision))),
            );
            let recorded = shared
                .session
                .borrow()
                .review()
                .decision(&item)
                .is_some_and(|d| d.evidence.contains(&object));
            if recorded {
                let said = trail(&shared.session.borrow(), &item);
                v.say(w, said);
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Follow decision", move |w| {
            let typed = look::field_text(w, id);
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let said = match super::openness::named(&shared, &typed) {
                Ok(item) => trail(&shared.session.borrow(), &item),
                Err(why) => format!("Follow decision: {why}"),
            };
            v.say(w, said);
        });
    }
    let v = view.clone();
    look::status(w, section, "Kept result", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let session = shared.session.borrow();
        let count = session
            .sources()
            .keys()
            .filter(|p| p.starts_with(DIRECTORY))
            .count();
        Arc::from(match selected_kept(&shared) {
            Some(path) => followed(&session, &path),
            None => format!("{count} kept result(s) · select one to follow it to its inputs"),
        })
    });
}

#[cfg(test)]
mod tests {
    use lince_ailuros_project::jobs::{Capability, JobKind, Jobs, Running};

    use super::*;
    use crate::driver::ailuros_project::openness::{
        accepting, cited, declared, holding, native_check,
    };

    /// The native comparison, offered as the Castle's runner offers it.
    struct Native;

    impl Jobs for Native {
        fn capabilities(&self) -> Vec<Capability> {
            vec![Capability::available(JobKind::NativeBench.id())]
        }

        fn dispatch(&self, _spec: &JobSpec) -> Result<Running, Error> {
            Err(Error::Refused("solved here".to_owned()))
        }

        fn cancel(&self, _running: &Running) -> Result<(), Error> {
            Ok(())
        }
    }

    fn apply(session: &mut Session, change: DependencyChange) {
        let preview = session
            .preview(&Edit::Dependency(change))
            .expect("the change previews");
        session.apply(preview).expect("the change applies");
    }

    /// The native check's result is kept with everything that reproduces it, derived from the
    /// files it read and with no local path; a decision cites it; the project saved and reopened
    /// with no tool follows the decision to the same inputs, and an input moved there is named.
    #[test]
    fn a_kept_result_reproduces_and_a_decision_is_followed_to_its_inputs_after_reopening() {
        let mut session = super::super::validated(
            super::super::EXAMPLE.to_vec(),
            super::super::EXAMPLE_NAME,
        )
        .expect("the embedded example opens")
        .session;
        let item = declared(
            "vendor-erc",
            "proprietary",
            "prohibited",
            "1",
            "compare the copper with the sheet",
            "native implementation comparison",
            "https://example.invalid/erc",
        )
        .expect("typed");
        apply(&mut session, DependencyChange::Add(Box::new(item)));
        let decision = accepting("vendor-erc", "", "", "", "builder").expect("typed");
        apply(&mut session, DependencyChange::Record(Box::new(decision)));

        let (target, _) = native_check(&mut session, &Native).expect("the native check lands");
        let result = holding(&session, &target).expect("current");
        let record = kept(&session, &result).expect("the result is kept");
        assert!(record.path.starts_with(DIRECTORY) && record.path.ends_with(".json"));
        let read = session.evidence(&result).expect("evidence").read.clone();
        assert_eq!(record.inputs, read.keys().cloned().collect::<Vec<_>>());
        let value: Value = serde_json::from_slice(&record.bytes).expect("JSON");
        assert_eq!(value["schema"], json!(SCHEMA));
        assert_eq!(value["recipe"]["kind"], json!(JobKind::NativeBench.id()));
        assert_eq!(value["read"], json!(read));
        assert_eq!(value["input_order"], json!(read.keys().collect::<Vec<_>>()));
        assert_eq!(value["fixture"], json!(jobs::read_digest(&read)));
        assert_eq!(value["build"]["version"], json!(env!("CARGO_PKG_VERSION")));
        assert_eq!(value["provider"]["model"], json!(JobKind::NativeBench.model()));
        assert_eq!(value["seed"], Value::Null);
        assert!(value["expected"]["as_drawn"]["sheet"].is_string(), "{value}");
        assert!(value["observed"].as_array().is_some_and(|a| !a.is_empty()), "{value}");
        assert_eq!(
            value["first_divergence"],
            Value::Null,
            "the example's implementations agree"
        );
        assert!(
            value["artifacts"]["as-wired.json"]
                .as_str()
                .is_some_and(|d| d.len() == 64)
        );
        let text = String::from_utf8(record.bytes.clone()).expect("text");
        assert!(!text.contains("\"/"), "no local path is stored: {text}");

        assert_eq!(keep(&mut session, &record), Ok(true));
        assert_eq!(
            keep(&mut session, &record),
            Ok(false),
            "the same record is kept once"
        );
        let staged = session.sources().get(&record.path).expect("staged");
        assert_eq!(staged.role, Role::Derived);
        let object = reference(&session, &record.path).expect("a reference");
        let decision = cited(&session, "vendor-erc", &object).expect("cited");
        apply(&mut session, DependencyChange::Record(Box::new(decision)));
        let here = trail(&session, "vendor-erc");
        assert!(here.contains(&format!("holds · {}", record.path)), "{here}");

        // Saved, then reopened from the archive alone: the ledger and its outputs are gone, and
        // the decision still follows to the same inputs.
        let dir = std::env::temp_dir().join(format!("lince-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let file = dir.join("kept.ailuros");
        session.save_revision(&file, lince_ailuros_package::write::Expectation::absent())
            .expect("save the draft including the decision")
            .receipt()
            .expect("a new revision");
        let bytes = std::fs::read(&file).expect("read back");
        let _ = std::fs::remove_dir_all(&dir);
        let mut reopened = super::super::validated(bytes, "kept.ailuros")
            .expect("it reopens")
            .session;
        let there = trail(&reopened, "vendor-erc");
        assert!(there.contains(&format!("holds · {}", record.path)), "{there}");
        for input in read.keys() {
            assert!(there.contains(&format!("{input} ")), "{input} in {there}");
        }
        assert!(
            !there.contains("moved to") && !there.contains(" gone"),
            "{there}"
        );

        let moved = read.keys().next().expect("an input").clone();
        let mut changed = reopened.bytes_of(&moved).expect("staged").to_vec();
        changed.push(b'\n');
        reopened
            .stage_source(&moved, changed, Role::Source)
            .expect("restaged");
        let after = trail(&reopened, "vendor-erc");
        assert!(
            after.contains(&format!("{moved} ")) && after.contains("moved to"),
            "{after}"
        );
    }

    /// Only a result of this Castle's own runs is kept; anything else is refused by name.
    #[test]
    fn a_result_whose_outputs_were_not_seen_is_refused_by_name() {
        let session = super::super::validated(
            super::super::EXAMPLE.to_vec(),
            super::super::EXAMPLE_NAME,
        )
        .expect("the embedded example opens")
        .session;
        let unknown = ObjectRef::new(
            session.project().clone(),
            Vec::new(),
            Discipline::Experiments,
            ObjectKey::Result {
                experiment: "implementations".to_owned(),
                digest: "0".repeat(64),
            },
        )
        .expect("a reference");
        assert!(kept(&session, &unknown).is_err());
        let not_a_result = reference(&session, "evidence/kept/x.json").expect("a reference");
        assert!(
            kept(&session, &not_a_result)
                .unwrap_err()
                .contains("is not a result")
        );
    }
}
