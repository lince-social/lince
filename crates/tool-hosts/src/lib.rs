//! The shapes of tools hosted inside other tools' views (P-74): the assertion editor in the
//! Record card and in Records' full Record view, its draft mode in a creation form, the date
//! picker of a Record's date fields, and later Life's work-timer field and logs and Boards'
//! threads view.
//!
//! A tool that provides a part and the tool that hosts it never depend on each other. This crate
//! holds only the keys and the handle traits between them, no logic, and depends on
//! `lince-content` only:
//!
//! - **the host** (components, tools-records, tools-life) depends on this crate and looks the part
//!   up with `World::ext::<Key>()`; with none installed, it shows what it can without it;
//! - **the provider** (tools-boards, tools-life) does not depend on it: the Program adapts the
//!   provider's own functions into these shapes and installs them with `World::set_ext` when it
//!   installs the provider (`lince-next`'s `boards::install_hosts`).
//!
//! **A new hosted part is three small edits:** one key here (a newtype around the call, and a
//! handle trait when the host keeps talking to the part), one install line in the Program, and one
//! lookup in the host. Tool workstreams add their keys through `main`; the crate is the Program's
//! (07 §2: the wiring of components into the program).

use lince_content::bus::RecordId;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use std::rc::Rc;
use std::sync::Arc;

/// The assertion editor in saved mode (Boards' E1–E48), hosted by the Record card and the full
/// Record view: `(world, parent, record, editable)` builds it under `parent` for `record` — one
/// line per assertion when not `editable` (E3). Its queries are of Content's own range and end
/// with the host's scope.
#[derive(Clone)]
pub struct AssertionEditor(pub Rc<dyn Fn(&mut World, NodeIdx, RecordId, bool)>);

/// The assertion editor in draft mode (Boards' E4, E39, E42–E44), hosted by "Find or create a
/// Record" and an Area's creation defaults: `(world, parent)` builds it under `parent` and gives
/// the host its handle. Nothing is sent until the host takes the chips.
#[derive(Clone)]
pub struct AssertionDraft(pub Rc<dyn Fn(&mut World, NodeIdx) -> Rc<dyn AssertionDraftHandle>>);

/// What a host reads and sets of a draft-mode assertion editor. Entries are plain data, each a
/// JSON object `{"concept","pinned","target","address","amount","unit"}` (strings or null): the
/// fields of the backend's assertion as Boards' `outbox::Action::Assert` carries them.
pub trait AssertionDraftHandle {
    /// The chips and whatever parses in the input, for the host to use (E42); a syntax error
    /// names the problem.
    fn take_json(&self, w: &mut World) -> Result<Vec<String>, Arc<str>>;
    /// While the host creates its Record ("Creating…"), the input takes nothing (E44).
    fn set_disabled(&self, w: &mut World, on: bool);
    /// Empties the chips and the input (the host used them).
    fn clear(&self, w: &mut World);
    /// The chips now, tracked: a host narrows what it finds by them (E43).
    fn entries(&self, w: &mut World) -> Vec<String>;
}

/// The date picker of a Record's date field (Boards' B-52), hosted by the date fields of the Record
/// card and the full Record view: `(world, parent, record, due)` builds the "▦" button under
/// `parent` that opens a month popup writing the Record's start date (its due date when `due`) at
/// once.
#[derive(Clone)]
pub struct DatePicker(pub Rc<dyn Fn(&mut World, NodeIdx, RecordId, bool)>);

/// The date picker giving a day to its host (Boards' B-61), for a date field whose Record does not
/// exist yet (Records' creation form): `(world, parent, name, current, chosen)` builds a "▦" button
/// named `name` under `parent`; its month popup opens on the day `current` gives (else this month),
/// gives the day clicked (days since 1970-01-01) to `chosen` and closes. Nothing is written.
#[derive(Clone)]
#[allow(clippy::type_complexity, reason = "the call's shape is the key")]
pub struct DateChoice(pub Rc<dyn Fn(&mut World, NodeIdx, &str, Rc<dyn Fn(&mut World) -> Option<i32>>, Rc<dyn Fn(&mut World, i32)>)>);

impl std::fmt::Debug for DateChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DateChoice")
    }
}

/// Boards' threads of a Record (T1–T91), hosted by the full Record view (RV47): `(world, parent,
/// record)` builds them under `parent`; their queries belong to `parent`'s item.
#[derive(Clone)]
pub struct Threads(pub Rc<dyn Fn(&mut World, NodeIdx, RecordId)>);

impl std::fmt::Debug for Threads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Threads")
    }
}

impl std::fmt::Debug for DatePicker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DatePicker")
    }
}

impl std::fmt::Debug for AssertionEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AssertionEditor")
    }
}

impl std::fmt::Debug for AssertionDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AssertionDraft")
    }
}

/// Life's work timer of a Record (WT3; Records' RV46), hosted by the full Record view: `(world,
/// parent, record)` builds "Work timer", "Total HH:MM:SS", "Start" or "Pause" and a status line for
/// `record`, whose `work_logs` the host's query reads; Start and Pause go to the backend as Life's
/// typed actions. Its running total re-encodes once a second only while it is shown.
#[derive(Clone)]
pub struct WorkTimer(pub Rc<dyn Fn(&mut World, NodeIdx, RecordId)>);

/// Life's work-log list (WT16–WT21), hosted by the full Record view (Records' RV44–RV45): `(world,
/// parent, record)` builds `record`'s intervals — newest first, each with its Start and End fields and
/// "Delete this time entry" — and the "New entry" box.
#[derive(Clone)]
pub struct WorkLogs(pub Rc<dyn Fn(&mut World, NodeIdx, RecordId)>);

impl std::fmt::Debug for WorkTimer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WorkTimer")
    }
}

impl std::fmt::Debug for WorkLogs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WorkLogs")
    }
}
