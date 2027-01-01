use crate::kit;
use lince_content::bus::{FieldId, RecordId, RowKey, SubDemand, SubId};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{EventName, Memo, RtExt, ScopeId, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::world::{BodyHit, World};
use lince_controls::icon::{self, Icon};
use lince_controls::look::toolbar;
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const FIELDS: [&str; 4] = ["source", "message", "occurrences", "last_seen"];
pub const LOG_LEN: u32 = 64;
pub const UPDATE_SOURCE: &str = "cell::update_available";
pub const OPEN_INFORMATION: &str = "open-information";
pub const PANEL_OPENED: &str = "notifications-opened";
pub const EDIT_MODE_OPENED: &str = "edit-mode-opened";
pub const TOAST_WIDTH: f32 = 376.0;
pub const PANEL_WIDTH: f32 = 420.0;
pub const PANEL_TOP: f32 = 12.0;
pub const PANEL_RIGHT: f32 = 16.0;
pub const BELL_BUTTON_TOP: f32 = 8.0;
pub const BELL_BOTTOM: f32 = 4.0;
pub const PANEL_BOTTOM: f32 = BELL_BOTTOM + 48.0 - BELL_BUTTON_TOP + 8.0;
const CARD_ESTIMATE: f32 = 132.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct NoticesDef {
    pub sub: SubId,
}

#[derive(Clone, Copy)]
struct Fields {
    source: Option<FieldId>,
    message: Option<FieldId>,
    occurrences: Option<FieldId>,
}

pub struct Log {
    pub sub: SubId,
    scope: ScopeId,
    fields: Fields,
    hidden: Signal<Vec<RowKey>>,
    pub toasts: Signal<Vec<RowKey>>,
    pub panel_open: Signal<bool>,
    rows: Memo<(bool, Vec<(RowKey, RecordId)>)>,
    toasted_at: RefCell<FxHashMap<RowKey, i64>>,
    primed: Cell<bool>,
    bell: Cell<Option<NodeIdx>>,
    panel_close: Cell<Option<NodeIdx>>,
    panel_opened: EventName,
    open_information: EventName,
    panel_item: Cell<Option<lince_content::vocab::ItemId>>,
    toasts_item: Cell<Option<lince_content::vocab::ItemId>>,
}

pub const OP_OPEN: &str = "open the notifications panel";
pub const OP_CLOSE: &str = "close the notifications panel";
pub const OP_CLOSE_TOAST: &str = "close a notification toast";
pub const OP_DELETE: &str = "delete a notification";
pub const OP_DELETE_ALL: &str = "delete all notifications";

fn operation(
    w: &mut World,
    item: Option<lince_content::vocab::ItemId>,
    op: &str,
    f: impl FnOnce(&mut World),
) {
    if !w.operation_allowed(op) {
        return;
    }
    f(w);
    if let Some(item) = item {
        w.report_operation(item, op);
    }
}

impl Log {
    pub fn new(w: &mut World, scope: ScopeId, sub: SubId) -> Rc<Log> {
        let fields = Fields {
            source: w.schema.id("source"),
            message: w.schema.id("message"),
            occurrences: w.schema.id("occurrences"),
        };
        if !w.store.subs.contains_key(&sub) {
            let ids: Vec<FieldId> = FIELDS.iter().filter_map(|f| w.schema.id(f)).collect();
            w.subscribe(
                sub,
                crate::queries::BoardQuery::Notices.to_query(),
                SubDemand {
                    live: true,
                    window: 0..LOG_LEN,
                    fields: ids.into(),
                    keys_only: false,
                },
            );
        }
        let (hidden, toasts, panel_open) = w.within(scope, |w| {
            (
                w.signal(Vec::<RowKey>::new()),
                w.signal(Vec::<RowKey>::new()),
                w.signal(false),
            )
        });
        let rows = w.within(scope, |w| {
            w.memo(move |w| {
                let keys = w.sub_keys(sub);
                let hidden = w.get(hidden);
                let s = w.store.subs.get(&sub);
                let loaded = s.is_some_and(|s| s.rev > 0);
                let rows = keys
                    .into_iter()
                    .filter(|k| !hidden.contains(k))
                    .map(|k| (k, s.and_then(|s| s.records.get(&k).copied()).unwrap_or(k)))
                    .collect();
                (loaded, rows)
            })
        });
        let panel_opened = w.rt.event_name(PANEL_OPENED);
        let open_information = w.rt.event_name(OPEN_INFORMATION);
        let log = Rc::new(Log {
            sub,
            scope,
            fields,
            hidden,
            toasts,
            panel_open,
            rows,
            toasted_at: RefCell::new(FxHashMap::default()),
            primed: Cell::new(false),
            bell: Cell::new(None),
            panel_close: Cell::new(None),
            panel_opened,
            open_information,
            panel_item: Cell::new(None),
            toasts_item: Cell::new(None),
        });
        log.start(w);
        log
    }

    fn start(self: &Rc<Self>, w: &mut World) {
        let scope = self.scope;
        let log = self.clone();
        w.within(scope, |w| {
            w.effect(move |w| {
                let (loaded, rows) = w.read(log.rows);
                if !loaded {
                    return;
                }
                let before = w.peek(log.toasts).unwrap_or_default();
                let mut toasts = before.clone();
                let primed = log.primed.get();
                let mut present: FxHashSet<RowKey> = FxHashSet::default();
                for &(k, r) in &rows {
                    present.insert(k);
                    let occ = log
                        .fields
                        .occurrences
                        .map_or(1, |f| w.cell(r, f).as_int().unwrap_or(1));
                    let mut at = log.toasted_at.borrow_mut();
                    let raise = match at.get(&k) {
                        None => primed,
                        Some(&o) => occ > o,
                    };
                    if raise || !at.contains_key(&k) {
                        at.insert(k, occ);
                    }
                    if raise {
                        toasts.retain(|x| *x != k);
                        toasts.push(k);
                    }
                }
                log.toasted_at
                    .borrow_mut()
                    .retain(|k, _| present.contains(k));
                toasts.retain(|k| present.contains(k));
                log.primed.set(true);
                if toasts != before {
                    w.set(log.toasts, toasts);
                }
            });
        });
        let (sub, hidden) = (self.sub, self.hidden);
        w.within(scope, |w| {
            w.effect(move |w| {
                let keys = w.sub_keys(sub);
                let h = w.get(hidden);
                if h.iter().any(|k| !keys.contains(k)) {
                    w.set(hidden, h.into_iter().filter(|k| keys.contains(k)).collect());
                }
            });
        });
        let log = self.clone();
        let edit_mode = w.rt.event_name(EDIT_MODE_OPENED);
        w.within(scope, |w| {
            w.listen(edit_mode, move |w, _| log.close(w, false));
        });
    }

    pub fn shown(&self, w: &mut World) -> Vec<(RowKey, RecordId)> {
        w.read(self.rows).1
    }

    pub fn toggle(&self, w: &mut World) {
        if w.peek(self.panel_open).unwrap_or(false) {
            self.close(w, false);
        } else {
            w.set(self.panel_open, true);
            w.emit(self.scope, self.panel_opened, Rc::new(()));
        }
    }

    pub fn close(&self, w: &mut World, focus_bell: bool) {
        w.set(self.panel_open, false);
        if focus_bell && let Some(b) = self.bell.get().filter(|b| w.rows.is_live(*b)) {
            w.set_focus(Some(b));
        }
    }

    pub fn close_toast(&self, w: &mut World, key: RowKey, toast: Option<NodeIdx>) {
        let focused_inside =
            toast.is_some_and(|t| w.focus.is_some_and(|(_, f)| is_within(w, f, t)));
        let mut t = w.peek(self.toasts).unwrap_or_default();
        t.retain(|x| *x != key);
        w.set(self.toasts, t);
        if focused_inside {
            let to = self
                .panel_close
                .get()
                .filter(|n| w.rows.is_live(*n) && w.peek(self.panel_open).unwrap_or(false));
            w.set_focus(to);
        }
    }

    pub fn delete(&self, w: &mut World, key: RowKey, record: RecordId) {
        let mut h = w.peek(self.hidden).unwrap_or_default();
        if !h.contains(&key) {
            h.push(key);
        }
        w.set(self.hidden, h);
        let mut t = w.peek(self.toasts).unwrap_or_default();
        t.retain(|x| *x != key);
        w.set(self.toasts, t);
        w.delete_record(record);
    }

    pub fn delete_all(&self, w: &mut World) {
        let rows = w.untrack(|w| w.read(self.rows).1);
        for (k, r) in rows {
            self.delete(w, k, r);
        }
    }

    fn text_of(&self, w: &mut World, r: RecordId, f: Option<FieldId>) -> Arc<str> {
        f.map_or_else(|| Arc::from(""), |f| w.cell(r, f).display())
    }

    fn occurrences(&self, w: &mut World, r: RecordId) -> i64 {
        self.fields
            .occurrences
            .map_or(1, |f| w.cell(r, f).as_int().unwrap_or(1))
    }
}

fn is_within(w: &World, mut n: NodeIdx, ancestor: NodeIdx) -> bool {
    while n != lince_content::rows::NIL {
        if n == ancestor {
            return true;
        }
        n = w.rows.parent[n as usize];
    }
    false
}

pub fn advice(source: &str, message: &str) -> &'static str {
    if source == "lince::owner-backup" && message.starts_with("Encrypted owner backup saved.") {
        return "Keep the backup file and its passphrase. Restoring this file in Lince is still being implemented.";
    }
    let detail = format!("{source} {message}").to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| detail.contains(w));
    if has(&["no space", "disk full"]) {
        "Try this: free some disk space, then reopen Lince."
    } else if message.starts_with("Workspace restored with compatible items.")
        && message.contains("Saving is enabled.")
    {
        "You can keep working. The skipped items remain in the saved original."
    } else if has(&["permission denied", "read-only"]) {
        "Try this: check that your account can write to the folder named above, then reopen Lince."
    } else if has(&["tray"]) {
        "You can keep using Lince. Enable a system tray in your desktop if you want its tray icon."
    } else if has(&["malformed", "invalid", "decode"]) {
        "Try this: keep a copy of the affected data and reopen Lince. If it happens again, share this message when reporting the problem."
    } else if has(&["connection to this cell", "interface::connection"]) {
        "Try this: open the Configuration Sand and choose Refresh to reconnect to this Cell. Keep any text whose save was not confirmed until you check its Record."
    } else if has(&["connection", "peer", "discovery", "sync"]) {
        "Try this: check your network and that the other Cell is running. If the connection stays unavailable, reopen Lince."
    } else if has(&["save", "write", "storage"]) {
        "Try this: check free disk space and access to the data folder. Keep Lince open and copy any unsaved text before restarting."
    } else {
        "Try this: repeat the action. If it keeps failing, keep a copy of your text and share this message when reporting the problem."
    }
}

