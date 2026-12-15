//! Suggestions for a rule's field (K36–K44): while a Condition, Threshold or Consequence editor
//! has the keyboard, a list under it follows the text before the caret — shared fields to link
//! ("Link · {source}"), then elements of the rule language, then Transfer readings and templates.
//!
//! The list is a question the Cell answers ([`SUGGEST`], K36 changed): a newer text asks again and
//! the older answer is dropped. Up and Down move the highlight, Enter applies it, Escape hides the
//! list until the text or the focus changes; pressing an entry applies it and the keyboard stays
//! in the field (K43). An element is inserted at the caret; a link makes the field a shared one
//! (K44): it shows the linked text and is saved as a reference while that text stays.

use super::{Kept as Castle, LinkOf};
use crate::actions::Link;
use crate::form::{self, Asked, Latest};
use crate::runs::Ask;
use lince_content::bus::RecordId;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::{ItemId, Mods, PopupSide, layer};
use lince_content::world::{Builder, World};
use lince_controls::look::{self, INK};
use lince_controls::popup::{self, PopupDef};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The question: the form is `{"kind": 0 | 1 | 2, "text": the field's text before the caret}`
/// (condition, threshold, consequence); the answer is `{"entries": [{"label", "text"}, …]}`, an
/// entry that links a shared field also carrying `"link": [uid, revision]` (its `text` is then the
/// shared field's whole text). At most 12 links, 16 elements and 16 Transfer entries (K37–K41).
pub const SUGGEST: &str = "karma.suggest";

/// The list's box (K36: at least 180 px wide, at most 220 px tall).
const SIZE: [f32; 2] = [360.0, 220.0];

/// One suggestion.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub label: Arc<str>,
    pub text: Arc<str>,
    pub link: Option<Link>,
}

/// The entries of an answer.
pub fn entries(answer: &serde_json::Value) -> Vec<Entry> {
    form::jlist(answer, "entries")
        .iter()
        .filter_map(|e| {
            let text: Arc<str> = e.get("text")?.as_str()?.into();
            let link = e.get("link").and_then(|l| {
                Some(Link {
                    uid: l.get(0)?.as_str()?.into(),
                    revision: l.get(1)?.as_i64()?,
                })
            });
            Some(Entry {
                label: e
                    .get("label")
                    .and_then(|l| l.as_str())
                    .map_or_else(|| text.clone(), Arc::from),
                text,
                link,
            })
        })
        .collect()
}

/// Where an editor's text goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Target {
    /// Field `0..3` of the rule being created.
    New(usize),
    /// Field `0..3` of an open edit.
    Edit(RecordId, usize),
}

struct Shown {
    field: NodeIdx,
    kind: usize,
    target: Target,
    /// The text before the caret the list was asked for.
    asked: Arc<str>,
    popup: Option<ItemId>,
}

/// The castle's suggestion state: one list at a time.
pub(super) struct Kept {
    ask: Latest,
    entries: Signal<Rc<Vec<Entry>>>,
    highlight: Signal<u32>,
    shown: RefCell<Option<Shown>>,
    /// The field and text Escape (or a taken entry) hid the list for.
    dismissed: RefCell<Option<(NodeIdx, Arc<str>)>>,
}

impl Kept {
    pub(super) fn new(w: &mut World) -> Kept {
        Kept {
            ask: Latest::new(w),
            entries: w.signal(Rc::new(Vec::new())),
            highlight: w.signal(0),
            shown: RefCell::new(None),
            dismissed: RefCell::new(None),
        }
    }
}

/// An element put in at the end of `text` (K44): a partly typed token is completed; a threshold is
/// replaced whole.
pub fn insert_element(text: &str, element: &str, kind: usize) -> String {
    if kind == 1 {
        return element.into();
    }
    let start = text
        .rfind(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '*' | '/' | '+' | '=' | ','))
        .map_or(0, |at| {
            at + text[at..].chars().next().map_or(1, char::len_utf8)
        });
    let tail = &text[start..];
    if !tail.is_empty() && element.to_lowercase().contains(&tail.to_lowercase()) {
        format!("{}{element}", &text[..start])
    } else if text.is_empty() || text.ends_with(['(', ' ']) {
        format!("{text}{element}")
    } else {
        format!("{text} {element}")
    }
}

