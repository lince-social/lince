//! A Sand's own settings and its text page (the old `sand_settings.rs` and
//! `sand_text_editor.rs`; parity EM74–EM76, S24–S28), as rows another component hosts: the workspace
//! components' Item controls build them for the selected element through
//! `lince_component_hosts::SandSettings`, which the Program installs with [`panel`].
//!
//! Everything set here is the Sand's kept settings ([`crate::sand::Store::change`]: cleaned,
//! kept, the Sand's rows built again, saved by the Program's reader):
//!
//! - **a Square's name and events**: its name, the event a click sends, the name of the Squares
//!   a click shows or hides, and whether hovering sends its events;
//! - **"Text inside this Sand"**: "Add static text" and "Add editable text" (at most
//!   [`MAX_AREAS`]), and for each area "Wrap text", "Overflow" (scroll inside the area or grow
//!   downward), its distance from the left and the top, its width and height, a static area's
//!   text, and "Remove text area";
//! - **"Reset"**: the settings the Sand was declared with, its text as it is.
//!
//! A name, a text or a number applies as it is typed, without rebuilding these rows (the field
//! keeps the keyboard); a number that does not read keeps the previous value and the status says
//! why. What changes the list of areas builds the rows again.

use crate::sand::{
    self, MAX_AREAS, MAX_CHARS, MAX_NAME_BYTES, SandDef, Store, TextArea, TextOverflow,
};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::{DropdownDef, dropdown};
use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::rc::Rc;
use std::sync::Arc;

pub const TITLE: &str = "Sand settings";
pub const NAME: &str = "Square name";
pub const EVENT: &str = "Event sent on click";
pub const TOGGLES: &str = "Shows or hides Squares named";
pub const TEXT_TITLE: &str = "Text inside this Sand";
pub const TEXT_NOTE: &str =
    "Place text from the Sand’s top left corner. The text area has no visible border during use.";
pub const ADD_STATIC: &str = "Add static text";
pub const ADD_EDITABLE: &str = "Add editable text";
pub const FULL: &str = "This Sand already has 128 text areas.";
pub const REMOVE: &str = "Remove text area";
pub const RESET: &str = "Reset";
pub const NUMBERS: &str = "Use numbers for position and size.";
pub const RANGE: &str = "Position must be 0–100000. Width and height must be 1–100000.";
/// The names of an area's four number fields, in the order of `TextArea::rect`.
pub const RECT_FIELDS: [&str; 4] = ["Distance from left", "Distance from top", "Width", "Height"];
/// How far below the last placed area a new one starts (EM74).
pub const STEP: f32 = 32.0;

/// "Static text {n}: …" or "Editable text {n}: …" with the area's first 32 characters (EM74).
pub fn area_line(k: usize, area: &TextArea) -> String {
    let first: String = area.text.chars().take(32).collect();
    format!(
        "{} text {}: {first}",
        if area.editable { "Editable" } else { "Static" },
        k + 1
    )
}

/// A position and size as typed, or why it cannot be kept (EM76).
pub fn rect_of(texts: &[Arc<str>]) -> Result<[f32; 4], &'static str> {
    let mut r = [0.0f32; 4];
    if texts.len() != 4 {
        return Err(NUMBERS);
    }
    for (slot, t) in r.iter_mut().zip(texts) {
        *slot = t
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or(NUMBERS)?;
    }
    let ok = r[..2].iter().all(|v| (0.0..=100_000.0).contains(v))
        && r[2..].iter().all(|v| (1.0..=100_000.0).contains(v));
    if ok { Ok(r) } else { Err(RANGE) }
}

fn mark(w: &mut World, rev: Signal<u32>) {
    let n = w.peek(rev).unwrap_or(0).wrapping_add(1);
    w.set(rev, n);
}

