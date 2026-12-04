//! A draft reviewed against the changed file (parity SK81–SK90): the draft began from one set of
//! values, the user changed some, and meanwhile the accepted file changed others. What only one
//! side changed is merged; what both changed differently is a conflict the user settles, one
//! value per field. Continue makes the result the draft, now based on the active values, so Save
//! works again; nothing is applied by the review itself.
//!
//! The review is a part of the editor it belongs to, shown above its list while it is open
//! ([`section`]) — not a dialog over it: the draft stays in view and no keyboard is taken. One
//! [`ReviewState`] per editor; the shortcut editor ([`bindings`]) and the window layout
//! (`super::layout`) each describe their fields as a [`Session`].

use super::{EditorState, mark_affected, say};
use crate::keys::{Bindings, Chord, ModKey};
use crate::model::Model;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, ACCENT, BODY, INK, MUTED, SMALL};
use std::rc::Rc;
use std::sync::Arc;

pub const INTRO: &str = "Independent changes are merged. Choose a value for each conflict. Continue updates your draft; normal Save applies it. Cancel keeps your draft.";
pub const NO_CONFLICT: &str = "No conflicting fields. Continue keeps your independent edits and the accepted external changes.";
pub const CONTINUE: &str = "Continue with reviewed draft";
pub const UPDATE: &str = "Update comparison";
pub const CANCEL: &str = "Cancel review and keep draft";
pub const USE_MINE: &str = "Use my draft value";
pub const USE_FILE: &str = "Use file value";
pub const CHOOSE_ALL: &str = "Choose my draft or file value for every conflicting field.";
pub const STALE: &str =
    "The editor or active values changed. Your draft is kept; Update comparison before continuing.";
pub const UPDATED: &str = "Comparison updated. Review the new conflicts before continuing.";
pub const INHERIT: &str = "Inherit the registered default (no override)";
pub const BINDINGS_NAME: &str = "Review command bindings";
pub const BINDINGS_DONE: &str =
    "Review applied to the draft. Resolve any conflicting combinations, then Save all changes.";
pub const FINISH_CAPTURE: &str =
    "Validate or cancel the captured combination before reviewing this draft.";
/// The tallest the conflicts' list grows before it scrolls.
pub const LIST_MAX: f32 = 280.0;

/// The merge of one field: the value when at most one side changed it, or both changed it alike;
/// `None` when both changed it differently (SK82).
pub fn three_way<T: PartialEq + Clone>(base: &T, mine: &T, theirs: &T) -> Option<T> {
    if mine == theirs || theirs == base {
        Some(mine.clone())
    } else if mine == base {
        Some(theirs.clone())
    } else {
        None
    }
}

/// A field both sides changed differently, with each side's value as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub title: Arc<str>,
    pub mine: Arc<str>,
    pub theirs: Arc<str>,
}

/// Whether the comparison still stands: `false` once the draft or the active values moved.
pub type Fresh = Rc<dyn Fn(&mut World) -> bool>;
/// Makes the merged result the draft; `true` at place `i` takes the draft's value for conflict `i`.
pub type Apply = Rc<dyn Fn(&mut World, &[bool])>;
/// Compares again: the new review, or why there is none.
pub type Again = Rc<dyn Fn(&mut World) -> Result<Session, &'static str>>;

/// One comparison of a draft with the active values.
pub struct Session {
    /// "Review command bindings", "Review window layout".
    pub name: &'static str,
    pub conflicts: Vec<Conflict>,
    pub fresh: Fresh,
    pub apply: Apply,
    pub again: Again,
}

/// An editor's review, kept apart from its rows.
pub struct ReviewState {
    /// The open review.
    pub open: Signal<Option<Rc<Session>>>,
    /// The value chosen for each conflict (`true`: the draft's), in the session's order.
    pub choices: Signal<Vec<Option<bool>>>,
    pub message: Signal<Arc<str>>,
}

impl std::fmt::Debug for ReviewState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReviewState").finish_non_exhaustive()
    }
}

impl ReviewState {
    pub fn new(w: &mut World) -> ReviewState {
        ReviewState {
            open: w.signal(None),
            choices: w.signal(Vec::new()),
            message: w.signal(Arc::from("")),
        }
    }

    /// Whether a review is open (untracked).
    pub fn is_open(&self, w: &World) -> bool {
        w.peek(self.open).flatten().is_some()
    }

    /// Opens `session`, no value chosen yet.
    pub fn show(&self, w: &mut World, session: Session, message: &str) {
        w.set(self.choices, vec![None; session.conflicts.len()]);
        w.set(self.message, Arc::from(message));
        w.set_always(self.open, Some(Rc::new(session)));
    }

