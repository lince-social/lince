//! The Time Castle's floating cards (TC39–TC46): every band within the next aperture has a card
//! beside the face — its title and its time — joined to its band by a string.
//!
//! **Who does what** (stage DS-93, DECISIONS LF-30). The cards are items of their own that the
//! Stage places: the clock names a point of its dial for each (`World::card_anchors`), the Stage
//! puts the card beside that point, clear of the face and of the other cards, draws the string
//! and carries the cards along when the clock moves or the user drags one aside. The clock never
//! knows where a card is, and nothing runs for the cards at rest.
//!
//! **The points live in the dial's own node.** A band that rests on the dial has a point that
//! never moves in it: with the moving cursor the dial stands still, and with the fixed cursor the
//! Stage turns the dial and the points with it, so the cards go round with no message at all.
//! Only what goes with the cursor — queued work, past points, a band that fills the whole dial —
//! has a point that moves in the dial's node, and those are sent again when the seam is drawn
//! again, never more often.
//!
//! A card's text changes only with the schedule, so a second passing costs the cards nothing.
//!
//! **"Cards: on hover"** (TC44, both faces): no card floats. Each band is covered by regions that
//! hear the pointer come and go — the Stage says when, never per motion — and the band under the
//! pointer shows its card below it, on the tooltip layer, until 250 ms after the pointer has left
//! the band. The regions of the dial's bands live in the dial's node, so a turned dial carries
//! them; they are made again only when a band has moved four pixels.

use super::entries::{self, Band, Entry};
use super::face::{self, Look};
use super::geometry::Mode;
use super::{Cards, Ctx, Moments, geometry};
use lince_content::bus::{RecordId, RowKey};
use lince_content::place::{AnchoredLayout, Arrangement, CardPoint, NO_GROUP, SpawnMode, SpawnRow};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{ItemId, PopupSide, layer};
use lince_content::world::{BodyHit, Builder, TimerId, World};
use lince_controls::look::{self, INK, MUTED};
use lince_controls::popup::{self, PopupDef};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The most cards one clock floats.
pub const MAX_CARDS: usize = 64;
/// A card's text wraps at about this width (TC39).
pub const WRAP: f32 = 200.0;
/// A card's text: 87.5 % of the text size (TC39).
pub const TEXT: f32 = look::BODY * 0.875;
/// A card's box before its text is laid out.
pub const SIZE: [f32; 2] = [160.0, 48.0];
/// How far a card keeps from the face, from its point and from the other cards (TC40; the last is
/// "Clock event spacing").
pub const CLEARANCE: f32 = 18.0;
pub const REACH: f32 = 30.0;
pub const GAP: f32 = 8.0;
/// A band is hovered within this distance of it (TC44): half the side of a hover region.
pub const NEAR: f32 = 12.0;
/// The hover regions of a band are this far apart along it.
pub const STEP: f32 = 16.0;
/// A hover card stays this long after the pointer has left its band (TC44).
pub const LINGER_NS: u64 = 250_000_000;
/// Hover regions are made again when one has moved this far.
const MOVED: f32 = 4.0;

/// What a card shows (TC39).
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub key: RowKey,
    pub record: RecordId,
    /// The entry's first non-blank line.
    pub title: Arc<str>,
    /// Its time label, " · projected" for a projection preview, " · past" for a past point.
    pub when: Arc<str>,
    /// Its band's colour: the bar on its left.
    pub colour: u32,
}

impl Card {
    /// A card's accessible name (TC43).
    pub fn name(&self) -> Arc<str> {
        format!("{} {}", self.title, self.when).into()
    }
}

/// What a press on a card does, while the clock is built.
type Select = Rc<dyn Fn(&mut World, RowKey)>;

/// The hover regions of the bands drawn in one layer: each band's entry and a region's centre.
pub(crate) type Regions = Rc<Vec<(RowKey, [f32; 2])>>;

/// The hover card shown.
struct Hovered {
    key: RowKey,
    popup: ItemId,
    /// Armed when the pointer has left its band: the card goes when it fires.
    leaving: Option<TimerId>,
}

