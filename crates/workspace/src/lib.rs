//! Components that act on the workspace, as ordinary elements (`05u` #38): the edit panel, the
//! operation palette, the deletion confirmation, tooltips, the shortcut editor, the tutorial's
//! card, Overview, and the toolbar and corner mark a new workspace starts with. Each is a component like
//! any other — rows, bindings, handlers and requests built by a Builder over `lince-content` — and
//! each costs what any element costs. The defaults are ordinary saved placements pinned to the
//! screen ([`Workspace::defaults`]), which the user can remove, move and restyle like any element.
//!
//! How each component works follows the design: the Stage does what must be instant (modes, placement, timers, dragging), Content builds what is
//! shown (`05ac`). A component never runs every frame, never knows where it is on the canvas, never
//! keeps its own copy of a Record and owns nothing that outlives its scope.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`model`] | the workspace's state as the Program sets it, and the operations the components hand back |
//! | [`toolbar`] | the toolbar (the Edit toggle, the camera controls) and its corner mark |
//! | [`edit`] | the edit panel |
//! | [`palette`] | the Operation palette |
//! | [`confirm`] | the deletion confirmation |
//! | [`tooltip`] | tooltips |
//! | [`keys`] | key combinations and the rules for binding them |
//! | [`layout_panel`] | an item's Layout panel: its size and its rule; what waits on a container Sand |
//! | [`shortcuts`] | the shortcut editor |
//! | [`overview`] | Overview |
//! | [`tutorial`] | the tutorial's card |
//! | [`picker`] | the interface's file picker (`05u` #40) |
//! | [`responding`] | the notice of programs not responding |
//! | [`refused`] | the notice of a refused command's reason |
//! | [`tabs`] | the tabs of a compact group, in the band at the top of its tile |
//! | [`switcher`] | the list of the most-recently-used switcher |
//! | [`accordion`] | a page's collapsible section, the old edit panel's accordion |
//! | [`item`] | the selected item's components: the action bar, Item controls, Record properties, the choosers |
//! | [`scene`] | the Scene document inspector of the Workspaces page |
//! | [`component`] | the "Native component" inspector |
//!
//! The Program installs the components once ([`Workspace::install`]), seeds a new workspace's saved
//! scene with [`Workspace::defaults`], gives each item the builder of its kind
//! ([`Workspace::builder`]), keeps the workspace's state in [`Workspace::model`] and carries out
//! what [`model::Model::take_ops`] hands it.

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
use lince_content::vocab::{CoverRect, Pose, ScreenPin, Visible, command, layer};
use lince_content::world::{Builder, World};
use lince_content::world::{DeclareAt, ShellEvent};
use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

/// What the Program gives the components from outside Content.
#[derive(Clone)]
pub struct Env {
    /// Civil time with a time-zone database, for the schedule editor (UTC only without it).
    pub zones: Option<Rc<dyn lince_controls::Zones>>,
    /// The subscription ids of the palettes' catalogues, from this one up.
    pub catalogue_sub: SubId,
    /// The Program's folder listing for the file picker (without it the picker says files are not
    /// available and offers only Cancel).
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

/// What a component of this crate is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The toolbar at the bottom left: the Edit toggle, then the camera controls.
    Toolbar,
    /// The corner mark that reveals the toolbar.
    CornerMark,
    EditPanel,
    Palette,
    DeleteDialog,
    Tooltip,
    Tutorial,
    /// Overview; `monitor` names the output in its heading.
    Overview {
        monitor: Option<u32>,
    },
}

/// When a pinned element shows (the Stage's rule for its placement).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    Always,
    /// Exactly while edit mode is on.
    EditMode,
    /// Shown and hidden by request (a command, Escape).
    OnRequest,
    /// Revealed while the pointer is over the element of this kind or over it, hidden this many
    /// milliseconds after it leaves both; kept shown in edit mode and while the keyboard is inside.
    RevealedBy(Kind, u32),
}