fn seen_slot(
    w: &mut World,
    parent: NodeIdx,
    log: &Rc<Log>,
    record: impl Fn(&mut World) -> Option<RecordId> + 'static,
) {
    let slot = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let log = log.clone();
    w.effect(move |w| {
        let n = record(w).map_or(1, |r| log.occurrences(w, r));
        if n > 1 {
            let s = format!("Seen {n} times");
            kit::label(w, slot, 11.0, kit::INK, &s);
        }
    });
}

fn open_information(w: &mut World, parent: NodeIdx, log: &Rc<Log>) {
    let l = log.clone();
    information_button(w, parent, kit::tr(kit::Tr::OpenInformation), move |w| {
        w.emit(l.scope, l.open_information, Rc::new(()));
        l.close(w, false);
    });
}

fn information_button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        kit::pad_xy(
            LayoutStyle::row().align(Align::Start, Align::Centre),
            10.0,
            7.0,
        ),
        Visual {
            fill: kit::BACKGROUND,
            ..kit::button_visual()
        },
    );
    w.label(b, LayoutStyle::default(), kit::text(kit::SUBTITLE, kit::INK), s);
    lince_controls::look::make_button(w, b, Some(s.into()), f);
    b
}

fn control(
    w: &mut World,
    parent: NodeIdx,
    icon: Icon,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    icon::icon_button(w, parent, icon, s, f)
}

