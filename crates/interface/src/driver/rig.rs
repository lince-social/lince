//! The Rigged arm: the Laboratory's deformation editor for a surface bound to a rig (stage 038,
//! contract 11's D11.1, [`lince_world::skin`]). The fixture arm (five joints, a tube with two
//! digits, an elbow corrective and a bracelet), placed from the Laboratory's shelf ("Rigged arm")
//! or the store.
//!
//! - **Its data**: the rig, the bind and the current surface (with its topology edits), the
//!   pose (runtime state, never saved into the bind), the last valid deformation, and the one
//!   store of accepted rig and bind revisions ([`accepted`]) in a folder named by the placement.
//! - **Its rows**: the heading and "Remove"; the "Deformation view" (the arm seen from the side:
//!   one dot per vertex, darker for more of the chosen joint's weight, the chosen region in blue,
//!   the bracelet as a ring and the moving bounds as a box); "Joint", "Bend 15°", "Unbend 15°",
//!   "Rest pose"; "Region", "More weight", "Less weight", "Corrective"; "Accept bind", "Reload",
//!   "Check clip bounds"; "Insert an edge loop", "Bridge the fingers", "Lengthen the forearm",
//!   "Restore surface"; "Next choice", "Accept repair"; the status lines.
//! - **Its handlers**: edits, poses and checks run at once (the fixture is small); accepting and
//!   reloading run as jobs, one at a time. A changed rig or topology makes the bind stale: the
//!   view keeps the last valid result, the bind line offers the repair, and nothing is remapped
//!   until "Accept repair" (an ambiguous vertex needs "Next choice" first).

pub mod accepted;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeKind, Role, Semantics};
use lince_content::style::{Dir, LayoutStyle, Sizing, Visual, rgba};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_workspace::model::StoreGroup;
use lince_world::math::Vec3;
use lince_world::skin::bind::weight_of;
use lince_world::skin::bounds::{Aabb, JointSpheres};
use lince_world::skin::fixture::{self, Arm, Shape};
use lince_world::skin::gpu::Budget;
use lince_world::skin::topology::{self, Match, Offer, State};
use lince_world::skin::{Bind, Deformed, Pose, Rig};

use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "laboratory.rig";
/// The workspace setting of its seeding (it has no default elements).
pub const SEEDED: &str = "laboratory.rig.seeded";
pub const TITLE: &str = "Rigged arm";
pub const STATUS: &str = "Rigged arm status";
pub const WEIGHTS: &str = "Rigged arm weights";
pub const REGION: &str = "Rigged arm region";
pub const BIND: &str = "Rigged arm bind";
pub const CHOICE: &str = "Rigged arm choice";
pub const REPAIR: &str = "Rigged arm repair";
pub const STORE: &str = "Rigged arm store";
pub const BUDGET: &str = "Rigged arm budget";
pub const BOUNDS: &str = "Rigged arm bounds";
pub const VIEW: &str = "Deformation view";
const REMOVE: &str = "Remove this Castle from the workspace";

/// The view: a square of this many px showing 1.6 m around the shoulder.
const VIEW_PX: f32 = 320.0;
const HALF_M: f32 = 0.8;
const DOT: f32 = 4.0;
const BRACELET_PX: f32 = 14.0;
const BEND_STEP: f32 = 15.0;
const WEIGHT_STEP: f32 = 0.1;
const BUSY: &str = "Busy: the store is still answering.";

/// The store's entry.
pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "A rigged arm with a bound surface: edit weights, pose a joint, change the topology and repair the bind, and check its bounds over a clip.",
    size: [640.0, 1_000.0],
    group: StoreGroup::Castles,
};

/// The Rigged arm on the component seam.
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

/// The Laboratory shelf's "Rigged arm": one placed at the centre of the view.
pub fn place(w: &mut World) {
    if !crate::store::add_item(w, KIND) {
        w.notices
            .push(Arc::from("The Rigged arm could not be placed here."));
    }
}

/// One dot of the view.
#[derive(Clone, Debug, PartialEq)]
struct Dot {
    at: [f32; 2],
    fill: u32,
}

/// What the view shows.
#[derive(Clone, Debug, Default, PartialEq)]
struct View {
    dots: Vec<Dot>,
    bracelet: Option<[f32; 2]>,
    /// The moving bounds: x, y, width, height in px.
    bounds: Option<[f32; 4]>,
}

