pub mod accordion;
pub mod areas;
pub mod component;
pub mod confirm;
pub mod customization;
pub mod edit;
pub mod item;
pub mod kamalie_room;
pub mod keys;
pub mod layout_container;
pub mod layout_panel;
pub mod model;
pub mod overview;
pub mod palette;
pub mod picker;
pub mod refused;
pub mod responding;
pub mod scene;
pub mod shared_windows;
pub mod shortcuts;
pub mod switcher;
pub mod tabs;
pub mod toolbar;
pub mod tooltip;
pub mod tutorial;

use lince_content::bus::SubId;
use lince_content::files::PickerAsk;
use lince_content::reactive::RtExt;
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::vocab::{CoverRect, Pose, ScreenPin, Visible, WorkspaceControl, command, layer};
use lince_content::world::{Builder, World};
use lince_content::world::{DeclareAt, ShellEvent};
use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
pub struct Env {
    pub zones: Option<Rc<dyn lince_controls::Zones>>,
    pub catalogue_sub: SubId,
    pub folders: Option<std::sync::Arc<dyn picker::Folders>>,
}

impl Default for Env {
    fn default() -> Self {
        Env {
            zones: None,
            catalogue_sub: 0x00C0_0000,
            folders: None,
        }
    }
}

impl std::fmt::Debug for Env {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Env")
            .field("zones", &self.zones.is_some())
            .field("catalogue_sub", &self.catalogue_sub)
            .field("folders", &self.folders.is_some())
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Toolbar,
    ToolbarButton(toolbar::Control),
    CornerMark,
    EditPanel,
    Palette,
    DeleteDialog,
    Tooltip,
    Tutorial,
    Overview { monitor: Option<u32> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    Always,
    EditMode,
    OnRequest,
    RevealedBy(Kind, u32),
}

pub const BOTTOM_LEFT: ScreenPin = ScreenPin {
    anchor: [0.0, 1.0],
    offset: [0.0, 0.0],
    scale: 1.0,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    Fill(CoverRect),
    Pin { pin: ScreenPin, size: [f32; 2] },
    Popup,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DefaultElement {
    pub kind: Kind,
    pub title: &'static str,
    pub placement: Placement,
    pub layer: u8,
    pub show: Show,
}

struct Shared {
    env: Env,
    model: Rc<model::Model>,
    palettes: PerItem<palette::PaletteState>,
    dialogs: PerItem<confirm::ConfirmState>,
    tooltips: PerItem<tooltip::TooltipState>,
    overviews: PerItem<overview::OverviewState>,
    pickers: PerItem<picker::PickerState>,
    picker_key: picker::Key,
    tutorial: tutorial::TutorialState,
    responding: Rc<responding::RespondingState>,
    shared_windows: Rc<shared_windows::SharedState>,
    refused: Rc<refused::RefusedState>,
    tabs: Rc<tabs::TabsState>,
    switcher: Rc<switcher::SwitcherState>,
    next_sub: Cell<SubId>,
    declared: RefCell<Vec<(Kind, ItemId, u8)>>,
}

pub type RecordDeleteHandler = dyn Fn(&mut World, &[ItemId], &Rc<model::Model>) -> bool;

pub struct RecordDelete(pub Rc<RecordDeleteHandler>);

#[derive(Clone)]
pub struct Workspace {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for Workspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workspace")
            .field("env", &self.shared.env)
            .finish_non_exhaustive()
    }
}

impl Workspace {
    pub fn install(w: &mut World, env: Env) -> Workspace {
        if let Some(z) = &env.zones {
            lince_controls::set_zones(z.clone());
        }
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let model = Rc::new(model::Model::new(w, scope));
        let next_sub = Cell::new(env.catalogue_sub);
        let tutorial = w.within(scope, tutorial::TutorialState::new);
        let responding = w.within(scope, |w| Rc::new(responding::RespondingState::new(w)));
        let refused = w.within(scope, |w| Rc::new(refused::RefusedState::new(w)));
        let tabs = Rc::new(tabs::TabsState::new(scope));
        let switcher = w.within(scope, |w| Rc::new(switcher::SwitcherState::new(w)));
        let ws = Workspace {
            shared: Rc::new(Shared {
                env,
                model,
                palettes: PerItem::default(),
                dialogs: PerItem::default(),
                tooltips: PerItem::default(),
                overviews: PerItem::default(),
                pickers: PerItem::default(),
                picker_key: Default::default(),
                tutorial,
                responding,
                shared_windows: Rc::default(),
                refused,
                tabs,
                switcher,
                next_sub,
                declared: RefCell::new(Vec::new()),
            }),
        };
        w.within(scope, |w| ws.listen(w));
        item::install(
            w,
            scope,
            &ws.shared.model,
            &ws.shared.tabs,
        );
        let (m, st) = (ws.shared.model.clone(), ws.shared.responding.clone());
        w.within(scope, |w| responding::follow(w, m, st));
        let (m, st) = (ws.shared.model.clone(), ws.shared.shared_windows.clone());
        w.within(scope, |w| shared_windows::follow(w, m, st));
        let opener = ws.clone();
        let key = w.set_file_picker(Rc::new(move |w: &mut World, ask: &PickerAsk| {
            opener.open_picker(w, ask)
        }));
        *ws.shared.picker_key.borrow_mut() = Some(key);
        let tracker = ws.clone();
        w.on_turn_end(Rc::new(move |w: &mut World| tracker.track_target(w)));
        ws
    }

