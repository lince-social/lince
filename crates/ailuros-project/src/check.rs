//! Findings with severity, object references and expected against observed, and the counts a
//! milestone closes on.
//!
//! **Four states that must never collapse.** [`Status::Failed`] is a difference that was actually
//! measured. [`Status::Inconclusive`] is a check that ran and could not decide — a tolerance band
//! the observation straddles, a model outside its declared bounds. [`Status::Blocked`] is a check
//! that could not start because adoption or a dependency forbids it. [`Status::Unrun`] is a check
//! that has never run for the current revision, which includes a result that is *stale*: a result
//! computed against inputs that have since changed is outstanding, not passing. Collapsing any of
//! these into another is the bug this enum exists to prevent — an absent simulator reported as a
//! failure makes a builder chase a design error that is not there, and a stale result reported as
//! passing closes a milestone on evidence for a design nobody is building any more.
//!
//! **How a report attributes a finding.** [`Report`] carries the frozen read set it checked, the
//! findings and one [`Counts`] for its whole scope. Per-operation counts
//! ([`Report::counts_for`]) need to know which operation and which status each finding belongs to,
//! and a [`Finding::id`] is a `&'static str`, so the id *is* that structure:
//!
//! ```text
//! <operation>.<check>.<status>
//! ```
//!
//! with `status` one of `passed`, `failed`, `inconclusive`, `blocked`, `unrun`, all lowercase. A
//! check that can end four ways declares four constant ids, which is the point: there is no way to
//! emit one id and decide the status later. A finding whose id does not end in a known status is
//! counted [`Status::Inconclusive`] for its operation and is outstanding — an unparseable id is
//! itself an undecided check, never a pass.
//!
//! **Closing a milestone** ([`close_milestone`]) requires every required operation mapped and
//! current, all passing, zero missing mappings and zero unexplained differences, and returns the
//! exact list of reasons it cannot close rather than a bare refusal.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::objects::{ObjectRef, Quantity};

/// How much a finding matters. `Error` blocks a milestone; `Warning` and `Note` do not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// A difference or absence that prevents acceptance.
    Error,
    /// Something a builder should look at before accepting.
    Warning,
    /// Context worth recording beside the object.
    Note,
}

impl Severity {
    /// The lowercase id used in reports.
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

/// Four states that must never collapse into one another, plus the pass.
///
/// The enum is deliberately closed: adding a sixth state is a decision, and mapping an existing
/// one onto another is not available as a shortcut. See the module header for why each is
/// distinct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The check ran against the current revision and the observation met the criterion.
    Passed,
    /// The check ran and the observation did not meet the criterion. A measured difference.
    Failed,
    /// The check ran and could not decide. Not a failure and not a pass.
    Inconclusive,
    /// The check could not start: adoption, a dependency or a grant forbids it.
    Blocked,
    /// The check has never run for the current revision, a stale result included.
    Unrun,
}

impl Status {
    /// The lowercase id a finding id ends with.
    pub fn id(self) -> &'static str {
        match self {
            Status::Passed => "passed",
            Status::Failed => "failed",
            Status::Inconclusive => "inconclusive",
            Status::Blocked => "blocked",
            Status::Unrun => "unrun",
        }
    }

    /// Reads the id back; `None` for anything else.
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

    /// Whether this status leaves the check outstanding for the current revision.
    ///
    /// Everything but [`Status::Passed`] does, a stale result among them.
    pub fn outstanding(self) -> bool {
        self != Status::Passed
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// One finding: what was checked, on which objects, what was expected, what was observed and the
/// evidence that supports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    /// `"<operation>.<check>.<status>"`, lowercase. See the module header.
    pub id: &'static str,
    /// How much it matters.
    pub severity: Severity,
    /// The objects the finding is about. Selecting the finding frames these.
    pub objects: Vec<ObjectRef>,
    /// The criterion, with its unit.
    pub expected: Option<Quantity>,
    /// What was actually read, with its unit.
    pub observed: Option<Quantity>,
    /// The saved results, observations and decisions that support the finding.
    pub evidence: Vec<ObjectRef>,
    /// The finding in a builder's words.
    pub text: String,
}

impl Finding {
    /// The `<operation>` part of the id: everything before the first `.`, or the whole id.
    pub fn operation(&self) -> &str {
        self.id.split('.').next().unwrap_or(self.id)
    }

    /// The `<operation>.<check>` part of the id: the identity of the check this finding reports.
    ///
    /// Two findings of the same check in different statuses share this, so a report never counts
    /// one check twice as required.
    pub fn check(&self) -> &str {
        match self.id.rfind('.') {
            Some(cut) if Status::from_id(&self.id[cut + 1..]).is_some() => &self.id[..cut],
            _ => self.id,
        }
    }

