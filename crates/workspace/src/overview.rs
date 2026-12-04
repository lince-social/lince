//! Overview (`05ac` §3, parity OV): a modal over the whole output with a card per workspace — its
//! title, a live preview of the workspace and a button over each item in it.
//!
//! Two ordinary elements drawn as one (EL-51; stage DS-76, DS-77). The Stage draws a workspace's
//! live preview just above the element that asks for it, so:
//!
//! - **The backdrop** (made on demand under Overview) holds the surface, the cards' backgrounds
//!   and the previews ([`World::preview`]): what lies under a preview.
//! - **Overview itself** (the saved element the user can restyle) holds everything the user acts
//!   on: the heading, Back, the help line, the cards' titles and the item buttons — transparent over
//!   the previews, their borders and focus ring drawn above them. The keyboard, the modal and the
//!   accessibility tree stay in this one element.
//!
//! Both are laid out from one skeleton (the backdrop's text is drawn with no ink, so it takes the
//! same room and draws nothing), and their lists share one scroll offset, Content's
//! ([`World::share_scroll`]): the wheel over the list moves both in the same transaction. The
//! item buttons sit where the Stage draws the items: the Stage fits a workspace's content into a
//! preview with a margin of 5 % a side ([`fit`]), and the buttons follow the same mapping from
//! the boxes the Program gives ([`OverviewSpace`]).
//!
//! Up and Down move between the cards' titles, Left and Right along a card, Enter or a press opens
//! that workspace (and focuses the item), Escape closes Overview and the Stage gives the keyboard
//! back.

use crate::model::{Model, Op};
use lince_content::drag::{PreviewDragEvent, PreviewDragStart};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::{CoverRect, ItemId, Pose, Visible, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, World};
use lince_controls::look::{self, ACCENT, INK};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// A card's greatest width (OV11) and its preview's height (OV12).
pub const CARD_W: f32 = 960.0;
pub const PREVIEW_H: f32 = 180.0;
pub const HELP: &str = "Arrow keys: choose · Enter: open · Escape: back";
/// Overview's padding around its column: a card is as wide as the output less twice this, at most
/// [`CARD_W`].
pub const PAD: f32 = 12.0;
/// The named event that opens Overview, from anything (the Overview Sand's button sends it from
/// the root, with no payload).
pub const OPEN_EVENT: &str = "open-overview";
/// The help line's text size (the old Overview's).
pub const OVERVIEW_HELP: f32 = 13.0;
/// The backdrop's stored title.
pub const BACKDROP: &str = "Overview backdrop";
/// A preview's background: the canvas under the workspace's items (the Stage draws a preview with
/// no background of its own).
pub const CANVAS: u32 = look::token(lince_controls::theme::Token::CanvasBackground);
/// The share of a preview the Stage leaves free around the fitted content, each side (stage
/// DS-76's `PREVIEW_MARGIN`).
pub const PREVIEW_MARGIN: f64 = 0.05;
/// The zoom the Stage's preview camera keeps to (stage DS-25: 0.0001 to 3).
const ZOOM: (f64, f64) = (0.0001, 3.0);
/// Between an item button and the list's viewport edge when the keyboard brings it into view.
const REVEAL: f32 = 8.0;
/// The floating card that follows the pointer while an item is dragged onto another workspace's
/// preview (OV24): its stored title, its width (at most 80 % of Overview's) and height. The Stage
/// keeps it 12 px below and right of the pointer, inside Overview (stage DS-81).
pub const DRAG_CARD: &str = "Overview move";
pub const DRAG_CARD_W: f32 = 220.0;
pub const DRAG_CARD_H: f32 = 48.0;
/// The floating card's text away from every card (OV25).
pub const DRAG_ANYWHERE: &str = "Drag to an overview workspace · Escape cancels";
/// The outline of the card a drag is over (OV26).
pub const TARGET_BORDER: f32 = 3.0;

