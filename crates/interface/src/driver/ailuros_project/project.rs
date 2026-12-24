//! The **Project** panel and the save family: step 3's left-hand answer and step 5 whole.
//!
//! Project shows the revision, the unpublished changes, the sources, the experiments, the evidence
//! and the deliveries, each row a selectable labelled control that puts its object into the one
//! shared selection. `Project contents` previews every member of the opened snapshot with its path,
//! role, origin, digest and the capability it needs that is unavailable here, which is what
//! `Package.lingua` requires of an inventory shown before anything is opened.
//!
//! **Saving.** `Save revision` opens the destination picker on first use, suggests the project name
//! with `.ailuros` and shows exactly which sources and results travel. An unfinished design is
//! saved with its findings visible: a finding is reported, never a refusal. Serialization and
//! adoption are separate outcomes — [`SaveOutcome::Blocked`] is a save that *succeeded* with
//! adoption blocked, and each blocked item is listed with the operations it affects.
//!
//! **No component names a path.** The snapshot is staged in this view's own scratch directory,
//! validated there by the package's own reader, and then published to the destination the write
//! grant names (`World::save_file`), guarded by the stamp of what was last read there, so a
//! concurrent external edit is refused with a readable reason instead of being overwritten.

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_package::read::{Package, Source};
use lince_ailuros_package::write::{self, Expectation, Interrupt};
use lince_ailuros_package::{Inventory, Item, Role};
use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{
    Handoff, Prepared, Reads, Reconciled, Recipient, SaveOutcome, Session,
};
use lince_content::bus::SaveOutcome as Written;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use super::{Ask, Castle, Shared, caption, describe, group, object_row, refusal, row_button};

/// One member of the opened snapshot, as `Project contents` shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Content {
    pub(crate) path: String,
    pub(crate) role: Role,
    /// Where the bytes came from: authored, an independent fixture, a recorded observation, or the
    /// tool and the actual inputs that produced them.
    pub(crate) origin: String,
    pub(crate) digest: String,
    /// Why this member is not editable here: no known source family claims its path, or its
    /// family's reader only reads this version of it (an older or newer file). Either way it is
    /// kept intact and opens read-only.
    pub(crate) unavailable: Option<String>,
}

impl Content {
    /// The discipline that owns these bytes, when the path is under one of the eleven directories.
    fn discipline(&self) -> Option<Discipline> {
        lince_ailuros_project::objects::discipline_of(&self.path)
    }
}

/// How bytes of `role` arose, when no producing tool is declared.
fn arose(role: Role) -> String {
    match role {
        Role::Source => "authored in this project".to_owned(),
        Role::Reference => "an independent fixture, written by hand".to_owned(),
        Role::Evidence => "a recorded observation, immutable".to_owned(),
        Role::Derived => "generated, with no producer declared".to_owned(),
    }
}

/// Every member of an inspected snapshot, with its role, origin, digest and why it is read-only
/// when no source family claims it.
///
/// This is the inventory of a snapshot as it was *opened*, which is what `Package.lingua` asks to
/// be shown before anything is read further. [`staged_contents`] is the same view of the working
/// draft, which is what the Project panel shows once a project is open.
pub(crate) fn contents_of(
    inventory: &lince_ailuros_project::session::Inventory,
) -> Vec<Content> {
    inventory
        .files
        .iter()
        .map(|listed| Content {
            path: listed.path.clone(),
            role: listed.role,
            origin: match (&listed.producer, listed.inputs.is_empty()) {
                (Some(tool), false) => {
                    format!("produced by {tool} from {}", listed.inputs.join(", "))
                }
                (Some(tool), true) => format!("produced by {tool}"),
                (None, _) => arose(listed.role),
            },
            digest: listed.digest.clone(),
            unavailable: read_only(listed.family),
        })
        .collect()
}

/// What a member with no source family is: kept byte-for-byte, and not edited here.
fn read_only(family: Option<&'static str>) -> Option<String> {
    family
        .is_none()
        .then(|| "no known source family claims it · kept intact, read-only".to_owned())
}

/// Marks each member of a known family that `session` only reads (`read_only_members`) with its
/// reason, e.g. a sheet that predates the supported KiCad generation. A member already marked
/// keeps its reason.
pub(crate) fn mark_read_only(contents: &mut [Content], session: &Session) {
    let reasons: std::collections::BTreeMap<String, String> =
        session.read_only_members().into_iter().collect();
    for content in contents.iter_mut().filter(|c| c.unavailable.is_none()) {
        if let Some(reason) = reasons.get(&content.path) {
            content.unavailable = Some(format!(
                "this build only reads this version: {reason} · kept intact, read-only"
            ));
        }
    }
}

/// Every source the session holds staged now, which includes a project that has never been saved.
pub(crate) fn staged_contents(session: &Session) -> Vec<Content> {
    let mut contents = staged_only(session);
    mark_read_only(&mut contents, session);
    contents
}

/// [`staged_contents`] before the read-only marks of known families.
fn staged_only(session: &Session) -> Vec<Content> {
    session
        .sources()
        .iter()
        .map(|(path, staged)| Content {
            path: path.clone(),
            role: staged.role,
            origin: match (&staged.producer, staged.inputs.is_empty()) {
                (Some(tool), false) => {
                    format!("produced by {tool} from {}", staged.inputs.join(", "))
                }
                (Some(tool), true) => format!("produced by {tool}"),
                (None, _) => arose(staged.role),
            },
            digest: staged.digest.clone(),
            unavailable: if lince_ailuros_project::sources::firmware_text(path, &staged.bytes) {
                None
            } else if lince_ailuros_project::material_evidence::elastic_record(path) {
                Some("original elastic evidence · kept intact, read-only".into())
            } else {
                read_only(session.registry().family_of(path))
            },
        })
        .collect()
}

/// The dependency inventory of the opened snapshot, when it declares one.
///
/// An absent inventory is not an error: a project may have no declared dependency yet. A malformed
/// one is reported, because an obligation this reader cannot type is one it must not drop.
pub(crate) fn inventory_of(
    package: &Package,
    source: &mut dyn Source,
) -> Result<Vec<Item>, String> {
    const PATH: &str = "requirements/dependencies.json";
    if !package.files().iter().any(|e| e.path.as_str() == PATH) {
        return Ok(Vec::new());
    }
    let mut bytes = Vec::new();
    {
        use std::io::Read;
        let mut member = source.open(PATH).map_err(|e| e.to_string())?;
        member
            .by_ref()
            .take(1 << 20)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
    }
    Inventory::from_json(&bytes)
        .map(|inventory| inventory.items)
        .map_err(|e| format!("{PATH} could not be typed: {e}"))
}

/// Read declarations after edits, invalidations and undo, including on a fresh project.
pub(super) fn inventory(session: &Session) -> Result<Vec<Item>, String> {
    let mut files = session.sources().iter()
        .filter(|(p, _)| lince_ailuros_project::sources::DEPENDENCY_INVENTORY.claims(p).is_some());
    let Some((_, file)) = files.next() else { return Ok(Vec::new()) };
    if files.next().is_some() {
        return Err("Consolidate the dependency inventories before making a delivery.".into());
    }
    Inventory::from_json(&file.bytes).map(|inv| inv.items).map_err(|e|e.to_string())
}