/// Builds the settings of Sand `item` under `parent`; nothing for an item that is no Sand.
pub fn panel(w: &mut World, parent: NodeIdx, store: &Rc<Store>, item: ItemId) {
    if store.settings(w, item).is_none() {
        return;
    }
    let rev: Signal<u32> = w.signal(0);
    let status: Signal<Arc<str>> = w.signal(Arc::from(""));
    let selected: Signal<usize> = w.signal(0);
    look::label(w, parent, BODY, INK, TITLE);
    let holder = look::column(w, parent, 6.0);
    let store = store.clone();
    w.effect(move |w| {
        w.with(rev, |_| ());
        w.untrack(|w| {
            if let Some(def) = store.settings(w, item) {
                build(w, holder, &store, item, &def, rev, status, selected);
            }
        });
    });
    look::status(w, parent, "Sand settings status", move |w| w.get(status));
}

/// The old text page alone ("Text inside this Sand", `sand_text_editor::render`), under
/// `parent`, for Sand `item`: what the edit panel shows for "Edit text in …". Nothing for an
/// item that is no Sand.
pub fn text_page(w: &mut World, parent: NodeIdx, store: &Rc<Store>, item: ItemId) {
    if store.settings(w, item).is_none() {
        return;
    }
    let rev: Signal<u32> = w.signal(0);
    let status: Signal<Arc<str>> = w.signal(Arc::from(""));
    let selected: Signal<usize> = w.signal(0);
    let holder = look::column(w, parent, PAGE_GAP);
    let store = store.clone();
    w.effect(move |w| {
        w.with(rev, |_| ());
        w.untrack(|w| {
            if let Some(def) = store.settings(w, item) {
                text_areas(
                    w, holder, &store, item, &def, rev, status, selected, PAGE_TITLE,
                );
            }
        });
    });
    look::status(w, parent, "Sand text status", move |w| w.get(status));
}

/// The text page's heading in the edit panel (the old 22 px) and the gap between its rows (the
/// old panel's 10 px).
pub const PAGE_TITLE: f32 = 22.0;
pub const PAGE_GAP: f32 = 10.0;

/// "Selected · " before the chosen area's line, as the old list said it.
pub const SELECTED: &str = "Selected · ";

/// A text field whose content is applied to the Sand as it is typed.
#[allow(
    clippy::too_many_arguments,
    reason = "one field: where it goes, what it edits, how it starts"
)]
fn typed(
    w: &mut World,
    parent: NodeIdx,
    store: &Rc<Store>,
    item: ItemId,
    name: &str,
    start: &str,
    max: usize,
    set: impl Fn(&mut SandDef, &str) + 'static,
) {
    look::label(w, parent, SMALL, MUTED, name);
    let field = look::input(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        name,
        start,
        max,
    );
    let store = store.clone();
    w.effect(move |w| {
        let Some((text, _)) = w.field_value(field) else {
            return;
        };
        w.untrack(|w| {
            store.change(w, item, |d| set(d, &text));
        });
    });
}

fn caption(def: &SandDef) -> String {
    def.areas
        .iter()
        .map(|a| a.text.trim())
        .find(|t| !t.is_empty())
        .unwrap_or(if def.name.is_empty() {
            "Square"
        } else {
            &def.name
        })
        .lines()
        .next()
        .unwrap_or("Square")
        .chars()
        .take(30)
        .collect()
}