    /// The status the id declares; [`Status::Inconclusive`] when the id declares none.
    pub fn status(&self) -> Status {
        self.id
            .rsplit('.')
            .next()
            .and_then(Status::from_id)
            .unwrap_or(Status::Inconclusive)
    }

    /// Whether this finding leaves its check outstanding for the current revision.
    pub fn outstanding(&self) -> bool {
        self.status().outstanding()
    }

    /// A finding with no quantities and no evidence, for a structural difference.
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

/// Per operation: required, passed, failed, inconclusive, blocked and unrun.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Distinct checks that apply to the scope. Each one is required for it.
    pub required: u32,
    /// Checks whose observation met the criterion against the current revision.
    pub passed: u32,
    /// Checks with a measured difference.
    pub failed: u32,
    /// Checks that ran and could not decide.
    pub inconclusive: u32,
    /// Checks that could not start.
    pub blocked: u32,
    /// Checks that have never run for the current revision, stale results included.
    pub unrun: u32,
}

impl Counts {
    /// Tally one more finding in `status`. `required` is counted separately, per distinct check.
    pub fn tally(&mut self, status: Status) {
        match status {
            Status::Passed => self.passed += 1,
            Status::Failed => self.failed += 1,
            Status::Inconclusive => self.inconclusive += 1,
            Status::Blocked => self.blocked += 1,
            Status::Unrun => self.unrun += 1,
        }
    }

    /// Checks that are not passing: failed, inconclusive, blocked and unrun together.
    pub fn outstanding(&self) -> u32 {
        self.failed + self.inconclusive + self.blocked + self.unrun
    }

    /// Whether every required check is mapped and passing.
    pub fn complete(&self) -> bool {
        self.outstanding() == 0 && self.required > 0 && self.passed >= self.required
    }
}

/// What the checks that apply to a selection read, what they found and how that counts.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// source path -> digest: what the checks actually read.
    pub read: BTreeMap<String, String>,
    /// The findings, in the order the checks produced them.
    pub findings: Vec<Finding>,
    /// Per operation: required, passed, failed, inconclusive, blocked, unrun.
    pub counts: Counts,
}

impl Report {
    /// Build a report over a frozen read set, deriving `counts` from the findings.
    ///
    /// `required` is the number of *distinct* checks the findings name, so a check that reports
    /// both a note and a failure is still one required check.
    pub fn new(read: BTreeMap<String, String>, findings: Vec<Finding>) -> Report {
        let counts = tally(findings.iter());
        Report {
            read,
            findings,
            counts,
        }
    }

    /// An empty report over a frozen read set: nothing applied to the selection.
    pub fn empty(read: BTreeMap<String, String>) -> Report {
        Report::new(read, Vec::new())
    }

    /// The counts restricted to one operation, by the `<operation>` part of each finding's id.
    ///
    /// An operation with no findings in this report counts zero required — which
    /// [`close_milestone`] reads as a *missing mapping*, not as a pass.
    pub fn counts_for(&self, operation: &str) -> Counts {
        tally(
            self.findings
                .iter()
                .filter(|finding| finding.operation() == operation),
        )
    }

    /// Every finding that leaves its check outstanding for the current revision.
    ///
    /// A stale result counts as outstanding: it is reported [`Status::Unrun`] against the current
    /// revision, because the inputs it answered for are not the inputs that are there now.
    pub fn outstanding(&self) -> Vec<&Finding> {
        self.findings
            .iter()
            .filter(|finding| finding.outstanding())
            .collect()
    }

    /// The operations this report has findings for, sorted and deduplicated.
    pub fn operations(&self) -> Vec<&str> {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for finding in &self.findings {
            seen.insert(finding.operation());
        }
        seen.into_iter().collect()
    }

    /// The status of one check, when this report names it.
    ///
    /// A check with several findings takes the worst: blocked, then unrun, then failed, then
    /// inconclusive, then passed — the order in which a builder must act on them.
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

/// Which status a builder must act on first. Higher wins in [`Report::status_of`].
fn rank(status: Status) -> u8 {
    match status {
        Status::Passed => 0,
        Status::Inconclusive => 1,
        Status::Failed => 2,
        Status::Unrun => 3,
        Status::Blocked => 4,
    }
}

/// Count findings: one `required` per distinct `<operation>.<check>`, and one tally per finding.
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

/// Whether `required` operations may close a milestone across `reports`, or every reason they may
/// not.
///
/// Closing requires, for each required operation: that some report maps it at all, that every
/// check it names is current (no [`Status::Unrun`], which a stale result is reported as), that
/// every check passes, and that no `Error` finding stands unexplained. The reasons are returned in
/// the order of `required` so a builder reads them as a worklist; an empty `Err` is impossible,
/// because a refusal without a reason is the thing this function exists to avoid.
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
