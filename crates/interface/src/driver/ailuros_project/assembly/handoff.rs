//! The same resolved geometry supplies the clearance inspector and the motion study.
//! Delivery consumes the saved installation order and the reverse service operations.
use super::*;
use lince_dynamics::jointed::assembly::{ContactPair, Kinematics, kinematics};
use lince_scene::doc::Document;
use lince_world::interference::spatial;
use std::collections::BTreeSet;

pub(crate) const PATH: &str = routing::PATH;

fn order(plan: &routing::Plan, members: &[Member]) -> Result<Vec<String>, String> {
    let ids: Vec<_> = members.iter().map(|m| m.slot.to_string()).collect();
    let list = if plan.order.is_empty() {
        ids.clone()
    } else {
        plan.order.clone()
    };
    let set = |v: &[String]| v.iter().cloned().collect::<BTreeSet<_>>();
    if set(&ids) != set(&list) || ids.len() != list.len() {
        return Err("The assembly changed. Enter every occurrence once in Assembly order".into());
    }
    Ok(list)
}

pub(super) fn save(session: &Session, text: &str, sequence: bool) -> Result<Edit, String> {
    let doc = session.scene();
    let root = model::assembly(doc)?.ok_or("Add occurrences first")?;
    let members = model::members(doc, root);
    let mut plan = routing::read(session)?;
    if sequence {
        plan.order = text
            .split(',')
            .map(|n| routing::member(&members, n))
            .collect::<Result<_, _>>()?;
        order(&plan, &members)?;
    } else {
        plan.limits.clear();
        for value in text.split(',').filter(|s| !s.trim().is_empty()) {
            let (n, d) = value.split_once('=').ok_or("Give occurrence=limit in mm")?;
            let id = routing::member(&members, n)?;
            let limit = decimal("Limit", d)?.to_f64();
            if !(0.0..=100000.).contains(&limit) || plan.limits.insert(id, limit).is_some() {
                return Err("Give one nonnegative dimensional limit per occurrence".into());
            }
        }
    }
    plan.edit()
}

/// Named harness cuts, each with length and outside diameter in mm.
pub(crate) fn cables(s: &Session) -> Result<BTreeMap<String, (f64, f64)>, String> {
    Ok(routing::read(s)?.cuts())
}