    /// Closes the review; the draft is as it was.
    pub fn close(&self, w: &mut World) {
        w.set_always(self.open, None);
        w.set(self.choices, Vec::new());
        w.set(self.message, Arc::from(""));
    }
}

/// The fields still without a choice.
fn unresolved(choices: &[Option<bool>]) -> usize {
    choices.iter().filter(|c| c.is_none()).count()
}

/// The review's status (SK85): the last message, then the count.
pub fn status_text(message: &str, unresolved: usize) -> String {
    let count =
        format!("{unresolved} unresolved fields. Active settings are unchanged by this review.");
    if message.is_empty() {
        count
    } else {
        format!("{message} {count}")
    }
}

/// The review's rows under `parent`, built while one is open and gone when it closes.
pub fn section(w: &mut World, parent: NodeIdx, state: &Rc<ReviewState>) {
    let holder = look::column(w, parent, 0.0);
    let state = state.clone();
    w.effect(move |w| {
        let Some(session) = w.get(state.open) else {
            return;
        };
        w.untrack(|w| build(w, holder, &state, &session));
    });
}

fn build(w: &mut World, holder: NodeIdx, state: &Rc<ReviewState>, session: &Rc<Session>) {
    let card = w.node(
        holder,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(8.0).gap(6.0),
        look::field_visual(),
    );
    w.semantics(
        card,
        Semantics {
            role: Role::Group,
            name: Some(session.name.into()),
            ..Default::default()
        },
    );
    look::label(w, card, BODY, INK, session.name);
    look::paragraph(w, card, SMALL, MUTED, INTRO);
    if session.conflicts.is_empty() {
        look::paragraph(w, card, SMALL, INK, NO_CONFLICT);
    } else {
        let mut sl = LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fit)
            .scroll_y();
        sl.max[1] = LIST_MAX;
        let scroll = w.node(card, NodeKind::Scroll, sl, Visual::NONE);
        let list = w.node(
            scroll,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fit)
                .gap(8.0),
            Visual::NONE,
        );
        w.semantics(
            list,
            Semantics {
                role: Role::List,
                name: Some("Conflicting fields".into()),
                ..Default::default()
            },
        );
        for (i, c) in session.conflicts.iter().enumerate() {
            conflict(w, list, state, i, c);
        }
    }
    let (message, choices) = (state.message, state.choices);
    look::status(w, card, "Review status", move |w| {
        let left = w.with(choices, |c| unresolved(c));
        status_text(&w.get(message), left).into()
    });
    let row = look::row(w, card, 8.0);
    let (st, se) = (state.clone(), session.clone());
    let go = look::button(w, row, CONTINUE, move |w| {
        let chosen = w.peek(st.choices).unwrap_or_default();
        let Some(chosen) = chosen.into_iter().collect::<Option<Vec<bool>>>() else {
            return w.set(st.message, Arc::from(CHOOSE_ALL));
        };
        if chosen.len() != se.conflicts.len() || !(se.fresh)(w) {
            return w.set(st.message, Arc::from(STALE));
        }
        (se.apply)(w, &chosen);
        st.close(w);
    });
    let (st, se) = (state.clone(), session.clone());
    look::button(w, row, UPDATE, move |w| match (se.again)(w) {
        Ok(next) => st.show(w, next, UPDATED),
        Err(why) => w.set(st.message, Arc::from(why)),
    });
    let st = state.clone();
    let cancel = look::button(w, row, CANCEL, move |w| st.close(w));
    let updated = w.peek(state.message).is_some_and(|m| &*m == UPDATED);
    w.set_focus(Some(if updated { go } else { cancel }));
}

