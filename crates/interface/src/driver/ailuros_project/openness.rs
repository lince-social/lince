//! The **Dependencies** review (01, `Openness.lingua`): before a part or tool is adopted in Custom,
//! its terms and replacement path stand beside the operations it affects, and a builder records a
//! decision on its obligations.
//!
//! - `Declare dependency` adds one inventory item from the typed fields (`Affects`: operations
//!   separated by `;`). `Accept dependency` records an accepting decision on the item named in
//!   `Dependency id` (or the selected dependency) with the typed obligation (`Obligation`:
//!   `subscription`, `account`, `royalty`, … or blank for none). Both are guarded edits through
//!   [`apply_edit`](super::apply_edit), so `requirements/dependencies.json` and
//!   `requirements/decisions.json` are staged, saved and undone like any other edit.
//! - `Run native check` solves the native comparison of every physical implementation with the
//!   sheet (`Session::implementations`) through the session's ledger (`Session::run_local`), over
//!   exactly the files it reads, and selects its target.
//! - `Cite as evidence` records the current result of the selected target as the decision's
//!   evidence, then reads the verified review (`Session::verified_review`) to say whether the
//!   citation holds and whether adoption is still blocked. Evidence that does not hold now (no
//!   current result, another project's, superseded or read from files that moved) is refused by
//!   name before anything is recorded.
//!
//! `Withhold dependency` drops the recorded decision on the typed (or selected) item as one guarded
//! edit (`Change::Invalidate`), and says which operations that takes away from adoption. Editing and
//! saving stay available; `Prepare handoff` then names the affected operation as blocked
//! (Verification `independent_handoff`).
//!
//! `Dependency review` reads the verified review: one line per item with its terms, the
//! operations it affects, its three separate answers, its decision and what blocks adoption.

mod discovery;
mod distribution;
pub(super) use distribution::inventory_controls;
mod metadata;
mod replacement;

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_package::Item;
use lince_ailuros_project::Error;
use lince_ailuros_project::bench::{CONTACTS_PATH, LAYOUT_PATH};
use lince_ailuros_project::dependencies::{
    Change as DependencyChange, Decision, Obligation, ObligationKind, Phase, Tri,
};
use lince_ailuros_project::jobs::{JobKind, JobSpec, Jobs, Landed};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Edit, Local, Session};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, Shared, apply_edit, caption, describe, row_button};

/// The experiment id the native comparison's results are kept under.
const NATIVE_CHECK: &str = "implementations";

/// One labelled input under `row`.
fn input(w: &mut World, row: NodeIdx, name: &str, width: f32) -> NodeIdx {
    let column = look::column(w, row, 2.);
    caption(w, column, name);
    look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        "",
        240,
    )
}

