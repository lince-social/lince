//! Requirements a person attaches to a project (01), traced both ways through parts, analyses,
//! drawings and trials, and reviewed for unknowns and conflicts before a build is accepted.
//!
//! **One file.** `requirements/requirements.json` (`ailuros.requirements/1`) holds every
//! requirement, edited only through [`crate::session::Edit::Requirement`]. A requirement states:
//!
//! | Field | What it says |
//! | --- | --- |
//! | `quantity`, `unit` | What is required and the unit symbol it is stated in: `supply voltage`, `V` |
//! | `bound` | The tolerance it must hold: at most, at least, or a nominal with its minus and plus tolerances |
//! | `conditions` | The operating conditions it holds under, each a quantity, a unit and a closed range |
//! | `method` | How it is verified: analysis, simulation, inspection or test |
//! | `evidence` | Measured intervals, each read from a member of the package, in a unit |
//! | `traces` | The parts, analyses, drawings and trials it reaches, by their object references |
//!
//! Every value is an exact decimal as typed ([`Exact`]), so a bound of `2.00` stays `2.00`.
//!
//! **Both directions.** [`Requirements::forward`] lists what one requirement reaches, by kind;
//! [`Requirements::backward`] lists the requirements that reach one object, so a part leads back
//! to everything it must satisfy.
//!
//! **Unknowns and conflicts** ([`Requirements::review`]). An unknown is something not yet
//! established: no evidence, an inconclusive measurement, no part, no analysis or trial for the
//! chosen method, a trace or an evidence member the revision does not hold, or conditions in
//! units that cannot be compared. A conflict is something established to be wrong: a measurement
//! wholly outside its bound or stated in another unit, or two requirements on one quantity whose
//! bounds cannot both hold under overlapping conditions, or that state it in different units.
//! A build is accepted only with no conflict ([`Review::accepts`]); its unknowns are shown with it.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;

use lince_scene::doc::Decimal;
use lince_scene::doc::behavior::compare;
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::acceptance::Method;
use crate::connectors::Exact;
use crate::objects::ObjectRef;
use crate::scene::parse_decimal;

/// The member every requirement lives in.
pub const PATH: &str = "requirements/requirements.json";
/// Its schema.
pub const SCHEMA: &str = "ailuros.requirements/1";

/// The bound a requirement sets on its quantity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Bound {
    /// At most `value`.
    AtMost { value: Exact },
    /// At least `value`.
    AtLeast { value: Exact },
    /// `nominal`, at most `minus` below it and `plus` above it.
    Within {
        nominal: Exact,
        minus: Exact,
        plus: Exact,
    },
}

impl Bound {
    /// The bound as a person types it: `≤ 2`, `<= 2`, `≥ 3`, `>= 3`, `5 ± 0.25`, `5 +- 0.25`,
    /// or `5 -0.1 +0.25`.
    pub fn parse(text: &str) -> Result<Bound, String> {
        let text = text.trim();
        let exact = |t: &str| {
            parse_decimal(t.trim())
                .map(Exact)
                .ok_or_else(|| format!("{:?} is not an exact decimal", t.trim()))
        };
        for prefix in ["≤", "<="] {
            if let Some(rest) = text.strip_prefix(prefix) {
                return Ok(Bound::AtMost { value: exact(rest)? });
            }
        }
        for prefix in ["≥", ">="] {
            if let Some(rest) = text.strip_prefix(prefix) {
                return Ok(Bound::AtLeast { value: exact(rest)? });
            }
        }
        for sign in ["±", "+-"] {
            if let Some((nominal, tolerance)) = text.split_once(sign) {
                let tolerance = exact(tolerance)?;
                return Ok(Bound::Within {
                    nominal: exact(nominal)?,
                    minus: tolerance,
                    plus: tolerance,
                });
            }
        }
        let words: Vec<&str> = text.split_whitespace().collect();
        if let [nominal, minus, plus] = words.as_slice()
            && let (Some(minus), Some(plus)) = (minus.strip_prefix('-'), plus.strip_prefix('+'))
        {
            return Ok(Bound::Within {
                nominal: exact(nominal)?,
                minus: exact(minus)?,
                plus: exact(plus)?,
            });
        }
        Err(format!(
            "{text:?} is not a bound: write ≤ 2, ≥ 3, 5 ± 0.25 or 5 -0.1 +0.25"
        ))
    }