/// An item of a workspace as Overview shows it: its name and its box in the preview, as fractions
/// of the preview (from the Stage).
#[derive(Clone, Debug, PartialEq)]
pub struct OverviewItem {
    pub item: ItemId,
    pub name: Arc<str>,
    pub rect: [f32; 4],
    /// The item focused in its workspace (OV17).
    pub focused: bool,
}

/// What a workspace's live preview needs, as the Stage holds the workspace when Overview opens
/// (the Program sets [`Model::overview_spaces`] with [`Model::overview_items`]).
#[derive(Clone, Debug, PartialEq)]
pub struct OverviewSpace {
    /// The workspace, as [`crate::model::WorkspaceRow::id`] names it.
    pub workspace: u32,
    /// Its Stage workspace: what the preview shows.
    pub stage: u8,
    /// The world rectangle (x0, y0, x1, y1) that every shown row of it covers — what the Stage
    /// fits into a preview — when the Program knows it; otherwise the boxes' union stands in.
    pub content: Option<[f64; 4]>,
    /// Each item's box (x0, y0, x1, y1, world units): its button goes over it.
    pub boxes: Vec<(ItemId, [f64; 4])>,
}

impl OverviewSpace {
    /// The rectangle the Stage fits: `content`, else the union of the boxes; `None` when empty.
    pub fn fitted(&self) -> Option<[f64; 4]> {
        self.content.or_else(|| {
            self.boxes.iter().map(|(_, b)| *b).reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            })
        })
    }
}

/// Where world box `b` lies in a preview of `size` logical px that shows `content` as the Stage
/// fits it (stage DS-76): the content's centre at the preview's, its larger side filling all but
/// [`PREVIEW_MARGIN`] a side, at most at the camera's greatest zoom. (x, y, w, h).
pub fn fit(content: [f64; 4], size: [f32; 2], b: [f64; 4]) -> [f32; 4] {
    let (w, h) = (f64::from(size[0].max(1.0)), f64::from(size[1].max(1.0)));
    let (cw, ch) = (
        (content[2] - content[0]).max(1.0),
        (content[3] - content[1]).max(1.0),
    );
    let k = ((w / cw).min(h / ch) * (1.0 - 2.0 * PREVIEW_MARGIN)).clamp(ZOOM.0, ZOOM.1);
    let (cx, cy) = (
        (content[0] + content[2]) * 0.5,
        (content[1] + content[3]) * 0.5,
    );
    [
        (w * 0.5 + (b[0] - cx) * k) as f32,
        (h * 0.5 + (b[1] - cy) * k) as f32,
        ((b[2] - b[0]) * k) as f32,
        ((b[3] - b[1]) * k) as f32,
    ]
}

/// An item's name (OV16): control characters removed, at most 160 characters, trimmed; "Item"
/// when nothing is left.
pub fn item_name(raw: &str) -> Arc<str> {
    let s: String = raw.chars().filter(|c| !c.is_control()).take(160).collect();
    let t = s.trim();
    if t.is_empty() {
        Arc::from("Item")
    } else {
        Arc::from(t)
    }
}

/// What Overview keeps apart from its rows.
pub struct OverviewState {
    pub item: Cell<ItemId>,
    /// The Stage workspace Overview is declared in: its backdrop is made there.
    pub workspace: Cell<u8>,
    /// The backdrop under it, once made.
    pub backdrop: Cell<Option<ItemId>>,
    /// Per card: its title button, then its item buttons left to right.
    stops: RefCell<Vec<Vec<NodeIdx>>>,
    /// Shown, between [`open`] and [`close`].
    open: Cell<bool>,
    /// Overview's own list (the scroll node that takes the wheel for both elements).
    list: Cell<Option<NodeIdx>>,
    /// Per card: its workspace row and its preview's box, where a drag's target is outlined.
    previews: RefCell<Vec<(u32, NodeIdx)>>,
    /// The floating card of a drag onto a preview, once made, and its text (OV24, OV25).
    drag_card: Cell<Option<ItemId>>,
    drag_text: Cell<Option<Signal<Arc<str>>>>,
    /// The card outlined as a drag's target (OV26), by workspace row.
    target: Cell<Option<u32>>,
    /// The item the last drag moved and the card it went to: its button takes the keyboard once
    /// it shows there (OV29).
    moved: Cell<Option<(ItemId, u32)>>,
}

