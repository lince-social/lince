//! The Resting stone: the Laboratory's showcase of a collision proxy replaced under a resting
//! object (Workspace stage 032; 08.T03, D07.5, D08.5, R0333). A block 40 cm wide and 20 cm tall
//! at one-centimetre samples ([`lince_world::field`]), a stone 10 cm square and 8 cm tall asleep
//! on it in a Dynamics world on the kernel's stepping interface
//! ([`lince_dynamics::stepping::DynamicsDomain`]). Placed from the Laboratory's panel ("Resting
//! stone") or the store.
//!
//! - **Products.** Every change extracts again the bricks it reached; each brick's render mesh and
//!   collision proxy are published apart ([`lince_world::support::Published`]), stamped with the
//!   source revision (the block's edit count). The render product is taken at once; the collision
//!   proxy is staged and handed to the stone's world only at the next step boundary, as a
//!   `WorldCmd::SetSupport` with its revision.
//! - **Its rows**: the heading and "Remove"; the side view (the block's top along the stone's row
//!   from the render products, and the stone); "Carve under the stone" (a 16 cm square hollow 5 cm
//!   deep under it: the stone wakes and comes to rest on the new floor), "Shave under the stone"
//!   (its support lowered by 0.2 mm, less than the contact tolerance: the stone stays asleep where
//!   it is), "Send a late proxy" (the proxies the last change replaced, sent again: refused by the
//!   products and at the step; none becomes active); the status lines.
//! - **Its handlers**: every change is a job off the Content thread, one at a time.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeKind, Role, Semantics};
use lince_content::style::{Dir, LayoutStyle, Sizing, Visual, rgba};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_dynamics::stepping::DynamicsDomain;
use lince_dynamics::{
    BodyKind, BodySpec, Pose, SUPPORT_TOLERANCE, StaticShape, SupportReport, WorldCmd,
    WorldSettings,
};
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_wire::stepping::Stepping;
use lince_workspace::model::StoreGroup;
use lince_world::field::extract::Products;
use lince_world::field::{BrickKey, DistanceField, Edit, Frame, Op, Shape};
use lince_world::math::Vec3;
use lince_world::mesh::MeshData;
use lince_world::support::{Offer, Published};

use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "laboratory.stone";
/// The workspace setting of its seeding (it has no default elements).
pub const SEEDED: &str = "laboratory.stone.seeded";
pub const TITLE: &str = "Resting stone";
pub const STATUS: &str = "Resting stone status";
pub const SUPPORT: &str = "Resting stone support";
pub const BODY: &str = "Resting stone body";
pub const CHECK: &str = "Resting stone check";
pub const VIEW: &str = "Resting stone side view";
pub const CARVE: &str = "Carve under the stone";
pub const SHAVE: &str = "Shave under the stone";
pub const LATE: &str = "Send a late proxy";
const REMOVE: &str = "Remove this Castle from the workspace";
const BUSY: &str = "Busy: the last change is still being made.";

/// World units a metre: the stone's world measures in centimetres.
const UNITS: f64 = 100.0;
/// The block: 40 cm wide, 20 cm tall, one-centimetre samples (metres).
const WIDTH: f32 = 0.40;
const HEIGHT: f32 = 0.20;
const SAMPLE: f32 = 0.01;
/// The stone's row in its world, its side and its depth (units).
const STONE: u32 = 1;
const STONE_SIDE: f64 = 10.0;
const STONE_DEPTH: f64 = 8.0;
/// Half the hollow's side and its depth (units): the stone falls into it without touching a wall.
const HOLLOW: f64 = 8.0;
const CARVE_DEPTH: f64 = 5.0;
/// How far a shave lowers the support (units): 0.2 mm, under the contact tolerance.
const SHAVE_BY: f64 = 0.02;
/// The stone touches its support within this, units.
const CONTACT: f64 = SUPPORT_TOLERANCE;
/// Kernel time a change is given to come to rest after its swap, ns: ten seconds.
const SETTLE_NS: u64 = 10_000_000_000;
const SECOND_NS: u64 = 1_000_000_000;
/// The side view: pixels a centimetre; 40 cm across and 40 cm up.
const PX: f32 = 6.0;
const COLUMNS: usize = 40;
const VIEW_SIZE: f32 = 240.0;
const CLAY: u32 = rgba(158, 107, 77, 255);