/// An element put in at `selection` of `text` (K44): a selection is replaced; inside an open
/// `extension(` the call is replaced; inside an open `freq(` only the name is completed. The new
/// text and where the caret goes.
pub fn insert_at(
    text: &str,
    selection: std::ops::Range<usize>,
    element: &str,
    kind: usize,
) -> (String, usize) {
    if kind == 1 {
        return (element.into(), element.len());
    }
    let (Some(before), Some(after)) = (text.get(..selection.start), text.get(selection.end..))
    else {
        return (text.into(), text.len());
    };
    if !selection.is_empty() {
        return (
            format!("{before}{element}{after}"),
            before.len() + element.len(),
        );
    }
    if element.starts_with("extension(")
        && let Some((prefix, tail)) = before.rsplit_once("extension(")
        && !tail.contains(')')
    {
        let after = after.strip_prefix(')').unwrap_or(after);
        return (
            format!("{prefix}{element}{after}"),
            prefix.len() + element.len(),
        );
    }
    let mut element = element.to_owned();
    if element.starts_with("freq(")
        && before
            .rsplit_once("freq(")
            .is_some_and(|(_, tail)| !tail.contains(['(', ')']))
    {
        element = element
            .trim_start_matches("freq(")
            .trim_end_matches(')')
            .into();
        if !after.starts_with(')') {
            element.push(')');
        }
    }
    let head = insert_element(before, &element, kind);
    let caret = head.len();
    (format!("{head}{after}"), caret)
}

/// Gives editor `field` its suggestions: `kind` is 0, 1 or 2 (condition, threshold, consequence).
pub(super) fn attach(w: &mut World, k: &Rc<Castle>, field: NodeIdx, kind: usize, target: Target) {
    k.fields.borrow_mut().push((field,target));
    let cleanup=k.clone();
    w.on_cleanup(move|_|cleanup.fields.borrow_mut().retain(|(node,_)|*node!=field));
    let k1 = k.clone();
    w.effect(move |w| {
        let focused = w.focus_tracked() == Some(field);
        let value = w.field_value(field);
        let k = k1.clone();
        w.untrack(|w| match value {
            Some((text, caret)) if focused => follow(w, &k, field, kind, target, &text, caret),
            _ => close(w, &k, Some(field)),
        });
    });
    let k2 = k.clone();
    w.rows.handlers.entry(field).or_default().key_mods =
        Some(Rc::new(move |w: &mut World, _n, ks, mods, _repeat| {
            key(w, &k2, field, ks, mods)
        }));
    let k3 = k.clone();
    w.on_cleanup(move |w| close(w, &k3, Some(field)));
}

/// The text or the caret changed in the focused editor: its list is asked for again.
fn follow(
    w: &mut World,
    k: &Rc<Castle>,
    field: NodeIdx,
    kind: usize,
    target: Target,
    text: &Arc<str>,
    caret: usize,
) {
    let s = &k.suggest;
    if s.dismissed
        .borrow()
        .as_ref()
        .is_some_and(|(f, t)| *f == field && t == text)
    {
        return;
    }
    s.dismissed.borrow_mut().take();
    let before: Arc<str> = text.get(..caret).unwrap_or(text).into();
    if s.shown
        .borrow()
        .as_ref()
        .is_some_and(|x| x.field == field && x.asked == before)
    {
        return;
    }
    let popup = match s.shown.borrow_mut().take() {
        Some(old) if old.field == field => old.popup,
        Some(old) => {
            if let Some(p) = old.popup {
                popup::close(w, p);
            }
            None
        }
        None => None,
    };
    *s.shown.borrow_mut() = Some(Shown {
        field,
        kind,
        target,
        asked: before.clone(),
        popup,
    });
    let item = w.rows.item[field as usize];
    let id = s.ask.ask(
        w,
        item,
        None,
        Ask::new(SUGGEST, json!({ "kind": kind, "text": &*before })),
    );
    let k = k.clone();
    w.on_run_end(id, move |w, state| {
        if !k.suggest.ask.alive(w) || k.suggest.ask.id(w) != Some(id) {
            return;
        }
        let found = form::with_asked(Some(state), |a| match a {
            Asked::Answer(v) => entries(v),
            _ => Vec::new(),
        });
        answered(w, &k, field, found);
    });
}

