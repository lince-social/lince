//! The Block of clay: the Laboratory's showcase of a sparse field of bricks (stage 032a,
//! Workspace architecture M7, [`lince_world::field`]). A block one metre wide at one-centimetre
//! samples, placed from the Laboratory's shelf ("Block of clay") or the store.
//!
//! - **Its data**: the field and its products per brick, kept for the item. The edit log is the
//!   source: the placement saves it ("clay.log") and a reopened block replays it.
//! - **Its rows**: the heading and "Remove"; "Carve", a square standing for the block's top — a
//!   drag through it carves a round brush along its path, as one edit; "Brush" (4, 8 or 12 cm);
//!   "Undo carve" and "Redo carve"; "Walk the figure", a capsule figure walked across the block
//!   through the last carve; "Brick outlines", the view of which bricks exist, column by column;
//!   the status lines: the bricks and their bytes, the last change, the checks, the figure.
//! - **Its handlers**: every change is a job off the Content thread, one at a time — the edit, the
//!   extraction of the bricks it changed, and B50's checks: borders closed, only the bricks the
//!   edit reached extracted again, and the field equal to its log replayed from nothing.
//!
//! The block's look is its own: the field's meshes are not yet drawn in a spatial view (the
//! products are ready for one); the square, the outline view and the lines show the field.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeKind, Role, Semantics, ValueHandler, ValueSpec};
use lince_content::style::{Dir, LayoutStyle, Sizing, Visual, rgba};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_wire::ValuePhase;
use lince_workspace::model::StoreGroup;
use lince_world::field::extract::{Extraction, Products};
use lince_world::field::query::{Figure, Route, walk};
use lince_world::field::{Brick, BrickKey, DistanceField, Edit, Frame, KeySet, Log, Op, Shape};
use lince_world::math::Vec3;

use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "laboratory.clay";
/// The workspace setting of its seeding (it has no default elements).
pub const SEEDED: &str = "laboratory.clay.seeded";
pub const TITLE: &str = "Block of clay";
/// The setting that holds the edit log.
pub const LOG: &str = "clay.log";
pub const STATUS: &str = "Block of clay status";
pub const CHANGE: &str = "Block of clay last change";
pub const CHECK: &str = "Block of clay check";
pub const FIGURE_STATUS: &str = "Block of clay figure";
/// The carving square's name.
pub const PAD: &str = "Carve";
pub const OUTLINES: &str = "Brick outlines";
const REMOVE: &str = "Remove this Castle from the workspace";

/// The block's width and its sample size, metres.
const WIDTH: f32 = 1.0;
const SAMPLE: f32 = 0.01;
/// The brush radii, metres.
const BRUSHES: [f32; 3] = [0.04, 0.08, 0.12];
/// How far above the top the brush's centre rides, in radii: it presses 40 % of its radius into
/// the clay, so the hollow's sides stay below 53° and the figure can walk down and out of it.
const LIFT: f32 = 0.6;
const PAD_PX: f32 = 300.0;
const RING: f32 = 18.0;
const CELL_PX: f32 = 12.0;
/// The figure: 4 cm round, 16 cm tall, climbing 4.5 cm.
const FIGURE: Figure = Figure {
    radius: 0.04,
    height: 0.16,
    step: 0.045,
    min_up: 0.5,
};
const CLAY: u32 = rgba(158, 107, 77, 255);
const BUSY: &str = "Busy: the last change is still being made.";

/// The store's entry.
pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "A one-metre block at one-centimetre samples: carve it with a brush, walk a figure across the hollow, and see which bricks hold samples.",
    size: [560.0, 820.0],
    group: StoreGroup::Castles,
};

/// The Block of clay on the component seam.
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

/// The Laboratory shelf's "Block of clay": one placed at the centre of the view.
pub fn place(w: &mut World) {
    if !crate::store::add_item(w, KIND) {
        w.notices
            .push(Arc::from("The Block of clay could not be placed here."));
    }
}

/// The field and its products.
struct Shaped {
    field: DistanceField,
    products: Products,
}

