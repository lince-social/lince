//! The Record card (`05y` §6, `05a` §3).
//!
//! Two shapes. A **template card** is compiled once from a field list: each property is shown as
//! a square or as text, displayed or editable, with its own size and one of five overflow modes
//! (clip, scroll down, scroll right, grow down, grow right; growing stops at the card's width),
//! and a local value shown when the Protein does not return the field ("show and fill locally":
//! a value of the item, never of the Record). The **Record card** has its own shape: title with
//! an accent border, identity, assertions, the filled properties, a toolbar, and an accordion of
//! the unfilled properties in four groups, whose state is kept per Record apart from the rows.

use lince_content::bus::{FieldId, RecordId, Value};
use lince_content::markdown;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{Action, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{rgba, Align, LayoutStyle, Overflow, Sizing, TextStyle, Visual};
use lince_content::world::{Builder, FieldBinding, World};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// How a property is shown ("Switch between Square and text").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    Square,
    Text,
}

/// "Switch between display and editing the Record property".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Display,
    Edit,
}

/// "Cycle clipping, scrolling and growing".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Clip,
    ScrollDown,
    ScrollRight,
    GrowDown,
    GrowRight,
}

/// One property of a template card.
#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    /// Field name in the Program's catalogue.
    pub field: Arc<str>,
    pub show: Show,
    pub mode: Mode,
    /// Width and height, 24–4,000 logical px.
    pub size: [f32; 2],
    pub fit: Fit,
    /// Shown when the Record has no value for the field (at most 4,096 characters).
    pub local: Option<Arc<str>>,
}

impl Property {
    /// A property shown as text, displayed, 280 × 40 (100 high for the body), scrolling down.
    pub fn text(field: &str) -> Property {
        let h = if field == "body" { 100.0 } else { 40.0 };
        Property { field: field.into(), show: Show::Text, mode: Mode::Display, size: [280.0, h], fit: Fit::ScrollDown, local: None }
    }

    pub fn edit(mut self) -> Property {
        self.mode = Mode::Edit;
        self
    }

    pub fn square(mut self) -> Property {
        self.show = Show::Square;
        self
    }

    pub fn fit(mut self, f: Fit) -> Property {
        self.fit = f;
        self
    }

    pub fn local(mut self, v: &str) -> Property {
        self.local = Some(v.chars().take(4096).collect::<String>().into());
        self
    }
}

/// A template card: its width (80–8,000) and properties (at most 32).
#[derive(Clone, Debug, PartialEq)]
pub struct CardDef {
    pub width: f32,
    pub properties: Vec<Property>,
    /// "Include a delete Record button in every row Castle".
    pub delete: bool,
}

impl Default for CardDef {
    fn default() -> Self {
        CardDef { width: 320.0, properties: vec![Property::text("head").square(), Property::text("quantity"), Property::text("body")], delete: false }
    }
}

pub const INK: u32 = rgba(28, 30, 36, 255);
pub const MUTED: u32 = rgba(96, 102, 116, 255);
pub const ACCENT: u32 = rgba(70, 120, 230, 255);

pub fn text(size: f32, colour: u32) -> TextStyle {
    TextStyle { face: 0, size, line_height: 1.3, colour }
}

fn card_visual() -> Visual {
    Visual { fill: rgba(250, 250, 252, 255), border_colour: rgba(210, 214, 222, 255), border: 1.0, radius: 8.0, shadow: Some(([0.0, 2.0, 4.0, 0.0], rgba(0, 0, 0, 60))) }
}

/// Compiles a template card; returns the template id. Properties the catalogue does not know
/// show their local value only.
/// A template card's natural size, without its data (Dynamics' round 3): its width × (its
/// padding, its properties' heights, the gaps between its rows, and the delete label when it is
/// built). Exact for Clip and Scroll properties; a Grow property counts its own height, an
/// estimate, since text is not measured when a batch of 2,048 cards is spawned.
pub fn natural_size(def: &CardDef, delete_label: bool) -> [f32; 2] {
    let width = def.width.clamp(80.0, 8000.0);
    let mut rows = 0usize;
    let mut h = 24.0f32;
    for p in def.properties.iter().take(32) {
        h += p.size[1].clamp(24.0, 4000.0);
        rows += 1;
    }
    if def.delete && delete_label {
        // "Delete this Record": one line of 13 px text.
        h += 13.0 * 1.3;
        rows += 1;
    }
    if rows > 1 {
        h += 4.0 * (rows - 1) as f32;
    }
    [width, h]
}

