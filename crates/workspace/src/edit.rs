//! Edit mode's panel (`05ac` §1, parity EM; the owner's requirement `edit-panel-geometry`).
//!
//! The panel is an item of the screen layer that covers the output's usable rectangle and that the
//! Stage shows exactly while edit mode is on (`Visible::EditMode`, `Workspace::defaults`): it appears in
//! the frame the mode flips, in place, and its rows are kept for 2 s after the mode ends. Content
//! lays it out against that rectangle: a frame flush against its left edge, 420 px wide or the
//! rectangle's width where that is narrower, from its top to [`GAP`] px above the Edit toggle of the
//! workspace toolbar ([`crate::toolbar`]), which stays visible and usable below it. The rest of the
//! item lets input through to the canvas. Inside the frame, the tabs, then the chosen tab's page in a
//! scroll view, so every control is reachable on a narrow output.
//!
//! The first tab shown is General (`05ac` §1). A page is built when its tab is chosen; what it holds
//! that the user typed (the store's filter, a workspace's name) is kept apart from its rows, so
//! switching tabs loses nothing (DECISIONS.md EL-11).

use crate::model::{Inspect, Model, Op, Setting, StoreGroup};
use crate::toolbar;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::{ItemId, Mods, command};
use lince_content::world::{BodyHit, Builder, World};
use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, ACCENT, BODY, DANGER, INK, MUTED, SMALL};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The panel's standard width (`05am` §6: "a little wider than the current panel").
pub const WIDTH: f32 = 420.0;
/// Between the panel's bottom and the top of the Edit toggle: as the old panel shows at scale 1,
/// its bottom border 8 px above the toolbar's controls (release rolling-271-1: the border on row
/// 1027, the controls from row 1036).
pub const GAP: f32 = 8.0;
/// The panel frame's padding and the space between its rows (the old panel's).
pub const FRAME_PAD: f32 = 16.0;
pub const FRAME_GAP: f32 = 10.0;
/// What the old scrolling panel kept free at its right for its scroll bar, always: the bar's 6
/// px and 4 px beside it (`scroll_sand`: padding right = padding + 6 + 4).
pub const BAR_ROOM: f32 = 10.0;
/// What the usable rectangle keeps free below the panel: the gap and the toolbar's control with
/// the row's bottom padding.
pub const RESERVE: f32 = GAP + toolbar::CONTROL_H + toolbar::PAD;
/// The longest workspace name (EM51).
pub const MAX_NAME: usize = 80;
/// The longest store filter (EM68).
pub const MAX_FILTER: usize = 200;
/// Store names are cut at this many characters (EM70).
pub const NAME_CHARS: usize = 22;
/// A store entry's miniature, and the sizes of its name and description (the old entry's).
pub const PREVIEW: [f32; 2] = [72.0, 64.0];
/// The miniature's room inside that box: 2 px free each side (the old `preview::fit`).
pub const MINIATURE: [f32; 2] = [68.0, 60.0];
pub const ENTRY_TITLE: f32 = 16.0;
pub const ENTRY_TEXT: f32 = 13.0;
/// Between two tab buttons (the old tab row's gaps), and the height the row keeps while closed:
/// one row of the old icon buttons.
pub const TAB_GAP: f32 = 8.0;
pub const TAB_ROW: f32 = 40.0;
/// A page's heading, a group's heading within it ("Sands", "Castles") and a field's caption.
pub const PAGE_HEADING: f32 = 22.0;
pub const GROUP_HEADING: f32 = 18.0;
/// The selected items the General tab names before "and N more".
pub const SHOWN: usize = 6;
/// The button that deletes the selection, through the deletion confirmation (CF2).
pub const DELETE_SELECTION: &str = "Delete selection";
/// The selection's group buttons (stage DS-50).
pub const GROUP: &str = "Group";
pub const UNGROUP: &str = "Ungroup";
pub const DETACH: &str = "Detach from group";
/// The influence report's heading on the General page (IR1), and what its section says while
/// no report is installed or nothing is its subject (IR6).
pub const INFLUENCE: &str = "Rules affecting a Sand";
pub const NO_SUBJECT: &str = "Select a Sand to inspect its evaluated rules.";
/// What the selection section says with nothing selected.
pub const NOTHING_SELECTED: &str = "Nothing selected. Click a Sand in edit mode to select it.";
const INTERFACE_SECTION: &str = "interface";

/// The panel's tabs, in order (EM37).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    General,
    Store,
    Customization,
    Workspaces,
    Information,
    Shortcuts,
    Park,
    Areas,
    Licenses,
}

impl Tab {
    pub const ALL: [Tab; 9] = [
        Tab::General,
        Tab::Store,
        Tab::Customization,
        Tab::Workspaces,
        Tab::Information,
        Tab::Shortcuts,
        Tab::Park,
        Tab::Areas,
        Tab::Licenses,
    ];

    /// The tab's accessible name.
    pub fn name(self) -> &'static str {
        match self {
            Tab::General => look::tr(look::Tr::General),
            Tab::Store => look::tr(look::Tr::SandStore),
            Tab::Customization => look::tr(look::Tr::Customization),
            Tab::Workspaces => look::tr(look::Tr::Workspaces),
            Tab::Information => look::tr(look::Tr::Information),
            Tab::Shortcuts => look::tr(look::Tr::Shortcuts),
            Tab::Park => "Park",
            Tab::Areas => look::tr(look::Tr::AreasInfluence),
            Tab::Licenses => look::tr(look::Tr::Licenses),
        }
    }

    /// The tab's icon (the old `edit_mode::control`'s).
    pub fn icon(self) -> Icon {
        match self {
            Tab::General => Icon::General,
            Tab::Store => Icon::Store,
            Tab::Customization => Icon::Palette,
            Tab::Workspaces => Icon::Workspaces,
            Tab::Information => Icon::Info,
            Tab::Shortcuts => Icon::Keyboard,
            Tab::Park => Icon::Park,
            Tab::Areas => Icon::Circle,
            Tab::Licenses => Icon::Credits,
        }
    }

    /// A short name of the tab, where it is written out.
    pub fn caption(self) -> &'static str {
        match self {
            Tab::Store => "Store",
            Tab::Areas => "Areas",
            Tab::Licenses => "Licenses",
            t => t.name(),
        }
    }

    /// The page's heading (EM41).
    pub fn heading(self) -> &'static str {
        match self {
            Tab::Workspaces => look::tr(look::Tr::Workspace),
            Tab::Areas => "Areas",
            t => t.name(),
        }
    }
}

