//! **What a delivery's inspection observed** (19, "Present … inspection steps"; "Compare measured
//! fits and electrical continuity against the inspection plan").
//!
//! `Record inspection` appends evidence for a step of the prepared delivery, starting at
//! `evidence/inspection/<step>.json`, with the digest of every source the delivery was reviewed
//! from. The observation is judged against the step's acceptance each time the delivery is read
//! ([`held`]), so a step holds only while
//!
//! - its observation was recorded against the sources as the project holds them now (a later
//!   edit of the board makes it stale), and
//! - what was observed meets the acceptance. An observation outside it is still kept, because a
//!   failed inspection is evidence too, and it blocks publication by name.
//!
//! What each step takes, typed in `Inspection observed`:
//!
//! | Step | Observed | Accepted when |
//! | --- | --- | --- |
//! | `continuity` | continuous groups, unintended joins (`3, 0`) | the groups equal the delivery's copper islands and nothing else is joined |
//! | `faces` | reference with face or DNP (`J1 top, R1 DNP, R2 bottom`) | exactly the fitted placements and the intentionally empty positions |
//! | `drills` | each finished diameter in mm (`1, 1, 1, 0.4`) | one per drill, each within ±[`DRILL_TOLERANCE_MM`] of its own |
//! | `fit` | the gap on each side of the plug in mm (`0.4, 0.6`) | at least two sides, every gap positive |
//!
//! The `firmware` step is never typed: it is held by the installation record of 14 that saw the
//! unit start the image ([`super::started`]).
//!
//! An entry that is not a measurement of its step (no numbers, the wrong count of them, an
//! unknown face) is refused and nothing is written.

mod observations;
pub(crate) use observations::describe;
pub(super) use observations::unit;
use lince_ailuros_project::study::measurement::Setup;
use std::collections::BTreeSet;

use lince_ailuros_package::Role;
use lince_ailuros_project::objects::ObjectRef;
use lince_ailuros_project::scene::parse_amount;
use lince_scene::doc::Decimal;
use lince_ailuros_project::release::{self, Side, SourceCheck};
use lince_ailuros_project::session::Session;

use super::{INSPECTION, Prepared};

/// The schema an observation is written in.
pub(crate) const SCHEMA: &str = "ailuros.inspection/1";
/// The step held by the installation record instead of a typed observation.
pub(crate) const FIRMWARE: &str = "firmware";
/// What a step with no observation says.
pub(crate) const NOT_RECORDED: &str = "no recorded observation";
/// How far a finished drill may be from its drilled diameter, in mm: the ±0.08 mm (about ±3 mil)
/// finished-hole tolerance plated holes are commonly fabricated to. Stated in the step's
/// acceptance, so the recipient judges by the same number.
pub(crate) const DRILL_TOLERANCE_MM: Decimal = Decimal {
    mantissa: 8,
    scale: 2,
};

/// What a step's observation is judged against, reconstructed from the accepted layout.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Expected {
    /// The copper islands of every delivered board: the groups a continuity test must find.
    pub(crate) groups: usize,
    /// Each referenced part with the face it is accepted on.
    pub(crate) faces: BTreeSet<(String, Side)>,
    /// These positions retain their lands, but must be visibly empty.
    pub(crate) unpopulated: BTreeSet<String>,
    /// Every drill's finished diameter in mm, component holes and vias alike.
    pub(crate) drills: Vec<f64>,
}

/// An observation judged against its step.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Judged {
    /// It meets the acceptance; what it established.
    Meets(String),
    /// It does not; why.
    Fails(String),
}

/// Where the observation of step `id` is kept.
pub(crate) fn path(id: &str) -> String {
    format!("{INSPECTION}{id}.json")
}

/// A drill or clearance may carry mm. Counts are unitless. Keep each
/// observation as entered until the decision has been made.
fn numbers(text: &str, mm: bool) -> Result<Vec<Decimal>, String> {
    text.split([',', ';'])
        .map(str::trim)
        .map(|item| {
            let number = if mm {
                item.strip_suffix("mm").unwrap_or(item)
            } else {
                item
            };
            parse_amount(number).ok_or_else(|| format!("{item:?} is not an exact number"))
        })
        .collect()
}

fn count(value: Decimal, what: &str) -> Result<usize, String> {
    value
        .rescale(0)
        .and_then(|integer| usize::try_from(integer.mantissa).ok())
        .ok_or_else(|| format!("{what} is a whole count, and {value} is not"))
}

