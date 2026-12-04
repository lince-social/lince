//! Life's runs (`lince_life::runs`, Content's C-122) on the adapter's runs (`super::super::runs`,
//! P-76): Karma's Simulation and its readings.
//!
//! A Simulation is the engine's `PreviewKarmaProposal`, awaited inside the run's own task: the
//! Simulation service copies the Cell's data, steps the copy and yields after every step, so the
//! adapter's Stop (the task aborted) ends the work at its next await and its temporary copy goes
//! with it. Its report comes back as Life's typed [`SimReport`], with names resolved here (a
//! Record's head, a rule's name, else the id), so the component holds no list of Records to name them.
//! While it runs, the service reports each step ([`step_progress`]): the evaluations done of the
//! run's limit and the simulated day reached, which the Simulation panel shows as its bar and text.
//!
//! A reading is `PreviewKarmaReading`, evaluated at once and again whenever the Cell's data
//! changes, for as long as the run is under way: each new value is the run's partial result. It
//! waits for a change first and only then for its turn ([`hold`]): three changes are followed at
//! once and one more each second, so a change after a quiet moment shows at once and a stream of
//! changes costs one evaluation a second. Nothing runs while the data rests.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use engine::actions::Action;
use engine::karma_preview::{
    Limits, Progress as SimProgress, ProgressObserver, ProposedRule, Report, Request,
};
use lince_life::runs::{
    LifeRun, Reading, SimCycle, SimCycleKind, SimFailure, SimReport, SimRequest, SimStop, SimValue,
    SimWitness,
};
use nucleus::karma::rule_field::{RuleFieldInput, RuleIdentity};
use serde_json::{Value as J, json};

use super::super::runs::{PROGRESS_EVERY, Run, RunCtx, Work};
use crate::bus::{Progress, Reply};

/// A reading follows the Cell's changes at most this often, once its burst is spent (K48).
const READING_EVERY: Duration = Duration::from_secs(1);
/// How many changes a reading follows at once after a quiet moment. One is not enough: a change
/// that matters is seldom the only data event — a write is often two, and an earlier write's
/// event may still be on its way when the hint opens — and whatever came first would make the
/// change itself wait out the second (LF-28).
const READING_BURST: u32 = 3;

/// How long a change seen at `now` waits before the reading is evaluated again. `due` is when
/// the changes followed so far would have been due at one a second (`None`: none followed yet —
/// the evaluation a reading starts with is its hint opening and does not count); a change may
/// come up to [`READING_BURST`] − 1 seconds ahead of that.
pub(super) fn hold(due: Option<Instant>, now: Instant) -> Duration {
    let ahead = READING_EVERY * (READING_BURST - 1);
    due.and_then(|due| due.checked_sub(ahead))
        .map_or(Duration::ZERO, |at| at.saturating_duration_since(now))
}

/// When the next change is due at one a second, after one was followed at `now`.
pub(super) fn due_after(due: Option<Instant>, now: Instant) -> Instant {
    due.map_or(now, |due| due.max(now)) + READING_EVERY
}