/// What the panel keeps apart from its rows (per output; it outlives the rows the Stage releases
/// 2 s after edit mode ends).
pub struct PanelState {
    pub tab: Signal<Tab>,
    /// The store's filter, kept while its page is not shown.
    pub filter: RefCell<String>,
    /// The workspace whose removal is being asked (EM54).
    pub removing: Signal<Option<u32>>,
    /// The tab buttons while the panel has rows.
    tabs: RefCell<Vec<(Tab, NodeIdx)>>,
    /// The panel's frame while it has rows.
    pub frame: Cell<NodeIdx>,
    /// The panel's item.
    pub item: Cell<ItemId>,
    /// The shortcut editor's draft and state (the Shortcuts page).
    pub editor: Rc<crate::shortcuts::EditorState>,
    /// Asks the deletion confirmation about these items (set by `Workspace::install`).
    pub asker: RefCell<Option<Asker>>,
    /// The Sand whose text page the panel shows in place of its tab's page ("Edit text in …" in
    /// the store's list, the old `EditSand`), until a tab is pressed.
    pub text_of: Signal<Option<ItemId>>,
    /// Rebuilds the Customization scroll view at the top when opened from a Sand.
    customization_visit: Signal<u64>,
}

/// What asks the deletion confirmation about items (the panel's Remove, CF2).
pub type Asker = Rc<dyn Fn(&mut World, Vec<ItemId>)>;

impl PanelState {
    pub fn new(w: &mut World) -> PanelState {
        PanelState {
            tab: w.signal(Tab::General),
            filter: RefCell::new(String::new()),
            removing: w.signal(None),
            tabs: RefCell::new(Vec::new()),
            frame: Cell::new(lince_content::rows::NIL),
            item: Cell::new(0),
            editor: Rc::new(crate::shortcuts::EditorState::new(w)),
            asker: RefCell::new(None),
            text_of: w.signal(None),
            customization_visit: w.signal(0),
        }
    }

    pub(crate) fn customize_sand(&self, w: &mut World, item: ItemId) {
        crate::customization::select_sand(w, item);
        crate::accordion::open_on_build(w, INTERFACE_SECTION);
        w.set(self.text_of, None);
        w.set(self.tab, Tab::Customization);
        let visit = w.peek(self.customization_visit).unwrap_or_default();
        w.set(self.customization_visit, visit.wrapping_add(1));
    }

    /// Asks the deletion confirmation about `items` (CF2: the store's Remove), as the Stage's
    /// gathered selection does.
    pub fn ask_delete(&self, w: &mut World, items: Vec<ItemId>) {
        let ask = self.asker.borrow().clone();
        if let Some(ask) = ask {
            ask(w, items);
        }
    }

    /// The button of `tab` while the panel has rows.
    pub fn tab_button(&self, tab: Tab) -> Option<NodeIdx> {
        self.tabs
            .borrow()
            .iter()
            .find(|(t, _)| *t == tab)
            .map(|(_, n)| *n)
    }
}

/// The edit panel's builder, for the panel of Stage workspace `workspace` (its General page's
/// view entry turns that workspace).
pub fn panel(model: Rc<Model>, edit: Signal<bool>, st: Rc<PanelState>, workspace: u8) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        st.item.set(item);
        let (s, m) = (st.clone(), model.clone());
        w.rows.handlers.entry(root).or_default().key_mods = Some(Rc::new(
            move |w: &mut World, _n: NodeIdx, ks: u32, mods: Mods, repeat: bool| {
                panel_key(w, &s, &m, ks, mods, repeat)
            },
        ));
        w.set_layout(
            root,
            LayoutStyle {
                padding: [0.0, 0.0, 0.0, RESERVE],
                ..LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
            },
        );
        let frame_layout = |width: f32| LayoutStyle {
            max: [width, f32::INFINITY],
            padding: [FRAME_PAD, FRAME_PAD, FRAME_PAD + BAR_ROOM, FRAME_PAD],
            ..LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(FRAME_GAP)
        };
        let frame = w.node(
            root,
            NodeKind::Box,
            frame_layout(WIDTH),
            Visual {
                fill: look::PANEL,
                border: 1.0,
                border_colour: ACCENT,
                ..Visual::NONE
            },
        );
        w.effect(move |w| {
            let width = lince_controls::theme::number(w, lince_controls::theme::Token::PanelWidth);
            let width = if width > 0.0 { width } else { WIDTH };
            w.set_layout(frame, frame_layout(width));
        });
        w.semantics(
            frame,
            Semantics {
                role: Role::Group,
                name: Some("Edit panel".into()),
                ..Default::default()
            },
        );
        look::edit_body(w, frame);
        st.frame.set(frame);
        let head = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle {
                min: [0.0, 32.0],
                ..LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .align(Align::Start, Align::Centre)
                    .gap(6.0)
            },
            Visual::NONE,
        );
        let title = w.label(
            head,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(BODY, INK),
            look::tr(look::Tr::Edit),
        );
        w.semantics(
            title,
            Semantics {
                role: Role::Label,
                name: Some(look::tr(look::Tr::Edit).into()),
                ..Default::default()
            },
        );
        let tabs_row = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .gap(TAB_GAP)
                .align(Align::Start, Align::Start),
            Visual::NONE,
        );
        let strip = w.node(
            tabs_row,
            NodeKind::Box,
            LayoutStyle::wrap()
                .w(Sizing::Fill(1.0))
                .gap(TAB_GAP)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        w.semantics(
            strip,
            Semantics {
                role: Role::Group,
                name: Some("Edit panel tabs".into()),
                ..Default::default()
            },
        );
        let mut tabs = Vec::with_capacity(Tab::ALL.len());
        for t in Tab::ALL {
            let s = st.clone();
            let b = icon::icon_button(w, strip, t.icon(), t.name(), move |w| {
                w.set(s.text_of, None);
                w.set(s.tab, t);
            });
            w.set_navigates(b, true);
            let tab = st.tab;
            w.effect(move |w| {
                let on = w.get(tab) == t;
                if let Some(sem) = w.rows.semantics.get_mut(&b) {
                    sem.checked = Some(on);
                }
                w.sem_dirty.insert(b);
            });
            tabs.push((t, b));
        }
        let pointed: Signal<u32> = w.signal(0);
        for &(_, b) in &tabs {
            w.on_hover(b, move |w, _n, on| {
                let n = w.peek(pointed).unwrap_or(0);
                w.set(pointed, if on { n + 1 } else { n.saturating_sub(1) });
            });
        }
        let buttons: Vec<NodeIdx> = tabs.iter().map(|&(_, b)| b).collect();
        w.effect(move |w| {
            let open =
                w.get(pointed) > 0 || w.focus_tracked().is_some_and(|f| buttons.contains(&f));
            let l = LayoutStyle {
                max: [f32::INFINITY, if open { f32::INFINITY } else { TAB_ROW }],
                ..LayoutStyle::wrap()
                    .w(Sizing::Fill(1.0))
                    .gap(TAB_GAP)
                    .align(Align::Start, Align::Centre)
                    .clip()
            };
            w.untrack(|w| w.set_layout(strip, l));
        });
        *st.tabs.borrow_mut() = tabs;
        let close = icon::icon_button(
            w,
            tabs_row,
            Icon::Close,
            look::tr(look::Tr::CloseEditMode),
            |w| w.set_edit_mode(false),
        );
        w.set_navigates(close, true);
        let body = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        let tall = w.memo(move |w| w.item_size(item)[1] >= SHORTCUTS_FIXED_H);
        let (m, s) = (model.clone(), st.clone());
        w.effect(move |w| {
            let t = w.get(s.tab);
            if t == Tab::Customization {
                w.get(s.customization_visit);
            }
            let fixed = t == Tab::Shortcuts && w.read(tall);
            let text_of = w.get(s.text_of);
            w.untrack(|w| {
                if let Some(sand) = text_of
                    && let Some(host) = w.ext::<lince_component_hosts::SandText>()
                {
                    let scroll = w.node(
                        body,
                        NodeKind::Scroll,
                        LayoutStyle::column()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fill(1.0))
                            .scroll_y(),
                        Visual::NONE,
                    );
                    let page = w.node(
                        scroll,
                        NodeKind::Box,
                        LayoutStyle {
                            padding: [0.0, 0.0, 0.0, 16.0],
                            ..LayoutStyle::column().w(Sizing::Fill(1.0)).gap(FRAME_GAP)
                        },
                        Visual::NONE,
                    );
                    (host.0)(w, page, sand);
                    return;
                }
                let page = if fixed {
                    w.node(
                        body,
                        NodeKind::Box,
                        LayoutStyle {
                            padding: [0.0, 0.0, 0.0, 8.0],
                            ..LayoutStyle::column()
                                .w(Sizing::Fill(1.0))
                                .h(Sizing::Fill(1.0))
                                .gap(8.0)
                        },
                        Visual::NONE,
                    )
                } else {
                    let scroll = w.node(
                        body,
                        NodeKind::Scroll,
                        LayoutStyle::column()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fill(1.0))
                            .scroll_y(),
                        Visual::NONE,
                    );
                    w.node(
                        scroll,
                        NodeKind::Box,
                        LayoutStyle {
                            padding: [0.0, 0.0, 0.0, 16.0],
                            ..LayoutStyle::column().w(Sizing::Fill(1.0)).gap(FRAME_GAP)
                        },
                        Visual::NONE,
                    )
                };
                build_page(w, page, t, &m, &s, fixed, workspace);
            });
        });
        let s = st.clone();
        let mut was = false;
        w.effect(move |w| {
            let on = w.get(edit);
            if on && !was {
                let t = w.untrack(|w| w.peek(s.tab).unwrap_or(Tab::General));
                if let Some(b) = s.tab_button(t) {
                    w.untrack(|w| w.set_focus(Some(b)));
                }
            }
            was = on;
        });
        let s = st.clone();
        w.on_cleanup(move |_w| {
            s.tabs.borrow_mut().clear();
            s.frame.set(lince_content::rows::NIL);
        });
    })
}

