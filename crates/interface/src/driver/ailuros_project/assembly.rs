mod boards;
mod insertion;
pub(super) mod clearance;
pub(super) mod handoff;
pub(crate) mod model;
pub(crate) mod motion;
mod picture;
mod routing;
mod step;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::removals::{self, Removals};
use lince_ailuros_project::scene::parse_decimal;
use lince_ailuros_project::session::{Edit, Session};
use lince_content::image::ImageFit;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, Role, Semantics, ValueHandler, ValueSpec, WheelHandler};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look;
use lince_scene::doc::Decimal;
use lince_scene::ids::SlotId;

use self::model::{Design, Member, Pick, PickMode, Removal, Travel, WorldBox};
use self::picture::{Camera, H, Marks, W};
use super::{Castle, Shared, apply_edit, caption, group, value};

const STILL_PX: f64 = 2.0;
const DEG_PER_PX: f64 = 0.5;

fn field(w: &mut World, row: NodeIdx, name: &str, initial: &str, width: f32) -> NodeIdx {
    let column = look::column(w, row, 2.);
    caption(w, column, name);
    look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        initial,
        64,
    )
}

fn decimal(what: &str, text: &str) -> Result<Decimal, String> {
    let t = text.trim().trim_end_matches("mm").trim_end_matches('°').trim();
    parse_decimal(t).ok_or_else(|| format!("{what} is {text:?}, not a decimal number"))
}

fn triple(what: &str, text: &str) -> Result<[Decimal; 3], String> {
    let parts: Vec<&str> = text.split(',').collect();
    let [x, y, z] = parts.as_slice() else {
        return Err(format!("{what} is {text:?}: give x, y, z"));
    };
    Ok([decimal(what, x)?, decimal(what, y)?, decimal(what, z)?])
}

fn number(what: &str, text: &str) -> Result<usize, String> {
    text.trim()
        .parse::<usize>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| format!("{what} is {text:?}, not a number from 1"))
}

fn typed_step(along: &str, distance: &str) -> Result<removals::Step, String> {
    let step = removals::Step {
        along: triple("Removal along", along)?,
        distance_mm: decimal("Removal distance", distance)?,
    };
    step.direction().map_err(|e| e.to_string())?;
    let d = step.distance_mm.to_f64();
    if d.is_nan() || d <= 0.0 || d > removals::MAX_DISTANCE_MM {
        return Err(format!(
            "a removal step runs above 0 and at most {} mm, not {distance}",
            removals::MAX_DISTANCE_MM
        ));
    }
    Ok(step)
}

fn steps_of(
    added: &[removals::Step],
    along: &str,
    distance: &str,
) -> Result<Vec<removals::Step>, String> {
    if added.is_empty() {
        Ok(vec![typed_step(along, distance)?])
    } else {
        Ok(added.to_vec())
    }
}

struct State {
    spatial: bool,
    cameras: [Camera; 2],
    fitted: [Option<Vec<SlotId>>; 2],
    picks: Vec<Pick>,
    travel: Travel,
    drag_joint: bool,
    steps: Vec<removals::Step>,
    removal: Option<(Removal, u64, Travel, Vec<WorldBox>)>,
    acts: Vec<removals::Act>,
    released: Option<(String, u64)>,
    explode_mm: f64,
}

impl Default for State {
    fn default() -> State {
        State {
            spatial: true,
            cameras: [Camera::overhead(), Camera::spatial()],
            fitted: [None, None],
            picks: Vec::new(),
            travel: Travel::new(),
            drag_joint: false,
            steps: Vec::new(),
            removal: None,
            acts: Vec::new(),
            released: None,
            explode_mm: 0.0,
        }
    }
}

impl State {
    fn index(&self) -> usize {
        usize::from(self.spatial)
    }
    fn camera(&self) -> &Camera {
        &self.cameras[self.index()]
    }
    fn camera_mut(&mut self) -> &mut Camera {
        let i = self.index();
        &mut self.cameras[i]
    }

    fn fit(&mut self, boxes: &[WorldBox], members: &[Member]) {
        let i = self.index();
        let now: Vec<SlotId> = members.iter().map(|m| m.slot).collect();
        if self.fitted[i].as_ref() == Some(&now) {
            return;
        }
        if let Some((lo, hi)) = picture::bounds(boxes) {
            self.cameras[i].frame(lo, hi);
        }
        self.fitted[i] = Some(now);
    }
}

struct Designs {
    turn: (String, u64),
    found: Rc<Vec<(String, Result<Design, String>)>>,
}

#[derive(Clone, Default)]
struct Built(Rc<RefCell<Option<Designs>>>);

impl Built {
    fn now(&self, shared: &Shared, turn: u64) -> Rc<Vec<(String, Result<Design, String>)>> {
        let key = (shared.project.0.clone(), turn);
        if let Some(d) = self.0.borrow().as_ref()
            && d.turn == key
        {
            return d.found.clone();
        }
        let found = Rc::new(model::designs(&shared.project.0, turn, &shared.session.borrow()));
        *self.0.borrow_mut() = Some(Designs {
            turn: key,
            found: found.clone(),
        });
        found
    }
}

struct Scene {
    placement: SlotId,
    members: Vec<Member>,
    boxes: Vec<WorldBox>,
    designs: BTreeMap<String, Design>,
}

fn scene_of(
    session: &Session,
    found: &[(String, Result<Design, String>)],
    travel: &Travel,
) -> Result<Scene, String> {
    let doc = session.scene();
    let Some(placement) = model::assembly(doc)? else {
        return Err(
            "The project has no assembly yet: press Add occurrence, starting with the bench \
             envelope."
                .to_owned(),
        );
    };
    let members = model::members(doc, placement);
    let designs: BTreeMap<String, Design> = found
        .iter()
        .filter_map(|(key, d)| d.as_ref().ok().map(|d| (key.clone(), d.clone())))
        .collect();
    if let Some(m) = members.iter().find(|m| !designs.contains_key(&m.design)) {
        let why = found
            .iter()
            .find(|(k, _)| *k == m.design)
            .and_then(|(_, d)| d.as_ref().err().cloned())
            .unwrap_or_else(|| format!("the project no longer holds {}", m.design));
        return Err(format!("Occurrence {} ({}) cannot be drawn: {why}", m.number, m.design));
    }
    let poses = model::poses(doc, placement, travel)?;
    let boxes = model::world_boxes(&members, &poses, &designs);
    Ok(Scene {
        placement,
        members,
        boxes,
        designs,
    })
}

