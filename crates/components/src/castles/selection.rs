//! Selection-scoped Save. The host previews and checks the same journal capture.
use super::{CastleEntry, Castles, MAX_NAME, check_name};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Action, NIL, NodeIdx, NodeKind};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{ItemId, PopupSide, layer};
use lince_content::world::World;
use lince_controls::{look, popup};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub digest: [u8; 32],
    pub summary: Arc<str>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Reading,
    Ready(Preview),
    Writing,
    Saved(CastleEntry),
    Failed(Arc<str>),
}

pub struct Request {
    pub items: Vec<ItemId>,
    pub reply: Signal<State>,
    pub commit: Option<(Arc<str>, [u8; 32])>,
}

pub struct Host(pub Rc<dyn Fn(&mut World, Request)>);
pub struct PlaceCopy(pub Rc<dyn Fn(&mut World, Arc<str>, ItemId)>);

pub fn from_keyboard(w: &mut World) {
    let Some(c) = w.ext::<Castles>() else { return };
    let anchor = w
        .peek(c.selection)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| w.items.get(&i))
        .map(|i| i.root)
        .find(|&n| n != NIL && w.rows.is_live(n));
    if let Some(anchor) = anchor {
        open(w, anchor)
    } else {
        w.notices.push("Select the pieces to save first".into());
    }
}

pub fn open(w: &mut World, anchor: NodeIdx) {
    let (Some(c), Some(host)) = (w.ext::<Castles>(), w.ext::<Host>()) else {
        return;
    };
    let items = w.peek(c.selection).unwrap_or_default();
    if items.is_empty() {
        w.notices.push("Select the pieces to save first".into());
        return;
    }
    let draft = c.draft;
    let built = Rc::new(move |w: &mut World, id, root| {
        w.set_layout(
            root,
            LayoutStyle::column()
                .pad(10.)
                .gap(7.)
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.)),
        );
        w.set_visual(root, look::panel_visual());
        let reply = w.signal(State::Reading);
        let status = w.signal(Arc::<str>::from(""));
        let current = w.signal(items.clone());
        let read = host.clone();
        let refresh = move |w: &mut World| {
            let items = w.peek(current).unwrap_or_default();
            w.set(reply, State::Reading);
            (read.0)(
                w,
                Request {
                    items,
                    reply,
                    commit: None,
                },
            );
        };
        refresh(w);
        let text = w.peek(draft).unwrap_or_default();
        look::label(w, root, look::BODY, look::INK, "Save as Custom Castle");
        let field = look::input(
            w,
            root,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            "Castle name",
            &text,
            MAX_NAME,
        );
        w.effect(move |w| {
            if let Some((name, _)) = w.field_value(field) {
                w.set(draft, name);
            }
        });
        let selection = c.selection;
        let commit = host.clone();
        let accept = Rc::new(move |w: &mut World| {
            let state = w.peek(reply);
            if matches!(state, Some(State::Writing | State::Saved(_))) {
                return;
            }
            let selected = w.peek(selection).unwrap_or_default();
            if w.peek(current).as_ref() != Some(&selected) {
                w.set(current, selected);
                w.set(status, Arc::from("Selection changed. Check the new set."));
                refresh(w);
                return;
            }
            let Some(State::Ready(preview)) = state else {
                if matches!(state, Some(State::Failed(_))) {
                    refresh(w);
                }
                return;
            };
            match check_name(w.field_text(field).unwrap_or("")) {
                Err(why) => w.set(status, Arc::from(why)),
                Ok(name) => {
                    w.set(status, Arc::from(""));
                    w.set(reply, State::Writing);
                    (commit.0)(
                        w,
                        Request {
                            items: selected,
                            reply,
                            commit: Some((name, preview.digest)),
                        },
                    );
                }
            }
        });
        let via_key = accept.clone();
        if let Some(f) = w.fields.get_mut(&field) {
            f.on_submit = Some(Action::Fn(Rc::new(move |w, _| via_key(w))));
        }
        let library = c.clone();
        let actions = look::row(w, root, 6.);
        w.effect(move |w| {
            let state = w.get(reply);
            let (commit, c) = (accept.clone(), library.clone());
            w.untrack(move |w| match state {
                State::Saved(entry) => {
                    w.set(draft, Arc::from(""));
                    look::button(w, actions, "Add copy", move |w| {
                        if let Some(place) = w.ext::<PlaceCopy>()
                            && let Some(&near) = w.peek(current).unwrap_or_default().first()
                        {
                            (place.0)(w, entry.file.clone(), near);
                        } else {
                            c.add(w, entry.file.clone());
                        }
                        popup::close(w, id);
                    });
                    look::button(w, actions, "Done", move |w| popup::close(w, id));
                }
                State::Writing => {
                    look::label(w, actions, look::BODY, look::INK, "Saving…");
                }
                _ => {
                    let caption = if matches!(state, State::Failed(_)) {
                        "Review again"
                    } else {
                        "Save Castle"
                    };
                    look::button(w, actions, caption, move |w| commit(w));
                    look::button(w, actions, "Cancel", move |w| popup::close(w, id));
                }
            });
        });
        let details = w.node(
            root,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .gap(4.)
                .scroll_y(),
            Visual::NONE,
        );
        look::status(w, details, "Castle contents", move |w| match w.get(reply) {
            State::Reading => "Checking selection…".into(),
            State::Ready(p) => p.summary,
            State::Writing => "Writing local file…".into(),
            State::Failed(reason) => reason,
            State::Saved(entry) => format!("Saved “{}” · {} items", entry.name, entry.items).into(),
        });
        look::status(w, details, "Save message", move |w| w.get(status));
        popup::escape_closes(w, root, Rc::new(move |w| popup::close(w, id)));
        w.set_focus(Some(field));
    });
    popup::open(
        w,
        anchor,
        popup::PopupDef {
            title: "Save selection".into(),
            size: [300., 208.],
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        built,
        None,
    );
}

