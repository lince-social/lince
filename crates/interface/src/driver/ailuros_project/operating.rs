//! An operating point attached to a terminal (Package, "Attach an operating point to J1.2 using
//! 13. A topology or resistance edit invalidates the generated circuit result. A purely
//! mechanical cutout change leaves an ideal electrical result current. A physical model that read
//! the changed geometry needs a new run.").
//!
//! `Attach operating point` keeps the last reading on the selected terminal with the digests of
//! what it read: the sheet (topology and values), the bench's contact table, the board and the
//! mechanical sources. `Attached result` compares those digests with the project now and asks
//! [`lince_ailuros_project::study::invalidates`] what the change does:
//!
//! - a sheet edit, or a contact-table edit for an As wired reading, is a topology or value change:
//!   the result is **stale**;
//! - a board edit is a geometry change the As routed extraction read: that result **needs a new
//!   run**, while an ideal As drawn or As wired result stays **current**;
//! - a mechanical edit alone (a cutout, a fillet) leaves the result **current**: no reading here
//!   reads mechanical geometry.

use std::collections::BTreeMap;

use lince_ailuros_project::bench::Which;
use crate::driver::experiment::selected;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef, Quantity};
use lince_ailuros_project::session::{Session, Staged, sha256_hex};
use lince_ailuros_project::study::{Change, Invalidation, invalidates};

/// The digests of what a reading can depend on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Digests {
    /// `electronics/` schematic sources and symbol libraries: topology and values.
    pub(crate) sheet: String,
    /// `bench/`: the prototype's contact table, what As wired reads.
    pub(crate) bench: String,
    /// `electronics/` boards: the copper As routed extracts.
    pub(crate) board: String,
    /// `mechanical/`: housings, cutouts, parts.
    pub(crate) mechanical: String,
}

impl Digests {
    /// The digests of `sources` now.
    pub(crate) fn of(sources: &BTreeMap<String, Staged>) -> Digests {
        let over = |keep: &dyn Fn(&str) -> bool| {
            let joined: String = sources
                .iter()
                .filter(|(path, _)| keep(path))
                .map(|(path, staged)| format!("{path}={}\n", staged.digest))
                .collect();
            sha256_hex(joined.as_bytes())
        };
        Digests {
            sheet: over(&|p| {
                p.starts_with("electronics/")
                    && (p.ends_with(".kicad_sch") || p.ends_with(".kicad_sym"))
            }),
            bench: over(&|p| p.starts_with("bench/")),
            board: over(&|p| p.starts_with("electronics/") && p.ends_with(".kicad_pcb")),
            mechanical: over(&|p| p.starts_with("mechanical/")),
        }
    }
}

/// A reading attached to a terminal, with what it read.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Attached {
    /// The terminal it is attached to.
    pub(crate) at: ObjectRef,
    /// The result's own reference.
    pub(crate) result: ObjectRef,
    pub(crate) reading: Quantity,
    pub(crate) which: Which,
    pub(crate) read: Digests,
}

/// What has changed since `attached` was taken, as a study change, or `None` when nothing it
/// could depend on did.
pub(crate) fn change(attached: &Attached, now: &Digests) -> Option<(Change, &'static str)> {
    let results = vec![attached.result.clone()];
    let at = attached.at.clone();
    let then = &attached.read;
    if now.sheet != then.sheet {
        return Some((
            Change::Topology { at, results },
            "a topology or value edit on the sheet",
        ));
    }
    if attached.which == Which::AsWired && now.bench != then.bench {
        return Some((
            Change::Topology { at, results },
            "a contact-table edit As wired reads",
        ));
    }
    let routed = attached.which == Which::AsRouted;
    if now.board != then.board {
        let (ideal_electrical, read_geometry) = if routed {
            (Vec::new(), results)
        } else {
            (results, Vec::new())
        };
        return Some((
            Change::Geometry {
                at,
                mechanical_only: !routed,
                ideal_electrical,
                read_geometry,
            },
            "a board geometry edit",
        ));
    }
    if now.mechanical != then.mechanical {
        return Some((
            Change::Geometry {
                at,
                mechanical_only: true,
                ideal_electrical: results,
                read_geometry: Vec::new(),
            },
            "a purely mechanical edit",
        ));
    }
    None
}