/// The store's entry.
pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "A stone asleep on a block of clay: carve or shave under it and see its support replaced at a physics step, and late proxies refused.",
    size: [560.0, 680.0],
    group: StoreGroup::Castles,
};

/// The Resting stone on the component seam.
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

/// The Laboratory's "Resting stone": one placed at the centre of the view.
pub fn place(w: &mut World) {
    if !crate::store::add_item(w, KIND) {
        w.notices
            .push(Arc::from("The Resting stone could not be placed here."));
    }
}

/// One brick's products: its render mesh and its collision proxy (`None`: it has none).
type BrickProducts = Published<Option<Arc<MeshData>>, Option<Arc<StaticShape>>>;

/// The block, its products by brick and the stone's world.
struct Bench {
    field: DistanceField,
    products: Products,
    /// The source revision: changes of the block accepted.
    revision: u64,
    published: BTreeMap<BrickKey, BrickProducts>,
    domain: DynamicsDomain,
    /// The collision proxies the last swap replaced, each with the revision it was made from:
    /// what a bake finishing late would send.
    replaced: Vec<(BrickKey, u64, Option<Arc<StaticShape>>)>,
    /// The last swap in words.
    said: String,
}

/// A swap at a step boundary.
struct Swapped {
    tick: u64,
    reports: Vec<SupportReport>,
}

/// The side view: the block's top along the stone's row (cm, 0 where none) and the stone (its
/// centre across, its bottom, asleep).
#[derive(Clone, Debug, Default, PartialEq)]
struct Profile {
    tops: Vec<f32>,
    stone: Option<(f32, f32, bool)>,
}

/// What a job does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Shape,
    Carve,
    Shave,
    Late,
}

/// What a job hands back.
struct Done {
    bench: Box<Bench>,
    status: String,
    support: String,
    body: String,
    check: String,
    profile: Profile,
}

/// One stone's state, kept for its item.
struct Stone {
    item: ItemId,
    bench: RefCell<Option<Box<Bench>>>,
    busy: Cell<bool>,
    inert: bool,
    status: Signal<Arc<str>>,
    support: Signal<Arc<str>>,
    body: Signal<Arc<str>>,
    check: Signal<Arc<str>>,
    profile: Signal<Arc<Profile>>,
}

/// The stones declared.
#[derive(Default)]
struct Stones(RefCell<Vec<Rc<Stone>>>);

/// A brick's static id in the stone's world.
fn static_id(k: BrickKey) -> u64 {
    let [x, y, z] = k.0;
    u64::from(x as u16) | (u64::from(y as u16) << 16) | (u64::from(z as u16) << 32)
}

/// A brick's collision proxy: its triangles in world units.
fn proxy(mesh: &MeshData) -> Option<Arc<StaticShape>> {
    let triangles: Vec<[u32; 3]> = mesh.indices.as_chunks::<3>().0.to_vec();
    if triangles.is_empty() {
        return None;
    }
    let vertices: Vec<[f32; 3]> = mesh.vertices.iter().map(|v| v.pos).collect();
    Some(Arc::new(StaticShape::Mesh {
        pose: Pose {
            pos: [0.0; 3],
            rot: Pose::IDENTITY_ROT,
            scale: UNITS as f32,
        },
        vertices: Arc::from(vertices),
        triangles: Arc::from(triangles),
    }))
}

/// A field point from world units.
fn metres(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new((x / UNITS) as f32, (y / UNITS) as f32, (z / UNITS) as f32)
}

fn settings() -> WorldSettings {
    WorldSettings {
        spatial: true,
        gravity: [0.0, 0.0, -981.0],
        slab: STONE_DEPTH,
        ..WorldSettings::default()
    }
}

impl Bench {
    /// A new block, nothing extracted yet, and an empty world.
    fn new() -> Bench {
        let mut field = DistanceField::new(Frame::default(), SAMPLE);
        field.apply(Edit {
            op: Op::Add,
            shape: Shape::Box {
                centre: Vec3::new(WIDTH * 0.5, WIDTH * 0.5, HEIGHT * 0.5),
                half: Vec3::new(WIDTH * 0.5, WIDTH * 0.5, HEIGHT * 0.5),
            },
        });
        Bench {
            field,
            products: Products::new(),
            revision: 0,
            published: BTreeMap::new(),
            domain: DynamicsDomain::new(TITLE, 1, settings()),
            replaced: Vec::new(),
            said: String::new(),
        }
    }

