//! A rule's editor: its conditions on a window's metadata (all of them, or any one), whether the
//! rule is enabled, and what it asks for a new window ([`super::fields`]). It shows in the section
//! under the list while a rule is edited, and edits a draft kept apart from its rows
//! ([`super::draft`]), so the page built again starts from what was typed.
//!
//! "Save opening preferences" hands the rule to the Program, which stores it on its Record at the
//! revision after the one the draft started from; a new rule's Record is made first and then
//! joins the end of the saved order. The editor's status line says, in this order: that a save is
//! on its way, that the saved Record changed under the draft, the rule the draft breaks, then what
//! the last action or the Program's answer said, else whether the draft is saved or changed.

use super::draft::{self, RuleEdit};
use super::model::{Ask, MAX_CONDITIONS, MAX_NAME, Rule, RuleState, Rules};
use super::{Target, fields, references};
use crate::model::{Change, Section, Setting};
use crate::state::Shared;
use crate::ui;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::dropdown::{self, DropdownDef};
use lince_controls::look::{self, BODY, INK, SMALL};
use std::rc::Rc;
use std::sync::Arc;

const STALE: &str =
    "Saved opening preferences changed. Your draft is kept; Reload saved Record to review them.";
const MISSING: &str = "The selected Record is missing or unreadable. Your draft is kept.";
const SAVED: &str =
    "Opening preferences saved. Existing windows keep their placement until Reapply.";

fn note(w: &mut World, sh: &Shared, text: &str) {
    w.set(sh.opening.editor.note, Arc::from(text));
}

/// Whether another rule may take the editor: not while a save is on its way, and not over a
/// draft that was changed.
fn free(w: &mut World, sh: &Shared) -> bool {
    let ed = &sh.opening.editor;
    let open = w.peek(ed.target).is_some_and(|t| t != Target::Closed);
    let busy = open && (w.peek(ed.pending) == Some(true) || w.untrack(|w| ed.kept.changed(w)));
    if busy {
        sh.say(
            w,
            Section::Opening,
            "Save the rule being edited, or close its editor, before editing another.",
        );
    }
    !busy
}

/// The editor on a new rule: enabled, one condition on the application ID, `app_id` its value
/// when the rule is made from a window.
pub fn open_new(w: &mut World, sh: &Rc<Shared>, app_id: Option<&str>) {
    if !free(w, sh) {
        return;
    }
    let ed = &sh.opening.editor;
    let application = w.peek(sh.opening.choices).map_or(0, |c| c.application);
    ed.kept.replace(
        w,
        RuleEdit {
            name: String::new(),
            rule: Rule::starting(application, app_id.unwrap_or_default()),
        },
    );
    w.set(ed.base, 0);
    w.set(ed.pending, false);
    note(w, sh, "");
    w.set(ed.target, Target::New);
    sh.send(w, Change::Opening(Ask::Choices));
}

/// The editor on the rule of Record `uid`.
pub fn open(w: &mut World, sh: &Rc<Shared>, uid: &Arc<str>) {
    let ed = &sh.opening.editor;
    if w.peek(ed.target) == Some(Target::Rule(uid.clone())) || !free(w, sh) {
        return;
    }
    let found = w
        .peek(sh.opening.rules)
        .and_then(|rules| references::resolve(&rules, uid).cloned());
    match found.map(|row| (row.title, row.state)) {
        Some((title, RuleState::Rule { revision, rule })) => {
            ed.kept.replace(w, RuleEdit { name: title.to_string(), rule });
            w.set(ed.base, revision);
            w.set(ed.pending, false);
            note(w, sh, "");
            w.set(ed.target, Target::Rule(uid.clone()));
            sh.send(w, Change::Opening(Ask::Choices));
        }
        Some((_, RuleState::Invalid(why))) => sh.say(w, Section::Opening, &format!("This Record's opening rule does not read ({why}). Open the Record to repair its extension.")),
        _ => sh.say(w, Section::Opening, "Wait for the rule Record to load before editing it."),
    }
}

