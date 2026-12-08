//! The Protein Area's own controls: one section another component's view hosts (the Area's settings
//! window, the edit panel's Areas tab), built under a parent for one Area.
//!
//! - **Its data**: the Area's live definition and status ([`Areas`]); the first Record of its
//!   result, for the preview of a presentation.
//! - **Its view state**: the message under the controls, the presentation being previewed, the
//!   control the keyboard returns to once the section is built again.
//! - **Its rows**: for an Area with no Protein, "Make this a Protein Area"; else the status,
//!   "Stop Protein" / "Start Protein", the data source, the match-only filter, the listener, the
//!   arrows, the date order, then the row template — "Record Castle", "Record effects", the
//!   card's width, the columns and the gap, each property with its shape, its mode, its place,
//!   its width, height and wrapping, "Add property", the delete button — and "Change
//!   presentation": "Present as" with its preview, "Apply presentation", "Undo presentation".
//! - **Its handlers**: each button and each number entered changes the definition at once
//!   ([`Areas::edit`]); the Area's cards are placed again for it.
//! - **Its bindings to the outside**: [`super::MADE`] and [`super::REMOVED`] tell the Program an
//!   Area was made a Protein Area in place, or stopped being one.
//!
//! The section is built again whenever the definition changes; the keyboard stays on the
//! control that changed it.

use super::{Areas, COLUMNS, GAP, Presentation, ProteinDef, SIDE, View, WIDTH};
use crate::card::{self, Fit, Mode, Property, Show};
use crate::look;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Action, Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{FieldBinding, World};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub const HEADING: &str = "Protein";
pub const MATCH_HEADING: &str = "Match for attraction and sorting";
pub const MAKE: &str = "Make this a Protein Area";
pub const REMOVE: &str = "Remove Protein spawning from this Area";
pub const STOP: &str = "Stop Protein";
pub const START: &str = "Start Protein";
pub const USE_FILTER: &str = "Use a Protein filter for existing Sands";
pub const REMOVE_FILTER: &str = "Remove the Protein filter and restore simple matching rules";
pub const FILTER_NOTE: &str = "Matches existing Record Sands for force, sorting, immunity and size. Sorting follows this query's order. Fetches identities only and never spawns Sands.";
pub const SOURCE_NOTE: &str =
    "Data source: Local. Reading another Organ's data is not available yet.";
pub const NO_PROTEIN: &str = "This Area has no Protein.";
pub const NOT_A_NUMBER: &str = "Enter a valid number";
pub const OUT_OF_RANGE: &str = "Size or count is outside the supported range";
pub const TOO_MANY: &str = "A template can have at most 32 properties";
pub const NO_PREVIEW: &str = "No Record in this Protein to preview";
pub const PRESENT_NOTE: &str = "Hiding fields changes their presentation. Their Record data and local edits are kept. Undo restores the previous presentation.";
pub const APPLY: &str = "Apply presentation";
pub const UNDO: &str = "Undo presentation";

const WARNING: u32 = lince_content::theme::colour(lince_content::theme::slot::WARNING);

/// Makes the Area whose item is `area` a Protein Area in place: every Record as cards, until the
/// user configures its Protein. An Area that is one already keeps what it has.
pub fn make(w: &mut World, area: ItemId) {
    if Areas::def(w, area).is_some() {
        return;
    }
    let title = w
        .items
        .get(&area)
        .map(|i| i.title.to_string())
        .unwrap_or_default();
    let sub = w.own_sub();
    Areas::bind(w, area, &ProteinDef::new(&title, super::DEFAULT_QUERY, sub));
    let (name, root) = (w.rt.event_name(super::MADE), w.rt.root());
    w.emit(root, name, Rc::new(area));
    w.report_operation(area, "create a Protein Area");
}

/// Takes the Protein from the Area whose item is `area`: its cards go and its query ends.
pub fn remove(w: &mut World, area: ItemId) {
    if Areas::def(w, area).is_none() {
        return;
    }
    Areas::unbind(w, area);
    let (name, root) = (w.rt.event_name(super::REMOVED), w.rt.root());
    w.emit(root, name, Rc::new(area));
}

