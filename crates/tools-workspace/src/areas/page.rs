//! The Areas tab of the edit panel (parity AR50–AR89): taking a drawing tool or adding an Area
//! at the view's centre, the Areas of the workspace, and the chosen Area's settings — its name,
//! whether it is on, its shape, its reach and depth, the force with its target, the filter of
//! the Records the force moves, sorting, immunity and the size multiplier — with the relation
//! colour rules another tool builds for it (`lince_tool_hosts::RelationRules`).
//!
//! The Area shown is the one selected on the canvas, else the one chosen in the list. A field
//! follows the Area while it changes elsewhere (its target dragged on the canvas); a value that
//! is not accepted stays in its field, marked, and nothing is changed.

use super::{Areas, Entry, NewArea, Outline, Pull, Reach, Sorting, Spec, Tool, IMMUNITIES};
use lince_content::reactive::RtExt;
use lince_content::rows::{Live, NodeIdx, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::text::keys::keysym;
use lince_content::vocab::{command, ItemId};
use lince_content::world::World;
use crate::accordion::accordion;
use lince_controls::dropdown;
use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, BODY, DANGER, INK, MUTED, SMALL};
use std::rc::Rc;
use std::sync::Arc;

/// What the page says with no Area in the workspace.
pub const NONE_YET: &str = "No Areas in this workspace yet. Take a tool and drag on the canvas, or add one at the centre of the view.";
/// What it says while a drawing tool is in hand.
pub const DRAWING: &str = "Drag on the canvas to draw the Area. Escape puts the tool down.";
/// The "Cancel drawing" button (the old tab's, a Close icon button), and the size of the tab's
/// section headings ("Create Area", the old 18 px).
pub const CANCEL_DRAWING: &str = "Cancel drawing";
pub const SECTION: f32 = 18.0;

/// A drawing tool's name in the "Drawing tool" dropdown (the old tab's).
pub fn tool_name(t: Tool) -> &'static str {
    match t {
        Tool::Square => "Square",
        Tool::Circle => "Circle",
        Tool::Drawn => "Free outline",
    }
}

/// What a field says of a value it did not take.
pub const NOT_SAVED: &str = "Not saved. Enter a number within the range.";
pub const PLACE_TARGET: &str = "Place target on the canvas";
pub const TARGET_DONE: &str = "Done placing the target";
pub const RESET_TARGET: &str = "Reset target to the centre";
pub const RESET_SCALE: &str = "Reset size multiplier to 1";
pub const RESET_DEPTH: &str = "Depth follows the smaller side";
/// The filter [`EVERY_RECORD_LABEL`] sets: every Record, in the store's order.
pub const EVERY_RECORD: &str = r#"{"source":"record","limit":null}"#;
pub const EVERY_RECORD_LABEL: &str = "Move every Record";
pub const NO_FILTER_LABEL: &str = "No filter";
/// The colour picker of the Area's background and opacity.
pub const BACKGROUND: &str = "Area background";
pub const THEME_BACKGROUND: &str = "Use the theme's color";
/// Where the picker starts for an Area with no colour of its own.
/// The old Area's default colour (128, 102, 217) at opacity 0.5.
pub const DEFAULT_BACKGROUND: [u8; 4] = [128, 102, 217, 128];
/// The hole's toggle (AR86): "Hole to workspace below: On" or "… Off".
pub const HOLE: &str = "Hole to workspace below";
pub const HOLE_OFF_AREA: &str = "The Area is off: its hole is closed.";
pub const HOLE_TOO_THIN: &str = "This outline is too thin for a hole.";
pub const HOLE_NOTHING_BELOW: &str = "No workspace below: the hole shows nothing.";

/// The Area the page shows in Stage workspace `workspace`: the first selected one, else the
/// chosen one, else none. Tracked.
pub fn subject(w: &mut World, areas: &Areas, workspace: u8) -> Option<ItemId> {
    w.get(areas.generation);
    let here = |i: ItemId| areas.entry(i).is_some_and(|e| e.workspace == workspace);
    let selected = w.with(areas.selection, |s| s.iter().copied().find(|i| here(*i)));
    selected.or_else(|| w.get(areas.chosen).filter(|i| here(*i)))
}

