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
use lince_ailuros_project::objects::{ObjectRef, Quantity};
use lince_ailuros_project::session::{Staged, sha256_hex};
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
