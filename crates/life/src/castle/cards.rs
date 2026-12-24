use super::entries::{self, Band, Entry};
use super::face::{self, Look};
use super::geometry::{Cursor, Mode};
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

pub const MAX_CARDS: usize = 64;
pub const WRAP: f32 = 200.0;
pub const TEXT: f32 = look::BODY * 0.875;
pub const SIZE: [f32; 2] = [160.0, 48.0];
pub const CLEARANCE: f32 = 18.0;
pub const REACH: f32 = 30.0;
pub const GAP: f32 = 8.0;
pub const NEAR: f32 = 12.0;
pub const STEP: f32 = 16.0;
pub const LINGER_NS: u64 = 250_000_000;
const MOVED: f32 = 4.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub key: RowKey,
    pub record: RecordId,
    pub title: Arc<str>,
    pub when: Arc<str>,
    pub colour: u32,
}

impl Card {
    pub fn name(&self) -> Arc<str> {
        format!("{} {}", self.title, self.when).into()
    }
}

type Select = Rc<dyn Fn(&mut World, RowKey)>;

pub(crate) type Regions = Rc<Vec<(RowKey, [f32; 2])>>;

struct Hovered {
    key: RowKey,
    popup: ItemId,
    leaving: Option<TimerId>,
}

pub(crate) struct Kept {
    pub list: Signal<Rc<Vec<Card>>>,
    placed: RefCell<Vec<RowKey>>,
    arranged: Cell<Option<AnchoredLayout>>,
    points: RefCell<Vec<CardPoint>>,
    select: RefCell<Option<Select>>,
    regions: [Signal<Regions>; 3],
    hovered: RefCell<Option<Hovered>>,
}

impl Kept {
    pub fn new(w: &mut World) -> Kept {
        let regions = std::array::from_fn(|_| w.signal(Regions::default()));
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

    pub fn clear(&self, w: &mut World, item: ItemId) {
        let gone = std::mem::take(&mut *self.placed.borrow_mut());
        w.despawn(item, gone);
        self.points.borrow_mut().clear();
        self.arranged.set(None);
    }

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

pub(super) fn follows_cursor(e: &Entry, b: &Band, at: i64, aperture_ms: i64) -> bool {
    anchor(e, b, at, at, aperture_ms).1
}

fn floats(mode: Mode, cards: Cards) -> bool {
    mode == Mode::Coiled && cards == Cards::Floating
}

pub(super) fn floating(w: &mut World, cx: &Rc<Ctx>, m: &Moments, dial: NodeIdx, cursor: NodeIdx) {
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
    let (dial_at, shape) = (m.dial, m.shape);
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
        let bands = entries::bands(&es, at, at + sh.3, past);
        let g = geometry(sh, at, offset);
        let lk = Look::themed(w, c.item);
        let dial_slot = w.inner_slot(dial);
        let cursor_slot = w.inner_slot(cursor);
        let mut points: Vec<CardPoint> = bands
            .iter()
            .take(MAX_CARDS)
            .map(|b| {
                let e = &es[b.entry];
                let (instant, follows) = anchor(e, b, at, at, sh.3);
                let colour = face::fade(
                    face::band_colour(&lk, e.order, sel == Some(e.key), b.past),
                    0.45,
                );
                CardPoint {
                    key: e.key,
                    node: Some(if follows { cursor_slot } else { dial_slot }),
                    at: g.polar(
                        g.dial_angle(if follows { Cursor::Fixed } else { sh.1 }, instant, offset),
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

pub(super) fn hovering(w: &mut World, cx: &Rc<Ctx>, layers: [NodeIdx; 3]) {
    let free = LayoutStyle {
        dir: lince_content::style::Dir::Free,
        ..LayoutStyle::default()
    }
    .w(Sizing::Fill(1.0))
    .h(Sizing::Fill(1.0));
    for (layer, parent) in layers.into_iter().enumerate() {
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
