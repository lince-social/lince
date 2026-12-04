//! "Application opening rules": the Records that decide where a new program window opens (its
//! workspace, its output, its size, floating or maximised), in the order they are asked — the
//! first enabled rule that matches decides — and each rule's editor.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`model`] | a rule, a rule Record's row, and what the list and the editor ask of the Program |
//! | [`references`] | the Records the order names, found among the rule Records read |
//! | [`rows`] | a rule's row: Edit, Open Record, Enable, Earlier, Later, Remove |
//! | [`matched`] | which rule matches the selected application, and what it asks |
//! | [`editor`] | a rule's editor: its conditions, enabling, saving, its state in words |
//! | [`draft`] | the rule being edited, kept apart from the editor's rows |
//! | [`fields`] | the rule's initial workspace, output, width, height, floating, maximised, focus |
//!
//! The order is a draft until "Save rule order": the saved order while the user has not changed
//! it. A rule's enabled state and its contents are the Record's and are stored at once, each at
//! the Record's next revision. Nothing is read or stored here: the Program holds the rule
//! Records, the interface document that names their order, and the product's checks.

pub mod draft;
pub mod editor;
pub mod fields;
pub mod matched;
pub mod model;
pub mod references;
pub mod rows;

use crate::model::{Change, Draft, Section};
use crate::state::{Form, Kept, Shared};
use crate::ui;
use draft::RuleEdit;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, INK};
use model::{Ask, Choices, MAX_RULES, Matched, RuleState, Rules};
use std::rc::Rc;
use std::sync::Arc;

/// Which rule the editor edits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Target {
    /// The editor does not show.
    #[default]
    Closed,
    /// A rule that has no Record yet.
    New,
    /// The rule of this Record.
    Rule(Arc<str>),
}

/// What the editor keeps apart from its rows.
pub struct Editor {
    pub target: Signal<Target>,
    /// The revision the draft started from (0: a new rule): the rule is stored at the next one.
    pub base: Signal<u64>,
    pub kept: Rc<Kept<RuleEdit>>,
    /// A save was asked and not answered yet.
    pub pending: Signal<bool>,
    /// What the last action or the Program's answer said.
    pub note: Signal<Arc<str>>,
}

/// What the list and the editor keep apart from their rows.
pub struct State {
    /// The rule Records as the Program last read them.
    pub rules: Signal<Rules>,
    /// The order being edited, as uids: the saved order until the user changes it.
    pub order: Signal<Vec<Arc<str>>>,
    pub choices: Signal<Choices>,
    /// What the rules decide for the selected program windows; none until the Program answers,
    /// or where no program window can be asked about.
    pub matched: Signal<Option<Vec<Matched>>>,
    /// The "Existing opening-rule Record UID" field.
    pub adding: Form,
    pub editor: Editor,
}

impl State {
    /// Made in Content's root scope: it outlives every page.
    pub fn new(w: &mut World) -> State {
        let kept = Kept::new(w, RuleEdit::default());
        let root = w.rt.root();
        w.within(root, |w| {
            let empty: Arc<str> = Arc::from("");
            State {
                rules: w.signal(Rules::default()),
                order: w.signal(Vec::new()),
                choices: w.signal(Choices::default()),
                matched: w.signal(None),
                adding: Form::new(
                    w,
                    &Draft {
                        texts: vec![String::new()],
                        flags: Vec::new(),
                    },
                ),
                editor: Editor {
                    target: w.signal(Target::Closed),
                    base: w.signal(0u64),
                    kept,
                    pending: w.signal(false),
                    note: w.signal(empty),
                },
            }
        })
    }
}

/// The Program's newest rule Records. The order's draft follows the saved order unless the user
/// changed it, and the editor follows its rule unless its draft was changed.
pub fn load(w: &mut World, sh: &Rc<Shared>, rules: Rules) {
    let st = &sh.opening;
    let old = w.peek(st.rules).map(|r| r.order()).unwrap_or_default();
    if w.peek(st.order).is_none_or(|draft| draft == old) {
        w.set(st.order, rules.order());
    }
    editor::follow(w, sh, &rules);
    w.set(st.rules, rules);
}

