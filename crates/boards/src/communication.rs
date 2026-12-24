//! Communication without media (M1–M59, round 3): the call bar of every thread page and the call
//! window, one ordinary element for the interface (`05u` #38).
//!
//! - **The call bar** (M4–M8): "Audio call", "Video call", "Share screen", "Join call" and
//!   "Group…", the live call's participants and the finished calls, from one live query per
//!   thread ([`BoardQuery::Calls`]): the coordinator's presence arrives as rows; a hidden bar asks
//!   for nothing (M7 changed: no 3-second polling). A button asks the call window to open for its
//!   thread with a named event ([`OPEN_CALL`]).
//! - **The call window** (M9–M20, M46–M50): "Thread call", "Show / hide controls", the status line
//!   (polite, M17 changed), the Persons to call as (M18), the group section — Organs for a new
//!   group (at most 5), "Create group invitation", the members with "Remove from group", and per
//!   Person "Admit {name}" / "Revoke admission for {name}" — as writes shown at once and reverted
//!   with the reason on refusal (M46, M48–M50 changed), from a live membership query
//!   ([`BoardQuery::CallMembership`]).
//! - **Not built** (DECISIONS B-51): joining, sources, tiles, devices, screen sharing, leaving and
//!   ending (M21–M45), and automatic calls (M51–M54) need the media core (surfaces and audio); the
//!   window says so when a call button is pressed.

use crate::kit;
use crate::outbox::{Action, Outbox};
use crate::queries::BoardQuery;
use lince_content::bus::{FieldId, RecordId, SubDemand, SubId, Value};
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{BodyHit, World};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The named event a call bar sends the call window (payload [`CallRequest`]).
pub const OPEN_CALL: &str = "open-call";
/// Finished calls listed (M6).
pub const HISTORY: usize = 50;
/// Organs a new group invites at most (M46).
pub const MAX_ORGANS: usize = 5;
pub const FIRST_STATUS: &str =
    "Choose your person, then start or join. Sources start only when selected.";
pub const NO_MEDIA: &str = "Calls need the media core, which this interface does not have yet.";
pub const OTHER_THREAD: &str = "A call window is open for another thread";
const FIELDS: [&str; 8] = [
    "kind",
    "name",
    "source",
    "created_at",
    "amount",
    "preferred",
    "personal",
    "visibility",
];

/// What a call bar asks of the call window (M8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Audio,
    Video,
    Screen,
    Join,
    Group,
}

/// The payload of [`OPEN_CALL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallRequest {
    pub thread: RecordId,
    pub intent: Intent,
}

/// The settings of the call window element: nothing but what it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CallDef;

/// The call window's view state, outside every item.
pub trait Media {
    fn active(&self, w: &World) -> bool;
    fn mount(&self, w: &mut World, item: ItemId, window: Rc<CallState>);
    fn start(
        &self,
        w: &mut World,
        item: ItemId,
        thread: RecordId,
        person: RecordId,
        intent: Intent,
    );
    fn controls(&self, w: &mut World, root: NodeIdx);
}
pub struct MediaHost(pub Rc<dyn Media>);

pub struct CallState {
    owner: Cell<ItemId>,
    intent: Cell<Option<Intent>>,
    thread: Signal<Option<RecordId>>,
    collapsed: Signal<bool>,
    status: Signal<Arc<str>>,
    person: Signal<Option<RecordId>>,
    organs: Signal<Vec<RecordId>>,
    group_name: Signal<Arc<str>>,
}

impl CallState {
    pub fn new(w: &mut World, scope: ScopeId) -> CallState {
        w.within(scope, |w| CallState {
            owner: Cell::new(0),
            intent: Cell::new(None),
            thread: w.signal(None),
            collapsed: w.signal(false),
            status: w.signal(Arc::from(FIRST_STATUS)),
            person: w.signal(None),
            organs: w.signal(Vec::new()),
            group_name: w.signal(Arc::from("Group conversation")),
        })
    }

    /// The thread the window is open for, if it is.
    pub fn thread(&self, w: &World) -> Option<RecordId> {
        w.peek(self.thread).flatten()
    }

    pub fn selection(&self, w: &World, item: ItemId) -> Option<(RecordId,RecordId)> {
        if self.owner.get() != item || self.intent.get().is_some() { return None; }
        Some((self.thread(w)?,w.peek(self.person).flatten()?))
    }
}