/// The Project group: what the project holds, and the commands that save it.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Project");
    {
        // What the opened snapshot needs that this build cannot offer, each with its reason, as
        // inspection answered before the project opened.
        let v = view.clone();
        look::status(w, section, "Unavailable on open", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from(super::NO_PROJECT);
            };
            let _ = w.get(shared.turn);
            Arc::from(unavailable_line(&shared.unavailable.borrow()))
        });
    }
    {
        // Each physical implementation compared with the sheet on its own (01-project line 37):
        // a lead moved on the protoboard changes its line and no board's.
        let v = view.clone();
        look::status(w, section, "Implementations", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from(super::NO_PROJECT);
            };
            let _ = w.get(shared.turn);
            shared.work.member_panels.implementations(&shared.session.borrow())
        });
    }
    lists(w, section, view);
    super::studies::portable::controls(w, section, view);
    saves(w, section, view);
    // An existing KiCad project, captured whole into electronics/.
    super::kicad::controls(w, section, view);
    // An old schema 1 design, previewed as a KiCad project, answered, then accepted.
    super::convert::controls(w, section, view);
    {
        let v = view.clone();
        look::status(w, section, "Save receipt", move |w| receipt_text(w, &v));
        let v = view.clone();
        look::status(w, section, "Save replies", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(format!("{} completed save request(s) in this session", shared.work.save_replies.get()))
        });
    }
}

/// The four member lists and the implementation comparison share a session.
/// Selection changes on their own need neither package inspection nor a
/// fresh comparison of the board's copper with the sheet.
#[derive(Default)]
pub(crate) struct MemberPanels {
    inventory: std::cell::Cell<Option<u64>>,
    comparison: std::cell::RefCell<Option<(u64, Arc<str>)>>,
}

impl MemberPanels {
    fn refresh(&self, session: &Session, contents: &std::cell::RefCell<Vec<Content>>) {
        if self.inventory.get() != Some(session.member_version()) {
            *contents.borrow_mut() = staged_contents(session);
            self.inventory.set(Some(session.member_version()));
        }
    }

    fn implementations(&self, session: &Session) -> Arc<str> {
        let mut previous = self.comparison.borrow_mut();
        if let Some((version, label)) = &*previous
            && *version == session.member_version()
        {
            return label.clone();
        }
        let label: Arc<str> = Arc::from(match session.implementations() {
            Ok(all) => implementation_lines(&all),
            Err(e) => refusal("Comparing the implementations", &e),
        });
        *previous = Some((session.member_version(), label.clone()));
        label
    }
}

fn refresh_contents(shared: &Shared) {
    shared.work.member_panels.refresh(&shared.session.borrow(), &shared.work.contents);
}

/// One line per implementation: `kind · source · passed`, or its differences, each naming the
/// terminals involved.
pub(crate) fn implementation_lines(
    all: &[lince_ailuros_project::session::Implementation],
) -> String {
    if all.is_empty() {
        return "no physical implementation yet: add a protoboard or a board".to_owned();
    }
    all.iter()
        .map(|one| {
            let answer = if one.passed() {
                "passed".to_owned()
            } else {
                one.differences.join(" · ")
            };
            format!("{} · {} · {answer}", one.kind, one.source)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The opened snapshot's unavailable capabilities in words: each member or dependency with why.
pub(crate) fn unavailable_line(unavailable: &[String]) -> String {
    if unavailable.is_empty() {
        "nothing: every member and dependency is available here".to_owned()
    } else {
        format!("{} unavailable · {}", unavailable.len(), unavailable.join(" · "))
    }
}

/// The sources, experiments, evidence and deliveries, each row selectable.
fn lists(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    for (title, name, discipline) in [
        ("Sources", "Select source", None),
        (
            "Experiments",
            "Select experiment",
            Some(Discipline::Experiments),
        ),
        ("Evidence", "Select evidence", Some(Discipline::Evidence)),
        ("Deliveries", "Select delivery", Some(Discipline::Release)),
    ] {
        caption(w, section, title);
        let host = look::column(w, section, 2.);
        let keys = view.clone();
        let built = view.clone();
        look::keyed(
            w,
            host,
            move |w| rows(w, &keys, discipline),
            move |w, parent, path| {
                let chosen = path.clone();
                let v = built.clone();
                // The row knows its object, so `Go to selection` reaches it with keys alone.
                let listed = built.shared(w).and_then(|shared| reference(&shared, path));
                let choose = move |w: &mut World| {
                    let Some(shared) = v.shared(w) else { return };
                    let object = reference(&shared, &chosen);
                    match object {
                        Some(object) => {
                            let line = describe(&object);
                            shared.select(w, Some(object));
                            v.say(w, format!("Selected {line}"));
                        }
                        None => v.say(
                            w,
                            format!(
                                "{chosen} is not under one of the eleven version 1 directories"
                            ),
                        ),
                    }
                };
                match listed {
                    Some(object) => object_row(w, parent, name, path, &object, choose),
                    None => row_button(w, parent, name, path, choose),
                }
            },
        );
    }
}

/// The member paths of one discipline, or every source when `discipline` is `None`.
fn rows(w: &mut World, view: &Rc<Castle>, discipline: Option<Discipline>) -> Vec<String> {
    let Some(shared) = view.shared(w) else {
        return Vec::new();
    };
    let _ = w.get(shared.turn);
    // The working draft, not the snapshot it was opened from: a source added since the last save
    // is listed, and a source removed since is not.
    refresh_contents(&shared);
    shared
        .work
        .contents
        .borrow()
        .iter()
        .filter(|c| match discipline {
            Some(d) => c.discipline() == Some(d),
            None => c.role == Role::Source,
        })
        .map(|c| c.path.clone())
        .collect()
}

/// The reference one listed path names: an experiment recipe keeps its recipe identity, and every
/// other member is named by its package path.
fn reference(shared: &Rc<Shared>, path: &str) -> Option<ObjectRef> {
    if let Some(id) = path
        .strip_prefix("experiments/")
        .and_then(|rest| rest.strip_suffix(".json"))
        && !id.is_empty()
    {
        return ObjectRef::new(
            shared.project.clone(),
            Vec::new(),
            Discipline::Experiments,
            ObjectKey::Experiment { id: id.to_owned() },
        )
        .ok();
    }
    ObjectRef::source(&shared.project, path).ok()
}

pub(crate) fn save_requested(w:&mut World,v:&Rc<Castle>,copy:bool){
    let Some(shared) = v.shared(w) else {
        return v.say(w, "Open or start a project before saving it.");
    };
    if let Some(said) = reconcile_first(&shared) {
        return v.say(w, said);
    }
    if shared.destination.borrow().is_none() {
        v.say(
            w,
            format!(
                "Choose where to write {}.ailuros. {}",
                suggested(&shared),
                travelling(&shared)
            ),
        );
        let ask = if copy {
            Ask::SaveCopy
        } else {
            Ask::SaveRevision
        };
        return super::pick(w, v.item, ask);
    }
    publish(w, v, &shared, copy);
}

/// `Save revision`, `Save a copy`, `Fork`, `Prepare handoff` and `Add board from sheet`.
fn saves(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    for (label, copy) in [("Save revision", false), ("Save a copy", true)] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            save_requested(w, &v, copy);
        });
    }
    {
        // The destination is chosen again whenever the builder asks, never only when none is
        // held: a refused or revoked grant is replaced here, and the save goes through the new one.
        let v = view.clone();
        look::button(w, row, "Choose destination", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project before choosing where to save it.");
            };
            if let Some(said) = reconcile_first(&shared) {
                return v.say(w, said);
            }
            v.say(
                w,
                format!(
                    "Choose where to write {}.ailuros. {}",
                    suggested(&shared),
                    travelling(&shared)
                ),
            );
            super::pick(w, v.item, Ask::SaveRevision);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Check destination", move |w| check_destination(w, &v));
    }
    {
        // A recovered draft whose save was in progress saves nothing until this has compared the
        // destination with that save ([`reconciled`]). After a relaunch no destination is held:
        // the builder names the file the save was going to, and it is read through that grant.
        let v = view.clone();
        look::button(w, row, "Reconcile", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project before reconciling a save.");
            };
            if shared.destination.borrow().is_some() {
                return check_destination(w, &v);
            }
            v.say(
                w,
                format!(
                    "Choose the {}.ailuros the save was going to: it is read and compared with \
                     that save, and nothing is written.",
                    suggested(&shared)
                ),
            );
            super::pick(w, v.item, Ask::Reconcile);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Fork", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project before forking it.");
            };
            let name = format!("{} fork", shared.project);
            let forked = super::drafts::forked(w, &shared.session.borrow(), &name, "Fork");
            match forked {
                Ok(session) => {
                    let project = session.project().clone();
                    super::install_forked(w, &v, session, project.clone());
                    v.say(
                        w,
                        format!(
                            "Forked to project {project}, linked to the source revision. No \
                             physical unit and no authority was copied."
                        ),
                    );
                }
                Err(why) => v.say(w, why),
            }
        });
    }
    {
        // What the manufacturing delivery is of (19): board, mount, kit or programmed-unit, or
        // empty for the selection.
        let column = look::column(w, row, 2.);
        caption(w, column, "Deliver");
        let deliver = look::input(
            w,
            column,
            lince_content::style::LayoutStyle::default()
                .w(lince_content::style::Sizing::Fixed(110.)),
            "Deliver",
            "",
            40,
        );
        // The ISO 2768-1 general tolerance class the delivery's drawings carry (19).
        let column = look::column(w, row, 2.);
        caption(w, column, "Tolerance class");
        let class = look::input(
            w,
            column,
            lince_content::style::LayoutStyle::default()
                .w(lince_content::style::Sizing::Fixed(50.)),
            "Tolerance class",
            "m",
            16,
        );
        super::delivery::review::controls(w, section, view, deliver, class);
        let v = view.clone();
        look::button(w, row, "Prepare handoff", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project before preparing a handoff.");
            };
            let typed = look::field_text(w, deliver);
            let class = look::field_text(w, class);
            let said = handoff(&shared);
            // The manufacturing delivery of the selection, prepared beside the recipient review
            // and written nowhere.
            let prepared = {
                let session = shared.session.borrow();
                let selected = shared.selected().map(|object| object.key);
                super::delivery::prepare(&session, &typed, selected.as_ref(), &class)
                    .map(|prepared| (super::delivery::summary(&session, &prepared), prepared))
            };
            let delivery = match prepared {
                Ok((summary, prepared)) => {
                    super::delivery::keep(&shared.project, prepared);
                    summary
                }
                Err(why) => format!("No delivery prepared: {why}"),
            };
            shared.changed(w);
            v.say(w, format!("{said} · {delivery}"));
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Propose quick board layout", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project before adding its board.");
            };
            let proposed = shared.session.borrow().add_board_from_sheet();
            match proposed {
                Ok(preview) => {
                    let summary = format!(
                        "Board proposal · {} target(s) · {} change(s) · {} source(s) restaged · {} \
                         result(s) made stale · {} finding(s) · {} conflict(s). The sockets stay as \
                         an earlier implementation; the proposal is editable until it is applied.",
                        preview.targets.len(),
                        preview.changes.len(),
                        preview.sources.len(),
                        preview.stale.len(),
                        preview.findings.len(),
                        preview.conflicts.len()
                    );
                    *shared.work.board.borrow_mut() = Some(preview);
                    shared.changed(w);
                    v.say(w, summary);
                }
                Err(e) => v.say(w, refusal("Propose quick board layout", &e)),
            }
        });
    }
    // The proposal stays editable: nothing is written until it is accepted here.
    {
        let v = view.clone();
        look::button(w, row, "Accept board proposal", move |w| {
            let Some(shared) = v.shared(w) else { return };
            let Some(preview) = shared.work.board.borrow_mut().take() else {
                return v.say(
                    w,
                    "Press Add board from sheet first: there is no proposal to accept.",
                );
            };
            let applied = shared.session.borrow_mut().apply(preview);
            match applied {
                Ok(applied) => {
                    shared.changed(w);
                    v.say(
                        w,
                        format!(
                            "Board adopted as one guarded edit · generation {} · {} changed · {} \
                             stale",
                            applied.generation.0,
                            applied.changed.len(),
                            applied.stale.len()
                        ),
                    );
                }
                Err(e) => v.say(w, refusal("The board proposal", &e)),
            }
        });
    }
}