/// `Attached result`: the attached reading and whether it still covers its inputs.
pub(crate) fn text(attached: &Attached, now: &Digests) -> String {
    let head = format!(
        "{} on {} ({})",
        attached.reading.text,
        attached.at.label(),
        attached.which.name()
    );
    match change(attached, now) {
        None => format!("{head} · current: nothing it read has changed"),
        Some((change, what)) => {
            let Invalidation {
                stale, needs_run, ..
            } = invalidates(&change);
            if !stale.is_empty() {
                format!(
                    "{head} · stale after {what}: kept with its earlier revision, a fresh circuit \
                     result is needed"
                )
            } else if !needs_run.is_empty() {
                format!(
                    "{head} · needs a new run after {what}: the physical model read the changed \
                     geometry"
                )
            } else {
                format!(
                    "{head} · current after {what}: an ideal electrical result reads no geometry"
                )
            }
        }
    }
}

/// The project keeps a link to one immutable trace. Changing the selected pin,
/// the implementation switch, or the latest run cannot change this link.
const POINT: &str = "experiments/attached-point.link.json";
const SCHEMA: &str = "ailuros.attached-operating-point/1";

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Prediction {
    schema: String,
    id: String,
    run: u64,
    trace: String,
    board: String,
    mechanical: String,
}

fn fingerprint(trace: &selected::Trace) -> Result<String, String> {
    serde_json::to_vec(trace).map(|bytes| sha256_hex(&bytes)).map_err(|e| e.to_string())
}

impl Prediction {
    /// Capture from the archived trace, before the next editor action.
    pub(crate) fn capture(session: &Session, id: &str, solved: &selected::Trace) -> Result<Self, String> {
        let trace = selected::traces(session, id)?.into_iter()
            .find(|t| t.run == solved.run && t.inputs == solved.inputs
                && t.experiment == solved.experiment)
            .ok_or("the operating point has no matching saved trace")?;
        let read = Digests::of(session.sources());
        Ok(Self {
            schema: SCHEMA.to_owned(),
            id: id.to_owned(),
            run: trace.run,
            trace: fingerprint(&trace)?,
            board: read.board,
            mechanical: read.mechanical,
        })
    }

    /// Resolve the pin from the recipe bytes the solver read, even after an edit
    /// or reopen. The trace archive validates the original inputs and producer.
    fn resolve(&self, session: &Session) -> Result<Observation, String> {
        if self.schema != SCHEMA {
            return Err("unknown operating point link schema".to_owned());
        }
        let trace = selected::traces(session, &self.id)?.into_iter()
            .find(|t| t.run == self.run)
            .ok_or("the attached run is missing")?;
        if fingerprint(&trace)? != self.trace {
            return Err("the attached trace has changed".to_owned());
        }
        let recipe = selected::recipe_path(&self.id);
        let digest = trace.inputs.get(&recipe).ok_or("the original recipe is missing")?;
        let saved = session.require_current(&selected::input_path(digest))?;
        let setup = selected::Setup::read(&saved.bytes)?;
        if setup.id != self.id || setup.conditions() != trace.conditions {
            return Err("the saved recipe does not match the trace".to_owned());
        }
        let at = ObjectRef::new(
            session.project().clone(),
            Vec::new(),
            Discipline::Electronics,
            ObjectKey::SheetPin {
                sheet_path: setup.observed.path,
                symbol: setup.observed.symbol,
                pin: setup.observed.pin,
            },
        ).map_err(|e| e.to_string())?;
        let result = ObjectRef::result(session.project(), &self.id, &self.trace)
            .map_err(|e| e.to_string())?;
        let reading = Quantity::displayed(
            trace.volts, "V", &format!("{} reads {:.6} V", trace.observed, trace.volts),
        );
        let mut now = Digests::of(session.sources());
        let unchanged = |(path, digest): (&String, &String)| {
            session.require_current(path).is_ok_and(|s| &s.digest == digest)
        };
        // Only the hierarchy members the solver actually read count as sheet inputs.
        // A meter edit is a separate dependency even if the circuit has not changed.
        let sheet_changed = !trace.inputs.iter().filter(|(p, _)| *p != &recipe).all(unchanged);
        now.sheet = if sheet_changed { String::new() } else { trace.sheet_digest.clone() };
        let read = Digests {
            sheet: trace.sheet_digest,
            board: self.board.clone(),
            mechanical: self.mechanical.clone(),
            bench: now.bench.clone(),
        };
        let point = Attached { at, result, reading, which: Which::AsDrawn, read };
        let problem = if sheet_changed {
            Some("stale after a topology or value edit on the sheet")
        } else if !unchanged((&recipe, digest)) {
            Some("stale after a change to the experiment or meter")
        } else if let Some(leads) = setup.parasitics {
            if selected::select_parasitics(session, &leads.path).as_ref() != Ok(&leads) {
                Some("needs a new run after a change to the selected physical path or board")
            } else {
                None
            }
        } else {
            None
        };
        Ok(Observation { point, now, problem, parasitics: trace.parasitics })
    }

