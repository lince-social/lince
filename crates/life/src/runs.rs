//! The runs the Life components start (`World::run`, Content's C-122): long work the user can Stop,
//! answered with data. The contract with the Program's adapter, typed, with one source of truth
//! (as [`crate::queries`] and [`crate::actions`]): a component starts a run with [`LifeRun::spec`]; the
//! adapter (`crates/interface/src/adapter/life.rs`) reads the spec with [`LifeRun::parse`], does the
//! work on the Cell and answers with the reply type named here ([`SimReport`], [`Reading`],
//! [`Answer`]), which the component reads with `Reply::get`. A reply is plain data with names already
//! resolved: the component writes the text the user reads.

use lince_content::bus::RecordId;
use serde_json::{Value as J, json};
use std::sync::Arc;

/// A run of the Life components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LifeRun {
    /// Karma's Simulation (K86–K97): the unsaved rules run on a copy of the Cell's data; nothing
    /// is saved. A preview (at most four run at once). It ends with a [`SimReport`].
    Simulate(SimRequest),
    /// A Karma reading (K48, K50): `source` is evaluated on the Cell now, and again when the
    /// Cell's data changes (at most once a second), for as long as the run is under way. Each
    /// value is the run's partial result, a [`Reading`]; the run ends when it is stopped or
    /// forgotten (its hint went), or fails with the refusal.
    Reading { source: Arc<str> },
    /// A question the Cell answers with data ([`Ask`]): it ends with an [`Answer`], or, when it
    /// follows the data, reports each new answer as its partial result until it is stopped.
    Ask(Ask),
}

/// A question a component asks of the Cell, answered with data: `what` names the question (each component's
/// module names its own, with the form it sends and the answer it reads), `form` is a JSON object
/// of what the question needs. With `follow` the answer is given again whenever the Cell's data
/// changes it (at most three at once, then one a second, as a reading), for as long as the run is
/// under way. The Record a question is about is the run's Record.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub what: Arc<str>,
    pub form: J,
    pub follow: bool,
}

impl Eq for Ask {}

impl Ask {
    pub fn new(what: &str, form: J) -> Ask {
        Ask {
            what: what.into(),
            form,
            follow: false,
        }
    }

    /// The same question, answered again as the Cell's data changes.
    pub fn following(what: &str, form: J) -> Ask {
        Ask {
            what: what.into(),
            form,
            follow: true,
        }
    }
}

/// The Cell's answer to an [`Ask`]: plain JSON as the question's module describes it, names
/// already resolved and numbers already written as the Cell writes them.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer(pub J);

/// An unsaved rule a Simulation runs: the rule it edits (none: a new rule), the revision its edit
/// started from, and its texts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub rule: Option<RecordId>,
    pub revision: Option<i64>,
    pub name: Arc<str>,
    pub slug: Arc<str>,
    pub condition: Arc<str>,
    pub threshold: Arc<str>,
    pub consequence: Arc<str>,
}

/// What a Simulation runs (K88).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimRequest {
    /// 1 to 32 unsaved rules.
    pub proposals: Vec<Proposal>,
    /// The simulated span, in ms.
    pub span_ms: u64,
    /// The most rule evaluations (1 to 10,000,000).
    pub evaluations: u64,
    /// The real running span, in ms (at most 12 h); none: no limit.
    pub wall_ms: Option<u64>,
    /// The Records whose final values are wanted, by slug or uid; empty: the rules' targets.
    pub records: Vec<Arc<str>>,
    /// The controlled inputs: a JSON list of the backend's inputs ("quantity", "extension",
    /// "command-response" or "occurrence", each with its "after_ms"), compact.
    pub inputs: Arc<str>,
    /// A saved check set's id.
    pub saved_checks: Option<Arc<str>>,
    /// Checks and limits copied from a Simulation Castle (K95): a JSON object with `checks`,
    /// `checks_start_ms`, `checking`, `steps` and `evidence_bytes` (each optional), compact; none:
    /// the backend's defaults.
    pub copied: Option<Arc<str>>,
}

