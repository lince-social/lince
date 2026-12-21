//! Four independent views of a frozen criterion. The original observation
//! and verdict remain readable when the measured configuration changes.
//! A prediction, even one within the limit, has no path to a trial pass.
use super::*;
use crate::requirements::{Requirement, TraceKind};

pub struct Dossier {
    pub plan: Plan,
    pub identity: Link,
    pub observations: Vec<Run>,
    pub defects: Vec<String>,
    pub historical: Option<String>,
}
impl Dossier {
    pub fn open(s: &Session, id: &str) -> Result<Self, String> {
        let (p, identity) = plan(s, id)?;
        let mut observations = Vec::new();
        let mut defects = Vec::new();
        for key in ids(s, RUNS) {
            match observation(s, key) {
                Ok((r, _)) if r.plan == identity => observations.push(r),
                Ok(_) => (),
                Err(e) => defects.push(format!("{key} · unreadable observation · {e}")),
            }
        }
        let historical = p
            .build
            .current(s)
            .and_then(|_| {
                if let Some(g) = &p.safety {
                    g.current(s, &p)
                } else {
                    Ok(())
                }
            })
            .err();
        Ok(Self {
            plan: p,
            identity,
            observations,
            defects,
            historical,
        })
    }
    pub fn requirement(&self) -> String {
        let p = &self.plan;
        let rule = &p.rule;
        format!(
            "{} · {}\n{} · {} · {:?} {} · {}\n{} · {} · {} · {}\n{} · {}\n{}",
            Plan::path(&p.id),
            self.identity.digest,
            p.mode.label(),
            p.build.revision,
            rule.measure,
            rule.quantity,
            rule.limit.text(&rule.unit),
            p.course,
            p.workload,
            p.surface,
            p.procedure,
            rule.method,
            rule.basis.word(),
            p.build.details()
        )
    }
    pub fn prediction(&self) -> String {
        let p = &self.plan;
        let Some(y) = &p.prediction else {
            return "No prediction supplied. The physical comparison uses the frozen limit.".into();
        };
        let solver = y.solver.as_deref().unwrap_or("no solver declared");
        let [a, b] = y.interval;
        let outcome = p.rule.limit.decide((a, b));
        format!(
            "{a}…{b} {} · {} · {} · {solver} · predicted comparison {} · physical validation requires a measurement",
            p.rule.unit,
            y.basis.word(),
            y.source,
            outcome.id()
        )
    }
    pub fn measurements(&self, selected: &str) -> Result<String, String> {
        let p = &self.plan;
        let mut lines = vec![];
        for r in &self.observations {
            if !selected.is_empty() && r.id != selected {
                continue;
            }
            lines.push(format!(
                "{} · {} · {} · {} · {} · {} ns · {} samples",
                Run::path(&r.id),
                r.instrument,
                r.operator,
                r.recorded,
                r.actual,
                r.duration_ns,
                r.trace.len()
            ));
            lines.push(format!(
                "{} · {} · {} · {}",
                p.sensor,
                p.calibration,
                p.calibration_surface,
                p.rule.basis.word()
            ));
            let interval = decide(p, Some(r));
            let mut selected = BTreeSet::new();
            if let Some([a, b]) = interval.indices {
                selected.extend([a, b])
            }
            for i in selected {
                let x = &r.trace[i];
                lines.push(format!(
                    "Sample {} at {} ns · {} ± {} {}",
                    i + 1,
                    x.ns,
                    x.value,
                    x.error,
                    p.rule.unit
                ));
            }
        }
        if lines.is_empty() {
            if !selected.is_empty() {
                return Err(format!("{selected} has no verified link to {}.", p.id));
            }
            lines.push(format!(
                "Missing measurement for {} · {}.",
                p.id, p.rule.quantity
            ));
        }
        lines.extend(self.defects.iter().cloned());
        Ok(lines.join("\n"))
    }
    /// Decide using every repetition, regardless of the trace displayed.
    pub fn status(&self) -> Status {
        if self.historical.is_some() {
            return Status::Unrun;
        }
        if !self.defects.is_empty() {
            return Status::Blocked;
        }
        let mut status = Status::Unrun;
        for r in &self.observations {
            status = match (status, decide(&self.plan, Some(r)).status) {
                (_, Status::Blocked) => return Status::Blocked,
                (Status::Failed, _) | (_, Status::Failed) => Status::Failed,
                (Status::Inconclusive, _) | (_, Status::Inconclusive | Status::Unrun) => {
                    Status::Inconclusive
                }
                (_, Status::Passed) => Status::Passed,
            }
        }
        status
    }
    pub fn decision(&self) -> String {
        let mut lines = vec![format!(
            "Physical validation for {} · {} · {} observation(s)",
            self.plan.id,
            self.status().id(),
            self.observations.len()
        )];
        if let Some(reason) = &self.historical {
            lines.push(format!("Historical results only · {reason}"))
        }
        if self.observations.is_empty() {
            lines.push("Missing physical trial. A prediction leaves this claim open.".into())
        }
        lines.extend(self.defects.iter().cloned());
        for r in &self.observations {
            let d = decide(&self.plan, Some(r));
            lines.push(format!(
                "{} · {}\n{}",
                r.id,
                d.summary(&self.plan),
                correction::deviations(&self.plan, &d)
            ))
        }
        lines.join("\n")
    }
}

