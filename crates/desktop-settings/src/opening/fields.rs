//! A rule's initial preferences in its editor: the workspace and the output a new window goes
//! to, its width and height, and whether it floats, is maximised and takes the keyboard. Each is
//! a field or a switch of the rule's draft ([`super::draft`]); blank and "Inherit" leave the next
//! preference source in control.

use super::draft;
use crate::state::Shared;
use crate::ui;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::dropdown::{self, DropdownDef};
use lince_controls::look::{self, BODY, INK};
use std::rc::Rc;
use std::sync::Arc;

/// A choice of a dropdown over a text of the draft: the text it stands for and what it reads.
type Entry = (String, Arc<str>);

/// The workspaces a rule can name, "Inherit workspace" first; the draft's own workspace is
/// listed as unavailable when no saved workspace has its number. Tracked.
fn workspaces(w: &mut World, sh: &Shared, current: Signal<String>) -> Vec<Entry> {
    let mut entries: Vec<Entry> = vec![(String::new(), Arc::from("Inherit workspace"))];
    w.with(sh.opening.choices, |c| {
        entries.extend(
            c.workspaces
                .iter()
                .map(|(id, name)| (id.to_string(), Arc::from(format!("{name} · {id}")))),
        )
    });
    let current = w.get(current);
    let current = current.trim();
    if !entries.iter().any(|(text, _)| text == current) {
        entries.push((
            current.to_string(),
            Arc::from(format!("Unavailable workspace · {current}")),
        ));
    }
    entries
}

/// The outputs connected now, "Inherit output" first; the draft's own output is listed as
/// unavailable when it is not connected. Tracked.
fn outputs(w: &mut World, sh: &Shared, current: Signal<String>) -> Vec<Entry> {
    let mut entries: Vec<Entry> = vec![(String::new(), Arc::from("Inherit output"))];
    w.with(sh.display_rows, |rows| {
        entries.extend(
            rows.iter()
                .filter(|r| r.live.is_some())
                .map(|r| (r.name.to_string(), r.name.clone())),
        )
    });
    let current = w.get(current);
    let current = current.trim();
    if !entries.iter().any(|(text, _)| text == current) {
        entries.push((
            current.to_string(),
            Arc::from(format!("Unavailable output · {current}")),
        ));
    }
    entries
}

/// A dropdown named `name` over text `at` of the rule's draft, its choices from `entries`.
fn choice(
    w: &mut World,
    parent: NodeIdx,
    sh: &Rc<Shared>,
    name: &str,
    at: usize,
    entries: fn(&mut World, &Shared, Signal<String>) -> Vec<Entry>,
) {
    let Some(&text) = sh.opening.editor.kept.form.texts.get(at) else {
        return;
    };
    let (listed, selected, chosen) = (sh.clone(), sh.clone(), sh.clone());
    dropdown::dropdown(
        w,
        parent,
        DropdownDef {
            name,
            placeholder: "Inherit",
        },
        move |w| {
            entries(w, &listed, text)
                .into_iter()
                .map(|(_, label)| label)
                .collect()
        },
        move |w| {
            let all = entries(w, &selected, text);
            let current = w.get(text);
            all.iter().position(|(value, _)| value == current.trim())
        },
        move |w, index| {
            let all = w.untrack(|w| entries(w, &chosen, text));
            if let Some((value, _)) = all.into_iter().nth(index) {
                w.set(text, value);
            }
        },
    );
}

/// The rule's initial preferences under `parent`.
pub fn preferences(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) {
    let form = &sh.opening.editor.kept.form;
    look::label(w, parent, BODY, INK, "Initial preferences");
    ui::note(
        w,
        parent,
        "Blank sizes and Inherit leave the next preference source in control. A size is 1/2, 50% or 800px: a fraction of the display's usable area, or logical pixels. A workspace wins over an output. The focus choice is saved with the rule; a new window still takes the keyboard by the window focus settings.",
    );
    choice(
        w,
        parent,
        sh,
        "Initial workspace",
        draft::WORKSPACE,
        workspaces,
    );
    choice(w, parent, sh, "Initial output", draft::OUTPUT, outputs);
    ui::text(
        w,
        parent,
        form,
        draft::WIDTH,
        "Initial width (blank inherits)",
        120.0,
        32,
    );
    ui::text(
        w,
        parent,
        form,
        draft::HEIGHT,
        "Initial height (blank inherits)",
        120.0,
        32,
    );
    ui::flag(
        w,
        parent,
        form,
        draft::FLOATING,
        &["Floating: Inherit", "Floating: Yes", "Floating: No"],
    );
    ui::flag(
        w,
        parent,
        form,
        draft::MAXIMIZED,
        &["Maximized: Inherit", "Maximized: Yes", "Maximized: No"],
    );
    ui::flag(
        w,
        parent,
        form,
        draft::FOCUS,
        &[
            "Initial focus: Inherit",
            "Initial focus: Yes",
            "Initial focus: No",
        ],
    );
}
