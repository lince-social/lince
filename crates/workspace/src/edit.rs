mod workspace_list;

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

pub const SIZE: [f32; 2] = lince_content::vocab::EDIT_PANEL_SIZE;
pub const WIDTH: f32 = SIZE[0];
pub const GAP: f32 = 8.0;
pub const FRAME_PAD: f32 = 16.0;
pub const FRAME_GAP: f32 = 10.0;
pub const BAR_ROOM: f32 = 10.0;
pub const RESERVE: f32 = GAP + toolbar::CONTROL_H + toolbar::PAD;
pub const MAX_NAME: usize = 80;
pub const MAX_FILTER: usize = 200;
pub const NAME_CHARS: usize = 22;
pub const PREVIEW: [f32; 2] = [72.0, 64.0];
pub const MINIATURE: [f32; 2] = [68.0, 60.0];
pub const ENTRY_TITLE: f32 = 16.0;
pub const ENTRY_TEXT: f32 = 13.0;
pub const TAB_GAP: f32 = 8.0;
pub const PAGE_HEADING: f32 = look::TITLE;
pub const GROUP_HEADING: f32 = look::SECTION;
pub const SHOWN: usize = 6;
pub const DELETE_SELECTION: &str = "Delete selection";
pub const GROUP: &str = "Group";
pub const UNGROUP: &str = "Ungroup";
pub const DETACH: &str = "Detach from group";
pub const INFLUENCE: &str = "Rules affecting a Sand";
pub const NO_SUBJECT: &str = "Select a Sand to inspect its evaluated rules.";
pub const NOTHING_SELECTED: &str = "Nothing selected. Click a Sand in edit mode to select it.";
const INTERFACE_SECTION: &str = "interface";
pub const UNLOCK_CONTROLS: &str = "Unlock workspace controls";
pub const LOCK_CONTROLS: &str = "Lock workspace controls";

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

    pub fn caption(self) -> &'static str {
        match self {
            Tab::Store => look::tr(look::Tr::StoreTab),
            Tab::Areas => look::tr(look::Tr::AreasTab),
            t => t.name(),
        }
    }

    pub fn heading(self) -> &'static str {
        match self {
            Tab::Workspaces => look::tr(look::Tr::Workspace),
            Tab::Areas => look::tr(look::Tr::AreasTab),
            t => t.name(),
        }
    }
}

pub struct PanelState {
    pub tab: Signal<Tab>,
    pub filter: RefCell<String>,
    pub removing: Signal<Option<u32>>,
    tabs: RefCell<Vec<(Tab, NodeIdx)>>,
    pub frame: Cell<NodeIdx>,
    pub item: Cell<ItemId>,
    pub editor: Rc<crate::shortcuts::EditorState>,
    pub text_of: Signal<Option<ItemId>>,
    customization_visit: Signal<u64>,
}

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

    pub fn tab_button(&self, tab: Tab) -> Option<NodeIdx> {
        self.tabs
            .borrow()
            .iter()
            .find(|(t, _)| *t == tab)
            .map(|(_, n)| *n)
    }
}

pub fn panel_control(width: f32) -> lince_content::vocab::WorkspaceControl {
    lince_content::vocab::WorkspaceControl::Panel {
        width: if width > 0.0 { width.round() } else { WIDTH } as u16,
        reserve: RESERVE as u16,
    }
}