fn say(w: &mut World, sh: &Shared, text: &str) {
    sh.say(w, Section::Opening, text);
}

/// "Add existing rule": the rule Record with the typed uid joins the end of the draft.
fn add(w: &mut World, sh: &Shared, uid: &str) {
    let st = &sh.opening;
    let uid = uid.trim();
    let mut order = w.peek(st.order).unwrap_or_default();
    let known = w
        .peek(st.rules)
        .is_some_and(|rules| references::resolve(&rules, uid).is_some());
    if uid.is_empty() {
        say(w, sh, "Type the UID of an existing opening-rule Record.");
    } else if order.iter().any(|current| &**current == uid) {
        say(w, sh, "This rule is already in the list.");
    } else if order.len() >= MAX_RULES {
        say(w, sh, "The ordered list already contains 256 rules.");
    } else if !known {
        say(
            w,
            sh,
            "No opening-rule Record has this UID. Refresh rule Records if it was just made.",
        );
    } else {
        order.push(Arc::from(uid));
        w.set(st.order, order);
        st.adding.load(
            w,
            &Draft {
                texts: vec![String::new()],
                flags: Vec::new(),
            },
        );
        say(
            w,
            sh,
            "Rule added to this draft. Save rule order to activate the list.",
        );
    }
}

/// A rule one place earlier or later in the draft.
pub(crate) fn move_rule(w: &mut World, sh: &Shared, uid: &str, later: bool) {
    let mut order = w.peek(sh.opening.order).unwrap_or_default();
    let Some(at) = order.iter().position(|current| &**current == uid) else {
        return;
    };
    let to = if later {
        at.checked_add(1)
    } else {
        at.checked_sub(1)
    };
    if let Some(to) = to.filter(|to| *to < order.len()) {
        order.swap(at, to);
        w.set(sh.opening.order, order);
    }
}

/// A rule out of the draft; its Record stays.
pub(crate) fn remove(w: &mut World, sh: &Shared, uid: &str) {
    let mut order = w.peek(sh.opening.order).unwrap_or_default();
    order.retain(|current| &**current != uid);
    w.set(sh.opening.order, order);
}

/// Why the draft cannot be saved as the order, tracked: a rule that does not read, a Record not
/// loaded.
fn problem(w: &mut World, sh: &Shared) -> Option<String> {
    let order = w.get(sh.opening.order);
    w.with(sh.opening.rules, |rules| {
        order.iter().find_map(
            |uid| match references::resolve(rules, uid).map(|row| &row.state) {
                Some(RuleState::Rule { .. }) => None,
                Some(RuleState::Invalid(why)) => Some(format!("Rule {uid}: {why}")),
                Some(RuleState::Loading) | None => {
                    Some("Wait for all rule Records to load before saving their order.".to_string())
                }
            },
        )
    })
}

/// "Save rule order": the draft, once every rule in it reads.
fn save_order(w: &mut World, sh: &Shared) {
    let order = w.peek(sh.opening.order).unwrap_or_default();
    if let Some(why) = w.untrack(|w| problem(w, sh)) {
        return say(w, sh, &why);
    }
    if order.len() > MAX_RULES {
        return say(w, sh, "The ordered list holds at most 256 rules.");
    }
    say(w, sh, "Saving the rule order…");
    sh.send(w, Change::Opening(Ask::SaveOrder(order)));
}