    /// The stone's pose and whether it sleeps.
    fn stone(&self) -> Option<(Pose, bool)> {
        let w = self.domain.world();
        Some((w.pose(STONE)?, w.is_sleeping(STONE)?))
    }

    /// The top of the render products under a stone centred at `(x, y)`, units.
    fn support_top(&self, x: f64, y: f64) -> Option<f64> {
        let half = STONE_SIDE * 0.5;
        let mut top: Option<f64> = None;
        for p in self.published.values() {
            let Some((_, Some(mesh))) = p.render.active() else {
                continue;
            };
            for v in &mesh.vertices {
                let (vx, vy, vz) = (
                    f64::from(v.pos[0]) * UNITS,
                    f64::from(v.pos[1]) * UNITS,
                    f64::from(v.pos[2]) * UNITS,
                );
                if (vx - x).abs() <= half && (vy - y).abs() <= half && top.is_none_or(|t| vz > t) {
                    top = Some(vz);
                }
            }
        }
        top
    }

    /// The products the last extraction made, published apart: the render product taken at
    /// once, the collision proxy staged for the next step boundary. The bricks published.
    fn publish(&mut self) -> usize {
        let revision = self.revision;
        let swaps = self.products.take_swaps();
        let mut n = 0;
        for s in swaps {
            let mesh = self.products.get(s.key).map(|p| Arc::new(p.mesh.clone()));
            let shape = mesh.as_deref().and_then(proxy);
            let p = self.published.entry(s.key).or_default();
            p.revise(revision);
            if matches!(p.render.offer(revision, mesh), Offer::Staged(_)) {
                p.render.commit();
            }
            if matches!(p.collision.offer(revision, shape), Offer::Staged(_)) {
                n += 1;
            }
        }
        n
    }

    /// The step boundary: the staged collision proxies committed and sent to the stone's world,
    /// applied before its next step; then the world runs until it rests (at most ten seconds).
    fn boundary(&mut self, published: usize) -> Option<Swapped> {
        let mut replaced = Vec::new();
        for (key, p) in self.published.iter_mut() {
            let before = p.collision.active().map(|(g, s)| (g.source, s.clone()));
            let Some(g) = p.collision.commit() else {
                continue;
            };
            let shape = p.collision.active().and_then(|(_, s)| s.clone());
            if let Some((source, old)) = before {
                replaced.push((*key, source, old));
            }
            self.domain.push(WorldCmd::SetSupport {
                id: static_id(*key),
                revision: g.source,
                shape,
            });
        }
        let due = self.domain.next_due()?;
        self.domain.advance_to(due);
        let w = self.domain.world();
        let swapped = Swapped {
            tick: w.tick(),
            reports: w.support_reports().to_vec(),
        };
        if !replaced.is_empty() {
            self.replaced = replaced;
        }
        let active = self
            .published
            .values()
            .filter(|p| matches!(p.collision.active(), Some((_, Some(_)))))
            .count();
        self.said = format!(
            "Edit {}: {published} bricks published · render at once, collision at step {} · {active} proxies in use",
            self.revision, swapped.tick
        );
        self.domain.advance_to(due.saturating_add(SETTLE_NS));
        Some(swapped)
    }

    /// An edit of the block: applied, the bricks it reached extracted again and published, the
    /// collision proxies swapped at the next step boundary.
    fn change(&mut self, edit: Edit) -> Option<Swapped> {
        self.field.apply(edit);
        self.revision += 1;
        self.products.update(&mut self.field);
        let n = self.publish();
        self.boundary(n)
    }