fn decimal(value: f64) -> Result<Decimal, String> {
    parse_amount(&value.to_string()).ok_or_else(|| "Measurement exceeds the decimal range.".into())
}

/// Acquisition records store a numerical uncertainty. Do not let a rounded
/// or underflowed value clear a step when the typed interval would not.
pub(super) fn read_setup(
    device: &str,
    config: &str,
    at: &str,
    uncertainty: &str,
    unit: &str,
) -> Result<Setup, String> {
    let setup = Setup::read(device, config, at, uncertainty, unit)?;
    let saved = decimal(setup.uncertainty)?;
    if parse_amount(uncertainty).and_then(|n| n.rescale(saved.scale)) != Some(saved) {
        return Err("The inspection cannot store this uncertainty exactly.".into());
    }
    Ok(setup)
}

const RANGE: &str = "The inspection exceeds the exact decimal range.";

/// Use one common scale for the ordering, the signed distances to each
/// intended diameter, and the entire uncertainty interval. The specification
/// includes both endpoints of the finished-hole tolerance.
fn drills(text: &str, expected: &Expected, radius: Decimal) -> Result<Judged, String> {
    let shape = "drills takes each finished diameter in mm, such as \"1, 1, 1, 0.4\"";
    let got = numbers(text, true).map_err(|why| format!("{why}: {shape}"))?;
    if let Some(bad) = got.iter().find(|d| d.mantissa <= 0) {
        return Err(format!(
            "a finished diameter is positive, and {bad} mm is not"
        ));
    }
    let want = expected
        .drills
        .iter()
        .copied()
        .map(decimal)
        .collect::<Result<Vec<_>, _>>()?;
    if got.len() != want.len() {
        return Ok(Judged::Fails(format!(
            "observed {} drill(s) where the delivery has {}",
            got.len(),
            want.len()
        )));
    }
    if want.iter().any(|v| v.mantissa <= 0) {
        return Err("The intended drill diameter must be positive.".into());
    }
    let scale = got
        .iter()
        .chain(&want)
        .fold(DRILL_TOLERANCE_MM.scale.max(radius.scale), |scale, n| {
            scale.max(n.scale)
        });
    let scaled = |n: Decimal| n.rescale(scale).map(|x| x.mantissa).ok_or(RANGE);
    let sorted = |values: Vec<Decimal>| -> Result<Vec<i128>, String> {
        let mut values = values
            .into_iter()
            .map(scaled)
            .collect::<Result<Vec<_>, _>>()?;
        values.sort_unstable();
        Ok(values)
    };
    let tolerance = scaled(DRILL_TOLERANCE_MM)?;
    let error = scaled(radius)?;
    let mm = |mantissa| Decimal { mantissa, scale };
    let mut off = Vec::new();
    let mut uncertain = false;
    for (a, b) in sorted(got)?.into_iter().zip(sorted(want)?) {
        // Both diameters are positive, so their difference fits in i128.
        let distance = (a - b).abs();
        if distance > tolerance {
            off.push(format!("{} mm where {} mm is drilled", mm(a), mm(b)));
        } else if a <= error || error > tolerance - distance {
            uncertain = true;
        }
    }
    Ok(if !off.is_empty() {
        Judged::Fails(format!(
            "outside ±{DRILL_TOLERANCE_MM} mm: {}",
            off.join(", ")
        ))
    } else if uncertain {
        Judged::Fails(format!(
            "inconclusive within ±{radius} mm. Refine the measurement"
        ))
    } else {
        Judged::Meets(format!(
            "{} drill(s), each within ±{DRILL_TOLERANCE_MM} mm of its diameter",
            expected.drills.len()
        ))
    })
}

/// The face a typed word names.
fn face(word: &str) -> Option<Side> {
    match word.to_ascii_lowercase().as_str() {
        "top" | "front" => Some(Side::Top),
        "bottom" | "back" => Some(Side::Bottom),
        _ => None,
    }
}