/// Why a Simulation stopped (K91).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimStop {
    /// It reached the chosen end.
    End,
    /// The rule evaluation limit.
    Evaluations,
    /// The running time limit.
    Time,
    /// A broken restriction.
    Restriction,
    /// Before an action it cannot carry out.
    Unsupported,
    /// By request.
    Request,
    /// After a refused or failed action.
    Refused,
    /// Another limit of the Simulation.
    Limit,
}

/// A Record's final value (K92), named by its head (or a rule's name), else by its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SimValue {
    /// A quantity as the Cell writes it; none: unavailable.
    Quantity {
        name: Arc<str>,
        value: Option<Arc<str>>,
    },
    /// A Transfer's state; `levels`: each Person's agreement level.
    Transfer {
        name: Arc<str>,
        revision: i64,
        active: bool,
        published: bool,
        ready: bool,
        levels: Vec<(Arc<str>, i64)>,
    },
}

/// What shows a restriction broken (K92).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SimWitness {
    Quantity {
        record: Arc<str>,
        expected: Arc<str>,
        found: Arc<str>,
    },
    RefusedRule {
        rule: Arc<str>,
    },
    Other,
}

/// The first broken restriction (K92): the check's name (else its id) and the simulated time, in ms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimFailure {
    pub check: Arc<str>,
    pub at_ms: i64,
    pub witness: SimWitness,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimCycleKind {
    Feedback,
    Settled,
    Recurring,
}

/// Rules that feed each other, by name (K92).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimCycle {
    pub kind: SimCycleKind,
    pub rules: Vec<Arc<str>>,
}

/// A Simulation's result (K91–K93): the reply of [`LifeRun::Simulate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimReport {
    pub stop: SimStop,
    /// When it stopped, in simulated time (ms since the Unix epoch).
    pub stopped_at_ms: i64,
    pub evaluations: u64,
    /// Its coverage is incomplete.
    pub incomplete: bool,
    /// The Cell's data did not change while it ran (K94).
    pub current: bool,
    pub values: Vec<SimValue>,
    pub failure: Option<SimFailure>,
    pub cycles: Vec<SimCycle>,
    /// What the Simulation could not carry out, as the Cell writes it.
    pub unsupported: Vec<Arc<str>>,
}

/// A reading's value now (K48), as the Cell writes it; none: the reading has no value. The partial
/// result of [`LifeRun::Reading`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub value: Option<Arc<str>>,
}

impl LifeRun {
    /// The run's spec, as `World::run` sends it.
    pub fn spec(&self) -> String {
        match self {
            LifeRun::Simulate(r) => {
                let proposals: Vec<J> = r
                    .proposals
                    .iter()
                    .map(|p| json!({ "rule": p.rule, "revision": p.revision, "name": &*p.name, "slug": &*p.slug, "condition": &*p.condition, "threshold": &*p.threshold, "consequence": &*p.consequence }))
                    .collect();
                let inputs: J =
                    serde_json::from_str(&r.inputs).unwrap_or_else(|_| J::Array(Vec::new()));
                let copied: J = r
                    .copied
                    .as_deref()
                    .and_then(|c| serde_json::from_str(c).ok())
                    .unwrap_or(J::Null);
                let records: Vec<&str> = r.records.iter().map(|x| &**x).collect();
                json!({ "life": "simulate", "proposals": proposals, "span_ms": r.span_ms, "evaluations": r.evaluations, "wall_ms": r.wall_ms, "records": records, "inputs": inputs, "saved_checks": r.saved_checks.as_deref(), "copied": copied }).to_string()
            }
            LifeRun::Reading { source } => {
                json!({ "life": "reading", "source": &**source }).to_string()
            }
            LifeRun::Ask(a) => {
                json!({ "life": "ask", "what": &*a.what, "form": &a.form, "follow": a.follow })
                    .to_string()
            }
        }
    }