pub fn compile(w: &mut World, def: &CardDef, delete: Option<u32>) -> u32 {
    let width = def.width.clamp(80.0, 8000.0);
    let ids: Vec<Option<FieldId>> = def.properties.iter().map(|p| w.schema.id(&p.field)).collect();
    let mut t = w.template("card");
    let frame = t.node(None, LayoutStyle::column().w(Sizing::Fixed(width)).h(Sizing::Fit).pad(12.0).gap(4.0).min_w(80.0), card_visual());
    let inner = width - 24.0;
    for (p, fid) in def.properties.iter().take(32).zip(ids) {
        let [pw, ph] = [p.size[0].clamp(24.0, 4000.0).min(inner), p.size[1].clamp(24.0, 4000.0)];
        let cell = match p.fit {
            Fit::Clip => t.node(Some(frame), LayoutStyle::column().fixed(pw, ph).clip(), Visual::NONE),
            Fit::ScrollDown => t.kind_node(Some(frame), NodeKind::Scroll, LayoutStyle::column().fixed(pw, ph).scroll_y(), Visual::NONE),
            Fit::ScrollRight => {
                let mut l = LayoutStyle::row().fixed(pw, ph);
                l.overflow = [Overflow::Scroll, Overflow::Clip];
                t.kind_node(Some(frame), NodeKind::Scroll, l, Visual::NONE)
            }
            // Growing stops at the card's width.
            Fit::GrowDown => t.node(Some(frame), LayoutStyle::column().w(Sizing::Fixed(pw)).h(Sizing::Fit), Visual::NONE),
            Fit::GrowRight => t.node(Some(frame), LayoutStyle::row().w(Sizing::Fit).h(Sizing::Fixed(ph)).max_w(inner), Visual::NONE),
        };
        let size = if p.field.as_ref() == "head" { 16.0 } else { 13.0 };
        let wrap = matches!(p.fit, Fit::GrowRight | Fit::ScrollRight);
        let tl = if wrap { LayoutStyle::default() } else { LayoutStyle::default().w(Sizing::Fill(1.0)) };
        let local = p.local.clone().unwrap_or_else(|| Arc::from(""));
        match (p.show, p.mode, fid) {
            (_, _, None) => {
                t.label(cell, tl, text(size, MUTED), &local);
            }
            (Show::Square, _, Some(f)) => {
                let sq = t.node(Some(cell), LayoutStyle::column().fixed(ph.min(pw), ph).pad(6.0).clip().align(Align::Centre, Align::Centre), Visual { fill: rgba(235, 240, 250, 255), radius: 6.0, ..Visual::NONE });
                t.field_text_or(sq, LayoutStyle::default(), text(size, INK), f, &p.field, &local);
            }
            (Show::Text, Mode::Display, Some(f)) => {
                t.field_text_or(cell, tl, text(size, INK), f, &p.field, &local);
            }
            (Show::Text, Mode::Edit, Some(f)) => {
                t.edit(cell, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0), Visual { fill: rgba(255, 255, 255, 255), border_colour: rgba(170, 176, 190, 255), border: 1.0, radius: 4.0, shadow: None }, text(size, INK), f, ph > 40.0, &p.field);
            }
        }
    }
    if def.delete
        && let Some(a) = delete
    {
        let del = t.label(frame, LayoutStyle::default(), text(13.0, MUTED), "Delete this Record");
        t.on_click(del, a, "Delete this Record");
    }
    t.compile()
}

// ── the Record card ──────────────────────────────────────────────────────────────────────────

/// The accordion's groups and their properties (`05y` §6).
pub const GROUPS: [(&str, &[&str]); 4] = [
    ("Identity and description", &["slug", "kind", "body", "concept", "unit"]),
    ("Planning", &["start_date", "due_date", "quantity"]),
    ("Work", &["organ", "place", "revision"]),
    ("Discussion", &["links", "extension"]),
];

/// View state kept apart from the rows, per Record (`05y` §6: "the accordion's state, per Record,
/// ... saved, so it survives the card being released and rebuilt").
pub struct ViewStore {
    scope: ScopeId,
    per_record: RefCell<FxHashMap<RecordId, CardState>>,
}

/// A card's view state: (accordion open, filled properties shown).
pub type CardState = (Signal<bool>, Signal<bool>);

impl ViewStore {
    pub fn new(w: &mut World) -> Self {
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        ViewStore { scope, per_record: RefCell::new(FxHashMap::default()) }
    }