/// Builds the page under `page`, for the panel of Stage workspace `workspace`.
pub fn page(w: &mut World, page: NodeIdx, workspace: u8) {
    let areas = Areas::of(w);
    // The old tab: the collapsible "Create Area" — "Add square" and "Add circle" as icon
    // buttons, the "Drawing tool" dropdown and, while a tool is in hand, "Cancel drawing" — then
    // the "Selected Area" dropdown and the chosen Area's settings in collapsible sections.
    let a = areas.clone();
    accordion(w, page, "areas.create", "Create Area", move |w, body| create(w, body, &a));
    let a = areas.clone();
    look::status(w, page, "Areas status", move |w| w.get(a.notice));
    // The Areas of this workspace, by name.
    let (a, a2, a3) = (areas.clone(), areas.clone(), areas.clone());
    dropdown::dropdown(
        w,
        page,
        dropdown::DropdownDef { name: "Selected Area", placeholder: "Choose an Area" },
        move |w| {
            w.get(a.generation);
            a.in_workspace(workspace).iter().map(|e| w.with(e.spec, |s| s.name.clone())).collect()
        },
        move |w| {
            w.get(a2.generation);
            let chosen = subject(w, &a2, workspace)?;
            a2.in_workspace(workspace).iter().position(|e| e.item == chosen)
        },
        move |w, i| {
            let item = a3.in_workspace(workspace).get(i).map(|e| e.item);
            if let Some(item) = item {
                w.set(a3.chosen, Some(item));
            }
        },
    );
    // The shown Area's settings: built when another Area becomes the subject.
    let editor = look::column(w, page, 8.0);
    let (a, a2) = (areas.clone(), areas.clone());
    look::keyed(w, editor, move |w| subject(w, &a, workspace).into_iter().collect::<Vec<ItemId>>(), move |w, parent, item| settings(w, parent, &a2, *item));
}

/// The body of "Create Area": the two adding buttons, the drawing tool, "Cancel drawing".
fn create(w: &mut World, page: NodeIdx, areas: &Rc<Areas>) {
    let adds = look::row(w, page, 8.0);
    for (name, outline, glyph, kind) in [("Add square", Outline::Square, Icon::Square, "Square"), ("Add circle", Outline::Circle, Icon::Circle, "Circle")] {
        let a = areas.clone();
        icon::icon_button(w, adds, glyph, name, move |w| {
            // Named as the old ones were: "Square area 1", "Circle area 2", by how many there are.
            let spec = Spec { name: Arc::from(format!("{kind} area {}", a.count() + 1)), ..Spec::new(outline.clone()) };
            a.create(w, NewArea { spec, at: [0.0, 0.0], size: [super::NEW_SIDE, super::NEW_SIDE] });
        });
    }
    let (a1, a2) = (areas.clone(), areas.clone());
    let tool_menu = dropdown::dropdown(
        w,
        page,
        dropdown::DropdownDef { name: "Drawing tool", placeholder: "Choose drawing tool" },
        |_| Tool::ALL.iter().map(|t| Arc::from(tool_name(*t))).collect(),
        move |w| w.get(a1.tool).and_then(|t| Tool::ALL.iter().position(|x| *x == t)),
        move |w, i| {
            w.set(a2.tool, Tool::ALL.get(i).copied());
            w.set(a2.targeting, None);
            w.set(a2.notice, Arc::from(DRAWING));
        },
    );
    // Escape on the dropdown puts the tool down.
    let a3 = areas.clone();
    look::on_key(w, tool_menu, move |w, _n, ks, _repeat| {
        if ks == keysym::ESCAPE && w.peek(a3.tool).flatten().is_some() {
            w.set(a3.tool, None);
            w.set(a3.notice, Arc::from(""));
            return true;
        }
        false
    });
    let cancel_row = look::row(w, page, 8.0);
    let a4 = areas.clone();
    w.effect(move |w| {
        if w.get(a4.tool).is_none() {
            return;
        }
        let a = a4.clone();
        w.untrack(|w| {
            icon::icon_button(w, cancel_row, Icon::Close, CANCEL_DRAWING, move |w| {
                w.set(a.tool, None);
                w.set(a.notice, Arc::from(""));
            });
        });
    });
}

