//! Tools that act on the workspace, as ordinary elements (`05u` #38): the edit panel, the
//! operation palette, the deletion confirmation, tooltips, the shortcut editor, the tutorial's
//! card, Overview, and the toolbar and corner mark a new workspace starts with. Each is a tool like
//! any other — rows, bindings, handlers and requests built by a Builder over `lince-content` — and
//! each costs what any element costs. The defaults are ordinary saved placements pinned to the
//! screen ([`Workspace::defaults`]), which the user can remove, move and restyle like any element.
//!
//! What each tool can do is its parity list (`PARITY.md`); how it does it follows the design: the
//! Stage does what must be instant (modes, placement, timers, dragging), Content builds what is
//! shown (`05ac`). A tool never runs every frame, never knows where it is on the canvas, never
//! keeps its own copy of a Record and owns nothing that outlives its scope.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`model`] | the workspace's state as the Program sets it, and the operations the tools hand back |
//! | [`toolbar`] | the toolbar (the Edit toggle, the camera controls) and its corner mark |
//! | [`edit`] | the edit panel |
//! | [`palette`] | the Operation palette |
//! | [`confirm`] | the deletion confirmation |
//! | [`tooltip`] | tooltips |
//! | [`keys`] | key combinations and the rules for binding them |
//! | [`shortcuts`] | the shortcut editor |
//! | [`overview`] | Overview |
//! | [`tutorial`] | the tutorial's card |
//!
//! The Program installs the tools once ([`Workspace::install`]), seeds a new workspace's saved
//! scene with [`Workspace::defaults`], gives each item the builder of its kind
//! ([`Workspace::builder`]), keeps the workspace's state in [`Workspace::model`] and carries out
//! what [`model::Model::take_ops`] and `lince_controls::screen::take` hand it.

pub mod confirm;
pub mod edit;
pub mod keys;
pub mod model;
pub mod overview;
pub mod palette;
pub mod shortcuts;
pub mod toolbar;
pub mod tooltip;
pub mod tutorial;

use lince_content::bus::SubId;
use lince_content::reactive::RtExt;
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::screen::{self, CoverRect, Layer, Request};
use std::cell::Cell;
use std::rc::Rc;

/// What the Program gives the tools from outside Content.
#[derive(Clone)]
pub struct Env {
    /// Civil time with a time-zone database, for the schedule editor (UTC only without it).
    pub zones: Option<Rc<dyn lince_controls::Zones>>,
    /// The subscription ids of the palettes' catalogues, from this one up.
    pub catalogue_sub: SubId,
}

impl Default for Env {
    fn default() -> Self {
        Env { zones: None, catalogue_sub: 0x00C0_0000 }
    }
}

impl std::fmt::Debug for Env {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Env").field("zones", &self.zones.is_some()).field("catalogue_sub", &self.catalogue_sub).finish()
    }
}

/// What a tool of this crate is.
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
    Overview { monitor: Option<u32> },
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

/// A default element: what a new workspace starts with, as an ordinary saved placement pinned to
/// the screen. The user can remove, move, restyle or replace it; the change is saved and undoable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DefaultElement {
    pub kind: Kind,
    /// The item's stored title.
    pub title: &'static str,
    /// The rectangle of the output its placement covers (the edit panel's requirement is the
    /// default geometry of the edit panel element, laid out inside the usable rectangle).
    pub rect: CoverRect,
    pub layer: Layer,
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
    next_sub: Cell<SubId>,
}

/// The installed workspace tools and the state they keep apart from their rows.
#[derive(Clone)]
pub struct Workspace {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for Workspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workspace").field("env", &self.shared.env).finish_non_exhaustive()
    }
}

impl Workspace {
    /// Installs the tools into Content's state.
    pub fn install(w: &mut World, env: Env) -> Workspace {
        if let Some(z) = &env.zones {
            lince_controls::set_zones(z.clone());
        }
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let model = Rc::new(model::Model::new(w, scope));
        let panel = w.within(scope, |w| Rc::new(edit::PanelState::new(w)));
        let next_sub = Cell::new(env.catalogue_sub);
        Workspace { shared: Rc::new(Shared { env, model, panel, palettes: PerItem::default(), dialogs: PerItem::default(), tooltips: PerItem::default(), overviews: PerItem::default(), next_sub }) }
    }

