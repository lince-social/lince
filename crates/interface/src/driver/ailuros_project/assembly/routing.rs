//! Assembly planning data. Occurrence numbers are input shorthand only. Each persisted
//! anchor is in its occurrence frame and follows the solver, including a dragged joint.
use super::*;
use model::{V3, add, dot, scale, sub};
use serde::{Deserialize, Serialize};

pub(super) const PATH: &str = "assembly/routing.json";
const SCHEMA: &str = "ailuros.routing/1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    schema: String,
    routes: BTreeMap<String, Route>,
    pub(super) limits: BTreeMap<String, f64>,
    pub(super) order: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Route {
    anchors: Vec<(String, V3)>,
    length: f64,
    radius: f64,
    relief: f64,
    diameter: f64,
    excursion: V3,
}

pub(super) fn read(session: &Session) -> Result<Plan, String> {
    let Some(bytes) = session.bytes_of(PATH) else {
        return Ok(Plan {
            schema: SCHEMA.into(),
            routes: BTreeMap::new(),
            limits: BTreeMap::new(),
            order: Vec::new(),
        });
    };
    let p: Plan = serde_json::from_slice(bytes).map_err(|e| format!("{PATH} · {e}"))?;
    if p.schema != SCHEMA || p.limits.values().any(|v| !(0.0..=100000.).contains(v)) {
        return Err(format!("Review the schema or dimensional limits in {PATH}"));
    }
    p.check_routes()?;
    Ok(p)
}

impl Plan {
    fn check_routes(&self) -> Result<(), String> {
        for (name, route) in &self.routes {
            if name.trim().is_empty() || name != name.trim() || name.chars().any(char::is_control) {
                return Err("Give each harness a visible name".into());
            }
            route.check().map_err(|why| format!("{name} · {why}"))?;
        }
        Ok(())
    }

    pub(super) fn cuts(&self) -> BTreeMap<String, (f64, f64)> {
        self.routes.iter().map(|(name, route)| {
            (name.clone(), (route.length, route.diameter))
        }).collect()
    }

    /// The assembly sheet uses the same seating pose and stroke calculation as
    /// the inspector. Never substitute a previous solution for a missing clamp.
    pub(super) fn instructions(&self, s: &Session, members: &[Member]) -> Vec<String> {
        self.routes.iter().map(|(name, route)| {
            let guides = route.anchors.iter().enumerate().map(|(i, (id, p))| {
                let role = if i == 0 { "start" }
                    else if i + 1 == route.anchors.len() { "plug" }
                    else { "clamp" };
                let at = members.iter().find(|m| m.slot.to_string() == *id)
                    .map_or_else(|| format!("missing {id}"), |m| format!("#{}", m.number));
                format!("{role} {at} at {p:?} mm")
            }).collect::<Vec<_>>().join(" → ");
            let report = route.points(s, &Travel::new())
                .and_then(|p| route.report(p))
                .unwrap_or_else(|why| format!("unresolved · {why}"));
            format!(
                "Harness {name} · {guides} · cut {} mm · diameter {} mm · bend radius {} mm · strain relief {} mm each end · plug stroke {:?} mm · {report}",
                route.length, route.diameter, route.radius, route.relief, route.excursion
            )
        }).collect()
    }