/// A line that says why a field's text was not taken, empty otherwise.
fn error_line(w: &mut World, parent: NodeIdx, name: &str) -> lince_content::reactive::Signal<Arc<str>> {
    let err = w.signal(Arc::<str>::from(""));
    let e = w.bound_label(parent, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(SMALL, DANGER), move |w| w.get(err));
    w.semantics(e, Semantics { role: Role::Label, name: Some(format!("{name} error").into()), live: Some(Live::Polite), ..Default::default() });
    err
}

/// A field over one value of the Area: applied on Enter; a text that is not taken stays, with
/// [`NOT_SAVED`] (or `refusal`) under it; Escape puts the Area's value back; the field follows
/// the value when it changes elsewhere.
fn value_field(w: &mut World, parent: NodeIdx, areas: &Rc<Areas>, e: &Entry, name: &'static str, refusal: &'static str, max_chars: usize, read: fn(&Spec) -> String, write: fn(&mut Spec, &str) -> bool) -> NodeIdx {
    look::label(w, parent, SMALL, MUTED, name);
    let start = w.peek(e.spec).map(|s| read(&s)).unwrap_or_default();
    let f = look::input(w, parent, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0), name, &start, max_chars);
    let err = error_line(w, parent, name);
    let (a, item) = (areas.clone(), e.item);
    look::on_submit(w, f, move |w| {
        let text = look::field_text(w, f);
        let mut taken = false;
        let valid = a.edit(w, item, |s| taken = write(s, &text));
        w.set(err, Arc::from(if taken && valid { "" } else { refusal }));
    });
    let spec = e.spec;
    look::on_key(w, f, move |w, n, ks, _repeat| {
        if ks == keysym::ESCAPE {
            let v = w.peek(spec).map(|s| read(&s)).unwrap_or_default();
            w.set_field_text(n, &v);
            w.set(err, Arc::from(""));
            return true;
        }
        false
    });
    let mut shown = start;
    w.effect(move |w| {
        let v = w.with(spec, read);
        if v != shown {
            shown = v.clone();
            w.untrack(|w| w.set_field_text(f, &v));
            w.set(err, Arc::from(""));
        }
    });
    f
}

/// A toggle over the Area: its caption from the spec, a press applying `flip`.
fn flag(w: &mut World, parent: NodeIdx, areas: &Rc<Areas>, e: &Entry, caption: fn(&Spec) -> String, flip: fn(&mut Spec)) -> NodeIdx {
    let (a, item, spec) = (areas.clone(), e.item, e.spec);
    look::toggle(w, parent, move |w| w.with(spec, caption).into(), move |w| {
        a.edit(w, item, flip);
    })
}

/// A dropdown over one choice of the Area, kept in step with it both ways.
fn choice(w: &mut World, parent: NodeIdx, areas: &Rc<Areas>, e: &Entry, name: &'static str, options: &[&str], read: fn(&Spec) -> usize, write: fn(&mut Spec, usize)) {
    look::label(w, parent, SMALL, MUTED, name);
    let spec = e.spec;
    let start = w.peek(spec).map_or(0, |s| read(&s));
    let value = w.signal(start);
    lince_controls::dropdown::select(w, parent, name, options.iter().map(|o| Arc::<str>::from(*o)).collect(), value);
    w.effect(move |w| {
        let v = w.with(spec, read);
        w.set(value, v);
    });
    let (a, item) = (areas.clone(), e.item);
    w.effect(move |w| {
        let v = w.get(value);
        w.untrack(|w| {
            if w.peek(spec).is_some_and(|s| read(&s) != v) {
                a.edit(w, item, |s| write(s, v));
            }
        });
    });
}