    /// (accordion open, filled properties shown) of a Record's card.
    pub fn of(&self, w: &mut World, record: RecordId) -> (Signal<bool>, Signal<bool>) {
        if let Some(s) = self.per_record.borrow().get(&record) {
            return *s;
        }
        let s = w.within(self.scope, |w| (w.signal(false), w.signal(true)));
        self.per_record.borrow_mut().insert(record, s);
        s
    }

    /// The state to save: (Record, open, show filled), for cards whose state differs from the
    /// default.
    pub fn snapshot(&self, w: &World) -> Vec<(RecordId, bool, bool)> {
        let mut v: Vec<(RecordId, bool, bool)> = self.per_record.borrow().iter().filter_map(|(r, (o, f))| {
            let (o, f) = (w.peek(*o).unwrap_or(false), w.peek(*f).unwrap_or(true));
            (o || !f).then_some((*r, o, f))
        }).collect();
        v.sort_unstable_by_key(|x| x.0);
        v
    }

    /// Restores saved state.
    pub fn restore(&self, w: &mut World, saved: &[(RecordId, bool, bool)]) {
        for &(r, o, f) in saved {
            let (so, sf) = self.of(w, r);
            w.set(so, o);
            w.set(sf, f);
        }
    }
}

/// A property row: its name and its value, bound to the cell.
fn property_row(w: &mut World, parent: NodeIdx, name: &'static str, record: RecordId, field: FieldId) {
    let row = w.node(parent, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0), Visual::NONE);
    w.label(row, LayoutStyle::default().w(Sizing::Fixed(90.0)), text(12.0, MUTED), name);
    let v = w.bound_label(row, LayoutStyle::default().w(Sizing::Fill(1.0)), text(12.0, INK), move |w| w.cell(record, field).display());
    w.semantics(v, Semantics { role: Role::Label, name: Some(name.into()), ..Default::default() });
}

/// A slot for one property that shows its row only while `want(filled)` holds: a row in the
/// wrong place takes no space. Rebuilt only when "is it filled" flips, never as the value
/// changes (the row's own label follows the value).
fn property_slot(w: &mut World, parent: NodeIdx, name: &'static str, record: RecordId, field: FieldId, want_filled: bool, show_filled: Signal<bool>) {
    let slot = w.node(parent, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)), Visual::NONE);
    let filled = w.memo(move |w| !matches!(w.cell(record, field), Value::None));
    w.effect(move |w| {
        let f = w.read(filled);
        let shown_filled = w.get(show_filled);
        // A filled property is in the filled section while "Show filled properties" is on, and
        // in the accordion otherwise.
        let here = if want_filled { f && shown_filled } else { !f || !shown_filled };
        if here {
            property_row(w, slot, name, record, field);
        }
    });
}

/// The Record card (`05y` §6 "A Record card has a fixed shape of its own").
pub fn record_card(views: Rc<ViewStore>) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let Some(record) = w.items.get(&item).and_then(|i| i.record) else {
            return;
        };
        record_card_body(w, root, record, &views);
    })
}

/// A Record's body text as a paragraph (a composition's Record part in description mode).
pub fn description(w: &mut World, parent: NodeIdx, record: RecordId) {
    let Some(body) = w.schema.id("body") else {
        return;
    };
    let holder = w.node(parent, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).pad(8.0), Visual::NONE);
    w.semantics(holder, Semantics { role: Role::Group, name: Some("description".into()), ..Default::default() });
    let look = md_look(w);
    // Cut into blocks once per text (C-88): the first 4 KiB, here and now (a card shows the
    // beginning of a body; a long body has its own page, `body_document`), at most
    // `CARD_BLOCKS` blocks. The memo stops at equal blocks, so a change elsewhere in the Record
    // rebuilds nothing.
    let blocks = w.memo(move |w| {
        let t = w.cell(record, body).display();
        let head = cut(&t, markdown::INLINE_PARSE_BYTES);
        let mut b = markdown::parse(head);
        b.truncate(CARD_BLOCKS);
        Arc::<[markdown::Block]>::from(b)
    });
    // A task item's box flips its state in the body, through the body's text session.
    let on_task: markdown::TaskFn = Rc::new(move |w: &mut World, b: &markdown::Block| {
        let src = w.store.peek(record, body).display();
        if let Some((r, s)) = markdown::toggle_task(&src, b) {
            w.edit_text(record, body, r.start, r.len(), s);
        }
    });
    w.effect(move |w| {
        let b = w.read(blocks);
        w.markdown(holder, LayoutStyle::column().w(Sizing::Fill(1.0)), &b, &look, Some(on_task.clone()));
    });
}

