use super::Immunity;
use super::{
    Anchor, Areas, Entry, FOLLOWS, IMMUNITIES, NewArea, Outline, PreviewScope, Pull, Reach,
    Sorting, Spec, Tool,
};
use crate::accordion::accordion;
use lince_content::reactive::RtExt;
use lince_content::rows::{Live, NodeIdx, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::text::keys::keysym;
use lince_content::vocab::{GraphLayout, ItemId, command};
use lince_content::world::World;
use lince_controls::dropdown;
use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, BODY, DANGER, INK, MUTED, SMALL};
use lince_controls::slider::{self, SliderDef};
use std::rc::Rc;
use std::sync::Arc;

pub const NONE_YET: &str = "No Areas in this workspace yet. Take a tool and drag on the canvas, or add one at the centre of the view.";
pub const DRAWING: &str = "Drag on the canvas to draw the Area. Escape puts the tool down.";
pub const CANCEL_DRAWING: &str = "Cancel drawing";
pub const SECTION: f32 = 18.0;

pub fn tool_name(t: Tool) -> &'static str {
    match t {
        Tool::Square => "Square",
        Tool::Circle => "Circle",
        Tool::Drawn => "Free outline",
    }
}

pub const NOT_SAVED: &str = "Not saved. Enter a number within the range.";
pub const PLACE_TARGET: &str = "Place target on the canvas";
pub const TARGET_DONE: &str = "Done placing the target";
pub const RESET_TARGET: &str = "Reset target to the centre";
pub const RESET_SCALE: &str = "Reset size multiplier to 1";
pub const RESET_DEPTH: &str = "Depth follows the smaller side";
pub const EVERY_RECORD: &str = r#"{"source":"record","limit":null}"#;
pub const EVERY_RECORD_LABEL: &str = "Move every Record";
pub const NO_FILTER_LABEL: &str = "No filter";
pub const BACKGROUND: &str = "Area background";
pub const THEME_BACKGROUND: &str = "Use the theme's color";
pub const DEFAULT_BACKGROUND: [u8; 4] = [128, 102, 217, 128];
pub const HOLE: &str = "Hole to workspace below";
pub const HOLE_OFF_AREA: &str = "The Area is off: its hole is closed.";
pub const HOLE_TOO_THIN: &str = "This outline is too thin for a hole.";
pub const HOLE_NOTHING_BELOW: &str = "No workspace below: the hole shows nothing.";
pub const SELECTED_OBJECTS: &str = "Selected objects";
pub const OBJECTS_ABOUT: &str = "Select objects on the canvas while this Area stays chosen in the list above. Added objects are affected whatever the filter says; immune objects never are.";
pub const OBJECTS_STATUS: &str = "Area objects";
pub const ADD_OBJECTS: &str = "Add selected objects";
pub const IMMUNE_OBJECTS: &str = "Make selected objects immune";
pub const REMOVE_OBJECTS: &str = "Remove selected objects";
pub const TARGET_FOLLOWS: &str = "Target follows";
pub const FOLLOWS_STATUS: &str = "Target follows status";
pub const FOLLOW_GONE: &str = "The object is gone: the target stays where it last was.";

pub fn subject(w: &mut World, areas: &Areas, workspace: u8) -> Option<ItemId> {
    w.get(areas.generation);
    let here = |i: ItemId| areas.entry(i).is_some_and(|e| e.workspace == workspace);
    let chosen = w.get(areas.chosen).filter(|i| here(*i));
    let selected = w.with(areas.selection, |s| {
        if chosen.is_some_and(|c| s.contains(&c)) {
            chosen
        } else {
            s.iter().copied().find(|i| here(*i))
        }
    });
    selected.or(chosen)
}

pub fn page(w: &mut World, page: NodeIdx, workspace: u8) {
    let areas = Areas::of(w);
    let a = areas.clone();
    accordion(w, page, "areas.create", "Create Area", move |w, body| {
        create(w, body, &a)
    });
    let a = areas.clone();
    look::status(w, page, "Areas status", move |w| w.get(a.notice));
    let (a, a2, a3) = (areas.clone(), areas.clone(), areas.clone());
    dropdown::dropdown(
        w,
        page,
        dropdown::DropdownDef {
            name: "Selected Area",
            placeholder: "Choose an Area",
        },
        move |w| {
            w.get(a.generation);
            a.in_workspace(workspace)
                .iter()
                .map(|e| w.with(e.spec, |s| s.name.clone()))
                .collect()
        },
        move |w| {
            w.get(a2.generation);
            let chosen = subject(w, &a2, workspace)?;
            a2.in_workspace(workspace)
                .iter()
                .position(|e| e.item == chosen)
        },
        move |w, i| {
            let item = a3.in_workspace(workspace).get(i).map(|e| e.item);
            if let Some(item) = item {
                w.set(a3.chosen, Some(item));
            }
        },
    );
    let editor = look::column(w, page, 8.0);
    let (a, a2) = (areas.clone(), areas.clone());
    look::keyed(
        w,
        editor,
        move |w| {
            subject(w, &a, workspace)
                .into_iter()
                .collect::<Vec<ItemId>>()
        },
        move |w, parent, item| settings(w, parent, &a2, *item),
    );
}