/// The editor's state.
struct Editing {
    rig: Rig,
    bind: Bind,
    arm: Arm,
    pose: Pose,
    corrective: bool,
    joint: usize,
    region: usize,
    /// The chosen candidate for ambiguous vertices; `None` until a person chooses.
    choice: Option<usize>,
    /// The last valid deformation and the rest positions it started from.
    last: Option<(Deformed, Vec<Vec3>, Option<Aabb>)>,
}

/// Every line and label, computed together.
struct Lines {
    status: String,
    weights: String,
    region: String,
    bind: String,
    choice: String,
    budget: String,
    joint: String,
    ring: String,
    corrective: String,
    view: View,
}

/// The view's px for a point of the rig's side (x right, y up).
fn project(p: Vec3) -> [f32; 2] {
    let scale = VIEW_PX / (2.0 * HALF_M);
    [
        ((p.x + HALF_M) * scale).clamp(0.0, VIEW_PX - DOT),
        ((HALF_M - p.y) * scale).clamp(0.0, VIEW_PX - DOT),
    ]
}

impl Editing {
    fn fixture() -> Result<Editing, String> {
        let rig = fixture::rig();
        let arm = fixture::arm();
        let bind = fixture::bind(&rig, &arm).map_err(|e| e.to_string())?;
        let region = arm
            .rings
            .iter()
            .position(|r| r.tube == fixture::Tube::Arm && (r.x - 0.30).abs() < 1e-6)
            .unwrap_or(0);
        Ok(Editing {
            pose: Pose::rest(rig.len()),
            rig,
            bind,
            arm,
            corrective: true,
            joint: usize::from(fixture::ELBOW),
            region,
            choice: None,
            last: None,
        })
    }

    fn gains(&self) -> [f32; 1] {
        [if self.corrective { 1.0 } else { 0.0 }]
    }

    fn state(&self) -> State {
        topology::check(&self.bind, &self.rig, &self.arm.surface)
    }

    fn joint_name(&self, joint: usize) -> String {
        self.rig
            .joints
            .get(joint)
            .map_or_else(|| format!("joint {joint}"), |j| j.name.clone())
    }

    fn ring_label(&self) -> String {
        self.arm
            .rings
            .get(self.region)
            .map_or_else(|| "no region".to_string(), fixture::Ring::label)
    }

    fn region_vertices(&self) -> Vec<u32> {
        self.arm
            .rings
            .get(self.region)
            .map(|r| r.vertices.clone())
            .unwrap_or_default()
    }

    /// The candidates of the first ambiguous vertex of an offer.
    fn ambiguous(offer: &Offer) -> Option<(u32, Vec<u16>)> {
        let v = *offer.ambiguous().first()?;
        match offer.matches.get(v as usize)? {
            Match::Ambiguous(c) => Some((v, c.iter().map(|c| c.influences[0].joint).collect())),
            _ => None,
        }
    }