/// The Area's background (AR87): the colour picker with its opacity, kept in step with the Area
/// both ways, and the way back to the theme's colour. The picker starts at
/// [`DEFAULT_BACKGROUND`] for an Area with none: only a change of it sets the Area's.
fn background(w: &mut World, parent: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let (spec, item) = (e.spec, e.item);
    let start = w.peek(spec).and_then(|s| s.background).unwrap_or(DEFAULT_BACKGROUND);
    let value = w.signal(start);
    lince_controls::colour::colour_picker(w, parent, BACKGROUND, value, true);
    // The Area's colour set elsewhere shows in the picker; with none, the picker's start.
    w.effect(move |w| {
        let c = w.with(spec, |s| s.background).unwrap_or(DEFAULT_BACKGROUND);
        w.set(value, c);
    });
    let a = areas.clone();
    w.effect(move |w| {
        let c = w.get(value);
        w.untrack(|w| {
            let now = w.peek(spec).and_then(|s| s.background);
            if now != Some(c) && (now.is_some() || c != DEFAULT_BACKGROUND) {
                a.edit(w, item, |s| s.background = Some(c));
            }
        });
    });
    let a = areas.clone();
    look::button(w, parent, THEME_BACKGROUND, move |w| {
        a.edit(w, item, |s| s.background = None);
    });
}

fn pull_of(s: &Spec) -> Pull {
    s.pull.unwrap_or(Pull { repel: false, newtonian: false, strength: 0.0 })
}

/// Sets the force, a strength of zero turning it off (its direction and law are then the
/// defaults again: there is nothing to keep them on).
fn set_pull(s: &mut Spec, p: Pull) {
    s.pull = (p.strength > 0.0).then_some(p);
}

fn number_into(text: &str, range: &std::ops::RangeInclusive<f32>, set: impl FnOnce(f32)) -> bool {
    match super::parse(text, range) {
        Some(v) => {
            set(v);
            true
        }
        None => false,
    }
}

/// A sub-heading inside a section ("Force", "Reach"), the old 18 px.
fn subheading(w: &mut World, parent: NodeIdx, s: &str) {
    look::label(w, parent, SECTION, INK, s);
}

/// The settings of Area `item`, under `parent`, in the old tab's collapsible sections (General,
/// Protein — the Area's Protein and relation colour rules, when their tool is installed —,
/// Matching Sands, Presentation and sound, Forces and reach, Shape and position, Record changes,
/// Record creation), each kept open or closed per Area; then "Delete Area". Returns their column.
fn settings(w: &mut World, parent: NodeIdx, areas: &Rc<Areas>, item: ItemId) -> NodeIdx {
    let col = look::column(w, parent, 8.0);
    let Some(e) = areas.entry(item) else { return col };
    // An Area's settings shown are the tutorial's "inspect an Area" (`World::report_operation`).
    w.report_operation(item, "inspect an Area");
    let sections: [(&str, &str, fn(&mut World, NodeIdx, &Rc<Areas>, &Entry)); 7] = [
        ("general", "General", general),
        ("matching", "Matching Sands", matching),
        ("effects", "Presentation and sound", effects),
        ("forces", "Forces and reach", forces),
        ("shape", "Shape and position", shape),
        ("changes", super::changes::HEADING, super::changes::section),
        ("creation", super::creation::HEADING, super::creation::section),
    ];
    for (k, (key, title, build)) in sections.into_iter().enumerate() {
        let (a, e) = (areas.clone(), e.clone());
        accordion(w, col, &format!("areas.{item}.{key}"), title, move |w, body| build(w, body, &a, &e));
        // "Protein", second as in the old tab: the Area's Protein and its relation colour
        // rules, built by the tool that owns them.
        if k == 0 && w.ext::<lince_tool_hosts::RelationRules>().is_some() {
            accordion(w, col, &format!("areas.{item}.protein"), PROTEIN, move |w, body| {
                if let Some(rules) = w.ext::<lince_tool_hosts::RelationRules>() {
                    (rules.0)(w, body, item);
                }
            });
        }
    }
    // "Delete Area", the old Delete icon button. Deleting goes through the selection, so the
    // deletion confirmation applies.
    let del = look::row(w, col, 8.0);
    let a = areas.clone();
    icon::icon_button(w, del, Icon::Delete, DELETE_AREA, move |w| {
        if w.peek(a.selection).is_some_and(|s| s.contains(&item)) {
            w.stage_command(command::DELETE_SELECTION);
        } else {
            w.set(a.notice, Arc::from(SELECT_TO_DELETE));
        }
    });
    col
}

