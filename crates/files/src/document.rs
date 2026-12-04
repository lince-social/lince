//! The document viewer (the design's `05ae` §C): a PDF or an EPUB read a
//! page or a chapter at a time, in scroll mode or page mode, with the reading place of each
//! document kept.
//!
//! Decoding stays in the backend's document crate: what the document is and how tall a section
//! is are short runs (`crate::runs`), and a section reaches the screen as pictures — strips the
//! width of the page, each a picture source the adapter answers with the strip rendered at the
//! width asked for. The strips are one virtual list: only those near the view exist, each
//! fetched when it shows and let go when it does not, so a chapter a million pixels tall costs
//! what is seen of it. Nothing runs while the viewer is not shown.
//!
//! The file is reached through a grant (`05u` #40): chosen in the interface's picker, or a place
//! the file explorer opened.

use crate::runs::{DocInfo, DocLayout, FilesRun, doc};
use lince_content::bus::MutationId;
use lince_content::image::ImageFit;
use lince_content::list::ListDef;
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Overflow, Sizing, Visual, rgba};
use lince_content::view_state::PerItem;
use lince_content::vocab::{FileMode, FileScope, ItemId};
use lince_content::world::{Builder, ShellEvent, World};
use lince_controls::look::{self, SMALL};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// A new viewer's size (DV1).
pub const SIZE: [f32; 2] = [760.0, 880.0];
/// The zoom's range and step (DV6).
pub const ZOOM: [f32; 2] = [0.5, 2.0];
pub const ZOOM_STEP: f32 = 0.25;
/// The documents whose reading place is kept (DV20).
pub const MAX_PLACES: usize = 128;
/// The longest address the field takes (DV3).
pub const MAX_ADDRESS_CHARS: usize = 4096;
/// The viewer's rows above its page: the padding, the heading, three rows of controls and the
/// status line.
const ABOVE: f32 = 214.0;
const PADDING: f32 = 12.0;
/// The old Castle's title size.
const TITLE: f32 = 24.0;

/// A row of the old viewer's controls: wrapping, 6 between controls and 4 between lines.
fn controls_row(w: &mut World, col: NodeIdx) -> NodeIdx {
    w.node(
        col,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.0))
            .gaps(6.0, 4.0)
            .align(
                lince_content::style::Align::Start,
                lince_content::style::Align::Centre,
            ),
        Visual::NONE,
    )
}
const WELCOME: &str = "Open a PDF or EPUB. Your place is saved with the workspace.";

/// Where the reader is in a document: the section (a PDF's page, an EPUB's chapter, from 0), the
/// strip of it at the top of the view, and whether a page is fitted to the view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub section: u32,
    pub strip: u32,
    pub pages: bool,
}

/// A viewer's settings, saved with the workspace (DV20).
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentDef {
    /// The document: a granted file, a place inside a granted folder, or an address; empty: none.
    pub source: Arc<str>,
    /// The reading place of each document opened here, oldest first.
    pub places: Vec<(Arc<str>, Place)>,
    pub zoom: f32,
}

impl Default for DocumentDef {
    fn default() -> Self {
        DocumentDef {
            source: Arc::from(""),
            places: Vec::new(),
            zoom: 1.0,
        }
    }
}

struct Kept {
    item: ItemId,
    source: Signal<Arc<str>>,
    places: RefCell<Vec<(Arc<str>, Place)>>,
    section: Signal<u32>,
    pages: Signal<bool>,
    zoom: Signal<f32>,
    info: Signal<Option<DocInfo>>,
    /// The newest layout of the section shown, and the width it is drawn at with the width it is
    /// rendered at.
    layout: Signal<Option<DocLayout>>,
    geometry: Signal<Option<(f32, u32)>>,
    status: Signal<Arc<str>>,
    info_run: Cell<Option<MutationId>>,
    layout_run: Cell<Option<(MutationId, u32, u32)>>,
    /// The strip the list starts at when it is built next.
    start: Cell<u32>,
    list: Cell<NodeIdx>,
    address: RefCell<Arc<str>>,
    hooked: Cell<bool>,
}