/// What one build of the section shares with its controls.
struct Cx {
    area: ItemId,
    message: Signal<Arc<str>>,
    /// The control the keyboard returns to once the section is built again: its place in the
    /// build order.
    refocus: Rc<Cell<Option<u32>>>,
    next: Cell<u32>,
    wanted: Option<u32>,
    found: Cell<Option<NodeIdx>>,
}

impl Cx {
    /// Counts control `n` in the build order; the keyboard returns to it if it is the one
    /// wanted.
    fn control(&self, n: NodeIdx) -> u32 {
        let i = self.next.get();
        self.next.set(i + 1);
        if self.wanted == Some(i) {
            self.found.set(Some(n));
        }
        i
    }

    fn say(&self, w: &mut World, text: &str) {
        if w.peek(self.message).as_deref() != Some(text) {
            w.set(self.message, Arc::from(text));
        }
    }

    /// Changes the Area's definition from control `control`, which keeps the keyboard.
    fn edit(&self, w: &mut World, control: u32, f: impl FnOnce(&mut ProteinDef)) {
        self.say(w, "");
        if Areas::edit(w, self.area, f) {
            self.refocus.set(Some(control));
        }
    }
}

fn column(w: &mut World, parent: NodeIdx, gap: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(gap),
        Visual::NONE,
    )
}

fn row(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.0)).gap(10.0),
        Visual::NONE,
    )
}

fn heading(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle::default(),
        card::text(16.0, look::INK),
        s,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(s.into()),
            ..Default::default()
        },
    );
    n
}

fn caption(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle::default(),
        card::text(13.0, look::INK),
        s,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(s.into()),
            ..Default::default()
        },
    );
    n
}

fn note(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        card::text(12.0, look::MUTED),
        s,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            ..Default::default()
        },
    );
    n
}

fn field_visual() -> Visual {
    look::field_visual()
}

/// A button that is not one of the section's counted controls (built later, by a part that
/// follows its own state).
fn plain_button(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.label(
        parent,
        LayoutStyle::default().pad(3.0),
        card::text(13.0, look::ACCENT),
        label,
    );
    w.on_click(b, Action::Fn(Rc::new(move |w: &mut World, _| f(w))));
    w.rows.handlers.entry(b).or_default().focusable = true;
    w.semantics(
        b,
        Semantics {
            role: Role::Button,
            name: Some(label.into()),
            ..Default::default()
        },
    );
    b
}

/// A button of the section: `label` is what it shows, `name` what it is called (its tooltip
/// when the two differ); `f` gets the build's context and the button's place in it.
fn button(
    w: &mut World,
    parent: NodeIdx,
    cx: &Rc<Cx>,
    label: &str,
    name: &str,
    f: impl Fn(&mut World, &Rc<Cx>, u32) + 'static,
) -> NodeIdx {
    let b = w.label(
        parent,
        LayoutStyle::default().pad(3.0),
        card::text(13.0, look::ACCENT),
        label,
    );
    let i = cx.control(b);
    let c = cx.clone();
    w.on_click(b, Action::Fn(Rc::new(move |w: &mut World, _| f(w, &c, i))));
    let handlers = w.rows.handlers.entry(b).or_default();
    handlers.focusable = true;
    if label != name {
        handlers.tooltip = Some(name.into());
        let item = w.rows.item[b as usize];
        w.hit_dirty.insert(item);
    }
    w.semantics(
        b,
        Semantics {
            role: Role::Button,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    b
}

/// A button whose press changes the Area's definition.
fn set_button(
    w: &mut World,
    parent: NodeIdx,
    cx: &Rc<Cx>,
    label: &str,
    name: &str,
    f: impl Fn(&mut ProteinDef) + 'static,
) -> NodeIdx {
    button(w, parent, cx, label, name, move |w, c, i| c.edit(w, i, &f))
}

/// A number as its field shows it: whole numbers without a fraction.
fn shown(v: f32) -> String {
    if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v}")
    }
}

