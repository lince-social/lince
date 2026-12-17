//! The boards (`lince-boards`) in the program (P-69): installed once in Content, their
//! notification elements seeded into every workspace as ordinary pinned placements (`05u` #38,
//! P-31's rule: once, so a removed one stays removed), their components added from the store and saved
//! with their view state, today's date and the shown workspace's Protein Areas given to them.
//!
//! - **The notification elements**: the bell with its badge, revealed by the corner mark with the
//!   toolbar and placed after the toolbar's controls (N1); the panel at the top right, 16 px from
//!   the right and 12 px from the top (N7), above the toolbar and the edit panel; the toasts at
//!   the bottom left, 16 px from the left and 64 px from the bottom (N23), under the edit panel
//!   (N29). Each workspace has its own three, all sharing one notice log (N33). They are restored
//!   and declared through the additions' path (`store::restorable`, `store::declare_in`) like any
//!   saved placement of a native kind.
//! - **The components the store adds**: the calendar (C72), the assertion view (A45) and the ontology
//!   (O1). The calendar's settings (C74) and the assertion view's Protein and chosen assertion
//!   (A41) are saved as settings of their placements (`saving`), and a saved one comes back with
//!   them; settings that do not read come back as a new item's (C75, A42).
//! - **Today** (`Boards::set_today`) at start and at local midnight, through one Content timer;
//!   **the Areas a calendar links** (`Boards::set_areas`, C54): the Protein Areas declared in the
//!   workspace the first output shows.
//! - **Events between components** (`05ac` §4): opening edit mode closes the panel and opening the panel
//!   closes edit mode (N6); "Open Information" opens edit mode at Information (N17).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use lince_boards::assertions::view::ViewDef;
use lince_boards::calendar::{AreaRef, CalendarDef};
use lince_boards::notifications::{self, NoticesDef};
use lince_boards::ontology::OntologyDef;
use lince_boards::{Boards, Kind};
use lince_content::bus::SubId;
use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::{ShellEvent, World};
use lince_scene::{
    Content, NewPlacement, Pid, Pin, Placement, Scene, SceneOp, Summary, Text, Value, Visibility,
    WorldPos, ZAt,
};

use crate::saving::Settings;

/// The saved scene's kinds of the boards' items (`Content::Native`).
pub const BELL: &str = "boards.notification-bell";
pub const PANEL: &str = "boards.notification-panel";
pub const TOASTS: &str = "boards.notification-toasts";
pub const CALENDAR: &str = "boards.calendar";
pub const ASSERTIONS: &str = "boards.assertions";
pub const ONTOLOGY: &str = "boards.ontology";
/// The call window (Boards' B-51): opened by the threads' call bars (`open-call`).
pub const CALL: &str = "boards.call-window";

/// The workspace settings that say its notification elements, and its call window, were seeded.
pub const SEEDED: &str = "notifications.seeded";
pub const CALL_SEEDED: &str = "communication.seeded";

/// The bell's box: its 40 px button and the badge on its top-right corner (N3).
pub const BELL_SIZE: [f32; 2] = [48.0, 48.0];
/// The panel's box: its width (N7) and a height that fits a 768 px output under the 12 px margin;
/// the user resizes it like any element.
pub const PANEL_SIZE: [f32; 2] = [notifications::PANEL_WIDTH, 640.0];
/// The toasts' box: their width (N23) and about 60 % of a 768–1080 px output's height (they
/// scroll past it).
pub const TOASTS_SIZE: [f32; 2] = [notifications::TOAST_WIDTH, 480.0];
/// The panel above the toolbar and the edit panel (N7), under tooltips.
pub const PANEL_LAYER: u8 = lince_wire::screen::layer::MENU;
/// The toasts above the corner controls and under the edit panel (N29).
pub const TOASTS_LAYER: u8 = lince_wire::screen::layer::CORNER + 1;
/// The call window: 500 px wide (B-51), as high as the notifications panel; it draws nothing while
/// closed. In the panels' layer, under the notifications panel when both are open.
pub const CALL_SIZE: [f32; 2] = [500.0, 640.0];
pub const CALL_LAYER: u8 = lince_wire::screen::layer::PANEL;
/// The bell's hide delay after the pointer leaves, the toolbar's (CC).
const HIDE_MS: u32 = 1_000;

/// The bell's pin: the bottom-left, 6 px after the toolbar's last control, its button level with
/// the toolbar's controls (4 px above the bottom).
pub fn bell_pin() -> Pin {
    use lince_workspace::toolbar::{GAP, PAD, SIZE};
    Pin {
        anchor: [0.0, 1.0],
        offset: [SIZE[0] - PAD + GAP, -PAD],
        scale: 1.0,
    }
}

/// The panel's pin: 16 px from the right, 12 px from the top (N7).
pub fn panel_pin() -> Pin {
    Pin {
        anchor: [1.0, 0.0],
        offset: [-16.0, 12.0],
        scale: 1.0,
    }
}

/// The toasts' pin: 16 px from the left, 64 px from the bottom (N23).
pub fn toasts_pin() -> Pin {
    Pin {
        anchor: [0.0, 1.0],
        offset: [16.0, -64.0],
        scale: 1.0,
    }
}

/// Whether `kind` is one of the boards' notification elements.
pub fn is_default(kind: &str) -> bool {
    matches!(kind, BELL | PANEL | TOASTS)
}

/// Whether `kind` is the call window.
pub fn is_call(kind: &str) -> bool {
    kind == CALL
}

/// Whether `kind` is a kind of the boards the Program builds (the call window included).
pub fn is_kind(kind: &str) -> bool {
    is_default(kind) || matches!(kind, CALL | CALENDAR | ASSERTIONS | ONTOLOGY)
}

/// A default element of workspace `workspace`: pinned, layered, shown by its rule.
fn element(
    workspace: Pid,
    kind: &str,
    title: &str,
    pin: Pin,
    natural: [f32; 2],
    layer: u8,
    visibility: Visibility,
) -> SceneOp {
    let mut p = Placement::new(
        Pid::generate(),
        workspace,
        Content::Native {
            kind: Text::from(kind),
        },
        WorldPos::ORIGIN,
        natural,
    );
    p.pin = Some(pin);
    p.layer = layer;
    p.visibility = visibility;
    p.summary = Summary {
        title: Text::from(title),
        colour: 0,
        accent: 0,
        icon: 0,
    };
    SceneOp::AddPlacement(Box::new(NewPlacement {
        placement: p,
        at: ZAt::Top,
        area: None,
        settings: Vec::new(),
    }))
}