    /// The block's first products, and the stone dropped onto it.
    fn shape(&mut self) -> String {
        self.products.rebuild(&mut self.field);
        self.revision = 1;
        let n = self.publish();
        self.domain.push(WorldCmd::AddBody {
            row: STONE,
            spec: BodySpec {
                pose: Pose {
                    pos: [
                        f64::from(WIDTH) * UNITS * 0.5,
                        f64::from(WIDTH) * UNITS * 0.5,
                        f64::from(HEIGHT) * UNITS + STONE_DEPTH * 0.5 + 6.0,
                    ],
                    rot: Pose::IDENTITY_ROT,
                    scale: 1.0,
                },
                size: [STONE_SIDE, STONE_SIDE],
                kind: BodyKind::Dynamic,
                group: None,
                record: None,
                source: None,
                flags: 0,
            },
        });
        self.boundary(n);
        match self.resting() {
            Some(true) => "The stone fell onto the block and sleeps on it".to_string(),
            _ => "The stone has not come to rest on the block yet".to_string(),
        }
    }

    /// Whether the stone sleeps in contact with its support (`None`: no stone).
    fn resting(&self) -> Option<bool> {
        let (pose, asleep) = self.stone()?;
        let gap = self
            .support_top(pose.pos[0], pose.pos[1])
            .map(|t| pose.pos[2] - STONE_DEPTH * 0.5 - t);
        Some(asleep && gap.is_some_and(|g| g.abs() < CONTACT))
    }

    /// The stone's position and the support top under it, for an edit there.
    fn under_stone(&self) -> Option<(Pose, f64)> {
        let (pose, _) = self.stone()?;
        let top = self
            .support_top(pose.pos[0], pose.pos[1])
            .unwrap_or(pose.pos[2] - STONE_DEPTH * 0.5);
        Some((pose, top))
    }

    /// A square hollow under the stone: its support goes, it wakes and comes to rest on the
    /// hollow's floor.
    fn carve(&mut self) -> String {
        let Some((before, top)) = self.under_stone() else {
            return "There is no stone.".to_string();
        };
        let Some(swapped) = self.change(Edit {
            op: Op::Subtract,
            shape: Shape::Box {
                centre: metres(before.pos[0], before.pos[1], top),
                half: metres(HOLLOW, HOLLOW, CARVE_DEPTH),
            },
        }) else {
            return "No brick changed under the stone".to_string();
        };
        let woke = swapped.reports.iter().any(|r| r.woke.contains(&STONE));
        let Some((after, asleep)) = self.stone() else {
            return "There is no stone.".to_string();
        };
        let gap = self
            .support_top(after.pos[0], after.pos[1])
            .map(|t| after.pos[2] - STONE_DEPTH * 0.5 - t);
        let fell = before.pos[2] - after.pos[2];
        if !woke {
            "The swap did not wake the stone".to_string()
        } else if !asleep {
            "Woke at the swap · still moving".to_string()
        } else {
            match gap {
                Some(g) if g.abs() < CONTACT => format!(
                    "Woke at the swap · asleep again in contact with the new support · fell {fell:.2} cm"
                ),
                Some(g) => format!("Woke at the swap · asleep {g:.2} cm from its support"),
                None => "Woke at the swap · no support under it".to_string(),
            }
        }
    }

    /// The support under the stone lowered by 0.2 mm: less than the contact tolerance, so the
    /// stone stays asleep where it is.
    fn shave(&mut self) -> String {
        let Some((before, top)) = self.under_stone() else {
            return "There is no stone.".to_string();
        };
        let Some(swapped) = self.change(Edit {
            op: Op::Subtract,
            shape: Shape::Box {
                centre: metres(before.pos[0], before.pos[1], top - SHAVE_BY + CARVE_DEPTH),
                half: metres(HOLLOW, HOLLOW, CARVE_DEPTH),
            },
        }) else {
            return "No brick changed under the stone".to_string();
        };
        let woke = swapped.reports.iter().any(|r| r.woke.contains(&STONE));
        let kept: Vec<&SupportReport> = swapped
            .reports
            .iter()
            .filter(|r| r.kept.contains(&STONE))
            .collect();
        let moved = kept.iter().map(|r| r.moved).fold(0.0, f64::max);
        let Some((after, asleep)) = self.stone() else {
            return "There is no stone.".to_string();
        };
        if woke {
            "The stone woke: its support moved more than the tolerance".to_string()
        } else if kept.is_empty() {
            "No proxy under the stone changed".to_string()
        } else if asleep && after.pos == before.pos {
            format!(
                "Stayed asleep where it was · its support moved {moved:.3} cm, under the {SUPPORT_TOLERANCE:.1} cm tolerance"
            )
        } else {
            "Stayed asleep, but the stone moved".to_string()
        }
    }

