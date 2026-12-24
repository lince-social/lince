use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::objects::{ObjectRef, Quantity};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Note,
}

impl Severity {
    pub fn id(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Passed,
    Failed,
    Inconclusive,
    Blocked,
    Unrun,
}

impl Status {
    pub fn id(self) -> &'static str {
        match self {
            Status::Passed => "passed",
            Status::Failed => "failed",
            Status::Inconclusive => "inconclusive",
            Status::Blocked => "blocked",
            Status::Unrun => "unrun",
        }
    }

    pub fn from_id(id: &str) -> Option<Status> {
        match id {
            "passed" => Some(Status::Passed),
            "failed" => Some(Status::Failed),
            "inconclusive" => Some(Status::Inconclusive),
            "blocked" => Some(Status::Blocked),
            "unrun" => Some(Status::Unrun),
            _ => None,
        }
    }

    pub fn outstanding(self) -> bool {
        self != Status::Passed
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub id: &'static str,
    pub severity: Severity,
    pub objects: Vec<ObjectRef>,
    pub expected: Option<Quantity>,
    pub observed: Option<Quantity>,
    pub evidence: Vec<ObjectRef>,
    pub text: String,
}

impl Finding {
    pub fn operation(&self) -> &str {
        self.id.split('.').next().unwrap_or(self.id)
    }

    pub fn check(&self) -> &str {
        match self.id.rfind('.') {
            Some(cut) if Status::from_id(&self.id[cut + 1..]).is_some() => &self.id[..cut],
            _ => self.id,
        }
    }

    pub fn status(&self) -> Status {
        self.id
            .rsplit('.')
            .next()
            .and_then(Status::from_id)
            .unwrap_or(Status::Inconclusive)
    }

    pub fn outstanding(&self) -> bool {
        self.status().outstanding()
    }

    pub fn plain(
        id: &'static str,
        severity: Severity,
        objects: Vec<ObjectRef>,
        text: &str,
    ) -> Finding {
        Finding {
            id,
            severity,
            objects,
            expected: None,
            observed: None,
            evidence: Vec::new(),
            text: text.to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub required: u32,
    pub passed: u32,
    pub failed: u32,
    pub inconclusive: u32,
    pub blocked: u32,
    pub unrun: u32,
}

impl Counts {
    pub fn tally(&mut self, status: Status) {
        match status {
            Status::Passed => self.passed += 1,
            Status::Failed => self.failed += 1,
            Status::Inconclusive => self.inconclusive += 1,
            Status::Blocked => self.blocked += 1,
            Status::Unrun => self.unrun += 1,
        }
    }

    pub fn outstanding(&self) -> u32 {
        self.failed + self.inconclusive + self.blocked + self.unrun
    }

    pub fn complete(&self) -> bool {
        self.outstanding() == 0 && self.required > 0 && self.passed >= self.required
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub read: BTreeMap<String, String>,
    pub findings: Vec<Finding>,
    pub counts: Counts,
}

impl Report {
    pub fn new(read: BTreeMap<String, String>, findings: Vec<Finding>) -> Report {
        let counts = tally(findings.iter());
        Report {
            read,
            findings,
            counts,
        }
    }

    pub fn empty(read: BTreeMap<String, String>) -> Report {
        Report::new(read, Vec::new())
    }

    pub fn counts_for(&self, operation: &str) -> Counts {
        tally(
            self.findings
                .iter()
                .filter(|finding| finding.operation() == operation),
        )
    }

    pub fn outstanding(&self) -> Vec<&Finding> {
        self.findings
            .iter()
            .filter(|finding| finding.outstanding())
            .collect()
    }

    pub fn operations(&self) -> Vec<&str> {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for finding in &self.findings {
            seen.insert(finding.operation());
        }
        seen.into_iter().collect()
    }

    pub fn status_of(&self, check: &str) -> Option<Status> {
        let mut worst: Option<Status> = None;
        for finding in self.findings.iter().filter(|f| f.check() == check) {
            let status = finding.status();
            worst = Some(match worst {
                None => status,
                Some(previous) if rank(status) > rank(previous) => status,
                Some(previous) => previous,
            });
        }
        worst
    }
}

fn rank(status: Status) -> u8 {
    match status {
        Status::Passed => 0,
        Status::Inconclusive => 1,
        Status::Failed => 2,
        Status::Unrun => 3,
        Status::Blocked => 4,
    }
}

fn tally<'a>(findings: impl Iterator<Item = &'a Finding>) -> Counts {
    let mut counts = Counts::default();
    let mut checks: BTreeSet<&str> = BTreeSet::new();
    for finding in findings {
        checks.insert(finding.check());
        counts.tally(finding.status());
    }
    counts.required = checks.len() as u32;
    counts
}

pub fn close_milestone(reports: &[Report], required: &[&str]) -> Result<(), Vec<String>> {
    let mut reasons = Vec::new();
    for operation in required {
        let mut counts = Counts::default();
        let mut mapped = false;
        for report in reports {
            let one = report.counts_for(operation);
            if one.required > 0 {
                mapped = true;
                counts.required += one.required;
                counts.passed += one.passed;
                counts.failed += one.failed;
                counts.inconclusive += one.inconclusive;
                counts.blocked += one.blocked;
                counts.unrun += one.unrun;
            }
        }
        if !mapped {
            reasons.push(format!("{operation}: no check is mapped to this operation"));
            continue;
        }
        if counts.unrun > 0 {
            reasons.push(format!(
                "{operation}: {} check(s) have not run for the current revision",
                counts.unrun
            ));
        }
        if counts.blocked > 0 {
            reasons.push(format!(
                "{operation}: {} check(s) are blocked and cannot start",
                counts.blocked
            ));
        }
        if counts.failed > 0 {
            reasons.push(format!(
                "{operation}: {} check(s) report a measured difference",
                counts.failed
            ));
        }
        if counts.inconclusive > 0 {
            reasons.push(format!(
                "{operation}: {} check(s) ran and could not decide",
                counts.inconclusive
            ));
        }
        let unexplained: Vec<&str> = reports
            .iter()
            .flat_map(|report| report.findings.iter())
            .filter(|finding| {
                finding.operation() == *operation
                    && finding.severity == Severity::Error
                    && finding.outstanding()
                    && finding.text.trim().is_empty()
            })
            .map(|finding| finding.id)
            .collect();
        for id in unexplained {
            reasons.push(format!("{operation}: {id} differs with no explanation"));
        }
        if counts.passed < counts.required {
            reasons.push(format!(
                "{operation}: {} of {} required check(s) pass",
                counts.passed, counts.required
            ));
        }
    }
    if reasons.is_empty() {
        Ok(())
    } else {
        Err(reasons)
    }
}
