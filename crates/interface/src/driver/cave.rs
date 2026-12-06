//! The Cave overhang: the Laboratory's showcase of a cave carved in a field of bricks (Workspace
//! stage 033; 08.T01, D08.1, D08.2, D08.5, [`lince_world::field::cave`]). A block 1.2 m long at
//! one-centimetre samples with a floor, a chamber under a roof, an overhang free on three sides and
//! a protected passage through a cliff. Placed from the Laboratory's panel ("Cave overhang") or
//! the store.
//!
//! - **Its data**: the cave (its field, products, setting and published support), kept for the
//!   item. The edit log is the source: the placement saves it ("cave.log") and a reopened cave
//!   replays it.
//! - **Its rows**: the heading and "Remove"; the side view (the support's surfaces along the
//!   figure's line, the figure's path); "Walk the cave", "Fill the passage" (an addition over the
//!   protected passage: it stays open), "Extend the overhang"; "Undo cave edit", "Reopen the cave"
//!   (the log written as text, read back and replayed), "Simplify the cave" (full, reduced,
//!   coarsest detail); the status lines: the cave, the walk, the clearance against the authored
//!   dimensions, the passage and the walkability, the last change.
//! - **Its handlers**: every change is a job off the Content thread, one at a time; after each,
//!   the figure surveys the cave on the collision products in use.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeKind, Role, Semantics};
use lince_content::style::{Dir, LayoutStyle, Sizing, Visual, rgba};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_workspace::model::StoreGroup;
use lince_world::field::Log;
use lince_world::field::cave::{
    self, BLOCK, Cave, FIGURE, FLOOR, PASSAGE_HALF, ROUTE_Y, SAMPLE, Survey, UNDER,
};

use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "laboratory.cave";
/// The workspace setting of its seeding (it has no default elements).
pub const SEEDED: &str = "laboratory.cave.seeded";
pub const TITLE: &str = "Cave overhang";
/// The setting that holds the edit log.
pub const LOG: &str = "cave.log";
pub const STATUS: &str = "Cave overhang status";
pub const WALK: &str = "Cave overhang walk";
pub const CLEARANCE: &str = "Cave overhang clearance";
pub const SUPPORT: &str = "Cave overhang support";
pub const CHANGE: &str = "Cave overhang change";
pub const VIEW: &str = "Cave overhang side view";
pub const WALK_BUTTON: &str = "Walk the cave";
pub const FILL: &str = "Fill the passage";
pub const EXTEND: &str = "Extend the overhang";
pub const UNDO: &str = "Undo cave edit";
pub const REOPEN: &str = "Reopen the cave";
pub const DETAIL: &str = "Simplify the cave";
const REMOVE: &str = "Remove this Castle from the workspace";
const BUSY: &str = "Busy: the last change is still being made.";

/// The side view: columns along the figure's line, pixels a metre, its size.
const COLUMNS: usize = 60;
const PX: f32 = 400.0;
const VIEW_W: f32 = 480.0;
const VIEW_H: f32 = 240.0;
const CLAY: u32 = rgba(158, 107, 77, 255);
const FIGURE_FILL: u32 = rgba(96, 104, 120, 255);

/// The store's entry.
pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "A cave carved in a field of bricks: walk a figure under an overhang and through a protected passage, edit, reopen and simplify it.",
    size: [600.0, 820.0],
    group: StoreGroup::Castles,
};

/// The Cave overhang on the component seam.
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind,
    is_default,
    declare,
    forget,
    starting: starting_settings,
    seeded: SEEDED,
    seed_ops,
};

pub fn is_kind(kind: &str) -> bool {
    kind == KIND
}

pub fn is_default(_kind: &str) -> bool {
    false
}

pub fn seed_ops(_workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    Vec::new()
}

pub fn starting_settings(_kind: &str) -> Vec<(Text, Value)> {
    Vec::new()
}