/// The ops that give workspace `workspace` its notification elements, with the marker that says
/// so: the bell revealed by `corner` (its corner mark; shown always without one), the panel and
/// the toasts shown always — closed, the panel draws nothing and takes no input, and the toasts
/// take input only on a toast.
pub fn seed_ops(workspace: Pid, corner: Option<Pid>) -> Vec<SceneOp> {
    let bell = corner.map_or(Visibility::Always, |trigger| Visibility::Reveal {
        trigger,
        hide_ms: HIDE_MS,
    });
    vec![
        element(
            workspace,
            BELL,
            "Notifications",
            bell_pin(),
            BELL_SIZE,
            lince_wire::screen::layer::CORNER,
            bell,
        ),
        element(
            workspace,
            PANEL,
            "Notifications panel",
            panel_pin(),
            PANEL_SIZE,
            PANEL_LAYER,
            Visibility::Always,
        ),
        element(
            workspace,
            TOASTS,
            "Notification toasts",
            toasts_pin(),
            TOASTS_SIZE,
            TOASTS_LAYER,
            Visibility::Always,
        ),
        SceneOp::Setting {
            pid: workspace,
            key: Text::from(SEEDED),
            value: Some(Value::Bool(true)),
        },
    ]
}

/// The ops that give workspace `workspace` its call window, with its marker: shown always (closed,
/// it draws nothing and takes no input), pinned at the top right like the notifications panel.
pub fn call_ops(workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    vec![
        element(
            workspace,
            CALL,
            "Call",
            panel_pin(),
            CALL_SIZE,
            CALL_LAYER,
            Visibility::Always,
        ),
        SceneOp::Setting {
            pid: workspace,
            key: Text::from(CALL_SEEDED),
            value: Some(Value::Bool(true)),
        },
    ]
}

/// The persistent id of workspace `workspace`'s bell, if it has one.
pub fn bell_pid(scene: &Scene, workspace: Pid) -> Option<Pid> {
    let ws = scene.workspaces.get(&workspace)?;
    ws.z_order.iter().copied().find(|pid| {
        scene
            .placements
            .get(pid)
            .is_some_and(|p| matches!(&p.content, Content::Native { kind } if &**kind == BELL))
    })
}

/// The calendar's settings (C74).
pub mod key {
    pub const YEAR: &str = "calendar.year";
    pub const MONTH: &str = "calendar.month";
    pub const START: &str = "calendar.start";
    pub const END: &str = "calendar.end";
    pub const SETTING_END: &str = "calendar.setting-end";
    /// The linked Protein Area: its name and query.
    pub const AREA: &str = "calendar.area";
    pub const ZONE: &str = "calendar.zone";
    /// The assertion view's Protein (A6) and its chosen assertion: concept id and name (A41).
    pub const QUERY: &str = "assertions.query";
    pub const CHOSEN: &str = "assertions.chosen";
}

/// The longest zone name and link part kept (C75: a link of 1–128 bytes).
const ZONE_MAX: usize = 64;
const LINK_MAX: usize = 128;
/// The longest Protein and assertion part kept.
const QUERY_MAX: usize = 64 * 1024;
const PART_MAX: usize = 4_096;

fn setting<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a Value> {
    settings.iter().find(|(k, _)| &**k == key).map(|(_, v)| v)
}

fn int(settings: &[(Text, Value)], key: &str) -> Option<i64> {
    match setting(settings, key) {
        Some(Value::Int(v)) => Some(*v),
        _ => None,
    }
}

fn text<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a str> {
    match setting(settings, key) {
        Some(Value::Text(t)) => Some(&**t),
        _ => None,
    }
}

/// Two texts of a list setting, each within `max` bytes and not empty.
fn pair(settings: &[(Text, Value)], key: &str, max: usize) -> Option<(Arc<str>, Arc<str>)> {
    let Some(Value::List(l)) = setting(settings, key) else {
        return None;
    };
    match &l[..] {
        [Value::Text(a), Value::Text(b)]
            if !a.is_empty() && !b.is_empty() && a.len() <= max && b.len() <= max =>
        {
            Some((Arc::from(&**a), Arc::from(&**b)))
        }
        _ => None,
    }
}

/// A day count a calendar can show: years 1–9999.
fn day(v: i64) -> Option<i32> {
    (-719_162..=2_932_896).contains(&v).then_some(v as i32)
}

/// A calendar's definition from its saved settings (C74); what does not read is a new
/// calendar's (C75: the current month, "UTC", no Area, no period).
pub fn calendar_def(settings: &[(Text, Value)], sub: SubId) -> CalendarDef {
    let mut d = CalendarDef::new(sub);
    if let (Some(y), Some(m)) = (int(settings, key::YEAR), int(settings, key::MONTH))
        && (1..=9_999).contains(&y)
        && (1..=12).contains(&m)
    {
        d.month = Some((y as i32, m as u32));
    }
    let start = int(settings, key::START).and_then(day);
    let end = int(settings, key::END).and_then(day);
    if !matches!((start, end), (Some(s), Some(e)) if s > e) {
        (d.start, d.end) = (start, end);
    }
    d.setting_end = matches!(setting(settings, key::SETTING_END), Some(Value::Bool(true)));
    d.area = pair(settings, key::AREA, LINK_MAX).map(|(name, query)| AreaRef { name, query });
    if let Some(z) = text(settings, key::ZONE).filter(|z| !z.is_empty() && z.len() <= ZONE_MAX) {
        d.zone = Arc::from(z);
    }
    d
}

/// A calendar's settings to save (C74), keys in a fixed order.
pub fn calendar_settings(d: &CalendarDef) -> Settings {
    let mut s = Vec::with_capacity(7);
    if let Some((y, m)) = d.month {
        s.push((Text::from(key::YEAR), Value::Int(i64::from(y))));
        s.push((Text::from(key::MONTH), Value::Int(i64::from(m))));
    }
    if let Some(v) = d.start {
        s.push((Text::from(key::START), Value::Int(i64::from(v))));
    }
    if let Some(v) = d.end {
        s.push((Text::from(key::END), Value::Int(i64::from(v))));
    }
    if d.setting_end {
        s.push((Text::from(key::SETTING_END), Value::Bool(true)));
    }
    if let Some(a) = &d.area {
        s.push((
            Text::from(key::AREA),
            Value::List(Arc::from([
                Value::Text(Text::from(&*a.name)),
                Value::Text(Text::from(&*a.query)),
            ])),
        ));
    }
    s.push((Text::from(key::ZONE), Value::Text(Text::from(&*d.zone))));
    s
}