/// What a clock keeps for its cards, apart from any build of it.
pub(crate) struct Kept {
    /// What each card shows; the cards' own builders read it.
    pub list: Signal<Rc<Vec<Card>>>,
    /// The cards placed, by entry key.
    placed: RefCell<Vec<RowKey>>,
    /// The arrangement and the points the Stage has.
    arranged: Cell<Option<AnchoredLayout>>,
    points: RefCell<Vec<CardPoint>>,
    select: RefCell<Option<Select>>,
    /// "Cards: on hover": the regions over the dial's bands and over the seam's, and the card shown.
    regions: [Signal<Regions>; 2],
    hovered: RefCell<Option<Hovered>>,
}

impl Kept {
    pub fn new(w: &mut World) -> Kept {
        let regions = [w.signal(Regions::default()), w.signal(Regions::default())];
        Kept {
            list: w.signal(Rc::new(Vec::new())),
            placed: RefCell::new(Vec::new()),
            arranged: Cell::new(None),
            points: RefCell::new(Vec::new()),
            select: RefCell::new(None),
            regions,
            hovered: RefCell::new(None),
        }
    }

    /// The bands drawn in `layer` (0: the dial's, 1: the seam's), each with the points along it:
    /// with "Cards: on hover" (`on`) their hover regions follow, made again only when one has
    /// come, gone or moved four pixels.
    pub fn set_regions(
        &self,
        w: &mut World,
        layer: usize,
        hits: &[(RowKey, Vec<[f32; 2]>)],
        on: bool,
    ) {
        let new = if on { regions(hits) } else { Vec::new() };
        let same = w.peek(self.regions[layer]).is_some_and(|old| {
            old.len() == new.len()
                && old.iter().zip(&new).all(|(a, b)| {
                    a.0 == b.0 && (a.1[0] - b.1[0]).abs() < MOVED && (a.1[1] - b.1[1]).abs() < MOVED
                })
        });
        if !same {
            w.set(self.regions[layer], Rc::new(new));
        }
    }

    /// The clock's cards go (the mode or the setting changed, or the clock closed).
    pub fn clear(&self, w: &mut World, item: ItemId) {
        let gone = std::mem::take(&mut *self.placed.borrow_mut());
        w.despawn(item, gone);
        self.points.borrow_mut().clear();
        self.arranged.set(None);
    }

    /// The hover card goes, and what waited to close it.
    pub fn unhover(&self, w: &mut World) {
        let Some(h) = self.hovered.borrow_mut().take() else {
            return;
        };
        if let Some(t) = h.leaving {
            w.cancel_timer(t);
        }
        popup::close(w, h.popup);
    }
}

/// The hover regions that cover bands (TC44): for each band, with the points along it, a
/// region's centre at its end and every [`STEP`] px back along it — counted from the end, which
/// rests while a running band shortens.
pub fn regions(hits: &[(RowKey, Vec<[f32; 2]>)]) -> Vec<(RowKey, [f32; 2])> {
    let mut out = Vec::new();
    for (key, pts) in hits {
        let Some(&end) = pts.last() else { continue };
        out.push((*key, end));
        let mut need = STEP;
        for seg in pts.windows(2).rev() {
            let (a, b) = (seg[0], seg[1]);
            let len = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
            let mut done = 0.0;
            while len - done >= need {
                done += need;
                let t = done / len;
                out.push((*key, [b[0] + (a[0] - b[0]) * t, b[1] + (a[1] - b[1]) * t]));
                need = STEP;
            }
            need -= len - done;
        }
    }
    out
}

/// The card of a band (TC39), `colour` its band's.
pub fn card(e: &Entry, b: &Band, now: i64, offset_ms: i64, aperture_ms: i64, colour: u32) -> Card {
    let mut when = entries::time_label(e, now, offset_ms, aperture_ms);
    if e.preview {
        when.push_str(" · projected");
    }
    if b.past {
        when.push_str(" · past");
    }
    Card {
        key: e.key,
        record: e.record,
        title: e.title.clone(),
        when: when.into(),
        colour,
    }
}

