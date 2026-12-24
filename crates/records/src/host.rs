use lince_content::world::World;

pub use lince_component_hosts::{
    AssertionDraft, AssertionDraftHandle, AssertionEditor, DateChoice, DatePicker, Threads,
    WorkLogs, WorkTimer,
};

pub fn assertion_editor(w: &World) -> Option<AssertionEditor> {
    w.ext::<AssertionEditor>().map(|k| (*k).clone())
}

pub fn assertion_draft(w: &World) -> Option<AssertionDraft> {
    w.ext::<AssertionDraft>().map(|k| (*k).clone())
}

pub fn date_picker(w: &World) -> Option<DatePicker> {
    w.ext::<DatePicker>().map(|k| (*k).clone())
}

pub fn date_choice(w: &World) -> Option<DateChoice> {
    w.ext::<DateChoice>().map(|k| (*k).clone())
}

pub fn threads(w: &World) -> Option<Threads> {
    w.ext::<Threads>().map(|k| (*k).clone())
}

pub fn work_timer(w: &World) -> Option<WorkTimer> {
    w.ext::<WorkTimer>().map(|k| (*k).clone())
}

pub fn work_logs(w: &World) -> Option<WorkLogs> {
    w.ext::<WorkLogs>().map(|k| (*k).clone())
}