/// The file name `Save revision` suggests.
fn suggested(shared: &Rc<Shared>) -> String {
    shared
        .project
        .0
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Exactly what travels in the next revision.
fn travelling(shared: &Rc<Shared>) -> String {
    let session = shared.session.borrow();
    let stale = session.stale_derivations();
    let count = |role| session.sources().iter().filter(|(p, c)|
        c.role == role && !stale.contains_key(*p)).count();
    let (sources, derived, evidence, reference) =
        (count(Role::Source), count(Role::Derived), count(Role::Evidence), count(Role::Reference));
    let skipped = if stale.is_empty() { String::new() } else {
        format!(" {} stale output(s) stay out of this revision. See Generated file history.", stale.len())
    };
    format!(
        "{sources} source(s), {derived} generated result(s), {evidence} recorded observation(s) \
         and {reference} independent fixture(s) will travel.{skipped}"
    )
}

/// The recipient the handoff is prepared for: the operations a second builder must be able to
/// perform, with no vendor service, no local library of this machine and no access token.
fn recipient(shared: &Rc<Shared>) -> Recipient {
    let operations = {
        let report = shared.work.report.borrow();
        let session = shared.session.borrow();
        required_operations(report.as_ref(), session.review())
    };
    Recipient {
        id: format!("{} recipient", shared.project),
        operations,
        services: false,
        local_libraries: false,
        tokens: false,
    }
}

/// Every operation a recipient must be able to perform: each one the last check reported, and each
/// one a declared dependency affects, so a withheld dependency is named by the operation it takes
/// away even before anything was checked.
pub(super) fn required_operations(
    report: Option<&lince_ailuros_project::check::Report>,
    review: &lince_ailuros_project::dependencies::Review,
) -> Vec<String> {
    let mut operations: std::collections::BTreeSet<String> = report
        .map(|report| report.operations().into_iter().map(str::to_owned).collect())
        .unwrap_or_default();
    for item in review.items() {
        operations.extend(review.operations(item).into_iter().map(str::to_owned));
    }
    operations.into_iter().collect()
}

/// The recipient review: which capabilities the recipient needs, which dependencies may not be
/// redistributed, and which delivery would be sent.
fn handoff(shared: &Rc<Shared>) -> String {
    let prepared = shared.session.borrow().prepare_handoff(&recipient(shared));
    match prepared {
        Ok(handoff) => format!(
            "Handoff for project {} at revision {} · {} path(s) travel · {} payload(s) \
                 withheld: {} · {} notice(s) must travel · {} blocked operation(s): {} · \
                 operations checked: {} · Requirements: {}{} · {} · no device is activated by \
                 any of it; the editable project stays here.",
            handoff.project,
            handoff.revision,
            handoff.include.len(),
            handoff.exclude.len(),
            if handoff.exclude.is_empty() {
                "none".to_owned()
            } else {
                handoff.exclude.join(", ")
            },
            handoff.notices.len(),
            handoff.blocked.len(),
            if handoff.blocked.is_empty() {
                "none".to_owned()
            } else {
                handoff
                    .blocked
                    .iter()
                    .map(|b| b.to_string())
                    .collect::<Vec<_>>()
                    .join("; ")
            },
            handoff
                .operations
                .iter()
                .map(|check| format!("{} {}", check.operation, check.status))
                .collect::<Vec<_>>()
                .join(", "),
            handoff.requirements,
            if handoff.requirements.accepts() {
                ""
            } else {
                " · not acceptable: a requirement is contradicted"
            },
            track_deliveries(shared, &handoff)
        ),
        // No delivery can be prepared yet; the review says what the recipient would still need,
        // which is the thing a builder has to act on.
        Err(e) => format!("{} · {}", refusal("Prepare handoff", &e), review(shared)),
    }
}

/// The identity the handoff is tracked under as a delivery (the project crate's own convention).
const HANDOFF: &str = "release/handoff.json";

/// Tracks the handoff and every release output as a delivery of what it carries: the staged
/// files that travel and the current results of the session. A later change of any of them, or a
/// result they consume going stale, makes the delivery stale. Says which deliveries had gone
/// stale since they were last prepared, before tracking them again on today's inputs.
fn track_deliveries(shared: &Rc<Shared>, handoff: &Handoff) -> String {
    let releases: Vec<String> = shared
        .work
        .contents
        .borrow()
        .iter()
        .filter(|c| c.discipline() == Some(Discipline::Release))
        .map(|c| c.path.clone())
        .collect();
    let mut session = shared.session.borrow_mut();
    deliveries_of(&mut session, &handoff.project, &handoff.include, releases)
}

/// [`track_deliveries`] on one session: the handoff under [`HANDOFF`] and each of `releases`,
/// reading the staged files of `include` (release outputs aside) and the session's results.
fn deliveries_of(
    session: &mut Session,
    project: &ProjectId,
    include: &[String],
    releases: Vec<String>,
) -> String {
    let deliveries = session.deliveries();
    let stale: Vec<String> = session
        .stale_results()
        .into_iter()
        .filter(|target| deliveries.contains(target))
        .map(|target| target.to_string())
        .collect();
    let staged = session.read_set();
    let reads = Reads {
        sources: include
            .iter()
            .filter(|path| staged.contains_key(*path))
            .filter(|path| {
                lince_ailuros_project::objects::discipline_of(path) != Some(Discipline::Release)
            })
            .cloned()
            .collect(),
        fields: Vec::new(),
        results: session
            .tracked_results()
            .into_iter()
            .filter(|target| !deliveries.contains(target))
            .cloned()
            .collect(),
    };
    let mut tracked = 0;
    let mut refused = Vec::new();
    for path in std::iter::once(HANDOFF.to_owned()).chain(releases) {
        let delivery = match ObjectRef::source(project, &path) {
            Ok(delivery) => delivery,
            Err(e) => {
                refused.push(format!("{path}: {e}"));
                continue;
            }
        };
        match session.track_delivery(&delivery, &reads) {
            Ok(()) => tracked += 1,
            Err(e) => refused.push(format!("{path}: {e}")),
        }
    }
    format!(
        "{tracked} delivery(ies) tracked against {} file(s) and {} result(s){}{}",
        reads.sources.len(),
        reads.results.len(),
        if stale.is_empty() {
            String::new()
        } else {
            format!(" · stale since last prepared: {}", stale.join(", "))
        },
        if refused.is_empty() {
            String::new()
        } else {
            format!(" · not tracked: {}", refused.join("; "))
        }
    )
}

/// What a recipient would need, from what this session already knows.
fn review(shared: &Rc<Shared>) -> String {
    let session = shared.session.borrow();
    let missing: Vec<String> = session
        .capabilities()
        .iter()
        .filter(|c| !c.available)
        .map(|c| {
            format!(
                "{}: {}",
                c.id,
                c.reason.clone().unwrap_or_else(|| "unavailable".to_owned())
            )
        })
        .collect();
    let withheld = session.verified_review().shareable().excluded;
    let delivery: Vec<String> = shared
        .work
        .contents
        .borrow()
        .iter()
        .filter(|c| c.discipline() == Some(Discipline::Release))
        .map(|c| c.path.clone())
        .collect();
    format!(
        "Handoff review · delivery: {} · recipient needs {} unavailable capability(ies){} · {} \
         dependency(ies) withheld as unresolved{}. The editable project stays here; preparing a \
         handoff grants no authority over hardware.",
        if delivery.is_empty() {
            "none selected".to_owned()
        } else {
            delivery.join(", ")
        },
        missing.len(),
        if missing.is_empty() {
            String::new()
        } else {
            format!(" ({})", missing.join("; "))
        },
        withheld.len(),
        if withheld.is_empty() {
            String::new()
        } else {
            format!(" ({})", withheld.join("; "))
        }
    )
}

pub(super) const WRITING: &str =
    "A revision is being written. Wait for the save receipt before changing its destination or saving again.";

/// Stages the snapshot, validates it where it is staged, and publishes it through the write grant.
pub(crate) fn publish(w: &mut World, view: &Rc<Castle>, shared: &Rc<Shared>, copy: bool) {
    if shared.publishing.get() {
        return view.say(w, WRITING);
    }
    let Some(destination) = shared.destination.borrow().clone() else {
        return view.say(
            w,
            "No destination is granted yet. Press Save revision again.",
        );
    };
    // An unfinished design is saved with its findings visible, never refused for having them.
    let findings = {
        let session = shared.session.borrow();
        match session.check(None) {
            Ok(report) => report.findings.len(),
            Err(_) => 0,
        }
    };
    let staging = match tempfile::TempDir::new() {
        Ok(dir) => dir,
        Err(e) => return view.say(w, format!("No scratch directory for the snapshot: {e}")),
    };
    let staged = staging
        .path()
        .join(format!("{}.ailuros", suggested(shared)));
    // A fault a case armed outside the edit path stops this save's writer at its point. A copy
    // is never interrupted: it rewrites bytes already saved.
    if !copy && let Some(at) = super::take_interrupt(w) {
        let stopped = shared.session.borrow_mut().save_revision_interrupted(
            &staged,
            Expectation::absent(),
            at,
        );
        let said = stop(w, view, shared, &staged, &destination, at, stopped);
        *shared.staging.borrow_mut() = Some(staging);
        *shared.work.receipt.borrow_mut() = Some(said.clone());
        shared.changed(w);
        return view.say(w, said);
    }
    let outcome = {
        let mut session = shared.session.borrow_mut();
        if copy {
            let stale = session.exported_stale_evidence();
            session
                .save_copy(&staged)
                .map(|receipt| Prepared::Written {
                    revision: lince_ailuros_project::RevisionId(receipt.revision.clone()),
                    receipt,
                    stale,
                })
        } else {
            // The snapshot is written to a new scratch path, which holds nothing: the expectation
            // the writer checks is about that path. What the destination holds is guarded where it
            // is replaced, by the stamp `save_file` compares (a newer file there is refused).
            //
            // Prepared, not saved: the session adopts the revision only once the destination has
            // accepted these bytes ([`written_text`]). A refused write leaves the draft, its
            // unsaved sources and the base revision exactly as they were.
            session.prepare_revision(&staged, Expectation::absent())
        }
    };
    let mut request = None;
    let said = match outcome {
        Ok(Prepared::Written {
            receipt,
            revision,
            stale,
        }) => {
            let bytes = match std::fs::read(&staged) {
                Ok(bytes) => bytes,
                Err(e) => {
                    return view.say(
                        w,
                        format!("The staged snapshot could not be read back: {e}"),
                    );
                }
            };
            let id = w.save_file(&destination, Arc::from(bytes), shared.stamp.get());
            *shared.pending.borrow_mut() = Some(receipt.clone());
            shared.publishing.set(true);
            shared.pending_copy.set(copy);
            request = Some(id);
            // Experiment evidence run on a frozen draft whose inputs changed since is named.
            let stale = if stale.is_empty() {
                String::new()
            } else {
                format!(
                    " · stale experiment evidence: {}",
                    stale
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            format!(
                "Staged project {} revision {revision} · digest {} · {findings} finding(s) \
                 travel with it · {}{stale}",
                receipt.project,
                receipt.sha256,
                travelling(shared)
            )
        }
        Ok(Prepared::Conflicted(conflict)) => format!(
            "The destination disagrees with this draft: {conflict}. Both alternatives stay \
             readable; nothing was overwritten."
        ),
        Err(e) => refusal("Save revision", &e),
    };
    if let Some(id) = request {
        let v = view.clone();
        let s = shared.clone();
        let notice = said.clone();
        w.on_saved(id, move |w, written| written_text(w, &v, &s, written, &notice));
    }
    *shared.staging.borrow_mut() = Some(staging);
    *shared.work.receipt.borrow_mut() = Some(said.clone());
    shared.changed(w);
    view.say(w, said);
}

/// What an interrupted save left, said whole: where the writer stopped, the candidate it staged,
/// what the destination still holds and that the draft is intact.
///
/// Before the replacement nothing reaches the destination: the candidate stays in this view's
/// scratch directory and the destination keeps its last accepted revision whole. After the
/// replacement the candidate is published through the grant, but its receipt is not recorded —
/// `Check destination` then names what the destination holds. Either way the session's base,
/// its exported revision and every staged edit stay as they were.
fn stop(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    staged: &std::path::Path,
    destination: &Arc<str>,
    at: Interrupt,
    stopped: Result<write::Outcome, lince_ailuros_project::Error>,
) -> String {
    let where_ = super::interruption_words(at);
    let unsaved = shared.session.borrow().unsaved().len();
    let kept = match shared.accepted.borrow().as_ref() {
        Some(r) => format!(
            "the destination keeps revision {} · digest {} whole",
            r.revision, r.sha256
        ),
        None => "the destination keeps what it held before: no revision was accepted there yet"
            .to_owned(),
    };
    match stopped {
        Ok(write::Outcome::Interrupted { receipt, .. }) => {
            *shared.pending.borrow_mut() = Some(receipt.clone());
            let published = if at == Interrupt::AfterReplacement {
                match std::fs::read(staged) {
                    Ok(bytes) => {
                        let id = w.save_file(destination, Arc::from(bytes), shared.stamp.get());
                        let v = view.clone();
                        let s = shared.clone();
                        w.on_saved(id, move |w, written| {
                            if v.gone.get() {
                                return;
                            }
                            // The transport's stamp follows the bytes; the receipt is what the
                            // interruption withholds, so nothing is recorded as accepted.
                            if let Written::Accepted { hash } = written {
                                s.stamp.set(Some(hash));
                            }
                            s.changed(w);
                        });
                        "the candidate replaced the destination through its grant and its \
                         receipt was not recorded"
                            .to_owned()
                    }
                    Err(e) => format!("the replaced candidate could not be read back ({e})"),
                }
            } else {
                format!("nothing was published · {kept}")
            };
            format!(
                "Save interrupted {where_} · candidate project {} revision {} · digest {} · \
                 {published} · the draft is intact: {unsaved} unsaved source(s) stay staged and \
                 the base revision did not move. Press Check destination to name the complete \
                 snapshot that survived.",
                receipt.project, receipt.revision, receipt.sha256
            )
        }
        Ok(write::Outcome::Completed(receipt)) => format!(
            "The writer completed before the armed point {where_}: revision {} · digest {} was \
             staged and not published.",
            receipt.revision, receipt.sha256
        ),
        Err(e) => refusal("Save revision", &e),
    }
}

/// `Check destination`: the destination's bytes are read through the grant, validated by the
/// package's own reader beside whatever an interrupted save left staged, and the complete
/// snapshot that survived is named by digest — against the receipt of the last accepted save
/// and the receipt of the save that did not finish. Nothing is deleted or promoted.
pub(crate) fn check_destination(w: &mut World, view: &Rc<Castle>) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project before checking where it was saved.");
    };
    let Some(destination) = shared.destination.borrow().clone() else {
        return view.say(
            w,
            "No destination is granted yet: press Choose destination to name where the project is \
             saved, then check what it holds.",
        );
    };
    let v = view.clone();
    super::fetch_then(w, &destination, move |w, got| {
        if v.gone.get() {
            return;
        }
        let said = match got {
            Ok(bytes) => {
                // What was just read is what the next save replaces: a destination granted
                // again after a relaunch has no stamp of this program's own yet.
                if shared.stamp.get().is_none() {
                    shared
                        .stamp
                        .set(Some(engine::file_grants::content_hash(&bytes)));
                }
                reconciled(&shared, &bytes)
            }
            Err(why) => format!("The destination could not be read through its grant: {why}"),
        };
        *shared.work.receipt.borrow_mut() = Some(said.clone());
        shared.changed(w);
        v.say(w, said);
    });
}

/// Why no save may start yet: a recovered draft's save in progress, not yet reconciled.
fn reconcile_first(shared: &Shared) -> Option<String> {
    if shared.publishing.get() {
        return Some(WRITING.to_owned());
    }
    shared.unreconciled.borrow().as_ref().map(|revision| {
        format!(
            "Not saved: a save of revision {revision} was in progress when this draft was last \
             open. Press Reconcile and choose the file it was going to; saving follows."
        )
    })
}

/// What the destination's `bytes` hold, judged by the session's own reconciliation.
fn reconciled(shared: &Rc<Shared>, bytes: &[u8]) -> String {
    // The destination's bytes go where the interrupted save staged its candidate, so the
    // package's recovery sees both: a valid destination always wins, and is named by digest.
    // A recovered draft staged nothing in this program: a scratch directory is made for it.
    if shared.staging.borrow().is_none() {
        match tempfile::TempDir::new() {
            Ok(dir) => *shared.staging.borrow_mut() = Some(dir),
            Err(e) => return format!("No scratch directory to check the destination in: {e}"),
        }
    }
    let Some(dir) = shared
        .staging
        .borrow()
        .as_ref()
        .map(|d| d.path().to_path_buf())
    else {
        return "No scratch directory to check the destination in.".to_owned();
    };
    let at = dir.join(format!("{}.ailuros", suggested(shared)));
    if let Err(e) = std::fs::write(&at, bytes) {
        return format!("The destination's bytes could not be staged for checking: {e}");
    }
    // The save a recovered draft had in progress, named before reconciling clears it.
    let recovered = shared
        .unreconciled
        .borrow()
        .is_some()
        .then(|| shared.session.borrow().pending_save().cloned())
        .flatten();
    let outcome = shared.session.borrow_mut().reconcile(&at);
    if outcome.is_ok() {
        // The builder is told what survived, whatever it is, so saving may follow, as the session
        // allows it.
        shared.unreconciled.borrow_mut().take();
    }
    let accepted = shared.accepted.borrow().clone();
    // The save this view started and has not seen accepted: an interrupted candidate, or a write
    // still on its way. The session's own receipt is the last save it completed, so the candidate
    // is this view's to name.
    let candidate = shared.pending.borrow().clone();
    let destination = match outcome {
        Ok(Reconciled::DestinationIsOurs(receipt)) => receipt,
        Ok(Reconciled::DestinationIsOlder { destination, .. }) => destination,
        Ok(Reconciled::Indeterminate { surviving }) => {
            return format!(
                "No complete snapshot could be identified at the destination itself; the \
                 surviving one is {surviving}. Nothing was deleted or promoted."
            );
        }
        Err(e) => return refusal("Check destination", &e),
    };
    let against = match &accepted {
        Some(r) if r.sha256 == destination.sha256 => {
            format!("matches the last accepted save, revision {}", r.revision)
        }
        Some(r) => format!(
            "differs from the last accepted save, revision {} · digest {}",
            r.revision, r.sha256
        ),
        None => "no save was accepted there by this session".to_owned(),
    };
    let unfinished = match candidate {
        Some(c) if c.sha256 == destination.sha256 => {
            // The destination holds the very save whose receipt was withheld: it is recorded now
            // that the destination is known to hold it.
            *shared.accepted.borrow_mut() = Some(c.clone());
            shared.pending.borrow_mut().take();
            format!(
                "it is the save of revision {} this view started, now recorded as accepted",
                c.revision
            )
        }
        Some(c) => format!(
            "the interrupted candidate revision {} · digest {} was not published",
            c.revision, c.sha256
        ),
        None => "no save of this view is outstanding".to_owned(),
    };
    let recovered = match recovered {
        Some(p) if p.sha256.as_deref() == Some(destination.sha256.as_str()) => format!(
            " · the recovered save of revision {} reached the destination · saving is allowed \
             again",
            p.revision
        ),
        Some(p) => format!(
            " · the recovered save of revision {} did not reach the destination · saving is \
             allowed again",
            p.revision
        ),
        None => String::new(),
    };
    format!(
        "The destination holds complete revision {} · digest {} · {against} · {unfinished} · \
         nothing was deleted or promoted.{recovered}",
        destination.revision, destination.sha256
    )
}

/// `Export revision`: one earlier revision this home saved or opened, written as its own archive
/// and published through the write grant the builder chose for it. The session's own revision,
/// base and draft do not move.
pub(crate) fn export(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    revision: &lince_ailuros_project::RevisionId,
    destination: Arc<str>,
) {
    let staging = match tempfile::TempDir::new() {
        Ok(dir) => dir,
        Err(e) => return view.say(w, format!("No scratch directory for the export: {e}")),
    };
    let staged = staging
        .path()
        .join(format!("{}-{}.ailuros", suggested(shared), revision.0));
    let exported = shared
        .session
        .borrow()
        .export_revision(revision, &staged, Expectation::absent());
    let receipt = match exported {
        Ok(receipt) => receipt,
        Err(e) => return view.say(w, refusal("Export revision", &e)),
    };
    let bytes = match std::fs::read(&staged) {
        Ok(bytes) => bytes,
        Err(e) => return view.say(w, format!("The exported archive could not be read back: {e}")),
    };
    let id = w.save_file(&destination, Arc::from(bytes), None);
    let v = view.clone();
    let said = format!(
        "Exported revision {} · digest {}",
        receipt.revision, receipt.sha256
    );
    let done = said.clone();
    w.on_saved(id, move |w, written| {
        let text = match written {
            Written::Accepted { .. } => format!("{done} · written through its grant"),
            other => format!("{done} · {}", not_written(&other)),
        };
        v.say(w, text);
    });
    drop(staging);
    view.say(w, format!("{said} · writing through its grant…"));
}

/// Share only the recipient projection. The author's destination, stamp and receipt
/// are deliberately outside this request.
pub(super) fn share(w: &mut World, view: &Rc<Castle>, shared: &Rc<Shared>, destination: &str, bundle: bool) {
    if shared.destination.borrow().as_deref() == Some(destination) {
        return view.say(w, "Choose a separate file for the shared project.");
    }
    let staged = (|| {
        let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
        let path = scratch.path().join("recipient.ailuros");
        let receipt = shared.session.borrow().save_recipient_with_tools(&path, bundle).map_err(|e| e.to_string())?;
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        Ok::<_, String>((receipt, bytes))
    })();
    let (receipt, bytes) = match staged {
        Ok(result) => result,
        Err(e) => return view.say(w, format!("Sharing refused · {e}")),
    };
    let id = w.save_file(destination, Arc::from(bytes), None);
    let v = view.clone();
    let attached = w.get(view.attached);
    w.on_saved(id, move |w, written| {
        if v.gone.get() || w.get(v.attached) != attached { return }
        let message = match written {
            Written::Accepted { .. } => format!(
                "Shared project {} · revision {} · digest {} · local draft retained",
                receipt.project, receipt.revision, receipt.sha256
            ),
            other => format!("Shared project was not written · {}", not_written(&other)),
        };
        v.say(w, message)
    });
    view.say(w, "Writing the recipient copy through a separate grant…");
}

/// What became of the publish through the grant.
fn written_text(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    written: Written,
    staging_notice: &str,
) {
    shared.publishing.set(false);
    // The receipt belongs to the session, even if the initiating view closed.
    // An action since staging (for example Prepare handoff) owns its notice.
    let replace = !view.gone.get()
        && view.shared(w).is_some_and(|current| Rc::ptr_eq(shared, &current))
        && showing_staged(&w.get(view.notice), shared.work.receipt.borrow().as_deref(), staging_notice);
    let said = match written {
        Written::Accepted { hash } => {
            shared.stamp.set(Some(hash));
            let accepted = shared.pending.borrow_mut().take();
            let copy = shared.pending_copy.replace(false);
            let said = match &accepted {
                Some(receipt) => {
                    let written = format!(
                        "The revision was written and flushed through its grant · project {} · \
                         revision {} · digest {}",
                        receipt.project, receipt.revision, receipt.sha256
                    );
                    if copy {
                        // A copy rewrites a snapshot already adopted: nothing more to adopt.
                        written
                    } else {
                        // The destination holds exactly these bytes now, so the session adopts
                        // the revision it prepared for them, and only now.
                        let adopted = shared.session.borrow_mut().adopt_prepared(receipt);
                        let said = adoption_text(written, adopted);
                        // An outside version taken from an unpacked folder is written back now.
                        match super::unpack::after_save(shared) {
                            Some(back) => format!("{said} · {back}"),
                            None => said,
                        }
                    }
                }
                None => "The revision was written and flushed through its grant.".to_owned(),
            };
            *shared.accepted.borrow_mut() = accepted;
            said
        }
        other => not_written(&other),
    };
    let replies = &shared.work.save_replies;
    replies.set(replies.get().saturating_add(1));
    *shared.work.receipt.borrow_mut() = Some(said.clone());
    if shared.owner.get().is_some() {
        shared.changed(w);
    }
    if replace {
        view.say(w, said);
    }
}

fn showing_staged(notice: &str, receipt: Option<&str>, staged: &str) -> bool {
    receipt == Some(staged) && staged == notice
}

/// The way on from every save the destination did not accept.
const ELSEWHERE: &str = "Press Choose destination to save the draft to another place.";

/// What a save the destination did not accept says: why, that nothing there was overwritten and
/// the draft is intact, and the way on ([`ELSEWHERE`]). Access is rechecked here, at publication:
/// a grant withdrawn, a place gone with its device, or a file another program saved since it was
/// read each refuses this write rather than overwriting or losing anything.
fn not_written(written: &Written) -> String {
    match written {
        Written::Accepted { .. } => {
            "The revision was written and flushed through its grant.".to_owned()
        }
        Written::Changed(why) => format!(
            "Not written: the destination is not as it was read ({why}). Nothing there was \
             overwritten and the draft is intact. {ELSEWHERE} Open both to compare them."
        ),
        Written::Refused(why) => format!(
            "Not written: the destination cannot be written through its grant ({why}). The \
             draft is intact. {ELSEWHERE} The new grant is used from then on."
        ),
        Written::Failed(why) => format!(
            "Not written ({why}). The destination is as it was and the draft is intact. \
             {ELSEWHERE} Or press Save revision again once the place is back and writable."
        ),
    }
}

/// What adopting the accepted revision did, after `written` (what the destination accepted).
fn adoption_text(
    written: String,
    adopted: Result<SaveOutcome, lince_ailuros_project::Error>,
) -> String {
    match adopted {
        Ok(SaveOutcome::Saved { .. }) => written,
        Ok(SaveOutcome::Blocked { receipt, blocked }) => {
            let each = blocked
                .iter()
                .map(|b| b.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            format!(
                "Saved with adoption blocked{} · {} blocked item(s): {each}. Editing and saving \
                 stay available; the draft is intact.",
                receipt
                    .map(|r| format!(" · digest {}", r.sha256))
                    .unwrap_or_default(),
                blocked.len()
            )
        }
        Ok(SaveOutcome::Conflicted(conflict)) => format!(
            "{written}, but it was not adopted: {conflict}. The draft is intact."
        ),
        Err(e) => format!("{written}, but {}", refusal("Adopting it", &e)),
    }
}

fn receipt_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from("no project saved from this view yet");
    };
    let _ = w.get(shared.turn);
    let staged = if shared.pending.borrow().is_some() && shared.staging.borrow().is_some() {
        " · a validated snapshot is staged in this view's own scratch directory until it is \
         published through the write grant"
    } else {
        ""
    };
    match shared.work.receipt.borrow().clone() {
        Some(text) => Arc::from(format!("{text}{staged}")),
        None => Arc::from(format!("nothing saved yet · {}", travelling(&shared))),
    }
}