fn card_box(w: &mut World, parent: NodeIdx, owned: bool) -> (NodeIdx, NodeIdx) {
    let l = LayoutStyle::row().w(Sizing::Fill(1.0)).pad(12.0).gap(8.0);
    let c = if owned {
        w.owner_node(parent, NodeKind::Box, l, kit::card_visual())
    } else {
        w.node(parent, NodeKind::Box, l, kit::card_visual())
    };
    let col = w.node(
        c,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    (c, col)
}

fn escape_closes(w: &mut World, n: NodeIdx, log: &Rc<Log>) {
    let l = log.clone();
    w.rows.handlers.entry(n).or_default().key =
        Some(Rc::new(move |w: &mut World, _n, ks, _repeat| {
            if ks == keysym::ESCAPE {
                let item = l.panel_item.get();
                operation(w, item, OP_CLOSE, |w| l.close(w, true));
                true
            } else {
                false
            }
        }));
}

pub(crate) fn bell(w: &mut World, root: NodeIdx, log: &Rc<Log>) {
    w.set_layout(
        root,
        LayoutStyle {
            dir: Dir::Free,
            size: [Sizing::Fixed(48.0), Sizing::Fixed(48.0)],
            ..Default::default()
        },
    );
    bell_at(w, root, log, false);
}

pub fn toolbar_bell(w: &mut World, parent: NodeIdx, log: &Rc<Log>) -> NodeIdx {
    let slot = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default().fixed(toolbar::SIDE, toolbar::SIDE)
        },
        Visual::NONE,
    );
    bell_at(w, slot, log, true)
}