/// The most blocks a card shows of a body.
pub const CARD_BLOCKS: usize = 24;

/// The first `max` bytes of `t`, cut at a line break when there is one (else at a character).
fn cut(t: &str, max: usize) -> &str {
    if t.len() <= max {
        return t;
    }
    let mut end = max;
    while !t.is_char_boundary(end) {
        end -= 1;
    }
    match t[..end].rfind('\n') {
        Some(n) if n > 0 => &t[..n],
        _ => &t[..end],
    }
}

/// How a body's Markdown looks in a card.
pub fn md_look(w: &World) -> markdown::MdLook {
    markdown::MdLook {
        body: text(13.0, INK),
        mono: TextStyle { face: w.mono_face, size: 12.0, line_height: 1.35, colour: INK },
        strong: rgba(8, 9, 12, 255),
        emphasis: rgba(70, 76, 92, 255),
        link: ACCENT,
        code: rgba(170, 64, 40, 255),
        muted: MUTED,
        code_fill: rgba(240, 241, 245, 255),
        rule: rgba(214, 217, 224, 255),
    }
}

/// A Record's whole body as a long document (a Record's own page, `05b` §6): cut into blocks on
/// a worker when long, here when short; a measured virtual list of blocks, so only the blocks
/// near the viewport have rows and an edit rebuilds only the blocks it changed.
pub fn body_document(w: &mut World, parent: NodeIdx, l: LayoutStyle, record: RecordId) -> Option<NodeIdx> {
    let body = w.schema.id("body")?;
    let look = md_look(w);
    let blocks: Signal<Arc<[markdown::Block]>> = w.signal(Arc::from([]));
    let job: Rc<std::cell::Cell<Option<lince_content::jobs::JobId>>> = Rc::default();
    w.effect(move |w| {
        let t = w.cell(record, body).display();
        if let Some(j) = job.take() {
            w.cancel_job(j);
        }
        if t.len() <= markdown::INLINE_PARSE_BYTES {
            let b = Arc::<[markdown::Block]>::from(markdown::parse(&t));
            if w.peek(blocks).as_deref() != Some(&*b) {
                w.set(blocks, b);
            }
        } else {
            let j2 = job.clone();
            let id = w.job(move || Arc::<[markdown::Block]>::from(markdown::parse(&t)), move |w: &mut World, b: Arc<[markdown::Block]>| {
                j2.set(None);
                w.set(blocks, b);
            });
            job.set(Some(id));
        }
    });
    let on_task: markdown::TaskFn = Rc::new(move |w: &mut World, b: &markdown::Block| {
        let src = w.store.peek(record, body).display();
        if let Some((r, s)) = markdown::toggle_task(&src, b) {
            w.edit_text(record, body, r.start, r.len(), s);
        }
    });
    Some(w.markdown_list(parent, l, Visual::NONE, blocks, look, Some(on_task)))
}

/// A card's text as a program takes it: its title, then its body after a blank line.
pub fn card_text(w: &World, record: RecordId, head: Option<FieldId>, body: Option<FieldId>) -> String {
    let title = head.map(|f| w.store.peek(record, f).display()).unwrap_or_default();
    let body = body.map(|f| w.store.peek(record, f).display()).unwrap_or_default();
    if body.trim().is_empty() { title.to_string() } else { format!("{title}\n\n{body}") }
}

/// A Record to call (a composition's Record part in call mode): its title and what is not there
/// yet (calls are not on the new core).
pub fn call_placeholder(w: &mut World, parent: NodeIdx, record: RecordId) {
    let frame = w.node(parent, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).pad(8.0).gap(4.0), card_visual());
    let head = w.schema.id("head");
    let t = w.bound_label(frame, LayoutStyle::default().w(Sizing::Fill(1.0)), text(14.0, INK), move |w| head.map_or_else(|| Arc::from(""), |f| w.cell(record, f).display()));
    w.semantics(t, Semantics { role: Role::Label, name: Some("title".into()), ..Default::default() });
    w.label(frame, LayoutStyle::default(), text(12.0, MUTED), "Calls are not available here yet");
}