    /// Compare a plug move on this board occurrence. The cable definition
    /// identifies the end. A guide on a different occurrence cannot stand
    /// in for it, even if its coordinates happen to match.
    pub(super) fn moved_plug(
        &mut self, s: &Session, harness: &str, end: usize, board: &str,
        before: [i64; 2], after: [i64; 2],
    ) -> Result<String, String> {
        let route = self.routes.get_mut(harness).ok_or("No matching assembly harness route.")?;
        let at = if end == 0 { 0 } else { route.anchors.len() - 1 };
        let root = model::assembly(s.scene())?.ok_or("Place the board in the assembly.")?;
        let placed = model::members(s.scene(), root);
        let slot = &route.anchors[at].0;
        if !placed.iter().any(|m| m.design == board && m.slot.to_string() == *slot) {
            return Err("Resolve this cable end to the board occurrence.".into());
        }
        // Board coordinates use +y down, the assembly uses +y up.
        let anchor = |xy: [i64;2]| [xy[0] as f64 / 1e6, -(xy[1] as f64) / 1e6, route.anchors[at].1[2]];
        let (old,new) = (anchor(before),anchor(after));
        let now = route.anchors[at].1;
        let state = if norm(sub(now,new)) <= 1e-6 { "anchor follows the plug" }
            else if norm(sub(now,old)) <= 1e-6 { "update the plug anchor" }
            else { return Err("Check the guide offset. A displaced contact needs its own bound anchor.".into()) };
        route.anchors[at].1 = old;
        let initial = route.points(s,&Travel::new()).and_then(|p|route.report(p))
            .unwrap_or_else(|e|format!("previously unresolved · {e}"));
        route.anchors[at].1 = new;
        let moved = route.report(route.points(s,&Travel::new())?)?;
        Ok(format!("{state} · {old:?} → {new:?} mm · before {initial} · moved {moved}"))
    }

    pub(super) fn edit(&self) -> Result<Edit, String> {
        self.check_routes()?;
        Ok(Edit::Source {
            path: PATH.into(),
            bytes: serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?,
        })
    }
}

pub(super) fn member(members: &[Member], n: &str) -> Result<String, String> {
    let i = number("Occurrence", n)?;
    members
        .iter()
        .find(|m| m.number == i)
        .map(|m| m.slot.to_string())
        .ok_or_else(|| format!("Occurrence {i} is missing"))
}

fn norm(v: V3) -> f64 {
    dot(v, v).sqrt()
}
fn xyz(s: &str) -> Result<V3, String> {
    Ok(triple("Position", s)?.map(|d| d.to_f64()))
}

impl Route {
    fn check(&self) -> Result<(), String> {
        if !(2..=64).contains(&self.anchors.len())
            || self.anchors.iter().any(|(id, _)| id.trim().is_empty())
            || self
                .anchors
                .iter()
                .flat_map(|(_, v)| v)
                .chain(&self.excursion)
                .any(|x| !x.is_finite() || x.abs() > 100000.)
        {
            return Err("Give two endpoints and up to 62 clamps within ±100000 mm".into());
        }
        if !(self.length > 0.
            && self.diameter > 0.
            && self.radius >= self.diameter / 2.
            && self.relief >= 0.)
            || [self.length, self.diameter, self.radius, self.relief]
                .iter()
                .any(|v| *v > 1e6)
        {
            return Err("Use positive length and diameter, bend radius at least half the diameter, and nonnegative strain relief".into());
        }
        Ok(())
    }

    fn points(&self, session: &Session, travel: &Travel) -> Result<Vec<V3>, String> {
        let doc = session.scene();
        let root = model::assembly(doc)?.ok_or("Add occurrences first")?;
        let poses = model::poses(doc, root, travel)?;
        self.anchors
            .iter()
            .map(|(id, p)| {
                let pose = poses
                    .iter()
                    .find(|(k, _)| k.to_string() == *id)
                    .ok_or_else(|| format!("Anchor {id} is missing. Reroute the cable"))?
                    .1;
                Ok(scale(pose.apply(scale(*p, 0.001)), 1000.))
            })
            .collect()
    }