/// A new assertion view's Protein (A6, "Assertion list"): every Record, no order, at most 100.
pub fn assertion_query() -> Arc<str> {
    Arc::from(r#"{"source":"record","limit":100}"#)
}

/// An assertion view's definition from its saved settings (A41); without a Protein that reads,
/// a new view's (A42).
pub fn view_def(settings: &[(Text, Value)], sub: SubId) -> ViewDef {
    let query = text(settings, key::QUERY)
        .filter(|q| !q.is_empty() && q.len() <= QUERY_MAX)
        .map_or_else(assertion_query, Arc::from);
    ViewDef {
        sub,
        query,
        chosen: pair(settings, key::CHOSEN, PART_MAX),
    }
}

/// An assertion view's settings to save (A41).
pub fn view_settings(query: &str, chosen: Option<&(Arc<str>, Arc<str>)>) -> Settings {
    let mut s = vec![(Text::from(key::QUERY), Value::Text(Text::from(query)))];
    if let Some((id, name)) = chosen {
        s.push((
            Text::from(key::CHOSEN),
            Value::List(Arc::from([
                Value::Text(Text::from(&**id)),
                Value::Text(Text::from(&**name)),
            ])),
        ));
    }
    s
}

/// The settings a new item of a boards' store kind starts with: a new assertion view's Protein
/// (the others start empty).
pub fn starting_settings(kind: &str) -> Settings {
    match kind {
        ASSERTIONS => view_settings(&assertion_query(), None),
        _ => Vec::new(),
    }
}

/// Days from 0001-01-01 to 1970-01-01 (proleptic Gregorian).
const EPOCH_FROM_CE: i32 = 719_163;
/// The longest wait between two looks at the date: the Content clock stops while the machine
/// sleeps, so a midnight slept through is seen within this after waking.
const DATE_CHECK_NS: u64 = 3_600_000_000_000;

/// The local date as days since 1970-01-01, and how long until the next local midnight (at most
/// [`DATE_CHECK_NS`]; a midnight that does not exist in the zone is looked for an hour later).
pub fn local_today() -> (i32, u64) {
    use chrono::{Datelike, TimeZone};
    let now = chrono::Local::now();
    let today = now.date_naive();
    let next = today
        .succ_opt()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .and_then(|m| chrono::Local.from_local_datetime(&m).earliest());
    let wait = next
        .and_then(|n| (n - now).num_nanoseconds())
        .and_then(|ns| u64::try_from(ns).ok())
        .map_or(DATE_CHECK_NS, |ns| ns.clamp(1_000_000, DATE_CHECK_NS));
    (today.num_days_from_ce() - EPOCH_FROM_CE, wait)
}

/// Sets today and looks again at the next local midnight.
fn keep_today(w: &mut World, boards: Boards) {
    let (today, wait) = local_today();
    boards.set_today(w, today);
    w.after(wait, move |w| keep_today(w, boards));
}

/// The boards as the Program installed them, a World extension.
pub struct Installed {
    pub boards: Boards,
    /// The notice log's subscription, shared by every bell, panel and toast stack (N33).
    pub notices: SubId,
    /// Each bell declared: its Stage workspace and item ("Always show controls" sets its rule).
    bells: RefCell<Vec<(u8, ItemId)>>,
    /// Each Protein Area declared: its Stage workspace, item and reference (C54).
    areas: RefCell<Vec<(u8, ItemId, Pid, AreaRef)>>,
    areas_changed: lince_content::reactive::Signal<()>,
    /// The Stage workspace the first output shows.
    shown: Cell<u8>,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Installed")
            .field("notices", &self.notices)
            .field("shown", &self.shown)
            .finish_non_exhaustive()
    }
}

/// Installs the boards in Content: today kept, the events between the boards and the workspace
/// components wired; `shown` is the Stage workspace the first output shows. The field catalogue must
/// name `lince_boards::FIELDS` already (`fields::FIELDS` does).
pub fn install(w: &mut World, shown: u8) -> Rc<Installed> {
    let boards = Boards::install(w);
    let notices = w.own_sub();
    let installed = Rc::new(Installed {
        boards: boards.clone(),
        notices,
        bells: RefCell::new(Vec::new()),
        areas: RefCell::new(Vec::new()),
        areas_changed: w.signal(()),
        shown: Cell::new(shown),
    });
    w.set_ext(installed.clone());
    install_hosts(w, &boards);
    keep_today(w, boards);
    let root = w.rt.root();
    let edit_opened = w.rt.event_name(notifications::EDIT_MODE_OPENED);
    w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
        if let ShellEvent::Mode { edit: true } = ev {
            w.emit(root, edit_opened, Rc::new(()));
        }
    }));
    let panel_opened = w.rt.event_name(notifications::PANEL_OPENED);
    w.within(root, |w| {
        w.listen(panel_opened, |w, _| w.set_edit_mode(false));
    });
    let information = w.rt.event_name(notifications::OPEN_INFORMATION);
    w.within(root, |w| {
        w.listen(information, |w, _| {
            if let Some(p) = w.ext::<crate::store::Placing>() {
                let panel = p.workspace.panel_state();
                w.set(panel.tab, lince_workspace::edit::Tab::Information);
            }
            w.set_edit_mode(true);
        });
    });
    let close = w.rt.event_name(lince_boards::calendar::CLOSE_ITEM);
    w.within(root, |w| {
        w.listen(close, |w, m| {
            let Some(&item) = m.payload.downcast_ref::<ItemId>() else {
                return;
            };
            if let Some(p) = w.ext::<crate::store::Placing>() {
                p.workspace.ask_delete(w, vec![item]);
            }
        });
    });
    installed
}