fn bell_at(w: &mut World, root: NodeIdx, log: &Rc<Log>, in_toolbar: bool) -> NodeIdx {
    let (top, scale) = if in_toolbar {
        (0.0, toolbar::SCALE)
    } else {
        (BELL_BUTTON_TOP, 1.0)
    };
    let mut hl = LayoutStyle::row();
    hl.free_pos = [0.0, top];
    let holder = w.node(root, NodeKind::Box, hl, Visual::NONE);
    let l = log.clone();
    let item = Some(w.rows.item[root as usize]);
    let toggle = move |w: &mut World| {
        let op = if w.peek(l.panel_open).unwrap_or(false) {
            OP_CLOSE
        } else {
            OP_OPEN
        };
        operation(w, item, op, |w| l.toggle(w));
    };
    let name = kit::tr(kit::Tr::Notifications);
    let b = if in_toolbar {
        toolbar::icon_button(w, holder, Icon::Bell, name, toggle)
    } else {
        icon::icon_button(w, holder, Icon::Bell, name, toggle)
    };
    let l = log.clone();
    w.effect(move |w| {
        let n = w.read(l.rows).1.len();
        let name: Arc<str> = if n == 0 {
            kit::tr(kit::Tr::Notifications).into()
        } else {
            format!("{} ({n})", kit::tr(kit::Tr::Notifications)).into()
        };
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some(name),
                ..Default::default()
            },
        );
    });
    log.bell.set(Some(b));
    let side = 20.0 * scale;
    let mut gl = LayoutStyle::column()
        .fixed(side, side)
        .align(Align::Centre, Align::Centre);
    gl.free_pos = [side, top];
    let badge = w.node(root, NodeKind::Box, gl, Visual::NONE);
    let l = log.clone();
    w.bound_label(
        badge,
        LayoutStyle::default(),
        kit::text(11.0 * scale, kit::BACKGROUND),
        move |w| {
            let n = w.read(l.rows).1.len();
            if n == 0 {
                Arc::from("")
            } else {
                Arc::from(n.to_string())
            }
        },
    );
    let l = log.clone();
    w.effect(move |w| {
        let n = w.read(l.rows).1.len();
        w.set_visual(
            badge,
            if n == 0 {
                Visual::NONE
            } else {
                Visual {
                    fill: kit::INK,
                    radius: side * 0.5,
                    ..Visual::NONE
                }
            },
        );
    });
    b
}