/// Which bricks exist, by column of the block's top: the bricks holding samples in each.
#[derive(Clone, Debug, Default, PartialEq)]
struct Outline {
    cols: usize,
    rows: usize,
    /// Row by row from the far side (+y) down, `cols` each.
    counts: Vec<u8>,
}

/// What a job hands back.
struct Done {
    shaped: Shaped,
    status: String,
    change: Option<String>,
    check: Option<String>,
    figure: Option<String>,
    outline: Outline,
    log: Text,
}

/// One block's state, kept for its item.
struct Clay {
    item: ItemId,
    shaped: RefCell<Option<Shaped>>,
    busy: Cell<bool>,
    inert: bool,
    stroke: RefCell<Vec<Vec3>>,
    /// The field y of the last carve: where the figure walks.
    walk_y: Cell<f32>,
    log: RefCell<Text>,
    brush: Signal<usize>,
    at: Signal<[f32; 2]>,
    status: Signal<Arc<str>>,
    change: Signal<Arc<str>>,
    check: Signal<Arc<str>>,
    figure: Signal<Arc<str>>,
    outline: Signal<Arc<Outline>>,
    show: Signal<bool>,
}

/// The blocks declared.
#[derive(Default)]
struct Clays(RefCell<Vec<Rc<Clay>>>);

/// A new block: one box from the origin, one metre wide.
fn new_block() -> DistanceField {
    let mut f = DistanceField::new(Frame::default(), SAMPLE);
    f.apply(Edit {
        op: Op::Add,
        shape: Shape::Box {
            centre: Vec3::splat(WIDTH * 0.5),
            half: Vec3::splat(WIDTH * 0.5),
        },
    });
    f
}

fn saved_log(settings: &[(Text, Value)]) -> Option<Log> {
    settings.iter().find_map(|(k, v)| match v {
        Value::Text(t) if &**k == LOG => Log::decode(t).ok().map(|(log, _)| log),
        _ => None,
    })
}

/// Declares item `item` as a Block of clay; false for another kind.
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
    let clay = w.within(root, |w| {
        Rc::new(Clay {
            item,
            shaped: RefCell::new(None),
            busy: Cell::new(false),
            inert,
            stroke: RefCell::new(Vec::new()),
            walk_y: Cell::new(WIDTH * 0.5),
            log: RefCell::new(Text::from("")),
            brush: w.signal(1usize),
            at: w.signal([0.5f32, 0.5]),
            status: w.signal(Arc::<str>::from("Shaping the block…")),
            change: w.signal(Arc::<str>::from("No carve yet.")),
            check: w.signal(Arc::<str>::from("Nothing checked yet.")),
            figure: w.signal(Arc::<str>::from("The figure waits at the block's edge.")),
            outline: w.signal(Arc::new(Outline::default())),
            show: w.signal(true),
        })
    });
    if w.ext::<Clays>().is_none() {
        w.set_ext(Rc::new(Clays::default()));
    }
    if let Some(c) = w.ext::<Clays>() {
        c.0.borrow_mut().push(clay.clone());
    }
    let log = saved_log(settings);
    if let Some(log) = &log {
        *clay.log.borrow_mut() = Text::from(log.encode(SAMPLE).as_str());
    }
    let c = clay.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_w: &mut World, _item: ItemId| {
            let log = c.log.borrow().clone();
            if log.is_empty() {
                Vec::new()
            } else {
                vec![(Text::from(LOG), Value::Text(log))]
            }
        }),
    );
    w.add_item(item, title, builder(clay.clone()));
    if inert {
        w.set(
            clay.status,
            Arc::from("A block one metre wide at one-centimetre samples."),
        );
    } else {
        shape(w, &clay, log);
    }
    true
}

/// Items removed: their blocks go.
pub fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(c) = w.ext::<Clays>() {
        c.0.borrow_mut().retain(|clay| !items.contains(&clay.item));
    }
}