    pub fn track_target(&self, w: &mut World) {
        let target = w.with(self.shared.model.lesson, |l| {
            l.as_ref()
                .filter(|l| l.practice)
                .and_then(|l| l.target.clone())
        });
        let st = &self.shared.tutorial;
        let found = match &target {
            Some(t) => tutorial::find(w, t),
            None => tutorial::Found::None,
        };
        if w.peek(st.found) != Some(found) {
            w.set(st.found, found);
        }
        let n = match found {
            tutorial::Found::Once(n) => Some(n),
            _ => None,
        };
        let laid_out = n
            .and_then(|n| w.region_of(n))
            .filter(|r| r.2[2] > 0.0 || r.2[3] > 0.0);
        if let Some(n) = n
            && laid_out.is_none()
            && st.retried.get() != Some(n)
        {
            st.retried.set(Some(n));
            w.poster().post(|_w| {});
        }
        if st.highlighted.get() != laid_out {
            st.highlighted.set(laid_out);
            w.highlight(laid_out);
        }
        if let Some(n) = n
            && laid_out.is_some()
            && st.scrolled.get() != Some(n)
        {
            st.scrolled.set(Some(n));
            w.scroll_into_view(n, tutorial::TARGET_MARGIN);
        }
        if n.is_none() {
            st.scrolled.set(None);
        }
        let samples = n.and_then(|_| {
            w.with(self.shared.model.lesson, |l| {
                l.as_ref()
                    .filter(|l| l.mode == tutorial::Mode::Assisted && l.closed_summary.is_none())
                    .map(|l| l.samples.clone())
            })
        });
        let allow = n.zip(samples).map(|(n, samples)| {
            let mut allow = vec![(w.rows.item[n as usize], Some(n))];
            allow.extend(
                self.shared
                    .declared
                    .borrow()
                    .iter()
                    .filter(|(k, _, _)| *k == Kind::Tutorial)
                    .map(|&(_, i, _)| (i, None)),
            );
            allow.extend(samples.into_iter().map(|s| (s, None)));
            allow
        });
        w.gate(allow);
    }

    pub fn ask_delete(&self, w: &mut World, items: Vec<ItemId>) {
        self.ask_delete_all(w, items, Vec::new());
    }