/// Inspect direct links through a trial source. Never infer a requirement
/// from matching words, and never silently apply a new limit to an old run.
pub fn trace(s: &Session, r: &Requirement) -> String {
    let mut lines = vec![format!("{} · {}", r.line(), r.statement)];
    let mut linked = BTreeSet::new();
    for t in &r.traces {
        let path = t.object.path();
        let state = match path.and_then(|p| s.sources().get(p)) {
            Some(m) => format!("{:?} · {}", m.role, m.digest),
            None => s
                .resolve(&t.object)
                .map(|_| "resolved".into())
                .unwrap_or_else(|e| e.to_string()),
        };
        lines.push(format!(
            "{} · {} · {state}",
            t.kind.word(),
            t.object.label()
        ));
        if t.kind != TraceKind::Trial {
            continue;
        }
        if let Some(path) = path {
            if let Some(id) = path
                .strip_prefix(PLANS)
                .and_then(|n| n.strip_suffix(".json"))
            {
                linked.insert(id.to_owned());
            } else if let Some(id) = path
                .strip_prefix(RUNS)
                .and_then(|n| n.strip_suffix(".json"))
            {
                match observation(s, id) {
                    Ok((_, p)) => {
                        linked.insert(p.id);
                    }
                    Err(e) => lines.push(e),
                }
            }
        }
    }
    for e in &r.evidence {
        let origin = s.sources().get(&e.path).map_or_else(
            || "missing member".to_owned(),
            |m| format!("{:?} · {}", m.role, m.digest),
        );
        lines.push(format!(
            "Stated interval {}…{} {} · {} · {origin}",
            e.low.0, e.high.0, e.unit, e.path
        ));
    }
    let mut component_claim = false;
    for id in ids(s,component::CLAIMS) {
        match component::open(s,id) {
            Ok((claim,_)) if claim.requirement.id == r.id => {
                component_claim=true;
                lines.push(component::report(s,id).unwrap_or_else(|e|e));
            }
            Err(e) => lines.push(e),
            _ => ()
        }
    }
    if linked.is_empty() && !component_claim {
        lines.push("Physical validation open · no linked measured acceptance interval.".into())
    }
    for id in linked {
        match Dossier::open(s, &id) {
            Err(e) => lines.push(format!("Physical validation open · {e}")),
            Ok(doc) => {
                let p = &doc.plan;
                lines.push(doc.requirement());
                if p.rule.unit != r.unit || p.rule.quantity != r.quantity {
                    lines.push(
                        "Quantity or unit differs. No comparison applies to this requirement."
                            .into(),
                    );
                    continue;
                }
                let matching = r.bound.interval().is_ok_and(|(lo, hi)| {
                    let bound = match (lo, hi) {
                        (Some(a), Some(b)) => Limit::Between(a.to_f64(), b.to_f64()),
                        (None, Some(b)) => Limit::AtMost(b.to_f64()),
                        (Some(a), None) => Limit::AtLeast(a.to_f64()),
                        _ => return false,
                    };
                    bound == p.rule.limit
                });
                lines.push(doc.prediction());
                lines.push(doc.measurements("").unwrap_or_else(|e| e));
                if matching {
                    lines.push(doc.decision());
                    lines.push("Compare the operating conditions above before adopting the trial for this requirement.".into())
                } else {
                    lines.push("Different limit · retain the original decision and freeze a new comparison.".into())
                }
            }
        }
    }
    lines.join("\n")
}