/// The Laboratory's "Cave overhang": one placed at the centre of the view.
pub fn place(w: &mut World) {
    if !crate::store::add_item(w, KIND) {
        w.notices
            .push(Arc::from("The Cave overhang could not be placed here."));
    }
}

/// The side view: per column along the figure's line, the material's runs bottom up (metres),
/// and the figure's feet along its walk (x, z).
#[derive(Clone, Debug, Default, PartialEq)]
struct Profile {
    solid: Vec<Vec<[f32; 2]>>,
    feet: Vec<[f32; 2]>,
}

/// What a job does.
#[derive(Clone, Debug, PartialEq)]
enum Act {
    /// The cave from its saved log (or the authored one).
    Shape(Option<Log>),
    Walk,
    Fill,
    Extend,
    Undo,
    Reopen,
    Detail,
}

/// What a job hands back.
struct Done {
    cave: Box<Cave>,
    status: String,
    walk: String,
    clearance: String,
    support: String,
    change: String,
    detail: String,
    profile: Profile,
    log: Text,
}

/// One cave's state, kept for its item.
struct Grotto {
    item: ItemId,
    cave: RefCell<Option<Box<Cave>>>,
    busy: Cell<bool>,
    inert: bool,
    log: RefCell<Text>,
    status: Signal<Arc<str>>,
    walk: Signal<Arc<str>>,
    clearance: Signal<Arc<str>>,
    support: Signal<Arc<str>>,
    change: Signal<Arc<str>>,
    detail: Signal<Arc<str>>,
    profile: Signal<Arc<Profile>>,
}

/// The caves declared.
#[derive(Default)]
struct Grottoes(RefCell<Vec<Rc<Grotto>>>);

fn saved_log(settings: &[(Text, Value)]) -> Option<Log> {
    settings.iter().find_map(|(k, v)| match v {
        Value::Text(t) if &**k == LOG => Log::decode(t).ok().map(|(log, _)| log),
        _ => None,
    })
}

/// The detail button's label.
fn detail_label(cave: &Cave) -> String {
    format!("Detail: {}", cave.detail().word())
}

/// The walk in words.
fn walk_line(s: &Survey) -> String {
    let Some(last) = s.walk.path.last() else {
        return format!(
            "The figure found no floor: {}.",
            s.walk.blocked.unwrap_or("nothing to stand on")
        );
    };
    if s.walked() {
        format!(
            "Walked under the overhang and through the protected passage · {} steps to {:.2} m",
            s.walk.path.len(),
            last.feet.x
        )
    } else {
        match s.walk.blocked {
            Some(why) => format!("Stopped at {:.2} m: {why}", last.feet.x),
            None => format!(
                "Crossed to {:.2} m, but not on the floor under the overhang and through the passage",
                last.feet.x
            ),
        }
    }
}

/// The clearance against the authored dimensions, in words.
fn clearance_line(s: &Survey) -> String {
    let Some([w, h]) = s.passage else {
        return "The passage's walls were not found on the collision product".to_string();
    };
    let under = s
        .overhang_clearance()
        .map_or_else(|| "none".to_string(), |c| format!("{:.1} cm", c * 100.0));
    let head = if s.clearance_as_authored() {
        "Clearance as authored"
    } else {
        "Clearance differs from the authored dimensions"
    };
    format!(
        "{head} · passage {:.1} × {:.1} cm (authored {:.0} × {:.0}) · under the overhang {under} (authored {:.0}) · the figure clears {:.1} cm each side, {:.1} cm overhead",
        w * 100.0,
        h * 100.0,
        PASSAGE_HALF.y * 200.0,
        PASSAGE_HALF.z * 200.0,
        (UNDER - FLOOR) * 100.0,
        (w - FIGURE.radius * 2.0) * 50.0,
        (h - FIGURE.height) * 100.0
    )
}