/// The toolbar's and the corner mark's pin: the bottom-left corner of the usable rectangle, flush
/// (the edit panel keeps `edit::RESERVE` above it, so the two move together).
pub const BOTTOM_LEFT: ScreenPin = ScreenPin {
    anchor: [0.0, 1.0],
    offset: [0.0, 0.0],
    scale: 1.0,
};

/// Where a default element is pinned to the screen (the Stage's `ScreenPin` and `Fill`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    /// It covers the output's usable rectangle or the whole output (`Fill`), and lays its rows out
    /// inside (the edit panel's requirement is its default geometry, laid out inside the usable
    /// rectangle).
    Fill(CoverRect),
    /// A box of natural `size` logical px pinned to the screen by `pin` (`ScreenPin::place`: the
    /// point at fraction `anchor` of the box sits at fraction `anchor` of the usable rectangle,
    /// plus `offset`; the box is `size` times `scale`). The Program seeds it as the scene's `Pin`.
    Pin { pin: ScreenPin, size: [f32; 2] },
    /// Placed by the Stage next to a control each time it shows (`Popup`): the tooltip.
    Popup,
}

/// A default element: what a new workspace starts with, as an ordinary saved placement pinned to
/// the screen. The user can remove, move, restyle or replace it; the change is saved and undoable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DefaultElement {
    pub kind: Kind,
    /// The item's stored title.
    pub title: &'static str,
    pub placement: Placement,
    /// Its layer (`vocab::layer`).
    pub layer: u8,
    pub show: Show,
}

struct Shared {
    env: Env,
    model: Rc<model::Model>,
    panel: Rc<edit::PanelState>,
    palettes: PerItem<palette::PaletteState>,
    dialogs: PerItem<confirm::ConfirmState>,
    tooltips: PerItem<tooltip::TooltipState>,
    overviews: PerItem<overview::OverviewState>,
    pickers: PerItem<picker::PickerState>,
    /// The key Content gave the picker's opener (`World::set_file_picker`): only with it does a
    /// picker hand over a choice.
    picker_key: picker::Key,
    tutorial: tutorial::TutorialState,
    /// The notice of programs not responding (EL-46).
    responding: Rc<responding::RespondingState>,
    /// The notices of windows shared with a call's guests (stage 026).
    shared_windows: Rc<shared_windows::SharedState>,
    /// The notice of a refused command's reason (EL-50).
    refused: Rc<refused::RefusedState>,
    /// The tab strips of compact groups (EL-55).
    tabs: Rc<tabs::TabsState>,
    /// The switcher's list (EL-56).
    switcher: Rc<switcher::SwitcherState>,
    next_sub: Cell<SubId>,
    /// The items declared through [`Workspace::declare`], by kind: where the Stage's commands and
    /// events go.
    declared: RefCell<Vec<(Kind, ItemId, u8)>>,
}