/// The block built from its saved log (or a new one), as a job.
fn shape(w: &mut World, clay: &Rc<Clay>, log: Option<Log>) {
    clay.busy.set(true);
    let c = clay.clone();
    w.job(
        move || {
            let mut field = match log {
                Some(log) if !log.applied().is_empty() => {
                    DistanceField::from_log(Frame::default(), SAMPLE, log)
                }
                _ => new_block(),
            };
            let mut products = Products::new();
            let ex = products.rebuild(&mut field);
            let shaped = Shaped { field, products };
            finish(
                shaped,
                Some(format!(
                    "Shaped: {} bricks extracted in {:.1} ms.",
                    ex.extracted.len(),
                    ex.elapsed.as_secs_f64() * 1e3
                )),
                None,
                None,
            )
        },
        move |w: &mut World, done: Done| settle(w, &c, done),
    );
}

/// What a job ends with: the counts, the outline and the log as text.
fn finish(
    shaped: Shaped,
    change: Option<String>,
    check: Option<String>,
    figure: Option<String>,
) -> Done {
    let b = shaped.field.budget();
    let status = format!(
        "{} bricks hold samples · {} inside held as keys · {} KiB, {:.0} % of a dense grid · {:.2} m² of surface",
        b.band_bricks,
        b.solid_bricks,
        b.bytes / 1024,
        if b.dense_bytes > 0 {
            b.bytes as f64 * 100.0 / b.dense_bytes as f64
        } else {
            0.0
        },
        shaped.products.area()
    );
    let outline = outline(&shaped.field);
    let log = Text::from(shaped.field.log().encode(SAMPLE).as_str());
    Done {
        shaped,
        status,
        change,
        check,
        figure,
        outline,
        log,
    }
}

/// A job's result taken in, on the Content thread.
fn settle(w: &mut World, clay: &Rc<Clay>, done: Done) {
    *clay.shaped.borrow_mut() = Some(done.shaped);
    *clay.log.borrow_mut() = done.log;
    clay.busy.set(false);
    w.set(clay.status, Arc::from(done.status));
    w.set(clay.outline, Arc::new(done.outline));
    if let Some(t) = done.change {
        w.set(clay.change, Arc::from(t));
    }
    if let Some(t) = done.check {
        w.set(clay.check, Arc::from(t));
    }
    if let Some(t) = done.figure {
        w.set(clay.figure, Arc::from(t));
    }
}

/// The field taken out for a job, unless one is running.
fn take(w: &mut World, clay: &Clay) -> Option<Shaped> {
    if clay.busy.get() || clay.inert {
        return None;
    }
    let Some(shaped) = clay.shaped.borrow_mut().take() else {
        w.set(clay.change, Arc::from(BUSY));
        return None;
    };
    clay.busy.set(true);
    Some(shaped)
}

/// What changed, as a job: `edit` applied (or the last one undone or redone), the changed bricks
/// extracted, then B50's checks.
#[derive(Clone, Debug)]
enum Change {
    Carve(Edit),
    Undo,
    Redo,
}

fn change(w: &mut World, clay: &Rc<Clay>, what: Change) {
    let Some(mut shaped) = take(w, clay) else {
        if clay.busy.get() {
            w.set(clay.change, Arc::from(BUSY));
        }
        return;
    };
    w.set(clay.check, Arc::from("Checking…"));
    let c = clay.clone();
    w.job(
        move || {
            let field = &mut shaped.field;
            let (word, reach) = match what {
                Change::Carve(edit) => {
                    let reach = field.reach_of(&edit);
                    field.apply(edit);
                    ("Carved", reach)
                }
                Change::Undo => {
                    let reach = field
                        .log()
                        .applied()
                        .last()
                        .map(|e| field.reach_of(e))
                        .unwrap_or_default();
                    // The block itself is the first edit: it is not undone.
                    if field.log().applied().len() > 1 {
                        field.undo();
                    }
                    ("Undone", reach)
                }
                Change::Redo => {
                    let reach = field
                        .log()
                        .edits()
                        .get(field.log().applied().len())
                        .map(|e| field.reach_of(e))
                        .unwrap_or_default();
                    field.redo();
                    ("Redone", reach)
                }
            };
            let ex = shaped.products.update(&mut shaped.field);
            let edit = shaped.field.log().applied().len();
            let change = said(word, edit, &ex);
            let check = checks(&shaped, &ex, &reach);
            finish(shaped, Some(change), Some(check), None)
        },
        move |w: &mut World, done: Done| settle(w, &c, done),
    );
}