/// The viewers' kept state, by item.
#[derive(Default)]
pub struct Store {
    kept: PerItem<Kept>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("document::Store")
            .field("items", &self.kept.items())
            .finish()
    }
}

fn place_of(places: &[(Arc<str>, Place)], source: &str) -> Place {
    places
        .iter()
        .find(|(s, _)| &**s == source)
        .map(|(_, p)| *p)
        .unwrap_or_default()
}

/// Remembers `place` for `source`, newest last; past [`MAX_PLACES`] the oldest goes.
fn remember(places: &mut Vec<(Arc<str>, Place)>, source: &Arc<str>, place: Place) {
    places.retain(|(s, _)| s != source);
    if places.len() >= MAX_PLACES {
        places.remove(0);
    }
    places.push((source.clone(), place));
}

impl Store {
    fn kept(&self, w: &mut World, item: ItemId, def: &DocumentDef) -> Rc<Kept> {
        let k = self.kept.get_or_make(w, item, |w| {
            let places: Vec<(Arc<str>, Place)> = def
                .places
                .iter()
                .rev()
                .take(MAX_PLACES)
                .rev()
                .cloned()
                .collect();
            let at = place_of(&places, &def.source);
            Kept {
                item,
                source: w.signal(def.source.clone()),
                places: RefCell::new(places),
                section: w.signal(at.section),
                pages: w.signal(at.pages),
                zoom: w.signal(if def.zoom.is_finite() {
                    def.zoom.clamp(ZOOM[0], ZOOM[1])
                } else {
                    1.0
                }),
                info: w.signal(None),
                layout: w.signal(None),
                geometry: w.signal(None),
                status: w.signal(Arc::from(if def.source.is_empty() {
                    WELCOME
                } else {
                    "Opening document…"
                })),
                info_run: Cell::new(None),
                layout_run: Cell::new(None),
                start: Cell::new(at.strip),
                list: Cell::new(NIL),
                address: RefCell::new(if def.source.starts_with("http") {
                    def.source.clone()
                } else {
                    Arc::from("")
                }),
                hooked: Cell::new(false),
            }
        });
        if !k.hooked.replace(true) {
            let k2 = k.clone();
            self.kept.within(w, item, |w| {
                w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
                    ShellEvent::FileGranted { item, grants } if *item == k2.item => {
                        if let Some(g) = grants.iter().find(|g| g.scope == FileScope::File) {
                            open(w, &k2, Arc::from(&*g.source));
                        }
                    }
                    ShellEvent::FileRefused { item, reason }
                        if *item == k2.item && &**reason != lince_content::files::CANCELLED =>
                    {
                        w.set(k2.status, Arc::from(&**reason))
                    }
                    _ => {}
                }));
            });
        }
        k
    }

    /// The strip at the top of the view, from the strips the list holds: those of the view and
    /// one view around it.
    fn strip(w: &World, k: &Kept) -> u32 {
        let Some(l) = w.lists.get(&k.list.get()) else {
            return k.start.get();
        };
        let (Some(first), n) = (l.rows.keys().min().copied(), l.rows.len() as u32) else {
            return k.start.get();
        };
        first + n / 3
    }

    /// The settings to save (DV20): the place of the document shown is where the reader is now.
    pub fn settings(&self, w: &World, item: ItemId) -> Option<DocumentDef> {
        let k = self.kept.get(w, item)?;
        let source = w.peek(k.source)?;
        let mut places = k.places.borrow().clone();
        if !source.is_empty() {
            remember(
                &mut places,
                &source,
                Place {
                    section: w.peek(k.section)?,
                    strip: Store::strip(w, &k),
                    pages: w.peek(k.pages)?,
                },
            );
        }
        Some(DocumentDef {
            source,
            places,
            zoom: w.peek(k.zoom)?,
        })
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.kept.forget(w, item);
    }
}

fn end_runs(w: &mut World, k: &Kept) {
    if let Some(id) = k.info_run.take() {
        w.forget_run(id);
    }
    if let Some((id, ..)) = k.layout_run.take() {
        w.forget_run(id);
    }
}

