//! A site observation turned into a reviewed proposal on the civil fixture (stage 108; Civic
//! 13.T03 and 13.T04; D14.4).
//!
//! Observations are attached to stage 103's surveyed corridor by station and offset, each with
//! its source, reporter, evidence reference, the day the source gives and the day it was
//! received, and whether it is confirmed (R0944, R0945). Reports of one kind on one side within a
//! few metres share an issue, without one reporter learning of another (R1041). Each issue gets a
//! proposal with its declared quantities and an estimate in exact minor units; the Roads
//! department reviews it: accepted as a reviewed proposal when the survey covers its place,
//! evidence requested when it does not. Approval of the proposal approves neither spending nor
//! execution (R1042): those go to the operational proposal sink of stage 105 for their own
//! deciders, and nothing is ordered.
//!
//! **Publication** (R0983, D14.4) is an intentional projection: a visitor sees the category, the
//! review status, the place as a truncated cube-face cell, and a report count only when at least
//! [`MIN_GROUP`] reports share it; reporters, evidence, exact stations and source times stay with
//! the reviewer. The corridor's accepted quantities are inspected before and after the review.

use std::fmt;

use super::calendar::Calendar;
use super::plan::{Proposals, b14};
use super::quantity::{Q, money};
use crate::driver::corridor::{Corridor, INITIAL};

/// The Laboratory's button that runs the workflow.
pub const BENCH: &str = "Site issue";
/// The fewest reports a published count may stand for.
pub const MIN_GROUP: usize = 3;
/// The level of the cube-face cells a visitor sees: cells about ten kilometres across.
pub const PUBLIC_LEVEL: u8 = 10;
/// The finest level computed.
const FINEST: u8 = 30;
/// Reports this close along the corridor, of one kind and on one side, share an issue.
const GROUP_METRES: f64 = 5.0;
/// The corridor frame's declared geographic origin (latitude, longitude in degrees); local
/// metres are converted near it as on a plane (an approximation declared for this fixture).
const ORIGIN: (f64, f64) = (-23.5505, -46.6333);
const METRES_PER_DEGREE: f64 = 111_320.0;
/// The kerb ramp's declared recipe: rise and slab in millimetres, slope 1:12, width.
const RISE_MM: i128 = 150;
const SLOPE: i128 = 12;
const RAMP_WIDTH_MM: i128 = 1_500;
const SLAB_MM: i128 = 120;
/// Declared concrete price, EUR cents per cubic metre.
const CONCRETE_CENTS: i128 = 65_000;
/// Who reviews.
const AUTHORITY: &str = "the Roads department";

/// What an observation is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Accessibility,
    Maintenance,
}

impl Category {
    fn word(self) -> &'static str {
        match self {
            Category::Accessibility => "Accessibility barrier",
            Category::Maintenance => "Maintenance",
        }
    }
}

/// One observation from a source, attached to the corridor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observation {
    pub category: Category,
    pub source: &'static str,
    /// Private: seen by the reviewer only.
    pub reporter: &'static str,
    /// Metres along the corridor, and to the left (positive) or right of its centre line.
    pub station: f64,
    pub offset: f64,
    pub said: &'static str,
    /// Private: a reference to the evidence.
    pub evidence: &'static str,
    /// The calendar day the source says it happened, and the day it was received.
    pub happened: u32,
    pub received: u32,
    pub confirmed: bool,
}