/// The assertion editor for the components that host it (`lince_component_hosts`, P-74): Boards' own
/// functions in the hosts' shapes — the saved-mode editor of a Record (the Record card, the full
/// Record view) and the draft-mode editor of a creation form, whose entries the host reads as
/// plain JSON.
fn install_hosts(w: &mut World, boards: &Boards) {
    use lince_boards::assertions::editor;
    use lince_component_hosts::{AssertionDraft, AssertionDraftHandle, AssertionEditor};
    struct Draft(Rc<editor::Draft>);
    impl AssertionDraftHandle for Draft {
        fn take_json(&self, w: &mut World) -> Result<Vec<String>, Arc<str>> {
            self.0.take_json(w)
        }
        fn set_disabled(&self, w: &mut World, on: bool) {
            self.0.set_disabled(w, on);
        }
        fn clear(&self, w: &mut World) {
            self.0.clear(w);
        }
        fn entries(&self, w: &mut World) -> Vec<String> {
            self.0.entries(w).iter().map(editor::entry_json).collect()
        }
    }
    let outbox = boards.outbox();
    w.set_ext(Rc::new(AssertionEditor(Rc::new(
        move |w: &mut World, parent, record, editable| {
            editor::hosted(w, parent, record, editable, outbox.clone())
        },
    ))));
    w.set_ext(Rc::new(AssertionDraft(Rc::new(
        |w: &mut World, parent| -> Rc<dyn AssertionDraftHandle> {
            Rc::new(Draft(editor::draft(w, parent)))
        },
    ))));
    w.set_ext(Rc::new(lince_component_hosts::DatePicker(Rc::new(
        |w: &mut World, parent, record, due| {
            use lince_boards::date_picker::{DateEnd, date_button};
            date_button(
                w,
                parent,
                record,
                if due { DateEnd::Due } else { DateEnd::Start },
            );
        },
    ))));
    w.set_ext(Rc::new(lince_component_hosts::DateChoice(Rc::new(
        |w: &mut World,
         parent,
         name: &str,
         current: lince_boards::date_picker::Current,
         chosen: lince_boards::date_picker::Chosen| {
            lince_boards::date_picker::date_choice(w, parent, name, current, chosen);
        },
    ))));
    let (outbox, drafts) = (boards.outbox(), boards.drafts());
    w.set_ext(Rc::new(lince_component_hosts::ThreadsWithCatalog(Rc::new(
        move |w, parent, record, initial, changed, catalog| {
            let item = w.rows.item[parent as usize];
            let threads = w.own_sub();
            let messages = w.own_sub();
            let def = lince_boards::threads::ThreadsDef {
                record,
                threads,
                messages,
            };
            lince_boards::threads::threads_at(
                w,
                item,
                parent,
                def,
                outbox.clone(),
                drafts.clone(),
                initial,
                Some(changed),
                Some(catalog),
            );
            w.on_cleanup(move |w| {
                for sub in [threads, messages] {
                    w.unsubscribe(sub);
                }
            });
        },
    ))));
    let (outbox, drafts) = (boards.outbox(), boards.drafts());
    w.set_ext(Rc::new(lince_component_hosts::ThreadView(Rc::new(
        move |w, parent, record, thread, left| {
            let item = w.rows.item[parent as usize];
            let threads = w.own_sub();
            let messages = w.own_sub();
            let def = lince_boards::threads::ThreadsDef {
                record,
                threads,
                messages,
            };
            let handle = lince_boards::threads::thread_view(
                w,
                item,
                parent,
                def,
                outbox.clone(),
                drafts.clone(),
                thread,
                left,
            );
            w.on_cleanup(move |w| {
                for sub in [threads, messages] {
                    w.unsubscribe(sub);
                }
            });
            handle
        },
    ))));
    let (outbox, drafts) = (boards.outbox(), boards.drafts());
    let subs: RefCell<std::collections::HashMap<(ItemId, u64), (SubId, SubId)>> =
        RefCell::default();
    w.set_ext(Rc::new(lince_component_hosts::Threads(Rc::new(
        move |w: &mut World, parent, record| {
            let item = w.rows.item[parent as usize];
            let known = subs.borrow().get(&(item, record)).copied();
            let (threads, messages) = known.unwrap_or_else(|| (w.own_sub(), w.own_sub()));
            subs.borrow_mut()
                .insert((item, record), (threads, messages));
            let def = lince_boards::threads::ThreadsDef {
                record,
                threads,
                messages,
            };
            lince_boards::threads::threads(w, item, parent, def, outbox.clone(), drafts.clone());
        },
    ))));
}

/// Declares item `item` of a boards' kind, the placement `pid` with `settings`, in Stage
/// workspace `ws`: its builder from its kind and settings, its view state watched for saving;
/// false for another kind (or before the boards are installed).
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    ws: u8,
) -> bool {
    let Some(b) = w.ext::<Installed>() else {
        return false;
    };
    let notices = NoticesDef { sub: b.notices };
    let kind = match kind {
        BELL => {
            b.bells.borrow_mut().push((ws, item));
            Kind::NotificationBell(notices)
        }
        PANEL => Kind::NotificationPanel(notices),
        TOASTS => Kind::NotificationToasts(notices),
        CALL => {
            lince_workspace::kamalie_room::register_call_panel(w, ws, item);
            Kind::CallWindow(lince_boards::communication::CallDef)
        }
        CALENDAR => {
            let def = calendar_def(settings, w.own_sub());
            let (boards, d) = (b.boards.clone(), def.clone());
            crate::saving::watch(
                w,
                item,
                pid,
                settings,
                Rc::new(move |w: &mut World, item| {
                    calendar_settings(&boards.calendar(w, item, &d).saved(w, d.sub))
                }),
            );
            Kind::Calendar(def)
        }
        ASSERTIONS => {
            let def = view_def(settings, w.own_sub());
            let (boards, d) = (b.boards.clone(), def.clone());
            crate::saving::watch(
                w,
                item,
                pid,
                settings,
                Rc::new(move |w: &mut World, item| {
                    let st = boards.assertion_view(w, item, &d);
                    let chosen = w.peek(st.chosen).flatten();
                    let query = w.peek(st.query).unwrap_or_else(|| d.query.clone());
                    view_settings(&query, chosen.as_ref())
                }),
            );
            Kind::AssertionView(def)
        }
        ONTOLOGY => {
            let sub = w.own_sub();
            for _ in 1..8 {
                w.own_sub();
            }
            Kind::Ontology(OntologyDef { sub })
        }
        _ => return false,
    };
    w.add_item(item, title, b.boards.builder(kind));
    true
}

/// The bell declared in Stage workspace `ws`, if any.
pub fn bell_of(w: &World, ws: u8) -> Option<ItemId> {
    w.ext::<Installed>().and_then(|b| {
        b.bells
            .borrow()
            .iter()
            .find(|(s, _)| *s == ws)
            .map(|(_, i)| *i)
    })
}

/// A Protein Area declared in Stage workspace `ws` (item `item`, titled `title`, its query): a
/// calendar there can link it (C54).
pub fn note_area(w: &mut World, ws: u8, item: ItemId, pid: Pid, title: &str, query: &str) {
    let Some(b) = w.ext::<Installed>() else {
        return;
    };
    let name = if title.is_empty() {
        "Area of influence"
    } else {
        title
    };
    b.areas.borrow_mut().retain(|(_, i, _, _)| *i != item);
    b.areas.borrow_mut().push((
        ws,
        item,
        pid,
        AreaRef {
            name: Arc::from(name),
            query: Arc::from(query),
        },
    ));
    w.notify(b.areas_changed.id);
    if ws == b.shown.get() {
        set_areas(w, &b);
    }
}

/// The first output shows Stage workspace `ws` now: its Protein Areas are the ones a calendar
/// links.
pub fn shown(w: &mut World, ws: u8) {
    let Some(b) = w.ext::<Installed>() else {
        return;
    };
    if b.shown.replace(ws) != ws {
        set_areas(w, &b);
    }
}

pub fn map_sources(w: &mut World, item: ItemId, ws: u8) -> Vec<lince_spaces::map::feed::Area> {
    let Some(b) = w.ext::<Installed>() else {
        return vec![];
    };
    w.get(b.areas_changed);
    b.areas
        .borrow()
        .iter()
        .filter(|(s, other, ..)| *s == ws && w.cell_source(*other) == w.cell_source(item))
        .map(|(_, _, pid, a)| lince_spaces::map::feed::Area {
            id: pid.to_string(),
            name: a.name.to_string(),
            query: a.query.clone(),
        })
        .collect()
}

fn set_areas(w: &mut World, b: &Installed) {
    let ws = b.shown.get();
    let areas: Vec<AreaRef> = b
        .areas
        .borrow()
        .iter()
        .filter(|(s, ..)| *s == ws)
        .map(|(.., a)| a.clone())
        .collect();
    b.boards.set_areas(w, areas);
}