    pub fn ask_delete_all(
        &self,
        w: &mut World,
        items: Vec<ItemId>,
        windows: Vec<lince_content::vocab::WindowId>,
    ) {
        let m = &self.shared.model;
        if !self.edit_mode(w)
            && windows.is_empty()
            && w.ext::<RecordDelete>()
                .is_some_and(|handler| (handler.0)(w, &items, m))
        {
            return;
        }
        if windows.is_empty() && m.store_selection(w, &items) {
            m.push(model::Op::DeleteItems(items));
            return;
        }
        let workspace = windows.first()
            .and_then(|window| w.mounted_windows.get(window).copied())
            .unwrap_or_else(|| m.selected_workspace(w));
        if let Some(d) = self.confirm_item(w, workspace) {
            self.request_delete_all(w, d, items, windows);
        }
    }

    pub fn ask_quit(&self, w: &mut World, answer: Rc<dyn Fn(&mut World, bool)>) {
        if let Some(d) = self.confirm_item(w, w.location.workspace) {
            let st = self.shared.dialog(w, d);
            confirm::quit(w, &st, answer);
        } else {
            w.notices
                .push("Save your open files before quitting.".into());
        }
    }

    fn confirm_item(&self, w: &World, shown: u8) -> Option<ItemId> {
        self.shared
            .declared
            .borrow()
            .iter()
            .filter(|(kind, item, _)| *kind == Kind::DeleteDialog && w.items.contains_key(item))
            .max_by_key(|(_, _, workspace)| *workspace == shown)
            .map(|(_, item, _)| *item)
    }

    pub fn env(&self) -> &Env {
        &self.shared.env
    }

    pub fn declare(&self, w: &mut World, item: ItemId, kind: Kind, title: &str, workspace: u8) {
        self.declare_with(w, item, kind, title, workspace, None);
    }

    pub fn declare_with(
        &self,
        w: &mut World,
        item: ItemId,
        kind: Kind,
        title: &str,
        workspace: u8,
        bell: Option<toolbar::Bell>,
    ) {
        let role = match kind {
            Kind::Toolbar => Some(WorkspaceControl::Toolbar),
            Kind::CornerMark => Some(WorkspaceControl::Corner),
            Kind::EditPanel => Some(edit::panel_control(edit::WIDTH)),
            Kind::ToolbarButton(_) => Some(WorkspaceControl::Button),
            _ => None,
        };
        if let Some(role) = role {
            w.workspace_control(item, role);
            let signal = self.shared.model.controls;
            let mut controls = w.peek(signal).unwrap_or_default();
            controls.retain(|c| c.0 != item);
            controls.push((item, kind, workspace));
            w.set(signal, controls);
        }
        let builder = match (kind, bell) {
            (Kind::ToolbarButton(control), bell) => {
                toolbar::standalone(self.model(), workspace, control, bell)
            }
            (Kind::Toolbar, Some(bell)) => {
                let m = self.model();
                m.toolbar_bells.borrow_mut().insert(item);
                toolbar::toolbar(m, workspace, Some(bell))
            }
            _ => self.builder_in(kind, workspace),
        };
        w.add_item(item, title, builder);
        w.set_immediate(item, true);
        let mut d = self.shared.declared.borrow_mut();
        d.retain(|(_, i, _)| *i != item);
        d.push((kind, item, workspace));
    }

    fn first(&self, f: impl Fn(Kind) -> bool) -> Option<ItemId> {
        self.shared
            .declared
            .borrow()
            .iter()
            .find(|(k, _, _)| f(*k))
            .map(|(_, i, _)| *i)
    }

    fn in_workspace(&self, workspace: u8, f: impl Fn(Kind) -> bool) -> Option<ItemId> {
        self.shared
            .declared
            .borrow()
            .iter()
            .find(|(k, _, ws)| *ws == workspace && f(*k))
            .map(|(_, i, _)| *i)
    }