/// The Program read the rule Records again: an editor whose draft was not changed follows its
/// rule's newest revision. A changed draft stays, and the status line says the Record changed.
pub fn follow(w: &mut World, sh: &Shared, rules: &Rules) {
    let ed = &sh.opening.editor;
    let Some(Target::Rule(uid)) = w.peek(ed.target) else {
        return;
    };
    if w.peek(ed.pending) == Some(true) || w.untrack(|w| ed.kept.changed(w)) {
        return;
    }
    if let Some(row) = references::resolve(rules, &uid)
        && let RuleState::Rule { revision, rule } = &row.state
        && w.peek(ed.base) != Some(*revision)
    {
        ed.kept.replace(
            w,
            RuleEdit {
                name: row.title.to_string(),
                rule: rule.clone(),
            },
        );
        w.set(ed.base, *revision);
    }
}

/// The Program's answer to "Save opening preferences": the Record and the revision stored, or
/// why nothing was.
pub fn saved(w: &mut World, sh: &Shared, result: Result<(Arc<str>, u64), String>) {
    let ed = &sh.opening.editor;
    w.set(ed.pending, false);
    match result {
        Ok((uid, revision)) => {
            let mine = match w.peek(ed.target) {
                Some(Target::New) => true,
                Some(Target::Rule(of)) => of == uid,
                _ => false,
            };
            if mine {
                ed.kept.accept(w);
                w.set(ed.base, revision);
                w.set(ed.target, Target::Rule(uid));
                note(w, sh, SAVED);
            } else {
                sh.say(
                    w,
                    Section::Opening,
                    "Rule Record saved. New windows use the accepted preferences.",
                );
            }
        }
        Err(why) => note(w, sh, &why),
    }
}

/// Why the draft cannot be saved over its Record now, tracked: the Record changed since the
/// draft started, or is gone.
fn stale(w: &mut World, sh: &Shared) -> Option<&'static str> {
    let ed = &sh.opening.editor;
    let Target::Rule(uid) = w.get(ed.target) else {
        return None;
    };
    let base = w.get(ed.base);
    w.with(sh.opening.rules, |rules| {
        match references::state(rules, &uid) {
            RuleState::Rule { revision, .. } if revision == base => None,
            RuleState::Rule { .. } => Some(STALE),
            RuleState::Invalid(_) | RuleState::Loading => Some(MISSING),
        }
    })
}

/// A new rule's name, or why it cannot be one.
fn name_of(edit: &RuleEdit) -> Result<String, String> {
    let name = edit.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err("Give the new rule a name of 1–160 characters.".into());
    }
    Ok(name.to_string())
}

/// The editor's state in words, tracked.
fn state(w: &mut World, sh: &Shared) -> Arc<str> {
    let ed = &sh.opening.editor;
    if w.get(ed.pending) {
        return Arc::from("Saving the rule Record…");
    }
    if let Some(why) = stale(w, sh) {
        return Arc::from(why);
    }
    let new = w.get(ed.target) == Target::New;
    let read = RuleEdit::of(&ed.kept.form.read(w)).and_then(|edit| {
        if new {
            name_of(&edit).map(|_| ())
        } else {
            Ok(())
        }
    });
    let said = w.get(ed.note);
    let unsaved = ed.kept.changed(w) || new;
    match read {
        _ if !said.is_empty() => said,
        Err(why) if unsaved => Arc::from(why),
        _ if unsaved => Arc::from("Changed: not saved yet"),
        _ => Arc::from("Saved"),
    }
}