/// The fields, the four commands, the rows and the review, under the Dependencies panel.
pub(crate) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    inventory_controls(w, section, view);
    let row = look::wrap_row(w, section);
    let id = input(w, row, "Dependency id", 140.);
    if let Some(shared) = view.shared(w)
        && let Some((project, dependency)) = view.reviewing.borrow().as_ref()
        && project == &shared.project
        && shared.session.borrow().review().items().contains(&dependency.as_str())
    {
        w.set_field_text(id, dependency);
    }
    let category = input(w, row, "Dependency kind", 150.);
    let terms = input(w, row, "Dependency terms", 140.);
    let redistribution = input(w, row, "Redistribution", 120.);
    let version = input(w, row, "Dependency version", 90.);
    let row = look::wrap_row(w, section);
    let affects = input(w, row, "Affects", 260.);
    let alternative = input(w, row, "Alternative", 260.);
    let source = input(w, row, "Obtained from", 200.);
    let payload = input(w, row, "Project payload path (optional)", 240.);
    let digest = input(w, row, "External SHA-256 (optional)", 220.);
    caption(w, section, "Manual kinds include physical-part, standard, contract and service. The default is external-tool. Keep private terms out of this inventory.");
    discovery::controls(w, section, view, discovery::Fields {
        id, kind: category, terms, redistribution, version, affects, alternative, source, payload, digest,
    });
    {
        let v = view.clone();
        look::button(w, row, "Declare dependency", move |w| {
            let [id, terms, redistribution, version, affects, alternative, source] =
                [id, terms, redistribution, version, affects, alternative, source]
                    .map(|f| look::field_text(w, f));
            let item = declared(
                &id,
                &terms,
                &redistribution,
                &version,
                &affects,
                &alternative,
                &source,
            )
            .and_then(|mut item| {
                let kind = look::field_text(w, category);
                let kind = kind.trim();
                if !kind.is_empty() {
                    if kind.len() > 64 || !kind.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) {
                        return Err("Use a short dependency kind such as physical-part, standard or contract.".into());
                    }
                    item.kind = kind.into();
                }
                let path = look::field_text(w, payload);
                let path = path.trim();
                let external=look::field_text(w,digest);
                let external=external.trim();
                if !external.is_empty() {
                    if !path.is_empty() || external.len()!=64 || !external.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)){
                        return Err("Choose one project path or one external digest of 64 lowercase hexadecimal digits.".into())
                    }
                    item.sha256=Some(external.into());
                    item.digest_scope=Some("external file".into());
                }
                if !path.is_empty() {
                    let shared = v.shared(w).ok_or("Open or start a project first.")?;
                    let session = shared.session.borrow();
                    let member = session
                        .sources()
                        .get(path)
                        .ok_or_else(|| format!("No staged project member at {path}"))?;
                    item.sha256 = Some(member.digest.clone());
                    item.included = true;
                    if kind.is_empty() { item.kind = "embedded-file".into(); }
                    item.digest_scope = Some("project member".into());
                }
                Ok(item)
            });
            run(
                w,
                &v,
                "Declare dependency",
                item.map(|item| DependencyChange::Add(Box::new(item))),
            );
        });
    }
    let row = look::wrap_row(w, section);
    let kind = input(w, row, "Obligation", 110.);
    let covers = input(w, row, "Obligation covers", 200.);
    let duty = input(w, row, "Obligation text", 260.);
    let by = input(w, row, "Decided by", 120.);
    let uses = input(w, row, "Approved uses", 210.);
    caption(w, section, "Blank approves private work only. Add project, bundle or manufacture for each assessed use. A tool binary needs bundle. A notice must contain public text.");
    {
        let v = view.clone();
        look::button(w, row, "Accept dependency", move |w| {
            let [typed, kind, covers, duty, by] =
                [id, kind, covers, duty, by].map(|f| look::field_text(w, f));
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let item = named(&shared, &typed);
            let decision = item.clone().and_then(|item| accepting(&item, &kind, &covers, &duty, &by));
            run(
                w,
                &v,
                "Accept dependency",
                decision.and_then(|d| {
                    let rights = lince_ailuros_project::dependencies::Permissions::parse(
                        &look::field_text(w, uses)
                    )?;
                    Ok(DependencyChange::Authorize(Box::new(d), rights))
                }),
            );
            if let Ok(item) = item
                && shared.session.borrow().review().decision(&item).is_some()
            {
                v.reviewing.replace(Some((shared.project.clone(), item)));
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Withhold dependency", move |w| {
            let typed = look::field_text(w, id);
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let item = match named(&shared, &typed) {
                Ok(item) => item,
                Err(why) => return v.say(w, format!("Withhold dependency was refused: {why}")),
            };
            if shared.session.borrow().review().decision(&item).is_none() {
                return v.say(
                    w,
                    format!(
                        "Withhold dependency was refused: {item} has no recorded decision to \
                         withhold"
                    ),
                );
            }
            apply_edit(
                w,
                &v,
                &shared,
                "Withhold dependency",
                Edit::Dependency(DependencyChange::Invalidate { item: item.clone() }),
            );
            // Withheld only when the edit applied; otherwise its refusal stands as said.
            let said = {
                let session = shared.session.borrow();
                session
                    .review()
                    .decision(&item)
                    .is_none()
                    .then(|| withheld(&session, &item))
            };
            if let Some(said) = said {
                v.say(w, said);
            }
        });
    }
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Run native check", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let runner = super::tools::runner(w);
            let ran = native_check(&mut shared.session.borrow_mut(), &*runner);
            match ran {
                Ok((target, said)) => {
                    shared.select(w, Some(target));
                    v.say(w, said);
                }
                Err(why) => {
                    shared.changed(w);
                    v.say(w, format!("Run native check was refused: {why}"));
                }
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Cite as evidence", move |w| {
            let typed = look::field_text(w, id);
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let prepared = (|| -> Result<(String, ObjectRef, Decision), String> {
                let item = named(&shared, &typed)?;
                let target = shared.selected().ok_or(
                    "nothing is selected: select the check whose current result is the evidence \
                     (Run native check selects its own)",
                )?;
                let session = shared.session.borrow();
                let result = holding(&session, &target)?;
                let decision = cited(&session, &item, &result)?;
                Ok((item, result, decision))
            })();
            let (item, result, decision) = match prepared {
                Ok(prepared) => prepared,
                Err(why) => return v.say(w, format!("Cite as evidence was refused: {why}")),
            };
            apply_edit(
                w,
                &v,
                &shared,
                "Cite as evidence",
                Edit::Dependency(DependencyChange::Record(Box::new(decision))),
            );
            // Recorded only when the edit applied; otherwise its refusal stands as said.
            let recorded = shared
                .session
                .borrow()
                .review()
                .decision(&item)
                .is_some_and(|d| d.evidence.contains(&result));
            if recorded {
                let said = recheck(&shared.session.borrow(), &item, &result);
                v.say(w, said);
            }
        });
    }
    replacement::controls(w, section, view, id);
    let row = look::wrap_row(w, section);
    for (bundle, label) in [(false, "Share project"), (true, "Share project with tools")] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else { return v.say(w, "Open a project first.") };
            let ask = super::Ask::ShareProject {
                bundle,
                attachment: w.get(v.attached),
                generation: shared.session.borrow().generation().0,
            };
            super::pick(w, v.item, ask)
        });
    }
    super::kept::controls(w, section, view, id);
    rows(w, section, view, id);
    let v = view.clone();
    look::status(w, section, "Dependency review", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        Arc::from(review_text(&shared.session.borrow()))
    });
    let v = view.clone();
    look::status(w, section, "Recipient copy", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        Arc::from(recipient_text(&shared.session.borrow()).as_str())
    });
    let v = view.clone();
    look::status(w, section, "Reproduction", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        Arc::from(reproduction_text(&shared.session.borrow()).as_str())
    });
    let v = view.clone();
    look::status(w, section, "Purchased parts", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let parts = shared.session.borrow().purchased_parts();
        if parts.is_empty() {
            return Arc::from("no kept supplier part");
        }
        Arc::from(
            parts
                .iter()
                .map(|part| part.line())
                .collect::<Vec<_>>()
                .join("\n")
                .as_str(),
        )
    });
}