/// Fixture B14's civic part on the corridor: three reports of one broken kerb ramp (two
/// residents and an inspector) and one of a missing drain grate where the survey has a gap.
pub const OBSERVATIONS: [Observation; 4] = [
    Observation {
        category: Category::Accessibility,
        source: "citizen report",
        reporter: "resident-17",
        station: 38.0,
        offset: 3.5,
        said: "Kerb ramp cracked; a wheelchair cannot pass",
        evidence: "photo a91c",
        happened: 1,
        received: 2,
        confirmed: false,
    },
    Observation {
        category: Category::Accessibility,
        source: "citizen report",
        reporter: "resident-22",
        station: 39.0,
        offset: 3.4,
        said: "Broken ramp at the crossing",
        evidence: "photo 07de",
        happened: 2,
        received: 2,
        confirmed: false,
    },
    Observation {
        category: Category::Accessibility,
        source: "inspector survey",
        reporter: "inspector-3",
        station: 38.4,
        offset: 3.5,
        said: "Ramp slab fractured, a 4 cm step",
        evidence: "survey note 12",
        happened: 3,
        received: 3,
        confirmed: true,
    },
    Observation {
        category: Category::Maintenance,
        source: "citizen report",
        reporter: "resident-40",
        station: 60.0,
        offset: -3.0,
        said: "Drain grate missing",
        evidence: "photo 5b10",
        happened: 2,
        received: 4,
        confirmed: false,
    },
];

/// Observations that share one issue.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub category: Category,
    pub members: Vec<usize>,
}

/// Groups observations of one category on one side within [`GROUP_METRES`] of an issue's first.
pub fn group(obs: &[Observation]) -> Vec<Issue> {
    let mut issues: Vec<Issue> = Vec::new();
    for (i, o) in obs.iter().enumerate() {
        let joins = issues.iter_mut().find(|issue| {
            issue
                .members
                .first()
                .and_then(|&f| obs.get(f))
                .is_some_and(|f| {
                    f.category == o.category
                        && (f.offset > 0.0) == (o.offset > 0.0)
                        && (f.station - o.station).abs() <= GROUP_METRES
                })
        });
        match joins {
            Some(issue) => issue.members.push(i),
            None => issues.push(Issue {
                category: o.category,
                members: vec![i],
            }),
        }
    }
    issues
}

/// A cube-face cell: the face of the cube the point projects onto, and its row and column at a
/// level (2^level to a side).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub face: u8,
    pub level: u8,
    pub i: u32,
    pub j: u32,
}

impl Cell {
    /// The cell of the point at latitude and longitude `lat`, `lon` (degrees), at the finest
    /// level.
    pub fn of(lat: f64, lon: f64) -> Cell {
        let (lat, lon) = (lat.to_radians(), lon.to_radians());
        let p = [lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()];
        let mut axis = 0;
        for k in 1..3 {
            if p[k].abs() > p[axis].abs() {
                axis = k;
            }
        }
        let (b, c) = match axis {
            0 => (1, 2),
            1 => (2, 0),
            _ => (0, 1),
        };
        let m = p[axis].abs();
        let side = f64::from(1u32 << FINEST);
        let index = |v: f64| ((v / m + 1.0) / 2.0 * side).floor().clamp(0.0, side - 1.0) as u32;
        Cell {
            face: axis as u8 + if p[axis] < 0.0 { 3 } else { 0 },
            level: FINEST,
            i: index(p[b]),
            j: index(p[c]),
        }
    }

    /// The cell containing this one at the coarser `level`.
    pub fn truncated(self, level: u8) -> Cell {
        let level = level.min(self.level);
        let shift = u32::from(self.level - level);
        Cell {
            face: self.face,
            level,
            i: self.i >> shift,
            j: self.j >> shift,
        }
    }
}

impl fmt::Display for Cell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "F{}/L{}/{}-{}", self.face, self.level, self.i, self.j)
    }
}

/// The public cell of a place on the corridor.
pub(crate) fn public_cell(corridor: &Corridor, station: f64, offset: f64) -> Cell {
    let (x, y) = corridor.pose(station, offset);
    let lat = ORIGIN.0 + y / METRES_PER_DEGREE;
    let lon = ORIGIN.1 + x / (METRES_PER_DEGREE * ORIGIN.0.to_radians().cos());
    Cell::of(lat, lon).truncated(PUBLIC_LEVEL)
}

/// What the review decided.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Accepted as a reviewed proposal; spending and execution are not decided by it.
    Accepted,
    /// More evidence is needed first.
    Evidence(String),
}

/// An issue's proposal and its review.
#[derive(Clone, Debug, PartialEq)]
pub struct Reviewed {
    pub change: String,
    /// The declared quantity, in cubic metres of concrete; `None` when none is needed.
    pub concrete: Option<Q>,
    /// The estimate in EUR cents; `None` when it cannot be made yet.
    pub estimate: Option<Q>,
    pub outcome: Outcome,
}