    // Clamps prescribe the virtual corners of a tangent circular bend. Its setback on
    // each adjoining span is R tan(turn/2). Adjacent bends share the span's budget.
    fn measure(&self, p: &[V3]) -> Result<(f64, f64, f64), String> {
        if p.len() < 2 || p.iter().flatten().any(|v| !v.is_finite()) {
            return Err("Resolve both harness endpoints and every clamp first".into());
        }
        let mut spans = Vec::new();
        let mut dirs = Vec::new();
        for pair in p.windows(2) {
            let v = sub(pair[1], pair[0]);
            let d = norm(v);
            if d < 1e-8 {
                return Err("Coincident anchors leave no cable direction".into());
            }
            spans.push(d);
            dirs.push(scale(v, 1. / d));
        }
        let mut trim = vec![0.; p.len()];
        let mut length = spans.iter().sum::<f64>();
        for (i, d) in dirs.windows(2).enumerate() {
            let angle = dot(d[0], d[1]).clamp(-1., 1.).acos();
            if angle > std::f64::consts::PI - 1e-8 {
                return Err("A reversal needs another guide for the loop".into());
            }
            trim[i + 1] = (angle * 0.5).tan();
            length += self.radius * (angle - 2. * trim[i + 1]);
        }
        let mut available = f64::INFINITY;
        let mut straight = f64::INFINITY;
        for (i, d) in spans.iter().enumerate() {
            let ends = (i == 0) as usize + (i + 1 == spans.len()) as usize;
            let t = trim[i] + trim[i + 1];
            if ends > 0 {
                straight = straight.min((d - self.radius * t) / ends as f64);
            }
            if t > 1e-10 {
                available = available.min((d - self.relief * ends as f64) / t);
            }
        }
        if straight + 1e-8 < self.relief {
            return Err(format!(
                "Strain relief needs {:.3} mm at each end, only {straight:.3} mm available",
                self.relief
            ));
        }
        if available + 1e-8 < self.radius {
            return Err(format!(
                "Bend needs {:.3} mm radius, only {available:.3} mm fits",
                self.radius
            ));
        }
        Ok((length, available, straight))
    }

    fn centreline(&self, points: &[V3]) -> Vec<V3> {
        let end = points.len() - 1;
        let mut line = vec![points[0]];
        for corner in points.windows(3) {
            let [a, b, c] = [corner[0], corner[1], corner[2]];
            let u = scale(sub(b, a), 1. / norm(sub(b, a)));
            let v = scale(sub(c, b), 1. / norm(sub(c, b)));
            let theta = dot(u, v).clamp(-1., 1.).acos();
            if theta < 1e-7 {
                line.push(b);
                continue;
            }
            let r = self.radius;
            let n = scale(sub(v, scale(u, theta.cos())), 1. / theta.sin());
            let entry = sub(b, scale(u, r * (theta / 2.).tan()));
            for i in 0..=16 {
                let (sin, cos) = (theta * i as f64 / 16.).sin_cos();
                line.push(add(entry, add(scale(u, r * sin), scale(n, r * (1. - cos)))));
            }
        }
        line.push(points[end]);
        line
    }