/// `Reproduction`: each archived result, whether it was repeated here from its disclosed inputs,
/// needs a tool or an input this installation lacks, or relies on a binary; each stays
/// examinable ([`Session::reproduction`]).
fn reproduction_text(session: &Session) -> String {
    let rows = session.reproduction();
    if rows.is_empty() {
        return "no archived result in this project".to_owned();
    }
    rows.iter()
        .map(|row| row.line())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `Recipient copy`: the copy rebuilt from permitted assets, what it withholds and why, which
/// references no longer hold in it, and the notices that travel ([`Session::recipient_copy`]).
fn recipient_text(session: &Session) -> String {
    recipient_summary(session.recipient_copy())
}

fn recipient_summary(copy: lince_ailuros_project::session::RecipientCopy) -> String {
    use distribution::label;
    let public = |lines: &[String], separator: &str| {
        lines.iter().map(|line| label(line)).collect::<Vec<_>>().join(separator)
    };
    let withheld: Vec<String> = copy
        .withheld
        .iter()
        .map(|(path, item)| format!("{} ({})", label(path), label(item)))
        .collect();
    format!(
        "{} member(s) travel · withheld: {} · references: {} · needs review: {} · derived files to review: {} · results omitted by choice: {} · export blockers: {} · notices: {}",
        copy.members.len(),
        if withheld.is_empty() {
            "nothing".to_owned()
        } else {
            withheld.join(", ")
        },
        if copy.broken.is_empty() {
            "all hold in the copy".to_owned()
        } else {
            public(&copy.broken, "; ")
        },
        if copy.needs_review.is_empty() {
            "nothing".to_owned()
        } else {
            public(&copy.needs_review, ", ")
        },
        if copy.derived_review.is_empty() { "none".into() } else {
            copy.derived_review.iter().map(|(path, input)| format!("{} uses {}", label(path), label(input)))
                .collect::<Vec<_>>().join(", ")
        },
        if copy.omitted_results.is_empty() { "none".into() } else {
            copy.omitted_results.iter().map(|path| label(path)).collect::<Vec<_>>().join(", ")
        },
        if copy.refusals.is_empty() { "none".into() } else { public(&copy.refusals, ", ") },
        copy.notices.len()
    )
}

/// One row per reviewed item, each selecting its dependency.
fn rows(w: &mut World, section: NodeIdx, view: &Rc<Castle>, field: NodeIdx) {
    let host = look::column(w, section, 2.);
    let keys = view.clone();
    let built = view.clone();
    look::keyed(
        w,
        host,
        move |w| {
            let Some(shared) = keys.shared(w) else {
                return Vec::new();
            };
            let _ = w.get(shared.turn);
            let session = shared.session.borrow();
            session
                .review()
                .items()
                .into_iter()
                .map(|item| item_line(&session, item))
                .collect()
        },
        move |w, parent, line: &String| {
            let id = line.split(" · ").next().unwrap_or_default().to_owned();
            let v = built.clone();
            row_button(w, parent, "Review dependency", line, move |w| {
                let Some(shared) = v.shared(w) else { return };
                match dependency(&shared, &id) {
                    Ok(object) => {
                        let said = format!("Selected {}", describe(&object));
                        w.set_field_text(field, &id);
                        v.reviewing.replace(Some((shared.project.clone(), id.clone())));
                        shared.select(w, Some(object));
                        v.say(w, said);
                    }
                    Err(e) => v.say(w, format!("{id} cannot be selected: {e}")),
                }
            })
        },
    );
}

/// Applies a typed dependency change as one guarded edit, or says why it was not typed.
fn run(w: &mut World, view: &Rc<Castle>, what: &str, change: Result<DependencyChange, String>) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project first.");
    };
    match change {
        Ok(change) => apply_edit(w, view, &shared, what, Edit::Dependency(change)),
        Err(why) => view.say(w, format!("{what} was refused: {why}")),
    }
}