/// Shows another document (DV2–DV4): the one before keeps its place, and this one comes back at
/// its own.
fn open(w: &mut World, k: &Kept, source: Arc<str>) {
    let before = w.peek(k.source).unwrap_or_default();
    if !before.is_empty() {
        let place = Place {
            section: w.peek(k.section).unwrap_or(0),
            strip: Store::strip(w, k),
            pages: w.peek(k.pages).unwrap_or(false),
        };
        remember(&mut k.places.borrow_mut(), &before, place);
    }
    end_runs(w, k);
    let at = place_of(&k.places.borrow(), &source);
    k.start.set(at.strip);
    w.set(k.info, None);
    w.set(k.layout, None);
    w.set(k.geometry, None);
    w.set(k.section, at.section);
    w.set(k.pages, at.pages);
    w.set(k.status, Arc::from("Opening document…"));
    w.set_always(k.source, source);
}

/// Goes to section `section` (from 0), starting at its first strip, or at its last (DV7–DV8).
fn go(w: &mut World, k: &Kept, section: u32, at_end: bool) {
    k.start.set(if at_end { u32::MAX } else { 0 });
    w.set(k.status, Arc::from(""));
    w.set(k.layout, None);
    w.set(k.section, section);
    w.report_operation(k.item, "turn a document page");
}

/// The width a section is drawn at and the width it is rendered at (DV11): a PDF fills the view's
/// width times the zoom — in page mode, the width at which a whole page fits the view — and is
/// rendered half again as fine; an EPUB fills the view's width and is laid out narrower as the
/// zoom grows, so its text grows.
pub fn widths(
    pdf: bool,
    pages: bool,
    zoom: f32,
    view: [f32; 2],
    aspect: Option<f32>,
) -> (f32, u32) {
    let fit =
        |w: f32| ((w.max(1.0) as u32).div_ceil(32) * 32).clamp(doc::MIN_WIDTH, doc::MAX_WIDTH);
    if !pdf {
        return (view[0], fit(view[0] / zoom));
    }
    let width = match aspect.filter(|_| pages) {
        Some(aspect) => view[0].min(view[1] * aspect),
        None => view[0],
    } * zoom;
    (width, fit(width * 1.5))
}

/// The builder of a document viewer item.
pub fn document(store: Rc<Store>, def: DocumentDef) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let k = store.kept(w, item, &def);
        follow(w, &k);
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(PADDING)
                .gap(8.0)
                .clip(),
            look::castle_visual(),
        );
        look::block_input(w, col);
        let title = w.label(
            col,
            LayoutStyle::default(),
            look::text(TITLE, look::INK),
            "Document Viewer Castle",
        );
        w.semantics(
            title,
            Semantics {
                role: Role::Label,
                name: Some("Document Viewer Castle".into()),
                ..Default::default()
            },
        );
        controls(w, col, &k);
        let k1 = k.clone();
        look::status(w, col, "Document status", move |w| {
            let said = w.get(k1.status);
            match w.get(k1.info) {
                Some(info) if said.is_empty() => {
                    let n = w.get(k1.section) + 1;
                    format!(
                        "{} · {} {n} of {}",
                        info.title,
                        if info.pdf { "page" } else { "chapter" },
                        info.sections
                    )
                    .into()
                }
                _ => said,
            }
        });
        let host = w.node(
            col,
            NodeKind::Scroll,
            LayoutStyle {
                overflow: [Overflow::Scroll, Overflow::Clip],
                ..LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
            },
            Visual {
                fill: rgba(255, 255, 255, 255),
                ..Visual::NONE
            },
        );
        let k2 = k.clone();
        w.effect(move |w| {
            let (source, section, layout, geometry) = (
                w.get(k2.source),
                w.get(k2.section),
                w.get(k2.layout),
                w.get(k2.geometry),
            );
            let (Some(layout), Some((width, render))) = (layout, geometry) else {
                return;
            };
            if source.is_empty()
                || layout.section != section
                || layout.width != render
                || layout.height == 0
            {
                return;
            }
            let k = k2.clone();
            w.untrack(|w| page(w, host, &k, &source, layout, width));
        });
        let k3 = k.clone();
        w.on_cleanup(move |w| {
            k3.start.set(Store::strip(w, &k3));
            end_runs(w, &k3);
            k3.list.set(NIL);
        });
    })
}