impl OverviewState {
    pub fn new() -> OverviewState {
        OverviewState {
            item: Cell::new(0),
            workspace: Cell::new(0),
            backdrop: Cell::new(None),
            stops: RefCell::new(Vec::new()),
            open: Cell::new(false),
            list: Cell::new(None),
            previews: RefCell::new(Vec::new()),
            drag_card: Cell::new(None),
            drag_text: Cell::new(None),
            target: Cell::new(None),
            moved: Cell::new(None),
        }
    }

    /// The floating card of a drag onto a preview, once made (tests).
    pub fn drag_card(&self) -> Option<ItemId> {
        self.drag_card.get()
    }

    /// Whether Overview is shown.
    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    /// The key of the scroll group its two lists share.
    pub fn scroll_group(&self) -> u64 {
        0x4F56_0000_0000_0000 | u64::from(self.item.get())
    }
}

impl Default for OverviewState {
    fn default() -> Self {
        OverviewState::new()
    }
}

/// Opens Overview: its backdrop first (made the first time, in Overview's workspace, its layer's
/// top), then Overview above it, modal, the keyboard on the focused item of the active workspace,
/// otherwise on that workspace's title (OV18).
pub fn open(w: &mut World, st: &Rc<OverviewState>, model: &Rc<Model>, monitor: Option<u32>) {
    let item = st.item.get();
    st.open.set(true);
    let bd = match st.backdrop.get() {
        Some(b) => b,
        None => {
            let b = w
                .alloc_item()
                .unwrap_or_else(lince_controls::screen::next_item);
            let size = w
                .items
                .get(&item)
                .map_or([CARD_W + 2.0 * PAD, 600.0], |it| it.size);
            w.declare(
                b,
                BACKDROP,
                backdrop(model.clone(), st.clone(), monitor),
                DeclareAt {
                    workspace: st.workspace.get(),
                    pose: Pose::flat(0.0, 0.0),
                    size,
                    layer: layer::PANEL,
                },
            );
            w.set_presentational(b, true);
            w.fill(b, Some(CoverRect::Output));
            st.backdrop.set(Some(b));
            b
        }
    };
    w.set_layer(bd, layer::PANEL);
    w.set_layer(item, layer::PANEL);
    w.set_visible(bd, Visible::Shown(true));
    w.set_visible(item, Visible::Shown(true));
    w.modal(item, true);
    w.build_item(bd);
    w.build_item(item);
}

/// The full speed of edge scrolling, in viewport heights per second (OV34's "Edge scroll speed"),
/// until the Program sets the user's ([`set_edge_speed`]).
pub const EDGE_SPEED: f32 = 1.0;

/// The user's edge scroll speed, shared by every Overview (`World::ext`).
struct EdgeSpeed(Cell<f32>);

/// The user's "Edge scroll speed": `percent` of the list's viewport a second at the very edge
/// (0 to 100; 0 turns edge scrolling off). It holds from the next step of a drag.
pub fn set_edge_speed(w: &mut World, percent: u32) {
    let speed = percent.min(100) as f32 / 100.0;
    match w.ext::<EdgeSpeed>() {
        Some(kept) => kept.0.set(speed),
        None => w.set_ext(Rc::new(EdgeSpeed(Cell::new(speed)))),
    }
}

/// The full speed of edge scrolling now, in viewport heights per second.
pub fn edge_speed(w: &World) -> f32 {
    w.ext::<EdgeSpeed>().map_or(EDGE_SPEED, |kept| kept.0.get())
}