fn mechanism(
    session: &Session,
    found: &[(String, Result<Design, String>)],
) -> Result<lince_laboratory::mechanism::Definition, String> {
    use lince_laboratory::mechanism::{Body, Definition, Joint, JointKind};
    use lince_scene::doc::mount::MateKind;
    let scene = scene_of(session, found, &Travel::default())?;
    let doc = session.scene();
    let poses = model::poses(doc, scene.placement, &Travel::default())?;
    let mut data = Definition {
        name: "Assembly · box approximation".into(),
        gravity_m_s2: [0., 0., -9.81],
        ..Definition::default()
    };
    let mut ids = BTreeMap::new();
    for member in &scene.members {
        let mut bottom = [f64::INFINITY; 3];
        let mut top = [f64::NEG_INFINITY; 3];
        for block in scene.boxes.iter().filter(|b| b.slot == member.slot) {
            for p in block.corners() {
                for k in 0..3 {
                    bottom[k] = bottom[k].min(p[k]);
                    top[k] = top[k].max(p[k]);
                }
            }
        }
        let id = u32::try_from(member.number)
            .map_err(|_| "Occurrence number exceeds the model range.")?;
        ids.insert(member.slot, id);
        let mut body = Body::block(
            id,
            std::array::from_fn(|k| (bottom[k] + top[k]) * 0.0005),
            std::array::from_fn(|k| (top[k] - bottom[k]) * 0.001),
        );
        body.name = member.design.clone();
        body.fixed = data.bodies.is_empty();
        data.bodies.push(body);
    }
    if data.bodies.is_empty() {
        return Err("Add an occurrence first.".into());
    }
    for (i, m) in doc.placements[&scene.placement].mates.iter().enumerate() {
        let ([a], [b]) = (m.a.path.as_slice(), m.b.path.as_slice()) else {
            return Err("Nested mates require separate bodies.".into());
        };
        let frame = poses
            .get(a)
            .ok_or("Missing first occurrence.")?
            .compose(&m.a.frame.pose);
        let kind = match m.kind {
            MateKind::Fixed => JointKind::Fixed,
            MateKind::Revolute => JointKind::Revolute,
            MateKind::Prismatic => JointKind::Prismatic,
            MateKind::Planar => JointKind::Planar,
            MateKind::Spherical => JointKind::Spherical,
            MateKind::Cylindrical => JointKind::Cylindrical,
            MateKind::Keyed => {
                return Err("A keyed mate cannot be represented in the mechanism editor.".into());
            }
        };
        let limits = m.kind.travels().then(|| {
            [m.limits.lower.to_f64(), m.limits.upper.to_f64()].map(|v| {
                if kind == JointKind::Revolute {
                    v.to_radians()
                } else {
                    v
                }
            })
        });
        data.joints.push(Joint {
            id: i as u32 + 1,
            bodies: [
                *ids.get(a).ok_or("Missing body A.")?,
                *ids.get(b).ok_or("Missing body B.")?,
            ],
            kind,
            pivot_m: frame.metres(),
            axis: lince_scene::doc::rotate(frame.rotation, [0., 0., 1.]),
            limits,
            motor: None,
        });
    }
    data.validate()?;
    Ok(data)
}

pub(crate) fn open_beside_board(w: &mut World, view: &Rc<Castle>) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open a project first.");
    };
    let (key, ops) = {
        let session = shared.session.borrow();
        let Some(key) = session
            .sources()
            .keys()
            .find(|p| p.starts_with("electronics/") && p.ends_with(".kicad_pcb"))
            .cloned()
        else {
            return view.say(
                w,
                "This project has no board yet: press Add board from sheet first.",
            );
        };
        let doc = session.scene();
        let held = model::assembly(doc)
            .ok()
            .flatten()
            .and_then(|p| model::members(doc, p).into_iter().find(|m| m.design == key));
        if let Some(m) = held {
            return view.say(
                w,
                format!(
                    "{key} is occurrence {} of the assembly; it is in the Assembly view.",
                    m.number
                ),
            );
        }
        if let Err(why) = model::design(&shared.project.0, w.peek(shared.turn).unwrap_or(0), &session, &key) {
            return view.say(w, format!("Open beside the board: {why}"));
        }
        let zero = Decimal {
            mantissa: 0,
            scale: 0,
        };
        match model::add_occurrence(doc, &key, [zero; 3], zero) {
            Ok((ops, _)) => (key, ops),
            Err(why) => return view.say(w, format!("Open beside the board: {why}")),
        }
    };
    let before = w.peek(shared.turn);
    apply_edit(w, view, &shared, "Open beside the board", Edit::Scene(ops));
    if w.peek(shared.turn) != before {
        let n = {
            let session = shared.session.borrow();
            let doc = session.scene();
            model::assembly(doc)
                .ok()
                .flatten()
                .map_or(0, |p| model::members(doc, p).len())
        };
        view.say(
            w,
            format!("Opened {key} beside the board as occurrence {n} of the assembly."),
        );
    }
}

