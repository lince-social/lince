use lince_content::bus::RecordId;
use serde_json::{Value as J, json};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LifeRun {
    Simulate(SimRequest),
    Reading { source: Arc<str> },
    Ask(Ask),
}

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

    pub fn following(what: &str, form: J) -> Ask {
        Ask {
            what: what.into(),
            form,
            follow: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answer(pub J);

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimRequest {
    pub proposals: Vec<Proposal>,
    pub span_ms: u64,
    pub evaluations: u64,
    pub wall_ms: Option<u64>,
    pub records: Vec<Arc<str>>,
    pub inputs: Arc<str>,
    pub saved_checks: Option<Arc<str>>,
    pub copied: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimStop {
    End,
    Evaluations,
    Time,
    Restriction,
    Unsupported,
    Request,
    Refused,
    Limit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SimValue {
    Quantity {
        name: Arc<str>,
        value: Option<Arc<str>>,
    },
    Transfer {
        name: Arc<str>,
        revision: i64,
        active: bool,
        published: bool,
        ready: bool,
        levels: Vec<(Arc<str>, i64)>,
    },
}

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimCycle {
    pub kind: SimCycleKind,
    pub rules: Vec<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimReport {
    pub stop: SimStop,
    pub stopped_at_ms: i64,
    pub evaluations: u64,
    pub incomplete: bool,
    pub current: bool,
    pub values: Vec<SimValue>,
    pub failure: Option<SimFailure>,
    pub cycles: Vec<SimCycle>,
    pub unsupported: Vec<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub value: Option<Arc<str>>,
}

impl LifeRun {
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
