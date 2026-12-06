//! A collapsible section of a page, the old edit panel's accordion
//! (`customization::sections::accordion`, used by the Areas tab and Customization): a header the
//! width of the page — "Panel background", the control border in the accent, the button
//! roundness, padding 8 — with its title in 18 px at the left and "+" or "−" in 18 px at the
//! right; under it, while open, the body: a column 8 px in from the left, 8 between its parts.
//!
//! A section starts closed. Whether one is open is kept by its key for the life of the World, so
//! a page built again (another Area chosen, the tab shown again) opens the same ones. A closed
//! body has no rows: it is built when the section opens and dropped when it closes (the old one
//! hid its rows; the fields here follow their values, so nothing typed and applied is lost).

use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, INK};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

/// The header's title and sign, the old 18 px.
pub const TITLE: f32 = 18.0;
/// The header's padding, the body's indent and the gaps, the old 8 px.
pub const PAD: f32 = 8.0;

/// The keys of the open sections (the old `Expansion`).
#[derive(Default)]
struct Expansion(RefCell<HashSet<Arc<str>>>);

/// Whether the section `key` is open now.
pub fn is_open(w: &World, key: &str) -> bool {
    w.ext::<Expansion>()
        .is_some_and(|e| e.0.borrow().contains(key))
}

fn expansion(w: &mut World) -> Rc<Expansion> {
    match w.ext::<Expansion>() {
        Some(e) => e,
        None => {
            let e = Rc::new(Expansion::default());
            w.set_ext(e.clone());
            e
        }
    }
}

/// Marks a section open for the next time its page is built.
pub(crate) fn open_on_build(w: &mut World, key: &str) {
    expansion(w).0.borrow_mut().insert(Arc::from(key));
}

/// A section titled `title` under `parent`, kept open or closed by `key`; `build` makes its body
/// under the node it is given each time the section opens. Returns the section's column.
pub fn accordion(
    w: &mut World,
    parent: NodeIdx,
    key: &str,
    title: &str,
    build: impl Fn(&mut World, NodeIdx) + 'static,
) -> NodeIdx {
    let kept = expansion(w);
    let key: Arc<str> = Arc::from(key);
    let open = w.signal(kept.0.borrow().contains(&key));
    let section = w.node(
        parent,
        NodeKind::Box,
        look::column_layout().gap(PAD),
        Visual::NONE,
    );
    let header = w.node(
        section,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .pad(PAD)
            .gap(PAD)
            .align(Align::Start, Align::Centre),
        Visual {
            fill: look::PANEL,
            ..look::button_visual()
        },
    );
    w.label(
        header,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(TITLE, INK),
        title,
    );
    w.bound_label(
        header,
        LayoutStyle::default(),
        look::text(TITLE, INK),
        move |w| Arc::from(if w.get(open) { "−" } else { "+" }),
    );
    look::make_button(w, header, Some(Arc::from(title)), move |w| {
        let o = !w.peek(open).unwrap_or(false);
        if o {
            kept.0.borrow_mut().insert(key.clone());
        } else {
            kept.0.borrow_mut().remove(&key);
        }
        w.set(open, o);
    });
    w.effect(move |w| {
        let o = w.get(open);
        if let Some(sem) = w.rows.semantics.get_mut(&header) {
            sem.expanded = Some(o);
        }
        w.sem_dirty.insert(header);
    });
    let mut body_style = look::column_layout().gap(PAD);
    body_style.padding[0] = PAD;
    w.effect(move |w| {
        if w.get(open) {
            w.untrack(|w| {
                let body = w.node(section, NodeKind::Box, body_style, Visual::NONE);
                build(w, body);
            });
        }
    });
    section
}