/// The section that holds the Area's Protein and relation colour rules (the old "Protein").
pub const PROTEIN: &str = "Protein";

/// "Delete Area", and what it says of an Area not selected on the canvas.
pub const DELETE_AREA: &str = "Delete Area";
pub const SELECT_TO_DELETE: &str = "Select the Area on the canvas to delete it.";

/// "General": the name, whether the Area is on, its background, its hole.
fn general(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    value_field(w, col, areas, e, "Area name", "Not saved. A name has 1 to 80 characters.", super::MAX_NAME, |s| s.name.to_string(), |s, t| {
        let t = t.trim();
        if t.is_empty() || t.chars().count() > super::MAX_NAME {
            return false;
        }
        s.name = Arc::from(t);
        true
    });
    flag(w, col, areas, e, |s| format!("Area: {}", if s.enabled { "On" } else { "Off" }), |s| s.enabled = !s.enabled);
    background(w, col, areas, e);
    // The hole (AR86): the toggle, saved with the Area, and what shows through it — the name the
    // Program gives of the workspace before this one — or why nothing does.
    flag(w, col, areas, e, |s| format!("{HOLE}: {}", if s.hole { "On" } else { "Off" }), |s| s.hole = !s.hole);
    let (hole_spec, shows) = (e.spec, e.hole_shows);
    look::status(w, col, "Area hole", move |w| {
        let (hole, on, opening) = w.with(hole_spec, |s| (s.hole, s.enabled, super::hole_part(&s.outline).is_some()));
        let name = w.get(shows);
        if !hole {
            Arc::from("")
        } else if !on {
            Arc::from(HOLE_OFF_AREA)
        } else if !opening {
            Arc::from(HOLE_TOO_THIN)
        } else if name.is_empty() {
            Arc::from(HOLE_NOTHING_BELOW)
        } else {
            Arc::from(format!("Shows “{name}” through the Area."))
        }
    });
}

/// "Shape and position": the outline, the size (the box is the canvas's) and the depth.
fn shape(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let item = e.item;
    let spec = e.spec;
    look::status(w, col, "Area shape", move |w| {
        w.with(spec, |s| match &s.outline {
            Outline::Square => Arc::from(look::tr(look::Tr::Square)),
            Outline::Circle => Arc::from("Circle"),
            Outline::Drawn(p) => Arc::from(format!("Drawn outline, {} points", p.len())),
        })
    });
    let shapes = look::row(w, col, 8.0);
    for (name, outline) in [("Make it a Square", Outline::Square), ("Make it a Circle", Outline::Circle)] {
        let a = areas.clone();
        look::button(w, shapes, name, move |w| {
            let o = outline.clone();
            a.edit(w, item, |s| s.outline = o);
        });
    }
    look::status(w, col, "Area size", move |w| {
        let [width, height] = w.item_size(item);
        Arc::from(format!("Size {} × {}. Drag the Area or its edges on the canvas to move and resize it.", super::number(width), super::number(height)))
    });
    value_field(w, col, areas, e, "Depth", "Not saved. The depth is 1 to 100000 units; leave it empty to follow the smaller side.", 16, |s| s.depth.map(super::number).unwrap_or_default(), |s, t| {
        if t.trim().is_empty() {
            s.depth = None;
            return true;
        }
        number_into(t, &super::DEPTH, |d| s.depth = Some(d))
    });
    let a = areas.clone();
    look::button(w, col, RESET_DEPTH, move |w| {
        a.edit(w, item, |s| s.depth = None);
    });
}