    /// The closed interval it admits; `None` is unbounded on that side.
    pub fn interval(&self) -> Result<(Option<Decimal>, Option<Decimal>), String> {
        Ok(match *self {
            Bound::AtMost { value } => (None, Some(value.0)),
            Bound::AtLeast { value } => (Some(value.0), None),
            Bound::Within {
                nominal,
                minus,
                plus,
            } => {
                if negative(minus.0) || negative(plus.0) {
                    return Err("a tolerance is not negative".to_owned());
                }
                let low = add(nominal.0, minus.0, true).ok_or("the tolerance is out of range")?;
                let high = add(nominal.0, plus.0, false).ok_or("the tolerance is out of range")?;
                (Some(low), Some(high))
            }
        })
    }
}

impl fmt::Display for Bound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Bound::AtMost { value } => write!(f, "≤ {}", value.0),
            Bound::AtLeast { value } => write!(f, "≥ {}", value.0),
            Bound::Within {
                nominal,
                minus,
                plus,
            } if minus == plus => write!(f, "{} ± {}", nominal.0, plus.0),
            Bound::Within {
                nominal,
                minus,
                plus,
            } => write!(f, "{} -{} +{}", nominal.0, minus.0, plus.0),
        }
    }
}

/// One operating condition: `quantity` between `low` and `high` `unit`, both included.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub quantity: String,
    pub unit: String,
    pub low: Exact,
    pub high: Exact,
}

impl Condition {
    /// Conditions as typed, separated by `;`: `ambient 0..40 °C; supply 4.5..5.5 V`.
    pub fn parse_list(text: &str) -> Result<Vec<Condition>, String> {
        text.split(';')
            .map(str::trim)
            .filter(|one| !one.is_empty())
            .map(|one| {
                let words: Vec<&str> = one.split_whitespace().collect();
                let Some(range_at) = words.iter().position(|w| w.contains("..")) else {
                    return Err(format!("{one:?} is not `quantity low..high unit`"));
                };
                let quantity = words[..range_at].join(" ");
                let unit = words[range_at + 1..].join(" ");
                let (low, high) = words[range_at].split_once("..").unwrap_or_default();
                let exact = |t: &str| {
                    parse_decimal(t)
                        .map(Exact)
                        .ok_or_else(|| format!("{t:?} is not an exact decimal in {one:?}"))
                };
                Ok(Condition {
                    quantity,
                    unit,
                    low: exact(low)?,
                    high: exact(high)?,
                })
            })
            .collect()
    }
}

impl fmt::Display for Condition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {}..{} {}",
            self.quantity, self.low.0, self.high.0, self.unit
        )
    }
}

/// One measurement: the closed interval `low..high` `unit`, read from package member `path`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub path: String,
    pub low: Exact,
    pub high: Exact,
    pub unit: String,
}

impl Evidence {
    /// A measurement as typed: `1.9..2.1`, `2.0 ± 0.1` or a single exact value.
    pub fn measured(path: &str, text: &str, unit: &str) -> Result<Evidence, String> {
        let text = text.trim();
        let exact = |t: &str| {
            parse_decimal(t.trim())
                .ok_or_else(|| format!("{:?} is not an exact decimal", t.trim()))
        };
        let (low, high) = if let Some((low, high)) = text.split_once("..") {
            (exact(low)?, exact(high)?)
        } else if let Some((value, tolerance)) =
            text.split_once('±').or_else(|| text.split_once("+-"))
        {
            let (value, tolerance) = (exact(value)?, exact(tolerance)?);
            (
                add(value, tolerance, true).ok_or("the uncertainty is out of range")?,
                add(value, tolerance, false).ok_or("the uncertainty is out of range")?,
            )
        } else {
            let value = exact(text)?;
            (value, value)
        };
        Ok(Evidence {
            path: path.trim().to_owned(),
            low: Exact(low),
            high: Exact(high),
            unit: unit.trim().to_owned(),
        })
    }
}