pub(crate) fn panel(
    w: &mut World,
    item: lince_content::vocab::ItemId,
    root: NodeIdx,
    log: &Rc<Log>,
) {
    log.panel_item.set(Some(item));
    w.fill(item, Some(lince_content::vocab::CoverRect::Output));
    if let Some(it) = w.items.get_mut(&item) {
        it.body = BodyHit::None;
    }
    w.hit_dirty.insert(item);
    w.set_layout(
        root,
        LayoutStyle {
            padding: [0.0, PANEL_TOP, PANEL_RIGHT, PANEL_BOTTOM],
            ..LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .align(Align::End, Align::Start)
        },
    );
    w.set_visual(root, Visual::NONE);
    let l = log.clone();
    w.effect(move |w| {
        let open = w.get(l.panel_open);
        w.keep_tab(item, open);
        if !open {
            l.panel_close.set(None);
            return;
        }
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fixed(lince_controls::theme::size(
                    lince_controls::theme::Token::PanelWidth,
                )))
                .h(Sizing::Fill(1.0))
                .pad(16.0)
                .gap(10.0),
            kit::card_visual(),
        );
        lince_controls::look::block_input(w, col);
        let head = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        let t = w.label(
            head,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            kit::text(22.0, kit::INK),
            kit::tr(kit::Tr::Notifications),
        );
        w.semantics(
            t,
            Semantics {
                role: Role::Label,
                name: Some(kit::tr(kit::Tr::Notifications).into()),
                ..Default::default()
            },
        );
        let l2 = l.clone();
        let close = control(
            w,
            head,
            Icon::Close,
            kit::tr(kit::Tr::CloseNotifications),
            move |w| operation(w, Some(item), OP_CLOSE, |w| l2.close(w, true)),
        );
        escape_closes(w, close, &l);
        l.panel_close.set(Some(close));
        panel_content(w, col, &l);
        w.set_focus(Some(close));
    });
}

fn panel_content(w: &mut World, col: NodeIdx, log: &Rc<Log>) {
    let slot = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(10.0),
        Visual::NONE,
    );
    let l = log.clone();
    let empty = w.memo(move |w| w.read(l.rows).1.is_empty());
    let l = log.clone();
    w.effect(move |w| {
        if w.read(empty) {
            kit::label(
                w,
                slot,
                kit::SUBTITLE,
                kit::INK,
                kit::tr(kit::Tr::NoNotificationsShort),
            );
            return;
        }
        let l2 = l.clone();
        let all = control(
            w,
            slot,
            Icon::Delete,
            kit::tr(kit::Tr::DeleteNotifications),
            move |w| {
                let item = l2.panel_item.get();
                operation(w, item, OP_DELETE_ALL, |w| l2.delete_all(w));
            },
        );
        escape_closes(w, all, &l);
        let l3 = l.clone();
        let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
            card(w, list, index, &l3)
        });
        let n = w.untrack(|w| w.read(l.rows).1.len() as u32);
        let estimate = |_: u32| CARD_ESTIMATE;
        let list = w.list(
            slot,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
            Visual::NONE,
            ListDef {
                count: n,
                row_h: CARD_ESTIMATE,
                estimate: Some(&estimate),
            },
            build,
        );
        w.semantics(
            list,
            Semantics {
                role: Role::List,
                name: Some("notifications".into()),
                ..Default::default()
            },
        );
        let l4 = l.clone();
        w.effect(move |w| {
            let n = w.read(l4.rows).1.len() as u32;
            w.set_list_count(list, n);
        });
    });
}

fn newest_first(w: &mut World, log: &Log, index: Signal<u32>) -> Option<(RowKey, RecordId)> {
    let rows = w.read(log.rows).1;
    let i = w.get(index) as usize;
    (i < rows.len()).then(|| rows[rows.len() - 1 - i])
}

