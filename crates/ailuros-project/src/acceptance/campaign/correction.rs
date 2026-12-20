//! Link a physical miss to an identified source, rerun the affected
//! software checks on the new input, then record a distinct physical repeat.
use super::*;
const PROPOSE: &str = "ailuros.correction/1";
const RECHECK: &str = "ailuros.rechecked/1";
pub const PROPOSALS: &str = "requirements/corrections/";
pub const CHECKS: &str = "evidence/rechecks/";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub miss: Link,
    pub plan: Link,
    pub source: String,
    pub digest: String,
    pub change: String,
    pub checks: BTreeSet<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rechecked {
    pub proposal: Link,
    pub source: String,
    pub digest: String,
    pub plan: Link,
    pub members: Pins,
    pub findings: Vec<String>,
}
fn path(id: &str) -> String {
    format!("{PROPOSALS}{id}.json")
}
fn tested(plan: &str) -> String {
    format!("{CHECKS}{plan}.json")
}

pub fn deviations(p: &Plan, d: &Decision) -> String {
    let Some([a, b]) = d.interval else {
        return "No measured interval.".into();
    };
    let unit = &p.rule.unit;
    let mut lines = vec![];
    let mut margin =
        |label: &str, x: f64, y: f64| lines.push(format!("{label} · {x:+.6}…{y:+.6} {unit}"));
    match p.rule.limit {
        Limit::AtMost(v) => margin("Measurement minus ceiling", a - v, b - v),
        Limit::AtLeast(v) => margin("Measurement minus floor", a - v, b - v),
        Limit::Between(l, h) => {
            margin("Measurement minus floor", a - l, b - l);
            margin("Measurement minus ceiling", a - h, b - h)
        }
    }
    if let Some(y) = &p.prediction {
        margin(
            "Measurement minus prediction",
            a - y.interval[1],
            b - y.interval[0],
        );
        lines.push(if a > y.interval[1] || b < y.interval[0] {
            "Disjoint prediction and measurement".into()
        } else {
            "Prediction and measurement overlap".into()
        })
    }
    lines.join("\n")
}
pub fn propose(
    s: &mut Session,
    id: &str,
    run: &str,
    source: String,
    change: String,
    additional: &str,
) -> Result<String, String> {
    name(id)?;
    label("a proposed correction", &change)?;
    let (r, p) = observation(s, run)?;
    let d = decide(&p, Some(&r));
    if d.status != Status::Failed {
        return Err("Select an actual missed limit.".into());
    }
    let digest = p
        .build
        .inputs
        .get(&source)
        .ok_or("Choose a source read by the failed trial.")?
        .clone();
    if s.sources()
        .get(&source)
        .is_none_or(|v| v.role != Role::Source || v.digest != digest)
    {
        return Err(
            "Record the proposed change against the original source before editing it.".into(),
        );
    }
    let affected = s.affected_by(std::slice::from_ref(&source));
    let mut checks = BTreeSet::from(["sources.valid".into(), "dependencies.adoption".into()]);
    checks.extend(
        additional
            .split(',')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned),
    );
    let proposed = Proposal {
        miss: Link {
            id: run.into(),
            digest: s.sources()[&Run::path(run)].digest.clone(),
        },
        plan: r.plan,
        source,
        digest,
        change,
        checks,
    };
    keep(s, &path(id), PROPOSE, Role::Source, &proposed)?;
    Ok(format!(
        "Proposed {} · {} tracked dependents · {}\n{}",
        id,
        affected.len(),
        proposed.source,
        deviations(&p, &d)
    ))
}
fn follows(first: &Plan, second: &Plan) -> bool {
    first.mode == second.mode
        && first.course == second.course
        && first.workload == second.workload
        && first.surface == second.surface
        && first.rule == second.rule
        && first.procedure == second.procedure
        && first.build.revision != second.build.revision
}
fn changed(s: &Session, id: &str, after: &Plan) -> Result<(Proposal, Link), String> {
    name(id)?;
    let (p, digest) = read::<Proposal>(s, &path(id), PROPOSE, Role::Source)?;
    let (r, before) = observation(s, &p.miss.id)?;
    if r.plan != p.plan
        || after.predecessor.as_ref() != Some(&p.plan)
        || s.sources()[&Run::path(&r.id)].digest != p.miss.digest
        || decide(&before, Some(&r)).status != Status::Failed
        || !follows(&before, after)
        || before.build.inputs.get(&p.source) != Some(&p.digest)
        || after
            .build
            .inputs
            .get(&p.source)
            .is_none_or(|d| d == &p.digest)
    {
        return Err("Keep the missed trial, change the proposed input, then freeze a repeat with the same conditions and criterion.".into());
    }
    Ok((
        p,
        Link {
            id: id.into(),
            digest,
        },
    ))
}
pub fn recheck(s: &mut Session, id: &str, next: &str) -> Result<String, String> {
    let (p, key) = plan(s, next)?;
    let (proposal, link) = changed(s, id, &p)?;
    p.build.current(s)?;
    sequence::ready(s, &p)?;
    let report = s.check(None).map_err(|e| e.to_string())?;
    let watched = s.affected_by(std::slice::from_ref(&proposal.source));
    if let Some(t) = s.stale_results().iter().find(|o| watched.contains(*o)) {
        return Err(format!(
            "Recompute the affected result {:?} before repeating the trial.",
            t.key
        ));
    }
    let mut findings = vec![];
    for check in &proposal.checks {
        let status = report.status_of(check).unwrap_or(Status::Unrun);
        if status != Status::Passed {
            return Err(format!(
                "{check} · {}. Resolve and rerun this check.",
                status.id()
            ));
        }
        findings.push(format!("{check} · {}", status.id()))
    }
    let source = proposal.source;
    let digest = report
        .read
        .get(&source)
        .ok_or("The rerun did not read the proposed source.")?
        .clone();
    let confirmation = Rechecked {
        proposal: link,
        source,
        digest,
        plan: key,
        members: report.read,
        findings,
    };
    keep(s, &tested(next), RECHECK, Role::Evidence, &confirmation)?;
    Ok(format!(
        "{} · {}. Repeat the measured interval.",
        id,
        confirmation.findings.join(" · ")
    ))
}
/// The new observation cannot be recorded before the repeat has its own
/// current recheck. A changed bound is only a retrospective comparison.
pub fn required(s: &Session, p: &Plan) -> Result<Option<String>, String> {
    let Some(old) = &p.predecessor else {
        return Ok(None);
    };
    let (before, _) = plan(s, &old.id)?;
    let mut failed = false;
    for id in ids(s, RUNS) {
        let (r, _) = observation(s, id)?;
        if r.plan == *old && decide(&before, Some(&r)).status == Status::Failed {
            failed = true;
            break;
        }
    }
    if !failed {
        return Ok(None);
    }
    if before.rule.limit != p.rule.limit {
        return Err(format!(
            "The earlier miss under {} remains open. Repeat it with the original bound and a proposed correction.",
            old.id
        ));
    }
    let (review, _) = read::<Rechecked>(s, &tested(&p.id), RECHECK, Role::Evidence)?;
    let (proposal, link) = changed(s, &review.proposal.id, p)?;
    if review.plan != plan(s, &p.id)?.1
        || review.proposal != link
        || review.source != proposal.source
        || p.build.inputs.get(&review.source) != Some(&review.digest)
        || review.members.get(&review.source) != Some(&review.digest)
        || review.findings.is_empty()
    {
        return Err("Repeat the checks against this plan and corrected revision.".into());
    }
    Ok(Some(format!(
        "{} · original miss {} · {} · {} → {} · {}",
        proposal.change,
        proposal.miss.id,
        review.source,
        proposal.digest,
        review.digest,
        review.findings.join(" · ")
    )))
}

pub fn same_limit(s: &Session, p: &Plan) -> Result<bool, String> {
    let Some(prior) = &p.predecessor else {
        return Ok(false);
    };
    Ok(plan(s, &prior.id)?.0.rule.limit == p.rule.limit)
}
pub(super) fn admit(member: &str, bytes: &[u8], role: Role) -> Result<(), String> {
    if member.starts_with(PROPOSALS) {
        let e: Entry<Proposal> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if role != Role::Source || e.schema != PROPOSE || e.body.checks.is_empty() {
            return Err("Expected a correction proposal and affected checks.".into());
        }
    } else {
        let e: Entry<Rechecked> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if role != Role::Evidence
            || e.schema != RECHECK
            || e.body.findings.is_empty()
            || tested(&e.body.plan.id) != member
        {
            return Err("Expected a completed recheck for this new trial.".into());
        }
    }
    Ok(())
}