/// What a trace reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceKind {
    Part,
    Analysis,
    Drawing,
    Trial,
}

impl TraceKind {
    /// Every kind, in the order a trace is shown.
    pub const ALL: [TraceKind; 4] = [
        TraceKind::Part,
        TraceKind::Analysis,
        TraceKind::Drawing,
        TraceKind::Trial,
    ];

    /// Its word.
    pub fn word(self) -> &'static str {
        match self {
            TraceKind::Part => "part",
            TraceKind::Analysis => "analysis",
            TraceKind::Drawing => "drawing",
            TraceKind::Trial => "trial",
        }
    }

    /// The kind a word names.
    pub fn from_word(word: &str) -> Option<TraceKind> {
        TraceKind::ALL
            .into_iter()
            .find(|kind| kind.word() == word.trim().to_lowercase())
    }
}

/// One trace from a requirement to an object.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    pub kind: TraceKind,
    #[serde(with = "object_text")]
    pub object: ObjectRef,
}

/// One requirement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    /// Its stable id.
    pub id: String,
    /// What it asks, in words.
    pub statement: String,
    pub quantity: String,
    /// The unit symbol the quantity is stated in.
    pub unit: String,
    pub bound: Bound,
    pub conditions: Vec<Condition>,
    #[serde(with = "method_text")]
    pub method: Method,
    pub evidence: Vec<Evidence>,
    pub traces: Vec<Trace>,
}

impl Requirement {
    /// How it reads in a list: `R1 supply voltage 5 ± 0.25 V · ambient 0..40 °C · by test`.
    pub fn line(&self) -> String {
        let mut out = format!("{} {} {} {}", self.id, self.quantity, self.bound, self.unit);
        for condition in &self.conditions {
            out.push_str(&format!(" · {condition}"));
        }
        out.push_str(&format!(" · by {}", self.method.label()));
        out
    }
}

/// What an editor can change.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Attach a new requirement.
    Add(Requirement),
    /// Trace a requirement to an object.
    Trace { requirement: String, trace: Trace },
    /// Remove one trace.
    Untrace { requirement: String, trace: Trace },
    /// Attach a measurement.
    Attach {
        requirement: String,
        evidence: Evidence,
    },
}

/// Every requirement of a project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Requirements {
    pub requirements: Vec<Requirement>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema: String,
    requirements: Vec<Requirement>,
}

/// One unknown or conflict, of one requirement.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub requirement: String,
    pub what: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.requirement, self.what)
    }
}

/// What a build would be accepted with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Review {
    pub unknowns: Vec<Finding>,
    pub conflicts: Vec<Finding>,
}

impl Review {
    /// A build is accepted only when nothing contradicts a requirement.
    pub fn accepts(&self) -> bool {
        self.conflicts.is_empty()
    }
}

impl fmt::Display for Review {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |findings: &[Finding]| {
            findings
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        };
        write!(
            f,
            "{} conflict(s){}{} · {} unknown(s){}{}",
            self.conflicts.len(),
            if self.conflicts.is_empty() { "" } else { ": " },
            list(&self.conflicts),
            self.unknowns.len(),
            if self.unknowns.is_empty() { "" } else { ": " },
            list(&self.unknowns)
        )
    }
}

impl Requirements {
    /// Reads the member, refusing anything not exactly version 1 or not well formed.
    pub fn read(bytes: &[u8]) -> Result<Requirements, Error> {
        let refuse = |reason: String| Error::Unsupported {
            what: PATH.to_owned(),
            reason,
        };
        let file: File = serde_json::from_slice(bytes).map_err(|e| refuse(e.to_string()))?;
        if file.schema != SCHEMA {
            return Err(refuse(format!(
                "schema {:?} is not {SCHEMA}, so it is kept as it is",
                file.schema
            )));
        }
        let read = Requirements {
            requirements: file.requirements,
        };
        read.validate().map_err(refuse)?;
        Ok(read)
    }