/// Prepares and reviews the proposal for `issue`: the survey must cover its place.
pub fn review(corridor: &Corridor, issue: &Issue, obs: &[Observation]) -> Option<Reviewed> {
    let first = obs.get(*issue.members.first()?)?;
    let (change, concrete) = match issue.category {
        Category::Accessibility => {
            let mm3 = RISE_MM
                .checked_mul(SLOPE)?
                .checked_mul(RAMP_WIDTH_MM)?
                .checked_mul(SLAB_MM)?;
            (
                "Rebuild the kerb ramp at 1:12, 1.5 m wide".to_string(),
                Some(Q::new(mm3, 1_000_000_000)?),
            )
        }
        Category::Maintenance => ("Replace the missing drain grate".to_string(), None),
    };
    Some(match corridor.ground(first.station) {
        None => Reviewed {
            change,
            concrete,
            estimate: None,
            outcome: Outcome::Evidence(format!(
                "survey the corridor at {:.2} m: its base level is unknown",
                first.station
            )),
        },
        Some(_) => Reviewed {
            change,
            concrete,
            estimate: match concrete {
                Some(m3) => Some(m3.times(Q::int(CONCRETE_CENTS))?),
                None => Some(Q::ZERO),
            },
            outcome: Outcome::Accepted,
        },
    })
}

fn side(offset: f64) -> String {
    if offset > 0.0 {
        format!("left {offset:.2} m")
    } else {
        format!("right {:.2} m", -offset)
    }
}

fn status_of(r: &Reviewed) -> &'static str {
    match r.outcome {
        Outcome::Accepted => "reviewed: accepted",
        Outcome::Evidence(_) => "evidence requested",
    }
}

/// The issue's letter: A, B, …
fn letter(i: usize) -> char {
    u8::try_from(i)
        .ok()
        .and_then(|i| b'A'.checked_add(i))
        .map_or('?', char::from)
}

/// The accepted corridor's quantities, as shown.
fn quantities(corridor: &Corridor) -> String {
    let (cut, fill, unknown) = corridor.quantities();
    format!("cut {cut:.3} m³ · fill {fill:.3} m³ · unknown length {unknown:.2} m")
}