    fn lines(&mut self) -> Lines {
        let state = self.state();
        let current = state == State::Current;
        if current
            && let Ok(d) = self
                .bind
                .deform(&self.rig, &self.arm.surface, &self.pose, &self.gains())
        {
            let bounds =
                JointSpheres::of(&self.bind, &self.rig, &self.arm.surface).bounds(&d.joints);
            self.last = Some((d, self.arm.surface.positions.clone(), bounds));
        }
        let n = self.arm.surface.positions.len();
        let status = format!(
            "{} joints · {} vertices · {} influences · {} morph · {} attachment · rig {} · bind {}",
            self.rig.len(),
            n,
            self.bind.influence_count(),
            self.bind.morphs.len(),
            self.bind.attachments.len(),
            self.rig.revision().short(),
            self.bind.revision().short()
        );
        let region = self.region_vertices();
        let joint = u16::try_from(self.joint).unwrap_or(0);
        let weights = if current {
            let infs: Vec<_> = region
                .iter()
                .filter_map(|&v| self.bind.influences.get(v as usize))
                .collect();
            match infs.first() {
                None => format!("{}: no vertices", self.ring_label()),
                Some(first) => {
                    let mut held: Vec<_> = first.iter().filter(|x| x.weight > 0.0).collect();
                    held.sort_by_key(|x| x.joint);
                    let listed: Vec<String> = held
                        .iter()
                        .map(|x| {
                            format!("{} {:.2}", self.joint_name(usize::from(x.joint)), x.weight)
                        })
                        .collect();
                    let varies = infs
                        .iter()
                        .any(|i| !lince_world::skin::bind::same_influences(i, first, 1e-4));
                    format!(
                        "{}: {}{}",
                        self.ring_label(),
                        listed.join(" · "),
                        if varies {
                            " (varies across the region)"
                        } else {
                            ""
                        }
                    )
                }
            }
        } else {
            format!(
                "{}: the weights wait for the bind's repair",
                self.ring_label()
            )
        };
        let bend = self.pose.bend(self.joint, fixture::BEND_AXIS);
        let region_line = match &self.last {
            None => "Nothing deformed yet.".to_string(),
            Some((d, rest, _)) => {
                let (moved, _, most) = d.moved(rest, 1e-6);
                let sel = if current && !region.is_empty() {
                    let total: f32 = region
                        .iter()
                        .filter_map(|&v| {
                            Some((*d.positions.get(v as usize)? - *rest.get(v as usize)?).length())
                        })
                        .sum();
                    total / region.len() as f32
                } else {
                    0.0
                };
                let cw = d.morph_weights.first().copied().unwrap_or(0.0);
                let bracelet = d
                    .attachments
                    .first()
                    .map(|x| {
                        format!(
                            " · bracelet at {:.2}, {:.2} m",
                            x.translation.x, x.translation.y
                        )
                    })
                    .unwrap_or_default();
                format!(
                    "{} at {:.0}° · {} of {} vertices moved, most {:.1} cm · the region moved {:.1} cm · corrective {:.2}{}{}",
                    self.joint_name(self.joint),
                    bend,
                    moved,
                    rest.len(),
                    most * 100.0,
                    sel * 100.0,
                    cw,
                    bracelet,
                    if current {
                        ""
                    } else {
                        " · the last valid result, kept while the bind is stale"
                    }
                )
            }
        };
        let bind_line = match &state {
            State::Current => format!(
                "Current: bound to rig {} and topology {}",
                self.bind.rig.short(),
                self.bind.topology.short()
            ),
            State::Invalid(e) => format!("Invalid: {e}"),
            State::StaleRig { bound, now } => format!(
                "Stale: the rig changed ({} → {}). Repair offered: rebind, keeping the weights. Showing the last valid result.",
                bound.short(),
                now.short()
            ),
            State::StaleTopology { bound, now, offer } => {
                let (far, ambiguous) = (offer.far().len(), offer.ambiguous().len());
                if far > 0 {
                    format!(
                        "Stale: {far} vertices are farther than {:.0} cm from the bound surface, so no repair is offered for them ({} → {}).",
                        topology::REACH * 100.0,
                        bound.short(),
                        now.short()
                    )
                } else if ambiguous > 0 {
                    format!(
                        "Ambiguous: {ambiguous} vertex is equally near differently weighted places; choose, then accept the repair. Showing the last valid result ({} → {}).",
                        bound.short(),
                        now.short()
                    )
                } else {
                    format!(
                        "Stale: the topology changed ({} → {}). Repair offered: {} vertices kept, {} between old vertices. Showing the last valid result.",
                        bound.short(),
                        now.short(),
                        offer.same(),
                        offer.between()
                    )
                }
            }
        };
        let choice = match &state {
            State::StaleTopology { offer, .. } => match Self::ambiguous(offer) {
                None => "No choice needed.".to_string(),
                Some((v, joints)) => match self.choice {
                    None => format!(
                        "Choose for vertex {v}: {}",
                        joints
                            .iter()
                            .map(|&j| self.joint_name(usize::from(j)))
                            .collect::<Vec<_>>()
                            .join(" or ")
                    ),
                    Some(k) => {
                        let k = k % joints.len().max(1);
                        let name = joints
                            .get(k)
                            .map_or_else(String::new, |&j| self.joint_name(usize::from(j)));
                        format!("{name} ({} of {}) for vertex {v}", k + 1, joints.len())
                    }
                },
            },
            _ => "No choice needed.".to_string(),
        };
        let b = Budget::of(&self.bind, &self.arm.surface);
        let budget = format!(
            "Bytes per skinned vertex: {} on the GPU ({} rest, {} influences, {} posed) · {:.1} with {} morph offsets and the {}-joint palette",
            b.gpu_per_vertex(),
            Budget::REST,
            Budget::SKIN,
            Budget::POSED,
            b.all_per_vertex(),
            b.morph_offsets,
            b.joints
        );
        let view = match &self.last {
            None => View::default(),
            Some((d, _, bounds)) => View {
                dots: d
                    .positions
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let selected = current && region.contains(&(i as u32));
                        let w = if current {
                            self.bind
                                .influences
                                .get(i)
                                .map_or(0.0, |inf| weight_of(inf, joint))
                        } else {
                            0.0
                        };
                        Dot {
                            at: project(*p),
                            fill: if selected {
                                rgba(40, 110, 220, 255)
                            } else {
                                rgba(170, 70, 50, (70.0 + w * 185.0) as u8)
                            },
                        }
                    })
                    .collect(),
                bracelet: d.attachments.first().map(|x| {
                    let [px, py] = project(x.translation);
                    let r = (BRACELET_PX - DOT) * 0.5;
                    [(px - r).max(0.0), (py - r).max(0.0)]
                }),
                bounds: bounds.map(|b| {
                    let [x0, y0] = project(Vec3::new(b.min.x, b.max.y, 0.0));
                    let [x1, y1] = project(Vec3::new(b.max.x, b.min.y, 0.0));
                    [x0, y0, (x1 - x0 + DOT).max(1.0), (y1 - y0 + DOT).max(1.0)]
                }),
            },
        };
        Lines {
            status,
            weights,
            region: region_line,
            bind: bind_line,
            choice,
            budget,
            joint: format!("Joint: {}", self.joint_name(self.joint)),
            ring: format!("Region: {}", self.ring_label()),
            corrective: format!("Corrective: {}", if self.corrective { "on" } else { "off" }),
            view,
        }
    }

    /// Every pose of the fixture clip deformed and checked against the moving bounds.
    fn check_clip(&self) -> String {
        if self.state() != State::Current {
            return "Repair the bind before checking the clip.".to_string();
        }
        let spheres = JointSpheres::of(&self.bind, &self.rig, &self.arm.surface);
        let clip = fixture::clip(&self.rig);
        let mut outside = 0;
        let mut least = f32::INFINITY;
        let mut ratio = 0.0f64;
        let mut frames = 0usize;
        for pose in &clip {
            let mut left = false;
            for gains in [[0.0f32], [1.0]] {
                let Ok(d) = self.bind.deform(&self.rig, &self.arm.surface, pose, &gains) else {
                    left = true;
                    continue;
                };
                let Some(b) = spheres.bounds(&d.joints) else {
                    left = true;
                    continue;
                };
                for p in &d.positions {
                    least = least.min(b.margin(*p));
                    if !b.contains(*p) {
                        left = true;
                    }
                }
                if let Some(tight) = Aabb::around(d.positions.iter().copied())
                    && tight.volume() > 0.0
                {
                    ratio += f64::from(b.volume() / tight.volume());
                    frames += 1;
                }
            }
            if left {
                outside += 1;
            }
        }
        if outside > 0 {
            return format!(
                "{outside} of {} poses of the fixture clip leave the bounds",
                clip.len()
            );
        }
        format!(
            "All {} poses of the fixture clip inside the bounds · {} joint spheres · least margin {:.1} mm · the bounds hold {:.1} × the tightest box's volume on average",
            clip.len(),
            spheres.spheres.iter().flatten().count(),
            least * 1000.0,
            if frames > 0 {
                ratio / frames as f64
            } else {
                0.0
            }
        )
    }

    /// The surface with `shape`'s topology edits.
    fn reshape(&mut self, shape: Shape) {
        self.arm = fixture::arm_shaped(shape);
        self.region = self.region.min(self.arm.rings.len().saturating_sub(1));
        self.choice = None;
    }

    /// Accepts the offered repair (a person asked): rebinding to an edited rig, or carrying the
    /// bind to the changed topology with the choices made.
    fn repair(&mut self) -> String {
        match self.state() {
            State::Current => "Nothing to repair: the bind is current.".to_string(),
            State::Invalid(e) => format!("Refused: {e}"),
            State::StaleRig { .. } => match self.bind.rebound(&self.rig) {
                Ok(b) => {
                    self.bind = b;
                    "Rebound: the weights stay, the bind frames are the edited rig's.".to_string()
                }
                Err(e) => format!("Refused: {e}"),
            },
            State::StaleTopology { offer, .. } => {
                let mut choices = Vec::new();
                if let Some(k) = self.choice {
                    for v in offer.ambiguous() {
                        if let Some(Match::Ambiguous(c)) = offer.matches.get(v as usize) {
                            choices.push((v, k % c.len().max(1)));
                        }
                    }
                }
                let chosen = choices.len();
                match topology::repair(&self.bind, &self.rig, &self.arm.surface, &offer, &choices) {
                    Ok(b) => {
                        self.bind = b;
                        self.choice = None;
                        format!(
                            "Repaired: {} vertices kept, {} between old vertices, {chosen} chosen",
                            offer.same(),
                            offer.between()
                        )
                    }
                    Err(topology::RepairError::Ambiguous(v)) => format!(
                        "Refused: choose for every ambiguous vertex first ({} without a choice)",
                        v.len()
                    ),
                    Err(e) => format!("Refused: {e}"),
                }
            }
        }
    }
}