pub fn panel(model: Rc<Model>, workspace: u8) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let edit = w.edit_signal(workspace);
        let st = model.panel(w, workspace);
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
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
        );
        let frame_layout = LayoutStyle {
            padding: [FRAME_PAD, FRAME_PAD, FRAME_PAD + BAR_ROOM, FRAME_PAD],
            ..LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(FRAME_GAP)
        };
        let frame = w.node(
            root,
            NodeKind::Box,
            frame_layout,
            Visual {
                fill: look::PANEL,
                border: 1.0,
                border_colour: ACCENT,
                ..Visual::NONE
            },
        );
        w.effect(move |w| {
            let width = lince_controls::theme::number(w, lince_controls::theme::Token::PanelWidth);
            w.workspace_control(item, panel_control(width));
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
            look::text(look::TITLE, INK),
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
        let strip = w.node(
            frame,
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
                look::set_button_selected(w, b, on);
                if let Some(sem) = w.rows.semantics.get_mut(&b) {
                    sem.checked = Some(on);
                }
                w.sem_dirty.insert(b);
            });
            tabs.push((t, b));
        }
        *st.tabs.borrow_mut() = tabs;
        let close = icon::icon_button(
            w,
            head,
            Icon::Close,
            look::tr(look::Tr::CloseEditMode),
            move |w| w.set_workspace_edit_mode(workspace, false),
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
        let owner = w.current_scope();
        let mut pages = std::collections::HashMap::new();
        let mut mounted = None;
        let (m, s) = (model.clone(), st.clone());
        w.effect(move |w| {
            let t = w.get(s.tab);
            if t == Tab::Customization {
                w.get(s.customization_visit);
            }
            let fixed = t == Tab::Store || (t == Tab::Shortcuts && w.read(tall));
            let text_of = w.get(s.text_of);
            w.untrack(|w| {
                if t != Tab::Shortcuts || text_of.is_some() {
                    crate::shortcuts::cancel_for(w, &s.editor, item);
                }
                if let Some(old) = mounted.take() {
                    w.rows.detach(old);
                    refresh_page_access(w, old);
                }
                let key = (t, fixed);
                let keep = text_of.is_none()
                    && !matches!(
                        t,
                        Tab::Customization | Tab::Information | Tab::Park | Tab::Licenses
                    );
                if keep && let Some(&node) = pages.get(&key) {
                    w.rows.append(body, node);
                    refresh_page_access(w, node);
                    mounted = Some(node);
                    use lince_content::rows::dirty;
                    w.rows.mark(body, dirty::STRUCT | dirty::MEASURE);
                    w.layout_dirty.insert(item);
                    w.hit_dirty.insert(item);
                    w.sem_dirty.insert(body);
                    w.paint_dirty.insert(w.rows.boundary[body as usize]);
                    return;
                }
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
                let scope = if keep {
                    w.new_scope_in(owner)
                } else {
                    w.current_scope()
                };
                w.within(scope, |w| {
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
                    if keep {
                        let node = if fixed {
                            page
                        } else {
                            w.rows.parent[page as usize]
                        };
                        pages.insert(key, node);
                        mounted = Some(node);
                    }
                });
            });
        });
        let s = st.clone();
        let mut was = false;
        w.effect(move |w| {
            let on = w.get(edit);
            if !on && was {
                crate::shortcuts::cancel_for(w, &s.editor, item);
            }
            if on && !was && w.location.workspace == workspace {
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

pub const KP_DELETE: u32 = 0xff9f;

pub fn is_delete(ks: u32, mods: Mods) -> bool {
    (ks == keysym::DELETE || ks == KP_DELETE)
        && mods.0 & (Mods::SHIFT | Mods::CTRL | Mods::ALT | Mods::SUPER) == 0
}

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

pub const SHORTCUTS_FIXED_H: f32 = 560.0;

fn refresh_page_access(w: &mut World, root: NodeIdx) {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if w.rows.semantics.contains_key(&n) {
            w.sem_dirty.insert(n);
        }
        stack.extend(w.rows.children(n));
    }
}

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
        Tab::General => general(w, page, m, workspace, st.tab),
        Tab::Workspaces => {
            workspaces(w, page, m, st, workspace);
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
        Tab::Store => store(w, page, m, st, workspace),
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
            let state = crate::customization::state(w);
            let per_sand = matches!(
                w.peek(state.scope),
                Some(crate::customization::Scope::Item(_))
            );
            if !per_sand {
                workspace_controls(w, page, m, workspace);
            }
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
            if per_sand {
                workspace_controls(w, page, m, workspace);
            }
            if let Some(build) = w.ext::<lince_component_hosts::DesktopSettings>() {
                (build.0)(w, page);
            }
        }
    }
}

fn workspace_controls(w: &mut World, page: NodeIdx, m: &Rc<Model>, workspace: u8) {
    let (editing, controls) = (m.editing_controls, m.clone());
    look::toggle(
        w,
        page,
        move |w| {
            Arc::from(if w.get(editing) == Some(workspace) {
                LOCK_CONTROLS
            } else {
                UNLOCK_CONTROLS
            })
        },
        move |w| {
            let unlock = w.peek(editing) != Some(Some(workspace));
            controls.edit_controls(w, unlock.then_some(workspace));
        },
    );
    look::paragraph(
        w,
        page,
        SMALL,
        MUTED,
        "Drag a gap or right-drag a button to move the controls. Drag a border to resize. The controls lock again when you leave edit mode.",
    );
    let row = look::wrap_row(w, page);
    let model = m.clone();
    w.effect(move |w| {
        if w.get(editing) != Some(workspace) {
            return;
        }
        let Some(toolbar) = w.with(model.controls, |items| {
            items
                .iter()
                .find(|c| c.1 == crate::Kind::Toolbar && c.2 == workspace)
                .map(|c| c.0)
        }) else {
            return;
        };
        let (name, cmd) = toolbar_group_action(model.toolbar_split(w, workspace));
        look::button(w, row, name, move |w| {
            w.select(vec![toolbar]);
            w.stage_command(cmd);
        });
    });
}

pub(crate) fn toolbar_group_action(split: bool) -> (&'static str, u32) {
    if split {
        ("Regroup toolbar buttons", command::GROUP)
    } else {
        ("Ungroup toolbar buttons", command::UNGROUP)
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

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

pub const VIEW_FLAT: &str = "View: Flat";
pub const VIEW_3D: &str = "View: 3D";

fn always_controls(w: &mut World, page: NodeIdx, m: &Rc<Model>) {
    setting_toggle(
        w,
        page,
        m,
        |s| format!("Always show controls: {}", on_off(s.always_controls)),
        |s| Setting::AlwaysControls(!s.always_controls),
    );
}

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
    let reload = look::button(w, row, "Save workspace now", {
        let m = m.clone();
        move |_w| m.push(Op::SaveWorkspaceNow)
    });
    let settings = m.settings;
    look::status(w,page,"Workspace file",move |w| w.with(settings, |s| s.workspace_sync.clone()));
    w.effect(move |w| {
        let path = w.with(settings, |s| s.settings_path.clone());
        let mut semantics = w.rows.semantics[&reload].clone();
        if semantics.value.as_ref() != Some(&path) {
            look::tip(w, reload, &format!("Synchronize workspace changes with {path}"), false);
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

fn tiling(w: &mut World, page: NodeIdx, m: &Rc<Model>, workspace: u8) {
    let (label, action) = (m.clone(), m.clone());
    look::toggle(
        w,
        page,
        move |w| {
            if label.is_tiled(w, workspace) {
                look::tr(look::Tr::TilingOn).into()
            } else {
                look::tr(look::Tr::TilingOff).into()
            }
        },
        move |w| action.push(Op::Set(Setting::Tiling(!action.is_tiled(w, workspace)))),
    );
}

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
        tiling(w, b, &m1, workspace);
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

fn general(w: &mut World, page: NodeIdx, m: &Rc<Model>, workspace: u8, tab: Signal<Tab>) {
    look::section_heading(w, page, "Selection");
    let holder = look::column(w, page, 4.0);
    let m1 = m.clone();
    w.effect(move |w| {
        let sel = w.get(m1.selection);
        let wins = w.get(m1.selection_windows);
        if w.get(m1.selection_workspace)
            .is_some_and(|ws| ws != workspace)
            || sel.is_empty() && wins.is_empty()
        {
            look::paragraph(w, holder, SMALL, MUTED, NOTHING_SELECTED);
            return;
        }
        let placed = m1.placed_in(w, workspace);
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
            let entry = placed.iter().find(|p| p.item == item);
            let name: Arc<str> = entry
                .map(|p| p.name.clone())
                .or_else(|| w.items.get(&item).map(|i| i.title.clone()))
                .unwrap_or_else(|| format!("Item {item}").into());
            let row = look::row(w, list, look::COLUMN_GAP);
            let l = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(look::BODY, INK),
                &cut(&name, 48),
            );
            if let Some(entry) = entry {
                let fallback = entry.size;
                w.bound_label(
                    row,
                    LayoutStyle::default(),
                    look::text(SMALL, MUTED),
                    move |w| {
                        let [width, height] = if w.items.contains_key(&item) {
                            w.item_size(item)
                        } else {
                            fallback
                        };
                        format!("{width:.0} × {height:.0}").into()
                    },
                );
            }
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
        if let [item] = sel[..]
            && wins.is_empty()
            && let Some((kind, ws)) = m1.control(w, item)
        {
            if matches!(kind, crate::Kind::Toolbar | crate::Kind::ToolbarButton(_)) {
                let (name, cmd) = toolbar_group_action(m1.toolbar_split(w, ws));
                look::button(w, holder, name, move |w| w.stage_command(cmd));
            }
            return;
        }
        let groups = look::wrap_row(w, holder);
        look::button(w, groups, GROUP, |w| {
            w.stage_command(command::GROUP);
            w.report_operation(0, "compose a Castle");
        });
        look::button(w, groups, UNGROUP, |w| {
            w.stage_command(command::UNGROUP);
            w.report_operation(0, "ungroup a Castle");
        });
        look::button(w, groups, DETACH, |w| w.stage_command(command::DETACH));
        let delete = look::button(w, groups, DELETE_SELECTION, |w| {
            w.stage_command(command::DELETE_SELECTION)
        });
        look::bind_action_style(w, delete, look::ActionStyle::Destructive, |_| false);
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
    look::section_heading(w, page, look::tr(look::Tr::Workspace));
    always_controls(w, page, m);
    workspace_settings(w, page, m);
    tiling(w, page, m, workspace);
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
    let toggles = look::column(w, page, 4.0);
    shader(w, page, m);
    look::section_heading(w, page, INFLUENCE);
    look::paragraph(
        w,
        page,
        look::BODY,
        MUTED,
        "Click a Sand in edit mode. This explanation stays available while you adjust its Areas. Pauses stop Area effects, sounds and boundary changes. Submitted Record changes may still finish.",
    );
    let report = look::column(w, page, 4.0);
    let model = m.clone();
    w.effect(move |w| {
        if w.get(tab) == Tab::General {
            w.untrack(|w| inspection(w, toggles, &model, workspace));
            w.untrack(
                |w| match w.ext::<lince_component_hosts::InfluenceReport>() {
                    Some(build) => (build.0)(w, report, workspace),
                    None => {
                        look::paragraph(w, report, SMALL, MUTED, NO_SUBJECT);
                    }
                },
            );
        }
    });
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

fn workspaces(w: &mut World, page: NodeIdx, m: &Rc<Model>, st: &Rc<PanelState>, workspace: u8) {
    if let Some(temporary) = w.ext::<lince_component_hosts::TemporaryWorkspaceControls>() {
        (temporary.0)(w, page);
    }
    let m1 = m.clone();
    look::button(w, page, look::tr(look::Tr::NewWorkspace), move |w| {
        m1.push_on(Op::CreateWorkspace, w.location)
    });
    workspace_list::build(w, page, m, st.removing, workspace);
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
                m.push_on(Op::TrashWorkspace(id), w.location);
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

pub fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

fn store_tasks(name: &str) -> &'static str {
    match name {
        "Organ" => "saved components componentes salvos",
        "Command Castle" => "Bash Lingua script shell run history output working directory executar comando histórico saída diretório",
        "Mechanism editor" => "hinge physics gravity joint impulse slider rigid body motor simulation mechanism física gravidade junta dobradiça corpo rígido mecanismo",
        "Ailuros Project" => "circuit resistor capacitor component library assembly electronics circuito resistência montagem eletrônica",
        "Sync Castle" => "synchronize folders send files conflict history sincronizar pastas arquivos conflito histórico",
        "Transfer Castle" => "commitment promises transport delivery signer transferências promessas entrega transporte",
        "Karma Castle" => "rules automation schedule pause simulation regras automação agendar pausar simulação",
        "Record Castle" => "create find planning notes registro criar procurar planejamento",
        "Protein Castle" => "find records filters query conditions consulta filtros condições",
        "Xeno" => "fiote chat thread conversation model provider voice organ contacts address book add contact pair QR code devices mail backup invitations users roles access control permissions contatos pareamento código dispositivos correio convite acesso conversa modelo provedor voz",
        "Todo" => "tasks prerequisites complete undo tarefas concluir desfazer",
        "Configuration" => "language settings device idioma configurações dispositivo",
        _ => "",
    }
}

pub fn show_item(w: &mut World, item: ItemId) {
    w.select(vec![item]);
    w.stage_command(command::BRING_TO_FRONT);
    w.activate(lince_content::vocab::Placed::Item(item));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetAction {
    Preview,
    Add,
}

pub fn preset_row(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    description: &str,
    working: Signal<bool>,
    run: impl Fn(&mut World, PresetAction) + Copy + 'static,
) {
    let row = look::row(w, parent, 6.);
    let label = look::paragraph(w, row, BODY, INK, name);
    look::tip(w, label, description, false);
    for (action, glyph, title, tip) in [
        (
            PresetAction::Preview,
            Icon::Eye,
            format!("Preview {name}"),
            format!("Open {name} temporarily. Closing it discards the layout."),
        ),
        (
            PresetAction::Add,
            Icon::CopyPlus,
            format!("Add {name} to my workspaces"),
            format!("Add a private copy of {name} to my workspaces and open it."),
        ),
    ] {
        let button = icon::light_button(w, row, glyph, &title, move |w| {
            if w.peek(working) == Some(false) {
                run(w, action);
            }
        });
        look::tip(w, button, &tip, false);
        w.effect(move |w| {
            let busy = w.get(working);
            if let Some(sem) = w.rows.semantics.get_mut(&button) {
                sem.disabled = busy;
                w.sem_dirty.insert(button);
            }
        });
    }
}

fn store_heading(w: &mut World, parent: NodeIdx, title: &str, name: &str) -> Signal<bool> {
    let open = w.signal(true);
    let row = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .pad(7.0)
            .gap(6.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    icon::disclosure(w, row, open, ACCENT);
    look::label(w, row, GROUP_HEADING, INK, title);
    look::flat_button(w, row, look::SUBTLE);
    look::make_button(w, row, Some(name.into()), move |w| {
        let expanded = w.get(open);
        w.set(open, !expanded);
    });
    w.effect(move |w| {
        let expanded = w.get(open);
        lince_controls::dropdown::set_expanded(w, row, expanded);
    });
    open
}

fn store(w: &mut World, page: NodeIdx, m: &Rc<Model>, st: &Rc<PanelState>, workspace: u8) {
    m.ask_gallery();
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
            border_colour: look::BORDER,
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
    let scroll = w.node(
        page,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .scroll_y(),
        Visual::NONE,
    );
    let list = look::column(w, scroll, 6.);
    let sands_open = store_heading(w, list, "Sands", "All sands");
    let sands = look::column(w, list, 6.);
    let workspaces_open = w.ext::<lince_component_hosts::WorkspacePresets>().map(|presets| {
        let open = store_heading(w, list, "Workspaces", "All workspaces");
        let section = look::column(w, list, 6.);
        w.effect(move |w| {
            if !w.get(open) {
                return;
            }
            let query = w.read(filter);
            w.untrack(|w| (presets.0)(w, section, &query));
        });
        open
    });
    w.effect(move |w| {
        if !w.read(filter).is_empty() {
            w.set(sands_open, true);
            if let Some(open) = workspaces_open {
                w.set(open, true);
            }
        }
    });
    for (group, title) in [
        (Some(StoreGroup::Sands), "Sands"),
        (Some(StoreGroup::Castles), "Castles"),
        (None, look::tr(look::Tr::InWorkspace)),
    ] {
        let section = look::column(w, if group.is_some() { sands } else { list }, 6.0);
        let m1 = m.clone();
        let st1 = st.clone();
        w.effect(move |w| {
            if group.is_some() && !w.get(sands_open) {
                return;
            }
            let q = w.read(filter);
            let hit = |texts: &[&str]| {
                q.is_empty() || texts.iter().any(|t| t.to_lowercase().contains(&q))
            };
            match group {
                Some(g) => {
                    let kinds: Vec<_> = w.with(m1.store, |v| {
                        v.iter()
                            .enumerate()
                            .filter(|(_, k)| k.group == g && hit(&[&k.name, &k.description, store_tasks(&k.name)]))
                            .map(|(i, k)| (i as u32, k.clone()))
                            .collect()
                    });
                    if kinds.is_empty() {
                        return;
                    }
                    if g == StoreGroup::Castles {
                        look::section_heading(w, section, title);
                    }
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
                                border_colour: look::BORDER,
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
                            m.push_on(
                                Op::AddItem { kind: kind.clone() },
                                lince_content::world::Location { workspace, ..w.location },
                            );
                            if w.rows.is_live(f) {
                                w.set_field_text(f, "");
                            }
                        });
                    }
                }
                None => {
                    let items: Vec<_> = m1.placed_in(w, workspace)
                        .into_iter()
                        .filter(|p| hit(&[&p.name]))
                        .collect();
                    if items.is_empty() {
                        return;
                    }
                    look::section_heading(w, section, title);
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
                        let show = w.label(
                            row,
                            LayoutStyle::default().pad(4.0),
                            look::text(SMALL, ACCENT),
                            "Show",
                        );
                        look::make_button(
                            w,
                            show,
                            Some(format!("Show {}", p.name).into()),
                            move |w| show_item(w, p.item),
                        );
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
                            move |w| {
                                w.select(vec![p.item]);
                                w.stage_command(command::DELETE_SELECTION);
                            },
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