    /// The Life run a spec names, if it is one (the adapter's side).
    pub fn parse(spec: &str) -> Option<LifeRun> {
        let v: J = serde_json::from_str(spec).ok()?;
        let text = |o: &J, k: &str| o.get(k).and_then(J::as_str).map(Arc::<str>::from);
        match v.get("life")?.as_str()? {
            "reading" => Some(LifeRun::Reading {
                source: text(&v, "source")?,
            }),
            "ask" => Some(LifeRun::Ask(Ask {
                what: text(&v, "what")?,
                form: v.get("form").filter(|f| f.is_object())?.clone(),
                follow: v.get("follow").and_then(J::as_bool).unwrap_or(false),
            })),
            "simulate" => {
                let proposals = v
                    .get("proposals")?
                    .as_array()?
                    .iter()
                    .map(|p| {
                        Some(Proposal {
                            rule: p.get("rule").and_then(J::as_u64),
                            revision: p.get("revision").and_then(J::as_i64),
                            name: text(p, "name")?,
                            slug: text(p, "slug")?,
                            condition: text(p, "condition")?,
                            threshold: text(p, "threshold")?,
                            consequence: text(p, "consequence")?,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                let records = v
                    .get("records")?
                    .as_array()?
                    .iter()
                    .map(|r| r.as_str().map(Arc::<str>::from))
                    .collect::<Option<Vec<_>>>()?;
                Some(LifeRun::Simulate(SimRequest {
                    proposals,
                    span_ms: v.get("span_ms")?.as_u64()?,
                    evaluations: v.get("evaluations")?.as_u64()?,
                    wall_ms: v.get("wall_ms").and_then(J::as_u64),
                    records,
                    inputs: v.get("inputs").filter(|i| i.is_array())?.to_string().into(),
                    saved_checks: text(&v, "saved_checks"),
                    copied: v
                        .get("copied")
                        .filter(|c| c.is_object())
                        .map(|c| c.to_string().into()),
                }))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_run_round_trips() {
        let all = [
            LifeRun::Reading { source: r#"extension(@x, "ns", "p")"#.into() },
            LifeRun::Simulate(SimRequest {
                proposals: vec![
                    Proposal { rule: None, revision: None, name: "Meet a practice Need".into(), slug: "practice-rule".into(), condition: "@instinct-note".into(), threshold: "<0".into(), consequence: "@instinct-note = 0".into() },
                    Proposal { rule: Some(11), revision: Some(7), name: "Pay".into(), slug: "".into(), condition: "@balance * freq(@weekly)".into(), threshold: ">0".into(), consequence: "@target: command(\"echo \\\"hi\\\"\")".into() },
                ],
                span_ms: 60_000,
                evaluations: 100,
                wall_ms: Some(5_000),
                records: vec!["instinct-note".into()],
                inputs: r#"[{"kind":"quantity","after_ms":0,"record":"instinct-note","value":{"scale":0,"value":"-2"}}]"#.into(),
                saved_checks: Some("checks-1".into()),
                copied: Some(r#"{"checks":[],"checks_start_ms":5,"steps":10000,"evidence_bytes":4096}"#.into()),
            }),
            LifeRun::Simulate(SimRequest { proposals: Vec::new(), span_ms: 1, evaluations: 1, wall_ms: None, records: Vec::new(), inputs: "[]".into(), saved_checks: None, copied: None }),
            LifeRun::Ask(Ask::new("karma.suggest", json!({ "kind": 0, "text": "sum(@ba" }))),
            LifeRun::Ask(Ask::following("karma.history", json!({ "limit": 10 }))),
        ];
        for r in all {
            assert_eq!(LifeRun::parse(&r.spec()), Some(r.clone()), "{}", r.spec());
        }
        assert_eq!(
            LifeRun::parse(r#"{"life":"timer","running":true}"#),
            None,
            "an action is not a run"
        );
        assert_eq!(LifeRun::parse(r#"{"boards":"search"}"#), None);
        assert_eq!(LifeRun::parse("not json"), None);
    }
}