/// One Rigged arm, kept for its item.
struct RigArm {
    item: ItemId,
    inert: bool,
    dir: PathBuf,
    busy: Cell<bool>,
    edit: RefCell<Option<Editing>>,
    status: Signal<Arc<str>>,
    weights: Signal<Arc<str>>,
    region: Signal<Arc<str>>,
    bind: Signal<Arc<str>>,
    choice: Signal<Arc<str>>,
    repair: Signal<Arc<str>>,
    store: Signal<Arc<str>>,
    budget: Signal<Arc<str>>,
    bounds: Signal<Arc<str>>,
    joint: Signal<Arc<str>>,
    ring: Signal<Arc<str>>,
    corrective: Signal<Arc<str>>,
    view: Signal<Arc<View>>,
}

/// The arms declared.
#[derive(Default)]
struct RigArms(RefCell<Vec<Rc<RigArm>>>);

/// Declares item `item` as a Rigged arm; false for another kind.
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    _settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let root = w.rt.root();
    let inert = w.is_inert(item);
    let editing = Editing::fixture();
    let first = match &editing {
        Ok(_) => "Binding the arm…".to_string(),
        Err(e) => format!("The fixture arm did not bind: {e}"),
    };
    let arm = w.within(root, |w| {
        let text = |w: &mut World, s: &str| w.signal(Arc::<str>::from(s));
        Rc::new(RigArm {
            item,
            inert,
            dir: std::env::temp_dir().join(format!("lince-laboratory-rig-{pid}")),
            busy: Cell::new(false),
            edit: RefCell::new(editing.ok()),
            status: text(w, &first),
            weights: text(w, ""),
            region: text(w, "Nothing deformed yet."),
            bind: text(w, ""),
            choice: text(w, "No choice needed."),
            repair: text(w, "Nothing to repair."),
            store: text(w, "Nothing accepted yet."),
            budget: text(w, ""),
            bounds: text(w, "The fixture clip has not been checked."),
            joint: text(w, "Joint"),
            ring: text(w, "Region"),
            corrective: text(w, "Corrective"),
            view: w.signal(Arc::new(View::default())),
        })
    });
    if w.ext::<RigArms>().is_none() {
        w.set_ext(Rc::new(RigArms::default()));
    }
    if let Some(a) = w.ext::<RigArms>() {
        a.0.borrow_mut().push(arm.clone());
    }
    w.add_item(item, title, builder(arm.clone()));
    refresh(w, &arm);
    true
}