impl Content {
    fn description(&self, unavailable: &[&str], full: bool) -> String {
        let role = self.role.as_str();
        let digest = if full { &self.digest } else { &self.digest[..self.digest.len().min(12)] };
        let mut label = format!("{} · {role} · {} · SHA-256 {digest}", self.path, self.origin);
        if let Some(d) = self.discipline().filter(|d| unavailable.contains(&d.id())) {
            label.push_str(&format!(" · needs {}, unavailable here", d.id()));
        }
        if let Some(why) = &self.unavailable {
            label.push_str(" · ");
            label.push_str(why);
        }
        label
    }
}

fn missing_families(shared: &Shared) -> Vec<&'static str> {
    shared.session.borrow().capabilities().iter()
        .filter(|c| !c.available)
        .map(|c| c.id)
        .collect()
}

/// A member can contain a row separator. Keep its actual package key through selection.
fn selected_content(w: &mut World, view: &Castle) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from("No snapshot opened");
    };
    let _ = w.get(shared.turn);
    let Some(ObjectRef { key: ObjectKey::Source { path }, .. }) = shared.selected() else {
        return Arc::from("Select a member to inspect its full digest");
    };
    refresh_contents(&shared);
    let contents = shared.work.contents.borrow();
    let Ok(index) = contents.binary_search_by(|c| c.path.cmp(&path)) else {
        return Arc::from("This member is no longer in the project");
    };
    let member = &contents[index];
    let mut line = member.description(&missing_families(&shared), true);
    if member.unavailable.is_some()
        && let Some(bytes) = shared.session.borrow().bytes_of(&member.path)
    {
        // A source without an editor remains inspectable. Do not decode a whole
        // unknown binary or split the last character of a UTF-8 prefix.
        let prefix = &bytes[..bytes.len().min(256)];
        let text = match std::str::from_utf8(prefix) {
            Ok(s) => Some(s),
            Err(e) if e.error_len().is_none() && prefix.len() < bytes.len() => {
                std::str::from_utf8(&prefix[..e.valid_up_to()]).ok()
            }
            _ => None,
        };
        if let Some(s) = text.filter(|s| !s.contains('\0')) {
            line.push_str(&format!(" · {} bytes · {s:?}", bytes.len()));
            if s.len() < bytes.len() {
                line.push('…');
            }
        } else {
            line.push_str(&format!(" · {} bytes · {:02x?}", bytes.len(), &prefix[..prefix.len().min(16)]));
        }
    }
    Arc::from(line)
}