/// The reference to one inventory item.
fn dependency(shared: &Shared, id: &str) -> Result<ObjectRef, Error> {
    ObjectRef::new(
        shared.project.clone(),
        Vec::new(),
        Discipline::Requirements,
        ObjectKey::Dependency { id: id.to_owned() },
    )
}

/// The item a command acts on: the typed id, or the selected dependency when none was typed.
pub(super) fn named(shared: &Shared, typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    if !typed.is_empty() {
        return Ok(typed.to_owned());
    }
    match shared.selected().map(|object| object.key) {
        Some(ObjectKey::Dependency { id }) => Ok(id),
        _ => Err("type a Dependency id or select a dependency".to_owned()),
    }
}

/// The inventory item the fields describe. Its bytes never travel through this command: a
/// declared tool or service is obtained from where it says.
pub(crate) fn declared(
    id: &str,
    terms: &str,
    redistribution: &str,
    version: &str,
    affects: &str,
    alternative: &str,
    source: &str,
) -> Result<Item, String> {
    let required = |value: &str, what: &str| {
        let value = value.trim();
        if value.is_empty() {
            Err(format!("type its {what}"))
        } else {
            Ok(value.to_owned())
        }
    };
    let affects: Vec<String> = affects
        .split(';')
        .map(str::trim)
        .filter(|one| !one.is_empty())
        .map(str::to_owned)
        .collect();
    if affects.is_empty() {
        return Err("name the operations it affects, separated by ;".to_owned());
    }
    let alternative = alternative.trim();
    Ok(Item {
        affects,
        alternative: (!alternative.is_empty()).then(|| alternative.to_owned()),
        digest_scope: None,
        id: required(id, "Dependency id")?,
        included: false,
        kind: "external-tool".to_owned(),
        license: required(terms, "terms (unknown when they are not established)")?,
        origin: "declared in the Dependencies panel".to_owned(),
        reason: None,
        redistribution: required(
            redistribution,
            "redistribution (unknown when it is not established)",
        )?,
        revision: required(version, "version")?,
        sha256: None,
        source: required(source, "source (none when it cannot be obtained)")?,
    })
}

/// An accepting decision with the typed obligation, or none when `kind` is blank.
pub(crate) fn accepting(
    item: &str,
    kind: &str,
    covers: &str,
    duty: &str,
    by: &str,
) -> Result<Decision, String> {
    let kind = kind.trim();
    let obligations = if kind.is_empty() {
        Vec::new()
    } else {
        let kind = ObligationKind::from_id(kind).ok_or_else(|| {
            format!(
                "{kind:?} is not an obligation: retain-notice, share-source, attribution, \
                 field-of-use, royalty, approval, subscription, account or unknown"
            )
        })?;
        let covers: Vec<&str> = covers
            .split(';')
            .map(str::trim)
            .filter(|one| !one.is_empty())
            .collect();
        vec![Obligation::new(kind, &covers, duty.trim())]
    };
    Ok(Decision {
        item: item.to_owned(),
        obligations,
        accepted: true,
        recorded_by: by.trim().to_owned(),
        evidence: Vec::new(),
    })
}

/// The decision on `item` as recorded, with `result` added to its evidence.
pub(super) fn cited(session: &Session, item: &str, result: &ObjectRef) -> Result<Decision, String> {
    let mut decision = session.review().decision(item).cloned().ok_or_else(|| {
        format!("{item} has no recorded decision: accept it first, then cite what supports it")
    })?;
    if decision.evidence.contains(result) {
        return Err(format!("{result} is already cited for {item}"));
    }
    decision.evidence.push(result.clone());
    Ok(decision)
}