    fn report(&self, mut p: Vec<V3>) -> Result<String, String> {
        self.check()?;
        let (initial, _, _) = self.measure(&p)?;
        let end = p.len() - 1;
        let start = p[end];
        let mut required = initial;
        let mut peak_at = 0.;
        let mut min_radius = f64::INFINITY;
        let mut relief = f64::INFINITY;
        // Only the last span moves. Its shortest length is attained at the orthogonal
        // projection. On each subinterval also check the extremum of the turn.
        let d = self.excursion;
        let u = if norm(d) > 0. {
            (dot(sub(p[end - 1], start), d) / dot(d, d)).clamp(0., 1.)
        } else {
            0.
        };
        for t in [0., 1., u] {
            p[end] = add(start, scale(d, t));
            let (len, r, s) = self.measure(&p)?;
            if len > required {
                required = len;
                peak_at = t;
            }
            min_radius = min_radius.min(r);
            relief = relief.min(s);
        }
        // Tighten the length bound for an interior maximum due to a changing bend.
        // Straight span length is convex and rounding can only shorten a polyline.
        let mut upper = required;
        if norm(d) > 0. && end >= 2 {
            let prev = sub(p[end - 1], p[end - 2]);
            let axis = scale(prev, 1. / norm(prev));
            let mut old = start;
            let mut last = initial;
            for i in 1..=128 {
                p[end] = add(start, scale(d, i as f64 / 128.));
                let (len, r, s) = self.measure(&p)?;
                if len > required {
                    required = len;
                    peak_at = i as f64 / 128.;
                }
                min_radius = min_radius.min(r);
                relief = relief.min(s);
                let a = sub(old, p[end - 1]);
                let b = sub(p[end], p[end - 1]);
                let delta = sub(b, a);
                let dd = dot(delta, delta);
                if dd == 0. {
                    old = p[end];
                    last = len;
                    continue;
                }
                let x = (-dot(a, delta) / dd).clamp(0., 1.);
                let shortest = norm(add(a, scale(delta, x)));
                let tangent = |v: V3| ((dot(axis, v) / norm(v)).clamp(-1., 1.).acos() / 2.).tan();
                // The derivative of axis·v/|v| for v=a+t·delta has a linear
                // numerator. Check it even when both sampled ends look feasible.
                let mut t_max = tangent(a).max(tangent(b));
                let ad = dot(a, delta);
                let slope = dot(axis, delta) * ad - dot(axis, a) * dd;
                if slope != 0. {
                    let t = (dot(axis, a) * ad - dot(axis, delta) * dot(a, a)) / slope;
                    if (0.0..1.).contains(&t) {
                        let at = add(a, scale(delta, t));
                        t_max = t_max.max(tangent(at));
                        let mut extreme = p.clone();
                        extreme[end] = add(p[end - 1], at);
                        let (len, r, s) = self.measure(&extreme)?;
                        if len > required {
                            required = len;
                            peak_at = (i as f64 - 1. + t) / 128.;
                        }
                        min_radius = min_radius.min(r);
                        relief = relief.min(s);
                    }
                }
                let max_trim = self.radius * t_max;
                if shortest + 1e-8 < max_trim + self.relief {
                    return Err(
                        "Strain relief along the moving span is unresolved. Move the last clamp"
                            .into(),
                    );
                }
                relief = relief.min(shortest - max_trim);
                if t_max > 1e-10 {
                    min_radius = min_radius.min((shortest - self.relief) / t_max);
                }
                // |angle change| <= travel / minimum span. d(trim correction)/d(angle)
                // is -R tan²(angle/2). A possible interior peak stays within this bound.
                let rate = max_trim * max_trim / (self.radius * shortest);
                // The straight span is convex. Only the arc correction may lift
                // the maximum above the larger of the endpoint values.
                upper = upper.max(last.max(len) + rate * norm(delta));
                old = p[end];
                last = len;
            }
        }
        upper = upper.max(required);
        let slack = self.length - initial;
        let verdict = if required > self.length + 1e-8 {
            format!(
                "Cannot mate without stretching by {:.3} mm at {:.2}% of stroke (plug at {:.3?} mm)",
                required - self.length,
                peak_at * 100.,
                add(start, scale(d, peak_at))
            )
        } else if upper > self.length + 1e-8 {
            "Length unresolved through motion. Add slack or another guide".into()
        } else {
            "Length sufficient".into()
        };
        // Distances from a point on the loop to its two endpoints sum to at most L.
        // Project that ellipsoid onto each world axis over the entire stroke.
        let a = scale(add(p[0], start), 0.5);
        let b = add(a, scale(d, 0.5));
        // A short cable cannot reach its demanded path. Enclose that path too,
        // including the plug at the pose where the shortfall was observed.
        let length = self.length.max(upper);
        let r = [0, 1, 2].map(|i| {
            let mut transverse = sub(start, p[0]);
            let mut shift = d;
            transverse[i] = 0.;
            shift[i] = 0.;
            let sq = dot(shift, shift);
            let t = if sq > 0. { (-dot(transverse, shift) / sq).clamp(0., 1.) } else { 0. };
            let v = add(transverse, scale(shift, t));
            ((length * length - dot(v, v)).max(0.).sqrt() + self.diameter) / 2.
        });
        let lo = [0, 1, 2].map(|i| a[i].min(b[i]) - r[i]);
        let hi = [0, 1, 2].map(|i| a[i].max(b[i]) + r[i]);
        let radius = if min_radius.is_finite() {
            format!(
                "{:.3} mm (space for at least {min_radius:.3} mm)",
                self.radius
            )
        } else {
            "straight".into()
        };
        Ok(format!(
            "route {initial:.3} mm · slack {slack:.3} mm · minimum bend {radius} · end straight ≥ {relief:.3} mm · peak demand {required:.3}–{upper:.3} mm · remaining slack ≥ {:.3} mm · {verdict} · swept loop outer bound {lo:.3?} to {hi:.3?} mm",
            self.length - upper
        ))
    }
}