/// The `Project contents` panel: path, role, origin, digest and missing capability per member.
pub(crate) fn contents(w: &mut World, parent: NodeIdx, view: &Rc<Castle>) -> NodeIdx {
    let section = group(w, parent, "Project contents");
    let v = view.clone();
    look::status(w, section, "Member details", move |w| selected_content(w, &v));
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
            refresh_contents(&shared);
            let unavailable = missing_families(&shared);
            shared
                .work
                .contents
                .borrow()
                .iter()
                .map(|c| (c.path.clone(), c.description(&unavailable, false)))
                .collect()
        },
        move |w, parent, (path, line)| {
            let path = path.clone();
            let v = built.clone();
            let listed = built
                .shared(w)
                .and_then(|shared| ObjectRef::source(&shared.project, &path).ok());
            let choose = move |w: &mut World| {
                let Some(shared) = v.shared(w) else { return };
                match ObjectRef::source(&shared.project, &path) {
                    Ok(object) => {
                        let line = describe(&object);
                        shared.select(w, Some(object));
                        v.say(w, format!("Selected {line}"));
                    }
                    Err(e) => v.say(w, format!("{path} cannot be selected: {e}")),
                }
            };
            match listed {
                Some(object) => object_row(w, parent, "Select content", line, &object, choose),
                None => row_button(w, parent, "Select content", line, choose),
            }
        },
    );
    let v = view.clone();
    look::status(w, section, "Project contents", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no snapshot opened");
        };
        let _ = w.get(shared.turn);
        refresh_contents(&shared);
        let contents = shared.work.contents.borrow();
        let mut folders = std::collections::BTreeMap::new();
        for member in contents.iter() {
            if let Some((folder, _)) = member.path.split_once('/') {
                *folders.entry(folder).or_insert(0usize) += 1;
            }
        }
        let mut summary = format!("{} member(s) · {}", contents.len(), travelling(&shared));
        for (folder, n) in folders {
            summary.push_str(&format!(" · {folder} ({n})"));
        }
        Arc::from(summary)
    });
    section
}