pub(crate) fn instructions(s: &Session) -> Result<Vec<String>, String> {
    let doc = s.scene();
    let Some(root) = model::assembly(doc)? else {
        return Ok(vec![]);
    };
    let members = model::members(doc, root);
    let plan = routing::read(s)?;
    let ids = order(&plan, &members)?;
    let removals =
        Removals::read_or_empty(s.bytes_of(removals::PATH)).map_err(|e| e.to_string())?;
    let mut lines = Vec::new();
    if plan.order.is_empty() && !ids.is_empty() {
        lines.push(
            "Proposed sequence in occurrence order. Save an assembly order to confirm.".into(),
        );
    }
    for (i, id) in ids.iter().enumerate() {
        let m = members
            .iter()
            .find(|m| m.slot.to_string() == *id)
            .ok_or("Missing occurrence")?;
        let mut text = format!("{}. Install occurrence {} ({})", i + 1, m.number, m.design);
        let mut known = false;
        for r in removals
            .removals
            .iter()
            .filter(|r| r.placement == root && r.moving == [m.slot])
        {
            known = true;
            text += &format!(" · replaceable via {} · insert ", r.name);
            let mut moves = Vec::new();
            for step in r.steps.iter().rev() {
                let d = step.direction().map_err(|e| e.to_string())?.map(|x| -x);
                moves.push(format!("{} mm along {d:.3?}", step.distance_mm));
            }
            text += &moves.join(", then ");
            if let Some(release) = &r.release {
                release.check()?;
                text += &format!(
                    " · tools {}",
                    release
                        .tools
                        .iter()
                        .map(|t| format!(
                            "{} ({} × {} × {} mm)",
                            t.name, t.size_mm[0], t.size_mm[1], t.size_mm[2]
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                for act in release.steps.iter().rev() {
                    use removals::Act::*;
                    match act {
                        Tool { fastener, .. } => {
                            text += &format!(
                                " · fit {fastener} with {}",
                                release.tool_of(fastener).ok_or("Missing tool")?.name
                            )
                        }
                        Fingers { latch: Some(l), .. } => text += &format!(" · engage latch {l}"),
                        Fingers { .. } => text += " · guide by hand",
                        Plug { plug, .. } => {
                            text += &format!(
                                " · reconnect plug {}",
                                plug.iter()
                                    .map(ToString::to_string)
                                    .collect::<Vec<_>>()
                                    .join("/")
                            )
                        }
                        Part => {}
                    }
                }
            } else {
                text += " · tools unspecified"
            }
        }
        if !known {
            text += " · replacement and tools unspecified"
        }
        lines.push(text);
    }
    if removals
        .removals
        .iter()
        .any(|r| r.placement != root || !members.iter().any(|m| r.moving == [m.slot]))
    {
        return Err(
            "A saved service path no longer identifies a unit. Review saved removals".into(),
        );
    }
    lines.extend(plan.instructions(s, &members));
    Ok(lines)
}

fn check_limits(scene: &Scene, plan: &routing::Plan) -> Result<(), String> {
    if plan
        .limits
        .keys()
        .any(|id| !scene.members.iter().any(|m| m.slot.to_string() == *id))
    {
        return Err(
            "A dimensional limit refers to a missing occurrence. Save the limits again".into(),
        );
    }
    Ok(())
}

/// Follow the same rooted mate graph as the pose solver. A rotation through
/// theta can move a point at distance r by at most 2 r sin(theta/2). Sum these
/// contributions along the path, measuring the lever at the farthest corner.
/// Common upstream play on two branches is conservatively included on both.
fn play_bounds(doc: &Document, scene: &Scene, k: &Kinematics) -> Vec<f64> {
    let mates = &doc.placements[&scene.placement].mates;
    let mut paths = BTreeMap::<SlotId, Vec<usize>>::new();
    for m in &scene.members {
        if paths.contains_key(&m.slot) { continue; }
        paths.insert(m.slot, Vec::new());
        let mut next = std::collections::VecDeque::from([m.slot]);
        while let Some(slot) = next.pop_front() {
            for (i, c) in k.constraints.iter().enumerate() {
                let (a, b) = (k.paths[c.a][0], k.paths[c.b][0]);
                let child = if a == slot { b } else if b == slot { a } else { continue };
                if !paths.contains_key(&child) {
                    let mut path = paths[&slot].clone();
                    path.push(i);
                    paths.insert(child, path);
                    next.push_back(child);
                }
            }
        }
    }
    scene.boxes.iter().map(|body| paths[&body.slot].iter().map(|&i| {
        let c = &k.constraints[i];
        let tolerance = &mates[i].tolerance;
        let angle = tolerance.angular.to_f64().abs().min(180.).to_radians();
        let reach = [&c.anchor_a, &c.anchor_b].into_iter().flat_map(|anchor| {
            let pivot = model::scale(anchor.origin_m, 1000.);
            body.corners().map(|p| {
                let d = model::sub(p, pivot);
                model::dot(d, d).sqrt()
            })
        }).fold(0., f64::max);
        tolerance.linear.to_f64().abs() * 1000. + 2. * reach * (0.5 * angle).sin()
    }).sum()).collect()
}

pub(super) fn apply_limits(doc: &Document, scene: &mut Scene, travel: &Travel, plan: &routing::Plan) -> Result<(), String> {
    check_limits(scene, plan)?;
    let poses = model::poses(doc, scene.placement, travel)?;
    let k = kinematics(doc, scene.placement, &poses, Vec::new()).map_err(|e| e.to_string())?;
    let play = play_bounds(doc, scene, &k);
    for (body, play) in scene.boxes.iter_mut().zip(play) {
        body.limit_mm = plan
            .limits
            .get(&body.slot.to_string())
            .copied()
            .unwrap_or(0.) + play;
    }
    Ok(())
}

pub(super) fn inspect(
    doc: &Document,
    scene: &Scene,
    travel: &Travel,
    plan: &routing::Plan,
) -> Result<(Vec<String>, Kinematics), String> {
    check_limits(scene, plan)?;
    let poses = model::poses(doc, scene.placement, travel)?;
    let mut lines = Vec::new();
    let mut k = kinematics(doc, scene.placement, &poses, Vec::new()).map_err(|e| e.to_string())?;
    let play = play_bounds(doc, scene, &k);
    let mut contacts = Vec::new();
    let bodies = scene
        .boxes
        .iter()
        .map(WorldBox::spatial)
        .collect::<Result<Vec<_>, _>>()?;
    for (i, a) in scene.boxes.iter().enumerate() {
        for (j, b) in scene.boxes.iter().enumerate().skip(i + 1) {
            if a.path == b.path {
                continue;
            }
            let (x, y) = (&bodies[i], &bodies[j]);
            let limits = [a, b].map(|body| {
                plan.limits
                    .get(&body.slot.to_string())
                    .copied()
                    .unwrap_or(0.)
            });
            let c = spatial::clearance(x, y)?.with_limits(limits[0] + limits[1] + play[i] + play[j]);
            let mate = doc.placements[&scene.placement].mates.iter().enumerate().find(|(_, m)| {
                (a.path.starts_with(&m.a.path) && b.path.starts_with(&m.b.path))
                    || (a.path.starts_with(&m.b.path) && b.path.starts_with(&m.a.path))
            });
            let relation = mate.map_or_else(String::new, |(n, m)| format!(
                " · mate {} {} on {} ↔ {} · play {} mm, {}°",
                n + 1, m.kind.word(), m.a.frame.name, m.b.frame.name,
                m.tolerance.linear.to_f64() * 1000., m.tolerance.angular
            ));
            let envelope = x.envelope || y.envelope;
            let (lo, hi) = c.interval_mm();
            let preview = x.preview || y.preview;
            let decision = if preview {
                "unresolved contact"
            } else if c.clear() {
                "clear"
            } else if mate.is_some() && !envelope && limits == [0.,0.] && play[i] + play[j] == 0.
                && c.gap_mm.abs() <= 1e-7 && c.bound_mm <= 1e-6
            {
                "nominal mate contact"
            } else if !envelope && c.interfering() {
                "interference"
            } else {
                "unresolved contact"
            };
            let basis = if preview {
                "preview only · physical dimensions unverified"
            } else if envelope {
                "outer envelope only"
            } else {
                "accepted geometry"
            };
            let names = [a, b].map(|w| {
                format!(
                    "#{} {} {} [{}]",
                    w.number,
                    w.design,
                    w.name,
                    w.path
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("/")
                )
            });
            let points = c.witness.each_ref().map(|p| p.point_mm);
            lines.push(format!("{} ↔ {} · {decision} · {basis} · gap {:.4} mm · limits ±{} + ±{} mm · accumulated play ±{:.6} + ±{:.6} mm{relation} · geometry ±{:.6} mm · interval [{lo:.6}, {hi:.6}] mm · witnesses {:.4?} and {:.4?} mm",
                names[0],names[1],c.gap_mm,limits[0],limits[1],play[i],play[j],x.error_mm+y.error_mm,points[0],points[1]));
            if preview || !c.clear() {
                contacts.push(ContactPair {
                    paths: [a.path.clone(), b.path.clone()],
                    features: names,
                    points_m: points.map(|v| v.map(|x| x / 1000.)),
                    gap_m: c.gap_mm / 1000.,
                    bound_m: c.bound_mm / 1000.,
                    envelope,
                    preview,
                });
            }
        }
    }
    k.contacts = contacts;
    Ok((lines, k))
}

/// A single solved snapshot for the inspector and Motion study. Geometry is
/// in assembly millimetres, poses and joint anchors in metres. No editor keeps
/// a second list of mates or contact candidates.
pub(crate) struct MotionInput {
    pub root: SlotId,
    pub members: Vec<Member>,
    pub poses: BTreeMap<SlotId, lince_scene::doc::Pose>,
    pub boxes: Vec<WorldBox>,
    pub kinematics: Kinematics,
    pub intervals: Vec<String>,
}

pub(crate) fn transfer(session: &Session, turn: u64, travel: &Travel) -> Result<MotionInput, String> {
    let found = model::designs(&session.project().0, turn, session);
    let mut scene = scene_of(session, &found, travel)?;
    let plan = routing::read(session)?;
    let doc = session.scene();
    let (intervals, kinematics) = inspect(doc, &scene, travel, &plan)?;
    let poses = model::poses(doc, scene.placement, travel)?;
    let play = play_bounds(doc, &scene, &kinematics);
    for (body, play) in scene.boxes.iter_mut().zip(play) {
        body.limit_mm = plan.limits.get(&body.slot.to_string()).copied().unwrap_or(0.) + play;
    }
    Ok(MotionInput {
        root: scene.placement, members: scene.members, poses, boxes: scene.boxes,
        kinematics, intervals,
    })
}

pub(crate) fn motion(k: &Kinematics) -> String {
    let mut lines = vec![format!(
        "{} bodies · {} joints · {} contact candidates",
        k.paths.len(),
        k.constraints.len(),
        k.contacts.len()
    )];
    for c in &k.constraints {
        lines.push(format!(
            "{} {} to {} · {} m {:.5?} axes {:.5?} · {} m {:.5?} axes {:.5?} · limits {:?} {}",
            c.kind.name(),
            k.paths[c.a][0],
            k.paths[c.b][0],
            c.anchor_a.name,
            c.anchor_a.origin_m,
            c.anchor_a.basis,
            c.anchor_b.name,
            c.anchor_b.origin_m,
            c.anchor_b.basis,
            c.limits,
            if c.kind.name() == "revolute" {
                "rad"
            } else {
                "m"
            }
        ));
    }
    for pair in &k.contacts {
        lines.push(format!(
            "{} ↔ {} · {:.6?} m · {:.6} ± {:.6} m{}",
            pair.features[0],
            pair.features[1],
            pair.points_m,
            pair.gap_m,
            pair.bound_m,
            if pair.preview {
                " · preview only · physical gap unknown"
            } else if pair.envelope {
                " · outer envelope only"
            } else {
                ""
            }
        ));
    }
    lines.join(" | ")
}

pub(super) fn controls(
    w: &mut World,
    column: NodeIdx,
    view: &Rc<Castle>,
    state: Rc<RefCell<State>>,
    tick: Signal<u64>,
) {
    let section = group(w, column, "Assembly checks");
    caption(
        w,
        section,
        "Limits in mm by occurrence, e.g. 1=0.2, 2=0.1. Omitted limits are nominal. List installation numbers in order.",
    );
    let row = look::wrap_row(w, section);
    for (name, label, sequence) in [
        ("Dimensional limits", "Save limits", false),
        ("Assembly order", "Save order", true),
    ] {
        let col = look::column(w, row, 2.);
        caption(w, col, name);
        let f = look::input(
            w,
            col,
            LayoutStyle::default().w(Sizing::Fixed(220.)),
            name,
            "",
            8192,
        );
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let edit = save(&shared.session.borrow(), &look::field_text(w, f), sequence);
            match edit {
                Ok(e) => apply_edit(w, &v, &shared, label, e),
                Err(e) => v.say(w, e),
            }
        });
    }
    let result = w.signal(None::<(String, u64, Travel, [String; 2])>);
    let v = view.clone();
    let st = state.clone();
    look::button(w, row, "Inspect contacts", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let turn = w.get(shared.turn);
        let travel = st.borrow().travel.clone();
        let check = || -> Result<[String; 2], String> {
            let s = shared.session.borrow();
            let MotionInput { intervals: lines, kinematics: k, .. } = transfer(&s, turn, &travel)?;
            Ok([
                if lines.is_empty() {
                    "No distinct parts to compare".into()
                } else {
                    lines.join(" | ")
                },
                motion(&k),
            ])
        };
        let text = check().unwrap_or_else(|e| [e.clone(), e]);
        w.set(result, Some((shared.project.0.clone(), turn, travel, text)));
    });
    for (i, title) in ["Contact intervals", "Motion input"]
        .into_iter()
        .enumerate()
    {
        let v = view.clone();
        let st = state.clone();
        value(w, section, title, move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("No project opened.");
            };
            let turn = w.get(shared.turn);
            let _ = w.get(tick);
            match w.get(result) {
                Some((id, t, tr, text))
                    if id == shared.project.0 && t == turn && tr == st.borrow().travel =>
                {
                    Arc::from(text[i].as_str())
                }
                _ => Arc::from("Inspect contacts at the current pose."),
            }
        });
    }
    let v = view.clone();
    value(w, section, "Installation sequence", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        let text = instructions(&shared.session.borrow())
            .map(|v| v.join(" | "))
            .unwrap_or_else(|e| e);
        Arc::from(text)
    });
}