/// The installed workspace components and the state they keep apart from their rows.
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
    /// Installs the components into Content's state.
    pub fn install(w: &mut World, env: Env) -> Workspace {
        if let Some(z) = &env.zones {
            lince_controls::set_zones(z.clone());
        }
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let model = Rc::new(model::Model::new(w, scope));
        let panel = w.within(scope, |w| Rc::new(edit::PanelState::new(w)));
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
                panel,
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
        let weak = Rc::downgrade(&ws.shared);
        *ws.shared.panel.asker.borrow_mut() =
            Some(Rc::new(move |w: &mut World, items: Vec<ItemId>| {
                if let Some(shared) = weak.upgrade() {
                    Workspace { shared }.ask_delete(w, items);
                }
            }));
        w.within(scope, |w| ws.listen(w));
        item::install(
            w,
            scope,
            &ws.shared.model,
            &ws.shared.panel,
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

    /// Finds the ready step's target (`Lesson::target`): the card's status line follows, and the
    /// Stage is asked for the cut-out over it only while it is found exactly once (TU13–TU15,
    /// TU22–TU24). Costs one emptiness test while no step names a target.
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

    /// Asks the declared deletion dialog about `items` (the Stage's gathered selection, the store's
    /// Remove: CF1, CF2).
    pub fn ask_delete(&self, w: &mut World, items: Vec<ItemId>) {
        self.ask_delete_all(w, items, Vec::new());
    }

    /// As [`Workspace::ask_delete`], with program windows to close (the Stage's gathered
    /// selection, stage DS-48).
    pub fn ask_delete_all(
        &self,
        w: &mut World,
        items: Vec<ItemId>,
        windows: Vec<lince_content::vocab::WindowId>,
    ) {
        // A modal on a hidden workspace cannot be answered.
        let shown = self.shared.model.notice_workspace(w);
        let dialog = self
            .shared
            .declared
            .borrow()
            .iter()
            .filter(|(kind, item, _)| *kind == Kind::DeleteDialog && w.items.contains_key(item))
            .max_by_key(|(_, _, workspace)| *workspace == shown)
            .map(|(_, item, _)| *item);
        if let Some(d) = dialog {
            self.request_delete_all(w, d, items, windows);
        }
    }

    pub fn env(&self) -> &Env {
        &self.shared.env
    }

    /// Declares item `item` of `kind` in Stage workspace `workspace` (the Program, for each element
    /// of a workspace's saved scene): its builder, where the Stage's commands and events for that
    /// kind go, and that it is built as soon as it is shown (`World::set_immediate`: an element is
    /// pressed the moment it appears, not 100 ms later).
    pub fn declare(&self, w: &mut World, item: ItemId, kind: Kind, title: &str, workspace: u8) {
        w.add_item(item, title, self.builder_in(kind, workspace));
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

    /// Hears the Stage: edit mode, a selection to delete, a tooltip to show; and the commands that
    /// open the palette and Overview (`World::on_shell`, `World::on_command`, in input order).
    fn listen(&self, w: &mut World) {
        let ws = self.clone();
        w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
            ShellEvent::Mode { edit } => ws.set_edit_mode(w, *edit),
            ShellEvent::CanvasZoom { workspace, zoom } => {
                let m = &ws.shared.model;
                if w.with(m.zooms, |z| z.get(workspace) != Some(zoom)) {
                    let mut z = w.peek(m.zooms).unwrap_or_default();
                    z.insert(*workspace, *zoom);
                    w.set(m.zooms, z);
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
            ShellEvent::Selection { items, windows } => {
                let m = &ws.shared.model;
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
                if let Some(p) = item.or_else(|| ws.first(|k| k == Kind::Palette)) {
                    ws.open_palette(w, p);
                }
            }),
        );
        let ws = self.clone();
        w.on_command(
            command::OPEN_OVERVIEW,
            Rc::new(move |w: &mut World, item, _seq| {
                if let Some(o) = item.or_else(|| ws.first(|k| matches!(k, Kind::Overview { .. }))) {
                    ws.open_overview(w, o);
                }
            }),
        );
        let ws = self.clone();
        let (root, opened) = (w.rt.root(), w.rt.event_name(overview::OPEN_EVENT));
        w.within(root, |w| {
            w.listen(opened, move |w, _| {
                if let Some(o) = ws.first(|k| matches!(k, Kind::Overview { .. })) {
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

    /// The notices of programs not responding (EL-46, EL-52).
    pub fn responding_state(&self) -> Rc<responding::RespondingState> {
        self.shared.responding.clone()
    }

    /// The notices of windows shared with a call's guests (stage 026).
    pub fn shared_windows_state(&self) -> Rc<shared_windows::SharedState> {
        self.shared.shared_windows.clone()
    }

    /// The notice of a refused command's reason (EL-50).
    pub fn refused_state(&self) -> Rc<refused::RefusedState> {
        self.shared.refused.clone()
    }

    /// The tab strips of compact groups (EL-55).
    pub fn tabs_state(&self) -> Rc<tabs::TabsState> {
        self.shared.tabs.clone()
    }

    /// The switcher's list (EL-56).
    pub fn switcher_state(&self) -> Rc<switcher::SwitcherState> {
        self.shared.switcher.clone()
    }

    /// The workspace's state the Program sets, and the operations it takes.
    pub fn model(&self) -> Rc<model::Model> {
        self.shared.model.clone()
    }

    /// The elements a new workspace starts with, and their default pinned placements: the corner
    /// mark and the toolbar it reveals, the edit panel shown in edit mode (420 px wide or the
    /// usable width, flush left, down to 8 px above the toolbar's Edit toggle: `05am` §6), the
    /// palette, the deletion dialog and Overview shown on request, the tooltip and the tutorial's
    /// card. The Program seeds them into the saved scene as ordinary placements.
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
                show: Show::RevealedBy(Kind::CornerMark, 1000),
            },
            DefaultElement {
                kind: Kind::EditPanel,
                title: "Edit",
                placement: Placement::Fill(CoverRect::Usable),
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

    /// Applies default element `d`'s placement, layer and visibility to `item` with the Stage's
    /// element requests (`World::pin`, `fill`, `set_layer`, `set_visible`, `reveal`): applied, not
    /// saved, for a Program that has not seeded the scene yet and for restoring a default. A
    /// reveal names the declared element of its trigger's kind: declare that one first.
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
            Show::RevealedBy(kind, ms) => match self.first(|k| k == kind) {
                Some(trigger) => w.reveal(item, trigger, ms),
                None => w.set_visible(item, Visible::Always),
            },
        }
    }

    /// The builder of an item of `kind` in Stage workspace 0.
    pub fn builder(&self, kind: Kind) -> Builder {
        self.builder_in(kind, 0)
    }

    /// The builder of an item of `kind` in Stage workspace `workspace` (the toolbar's percentage
    /// follows that workspace's canvas).
    pub fn builder_in(&self, kind: Kind, workspace: u8) -> Builder {
        let s = self.shared.clone();
        let m = s.model.clone();
        match kind {
            Kind::Toolbar => toolbar::toolbar(m.clone(), m.edit, workspace),
            Kind::CornerMark => toolbar::corner(toolbar::CORNER_COLOUR),
            Kind::EditPanel => edit::panel(m.clone(), m.edit, s.panel.clone(), workspace),
            Kind::Palette => Rc::new(move |w: &mut World, item, root| {
                let st = s.palette(w, item);
                palette::palette(s.model.clone(), s.panel.clone(), st)(w, item, root)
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
                overview::overview(s.model.clone(), st, monitor)(w, item, root)
            }),
        }
    }

    /// Edit mode changed on the Stage (what `ShellEvent::Mode` carries).
    pub fn set_edit_mode(&self, w: &mut World, on: bool) {
        if on && let Some(panel) = self.first(|k| k == Kind::EditPanel) {
            w.build_item(panel);
        }
        w.set(self.shared.model.edit, on);
    }

    /// Whether edit mode is on, as the components last heard.
    pub fn edit_mode(&self, w: &World) -> bool {
        w.peek(self.shared.model.edit).unwrap_or(false)
    }

    /// Opens the palette `item` (the Stage's `OPEN_OPERATION` command): shown with the keyboard,
    /// built now, so the keys typed next reach it in order (`05d` §7).
    pub fn open_palette(&self, w: &mut World, item: ItemId) {
        let st = self.shared.palette(w, item);
        palette::open(w, &st);
    }

    /// The Stage gathered a selection to delete (`ShellEvent::DeleteRequest`): the dialog `item`
    /// asks first, unless "Canvas items: do not ask" (CF1–CF5).
    pub fn request_delete(&self, w: &mut World, item: ItemId, items: Vec<ItemId>) {
        self.request_delete_all(w, item, items, Vec::new());
    }

    /// As [`Workspace::request_delete`], with program windows the dialog's Delete closes.
    pub fn request_delete_all(
        &self,
        w: &mut World,
        item: ItemId,
        items: Vec<ItemId>,
        windows: Vec<lince_content::vocab::WindowId>,
    ) {
        let st = self.shared.dialog(w, item);
        confirm::request_all(w, &st, &self.shared.model, items, windows);
    }

    /// Shows `text` as the tooltip `item` of control `n` (anchored: no time limit), as when the
    /// pointer enters the control (`ShellEvent::Tooltip`); `None` hides it from here.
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

    /// The control the tooltip `item` names while it is shown.
    pub fn tooltip_shown(
        &self,
        w: &mut World,
        item: ItemId,
    ) -> Option<lince_content::rows::NodeIdx> {
        self.shared.tooltip(w, item).shown()
    }

    /// Opens the file picker for `ask` (Content's `World::pick_file` calls this, as the opener the
    /// components install): a picker element declared over the output (a closed picker's id serves
    /// again), built now with the keyboard on its list, and its first listing started on a worker.
    /// Content then opens the Stage's session for it.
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
        // Over the requester: in its workspace when it is one of these components' elements (each
        // workspace has its own edit panel), else in the one the first output shows. A picker
        // declared in a workspace no output shows would cover nothing and sit at that canvas's
        // origin, off the screen.
        let workspace = self
            .shared
            .declared
            .borrow()
            .iter()
            .find(|(_, i, _)| *i == ask.requester)
            .map(|&(_, _, ws)| ws)
            .or_else(|| {
                w.peek(self.shared.model.shown)
                    .and_then(|shown| shown.get(&0).copied())
            })
            .unwrap_or(0);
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

    /// The state of picker `item` while it is open.
    pub fn picker_state(&self, w: &World, item: ItemId) -> Option<Rc<picker::PickerState>> {
        self.shared.pickers.get(w, item)
    }

    /// Opens Overview `item` (the Stage's `OPEN_OVERVIEW` command): its backdrop with the live
    /// previews under it, made the first time in Overview's workspace (EL-51).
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

    /// The backdrop under Overview `item`, once it was opened (tests, measuring).
    pub fn overview_backdrop(&self, w: &mut World, item: ItemId) -> Option<ItemId> {
        self.shared.overview(w, item).backdrop.get()
    }

    /// The pointer of a drag over Overview `item` is at height `y` in its list's viewport (`None`:
    /// it left the list, or the drag ended): near the top or bottom the list scrolls by itself,
    /// both elements as one (OV33–OV34; Content's `World::edge_scroll`). What drives it is the
    /// drag the Stage carries out (OV26–OV32, the Stage's), not built yet.
    pub fn overview_edge(&self, w: &mut World, item: ItemId, y: Option<f32>) {
        let st = self.shared.overview(w, item);
        overview::edge(w, &st, y);
    }

    /// Closes Overview `item` if it is open (the Stage's `CLOSE_OVERVIEW` command, stage DS-56).
    pub fn close_overview(&self, w: &mut World, item: ItemId) {
        let st = self.shared.overview(w, item);
        overview::close(w, &st);
    }

    /// The tutorial's cut-out over control `n` (or none): the Stage dims the output that shows it
    /// except over what shows of the control, following it every turn (`World::highlight`, stage
    /// DS-41). A control with no region (gone, not laid out) takes the dim away.
    pub fn highlight(&self, w: &mut World, n: Option<lince_content::rows::NodeIdx>) {
        let target = n.and_then(|n| w.region_of(n));
        w.highlight(target);
    }

    /// A key the Stage gave the capturing shortcut editor, with its modifiers.
    pub fn capture_key(&self, w: &mut World, chord: keys::Chord) {
        shortcuts::capture(w, &self.shared.panel.editor, &self.shared.model, chord);
    }

    /// The edit panel's view state (the tab shown, the store's filter, the shortcut editor).
    pub fn panel_state(&self) -> Rc<edit::PanelState> {
        self.shared.panel.clone()
    }

    /// Closes an item of these components: its rows go, and so does the state kept for it.
    pub fn close(&self, w: &mut World, item: ItemId) {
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

/// Installs the components (the Program's entry point, as `lince_components::Components::install`).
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
        assert_eq!(toolbar.show, Show::RevealedBy(Kind::CornerMark, 1000));
        let panel = d.iter().find(|e| e.kind == Kind::EditPanel).unwrap();
        assert_eq!(
            (panel.placement, panel.show),
            (Placement::Fill(CoverRect::Usable), Show::EditMode)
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