/// One conflict (SK83): its title, each side's value with the button that takes it, and which is
/// chosen.
fn conflict(w: &mut World, list: NodeIdx, state: &Rc<ReviewState>, i: usize, c: &Conflict) {
    let block = w.node(
        list,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    w.semantics(
        block,
        Semantics {
            role: Role::ListItem,
            name: Some(c.title.clone()),
            ..Default::default()
        },
    );
    w.label(
        block,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(BODY, INK),
        &c.title,
    );
    for (mine, heading, value, caption) in [
        (true, "My draft", &c.mine, USE_MINE),
        (false, "Accepted file value", &c.theirs, USE_FILE),
    ] {
        w.label(
            block,
            LayoutStyle::default(),
            look::text(SMALL, MUTED),
            heading,
        );
        let shown = w.label(
            block,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(SMALL, INK),
            value,
        );
        w.semantics(
            shown,
            Semantics {
                role: Role::Label,
                name: Some(format!("{heading} of {}: {value}", c.title).into()),
                ..Default::default()
            },
        );
        let button = w.label(
            block,
            LayoutStyle::default().pad(4.0),
            look::text(BODY, ACCENT),
            caption,
        );
        let st = state.clone();
        look::make_button(
            w,
            button,
            Some(format!("{caption} for {}", c.title).into()),
            move |w| {
                let mut chosen = w.peek(st.choices).unwrap_or_default();
                if let Some(slot) = chosen.get_mut(i) {
                    *slot = Some(mine);
                }
                w.set(st.choices, chosen);
                let said = if mine {
                    format!("Field {} uses your draft.", i + 1)
                } else {
                    format!("Field {} uses the accepted file value.", i + 1)
                };
                w.set(st.message, Arc::from(said));
            },
        );
    }
    let choices = state.choices;
    let chosen = w.bound_label(
        block,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(SMALL, MUTED),
        move |w| {
            Arc::from(match w.with(choices, |c| c.get(i).copied().flatten()) {
                None => "Choose a value",
                Some(true) => "Selected: my draft value",
                Some(false) => "Selected: accepted file value",
            })
        },
    );
    w.semantics(
        chosen,
        Semantics {
            role: Role::Label,
            name: Some(format!("Choice for {}", c.title).into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
}

/// A command's entry as the file writes it (SK83): no entry follows the default, an explicit
/// Unbound is `null`, a combination is its text.
pub fn written(entry: Option<&Option<Chord>>) -> Arc<str> {
    match entry {
        None => Arc::from(INHERIT),
        Some(None) => Arc::from("null"),
        Some(Some(chord)) => format!("\"{}\"", chord.text()).into(),
    }
}

fn mod_written(mk: ModKey) -> Arc<str> {
    Arc::from(match mk {
        ModKey::Super => "\"super\"",
        ModKey::Alt => "\"alt\"",
    })
}

/// A field of the bindings that both sides changed differently.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Field {
    Mod,
    Command(Arc<str>),
}

/// The bindings merged from `base` (what the draft began from), `mine` (the draft) and `theirs`
/// (the active ones): what merges by itself, and the fields that conflict with their titles
/// (`names` gives a command's name).
fn merge(
    base: &Bindings,
    mine: &Bindings,
    theirs: &Bindings,
    names: impl Fn(&str) -> Arc<str>,
) -> (Bindings, Vec<(Field, Conflict)>) {
    let mut merged = Bindings::default();
    let mut conflicts = Vec::new();
    match three_way(&base.mod_key, &mine.mod_key, &theirs.mod_key) {
        Some(mk) => merged.mod_key = mk,
        None => {
            merged.mod_key = mine.mod_key;
            conflicts.push((
                Field::Mod,
                Conflict {
                    title: Arc::from("mod key"),
                    mine: mod_written(mine.mod_key),
                    theirs: mod_written(theirs.mod_key),
                },
            ));
        }
    }
    let ids: std::collections::BTreeSet<&Arc<str>> = base
        .set
        .keys()
        .chain(mine.set.keys())
        .chain(theirs.set.keys())
        .collect();
    for id in ids {
        let (b, m, t) = (base.set.get(id), mine.set.get(id), theirs.set.get(id));
        match three_way(&b, &m, &t) {
            Some(Some(entry)) => {
                merged.set.insert(id.clone(), entry.clone());
            }
            Some(None) => {}
            None => conflicts.push((
                Field::Command(id.clone()),
                Conflict {
                    title: names(id),
                    mine: written(m),
                    theirs: written(t),
                },
            )),
        }
    }
    (merged, conflicts)
}

/// The review of the shortcut editor's draft against the active bindings, or why it cannot open
/// (SK41).
fn bindings_session(
    w: &mut World,
    st: &Rc<EditorState>,
    m: &Rc<Model>,
) -> Result<Session, &'static str> {
    if w.peek(st.capturing).flatten().is_some() {
        return Err(FINISH_CAPTURE);
    }
    let base = w.peek(st.base).unwrap_or_default();
    let mine = w.peek(st.draft).unwrap_or_default();
    let theirs = w.peek(m.bindings).unwrap_or_default();
    let cmds = w.peek(m.command_table).unwrap_or_default();
    let (merged, fields) = merge(&base, &mine, &theirs, |id| {
        cmds.iter()
            .find(|c| &*c.id == id)
            .map_or_else(|| Arc::from(id), |c| c.name.clone())
    });
    let (fields, conflicts): (Vec<Field>, Vec<Conflict>) = fields.into_iter().unzip();
    let (s, md, draft, active) = (st.clone(), m.clone(), mine.clone(), theirs.clone());
    let fresh: Fresh = Rc::new(move |w: &mut World| {
        w.peek(s.draft).as_ref() == Some(&draft) && w.peek(md.bindings).as_ref() == Some(&active)
    });
    let (s, md) = (st.clone(), m.clone());
    let apply: Apply = Rc::new(move |w: &mut World, chosen: &[bool]| {
        let mut result = merged.clone();
        for (field, &use_mine) in fields.iter().zip(chosen) {
            let from = if use_mine { &mine } else { &theirs };
            match field {
                Field::Mod => result.mod_key = from.mod_key,
                Field::Command(id) => match from.set.get(id) {
                    Some(entry) => {
                        result.set.insert(id.clone(), entry.clone());
                    }
                    None => {
                        result.set.remove(id);
                    }
                },
            }
        }
        w.set(s.draft, result);
        w.set(s.base, theirs.clone());
        let cmds = w.peek(md.command_table).unwrap_or_default();
        mark_affected(w, &s, &cmds);
        say(w, &s, BINDINGS_DONE);
    });
    let (s, md) = (st.clone(), m.clone());
    let again: Again = Rc::new(move |w: &mut World| bindings_session(w, &s, &md));
    Ok(Session {
        name: BINDINGS_NAME,
        conflicts,
        fresh,
        apply,
        again,
    })
}

/// "Review draft against file" of the shortcut editor (SK62): opens the review, or says in the
/// editor's status why it cannot.
pub fn bindings(w: &mut World, st: &Rc<EditorState>, m: &Rc<Model>) {
    match bindings_session(w, st, m) {
        Ok(session) => st.review.show(w, session, ""),
        Err(why) => say(w, st, why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::m as bits;

    fn with(entries: &[(&str, Option<&str>)]) -> Bindings {
        let mut b = Bindings::default();
        for (id, chord) in entries {
            b.set.insert(
                Arc::from(*id),
                chord.map(|c| {
                    crate::keys::parse(c)
                        .expect("a combination")
                        .expect("bound")
                }),
            );
        }
        b
    }

    #[test]
    fn one_side_changes_merge_and_both_sides_conflict() {
        assert_eq!(three_way(&1, &2, &1), Some(2), "only the draft changed");
        assert_eq!(three_way(&1, &1, &3), Some(3), "only the file changed");
        assert_eq!(three_way(&1, &2, &2), Some(2), "both alike");
        assert_eq!(three_way(&1, &2, &3), None);
    }

    #[test]
    fn independent_bindings_merge_and_an_unbound_differs_from_no_entry() {
        let base = with(&[("focus.left", Some("Mod+H"))]);
        let mut mine = with(&[("focus.left", Some("Mod+J")), ("focus.right", None)]);
        mine.mod_key = ModKey::Alt;
        let theirs = with(&[("focus.left", Some("Mod+K")), ("focus.up", Some("Mod+U"))]);
        let (merged, conflicts) = merge(&base, &mine, &theirs, |id| Arc::from(id));
        assert_eq!(merged.mod_key, ModKey::Alt, "only the draft changed Mod");
        assert_eq!(
            merged.set.get("focus.right"),
            Some(&None),
            "the draft's explicit Unbound is kept"
        );
        assert_eq!(
            merged
                .set
                .get("focus.up")
                .and_then(|c| c.as_ref())
                .map(Chord::text)
                .as_deref(),
            Some("Mod+U"),
            "the file's new entry is taken"
        );
        assert!(
            !merged.set.contains_key("focus.left"),
            "a conflict waits for its choice"
        );
        let [(field, conflict)] = &conflicts[..] else {
            panic!("one conflict: {conflicts:?}")
        };
        assert_eq!(*field, Field::Command(Arc::from("focus.left")));
        assert_eq!(
            (&*conflict.mine, &*conflict.theirs),
            ("\"Mod+J\"", "\"Mod+K\"")
        );
        let (_, conflicts) = merge(
            &with(&[("a", Some("Mod+A"))]),
            &with(&[]),
            &with(&[("a", None)]),
            |id| Arc::from(id),
        );
        assert_eq!(
            (&*conflicts[0].1.mine, &*conflicts[0].1.theirs),
            (INHERIT, "null")
        );
        assert_eq!(
            &*written(Some(&Some(Chord::new(bits::MOD, "F2")))),
            "\"Mod+F2\""
        );
    }

    #[test]
    fn the_status_counts_what_is_left() {
        assert_eq!(unresolved(&[None, Some(true), None]), 2);
        assert_eq!(
            status_text("", 2),
            "2 unresolved fields. Active settings are unchanged by this review."
        );
        assert!(
            status_text("Field 1 uses your draft.", 1)
                .starts_with("Field 1 uses your draft. 1 unresolved")
        );
    }
}