/// The `Dependencies` panel: what must change before a design can be adopted in Custom.
pub(crate) fn dependencies(w: &mut World, parent: NodeIdx, view: &Rc<Castle>) -> NodeIdx {
    let section = group(w, parent, "Dependencies");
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
            inventory(&shared.session.borrow()).unwrap_or_default()
                .iter()
                .map(|item| {
                    format!(
                        "{} · {} {} · licence {} · redistribution {} · {} · affects {}{}",
                        item.id,
                        item.kind,
                        item.revision,
                        item.license,
                        item.redistribution,
                        if item.included {
                            "bytes included"
                        } else {
                            "bytes absent"
                        },
                        item.affects.join(", "),
                        item.alternative
                            .as_ref()
                            .map(|a| format!(" · alternative: {a}"))
                            .unwrap_or_default()
                    )
                })
                .collect()
        },
        move |w, parent, line| {
            let id = line.split(" · ").next().unwrap_or_default().to_owned();
            let v = built.clone();
            row_button(w, parent, "Select dependency", line, move |w| {
                let Some(shared) = v.shared(w) else { return };
                let object = ObjectRef::new(
                    shared.project.clone(),
                    Vec::new(),
                    Discipline::Requirements,
                    ObjectKey::Dependency { id: id.clone() },
                );
                match object {
                    Ok(object) => {
                        let line = describe(&object);
                        shared.select(w, Some(object));
                        v.say(w, format!("Selected {line}"));
                    }
                    Err(e) => v.say(w, format!("{id} cannot be selected: {e}")),
                }
            })
        },
    );
    let v = view.clone();
    look::status(w, section, "Dependencies", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let session = shared.session.borrow();
        let items = match inventory(&session) {
            Ok(items) => items,
            Err(e) => return Arc::from(e),
        };
        if items.is_empty() {
            return Arc::from(
                "no dependency inventory declared · uncovered inputs are reported as unknown, \
                 never as permitted",
            );
        }
        Arc::from(format!("{} declared · {}", items.len(), super::openness::adoption(&session)))
    });
    // The review a builder decides in: terms, decisions and the evidence that holds now.
    super::openness::controls(w, section, view);
    section
}