/// "Forces and reach": the force, its reach and its target.
fn forces(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let (item, spec) = (e.item, e.spec);
    subheading(w, col, "Force");
    choice(w, col, areas, e, "Force direction", &["Attract", "Repel"], |s| usize::from(pull_of(s).repel), |s, i| {
        if s.pull.is_some() {
            set_pull(s, Pull { repel: i == 1, ..pull_of(s) });
        } else if i == 1 {
            // Choosing a direction with no force turns one on.
            set_pull(s, Pull { repel: true, newtonian: false, strength: super::NEW_STRENGTH });
        }
    });
    value_field(w, col, areas, e, "Force strength", "Not saved. The strength is 0 to 1000000; zero turns the force off.", 16, |s| super::number(pull_of(s).strength), |s, t| {
        let before = pull_of(s);
        number_into(t, &super::STRENGTH, |v| set_pull(s, Pull { strength: v, ..before }))
    });
    choice(w, col, areas, e, "Force law", &["Simple", "Newtonian"], |s| usize::from(pull_of(s).newtonian), |s, i| {
        if s.pull.is_some() {
            set_pull(s, Pull { newtonian: i == 1, ..pull_of(s) });
        }
    });
    look::status(w, col, "Force note", move |w| w.with(spec, |s| Arc::from(s.force_note())));
    subheading(w, col, "Reach");
    choice(w, col, areas, e, "Force range", &["Unlimited", "Square around the Area", "Follow the shape"], |s| match s.reach {
        Reach::Unlimited => 0,
        Reach::Square(_) => 1,
        Reach::Shape(_) => 2,
    }, |s, i| {
        let r = s.reach.radius();
        s.reach = match i {
            1 => Reach::Square(r),
            2 => Reach::Shape(r),
            _ => Reach::Unlimited,
        };
    });
    value_field(w, col, areas, e, "Reach radius", "Not saved. The radius is 0 to 100000 units; choose a limited force range first.", 16, |s| super::number(s.reach.radius()), |s, t| {
        let Some(r) = super::parse(t, &super::RADIUS) else { return false };
        s.reach = match s.reach {
            Reach::Unlimited if r == 0.0 => Reach::Unlimited,
            Reach::Unlimited => return false,
            Reach::Square(_) => Reach::Square(r),
            Reach::Shape(_) => Reach::Shape(r),
        };
        true
    });
    look::status(w, col, "Area target", move |w| {
        w.with(spec, |s| match s.target {
            None => Arc::from("Target: the centre"),
            Some(t) => Arc::from(format!("Target: {}, {} from the centre", super::number(t[0]), super::number(t[1]))),
        })
    });
    let target_row = look::row(w, col, 8.0);
    let (a1, a2) = (areas.clone(), areas.clone());
    let place = look::toggle(w, target_row, move |w| Arc::from(if w.get(a1.targeting) == Some(item) { TARGET_DONE } else { PLACE_TARGET }), move |w| {
        if w.peek(a2.targeting).flatten() == Some(item) {
            w.set(a2.targeting, None);
            w.set(a2.notice, Arc::from("Target set."));
        } else {
            a2.place_target(w, item);
        }
    });
    // Escape on the button: the target the Area had when the tool was taken comes back.
    let a = areas.clone();
    look::on_key(w, place, move |w, _n, ks, _repeat| ks == keysym::ESCAPE && a.cancel_target(w));
    let a = areas.clone();
    look::button(w, target_row, RESET_TARGET, move |w| {
        a.edit(w, item, |s| s.target = None);
    });
    for (axis, name) in [(0usize, "Target X"), (1, "Target Y")] {
        let read: fn(&Spec) -> String = if axis == 0 { |s| super::number(s.target.map_or(0.0, |t| t[0])) } else { |s| super::number(s.target.map_or(0.0, |t| t[1])) };
        let write: fn(&mut Spec, &str) -> bool = if axis == 0 { |s, t| set_target(s, t, 0) } else { |s, t| set_target(s, t, 1) };
        value_field(w, col, areas, e, name, "Not saved. A target offset is within 100000 units of the centre.", 16, read, write);
    }
}