/// Each selection owns its own preview signal. Late replies to disposed
/// signals cannot replace a newer selection or erase a name typed meanwhile.
pub(super) fn library(w: &mut World, field: NodeIdx, c: Rc<Castles>) -> Rc<dyn Fn(&mut World)> {
    let active = w.signal(None::<(Vec<ItemId>, Signal<State>)>);
    let selection = c.selection;
    let status = c.status;
    w.effect(move |w| {
        let items = w.get(selection);
        if items.is_empty() {
            w.set_always(active, None);
            return;
        }
        let Some(host) = w.ext::<Host>() else { return };
        let reply = w.signal(State::Reading);
        w.set_always(active, Some((items.clone(), reply)));
        (host.0)(
            w,
            Request {
                items,
                reply,
                commit: None,
            },
        );
        w.effect(move |w| {
            let message = match w.get(reply) {
                State::Ready(p) => p.summary,
                State::Failed(reason) => reason,
                State::Saved(entry) => {
                    if w.field_text(field)
                        .is_some_and(|s| s.trim() == &*entry.name)
                    {
                        w.set_field_text(field, "");
                    }
                    format!("Saved “{}”: {} items", entry.name, entry.items).into()
                }
                State::Writing => "Saving…".into(),
                State::Reading => "Checking selection…".into(),
            };
            w.set(status, Some(message));
        });
    });
    Rc::new(move |w| {
        let Some((items, reply)) = w.peek(active).flatten() else {
            w.set(status, Some("Select the items to save first".into()));
            return;
        };
        if w.peek(selection).as_ref() != Some(&items) {
            w.set(status, Some("Selection changed. Review it first.".into()));
            return;
        }
        let Some(host) = w.ext::<Host>() else { return };
        let state = w.peek(reply);
        if matches!(state, Some(State::Writing | State::Reading)) {
            return;
        }
        let name = match check_name(w.field_text(field).unwrap_or("")) {
            Ok(name) => name,
            Err(e) => {
                w.set(status, Some(e.into()));
                return;
            }
        };
        let commit = match state {
            Some(State::Ready(preview)) => Some((name, preview.digest)),
            _ => None,
        };
        w.set(
            reply,
            if commit.is_some() {
                State::Writing
            } else {
                State::Reading
            },
        );
        (host.0)(
            w,
            Request {
                items,
                reply,
                commit,
            },
        );
    })
}