/// Where a band's string starts: an instant on the dial, and whether that instant goes with the
/// cursor. `at` is the moment the dial is drawn for, `now` the moment of the seam; `b` is the
/// band at `now`.
///
/// A band that rests on the dial is held at its middle. Running work is held at its end and work
/// that reaches past the aperture at its start — the end of each that is not clipped, so the
/// point stays put while the band shortens or grows. A past point and queued work are where the
/// cursor puts them, and a band that fills the whole dial is held half an aperture ahead: these
/// three go with the cursor.
pub fn anchor(e: &Entry, b: &Band, at: i64, now: i64, aperture_ms: i64) -> (i64, bool) {
    if b.past {
        return (now, true);
    }
    if e.queue.is_some() {
        return ((b.from_ms + b.until_ms.unwrap_or(b.from_ms)) / 2, true);
    }
    match e.until_ms.filter(|&u| u > e.from_ms) {
        None => (e.from_ms, false),
        Some(until) => match (e.from_ms <= at, until >= at + aperture_ms) {
            (false, false) => ((e.from_ms + until) / 2, false),
            (true, false) => (until, false),
            (false, true) => (e.from_ms, false),
            (true, true) => (now + aperture_ms / 2, true),
        },
    }
}

/// Whether the clock floats its cards (TC39, TC45): the coiled face with "Cards: floating".
fn floats(mode: Mode, cards: Cards) -> bool {
    mode == Mode::Coiled && cards == Cards::Floating
}

/// The cards of the clock being built: who they are and what they say (when the dial is drawn
/// again), and where their strings start (also when the seam is, for the cards that go with the
/// cursor). `dial` is the dial's node.
pub(super) fn floating(w: &mut World, cx: &Rc<Ctx>, m: &Moments, dial: NodeIdx) {
    let c = cx.clone();
    let select: Select = Rc::new(move |w: &mut World, key| {
        let es = w.untrack(|w| w.read(c.entries));
        if let Some(e) = es.iter().find(|e| e.key == key).cloned() {
            c.select(w, &e);
        }
    });
    *cx.k.floating.select.borrow_mut() = Some(select.clone());
    let k = cx.k.clone();
    w.on_cleanup(move |_| {
        let mut current = k.floating.select.borrow_mut();
        if current.as_ref().is_some_and(|s| Rc::ptr_eq(s, &select)) {
            *current = None;
        }
    });
    let (dial_at, seam_at, shape) = (m.dial, m.seam, m.shape);
    let c = cx.clone();
    w.effect(move |w| {
        let at = w.read(dial_at);
        let sh = w.read(shape);
        let cards = w.get(c.k.cards);
        let offset = w.read(c.offset).unwrap_or(0);
        let es = w.read(c.entries);
        let past = w.get(c.k.past);
        let sel = w.get(c.k.selected).map(|s| s.0);
        let slide = w.get(c.k.physics);
        if !floats(sh.0, cards) {
            w.untrack(|w| c.k.floating.clear(w, c.item));
            return;
        }
        let g = geometry(sh, at, offset);
        let bands = entries::bands(&es, at, at + sh.3, past);
        let mut edge = g.radius();
        let mut list = Vec::with_capacity(bands.len().min(MAX_CARDS));
        let lk = Look::themed(w, c.item);
        for b in bands.iter().take(MAX_CARDS) {
            let e = &es[b.entry];
            edge = edge.max(g.radius() + face::lane_offset(&lk, b.lane) + lk.band * 0.5);
            list.push(card(
                e,
                b,
                at,
                offset,
                sh.3,
                face::band_colour(&lk, e.order, sel == Some(e.key), b.past),
            ));
        }
        let layout = AnchoredLayout {
            node: w.inner_slot(dial),
            centre: g.centre(),
            radius: edge,
            clearance: CLEARANCE,
            reach: REACH,
            gap: GAP,
            slide,
            string: Some(Default::default()),
        };
        w.untrack(|w| place(w, &c, list, layout));
    });
    let c = cx.clone();
    w.effect(move |w| {
        let at = w.read(dial_at);
        let sh = w.read(shape);
        if !floats(sh.0, w.get(c.k.cards)) {
            return;
        }
        let offset = w.read(c.offset).unwrap_or(0);
        let es = w.read(c.entries);
        let past = w.get(c.k.past);
        let sel = w.get(c.k.selected).map(|s| s.0);
        let drawn = entries::bands(&es, at, at + sh.3, past);
        let follows = drawn
            .iter()
            .take(MAX_CARDS)
            .any(|b| anchor(&es[b.entry], b, at, at, sh.3).1);
        let now = if follows { w.read(seam_at) } else { at };
        let bands = if now == at {
            drawn
        } else {
            entries::bands(&es, now, now + sh.3, past)
        };
        let g = geometry(sh, at, offset);
        let lk = Look::themed(w, c.item);
        let mut points: Vec<CardPoint> = bands
            .iter()
            .take(MAX_CARDS)
            .map(|b| {
                let e = &es[b.entry];
                let (instant, _) = anchor(e, b, at, now, sh.3);
                let colour = face::fade(
                    face::band_colour(&lk, e.order, sel == Some(e.key), b.past),
                    0.45,
                );
                CardPoint {
                    key: e.key,
                    at: g.polar(
                        g.dial_angle(sh.1, instant, offset),
                        g.radius() + face::lane_offset(&lk, b.lane),
                    ),
                    colour,
                }
            })
            .collect();
        points.sort_unstable_by_key(|p| p.key);
        let k = &c.k.floating;
        if *k.points.borrow() != points {
            w.card_anchors(c.item, points.clone());
            *k.points.borrow_mut() = points;
        }
    });
}