    /// The member, or no requirement when it does not exist yet.
    pub fn read_or_empty(bytes: Option<&[u8]>) -> Result<Requirements, Error> {
        bytes.map_or_else(|| Ok(Requirements::default()), Requirements::read)
    }

    /// The member's bytes.
    pub fn write(&self) -> Result<Vec<u8>, Error> {
        self.validate().map_err(Error::Refused)?;
        let mut bytes = serde_json::to_vec_pretty(&File {
            schema: SCHEMA.to_owned(),
            requirements: self.requirements.clone(),
        })
        .map_err(|e| Error::Refused(e.to_string()))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// One requirement by id.
    pub fn get(&self, id: &str) -> Option<&Requirement> {
        self.requirements.iter().find(|r| r.id == id)
    }

    /// Applies one change, refused by name when it would leave the set ill formed.
    pub fn apply(&mut self, change: &Change) -> Result<(), Error> {
        let mut next = self.clone();
        let find = |set: &Requirements, id: &str| {
            let at = set.requirements.iter().position(|r| r.id == id);
            at.ok_or_else(|| Error::Refused(format!("there is no requirement {id}")))
        };
        match change {
            Change::Add(requirement) => {
                if next.get(&requirement.id).is_some() {
                    return Err(Error::Refused(format!(
                        "requirement {} exists already; ids are never reused",
                        requirement.id
                    )));
                }
                next.requirements.push(requirement.clone());
            }
            Change::Trace { requirement, trace } => {
                let at = find(&next, requirement.as_str())?;
                if next.requirements[at].traces.contains(trace) {
                    return Err(Error::Refused(format!(
                        "{requirement} is traced to that {} already",
                        trace.kind.word()
                    )));
                }
                next.requirements[at].traces.push(trace.clone());
            }
            Change::Untrace { requirement, trace } => {
                let at = find(&next, requirement.as_str())?;
                let traces = &mut next.requirements[at].traces;
                let Some(index) = traces.iter().position(|one| one == trace) else {
                    return Err(Error::Refused(format!(
                        "{requirement} has no such {} trace",
                        trace.kind.word()
                    )));
                };
                traces.remove(index);
            }
            Change::Attach {
                requirement,
                evidence,
            } => {
                let at = find(&next, requirement.as_str())?;
                next.requirements[at].evidence.push(evidence.clone());
            }
        }
        next.validate().map_err(Error::Refused)?;
        *self = next;
        Ok(())
    }

    /// Every rule a well-formed set keeps.
    fn validate(&self) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        for r in &self.requirements {
            let named = |what: &str, text: &str| {
                if text.trim().is_empty() || text.trim() != text {
                    Err(format!("{}: the {what} is empty or padded", r.id))
                } else {
                    Ok(())
                }
            };
            named("id", &r.id)?;
            if !ids.insert(r.id.as_str()) {
                return Err(format!("requirement {} appears twice", r.id));
            }
            named("statement", &r.statement)?;
            named("quantity", &r.quantity)?;
            named("unit", &r.unit)?;
            r.bound.interval().map_err(|why| format!("{}: {why}", r.id))?;
            let mut quantities = BTreeSet::new();
            for c in &r.conditions {
                named("condition quantity", &c.quantity)?;
                named("condition unit", &c.unit)?;
                if compare(c.low.0, c.high.0) == Ordering::Greater {
                    return Err(format!("{}: the condition {c} runs backwards", r.id));
                }
                if !quantities.insert(c.quantity.to_lowercase()) {
                    return Err(format!("{}: {} is conditioned twice", r.id, c.quantity));
                }
            }
            for e in &r.evidence {
                named("evidence member", &e.path)?;
                named("evidence unit", &e.unit)?;
                if compare(e.low.0, e.high.0) == Ordering::Greater {
                    return Err(format!("{}: the measurement from {} runs backwards", r.id, e.path));
                }
            }
            let mut traces = BTreeSet::new();
            for t in &r.traces {
                if !traces.insert((t.kind, t.object.to_text())) {
                    return Err(format!("{}: one {} is traced twice", r.id, t.kind.word()));
                }
            }
        }
        Ok(())
    }