/// The keypad's Delete.
pub const KP_DELETE: u32 = 0xff9f;

/// `Delete` or the keypad's, with no modifier but the locks: the default binding of the Stage's
/// `DELETE_SELECTION`.
pub fn is_delete(ks: u32, mods: Mods) -> bool {
    (ks == keysym::DELETE || ks == KP_DELETE)
        && mods.0 & (Mods::SHIFT | Mods::CTRL | Mods::ALT | Mods::SUPER) == 0
}

/// The panel's keys, on its root: the keys its controls leave and every key while none of them has
/// the keyboard (Content's C-94). While the shortcut editor captures, every key is its candidate
/// (SK31: the Stage gives the panel every key then; the combination button takes them first, and
/// the root catches those another control leaves). Otherwise `Delete` deletes the selection
/// through the Stage's `DELETE_SELECTION`, as the key does on the canvas: in edit mode the panel
/// holds the keyboard (EM9), and the Stage's own binding acts only while no element has it (EL-38).
fn panel_key(w: &mut World, st: &PanelState, m: &Model, ks: u32, mods: Mods, repeat: bool) -> bool {
    if crate::shortcuts::capture_key(w, &st.editor, m, ks, mods, repeat) {
        return true;
    }
    if is_delete(ks, mods) {
        if !repeat {
            w.stage_command(command::DELETE_SELECTION);
        }
        return true;
    }
    false
}

/// The panel's height (its usable rectangle) from which the Shortcuts page is fixed with its list
/// filling it: the frame's head and tabs, the page's other rows (the file's status and the
/// views' tabs among them), and two command rows.
pub const SHORTCUTS_FIXED_H: f32 = 800.0;