/// Items removed: their arms go.
pub fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(a) = w.ext::<RigArms>() {
        a.0.borrow_mut().retain(|arm| !items.contains(&arm.item));
    }
}

/// Every line computed again from the editor's state.
fn refresh(w: &mut World, arm: &RigArm) {
    let lines = {
        let mut slot = arm.edit.borrow_mut();
        let Some(e) = slot.as_mut() else {
            return;
        };
        e.lines()
    };
    w.set(arm.status, Arc::from(lines.status));
    w.set(arm.weights, Arc::from(lines.weights));
    w.set(arm.region, Arc::from(lines.region));
    w.set(arm.bind, Arc::from(lines.bind));
    w.set(arm.choice, Arc::from(lines.choice));
    w.set(arm.budget, Arc::from(lines.budget));
    w.set(arm.joint, Arc::from(lines.joint));
    w.set(arm.ring, Arc::from(lines.ring));
    w.set(arm.corrective, Arc::from(lines.corrective));
    w.set(arm.view, Arc::new(lines.view));
}

/// Runs `f` on the editor's state (not while inert), then refreshes; `f`'s text, if any, goes to
/// line `to`.
fn edit(
    w: &mut World,
    arm: &RigArm,
    to: Option<Signal<Arc<str>>>,
    f: impl FnOnce(&mut Editing) -> Option<String>,
) {
    if arm.inert {
        return;
    }
    let said = {
        let mut slot = arm.edit.borrow_mut();
        let Some(e) = slot.as_mut() else {
            return;
        };
        f(e)
    };
    if let (Some(line), Some(text)) = (to, said) {
        w.set(line, Arc::from(text));
    }
    refresh(w, arm);
}