    /// What requirement `id` reaches, in kind order: parts, analyses, drawings, trials.
    pub fn forward(&self, id: &str) -> Option<Vec<(TraceKind, &ObjectRef)>> {
        let r = self.get(id)?;
        let mut out: Vec<(TraceKind, &ObjectRef)> =
            r.traces.iter().map(|t| (t.kind, &t.object)).collect();
        out.sort_by_key(|(kind, _)| *kind);
        Some(out)
    }

    /// The requirements that reach `object`, and as what.
    pub fn backward(&self, object: &ObjectRef) -> Vec<(&Requirement, TraceKind)> {
        self.requirements
            .iter()
            .flat_map(|r| {
                r.traces
                    .iter()
                    .filter(|t| &t.object == object)
                    .map(move |t| (r, t.kind))
            })
            .collect()
    }

    /// The unknowns and conflicts of the set. `holds` says whether the revision holds an object;
    /// `member` whether it holds a package member.
    pub fn review(
        &self,
        holds: impl Fn(&ObjectRef) -> bool,
        member: impl Fn(&str) -> bool,
    ) -> Review {
        let mut review = Review::default();
        for r in &self.requirements {
            let unknown = |review: &mut Review, what: String| {
                review.unknowns.push(Finding {
                    requirement: r.id.clone(),
                    what,
                })
            };
            let conflict = |review: &mut Review, what: String| {
                review.conflicts.push(Finding {
                    requirement: r.id.clone(),
                    what,
                })
            };
            let Ok((low, high)) = r.bound.interval() else {
                continue;
            };
            if r.evidence.is_empty() {
                unknown(&mut review, "not verified: no evidence is attached".to_owned());
            }
            for e in &r.evidence {
                if !member(&e.path) {
                    unknown(
                        &mut review,
                        format!("evidence {} is not in this revision", e.path),
                    );
                }
                if e.unit != r.unit {
                    conflict(
                        &mut review,
                        format!(
                            "evidence {} is in {}, the requirement in {}",
                            e.path, e.unit, r.unit
                        ),
                    );
                    continue;
                }
                let below = low.is_some_and(|low| compare(e.high.0, low) == Ordering::Less);
                let above = high.is_some_and(|high| compare(e.low.0, high) == Ordering::Greater);
                let inside = low.is_none_or(|low| compare(e.low.0, low) != Ordering::Less)
                    && high.is_none_or(|high| compare(e.high.0, high) != Ordering::Greater);
                if below || above {
                    conflict(
                        &mut review,
                        format!(
                            "evidence {} measured {}..{} {}, outside {} {}",
                            e.path, e.low.0, e.high.0, e.unit, r.bound, r.unit
                        ),
                    );
                } else if !inside {
                    unknown(
                        &mut review,
                        format!(
                            "evidence {} measured {}..{} {}, which straddles {} {}",
                            e.path, e.low.0, e.high.0, e.unit, r.bound, r.unit
                        ),
                    );
                }
            }
            let has = |kind: TraceKind| r.traces.iter().any(|t| t.kind == kind);
            if !has(TraceKind::Part) {
                unknown(&mut review, "traced to no part".to_owned());
            }
            if r.method.needs_trial() && !has(TraceKind::Trial) {
                unknown(
                    &mut review,
                    format!("verified by {} but traced to no trial", r.method.label()),
                );
            }
            if !r.method.needs_trial() && !has(TraceKind::Analysis) {
                unknown(
                    &mut review,
                    format!("verified by {} but traced to no analysis", r.method.label()),
                );
            }
            for t in &r.traces {
                if !holds(&t.object) {
                    unknown(
                        &mut review,
                        format!(
                            "traced to {} {}, which this revision does not hold",
                            t.kind.word(),
                            t.object.label()
                        ),
                    );
                }
            }
        }
        // Pairs on one quantity.
        for (i, a) in self.requirements.iter().enumerate() {
            for b in &self.requirements[i + 1..] {
                if a.quantity.to_lowercase() != b.quantity.to_lowercase() {
                    continue;
                }
                let pair = format!("{} and {}", a.id, b.id);
                if a.unit != b.unit {
                    review.conflicts.push(Finding {
                        requirement: pair,
                        what: format!(
                            "{} is stated in {} and in {}, which cannot be compared",
                            a.quantity, a.unit, b.unit
                        ),
                    });
                    continue;
                }
                let overlap = match overlapping(&a.conditions, &b.conditions) {
                    Ok(overlap) => overlap,
                    Err(why) => {
                        review.unknowns.push(Finding {
                            requirement: pair,
                            what: why,
                        });
                        continue;
                    }
                };
                let (Ok(ia), Ok(ib)) = (a.bound.interval(), b.bound.interval()) else {
                    continue;
                };
                if overlap && disjoint(ia, ib) {
                    review.conflicts.push(Finding {
                        requirement: pair,
                        what: format!(
                            "{} {} {} and {} {} cannot both hold under overlapping conditions",
                            a.quantity, a.bound, a.unit, b.bound, b.unit
                        ),
                    });
                }
            }
        }
        review.unknowns.sort();
        review.conflicts.sort();
        review
    }
}