    fn listen(&self, w: &mut World) {
        let ws = self.clone();
        w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
            ShellEvent::Mode { workspace, edit } => {
                if *edit {
                    let panel = ws.in_workspace(*workspace, |k| k == Kind::EditPanel);
                    if let Some(panel) = panel {
                        w.build_item(panel);
                    }
                } else if w.peek(ws.shared.model.editing_controls) == Some(Some(*workspace)) {
                    w.set(ws.shared.model.editing_controls, None);
                }
            }
            ShellEvent::TravelChanged {workspace,mode,speed} => {
                let state = ws.shared.model.travel;
                let value = (*mode, *speed);
                if w.with(state, |m| m.get(workspace) != Some(&value)) {
                    let mut modes = w.peek(state).unwrap_or_default();
                    modes.insert(*workspace,value);
                    w.set(state,modes);
                }
            }
            ShellEvent::CanvasView { workspace, zoom, tiled, .. } => {
                let m = &ws.shared.model;
                let view = (*zoom, *tiled);
                if w.with(m.views, |v| v.get(workspace) != Some(&view)) {
                    let mut views = w.peek(m.views).unwrap_or_default();
                    views.insert(*workspace, view);
                    w.set(m.views, views);
                }
            }
            ShellEvent::DeleteRequest { items, windows } => {
                ws.ask_delete_all(w, items.clone(), windows.clone())
            }
            ShellEvent::CommandRefused { command: c, reason }
                if [command::GROUP, command::UNGROUP, command::DETACH].contains(c) =>
            {
                w.set(ws.shared.model.refused, Some(reason.clone()));
            }
            ShellEvent::CommandRefused { reason, .. } => {
                refused::show(w, &ws.shared.refused, &ws.shared.model, reason.clone())
            }
            ShellEvent::PopupDismissed { popup } => {
                responding::dismissed(w, &ws.shared.responding, *popup);
                shared_windows::dismissed(w, &ws.shared.shared_windows, *popup);
                tabs::dismissed(w, &ws.shared.tabs, *popup);
            }
            ShellEvent::TileGroup {
                workspace,
                group,
                members,
                active,
            } => tabs::group(
                w,
                &ws.shared.tabs,
                &ws.shared.model,
                *workspace,
                *group,
                members,
                *active,
            ),
            ShellEvent::Switcher(ev) => {
                switcher::event(w, &ws.shared.switcher, &ws.shared.model, ev)
            }
            ShellEvent::WorkspaceShown { output, workspace } => {
                let m = &ws.shared.model;
                if w.with(m.shown, |s| s.get(output) != Some(workspace)) {
                    let mut s = w.peek(m.shown).unwrap_or_default();
                    s.insert(*output, *workspace);
                    w.set(m.shown, s);
                }
            }
            ShellEvent::Tooltip {
                node,
                on,
                text,
                anchored,
                ..
            } => {
                let Some(t) = ws.first(|k| k == Kind::Tooltip) else {
                    return;
                };
                let st = ws.shared.tooltip(w, t);
                match (on, text) {
                    (true, Some(text)) => tooltip::show(w, &st, *node, text, *anchored, false),
                    (true, None) => {}
                    (false, _) => tooltip::hidden(&st, *node),
                }
            }
            ShellEvent::Selection { items, windows, workspace } => {
                let m = &ws.shared.model;
                if w.peek(m.selection_workspace) != Some(*workspace) {
                    w.set(m.selection_workspace, *workspace);
                }
                if w.with(m.selection, |s| s != items) {
                    w.set(m.selection, items.clone());
                }
                if w.with(m.selection_windows, |s| s != windows) {
                    w.set(m.selection_windows, windows.clone());
                }
                if w.with(m.refused, |r| r.is_some()) {
                    w.set(m.refused, None);
                }
            }
            _ => {}
        }));
        let ws = self.clone();
        w.effect(move |w| {
            let now = w.focus_tracked();
            let by_keyboard = w.focus_by_keyboard;
            w.untrack(|w| {
                if let Some(t) = ws.first(|k| k == Kind::Tooltip) {
                    let st = ws.shared.tooltip(w, t);
                    tooltip::focus_moved(w, &st, now, by_keyboard);
                }
            });
        });
        let ws = self.clone();
        w.on_command(
            command::OPEN_OPERATION,
            Rc::new(move |w: &mut World, item, _seq| {
                if let Some(p) =
                    item.or_else(|| ws.in_workspace(w.location.workspace, |k| k == Kind::Palette))
                {
                    ws.open_palette(w, p);
                }
            }),
        );
        let ws = self.clone();
        w.on_command(
            command::OPEN_OVERVIEW,
            Rc::new(move |w: &mut World, item, _seq| {
                if let Some(o) = item.or_else(|| {
                    ws.in_workspace(w.location.workspace, |k| matches!(k, Kind::Overview { .. }))
                }) {
                    ws.open_overview(w, o);
                }
            }),
        );
        let ws = self.clone();
        let (root, opened) = (w.rt.root(), w.rt.event_name(overview::OPEN_EVENT));
        w.within(root, |w| {
            w.listen(opened, move |w, _| {
                if let Some(o) =
                    ws.in_workspace(w.location.workspace, |k| matches!(k, Kind::Overview { .. }))
                {
                    ws.open_overview(w, o);
                }
            });
        });
        let ws = self.clone();
        w.on_command(
            command::CLOSE_OVERVIEW,
            Rc::new(move |w: &mut World, item, _seq| {
                let all: Vec<ItemId> = match item {
                    Some(o) => vec![o],
                    None => ws
                        .shared
                        .declared
                        .borrow()
                        .iter()
                        .filter(|(k, _, _)| matches!(k, Kind::Overview { .. }))
                        .map(|&(_, i, _)| i)
                        .collect(),
                };
                for o in all {
                    ws.close_overview(w, o);
                }
            }),
        );
    }

    pub fn responding_state(&self) -> Rc<responding::RespondingState> {
        self.shared.responding.clone()
    }

    pub fn shared_windows_state(&self) -> Rc<shared_windows::SharedState> {
        self.shared.shared_windows.clone()
    }

    pub fn refused_state(&self) -> Rc<refused::RefusedState> {
        self.shared.refused.clone()
    }

    pub fn tabs_state(&self) -> Rc<tabs::TabsState> {
        self.shared.tabs.clone()
    }

    pub fn switcher_state(&self) -> Rc<switcher::SwitcherState> {
        self.shared.switcher.clone()
    }

    pub fn model(&self) -> Rc<model::Model> {
        self.shared.model.clone()
    }

    pub fn defaults() -> Vec<DefaultElement> {
        vec![
            DefaultElement {
                kind: Kind::CornerMark,
                title: "Show controls",
                placement: Placement::Pin {
                    pin: BOTTOM_LEFT,
                    size: [toolbar::CORNER, toolbar::CORNER],
                },
                layer: layer::CORNER,
                show: Show::Always,
            },
            DefaultElement {
                kind: Kind::Toolbar,
                title: "Workspace controls",
                placement: Placement::Pin {
                    pin: BOTTOM_LEFT,
                    size: toolbar::SIZE,
                },
                layer: layer::CORNER,
                show: Show::RevealedBy(Kind::CornerMark, toolbar::REVEAL_MS),
            },
            DefaultElement {
                kind: Kind::EditPanel,
                title: "Edit",
                placement: Placement::Pin {
                    pin: ScreenPin::at([0.0, 0.0]),
                    size: edit::SIZE,
                },
                layer: layer::PANEL,
                show: Show::EditMode,
            },
            DefaultElement {
                kind: Kind::Palette,
                title: "Operation",
                placement: Placement::Fill(CoverRect::Usable),
                layer: layer::MENU,
                show: Show::OnRequest,
            },
            DefaultElement {
                kind: Kind::DeleteDialog,
                title: "Delete canvas items",
                placement: Placement::Fill(CoverRect::Output),
                layer: layer::TOOLTIP,
                show: Show::OnRequest,
            },
            DefaultElement {
                kind: Kind::Tooltip,
                title: "Tooltip",
                placement: Placement::Popup,
                layer: layer::TOOLTIP,
                show: Show::OnRequest,
            },
            DefaultElement {
                kind: Kind::Tutorial,
                title: "Tutorial",
                placement: Placement::Fill(CoverRect::Output),
                layer: layer::TUTORIAL,
                show: Show::Always,
            },
            DefaultElement {
                kind: Kind::Overview { monitor: None },
                title: "Overview",
                placement: Placement::Fill(CoverRect::Output),
                layer: layer::PANEL,
                show: Show::OnRequest,
            },
        ]
    }

    pub fn apply(&self, w: &mut World, item: ItemId, d: &DefaultElement) {
        match d.placement {
            Placement::Pin { pin, .. } => w.pin(item, Some(pin)),
            Placement::Fill(rect) => w.fill(item, Some(rect)),
            Placement::Popup => return,
        }
        w.set_layer(item, d.layer);
        match d.show {
            Show::Always => w.set_visible(item, Visible::Always),
            Show::EditMode => w.set_visible(item, Visible::EditMode),
            Show::OnRequest => w.set_visible(item, Visible::Shown(false)),
            Show::RevealedBy(kind, ms) => {
                let workspace = self
                    .shared
                    .declared
                    .borrow()
                    .iter()
                    .find(|d| d.1 == item)
                    .map_or(w.location.workspace, |d| d.2);
                match self.in_workspace(workspace, |k| k == kind) {
                    Some(trigger) => w.reveal(item, trigger, ms),
                    None => w.set_visible(item, Visible::Always),
                }
            }
        }
    }

    pub fn builder(&self, kind: Kind) -> Builder {
        self.builder_in(kind, 0)
    }

    pub fn builder_in(&self, kind: Kind, workspace: u8) -> Builder {
        let s = self.shared.clone();
        let m = s.model.clone();
        match kind {
            Kind::Toolbar => toolbar::toolbar(m, workspace, None),
            Kind::ToolbarButton(control) => toolbar::standalone(m, workspace, control, None),
            Kind::CornerMark => toolbar::corner(toolbar::CORNER_COLOUR, workspace),
            Kind::EditPanel => edit::panel(m, workspace),
            Kind::Palette => Rc::new(move |w: &mut World, item, root| {
                let st = s.palette(w, item);
                let panel = s.model.panel(w, workspace);
                palette::palette(s.model.clone(), panel, st)(w, item, root)
            }),
            Kind::DeleteDialog => Rc::new(move |w: &mut World, item, root| {
                let st = s.dialog(w, item);
                confirm::dialog(s.model.clone(), st)(w, item, root)
            }),
            Kind::Tooltip => Rc::new(move |w: &mut World, item, root| {
                let st = s.tooltip(w, item);
                tooltip::tooltip(st)(w, item, root)
            }),
            Kind::Tutorial => tutorial::card(m, s.tutorial.found),
            Kind::Overview { monitor } => Rc::new(move |w: &mut World, item, root| {
                let st = s.overview(w, item);
                st.workspace.set(workspace);
                overview::overview(s.model.clone(), st, monitor)(w, item, root)
            }),
        }
    }

    pub fn set_edit_mode(&self, w: &mut World, on: bool) {
        w.shell_event(&ShellEvent::Mode {
            workspace: w.location.workspace,
            edit: on,
        });
    }

    pub fn edit_mode(&self, w: &World) -> bool {
        w.is_editing(w.location.workspace)
    }

    pub fn open_palette(&self, w: &mut World, item: ItemId) {
        let st = self.shared.palette(w, item);
        palette::open(w, &st);
    }

    pub fn request_delete(&self, w: &mut World, item: ItemId, items: Vec<ItemId>) {
        self.request_delete_all(w, item, items, Vec::new());
    }

    pub fn request_delete_all(
        &self,
        w: &mut World,
        item: ItemId,
        items: Vec<ItemId>,
        windows: Vec<lince_content::vocab::WindowId>,
    ) {
        let items: Vec<_> = items
            .into_iter()
            .filter(|&i| self.shared.model.control(w, i).is_none())
            .collect();
        if items.is_empty() && windows.is_empty() {
            return;
        }
        let st = self.shared.dialog(w, item);
        confirm::request_all(w, &st, &self.shared.model, items, windows);
    }

    pub fn tooltip(
        &self,
        w: &mut World,
        item: ItemId,
        shown: Option<(lince_content::rows::NodeIdx, &str, bool)>,
    ) {
        let st = self.shared.tooltip(w, item);
        match shown {
            Some((n, text, anchored)) => tooltip::show(w, &st, n, text, anchored, false),
            None => tooltip::hide(w, &st),
        }
    }

    pub fn tooltip_shown(
        &self,
        w: &mut World,
        item: ItemId,
    ) -> Option<lince_content::rows::NodeIdx> {
        self.shared.tooltip(w, item).shown()
    }

    pub fn open_picker(&self, w: &mut World, ask: &PickerAsk) -> Option<ItemId> {
        let item = picker::take_id(w);
        let (folders, model, key) = (
            self.shared.env.folders.clone(),
            self.shared.model.clone(),
            self.shared.picker_key.clone(),
        );
        let st = self.shared.pickers.get_or_make(w, item, |w| {
            picker::PickerState::new(w, ask.clone(), folders, model, key)
        });
        st.item.set(item);
        let workspace = self
            .shared
            .declared
            .borrow()
            .iter()
            .find(|(_, i, _)| *i == ask.requester)
            .map(|&(_, _, ws)| ws)
            .unwrap_or(w.location.workspace);
        w.declare(
            item,
            picker::TITLE,
            picker::picker(st.clone()),
            DeclareAt {
                workspace,
                pose: Pose::flat(0.0, 0.0),
                size: picker::NATURAL,
                layer: layer::TUTORIAL,
            },
        );
        w.fill(item, Some(CoverRect::Output));
        w.set_visible(item, Visible::Shown(true));
        w.build_item(item);
        picker::start(w, &st);
        Some(item)
    }

    pub fn picker_state(&self, w: &World, item: ItemId) -> Option<Rc<picker::PickerState>> {
        self.shared.pickers.get(w, item)
    }

    pub fn open_overview(&self, w: &mut World, item: ItemId) {
        let st = self.shared.overview(w, item);
        let (monitor, workspace) = self
            .shared
            .declared
            .borrow()
            .iter()
            .find(|(_, i, _)| *i == item)
            .map_or((None, 0), |&(k, _, ws)| {
                (
                    if let Kind::Overview { monitor } = k {
                        monitor
                    } else {
                        None
                    },
                    ws,
                )
            });
        st.workspace.set(workspace);
        overview::open(w, &st, &self.shared.model, monitor);
    }

    pub fn overview_backdrop(&self, w: &mut World, item: ItemId) -> Option<ItemId> {
        self.shared.overview(w, item).backdrop.get()
    }

    pub fn overview_edge(&self, w: &mut World, item: ItemId, y: Option<f32>) {
        let st = self.shared.overview(w, item);
        overview::edge(w, &st, y);
    }

    pub fn close_overview(&self, w: &mut World, item: ItemId) {
        let st = self.shared.overview(w, item);
        overview::close(w, &st);
    }

    pub fn highlight(&self, w: &mut World, n: Option<lince_content::rows::NodeIdx>) {
        let target = n.and_then(|n| w.region_of(n));
        w.highlight(target);
    }

    pub fn capture_key(&self, w: &mut World, chord: keys::Chord) {
        let panel = self.panel_state(w);
        shortcuts::capture(w, &panel.editor, &self.shared.model, chord);
    }

    pub fn panel_state(&self, w: &mut World) -> Rc<edit::PanelState> {
        self.shared.model.panel(w, w.location.workspace)
    }

    pub fn forget_controls(&self, w: &mut World, items: &[ItemId]) {
        let m = &self.shared.model;
        let mut selection = w.peek(m.selection).unwrap_or_default();
        if selection.iter().any(|i| items.contains(i)) {
            selection.retain(|i| !items.contains(i));
            if selection.is_empty() && w.peek(m.selection_windows).is_none_or(|v| v.is_empty()) {
                w.set(m.selection_workspace, None);
            }
            w.set(m.selection, selection);
        }
        let signal = m.controls;
        let mut controls = w.peek(signal).unwrap_or_default();
        let had = controls.len();
        controls.retain(|c| !items.contains(&c.0));
        if controls.len() != had {
            self.shared
                .model
                .toolbar_bells
                .borrow_mut()
                .retain(|i| !items.contains(i));
            self.shared
                .declared
                .borrow_mut()
                .retain(|c| !items.contains(&c.1));
            w.set(signal, controls);
        }
    }

    pub fn close(&self, w: &mut World, item: ItemId) {
        self.forget_controls(w, &[item]);
        if let Some(st) = self.shared.overviews.get(w, item) {
            overview::forget(w, &st);
        }
        w.remove_item(item);
        self.shared.palettes.forget(w, item);
        self.shared.dialogs.forget(w, item);
        self.shared.tooltips.forget(w, item);
        self.shared.overviews.forget(w, item);
        self.shared.pickers.forget(w, item);
    }
}