    /// The proxies the last swap replaced, sent again as a bake finishing late would: refused by
    /// the products and at the step; none becomes active and the stone does not move.
    fn late(&mut self) -> String {
        if self.replaced.is_empty() {
            return "No earlier proxy yet: carve or shave first.".to_string();
        }
        let before = self.stone();
        let replaced = self.replaced.clone();
        let mut by_products = 0usize;
        for (key, source, shape) in &replaced {
            if let Some(p) = self.published.get_mut(key)
                && matches!(
                    p.collision.offer(*source, shape.clone()),
                    Offer::Obsolete { .. }
                )
            {
                by_products += 1;
            }
            self.domain.push(WorldCmd::SetSupport {
                id: static_id(*key),
                revision: *source,
                shape: shape.clone(),
            });
        }
        let Some(due) = self.domain.next_due() else {
            return "The late proxies found no step boundary".to_string();
        };
        self.domain.advance_to(due);
        let w = self.domain.world();
        let tick = w.tick();
        let at_step = w.support_reports().iter().filter(|r| !r.accepted).count();
        self.domain.advance_to(due.saturating_add(SECOND_NS));
        let w = self.domain.world();
        let became = replaced
            .iter()
            .filter(|(key, source, _)| {
                w.support(static_id(*key))
                    .and_then(|s| s.active)
                    .is_none_or(|a| a <= *source)
            })
            .count();
        let still = matches!(
            (before, self.stone()),
            (Some((p, true)), Some((q, true))) if p.pos == q.pos
        );
        let source = replaced.iter().map(|r| r.1).max().unwrap_or(0);
        if became == 0 && at_step == replaced.len() && still {
            format!(
                "Late proxies refused · none became active · the stone did not move · edit {source}: {by_products} by the products, {at_step} at step {tick}"
            )
        } else {
            format!(
                "A late proxy got through: {became} active, {at_step} of {} refused at the step",
                replaced.len()
            )
        }
    }

    /// The stone in words.
    fn body(&self) -> String {
        let Some((pose, asleep)) = self.stone() else {
            return "No stone.".to_string();
        };
        let z = pose.pos[2];
        let state = if asleep { "Asleep" } else { "Awake" };
        match self
            .support_top(pose.pos[0], pose.pos[1])
            .map(|t| z - STONE_DEPTH * 0.5 - t)
        {
            Some(g) if g.abs() < CONTACT => format!("{state} on its support · {z:.2} cm up"),
            Some(g) => format!("{state} · {g:.2} cm above its support · {z:.2} cm up"),
            None => format!("{state} · no support under it · {z:.2} cm up"),
        }
    }

    /// The side view's columns along the stone's row, from the render products.
    fn profile(&self) -> Profile {
        let stone = self.stone();
        let y = stone.map_or(f64::from(WIDTH) * UNITS * 0.5, |(p, _)| p.pos[1]);
        let mut tops = vec![0.0f32; COLUMNS];
        for p in self.published.values() {
            let Some((_, Some(mesh))) = p.render.active() else {
                continue;
            };
            for v in &mesh.vertices {
                let (vx, vy) = (f64::from(v.pos[0]) * UNITS, f64::from(v.pos[1]) * UNITS);
                if (vy - y).abs() > 0.5 || vx < 0.0 {
                    continue;
                }
                let column = vx.floor() as usize;
                if let Some(t) = tops.get_mut(column) {
                    *t = t.max(v.pos[2] * UNITS as f32);
                }
            }
        }
        Profile {
            tops,
            stone: stone.map(|(p, asleep)| {
                (
                    p.pos[0] as f32,
                    (p.pos[2] - STONE_DEPTH * 0.5) as f32,
                    asleep,
                )
            }),
        }
    }

    fn status(&self) -> String {
        let w = self.domain.world();
        format!(
            "{} bricks with a surface · {} collision proxies in the stone's world · step {}",
            self.products.bricks().len(),
            w.static_counts().0,
            w.tick()
        )
    }
}