/// A drag's pointer at height `y` in the list's viewport, or gone: near an edge the list scrolls
/// by itself, both elements as one, faster the nearer the edge (OV33).
pub fn edge(w: &mut World, st: &OverviewState, y: Option<f32>) {
    let Some(list) = st.list.get().filter(|&n| w.rows.is_live(n)) else {
        return;
    };
    let depth = match y {
        Some(y) if st.open.get() => {
            lince_content::scroll::edge_depth(y, w.rows.lbox[list as usize].h)
        }
        _ => 0.0,
    };
    let speed = edge_speed(w);
    w.edge_scroll(st.scroll_group(), list, depth, speed);
}

/// Closes Overview, if it is open: the Stage hides it and its backdrop and gives the keyboard back
/// (Escape, OV5; four fingers up, the Stage's `CLOSE_OVERVIEW`, DS-56).
pub fn close(w: &mut World, st: &OverviewState) {
    if !st.open.replace(false) {
        return;
    }
    let item = st.item.get();
    w.modal(item, false);
    w.dismiss(item);
    if let Some(bd) = st.backdrop.get() {
        w.set_visible(bd, Visible::Shown(false));
    }
}

/// Overview is closed for good (its item removed): its backdrop and its drag's card go with it.
pub fn forget(w: &mut World, st: &OverviewState) {
    if let Some(bd) = st.backdrop.take() {
        w.remove(&[bd]);
    }
    if let Some(c) = st.drag_card.take() {
        w.remove(&[c]);
    }
}

/// The floating card of a drag onto a preview (OV24), made the first time in Overview's
/// workspace, in the menu layer above Overview, never hit; its text back to the one away from
/// every card. The Stage pins it beside the pointer and shows it while the drag runs.
fn drag_card(w: &mut World, st: &OverviewState) -> ItemId {
    let text = match st.drag_text.get() {
        Some(t) => t,
        None => {
            let t = w.signal(Arc::from(DRAG_ANYWHERE));
            st.drag_text.set(Some(t));
            t
        }
    };
    if w.peek(text).as_deref() != Some(DRAG_ANYWHERE) {
        w.set(text, Arc::from(DRAG_ANYWHERE));
    }
    if let Some(c) = st.drag_card.get() {
        return c;
    }
    let c = w
        .alloc_item()
        .unwrap_or_else(lince_controls::screen::next_item);
    let width = (w.item_size(st.item.get())[0] * 0.8).clamp(1.0, DRAG_CARD_W);
    w.declare(
        c,
        DRAG_CARD,
        drag_card_builder(text),
        DeclareAt {
            workspace: st.workspace.get(),
            pose: Pose::flat(0.0, 0.0),
            size: [width, DRAG_CARD_H],
            layer: layer::MENU,
        },
    );
    w.set_presentational(c, true);
    w.build_item(c);
    st.drag_card.set(Some(c));
    c
}

/// The floating card: the surface colour with a 2 px accent border, its text (OV24, OV25).
fn drag_card_builder(text: Signal<Arc<str>>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
        );
        let card = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(8.0)
                .align(Align::Start, Align::Centre),
            Visual {
                fill: look::SURFACE,
                border: 2.0,
                border_colour: ACCENT,
                radius: 6.0,
                ..Visual::NONE
            },
        );
        w.bound_label(
            card,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(look::SMALL, INK),
            move |w| w.get(text),
        );
    })
}

/// The look of a card's preview box: none, as the old one (its picture of the workspace only, the
/// item buttons drawing the boxes around the items), or the target's outline (OV26).
fn preview_visual(target: bool) -> Visual {
    if target {
        Visual {
            border: TARGET_BORDER,
            border_colour: ACCENT,
            ..Visual::NONE
        }
    } else {
        Visual::NONE
    }
}