/// What the viewer asks of the backend (DV10–DV11): what the document is, when another is
/// opened; and how tall the section shown is at the width the view gives it.
fn follow(w: &mut World, k: &Rc<Kept>) {
    let k1 = k.clone();
    w.effect(move |w| {
        let source = w.get(k1.source);
        if source.is_empty() || w.get(k1.info).is_some() {
            return;
        }
        let k = k1.clone();
        w.untrack(|w| {
            if k.info_run.get().is_some() {
                return;
            }
            let id = w.run(
                Some(k.item),
                None,
                &FilesRun::DocInfo {
                    source: source.clone(),
                }
                .spec(),
            );
            k.info_run.set(Some(id));
            let k2 = k.clone();
            w.on_run_end(id, move |w, state| {
                if k2.info_run.get() != Some(id) || !w.rt_ref().signal_alive(k2.status.id) {
                    return;
                }
                k2.info_run.set(None);
                match state {
                    RunState::Done(reply) => {
                        match reply.as_ref().and_then(|r| r.get::<DocInfo>()) {
                            Some(info) if info.sections > 0 => {
                                let section =
                                    w.peek(k2.section).unwrap_or(0).min(info.sections - 1);
                                w.set(k2.section, section);
                                w.set(k2.status, Arc::from(""));
                                w.set(k2.info, Some(info.clone()));
                            }
                            _ => w.set(k2.status, Arc::from("This document has no pages")),
                        }
                    }
                    RunState::Failed(why) => w.set(k2.status, why.clone()),
                    _ => {}
                }
                w.forget_run(id);
            });
        });
    });
    let k2 = k.clone();
    w.effect(move |w| {
        let (source, info, section, zoom, pages, layout) = (
            w.get(k2.source),
            w.get(k2.info),
            w.get(k2.section),
            w.get(k2.zoom),
            w.get(k2.pages),
            w.get(k2.layout),
        );
        let Some(info) = info else { return };
        let size = w.item_size(k2.item);
        let view = [size[0] - 2.0 * PADDING, size[1] - ABOVE];
        if view[0] < 128.0 || view[1] < 64.0 {
            return;
        }
        let aspect = layout
            .filter(|l| l.section == section && l.height > 0)
            .map(|l| l.width as f32 / l.height as f32);
        let (width, render) = widths(info.pdf, pages, zoom, view, aspect);
        let k = k2.clone();
        w.untrack(|w| {
            w.set(k.geometry, Some((width, render)));
            if layout.is_some_and(|l| l.section == section && l.width == render)
                || k.layout_run
                    .get()
                    .is_some_and(|(_, s, r)| s == section && r == render)
            {
                return;
            }
            if let Some((old, ..)) = k.layout_run.take() {
                w.forget_run(old);
            }
            let id = w.run(
                Some(k.item),
                None,
                &FilesRun::DocLayout {
                    source: source.clone(),
                    section,
                    width: render,
                }
                .spec(),
            );
            k.layout_run.set(Some((id, section, render)));
            let k3 = k.clone();
            w.on_run_end(id, move |w, state| {
                if k3.layout_run.get().map(|r| r.0) != Some(id)
                    || !w.rt_ref().signal_alive(k3.status.id)
                {
                    return;
                }
                k3.layout_run.set(None);
                match state {
                    RunState::Done(reply) => {
                        match reply.as_ref().and_then(|r| r.get::<DocLayout>()) {
                            Some(layout) => w.set(k3.layout, Some(*layout)),
                            None => w.set(k3.status, Arc::from("This page could not be laid out")),
                        }
                    }
                    RunState::Failed(why) => w.set(k3.status, why.clone()),
                    _ => {}
                }
                w.forget_run(id);
            });
        });
    });
}