fn card(w: &mut World, list: NodeIdx, index: Signal<u32>, log: &Rc<Log>) -> NodeIdx {
    let row = w.owner_node(
        list,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(0.0),
        Visual::NONE,
    );
    let (card, c) = card_box(w, row, false);
    w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(10.0)),
        Visual::NONE,
    );
    let l = log.clone();
    let msg = w.bound_label(
        c,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(kit::SUBTITLE, kit::INK),
        move |w| match newest_first(w, &l, index) {
            Some((_, r)) => l.text_of(w, r, l.fields.message),
            None => Arc::from(""),
        },
    );
    w.semantics(
        msg,
        Semantics {
            role: Role::Label,
            ..Default::default()
        },
    );
    let slot = w.node(
        c,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let l = log.clone();
    w.effect(move |w| {
        let Some((_, r)) = newest_first(w, &l, index) else {
            return;
        };
        let (source, message) = (
            l.text_of(w, r, l.fields.source),
            l.text_of(w, r, l.fields.message),
        );
        if &*source == UPDATE_SOURCE {
            open_information(w, slot, &l);
        } else {
            let a = w.label(
                slot,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                kit::text(kit::BODY, kit::INK),
                advice(&source, &message),
            );
            w.semantics(
                a,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
        }
    });
    let l = log.clone();
    seen_slot(w, c, log, move |w| newest_first(w, &l, index).map(|x| x.1));
    let l = log.clone();
    let del = control(
        w,
        card,
        Icon::Delete,
        kit::tr(kit::Tr::DeleteNotification),
        move |w| {
            if let Some((k, r)) = w.untrack(|w| newest_first(w, &l, index)) {
                let item = l.panel_item.get();
                operation(w, item, OP_DELETE, |w| l.delete(w, k, r));
            }
        },
    );
    escape_closes(w, del, log);
    w.semantics(
        row,
        Semantics {
            role: Role::ListItem,
            ..Default::default()
        },
    );
    row
}

pub(crate) fn toasts(
    w: &mut World,
    item: lince_content::vocab::ItemId,
    root: NodeIdx,
    log: &Rc<Log>,
) {
    log.toasts_item.set(Some(item));
    if let Some(it) = w.items.get_mut(&item) {
        it.body = BodyHit::None;
    }
    w.set_layout(
        root,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .align(Align::Start, Align::End),
    );
    let stack = w.node(
        root,
        NodeKind::Scroll,
        LayoutStyle::column().w(Sizing::Fill(1.0)).scroll_y().gap(8.0),
        Visual::NONE,
    );
    w.scroll_stick_end(stack, true);
    let l = log.clone();
    let l2 = log.clone();
    kit::keyed(
        w,
        stack,
        move |w| {
            let present: Vec<RowKey> = w.read(l.rows).1.into_iter().map(|x| x.0).collect();
            w.get(l.toasts)
                .into_iter()
                .filter(|k| present.contains(k))
                .collect()
        },
        move |w, parent, key| toast(w, parent, key, &l2),
    );
}

fn toast(w: &mut World, parent: NodeIdx, key: RowKey, log: &Rc<Log>) -> NodeIdx {
    let (card, b) = card_box(w, parent, true);
    let sub = log.sub;
    let record = move |w: &mut World| -> Option<RecordId> {
        w.store
            .subs
            .get(&sub)
            .map(|s| s.records.get(&key).copied().unwrap_or(key))
    };
    let r = record(w).unwrap_or(key);
    let l = log.clone();
    let msg = w.bound_label(
        b,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(kit::SUBTITLE, kit::INK),
        move |w| l.text_of(w, r, l.fields.message),
    );
    w.semantics(
        msg,
        Semantics {
            role: Role::Label,
            ..Default::default()
        },
    );
    let source = log.text_of(w, r, log.fields.source);
    if &*source == UPDATE_SOURCE {
        open_information(w, b, log);
    }
    seen_slot(w, b, log, move |_| Some(r));
    let l = log.clone();
    control(
        w,
        card,
        Icon::Close,
        kit::tr(kit::Tr::CloseToast),
        move |w| {
            let item = l.toasts_item.get();
            operation(w, item, OP_CLOSE_TOAST, |w| {
                l.close_toast(w, key, Some(card))
            });
        },
    );
    let l = log.clone();
    w.effect(move |w| {
        let m = l.text_of(w, r, l.fields.message);
        w.semantics(
            card,
            Semantics {
                role: Role::Group,
                name: Some(m),
                live: Some(Live::Polite),
                ..Default::default()
            },
        );
    });
    card
}