/// Outlines the card of workspace row `card` as the drag's target, or none (OV26).
fn outline(w: &mut World, st: &OverviewState, card: Option<u32>) {
    let old = st.target.replace(card);
    if old == card {
        return;
    }
    let previews = st.previews.borrow().clone();
    for (id, n) in previews {
        if (Some(id) == old || Some(id) == card) && w.rows.is_live(n) {
            w.set_visual(n, preview_visual(Some(id) == card));
        }
    }
}

/// What an item button hears of its drag onto a preview (stage DS-81): where it is — the card
/// under the pointer outlined, the floating card's text, the list scrolling near its edge — and
/// its end — the outline and the scrolling stopped, and a moved item's button focused once it
/// shows in its new card (OV25, OV26, OV29, OV33).
fn drag_heard(w: &mut World, st: &OverviewState, m: &Model, name: &str, ev: PreviewDragEvent) {
    match ev {
        PreviewDragEvent::Over { over, at } => {
            let card = over
                .filter(|p| Some(p.owner) == st.backdrop.get())
                .map(|p| p.key);
            if let Some(t) = st.drag_text.get() {
                let ws = card.and_then(|k| {
                    w.peek(m.workspaces)
                        .and_then(|rows| rows.iter().find(|r| r.id == k).map(|r| r.name.clone()))
                });
                let text: Arc<str> = match ws {
                    Some(ws) => format!("Move {name} to {ws} · Escape cancels").into(),
                    None => Arc::from(DRAG_ANYWHERE),
                };
                if w.peek(t).as_deref() != Some(&*text) {
                    w.set(t, text);
                }
            }
            outline(w, st, card);
            let y = st
                .list
                .get()
                .and_then(|l| w.region_of(l))
                .map(|(_, _, r)| at[1] - r[1]);
            edge(w, st, y);
        }
        PreviewDragEvent::Ended { carry, moved } => {
            outline(w, st, None);
            edge(w, st, None);
            if let Some(p) = moved.filter(|p| Some(p.owner) == st.backdrop.get()) {
                st.moved.set(Some((carry, p.key)));
            }
        }
    }
}

/// Which of the two elements a skeleton is built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Controls,
    Backdrop,
}

impl Part {
    /// Text in the controls, none in the backdrop (it takes the same room, drawn with no ink).
    fn ink(self, c: u32) -> u32 {
        if self == Part::Controls { c } else { 0 }
    }
}

/// Overview's builder: the element the user acts on.
pub fn overview(model: Rc<Model>, st: Rc<OverviewState>, monitor: Option<u32>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        st.item.set(item);
        skeleton(w, &model, &st, root, monitor, Part::Controls);
    })
}

/// The backdrop's builder: the surface, the cards and their previews, under Overview.
fn backdrop(model: Rc<Model>, st: Rc<OverviewState>, monitor: Option<u32>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        skeleton(w, &model, &st, root, monitor, Part::Backdrop);
    })
}

/// The column both elements are laid out from, node for node: the heading and Back, the help
/// line, and the list of cards (a title, then the preview's box). The controls add the buttons,
/// the keyboard and the names; the backdrop adds the surface, the cards' canvas and the previews.
/// A card's title, the old Overview's workspace row: as wide as the card, its 14 px text in the
/// interface colour, padding 8 × 5.
fn title_layout() -> LayoutStyle {
    LayoutStyle {
        padding: [8.0, 5.0, 8.0, 5.0],
        ..LayoutStyle::default().w(Sizing::Fill(1.0))
    }
}
/// The old Overview's buttons (its workspace rows and Back): a 1 px line in "Sand border", square
/// (they kept their own geometry, outside the shared button border and roundness).
const TITLE_VISUAL: Visual = Visual {
    fill: 0,
    border: look::LINE,
    border_colour: look::SAND_EDGE,
    radius: 0.0,
    shadow: None,
};
/// A card: as wide as the list, at most [`CARD_W`]; its title 4 above its preview (the old card's
/// row gap).
fn card_layout() -> LayoutStyle {
    LayoutStyle {
        max: [CARD_W, f32::INFINITY],
        ..LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0)
    }
}