/// "Save opening preferences".
fn save(w: &mut World, sh: &Shared) {
    let ed = &sh.opening.editor;
    if w.peek(ed.pending) == Some(true) {
        return;
    }
    if let Some(why) = w.untrack(|w| stale(w, sh)) {
        return note(w, sh, why);
    }
    let edit = match ed.kept.parse(w) {
        Ok(edit) => edit,
        Err(why) => return note(w, sh, &why),
    };
    let (uid, name) = match w.peek(ed.target) {
        Some(Target::New) => match name_of(&edit) {
            Ok(name) => (None, name),
            Err(why) => return note(w, sh, &why),
        },
        Some(Target::Rule(uid)) => (Some(uid), String::new()),
        _ => return,
    };
    let base = w.peek(ed.base).unwrap_or(0);
    w.set(ed.pending, true);
    note(w, sh, "");
    sh.send(
        w,
        Change::Opening(Ask::Save {
            uid,
            name,
            base,
            rule: edit.rule,
        }),
    );
}

/// "Reload saved Record": the draft starts again from what the Record holds now.
fn reload(w: &mut World, sh: &Shared) {
    let ed = &sh.opening.editor;
    if w.peek(ed.pending) == Some(true) {
        return;
    }
    let Some(Target::Rule(uid)) = w.peek(ed.target) else {
        return note(
            w,
            sh,
            "This is a new rule's draft: no Record has been created.",
        );
    };
    let found = w
        .peek(sh.opening.rules)
        .and_then(|rules| references::resolve(&rules, &uid).cloned());
    match found.map(|row| (row.title, row.state)) {
        Some((title, RuleState::Rule { revision, rule })) => {
            ed.kept.replace(
                w,
                RuleEdit {
                    name: title.to_string(),
                    rule,
                },
            );
            w.set(ed.base, revision);
        }
        Some((_, RuleState::Invalid(why))) => note(
            w,
            sh,
            &format!("The Record's opening rule does not read: {why}"),
        ),
        _ => {
            note(
                w,
                sh,
                "The Record is loading or unavailable. Your draft is kept.",
            );
            sh.send(w, Change::Opening(Ask::Refresh));
        }
    }
}

/// One condition slot: its property, the exact value it must have, and "Remove condition".
fn condition(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>, i: usize) -> NodeIdx {
    let col = look::column(w, parent, 2.0);
    let form = &sh.opening.editor.kept.form;
    let Some(&property) = form.flags.get(draft::PROPERTIES + i) else {
        return col;
    };
    let choices = sh.opening.choices;
    dropdown::dropdown(
        w,
        col,
        DropdownDef {
            name: &format!("Property of condition {}", i + 1),
            placeholder: "Choose a property",
        },
        move |w| w.with(choices, |c| c.properties.clone()),
        move |w| Some(usize::from(w.get(property))),
        move |w, index| w.set(property, u8::try_from(index).unwrap_or(0)),
    );
    ui::text(
        w,
        col,
        form,
        draft::VALUES + i,
        &format!("Exact matching value of condition {}", i + 1),
        320.0,
        4096,
    );
    let s = sh.clone();
    look::button(w, col, &format!("Remove condition {}", i + 1), move |w| {
        let form = &s.opening.editor.kept.form;
        let mut d = form.peek(w);
        if draft::remove_condition(&mut d, i) {
            form.load(w, &d);
            note(w, &s, "");
        } else {
            note(w, &s, "Keep at least one matching condition.");
        }
    });
    col
}

/// "Add condition": the next slot, on the application ID, with nothing to match yet.
fn add_condition(w: &mut World, sh: &Shared) {
    let form = &sh.opening.editor.kept.form;
    let n = draft::count(&form.peek(w));
    let (Some(&count), Some(&property), Some(&value)) = (
        form.flags.get(draft::COUNT),
        form.flags.get(draft::PROPERTIES + n),
        form.texts.get(draft::VALUES + n),
    ) else {
        return note(w, sh, "A rule can contain at most 32 conditions.");
    };
    if n >= MAX_CONDITIONS {
        return note(w, sh, "A rule can contain at most 32 conditions.");
    }
    let application = w.peek(sh.opening.choices).map_or(0, |c| c.application);
    w.set(property, application);
    w.set(value, String::new());
    w.set(count, u8::try_from(n + 1).unwrap_or(0));
    note(w, sh, "");
}