/// A job's work: the act on the bench (a new one to shape).
fn work(bench: Option<Box<Bench>>, act: Act) -> Done {
    let mut b = bench.unwrap_or_else(|| Box::new(Bench::new()));
    let check = match act {
        Act::Shape => b.shape(),
        Act::Carve => b.carve(),
        Act::Shave => b.shave(),
        Act::Late => b.late(),
    };
    Done {
        status: b.status(),
        support: b.said.clone(),
        body: b.body(),
        check,
        profile: b.profile(),
        bench: b,
    }
}

/// Starts `act` as a job, unless one is running.
fn run(w: &mut World, stone: &Rc<Stone>, act: Act) {
    if stone.inert {
        return;
    }
    if stone.busy.get() {
        w.set(stone.check, Arc::from(BUSY));
        return;
    }
    let bench = stone.bench.borrow_mut().take();
    if bench.is_none() && act != Act::Shape {
        w.set(stone.check, Arc::from(BUSY));
        return;
    }
    stone.busy.set(true);
    w.set(stone.check, Arc::from("Working…"));
    let s = stone.clone();
    w.job(
        move || work(bench, act),
        move |w: &mut World, done: Done| settle(w, &s, done),
    );
}

/// A job's result taken in, on the Content thread.
fn settle(w: &mut World, stone: &Rc<Stone>, done: Done) {
    *stone.bench.borrow_mut() = Some(done.bench);
    stone.busy.set(false);
    w.set(stone.status, Arc::from(done.status));
    w.set(stone.support, Arc::from(done.support));
    w.set(stone.body, Arc::from(done.body));
    w.set(stone.check, Arc::from(done.check));
    w.set(stone.profile, Arc::new(done.profile));
}

/// Declares item `item` as a Resting stone; false for another kind.
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    _settings: &[(Text, Value)],
    _pid: Pid,
    _ws: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let root = w.rt.root();
    let inert = w.is_inert(item);
    let stone = w.within(root, |w| {
        Rc::new(Stone {
            item,
            bench: RefCell::new(None),
            busy: Cell::new(false),
            inert,
            status: w.signal(Arc::<str>::from("Shaping the block…")),
            support: w.signal(Arc::<str>::from("No support yet.")),
            body: w.signal(Arc::<str>::from("The stone waits above the block.")),
            check: w.signal(Arc::<str>::from("Nothing checked yet.")),
            profile: w.signal(Arc::new(Profile::default())),
        })
    });
    if w.ext::<Stones>().is_none() {
        w.set_ext(Rc::new(Stones::default()));
    }
    if let Some(s) = w.ext::<Stones>() {
        s.0.borrow_mut().push(stone.clone());
    }
    w.add_item(item, title, builder(stone.clone()));
    if inert {
        w.set(
            stone.status,
            Arc::from("A stone asleep on a block 40 cm wide at one-centimetre samples."),
        );
    } else {
        run(w, &stone, Act::Shape);
    }
    true
}

/// Items removed: their stones go.
pub fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(s) = w.ext::<Stones>() {
        s.0.borrow_mut()
            .retain(|stone| !items.contains(&stone.item));
    }
}