/// The last change in words: the edit the log is at, the bricks extracted again and the time
/// per brick (D08.6).
fn said(word: &str, edit: usize, ex: &Extraction) -> String {
    let n = ex.extracted.len();
    let ms = ex.elapsed.as_secs_f64() * 1e3;
    if n == 0 {
        return format!("{word} · edit {edit}: no brick changed.");
    }
    format!(
        "{word} · edit {edit}: {n} bricks extracted again in {ms:.1} ms ({:.3} ms a brick)",
        ms / n as f64
    )
}

/// B50's checks after a change: the borders, where it extracted, and the log.
fn checks(shaped: &Shaped, ex: &Extraction, reach: &[BrickKey]) -> String {
    let faults = shaped.products.border_faults();
    let mut near = KeySet::default();
    for k in reach {
        for z in -1..=1 {
            for y in -1..=1 {
                for x in -1..=1 {
                    near.insert(k.offset([x, y, z]));
                }
            }
        }
    }
    let outside = ex.extracted.iter().filter(|k| !near.contains(k)).count();
    let replayed = shaped.field.rebuilt().same_samples(&shaped.field);
    let borders = if faults == 0 {
        "Borders closed".to_string()
    } else {
        format!("{faults} border faults")
    };
    let only = if outside == 0 {
        "extracted only where the change reached".to_string()
    } else {
        format!("{outside} bricks extracted outside the change")
    };
    let log = if replayed {
        "the field equals its edit log"
    } else {
        "the field differs from its edit log"
    };
    format!("{borders} · {only} · {log}")
}

/// The figure walked across the block through the last carve, as a job.
fn walk_figure(w: &mut World, clay: &Rc<Clay>) {
    let Some(shaped) = take(w, clay) else {
        return;
    };
    w.set(clay.figure, Arc::from("The figure is walking…"));
    let y = clay.walk_y.get();
    let c = clay.clone();
    w.job(
        move || {
            let route = Route {
                from: [0.05, y],
                to: [WIDTH - 0.05, y],
                start_z: WIDTH,
                stride: SAMPLE,
                fall: 0.5,
            };
            let walked = walk(&shaped.field, &shaped.products, &FIGURE, &route);
            let said = match walked.path.last() {
                None => format!(
                    "The figure found no floor: {}.",
                    walked.blocked.unwrap_or("nothing to stand on")
                ),
                Some(last) => {
                    let lowest = walked
                        .path
                        .iter()
                        .map(|r| r.feet.z)
                        .fold(f32::MAX, f32::min);
                    let ended = match walked.blocked {
                        Some(why) => format!("stopped: {why}"),
                        None => "crossed the block".to_string(),
                    };
                    format!(
                        "At rest on the floor after {:.2} m · lowest {:.2} m · {ended}",
                        last.feet.x - route.from[0],
                        lowest
                    )
                }
            };
            finish(shaped, None, None, Some(said))
        },
        move |w: &mut World, done: Done| settle(w, &c, done),
    );
}

/// The block's top as columns of bricks: how many bricks hold samples in each.
fn outline(field: &DistanceField) -> Outline {
    let (mut lo, mut hi) = ([i32::MAX; 2], [i32::MIN; 2]);
    for k in field.bricks().keys() {
        for ((l, h), v) in lo.iter_mut().zip(hi.iter_mut()).zip(k.0) {
            *l = (*l).min(v);
            *h = (*h).max(v);
        }
    }
    if lo[0] > hi[0] {
        return Outline::default();
    }
    let cols = ((hi[0] - lo[0] + 1) as usize).min(24);
    let rows = ((hi[1] - lo[1] + 1) as usize).min(24);
    let mut counts = vec![0u8; cols * rows];
    for (k, b) in field.bricks() {
        if !matches!(b, Brick::Band(_)) {
            continue;
        }
        let (x, y) = ((k.0[0] - lo[0]) as usize, (k.0[1] - lo[1]) as usize);
        if x < cols && y < rows {
            let at = (rows - 1 - y) * cols + x;
            counts[at] = counts[at].saturating_add(1);
        }
    }
    Outline { cols, rows, counts }
}