/// A captioned number field named `name`: Enter sets the number when it is one within `range`,
/// else says why not and changes nothing.
#[expect(clippy::too_many_arguments, reason = "the parts of one number control")]
fn number(
    w: &mut World,
    parent: NodeIdx,
    cx: &Rc<Cx>,
    caption_text: &str,
    name: &str,
    value: f32,
    range: (f32, f32),
    set: impl Fn(&mut ProteinDef, f32) + 'static,
) -> NodeIdx {
    let r = row(w, parent);
    w.label(
        r,
        LayoutStyle::default().w(Sizing::Fixed(120.0)),
        card::text(12.0, look::MUTED),
        caption_text,
    );
    let f = w.field(
        r,
        LayoutStyle::default().w(Sizing::Fixed(96.0)).pad(3.0),
        field_visual(),
        card::text(13.0, look::INK),
        FieldBinding::Local,
        false,
    );
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    w.set_field_text(f, &shown(value));
    let i = cx.control(f);
    let c = cx.clone();
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = 12;
        fs.on_submit = Some(Action::Fn(Rc::new(move |w: &mut World, _| {
            let text = w
                .field_text(f)
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            let Ok(v) = text.parse::<f32>() else {
                c.say(w, NOT_A_NUMBER);
                return;
            };
            if !v.is_finite() || v < range.0 || v > range.1 {
                c.say(w, OUT_OF_RANGE);
                return;
            }
            c.edit(w, i, |d| set(d, v));
        })));
    }
    f
}

/// The Protein controls of the Area whose item is `area`, under `parent`. `drawn`: the Area is
/// one the user drew, so it can be made a Protein Area in place and stop being one.
pub fn section(w: &mut World, parent: NodeIdx, area: ItemId, drawn: bool) {
    let col = column(w, parent, 4.0);
    w.semantics(
        col,
        Semantics {
            role: Role::Group,
            name: Some(HEADING.into()),
            ..Default::default()
        },
    );
    let message = w.signal(Arc::<str>::from(""));
    let refocus: Rc<Cell<Option<u32>>> = Rc::default();
    let changes = Areas::changes(w);
    w.effect(move |w| {
        let _ = w.get(changes);
        let def = Areas::def(w, area).map(|s| w.get(s));
        w.untrack(|w| {
            let Some(def) = def else {
                unbound(w, col, area, drawn);
                return;
            };
            let cx = Rc::new(Cx {
                area,
                message,
                refocus: refocus.clone(),
                next: Cell::new(0),
                wanted: refocus.take(),
                found: Cell::new(None),
            });
            bound(w, col, &cx, &def, drawn);
            if let Some(n) = cx.found.get() {
                w.set_focus(Some(n));
            }
        });
    });
}

/// An Area with no Protein: "Make this a Protein Area" for one the user drew.
fn unbound(w: &mut World, col: NodeIdx, area: ItemId, drawn: bool) {
    heading(w, col, HEADING);
    if drawn {
        plain_button(w, col, MAKE, move |w| make(w, area));
    } else {
        note(w, col, NO_PROTEIN);
    }
}

fn wraps(f: Fit) -> bool {
    !matches!(f, Fit::ScrollRight | Fit::GrowRight)
}