/// "Matching Sands": the filter of the Records the force moves.
fn matching(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let item = e.item;
    look::label(w, col, BODY, INK, look::tr(look::Tr::Filter));
    look::paragraph(w, col, SMALL, MUTED, "A Protein query of the Records the force moves. Without one, sorting, immunity and size affect every Sand, and attraction and repulsion affect none.");
    value_field(w, col, areas, e, "Area filter", "Not saved. A filter has at most 2000 characters.", 2_000, |s| s.filter.to_string(), |s, t| {
        s.filter = Arc::from(t.trim());
        true
    });
    let filters = look::row(w, col, 8.0);
    let a = areas.clone();
    look::button(w, filters, EVERY_RECORD_LABEL, move |w| {
        a.edit(w, item, |s| s.filter = Arc::from(EVERY_RECORD));
    });
    let a = areas.clone();
    look::button(w, filters, NO_FILTER_LABEL, move |w| {
        a.edit(w, item, |s| s.filter = Arc::from(""));
    });
    let status = e.status;
    look::status(w, col, "Area filter status", move |w| w.get(status));
}

/// "Presentation and sound": the Area's sound (built by the tool that owns it), sorting,
/// immunity and the size multiplier — the effects its label names.
fn effects(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let item = e.item;
    if let Some(host) = w.ext::<lince_tool_hosts::AreaSounds>() {
        (host.0)(w, col, item);
    }
    look::label(w, col, BODY, INK, "Sorting");
    flag(w, col, areas, e, |s| format!("Sorting: {}", if s.sort.is_some() { "On" } else { "Off" }), |s| {
        s.sort = match s.sort {
            Some(_) => None,
            None => Some(Sorting { vertical: false, reversed: false, strength: 100.0 }),
        };
    });
    let sort_row = look::row(w, col, 8.0);
    flag(w, sort_row, areas, e, |s| if s.sort.is_some_and(|s| s.vertical) { "Vertical".to_string() } else { "Horizontal".to_string() }, |s| {
        if let Some(sort) = &mut s.sort {
            sort.vertical = !sort.vertical;
        }
    });
    flag(w, sort_row, areas, e, |s| format!("Reversed: {}", if s.sort.is_some_and(|s| s.reversed) { "On" } else { "Off" }), |s| {
        if let Some(sort) = &mut s.sort {
            sort.reversed = !sort.reversed;
        }
    });
    value_field(w, col, areas, e, "Sorting strength", "Not saved. The strength is 0 to 1000000; turn sorting on first.", 16, |s| super::number(s.sort.map_or(0.0, |s| s.strength)), |s, t| {
        let Some(sort) = &mut s.sort else { return false };
        number_into(t, &super::STRENGTH, |v| sort.strength = v)
    });
    // Immunity and the size multiplier.
    look::label(w, col, BODY, INK, "Immunity");
    let names: Vec<&str> = IMMUNITIES.iter().map(|(_, n)| *n).collect();
    choice(w, col, areas, e, "Immunity mode", &names, |s| IMMUNITIES.iter().position(|(m, _)| *m == s.immunity).unwrap_or(0), |s, i| s.immunity = IMMUNITIES.get(i).map_or(s.immunity, |(m, _)| *m));
    look::label(w, col, BODY, INK, "Size multiplier");
    value_field(w, col, areas, e, "Size multiplier", "Not saved. The size multiplier is 0.05 to 20.", 16, |s| super::number(s.scale), |s, t| number_into(t, &super::SCALE, |v| s.scale = v));
    let a = areas.clone();
    look::button(w, col, RESET_SCALE, move |w| {
        a.edit(w, item, |s| s.scale = 1.0);
    });
}

fn set_target(s: &mut Spec, text: &str, axis: usize) -> bool {
    let range = -*super::SIDE.end()..=*super::SIDE.end();
    let Some(v) = super::parse(text, &range) else { return false };
    let mut t = s.target.unwrap_or([0.0, 0.0]);
    t[axis] = v;
    s.target = (t != [0.0, 0.0]).then_some(t);
    true
}