fn bend(w: &mut World, arm: &RigArm, by: f32) {
    edit(w, arm, None, |e| {
        let now = e.pose.bend(e.joint, fixture::BEND_AXIS);
        e.pose
            .set_bend(e.joint, fixture::BEND_AXIS, (now + by).clamp(-180.0, 180.0));
        None
    });
}

fn weigh(w: &mut World, arm: &RigArm, by: f32) {
    let to = Some(arm.repair);
    edit(w, arm, to, |e| {
        if e.state() != State::Current {
            return Some("Repair the bind before editing weights.".to_string());
        }
        let region = e.region_vertices();
        let joint = u16::try_from(e.joint).unwrap_or(0);
        let now = region
            .first()
            .and_then(|&v| e.bind.influences.get(v as usize))
            .map_or(0.0, |inf| weight_of(inf, joint));
        match e
            .bind
            .set_weight(&e.rig, &region, joint, (now + by).clamp(0.0, 1.0))
        {
            Ok(_) => None,
            Err(err) => Some(format!("Refused: {err}")),
        }
    });
}

fn reshape(w: &mut World, arm: &RigArm, f: impl FnOnce(&mut Shape)) {
    let to = Some(arm.repair);
    edit(w, arm, to, |e| {
        let mut shape = Shape::of(&e.arm.surface);
        f(&mut shape);
        e.reshape(shape);
        Some("The topology changed: nothing is remapped until the repair is accepted.".to_string())
    });
}

/// Accepts the rig and bind revisions together, as a job.
fn accept(w: &mut World, arm: &Rc<RigArm>) {
    if arm.inert {
        return;
    }
    if arm.busy.get() {
        w.set(arm.store, Arc::from(BUSY));
        return;
    }
    let pair = {
        let slot = arm.edit.borrow();
        let Some(e) = slot.as_ref() else {
            return;
        };
        if e.state() != State::Current {
            None
        } else {
            Some((e.rig.clone(), e.bind.clone()))
        }
    };
    let Some((rig, bind)) = pair else {
        w.set(
            arm.store,
            Arc::from("Refused: the bind is not current; accept the repair first."),
        );
        return;
    };
    arm.busy.set(true);
    let dir = arm.dir.clone();
    let a = arm.clone();
    w.job(
        move || accepted::accept(&dir, &rig, &bind),
        move |w: &mut World, out: Result<accepted::Pair, String>| {
            a.busy.set(false);
            let said = match out {
                Ok(p) => match p.seq {
                    Some(seq) => format!(
                        "Accepted together: rig {} · bind {} · entry {seq} · {} bind revisions kept",
                        p.rig.short(),
                        p.bind.short(),
                        p.kept
                    ),
                    None => format!(
                        "Accepted together already: rig {} · bind {} · {} bind revisions kept",
                        p.rig.short(),
                        p.bind.short(),
                        p.kept
                    ),
                },
                Err(e) => format!("Refused: {e}"),
            };
            w.set(a.store, Arc::from(said));
        },
    );
}

/// Reloads the accepted pair, as a job.
fn reload(w: &mut World, arm: &Rc<RigArm>) {
    if arm.inert {
        return;
    }
    if arm.busy.get() {
        w.set(arm.store, Arc::from(BUSY));
        return;
    }
    arm.busy.set(true);
    let dir = arm.dir.clone();
    let a = arm.clone();
    w.job(
        move || accepted::reload(&dir),
        move |w: &mut World, out: Result<accepted::Loaded, String>| {
            a.busy.set(false);
            let said = match out {
                Ok(loaded) => {
                    let p = loaded.pair;
                    if let Some(e) = a.edit.borrow_mut().as_mut() {
                        let shape = Shape::of(&loaded.bind.reference);
                        e.reshape(shape);
                        e.arm.surface = loaded.bind.reference.clone();
                        e.rig = loaded.rig;
                        e.bind = loaded.bind;
                    }
                    format!(
                        "Reloaded together: rig {} · bind {} · {} bind revisions kept",
                        p.rig.short(),
                        p.bind.short(),
                        p.kept
                    )
                }
                Err(e) => format!("Refused: {e}"),
            };
            w.set(a.store, Arc::from(said));
            refresh(w, &a);
        },
    );
}