/// The seated cable is stationary while an unrelated occurrence moves. Clip every
/// span against the complete path, including the interiors of the removal steps.
/// A free loop can occupy more space than the tangent path. Its endpoint ellipsoid
/// bounds that space without making up a hanging shape or a gravity direction.
fn crossing(route: &Route, p: &[V3], body: &WorldBox, removal: &Removal) -> Result<Option<String>, String> {
    use lince_world::interference::spatial::span_sweep;
    let (need, _, _) = route.measure(p)?;
    if need > route.length + 1e-8 {
        return Ok(Some(format!("cannot seat without {:.3} mm of stretch", need - route.length)));
    }
    let line = route.centreline(p);
    let cable = route.diameter / 2. + body.limit_mm;
    let error = if p.len() > 2 { route.radius * (1. - (std::f64::consts::PI / 32.).cos()) } else { 0. };
    let ends = sub(p[p.len() - 1], p[0]);
    let centre = add(p[0], scale(ends, 0.5));
    let free_half = [0, 1, 2].map(|i| {
        let a = dot(ends, body.axes[i]);
        body.half[i] + (route.length.powi(2) - dot(ends, ends) + a * a).max(0.).sqrt() / 2.
    });
    let mut at = body.centre;
    let mut offset = 0.;
    let mut loose = None;
    for &(dir, length) in &removal.steps {
        let shift = scale(dir, length);
        let hit = line.windows(2).filter_map(|span| {
            span_sweep([span[0], span[1]], at, body.axes, body.half, shift, cable + error)
        }).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((t, point)) = hit {
            return Ok(Some(format!(
                "possible catch on {} after {:.3} mm at {point:.3?} mm · tube + limits + chord allowance {:.3} mm",
                body.name, offset + length * t, cable + error
            )));
        }
        if loose.is_none() && route.length > need + 1e-8
            && let Some((t, _)) = span_sweep([centre; 2], at, body.axes, free_half, shift, cable)
        {
            loose = Some(format!(
                "unrestrained slack may reach {} after {:.3} mm. Add a guide or secure the loop",
                body.name, offset + length * t
            ));
        }
        at = add(at, shift);
        offset += length;
    }
    Ok(loose)
}

pub(super) fn check_removal(
    session: &Session,
    travel: &Travel,
    scene: &Scene,
    removal: &mut Removal,
) -> Result<(), String> {
    let plan = read(session)?;
    let mut findings = Vec::new();
    for (name, route) in &plan.routes {
        let p = route.points(session, travel)?;
        for body in scene.boxes.iter().filter(|b| b.number == removal.moving) {
            if route.anchors.iter().any(|(id, _)| *id == body.slot.to_string()) {
                findings.push(format!("harness {name} moves with the part. Disconnect or secure it first"));
                break;
            }
            if let Some(why) = crossing(route, &p, body, removal)? {
                findings.push(format!("harness {name} · {why}"));
                break;
            }
        }
    }
    if !findings.is_empty() {
        findings.extend(removal.unresolved.take());
        removal.unresolved = Some(findings.join(" · "));
    }
    Ok(())
}