/// Brings the placed cards to `list`: the arrangement when it changed, the cards that left, the
/// new ones, and what each says.
fn place(w: &mut World, cx: &Rc<Ctx>, list: Vec<Card>, layout: AnchoredLayout) {
    let k = &cx.k.floating;
    if k.arranged.get() != Some(layout) {
        w.arrange(cx.item, Arrangement::Anchored(layout));
        k.arranged.set(Some(layout));
    }
    let face_colour = Look::themed(w, cx.item).face;
    let mut placed = k.placed.borrow_mut();
    let gone: Vec<RowKey> = placed
        .iter()
        .copied()
        .filter(|key| !list.iter().any(|c| c.key == *key))
        .collect();
    placed.retain(|key| !gone.contains(key));
    let new: Vec<SpawnRow> = list
        .iter()
        .enumerate()
        .filter(|(_, c)| !placed.contains(&c.key))
        .map(|(i, c)| SpawnRow {
            key: c.key,
            record: c.record,
            order: i as u32,
            group: [NO_GROUP; 2],
            size: SIZE,
            title: c.name(),
            colour: face_colour,
        })
        .collect();
    placed.extend(new.iter().map(|r| r.key));
    drop(placed);
    w.despawn(cx.item, gone);
    w.spawn(cx.item, new, SpawnMode::AtSource, builder(cx.k.clone()));
    if w.peek(k.list).is_none_or(|shown| *shown != list) {
        w.set(k.list, Rc::new(list));
    }
}

/// A card's rows (TC39) under `root`: a bar in its band's colour, then its title over its time,
/// each wrapped at about 200 px; face-coloured, 6 px corners. Gives the card's body.
fn rows(
    w: &mut World,
    root: NodeIdx,
    colour: impl Fn(&mut World) -> u32 + 'static,
    title: impl FnMut(&mut World) -> Arc<str> + 'static,
    when: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    let body = w.node(
        root,
        NodeKind::Box,
        LayoutStyle {
            padding: [4.0, 6.0, 7.0, 6.0],
            gap: [5.0, 0.0],
            ..LayoutStyle::row()
        },
        Visual {
            fill: face::FACE,
            radius: 6.0,
            ..Visual::NONE
        },
    );
    let bar = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fixed(2.0))
            .h(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    w.effect(move |w| {
        let colour = colour(w);
        w.set_visual(
            bar,
            Visual {
                fill: colour,
                radius: 1.0,
                ..Visual::NONE
            },
        );
    });
    let col = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().pad(1.0),
        Visual::NONE,
    );
    let wrap = LayoutStyle {
        max: [WRAP, f32::INFINITY],
        ..LayoutStyle::default()
    };
    w.bound_label(col, wrap, look::text(TEXT, INK), title);
    w.bound_label(col, wrap, look::text(TEXT, MUTED), when);
    body
}