    pub fn env(&self) -> &Env {
        &self.shared.env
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
            DefaultElement { kind: Kind::CornerMark, title: "Show controls", rect: CoverRect::Usable, layer: Layer::Corner, show: Show::Always },
            DefaultElement { kind: Kind::Toolbar, title: "Workspace controls", rect: CoverRect::Usable, layer: Layer::Corner, show: Show::RevealedBy(Kind::CornerMark, 1000) },
            DefaultElement { kind: Kind::EditPanel, title: "Edit", rect: CoverRect::Usable, layer: Layer::Panels, show: Show::EditMode },
            DefaultElement { kind: Kind::Palette, title: "Operation", rect: CoverRect::Usable, layer: Layer::Pickers, show: Show::OnRequest },
            DefaultElement { kind: Kind::DeleteDialog, title: "Delete canvas items", rect: CoverRect::Output, layer: Layer::Tooltips, show: Show::OnRequest },
            DefaultElement { kind: Kind::Tooltip, title: "Tooltip", rect: CoverRect::Usable, layer: Layer::Tooltips, show: Show::OnRequest },
            DefaultElement { kind: Kind::Tutorial, title: "Tutorial", rect: CoverRect::Output, layer: Layer::Tutorial, show: Show::Always },
            DefaultElement { kind: Kind::Overview { monitor: None }, title: "Overview", rect: CoverRect::Output, layer: Layer::Panels, show: Show::OnRequest },
        ]
    }

    /// The builder of an item of `kind`.
    pub fn builder(&self, kind: Kind) -> Builder {
        let s = self.shared.clone();
        let m = s.model.clone();
        match kind {
            Kind::Toolbar => toolbar::toolbar(m.clone(), m.edit),
            Kind::CornerMark => toolbar::corner(toolbar::CORNER_COLOUR),
            Kind::EditPanel => edit::panel(m.clone(), m.edit, s.panel.clone()),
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
            Kind::Tutorial => tutorial::card(m),
            Kind::Overview { monitor } => Rc::new(move |w: &mut World, item, root| {
                let st = s.overview(w, item);
                overview::overview(s.model.clone(), st, monitor)(w, item, root)
            }),
        }
    }

    /// Edit mode changed on the Stage (what `ShellEvent::Mode` carries).
    pub fn set_edit_mode(&self, w: &mut World, on: bool) {
        w.set(self.shared.model.edit, on);
    }

    /// Whether edit mode is on, as the tools last heard.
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
        let st = self.shared.dialog(w, item);
        confirm::request(w, &st, &self.shared.model, items);
    }

    /// The pointer entered control `n` or the keyboard reached it and its region carries `text`
    /// (`ShellEvent::Tooltip`); `None` hides the tooltip `item`.
    pub fn tooltip(&self, w: &mut World, item: ItemId, shown: Option<(lince_content::rows::NodeIdx, &str, bool)>) {
        let st = self.shared.tooltip(w, item);
        match shown {
            Some((n, text, anchored)) => tooltip::show(w, &st, n, text, anchored),
            None => tooltip::hide(w, &st),
        }
    }

    /// Opens Overview `item` (the Stage's `OPEN_OVERVIEW` command).
    pub fn open_overview(&self, w: &mut World, item: ItemId) {
        let st = self.shared.overview(w, item);
        overview::open(w, &st);
    }

    /// The tutorial's highlight on control `n` (or nothing): the Stage dims the screen except a
    /// cut-out that follows it.
    pub fn highlight(&self, w: &World, n: Option<lince_content::rows::NodeIdx>) {
        let target = n.filter(|n| w.rows.is_live(*n)).map(|n| {
            let (slot, rect) = screen::anchor_of(w, n);
            (w.rows.item[n as usize], slot, Some(rect))
        });
        screen::push(Request::Highlight { target });
    }

    /// A key the Stage gave the capturing shortcut editor, with its modifiers.
    pub fn capture_key(&self, w: &mut World, chord: keys::Chord) {
        shortcuts::capture(w, &self.shared.panel.editor, &self.shared.model, chord);
    }

    /// The edit panel's view state (the tab shown, the store's filter, the shortcut editor).
    pub fn panel_state(&self) -> Rc<edit::PanelState> {
        self.shared.panel.clone()
    }

    /// Closes an item of these tools: its rows go, and so does the state kept for it.
    pub fn close(&self, w: &mut World, item: ItemId) {
        w.remove_item(item);
        self.shared.palettes.forget(w, item);
        self.shared.dialogs.forget(w, item);
        self.shared.tooltips.forget(w, item);
        self.shared.overviews.forget(w, item);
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
        let st = self.dialogs.get_or_make(w, item, confirm::ConfirmState::new);
        st.item.set(item);
        st
    }

    fn tooltip(&self, w: &mut World, item: ItemId) -> Rc<tooltip::TooltipState> {
        let st = self.tooltips.get_or_make(w, item, tooltip::TooltipState::new);
        st.item.set(item);
        st
    }

    fn overview(&self, w: &mut World, item: ItemId) -> Rc<overview::OverviewState> {
        let st = self.overviews.get_or_make(w, item, |_| overview::OverviewState::new());
        st.item.set(item);
        st
    }
}

/// Installs the tools (the Program's entry point, as `lince_components::Tools::install`).
pub fn install(w: &mut World, env: Env) -> Workspace {
    Workspace::install(w, env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_pin_each_tool_once_and_the_toolbar_is_revealed_by_the_corner() {
        let d = Workspace::defaults();
        assert_eq!(d.len(), 8);
        let toolbar = d.iter().find(|e| e.kind == Kind::Toolbar).unwrap();
        assert_eq!(toolbar.show, Show::RevealedBy(Kind::CornerMark, 1000));
        let panel = d.iter().find(|e| e.kind == Kind::EditPanel).unwrap();
        assert_eq!((panel.rect, panel.show), (CoverRect::Usable, Show::EditMode));
    }
}