/// The current result `target` names, when it holds now: this project's, the ledger's current
/// result for its target, and made from files that have not moved since. Otherwise why not.
pub(crate) fn holding(session: &Session, target: &ObjectRef) -> Result<ObjectRef, String> {
    if &target.project != session.project() {
        return Err(format!(
            "{target} belongs to another project; only this project's own results are evidence"
        ));
    }
    let result = match &target.key {
        ObjectKey::Result { .. } => target.clone(),
        _ => session.ledger().current(target).cloned().ok_or_else(|| {
            format!(
                "{} has no current result: run its check first",
                describe(target)
            )
        })?,
    };
    let inspection = session.inspect_result(&result).map_err(|e| e.to_string())?;
    if !inspection.current {
        let mut why = Vec::new();
        if !inspection.moved.is_empty() {
            why.push(format!("moved since: {}", inspection.moved.join(", ")));
        }
        if let Some(newer) = &inspection.newer {
            why.push(format!("newer result: {newer}"));
        }
        if !inspection.stale_inputs.is_empty() {
            let stale: Vec<String> = inspection
                .stale_inputs
                .iter()
                .map(|r| r.to_string())
                .collect();
            why.push(format!("stale inputs: {}", stale.join(", ")));
        }
        if why.is_empty() {
            why.push("its inputs no longer match the draft".to_owned());
        }
        return Err(format!("{result} is not current · {}", why.join(" · ")));
    }
    Ok(result)
}

/// What withholding `item` took away: each operation it affects, blocked with its reason, while
/// editing and saving stay available.
fn withheld(session: &Session, item: &str) -> String {
    let blocked: BTreeSet<String> = match session.verified_review().adoptable(Phase::Custom) {
        Ok(()) => BTreeSet::new(),
        Err(all) => all
            .iter()
            .filter(|one| one.item == item)
            .map(|one| one.to_string())
            .collect(),
    };
    if blocked.is_empty() {
        return format!("Withheld {item}: its decision is dropped, and no operation depends on it");
    }
    format!(
        "Withheld {item}: its decision is dropped · {} operation(s) blocked: {} · editing and \
         saving stay available; Prepare handoff names what a recipient cannot adopt",
        blocked.len(),
        blocked.into_iter().collect::<Vec<_>>().join("; ")
    )
}

/// What the verified review says after `result` was cited for `item`: whether the citation holds,
/// and what still blocks adoption in Custom.
fn recheck(session: &Session, item: &str, result: &ObjectRef) -> String {
    let verified = session.verified_review();
    let holds = verified
        .decision(item)
        .is_some_and(|d| d.evidence.contains(result));
    format!(
        "Cited {result} for {item} · the verified review {} · {}",
        if holds {
            "holds it: the result is current"
        } else {
            "drops it: the result does not hold now"
        },
        adoption(session)
    )
}

/// Adoption in Custom, as the verified review answers it.
pub(super) fn adoption(session: &Session) -> String {
    match session.verified_review().adoptable(Phase::Custom) {
        Ok(()) => "adoption in Custom is not blocked".to_owned(),
        Err(blocked) => format!(
            "adoption in Custom is blocked: {}",
            blocked
                .iter()
                .map(|b| b.to_string())
                .collect::<Vec<_>>()
                .join("; ")
        ),
    }
}

fn tri(answer: Tri) -> &'static str {
    match answer {
        Tri::Yes => "yes",
        Tri::No => "no",
        Tri::Unknown => "unknown",
    }
}

/// One item as the verified review reads it.
pub(crate) fn item_line(session: &Session, item: &str) -> String {
    let review = session.review();
    let verified = session.verified_review();
    let status = verified.status(item);
    let decision = match review.decision(item) {
        None => "no decision recorded".to_owned(),
        Some(d) => {
            let held = verified.decision(item).map_or(0, |v| v.evidence.len());
            let kinds: Vec<&str> = d.obligations.iter().map(|o| o.kind.id()).collect();
            format!(
                "{} by {} · obligations {} · evidence {held} of {} holding",
                if verified.decision(item).is_none() {
                    "earlier decision needs review"
                } else if d.accepted {
                    "accepted"
                } else {
                    "refused"
                },
                d.recorded_by,
                if kinds.is_empty() {
                    "none".to_owned()
                } else {
                    kinds.join(", ")
                },
                d.evidence.len()
            )
        }
    };
    let blocked: Vec<String> = match verified.adoptable(Phase::Custom) {
        Ok(()) => Vec::new(),
        Err(all) => all
            .iter()
            .filter(|b| b.item == item)
            .map(|b| b.to_string())
            .collect(),
    };
    format!(
        "{item} · terms {} · affects {} · included {}, available {}, independent {} · {decision} \
         · {}",
        review.terms(item).unwrap_or("undeclared"),
        review.operations(item).join(", "),
        tri(status.included),
        tri(status.available),
        tri(status.independent),
        if blocked.is_empty() {
            "not blocking adoption".to_owned()
        } else {
            format!("blocked: {}", blocked.join("; "))
        }
    )
}