fn t(w: &mut World, r: RecordId, name: &str) -> Arc<str> {
    w.schema
        .id(name)
        .map_or_else(|| Arc::from(""), |f| w.cell(r, f).display())
}

fn flag(w: &mut World, r: RecordId, name: &str) -> bool {
    w.schema
        .id(name)
        .is_some_and(|f| w.cell(r, f) == Value::Bool(true))
}

/// The product's Sand panel button.
fn button(w: &mut World, parent: NodeIdx, s: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    crate::ontology::panel_button(w, parent, s, f)
}

/// A row of the product's Sand panels: 8 px between its controls, centred.
fn panel_row(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.0))
            .gaps(8.0, 6.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    )
}

fn open(w: &mut World, sub: SubId, query: BoardQuery) {
    let ids: Vec<FieldId> = FIELDS.iter().filter_map(|n| w.schema.id(n)).collect();
    w.subscribe(
        sub,
        query.to_query(),
        SubDemand {
            live: true,
            window: 0..u32::MAX,
            fields: ids.into(),
            keys_only: false,
        },
    );
}

/// "{m}m {s}s" of a duration in seconds (M6).
pub fn duration(seconds: i64) -> String {
    let s = seconds.max(0);
    format!("{}m {}s", s / 60, s % 60)
}

/// One line under `parent` while a call is live in `thread`: who is in it and "Join call";
/// nothing otherwise. A hidden line asks for nothing.
pub fn call_line(w: &mut World, parent: NodeIdx, thread: RecordId) {
    let sub = w.own_sub();
    open(w, sub, BoardQuery::Calls { thread });
    w.on_cleanup(move |w| crate::threads::unsubscribe(w, sub));
    let line = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(8.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let (scope, name) = (w.current_scope(), w.rt.event_name(OPEN_CALL));
    w.effect(move |w| {
        let mut live: Vec<String> = Vec::new();
        for r in kit::sub_rows(w, sub) {
            if &*t(w, r, "kind") == "live" {
                let who = t(w, r, "name");
                live.push(if who.is_empty() {
                    "Participant".into()
                } else {
                    who.to_string()
                });
            }
        }
        if live.is_empty() {
            return;
        }
        w.untrack(|w| {
            let said = format!("In a call · {}", live.join(", "));
            kit::label(w, line, kit::SMALL, kit::ACCENT, &said);
            let join = button(w, line, "Join call", move |w| {
                w.emit(
                    scope,
                    name,
                    Rc::new(CallRequest {
                        thread,
                        intent: Intent::Join,
                    }),
                )
            });
            w.part_key(join, "geist-authority");
        });
    });
}

/// The call bar of `thread`'s page, under `parent` (M1, M4–M8, T86).
pub fn call_bar(w: &mut World, parent: NodeIdx, thread: RecordId) {
    let sub = w.own_sub();
    open(w, sub, BoardQuery::Calls { thread });
    w.on_cleanup(move |w| crate::threads::unsubscribe(w, sub));
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0),
        Visual::NONE,
    );
    w.semantics(
        col,
        Semantics {
            role: Role::Group,
            name: Some("Call bar".into()),
            ..Default::default()
        },
    );
    w.report_operation(w.rows.item[parent as usize], "inspect the calls");
    let row = panel_row(w, col);
    let (scope, name) = (w.current_scope(), w.rt.event_name(OPEN_CALL));
    for (label, intent) in [
        ("Audio call", Intent::Audio),
        ("Video call", Intent::Video),
        ("Share screen", Intent::Screen),
        ("Join call", Intent::Join),
        ("Group…", Intent::Group),
    ] {
        let button = button(w, row, label, move |w| {
            w.emit(scope, name, Rc::new(CallRequest { thread, intent }))
        });
        if intent != Intent::Group { w.part_key(button, "geist-authority"); }
    }
    kit::status(w, col, move |w| {
        let mut live: Vec<String> = Vec::new();
        for r in kit::sub_rows(w, sub) {
            if &*t(w, r, "kind") == "live" {
                let (n, o) = (t(w, r, "name"), t(w, r, "source"));
                live.push(if o.is_empty() {
                    n.to_string()
                } else {
                    format!("{n} ({o})")
                });
            }
        }
        if live.is_empty() {
            Arc::from("")
        } else {
            Arc::from(format!("Call available · {}", live.join(", ")))
        }
    });
    let history = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    w.semantics(
        history,
        Semantics {
            role: Role::List,
            name: Some("Call history".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let finished: Vec<RecordId> = kit::sub_rows(w, sub)
            .into_iter()
            .filter(|r| &*t(w, *r, "kind") == "finished")
            .take(HISTORY)
            .collect();
        for r in finished {
            let who = t(w, r, "name");
            let secs = w
                .schema
                .id("amount")
                .and_then(|f| w.cell(r, f).as_int())
                .unwrap_or(0);
            let line = format!(
                "Call · {} · {} · {}",
                if who.is_empty() { "Participant" } else { &who },
                t(w, r, "created_at"),
                duration(secs)
            );
            kit::label(w, history, kit::STATUS, kit::INK, &line);
        }
    });
}

