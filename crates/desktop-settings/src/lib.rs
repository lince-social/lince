pub mod commands;
pub mod displays;
pub mod identify;
pub mod input;
pub mod model;
pub mod opening;
pub mod state;
pub mod tablets;
pub mod ui;

use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use model::{Device, DisplayRow, ExternalRow, ProgramRow, Section, Tablet};
use state::{Notes, Shared, Sink};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone)]
pub struct Desktop {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for Desktop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Desktop").finish_non_exhaustive()
    }
}

impl Desktop {
    pub fn install(w: &mut World, sink: Sink) -> Desktop {
        Desktop {
            shared: Shared::new(w, sink),
        }
    }

    pub fn shared(&self) -> &Rc<Shared> {
        &self.shared
    }

    pub fn set_tablets(&self, w: &mut World, tablets: Vec<Tablet>) {
        let adding = self.shared.new_tablet.form.peek(w);
        if !adding.text(0).is_empty() && tablets.iter().any(|t| t.device == adding.text(0)) {
            self.shared.new_tablet.cancel(w);
        }
        self.shared.tablets.load(
            w,
            tablets
                .into_iter()
                .map(|t| (Arc::from(t.device.as_str()), t))
                .collect(),
        );
    }

    pub fn set_external(&self, w: &mut World, rows: Vec<ExternalRow>) {
        self.shared.external.load(
            w,
            rows.iter()
                .map(|r| (r.id.clone(), r.command.clone()))
                .collect(),
        );
        w.set(self.shared.external_rows, rows);
    }

    pub fn set_programs(&self, w: &mut World, rows: Vec<ProgramRow>) {
        self.shared.programs.load(
            w,
            rows.iter()
                .map(|r| (r.id.clone(), r.command.clone()))
                .collect(),
        );
        w.set(self.shared.program_rows, rows);
    }

    pub fn set_displays(&self, w: &mut World, rows: Vec<DisplayRow>) {
        self.shared.displays.load(
            w,
            rows.iter()
                .map(|r| (r.name.clone(), r.choice.clone()))
                .collect(),
        );
        self.shared.trials.load(
            w,
            rows.iter()
                .map(|r| (r.name.clone(), model::Trial::default()))
                .collect(),
        );
        w.set(self.shared.display_rows, rows);
    }

    pub fn identify(&self, w: &mut World, displays: &[identify::Identified]) {
        identify::show(w, &self.shared.identify, displays);
    }

    pub fn set_notes(&self, w: &mut World, notes: Notes) {
        w.set(self.shared.notes, notes);
    }

    pub fn set_devices(&self, w: &mut World, devices: Option<Vec<Device>>) {
        w.set(self.shared.devices, devices);
    }

    pub fn set_opening_rules(&self, w: &mut World, rules: opening::model::Rules) {
        opening::load(w, &self.shared, rules);
    }

    pub fn set_opening_choices(&self, w: &mut World, choices: opening::model::Choices) {
        w.set(self.shared.opening.choices, choices);
    }

    pub fn set_opening_matched(
        &self,
        w: &mut World,
        matched: Option<Vec<opening::model::Matched>>,
    ) {
        w.set(self.shared.opening.matched, matched);
    }

    pub fn opening_saved(&self, w: &mut World, result: Result<(Arc<str>, u64), String>) {
        opening::editor::saved(w, &self.shared, result);
    }

    pub fn say(&self, w: &mut World, section: Section, text: &str) {
        self.shared.say(w, section, text);
    }

    pub fn section(&self, w: &mut World, parent: NodeIdx, section: Section) -> NodeIdx {
        let sh = &self.shared;
        match section {
            Section::Focus => input::focus(w, parent, sh),
            Section::Keyboard => input::keyboard(w, parent, sh),
            Section::Pointer => input::pointer(w, parent, sh),
            Section::Overview => input::overview(w, parent, sh),
            Section::Gestures => input::gestures(w, parent, sh),
            Section::Tablets => tablets::tablets(w, parent, sh),
            Section::External => commands::external(w, parent, sh),
            Section::Programs => commands::programs(w, parent, sh),
            Section::Displays => displays::displays(w, parent, sh),
            Section::Opening => opening::section(w, parent, sh),
        }
    }

    pub fn page(&self, w: &mut World, parent: NodeIdx) {
        let me = self.clone();
        ui::accordion(
            w,
            parent,
            "Park desktop",
            self.shared.expanded[0],
            move |w, body| {
                for (i, (title, sections)) in GROUPS.iter().enumerate() {
                    let group = me.clone();
                    ui::accordion(w, body, title, me.shared.expanded[i + 1], move |w, rows| {
                        for section in *sections {
                            group.section(w, rows, *section);
                        }
                    });
                }
            },
        );
    }
}

pub const GROUPS: [(&str, &[Section]); 7] = [
    ("Displays and magnification", &[Section::Displays]),
    ("Keyboard", &[Section::Keyboard]),
    (
        "Pointer and touch devices",
        &[Section::Pointer, Section::Tablets],
    ),
    (
        "Focus and application opening",
        &[Section::Focus, Section::Opening],
    ),
    (
        "Gestures and overview",
        &[Section::Gestures, Section::Overview],
    ),
    (
        "External programs and desktop bindings",
        &[Section::External],
    ),
    ("Session programs", &[Section::Programs]),
];