/// Every item, one per line, then adoption in Custom.
pub(crate) fn review_text(session: &Session) -> String {
    let items = session.review().items();
    if items.is_empty() {
        return "no dependency declared · uncovered inputs are reported as unknown, never as \
                permitted"
            .to_owned();
    }
    let mut lines: Vec<String> = items
        .into_iter()
        .map(|item| item_line(session, item))
        .collect();
    lines.push(adoption(session));
    lines.join("\n")
}

/// Solves the native comparison of every physical implementation with the sheet through the
/// ledger, over exactly the files it reads, and returns its target with what to say. A comparison
/// that finds a difference lands as a failed run, which is never evidence.
pub(crate) fn native_check(
    session: &mut Session,
    runner: &dyn Jobs,
) -> Result<(ObjectRef, String), String> {
    let answers = session.implementations().map_err(|e| e.to_string())?;
    if answers.is_empty() {
        return Err(
            "no physical implementation to compare with the sheet: add a protoboard or a board"
                .to_owned(),
        );
    }
    let mut reads: BTreeSet<String> = BTreeSet::new();
    for answer in &answers {
        reads.insert(answer.sheet.clone());
        reads.insert(answer.source.clone());
        if answer.source == CONTACTS_PATH {
            reads.insert(LAYOUT_PATH.to_owned());
        }
    }
    let staged = session.read_set();
    let read: BTreeMap<String, String> = reads
        .into_iter()
        .filter_map(|path| staged.get(&path).map(|digest| (path, digest.clone())))
        .collect();
    let wired: Vec<serde_json::Value> = answers
        .iter()
        .map(|a| {
            serde_json::json!({
                "kind": a.kind,
                "source": a.source,
                "passed": a.passed(),
                "differences": a.differences,
            })
        })
        .collect();
    let drawn = serde_json::json!({
        "sheet": answers[0].sheet,
        "sheet_digest": answers[0].sheet_digest,
    });
    let failed: Vec<String> = answers
        .iter()
        .filter(|a| !a.passed())
        .map(|a| format!("{} · {}: {}", a.kind, a.source, a.differences.join(" · ")))
        .collect();
    let spec = JobSpec::new(
        JobKind::NativeBench,
        read,
        serde_json::json!({ "experiment": NATIVE_CHECK }),
    );
    session.offer(runner);
    let outputs = if failed.is_empty() {
        let bytes = |value: &serde_json::Value| {
            serde_json::to_vec_pretty(value).map_err(|e| Error::Refused(e.to_string()))
        };
        bytes(&serde_json::Value::Array(wired)).and_then(|wired| {
            Ok(BTreeMap::from([
                ("as-wired.json".to_owned(), wired),
                ("as-drawn.json".to_owned(), bytes(&drawn)?),
            ]))
        })
    } else {
        Err(Error::Refused(failed.join("; ")))
    };
    super::workload::job();
    // Through the kept-results runner, so `Keep result` can store what it answered.
    let landed = super::kept::run_local(session, spec, move |_| outputs)
        .map_err(|e| e.to_string())?;
    if !failed.is_empty() {
        return Err(format!(
            "the native check found differences, so it is no evidence: {}",
            failed.join("; ")
        ));
    }
    let (result, verb) = match landed {
        Local::Reused(result) => (result, "reused, inputs unchanged"),
        Local::Landed(Landed::Current { result }) => (result, "current"),
        Local::Landed(Landed::Superseded { newer, .. }) => {
            return Err(format!("the files moved while it ran; {newer} stands instead"));
        }
        Local::Landed(Landed::Stale { reason }) => return Err(reason),
    };
    let target = session
        .evidence(&result)
        .map(|e| e.target.clone())
        .ok_or_else(|| format!("{result} landed without its evidence"))?;
    Ok((
        target,
        format!("Native check {verb}: every implementation agrees with the sheet · result {result}"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::Role;
    use lince_ailuros_project::jobs::Running;
    use lince_ailuros_project::jobs::Capability;

    /// The native comparison, offered as the Castle's runner offers it.
    struct Native;

    impl Jobs for Native {
        fn capabilities(&self) -> Vec<Capability> {
            vec![Capability::available(JobKind::NativeBench.id())]
        }

        fn dispatch(&self, _spec: &JobSpec) -> Result<Running, Error> {
            Err(Error::Refused("solved here".to_owned()))
        }

        fn cancel(&self, _running: &Running) -> Result<(), Error> {
            Ok(())
        }
    }

    fn apply(session: &mut Session, change: DependencyChange) {
        let preview = session
            .preview(&Edit::Dependency(change))
            .expect("the change previews");
        session.apply(preview).expect("the change applies");
    }

    /// 01 line 38: a subscription blocks adoption beside the operation it affects, with its terms
    /// and replacement; evidence that does not hold is refused by name; the current native
    /// comparison, cited, unblocks adoption; and once its files move the citation stops holding.
    #[test]
    fn a_subscription_blocks_until_the_current_native_check_is_cited() {
        let mut session = super::super::validated(
            super::super::EXAMPLE.to_vec(),
            super::super::EXAMPLE_NAME,
        )
        .expect("the embedded example opens")
        .session;
        assert!(review_text(&session).starts_with("no dependency declared"));

        let item = declared(
            "vendor-erc",
            "proprietary",
            "prohibited",
            "1",
            "compare the copper with the sheet",
            "native implementation comparison",
            "https://example.invalid/erc",
        )
        .expect("typed");
        apply(&mut session, DependencyChange::Add(Box::new(item)));
        let text = review_text(&session);
        for beside in [
            "vendor-erc · terms proprietary · affects compare the copper with the sheet",
            "no decision recorded",
            "replacement: native implementation comparison",
        ] {
            assert!(text.contains(beside), "{beside} in {text}");
        }

        // A decision names its author, and an obligation is one the review knows.
        let unnamed =
            accepting("vendor-erc", "subscription", "electronics", "paid", "").expect("typed");
        let refused =
            session.preview(&Edit::Dependency(DependencyChange::Record(Box::new(unnamed))));
        assert!(refused.is_err());
        assert!(accepting("vendor-erc", "lease", "", "", "builder").is_err());

        let decision = accepting(
            "vendor-erc",
            "subscription",
            "electronics",
            "the check only runs while the vendor subscription is active",
            "builder",
        )
        .expect("typed");
        apply(&mut session, DependencyChange::Record(Box::new(decision)));
        let text = review_text(&session);
        assert!(
            text.contains(
                "the operation needs a paid subscription and no independent procedure has been \
                 shown to pass without it"
            ),
            "{text}"
        );
        assert!(text.contains("accepted by builder · obligations subscription · evidence 0 of 0"));

        // Nothing has run for the native check yet: refused, naming why.
        let target = ObjectRef::new(
            session.project().clone(),
            Vec::new(),
            Discipline::Experiments,
            ObjectKey::Experiment {
                id: NATIVE_CHECK.to_owned(),
            },
        )
        .expect("a target");
        let why = holding(&session, &target).expect_err("no result yet");
        assert!(why.contains("has no current result"), "{why}");
        let elsewhere = ObjectRef {
            project: lince_ailuros_project::ProjectId("other".into()),
            ..target.clone()
        };
        assert!(holding(&session, &elsewhere).unwrap_err().contains("another project"));

        // The native comparison runs and its current result is cited: adoption passes.
        assert!(
            session.implementations().expect("compared").iter().all(|i| i.passed()),
            "the example's implementations agree with its sheet"
        );
        let (ran, said) = native_check(&mut session, &Native).expect("the native check lands");
        assert_eq!(ran, target, "{said}");
        let result = holding(&session, &ran).expect("current");
        let decision = cited(&session, "vendor-erc", &result).expect("cited");
        apply(&mut session, DependencyChange::Record(Box::new(decision)));
        let said = recheck(&session, "vendor-erc", &result);
        assert!(said.contains("holds it"), "{said}");
        assert!(said.ends_with("adoption in Custom is not blocked"), "{said}");

        // A file it read moves: the citation stops holding, and adoption is blocked again.
        let read = session.evidence(&result).expect("evidence").read.clone();
        let moved = read.keys().next().expect("a read file").clone();
        let mut bytes = session.bytes_of(&moved).expect("staged").to_vec();
        bytes.push(b'\n');
        session
            .stage_source(&moved, bytes, Role::Source)
            .expect("restaged");
        let why = holding(&session, &result).expect_err("moved");
        assert!(why.contains("is not current"), "{why}");
        assert!(session.verified_review().adoptable(Phase::Custom).is_err());
        assert!(review_text(&session).contains("evidence 0 of 1 holding"));
    }

    /// Verification `independent_handoff`, through the Castle's own helpers: one release is
    /// reviewed in Dependencies and prepared for a recipient with no optional service, no local
    /// library and no token, and every required operation is checked. A second copy withholds the
    /// required dependency: the affected operation is named, adoption is blocked, editing and
    /// saving go on, and the previous release still opens with its decision.
    #[test]
    fn a_withheld_dependency_names_its_operation_blocks_adoption_and_keeps_editing() {
        use lince_ailuros_package::write::Expectation;
        use lince_ailuros_project::check::Status;
        use lince_ailuros_project::session::{Recipient, SaveOutcome};

        const OPERATION: &str = "repeat the divider comparison";
        let recipient = |session: &Session| Recipient {
            id: "second builder".to_owned(),
            operations: super::super::project::required_operations(None, session.review()),
            services: false,
            local_libraries: false,
            tokens: false,
        };
        let mut session = super::super::validated(
            super::super::EXAMPLE.to_vec(),
            super::super::EXAMPLE_NAME,
        )
        .expect("the embedded example opens")
        .session;
        let item = declared(
            "ngspice",
            "BSD-3-Clause",
            "permitted",
            "44",
            OPERATION,
            "the bundled native probe",
            "https://example.invalid/ngspice",
        )
        .expect("typed");
        apply(&mut session, DependencyChange::Add(Box::new(item)));
        let decision = accepting(
            "ngspice",
            "attribution",
            "evidence/divider-comparison.csv",
            "credit the upstream simulator in the comparison record",
            "builder",
        )
        .expect("typed");
        apply(&mut session, DependencyChange::Record(Box::new(decision)));
        let first = recipient(&session);
        assert!(
            first.operations.iter().any(|one| one == OPERATION),
            "the operation a dependency affects is required: {:?}",
            first.operations
        );

        let folder = tempfile::tempdir().expect("a folder");
        let release = folder.path().join("release.ailuros");
        let saved = session
            .save_revision(&release, Expectation::absent())
            .expect("the release saves");
        assert!(matches!(saved, SaveOutcome::Saved { .. }), "{saved:?}");
        let handoff = session.prepare_handoff(&first).expect("the handoff is prepared");
        assert!(!handoff.live_authority, "the recipient gets no live authority");
        assert!(handoff.blocked.is_empty(), "{:?}", handoff.blocked);
        assert_eq!(
            handoff.operations.len(),
            first.operations.len(),
            "every required operation is checked"
        );
        let check = handoff
            .operations
            .iter()
            .find(|one| one.operation == OPERATION)
            .expect("the affected operation is checked");
        assert_ne!(check.status, Status::Blocked, "{check:?}");
        let with_token = Recipient {
            tokens: true,
            ..first.clone()
        };
        assert!(session.prepare_handoff(&with_token).is_err(), "a token never travels");

        // A second copy withholds the required dependency.
        let mut copy = session.fork("Handoff copy").expect("the copy is forked");
        assert!(copy.origin().is_some());
        assert!(
            copy.review().decision("ngspice").is_some(),
            "the copy carries the recorded decision"
        );
        apply(
            &mut copy,
            DependencyChange::Invalidate {
                item: "ngspice".to_owned(),
            },
        );
        assert!(copy.review().decision("ngspice").is_none());
        let said = withheld(&copy, "ngspice");
        assert!(said.starts_with("Withheld ngspice: "), "{said}");
        assert!(said.contains(&format!("{OPERATION}: ")), "{said}");
        let handoff = copy
            .prepare_handoff(&recipient(&copy))
            .expect("the handoff is still prepared");
        assert!(
            handoff.blocked.iter().any(|one| one.operation == OPERATION),
            "the affected operation is named: {:?}",
            handoff.blocked
        );
        let check = handoff
            .operations
            .iter()
            .find(|one| one.operation == OPERATION)
            .expect("checked");
        assert_eq!(check.status, Status::Blocked);
        assert!(check.reason.is_some());

        // Editing stays available, and saving reports the block apart from the bytes it wrote.
        let other = declared(
            "probe-lib",
            "MIT",
            "permitted",
            "1",
            "probe the divider",
            "",
            "https://example.invalid/probe",
        )
        .expect("typed");
        apply(&mut copy, DependencyChange::Add(Box::new(other)));
        assert!(copy.review().items().contains(&"probe-lib"));
        let saved = copy
            .save_revision(&folder.path().join("copy.ailuros"), Expectation::absent())
            .expect("the save runs");
        match &saved {
            SaveOutcome::Blocked { receipt, blocked } => {
                assert!(receipt.is_some(), "the bytes are durable");
                assert!(
                    blocked.iter().any(|one| one.operation == OPERATION),
                    "{blocked:?}"
                );
            }
            other => panic!("expected a blocked adoption, got {other:?}"),
        }

        // The previous release stays usable, with its decision.
        let bytes = std::fs::read(&release).expect("the release is read back");
        let previous = super::super::validated(bytes, "release.ailuros")
            .expect("the previous release opens")
            .session;
        assert!(previous.review().decision("ngspice").is_some());
        let handoff = previous
            .prepare_handoff(&recipient(&previous))
            .expect("prepared");
        assert!(handoff.blocked.is_empty(), "{:?}", handoff.blocked);
    }
}