/// The builder of a Rigged arm.
fn builder(arm: Rc<RigArm>) -> Builder {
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
            "The arm from the side, shoulder at the centre: darker dots carry more of the chosen joint's weight, the chosen region is blue, the box is the moving bounds.",
        );

        // The deformation view.
        let canvas = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle {
                dir: Dir::Free,
                ..LayoutStyle::default()
            }
            .fixed(VIEW_PX, VIEW_PX),
            Visual {
                fill: rgba(245, 243, 238, 255),
                border: 1.0,
                border_colour: look::INK,
                ..Visual::NONE
            },
        );
        w.semantics(
            canvas,
            Semantics {
                role: Role::Group,
                name: Some(VIEW.into()),
                ..Default::default()
            },
        );
        let view = arm.view;
        w.effect(move |w| {
            let v = w.get(view);
            w.untrack(|w| {
                if let Some([x, y, bw, bh]) = v.bounds {
                    w.node(
                        canvas,
                        NodeKind::Box,
                        LayoutStyle {
                            free_pos: [x, y],
                            ..LayoutStyle::default().fixed(bw, bh)
                        },
                        Visual {
                            fill: 0,
                            border: 1.0,
                            border_colour: rgba(110, 110, 110, 200),
                            ..Visual::NONE
                        },
                    );
                }
                for d in &v.dots {
                    w.node(
                        canvas,
                        NodeKind::Box,
                        LayoutStyle {
                            free_pos: d.at,
                            ..LayoutStyle::default().fixed(DOT, DOT)
                        },
                        Visual {
                            fill: d.fill,
                            ..Visual::NONE
                        },
                    );
                }
                if let Some(at) = v.bracelet {
                    w.node(
                        canvas,
                        NodeKind::Box,
                        LayoutStyle {
                            free_pos: at,
                            ..LayoutStyle::default().fixed(BRACELET_PX, BRACELET_PX)
                        },
                        Visual {
                            fill: 0,
                            border: 2.0,
                            border_colour: rgba(200, 160, 40, 255),
                            radius: BRACELET_PX * 0.5,
                            shadow: None,
                        },
                    );
                }
            });
        });

        // Pose.
        let line = look::row(w, frame, 6.0);
        let (a, label) = (arm.clone(), arm.joint);
        look::bound_button(
            w,
            line,
            "Joint",
            move |w| w.get(label),
            move |w| {
                edit(w, &a, None, |e| {
                    e.joint = (e.joint + 1) % e.rig.len().max(1);
                    None
                })
            },
        );
        let a = arm.clone();
        look::button(w, line, "Bend 15°", move |w| bend(w, &a, BEND_STEP));
        let a = arm.clone();
        look::button(w, line, "Unbend 15°", move |w| bend(w, &a, -BEND_STEP));
        let a = arm.clone();
        look::button(w, line, "Rest pose", move |w| {
            edit(w, &a, None, |e| {
                e.pose = Pose::rest(e.rig.len());
                None
            })
        });

        // Weights, region and the corrective.
        let line = look::row(w, frame, 6.0);
        let (a, label) = (arm.clone(), arm.ring);
        look::bound_button(
            w,
            line,
            "Region",
            move |w| w.get(label),
            move |w| {
                edit(w, &a, None, |e| {
                    e.region = (e.region + 1) % e.arm.rings.len().max(1);
                    None
                })
            },
        );
        let a = arm.clone();
        look::button(w, line, "More weight", move |w| weigh(w, &a, WEIGHT_STEP));
        let a = arm.clone();
        look::button(w, line, "Less weight", move |w| weigh(w, &a, -WEIGHT_STEP));
        let (a, label) = (arm.clone(), arm.corrective);
        look::bound_button(
            w,
            line,
            "Corrective",
            move |w| w.get(label),
            move |w| {
                edit(w, &a, None, |e| {
                    e.corrective = !e.corrective;
                    None
                })
            },
        );

        // The store and the clip.
        let line = look::row(w, frame, 6.0);
        let a = arm.clone();
        look::button(w, line, "Accept bind", move |w| accept(w, &a));
        let a = arm.clone();
        look::button(w, line, "Reload", move |w| reload(w, &a));
        let a = arm.clone();
        look::button(w, line, "Check clip bounds", move |w| {
            let said = a.edit.borrow().as_ref().map(Editing::check_clip);
            if let Some(said) = said {
                w.set(a.bounds, Arc::from(said));
            }
        });

        // Topology and rig edits.
        let line = look::row(w, frame, 6.0);
        let a = arm.clone();
        look::button(w, line, "Insert an edge loop", move |w| {
            reshape(w, &a, |s| s.looped = true)
        });
        let a = arm.clone();
        look::button(w, line, "Bridge the fingers", move |w| {
            reshape(w, &a, |s| s.bridged = true)
        });
        let a = arm.clone();
        look::button(w, line, "Lengthen the forearm", move |w| {
            let to = Some(a.repair);
            edit(w, &a, to, |e| {
                e.rig = fixture::longer_forearm(&e.rig);
                Some("The rig changed: the bind waits for a rebind.".to_string())
            })
        });
        let a = arm.clone();
        look::button(w, line, "Restore surface", move |w| {
            let to = Some(a.repair);
            edit(w, &a, to, |e| {
                let reference = e.bind.reference.clone();
                e.reshape(Shape::of(&reference));
                e.arm.surface = reference;
                Some("The surface is the bound one again.".to_string())
            })
        });

        // The repair.
        let line = look::row(w, frame, 6.0);
        let a = arm.clone();
        look::button(w, line, "Next choice", move |w| {
            edit(w, &a, None, |e| {
                e.choice = Some(e.choice.map_or(0, |k| k + 1));
                None
            })
        });
        let a = arm.clone();
        look::button(w, line, "Accept repair", move |w| {
            let to = Some(a.repair);
            edit(w, &a, to, |e| Some(e.repair()))
        });

        let lines = [
            (STATUS, arm.status),
            (BIND, arm.bind),
            (WEIGHTS, arm.weights),
            (REGION, arm.region),
            (CHOICE, arm.choice),
            (REPAIR, arm.repair),
            (STORE, arm.store),
            (BUDGET, arm.budget),
            (BOUNDS, arm.bounds),
        ];
        for (name, signal) in lines {
            look::status(w, frame, name, move |w| w.get(signal));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editor_edits_poses_repairs_and_checks_the_clip() {
        assert!(is_kind(KIND) && !is_default(KIND) && !is_kind("laboratory.clay"));
        let mut e = Editing::fixture().expect("the fixture binds");
        let l = e.lines();
        assert!(l.bind.starts_with("Current: "), "{}", l.bind);
        assert_eq!(
            l.weights,
            "Arm ring 7 at 0.300 m: Shoulder 0.50 · Elbow 0.50"
        );
        assert!(
            l.budget
                .starts_with("Bytes per skinned vertex: 44 on the GPU")
        );
        assert!(l.status.starts_with("5 joints · 152 vertices"));

        // Edit a weight, pose the elbow and inspect the region.
        let region = e.region_vertices();
        e.bind
            .set_weight(&e.rig, &region, fixture::ELBOW, 0.6)
            .expect("edited");
        assert_eq!(
            e.lines().weights,
            "Arm ring 7 at 0.300 m: Shoulder 0.40 · Elbow 0.60"
        );
        for _ in 0..3 {
            let now = e.pose.bend(e.joint, fixture::BEND_AXIS);
            e.pose
                .set_bend(e.joint, fixture::BEND_AXIS, now + BEND_STEP);
        }
        let l = e.lines();
        assert!(l.region.starts_with("Elbow at 45° · "), "{}", l.region);
        assert!(l.view.dots.len() == 152 && l.view.bounds.is_some() && l.view.bracelet.is_some());

        // A new edge loop: stale, the last result kept, a repair offered and accepted.
        e.reshape(Shape {
            looped: true,
            bridged: false,
        });
        let l = e.lines();
        assert!(
            l.bind.starts_with("Stale: the topology changed"),
            "{}",
            l.bind
        );
        assert!(
            l.region.ends_with("kept while the bind is stale"),
            "{}",
            l.region
        );
        assert!(
            e.repair()
                .starts_with("Repaired: 152 vertices kept, 8 between")
        );
        assert!(e.lines().status.starts_with("5 joints · 160 vertices"));

        // The bridge: ambiguous until a choice is made.
        e.reshape(Shape {
            looped: true,
            bridged: true,
        });
        let l = e.lines();
        assert!(l.bind.starts_with("Ambiguous: "), "{}", l.bind);
        assert_eq!(l.choice, "Choose for vertex 160: Thumb or Finger");
        assert!(e.repair().starts_with("Refused: choose"));
        e.choice = Some(1);
        assert_eq!(e.lines().choice, "Finger (2 of 2) for vertex 160");
        assert!(e.repair().starts_with("Repaired: "));
        assert!(e.lines().bind.starts_with("Current: "));
        assert!(
            e.check_clip()
                .starts_with("All 31 poses of the fixture clip inside the bounds"),
            "{}",
            e.check_clip()
        );

        // A rig edit: stale until rebound.
        e.rig = fixture::longer_forearm(&e.rig);
        assert!(e.lines().bind.starts_with("Stale: the rig changed"));
        assert!(e.repair().starts_with("Rebound"));
        assert!(e.lines().bind.starts_with("Current: "));
    }
}
