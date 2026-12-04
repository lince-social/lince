//! Parts of other component crates a Record component shows (DECISIONS RE-4, RE-6). Each is a key of
//! `lince-component-hosts` (P-74) the Program installs with `World::set_ext`, adapting the providing
//! crate's own function, so this crate never depends on the provider: Boards' assertion editor
//! (saved and draft modes), date pickers (a Record's field, or a day for the host) and threads; Life's work timer and work-log editor. A part
//! the Program did not install is not shown.

use lince_content::world::World;

pub use lince_component_hosts::{
    AssertionDraft, AssertionDraftHandle, AssertionEditor, DateChoice, DatePicker, Threads,
    WorkLogs, WorkTimer,
};

/// Boards' assertion editor in saved mode, if installed (RV38).
pub fn assertion_editor(w: &World) -> Option<AssertionEditor> {
    w.ext::<AssertionEditor>().map(|k| (*k).clone())
}

/// Boards' assertion editor in draft mode, if installed (RC9, RC52).
pub fn assertion_draft(w: &World) -> Option<AssertionDraft> {
    w.ext::<AssertionDraft>().map(|k| (*k).clone())
}

/// Boards' date picker of a Record's date field, if installed (RV37).
pub fn date_picker(w: &World) -> Option<DatePicker> {
    w.ext::<DatePicker>().map(|k| (*k).clone())
}

/// Boards' date picker that gives the chosen day to its host, if installed (RC9: a creation
/// form's "Date / time", where no Record exists yet).
pub fn date_choice(w: &World) -> Option<DateChoice> {
    w.ext::<DateChoice>().map(|k| (*k).clone())
}

/// Boards' threads of a Record, if installed (RV47).
pub fn threads(w: &World) -> Option<Threads> {
    w.ext::<Threads>().map(|k| (*k).clone())
}

/// Life's work timer of a Record, if installed (RV46).
pub fn work_timer(w: &World) -> Option<WorkTimer> {
    w.ext::<WorkTimer>().map(|k| (*k).clone())
}

/// Life's work-log editor of a Record, if installed (RV44–RV45).
pub fn work_logs(w: &World) -> Option<WorkLogs> {
    w.ext::<WorkLogs>().map(|k| (*k).clone())
}