/// The passage and the walkability, with the setting, in words.
fn support_line(c: &Cave, s: &Survey) -> String {
    let passage = if s.passage_open() {
        "Passage open".to_string()
    } else {
        format!(
            "Passage closed: {} triangles inside it, the figure touched {:.1} cm deep",
            s.intrusions,
            s.sweep.map_or(0.0, |t| t.depth * 100.0)
        )
    };
    let walkable = if s.both_walkable() {
        "overhang and floor beneath both walkable"
    } else {
        "the overhang or the floor beneath is not walkable"
    };
    format!(
        "{passage} · {walkable} · {} detail, {} triangles · support revision {}",
        c.detail().word(),
        c.support().triangle_count(),
        c.revision()
    )
}

/// The side view from the support in use and the walk.
fn profile(c: &Cave, s: &Survey) -> Profile {
    let width = BLOCK.x / COLUMNS as f32;
    let solid = (0..COLUMNS)
        .map(|i| {
            let x = (i as f32 + 0.5) * width + SAMPLE * 0.31;
            let stands = cave::product_column(c.support(), x, ROUTE_Y);
            let mut runs = Vec::new();
            let mut below = 0.0f32;
            for st in &stands {
                if st.floor > below {
                    runs.push([below, st.floor]);
                }
                below = st.ceiling;
            }
            runs
        })
        .collect();
    let feet = s
        .walk
        .path
        .iter()
        .step_by(3)
        .map(|r| [r.feet.x, r.feet.z])
        .collect();
    Profile { solid, feet }
}

/// A job's work: the act on the cave (a new one to shape).
fn work(cave: Option<Box<Cave>>, act: Act) -> Done {
    let started = Instant::now();
    let (c, change) = match (cave, act) {
        (_, Act::Shape(log)) => {
            let c = match log {
                Some(log) if log.applied().len() >= cave::authored().len() => Cave::from_log(log),
                _ => Cave::carve(),
            };
            let said = format!(
                "Carved: {} edits, {} bricks with a surface in {:.0} ms",
                c.edits(),
                c.products().bricks().len(),
                started.elapsed().as_secs_f64() * 1e3
            );
            (Box::new(c), said)
        }
        (None, _) => (Box::new(Cave::carve()), "Carved afresh".to_string()),
        (Some(c), Act::Walk) => (c, "Walked the cave again".to_string()),
        (Some(mut c), Act::Fill) => {
            let ex = c.apply(cave::fill_passage());
            let said = format!(
                "Filled the passage · edit {}: {} bricks extracted again · the opening is protected",
                c.edits(),
                ex.extracted.len()
            );
            (c, said)
        }
        (Some(mut c), Act::Extend) => {
            let ex = c.apply(cave::extend_overhang());
            let said = format!(
                "Extended the overhang · edit {}: {} bricks extracted again",
                c.edits(),
                ex.extracted.len()
            );
            (c, said)
        }
        (Some(mut c), Act::Undo) => {
            let said = match c.undo() {
                Some(ex) => format!(
                    "Undone · edit {}: {} bricks extracted again",
                    c.edits(),
                    ex.extracted.len()
                ),
                None => "Nothing to undo: the authored cave stays".to_string(),
            };
            (c, said)
        }
        (Some(c), Act::Reopen) => match Cave::open(&c.text()) {
            Ok(mut r) => {
                if c.detail() != r.detail() {
                    r.set_detail(c.detail());
                }
                let said =
                    if r.field().same_samples(c.field()) && r.field().log() == c.field().log() {
                        format!(
                            "Reopened from the edit log with the same samples · {} edits",
                            r.edits()
                        )
                    } else {
                        "Reopened from the edit log, but the samples differ".to_string()
                    };
                (Box::new(r), said)
            }
            Err(e) => (c, format!("The log did not reopen: {e}")),
        },
        (Some(mut c), Act::Detail) => {
            let next = c.detail().next();
            let s = c.set_detail(next);
            let said = format!(
                "Detail: {} · {} triangles at full detail, {} in use · {} cut by the protected passage",
                next.word(),
                s.before,
                s.after,
                s.cut
            );
            (c, said)
        }
    };
    let survey = c.survey();
    let status = format!(
        "{} bricks with a surface · {} triangles at full detail · {} edits in the log",
        c.products().bricks().len(),
        c.products().triangle_count(),
        c.edits()
    );
    let log = Text::from(c.text().as_str());
    let done_profile = profile(&c, &survey);
    let walk = walk_line(&survey);
    let clearance = clearance_line(&survey);
    let support = support_line(&c, &survey);
    let detail = detail_label(&c);
    Done {
        cave: c,
        status,
        walk,
        clearance,
        support,
        change,
        detail,
        profile: done_profile,
        log,
    }
}