pub(crate) fn controls(w: &mut World, column: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, column, "Assembly");
    let state: Rc<RefCell<State>> = Rc::default();
    let tick: Signal<u64> = w.signal(0);
    let built = Built::default();
    let bump = move |w: &mut World| {
        let n = w.peek(tick).unwrap_or(0);
        w.set(tick, n.wrapping_add(1));
    };

    let row = look::wrap_row(w, section);
    let design = field(w, row, "Occurrence design", model::BENCH, 220.);
    let at = field(w, row, "Occurrence at", "0, 0, 0", 120.);
    let turn = field(w, row, "Occurrence turn", "0", 60.);
    boards::controls(w, section, view, design);
    insertion::controls(w, section, view);
    {
        let v = view.clone();
        look::button(w, row, "Add occurrence", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let typed = [design, at, turn].map(|f| look::field_text(w, f));
            let key = typed[0].trim().to_owned();
            let made = (|| {
                let at_mm = triple("Occurrence at", &typed[1])?;
                let turn_deg = decimal("Occurrence turn", &typed[2])?;
                let session = shared.session.borrow();
                let turn = w.peek(shared.turn).unwrap_or(0);
                model::design(&shared.project.0, turn, &session, &key)?;
                model::add_occurrence(session.scene(), &key, at_mm, turn_deg)
            })();
            let (ops, slot) = match made {
                Ok(made) => made,
                Err(why) => return v.say(w, format!("Add occurrence: {why}")),
            };
            let before = w.peek(shared.turn);
            apply_edit(w, &v, &shared, "Add occurrence", Edit::Scene(ops));
            if w.peek(shared.turn) != before {
                let number = {
                    let session = shared.session.borrow();
                    let doc = session.scene();
                    model::assembly(doc)
                        .ok()
                        .flatten()
                        .and_then(|p| model::members(doc, p).into_iter().find(|m| m.slot == slot))
                        .map_or(0, |m| m.number)
                };
                v.say(
                    w,
                    format!(
                        "Added occurrence {number} ({key}) at ({}) mm, turned {}° about z, as one \
                         guarded edit.",
                        typed[1].trim(),
                        typed[2].trim()
                    ),
                );
            }
        });
    }
    {
        let v = view.clone();
        let built = built.clone();
        value(w, section, "Assembly designs", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("No project opened.");
            };
            let turn = w.get(shared.turn);
            let found = built.now(&shared, turn);
            Arc::from(designs_text(&found))
        });
    }

    let cameras = look::wrap_row(w, section);
    let change = |w: &mut World, label: &'static str, act: fn(&mut State) -> Result<String, String>| {
        let v = view.clone();
        let state = state.clone();
        look::button(w, cameras, label, move |w| {
            let said = act(&mut state.borrow_mut());
            bump(w);
            match said {
                Ok(said) | Err(said) => v.say(w, said),
            }
        });
    };
    change(w, "Assembly overhead", |s| {
        s.spatial = false;
        Ok("Assembly overhead: looking straight down. The assembly is unchanged.".to_owned())
    });
    change(w, "Assembly 3D", |s| {
        s.spatial = true;
        Ok("Assembly 3D. The assembly is unchanged.".to_owned())
    });
    change(w, "Assembly orbit left", |s| {
        s.camera_mut().orbit(-15.0, 0.0)?;
        Ok("Orbited 15° left.".to_owned())
    });
    change(w, "Assembly orbit right", |s| {
        s.camera_mut().orbit(15.0, 0.0)?;
        Ok("Orbited 15° right.".to_owned())
    });
    change(w, "Assembly orbit up", |s| {
        s.camera_mut().orbit(0.0, 10.0)?;
        Ok("Orbited 10° up.".to_owned())
    });
    change(w, "Assembly orbit down", |s| {
        s.camera_mut().orbit(0.0, -10.0)?;
        Ok("Orbited 10° down.".to_owned())
    });
    change(w, "Assembly zoom in", |s| {
        s.camera_mut().zoom(1.25);
        Ok("Zoomed in.".to_owned())
    });
    change(w, "Assembly zoom out", |s| {
        s.camera_mut().zoom(0.8);
        Ok("Zoomed out.".to_owned())
    });
    change(w, "Frame assembly", |s| {
        let i = s.index();
        s.fitted[i] = None;
        Ok("Framed the whole assembly.".to_owned())
    });

    {
        let v = view.clone();
        let built = built.clone();
        look::button(w, section, "Copy assembly to Mechanism editor", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let found = built.now(&shared, w.peek(shared.turn).unwrap_or_default());
            let model = mechanism(&shared.session.borrow(), &found);
            match model.and_then(|m| crate::driver::mechanism::place(w,v.item,&m)) {
                Ok(())=>v.say(w,"Requested a separate zero-travel copy with box bounds, 600 kg/m³, first occurrence fixed and ideal joints. Review mass and contact before playing."),
                Err(why)=>v.say(w,why),
            }
        });
    }
    let key = w.image_canvas([W, H]);
    let image = w.image(
        section,
        LayoutStyle::default().fixed(W as f32, H as f32),
        Visual::NONE,
        key,
        ImageFit::Fill,
    );
    w.semantics(
        image,
        Semantics {
            role: Role::Image,
            name: Some("Assembly view".into()),
            ..Default::default()
        },
    );

    let picks = look::wrap_row(w, section);
    let pick_as = field(w, picks, "Pick as", "face", 60.);
    {
        let v = view.clone();
        let state = state.clone();
        look::button(w, picks, "Clear picks", move |w| {
            state.borrow_mut().picks.clear();
            bump(w);
            v.say(w, "No face picked.");
        });
    }
    let mates = look::wrap_row(w, section);
    let kind = field(w, mates, "Mate kind", "fixed", 100.);
    let lower = field(w, mates, "Joint lower", "", 70.);
    let upper = field(w, mates, "Joint upper", "", 70.);
    let play = field(w, mates, "Mate play", "0", 60.);
    {
        let v = view.clone();
        let state = state.clone();
        let built = built.clone();
        look::button(w, mates, "Mate", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let typed = [kind, lower, upper, play].map(|f| look::field_text(w, f));
            let turn = w.peek(shared.turn).unwrap_or(0);
            let found = built.now(&shared, turn);
            let made = (|| {
                let kind = model::kind(&typed[0])?;
                let limits = match (typed[1].trim(), typed[2].trim()) {
                    ("", "") => None,
                    (lo, hi) => Some((decimal("Joint lower", lo)?, decimal("Joint upper", hi)?)),
                };
                let spec = model::MateSpec {
                    kind,
                    limits,
                    play_mm: decimal("Mate play", &typed[3])?,
                };
                let s = state.borrow();
                let [a, b] = s.picks.as_slice() else {
                    return Err(format!(
                        "pick two faces in the Assembly view first ({} picked)",
                        s.picks.len()
                    ));
                };
                let session = shared.session.borrow();
                let scene = scene_of(&session, &found, &s.travel)?;
                let block = |p: &Pick| {
                    scene
                        .members
                        .iter()
                        .any(|m| m.slot == p.slot)
                        .then(|| scene.designs.get(&p.design)?.blocks.get(p.block).cloned())
                        .flatten()
                        .ok_or_else(|| {
                            format!("the picked {} is gone: pick again", p.text())
                        })
                };
                let ops = model::mate(
                    session.scene(),
                    scene.placement,
                    a,
                    &block(a)?,
                    b,
                    &block(b)?,
                    &spec,
                )?;
                Ok((ops, format!("{} to {}", a.text(), b.text()), kind))
            })();
            let (ops, what, kind) = match made {
                Ok(made) => made,
                Err(why) => return v.say(w, format!("Mate: {why}")),
            };
            let before = w.peek(shared.turn);
            apply_edit(w, &v, &shared, "Mate", Edit::Scene(ops));
            if w.peek(shared.turn) != before {
                state.borrow_mut().picks.clear();
                bump(w);
                v.say(
                    w,
                    format!(
                        "Mated {what} as {} ({}), as one guarded edit.",
                        kind.word(),
                        kind.permits()
                    ),
                );
            }
        });
    }
    let joints = look::wrap_row(w, section);
    let joint_field = field(w, joints, "Joint", "1", 40.);
    let travel = field(w, joints, "Joint travel", "0", 70.);
    {
        let v = view.clone();
        let state = state.clone();
        look::button(w, joints, "Drag joint", move |w| {
            let on = {
                let mut s = state.borrow_mut();
                s.drag_joint = !s.drag_joint;
                s.drag_joint
            };
            bump(w);
            v.say(
                w,
                if on {
                    "Drag joint on: a drag across the Assembly view moves the Joint within its \
                     limits."
                } else {
                    "Drag joint off: a drag turns or pans the Assembly view."
                },
            );
        });
    }
    {
        let v = view.clone();
        let state = state.clone();
        look::button(w, joints, "Set joint travel", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let typed = [joint_field, travel].map(|f| look::field_text(w, f));
            let set = (|| {
                let n = number("Joint", &typed[0])?;
                let session = shared.session.borrow();
                let doc = session.scene();
                let placement = model::assembly(doc)?.ok_or("the project has no assembly yet")?;
                let j = model::joint(doc, placement, n)?;
                let shown = decimal("Joint travel", &typed[1])?.to_f64();
                let wanted = model::solver_value(j.kind, shown);
                if j.held(wanted).1.is_some() {
                    return Err(format!(
                        "joint {n} travels from {} to {} {}: {shown} is outside",
                        model::mm(model::shown_value(j.kind, j.lower)),
                        model::mm(model::shown_value(j.kind, j.upper)),
                        model::shown_unit(j.kind)
                    ));
                }
                let mut s = state.borrow_mut();
                let mut moved = s.travel.clone();
                moved.insert(j.key.clone(), wanted);
                model::poses(doc, placement, &moved)?;
                s.travel = moved;
                Ok(format!(
                    "Joint {n} at {} {}.",
                    model::mm(shown),
                    model::shown_unit(j.kind)
                ))
            })();
            bump(w);
            match set {
                Ok(said) => v.say(w, said),
                Err(why) => v.say(w, format!("Set joint travel: {why}")),
            }
        });
    }

    let removal = look::wrap_row(w, section);
    let moving = field(w, removal, "Moving occurrence", "2", 40.);
    let along = field(w, removal, "Removal along", "0, 0, 1", 100.);
    let distance = field(w, removal, "Removal distance", "50", 70.);
    {
        let v = view.clone();
        let state = state.clone();
        look::button(w, removal, "Add removal step", move |w| {
            let typed = [along, distance].map(|f| look::field_text(w, f));
            let added = typed_step(&typed[0], &typed[1]).and_then(|step| {
                let mut s = state.borrow_mut();
                if s.steps.len() >= model::MAX_STEPS {
                    return Err(format!("a removal takes at most {} steps", model::MAX_STEPS));
                }
                s.steps.push(step);
                Ok(s.steps.len())
            });
            bump(w);
            match added {
                Ok(n) => v.say(w, format!("Removal step {n} added.")),
                Err(why) => v.say(w, format!("Add removal step: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        let state = state.clone();
        let built = built.clone();
        look::button(w, removal, "Check removal", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let typed = [moving, along, distance].map(|f| look::field_text(w, f));
            let turn = w.peek(shared.turn).unwrap_or(0);
            let found = built.now(&shared, turn);
            let checked = (|| {
                let n = number("Moving occurrence", &typed[0])?;
                let steps = steps_of(&state.borrow().steps, &typed[1], &typed[2])?;
                let travel = state.borrow().travel.clone();
                let session = shared.session.borrow();
                let mut scene = scene_of(&session, &found, &travel)?;
                handoff::apply_limits(session.scene(), &mut scene, &travel, &routing::read(&session)?)?;
                if !scene.members.iter().any(|m| m.number == n) {
                    return Err(format!(
                        "the assembly has {} occurrence(s); there is no occurrence {n}",
                        scene.members.len()
                    ));
                }
                let path: Vec<(model::V3, f64)> = steps
                    .iter()
                    .map(|s| (s.along.map(Decimal::to_f64), s.distance_mm.to_f64()))
                    .collect();
                let mut r = model::removal(&scene.boxes, n, &path)?;
                routing::check_removal(&session, &travel, &scene, &mut r)?;
                let ghost = r.first.as_ref().map_or_else(Vec::new, |c| {
                    let shift = r.shift_at(c.travel_mm);
                    scene
                        .boxes
                        .iter()
                        .filter(|b| b.number == n)
                        .map(|b| WorldBox {
                            centre: [0, 1, 2].map(|k| b.centre[k] + shift[k]),
                            ..b.clone()
                        })
                        .collect()
                });
                Ok((r, travel, ghost))
            })();
            match checked {
                Ok((r, travel, ghost)) => {
                    let said = model::removal_text(&r);
                    state.borrow_mut().removal = Some((r, turn, travel, ghost));
                    bump(w);
                    v.say(w, format!("Check removal: {said}"));
                }
                Err(why) => v.say(w, format!("Check removal: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        let state = state.clone();
        look::button(w, removal, "Clear removal", move |w| {
            {
                let mut s = state.borrow_mut();
                s.removal = None;
                s.steps.clear();
            }
            bump(w);
            v.say(w, "No removal step and no removal path.");
        });
    }

    let row = look::wrap_row(w, section);
    let connection = Connection {
        insertion: field(w, row, "Insertion along", "0, 0, -1", 100.),
        play: field(w, row, "Allowable play", "0", 60.),
        fasteners: wide(w, row, "Fasteners", 300.),
        latches: wide(w, row, "Latches", 140.),
        keys: wide(w, row, "Keys", 200.),
        contacts: wide(w, row, "Contact surfaces", 200.),
        tools: wide(w, row, "Connection tools", 200.),
    };
    let row = look::wrap_row(w, section);
    let act_field = field(w, row, "Release act", "tool", 70.);
    let target_field = field(w, row, "Release target", "", 100.);
    let at_field = field(w, row, "Release at", "0, 0, 0", 120.);
    let along_field = field(w, row, "Release along", "0, 0, -1", 100.);
    let reach_field = field(w, row, "Release distance", "50", 70.);
    let size_field = field(w, row, "Finger size", "20, 15, 4", 100.);
    {
        let v = view.clone();
        let state = state.clone();
        look::button(w, row, "Add release step", move |w| {
            let typed = [act_field, target_field, at_field, along_field, reach_field, size_field]
                .map(|f| look::field_text(w, f));
            let shared = v.shared(w);
            let added = (|| -> Result<usize, String> {
                let act = typed_act(&typed, &|n| {
                    let shared = shared.as_ref().ok_or("open a project first")?;
                    let session = shared.session.borrow();
                    let doc = session.scene();
                    let placement =
                        model::assembly(doc)?.ok_or("the project has no assembly yet")?;
                    model::members(doc, placement)
                        .into_iter()
                        .find(|m| m.number == n)
                        .map(|m| vec![m.slot])
                        .ok_or_else(|| format!("the assembly has no occurrence {n}"))
                })?;
                let mut s = state.borrow_mut();
                if s.acts.len() >= removals::MAX_RELEASE {
                    return Err(format!("a release takes at most {} steps", removals::MAX_RELEASE));
                }
                s.acts.push(act);
                s.released = None;
                Ok(s.acts.len())
            })();
            bump(w);
            match added {
                Ok(n) => v.say(w, format!("Release step {n} added.")),
                Err(why) => v.say(w, format!("Add release step: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        let state = state.clone();
        look::button(w, row, "Clear release", move |w| {
            {
                let mut s = state.borrow_mut();
                s.acts.clear();
                s.released = None;
            }
            bump(w);
            v.say(w, "No release step.");
        });
    }
    {
        let v = view.clone();
        let state = state.clone();
        let built = built.clone();
        look::button(w, row, "Check release", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let typed = [moving, along, distance].map(|f| look::field_text(w, f));
            let typed_connection = connection.typed(w);
            let turn = w.peek(shared.turn).unwrap_or(0);
            let found = built.now(&shared, turn);
            let checked = (|| -> Result<String, String> {
                let n = number("Moving occurrence", &typed[0])?;
                let steps = steps_of(&state.borrow().steps, &typed[1], &typed[2])?;
                let acts = state.borrow().acts.clone();
                if acts.is_empty() {
                    return Err("add the release steps first, the part last".into());
                }
                let release = typed_connection.release(acts)?;
                let travel = state.borrow().travel.clone();
                let session = shared.session.borrow();
                let mut scene = scene_of(&session, &found, &travel)?;
                handoff::apply_limits(session.scene(), &mut scene, &travel, &routing::read(&session)?)?;
                let path: Vec<(model::V3, f64)> = steps
                    .iter()
                    .map(|s| (s.along.map(Decimal::to_f64), s.distance_mm.to_f64()))
                    .collect();
                let number_of = |plug: &[SlotId]| {
                    scene.members.iter().find(|m| plug == [m.slot]).map(|m| m.number)
                };
                let mut stepped = model::release(&scene.boxes, n, &path, &release, &number_of)?;
                for step in &mut stepped {
                    if let Some(r) = &mut step.found {
                        routing::check_removal(&session, &travel, &scene, r)?;
                    }
                }
                Ok(model::release_text(&stepped, release.play_mm.to_f64()))
            })();
            let said = checked.unwrap_or_else(|why| format!("Refused: {why}"));
            state.borrow_mut().released = Some((said.clone(), turn));
            bump(w);
            v.say(w, format!("Check release: {said}"));
        });
    }

    let saved = look::wrap_row(w, section);
    let name = field(w, saved, "Removal name", "out", 120.);
    {
        let v = view.clone();
        let state = state.clone();
        look::button(w, saved, "Save removal", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let typed = [name, moving, along, distance].map(|f| look::field_text(w, f));
            let connection = connection.typed(w);
            let made = (|| {
                let n = number("Moving occurrence", &typed[1])?;
                let steps = steps_of(&state.borrow().steps, &typed[2], &typed[3])?;
                let acts = state.borrow().acts.clone();
                let release = if acts.is_empty() {
                    None
                } else {
                    let release = connection.release(acts)?;
                    release.check()?;
                    Some(release)
                };
                let session = shared.session.borrow();
                let doc = session.scene();
                let placement = model::assembly(doc)?.ok_or("the project has no assembly yet")?;
                let leaving = model::members(doc, placement)
                    .into_iter()
                    .find(|m| m.number == n)
                    .ok_or_else(|| format!("the assembly has no occurrence {n}"))?;
                let mut all = Removals::read_or_empty(session.bytes_of(removals::PATH))
                    .map_err(|e| e.to_string())?;
                let label = typed[0].trim().to_owned();
                all.put(removals::Removal {
                    name: label.clone(),
                    placement,
                    moving: vec![leaving.slot],
                    steps: steps.clone(),
                    release,
                })
                .map_err(|e| e.to_string())?;
                let bytes = all.write().map_err(|e| e.to_string())?;
                Ok::<_, String>((bytes, label, n, steps.len()))
            })();
            let (bytes, label, n, count) = match made {
                Ok(made) => made,
                Err(why) => return v.say(w, format!("Save removal: {why}")),
            };
            let before = w.peek(shared.turn);
            apply_edit(
                w,
                &v,
                &shared,
                "Save removal",
                Edit::Source {
                    path: removals::PATH.to_owned(),
                    bytes,
                },
            );
            if w.peek(shared.turn) != before {
                v.say(
                    w,
                    format!(
                        "Saved removal {label}: occurrence {n}, {count} step(s), in {} as one \
                         guarded edit.",
                        removals::PATH
                    ),
                );
            }
        });
    }
    {
        let v = view.clone();
        let state = state.clone();
        look::button(w, saved, "Load removal", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let label = look::field_text(w, name).trim().to_owned();
            let loaded = (|| {
                let session = shared.session.borrow();
                let all = Removals::read_or_empty(session.bytes_of(removals::PATH))
                    .map_err(|e| e.to_string())?;
                let r = all
                    .get(&label)
                    .ok_or_else(|| format!("{} holds no removal named {label:?}", removals::PATH))?;
                let doc = session.scene();
                let number = model::members(doc, r.placement)
                    .into_iter()
                    .find(|m| r.moving == [m.slot])
                    .map(|m| m.number)
                    .ok_or_else(|| {
                        format!("the occurrence removal {label:?} moves is no longer in the assembly")
                    })?;
                Ok::<_, String>((number, r.steps.clone(), r.release.clone()))
            })();
            match loaded {
                Ok((number, steps, release)) => {
                    let count = steps.len();
                    {
                        let mut s = state.borrow_mut();
                        s.steps = steps;
                        s.removal = None;
                        s.acts = release.as_ref().map_or_else(Vec::new, |r| r.steps.clone());
                        s.released = None;
                    }
                    if let Some(r) = &release {
                        connection.show(w, r);
                    }
                    w.set_field_text(moving, &number.to_string());
                    bump(w);
                    v.say(
                        w,
                        format!(
                            "Loaded removal {label}: occurrence {number}, {count} step(s). \
                             Press Check removal."
                        ),
                    );
                }
                Err(why) => v.say(w, format!("Load removal: {why}")),
            }
        });
    }

    {
        let v = view.clone();
        let st = state.clone();
        let built = built.clone();
        let start: Rc<RefCell<Option<Press>>> = Rc::default();
        let dragged: ValueHandler = Rc::new(
            move |w: &mut World, _: NodeIdx, at: [f32; 2], phase: lince_wire::ValuePhase| {
                use lince_wire::ValuePhase;
                let at = [
                    f64::from(at[0]) * f64::from(W),
                    f64::from(at[1]) * f64::from(H),
                ];
                match phase {
                    ValuePhase::Begin => {
                        let s = st.borrow();
                        let joint = if s.drag_joint {
                            Some(joint_under(w, &v, joint_field))
                        } else {
                            None
                        };
                        let joint = joint.map(|j| {
                            j.map(|j| {
                                let from = s.travel.get(&j.key).copied().unwrap_or(0.0);
                                (j, from)
                            })
                        });
                        *start.borrow_mut() = Some(Press {
                            at,
                            camera: *s.camera(),
                            moved: false,
                            joint,
                            held: None,
                        });
                    }
                    ValuePhase::Move => {
                        let mut press = start.borrow_mut();
                        let Some(p) = press.as_mut() else {
                            return;
                        };
                        let (dx, dy) = (at[0] - p.at[0], at[1] - p.at[1]);
                        p.moved |= dx.abs() > STILL_PX || dy.abs() > STILL_PX;
                        if !p.moved {
                            return;
                        }
                        let mut s = st.borrow_mut();
                        match &p.joint {
                            Some(Ok((j, from))) => {
                                let step = match j.kind {
                                    lince_scene::doc::mount::MateKind::Revolute => dx * DEG_PER_PX,
                                    _ => model::solver_value(j.kind, dx / p.camera.px_per_mm),
                                };
                                let (value, held) = j.held(from + step);
                                p.held = held;
                                s.travel.insert(j.key.clone(), value);
                            }
                            Some(Err(_)) => {}
                            None => {
                                let mut moved = p.camera;
                                if moved.overhead {
                                    moved.pan(-dx, dy);
                                } else {
                                    let _ = moved.orbit(-dx * 0.5, dy * 0.3);
                                }
                                *s.camera_mut() = moved;
                            }
                        }
                        drop(s);
                        drop(press);
                        bump(w);
                    }
                    ValuePhase::End => {
                        let Some(p) = start.borrow_mut().take() else {
                            return;
                        };
                        if let Some(joint) = &p.joint {
                            let said = match joint {
                                Err(why) => format!("Drag joint: {why}"),
                                Ok((j, _)) => {
                                    let now =
                                        st.borrow().travel.get(&j.key).copied().unwrap_or(0.0);
                                    joint_said(j, now, p.held)
                                }
                            };
                            bump(w);
                            return v.say(w, said);
                        }
                        if p.moved {
                            return;
                        }
                        let Some(shared) = v.shared(w) else {
                            return;
                        };
                        let turn = w.get(shared.turn);
                        let found = built.now(&shared, turn);
                        let (camera, travel, explode_mm) = {
                            let s = st.borrow();
                            (*s.camera(), s.travel.clone(), s.explode_mm)
                        };
                        let mode = match PickMode::of(&look::field_text(w, pick_as)) {
                            Ok(mode) => mode,
                            Err(why) => return v.say(w, format!("Pick as: {why}")),
                        };
                        let scene = match scene_of(&shared.session.borrow(), &found, &travel) {
                            Ok(scene) => scene,
                            Err(why) => return v.say(w, why),
                        };
                        let shown = if explode_mm > 0.0 {
                            model::exploded(&scene.boxes, explode_mm)
                        } else {
                            scene.boxes.clone()
                        };
                        let (from, dir) = camera.ray(p.at);
                        let picked = model::pick(&shown, from, dir, mode)
                            .map(|pick| model::bored(pick, &scene.designs));
                        match picked {
                            Some(pick) => {
                                let said = {
                                    let mut s = st.borrow_mut();
                                    if s.picks.len() >= 2 {
                                        s.picks.clear();
                                    }
                                    s.picks.push(pick.clone());
                                    let which = if s.picks.len() == 1 { "First" } else { "Second" };
                                    format!("{which} face: {}.", pick.text())
                                };
                                let chosen = super::bench::assembly::picked_ref(
                                    &shared.session.borrow(),
                                    &shared.project,
                                    turn,
                                    &pick,
                                );
                                let said = match chosen {
                                    Ok(Some((object, what))) => {
                                        shared.select(w, Some(object));
                                        format!("{said} Selected {what}.")
                                    }
                                    Ok(None) => said,
                                    Err(why) => format!("{said} Nothing selected: {why}"),
                                };
                                bump(w);
                                v.say(w, said);
                            }
                            None => v.say(w, "No face under the pointer."),
                        }
                    }
                }
            },
        );
        let zoomed = state.clone();
        let wheel: WheelHandler = Rc::new(move |w: &mut World, _: NodeIdx, steps: [f32; 2]| {
            zoomed
                .borrow_mut()
                .camera_mut()
                .zoom(0.8f64.powf(f64::from(steps[1])));
            bump(w);
        });
        let h = w.rows.handlers.entry(image).or_default();
        h.value = Some((
            ValueSpec {
                axes: [true, true],
                ..Default::default()
            },
            dragged,
        ));
        h.wheel = Some(wheel);
        w.hit_dirty.insert(w.rows.item[image as usize]);
    }
    {
        let v = view.clone();
        let state = state.clone();
        let built = built.clone();
        w.effect(move |w| {
            let _ = w.get(tick);
            let drawn = match v.shared(w) {
                Some(shared) => {
                    let turn = w.get(shared.turn);
                    let found = built.now(&shared, turn);
                    let mut s = state.borrow_mut();
                    match scene_of(&shared.session.borrow(), &found, &s.travel) {
                        Ok(scene) => {
                            s.fit(&scene.boxes, &scene.members);
                            if s.explode_mm > 0.0 {
                                let shown = model::exploded(&scene.boxes, s.explode_mm);
                                let (selected, spots) = selection_marks(&shared, turn, &shown);
                                let marks = Marks {
                                    picked: marks_of(&s, turn).picked,
                                    selected,
                                    spots,
                                    ..Marks::default()
                                };
                                picture::render(&shown, s.camera(), &marks)
                            } else {
                                let (selected, spots) =
                                    selection_marks(&shared, turn, &scene.boxes);
                                let marks = Marks {
                                    selected,
                                    spots,
                                    routes: routing::overlay(&shared.session.borrow(), &s.travel),
                                    ..marks_of(&s, turn)
                                };
                                picture::render(&scene.boxes, s.camera(), &marks)
                            }
                        }
                        Err(_) => picture::render(&[], s.camera(), &Marks::default()),
                    }
                }
                None => picture::render(&[], &Camera::spatial(), &Marks::default()),
            };
            w.set_image_pixels(key, [W, H], drawn.into());
        });
    }

    let line = |w: &mut World,
                name: &str,
                text: fn(&State, &Scene, &Session, u64) -> String| {
        let v = view.clone();
        let state = state.clone();
        let built = built.clone();
        value(w, section, name, move |w| {
            let _ = w.get(tick);
            let Some(shared) = v.shared(w) else {
                return Arc::from("No project opened.");
            };
            let turn = w.get(shared.turn);
            let found = built.now(&shared, turn);
            let s = state.borrow();
            let session = shared.session.borrow();
            let said = match scene_of(&session, &found, &s.travel) {
                Ok(scene) => text(&s, &scene, &session, turn),
                Err(why) => why,
            };
            Arc::from(said)
        })
    };
    line(w, "Assembly status", |s, scene, _, _| status_text(s, scene));
    line(w, "Picked faces", |s, _, _, _| picks_text(&s.picks));
    line(w, "Mates", |s, scene, session, _| {
        mates_text(session, scene, &s.travel)
    });
    line(w, "Joints", |s, scene, session, _| {
        joints_text(session, scene, &s.travel, s.drag_joint)
    });
    line(w, "Removal steps", |s, _, _, _| steps_text(&s.steps));
    line(w, "Removal", |s, _, _, turn| removal_status(s, turn));
    line(w, "Saved removals", |_, scene, session, _| saved_text(session, scene));
    line(w, "Release steps", |s, _, _, _| acts_text(&s.acts));
    line(w, "Release check", |s, _, _, turn| match &s.released {
        None => "No release checked: describe the connection, add its steps, then press Check \
                 release."
            .to_owned(),
        Some((said, at)) if *at == turn => said.clone(),
        Some((said, _)) => format!("{said} · the assembly has changed since: press Check release again"),
    });
    line(w, "Assembly materials", |_, scene, session, _| {
        material_account(session, scene.placement).unwrap_or_else(|why| format!("Review materials · {why}"))
    });
    line(w, "Assembly assumptions", |_, scene, _, _| assumptions_text(scene));
    line(w, "Freedoms", |_, scene, session, _| {
        model::freedoms(session.scene(), scene.placement).unwrap_or_else(|why| why)
    });
    line(w, "Solved poses", |_, scene, session, _| {
        model::solved_text(session.scene(), scene.placement).unwrap_or_else(|why| why)
    });
    {
        let v = view.clone();
        value(w, section, "Assembly STEP", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("No project opened.");
            };
            let _ = w.get(shared.turn);
            let session = shared.session.borrow();
            Arc::from(step_text(&session, &shared.project.0))
        });
    }

    nesting(w, section, view, state.clone(), bump);
    export(w, section, view);
    explode(w, section, view, state.clone(), bump);

    routing::controls(w, column, view, state.clone(), tick);
    handoff::controls(w, column, view, state.clone(), tick);
    clearance::controls(w, column, view);
    motion::controls(w,column,view,state.clone());
    super::system::controls(w, column, view);
}

fn nesting(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    state: Rc<RefCell<State>>,
    bump: impl Fn(&mut World) + Copy + 'static,
) {
    let row = look::wrap_row(w, section);
    let name = field(w, row, "Subassembly name", "", 120.);
    let numbers = field(w, row, "Subassembly occurrences", "", 100.);
    let v = view.clone();
    look::button(w, row, "Make subassembly", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let typed = [name, numbers].map(|f| look::field_text(w, f));
        let made = (|| -> Result<(Vec<lince_scene::doc::DocOp>, Vec<usize>), String> {
            let chosen = typed[1]
                .split(',')
                .filter(|t| !t.trim().is_empty())
                .map(|t| number("Subassembly occurrences", t))
                .collect::<Result<Vec<usize>, String>>()?;
            let session = shared.session.borrow();
            let doc = session.scene();
            let placement = model::assembly(doc)?.ok_or("the project has no assembly yet")?;
            model::make_subassembly(doc, placement, &typed[0], &chosen).map(|(ops, _)| (ops, chosen))
        })();
        let (ops, chosen) = match made {
            Ok(made) => made,
            Err(why) => return v.say(w, format!("Make subassembly: {why}")),
        };
        let before = w.peek(shared.turn);
        apply_edit(w, &v, &shared, "Make subassembly", Edit::Scene(ops));
        if w.peek(shared.turn) != before {
            {
                let mut s = state.borrow_mut();
                s.picks.clear();
                s.travel.clear();
                s.removal = None;
            }
            bump(w);
            v.say(
                w,
                format!(
                    "Made {}{} of occurrence(s) {}, as one guarded edit; place it again with Add \
                     occurrence {}{}.",
                    model::SUBASSEMBLY,
                    typed[0].trim(),
                    chosen
                        .iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                    model::SUBASSEMBLY,
                    typed[0].trim()
                ),
            );
        }
    });
}

fn step_text(session: &Session, project: &str) -> String {
    let doc = session.scene();
    let Ok(Some(placement)) = model::assembly(doc) else {
        return "No assembly yet, so no STEP placements.".to_owned();
    };
    let Some(held) = session.bytes_of(step::PATH) else {
        return format!("{} is not derived yet: press Export assembly STEP.", step::PATH);
    };
    match step::write(doc, placement, project) {
        Ok(now) if now.bytes == held => format!(
            "{} · {} product(s), {} placed occurrence(s) · derived from {} · current",
            step::PATH,
            now.products,
            now.occurrences,
            lince_ailuros_project::scene::PATH
        ),
        Ok(_) => format!(
            "{} · derived from {} · stale: the assembly changed since; press Export assembly STEP",
            step::PATH,
            lince_ailuros_project::scene::PATH
        ),
        Err(why) => format!("{} · the assembly cannot be written now: {why}", step::PATH),
    }
}

fn export(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let v = view.clone();
    look::button(w, row, "Export assembly STEP", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let staged = (|| -> Result<step::Written, String> {
            let mut session = shared.session.borrow_mut();
            let placement = model::assembly(session.scene())?
                .ok_or("the project has no assembly yet")?;
            let written = step::write(session.scene(), placement, &shared.project.0)?;
            if session.bytes_of(step::PATH) == Some(written.bytes.as_slice()) {
                return Err(format!("{} is already the assembly's as it stands", step::PATH));
            }
            session
                .stage_derived(
                    step::PATH,
                    written.bytes.clone(),
                    vec![lince_ailuros_project::scene::PATH.to_owned()],
                    step::PRODUCER.to_owned(),
                )
                .map_err(|e| e.to_string())?;
            Ok(written)
        })();
        match staged {
            Err(why) => v.say(w, format!("Export assembly STEP: {why}")),
            Ok(written) => {
                shared.changed(w);
                v.say(
                    w,
                    format!(
                        "Derived {} from {}: {} product(s), {} placed occurrence(s), as STEP AP242.",
                        step::PATH,
                        lince_ailuros_project::scene::PATH,
                        written.products,
                        written.occurrences
                    ),
                );
            }
        }
    });
}

fn explode(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    state: Rc<RefCell<State>>,
    bump: impl Fn(&mut World) + Copy + 'static,
) {
    let row = look::wrap_row(w, section);
    let by = field(w, row, "Explode", "20", 60.);
    {
        let v = view.clone();
        let state = state.clone();
        look::button(w, row, "Explode view", move |w| {
            let typed = look::field_text(w, by);
            let set = decimal("Explode", &typed).and_then(|d| {
                let mm = d.to_f64();
                if mm > 0.0 && mm <= 10_000.0 {
                    Ok(mm)
                } else {
                    Err(format!(
                        "an exploded view carries each occurrence above 0 and at most 10000 mm, \
                         not {}",
                        typed.trim()
                    ))
                }
            });
            match set {
                Err(why) => v.say(w, format!("Explode view: {why}")),
                Ok(mm) => {
                    state.borrow_mut().explode_mm = mm;
                    bump(w);
                    v.say(
                        w,
                        format!(
                            "Exploded the view {} mm. The view only: the design, its solved \
                             poses and the STEP export are unchanged.",
                            model::mm(mm)
                        ),
                    );
                }
            }
        });
    }
    let v = view.clone();
    look::button(w, row, "Collapse view", move |w| {
        state.borrow_mut().explode_mm = 0.0;
        bump(w);
        v.say(w, "The view is assembled again. The design is unchanged.");
    });
}

struct Press {
    at: [f64; 2],
    camera: Camera,
    moved: bool,
    joint: Option<Result<(model::Joint, f64), String>>,
    held: Option<&'static str>,
}

fn joint_under(w: &mut World, view: &Rc<Castle>, field: NodeIdx) -> Result<model::Joint, String> {
    let n = number("Joint", &look::field_text(w, field))?;
    let shared = view.shared(w).ok_or("open a project first")?;
    let session = shared.session.borrow();
    let doc = session.scene();
    let placement = model::assembly(doc)?.ok_or("the project has no assembly yet")?;
    model::joint(doc, placement, n)
}

fn joint_said(j: &model::Joint, now: f64, held: Option<&'static str>) -> String {
    let at = format!(
        "Joint {} at {} {}",
        j.number,
        model::mm(model::shown_value(j.kind, now)),
        model::shown_unit(j.kind)
    );
    match held {
        Some(limit) => format!("{at}: held at its {limit} limit."),
        None => format!("{at}."),
    }
}

fn marks_of(s: &State, turn: u64) -> Marks {
    let mut marks = Marks {
        picked: s.picks.iter().map(|p| (p.number, p.block, p.face)).collect(),
        ..Marks::default()
    };
    if let Some((r, at, travel, ghost)) = &s.removal
        && *at == turn
        && *travel == s.travel
    {
        marks.ghost = ghost.clone();
        if let Some(c) = &r.first {
            marks.witness = c.witness_mm.to_vec();
        }
    }
    marks
}

fn selection_marks(
    shared: &Shared,
    turn: u64,
    boxes: &[model::WorldBox],
) -> (Vec<(usize, usize)>, Vec<model::V3>) {
    match shared.selected() {
        Some(object) => super::bench::assembly::assembly_marks(
            &shared.session.borrow(),
            &shared.project,
            turn,
            &object.key,
            boxes,
        ),
        None => (Vec::new(), Vec::new()),
    }
}

fn designs_text(found: &[(String, Result<Design, String>)]) -> String {
    found
        .iter()
        .map(|(key, d)| match d {
            Ok(d) => format!("{key}: {} block(s)", d.blocks.len()),
            Err(why) => format!("{key}: cannot be used: {why}"),
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn status_text(s: &State, scene: &Scene) -> String {
    let c = s.camera();
    let look = if c.overhead {
        "Assembly overhead · looking straight down".to_owned()
    } else {
        format!(
            "Assembly 3D · orbit yaw {}°, pitch {}°",
            model::mm(c.yaw_deg),
            model::mm(c.pitch_deg)
        )
    };
    let occurrences = scene
        .members
        .iter()
        .map(|m| format!("occurrence {} ({})", m.number, m.design))
        .collect::<Vec<_>>()
        .join(", ");
    let exploded = if s.explode_mm > 0.0 {
        format!(" · exploded {} mm, the view only", model::mm(s.explode_mm))
    } else {
        String::new()
    };
    format!(
        "{look} · {:.2} px per mm at physical scale, scale bar {} mm · {occurrences} · drag \
         joint {}{exploded}",
        c.px_per_mm,
        model::mm(picture::scale_bar(c.px_per_mm)),
        if s.drag_joint { "on" } else { "off" }
    )
}

fn picks_text(picks: &[Pick]) -> String {
    match picks {
        [] => "No face picked: press a face in the Assembly view.".to_owned(),
        [a] => format!("First face: {}. Press the second face.", a.text()),
        [a, b, ..] => format!("First face: {} · second face: {}", a.text(), b.text()),
    }
}

fn mates_text(session: &Session, scene: &Scene, travel: &Travel) -> String {
    let doc = session.scene();
    let numbers: BTreeMap<SlotId, usize> = scene.members.iter().map(|m| (m.slot, m.number)).collect();
    let name = |path: &[SlotId]| match path {
        [slot] => numbers
            .get(slot)
            .map_or_else(|| "?".to_owned(), |n| format!("occurrence {n}")),
        _ => "?".to_owned(),
    };
    let mates = doc
        .placements
        .get(&scene.placement)
        .map(|p| p.mates.clone())
        .unwrap_or_default();
    if mates.is_empty() {
        return "No mates: pick two faces and press Mate.".to_owned();
    }
    mates
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let mut text = format!(
                "mate {}: {} {} to {} {}, {}",
                i + 1,
                name(m.a.path.as_slice()),
                m.a.frame.name,
                name(m.b.path.as_slice()),
                m.b.frame.name,
                m.kind.word()
            );
            if m.kind.travels() {
                let key = (m.a.path.clone(), m.b.path.clone());
                let now = travel.get(&key).copied().unwrap_or(0.0);
                text.push_str(&format!(
                    " from {} to {} {}, at {}",
                    model::mm(model::shown_value(m.kind, m.limits.lower.to_f64())),
                    model::mm(model::shown_value(m.kind, m.limits.upper.to_f64())),
                    model::shown_unit(m.kind),
                    model::mm(model::shown_value(m.kind, now))
                ));
            }
            text
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn joints_text(session: &Session, scene: &Scene, travel: &Travel, dragging: bool) -> String {
    let doc = session.scene();
    let count = doc
        .placements
        .get(&scene.placement)
        .map_or(0, |p| p.mates.len());
    let joints: Vec<String> = (1..=count)
        .filter_map(|n| model::joint(doc, scene.placement, n).ok())
        .map(|j| {
            let now = travel.get(&j.key).copied().unwrap_or(0.0);
            let at = joint_said(&j, now, None);
            let at = at.trim_end_matches('.');
            let edge = if now <= j.lower {
                " (at its lower limit)"
            } else if now >= j.upper {
                " (at its upper limit)"
            } else {
                ""
            };
            format!("{at}{edge}")
        })
        .collect();
    if joints.is_empty() {
        return "No joint: a revolute, prismatic or cylindrical mate travels.".to_owned();
    }
    format!(
        "{} · drag joint {}",
        joints.join(" · "),
        if dragging { "on" } else { "off" }
    )
}

fn removal_status(s: &State, turn: u64) -> String {
    match &s.removal {
        None => "No removal checked: give the moving occurrence, a direction and a distance, then \
                 press Check removal."
            .to_owned(),
        Some((r, at, travel, _)) if *at == turn && *travel == s.travel => model::removal_text(r),
        Some((r, _, _, _)) => format!(
            "{} · the assembly has changed since: press Check removal again",
            model::removal_text(r)
        ),
    }
}

fn steps_text(steps: &[removals::Step]) -> String {
    if steps.is_empty() {
        return "No removal step added: Check removal takes the typed step alone.".to_owned();
    }
    steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            format!(
                "step {}: along ({}, {}, {}) for {} mm",
                i + 1,
                s.along[0],
                s.along[1],
                s.along[2],
                s.distance_mm
            )
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn wide(w: &mut World, row: NodeIdx, name: &str, width: f32) -> NodeIdx {
    let column = look::column(w, row, 2.);
    caption(w, column, name);
    look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        "",
        512,
    )
}

#[derive(Clone, Copy)]
struct Connection {
    insertion: NodeIdx,
    play: NodeIdx,
    fasteners: NodeIdx,
    latches: NodeIdx,
    keys: NodeIdx,
    contacts: NodeIdx,
    tools: NodeIdx,
}

struct TypedConnection {
    insertion: String,
    play: String,
    fasteners: String,
    latches: String,
    keys: String,
    contacts: String,
    tools: String,
}

fn entries(text: &str) -> Vec<String> {
    text.split(';')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Connection {
    fn typed(&self, w: &World) -> TypedConnection {
        let t = |f: NodeIdx| look::field_text(w, f);
        TypedConnection {
            insertion: t(self.insertion),
            play: t(self.play),
            fasteners: t(self.fasteners),
            latches: t(self.latches),
            keys: t(self.keys),
            contacts: t(self.contacts),
            tools: t(self.tools),
        }
    }

    fn show(&self, w: &mut World, r: &removals::Release) {
        let v = |p: &[Decimal; 3]| format!("{}, {}, {}", p[0], p[1], p[2]);
        w.set_field_text(self.insertion, &v(&r.insertion));
        w.set_field_text(self.play, &r.play_mm.to_string());
        let fasteners: Vec<String> =
            r.fasteners.iter().map(|f| format!("{} = {} by {}", f.name, f.kind, f.tool)).collect();
        w.set_field_text(self.fasteners, &fasteners.join("; "));
        let latches: Vec<String> =
            r.latches.iter().map(|l| format!("{} = {}", l.name, l.travel_mm)).collect();
        w.set_field_text(self.latches, &latches.join("; "));
        w.set_field_text(self.keys, &r.keys.join("; "));
        w.set_field_text(self.contacts, &r.contacts.join("; "));
        let tools: Vec<String> =
            r.tools.iter().map(|t| format!("{} = {}", t.name, v(&t.size_mm))).collect();
        w.set_field_text(self.tools, &tools.join("; "));
    }
}

impl TypedConnection {
    fn release(&self, steps: Vec<removals::Act>) -> Result<removals::Release, String> {
        let mut fasteners = Vec::new();
        for e in entries(&self.fasteners) {
            let refuse = || format!("Fasteners: {e:?} is no fastener: write name = what by tool");
            let (name, rest) = e.split_once('=').ok_or_else(refuse)?;
            let (kind, tool) = rest.rsplit_once(" by ").ok_or_else(refuse)?;
            fasteners.push(removals::Fastener {
                name: name.trim().to_owned(),
                kind: kind.trim().to_owned(),
                tool: tool.trim().to_owned(),
            });
        }
        let mut latches = Vec::new();
        for e in entries(&self.latches) {
            let (name, travel) = e
                .split_once('=')
                .ok_or_else(|| format!("Latches: {e:?} is no latch: write name = travel mm"))?;
            latches.push(removals::Latch {
                name: name.trim().to_owned(),
                travel_mm: decimal("Latch travel", travel)?,
            });
        }
        let mut tools = Vec::new();
        for e in entries(&self.tools) {
            let (name, size) = e
                .split_once('=')
                .ok_or_else(|| format!("Connection tools: {e:?} is no tool: write name = x, y, z mm"))?;
            tools.push(removals::Tool {
                name: name.trim().to_owned(),
                size_mm: triple("Tool size", size)?,
            });
        }
        Ok(removals::Release {
            insertion: triple("Insertion along", &self.insertion)?,
            play_mm: decimal("Allowable play", &self.play)?,
            fasteners,
            latches,
            keys: entries(&self.keys),
            contacts: entries(&self.contacts),
            tools,
            steps,
        })
    }
}

fn typed_act(
    typed: &[String; 6],
    plug: &dyn Fn(usize) -> Result<Vec<SlotId>, String>,
) -> Result<removals::Act, String> {
    let [act, target, at, along, distance, size] = typed;
    let target = target.trim();
    let named = || -> Result<String, String> {
        if target.is_empty() {
            return Err(format!("a {act} step names its Release target"));
        }
        Ok(target.to_owned())
    };
    Ok(match act.trim() {
        "tool" => removals::Act::Tool {
            fastener: named()?,
            at: triple("Release at", at)?,
            along: triple("Release along", along)?,
            distance_mm: decimal("Release distance", distance)?,
        },
        "fingers" => removals::Act::Fingers {
            latch: (!target.is_empty()).then(|| target.to_owned()),
            at: triple("Release at", at)?,
            along: triple("Release along", along)?,
            distance_mm: decimal("Release distance", distance)?,
            size_mm: triple("Finger size", size)?,
        },
        "plug" => removals::Act::Plug {
            plug: plug(number("Release target", &named()?)?)?,
            along: triple("Release along", along)?,
            distance_mm: decimal("Release distance", distance)?,
        },
        "part" => removals::Act::Part,
        other => {
            return Err(format!(
                "{other:?} is no release act: tool, fingers, plug or part"
            ));
        }
    })
}

fn acts_text(acts: &[removals::Act]) -> String {
    if acts.is_empty() {
        return "No release step added.".to_owned();
    }
    let v = |p: &[Decimal; 3]| format!("({}, {}, {})", p[0], p[1], p[2]);
    acts.iter()
        .enumerate()
        .map(|(k, a)| {
            let what = match a {
                removals::Act::Tool { fastener, at, along, distance_mm } => {
                    format!("tool undoes {fastener} at {} along {} over {distance_mm} mm", v(at), v(along))
                }
                removals::Act::Fingers { latch, at, along, distance_mm, size_mm } => format!(
                    "fingers {} reach {} along {} over {distance_mm} mm{}",
                    v(size_mm),
                    v(at),
                    v(along),
                    latch.as_ref().map_or(String::new(), |l| format!(", pressing {l}"))
                ),
                removals::Act::Plug { along, distance_mm, .. } => {
                    format!("plug pulled along {} {distance_mm} mm", v(along))
                }
                removals::Act::Part => "the part leaves".to_owned(),
            };
            format!("step {}: {what}", k + 1)
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn saved_text(session: &Session, scene: &Scene) -> String {
    let all = match Removals::read_or_empty(session.bytes_of(removals::PATH)) {
        Ok(all) => all,
        Err(why) => return format!("{} cannot be read: {why}", removals::PATH),
    };
    if all.removals.is_empty() {
        return format!("No removal saved in {}.", removals::PATH);
    }
    all.removals
        .iter()
        .map(|r| {
            let who = scene
                .members
                .iter()
                .find(|m| r.placement == scene.placement && r.moving == [m.slot])
                .map_or_else(
                    || "an occurrence no longer in the assembly".to_owned(),
                    |m| format!("occurrence {} ({})", m.number, m.design),
                );
            format!("{}: {who}, {} step(s)", r.name, r.steps.len())
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(crate) fn material_account(s: &Session, root: SlotId) -> Result<String, String> {
    let doc = s.scene();
    let mut counts = BTreeMap::<String, usize>::new();
    for occurrence in doc.occurrences(root).map_err(|e| e.to_string())? {
        if doc.hidden(&occurrence) || occurrence.path.is_empty() {
            continue;
        }
        let resolved = doc.resolve(&occurrence).map_err(|e| e.to_string())?;
        let definition = doc.definitions.get(&resolved.definition).ok_or("Missing definition")?;
        if definition.slots.is_empty() {
            *counts.entry(definition.name.to_string()).or_default() += 1;
        }
    }
    let (mut kg, mut u, mut unknown) = (0., 0., 0usize);
    let mut lines = Vec::new();
    for (path, count) in counts {
        match super::part::materials::mass_of(s, &path, 293.15) {
            Ok((mass, radius, label)) => {
                kg += count as f64 * mass;
                u += count as f64 * radius;
                lines.push(format!("{count} × {path} · {label} · {mass:.6} ± {radius:.6} kg each"));
            }
            Err(why) => {
                unknown += count;
                lines.push(format!("{count} × {path} unresolved ({why})"));
            }
        }
    }
    Ok(format!("Forecast at 293.15 K · assigned subtotal {kg:.6} ± {u:.6} kg · {unknown} unresolved · {}", lines.join(" | ")))
}

fn assumptions_text(scene: &Scene) -> String {
    let mut seen: Vec<String> = Vec::new();
    for m in &scene.members {
        if let Some(d) = scene.designs.get(&m.design)
            && !seen.iter().any(|k| *k == d.key)
        {
            seen.push(d.key.clone());
        }
    }
    let lines: Vec<String> = seen
        .iter()
        .filter_map(|k| scene.designs.get(k))
        .flat_map(|d| d.assumed.iter().map(move |a| format!("{}: {a}", d.key)))
        .collect();
    if lines.is_empty() {
        "Every dimension is read from a source.".to_owned()
    } else {
        lines.join(" · ")
    }
}

#[cfg(test)]
mod tests;