fn fit_label(f: Fit) -> &'static str {
    match f {
        Fit::Clip => "Clip",
        Fit::ScrollDown => "Scroll down",
        Fit::ScrollRight => "Scroll right",
        Fit::GrowDown => "Grow down",
        Fit::GrowRight => "Grow right",
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// An Area with a Protein: its controls for definition `def`.
fn bound(w: &mut World, col: NodeIdx, cx: &Rc<Cx>, def: &ProteinDef, drawn: bool) {
    let area = cx.area;
    let matching = def.view == View::MatchOnly;
    heading(w, col, if matching { MATCH_HEADING } else { HEADING });
    let status = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        card::text(12.0, look::MUTED),
        move |w| Areas::status(w, area),
    );
    w.semantics(
        status,
        Semantics {
            role: Role::Label,
            name: Some("Protein status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let running = row(w, col);
    let word = if def.enabled { STOP } else { START };
    set_button(w, running, cx, word, word, |d| d.enabled = !d.enabled);
    if drawn {
        button(w, running, cx, REMOVE, REMOVE, move |w, _, _| {
            remove(w, area)
        });
    }
    note(w, col, SOURCE_NOTE);
    let word = if matching { REMOVE_FILTER } else { USE_FILTER };
    set_button(w, col, cx, word, word, |d| {
        d.view = if d.view == View::MatchOnly {
            View::Cards
        } else {
            View::MatchOnly
        }
    });
    if matching {
        note(w, col, FILTER_NOTE);
        message_line(w, col, cx);
        return;
    }
    set_button(
        w,
        col,
        cx,
        &format!(
            "Record selected listener: {}",
            on_off(def.listen_record_selection)
        ),
        "Record selected listener",
        |d| d.listen_record_selection = !d.listen_record_selection,
    );
    if def.view != View::Relation {
        set_button(
            w,
            col,
            cx,
            &format!("Assertion arrows: {}", on_off(def.arrows)),
            "Assertion arrows",
            |d| d.arrows = !d.arrows,
        );
    }
    caption(w, col, "End date order");
    set_button(
        w,
        col,
        cx,
        if def.closest_date {
            "Nearest to today first; click to use query order"
        } else {
            "Query order; click to put dates nearest to today first"
        },
        "End date order",
        |d| d.closest_date = !d.closest_date,
    );

    heading(w, col, "Row template");
    set_button(
        w,
        col,
        cx,
        &format!("Record Castle: {}", on_off(def.record_cards)),
        "Record Castle",
        |d| d.record_cards = !d.record_cards,
    );
    if def.record_cards {
        set_button(
            w,
            col,
            cx,
            if def.effects {
                "Record effects: On"
            } else {
                "Record effects: Off"
            },
            "Record effects",
            |d| d.effects = !d.effects,
        );
    }
    number(
        w,
        col,
        cx,
        "Width",
        "Card width",
        def.card.width,
        WIDTH,
        |d, v| d.card.width = v,
    );
    number(
        w,
        col,
        cx,
        "Columns",
        "Columns",
        f32::from(def.columns),
        COLUMNS,
        |d, v| d.columns = v as u16,
    );
    number(w, col, cx, "Gap", "Gap", def.gap, GAP, |d, v| d.gap = v);
    if !def.record_cards {
        properties(w, col, cx, def);
    }
    set_button(
        w,
        col,
        cx,
        &format!("Delete button: {}", on_off(def.card.delete)),
        "Include a delete Record button in every row Castle",
        |d| d.card.delete = !d.card.delete,
    );
    presentation(w, col, cx);
    message_line(w, col, cx);
}

/// The message under the controls: why a number was not taken, why a property was not added.
fn message_line(w: &mut World, col: NodeIdx, cx: &Rc<Cx>) {
    let message = cx.message;
    let line = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        card::text(12.0, WARNING),
        move |w| w.get(message),
    );
    w.semantics(
        line,
        Semantics {
            role: Role::Label,
            name: Some("Protein message".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
}

/// The template's properties, each with its controls, and "Add property".
fn properties(w: &mut World, col: NodeIdx, cx: &Rc<Cx>, def: &ProteinDef) {
    for (i, p) in def.card.properties.iter().enumerate() {
        let field = p.field.clone();
        let holder = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).pad(6.0).gap(2.0),
            Visual {
                border: look::EDGE,
                border_colour: look::BORDER,
                ..Visual::NONE
            },
        );
        w.semantics(
            holder,
            Semantics {
                role: Role::Group,
                name: Some(format!("Property {field}").into()),
                ..Default::default()
            },
        );
        caption(w, holder, &field);
        let switches = row(w, holder);
        set_button(
            w,
            switches,
            cx,
            look::tr_text(if p.show == Show::Square {
                "Square"
            } else {
                "Text"
            }),
            &format!("Switch between Square and text: {field}"),
            move |d| {
                if let Some(p) = d.card.properties.get_mut(i) {
                    p.show = if p.show == Show::Square {
                        Show::Text
                    } else {
                        Show::Square
                    };
                }
            },
        );
        set_button(
            w,
            switches,
            cx,
            look::tr_text(if p.mode == Mode::Edit {
                "Edit"
            } else {
                "Display"
            }),
            &format!("Switch between display and editing the Record property: {field}"),
            move |d| {
                if let Some(p) = d.card.properties.get_mut(i) {
                    p.mode = if p.mode == Mode::Edit {
                        Mode::Display
                    } else {
                        Mode::Edit
                    };
                }
            },
        );
        set_button(
            w,
            switches,
            cx,
            look::tr(look::Tr::Up),
            &format!("Move property up: {field}"),
            move |d| {
                if i > 0 && i < d.card.properties.len() {
                    d.card.properties.swap(i - 1, i);
                }
            },
        );
        set_button(
            w,
            switches,
            cx,
            "Down",
            &format!("Move property down: {field}"),
            move |d| {
                if i + 1 < d.card.properties.len() {
                    d.card.properties.swap(i, i + 1);
                }
            },
        );
        set_button(
            w,
            switches,
            cx,
            look::tr(look::Tr::Remove),
            &format!("Remove this property from the template: {field}"),
            move |d| {
                if d.card.properties.len() > 1 && i < d.card.properties.len() {
                    d.card.properties.remove(i);
                }
            },
        );
        number(
            w,
            holder,
            cx,
            "Field width",
            &format!("Field width: {field}"),
            p.size[0],
            SIDE,
            move |d, v| {
                if let Some(p) = d.card.properties.get_mut(i) {
                    p.size[0] = v;
                }
            },
        );
        number(
            w,
            holder,
            cx,
            "Field height",
            &format!("Field height: {field}"),
            p.size[1],
            SIDE,
            move |d, v| {
                if let Some(p) = d.card.properties.get_mut(i) {
                    p.size[1] = v;
                }
            },
        );
        let fitting = row(w, holder);
        set_button(
            w,
            fitting,
            cx,
            &format!("Wrap text: {}", on_off(wraps(p.fit))),
            &format!("Wrap text: {field}"),
            move |d| {
                if let Some(p) = d.card.properties.get_mut(i) {
                    p.fit = match p.fit {
                        Fit::ScrollRight => Fit::ScrollDown,
                        Fit::GrowRight => Fit::GrowDown,
                        Fit::GrowDown => Fit::GrowRight,
                        Fit::Clip | Fit::ScrollDown => Fit::ScrollRight,
                    };
                }
            },
        );
        set_button(
            w,
            fitting,
            cx,
            fit_label(p.fit),
            &format!("Cycle clipping, scrolling and growing: {field}"),
            move |d| {
                if let Some(p) = d.card.properties.get_mut(i) {
                    p.fit = match p.fit {
                        Fit::Clip => Fit::ScrollDown,
                        Fit::ScrollDown => Fit::ScrollRight,
                        Fit::ScrollRight => Fit::GrowDown,
                        Fit::GrowDown => Fit::GrowRight,
                        Fit::GrowRight => Fit::Clip,
                    };
                }
            },
        );
    }
    caption(w, col, "Add property");
    let adding = row(w, col);
    let input = w.field(
        adding,
        LayoutStyle::default().w(Sizing::Fixed(180.0)).pad(3.0),
        field_visual(),
        card::text(13.0, look::INK),
        FieldBinding::Local,
        false,
    );
    w.semantics(
        input,
        Semantics {
            role: Role::TextInput,
            name: Some("Property to add".into()),
            ..Default::default()
        },
    );
    let at = cx.control(input);
    #[expect(
        clippy::type_complexity,
        reason = "a host's callback, spelled where it is installed"
    )]
    let add: Rc<dyn Fn(&mut World, &Rc<Cx>, u32)> =
        Rc::new(move |w: &mut World, c: &Rc<Cx>, control: u32| {
            let name = w
                .field_text(input)
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if name.is_empty() {
                c.say(w, "Name a property the Protein returns");
                return;
            }
            if w.schema.id(&name).is_none() {
                c.say(w, &format!("Unknown property: {name}"));
                return;
            }
            let now = Areas::def(w, c.area).and_then(|s| w.peek(s));
            if now.as_ref().is_some_and(|d| d.card.properties.len() >= 32) {
                c.say(w, TOO_MANY);
                return;
            }
            if now
                .as_ref()
                .is_some_and(|d| d.card.properties.iter().any(|p| *p.field == *name))
            {
                c.say(w, &format!("The template already shows {name}"));
                return;
            }
            c.edit(w, control, |d| {
                d.card.properties.push(Property::text(&name))
            });
        });
    let (c, on_enter) = (cx.clone(), add.clone());
    if let Some(fs) = w.fields.get_mut(&input) {
        fs.field.max_chars = 64;
        fs.on_submit = Some(Action::Fn(Rc::new(move |w: &mut World, _| {
            on_enter(w, &c, at)
        })));
    }
    button(
        w,
        adding,
        cx,
        "Add property",
        "Add a property returned by the Protein",
        move |w, c, i| add(w, c, i),
    );
}

/// A card of presentation `p` for `record`, as the Area would show it.
fn preview_card(w: &mut World, parent: NodeIdx, record: u64, p: &Presentation) {
    let holder = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).clip(),
        Visual::NONE,
    );
    w.semantics(
        holder,
        Semantics {
            role: Role::Group,
            name: Some("Preview".into()),
            ..Default::default()
        },
    );
    let views = if p.record_cards {
        Areas::of(w).views.borrow().clone()
    } else {
        None
    };
    match views {
        Some(views) => {
            card::record_card_body(w, holder, record, &views);
        }
        None => {
            let template = card::compile(w, &p.card, None);
            w.instantiate(template, holder, record);
        }
    }
}