/// Life's run parser, for `runs::RUNNERS`: `None` for another component's spec.
pub fn run(
    spec: &str,
    record: Option<&str>,
    uid: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>> {
    Some(match LifeRun::parse(spec)? {
        LifeRun::Simulate(request) => {
            simulation(&request, uid).map(|r| Box::new(Simulate(r)) as Box<dyn Run>)
        }
        LifeRun::Reading { source } => Ok(Box::new(Read(source, record.map(str::to_string)))),
        LifeRun::Ask(ask) => Ok(Box::new(super::asks::Asked {
            ask,
            record: record.map(str::to_string),
        })),
    })
}

/// The backend's request of a Simulation: each proposed rule by its uid, the form's limits, the
/// copied checks and limits; checked as the backend checks it (K89).
pub fn simulation(r: &SimRequest, uid: &dyn Fn(u64) -> Option<String>) -> Result<Request, String> {
    let text = |s: &Arc<str>| RuleFieldInput::Text {
        source: s.to_string(),
    };
    let mut proposals = Vec::with_capacity(r.proposals.len());
    for p in &r.proposals {
        let rule = match p.rule {
            Some(id) => Some(uid(id).ok_or("Rule not found")?),
            None => None,
        };
        proposals.push(ProposedRule {
            identity: Some(RuleIdentity {
                name: p.name.to_string(),
                slug: p.slug.to_string(),
            }),
            rule,
            expected_revision: p.revision,
            fields: [text(&p.condition), text(&p.threshold), text(&p.consequence)],
        });
    }
    let copied: J = match r.copied.as_deref() {
        Some(c) => serde_json::from_str(c)
            .map_err(|e| format!("Invalid Simulation checks and limits: {e}"))?,
        None => J::Null,
    };
    let part = |key: &str| copied.get(key).filter(|v| !v.is_null()).cloned();
    let defaults = Limits::default();
    let limits = Limits {
        horizon_ms: r.span_ms,
        rule_evaluations: r.evaluations,
        wall_time_ms: r.wall_ms,
        steps: part("steps")
            .and_then(|v| v.as_u64())
            .unwrap_or(defaults.steps),
        evidence_bytes: part("evidence_bytes")
            .and_then(|v| v.as_u64())
            .unwrap_or(defaults.evidence_bytes),
    };
    let bad_checks = |e: serde_json::Error| format!("Invalid Simulation checks: {e}");
    let request = Request {
        proposals,
        limits,
        inputs: serde_json::from_str(&r.inputs)
            .map_err(|e| format!("Invalid controlled inputs: {e}"))?,
        records: r.records.iter().map(|x| x.to_string()).collect(),
        quantity_basis: Default::default(),
        checks: part("checks")
            .map(serde_json::from_value)
            .transpose()
            .map_err(bad_checks)?
            .unwrap_or_default(),
        saved_checks: r.saved_checks.as_deref().map(str::to_string),
        checks_start_ms: part("checks_start_ms").and_then(|v| v.as_i64()),
        checking: part("checking")
            .map(serde_json::from_value)
            .transpose()
            .map_err(bad_checks)?
            .unwrap_or_default(),
    };
    request.validate().map_err(|e| e.to_string())?;
    Ok(request)
}

/// A Simulation ready to run.
struct Simulate(Request);

impl Run for Simulate {
    /// A preview: at most four run at once.
    fn preview(&self) -> bool {
        true
    }

    fn start(self: Box<Self>, engine: Arc<engine::Engine>, ctx: RunCtx) -> Work {
        Box::pin(async move {
            let preview = engine.act(Action::PreviewKarmaProposal { request: self.0 }, None);
            let outcome = engine::karma_preview::with_progress(step_progress(ctx), preview)
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()))?;
            let Some(data) = outcome.data else {
                return Ok(None);
            };
            let report: Report = serde_json::from_value(data)
                .map_err(|e| Arc::<str>::from(format!("Could not read Simulation result: {e}")))?;
            let names = names(&engine, &report).await;
            Ok(Some(Reply::new(sim_report(&report, &names))))
        })
    }
}

/// Hears the Simulation service after each step of a run and passes on how far it got
/// ([`sim_progress`]). A run can take millions of steps, and the adapter sends at most one
/// progress per [`PROGRESS_EVERY`] anyway: no more than that is made here, so the other steps
/// cost a look at the clock.
fn step_progress(ctx: RunCtx) -> ProgressObserver {
    let last = Mutex::new(None::<Instant>);
    Arc::new(move |step: SimProgress| {
        let now = Instant::now();
        {
            let Ok(mut last) = last.lock() else { return };
            if last.is_some_and(|at| now.duration_since(at) < PROGRESS_EVERY) {
                return;
            }
            *last = Some(now);
        }
        ctx.progress(sim_progress(&step));
    })
}

/// A Simulation's step as the run's progress, in the unit Life's Simulation panel writes
/// ("{done} of {total} evaluations"): the Rule evaluations done of the run's limit, with the
/// simulated day reached as its note (the first day is day 1). No partial result: a Simulation's
/// report exists only at its end.
pub fn sim_progress(step: &SimProgress) -> Progress {
    const DAY_MS: u64 = 86_400_000;
    Progress {
        done: step.evaluations,
        total: step.evaluation_limit,
        note: Some(Arc::from(format!("day {}", step.elapsed_ms / DAY_MS + 1))),
        partial: None,
    }
}

/// A reading that follows the Cell's data; on a rule, its tokens are read from the Records the
/// rule's saved bindings give them (K49).
struct Read(Arc<str>, Option<String>);

impl Run for Read {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, ctx: RunCtx) -> Work {
        Box::pin(async move {
            let mut shown: Option<Option<Arc<str>>> = None;
            let mut due: Option<Instant> = None;
            loop {
                let source = match &self.1 {
                    Some(rule) => super::karma::bound(&engine, rule, &self.0).await,
                    None => self.0.to_string(),
                };
                let value = reading(&engine, &source).await?;
                if shown.as_ref() != Some(&value) {
                    ctx.progress(Progress {
                        partial: Some(Reply::new(Reading {
                            value: value.clone(),
                        })),
                        ..Progress::default()
                    });
                    shown = Some(value);
                }
                ctx.changed().await;
                let wait = hold(due, Instant::now());
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                due = Some(due_after(due, Instant::now()));
            }
        })
    }
}