/// The Record card's shape under `root`, for `record`: what [`record_card`] builds, and what a
/// composition's Record part shows once its reference resolves.
pub fn record_card_body(w: &mut World, root: NodeIdx, record: RecordId, views: &Rc<ViewStore>) {
    {
        let (open, show_filled) = views.of(w, record);
        let frame = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit).pad(12.0).gap(6.0), card_visual());
        // Title, with an accent border on its left.
        let title_row = w.node(frame, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0), Visual::NONE);
        w.node(title_row, NodeKind::Box, LayoutStyle::default().fixed(4.0, 22.0), Visual { fill: ACCENT, radius: 2.0, ..Visual::NONE });
        let head = w.schema.id("head");
        let t = w.bound_label(title_row, LayoutStyle::default().w(Sizing::Fill(1.0)), text(16.0, INK), move |w| head.map_or_else(|| Arc::from(""), |f| w.cell(record, f).display()));
        w.semantics(t, Semantics { role: Role::Label, name: Some("title".into()), ..Default::default() });
        // The title drags the card out into programs as its text (stage DS-43).
        let body = w.schema.id("body");
        w.drag_out(t, Rc::new(move |w: &mut World, _| Some(lince_content::drag::DragOffer::text(&card_text(w, record, head, body)))), None);
        // Identity and assertions: wrapping rows.
        let (slug, kind, asserts) = (w.schema.id("slug"), w.schema.id("kind"), w.schema.id("assertions"));
        w.bound_label(frame, LayoutStyle::default().w(Sizing::Fill(1.0)), text(12.0, MUTED), move |w| {
            let s = slug.map(|f| w.cell(record, f).display()).unwrap_or_default();
            let k = kind.map(|f| w.cell(record, f).display()).unwrap_or_default();
            format!("{s} · {k} · #{record}").into()
        });
        // The assertions: the assertion editor where the Program installed it (Boards' editor,
        // `lince_tool_hosts::AssertionEditor`, P-74), else their text.
        match w.ext::<lince_tool_hosts::AssertionEditor>() {
            Some(editor) => {
                let slot = w.node(frame, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)), Visual::NONE);
                (editor.0)(w, slot, record, true);
            }
            None => {
                w.bound_label(frame, LayoutStyle::default().w(Sizing::Fill(1.0)), text(12.0, MUTED), move |w| asserts.map(|f| w.cell(record, f).display()).unwrap_or_default());
            }
        }
        // Filled properties.
        let filled = w.node(frame, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0), Visual::NONE);
        for (_, props) in GROUPS {
            for &p in props {
                if let Some(f) = w.schema.id(p) {
                    property_slot(w, filled, p, record, f, true, show_filled);
                }
            }
        }
        // Toolbar.
        let bar = w.node(frame, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(12.0), Visual::NONE);
        for (label, sig) in [("Show or hide properties", open), ("Show filled properties", show_filled)] {
            let b = w.label(bar, LayoutStyle::default().pad(3.0), text(12.0, ACCENT), label);
            w.on_click(b, Action::Fn(Rc::new(move |w: &mut World, _| {
                let v = w.peek(sig).unwrap_or(false);
                w.set(sig, !v);
            })));
            w.semantics(b, Semantics { role: Role::Button, name: Some(label.into()), ..Default::default() });
        }
        // The accordion: the unfilled properties, in four groups, while open.
        let acc = w.node(frame, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
        w.effect(move |w| {
            if !w.get(open) {
                return;
            }
            for (group, props) in GROUPS {
                let g = w.node(acc, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0), Visual::NONE);
                let h = w.label(g, LayoutStyle::default(), text(12.0, INK), group);
                w.semantics(h, Semantics { role: Role::Label, name: Some(group.into()), ..Default::default() });
                for &p in props {
                    if let Some(f) = w.schema.id(p) {
                        property_slot(w, g, p, record, f, false, show_filled);
                    }
                }
            }
        });
        let _ = FieldBinding::Local;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Program's relation card (`card_for(["head", "quantity", "kind"], [280, 112])`): three
    /// clipped lines of 80 / 3 px in a 280 px card are 280 × 112.
    #[test]
    fn a_card_knows_its_natural_size_without_its_data() {
        let line = 80.0 / 3.0;
        let def = CardDef { width: 280.0, properties: ["head", "quantity", "kind"].iter().map(|f| Property { size: [256.0, line], fit: Fit::Clip, ..Property::text(f) }).collect(), delete: false };
        let [w, h] = natural_size(&def, false);
        assert_eq!(w, 280.0);
        assert!((h - 112.0).abs() < 1e-3, "{h}");
        // The delete label adds its line and a gap, when it is built.
        let del = CardDef { delete: true, ..def };
        assert!((natural_size(&del, true)[1] - (112.0 + 13.0 * 1.3 + 4.0)).abs() < 1e-3);
        assert!((natural_size(&del, false)[1] - 112.0).abs() < 1e-3);
    }
}