/// A floating card's own rows; as wide and as tall as its text. It reads what it says from the
/// clock's kept list, so it outlives a rebuild of the clock, and a change of another card
/// re-encodes nothing of it.
fn builder(k: Rc<super::Kept>) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let owner = w.items.get(&item).and_then(|i| i.owner);
        let key = owner.and_then(|o| {
            k.floating
                .placed
                .borrow()
                .iter()
                .copied()
                .find(|key| w.item_of_row(o, *key) == Some(item))
        });
        let Some(key) = key else { return };
        let list = k.floating.list;
        let me = w.memo(move |w| w.get(list).iter().find(|c| c.key == key).cloned());
        w.set_layout(root, LayoutStyle::default().w(Sizing::Fit).h(Sizing::Fit));
        let body = rows(
            w,
            root,
            move |w| w.read(me).map_or(face::EVENTS, |c| c.colour),
            move |w| {
                w.read(me)
                    .map_or_else(|| Arc::from(""), |c| c.title.clone())
            },
            move |w| w.read(me).map_or_else(|| Arc::from(""), |c| c.when.clone()),
        );
        let k2 = k.clone();
        look::make_button(w, body, None, move |w| {
            let select = k2.floating.select.borrow().clone();
            if let Some(select) = select {
                select(w, key);
            }
        });
        w.effect(move |w| {
            let name = w.read(me).map(|c| c.name());
            w.semantics(
                body,
                Semantics {
                    role: Role::Button,
                    name,
                    ..Default::default()
                },
            );
        });
    })
}

/// "Cards: on hover" (TC44): the regions over the bands of the clock being built — the dial's in
/// the dial's node `dial`, the seam's on the face `frame` — each showing its band's card while
/// the pointer is over it. A press on one selects its band (it lies within 12 px of it, TC57).
pub(super) fn hovering(w: &mut World, cx: &Rc<Ctx>, dial: NodeIdx, frame: NodeIdx) {
    let free = LayoutStyle {
        dir: lince_content::style::Dir::Free,
        ..LayoutStyle::default()
    }
    .w(Sizing::Fill(1.0))
    .h(Sizing::Fill(1.0));
    for (layer, parent) in [dial, frame].into_iter().enumerate() {
        let host = w.node(parent, NodeKind::Box, free, Visual::NONE);
        let c = cx.clone();
        w.effect(move |w| {
            let regions = w.get(c.k.floating.regions[layer]);
            w.untrack(|w| {
                for &(key, at) in regions.iter() {
                    let region = w.node(
                        host,
                        NodeKind::Box,
                        LayoutStyle {
                            free_pos: [at[0] - NEAR, at[1] - NEAR],
                            ..LayoutStyle::default()
                        }
                        .fixed(2.0 * NEAR, 2.0 * NEAR),
                        Visual::NONE,
                    );
                    let c1 = c.clone();
                    w.on_hover(region, move |w, node, on| hover(w, &c1, key, node, on));
                    let c2 = c.clone();
                    w.on_click(
                        region,
                        lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, _| {
                            let select = c2.k.floating.select.borrow().clone();
                            if let Some(select) = select {
                                select(w, key);
                            }
                            if let Some(f) = c2.frame {
                                w.set_focus(Some(f));
                            }
                        })),
                    );
                }
            });
        });
    }
    let k = cx.k.clone();
    w.on_cleanup(move |w| k.floating.unhover(w));
}