fn skeleton(
    w: &mut World,
    model: &Rc<Model>,
    st: &Rc<OverviewState>,
    root: NodeIdx,
    monitor: Option<u32>,
    part: Part,
) {
    let controls = part == Part::Controls;
    w.set_layout(
        root,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(PAD)
            .gap(10.0)
            .align(Align::Centre, Align::Start),
    );
    w.set_visual(
        root,
        Visual {
            fill: if controls { 0 } else { look::PANEL },
            ..Visual::NONE
        },
    );
    let head = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .gap(12.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let title = monitor.map_or_else(
        || look::tr(look::Tr::ShortcutOverview).to_string(),
        |n| {
            format!(
                "{} · {} {n}",
                look::tr(look::Tr::ShortcutOverview),
                look::tr(look::Tr::OverviewMonitor)
            )
        },
    );
    let h = w.label(
        head,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(24.0, part.ink(INK)),
        &title,
    );
    let back = w.label(
        head,
        LayoutStyle::default().pad_xy(8.0, 5.0),
        look::text(look::BODY, part.ink(INK)),
        look::tr(look::Tr::Back),
    );
    w.set_visual(
        back,
        if controls {
            TITLE_VISUAL
        } else {
            Visual {
                border_colour: 0,
                ..TITLE_VISUAL
            }
        },
    );
    if controls {
        w.semantics(
            h,
            Semantics {
                role: Role::Label,
                name: Some(title.as_str().into()),
                ..Default::default()
            },
        );
        let s = st.clone();
        look::make_button(w, back, Some(look::tr(look::Tr::Back).into()), move |w| {
            close(w, &s)
        });
    }
    let m1 = model.clone();
    let help = w.bound_label(
        root,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(OVERVIEW_HELP, part.ink(INK)),
        move |w| {
            let b = w.with(m1.bindings, |b| b.clone());
            let key = w.with(m1.command_table, |t| {
                t.iter()
                    .find(|c| &*c.id == "view.overview")
                    .and_then(|c| b.of(c))
                    .map(|c| c.text())
            });
            match key {
                Some(k) => format!("{k} · {}", look::tr(look::Tr::OverviewKeys)).into(),
                None => look::tr(look::Tr::OverviewKeys).into(),
            }
        },
    );
    let list = w.node(
        root,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(12.0)
            .align(Align::Centre, Align::Start)
            .scroll_y(),
        Visual::NONE,
    );
    if controls {
        w.share_scroll(st.scroll_group(), list);
        st.list.set(Some(list));
    } else {
        w.follow_scroll(st.scroll_group(), list);
    }
    if controls {
        w.semantics(
            help,
            Semantics {
                role: Role::Label,
                name: Some("Overview help".into()),
                ..Default::default()
            },
        );
        w.semantics(
            list,
            Semantics {
                role: Role::List,
                name: Some(look::tr(look::Tr::Workspaces).into()),
                ..Default::default()
            },
        );
    }
    let (m, s) = (model.clone(), st.clone());
    w.effect(move |w| {
        let rows = w.get(m.workspaces);
        let spaces = w.get(m.overview_spaces);
        if !controls {
            for r in &rows {
                let card = w.node(list, NodeKind::Box, card_layout(), Visual::NONE);
                let t = w.label(
                    card,
                    title_layout(),
                    look::text(look::BODY, 0),
                    &card_title(r),
                );
                w.set_visual(
                    t,
                    Visual {
                        border_colour: 0,
                        ..TITLE_VISUAL
                    },
                );
                let pv = w.node(
                    card,
                    NodeKind::Box,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(PREVIEW_H)),
                    Visual {
                        fill: CANVAS,
                        ..Visual::NONE
                    },
                );
                if let Some(sp) = spaces.iter().find(|sp| sp.workspace == r.id) {
                    w.preview(pv, r.id, Some(sp.stage));
                }
            }
            return;
        }
        let items = w.get(m.overview_items);
        let width = (w.item_size(s.item.get())[0] - 2.0 * PAD).clamp(1.0, CARD_W);
        let mut stops: Vec<Vec<NodeIdx>> = Vec::with_capacity(rows.len());
        let mut previews: Vec<(u32, NodeIdx)> = Vec::with_capacity(rows.len());
        let mut first_focus = None;
        let mut moved_focus = None;
        for r in &rows {
            let card = w.node(list, NodeKind::Box, card_layout(), Visual::NONE);
            w.semantics(
                card,
                Semantics {
                    role: Role::ListItem,
                    ..Default::default()
                },
            );
            let (mm, id, ss) = (m.clone(), r.id, s.clone());
            let t = card_title(r);
            let tb = w.label(card, title_layout(), look::text(look::BODY, INK), &t);
            w.set_visual(tb, TITLE_VISUAL);
            look::make_button(w, tb, Some(t.as_str().into()), move |w| {
                mm.push(Op::OpenWorkspace {
                    workspace: id,
                    item: None,
                });
                close(w, &ss);
            });
            let mut card_stops = vec![tb];
            let space = spaces.iter().find(|sp| sp.workspace == r.id);
            let live = space.is_some();
            let preview = w.node(
                card,
                NodeKind::Box,
                LayoutStyle {
                    dir: Dir::Free,
                    ..LayoutStyle::default()
                }
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(PREVIEW_H)),
                Visual::NONE,
            );
            let frame = w.node(
                preview,
                NodeKind::Box,
                LayoutStyle {
                    dir: Dir::Free,
                    ..LayoutStyle::default()
                }
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
                preview_visual(s.target.get() == Some(r.id)),
            );
            previews.push((r.id, frame));
            let fitted = space.and_then(OverviewSpace::fitted);
            let mut its: Vec<(OverviewItem, [f32; 4])> = items
                .iter()
                .filter(|(ws, _)| *ws == r.id)
                .map(|(_, i)| {
                    let world = space
                        .and_then(|sp| sp.boxes.iter().find(|(it, _)| *it == i.item))
                        .map(|(_, b)| *b);
                    let rect = match (fitted, world) {
                        (Some(c), Some(b)) => fit(c, [width, PREVIEW_H], b),
                        _ => [
                            i.rect[0] * width,
                            i.rect[1] * PREVIEW_H,
                            i.rect[2] * width,
                            i.rect[3] * PREVIEW_H,
                        ],
                    };
                    (i.clone(), rect)
                })
                .collect();
            its.sort_by(|(_, a), (_, b)| {
                (a[0] + a[2] * 0.5)
                    .total_cmp(&(b[0] + b[2] * 0.5))
                    .then((a[1] + a[3] * 0.5).total_cmp(&(b[1] + b[3] * 0.5)))
            });
            for (it, rect) in its {
                let fill = if live { 0 } else { look::SURFACE };
                let rest = Visual {
                    fill,
                    border: if it.focused { 2.0 } else { 1.0 },
                    border_colour: if it.focused { ACCENT } else { look::SAND_EDGE },
                    ..Visual::NONE
                };
                let b = w.node(
                    preview,
                    NodeKind::Box,
                    LayoutStyle {
                        free_pos: [rect[0], rect[1]],
                        ..LayoutStyle::default().fixed(rect[2].max(12.0), rect[3].max(12.0))
                    },
                    rest,
                );
                look::hover_visual(
                    w,
                    b,
                    rest,
                    Visual {
                        fill: if live { look::HOVER_TINT } else { fill },
                        border: 2.0,
                        border_colour: ACCENT,
                        ..Visual::NONE
                    },
                );
                if live {
                    look::tip(w, b, &it.name, false);
                } else {
                    w.label(
                        b,
                        LayoutStyle::default().pad(2.0),
                        look::text(look::SMALL, INK),
                        &it.name,
                    );
                }
                let (mm, ss, target) = (m.clone(), s.clone(), it.item);
                look::make_button(w, b, Some(it.name.clone()), move |w| {
                    mm.push(Op::OpenWorkspace {
                        workspace: id,
                        item: Some(target),
                    });
                    close(w, &ss);
                });
                let (s2, s3, m3, name) = (s.clone(), s.clone(), m.clone(), it.name.clone());
                w.preview_drag(
                    b,
                    Rc::new(move |w: &mut World, _| {
                        Some(PreviewDragStart {
                            carry: target,
                            follower: Some(drag_card(w, &s2)),
                        })
                    }),
                    Some(Rc::new(move |w: &mut World, _, ev| {
                        drag_heard(w, &s3, &m3, &name, ev)
                    })),
                );
                if r.active && it.focused {
                    first_focus = Some(b);
                }
                if s.moved.get() == Some((it.item, id)) {
                    s.moved.set(None);
                    moved_focus = Some(b);
                }
                card_stops.push(b);
            }
            if r.active && first_focus.is_none() {
                first_focus = Some(tb);
            }
            stops.push(card_stops);
        }
        *s.stops.borrow_mut() = stops.clone();
        *s.previews.borrow_mut() = previews;
        let first_focus = moved_focus.or(first_focus);
        for (ci, card) in stops.iter().enumerate() {
            for (k, &n) in card.iter().enumerate() {
                let s2 = s.clone();
                look::on_key(w, n, move |w, _node, ks, _r| {
                    let stops = s2.stops.borrow().clone();
                    let target = match ks {
                        keysym::UP if ci > 0 => stops.get(ci - 1).and_then(|c| c.first()).copied(),
                        keysym::DOWN => stops.get(ci + 1).and_then(|c| c.first()).copied(),
                        keysym::LEFT if k > 0 => stops[ci].get(k - 1).copied(),
                        keysym::RIGHT => stops[ci].get(k + 1).copied(),
                        keysym::ESCAPE => {
                            close(w, &s2);
                            return true;
                        }
                        keysym::UP | keysym::LEFT => None,
                        _ => return false,
                    };
                    if let Some(t) = target {
                        w.set_focus(Some(t));
                        w.scroll_into_view(t, REVEAL);
                    }
                    true
                });
            }
        }
        for &n in stops.iter().flatten() {
            w.rows.handlers.entry(n).or_default().focus_ring = true;
        }
        if let Some(f) = first_focus {
            w.untrack(|w| {
                w.set_focus(Some(f));
                w.scroll_into_view(f, REVEAL);
            });
        }
    });
}