/// The field point under fraction `f` of the square (x right, y up the square).
fn point_of(f: [f32; 2]) -> Vec3 {
    Vec3::new(
        f[0].clamp(0.0, 1.0) * WIDTH,
        (1.0 - f[1].clamp(0.0, 1.0)) * WIDTH,
        WIDTH,
    )
}

/// The builder of a Block of clay.
fn builder(clay: Rc<Clay>) -> Builder {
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
            "The square is the block's top, one metre wide. Drag through it to carve; each carve extracts again only the bricks it changed.",
        );

        // The carving square, with the brush's ring.
        let pad = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle {
                dir: Dir::Free,
                ..LayoutStyle::default()
            }
            .fixed(PAD_PX, PAD_PX),
            Visual {
                fill: CLAY,
                border: 1.0,
                border_colour: look::INK,
                ..Visual::NONE
            },
        );
        w.semantics(
            pad,
            Semantics {
                role: Role::Group,
                name: Some(PAD.into()),
                ..Default::default()
            },
        );
        let ring = w.owner_node(
            pad,
            NodeKind::Box,
            LayoutStyle::default().fixed(RING, RING),
            Visual {
                fill: 0,
                border: 2.0,
                border_colour: rgba(255, 255, 255, 255),
                radius: RING * 0.5,
                shadow: None,
            },
        );
        let c = clay.clone();
        let on_pad: ValueHandler =
            Rc::new(move |w: &mut World, _n, f: [f32; 2], phase: ValuePhase| {
                w.set(c.at, f);
                let p = point_of(f);
                match phase {
                    ValuePhase::Begin => {
                        *c.stroke.borrow_mut() = vec![p];
                    }
                    ValuePhase::Move => {
                        let mut s = c.stroke.borrow_mut();
                        if s.last().is_none_or(|l| (*l - p).length() >= SAMPLE * 0.5) {
                            s.push(p);
                        }
                    }
                    ValuePhase::End => {
                        let mut path = std::mem::take(&mut *c.stroke.borrow_mut());
                        if path
                            .last()
                            .is_none_or(|l| (*l - p).length() >= SAMPLE * 0.5)
                        {
                            path.push(p);
                        }
                        let radius = BRUSHES[w.peek(c.brush).unwrap_or(1).min(BRUSHES.len() - 1)];
                        for q in &mut path {
                            q.z += radius * LIFT;
                        }
                        c.walk_y.set(path[0].y);
                        change(
                            w,
                            &c,
                            Change::Carve(Edit {
                                op: Op::Subtract,
                                shape: Shape::Swept { path, radius },
                            }),
                        );
                    }
                }
            });
        w.rows.handlers.entry(pad).or_default().value = Some((
            ValueSpec {
                axes: [true, true],
                steps: [0, 0],
                thumb: Some(ring),
            },
            on_pad,
        ));
        let at = clay.at;
        w.effect(move |w| {
            let f = w.get(at);
            let pos = [f[0] * (PAD_PX - RING), f[1] * (PAD_PX - RING)];
            w.set_layout(
                ring,
                LayoutStyle {
                    free_pos: pos,
                    ..LayoutStyle::default().fixed(RING, RING)
                },
            );
        });
        let pad_item = w.rows.item[pad as usize];
        w.hit_dirty.insert(pad_item);

        // The controls.
        let line = look::row(w, frame, 6.0);
        let brush = clay.brush;
        look::bound_button(
            w,
            line,
            "Brush",
            move |w| {
                let r = BRUSHES[w.get(brush).min(BRUSHES.len() - 1)];
                Arc::from(format!("Brush: {:.0} cm", r * 100.0))
            },
            move |w| {
                let next = (w.peek(brush).unwrap_or(1) + 1) % BRUSHES.len();
                w.set(brush, next);
            },
        );
        let c = clay.clone();
        look::button(w, line, "Undo carve", move |w| change(w, &c, Change::Undo));
        let c = clay.clone();
        look::button(w, line, "Redo carve", move |w| change(w, &c, Change::Redo));
        let line = look::row(w, frame, 6.0);
        let c = clay.clone();
        look::button(w, line, "Walk the figure", move |w| walk_figure(w, &c));
        let show = clay.show;
        look::bound_button(
            w,
            line,
            OUTLINES,
            move |w| {
                Arc::from(if w.get(show) {
                    "Hide brick outlines"
                } else {
                    "Show brick outlines"
                })
            },
            move |w| {
                let now = w.peek(show).unwrap_or(true);
                w.set(show, !now);
            },
        );

        let (status, change_line, check, figure) =
            (clay.status, clay.change, clay.check, clay.figure);
        look::status(w, frame, STATUS, move |w| w.get(status));
        look::status(w, frame, CHANGE, move |w| w.get(change_line));
        look::status(w, frame, CHECK, move |w| w.get(check));
        look::status(w, frame, FIGURE_STATUS, move |w| w.get(figure));

        // The brick outline view: one square per column of bricks, darker for more bricks.
        let view = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle::column().gap(4.0),
            Visual::NONE,
        );
        w.semantics(
            view,
            Semantics {
                role: Role::Group,
                name: Some("Brick outline view".into()),
                ..Default::default()
            },
        );
        let outline = clay.outline;
        w.effect(move |w| {
            let o = w.get(outline);
            if !w.get(show) {
                return;
            }
            w.untrack(|w| {
                let held: usize = o.counts.iter().map(|&n| usize::from(n)).sum();
                look::label(
                    w,
                    view,
                    look::SMALL,
                    look::MUTED,
                    &format!(
                        "{held} bricks with samples over {} × {} columns",
                        o.cols, o.rows
                    ),
                );
                if o.cols == 0 {
                    return;
                }
                let most = o.counts.iter().copied().max().unwrap_or(1).max(1);
                let grid = w.node(
                    view,
                    NodeKind::Box,
                    LayoutStyle {
                        dir: Dir::Grid {
                            cols: o.cols as u16,
                        },
                        ..LayoutStyle::default()
                    }
                    .fixed(o.cols as f32 * CELL_PX, o.rows as f32 * CELL_PX),
                    Visual::NONE,
                );
                for &n in &o.counts {
                    let alpha = if n == 0 {
                        0
                    } else {
                        (60 + u32::from(n) * 195 / u32::from(most)) as u8
                    };
                    w.node(
                        grid,
                        NodeKind::Box,
                        LayoutStyle::default().fixed(CELL_PX, CELL_PX),
                        Visual {
                            fill: rgba(158, 107, 77, alpha),
                            border: 1.0,
                            border_colour: rgba(120, 120, 120, 120),
                            ..Visual::NONE
                        },
                    );
                }
            });
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_square_maps_to_the_blocks_top() {
        assert_eq!(point_of([0.0, 1.0]), Vec3::new(0.0, 0.0, WIDTH));
        assert_eq!(point_of([1.0, 0.0]), Vec3::new(WIDTH, WIDTH, WIDTH));
        assert_eq!(point_of([2.0, -1.0]), Vec3::new(WIDTH, WIDTH, WIDTH));
        assert!(is_kind(KIND) && !is_default(KIND) && !is_kind("laboratory.panel"));
    }

    #[test]
    fn a_saved_log_reads_back_and_the_outline_counts_bricks() {
        let f = new_block();
        let text = f.log().encode(SAMPLE);
        let log = saved_log(&[(Text::from(LOG), Value::Text(Text::from(text.as_str())))])
            .expect("the log reads");
        assert_eq!(&log, f.log());
        assert!(
            saved_log(&[(Text::from("other"), Value::Text(Text::from(text.as_str())))]).is_none()
        );
        let o = outline(&f);
        assert_eq!(o.counts.len(), o.cols * o.rows);
        assert_eq!(
            o.counts.iter().map(|&n| usize::from(n)).sum::<usize>(),
            f.budget().band_bricks
        );
        let mut products = Products::new();
        let mut g = f.clone();
        let ex = products.rebuild(&mut g);
        let shaped = Shaped { field: g, products };
        assert_eq!(
            checks(
                &shaped,
                &ex,
                &shaped.field.reach_of(&shaped.field.log().applied()[0])
            ),
            "Borders closed · extracted only where the change reached · the field equals its edit log"
        );
    }
}