/// The builder of a Resting stone.
fn builder(stone: Rc<Stone>) -> Builder {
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
            "A stone asleep on a block 40 cm wide. Each change publishes the bricks' render and collision products apart; the stone's world takes a new collision proxy only at a step.",
        );

        // The side view: the block's top along the stone's row, and the stone.
        let view = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle {
                dir: Dir::Free,
                ..LayoutStyle::default()
            }
            .fixed(VIEW_SIZE, VIEW_SIZE),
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
        let profile = stone.profile;
        w.effect(move |w| {
            let p = w.get(profile);
            w.untrack(|w| {
                for (i, &top) in p.tops.iter().enumerate() {
                    let h = (top * PX).clamp(0.0, VIEW_SIZE);
                    if h <= 0.0 {
                        continue;
                    }
                    w.node(
                        view,
                        NodeKind::Box,
                        LayoutStyle {
                            free_pos: [i as f32 * PX, VIEW_SIZE - h],
                            ..LayoutStyle::default().fixed(PX, h)
                        },
                        Visual {
                            fill: CLAY,
                            ..Visual::NONE
                        },
                    );
                }
                if let Some((x, bottom, asleep)) = p.stone {
                    let side = STONE_SIDE as f32 * PX;
                    let tall = STONE_DEPTH as f32 * PX;
                    let left = ((x - STONE_SIDE as f32 * 0.5) * PX).clamp(0.0, VIEW_SIZE - side);
                    let up = (VIEW_SIZE - (bottom * PX + tall)).clamp(0.0, VIEW_SIZE - tall);
                    w.node(
                        view,
                        NodeKind::Box,
                        LayoutStyle {
                            free_pos: [left, up],
                            ..LayoutStyle::default().fixed(side, tall)
                        },
                        Visual {
                            fill: if asleep {
                                rgba(96, 104, 120, 255)
                            } else {
                                rgba(214, 120, 48, 255)
                            },
                            border: 1.0,
                            border_colour: look::INK,
                            ..Visual::NONE
                        },
                    );
                }
            });
        });

        // The controls.
        let line = look::row(w, frame, 6.0);
        let s = stone.clone();
        look::button(w, line, CARVE, move |w| run(w, &s, Act::Carve));
        let s = stone.clone();
        look::button(w, line, SHAVE, move |w| run(w, &s, Act::Shave));
        let s = stone.clone();
        look::button(w, line, LATE, move |w| run(w, &s, Act::Late));

        let (status, support, body, check) = (stone.status, stone.support, stone.body, stone.check);
        look::status(w, frame, STATUS, move |w| w.get(status));
        look::status(w, frame, SUPPORT, move |w| w.get(support));
        look::status(w, frame, BODY, move |w| w.get(body));
        look::status(w, frame, CHECK, move |w| w.get(check));
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shaped bench: the stone asleep on the block's top.
    fn shaped() -> Bench {
        let mut b = Bench::new();
        assert_eq!(b.shape(), "The stone fell onto the block and sleeps on it");
        b
    }

    #[test]
    fn brick_ids_differ_and_kinds_are_told_apart() {
        assert_ne!(
            static_id(BrickKey([1, 2, 3])),
            static_id(BrickKey([3, 2, 1]))
        );
        assert_ne!(
            static_id(BrickKey([-1, 0, 0])),
            static_id(BrickKey([1, 0, 0]))
        );
        assert!(is_kind(KIND) && !is_default(KIND) && !is_kind("laboratory.clay"));
    }

    #[test]
    fn carving_under_the_sleeping_stone_wakes_it_onto_the_hollows_floor() {
        let mut b = shaped();
        let (before, _) = b.stone().expect("the stone");
        assert!(
            (before.pos[2] - 24.0).abs() < CONTACT,
            "on the top: {before:?}"
        );
        assert!(
            b.body().starts_with("Asleep on its support"),
            "{}",
            b.body()
        );
        let check = b.carve();
        assert!(
            check.starts_with("Woke at the swap · asleep again in contact with the new support"),
            "{check}"
        );
        let (after, asleep) = b.stone().expect("the stone");
        assert!(asleep);
        assert!(
            (after.pos[2] - 19.0).abs() < CONTACT,
            "on the hollow's floor: {after:?}"
        );
        assert!(b.said.starts_with("Edit 2: "), "{}", b.said);
        // The render products show the floor under the stone.
        let top = b.support_top(after.pos[0], after.pos[1]).expect("a floor");
        assert!((top - 15.0).abs() < 0.01, "{top}");
        // The proxies the carve replaced, sent late, are refused.
        let late = b.late();
        assert!(
            late.starts_with("Late proxies refused · none became active · the stone did not move"),
            "{late}"
        );
    }

    #[test]
    fn shaving_less_than_the_tolerance_leaves_the_stone_asleep_where_it_was() {
        let mut b = shaped();
        assert_eq!(b.late(), "No earlier proxy yet: carve or shave first.");
        let check = b.shave();
        assert!(check.starts_with("Stayed asleep where it was"), "{check}");
        let top = b.support_top(20.0, 20.0).expect("the top");
        assert!((top - (20.0 - SHAVE_BY)).abs() < 0.002, "{top}");
        let late = b.late();
        assert!(
            late.starts_with("Late proxies refused · none became active · the stone did not move"),
            "{late}"
        );
        let p = b.profile();
        assert_eq!(p.tops.len(), COLUMNS);
        assert!(p.stone.is_some_and(|(_, _, asleep)| asleep));
    }
}