/// A reading's value now, as the Cell writes it; its refusal otherwise.
async fn reading(engine: &engine::Engine, source: &str) -> Result<Option<Arc<str>>, Arc<str>> {
    let outcome = engine
        .act(
            Action::PreviewKarmaReading {
                source: source.to_string(),
            },
            None,
        )
        .await
        .map_err(|e| Arc::<str>::from(e.to_string()))?;
    Ok(outcome
        .data
        .as_ref()
        .and_then(|d| d.get("value"))
        .and_then(J::as_str)
        .map(Arc::from))
}

/// The names the report's ids go by: every readable rule's name, and the head of each Record the
/// report names.
async fn names(engine: &engine::Engine, report: &Report) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Ok(rules) = protein_rows(engine, json!({ "source": "karma_rule" })).await {
        for r in &rules {
            if let (Some(uid), Some(name)) = (
                r.get("uid").and_then(J::as_str),
                r.get("name").and_then(J::as_str),
            ) && !name.is_empty()
            {
                out.insert(uid.to_string(), name.to_string());
            }
        }
    }
    let mut records: Vec<&str> = Vec::new();
    for v in &report.final_values {
        records.push(&v.record);
        records.extend(
            v.transfer
                .iter()
                .flat_map(|t| t.participants.keys().map(String::as_str)),
        );
    }
    if let Some(nucleus::simulation::Witness::Quantity { record, .. }) =
        report.first_failure.as_ref().map(|f| &f.witness)
    {
        records.push(record.as_str());
    }
    records.sort_unstable();
    records.dedup();
    for uid in records {
        if out.contains_key(uid) {
            continue;
        }
        let query = json!({ "source": "record", "where": [{ "uid_eq": uid }], "fields": ["uid", "head"], "limit": 1 });
        if let Ok(rows) = protein_rows(engine, query).await
            && let Some(head) = rows.first().and_then(|r| r.get("head")).and_then(J::as_str)
            && !head.is_empty()
        {
            out.insert(uid.to_string(), head.to_string());
        }
    }
    out
}

async fn protein_rows(engine: &engine::Engine, query: J) -> Result<Vec<J>, String> {
    let protein: protein::Protein = serde_json::from_value(query).map_err(|e| e.to_string())?;
    protein::execute(&engine.store, &protein)
        .await
        .map_err(|e| e.to_string())
}