fn target_picker(
    w: &mut World,
    parent: NodeIdx,
    store: &Rc<Store>,
    item: ItemId,
    def: &SandDef,
    rev: Signal<u32>,
) {
    let parent = look::column(w, parent, 6.);
    let broadcast = w.signal(!def.toggles.is_empty());
    let local = def.local_target;
    let s = store.clone();
    look::status(w, parent, "Show or hide", move |w| {
        if w.get(broadcast) {
            "Show or hide · all matching names".into()
        } else {
            "Show or hide · this copy".into()
        }
    });
    w.effect(move |w| {
        s.watch_inventory(w);
        let all = w.get(broadcast);
        let targets = s.targets(item);
        let mut choices = vec![Arc::<str>::from("No local target")];
        let mut selected = local.is_none().then_some(0);
        let labels: Vec<_> = targets
            .iter()
            .map(|&(id, _)| {
                s.watch_settings(w, id)
                    .map(|d| caption(&d))
                    .unwrap_or_else(|| "Missing".to_string())
            })
            .collect();
        let mut counts = std::collections::HashMap::new();
        for name in &labels {
            *counts.entry(name).or_insert(0usize) += 1;
        }
        for (&(id, pid), name) in targets.iter().zip(&labels) {
            if local == Some(pid) {
                selected = Some(choices.len());
            }
            choices.push(if counts[name] > 1 {
                format!("{name} · {id}").into()
            } else {
                Arc::from(name.as_str())
            });
        }
        let last = choices.len();
        if all {
            selected = Some(last);
        }
        choices.push("All matching names".into());
        let preview = targets.clone();
        let highlight: dropdown::PreviewChoice = Rc::new(move |w, index| {
            let target = index
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| preview.get(i))
                .and_then(|&(id, _)| {
                    let [x, y] = w.items.get(&id)?.size;
                    Some((id, 0, [0., 0., x, y]))
                });
            w.highlight(target);
        });
        let show = highlight.clone();
        let store = s.clone();
        let menu = dropdown::with_preview(
            w,
            parent,
            DropdownDef {
                name: "Local target",
                placeholder: "Missing target · reconnect",
            },
            move |_| choices.clone(),
            move |_| selected,
            move |w, index| {
                if index == last {
                    if local.is_some() {
                        store.change(w, item, |d| d.local_target = None);
                    }
                    w.set(broadcast, true);
                    return;
                }
                let target = index
                    .checked_sub(1)
                    .and_then(|i| targets.get(i))
                    .map(|(_, pid)| *pid);
                if index != 0 && target.and_then(|p| store.target(item, p)).is_none() {
                    w.notices.push("Target changed. Choose again.".into());
                } else {
                    store.change(w, item, |d| {
                        d.local_target = target;
                        d.toggles = "".into();
                    });
                }
                mark(w, rev);
            },
            Some(show),
        );
        w.on_hover(menu, move |w, _, on| {
            highlight(w, if on { selected } else { None })
        });
        w.on_cleanup(|w| w.highlight(None));
    });
    let s = store.clone();
    w.effect(move |w| {
        if !w.get(broadcast) {
            return;
        }
        let current = s.settings(w, item).unwrap_or_default();
        typed(
            w,
            parent,
            &s,
            item,
            TOGGLES,
            &current.toggles,
            MAX_NAME_BYTES,
            |d, t| d.toggles = sand::name(t),
        );
        let s = s.clone();
        look::status(w, parent, "Broadcast recipients", move |w| {
            s.watch_inventory(w);
            let Some(d) = s.watch_settings(w, item).filter(|d| !d.toggles.is_empty()) else {
                return "".into();
            };
            if let Some(fence) = w.ext::<lince_content::world::EventFence>() {
                (fence.watch)(w);
            }
            let mut hits = Vec::new();
            for id in s.items() {
                if let Some(t) = s.watch_settings(w, id)
                    && t.name == d.toggles
                    && lince_content::reactive::Host::allows_delivery(w, Some(item), Some(id))
                {
                    hits.push(format!("{} · {id}", caption(&t)));
                }
            }
            format!("{} matching · {}", hits.len(), hits.join(", ")).into()
        });
    });
}