/// The call window (M9–M20, M46–M50): open for one thread at a time; closed, it draws nothing and
/// takes no input (as the notifications panel, B-11).
pub fn call_window(
    w: &mut World,
    item: ItemId,
    root: NodeIdx,
    st: Rc<CallState>,
    outbox: Rc<Outbox>,
) {
    st.owner.set(item);
    if let Some(media) = w.ext::<MediaHost>() {
        media.0.mount(w,item,st.clone());
    }
    let membership = w.own_sub();
    w.on_cleanup(move |w| crate::threads::unsubscribe(w, membership));
    let name = w.rt.event_name(OPEN_CALL);
    let s = st.clone();
    w.listen(name, move |w, m| {
        let Some(req) = m.payload.downcast_ref::<CallRequest>() else {
            return;
        };
        match w.peek(s.thread).flatten() {
            Some(t) if t != req.thread => w.set(s.status, Arc::from(OTHER_THREAD)),
            _ => {
                w.set(s.thread, Some(req.thread));
                if req.intent != Intent::Group {
                    s.intent.set(Some(req.intent));
                    start(w, &s);
                }
            }
        }
    });
    let s = st.clone();
    let asked: Rc<Cell<Option<RecordId>>> = Rc::default();
    w.effect(move |w| {
        let thread = w.get(s.thread);
        w.untrack(|w| {
            if thread != asked.get() {
                crate::threads::unsubscribe(w, membership);
                if let Some(t) = thread {
                    open(w, membership, BoardQuery::CallMembership { thread: t });
                }
                asked.set(thread);
            }
        });
    });
    let s = st.clone();
    w.effect(move |w| {
        let shown = w.get(s.thread).is_some();
        if let Some(it) = w.items.get_mut(&item) {
            it.body = if shown { BodyHit::Whole } else { BodyHit::None };
        }
        if !shown {
            return;
        }
        window(w, root, &s, membership, &outbox);
    });
}

fn start(w: &mut World, state: &CallState) {
    let Some(intent) = state.intent.get() else {
        return;
    };
    let Some(person) = w.peek(state.person).flatten() else {
        return w.set(state.status, "Choose your Person first".into());
    };
    let Some(thread) = w.peek(state.thread).flatten() else {
        return;
    };
    state.intent.set(None);
    if let Some(media) = w.ext::<MediaHost>() {
        w.set(state.status, "".into());
        media.0.start(w, state.owner.get(), thread, person, intent);
    } else {
        w.set(state.status, NO_MEDIA.into());
    }
}