/// The backend's report as Life's typed reply (K91–K93), ids named by `names`.
pub fn sim_report(report: &Report, names: &HashMap<String, String>) -> SimReport {
    use nucleus::execution::causal::CycleKind;
    use nucleus::simulation::{Stop, Witness};
    let name = |uid: &str| Arc::<str>::from(names.get(uid).map_or(uid, String::as_str));
    let stop = match &report.stop {
        Stop::HorizonReached {} => SimStop::End,
        Stop::RuleEvaluationBudget {} => SimStop::Evaluations,
        Stop::WallTimeBudget {} => SimStop::Time,
        Stop::CheckFailed { .. } => SimStop::Restriction,
        Stop::UnsupportedEffect { .. } => SimStop::Unsupported,
        Stop::Cancelled {} => SimStop::Request,
        Stop::ExecutionError { .. } => SimStop::Refused,
        _ => SimStop::Limit,
    };
    let values = report
        .final_values
        .iter()
        .map(|v| match &v.transfer {
            Some(t) => SimValue::Transfer {
                name: name(&v.record),
                revision: i64::try_from(t.revision).unwrap_or(i64::MAX),
                active: t.active,
                published: t.published,
                ready: t.ready,
                levels: t
                    .participants
                    .iter()
                    .map(|(person, p)| (name(person), i64::from(p.guard.level)))
                    .collect(),
            },
            None => SimValue::Quantity {
                name: name(&v.record),
                value: v.quantity.as_ref().map(|q| q.value.to_string().into()),
            },
        })
        .collect();
    let failure = report.first_failure.as_ref().map(|f| SimFailure {
        check: Arc::from(if f.check.options.name.is_empty() {
            f.check.id.as_str()
        } else {
            f.check.options.name.as_str()
        }),
        at_ms: f.virtual_ms,
        witness: match &f.witness {
            Witness::Quantity {
                record,
                expected,
                observed,
            } => SimWitness::Quantity {
                record: name(record.as_str()),
                expected: expected.value.to_string().into(),
                found: observed.value.to_string().into(),
            },
            Witness::RefusedRule { occurrence, .. } => SimWitness::RefusedRule {
                rule: name(&occurrence.rule_uid),
            },
            _ => SimWitness::Other,
        },
    });
    let cycles = report
        .cycles
        .iter()
        .map(|c| SimCycle {
            kind: match c.kind {
                CycleKind::Feedback => SimCycleKind::Feedback,
                CycleKind::SettledFeedback => SimCycleKind::Settled,
                CycleKind::TimedRecurrence => SimCycleKind::Recurring,
            },
            rules: c.rules.iter().map(|r| name(r)).collect(),
        })
        .collect();
    SimReport {
        stop,
        stopped_at_ms: report.stopped_at_ms,
        evaluations: report.evaluations,
        incomplete: report.incomplete,
        current: report.source_current,
        values,
        failure,
        cycles,
        unsupported: report
            .unsupported
            .iter()
            .map(|u| Arc::from(u.as_str()))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_life::runs::Proposal;

    fn request() -> SimRequest {
        SimRequest {
            proposals: vec![
                Proposal { rule: None, revision: None, name: "Meet a practice Need".into(), slug: "practice-rule".into(), condition: "@instinct-note".into(), threshold: "<0".into(), consequence: "@instinct-note = 0".into() },
                Proposal { rule: Some(11), revision: Some(4), name: "Pay".into(), slug: "pay".into(), condition: "@balance".into(), threshold: ">0".into(), consequence: "@savings".into() },
            ],
            span_ms: 60_000,
            evaluations: 100,
            wall_ms: Some(5_000),
            records: vec!["instinct-note".into()],
            inputs: r#"[{"kind":"quantity","after_ms":0,"record":"instinct-note","value":{"scale":0,"value":"-2"}},{"kind":"occurrence","after_ms":10,"proposal":0}]"#.into(),
            saved_checks: None,
            copied: None,
        }
    }

    #[test]
    fn a_simulation_becomes_the_backends_request() {
        let uid = |id: u64| (id == 11).then(|| "k_pay".to_string());
        let r = simulation(&request(), &uid).expect("a request");
        assert_eq!(r.proposals.len(), 2);
        assert_eq!(
            (
                r.proposals[0].rule.as_deref(),
                r.proposals[1].rule.as_deref(),
                r.proposals[1].expected_revision
            ),
            (None, Some("k_pay"), Some(4))
        );
        assert!(
            matches!(&r.proposals[1].fields[0], RuleFieldInput::Text { source } if source == "@balance")
        );
        assert_eq!(
            (
                r.limits.horizon_ms,
                r.limits.rule_evaluations,
                r.limits.wall_time_ms
            ),
            (60_000, 100, Some(5_000))
        );
        assert_eq!(
            (r.limits.steps, r.limits.evidence_bytes),
            (Limits::default().steps, Limits::default().evidence_bytes),
            "the backend's own when none were copied"
        );
        assert_eq!(
            (r.inputs.len(), r.records.clone()),
            (2, vec!["instinct-note".to_string()])
        );
        assert_eq!(
            simulation(&request(), &|_| None).map(|_| ()),
            Err("Rule not found".into())
        );
        let bad = SimRequest {
            inputs: r#"[{"kind":"wish"}]"#.into(),
            ..request()
        };
        assert!(
            simulation(&bad, &uid).is_err_and(|e| e.starts_with("Invalid controlled inputs: "))
        );
        let late = SimRequest {
            inputs: r#"[{"kind":"occurrence","after_ms":60001,"proposal":0}]"#.into(),
            ..request()
        };
        assert!(
            simulation(&late, &uid)
                .is_err_and(|e| e.contains("Invalid Simulation limits or input time")),
            "K89"
        );
        let copied = SimRequest {
            copied: Some(
                r#"{"checks":[],"checks_start_ms":7,"steps":20000,"evidence_bytes":8192}"#.into(),
            ),
            ..request()
        };
        let r = simulation(&copied, &uid).expect("with copied limits");
        assert_eq!(
            (r.limits.steps, r.limits.evidence_bytes, r.checks_start_ms),
            (20_000, 8_192, Some(7))
        );
    }

    /// K48, LF-28: after a quiet moment three changes are followed at once; a stream of changes
    /// is followed once a second; a quiet moment gives the burst back.
    #[test]
    fn a_reading_follows_three_changes_at_once_and_then_one_a_second() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let ms = Duration::from_millis;
        let (mut due, mut now, mut evaluated) = (None, t0, Vec::new());
        for _ in 0..6 {
            now += hold(due, now);
            due = Some(due_after(due, now));
            evaluated.push(now - t0);
        }
        assert_eq!(
            evaluated,
            [ms(0), ms(0), ms(0), ms(1_000), ms(2_000), ms(3_000)]
        );
        assert_eq!(hold(None, t0), Duration::ZERO);
        assert_eq!(hold(Some(due_after(None, t0)), t0 + ms(10)), Duration::ZERO);
        let spent = due;
        assert_eq!(hold(spent, now + ms(10)), ms(990));
        assert_eq!(hold(spent, now + ms(1_000)), Duration::ZERO);
        let (mut due, mut now) = (spent, now + ms(3_000));
        for _ in 0..3 {
            assert_eq!(hold(due, now), Duration::ZERO);
            due = Some(due_after(due, now));
            now += ms(1);
        }
        assert!(hold(due, now) > ms(900));
    }

    /// A step of the Simulation service reads on the panel as evaluations and a simulated day.
    #[test]
    fn a_simulations_step_is_evaluations_of_the_limit_and_the_day_reached() {
        const DAY_MS: u64 = 86_400_000;
        let step = |evaluations, elapsed_ms| SimProgress {
            evaluations,
            evaluation_limit: 100,
            elapsed_ms,
            horizon_ms: 30 * DAY_MS,
        };
        let first = sim_progress(&step(0, 0));
        assert_eq!(
            (
                first.done,
                first.total,
                first.note.as_deref(),
                first.partial.is_none()
            ),
            (0, 100, Some("day 1"), true)
        );
        let later = sim_progress(&step(30, 11 * DAY_MS + 5));
        assert_eq!(later.fraction(), Some(0.3));
        assert_eq!(
            lince_life::karma::sim::progress_text(&later),
            "30 of 100 evaluations · day 12"
        );
    }

    #[test]
    fn specs_of_other_components_are_not_lifes() {
        assert!(run(r#"{"boards":"search"}"#, None, &|_| None).is_none());
        assert!(run("not json", None, &|_| None).is_none());
        assert!(
            run(
                &LifeRun::Reading {
                    source: "sum(@balance, 30d)".into()
                }
                .spec(),
                None,
                &|_| None
            )
            .is_some_and(|r| r.is_ok())
        );
        let sim = LifeRun::Simulate(request()).spec();
        assert!(
            run(&sim, None, &|_| None).is_some_and(|r| r.is_err()),
            "its rule is unknown to this run"
        );
        assert!(
            run(&sim, None, &|_| Some("k_pay".into()))
                .is_some_and(|r| r.is_ok_and(|run| run.preview())),
            "a Simulation is a preview"
        );
    }

    #[test]
    fn a_report_is_named_and_typed() {
        let data = json!({
            "draft": "d", "source": "s", "source_current": true, "start_ms": 0, "requested_until_ms": 60000, "stopped_at_ms": 60000,
            "stop": {"kind": "horizon-reached"}, "evaluations": 3,
            "final_values": [{"record": "r_note", "quantity": {"value": {"scale": 0, "value": "0"}, "unit": null}}, {"record": "r_other", "quantity": null}],
            "first_failure": null, "cycles": [{"id": "c1", "kind": "feedback", "cell": "current", "rules": ["k_pay", "k_x"], "steps": [], "truncated": false, "repetitions": 1}], "coverage": [], "incomplete": false,
            "unsupported": ["A resulting action failed"], "assumptions": []
        });
        let report: Report = serde_json::from_value(data).expect("the backend's report reads");
        let names: HashMap<String, String> = [
            ("r_note".to_string(), "Practice note".to_string()),
            ("k_pay".to_string(), "Pay".to_string()),
        ]
        .into();
        let r = sim_report(&report, &names);
        assert_eq!(
            (
                r.stop,
                r.stopped_at_ms,
                r.evaluations,
                r.incomplete,
                r.current
            ),
            (SimStop::End, 60_000, 3, false, true)
        );
        assert_eq!(
            r.values,
            vec![
                SimValue::Quantity {
                    name: "Practice note".into(),
                    value: Some("0".into())
                },
                SimValue::Quantity {
                    name: "r_other".into(),
                    value: None
                }
            ]
        );
        assert_eq!(
            r.cycles,
            vec![SimCycle {
                kind: SimCycleKind::Feedback,
                rules: vec!["Pay".into(), "k_x".into()]
            }],
            "a rule's name, else its id"
        );
        assert_eq!(
            r.unsupported,
            vec![Arc::<str>::from("A resulting action failed")]
        );
        assert_eq!(
            lince_life::karma::sim::headline(&r),
            "Reached the chosen end at 1970-01-01 00:01:00 UTC · 3 evaluations"
        );
    }
}