/// Starts `act` as a job, unless one is running.
fn run(w: &mut World, grotto: &Rc<Grotto>, act: Act) {
    if grotto.inert {
        return;
    }
    if grotto.busy.get() {
        w.set(grotto.change, Arc::from(BUSY));
        return;
    }
    let cave = grotto.cave.borrow_mut().take();
    if cave.is_none() && !matches!(act, Act::Shape(_)) {
        w.set(grotto.change, Arc::from(BUSY));
        return;
    }
    grotto.busy.set(true);
    let g = grotto.clone();
    w.job(
        move || work(cave, act),
        move |w: &mut World, done: Done| settle(w, &g, done),
    );
}

/// A job's result taken in, on the Content thread.
fn settle(w: &mut World, grotto: &Rc<Grotto>, done: Done) {
    *grotto.cave.borrow_mut() = Some(done.cave);
    *grotto.log.borrow_mut() = done.log;
    grotto.busy.set(false);
    w.set(grotto.status, Arc::from(done.status));
    w.set(grotto.walk, Arc::from(done.walk));
    w.set(grotto.clearance, Arc::from(done.clearance));
    w.set(grotto.support, Arc::from(done.support));
    w.set(grotto.detail, Arc::from(done.detail));
    w.set(grotto.profile, Arc::new(done.profile));
    w.set(grotto.change, Arc::from(done.change));
}

/// Declares item `item` as a Cave overhang; false for another kind.
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let root = w.rt.root();
    let inert = w.is_inert(item);
    let grotto = w.within(root, |w| {
        Rc::new(Grotto {
            item,
            cave: RefCell::new(None),
            busy: Cell::new(false),
            inert,
            log: RefCell::new(Text::from("")),
            status: w.signal(Arc::<str>::from("Carving the cave…")),
            walk: w.signal(Arc::<str>::from("The figure waits on the open ground.")),
            clearance: w.signal(Arc::<str>::from("Nothing measured yet.")),
            support: w.signal(Arc::<str>::from("No support yet.")),
            change: w.signal(Arc::<str>::from("No change yet.")),
            detail: w.signal(Arc::<str>::from("Detail: full")),
            profile: w.signal(Arc::new(Profile::default())),
        })
    });
    if w.ext::<Grottoes>().is_none() {
        w.set_ext(Rc::new(Grottoes::default()));
    }
    if let Some(g) = w.ext::<Grottoes>() {
        g.0.borrow_mut().push(grotto.clone());
    }
    let log = saved_log(settings);
    if let Some(log) = &log {
        *grotto.log.borrow_mut() = Text::from(log.encode(SAMPLE).as_str());
    }
    let g = grotto.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_w: &mut World, _item: ItemId| {
            let log = g.log.borrow().clone();
            if log.is_empty() {
                Vec::new()
            } else {
                vec![(Text::from(LOG), Value::Text(log))]
            }
        }),
    );
    w.add_item(item, title, builder(grotto.clone()));
    if inert {
        w.set(
            grotto.status,
            Arc::from("A cave with an overhang and a protected passage, carved at one-centimetre samples."),
        );
    } else {
        run(w, &grotto, Act::Shape(log));
    }
    true
}