/// The controls (DV2–DV9).
fn controls(w: &mut World, col: NodeIdx, k: &Rc<Kept>) {
    let lines = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    let initial = k.address.borrow().clone();
    let address = look::input(
        w,
        lines,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        "PDF or EPUB address",
        &initial,
        MAX_ADDRESS_CHARS,
    );
    let row = controls_row(w, lines);
    let k1 = k.clone();
    w.effect(move |w| {
        let t: Arc<str> = w.field_value(address).map(|(t, _)| t).unwrap_or_default();
        *k1.address.borrow_mut() = t;
    });
    let k2 = k.clone();
    let open_address = move |w: &mut World| {
        let text = k2.address.borrow().trim().to_string();
        if text.starts_with("https://") || text.starts_with("http://") {
            open(w, &k2, text.into());
        } else {
            w.set(
                k2.status,
                Arc::from("Type an https address, or choose a file with Browse…"),
            );
        }
    };
    let submit = open_address.clone();
    look::on_submit(w, address, submit);
    look::button(w, row, look::tr(look::Tr::Open), open_address);
    let k3 = k.clone();
    look::button(w, row, "Browse…", move |w| {
        w.pick_file(k3.item, FileMode::Read, FileScope::File, true);
    });
    let k4 = k.clone();
    look::button(w, row, "Keep offline", move |w| {
        w.set(
            k4.status,
            Arc::from("Keeping a document offline is not available yet"),
        )
    });
    let bar = controls_row(w, col);
    for (name, forward) in [("Previous", false), ("Next", true)] {
        let k = k.clone();
        look::button(w, bar, look::tr_text(name), move |w| {
            let Some(info) = w.peek(k.info).flatten() else {
                return;
            };
            let section = w.peek(k.section).unwrap_or(0);
            if forward && section + 1 < info.sections {
                go(w, &k, section + 1, false);
            } else if !forward && section > 0 {
                let pages = w.peek(k.pages).unwrap_or(false);
                go(w, &k, section - 1, pages);
            }
        });
    }
    let (k5, k6) = (k.clone(), k.clone());
    look::toggle(
        w,
        bar,
        move |w| {
            if w.get(k5.pages) {
                "Page mode".into()
            } else {
                "Scroll mode".into()
            }
        },
        move |w| {
            let pages = w.peek(k6.pages).unwrap_or(false);
            k6.start.set(Store::strip(w, &k6));
            w.set(k6.pages, !pages);
        },
    );
    for (name, label, step) in [("Zoom out", "−", -ZOOM_STEP), ("Zoom in", "+", ZOOM_STEP)] {
        let k = k.clone();
        let b = look::button(w, bar, label, move |w| {
            let zoom = (w.peek(k.zoom).unwrap_or(1.0) + step).clamp(ZOOM[0], ZOOM[1]);
            k.start.set(Store::strip(w, &k));
            w.set(k.zoom, zoom);
        });
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some(name.into()),
                ..Default::default()
            },
        );
    }
    let nav = controls_row(w, col);
    look::label(w, nav, SMALL, look::INK, "PDF page / EPUB chapter");
    let number = look::input(
        w,
        nav,
        LayoutStyle::default().w(Sizing::Fixed(65.0)),
        "Page or chapter number",
        "1",
        6,
    );
    let k7 = k.clone();
    w.effect(move |w| {
        let n = w.get(k7.section) + 1;
        w.untrack(|w| w.set_field_text(number, &n.to_string()));
    });
    let k8 = k.clone();
    let go_to = move |w: &mut World| {
        let Some(info) = w.peek(k8.info).flatten() else {
            return;
        };
        if let Ok(n) = look::field_text(w, number).parse::<u32>()
            && (1..=info.sections).contains(&n)
        {
            go(w, &k8, n - 1, false);
        }
    };
    look::on_submit(w, number, go_to.clone());
    look::button(w, nav, "Go", go_to);
}