fn create(w: &mut World, page: NodeIdx, areas: &Rc<Areas>) {
    let adds = look::row(w, page, 8.0);
    for (name, outline, glyph, kind) in [
        ("Add square", Outline::Square, Icon::Square, "Square"),
        ("Add circle", Outline::Circle, Icon::Circle, "Circle"),
    ] {
        let a = areas.clone();
        icon::icon_button(w, adds, glyph, name, move |w| {
            let spec = Spec {
                name: Arc::from(format!("{kind} area {}", a.count() + 1)),
                ..Spec::new(outline.clone())
            };
            a.create_selected(
                w,
                NewArea {
                    spec,
                    at: [0.0, 0.0],
                    size: [super::NEW_SIDE, super::NEW_SIDE],
                },
            );
        });
    }
    let (a1, a2) = (areas.clone(), areas.clone());
    let tool_menu = dropdown::dropdown(
        w,
        page,
        dropdown::DropdownDef {
            name: "Drawing tool",
            placeholder: "Choose drawing tool",
        },
        |_| Tool::ALL.iter().map(|t| Arc::from(tool_name(*t))).collect(),
        move |w| {
            w.get(a1.tool)
                .and_then(|t| Tool::ALL.iter().position(|x| *x == t))
        },
        move |w, i| {
            w.set(a2.tool, Tool::ALL.get(i).copied());
            w.set(a2.targeting, None);
            w.set(a2.notice, Arc::from(DRAWING));
        },
    );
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

fn error_line(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
) -> lince_content::reactive::Signal<Arc<str>> {
    let err = w.signal(Arc::<str>::from(""));
    let e = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(SMALL, DANGER),
        move |w| w.get(err),
    );
    w.semantics(
        e,
        Semantics {
            role: Role::Label,
            name: Some(format!("{name} error").into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    err
}

#[allow(
    clippy::too_many_arguments,
    reason = "the field's place, label, value, its reading and writing, and its refusal"
)]
fn value_field(
    w: &mut World,
    parent: NodeIdx,
    areas: &Rc<Areas>,
    e: &Entry,
    name: &'static str,
    refusal: &'static str,
    max_chars: usize,
    read: impl Fn(&Spec) -> String + Copy + 'static,
    write: impl Fn(&mut Spec, &str) -> bool + 'static,
) -> NodeIdx {
    look::label(w, parent, SMALL, MUTED, name);
    let start = w.peek(e.spec).map(|s| read(&s)).unwrap_or_default();
    let f = look::input(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
        name,
        &start,
        max_chars,
    );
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

fn flag(
    w: &mut World,
    parent: NodeIdx,
    areas: &Rc<Areas>,
    e: &Entry,
    caption: fn(&Spec) -> String,
    flip: fn(&mut Spec),
) -> NodeIdx {
    let (a, item, spec) = (areas.clone(), e.item, e.spec);
    look::toggle(
        w,
        parent,
        move |w| w.with(spec, caption).into(),
        move |w| {
            a.edit(w, item, flip);
        },
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "the dropdown's place, label, choices and the Area's reading and writing"
)]
fn choice(
    w: &mut World,
    parent: NodeIdx,
    areas: &Rc<Areas>,
    e: &Entry,
    name: &'static str,
    options: &[&str],
    read: fn(&Spec) -> usize,
    write: fn(&mut Spec, usize),
) {
    look::label(w, parent, SMALL, MUTED, name);
    let spec = e.spec;
    let start = w.peek(spec).map_or(0, |s| read(&s));
    let value = w.signal(start);
    lince_controls::dropdown::select(
        w,
        parent,
        name,
        options.iter().map(|o| Arc::<str>::from(*o)).collect(),
        value,
    );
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

fn background(w: &mut World, parent: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let (spec, item) = (e.spec, e.item);
    let start = w
        .peek(spec)
        .and_then(|s| s.background)
        .unwrap_or(DEFAULT_BACKGROUND);
    let value = w.signal(start);
    lince_controls::colour::colour_picker(w, parent, BACKGROUND, value, true);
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
    s.pull.unwrap_or(Pull {
        repel: false,
        newtonian: false,
        strength: 0.0,
    })
}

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

fn subheading(w: &mut World, parent: NodeIdx, s: &str) {
    look::label(w, parent, SECTION, INK, s);
}

fn navigation(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    look::paragraph(
        w,
        col,
        SMALL,
        MUTED,
        "These effects act once when you fly into the Area. A Sand dropped into the Area also uses its destination. Clear a field to turn its effect off.",
    );
    for (_, field) in super::navigation::FIELDS {
        value_field(
            w,
            col,
            areas,
            e,
            field.label(),
            "Not saved. Check the format and use nonzero divisors.",
            128,
            move |s| field.read(&s.navigation),
            move |s, text| field.write(&mut s.navigation, text),
        );
        look::label(w, col, SMALL, MUTED, field.help());
    }
}

fn settings(w: &mut World, parent: NodeIdx, areas: &Rc<Areas>, item: ItemId) -> NodeIdx {
    let col = look::column(w, parent, 8.0);
    let Some(e) = areas.entry(item) else {
        return col;
    };
    w.report_operation(item, "inspect an Area");
    #[allow(
        clippy::type_complexity,
        reason = "each section's key, title and builder"
    )]
    let sections: [(&str, &str, fn(&mut World, NodeIdx, &Rc<Areas>, &Entry)); 10] = [
        ("general", "General", general),
        ("kamalie", "Kamalie trial", super::game::section),
        ("matching", "Matching Sands", matching),
        ("effects", "Presentation and sound", effects),
        ("forces", "Forces and reach", forces),
        ("navigation", "Portals and player motion", navigation),
        ("graph", GRAPH, graph),
        ("shape", "Shape and position", shape),
        ("changes", super::changes::HEADING, super::changes::section),
        (
            "creation",
            super::creation::HEADING,
            super::creation::section,
        ),
    ];
    for (k, (key, title, build)) in sections.into_iter().enumerate() {
        let (a, e) = (areas.clone(), e.clone());
        accordion(
            w,
            col,
            &format!("areas.{item}.{key}"),
            title,
            move |w, body| build(w, body, &a, &e),
        );
        if k == 0 && w.ext::<lince_component_hosts::RelationRules>().is_some() {
            accordion(
                w,
                col,
                &format!("areas.{item}.protein"),
                PROTEIN,
                move |w, body| {
                    if let Some(rules) = w.ext::<lince_component_hosts::RelationRules>() {
                        (rules.0)(w, body, item);
                    }
                },
            );
        }
    }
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

pub const PROTEIN: &str = "Protein";

pub const DELETE_AREA: &str = "Delete Area";
pub const SELECT_TO_DELETE: &str = "Select the Area on the canvas to delete it.";

fn general(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    value_field(
        w,
        col,
        areas,
        e,
        "Area name",
        "Not saved. A name has 1 to 80 characters.",
        super::MAX_NAME,
        |s| s.name.to_string(),
        |s, t| {
            let t = t.trim();
            if t.is_empty() || t.chars().count() > super::MAX_NAME {
                return false;
            }
            s.name = Arc::from(t);
            true
        },
    );
    flag(
        w,
        col,
        areas,
        e,
        |s| format!("Area: {}", if s.enabled { "On" } else { "Off" }),
        |s| s.enabled = !s.enabled,
    );
    background(w, col, areas, e);
    flag(
        w,
        col,
        areas,
        e,
        |s| format!("{HOLE}: {}", if s.hole { "On" } else { "Off" }),
        |s| s.hole = !s.hole,
    );
    let (hole_spec, shows) = (e.spec, e.hole_shows);
    look::status(w, col, "Area hole", move |w| {
        let (hole, on, opening) = w.with(hole_spec, |s| {
            (s.hole, s.enabled, super::hole_part(&s.outline).is_some())
        });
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
    for (name, outline) in [
        ("Make it a Square", Outline::Square),
        ("Make it a Circle", Outline::Circle),
    ] {
        let a = areas.clone();
        look::button(w, shapes, name, move |w| {
            let o = outline.clone();
            a.edit(w, item, |s| s.outline = o);
        });
    }
    look::status(w, col, "Area size", move |w| {
        let [width, height] = w.item_size(item);
        Arc::from(format!(
            "Size {} × {}. Drag the Area or its edges on the canvas to move and resize it.",
            super::number(width),
            super::number(height)
        ))
    });
    value_field(
        w,
        col,
        areas,
        e,
        "Depth",
        "Not saved. The depth is 1 to 100000 units; leave it empty to follow the smaller side.",
        16,
        |s| s.depth.map(super::number).unwrap_or_default(),
        |s, t| {
            if t.trim().is_empty() {
                s.depth = None;
                return true;
            }
            number_into(t, &super::DEPTH, |d| s.depth = Some(d))
        },
    );
    let a = areas.clone();
    look::button(w, col, RESET_DEPTH, move |w| {
        a.edit(w, item, |s| s.depth = None);
    });
}

fn forces(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let (item, spec) = (e.item, e.spec);
    subheading(w, col, "Force");
    choice(
        w,
        col,
        areas,
        e,
        "Force direction",
        &["Attract", "Repel"],
        |s| usize::from(pull_of(s).repel),
        |s, i| {
            if s.pull.is_some() {
                set_pull(
                    s,
                    Pull {
                        repel: i == 1,
                        ..pull_of(s)
                    },
                );
            } else if i == 1 {
                set_pull(
                    s,
                    Pull {
                        repel: true,
                        newtonian: false,
                        strength: super::NEW_STRENGTH,
                    },
                );
            }
        },
    );
    strength(w, col, areas, e);
    choice(
        w,
        col,
        areas,
        e,
        "Force law",
        &["Simple", "Newtonian"],
        |s| usize::from(pull_of(s).newtonian),
        |s, i| {
            if s.pull.is_some() {
                set_pull(
                    s,
                    Pull {
                        newtonian: i == 1,
                        ..pull_of(s)
                    },
                );
            }
        },
    );
    subheading(w, col, "Reach");
    choice(
        w,
        col,
        areas,
        e,
        "Force range",
        &["Unlimited", "Square around the Area", "Follow the shape"],
        |s| match s.reach {
            Reach::Unlimited => 0,
            Reach::Square(_) => 1,
            Reach::Shape(_) => 2,
        },
        |s, i| {
            let r = s.reach.radius();
            s.reach = match i {
                1 => Reach::Square(r),
                2 => Reach::Shape(r),
                _ => Reach::Unlimited,
            };
        },
    );
    value_field(
        w,
        col,
        areas,
        e,
        "Reach radius",
        "Not saved. The radius is 0 to 100000 units; choose a limited force range first.",
        16,
        |s| super::number(s.reach.radius()),
        |s, t| {
            let Some(r) = super::parse(t, &super::RADIUS) else {
                return false;
            };
            s.reach = match s.reach {
                Reach::Unlimited if r == 0.0 => Reach::Unlimited,
                Reach::Unlimited => return false,
                Reach::Square(_) => Reach::Square(r),
                Reach::Shape(_) => Reach::Shape(r),
            };
            true
        },
    );
    look::status(w, col, "Area target", move |w| {
        w.with(spec, |s| match s.target {
            None => Arc::from("Target: the centre"),
            Some(t) => Arc::from(format!(
                "Target: {}, {} from the centre",
                super::number(t[0]),
                super::number(t[1])
            )),
        })
    });
    let target_row = look::row(w, col, 8.0);
    let (a1, a2) = (areas.clone(), areas.clone());
    let place = look::toggle(
        w,
        target_row,
        move |w| {
            Arc::from(if w.get(a1.targeting) == Some(item) {
                TARGET_DONE
            } else {
                PLACE_TARGET
            })
        },
        move |w| {
            if w.peek(a2.targeting).flatten() == Some(item) {
                w.set(a2.targeting, None);
                w.set(a2.notice, Arc::from("Target set."));
            } else {
                a2.place_target(w, item);
            }
        },
    );
    let a = areas.clone();
    look::on_key(w, place, move |w, _n, ks, _repeat| {
        ks == keysym::ESCAPE && a.cancel_target(w)
    });
    let a = areas.clone();
    look::button(w, target_row, RESET_TARGET, move |w| {
        a.edit(w, item, |s| s.target = None);
    });
    for (axis, name) in [(0usize, "Target X"), (1, "Target Y")] {
        let read: fn(&Spec) -> String = if axis == 0 {
            |s| super::number(s.target.map_or(0.0, |t| t[0]))
        } else {
            |s| super::number(s.target.map_or(0.0, |t| t[1]))
        };
        let write: fn(&mut Spec, &str) -> bool = if axis == 0 {
            |s, t| set_target(s, t, 0)
        } else {
            |s, t| set_target(s, t, 1)
        };
        value_field(
            w,
            col,
            areas,
            e,
            name,
            "Not saved. A target offset is within 100000 units of the centre.",
            16,
            read,
            write,
        );
    }
    follows(w, col, areas, e);
}

fn matching(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let item = e.item;
    look::label(w, col, BODY, INK, look::tr(look::Tr::Filter));
    look::paragraph(
        w,
        col,
        SMALL,
        MUTED,
        "A Protein query of the Records the force moves. Without one, sorting, immunity and size affect every Sand, and attraction and repulsion affect none.",
    );
    value_field(
        w,
        col,
        areas,
        e,
        "Area filter",
        "Not saved. A filter has at most 2000 characters.",
        2_000,
        |s| s.filter.to_string(),
        |s, t| {
            s.filter = Arc::from(t.trim());
            true
        },
    );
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
    selected_objects(w, col, areas, e);
    preview(w, col, areas, e);
}

const PREVIEW_LIMIT: usize = 8;

fn preview_items(w: &mut World, areas: &Areas, entry: &Entry) -> Vec<ItemId> {
    let spec = w.get(entry.spec);
    w.get(areas.membership_revision);
    let mut items = w.with(areas.selection, |selected| {
        let mut items = Vec::with_capacity(PREVIEW_LIMIT);
        for &item in selected
            .iter()
            .chain(spec.members.iter())
            .chain(spec.immune.iter())
        {
            if item != entry.item && areas.entry(item).is_none() && !items.contains(&item) {
                items.push(item);
                if items.len() == PREVIEW_LIMIT {
                    break;
                }
            }
        }
        items
    });
    if items.len() < PREVIEW_LIMIT
        && let Some(id) = w.area_id(entry.item, 0)
        && let Some(occupants) = areas.occupants.borrow().get(&id)
    {
        for &item in occupants.iter().take(2 * PREVIEW_LIMIT) {
            if item != entry.item
                && !items.contains(&item)
                && areas.entry(item).is_none()
                && w.items
                    .get(&item)
                    .is_some_and(|object| !object.presentational)
            {
                items.push(item);
                if items.len() == PREVIEW_LIMIT {
                    break;
                }
            }
        }
    }
    items
}

fn preview(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    subheading(w, col, "Behavior preview");
    look::paragraph(
        w,
        col,
        SMALL,
        MUTED,
        "Inspect up to eight selected, named or inside objects. Scope uses the drawn boundary. Reach and permission to act are separate.",
    );
    let scope = e.preview;
    dropdown::dropdown(
        w,
        col,
        dropdown::DropdownDef {
            name: "Behavior scope",
            placeholder: "Choose a scope",
        },
        |_| {
            PreviewScope::ALL
                .iter()
                .map(|mode| Arc::from(mode.label()))
                .collect()
        },
        move |w| {
            let selected = w.get(scope);
            PreviewScope::ALL.iter().position(|mode| *mode == selected)
        },
        move |w, index| {
            if let Some(&mode) = PreviewScope::ALL.get(index) {
                w.set(scope, mode);
            }
        },
    );
    let (a, entry) = (areas.clone(), e.clone());
    let refresh = w.signal(0_u32);
    look::button(w, col, "Refresh influence", move |w| {
        let next = w.peek(refresh).unwrap_or(0).wrapping_add(1);
        w.set(refresh, next);
    });
    w.effect(move |w| {
        w.get(refresh);
        let _ = w.get(entry.selector);
        let named = w.placed_signal();
        w.track_signal(named);
        let items = preview_items(w, &a, &entry);
        w.untrack(|w| {
            for item in items {
                if w.items.contains_key(&item) {
                    w.explain(item);
                }
            }
        });
    });
    let (a, entry) = (areas.clone(), e.clone());
    look::status(w, col, "Behavior members", move |w| {
        let items = preview_items(w, &a, &entry);
        if items.is_empty() {
            return Arc::from("Select an object to inspect its membership.");
        }
        let Some(host) = a.host.borrow().clone() else {
            return Arc::from("Membership preview is unavailable here.");
        };
        host.membership_preview(w, &a, &entry, &items)
    });
}

fn selected_objects(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let (item, spec) = (e.item, e.spec);
    subheading(w, col, SELECTED_OBJECTS);
    look::paragraph(w, col, SMALL, MUTED, OBJECTS_ABOUT);
    look::status(w, col, OBJECTS_STATUS, move |w| {
        w.with(spec, |s| Arc::<str>::from(s.objects()))
    });
    let a = areas.clone();
    look::button(w, col, ADD_OBJECTS, move |w| {
        a.apply_to_selected(w, item, false);
    });
    let a = areas.clone();
    look::button(w, col, IMMUNE_OBJECTS, move |w| {
        a.apply_to_selected(w, item, true);
    });
    let a = areas.clone();
    look::button(w, col, REMOVE_OBJECTS, move |w| {
        a.remove_selected(w, item);
    });
}

fn follow_index(s: &Spec) -> usize {
    match s.binding.map(|b| b.anchor) {
        None => 0,
        Some(Anchor::Cursor) => 1,
        Some(Anchor::Camera) => 2,
        Some(Anchor::Item(_)) => 3,
    }
}

fn set_offset(s: &mut Spec, text: &str, axis: usize) -> bool {
    let range = -*super::SIDE.end()..=*super::SIDE.end();
    let Some(v) = super::parse(text, &range) else {
        return false;
    };
    let Some(b) = s.binding.as_mut() else {
        return false;
    };
    b.offset[axis] = v;
    true
}

fn follows(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let (item, spec) = (e.item, e.spec);
    look::label(w, col, SMALL, MUTED, TARGET_FOLLOWS);
    let start = w.peek(spec).map_or(0, |s| follow_index(&s));
    let value = w.signal(start);
    lince_controls::dropdown::select(
        w,
        col,
        TARGET_FOLLOWS,
        FOLLOWS.iter().map(|o| Arc::<str>::from(*o)).collect(),
        value,
    );
    w.effect(move |w| {
        let v = w.with(spec, follow_index);
        w.set(value, v);
    });
    let a = areas.clone();
    w.effect(move |w| {
        let v = w.get(value);
        w.untrack(|w| {
            let now = w.peek(spec).map_or(0, |s| follow_index(&s));
            if now != v && !a.follow(w, item, v) {
                w.set(value, now);
            }
        });
    });
    let lost = areas.lost;
    look::status(w, col, FOLLOWS_STATUS, move |w| {
        let (text, anchor) = w.with(spec, |s| (s.follows(), s.binding.map(|b| b.anchor)));
        let gone = match anchor {
            Some(Anchor::Item(o)) => w.with(lost, |l| l.contains(&o)),
            _ => false,
        };
        Arc::from(if gone {
            format!("{text}. {FOLLOW_GONE}")
        } else {
            format!("{text}.")
        })
    });
    for (axis, name) in [(0usize, "Follow offset X"), (1, "Follow offset Y")] {
        let read: fn(&Spec) -> String = if axis == 0 {
            |s| super::number(s.binding.map_or(0.0, |b| b.offset[0]))
        } else {
            |s| super::number(s.binding.map_or(0.0, |b| b.offset[1]))
        };
        let write: fn(&mut Spec, &str) -> bool = if axis == 0 {
            |s, t| set_offset(s, t, 0)
        } else {
            |s, t| set_offset(s, t, 1)
        };
        value_field(
            w,
            col,
            areas,
            e,
            name,
            "Not saved. Choose what the target follows first; an offset is within 100000 units.",
            16,
            read,
            write,
        );
    }
}

fn effects(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let item = e.item;
    look::label(w, col, BODY, INK, "Sorting");
    flag(
        w,
        col,
        areas,
        e,
        |s| format!("Sorting: {}", if s.sort.is_some() { "On" } else { "Off" }),
        |s| {
            s.sort = match s.sort {
                Some(_) => None,
                None => Some(Sorting {
                    vertical: false,
                    reversed: false,
                    strength: 100.0,
                }),
            };
        },
    );
    let sort_row = look::row(w, col, 8.0);
    flag(
        w,
        sort_row,
        areas,
        e,
        |s| {
            if s.sort.is_some_and(|s| s.vertical) {
                "Vertical".to_string()
            } else {
                "Horizontal".to_string()
            }
        },
        |s| {
            if let Some(sort) = &mut s.sort {
                sort.vertical = !sort.vertical;
            }
        },
    );
    flag(
        w,
        sort_row,
        areas,
        e,
        |s| {
            format!(
                "Reversed: {}",
                if s.sort.is_some_and(|s| s.reversed) {
                    "On"
                } else {
                    "Off"
                }
            )
        },
        |s| {
            if let Some(sort) = &mut s.sort {
                sort.reversed = !sort.reversed;
            }
        },
    );
    value_field(
        w,
        col,
        areas,
        e,
        "Sorting strength",
        "Not saved. The strength is 0 to 1000000; turn sorting on first.",
        16,
        |s| super::number(s.sort.map_or(0.0, |s| s.strength)),
        |s, t| {
            let Some(sort) = &mut s.sort else {
                return false;
            };
            number_into(t, &super::STRENGTH, |v| sort.strength = v)
        },
    );
    look::label(w, col, BODY, INK, "Immunity");
    let mut names: Vec<&str> = IMMUNITIES.iter().map(|(_, n)| *n).collect();
    names.push("Isolation (effects only)");
    choice(
        w,
        col,
        areas,
        e,
        "Immunity mode",
        &names,
        |s| {
            if s.immunity == Immunity::Isolation && !s.isolate_ui {
                return IMMUNITIES.len();
            }
            IMMUNITIES
                .iter()
                .position(|(m, _)| *m == s.immunity)
                .unwrap_or(0)
        },
        |s, i| {
            s.immunity = IMMUNITIES.get(i).map_or(Immunity::Isolation, |(m, _)| *m);
            s.isolate_ui = s.immunity == Immunity::Isolation && i < IMMUNITIES.len();
        },
    );
    let spec = e.spec;
    look::status(w, col, "Square events", move |w| {
        w.with(spec, |s| {
            Arc::from(
                if s.enabled && s.isolate_ui && s.immunity == Immunity::Isolation {
                    "Square events stay on their side of the outline"
                } else {
                    "Square events can cross this outline"
                },
            )
        })
    });
    look::label(w, col, BODY, INK, "Size multiplier");
    value_field(
        w,
        col,
        areas,
        e,
        "Size multiplier",
        "Not saved. The size multiplier is 0.05 to 20.",
        16,
        |s| super::number(s.scale),
        |s, t| number_into(t, &super::SCALE, |v| s.scale = v),
    );
    let a = areas.clone();
    look::button(w, col, RESET_SCALE, move |w| {
        a.edit(w, item, |s| s.scale = 1.0);
    });
    if let Some(host) = w.ext::<lince_component_hosts::AreaSounds>() {
        (host.0)(w, col, item);
    }
}

fn strength(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let (item, spec) = (e.item, e.spec);
    look::label(w, col, BODY, INK, STRENGTH);
    let start = w
        .peek(spec)
        .map_or(0.0, |s| f64::from(pull_of(&s).strength));
    let value = w.signal(start);
    let def = SliderDef::new(0.0, STRENGTH_END.max(start), 0.1, 1, "");
    let Some(track) = slider::slider(w, col, STRENGTH_SLIDER, def, value) else {
        return;
    };
    look::tip(w, track, "", false);
    w.effect(move |w| {
        let note = w.with(spec, |s| Arc::<str>::from(s.force_note()));
        w.rows.handlers.entry(track).or_default().tooltip = Some(note);
    });
    w.effect(move |w| {
        let v = w.with(spec, |s| f64::from(pull_of(s).strength));
        w.set(value, v);
    });
    let a = areas.clone();
    w.effect(move |w| {
        let v = w.get(value);
        w.untrack(|w| {
            if w.peek(spec)
                .is_some_and(|s| (f64::from(pull_of(&s).strength) - v).abs() > 1e-6)
            {
                a.edit(w, item, |s| {
                    let before = pull_of(s);
                    set_pull(
                        s,
                        Pull {
                            strength: v as f32,
                            ..before
                        },
                    );
                });
            }
        });
    });
}

pub const STRENGTH: &str = "Strength";
pub const STRENGTH_SLIDER: &str = "Area force strength";
pub const STRENGTH_END: f64 = 1_000.0;

pub const GRAPH: &str = "Graph layout";
pub const GRAPH_ABOUT: &str = "Arrange matching Sands within reach and the arrows between them. Dragging a Sand wakes its neighbors.";
pub const GRAPH_RUNS: &str = "Runs while workspace physics and Area attraction are enabled.";
pub const GRAPH_RESTORE: &str = "Restore graph defaults";
pub const ORBIT_PANEL_SIZE: [f32; 2] = [344., 740.];

const GRAPH_SETTINGS: [(&str, &str, &str); 5] = [
    (
        "Center pull",
        "Pull toward the Area target on its plane (0 to 100).",
        "Not saved. The center pull is 0 to 100.",
    ),
    (
        "Node repulsion",
        "Strength of local repulsion between nearby cards (0 to 100000).",
        "Not saved. The node repulsion is 0 to 100000.",
    ),
    (
        "Link spacing",
        "Preferred gap between the edges of linked cards, in canvas units (0 to 10000).",
        "Not saved. The link spacing is 0 to 10000.",
    ),
    (
        "Card clearance",
        "Space to leave around neighboring cards, in canvas units (0 to 10000).",
        "Not saved. The card clearance is 0 to 10000.",
    ),
    (
        "Cooling rate",
        "How quickly layout forces fade after interaction. Higher values settle sooner (0.1 to 10).",
        "Not saved. The cooling rate is 0.1 to 10.",
    ),
];

fn graph_slot(g: &mut GraphLayout, k: usize) -> (&mut f64, std::ops::RangeInclusive<f64>) {
    match k {
        0 => (&mut g.centre_pull, super::CENTRE_PULL),
        1 => (&mut g.repulsion, super::REPULSION),
        2 => (&mut g.link_spacing, super::LINK_SPACING),
        3 => (&mut g.clearance, super::CLEARANCE),
        _ => (&mut g.cooling, super::COOLING),
    }
}

fn graph_read(s: &Spec, k: usize) -> String {
    let mut g = s.graph.unwrap_or_default();
    let (v, _) = graph_slot(&mut g, k);
    v.to_string()
}

fn graph_write(s: &mut Spec, text: &str, k: usize) -> bool {
    let Some(g) = &mut s.graph else { return false };
    let (v, range) = graph_slot(g, k);
    match text.trim().parse::<f64>() {
        Ok(n) if n.is_finite() && range.contains(&n) => {
            *v = n;
            true
        }
        _ => false,
    }
}

pub fn graph_controls(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, item: ItemId) {
    if let Some(e) = areas.entry(item) {
        graph(w, col, areas, &e);
    }
}

fn orbit(
    w: &mut World,
    col: NodeIdx,
    areas: &Rc<Areas>,
    e: &Entry,
    initial: lince_content::vocab::OrbitForces,
) {
    use lince_content::vocab::OrbitForces;
    let (item, spec) = (e.item, e.spec);

    let controls = [
        (
            "Charge",
            0,
            "More negative values push Records farther apart.",
        ),
        (
            "Link distance",
            0,
            "Preferred distance between the centers of linked Records.",
        ),
        (
            "Collision spacing",
            0,
            "Minimum radius around each Record. Larger nodes keep extra space.",
        ),
        ("Center force", 2, "Pull toward the center of this Area."),
        (
            "Cooling rate",
            3,
            "Fraction of heat lost each tick after release. Higher values cool faster.",
        ),
        (
            "Wake reach",
            0,
            "Minimum percentage of Records to wake. Nearby and linked Records always respond.",
        ),
        (
            "Velocity decay",
            2,
            "Fraction of velocity lost each tick. Lower values give more bounce.",
        ),
    ];
    for (k, (title, decimals, tip)) in controls.into_iter().enumerate() {
        let [start, end, step] = OrbitForces::RANGES[k];
        if k == 0 || k == 4 {
            look::section_heading(w, col, if k == 0 { "Forces" } else { "Motion" });
        }
        let row = look::column(w, col, 2.);
        look::label(w, row, BODY, INK, title);
        let value = w.signal(initial.values()[k]);
        let def = SliderDef::new(start, end, step, decimals, if k == 5 { "%" } else { "" });
        if let Some(track) = slider::editable_slider(w, row, title, def, value) {
            look::tip(w, track, tip, false);
        }
        w.effect(move |w| {
            if let Some(cfg) = w.with(spec, |s| s.graph.and_then(|g| g.orbit)) {
                w.set(value, cfg.values()[k]);
            }
        });
        let a = areas.clone();
        w.effect(move |w| {
            let v = w.get(value);
            w.untrack(|w| {
                let Some(cfg) = w.peek(spec).and_then(|s| s.graph?.orbit) else {
                    return;
                };
                let mut slots = cfg.values();
                if slots[k] == v {
                    return;
                }
                slots[k] = v;
                if let Some(next) = OrbitForces::checked(slots) {
                    a.edit(w, item, |s| {
                        if let Some(g) = &mut s.graph {
                            g.orbit = Some(OrbitForces {
                                page_ms: cfg.page_ms,
                                center_selected: cfg.center_selected,
                                ..next
                            });
                        }
                    });
                }
            });
        });
    }
    look::section_heading(w, col, "Page transition");
    let row = look::column(w, col, 2.);
    look::label(w, row, BODY, INK, "Duration");
    let duration = w.signal(f64::from(initial.page_ms));
    let range = SliderDef::new(0., f64::from(OrbitForces::MAX_PAGE_MS), 1., 0, " ms");
    if let Some(track) = slider::editable_slider(w, row, "Duration", range, duration) {
        look::tip(
            w,
            track,
            "Fade and settle changed results. Set to 0 for instant changes.",
            false,
        );
    }
    w.effect(move |w| {
        if let Some(cfg) = w.with(spec, |s| s.graph.and_then(|g| g.orbit)) {
            w.set(duration, f64::from(cfg.page_ms));
        }
    });
    let a = areas.clone();
    w.effect(move |w| {
        let ms = w.get(duration).round() as u16;
        if w.peek(spec)
            .and_then(|s| s.graph?.orbit)
            .is_some_and(|cfg| cfg.page_ms != ms)
        {
            w.untrack(|w| {
                a.edit(w, item, |s| {
                    if let Some(cfg) = s.graph.as_mut().and_then(|g| g.orbit.as_mut()) {
                        cfg.page_ms = ms;
                    }
                })
            });
        }
    });
    flag(
        w,
        col,
        areas,
        e,
        |s| {
            if s.graph
                .and_then(|g| g.orbit)
                .is_some_and(|cfg| cfg.center_selected)
            {
                "Center selected record · On".into()
            } else {
                "Center selected record · Off".into()
            }
        },
        |s| {
            if let Some(cfg) = s.graph.as_mut().and_then(|g| g.orbit.as_mut()) {
                cfg.center_selected = !cfg.center_selected;
            }
        },
    );
    let a = areas.clone();
    look::button(w, col, GRAPH_RESTORE, move |w| {
        a.edit(w, item, |s| {
            if let Some(g) = &mut s.graph {
                g.orbit = Some(OrbitForces::default());
            }
        });
    });
}

fn graph(w: &mut World, col: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    if let Some(cfg) = w.peek(e.spec).and_then(|s| s.graph?.orbit) {
        orbit(w, col, areas, e, cfg);
        return;
    }
    let (item, spec) = (e.item, e.spec);
    look::paragraph(w, col, BODY, INK, GRAPH_ABOUT);
    look::paragraph(w, col, BODY, INK, GRAPH_RUNS);
    flag(
        w,
        col,
        areas,
        e,
        |s| format!("{GRAPH}: {}", if s.graph.is_some() { "On" } else { "Off" }),
        |s| {
            s.graph = match s.graph {
                Some(_) => None,
                None => Some(GraphLayout::default()),
            };
        },
    );
    let body = look::column(w, col, 8.0);
    let on = w.memo(move |w| w.with(spec, |s| s.graph.is_some()));
    let (a, e) = (areas.clone(), e.clone());
    w.effect(move |w| {
        if !w.read(on) {
            return;
        }
        w.untrack(|w| {
            #[allow(
                clippy::type_complexity,
                reason = "each field's reading and writing of the Area's graph settings"
            )]
            let fields: [(fn(&Spec) -> String, fn(&mut Spec, &str) -> bool); 5] = [
                (|s| graph_read(s, 0), |s, t| graph_write(s, t, 0)),
                (|s| graph_read(s, 1), |s, t| graph_write(s, t, 1)),
                (|s| graph_read(s, 2), |s, t| graph_write(s, t, 2)),
                (|s| graph_read(s, 3), |s, t| graph_write(s, t, 3)),
                (|s| graph_read(s, 4), |s, t| graph_write(s, t, 4)),
            ];
            for ((name, help, refusal), (read, write)) in GRAPH_SETTINGS.into_iter().zip(fields) {
                let f = value_field(w, body, &a, &e, name, refusal, 16, read, write);
                look::tip(w, f, help, false);
            }
            let a = a.clone();
            look::button(w, body, GRAPH_RESTORE, move |w| {
                a.edit(w, item, |s| s.graph = Some(GraphLayout::default()));
            });
        });
    });
}

fn set_target(s: &mut Spec, text: &str, axis: usize) -> bool {
    let range = -*super::SIDE.end()..=*super::SIDE.end();
    let Some(v) = super::parse(text, &range) else {
        return false;
    };
    let mut t = s.target.unwrap_or([0.0, 0.0]);
    t[axis] = v;
    s.target = (t != [0.0, 0.0]).then_some(t);
    true
}
