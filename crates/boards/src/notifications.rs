//! Notifications (`05ac` §4, `05k`; parity N1–N65).
//!
//! The log is the backend's: the last 64 notices, a repeat merged into its notice (its count goes
//! up and it becomes the newest), kept across restarts. It reaches Content as the rows of one live
//! query, [`BoardQuery::Notices`](crate::queries::BoardQuery::Notices), one row per notice with the fields `source`, `message`, `occurrences` and
//! `last_seen` (DECISIONS B-09): a new notice is an insert at the newest end, a repeat a move there
//! and a patch of `occurrences`, a deletion or an eviction a removal. What the interface adds is
//! view state, kept in a [`Log`] outside every item's rows: which toasts are shown, which notices
//! were deleted here and not yet confirmed, whether the panel is open.
//!
//! Three ordinary elements show it, each pinned to the screen (`05u` #38): the bell with its badge
//! in the canvas corner controls ([`Kind::NotificationBell`](crate::Kind)), the panel
//! (`NotificationPanel`) and the toast stack (`NotificationToasts`). Nothing runs while nothing
//! changes: a notice arriving or repeating costs its row, its toast and the badge.

use crate::kit;
use lince_content::bus::{FieldId, RecordId, RowKey, SubDemand, SubId};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{EventName, Memo, RtExt, ScopeId, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::world::{BodyHit, World};
use lince_controls::icon::{self, Icon};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The fields each notice row carries.
pub const FIELDS: [&str; 4] = ["source", "message", "occurrences", "last_seen"];
/// Notices the log keeps (N34).
pub const LOG_LEN: u32 = 64;
/// The source of the "a new version is available" notice, whose card offers "Open Information".
pub const UPDATE_SOURCE: &str = "cell::update_available";
/// Emitted by "Open Information" (N17): the shell opens edit mode at Information.
pub const OPEN_INFORMATION: &str = "open-information";
/// Emitted when the panel opens (N6): edit mode closes.
pub const PANEL_OPENED: &str = "notifications-opened";
/// Heard from the shell when edit mode opens (N6): the panel closes.
pub const EDIT_MODE_OPENED: &str = "edit-mode-opened";
/// The toast stack's width (N23); the Program places it 16 px from the left and 64 px from the
/// bottom, at most 94 % wide and 60 % high.
pub const TOAST_WIDTH: f32 = 376.0;
/// The panel's natural width, the "Panel width" token's default (N7): the size the Program pins
/// its element at before it covers the output; the card itself takes the token.
pub const PANEL_WIDTH: f32 = 420.0;
/// The panel's card: 12 px below the output's top, 16 px from its right (N7).
pub const PANEL_TOP: f32 = 12.0;
pub const PANEL_RIGHT: f32 = 16.0;
/// Where the bell's button starts in its 48 px element (its holder's offset in [`bell`]).
pub const BELL_BUTTON_TOP: f32 = 8.0;
/// The bell's element ends this far above the output's bottom: the Program's pin, level with the
/// toolbar's controls (the toolbar's padding).
pub const BELL_BOTTOM: f32 = 4.0;
/// The panel's card ends 8 px above the bell's button, as the product's.
pub const PANEL_BOTTOM: f32 = BELL_BOTTOM + 48.0 - BELL_BUTTON_TOP + 8.0;
/// The estimated height of a panel card before it is laid out.
const CARD_ESTIMATE: f32 = 132.0;

/// The settings of a notifications item: the subscription of the notice log, shared by the
/// bell, the panel and the toasts of one session.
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

/// The notice log as the interface shows it: the backend's rows and the view state kept apart
/// from every item (it survives the bell, the panel and the toasts being released and rebuilt).
pub struct Log {
    pub sub: SubId,
    scope: ScopeId,
    fields: Fields,
    /// Notices deleted here whose removal the backend has not confirmed yet: hidden at once.
    hidden: Signal<Vec<RowKey>>,
    /// Notices whose toast is shown, oldest first.
    pub toasts: Signal<Vec<RowKey>>,
    pub panel_open: Signal<bool>,
    /// Whether the first answer has arrived, and the notices shown (row key, Record), oldest
    /// first: the log without the hidden ones.
    rows: Memo<(bool, Vec<(RowKey, RecordId)>)>,
    /// The occurrence count at which each notice last toasted or had its toast closed.
    toasted_at: RefCell<FxHashMap<RowKey, i64>>,
    /// The first answer has been taken: notices present then do not toast (N22).
    primed: Cell<bool>,
    /// The bell's button, where focus returns when the panel closes (N9).
    bell: Cell<Option<NodeIdx>>,
    /// The panel's "Close notifications", where focus goes when a focused toast closes (N30).
    panel_close: Cell<Option<NodeIdx>>,
    panel_opened: EventName,
    open_information: EventName,
    /// The panel's and the toast stack's items: the operations their controls perform are theirs.
    panel_item: Cell<Option<lince_content::vocab::ItemId>>,
    toasts_item: Cell<Option<lince_content::vocab::ItemId>>,
}

/// The named operations of the notifications that the tutorial and inspection see (N60, N61): a
/// control checks [`World::operation_allowed`] before it acts and reports what it did.
pub const OP_OPEN: &str = "open the notifications panel";
pub const OP_CLOSE: &str = "close the notifications panel";
pub const OP_CLOSE_TOAST: &str = "close a notification toast";
pub const OP_DELETE: &str = "delete a notification";
pub const OP_DELETE_ALL: &str = "delete all notifications";

/// Performs `f` as operation `op` of `item`: nothing while the tutorial forbids it; reported after.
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
    /// The log of subscription `sub`, its query opened, its view state in `scope` (outside every
    /// item).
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

    /// The computations the log keeps while the session lives: which toasts show, the hidden
    /// notices the backend has removed, and edit mode closing the panel.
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

    /// The notices shown, oldest first.
    pub fn shown(&self, w: &mut World) -> Vec<(RowKey, RecordId)> {
        w.read(self.rows).1
    }

    /// Opens the panel, or closes it (N5).
    pub fn toggle(&self, w: &mut World) {
        if w.peek(self.panel_open).unwrap_or(false) {
            self.close(w, false);
        } else {
            w.set(self.panel_open, true);
            w.emit(self.scope, self.panel_opened, Rc::new(()));
        }
    }

    /// Closes the panel; the notices stay (N10). With `focus_bell`, the keyboard goes back to the
    /// bell (N9).
    pub fn close(&self, w: &mut World, focus_bell: bool) {
        w.set(self.panel_open, false);
        if focus_bell && let Some(b) = self.bell.get().filter(|b| w.rows.is_live(*b)) {
            w.set_focus(Some(b));
        }
    }

    /// Closes a notice's toast: the notice stays in the panel, the badge and the history (N26).
    /// A focused toast hands the keyboard to the open panel, otherwise to nothing (N30).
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

    /// Deletes a notice: gone at once from the panel, the badge and the toasts; the backend's
    /// log removes it (N19, N37).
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

    /// Deletes every notice (N14).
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

/// Whether `n` is `ancestor` or inside it.
fn is_within(w: &World, mut n: NodeIdx, ancestor: NodeIdx) -> bool {
    while n != lince_content::rows::NIL {
        if n == ancestor {
            return true;
        }
        n = w.rows.parent[n as usize];
    }
    false
}

/// The line of advice under a notice in the panel: the first rule that matches (N50–N59).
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

/// "Seen N times" (N18), present only from the second occurrence: a row in the wrong state
/// takes no space.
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

/// "Open Information" for an update notice (N17, N25): emits the event the shell opens edit mode
/// on, and closes the panel.
fn open_information(w: &mut World, parent: NodeIdx, log: &Rc<Log>) {
    let l = log.clone();
    let from = w.current_scope();
    information_button(w, parent, kit::tr(kit::Tr::OpenInformation), move |w| {
        w.emit(from, l.open_information, Rc::new(()));
        l.close(w, false);
    });
}

/// "Open Information", as the product's: a bordered button on the panel background, 10 × 7 px
/// padding, a 15 px label.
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

/// A control of the notifications (close, delete, delete all), as the product's: an icon button,
/// named and tooltipped by `s`.
fn control(
    w: &mut World,
    parent: NodeIdx,
    icon: Icon,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    icon::icon_button(w, parent, icon, s, f)
}

/// A card of the panel or a toast: the message and what goes under it in a column, the card's
/// control at its end, 8 px apart, 12 px padding. Returns the card and its column.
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

/// Escape (with the keyboard on a control of the panel) closes it and gives the keyboard back to
/// the bell (N9).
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

/// The bell with its badge (N1–N5): 48 × 48, the bell a 40 × 40 button whose name carries the
/// count, the badge on its top-right corner.
pub(crate) fn bell(w: &mut World, root: NodeIdx, log: &Rc<Log>) {
    w.set_layout(
        root,
        LayoutStyle {
            dir: Dir::Free,
            size: [Sizing::Fixed(48.0), Sizing::Fixed(48.0)],
            ..Default::default()
        },
    );
    let mut hl = LayoutStyle::row();
    hl.free_pos = [0.0, BELL_BUTTON_TOP];
    let holder = w.node(root, NodeKind::Box, hl, Visual::NONE);
    let l = log.clone();
    let item = Some(w.rows.item[root as usize]);
    let b = icon::icon_button(
        w,
        holder,
        Icon::Bell,
        kit::tr(kit::Tr::Notifications),
        move |w| {
            let op = if w.peek(l.panel_open).unwrap_or(false) {
                OP_CLOSE
            } else {
                OP_OPEN
            };
            operation(w, item, op, |w| l.toggle(w));
        },
    );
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
    let mut gl = LayoutStyle::column()
        .fixed(20.0, 20.0)
        .align(Align::Centre, Align::Centre);
    gl.free_pos = [20.0, 8.0];
    let badge = w.node(root, NodeKind::Box, gl, Visual::NONE);
    let l = log.clone();
    w.bound_label(
        badge,
        LayoutStyle::default(),
        kit::text(11.0, kit::BACKGROUND),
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
                    radius: 10.0,
                    ..Visual::NONE
                }
            },
        );
    });
}

/// The panel (N6–N20): placed by the Stage at the top right; closed, it draws nothing and takes
/// no input. Open, it holds the heading, "Close notifications", and either "No notifications." or
/// "Delete all notifications" and the cards, newest first, in one continuous list.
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

/// The notice at list position `index`, newest first.
fn newest_first(w: &mut World, log: &Log, index: Signal<u32>) -> Option<(RowKey, RecordId)> {
    let rows = w.read(log.rows).1;
    let i = w.get(index) as usize;
    (i < rows.len()).then(|| rows[rows.len() - 1 - i])
}

/// A card of the panel (N15–N19).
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

/// The toast stack (N21–N33): placed by the Stage at the bottom left; only its toasts take
/// input. Oldest at the top, newest at the bottom, 8 px apart; a stack taller than its placement
/// scrolls, staying at its end.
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
    let stack = w.node(
        root,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .scroll_y()
            .align(Align::Start, Align::End)
            .gap(8.0),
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

/// One toast (N25): the message, "Open Information" for an update notice, "Seen N times" from
/// the second occurrence, and "Close notification toast". A repeat re-uses it: only its count
/// changes, and it moves to the bottom (N28).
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