/// "Change presentation": the presentations offered, the preview of the one chosen with "Apply
/// presentation" and "Cancel", and "Undo presentation" while there is one to go back to.
fn presentation(w: &mut World, col: NodeIdx, cx: &Rc<Cx>) {
    let area = cx.area;
    heading(w, col, "Change presentation");
    caption(w, col, "Present as");
    let chosen = w.signal(None::<usize>);
    let offered = column(w, col, 0.0);
    for (i, p) in super::presets().iter().enumerate() {
        button(
            w,
            offered,
            cx,
            &p.name,
            &format!("Present as {}", p.name),
            move |w, _, _| w.set(chosen, Some(i)),
        );
    }
    let preview = column(w, col, 4.0);
    w.effect(move |w| {
        let Some(i) = w.get(chosen) else { return };
        let keys = Areas::sub(w, area).map(|s| (s, w.sub_keys(s)));
        let first =
            keys.and_then(|(s, keys)| keys.first().map(|k| w.sub_record(s, *k).unwrap_or(*k)));
        w.untrack(|w| {
            let Some(p) = super::presets().into_iter().nth(i) else {
                return;
            };
            caption(w, preview, "Preview");
            match first {
                Some(record) => preview_card(w, preview, record, &p),
                None => {
                    note(w, preview, NO_PREVIEW);
                }
            }
            note(w, preview, PRESENT_NOTE);
            let actions = row(w, preview);
            plain_button(w, actions, look::tr(look::Tr::Cancel), move |w| {
                w.set(chosen, None)
            });
            plain_button(w, actions, APPLY, move |w| {
                if !Areas::present(w, area, &p) {
                    w.set(chosen, None);
                }
            });
        });
    });
    let undo = column(w, col, 0.0);
    w.effect(move |w| {
        if Areas::undoable(w, area) == 0 {
            return;
        }
        w.untrack(|w| {
            plain_button(w, undo, UNDO, move |w| {
                Areas::undo_presentation(w, area);
            });
        });
    });
}