/// `reference face` pairs, listed.
fn listed(faces: &BTreeSet<(String, Side)>) -> String {
    if faces.is_empty() {
        return "none".to_owned();
    }
    faces
        .iter()
        .map(|(reference, side)| format!("{reference} {side}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Judge `observed` for step `id` against `expected`. `Err` when the entry is not a measurement of
/// that step at all.
pub(crate) fn judge(id: &str, observed: &str, expected: &Expected) -> Result<Judged, String> {
    match id {
        "continuity" => {
            let shape = || {
                format!(
                    "continuity takes two whole numbers, the continuous groups and the unintended \
                     joins, such as \"{}, 0\"",
                    expected.groups
                )
            };
            let found = numbers(observed, false).map_err(|why| format!("{why}: {}", shape()))?;
            let [groups, joins] = found.as_slice() else {
                return Err(shape());
            };
            let groups = count(*groups, "a group count")?;
            let joins = count(*joins, "a join count")?;
            Ok(if groups == expected.groups && joins == 0 {
                Judged::Meets(format!(
                    "{groups} continuous group(s) and no unintended join"
                ))
            } else {
                Judged::Fails(format!(
                    "observed {groups} continuous group(s) and {joins} unintended join(s) where \
                     the delivery needs {} and none",
                    expected.groups
                ))
            })
        }
        "faces" => {
            let mut seen = BTreeSet::new();
            let mut empty = BTreeSet::new();
            let mut references = BTreeSet::new();
            for item in observed.split([',', ';']).map(str::trim).filter(|i| !i.is_empty()) {
                let words: Vec<&str> = item.split_whitespace().collect();
                let [reference, side] = words.as_slice() else {
                    return Err(format!(
                        "{item:?} is not a reference and a face: faces takes pairs such as \"J1 \
                         top, R1 bottom\""
                    ));
                };
                if !references.insert(*reference) {
                    return Err(format!("Record {reference} only once."));
                }
                if side.eq_ignore_ascii_case("dnp") || side.eq_ignore_ascii_case("unpopulated") {
                    empty.insert((*reference).to_owned());
                    continue;
                }
                let Some(side) = face(side) else {
                    return Err(format!(
                        "{side:?} is not a face: name it top (front) or bottom (back)"
                    ));
                };
                seen.insert(((*reference).to_owned(), side));
            }
            if references.is_empty() {
                return Err("faces takes pairs such as \"J1 top, R1 bottom\"".to_owned());
            }
            if empty != expected.unpopulated {
                let missing = expected.unpopulated.difference(&empty).cloned().collect::<Vec<_>>();
                let extra = empty.difference(&expected.unpopulated).cloned().collect::<Vec<_>>();
                return Ok(Judged::Fails(format!("Expected empty positions missing {missing:?} · unexpected empty positions {extra:?}")));
            }
            Ok(if seen == expected.faces {
                Judged::Meets(format!("every part on its accepted face: {}", listed(&seen)))
            } else {
                let missing: BTreeSet<_> = expected.faces.difference(&seen).cloned().collect();
                let other: BTreeSet<_> = seen.difference(&expected.faces).cloned().collect();
                Judged::Fails(format!(
                    "not as accepted: expected and not observed {} · observed and not accepted {}",
                    listed(&missing),
                    listed(&other)
                ))
            })
        }
        "drills" => drills(observed, expected, Decimal { mantissa: 0, scale: 0 }),
        "fit" => {
            let shape = "fit takes the gap on each side of the plug in mm, such as \"0.4, 0.6\"";
            let gaps = numbers(observed, true).map_err(|why| format!("{why}: {shape}"))?;
            if gaps.len() < 2 {
                return Err(shape.to_owned());
            }
            let closed: Vec<String> = gaps
                .iter()
                .filter(|gap| gap.mantissa <= 0)
                .map(|gap| format!("{gap} mm"))
                .collect();
            Ok(if closed.is_empty() {
                Judged::Meets(format!("a positive gap on each of {} side(s)", gaps.len()))
            } else {
                Judged::Fails(format!(
                    "no clearance on a side: {}",
                    closed.join(", ")
                ))
            })
        }
        FIRMWARE => Err(
            "the firmware step is held by the installation record of the unit that started the \
             image: install the unit, and its boot line is the observation"
                .to_owned(),
        ),
        other => Err(format!("{other} is not an inspection step this build judges")),
    }
}

/// Record what step `id` of `prepared` observed, as evidence. Refused when the delivery has no
/// such step, when the entry is not a measurement of it, or when a reviewed source changed since
/// review; an observation outside the acceptance is kept and says it blocks.
pub(crate) fn record(
    session: &mut Session,
    prepared: &Prepared,
    id: &str,
    observed: &str,
    acquisition: &Setup,
) -> Result<String, String> {
    let id = id.trim();
    let observed = observed.trim();
    let Some(step) = prepared.delivery.inspection.iter().find(|s| s.id == id) else {
        let steps: Vec<&str> = prepared
            .delivery
            .inspection
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        return Err(format!(
            "the prepared delivery has no inspection step {id:?}; type one of {} in Inspection step",
            if steps.is_empty() {
                "none: it has no step".to_owned()
            } else {
                steps.join(", ")
            }
        ));
    };
    if id != FIRMWARE && observed.is_empty() {
        return Err(format!(
            "type what {id} observed in Inspection observed; it is judged against: {}",
            step.acceptance
        ));
    }
    let judged = observations::judge_with(id, observed, &prepared.expected, acquisition)?;
    let previous = observations::history(session, id)?;
    let sequence = previous.count.checked_add(1).ok_or("Inspection history is full.")?;
    let now = super::current(session, prepared);
    let changed: Vec<String> = now
        .changed_sources()
        .iter()
        .map(|s| s.path.to_string())
        .collect();
    if !changed.is_empty() {
        return Err(format!(
            "{} changed since the delivery was reviewed; press Prepare handoff and inspect that \
             revision",
            changed.join(", ")
        ));
    }
    let sources: serde_json::Map<String, serde_json::Value> = now
        .sources
        .iter()
        .map(|s| (s.path.to_string(), serde_json::Value::from(s.found.clone())))
        .collect();
    let document = serde_json::json!({
        "schema": SCHEMA,
        "step": id,
        "sequence":sequence,
        "prior_sha256":previous.digest,
        "acquisition":acquisition,
        "what": step.what,
        "method": step.method,
        "acceptance": step.acceptance,
        "observed": observed,
        "revision": prepared.delivery.revision.0,
        "sources": sources,
    });
    let mut bytes = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    let at = observations::location(id, sequence);
    session
        .stage_source(&at, bytes, Role::Evidence)
        .map_err(|e| e.to_string())?;
    Ok(match judged {
        Judged::Meets(what) => format!(
            "Recorded {id} in {at}: {what}. It meets {} and the step holds.",
            step.acceptance
        ),
        Judged::Fails(why) => format!(
            "Recorded {id} in {at}: {why}. It does not meet {}, so it blocks publication until a \
             passing observation is recorded; editing stays available.",
            step.acceptance
        ),
    })
}

/// The evidence that holds step `id` of a delivery reviewed from `sources`, or why there is none:
/// [`NOT_RECORDED`], a stale observation, an unreadable one or one outside its acceptance.
pub(crate) fn held(
    session: &Session,
    id: &str,
    sources: &[SourceCheck],
    expected: &Expected,
) -> Result<ObjectRef, String> {
    if id == FIRMWARE {
        return super::started(session);
    }
    let Some((at,document,setup))=observations::history(session,id)?.latest else{
        return Err(NOT_RECORDED.to_owned());
    };
    let text = |field: &str| document.get(field).and_then(serde_json::Value::as_str);
    if text("schema") != Some(SCHEMA) {
        return Err(format!("{at} is not an {SCHEMA} observation"));
    }
    if text("step") != Some(id) {
        return Err(format!("{at} records another step"));
    }
    let Some(observed) = text("observed") else {
        return Err(format!("{at} records no observation"));
    };
    let Some(recorded) = document.get("sources").and_then(serde_json::Value::as_object) else {
        return Err(format!("{at} names no source it was observed on"));
    };
    for source in sources {
        let path = source.path.as_str();
        let now = session.bytes_of(path).map(release::digest);
        match recorded.get(path).and_then(serde_json::Value::as_str) {
            Some(then) if Some(then) == now.as_deref() => {}
            Some(_) => {
                return Err(format!(
                    "observed on an earlier {path}: inspect this revision again"
                ));
            }
            None => {
                return Err(format!(
                    "observed without {path} in the delivery: inspect this delivery again"
                ));
            }
        }
    }
    if recorded.len()!=sources.len(){
        return Err(format!("{at} concerns a different set of inspected inputs."));
    }
    match observations::judge_with(id, observed, expected, &setup)? {
        Judged::Meets(_) => ObjectRef::source(session.project(), &at).map_err(|e| e.to_string()),
        Judged::Fails(why) => Err(why),
    }
}