/// Items removed: they are no bell or Area any more.
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(b) = w.ext::<Installed>() else {
        return;
    };
    lince_workspace::kamalie_room::forget_call_panels(w, items);
    b.bells.borrow_mut().retain(|(_, i)| !items.contains(i));
    let before = b.areas.borrow().len();
    b.areas
        .borrow_mut()
        .retain(|(_, i, _, _)| !items.contains(i));
    if b.areas.borrow().len() != before {
        w.notify(b.areas_changed.id);
        set_areas(w, &b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::{NewWorkspace, Workspace as SavedWorkspace};

    fn scene_with_workspace() -> (Scene, Pid) {
        let mut s = Scene::new();
        let ws = Pid::generate();
        s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: SavedWorkspace::new(ws, "Canvas", 0),
            settings: Vec::new(),
        })))
        .expect("a workspace");
        (s, ws)
    }

    fn apply(s: &mut Scene, ops: &[SceneOp]) {
        for op in ops {
            s.apply(op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
        }
    }

    fn native<'a>(s: &'a Scene, ws: Pid, kind: &str) -> &'a Placement {
        let w = &s.workspaces[&ws];
        w.z_order
            .iter()
            .filter_map(|p| s.placements.get(p))
            .find(|p| matches!(&p.content, Content::Native { kind: k } if &**k == kind))
            .unwrap_or_else(|| panic!("{kind}"))
    }

    /// A new workspace gets the bell, the panel and the toasts with its other defaults, in one
    /// batch: pinned where the parity rows put them, layered, the bell revealed by the corner mark.
    #[test]
    fn a_new_workspace_is_seeded_with_the_notification_elements() {
        let (mut s, ws) = scene_with_workspace();
        apply(&mut s, &crate::elements::seed_ops(ws));
        s.check().expect("consistent");
        let corner = crate::elements::saved(&s, ws)
            .into_iter()
            .find(|e| e.kind == lince_workspace::Kind::CornerMark)
            .expect("the corner mark")
            .pid;
        let bell = native(&s, ws, BELL);
        assert_eq!(bell.pin, Some(bell_pin()));
        assert_eq!(bell.natural, BELL_SIZE);
        assert_eq!(bell.layer, lince_wire::screen::layer::CORNER);
        assert_eq!(
            bell.visibility,
            Visibility::Reveal {
                trigger: corner,
                hide_ms: 1_000
            }
        );
        assert_eq!(bell_pid(&s, ws), Some(bell.pid));
        use lince_workspace::toolbar::{GAP, PAD, SIZE};
        assert_eq!(bell_pin().offset, [SIZE[0] - PAD + GAP, -PAD]);
        assert_eq!(
            (notifications::BELL_BOTTOM, BELL_SIZE[1]),
            (-bell_pin().offset[1], 48.0)
        );
        let panel = native(&s, ws, PANEL);
        assert_eq!(
            (panel.pin, panel.natural, panel.layer, panel.visibility),
            (
                Some(panel_pin()),
                [420.0, 640.0],
                PANEL_LAYER,
                Visibility::Always
            )
        );
        let toasts = native(&s, ws, TOASTS);
        assert_eq!(
            (toasts.pin, toasts.natural, toasts.layer, toasts.visibility),
            (
                Some(toasts_pin()),
                [376.0, 480.0],
                TOASTS_LAYER,
                Visibility::Always
            )
        );
        assert!(
            TOASTS_LAYER < lince_wire::screen::layer::PANEL
                && PANEL_LAYER > lince_wire::screen::layer::PANEL,
            "N29, N7"
        );
        let call = native(&s, ws, CALL);
        assert_eq!(
            (call.pin, call.natural, call.layer, call.visibility),
            (
                Some(panel_pin()),
                [500.0, 640.0],
                CALL_LAYER,
                Visibility::Always
            ),
            "B-51"
        );
        assert!(
            crate::store::seed_components(&s, ws).is_empty(),
            "seeded once"
        );
    }

    /// A workspace seeded before the boards were wired gets them once, its bell revealed by its own
    /// corner mark; a removed bell stays removed; a workspace without a corner mark shows the bell
    /// always.
    #[test]
    fn an_earlier_workspace_is_seeded_once_and_a_removed_bell_stays_removed() {
        let (mut s, ws) = scene_with_workspace();
        let mut ops = crate::elements::seed_ops(ws);
        ops.retain(|op| !matches!(op, SceneOp::AddPlacement(np) if matches!(&np.placement.content, Content::Native { kind } if is_default(kind) || is_call(kind))) && !matches!(op, SceneOp::Setting { key, .. } if &**key == SEEDED || &**key == CALL_SEEDED));
        apply(&mut s, &ops);
        let corner = crate::elements::saved(&s, ws)[0].pid;
        let seeded = crate::store::seed_components(&s, ws);
        assert!(!seeded.is_empty(), "not seeded yet");
        apply(&mut s, &seeded);
        assert_eq!(
            native(&s, ws, BELL).visibility,
            Visibility::Reveal {
                trigger: corner,
                hide_ms: 1_000
            }
        );
        assert!(crate::store::seed_components(&s, ws).is_empty());
        let bell = native(&s, ws, BELL).pid;
        apply(&mut s, &[SceneOp::RemovePlacement(bell)]);
        assert!(
            crate::store::seed_components(&s, ws).is_empty(),
            "a removed bell stays removed"
        );
        let call = native(&s, ws, CALL).pid;
        apply(
            &mut s,
            &[
                SceneOp::RemovePlacement(call),
                SceneOp::Setting {
                    pid: ws,
                    key: Text::from(CALL_SEEDED),
                    value: None,
                },
            ],
        );
        let more = crate::store::seed_components(&s, ws);
        assert_eq!(
            more.iter()
                .filter(|op| matches!(op, SceneOp::AddPlacement(_)))
                .count(),
            1,
            "the call window only"
        );
        apply(&mut s, &more);
        assert!(crate::store::seed_components(&s, ws).is_empty());
        assert_eq!(bell_pid(&s, ws), None);
        let (mut s, ws) = scene_with_workspace();
        let seeded = crate::store::seed_components(&s, ws);
        apply(&mut s, &seeded);
        assert_eq!(native(&s, ws, BELL).visibility, Visibility::Always);
        assert!(
            crate::store::seed_components(&Scene::new(), ws).is_empty(),
            "no workspace, no seed"
        );
    }

    #[test]
    fn a_calendars_settings_round_trip_and_bad_ones_read_as_a_new_calendars() {
        let mut d = CalendarDef::new(5);
        d.month = Some((2026, 11));
        d.start = Some(20_000);
        d.end = Some(20_010);
        d.setting_end = true;
        d.area = Some(AreaRef {
            name: "Garden".into(),
            query: "{\"source\":\"record\"}".into(),
        });
        d.zone = "America/Sao_Paulo".into();
        let s = calendar_settings(&d);
        assert_eq!(calendar_def(&s, 5), d);
        assert_eq!(calendar_def(&[], 9), CalendarDef::new(9));
        assert_eq!(
            calendar_settings(&CalendarDef::new(9)),
            [(Text::from(key::ZONE), Value::Text(Text::from("UTC")))]
        );
        let t = |k: &str| Text::from(k);
        let bad = vec![
            (t(key::YEAR), Value::Int(2026)),
            (t(key::MONTH), Value::Int(13)),
            (t(key::START), Value::Int(30)),
            (t(key::END), Value::Int(20)),
            (
                t(key::AREA),
                Value::List(Arc::from([Value::Text(t("")), Value::Text(t("q"))])),
            ),
            (t(key::ZONE), Value::Text(t(&"x".repeat(65)))),
        ];
        assert_eq!(calendar_def(&bad, 1), CalendarDef::new(1));
    }

    #[test]
    fn an_assertion_views_settings_round_trip() {
        let chosen = (Arc::<str>::from("c-42"), Arc::<str>::from("rank"));
        let s = view_settings("{\"source\":\"record\"}", Some(&chosen));
        let d = view_def(&s, 3);
        assert_eq!(
            (&*d.query, d.chosen),
            ("{\"source\":\"record\"}", Some(chosen))
        );
        let d = view_def(&starting_settings(ASSERTIONS), 4);
        assert_eq!((d.query, d.chosen), (assertion_query(), None));
        assert!(
            serde_json::from_str::<protein::Protein>(&assertion_query()).is_ok(),
            "the adapter reads the Protein"
        );
        assert_eq!(view_def(&[], 4).query, assertion_query());
    }

    /// What the real Stage and Content make of a saved workspace, through the window's own path.
    mod real_stage {
        use super::*;
        use lince_content::bus::{
            Body, BusEnds, Delta, Envelope, FieldCatalogue, ListOp, Request, Row, Snapshot,
            Value as BusValue,
        };
        use lince_scene::Batch;
        use lince_stage::harness::{NullStageConfig, StageHandle};
        use lince_stage::host::headless::HeadlessOutput;
        use lince_stage::stage::PointerCtl;
        use lince_stage::stage::proto::StageCtl;
        use std::collections::HashMap;
        use std::sync::mpsc;
        use std::sync::{Arc as SArc, Mutex};
        use std::time::Duration;

        /// The laptop panel's logical size.
        const OUT: [u32; 2] = [1366, 768];

        /// The batches the Stage and the extension save, for the test thread.
        struct ToTest(mpsc::Sender<Batch>);

        impl lince_scene::BatchSink for ToTest {
            fn push(&mut self, batch: Batch) {
                let _ = self.0.send(batch);
            }
            fn pump(&mut self) -> bool {
                true
            }
        }

        /// What Content's thread reports when it stops.
        #[derive(Debug)]
        struct Facts {
            panel_open: bool,
            toasts: usize,
            /// The settings of the calendar the test named, as its view state holds them.
            calendar: Option<CalendarDef>,
        }

        type Post = Box<dyn FnOnce(&mut World) + Send>;

        struct Rig {
            stage: StageHandle,
            content: std::thread::JoinHandle<Facts>,
            bus: lince_wire::Sender<Envelope>,
            requests: SArc<Mutex<Vec<Request>>>,
            go: mpsc::Sender<Post>,
            batches: mpsc::Receiver<Batch>,
            /// Each restored placement's persistent id, kind and item.
            restored: Vec<(Pid, String, Option<ItemId>)>,
            _dynamics: lince_wire::DynamicsEnds,
        }

        /// Saved workspace `ws` of `scene` on the null Stage (one 1366 × 768 output, the camera at
        /// the origin) as `window::run_stage` places it — its elements, then what the additions'
        /// path restores with the elements as triggers — and declared in Content as `window::run`
        /// declares it; batches saved to `batches`; Content's bus here.
        fn start(scene: &Scene, ws: Pid) -> Rig {
            let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
            let (stage_ends, content_ends, dynamics) = lince_wire::channels().expect("rings");
            let cfg = NullStageConfig {
                fonts: Some(fonts.clone()),
                outputs: vec![HeadlessOutput {
                    name: "N".into(),
                    width: OUT[0],
                    height: OUT[1],
                    period_ns: 4_166_667,
                    scale: 1.0,
                    phase_offset_ns: 0,
                }],
                ..Default::default()
            };
            let saved = crate::elements::saved(scene, ws);
            let restored = crate::store::restorable(scene, ws, Pid::NIL);
            let restoring = restored.clone();
            let (tx, batches) = mpsc::channel();
            let (stage, grants, (adder, elements, ids)) =
                lince_stage::harness::spawn_null_with(cfg, stage_ends, move |s| {
                    let canvas = s.add_workspace();
                    let v = s.add_view(0, canvas);
                    s.set_camera(v, [0.0, 0.0], 1.0);
                    s.set_workspace_pid(canvas, ws);
                    let sink = crate::adding::SharedSink::new(Box::new(ToTest(tx)));
                    s.set_batch_sink(Box::new(sink.clone()));
                    let elements = crate::elements::place(s, canvas, &saved);
                    let known: HashMap<Pid, ItemId> =
                        elements.iter().map(|e| (e.pid, e.item)).collect();
                    let ids =
                        crate::adding::place_with(s, canvas, [0.0, 0.0], &restoring, false, &known);
                    let (ext, adder) = crate::adding::Ext::new(None, canvas, ws, Some(sink))
                        .expect("the extension");
                    ((adder, elements, ids), ext)
                })
                .expect("the null host starts");
            let calendar = restored.iter().zip(&ids).find(|(n, _)| matches!(&n.placement.content, Content::Native { kind } if &**kind == CALENDAR)).and_then(|(_, id)| *id);
            let named: Vec<(Pid, String, Option<ItemId>)> = restored
                .iter()
                .zip(&ids)
                .map(|(n, id)| {
                    (
                        n.placement.pid,
                        if let Content::Native { kind } = &n.placement.content {
                            kind.to_string()
                        } else {
                            String::new()
                        },
                        *id,
                    )
                })
                .collect();
            let (bus, bus_rx) = lince_content::bus::bus_ring(&content_ends.wake, 64);
            let requests: SArc<Mutex<Vec<Request>>> = SArc::default();
            let asked = requests.clone();
            let (go, go_rx) = mpsc::channel::<Post>();
            let content = std::thread::spawn(move || {
                let mut c = lince_content::content::Content::new(grants, fonts).expect("content");
                let catalogue: Vec<(&str, u32)> = crate::fields::FIELDS
                    .iter()
                    .map(|(id, name)| (*name, *id))
                    .collect();
                c.w.schema = FieldCatalogue::new(&catalogue);
                let installed = install(&mut c.w, 0);
                crate::saving::install(&mut c.w, Some(adder.clone()));
                let workspace = crate::elements::declare(&mut c.w, &elements, 0);
                let components = lince_components::Components::install(&mut c.w);
                c.w.set_ext(Rc::new(crate::store::Placing {
                    components,
                    workspace,
                    canvas: Cell::new(0),
                    adder: Some(adder),
                    view: 0,
                    sands: Default::default(),
                }));
                for (n, id) in restored.iter().zip(&ids) {
                    if let Some(item) = *id {
                        crate::store::declare(&mut c.w, item, n);
                    }
                }
                let poster = c.w.poster();
                std::thread::spawn(move || {
                    while let Ok(f) = go_rx.recv() {
                        poster.post(f);
                    }
                });
                let ends = BusEnds {
                    rx: bus_rx,
                    req: Box::new(move |r| asked.lock().expect("requests").push(r)),
                    acked: None,
                    access: None,
                    access_actions: None,
                };
                let mut c = c.run(content_ends, Some(ends));
                let log = installed.boards.notices(&mut c.w, installed.notices);
                let calendar = calendar.map(|item| {
                    installed
                        .boards
                        .calendar(&mut c.w, item, &CalendarDef::new(0))
                        .saved(&c.w, 0)
                });
                Facts {
                    panel_open: c.w.peek(log.panel_open).unwrap_or(false),
                    toasts: c.w.peek(log.toasts).map_or(0, |t| t.len()),
                    calendar,
                }
            });
            Rig {
                stage,
                content,
                bus,
                requests,
                go,
                batches,
                restored: named,
                _dynamics: dynamics,
            }
        }

        impl Rig {
            fn settle(&self, what: &str) {
                assert!(
                    self.stage
                        .settle(Duration::from_millis(250), Duration::from_secs(30)),
                    "{what}: the screen comes to rest"
                );
            }

            fn item(&self, kind: &str) -> ItemId {
                self.restored
                    .iter()
                    .find(|(_, k, _)| k == kind)
                    .and_then(|(.., i)| *i)
                    .unwrap_or_else(|| panic!("{kind} placed"))
            }

            fn item_box(&mut self, item: ItemId) -> Option<([f64; 2], [f32; 2])> {
                let (tx, rx) = mpsc::channel();
                self.stage.send(StageCtl::ItemBox { item, reply: tx });
                rx.recv_timeout(Duration::from_secs(2)).expect("a reply")
            }

            fn pointer(&mut self, pos: [f64; 2], kind: PointerCtl) {
                self.stage.send(StageCtl::Pointer {
                    output: 0,
                    pos,
                    kind,
                });
            }

            fn click(&mut self, pos: [f64; 2]) {
                for kind in [
                    PointerCtl::Motion,
                    PointerCtl::Press {
                        button: lince_wire::button::LEFT,
                    },
                    PointerCtl::Release {
                        button: lince_wire::button::LEFT,
                    },
                ] {
                    self.pointer(pos, kind);
                }
            }

            /// The notice log's subscription, once Content asked for it.
            fn notices(&self) -> u32 {
                for _ in 0..500 {
                    let found =
                        self.requests
                            .lock()
                            .expect("requests")
                            .iter()
                            .find_map(|r| match r {
                                Request::Subscribe { sub, query, .. }
                                    if lince_boards::queries::parse(query)
                                        == Some(lince_boards::queries::BoardQuery::Notices) =>
                                {
                                    Some(*sub)
                                }
                                _ => None,
                            });
                    if let Some(s) = found {
                        return s;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                panic!("the notice log's query is open");
            }

            fn post(&self, f: impl FnOnce(&mut World) + Send + 'static) {
                self.go.send(Box::new(f)).expect("posted");
            }

            fn batch(&self, what: &str) -> Batch {
                self.batches
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap_or_else(|_| panic!("{what} is saved"))
            }

            fn stop(self) -> Facts {
                drop(self.go);
                self.stage.stop().expect("a clean stop");
                self.content.join().expect("content stops")
            }
        }

        fn notice(key: u64, message: &str) -> Row {
            let field = |name: &str| {
                crate::fields::FIELDS
                    .iter()
                    .find(|(_, n)| *n == name)
                    .map(|(id, _)| *id)
                    .expect("a field")
            };
            let mut values: smallvec::SmallVec<[(u32, BusValue); 8]> = smallvec::smallvec![
                (field("source"), BusValue::Text("Protein Area".into())),
                (field("message"), BusValue::Text(message.into())),
                (field("occurrences"), BusValue::Int(1))
            ];
            values.sort_by_key(|v| v.0);
            Row {
                key,
                record: key,
                rev: 1,
                values,
            }
        }

        /// The notification elements of a seeded workspace on the real Stage: pinned where the
        /// parity rows put them from the first frame; the bell hidden until the corner mark is
        /// pointed at, then a click on it opens the panel; a notice arriving after the start
        /// toasts (N22); restoring saves nothing.
        #[test]
        fn the_bell_the_panel_and_the_toasts_are_placed_revealed_and_live() {
            let (mut s, ws) = scene_with_workspace();
            let seeded = crate::elements::seed(&s, ws).expect("seeded");
            apply(&mut s, &seeded);
            let mut r = start(&s, ws);
            r.settle("at start");
            let (w, h) = (f64::from(OUT[0]), f64::from(OUT[1]));
            let (bell, panel, toasts) = (r.item(BELL), r.item(PANEL), r.item(TOASTS));
            let x = f64::from(bell_pin().offset[0]);
            let bell_at = [x + 24.0, h - 4.0 - 24.0];
            assert_eq!(
                r.item_box(bell),
                Some((bell_at, BELL_SIZE)),
                "the bell after the toolbar's controls"
            );
            assert_eq!(
                r.item_box(panel),
                Some(([w / 2.0, h / 2.0], [OUT[0] as f32, OUT[1] as f32])),
                "the panel over the output"
            );
            assert_eq!(
                r.item_box(toasts),
                Some(([16.0 + 188.0, h - 64.0 - 240.0], TOASTS_SIZE)),
                "the toasts at the bottom left"
            );
            let button = [x + 20.0, h - 4.0 - 48.0 + 8.0 + 20.0];
            r.click(button);
            r.settle("a click where the hidden bell is");
            let c = f64::from(lince_workspace::toolbar::CORNER) / 2.0;
            r.pointer([c, h - c], PointerCtl::Motion);
            r.settle("the corner mark pointed at");
            r.click(button);
            r.settle("the bell clicked");
            let sub = r.notices();
            r.bus.send(Envelope {
                stamp: 1,
                body: Body::Snapshot(Box::new(Snapshot {
                    sub,
                    rev: 1,
                    total: 0,
                    keys: SArc::from(Vec::<u64>::new()),
                    window: 0..0,
                    rows: SArc::from(Vec::<Row>::new()),
                })),
            });
            r.settle("the restored history");
            let list = smallvec::smallvec![ListOp::Insert {
                at: 0,
                key: 1_003,
                row: Some(Box::new(notice(1_003, "The Area could not load")))
            }];
            r.bus.send(Envelope {
                stamp: 2,
                body: Body::Delta(Box::new(Delta {
                    sub,
                    base: 1,
                    rev: 2,
                    total: 1,
                    list,
                    patches: smallvec::smallvec![],
                })),
            });
            r.settle("a notice");
            assert!(
                r.batches.try_recv().is_err(),
                "placing and building save nothing"
            );
            let facts = r.stop();
            assert!(
                facts.panel_open,
                "only the click on the shown bell reached it: {facts:?}"
            );
            assert_eq!(
                facts.toasts, 1,
                "one toast: the notice that arrived after the start"
            );
        }

        /// A calendar from the store: placed at 840 × 680 and saved in one batch, its settings
        /// saved at once as no undo step, a month changed saved the same way; after a restart it
        /// comes back on that month, and restoring saves nothing (C72, C74).
        #[test]
        fn a_calendar_from_the_store_is_saved_with_its_view_state_and_restored() {
            let (mut s, ws) = scene_with_workspace();
            let seeded = crate::elements::seed(&s, ws).expect("seeded");
            apply(&mut s, &seeded);
            let r = start(&s, ws);
            r.settle("at start");
            r.post(|w: &mut World| {
                assert!(
                    crate::store::add_item(w, CALENDAR),
                    "the store offers calendars"
                )
            });
            let added = r.batch("the addition");
            assert_ne!(added.group & (1 << 63), 0, "the Program's undo range");
            let placement = added
                .ops
                .iter()
                .find_map(|op| {
                    if let SceneOp::AddPlacement(np) = op {
                        Some(np.placement.clone())
                    } else {
                        None
                    }
                })
                .expect("a placement");
            assert!(matches!(&placement.content, Content::Native { kind } if &**kind == CALENDAR));
            assert_eq!(placement.natural, [840.0, 680.0], "C72");
            let first = r.batch("the calendar's settings");
            assert_eq!(first.group, 0, "view state is no undo step");
            let (year, month) = {
                let get = |k: &str| {
                    first.ops.iter().find_map(|op| match op {
                        SceneOp::Setting {
                            pid,
                            key,
                            value: Some(Value::Int(v)),
                        } if *pid == placement.pid && &**key == k => Some(*v),
                        _ => None,
                    })
                };
                (
                    get(key::YEAR).expect("its year"),
                    get(key::MONTH).expect("its month"),
                )
            };
            assert!(
                first.ops.contains(&SceneOp::Setting {
                    pid: placement.pid,
                    key: Text::from(key::ZONE),
                    value: Some(Value::Text(Text::from("UTC")))
                }),
                "a new calendar's zone (C51)"
            );
            r.post(|w: &mut World| {
                let b = w.ext::<Installed>().expect("installed");
                let item = w
                    .ext::<crate::store::Placing>()
                    .and_then(|p| {
                        p.sands
                            .borrow()
                            .iter()
                            .find(|s| s.entry.kind == CALENDAR)
                            .map(|s| s.item)
                    })
                    .expect("the calendar declared");
                let st = b.boards.calendar(w, item, &CalendarDef::new(0));
                let m = w.peek(st.month).expect("a month");
                w.set(st.month, m + 1);
            });
            let moved = r.batch("the month's change");
            assert_eq!(moved.group, 0);
            let (next_year, next_month) = if month == 12 {
                (year + 1, 1)
            } else {
                (year, month + 1)
            };
            let mut want = vec![SceneOp::Setting {
                pid: placement.pid,
                key: Text::from(key::MONTH),
                value: Some(Value::Int(next_month)),
            }];
            if next_year != year {
                want.insert(
                    0,
                    SceneOp::Setting {
                        pid: placement.pid,
                        key: Text::from(key::YEAR),
                        value: Some(Value::Int(next_year)),
                    },
                );
            }
            assert_eq!(moved.ops, want, "only what changed");
            let _ = r.stop();
            for b in [&added, &first, &moved] {
                apply(&mut s, &b.ops);
            }
            let r = start(&s, ws);
            r.settle("after the restart");
            assert!(r.batches.try_recv().is_err(), "restoring saves nothing");
            let facts = r.stop();
            let def = facts.calendar.expect("the calendar restored");
            assert_eq!(
                def.month,
                Some((next_year as i32, next_month as u32)),
                "on the month it was left"
            );
            assert_eq!(&*def.zone, "UTC");
        }
    }

    /// P-74: the hosts find the assertion editor in both shapes once the boards are installed; the
    /// draft hands its (empty) entries over as JSON.
    #[test]
    fn the_assertion_editor_is_installed_for_its_hosts() {
        use lince_content::harness::{StageDouble, headless_content};
        use lince_content::rows::NodeKind;
        use lince_content::style::{LayoutStyle, Visual};
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().expect("fonts"))
            .expect("content");
        let mut d = StageDouble::new(c, block, [800.0, 480.0]);
        let catalogue: Vec<(&str, u32)> = crate::fields::FIELDS
            .iter()
            .map(|(id, name)| (*name, *id))
            .collect();
        d.w().schema = lince_content::bus::FieldCatalogue::new(&catalogue);
        assert!(
            d.w()
                .ext::<lince_component_hosts::AssertionEditor>()
                .is_none()
        );
        install(d.w(), 0);
        let editor = d
            .w()
            .ext::<lince_component_hosts::AssertionEditor>()
            .expect("the saved-mode editor");
        assert!(
            d.w().ext::<lince_component_hosts::DatePicker>().is_some(),
            "the date picker"
        );
        let draft = d
            .w()
            .ext::<lince_component_hosts::AssertionDraft>()
            .expect("the draft-mode editor");
        d.w().add_item(
            1,
            "Card",
            Rc::new(move |w: &mut World, _, root| (editor.0)(w, root, 42, true)),
        );
        let handle: Rc<
            std::cell::RefCell<Option<Rc<dyn lince_component_hosts::AssertionDraftHandle>>>,
        > = Rc::default();
        let h = handle.clone();
        d.w().add_item(
            2,
            "Form",
            Rc::new(move |w: &mut World, _, root| {
                let slot = w.node(root, NodeKind::Box, LayoutStyle::column(), Visual::NONE);
                *h.borrow_mut() = Some((draft.0)(w, slot));
            }),
        );
        d.place(
            1,
            [0.0, 0.0],
            [400.0, 300.0],
            lince_content::vocab::Lod::Live,
        );
        d.place(
            2,
            [0.0, 400.0],
            [400.0, 300.0],
            lince_content::vocab::Lod::Live,
        );
        d.pump();
        let handle = handle.borrow().clone().expect("the form built its draft");
        assert_eq!(
            handle.take_json(d.w()),
            Ok(Vec::new()),
            "nothing typed, nothing to take"
        );
        assert!(handle.entries(d.w()).is_empty());
        handle.set_disabled(d.w(), true);
        handle.clear(d.w());
        d.pump();
    }

    #[test]
    fn today_is_the_local_date_and_midnight_comes_within_a_day() {
        let (today, wait) = local_today();
        let utc = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after 1970")
            .as_secs()
            / 86_400) as i32;
        assert!((today - utc).abs() <= 1, "{today} against UTC's {utc}");
        assert!((1_000_000..=DATE_CHECK_NS).contains(&wait), "{wait}");
    }
}