impl Shared {
    fn palette(&self, w: &mut World, item: ItemId) -> Rc<palette::PaletteState> {
        let st = self.palettes.get_or_make(w, item, |w| {
            let sub = self.next_sub.get();
            self.next_sub.set(sub.wrapping_add(1));
            palette::PaletteState::new(w, sub)
        });
        st.item.set(item);
        st
    }

    fn dialog(&self, w: &mut World, item: ItemId) -> Rc<confirm::ConfirmState> {
        let st = self
            .dialogs
            .get_or_make(w, item, confirm::ConfirmState::new);
        st.item.set(item);
        st
    }

    fn tooltip(&self, w: &mut World, item: ItemId) -> Rc<tooltip::TooltipState> {
        let st = self
            .tooltips
            .get_or_make(w, item, tooltip::TooltipState::new);
        st.item.set(item);
        st
    }

    fn overview(&self, w: &mut World, item: ItemId) -> Rc<overview::OverviewState> {
        let st = self
            .overviews
            .get_or_make(w, item, |_| overview::OverviewState::new());
        st.item.set(item);
        st
    }
}

pub fn install(w: &mut World, env: Env) -> Workspace {
    Workspace::install(w, env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_pin_each_component_once_and_the_toolbar_is_revealed_by_the_corner() {
        let d = Workspace::defaults();
        assert_eq!(d.len(), 8);
        let toolbar = d.iter().find(|e| e.kind == Kind::Toolbar).unwrap();
        assert_eq!(
            toolbar.show,
            Show::RevealedBy(Kind::CornerMark, toolbar::REVEAL_MS)
        );
        let panel = d.iter().find(|e| e.kind == Kind::EditPanel).unwrap();
        assert_eq!(
            (panel.placement, panel.show),
            (
                Placement::Pin {
                    pin: ScreenPin::at([0.0, 0.0]),
                    size: edit::SIZE,
                },
                Show::EditMode
            )
        );
        assert!(
            matches!(
                toolbar.placement,
                Placement::Pin {
                    pin: ScreenPin {
                        anchor: [0.0, 1.0],
                        ..
                    },
                    ..
                }
            ),
            "bottom-left"
        );
    }
}