fn window(
    w: &mut World,
    root: NodeIdx,
    st: &Rc<CallState>,
    membership: SubId,
    outbox: &Rc<Outbox>,
) {
    let col = w.node(
        root,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(12.0)
            .gap(8.0)
            .scroll_y(),
        Visual {
            fill: kit::BACKGROUND,
            ..Visual::NONE
        },
    );
    w.semantics(
        col,
        Semantics {
            role: Role::Dialog,
            name: Some("Thread call".into()),
            ..Default::default()
        },
    );
    let head = panel_row(w, col);
    let title = w.label(
        head,
        LayoutStyle::default(),
        kit::text(kit::LEAD, kit::INK),
        "Thread call",
    );
    w.semantics(
        title,
        Semantics {
            role: Role::Label,
            name: Some("Thread call".into()),
            ..Default::default()
        },
    );
    let s = st.clone();
    button(w, head, "Show / hide controls", move |w| {
        let c = w.peek(s.collapsed).unwrap_or(false);
        w.set(s.collapsed, !c);
    });
    let s = st.clone();
    let status = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(kit::SMALL, kit::INK),
        move |w| w.get(s.status),
    );
    w.semantics(
        status,
        Semantics {
            role: Role::Label,
            name: Some("status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    let body = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0),
        Visual::NONE,
    );
    let s = st.clone();
    let ob = outbox.clone();
    w.effect(move |w| {
        if w.get(s.collapsed) {
            return;
        }
        controls(w, body, &s, membership, &ob);
    });
}

fn controls(
    w: &mut World,
    body: NodeIdx,
    st: &Rc<CallState>,
    membership: SubId,
    outbox: &Rc<Outbox>,
) {
    let persons = panel_row(w, body);
    w.part_key(persons, "geist-authority");
    w.semantics(
        persons,
        Semantics {
            role: Role::Group,
            name: Some("Persons".into()),
            ..Default::default()
        },
    );
    let s = st.clone();
    w.effect(move |w| {
        let rows: Vec<RecordId> = kit::sub_rows(w, membership)
            .into_iter()
            .filter(|r| &*t(w, *r, "kind") == "person")
            .collect();
        if rows.is_empty() {
            kit::label(
                w,
                persons,
                kit::SMALL,
                kit::INK,
                "Create a Person in this Organ to join calls.",
            );
            return;
        }
        let chosen = w.get(s.person);
        for r in rows {
            let n = t(w, r, "name");
            let label = if chosen == Some(r) {
                format!("✓ {n}")
            } else {
                n.to_string()
            };
            let s2 = s.clone();
            let b = button(w, persons, &label, move |w| {
                if w.ext::<MediaHost>().is_some_and(|m| m.0.active(w)) {
                    return w.set(s2.status, "Leave before changing your Person".into());
                }
                w.set(s2.person, Some(r));
                start(w, &s2);
            });
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(n),
                    selected: Some(chosen == Some(r)),
                    ..Default::default()
                },
            );
        }
    });
    let calls = panel_row(w, body);
    w.part_key(calls, "geist-authority");
    for (label, intent) in [
        ("Audio call", Intent::Audio),
        ("Video call", Intent::Video),
        ("Share screen", Intent::Screen),
        ("Join call", Intent::Join),
    ] {
        let s = st.clone();
        button(w, calls, label, move |w| {
            s.intent.set(Some(intent));
            start(w, &s);
        });
    }
    let s = st.clone();
    button(w, calls, kit::tr(kit::Tr::Close), move |w| {
        if w.ext::<MediaHost>().is_some_and(|m| m.0.active(w)) {
            return w.set(
                s.status,
                "Leave the call before closing its controls".into(),
            );
        }
        s.intent.set(None);
        w.set(s.person, None);
        w.set(s.thread, None);
        w.set(s.status, Arc::from(FIRST_STATUS));
    });
    if let Some(media) = w.ext::<MediaHost>() {
        media.0.controls(w, body);
    }
    kit::label(
        w,
        body,
        kit::SMALL,
        kit::INK,
        "Choose Organs for a new group. Current Organs are selected. The current thread stays private; everyone accepts separately.",
    );
    kit::label(w, body, kit::SMALL, kit::INK, "New group name");
    let group_field = kit::input(w, body, "New group name", 4096);
    let named = w
        .peek(st.group_name)
        .unwrap_or_else(|| Arc::from("Group conversation"));
    kit::set_field_text(w, group_field, &named);
    let members = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    w.semantics(
        members,
        Semantics {
            role: Role::List,
            name: Some("Members".into()),
            ..Default::default()
        },
    );
    let s = st.clone();
    w.effect(move |w| {
        for r in kit::sub_rows(w, membership) {
            match &*t(w, r, "kind") {
                "member" => {
                    let (n, v) = (t(w, r, "name"), t(w, r, "visibility"));
                    let line = panel_row(w, members);
                    kit::label(w, line, kit::SMALL, kit::INK, &format!("{n} · {v}"));
                    if &*v != "removed" {
                        let s2 = s.clone();
                        let b = button(w, line, "Remove from group", move |w| {
                            write(w, &s2, r, "visibility", Value::Text("removed".into()))
                        });
                        w.semantics(
                            b,
                            Semantics {
                                role: Role::Button,
                                name: Some(format!("Remove {n} from group").into()),
                                ..Default::default()
                            },
                        );
                    }
                }
                "person" => {
                    let n = t(w, r, "name");
                    let admitted = flag(w, r, "personal");
                    let label = if admitted {
                        format!("Revoke admission for {n}")
                    } else {
                        format!("Admit {n}")
                    };
                    let s2 = s.clone();
                    button(w, members, &label, move |w| {
                        write(w, &s2, r, "personal", Value::Bool(!admitted))
                    });
                }
                _ => {}
            }
        }
    });
    let organs = panel_row(w, body);
    w.semantics(
        organs,
        Semantics {
            role: Role::Group,
            name: Some("Organs".into()),
            ..Default::default()
        },
    );
    let s = st.clone();
    let seeded: Rc<Cell<bool>> = Rc::default();
    w.effect(move |w| {
        let rows: Vec<RecordId> = kit::sub_rows(w, membership)
            .into_iter()
            .filter(|r| &*t(w, *r, "kind") == "organ")
            .collect();
        if !seeded.get() && !rows.is_empty() {
            seeded.set(true);
            let current: Vec<RecordId> = rows
                .iter()
                .copied()
                .filter(|r| w.untrack(|w| flag(w, *r, "preferred")))
                .take(MAX_ORGANS)
                .collect();
            w.untrack(|w| w.set(s.organs, current));
        }
        let picked = w.get(s.organs);
        for r in rows {
            let n = t(w, r, "name");
            let on = picked.contains(&r);
            let s2 = s.clone();
            let b = button(
                w,
                organs,
                &if on {
                    format!("✓ {n}")
                } else {
                    n.to_string()
                },
                move |w| {
                    let mut p = w.peek(s2.organs).unwrap_or_default();
                    if let Some(i) = p.iter().position(|x| *x == r) {
                        p.remove(i);
                    } else if p.len() < MAX_ORGANS {
                        p.push(r);
                    } else {
                        w.set(s2.status, Arc::from("Choose one to five other Organs"));
                        return;
                    }
                    w.set(s2.organs, p);
                },
            );
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(n),
                    selected: Some(on),
                    ..Default::default()
                },
            );
        }
    });
    let acts = panel_row(w, body);
    let s = st.clone();
    let ob = outbox.clone();
    button(w, acts, "Create group invitation", move |w| {
        let Some(thread) = w.peek(s.thread).flatten() else {
            return;
        };
        let name = kit::field_text(w, group_field);
        let organs = w.peek(s.organs).unwrap_or_default();
        if name.is_empty() || name.len() > 256 {
            return w.set(
                s.status,
                Arc::from("Give the group a title of at most 256 bytes"),
            );
        }
        if organs.is_empty() || organs.len() > MAX_ORGANS {
            return w.set(s.status, Arc::from("Choose one to five other Organs"));
        }
        w.set(s.group_name, Arc::from(name.as_str()));
        let id = ob.send(
            w,
            Action::InviteGroup {
                thread,
                name: name.as_str().into(),
                organs,
            },
        );
        let s2 = s.clone();
        w.on_receipt(id, move |w, result| {
            let m: Arc<str> = match result {
                Err(e) => e,
                Ok(()) => Arc::from(
                    "New group created. Open it after the other Organs accept; join it separately.",
                ),
            };
            w.set(s2.status, m);
        });
    });
    button(w, acts, "Refresh membership", move |w| {
        if let Some(q) = w.store.subs.get(&membership).map(|x| x.query.clone()) {
            let ids: Vec<FieldId> = FIELDS.iter().filter_map(|n| w.schema.id(n)).collect();
            w.subscribe(
                membership,
                q,
                SubDemand {
                    live: true,
                    window: 0..u32::MAX,
                    fields: ids.into(),
                    keys_only: false,
                },
            );
        }
    });
}

/// A membership change shown at once (M46, M48, M49 changed): a write of the row's field,
/// reverted with its reason in the status line on refusal.
fn write(w: &mut World, st: &Rc<CallState>, row: RecordId, field: &str, value: Value) {
    let Some(f) = w.schema.id(field) else { return };
    let id = w.mutate(row, f, value);
    let s = st.clone();
    w.on_receipt(id, move |w, result| {
        if let Err(e) = result {
            w.set(s.status, e);
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn durations_read_in_minutes_and_seconds() {
        assert_eq!(super::duration(0), "0m 0s");
        assert_eq!(super::duration(125), "2m 5s");
        assert_eq!(super::duration(-3), "0m 0s");
    }
}