/// The section as a list of strips (DV12): `width` px wide on the screen, each strip a picture
/// fetched when it shows.
fn page(
    w: &mut World,
    host: NodeIdx,
    k: &Rc<Kept>,
    source: &Arc<str>,
    layout: DocLayout,
    width: f32,
) {
    let scale = width / layout.width as f32;
    let count = layout.height.div_ceil(doc::TILE_HEIGHT);
    let pitch = move |i: u32| {
        (layout.height - (i * doc::TILE_HEIGHT).min(layout.height)).min(doc::TILE_HEIGHT) as f32
            * scale
    };
    let drawn = move |i: u32| {
        (layout.height - (i * doc::TILE_HEIGHT).min(layout.height))
            .min(doc::TILE_HEIGHT + doc::TILE_OVERLAP) as f32
            * scale
    };
    let (source, section, render) = (source.clone(), layout.section, layout.width);
    let build: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
            let row = w.owner_node(
                list,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(pitch(0)))
                    .clip(),
                Visual::NONE,
            );
            let source = source.clone();
            w.effect(move |w| {
                let i = w.get(index);
                w.untrack(|w| {
                    w.set_layout(
                        row,
                        LayoutStyle::column()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fixed(pitch(i)))
                            .clip(),
                    );
                    let strip = w.image_source(
                        row,
                        LayoutStyle::default().fixed(width, drawn(i)),
                        Visual::NONE,
                        &doc::tile_source(&source, section, render, i),
                        doc::MAX_TILE_BYTES,
                        ImageFit::Fill,
                    );
                    w.semantics(
                        strip,
                        Semantics {
                            role: Role::Image,
                            name: Some(
                                format!("Section {}, part {} of {count}", section + 1, i + 1)
                                    .into(),
                            ),
                            ..Default::default()
                        },
                    );
                });
            });
            row
        });
    let estimate = move |i: u32| pitch(i);
    let list = w.list(
        host,
        LayoutStyle::column()
            .w(Sizing::Fixed(width))
            .h(Sizing::Fill(1.0)),
        Visual::NONE,
        ListDef {
            count,
            row_h: pitch(0),
            estimate: Some(&estimate),
        },
        build,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Document page".into()),
            ..Default::default()
        },
    );
    k.list.set(list);
    let start = k.start.get().min(count.saturating_sub(1));
    if start > 0 {
        w.list_scroll_to(list, start);
    }
    let k2 = k.clone();
    w.on_cleanup(move |w| {
        if k2.list.get() == list {
            k2.start.set(Store::strip(w, &k2));
            k2.list.set(NIL);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_drawn_at_the_views_width_and_rendered_finer() {
        assert_eq!(
            widths(true, false, 1.0, [736.0, 600.0], None),
            (736.0, 1120)
        );
        assert_eq!(
            widths(true, false, 2.0, [736.0, 600.0], None),
            (1472.0, 2048),
            "never past 2,048"
        );
        assert_eq!(
            widths(true, true, 1.0, [736.0, 600.0], Some(0.5)),
            (300.0, 480)
        );
        assert_eq!(
            widths(true, true, 1.0, [736.0, 600.0], None).0,
            736.0,
            "until its shape is known"
        );
        assert_eq!(
            widths(false, false, 1.0, [736.0, 600.0], None),
            (736.0, 736)
        );
        assert_eq!(
            widths(false, true, 2.0, [736.0, 600.0], Some(0.5)),
            (736.0, 384)
        );
        assert_eq!(widths(false, false, 0.5, [100.0, 600.0], None).1, 224);
    }

    #[test]
    fn each_document_keeps_its_place() {
        let mut places = Vec::new();
        let (a, b): (Arc<str>, Arc<str>) = ("file:a".into(), "file:b".into());
        remember(
            &mut places,
            &a,
            Place {
                section: 3,
                strip: 1,
                pages: true,
            },
        );
        remember(
            &mut places,
            &b,
            Place {
                section: 9,
                strip: 0,
                pages: false,
            },
        );
        remember(
            &mut places,
            &a,
            Place {
                section: 4,
                strip: 2,
                pages: true,
            },
        );
        assert_eq!(places.len(), 2, "one place a document");
        assert_eq!(
            place_of(&places, "file:a"),
            Place {
                section: 4,
                strip: 2,
                pages: true
            }
        );
        assert_eq!(
            place_of(&places, "file:c"),
            Place::default(),
            "a new document starts at its first page"
        );
        for i in 0..MAX_PLACES + 5 {
            remember(
                &mut places,
                &Arc::from(format!("file:{i}")),
                Place::default(),
            );
        }
        assert_eq!(places.len(), MAX_PLACES);
        assert_eq!(
            place_of(&places, "file:b"),
            Place::default(),
            "the oldest went"
        );
    }
}