/// Whether two condition sets can hold at once: every quantity both condition overlaps.
fn overlapping(a: &[Condition], b: &[Condition]) -> Result<bool, String> {
    for ca in a {
        for cb in b {
            if ca.quantity.to_lowercase() != cb.quantity.to_lowercase() {
                continue;
            }
            if ca.unit != cb.unit {
                return Err(format!(
                    "cannot tell whether the conditions overlap: {} is in {} and in {}",
                    ca.quantity, ca.unit, cb.unit
                ));
            }
            if compare(ca.high.0, cb.low.0) == Ordering::Less
                || compare(cb.high.0, ca.low.0) == Ordering::Less
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

type Interval = (Option<Decimal>, Option<Decimal>);

/// Whether two closed intervals share no value.
fn disjoint((la, ha): Interval, (lb, hb): Interval) -> bool {
    let before = |high: Option<Decimal>, low: Option<Decimal>| match (high, low) {
        (Some(high), Some(low)) => compare(high, low) == Ordering::Less,
        _ => false,
    };
    before(ha, lb) || before(hb, la)
}

fn negative(d: Decimal) -> bool {
    d.mantissa < 0
}

/// `a − b` when `subtract`, else `a + b`, exactly.
fn add(a: Decimal, b: Decimal, subtract: bool) -> Option<Decimal> {
    let scale = a.scale.max(b.scale);
    let (a, b) = (a.rescale(scale)?, b.rescale(scale)?);
    let mantissa = if subtract {
        a.mantissa.checked_sub(b.mantissa)?
    } else {
        a.mantissa.checked_add(b.mantissa)?
    };
    Some(Decimal { mantissa, scale })
}

/// An object reference as its text form.
mod object_text {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::objects::ObjectRef;

    pub fn serialize<S: Serializer>(object: &ObjectRef, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&object.to_text())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<ObjectRef, D::Error> {
        let text = String::deserialize(d)?;
        ObjectRef::from_text(&text).map_err(serde::de::Error::custom)
    }
}

/// A verification method as its label.
mod method_text {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::acceptance::Method;

    pub fn serialize<S: Serializer>(method: &Method, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(method.label())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Method, D::Error> {
        let text = String::deserialize(d)?;
        super::method(&text).map_err(serde::de::Error::custom)
    }
}

/// The method a word names: analysis, simulation, inspection or test.
pub fn method(word: &str) -> Result<Method, String> {
    [
        Method::Analysis,
        Method::Simulation,
        Method::Inspection,
        Method::Test,
    ]
    .into_iter()
    .find(|m| m.label() == word.trim().to_lowercase())
    .ok_or_else(|| format!("{word:?} is not analysis, simulation, inspection or test"))
}