    pub(crate) fn describe(&self, session: &Session) -> String {
        match self.resolve(session) {
            Ok(o) => {
                let description = match o.problem {
                    Some(why) => format!("{} ({}) · {why}", o.point.reading.text, o.point.which),
                    None => text(&o.point, &o.now),
                };
                let path = o.parasitics.map(|p| format!(" · with {p}")).unwrap_or_default();
                format!("{description}{path} · {} run {}", self.id, self.run)
            }
            Err(why) => format!("unverified · {why}"),
        }
    }

    pub(crate) fn attach(&self, session: &mut Session, at: &ObjectRef) -> Result<String, String> {
        let observed = self.resolve(session)?;
        if &observed.point.at != at {
            return Err(format!("select the terminal that ran · {}", observed.point.reading.text));
        }
        if let Some(why) = observed.problem {
            return Err(format!("{why} · run the circuit again"));
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        super::power::stage(session, POINT, bytes, "Attach operating point")?;
        Ok(format!("Attached {} ({}).", observed.point.reading.text, observed.point.which))
    }
}

struct Observation {
    point: Attached,
    now: Digests,
    problem: Option<&'static str>,
    parasitics: Option<String>,
}

pub(crate) fn attached(session: &Session) -> String {
    let Some(bytes) = session.bytes_of(POINT) else {
        return "no operating point attached".to_owned();
    };
    match serde_json::from_slice::<Prediction>(bytes) {
        Ok(prediction) => prediction.describe(session),
        Err(why) => format!("unverified · invalid operating point link · {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attached(which: Which) -> Attached {
        let project = lince_ailuros_project::ProjectId("p".into());
        let at = ObjectRef::source(&project, "electronics/lamp.kicad_sch").unwrap();
        let result = ObjectRef::result(&project, "operating-point", "abc").unwrap();
        Attached {
            at,
            result,
            reading: Quantity::new(2.5, "V"),
            which,
            read: Digests {
                sheet: "s".into(),
                bench: "b".into(),
                board: "r".into(),
                mechanical: "m".into(),
            },
        }
    }

    /// Package line 152: a sheet edit makes the result stale, a cutout leaves it current, and a
    /// board edit leaves an ideal result current while the As routed result needs a new run.
    #[test]
    fn each_edit_does_to_the_attached_result_what_it_reached() {
        let drawn = attached(Which::AsDrawn);
        let same = drawn.read.clone();
        assert!(change(&drawn, &same).is_none());
        assert!(text(&drawn, &same).contains("current: nothing it read has changed"));

        let resistance = Digests {
            sheet: "s2".into(),
            ..same.clone()
        };
        assert!(text(&drawn, &resistance).contains("stale"));

        let cutout = Digests {
            mechanical: "m2".into(),
            ..same.clone()
        };
        let said = text(&drawn, &cutout);
        assert!(said.contains("current after a purely mechanical edit"), "{said}");

        let board = Digests {
            board: "r2".into(),
            ..same.clone()
        };
        assert!(text(&drawn, &board).contains("current after a board geometry edit"));
        let routed = attached(Which::AsRouted);
        assert!(text(&routed, &board).contains("needs a new run"));
        assert!(text(&routed, &cutout).contains("current"), "a cutout reads no copper");

        let rewired = Digests {
            bench: "b2".into(),
            ..same.clone()
        };
        assert!(text(&attached(Which::AsWired), &rewired).contains("stale"));
        assert!(text(&drawn, &rewired).contains("current: nothing it read"));
    }
}
