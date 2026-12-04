//! The Park desktop's settings editors on the content core: displays, the keyboard, the pointer
//! and the touchpad, touch screens and tablets, window focus, desktop gestures, Overview, the
//! external commands and the session programs. It depends on `lince-content` and the shared
//! controls of `lince-controls` only (`05x`).
//!
//! Every section is the same shape: what is saved now, a switch that shows its editor, and a
//! status line. An editor edits a draft ([`state::Kept`]) kept apart from its rows; "Save" hands
//! the value to the Program as a [`model::Change`], and the Program — which owns the settings
//! files and the rules of the wire and the hosts — saves it, applies it where the desktop takes
//! it while running, and answers in the section's status line ([`Desktop::say`]). Nothing here
//! reads a file, and nothing is applied before it is saved.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`model`] | the values, their drafts, and what an editor asks of the Program |
//! | [`state`] | saved values and drafts, outside the rows |
//! | [`ui`] | the rows every section is made of |
//! | [`input`] | focus, keyboard, pointer, Overview, gestures |
//! | [`tablets`] | touch screens and tablets |
//! | [`commands`] | external commands and session programs |
//! | [`displays`] | the displays' arrangement and magnification, an arrangement tested, previewed, kept or put back |
//! | [`identify`] | the labels "Identify displays" shows on each display |
//! | [`opening`] | the application opening rules: their order, and each rule's editor |
//!
//! The pages are hosted by the Customization page of the edit panel through a key the Program
//! installs ([`Desktop::page`]); the component has no item of its own.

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

/// The installed component.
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
    /// Installs the component into Content's state; `sink` is the Program's: it saves and applies
    /// each change an editor makes.
    pub fn install(w: &mut World, sink: Sink) -> Desktop {
        Desktop {
            shared: Shared::new(w, sink),
        }
    }

    /// The saved values and drafts: the Program loads what it read into them
    /// (`shared().focus.load(w, value)` and the like).
    pub fn shared(&self) -> &Rc<Shared> {
        &self.shared
    }

    /// The devices that have a saved preference. A preference just saved for a new device
    /// empties the "Add a device" draft.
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

    /// The external commands, in the order shown.
    pub fn set_external(&self, w: &mut World, rows: Vec<ExternalRow>) {
        self.shared.external.load(
            w,
            rows.iter()
                .map(|r| (r.id.clone(), r.command.clone()))
                .collect(),
        );
        w.set(self.shared.external_rows, rows);
    }

    /// The session programs, in the order shown.
    pub fn set_programs(&self, w: &mut World, rows: Vec<ProgramRow>) {
        self.shared.programs.load(
            w,
            rows.iter()
                .map(|r| (r.id.clone(), r.command.clone()))
                .collect(),
        );
        w.set(self.shared.program_rows, rows);
    }

    /// The displays connected, and those with a saved choice.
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

    /// "Identify displays": a label on each of `displays` for a few seconds ([`identify`]).
    pub fn identify(&self, w: &mut World, displays: &[identify::Identified]) {
        identify::show(w, &self.shared.identify, displays);
    }

    pub fn set_notes(&self, w: &mut World, notes: Notes) {
        w.set(self.shared.notes, notes);
    }

    /// The touch screens and tablets connected now, as the host names them; `None` where the
    /// host names no devices (a window host: the devices are its parent desktop's).
    pub fn set_devices(&self, w: &mut World, devices: Option<Vec<Device>>) {
        w.set(self.shared.devices, devices);
    }

    /// The opening-rule Records as the Program read them: those of the saved order, in order,
    /// and the others.
    pub fn set_opening_rules(&self, w: &mut World, rules: opening::model::Rules) {
        opening::load(w, &self.shared, rules);
    }

    /// The workspaces and properties an opening rule's editor chooses among.
    pub fn set_opening_choices(&self, w: &mut World, choices: opening::model::Choices) {
        w.set(self.shared.opening.choices, choices);
    }

    /// What the opening rules decide now for each selected program window; `None` where no
    /// program window can be asked about.
    pub fn set_opening_matched(
        &self,
        w: &mut World,
        matched: Option<Vec<opening::model::Matched>>,
    ) {
        w.set(self.shared.opening.matched, matched);
    }

    /// The Program's answer to an opening rule's save: the Record and the revision stored, or
    /// why nothing was.
    pub fn opening_saved(&self, w: &mut World, result: Result<(Arc<str>, u64), String>) {
        opening::editor::saved(w, &self.shared, result);
    }

    /// The Program's answer to a change, in the section's status line.
    pub fn say(&self, w: &mut World, section: Section, text: &str) {
        self.shared.say(w, section, text);
    }

    /// One section under `parent`.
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

    /// The "Park desktop" accordion as the old Customization page had it: its groups, each an
    /// accordion of its sections ([`GROUPS`]), all closed at first. A section that had its own
    /// reload has it in its editor ([`ui::reload`]).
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

/// The groups of the "Park desktop" accordion, in the old order, and the sections in each.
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