fn build_page(
    w: &mut World,
    page: NodeIdx,
    t: Tab,
    m: &Rc<Model>,
    st: &Rc<PanelState>,
    fixed: bool,
    workspace: u8,
) {
    look::label(w, page, PAGE_HEADING, INK, t.heading());
    match t {
        Tab::Shortcuts => w.report_operation(st.item.get(), "inspect the shortcuts"),
        Tab::Information => w.report_operation(st.item.get(), "inspect the information"),
        Tab::Licenses => w.report_operation(st.item.get(), "inspect a Sand's credits"),
        _ => {}
    }
    match t {
        Tab::General => general(w, page, m, workspace),
        Tab::Workspaces => {
            workspaces(w, page, m, st);
            crate::scene::section(w, page, m, st.item.get());
            if let Some(trees) = w.ext::<lince_component_hosts::RepresentationPage>() {
                (trees.0)(w, page);
            }
            if let Some(shared) = w.ext::<lince_component_hosts::SharedGeometryPage>() {
                (shared.0)(w, page);
            }
            if let Some(scale) = w.ext::<lince_component_hosts::ScaleRoutePage>() {
                (scale.0)(w, page);
            }
            if let Some(package) = w.ext::<lince_component_hosts::OfflinePackagePage>() {
                (package.0)(w, page);
            }
            if let Some(influence) = w.ext::<lince_component_hosts::AreaInfluencePage>() {
                (influence.0)(w, page);
            }
            if let Some(character) = w.ext::<lince_component_hosts::CharacterAppearancePage>() {
                (character.0)(w, page);
            }
            if let Some(navigation) = w.ext::<lince_component_hosts::OrbitFlyWalkPage>() {
                (navigation.0)(w, page);
            }
            if let Some(content) = w.ext::<lince_component_hosts::RoomContentPage>() {
                (content.0)(w, page);
            }
            if let Some(wall) = w.ext::<lince_component_hosts::RoomWallPage>() {
                (wall.0)(w, page);
            }
            if let Some(observe) = w.ext::<lince_component_hosts::ObserveFollowPage>() {
                (observe.0)(w, page);
            }
        }
        Tab::Store => store(w, page, m, st),
        Tab::Licenses => licences(w, page, m),
        Tab::Park => {
            if let Some(capture) = w.ext::<lince_component_hosts::CapturePage>() {
                (capture.0)(w, page);
            }
            look::paragraph(
                w,
                page,
                SMALL,
                MUTED,
                "Session status, sharing and desktop automation. Desktop settings are in Customization.",
            );
            if let Some(a) = w.ext::<lince_component_hosts::ParkAutomation>() {
                look::label(w, page, BODY, INK, "Desktop automation");
                let status = a.status;
                w.bound_label(
                    page,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    look::text(SMALL, MUTED),
                    move |w| w.get(status),
                );
                look::paragraph(
                    w,
                    page,
                    SMALL,
                    MUTED,
                    "Helpers use the permissions assigned to the connection they were started with. Revoking closes those automation connections; whatever started a helper decides whether it starts again.",
                );
                look::button(w, page, "Revoke automation connections", move |_| {
                    (a.revoke)()
                });
            }
            if let Some(rendering) = w.ext::<lince_component_hosts::RenderingPage>() {
                (rendering.0)(w, page);
            }
        }
        Tab::Shortcuts => {
            crate::shortcuts::page::page(w, page, m, &st.editor, st.item.get(), fixed)
        }
        Tab::Information => {
            if let Some(build) = w.ext::<lince_component_hosts::InformationPage>() {
                (build.0)(w, page);
            }
        }
        Tab::Areas => crate::areas::page::page(w, page, workspace),
        Tab::Customization => {
            let (m1, st1, item) = (m.clone(), st.clone(), st.item.get());
            crate::accordion::accordion(
                w,
                page,
                INTERFACE_SECTION,
                "Workspace, canvas and interface",
                move |w, body| {
                    crate::customization::page(w, body, &m1, item, workspace);
                    interface_sections(w, body, &m1, &st1, workspace);
                },
            );
            if let Some(build) = w.ext::<lince_component_hosts::DesktopSettings>() {
                (build.0)(w, page);
            }
        }
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

/// A toggle over one setting: its caption from the settings, a press asking for the opposite.
fn setting_toggle(
    w: &mut World,
    parent: NodeIdx,
    m: &Rc<Model>,
    caption: fn(&crate::model::Settings) -> String,
    flip: fn(&crate::model::Settings) -> Setting,
) {
    let (m1, m2) = (m.clone(), m.clone());
    look::toggle(
        w,
        parent,
        move |w| w.with(m1.settings, caption).into(),
        move |w| {
            let s = m2.settings_now(w);
            m2.push(Op::Set(flip(&s)));
        },
    );
}

/// A field that takes a number in a range: applied on Enter, the previous value kept with a
/// message when the text is not one; Escape puts the applied value back (EM46).
fn number_field(
    w: &mut World,
    parent: NodeIdx,
    m: &Rc<Model>,
    name: &'static str,
    now: fn(&crate::model::Settings) -> String,
    parse: fn(&str) -> Result<Setting, &'static str>,
) {
    look::label(w, parent, SMALL, MUTED, name);
    let start = now(&m.settings_now(w));
    let f = look::input(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
        name,
        &start,
        16,
    );
    let err = w.signal(Arc::<str>::from(""));
    let e = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(SMALL, DANGER),
        move |w| w.get(err),
    );
    w.semantics(
        e,
        Semantics {
            role: Role::Label,
            name: Some(format!("{name} error").into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let m1 = m.clone();
    look::on_submit(w, f, move |w| match parse(&look::field_text(w, f)) {
        Ok(s) => {
            w.set(err, Arc::from(""));
            m1.push(Op::Set(s));
        }
        Err(msg) => w.set(err, Arc::from(msg)),
    });
    let m2 = m.clone();
    look::on_key(w, f, move |w, n, ks, _r| {
        if ks == keysym::ESCAPE {
            let v = now(&m2.settings_now(w));
            w.set_field_text(n, &v);
            w.set(err, Arc::from(""));
            return true;
        }
        false
    });
}

/// The General page's view entry while the workspace is flat, and while it shows in 3D.
pub const VIEW_FLAT: &str = "View: Flat";
pub const VIEW_3D: &str = "View: 3D";

/// "Always show controls" (the old `edit_mode::controls_settings`).
fn always_controls(w: &mut World, page: NodeIdx, m: &Rc<Model>) {
    setting_toggle(
        w,
        page,
        m,
        |s| format!("Always show controls: {}", on_off(s.always_controls)),
        |s| Setting::AlwaysControls(!s.always_controls),
    );
}

/// The open workspace's settings file: "Physics", its switch and its reload, and its error (EM43;
/// the old `workspace_config::controls`).
fn workspace_settings(w: &mut World, page: NodeIdx, m: &Rc<Model>) {
    look::label(w, page, BODY, INK, "Physics");
    let row = look::wrap_row(w, page);
    setting_toggle(
        w,
        row,
        m,
        |s| format!("Physics: {}", on_off(s.physics)),
        |s| Setting::Physics(!s.physics),
    );
    // A path can be wider than the entire Edit panel. Keep the action
    // visible and expose the current file on hover, focus and through access.
    let reload = look::button(w, row, "Reload workspace settings", {
        let m = m.clone();
        move |_w| m.push(Op::ReloadWorkspaceSettings)
    });
    let settings = m.settings;
    w.effect(move |w| {
        let path = w.with(settings, |s| s.settings_path.clone());
        let mut semantics = w.rows.semantics[&reload].clone();
        if semantics.value.as_ref() != Some(&path) {
            look::tip(w, reload, &format!("Reload workspace settings from {path}"), false);
            semantics.value = Some(path);
            w.semantics(reload, semantics);
        }
    });
    let m1 = m.clone();
    let err = w.bound_label(
        page,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(SMALL, DANGER),
        move |w| {
            w.with(m1.settings, |s| {
                s.settings_error
                    .as_ref()
                    .map(|e| format!("Settings error: {e}"))
                    .unwrap_or_default()
            })
            .into()
        },
    );
    w.semantics(
        err,
        Semantics {
            role: Role::Label,
            name: Some("Settings error".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
}

/// The open workspace's tiling switch (the old `layout::desktop::controls`).
fn tiling(w: &mut World, page: NodeIdx, m: &Rc<Model>) {
    setting_toggle(
        w,
        page,
        m,
        |s| {
            if s.tiling {
                look::tr(look::Tr::TilingOn).into()
            } else {
                look::tr(look::Tr::TilingOff).into()
            }
        },
        |s| Setting::Tiling(!s.tiling),
    );
}

/// Inspection (EM45, IN1; the old `inspection::controls`): the Inspection component's own toggles when
/// the Program installed them (`lince_component_hosts`, EL-57) — what they choose is that component's view
/// state, per canvas —, else the panel's five over the Program's settings, in the old panels'
/// wrapping row.
fn inspection(w: &mut World, page: NodeIdx, m: &Rc<Model>, workspace: u8) {
    let row = look::wrap_row(w, page);
    match w.ext::<lince_component_hosts::InspectionToggles>() {
        Some(build) => (build.0)(w, row, workspace),
        None => {
            for (k, kind) in Inspect::ALL.into_iter().enumerate() {
                let (m1, m2) = (m.clone(), m.clone());
                look::toggle(
                    w,
                    row,
                    move |w| {
                        format!(
                            "{}: {}",
                            kind.label(),
                            if w.with(m1.settings, |s| s.inspect[k]) {
                                look::tr(look::Tr::On)
                            } else {
                                look::tr(look::Tr::Off)
                            }
                        )
                        .into()
                    },
                    move |w| {
                        let on = m2.settings_now(w).inspect[k];
                        m2.push(Op::Set(Setting::Inspect(kind, !on)));
                    },
                );
            }
        }
    }
}

/// Shader effects and appearance (EM46; the old `shader_effects::controls`).
fn shader(w: &mut World, page: NodeIdx, m: &Rc<Model>) {
    setting_toggle(
        w,
        page,
        m,
        |s| format!("Shader effects: {}", on_off(s.shader_effects)),
        |s| Setting::ShaderEffects(!s.shader_effects),
    );
    setting_toggle(
        w,
        page,
        m,
        |s| format!("Shader reduced motion: {}", on_off(s.reduced_motion)),
        |s| Setting::ReducedMotion(!s.reduced_motion),
    );
    look::label(w, page, BODY, INK, "Window and canvas appearance");
    look::paragraph(
        w,
        page,
        SMALL,
        MUTED,
        "These settings apply to Lince items and, in Park, application windows. Enter applies a field's value; Escape restores it. Save the workspace to keep changes.",
    );
    number_field(
        w,
        page,
        m,
        "Shadow radius (0–32 logical units)",
        |s| format!("{}", s.shadow_radius),
        |t| {
            t.trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite() && (0.0..=32.0).contains(v))
                .map(Setting::ShadowRadius)
                .ok_or("Enter a finite radius from 0 to 32.")
        },
    );
    number_field(
        w,
        page,
        m,
        "Background blur radius (0–24 logical units)",
        |s| format!("{}", s.blur_radius),
        |t| {
            t.trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite() && (0.0..=24.0).contains(v))
                .map(Setting::BlurRadius)
                .ok_or("Enter a finite radius from 0 to 24.")
        },
    );
    number_field(
        w,
        page,
        m,
        "Appearance fade (0–200 milliseconds)",
        |s| format!("{}", s.fade_ms),
        |t| {
            t.trim()
                .parse::<u32>()
                .ok()
                .filter(|v| *v <= 200)
                .map(Setting::FadeMs)
                .ok_or("Enter a whole number of milliseconds from 0 to 200.")
        },
    );
}

/// The old "Workspace, canvas and interface" accordion's inner ones after the theme
/// (`customization::sections::render` at 51684cbe), each closed at first and kept open by its
/// key: "Window layout and spacing" (the tiling gap, then the window layout's summary and its
/// editor), "Workspace behavior" (the workspace's settings file, then tiling) and "Interface
/// controls and effects" (always showing controls, inspection, shader effects and appearance) —
/// the General page's controls again, as the old page had them.
pub fn interface_sections(
    w: &mut World,
    body: NodeIdx,
    m: &Rc<Model>,
    st: &Rc<PanelState>,
    workspace: u8,
) {
    let st1 = st.clone();
    crate::accordion::accordion(
        w,
        body,
        "layout",
        "Window layout and spacing",
        move |w, b| {
            crate::customization::gap(w, b);
            window_layout(w, b, &st1);
        },
    );
    let m1 = m.clone();
    crate::accordion::accordion(w, body, "workspace", "Workspace behavior", move |w, b| {
        workspace_settings(w, b, &m1);
        tiling(w, b, &m1);
    });
    let m1 = m.clone();
    crate::accordion::accordion(
        w,
        body,
        "controls",
        "Interface controls and effects",
        move |w, b| {
            always_controls(w, b, &m1);
            inspection(w, b, &m1, workspace);
            shader(w, b, &m1);
        },
    );
}

/// "Window layout" 20 px, the active values 14 px, and "Edit window layout" (the old
/// `shortcuts::widths::panel`): it opens the window layout's editor, the Shortcuts page's
/// "Window layout" view.
fn window_layout(w: &mut World, parent: NodeIdx, st: &Rc<PanelState>) {
    let layout = crate::shortcuts::file::Interface::of(w).layout;
    look::label(w, parent, look::TITLE, INK, crate::shortcuts::layout::TITLE);
    look::value_label(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        BODY,
        INK,
        "Window layout summary",
        move |w| w.with(layout, |v| v.summary()).into(),
    );
    let (view, tab) = (crate::shortcuts::page::PageState::of(w).view, st.tab);
    look::button(w, parent, "Edit window layout", move |w| {
        w.set(view, crate::shortcuts::page::View::Layout);
        w.set(tab, Tab::Shortcuts);
    });
}

fn general(w: &mut World, page: NodeIdx, m: &Rc<Model>, workspace: u8) {
    always_controls(w, page, m);
    workspace_settings(w, page, m);
    tiling(w, page, m);
    let (m1, m2) = (m.clone(), m.clone());
    let view = look::toggle(
        w,
        page,
        move |w| {
            Arc::from(if m1.is_spatial(w, workspace) {
                VIEW_3D
            } else {
                VIEW_FLAT
            })
        },
        move |w| {
            let spatial = w.untrack(|w| m2.is_spatial(w, workspace));
            m2.push(Op::SetSpatial {
                workspace,
                spatial: !spatial,
            });
        },
    );
    w.set_navigates(view, true);
    inspection(w, page, m, workspace);
    shader(w, page, m);
    look::label(w, page, BODY, INK, "Selection");
    let holder = look::column(w, page, 4.0);
    let m1 = m.clone();
    w.effect(move |w| {
        let sel = w.get(m1.selection);
        let wins = w.get(m1.selection_windows);
        if sel.is_empty() && wins.is_empty() {
            look::paragraph(w, holder, SMALL, MUTED, NOTHING_SELECTED);
            return;
        }
        let placed = w.get(m1.placed);
        let count = w.label(
            holder,
            LayoutStyle::default(),
            look::text(SMALL, MUTED),
            &format!("{} selected", sel.len() + wins.len()),
        );
        w.semantics(
            count,
            Semantics {
                role: Role::Label,
                name: Some("Selection count".into()),
                live: Some(Live::Polite),
                ..Default::default()
            },
        );
        let list = look::column(w, holder, 2.0);
        w.semantics(
            list,
            Semantics {
                role: Role::List,
                name: Some("Selected items".into()),
                ..Default::default()
            },
        );
        for &item in sel.iter().take(SHOWN) {
            let name: Arc<str> = placed
                .iter()
                .find(|p| p.item == item)
                .map(|p| p.name.clone())
                .or_else(|| w.items.get(&item).map(|i| i.title.clone()))
                .unwrap_or_else(|| format!("Item {item}").into());
            let l = w.label(
                list,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(SMALL, INK),
                &cut(&name, 48),
            );
            w.semantics(
                l,
                Semantics {
                    role: Role::ListItem,
                    name: Some(name),
                    ..Default::default()
                },
            );
        }
        if sel.len() > SHOWN {
            look::label(
                w,
                list,
                SMALL,
                MUTED,
                &format!("and {} more", sel.len() - SHOWN),
            );
        }
        for &window in wins.iter().take(SHOWN) {
            let name = m1.window_label(w, window);
            let l = w.label(
                list,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(SMALL, INK),
                &cut(&name, 48),
            );
            w.semantics(
                l,
                Semantics {
                    role: Role::ListItem,
                    name: Some(name),
                    ..Default::default()
                },
            );
            if m1.is_spatial(w, workspace) {
                for (caption, turn) in [
                    ("Mount in front of camera", Some(0)),
                    ("Turn left 15°", Some(-1)),
                    ("Turn right 15°", Some(1)),
                    ("Turn over", Some(12)),
                ] {
                    look::button(w, list, caption, move |w| w.mount_window(window, turn));
                }
            }
            look::button(w, list, "Restore window to canvas", move |w| {
                w.mount_window(window, None)
            });
        }
        if wins.len() > SHOWN {
            look::label(
                w,
                list,
                SMALL,
                MUTED,
                &format!("and {} more windows", wins.len() - SHOWN),
            );
        }
        let row = look::row(w, holder, 8.0);
        look::button(w, row, DELETE_SELECTION, |w| {
            w.stage_command(command::DELETE_SELECTION)
        });
        let groups = look::row(w, holder, 8.0);
        look::button(w, groups, GROUP, |w| {
            w.stage_command(command::GROUP);
            w.report_operation(0, "compose a Castle");
        });
        look::button(w, groups, UNGROUP, |w| {
            w.stage_command(command::UNGROUP);
            w.report_operation(0, "ungroup a Castle");
        });
        look::button(w, groups, DETACH, |w| w.stage_command(command::DETACH));
        if let [item] = sel[..] {
            let (a, b) = (m1.clone(), m1.clone());
            look::button(w, holder, look::tr(look::Tr::EditComponent), move |_w| {
                a.push(Op::EditComponent(item))
            });
            look::button(w, holder, look::tr(look::Tr::SurfaceEffect), move |_w| {
                b.push(Op::SurfaceEffect(item))
            });
            crate::layout_panel::section(w, holder, &m1, item);
        }
    });
    let m1 = m.clone();
    let why = w.bound_label(
        page,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(SMALL, DANGER),
        move |w| w.get(m1.refused).unwrap_or_else(|| Arc::from("")),
    );
    w.semantics(
        why,
        Semantics {
            role: Role::Label,
            name: Some("Group refused".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    look::label(w, page, 18.0, INK, INFLUENCE);
    look::paragraph(
        w,
        page,
        14.0,
        MUTED,
        "Click a Sand in edit mode. This explanation stays available while you adjust its Areas. Pauses stop Area effects, sounds and boundary changes. Submitted Record changes may still finish.",
    );
    let report = look::column(w, page, 4.0);
    match w.ext::<lince_component_hosts::InfluenceReport>() {
        Some(build) => (build.0)(w, report, workspace),
        None => {
            look::paragraph(w, report, SMALL, MUTED, NO_SUBJECT);
        }
    }
    look::label(w, page, BODY, INK, "Deletion confirmation");
    let row = look::row(w, page, 8.0);
    for records in [false, true] {
        let (m1, m2) = (m.clone(), m.clone());
        let b = look::toggle(
            w,
            row,
            move |w| {
                w.with(m1.settings, |s| match records {
                    false => {
                        if s.confirm_items {
                            "Canvas items: ask"
                        } else {
                            "Canvas items: do not ask"
                        }
                    }
                    true => {
                        if s.confirm_records {
                            "Records: ask"
                        } else {
                            "Records: do not ask"
                        }
                    }
                })
                .into()
            },
            move |w| {
                let s = m2.settings_now(w);
                if s.saving_deletion {
                    return;
                }
                m2.push(Op::Set(if records {
                    Setting::ConfirmRecords(!s.confirm_records)
                } else {
                    Setting::ConfirmItems(!s.confirm_items)
                }));
            },
        );
        let m3 = m.clone();
        w.effect(move |w| {
            let saving = w.with(m3.settings, |s| s.saving_deletion);
            if let Some(sem) = w.rows.semantics.get_mut(&b) {
                sem.disabled = saving;
            }
            w.sem_dirty.insert(b);
        });
    }
    let m1 = m.clone();
    look::status(w, page, "Deletion confirmation status", move |w| {
        w.with(m1.settings, |s| {
            if s.saving_deletion {
                Arc::from("Saving settings…")
            } else {
                s.deletion_error.clone().unwrap_or_else(|| Arc::from(""))
            }
        })
    });
}

fn workspaces(w: &mut World, page: NodeIdx, m: &Rc<Model>, st: &Rc<PanelState>) {
    let m1 = m.clone();
    look::button(w, page, look::tr(look::Tr::NewWorkspace), move |_w| {
        m1.push(Op::CreateWorkspace)
    });
    let list = look::column(w, page, 4.0);
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some(look::tr(look::Tr::Workspaces).into()),
            ..Default::default()
        },
    );
    let m1 = m.clone();
    let (m2, st2) = (m.clone(), st.clone());
    look::keyed(
        w,
        list,
        move |w| {
            let rows = w.get(m1.workspaces);
            let many = rows.len() > 1;
            rows.iter()
                .map(|r| (r.id, r.active, many))
                .collect::<Vec<_>>()
        },
        move |w, parent, &(id, active, many)| {
            let row = w.owner_node(
                parent,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .gap(8.0)
                    .align(Align::Start, Align::Centre),
                Visual::NONE,
            );
            w.semantics(
                row,
                Semantics {
                    role: Role::ListItem,
                    ..Default::default()
                },
            );
            let m = m2.clone();
            let lookup = move |w: &mut World| {
                w.with(m.workspaces, |v| v.iter().find(|r| r.id == id).cloned())
            };
            let num = lookup.clone();
            w.bound_label(
                row,
                LayoutStyle::default().w(Sizing::Fixed(24.0)),
                look::text(BODY, MUTED),
                move |w| {
                    num(w)
                        .and_then(|r| r.number)
                        .map_or(Arc::from("·"), |n| n.to_string().into())
                },
            );
            let name_now = lookup(w).map(|r| r.name).unwrap_or_default();
            if active {
                let f = look::input(
                    w,
                    row,
                    LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                    "Workspace name",
                    &name_now,
                    MAX_NAME * 2,
                );
                let m = m2.clone();
                let sent = RefCell::new(name_now.to_string());
                w.effect(move |w| {
                    let Some((text, _)) = w.field_value(f) else {
                        return;
                    };
                    let composing = w.fields.get(&f).is_some_and(|fs| fs.field.is_composing());
                    let name = text.trim();
                    if composing
                        || name.is_empty()
                        || name.chars().count() > MAX_NAME
                        || *sent.borrow() == name
                    {
                        return;
                    }
                    *sent.borrow_mut() = name.to_string();
                    m.push(Op::RenameWorkspace {
                        id,
                        name: Arc::from(name),
                    });
                });
            } else {
                let m = m2.clone();
                let label = lookup.clone();
                let b = w.bound_label(
                    row,
                    LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                    look::text(BODY, ACCENT),
                    move |w| label(w).map(|r| r.name).unwrap_or_default(),
                );
                look::make_button(w, b, None, move |_w| m.push(Op::SwitchWorkspace(id)));
            }
            if many {
                let st = st2.clone();
                icon::icon_button(
                    w,
                    row,
                    Icon::Close,
                    &format!("Remove {name_now}"),
                    move |w| w.set(st.removing, Some(id)),
                );
            }
            row
        },
    );
    let holder = look::column(w, page, 4.0);
    let (m1, st1) = (m.clone(), st.clone());
    w.effect(move |w| {
        let Some(id) = w.get(st1.removing) else {
            return;
        };
        let Some(r) = w.with(m1.workspaces, |v| v.iter().find(|r| r.id == id).cloned()) else {
            return;
        };
        let days = w.with(m1.settings, |s| s.retention_days);
        look::paragraph(
            w,
            holder,
            BODY,
            INK,
            &format!(
                "Remove {}? It and its Sands will stay in Trash for {days} days.",
                r.name
            ),
        );
        let row = look::row(w, holder, 8.0);
        let (m, st) = (m1.clone(), st1.clone());
        icon::icon_button(
            w,
            row,
            Icon::Check,
            look::tr(look::Tr::TrashWorkspace),
            move |w| {
                w.set(st.removing, None);
                m.push(Op::TrashWorkspace(id));
            },
        );
        let st = st1.clone();
        icon::icon_button(
            w,
            row,
            Icon::Close,
            look::tr(look::Tr::KeepWorkspace),
            move |w| w.set(st.removing, None),
        );
    });
    let m1 = m.clone();
    look::value_label(
        w,
        page,
        LayoutStyle::default(),
        BODY,
        INK,
        "Trash",
        move |w| {
            format!(
                "Trash · kept for {} days",
                w.with(m1.settings, |s| s.retention_days)
            )
            .into()
        },
    );
    let row = look::row(w, page, 8.0);
    let m1 = m.clone();
    w.effect(move |w| {
        let days = w.with(m1.settings, |s| s.retention_days);
        if days > 1 {
            let m = m1.clone();
            look::button(w, row, look::tr(look::Tr::LessRetention), move |_w| {
                m.push(Op::Set(Setting::RetentionDays(days - 1)))
            });
        }
        if days < 365 {
            let m = m1.clone();
            look::button(w, row, look::tr(look::Tr::MoreRetention), move |_w| {
                m.push(Op::Set(Setting::RetentionDays(days + 1)))
            });
        }
    });
    let trash = look::column(w, page, 4.0);
    let m1 = m.clone();
    w.effect(move |w| {
        let rows = w.get(m1.trash);
        for r in rows {
            let row = look::row(w, trash, 8.0);
            look::label(
                w,
                row,
                BODY,
                MUTED,
                &format!("{} · {} days left", r.name, r.days_left),
            );
            let m = m1.clone();
            icon::icon_button(
                w,
                row,
                Icon::Reset,
                &format!("Restore {}", r.name),
                move |_w| m.push(Op::RestoreWorkspace(r.id)),
            );
        }
    });
}

/// `s` cut at `n` characters with "…".
pub fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

fn store(w: &mut World, page: NodeIdx, m: &Rc<Model>, st: &Rc<PanelState>) {
    m.ask_gallery();
    look::label(w, page, BODY, INK, look::tr(look::Tr::Filter));
    let start = st.filter.borrow().clone();
    let f = look::input(
        w,
        page,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(36.0))
            .pad(6.0),
        look::tr(look::Tr::FilterSandStore),
        &start,
        MAX_FILTER,
    );
    w.set_visual(
        f,
        Visual {
            fill: look::PANEL,
            border: look::EDGE,
            border_colour: ACCENT,
            radius: look::RADIUS,
            shadow: None,
        },
    );
    let s = st.clone();
    let filter = w.memo(move |w| {
        let t = w.field_value(f).map(|v| v.0).unwrap_or_default();
        *s.filter.borrow_mut() = t.to_string();
        t.trim().to_lowercase()
    });
    for (group, title) in [
        (Some(StoreGroup::Sands), "Sands"),
        (Some(StoreGroup::Castles), "Castles"),
        (None, look::tr(look::Tr::InWorkspace)),
    ] {
        let section = look::column(w, page, 6.0);
        let m1 = m.clone();
        let st1 = st.clone();
        w.effect(move |w| {
            let q = w.read(filter);
            let hit = |texts: &[&str]| {
                q.is_empty() || texts.iter().any(|t| t.to_lowercase().contains(&q))
            };
            match group {
                Some(g) => {
                    let kinds: Vec<_> = w.with(m1.store, |v| {
                        v.iter()
                            .enumerate()
                            .filter(|(_, k)| k.group == g && hit(&[&k.name, &k.description]))
                            .map(|(i, k)| (i as u32, k.clone()))
                            .collect()
                    });
                    if kinds.is_empty() {
                        return;
                    }
                    look::label(w, section, GROUP_HEADING, INK, title);
                    let gallery = w.get(m1.gallery);
                    for (key, k) in kinds {
                        let card = w.node(
                            section,
                            NodeKind::Box,
                            LayoutStyle::row()
                                .w(Sizing::Fill(1.0))
                                .pad(10.0)
                                .gap(10.0)
                                .align(Align::Start, Align::Start),
                            Visual {
                                fill: 0,
                                border: look::EDGE,
                                border_colour: ACCENT,
                                radius: look::RADIUS,
                                shadow: None,
                            },
                        );
                        let mini = w.node(
                            card,
                            NodeKind::Box,
                            LayoutStyle::row()
                                .fixed(PREVIEW[0], PREVIEW[1])
                                .align(Align::Centre, Align::Centre),
                            Visual::NONE,
                        );
                        if let Some((ws, part)) = gallery.as_ref().and_then(|g| {
                            g.parts
                                .iter()
                                .find(|(kind, _)| *kind == k.kind)
                                .map(|(_, p)| (g.workspace, *p))
                        }) {
                            let view = w.node(
                                mini,
                                NodeKind::Box,
                                LayoutStyle::default().fixed(MINIATURE[0], MINIATURE[1]),
                                Visual::NONE,
                            );
                            w.preview_part(view, key, ws, part);
                        }
                        let meta = w.node(
                            card,
                            NodeKind::Box,
                            LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
                            Visual::NONE,
                        );
                        let name = cut(&k.name, NAME_CHARS);
                        let title = w.label(
                            meta,
                            LayoutStyle::default(),
                            look::text(ENTRY_TITLE, INK),
                            &name,
                        );
                        w.set_text_faces(
                            title,
                            Some(Arc::from([(
                                0..name.len(),
                                lince_content::text::face_bits::BOLD,
                            )])),
                        );
                        w.label(
                            meta,
                            LayoutStyle::default().w(Sizing::Fill(1.0)),
                            look::text(ENTRY_TEXT, INK),
                            &k.description,
                        );
                        w.label(
                            meta,
                            LayoutStyle::default(),
                            look::text(SMALL, INK),
                            &format!("{} × {}", k.size[0], k.size[1]),
                        );
                        let (m, kind) = (m1.clone(), k.kind.clone());
                        look::make_button(w, card, Some(k.name.clone()), move |w| {
                            m.push(Op::AddItem { kind: kind.clone() });
                            if w.rows.is_live(f) {
                                w.set_field_text(f, "");
                            }
                        });
                    }
                }
                None => {
                    let items: Vec<_> = w.with(m1.placed, |v| {
                        v.iter().filter(|p| hit(&[&p.name])).cloned().collect()
                    });
                    if items.is_empty() {
                        return;
                    }
                    look::label(w, section, GROUP_HEADING, INK, title);
                    for p in items {
                        let card = w.node(
                            section,
                            NodeKind::Box,
                            LayoutStyle::column().w(Sizing::Fill(1.0)).pad(8.0).gap(2.0),
                            look::field_visual(),
                        );
                        look::label(w, card, BODY, INK, &cut(&p.name, NAME_CHARS));
                        look::label(
                            w,
                            card,
                            SMALL,
                            MUTED,
                            &format!("{} × {}", p.size[0], p.size[1]),
                        );
                        let row = look::row(w, card, 8.0);
                        if p.has_text {
                            let m = m1.clone();
                            let b = w.label(
                                row,
                                LayoutStyle::default().pad(4.0),
                                look::text(SMALL, ACCENT),
                                "Edit text",
                            );
                            let text_of = st1.text_of;
                            look::make_button(
                                w,
                                b,
                                Some(format!("Edit text in {}", p.name).into()),
                                move |w| {
                                    m.push(Op::EditText(p.item));
                                    w.set(text_of, Some(p.item));
                                },
                            );
                        }
                        let st = st1.clone();
                        let b = w.label(
                            row,
                            LayoutStyle::default().pad(4.0),
                            look::text(SMALL, DANGER),
                            look::tr(look::Tr::Remove),
                        );
                        look::make_button(
                            w,
                            b,
                            Some(format!("Remove {}", p.name).into()),
                            move |w| st.ask_delete(w, vec![p.item]),
                        );
                    }
                }
            }
        });
    }
}

fn licences(w: &mut World, page: NodeIdx, m: &Rc<Model>) {
    let list = look::column(w, page, 4.0);
    let m1 = m.clone();
    w.effect(move |w| {
        let all = w.get(m1.licences);
        for l in all {
            let entry = look::column(w, list, 2.0);
            let open = w.signal(false);
            let name = l.name.clone();
            let b = w.bound_label(
                entry,
                LayoutStyle::default().pad(4.0),
                look::text(BODY, ACCENT),
                move |w| format!("{} {}", if w.get(open) { "−" } else { "+" }, name).into(),
            );
            look::make_button(w, b, Some(l.name.clone()), move |w| {
                let o = w.peek(open).unwrap_or(false);
                w.set(open, !o);
            });
            let body = look::column(w, entry, 2.0);
            w.effect(move |w| {
                let o = w.get(open);
                if let Some(sem) = w.rows.semantics.get_mut(&b) {
                    sem.expanded = Some(o);
                }
                w.sem_dirty.insert(b);
                if o {
                    look::label(w, body, SMALL, MUTED, &l.author);
                    look::paragraph(w, body, SMALL, INK, &l.text);
                }
            });
        }
    });
}