/// "Site issue": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    let fields: Vec<&str> = INITIAL.split('|').collect();
    let corridor = match fields.as_slice() {
        [design, survey, ..] => Corridor::parse(design, survey),
        _ => Err("the corridor fixture is not readable".to_string()),
    };
    let corridor = match corridor {
        Ok(c) => c,
        Err(why) => return (format!("{BENCH}: {why}"), Vec::new()),
    };
    let calendar: Calendar = b14().calendar;
    let obs = &OBSERVATIONS;
    let mut lines = Vec::new();
    let before = quantities(&corridor);
    lines.push(format!("Accepted corridor quantities · {before}"));

    // The source evidence, as the reviewer sees it: shown last, after what came of it.
    let mut sources = Vec::new();
    for (n, o) in obs.iter().enumerate() {
        sources.push(format!(
            "Reviewer · Observation {} · {} by {} · {} · station {:.2} m, {} · \"{}\" · {} · \
             happened {}, received {} · {}",
            n + 1,
            o.source,
            o.reporter,
            o.category.word(),
            o.station,
            side(o.offset),
            o.said,
            o.evidence,
            calendar.date(o.happened),
            calendar.date(o.received),
            if o.confirmed {
                "confirmed"
            } else {
                "unverified"
            }
        ));
    }

    // Issues, proposals and reviews.
    let issues = group(obs);
    let mut sink = Proposals::default();
    let mut reviewed = Vec::new();
    for (i, issue) in issues.iter().enumerate() {
        let Some(r) = review(&corridor, issue, obs) else {
            return (format!("{BENCH}: a quantity left its exact range"), lines);
        };
        let name = format!("Issue {}", letter(i));
        let amount = r.concrete.map_or_else(
            || "no concrete".to_string(),
            |m3| format!("concrete {} m³", m3.fixed(3)),
        );
        let estimate = r.estimate.map_or_else(
            || "estimate incomplete".to_string(),
            |c| format!("estimated {} EUR", money(c)),
        );
        lines.push(format!(
            "Proposal · {name} · {} · {} · {amount} · {estimate} · {} {}",
            issue.category.word(),
            r.change,
            issue.members.len(),
            if issue.members.len() == 1 {
                "report"
            } else {
                "reports"
            }
        ));
        match (&r.outcome, r.estimate) {
            (Outcome::Accepted, Some(cents)) => {
                lines.push(format!(
                    "Review · {name} · accepted as a reviewed proposal by {AUTHORITY}; spending \
                     and execution not approved: the budget holder and a work order decide them"
                ));
                sink.propose(format!(
                    "Ask the budget holder for {} EUR for {name}",
                    money(cents)
                ));
            }
            (Outcome::Accepted, None) => {}
            (Outcome::Evidence(why), _) => {
                lines.push(format!("Review · {name} · evidence requested: {why}"));
                sink.propose(format!("Survey request for {name}"));
            }
        }
        reviewed.push(r);
    }

    // The reviewer beside the visitor.
    for (i, (issue, r)) in issues.iter().zip(&reviewed).enumerate() {
        let members: Vec<&Observation> = issue.members.iter().filter_map(|&m| obs.get(m)).collect();
        let Some(first) = members.first() else {
            continue;
        };
        let reporters: Vec<&str> = members.iter().map(|o| o.reporter).collect();
        let evidence: Vec<&str> = members.iter().map(|o| o.evidence).collect();
        let confirmed = members.iter().filter(|o| o.confirmed).count();
        let (x, y) = corridor.pose(first.station, first.offset);
        lines.push(format!(
            "Reviewer · Issue {} · {} · {} · {} reports ({}), {confirmed} confirmed · evidence: {} \
             · station {:.2} m, {} at local ({x:.2}, {y:.2}) m",
            letter(i),
            issue.category.word(),
            status_of(r),
            members.len(),
            reporters.join(", "),
            evidence.join(", "),
            first.station,
            side(first.offset)
        ));
    }
    let mut cells: Vec<(Cell, usize)> = Vec::new();
    for (i, (issue, r)) in issues.iter().zip(&reviewed).enumerate() {
        let Some(first) = issue.members.first().and_then(|&m| obs.get(m)) else {
            continue;
        };
        let cell = public_cell(&corridor, first.station, first.offset);
        let count = issue.members.len();
        match cells.iter_mut().find(|(c, _)| *c == cell) {
            Some((_, n)) => *n = n.saturating_add(count),
            None => cells.push((cell, count)),
        }
        let shown = if count >= MIN_GROUP {
            format!("{count} reports")
        } else {
            format!("fewer than {MIN_GROUP} reports")
        };
        lines.push(format!(
            "Visitor · Issue {} · {} · {} · {shown} · cell {cell}",
            letter(i),
            issue.category.word(),
            status_of(r)
        ));
    }
    for (cell, n) in &cells {
        let shown = if *n >= MIN_GROUP {
            format!("{n} reports")
        } else {
            format!("fewer than {MIN_GROUP} reports")
        };
        lines.push(format!(
            "Visitor · public aggregate · {shown} in cell {cell}"
        ));
    }
    lines.push(
        "Visitor · withheld: who reported, what they sent, the exact place and the source days"
            .to_string(),
    );
    lines.push(format!(
        "Published fields · category, review status, report count of {MIN_GROUP} or more, cell \
         at level {PUBLIC_LEVEL}"
    ));
    for p in sink.all() {
        lines.push(format!("Proposal (not sent) · {}", p.text));
    }
    let after = quantities(&corridor);
    let same = if after == before {
        "unchanged"
    } else {
        "changed"
    };
    // Shown beside the quantities before.
    lines.insert(
        1,
        format!("Accepted corridor quantities after the review · {same} · {after}"),
    );

    lines.extend(sources);

    let decided: Vec<String> = reviewed
        .iter()
        .enumerate()
        .map(|(i, r)| format!("Issue {} {}", letter(i), status_of(r)))
        .collect();
    let status = format!(
        "{BENCH}: {} observations in {} issues; {}; spending not approved; the visitor sees no \
         reporter or evidence; accepted quantities {same}",
        obs.len(),
        issues.len(),
        decided.join(", ")
    );
    (status, lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corridor() -> Corridor {
        let fields: Vec<&str> = INITIAL.split('|').collect();
        Corridor::parse(fields[0], fields[1]).unwrap()
    }

    #[test]
    fn duplicate_reports_share_an_issue() {
        let issues = group(&OBSERVATIONS);
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].members, vec![0, 1, 2]);
        assert_eq!(issues[1].members, vec![3]);
    }

    #[test]
    fn a_covered_place_is_accepted_and_a_survey_gap_asks_for_evidence() {
        let c = corridor();
        let issues = group(&OBSERVATIONS);
        let a = review(&c, &issues[0], &OBSERVATIONS).unwrap();
        assert_eq!(a.outcome, Outcome::Accepted);
        assert_eq!(a.concrete, Q::new(324, 1_000));
        assert_eq!(a.estimate, Some(Q::int(21_060)));
        let b = review(&c, &issues[1], &OBSERVATIONS).unwrap();
        assert!(matches!(b.outcome, Outcome::Evidence(_)));
        assert_eq!(b.estimate, None);
    }

    #[test]
    fn a_public_cell_is_a_truncated_finer_cell() {
        let fine = Cell::of(-23.5505, -46.6333);
        let coarse = fine.truncated(PUBLIC_LEVEL);
        assert_eq!(coarse.level, PUBLIC_LEVEL);
        assert_eq!(coarse.to_string(), "F4/L10/205-995");
        assert_eq!(coarse.truncated(4), fine.truncated(4));
        // Twenty metres apart: the same public cell, different finest cells.
        let near = Cell::of(-23.5505, -46.6333 + 20.0 / 102_000.0);
        assert_eq!(near.truncated(PUBLIC_LEVEL), coarse);
        assert_ne!(near, fine);
    }

    #[test]
    fn the_visitor_sees_permitted_fields_and_the_reviewer_the_evidence() {
        let (status, lines) = bench();
        assert_eq!(
            status,
            "Site issue: 4 observations in 2 issues; Issue A reviewed: accepted, Issue B \
             evidence requested; spending not approved; the visitor sees no reporter or \
             evidence; accepted quantities unchanged"
        );
        let visitor: Vec<&String> = lines.iter().filter(|l| l.starts_with("Visitor")).collect();
        assert!(!visitor.is_empty());
        for l in &visitor {
            for private in ["resident", "inspector", "photo", "survey note", "station"] {
                assert!(!l.contains(private), "{l}");
            }
        }
        assert!(lines.iter().any(|l| l.starts_with(
            "Visitor · Issue A · Accessibility barrier · reviewed: accepted · 3 reports · cell "
        )));
        assert!(lines.iter().any(|l| l.starts_with(
            "Visitor · Issue B · Maintenance · evidence requested · fewer than 3 reports · cell "
        )));
        assert!(lines.iter().any(|l| l.starts_with(
            "Reviewer · Issue A · Accessibility barrier · reviewed: accepted · 3 reports \
             (resident-17, resident-22, inspector-3), 1 confirmed · evidence: photo a91c, photo \
             07de, survey note 12 · station 38.00 m, left 3.50 m at local "
        )));
        assert!(lines.contains(
            &"Proposal · Issue A · Accessibility barrier · Rebuild the kerb ramp at 1:12, 1.5 m \
              wide · concrete 0.324 m³ · estimated 210.60 EUR · 3 reports"
                .to_string()
        ));
        assert!(lines.contains(
            &"Proposal (not sent) · Ask the budget holder for 210.60 EUR for Issue A".to_string()
        ));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Accepted corridor quantities after the review · unchanged"))
        );
    }
}