/// The pointer came over a region of band `key` (`on`), or left it.
fn hover(w: &mut World, cx: &Rc<Ctx>, key: RowKey, region: NodeIdx, on: bool) {
    let k = &cx.k.floating;
    let shown = k.hovered.borrow().as_ref().map(|h| (h.key, h.leaving));
    match (on, shown) {
        (true, Some((shown, leaving))) if shown == key => {
            if let Some(t) = leaving {
                w.cancel_timer(t);
                if let Some(h) = k.hovered.borrow_mut().as_mut() {
                    h.leaving = None;
                }
            }
        }
        (true, _) => {
            k.unhover(w);
            show(w, cx, key, region);
        }
        (false, Some((shown, None))) if shown == key => {
            let c = cx.clone();
            let t = w.after(LINGER_NS, move |w| {
                let due =
                    c.k.floating
                        .hovered
                        .borrow()
                        .as_ref()
                        .is_some_and(|h| h.key == key && h.leaving.is_some());
                if due {
                    if let Some(h) = c.k.floating.hovered.borrow_mut().as_mut() {
                        h.leaving = None;
                    }
                    c.k.floating.unhover(w);
                }
            });
            if let Some(h) = k.hovered.borrow_mut().as_mut() {
                h.leaving = Some(t);
            }
        }
        (false, _) => {}
    }
}