/// The section: what is saved now, and under "Edit opening rules" the selected application's
/// rule, the list with its order, and the editor of the rule being edited.
pub fn section(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let rules = sh.opening.rules;
    let summary = move |w: &mut World| {
        w.with(rules, |r| {
            let enabled = r.listed.iter().filter(|row| row.state.enabled()).count();
            Arc::from(match r.listed.len() {
                0 => "No opening rule is listed: a new window opens at its saved or normal place."
                    .to_string(),
                1 => format!("{enabled} of 1 listed rule enabled."),
                n => format!("{enabled} of {n} listed rules enabled."),
            })
        })
    };
    let s = sh.clone();
    ui::section(w, parent, sh, Section::Opening, summary, move |w, body| {
        ui::note(
            w,
            body,
            "The first enabled matching rule supplies a new window's initial preferences. Existing windows keep their placement until you explicitly Reapply. Unspecified fields inherit.",
        );
        s.send(w, Change::Opening(Ask::Choices));
        matched::block(w, body, &s);
        let open = s.clone();
        look::button(w, body, "New opening rule", move |w| {
            editor::open_new(w, &open, None)
        });

        ui::text(
            w,
            body,
            &s.opening.adding,
            0,
            "Existing opening-rule Record UID",
            320.0,
            128,
        );
        let adding = s.clone();
        look::button(w, body, "Add existing rule", move |w| {
            let uid = adding.opening.adding.peek(w).text(0).to_string();
            add(w, &adding, &uid);
        });
        let unlisted = look::column(w, body, 2.0);
        let (listed, built) = (s.clone(), s.clone());
        look::keyed(
            w,
            unlisted,
            move |w| {
                let order = w.get(listed.opening.order);
                w.with(listed.opening.rules, |r| references::addable(r, &order))
            },
            move |w, p, key: &(Arc<str>, Arc<str>)| {
                let (send, uid) = (built.clone(), key.0.clone());
                ui::button(
                    w,
                    p,
                    &format!("Add “{}” to the list", key.1),
                    &format!("Add rule {} to the list", key.1),
                    move |w| add(w, &send, &uid),
                )
            },
        );

        let list = look::column(w, body, 6.0);
        let (listed, built) = (s.clone(), s.clone());
        look::keyed(
            w,
            list,
            move |w| {
                let order = w.get(listed.opening.order);
                w.with(listed.opening.rules, |r| {
                    order
                        .iter()
                        .map(|uid| (uid.clone(), references::title(r, uid)))
                        .collect::<Vec<_>>()
                })
            },
            move |w, p, key: &(Arc<str>, Arc<str>)| rows::row(w, p, &built, key),
        );

        let state = s.clone();
        look::value_label(
            w,
            body,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::BODY,
            INK,
            "State of rule order",
            move |w| {
                let saved = w.with(state.opening.rules, Rules::order);
                let changed = w.get(state.opening.order) != saved;
                Arc::from(match (changed, problem(w, &state)) {
                    (_, Some(why)) => why,
                    (true, None) => "Changed: not saved yet".to_string(),
                    (false, None) => "Saved".to_string(),
                })
            },
        );
        let actions = look::wrap_row(w, body);
        let save = s.clone();
        look::button(w, actions, "Save rule order", move |w| save_order(w, &save));
        let cancel = s.clone();
        look::button(w, actions, "Cancel order changes", move |w| {
            let saved = w
                .peek(cancel.opening.rules)
                .map(|r| r.order())
                .unwrap_or_default();
            w.set(cancel.opening.order, saved);
            say(w, &cancel, "Draft discarded.");
        });
        let refresh = s.clone();
        look::button(w, actions, "Refresh rule Records", move |w| {
            refresh.send(w, Change::Opening(Ask::Refresh))
        });
        let reload = s.clone();
        look::button(w, actions, "Reload active rule order", move |w| {
            let saved = w
                .peek(reload.opening.rules)
                .map(|r| r.order())
                .unwrap_or_default();
            w.set(reload.opening.order, saved);
            reload.send(w, Change::Opening(Ask::ReloadOrder));
        });

        editor::slot(w, body, &s);
    })
}