/// The editor's rows for `target`.
fn build(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>, target: &Target) {
    let ed = &sh.opening.editor;
    let form = &ed.kept.form;
    if *target == Target::Closed {
        return;
    }
    look::heading(w, parent, "Application opening rule");
    let (s, mut first) = (sh.clone(), true);
    w.effect(move |w| {
        let _ = s.opening.editor.kept.form.read(w);
        if !std::mem::take(&mut first) {
            note(w, &s, "");
        }
    });
    match target {
        Target::Closed => {}
        Target::New => {
            ui::text(
                w,
                parent,
                form,
                draft::NAME,
                "New rule name",
                320.0,
                MAX_NAME,
            );
        }
        Target::Rule(uid) => {
            let (rules, base, uid) = (sh.opening.rules, ed.base, uid.clone());
            look::value_label(
                w,
                parent,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                SMALL,
                INK,
                "Rule being edited",
                move |w| {
                    let revision = w.get(base);
                    w.with(rules, |r| {
                        Arc::from(format!(
                            "{} · {uid} · revision {revision}",
                            references::title(r, &uid)
                        ))
                    })
                },
            );
        }
    }
    look::label(w, parent, BODY, INK, "Match application metadata");
    ui::note(
        w,
        parent,
        "A condition holds when the property has exactly the value. A new window may only have a title and an application ID; other Record fields match when available. Metadata cannot grant activation, launch or protocol permissions.",
    );
    ui::flag(
        w,
        parent,
        form,
        draft::ENABLED,
        &["Rule enabled: No", "Rule enabled: Yes"],
    );
    ui::flag(
        w,
        parent,
        form,
        draft::MATCH_ALL,
        &["Match any condition", "Match all conditions"],
    );
    let list = look::column(w, parent, 6.0);
    if let Some(&count) = form.flags.get(draft::COUNT) {
        let s = sh.clone();
        look::keyed(
            w,
            list,
            move |w| (0..usize::from(w.get(count)).min(MAX_CONDITIONS)).collect::<Vec<usize>>(),
            move |w, p, i: &usize| condition(w, p, &s, *i),
        );
    }
    let s = sh.clone();
    look::button(w, parent, "Add condition", move |w| add_condition(w, &s));

    fields::preferences(w, parent, sh);

    let s = sh.clone();
    look::status(w, parent, "Status of the opening rule", move |w| {
        state(w, &s)
    });
    let actions = look::wrap_row(w, parent);
    let s = sh.clone();
    look::button(w, actions, "Save opening preferences", move |w| save(w, &s));
    let s = sh.clone();
    look::button(w, actions, "Reload saved Record", move |w| reload(w, &s));
    let s = sh.clone();
    look::button(w, actions, "Open Record", move |w| {
        match w.peek(s.opening.editor.target) {
            Some(Target::Rule(uid)) => s.send(w, Change::Opening(Ask::OpenRecord(uid))),
            _ => note(w, &s, "Save the new rule before opening its Record."),
        }
    });
    let s = sh.clone();
    look::button(w, actions, "Close rule editor", move |w| {
        let ed = &s.opening.editor;
        ed.kept.cancel(w);
        note(w, &s, "");
        w.set(ed.target, Target::Closed);
    });
}

/// Where the editor shows: its rows exist only while a rule is edited, and are built again only
/// when another rule takes the editor.
pub fn slot(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let slot = look::column(w, parent, 6.0);
    let (target, s) = (sh.opening.editor.target, sh.clone());
    w.effect(move |w| {
        let target = w.get(target);
        w.untrack(|w| build(w, slot, &s, &target));
    });
    slot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_rule_needs_a_name_of_its_own() {
        let mut edit = RuleEdit::default();
        assert!(name_of(&edit).is_err());
        edit.name = "  Terminals  ".into();
        assert_eq!(name_of(&edit), Ok("Terminals".to_string()));
        edit.name = "x".repeat(MAX_NAME + 1);
        assert!(name_of(&edit).is_err());
        edit.name = "two\nlines".into();
        assert!(name_of(&edit).is_err());
    }
}