/// Items removed: their caves go.
pub fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(g) = w.ext::<Grottoes>() {
        g.0.borrow_mut()
            .retain(|grotto| !items.contains(&grotto.item));
    }
}

/// The builder of a Cave overhang.
fn builder(grotto: Rc<Grotto>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root| {
        let frame = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(12.0)
                .gap(6.0)
                .clip(),
            look::panel_visual(),
        );
        w.semantics(
            frame,
            Semantics {
                role: Role::Group,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        let header = look::row(w, frame, 12.0);
        let title = w.label(
            header,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(22.0, look::INK),
            TITLE,
        );
        w.rows.handlers.entry(title).or_default().drag = true;
        let remove = w.label(
            header,
            LayoutStyle::default().pad(4.0),
            look::text(look::BODY, look::ACCENT),
            "Remove",
        );
        look::make_button(w, remove, Some(REMOVE.into()), move |w| w.remove(&[item]));
        look::paragraph(
            w,
            frame,
            look::SMALL,
            look::MUTED,
            "A cave carved in a field of bricks, seen from the side along the figure's line: open ground, an overhang over the floor, a chamber, a protected passage through the cliff. The figure walks on the collision products in use.",
        );

        // The side view: the support's surfaces along the figure's line, and the figure's path.
        let view = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle {
                dir: Dir::Free,
                ..LayoutStyle::default()
            }
            .fixed(VIEW_W, VIEW_H),
            Visual {
                fill: 0,
                border: 1.0,
                border_colour: look::INK,
                ..Visual::NONE
            },
        );
        w.semantics(
            view,
            Semantics {
                role: Role::Group,
                name: Some(VIEW.into()),
                ..Default::default()
            },
        );
        let profile = grotto.profile;
        w.effect(move |w| {
            let p = w.get(profile);
            w.untrack(|w| {
                let column = VIEW_W / COLUMNS as f32;
                for (i, runs) in p.solid.iter().enumerate() {
                    for run in runs {
                        let top = (run[1] * PX).clamp(0.0, VIEW_H);
                        let h = ((run[1] - run[0]) * PX).clamp(0.0, top);
                        if h <= 0.0 {
                            continue;
                        }
                        w.node(
                            view,
                            NodeKind::Box,
                            LayoutStyle {
                                free_pos: [i as f32 * column, VIEW_H - top],
                                ..LayoutStyle::default().fixed(column, h)
                            },
                            Visual {
                                fill: CLAY,
                                ..Visual::NONE
                            },
                        );
                    }
                }
                let side = FIGURE.radius * 2.0 * PX;
                for (n, f) in p.feet.iter().enumerate() {
                    // The figure drawn whole at its last place, a dot at the others.
                    let (wide, tall) = if n + 1 == p.feet.len() {
                        (side, FIGURE.height * PX)
                    } else {
                        (4.0, 4.0)
                    };
                    let left = (f[0] * PX - wide * 0.5).clamp(0.0, VIEW_W - wide);
                    let up = (VIEW_H - f[1] * PX - tall).clamp(0.0, VIEW_H - tall);
                    w.node(
                        view,
                        NodeKind::Box,
                        LayoutStyle {
                            free_pos: [left, up],
                            ..LayoutStyle::default().fixed(wide, tall)
                        },
                        Visual {
                            fill: FIGURE_FILL,
                            ..Visual::NONE
                        },
                    );
                }
            });
        });

        // The controls.
        let line = look::row(w, frame, 6.0);
        let g = grotto.clone();
        look::button(w, line, WALK_BUTTON, move |w| run(w, &g, Act::Walk));
        let g = grotto.clone();
        look::button(w, line, FILL, move |w| run(w, &g, Act::Fill));
        let g = grotto.clone();
        look::button(w, line, EXTEND, move |w| run(w, &g, Act::Extend));
        let line = look::row(w, frame, 6.0);
        let g = grotto.clone();
        look::button(w, line, UNDO, move |w| run(w, &g, Act::Undo));
        let g = grotto.clone();
        look::button(w, line, REOPEN, move |w| run(w, &g, Act::Reopen));
        let detail = grotto.detail;
        let g = grotto.clone();
        look::bound_button(
            w,
            line,
            DETAIL,
            move |w| w.get(detail),
            move |w| run(w, &g, Act::Detail),
        );

        let (status, walk, clearance, support, change) = (
            grotto.status,
            grotto.walk,
            grotto.clearance,
            grotto.support,
            grotto.change,
        );
        look::status(w, frame, STATUS, move |w| w.get(status));
        look::status(w, frame, WALK, move |w| w.get(walk));
        look::status(w, frame, CLEARANCE, move |w| w.get(clearance));
        look::status(w, frame, SUPPORT, move |w| w.get(support));
        look::status(w, frame, CHANGE, move |w| w.get(change));
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_told_apart_and_a_saved_log_reads_back() {
        assert!(is_kind(KIND) && !is_default(KIND) && !is_kind("laboratory.stone"));
        let log = Log::new(cave::authored(), usize::MAX);
        let text = log.encode(SAMPLE);
        let read = saved_log(&[(Text::from(LOG), Value::Text(Text::from(text.as_str())))]);
        assert_eq!(read.as_ref(), Some(&log));
        assert!(
            saved_log(&[(Text::from("other"), Value::Text(Text::from(text.as_str())))]).is_none()
        );
    }

    /// The Castle's flow: carved, filled, reopened and simplified to the coarsest setting, the
    /// lines the case expects after each.
    #[test]
    fn the_castle_walks_edits_reopens_and_simplifies_its_cave() {
        let walked = "Walked under the overhang and through the protected passage";
        let done = work(None, Act::Shape(None));
        assert!(
            done.change.starts_with("Carved: 6 edits"),
            "{}",
            done.change
        );
        assert!(done.walk.starts_with(walked), "{}", done.walk);
        assert!(
            done.clearance.starts_with("Clearance as authored"),
            "{}",
            done.clearance
        );
        assert!(
            done.support.starts_with(
                "Passage open · overhang and floor beneath both walkable · full detail"
            ),
            "{}",
            done.support
        );
        assert_eq!(done.detail, "Detail: full");
        assert_eq!(done.profile.solid.len(), COLUMNS);
        assert!(!done.profile.feet.is_empty());

        let done = work(Some(done.cave), Act::Fill);
        assert!(
            done.change.starts_with("Filled the passage"),
            "{}",
            done.change
        );
        assert!(done.walk.starts_with(walked), "{}", done.walk);
        assert!(done.support.starts_with("Passage open"), "{}", done.support);

        let done = work(Some(done.cave), Act::Reopen);
        assert!(
            done.change
                .starts_with("Reopened from the edit log with the same samples"),
            "{}",
            done.change
        );
        assert!(done.walk.starts_with(walked), "{}", done.walk);
        assert!(done.clearance.starts_with("Clearance as authored"));

        let done = work(Some(done.cave), Act::Detail);
        assert!(
            done.change.starts_with("Detail: reduced"),
            "{}",
            done.change
        );
        let done = work(Some(done.cave), Act::Detail);
        assert!(
            done.change.starts_with("Detail: coarsest"),
            "{}",
            done.change
        );
        assert_eq!(done.detail, "Detail: coarsest");
        assert!(done.walk.starts_with(walked), "{}", done.walk);
        assert!(
            done.clearance.starts_with("Clearance as authored"),
            "{}",
            done.clearance
        );
        assert!(
            done.support.starts_with(
                "Passage open · overhang and floor beneath both walkable · coarsest detail"
            ),
            "{}",
            done.support
        );

        let done = work(Some(done.cave), Act::Undo);
        assert!(
            done.change.starts_with("Undone · edit 6"),
            "{}",
            done.change
        );
        let done = work(Some(done.cave), Act::Undo);
        assert_eq!(done.change, "Nothing to undo: the authored cave stays");
    }
}