/// Shows band `key`'s card below the region the pointer is over (TC44).
fn show(w: &mut World, cx: &Rc<Ctx>, key: RowKey, region: NodeIdx) {
    if !popup::open_popups().is_empty() {
        return;
    }
    let es = w.untrack(|w| w.read(cx.entries));
    let (a, past) = (
        w.peek(cx.k.aperture).unwrap_or(crate::civil::HOUR),
        w.peek(cx.k.past).unwrap_or(true),
    );
    let offset = w.untrack(|w| w.read(cx.offset)).unwrap_or(0);
    let now = cx.clock.now_ms();
    let bands = entries::bands(&es, now, now + a, past);
    let Some(b) = bands.iter().find(|b| es[b.entry].key == key) else {
        return;
    };
    let e = &es[b.entry];
    let selected = w.peek(cx.k.selected).flatten().is_some_and(|s| s.0 == key);
    let lk = w.untrack(|w| Look::themed(w, cx.item));
    let info = card(
        e,
        b,
        now,
        offset,
        a,
        face::band_colour(&lk, e.order, selected, b.past),
    );
    let name = info.name();
    let title = name.to_string();
    let build: Builder = Rc::new(move |w: &mut World, item, root| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(root, LayoutStyle::default().w(Sizing::Fit).h(Sizing::Fit));
        let (colour, title, when) = (info.colour, info.title.clone(), info.when.clone());
        let body = rows(
            w,
            root,
            move |_| colour,
            move |_| title.clone(),
            move |_| when.clone(),
        );
        w.semantics(
            body,
            Semantics {
                role: Role::Group,
                name: Some(name.clone()),
                ..Default::default()
            },
        );
    });
    let k = cx.k.clone();
    let on_close: popup::OnClose = Rc::new(move |_: &mut World| {
        k.floating.hovered.borrow_mut().take();
    });
    if let Some(popup) = popup::open(
        w,
        region,
        PopupDef {
            title,
            size: SIZE,
            side: PopupSide::Below,
            layer: layer::TOOLTIP,
        },
        build,
        Some(on_close),
    ) {
        *cx.k.floating.hovered.borrow_mut() = Some(Hovered {
            key,
            popup,
            leaving: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::castle::entries::{Category, Origin};
    use crate::civil::{HOUR, MINUTE};

    const T0: i64 = 1_795_773_600_000;

    fn timed(from: i64, until: Option<i64>) -> Entry {
        Entry {
            key: 1,
            record: 1001,
            title: "Review".into(),
            category: Category::Timed,
            origin: Origin::Manual,
            preview: false,
            from_ms: from,
            until_ms: until,
            queue: None,
            quantity: "-1".into(),
            estimate_min: None,
            dates: (None, None),
            intended_ms: None,
            rule: None,
            order: 0,
        }
    }

    fn band_of(e: &Entry, now: i64) -> Band {
        entries::bands(std::slice::from_ref(e), now, now + HOUR, true)[0]
    }

    #[test]
    fn a_card_says_its_title_and_its_time() {
        let e = timed(T0 + 20 * MINUTE, Some(T0 + 30 * MINUTE));
        let c = card(&e, &band_of(&e, T0), T0, 0, HOUR, 7);
        assert_eq!(
            (&*c.title, &*c.when, c.colour, &*c.name()),
            ("Review", "10:20 – 10:30", 7, "Review 10:20 – 10:30")
        );
        let preview = Entry {
            preview: true,
            ..e.clone()
        };
        assert_eq!(
            &*card(&preview, &band_of(&preview, T0), T0, 0, HOUR, 7).when,
            "10:20 – 10:30 · projected"
        );
        let past = timed(T0 - 30 * MINUTE, Some(T0 - 5 * MINUTE));
        assert_eq!(
            &*card(&past, &band_of(&past, T0), T0, 0, HOUR, 7).when,
            "09:30 – 09:55 · past"
        );
    }

    #[test]
    fn hover_regions_cover_a_band_from_its_end() {
        let r = regions(&[(7, vec![[0.0, 0.0], [100.0, 0.0]])]);
        assert_eq!(
            r.iter().map(|x| x.1[0]).collect::<Vec<_>>(),
            [100.0, 84.0, 68.0, 52.0, 36.0, 20.0, 4.0]
        );
        assert!(r.iter().all(|x| x.0 == 7 && x.1[1] == 0.0));
        let bent = regions(&[(1, vec![[0.0, 10.0], [0.0, 0.0], [10.0, 0.0]])]);
        assert_eq!(
            bent.iter().map(|x| x.1).collect::<Vec<_>>(),
            [[10.0, 0.0], [0.0, 6.0]]
        );
        assert_eq!(regions(&[(2, vec![[5.0, 5.0]])]), [(2, [5.0, 5.0])]);
        assert!(regions(&[(3, Vec::new())]).is_empty());
    }

    #[test]
    fn a_string_starts_where_its_band_is_not_clipped() {
        let anchored = |e: &Entry, now: i64| anchor(e, &band_of(e, now), T0, now, HOUR);
        assert_eq!(
            anchored(&timed(T0 + 20 * MINUTE, Some(T0 + 30 * MINUTE)), T0),
            (T0 + 25 * MINUTE, false)
        );
        assert_eq!(
            anchored(&timed(T0 + 20 * MINUTE, None), T0),
            (T0 + 20 * MINUTE, false)
        );
        let running = timed(T0 - 10 * MINUTE, Some(T0 + 5 * MINUTE));
        assert_eq!(anchored(&running, T0), (T0 + 5 * MINUTE, false));
        assert_eq!(
            anchored(&running, T0 + 2 * MINUTE),
            (T0 + 5 * MINUTE, false)
        );
        assert_eq!(
            anchored(&timed(T0 + 50 * MINUTE, Some(T0 + 2 * HOUR)), T0),
            (T0 + 50 * MINUTE, false)
        );
        assert_eq!(
            anchored(&timed(T0 - 30 * MINUTE, Some(T0 - 5 * MINUTE)), T0 + MINUTE),
            (T0 + MINUTE, true)
        );
        let queued = Entry {
            queue: Some((10 * MINUTE, 20 * MINUTE)),
            ..timed(0, None)
        };
        assert_eq!(
            anchored(&queued, T0 + MINUTE),
            (T0 + 21 * MINUTE, true),
            "the middle of where the queue puts it now"
        );
        assert_eq!(
            anchored(&timed(T0 - 10 * MINUTE, Some(T0 + 3 * HOUR)), T0 + MINUTE),
            (T0 + 31 * MINUTE, true)
        );
    }
}