/// The Cell's answer for `field`: the list shows it, or goes when there is nothing to offer.
fn answered(w: &mut World, k: &Rc<Castle>, field: NodeIdx, found: Vec<Entry>) {
    let s = &k.suggest;
    if !s.shown.borrow().as_ref().is_some_and(|x| x.field == field) {
        return;
    }
    let none = found.is_empty();
    w.set(s.entries, Rc::new(found));
    w.set(s.highlight, 0);
    let open = s.shown.borrow().as_ref().and_then(|x| x.popup);
    match (none, open) {
        (true, Some(p)) => {
            if let Some(x) = s.shown.borrow_mut().as_mut() {
                x.popup = None;
            }
            popup::close(w, p);
        }
        (false, None) if w.rows.is_live(field) => {
            let p = open_list(w, k, field);
            if let Some(x) = s.shown.borrow_mut().as_mut() {
                x.popup = p;
            }
        }
        _ => {}
    }
}

/// The list under the editor: one button per entry, the highlighted one marked.
fn open_list(w: &mut World, k: &Rc<Castle>, field: NodeIdx) -> Option<ItemId> {
    let k1 = k.clone();
    let build: Builder = Rc::new(move |w: &mut World, _item, root| {
        let col = w.node(
            root,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(4.0)
                .gap(1.0)
                .scroll_y(),
            look::floating_visual(),
        );
        w.semantics(
            col,
            Semantics {
                role: Role::List,
                name: Some("Suggestions".into()),
                ..Default::default()
            },
        );
        let k = k1.clone();
        w.effect(move |w| {
            let list = w.get(k.suggest.entries);
            let at = w.get(k.suggest.highlight) as usize;
            let k = k.clone();
            w.untrack(|w| {
                for (i, e) in list.iter().enumerate() {
                    let fill = if i == at {
                        Visual {
                            fill: look::SELECTED,
                            radius: 3.0,
                            ..Visual::NONE
                        }
                    } else {
                        Visual::NONE
                    };
                    let b = w.node(
                        col,
                        NodeKind::Box,
                        LayoutStyle::row().w(Sizing::Fill(1.0)).pad(3.0).clip(),
                        fill,
                    );
                    w.label(
                        b,
                        LayoutStyle::default(),
                        look::text(look::SMALL, INK),
                        &e.label,
                    );
                    let k2 = k.clone();
                    look::make_button(w, b, Some(e.label.clone()), move |w| apply(w, &k2, i));
                    w.rows.handlers.entry(b).or_default().focusable = false;
                    w.semantics(
                        b,
                        Semantics {
                            role: Role::Button,
                            name: Some(e.label.clone()),
                            selected: Some(i == at),
                            ..Default::default()
                        },
                    );
                }
            });
        });
    });
    let k2 = k.clone();
    let on_close: popup::OnClose = Rc::new(move |_w: &mut World| {
        if let Some(x) = k2.suggest.shown.borrow_mut().as_mut() {
            x.popup = None;
        }
    });
    popup::open(
        w,
        field,
        PopupDef {
            title: "Suggestions".into(),
            size: SIZE,
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        Some(on_close),
    )
}

/// Hides the list of `field` (`None`: whichever shows) and forgets its question.
pub(super) fn close(w: &mut World, k: &Rc<Castle>, field: Option<NodeIdx>) {
    let s = &k.suggest;
    if !s
        .shown
        .borrow()
        .as_ref()
        .is_some_and(|x| field.is_none_or(|f| f == x.field))
    {
        return;
    }
    let Some(x) = s.shown.borrow_mut().take() else {
        return;
    };
    if s.ask.alive(w) {
        s.ask.clear(w);
    }
    if let Some(p) = x.popup {
        popup::close(w, p);
    }
}

/// Escape, or an entry taken: the list stays hidden until the text or the focus changes (K43).
fn dismiss(w: &mut World, k: &Rc<Castle>, field: NodeIdx) {
    let text: Arc<str> = w.field_text(field).map(Arc::from).unwrap_or_default();
    close(w, k, Some(field));
    *k.suggest.dismissed.borrow_mut() = Some((field, text));
}

/// Keys in an editor before its own editing (K34, K43): they act on the list only.
fn key(w: &mut World, k: &Rc<Castle>, field: NodeIdx, ks: u32, mods: Mods) -> bool {
    let s = &k.suggest;
    let open = s
        .shown
        .borrow()
        .as_ref()
        .is_some_and(|x| x.field == field && x.popup.is_some());
    if !open
        || mods.has(Mods::CTRL)
        || mods.has(Mods::ALT)
        || mods.has(Mods::SUPER)
        || mods.has(Mods::SHIFT)
    {
        return false;
    }
    if w.fields.get(&field).is_some_and(|f| f.field.is_composing()) {
        return false;
    }
    let count = w.peek(s.entries).map_or(0, |e| e.len() as u32);
    let at = w.peek(s.highlight).unwrap_or(0);
    match ks {
        keysym::DOWN if count > 0 => {
            w.set(s.highlight, (at + 1) % count);
            true
        }
        keysym::UP if count > 0 => {
            w.set(s.highlight, (at + count - 1) % count);
            true
        }
        keysym::RETURN if count > 0 => {
            apply(w, k, at as usize);
            true
        }
        keysym::ESCAPE => {
            dismiss(w, k, field);
            true
        }
        _ => false,
    }
}

/// Applies entry `i` of the list (K44) and gives the keyboard back to the field.
fn apply(w: &mut World, k: &Rc<Castle>, i: usize) {
    let s = &k.suggest;
    let Some((field, kind, target)) = s
        .shown
        .borrow()
        .as_ref()
        .map(|x| (x.field, x.kind, x.target))
    else {
        return;
    };
    let Some(e) = w.peek(s.entries).and_then(|l| l.get(i).cloned()) else {
        return;
    };
    if !w.rows.is_live(field) {
        return close(w, k, None);
    }
    let text: String = w.field_text(field).unwrap_or("").to_string();
    let selection = w
        .fields
        .get(&field)
        .map_or((text.len(), text.len()), |f| f.field.selection_bytes());
    let (new, link) = match &e.link {
        Some(l) => (
            e.text.to_string(),
            Some(LinkOf {
                link: l.clone(),
                source: e.text.clone(),
            }),
        ),
        None => (
            insert_at(
                &text,
                selection.0.min(selection.1)..selection.0.max(selection.1),
                &e.text,
                kind,
            )
            .0,
            None,
        ),
    };
    w.set_field_text(field, &new);
    super::set_link(w, k, target, link);
    dismiss(w, k, field);
    w.set_focus(Some(field));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_element_completes_the_token_at_the_caret() {
        assert_eq!(insert_element("@bal", "@balance", 0), "@balance");
        assert_eq!(
            insert_element("@balance *", "freq(@weekly)", 0),
            "@balance * freq(@weekly)"
        );
        assert_eq!(insert_element("sum(", "@balance", 0), "sum(@balance");
        assert_eq!(
            insert_element(">1", "always", 1),
            "always",
            "K39: a threshold is replaced whole"
        );
        assert_eq!(
            insert_at("1 + 2", 0..1, "@a", 0),
            ("@a + 2".to_string(), 2),
            "a selection is replaced"
        );
        assert_eq!(
            insert_at(
                "extension(@x, ) + 1",
                14..14,
                r#"extension(@x, "ns", "p")"#,
                0
            )
            .0,
            r#"extension(@x, "ns", "p") + 1"#,
            "inside an open extension( the call is replaced"
        );
        assert_eq!(
            insert_at("freq(@we", 8..8, "freq(@weekly)", 0).0,
            "freq(@weekly)",
            "inside an open freq( only the name is completed"
        );
        assert_eq!(
            insert_at("freq(@we) * 2", 8..8, "freq(@weekly)", 0).0,
            "freq(@weekly) * 2"
        );
    }

    #[test]
    fn an_answers_entries_are_links_and_elements() {
        let v = json!({"entries": [{"label": "Link · @balance * 2", "text": "@balance * 2", "link": ["kf_1", 4]}, {"label": "@balance · 12", "text": "@balance"}, {"text": "sum("}]});
        let e = entries(&v);
        assert_eq!(e.len(), 3);
        assert_eq!(
            e[0].link,
            Some(Link {
                uid: "kf_1".into(),
                revision: 4
            })
        );
        assert_eq!(
            (&*e[1].label, &*e[1].text, e[1].link.clone()),
            ("@balance · 12", "@balance", None)
        );
        assert_eq!(&*e[2].label, "sum(");
    }
}