/// A card's title (OV11): "N · Name", " · Current" for the active workspace.
fn card_title(r: &crate::model::WorkspaceRow) -> String {
    let num = r.number.map_or_else(|| "·".to_string(), |n| n.to_string());
    format!(
        "{num} · {}{}",
        r.name,
        if r.active { " · Current" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_lies_where_the_stage_fits_the_workspace() {
        let c = [0.0, 0.0, 2000.0, 1000.0];
        let r = fit(c, [900.0, 180.0], [0.0, 0.0, 1000.0, 1000.0]);
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3);
        assert!(close(r, [450.0 - 162.0, 9.0, 162.0, 162.0]), "{r:?}");
        let r = fit(
            [0.0, 0.0, 10.0, 10.0],
            [900.0, 180.0],
            [0.0, 0.0, 10.0, 10.0],
        );
        assert!(close(r, [435.0, 75.0, 30.0, 30.0]), "{r:?}");
        let sp = OverviewSpace {
            workspace: 1,
            stage: 2,
            content: None,
            boxes: vec![(1, [0.0, 0.0, 10.0, 10.0]), (2, [20.0, -5.0, 30.0, 5.0])],
        };
        assert_eq!(sp.fitted(), Some([0.0, -5.0, 30.0, 10.0]));
    }
}