/// Construct the very same tangent arcs used in the cut calculation. The second
/// centreline shows the plug at full extension. Clamps stay at the guide intersections.
pub(super) fn overlay(s: &Session, travel: &Travel) -> Vec<(Vec<V3>, bool)> {
    let mut lines = Vec::new();
    let Ok(plan) = read(s) else { return lines };
    for route in plan.routes.values() {
        let Ok(mut points) = route.points(s, travel) else {
            continue;
        };
        for moved in [false, true] {
            let end = points.len() - 1;
            if moved {
                if norm(route.excursion) == 0. {
                    continue;
                }
                points[end] = add(points[end], route.excursion);
            }
            if route.measure(&points).is_err() {
                continue;
            }
            let line = route.centreline(&points);
            lines.push((line, moved));
        }
    }
    lines
}

fn load_route(s: &Session, name: &str) -> Result<[String; 4], String> {
    let plan = read(s)?;
    let route = plan.routes.get(name.trim()).ok_or("Name a saved harness")?;
    let doc = s.scene();
    let members = model::members(doc, model::assembly(doc)?.ok_or("No assembly")?);
    let print = |[x, y, z]: V3| format!("{x},{y},{z}");
    let anchors = route
        .anchors
        .iter()
        .map(|(id, v)| {
            let n = members
                .iter()
                .find(|m| m.slot.to_string() == *id)
                .ok_or("Missing anchor. Reroute this harness")?
                .number;
            Ok(format!("{n}@{}", print(*v)))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok([
        anchors.join(";"),
        route.length.to_string(),
        print([route.radius, route.relief, route.diameter]),
        print(route.excursion),
    ])
}

fn make(session: &Session, travel: &Travel, fields: [String; 5]) -> Result<Edit, String> {
    let [name, route, stock, bend, motion] = fields;
    let name = name.trim();
    if name.is_empty() {
        return Err("Name the harness".into());
    }
    let doc = session.scene();
    let members = model::members(doc, model::assembly(doc)?.ok_or("Add occurrences first")?);
    let anchors = route
        .split(';')
        .map(|s| {
            let (n, v) = s
                .split_once('@')
                .ok_or("Give occurrence@x,y,z for each endpoint and clamp")?;
            Ok((member(&members, n)?, xyz(v)?))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let [radius, relief, diameter] = xyz(&bend)?;
    let r = Route {
        anchors,
        length: decimal("Cut length", &stock)?.to_f64(),
        radius,
        relief,
        diameter,
        excursion: xyz(&motion)?,
    };
    r.check()?;
    r.report(r.points(session, travel)?)?;
    let mut p = read(session)?;
    p.routes.insert(name.into(), r);
    p.edit()
}

pub(super) fn controls(
    w: &mut World,
    column: NodeIdx,
    view: &Rc<Castle>,
    state: Rc<RefCell<State>>,
    tick: Signal<u64>,
) {
    let section = group(w, column, "Harness routing");
    caption(
        w,
        section,
        "Plug stroke is a straight displacement in assembly x, y, z (mm).",
    );
    caption(
        w,
        section,
        "Start, clamps and plug in local mm · separate occurrence@x,y,z points with ;",
    );
    caption(
        w,
        section,
        "Blue shows the seated route and orange the plug at full stroke. The bounds include free slack.",
    );
    let row = look::wrap_row(w, section);
    let fields = [
        field(w, row, "Harness name", "", 100.),
        {
            let col = look::column(w, row, 2.);
            caption(w, col, "Harness anchors");
            look::input(
                w,
                col,
                lince_content::style::LayoutStyle::default()
                    .w(lince_content::style::Sizing::Fixed(280.)),
                "Harness anchors",
                "",
                4096,
            )
        },
        field(w, row, "Cut length", "", 80.),
        field(w, row, "Radius, relief, diameter", "", 140.),
        field(w, row, "Plug stroke", "0,0,0", 100.),
    ];
    let v = view.clone();
    look::button(w, row, "Load harness", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let held = load_route(&shared.session.borrow(), &look::field_text(w, fields[0]));
        match held {
            Err(why) => v.say(w, why),
            Ok(values) => {
                for (f, value) in fields[1..].iter().zip(values) {
                    w.set_field_text(*f, &value);
                }
            }
        }
    });
    let v = view.clone();
    let st = state.clone();
    look::button(w, row, "Route harness", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let made = make(
            &shared.session.borrow(),
            &st.borrow().travel,
            fields.map(|f| look::field_text(w, f)),
        );
        match made {
            Ok(e) => apply_edit(w, &v, &shared, "Route harness", e),
            Err(e) => v.say(w, e),
        }
    });
    let v = view.clone();
    look::button(w, row, "Remove harness route", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let name = look::field_text(w, fields[0]);
        let edit = read(&shared.session.borrow()).and_then(|mut plan| {
            plan.routes
                .remove(name.trim())
                .ok_or("Name a saved harness")?;
            plan.edit()
        });
        match edit {
            Ok(e) => apply_edit(w, &v, &shared, "Remove harness route", e),
            Err(why) => v.say(w, why),
        }
    });
    let v = view.clone();
    value(w, section, "Harness routes", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        let _ = w.get(tick);
        let s = shared.session.borrow();
        let p = match read(&s) {
            Ok(p) => p,
            Err(e) => return Arc::from(e),
        };
        if p.routes.is_empty() {
            return Arc::from("No harness routed.");
        }
        Arc::from(
            p.routes
                .iter()
                .map(|(name, r)| {
                    let result = r
                        .points(&s, &state.borrow().travel)
                        .and_then(|points| r.report(points))
                        .unwrap_or_else(|e| e);
                    format!("{name} · {result}")
                })
                .collect::<Vec<_>>()
                .join(" | "),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::{Limits, read::Archive};
    use lince_ailuros_project::session::{Expectation, Seed};

    #[test]
    fn harness_route() {
        let mut route = Route {
            anchors: vec![("a".into(), [0.; 3]); 3],
            length: 40.,
            radius: 5.,
            relief: 3.,
            diameter: 2.,
            excursion: [0., 5., 0.],
        };
        let path = vec![[0.; 3], [20., 0., 0.], [20., 20., 0.]];
        let (distance, r, straight) = route.measure(&path).unwrap();
        assert!((distance - 30. - 2.5 * std::f64::consts::PI).abs() < 1e-10);
        assert!((r - 17.).abs() < 1e-9 && (straight - 15.).abs() < 1e-9);
        assert!(
            route
                .report(path.clone())
                .unwrap()
                .contains("stretching by 2.854 mm")
        );
        route.relief = 16.;
        assert!(
            route
                .report(path.clone())
                .unwrap_err()
                .contains("Strain relief")
        );
        route.relief = 0.;
        route.radius = 6.;
        assert!(
            route
                .report(vec![[0.; 3], [10., 0., 0.], [10., 10., 0.], [20., 10., 0.]])
                .unwrap_err()
                .contains("Bend")
        );
    }

    #[test]
    fn removal_checks_the_cable_between_endpoints() {
        let (body, _) = model::reach("sensor", [1., 0., 0.], [1., 0., 0.], [2.; 3], 1., 0.).unwrap();
        let body = WorldBox { centre: [0.; 3], ..body };
        let removal = Removal {
            moving: body.number,
            steps: vec![([1., 0., 0.], 10.)],
            first: None,
            unresolved: None,
            minimum_mm: 0.,
            minimum_bound_mm: 0.,
        };
        let mut route = Route {
            anchors: vec![("a".into(), [0.; 3]); 2],
            length: 10.,
            radius: 1.,
            relief: 1.,
            diameter: 1.,
            excursion: [0.; 3],
        };
        let line = |z| vec![[5., -5., z], [5., 5., z]];
        assert!(crossing(&route, &line(0.), &body, &removal).unwrap().unwrap().contains("3.500 mm"));
        assert!(crossing(&route, &line(2.), &body, &removal).unwrap().is_none());
        route.length = 12.;
        assert!(crossing(&route, &line(2.), &body, &removal).unwrap().unwrap().contains("slack"));
        assert!(crossing(&route, &line(10.), &body, &removal).unwrap().is_none());
    }

    fn apply(s: &mut Session, e: Edit) {
        let p = s.preview(&e).unwrap();
        s.apply(p).unwrap();
    }

    #[test]
    fn routing_and_installation_reopen() {
        let (mut s, _) = Session::new_project("Router", Seed::Sheet).unwrap();
        for at in ["0,0,0", "100,0,0"] {
            let (ops, _) = model::add_occurrence(
                s.scene(),
                "bench",
                triple("At", at).unwrap(),
                decimal("turn", "0").unwrap(),
            )
            .unwrap();
            apply(&mut s, Edit::Scene(ops));
        }
        let travel = Travel::new();
        let edit = make(
            &s,
            &travel,
            ["loom", "1@0,0,0;2@0,0,0", "105", "5,2,2", "10,0,0"].map(str::to_owned),
        )
        .unwrap();
        apply(&mut s, edit);
        assert!(handoff::save(&s, "1,1", true).is_err());
        for (text, sequence) in [("2,1", true), ("1=0.15,2=0.3", false)] {
            let edit = handoff::save(&s, text, sequence).unwrap();
            apply(&mut s, edit);
        }
        let root = model::assembly(s.scene()).unwrap().unwrap();
        let second = model::members(s.scene(), root)[1].slot;
        let d = |v: &str| decimal("length", v).unwrap();
        let mut paths = Removals::default();
        paths
            .put(removals::Removal {
                name: "right pod".into(),
                placement: root,
                moving: vec![second],
                steps: vec![removals::Step {
                    along: [d("1"), d("0"), d("0")],
                    distance_mm: d("20"),
                }],
                release: Some(removals::Release {
                    insertion: [d("-1"), d("0"), d("0")],
                    play_mm: d("0"),
                    fasteners: vec![removals::Fastener {
                        name: "cover".into(),
                        kind: "M3".into(),
                        tool: "T10".into(),
                    }],
                    latches: vec![],
                    keys: vec![],
                    contacts: vec![],
                    tools: vec![removals::Tool {
                        name: "T10".into(),
                        size_mm: [d("5"), d("5"), d("50")],
                    }],
                    steps: vec![
                        removals::Act::Tool {
                            fastener: "cover".into(),
                            at: [d("0"); 3],
                            along: [d("0"), d("0"), d("1")],
                            distance_mm: d("10"),
                        },
                        removals::Act::Part,
                    ],
                }),
            })
            .unwrap();
        apply(
            &mut s,
            Edit::Source {
                path: removals::PATH.into(),
                bytes: paths.write().unwrap(),
            },
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Router.ailuros");
        s.save_revision(&path, Expectation::absent())
            .unwrap()
            .receipt()
            .unwrap();
        drop(s);
        let mut a = Archive::open_path(&path).unwrap();
        let (s, _) = Session::open(&mut a, Limits::DEFAULT).unwrap();
        let plan = read(&s).unwrap();
        assert_eq!(load_route(&s, "loom").unwrap()[0], "1@0,0,0;2@0,0,0");
        let lines = overlay(&s, &travel);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].0[1], [110., 0., 0.]);
        let r = &plan.routes["loom"];
        let text = r.report(r.points(&s, &travel).unwrap()).unwrap();
        assert!(text.contains("route 100.000 mm · slack 5.000 mm"));
        assert!(text.contains("stretching by 5.000 mm"));
        assert_eq!(plan.limits[&plan.order[0]], 0.3);
        let instructions = handoff::instructions(&s).unwrap();
        assert!(instructions[0].starts_with("1. Install occurrence 2"));
        assert!(instructions[0].contains("replaceable via right pod"));
        assert!(instructions[0].contains("insert 20 mm along [-1.000,"));
        assert!(instructions[0].contains("fit cover with T10"));
        assert!(instructions[2].contains("Harness loom · start #1"));
        assert!(instructions[2].contains("plug #2"));
        assert!(instructions[2].contains("stretching by 5.000 mm at 100.00%"));
        assert!(instructions[2].contains("to [111.000, 23.913, 23.913] mm"));
    }
}