/// A button that changes the Sand's settings and builds these rows again.
fn changing(
    w: &mut World,
    parent: NodeIdx,
    store: &Rc<Store>,
    item: ItemId,
    rev: Signal<u32>,
    label: &str,
    change: impl Fn(&mut SandDef) + 'static,
) -> NodeIdx {
    let store = store.clone();
    look::button(w, parent, label, move |w| {
        store.change(w, item, &change);
        mark(w, rev);
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "the Sand's rows: where they go, what they edit, the panel's signals"
)]
fn build(
    w: &mut World,
    holder: NodeIdx,
    store: &Rc<Store>,
    item: ItemId,
    def: &SandDef,
    rev: Signal<u32>,
    status: Signal<Arc<str>>,
    selected: Signal<usize>,
) {
    typed(
        w,
        holder,
        store,
        item,
        NAME,
        &def.name,
        MAX_NAME_BYTES,
        |d, t| d.name = sand::name(t),
    );
    target_picker(w, holder, store, item, def, rev);
    typed(
        w,
        holder,
        store,
        item,
        EVENT,
        &def.event,
        MAX_NAME_BYTES,
        |d, t| d.event = sand::name(t),
    );
    changing(
        w,
        holder,
        store,
        item,
        rev,
        if def.hover {
            "Hover events: on"
        } else {
            "Hover events: off"
        },
        |d| d.hover = !d.hover,
    );
    text_areas(w, holder, store, item, def, rev, status, selected, BODY);
    let s = store.clone();
    look::button(w, holder, look::tr_text(RESET), move |w| {
        s.reset(w, item);
        w.set(status, Arc::from(""));
        mark(w, rev);
    });
}

/// "Text inside this Sand", the old text page: the two adding buttons, then each area as a
/// button that chooses it ("Selected · Static text 1: …" for the chosen one), then the chosen
/// area's settings — its text, wrapping and overflow, its place and size — and "Remove text
/// area". The first area is chosen at first; a new one is chosen as it is added.
#[allow(
    clippy::too_many_arguments,
    reason = "the text page's rows: where they go, what they edit, the panel's signals"
)]
fn text_areas(
    w: &mut World,
    holder: NodeIdx,
    store: &Rc<Store>,
    item: ItemId,
    def: &SandDef,
    rev: Signal<u32>,
    status: Signal<Arc<str>>,
    selected: Signal<usize>,
    title: f32,
) {
    look::label(w, holder, title, INK, TEXT_TITLE);
    look::paragraph(w, holder, SMALL, MUTED, TEXT_NOTE);
    let add = look::row(w, holder, 8.0);
    for (label, editable, glyph) in [
        (ADD_STATIC, false, Icon::Text),
        (ADD_EDITABLE, true, Icon::EditableText),
    ] {
        let store = store.clone();
        icon::icon_button(w, add, glyph, label, move |w| {
            let full = store
                .settings(w, item)
                .is_none_or(|d| d.areas.len() >= MAX_AREAS);
            if full {
                w.set(status, Arc::from(FULL));
                return;
            }
            store.change(w, item, |d| {
                let placed = d.areas.iter().filter(|a| a.rect.is_some()).count() as f32;
                let mut area = TextArea::placed(editable);
                if let Some(r) = area.rect.as_mut() {
                    r[1] = (r[1] + STEP * placed).min(100_000.0);
                }
                d.areas.push(area);
            });
            let last = store
                .settings(w, item)
                .map_or(0, |d| d.areas.len().saturating_sub(1));
            w.set(selected, last);
            w.set(status, Arc::from(""));
            mark(w, rev);
        });
    }
    let chosen = w
        .peek(selected)
        .unwrap_or(0)
        .min(def.areas.len().saturating_sub(1));
    for (k, area) in def.areas.iter().enumerate() {
        let line = format!(
            "{}{}",
            if k == chosen { SELECTED } else { "" },
            area_line(k, area).replace('\n', " ")
        );
        look::button(w, holder, &line, move |w| {
            if w.peek(selected) != Some(k) {
                w.set(selected, k);
                mark(w, rev);
            }
        });
    }
    if let Some((k, area)) = def.areas.iter().enumerate().nth(chosen) {
        let section = look::column(w, holder, 4.0);
        let toggles = look::row(w, section, 8.0);
        changing(
            w,
            toggles,
            store,
            item,
            rev,
            if area.wrap {
                "Wrap text: on"
            } else {
                "Wrap text: off"
            },
            move |d| {
                if let Some(a) = d.areas.get_mut(k) {
                    a.wrap = !a.wrap;
                }
            },
        );
        changing(
            w,
            toggles,
            store,
            item,
            rev,
            if area.overflow == TextOverflow::Scroll {
                "Overflow: Scroll"
            } else {
                "Overflow: Grow"
            },
            move |d| {
                if let Some(a) = d.areas.get_mut(k) {
                    a.overflow = if a.overflow == TextOverflow::Scroll {
                        TextOverflow::Grow
                    } else {
                        TextOverflow::Scroll
                    };
                }
            },
        );
        if !area.editable {
            typed(
                w,
                section,
                store,
                item,
                "Text",
                &area.text,
                MAX_CHARS,
                move |d, t| {
                    if let Some(a) = d.areas.get_mut(k) {
                        a.text = sand::cut(t);
                    }
                },
            );
        }
        match area.rect {
            Some(rect) => {
                let mut fields: Vec<NodeIdx> = Vec::with_capacity(4);
                for (name, v) in RECT_FIELDS.iter().zip(rect) {
                    look::label(w, section, SMALL, MUTED, name);
                    fields.push(look::input(
                        w,
                        section,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        name,
                        &format!("{v}"),
                        16,
                    ));
                }
                let s = store.clone();
                w.effect(move |w| {
                    let texts: Vec<Arc<str>> = fields
                        .iter()
                        .filter_map(|f| w.field_value(*f).map(|v| v.0))
                        .collect();
                    w.untrack(|w| match rect_of(&texts) {
                        Ok(r) => {
                            s.change(w, item, |d| {
                                if let Some(a) = d.areas.get_mut(k) {
                                    a.rect = Some(r);
                                }
                            });
                            w.set(status, Arc::from(""));
                        }
                        Err(why) => w.set(status, Arc::from(why)),
                    });
                });
                changing(w, section, store, item, rev, "Fill the Sand", move |d| {
                    if let Some(a) = d.areas.get_mut(k) {
                        a.rect = None;
                    }
                });
            }
            None => {
                look::label(w, section, SMALL, MUTED, "Fills the Sand.");
                changing(w, section, store, item, rev, "Place freely", move |d| {
                    if let Some(a) = d.areas.get_mut(k) {
                        a.rect = TextArea::placed(a.editable).rect;
                    }
                });
            }
        }
        let s = store.clone();
        icon::icon_button(w, section, Icon::Close, REMOVE, move |w| {
            s.change(w, item, |d| {
                if k < d.areas.len() {
                    d.areas.remove(k);
                }
            });
            w.set(selected, 0);
            mark(w, rev);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_reads_only_as_four_numbers_in_range() {
        let t = |s: [&str; 4]| s.iter().map(|s| Arc::<str>::from(*s)).collect::<Vec<_>>();
        assert_eq!(
            rect_of(&t(["16", " 16 ", "216", "152"])),
            Ok([16.0, 16.0, 216.0, 152.0])
        );
        assert_eq!(rect_of(&t(["16", "x", "216", "152"])), Err(NUMBERS));
        assert_eq!(rect_of(&t(["16", "16", "0", "152"])), Err(RANGE));
        assert_eq!(rect_of(&t(["-1", "16", "10", "152"])), Err(RANGE));
    }

    #[test]
    fn an_area_is_named_by_its_kind_number_and_first_characters() {
        assert_eq!(
            area_line(0, &TextArea::new(false, "Hello")),
            "Static text 1: Hello"
        );
        assert_eq!(area_line(2, &TextArea::new(true, "")), "Editable text 3: ");
    }
}