/// The `History` panel: every local revision, each openable read-only.
pub(crate) fn history(w: &mut World, parent: NodeIdx, view: &Rc<Castle>) -> NodeIdx {
    let section = group(w, parent, "History");
    super::studies::origins::controls(w, section, view);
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
            shared
                .session
                .borrow()
                .history()
                .into_iter()
                .map(|r| r.0)
                .collect()
        },
        move |w, parent, revision| {
            let id = lince_ailuros_project::RevisionId(revision.clone());
            // One row per revision, so the list keeps its order when a revision is added.
            let line = look::wrap_row(w, parent);
            {
                // The revision written into a folder, for KiCad, Cargo and other tools.
                let (v, id) = (built.clone(), id.clone());
                row_button(w, line, "Unpack revision to folder…", revision, move |w| {
                    super::unpack::ask(w, &v, id.clone());
                });
            }
            {
                // An earlier revision another builder needs, as an archive of its own.
                let (v, id) = (built.clone(), id.clone());
                row_button(w, line, "Export revision", revision, move |w| {
                    let Some(shared) = v.shared(w) else { return };
                    *shared.exporting.borrow_mut() = Some(id.clone());
                    v.say(
                        w,
                        format!("Choose where to write revision {} as its own archive.", id.0),
                    );
                    super::pick(w, v.item, Ask::ExportRevision);
                });
            }
            let v = built.clone();
            row_button(w, line, "Select revision", revision, move |w| {
                let Some(shared) = v.shared(w) else { return };
                let opened = shared.session.borrow().at(&id).map(|_| ());
                match opened {
                    Ok(()) => v.say(
                        w,
                        format!(
                            "Revision {} is open read-only. Its evidence stays under its own \
                             revision; nothing here edits it.",
                            id.0
                        ),
                    ),
                    Err(e) => v.say(w, refusal("That revision", &e)),
                }
            });
            line
        },
    );
    {
        // The revision the draft is based on, unpacked the same way.
        let v = view.clone();
        look::button(w, section, "Unpack current revision to folder…", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project before unpacking a revision.");
            };
            let current = shared.session.borrow().base().cloned();
            match current {
                Some(revision) => super::unpack::ask(w, &v, revision),
                None => v.say(
                    w,
                    "This draft has no saved revision yet: press Save revision, then unpack it.",
                ),
            }
        });
    }
    // A write refused over files changed outside Lince: both versions, and a choice for each.
    super::unpack::conflicts(w, section, view);
    let v = view.clone();
    look::status(w, section, "Project history", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let session = shared.session.borrow();
        Arc::from(format!(
            "{} local revision(s) · the working draft is {} edit(s) ahead of {}",
            session.history().len(),
            session.generation().0,
            session
                .base()
                .map(|r| r.0.clone())
                .unwrap_or_else(|| "no saved base".to_owned())
        ))
    });
    section
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_reply_leaves_a_newer_handoff_notice_in_place() {
        let staged = "Staged project Handoff review revision one";
        assert!(showing_staged(staged, Some(staged), staged));
        assert!(!showing_staged("Handoff for project Handoff review", Some(staged), staged));
        assert!(!showing_staged(staged, Some("Staged project another revision"), staged));
        assert!(!showing_staged(staged, None, staged));
    }

    #[test]
    fn every_save_not_accepted_keeps_the_draft_and_names_the_way_on() {
        let refused = [
            Written::Changed(Arc::from("The file changed on disk since it was opened")),
            Written::Changed(Arc::from("The file was removed from disk since it was opened")),
            Written::Refused(Arc::from("The grant was withdrawn")),
            Written::Failed(Arc::from("No such file or directory (os error 2)")),
        ];
        for written in &refused {
            let said = not_written(written);
            assert!(said.starts_with("Not written"), "{said}");
            assert!(said.contains("draft is intact. Press Choose destination"), "{said}");
        }
        // Each says why, in the destination's own words.
        let changed = not_written(&refused[0]);
        assert!(changed.contains("(The file changed on disk since it was opened)"), "{changed}");
        let failed = not_written(&refused[3]);
        assert!(failed.contains("(No such file or directory (os error 2))"), "{failed}");
        // An external edit is never called overwritten, and an accepted save is no refusal.
        assert!(changed.contains("Nothing there was overwritten"), "{changed}");
        assert!(!not_written(&Written::Accepted { hash: 1 }).starts_with("Not written"));
    }

    #[test]
    fn the_handoff_is_tracked_as_a_delivery_and_a_moved_input_makes_it_stale() {
        let mut example = super::super::validated(
            super::super::EXAMPLE.to_vec(),
            super::super::EXAMPLE_NAME,
        )
        .expect("the example opens");
        let session = &mut example.session;
        let staged: Vec<String> = session.read_set().into_keys().collect();
        let project = session.project().clone();
        // The handoff consumes every result, so it starts stale only if one of them already is.
        let stale_at_open = !session.stale_results().is_empty();
        let said = deliveries_of(session, &project, &staged, Vec::new());
        assert!(said.starts_with("1 delivery(ies) tracked against "), "{said}");
        assert!(!said.contains("stale since"), "{said}");
        let tracked = ObjectRef::source(&project, HANDOFF).expect("an identity");
        assert_eq!(session.deliveries(), vec![tracked.clone()]);
        assert_eq!(session.stale_results().contains(&tracked), stale_at_open);

        // A file the handoff carries moves: the delivery is stale, and the next prepare says so.
        let sheet = staged
            .iter()
            .find(|p| p.ends_with(".kicad_sch"))
            .expect("the Divider's sheet")
            .clone();
        let moved = [session.bytes_of(&sheet).expect("staged"), b"\n"].concat();
        session.stage_source(&sheet, moved, Role::Source).expect("restaged");
        assert!(session.stale_results().contains(&tracked));
        let said = deliveries_of(session, &project, &staged, Vec::new());
        assert!(said.contains(&format!("stale since last prepared: {tracked}")), "{said}");
        // Tracked again on today's inputs, only a result still stale can keep it stale.
        let results_stale = session
            .stale_results()
            .iter()
            .any(|target| *target != tracked && !session.deliveries().contains(target));
        assert_eq!(session.stale_results().contains(&tracked), results_stale);
    }

}

#[cfg(test)]
mod implementation_tests {
    use super::*;
    use lince_ailuros_project::session::Implementation;

    #[test]
    fn member_panels_reuse_a_read_and_follow_board_removal_and_restoration() {
        use lince_ailuros_package::{Limits, read::Archive};
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
        );
        let mut archive = Archive::open_path(std::path::Path::new(path)).unwrap();
        let (mut s, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        let panels = MemberPanels::default();
        let rows = std::cell::RefCell::default();
        let board = "electronics/divider.kicad_pcb";
        panels.refresh(&s, &rows);
        let before = panels.implementations(&s);
        assert!(before.contains(board), "{before}");
        {
            // Reading a second list in the same turn needs no mutable access.
            let first = rows.borrow();
            panels.refresh(&s, &rows);
            assert_eq!(*first, staged_contents(&s));
            assert!(Arc::ptr_eq(&before, &panels.implementations(&s)));
        }
        let removed = s.unstage_source(board).unwrap();
        panels.refresh(&s, &rows);
        assert_eq!(*rows.borrow(), staged_contents(&s));
        assert!(!rows.borrow().iter().any(|row| row.path == board));
        assert!(!panels.implementations(&s).contains(board));
        s.stage_source(board, removed.bytes, removed.role).unwrap();
        panels.refresh(&s, &rows);
        assert_eq!(*rows.borrow(), staged_contents(&s));
        assert_eq!(panels.implementations(&s), before);
    }

    #[test]
    fn each_implementation_is_one_line_with_its_own_answer() {
        let one = |kind, source: &str, differences: Vec<String>| Implementation {
            kind,
            source: source.to_owned(),
            sheet: "electronics/divider.kicad_sch".to_owned(),
            sheet_digest: "d".to_owned(),
            revision: None,
            differences,
        };
        let lines = implementation_lines(&[
            one(
                "protoboard",
                "bench/contacts.csv",
                vec!["R1.2 is joined to nothing the sheet joins it to".to_owned()],
            ),
            one("board", "electronics/divider.kicad_pcb", Vec::new()),
        ]);
        assert_eq!(
            lines,
            "protoboard · bench/contacts.csv · R1.2 is joined to nothing the sheet joins it to\n\
             board · electronics/divider.kicad_pcb · passed"
        );
        assert_eq!(
            implementation_lines(&[]),
            "no physical implementation yet: add a protoboard or a board"
        );
    }
}
