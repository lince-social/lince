//! The property indices are compiled once for this selection. Stamping and
//! refreshing observations on a tick do not rediscover or reformat channels.
use super::{Channel, Document, Target, doc, label};
use doc::{Rotation, finish::Feature as ShapeOp, relation, wall};
use std::f64::consts::PI;

const AXES: [&str; 3] = ["x", "y", "z"];

#[derive(Clone, Copy, Debug)]
pub(super) enum Property {
    Position(usize),
    Rotation(usize),
    Scale,
    Relation(usize),
    Shape(usize, usize),
    Wall(usize),
    Opening(usize, usize),
    Colour(usize),
    Shading,
    Parameter(usize),
    Hidden,
    Mount(super::mount::Field),
    RootPosition(usize),
    RootRotation(usize),
    RootScale,
    Visible,
}

pub(super) fn describe(
    doc: &Document,
    target: &Target,
    name: &str,
    mut add: impl FnMut(Property, Channel, bool),
) -> Result<(), String> {
    let at = &target.selection.occurrence;
    let p = &doc.placements[&at.placement];
    let top = at.path.is_empty();
    let pose_allowed = !top || (p.mount.is_none() && p.relations.is_empty());
    if top {
        // Relation values are in the frame parent's units, never inferred
        // from residual solver freedoms.
        for (i, r) in p.relations.iter().enumerate() {
            if !r.motion.has_value() {
                continue;
            }
            let (unit, limit, factor) = if r.motion.is_angular() {
                ("rad", relation::MAX_TURN, 1.)
            } else {
                ("m", relation::MAX_TRAVEL, target.unit)
            };
            let (lo, hi) = r.limits.map_or((-limit, limit), |b| (b.lower, b.upper));
            let id = format!("{name}.joint{i}.{}", label(&r.name));
            add(
                Property::Relation(i),
                Channel::real(id, unit, lo * factor, hi * factor),
                lo < hi,
            );
        }
        if let Some(m) = p.mount {
            super::mount::describe(doc, m, name, &mut add);
        }
        if let Some(shape) = &p.shape {
            let factor = p.frame_unit().to_metres();
            for (i, op) in shape.features.iter().enumerate() {
                let columns: &[&str] = match op {
                    ShapeOp::Block { .. } => &["length", "width", "height"],
                    ShapeOp::Sweep { .. } => &["length"],
                    ShapeOp::Fillet { .. } => &["radius"],
                    ShapeOp::Chamfer { .. } => &["distance"],
                    ShapeOp::Shell { .. } => &["thickness"],
                    ShapeOp::Pattern { .. } => &["count", "pitch", "diameter"],
                };
                for (j, attr) in columns.iter().enumerate() {
                    let id = format!("{name}.{}.{}.{attr}", op.name(), i);
                    let ch = if *attr == "count" {
                        Channel::integer(id, 1, doc::finish::MAX_PATTERN as i32)
                    } else {
                        Channel::real(id, "m", f64::MIN_POSITIVE, doc::finish::MAX_LENGTH * factor)
                    };
                    add(Property::Shape(i, j), ch, true);
                }
            }
        }
        if let Some(wall) = &p.wall {
            let hi = wall::MAX_LENGTH.metres();
            for (i, attr) in ["length", "height", "thickness"].iter().enumerate() {
                add(
                    Property::Wall(i),
                    Channel::real(format!("{name}.wall.{attr}"), "m", 1e-6, hi),
                    true,
                );
            }
            for (i, opening) in wall.openings.iter().enumerate() {
                for (j, attr) in ["x", "sill", "width", "height"].iter().enumerate() {
                    let id = format!("{name}.opening{}.{}", opening.id.0, attr);
                    let lo = if j < 2 {
                        0.
                    } else {
                        wall::MIN_OPENING.metres()
                    };
                    add(
                        Property::Opening(i, j),
                        Channel::real(id, "m", lo, hi),
                        true,
                    );
                }
            }
            for (i, attr) in ["red", "green", "blue", "alpha"].iter().enumerate() {
                add(
                    Property::Colour(i),
                    Channel::integer(format!("{name}.wall.{attr}"), 0, 255),
                    true,
                );
            }
            add(
                Property::Shading,
                Channel::integer(format!("{name}.wall.shading"), 0, 2),
                true,
            );
        }
    } else {
        add(
            Property::Hidden,
            Channel::boolean(format!("{name}.hidden")),
            true,
        );
    }
    if let Some(behavior) = doc.behavior(at) {
        let model = doc
            .definitions
            .get(&behavior.revision)
            .and_then(doc::Definition::behavior_model)
            .ok_or("Missing device behavior")?;
        for (i, parameter) in behavior.parameters.iter().enumerate() {
            let spec = model
                .parameter(&parameter.name)
                .ok_or("Missing parameter description")?;
            let id = format!("{name}.parameter{i}.{}", label(&parameter.name));
            let lo = spec.min.to_f64();
            let hi = spec.max.to_f64();
            add(
                Property::Parameter(i),
                Channel::real(id, spec.unit.to_string(), lo, hi),
                lo < hi,
            );
        }
    }
    // Unconstrained parts accept an absolute local pose, and child slots
    // receive an occurrence override. Attached and mated parts are measured
    // at their effective root transform instead of a dormant authored pose.
    if pose_allowed {
        for (i, axis) in AXES.iter().enumerate() {
            add(
                Property::Position(i),
                Channel::real(format!("{name}.local.{axis}"), "m", -1e24, 1e24),
                true,
            );
        }
        for (i, axis) in AXES.iter().enumerate() {
            add(
                Property::Rotation(i),
                Channel::real(format!("{name}.rotation_vector.{axis}"), "rad", -PI, PI),
                true,
            );
        }
        add(
            Property::Scale,
            Channel::real(
                format!("{name}.local.scale"),
                "1",
                doc::MIN_SCALE,
                doc::MAX_SCALE_FACTOR,
            ),
            true,
        );
    }
    for (i, axis) in AXES.iter().enumerate() {
        add(
            Property::RootPosition(i),
            Channel::real(format!("{name}.root.{axis}"), "m", -f64::MAX, f64::MAX),
            false,
        );
    }
    for (i, axis) in ["x", "y", "z", "w"].iter().enumerate() {
        add(
            Property::RootRotation(i),
            Channel::real(format!("{name}.root.q{axis}"), "1", -1., 1.),
            false,
        );
    }
    add(
        Property::RootScale,
        Channel::real(format!("{name}.root.scale"), "1", 0., f64::MAX),
        false,
    );
    add(
        Property::Visible,
        Channel::boolean(format!("{name}.visible")),
        false,
    );
    Ok(())
}

/// Rotation vector in parent axes. Canonicalize the sign of a half-turn too.
pub(super) fn rotation_vector(q: Rotation) -> [f64; 3] {
    let mut q = doc::normalized(q);
    if q[3] < 0.
        || (q[3] == 0.
            && q[..3]
                .iter()
                .copied()
                .find(|v| *v != 0.)
                .is_some_and(|v| v < 0.))
    {
        q = q.map(|v| -v);
    }
    let s = q[0].hypot(q[1]).hypot(q[2]);
    let k = if s < 1e-12 {
        2.
    } else {
        2. * s.atan2(q[3]) / s
    };
    [q[0], q[1], q[2]].map(|v| (v * k).clamp(-PI, PI))
}

pub(super) fn quaternion(vector: [f64; 3]) -> Result<Rotation, String> {
    let [x, y, z] = vector;
    let r = x.hypot(y).hypot(z);
    if r > PI + 1e-12 {
        return Err("Rotation vector length exceeds π radians".into());
    }
    let k = if r < 1e-12 { 0.5 } else { (0.5 * r).sin() / r };
    Ok(doc::normalized([x * k, y * k, z * k, (0.5 * r).cos()]))
}

pub(super) fn sense(
    doc: &Document,
    targets: &[Target],
    channels: &[Channel],
    out: &mut [f64],
) -> Result<(), String> {
    for target in targets {
        let at = &target.selection.occurrence;
        let p = &doc.placements[&at.placement];
        let resolved = doc.resolve(at).map_err(|e| e.to_string())?;
        let rv = rotation_vector(resolved.own.rotation);
        let local = resolved.own.metres();
        let root = resolved.pose.metres();
        let root_q = doc::normalized(resolved.pose.rotation);
        for &(index, field) in &target.ports {
            let x = match field {
                Property::Position(i) => local[i] * target.unit,
                Property::Rotation(i) => rv[i],
                Property::Scale => resolved.own.scale,
                Property::RootPosition(i) => root[i],
                Property::RootRotation(i) => root_q[i],
                Property::RootScale => resolved.pose.scale,
                Property::Mount(field) => field.read(p.mount.ok_or("Missing mount")?),
                Property::Visible => (!doc.hidden(at)) as u8 as f64,
                Property::Hidden => p.hidden.binary_search(&at.path).is_ok() as u8 as f64,
                Property::Relation(i) => {
                    let r = &p.relations[i];
                    r.value
                        * if r.motion.is_angular() {
                            1.
                        } else {
                            target.unit
                        }
                }
                Property::Shape(i, j) => {
                    let f = p.frame_unit().to_metres();
                    match p.shape.as_ref().ok_or("Missing shape")?.features[i] {
                        ShapeOp::Block { size } => size[j] * f,
                        ShapeOp::Sweep { length } => length * f,
                        ShapeOp::Fillet { radius } => radius * f,
                        ShapeOp::Chamfer { distance } => distance * f,
                        ShapeOp::Shell { thickness } => thickness * f,
                        ShapeOp::Pattern {
                            count,
                            pitch,
                            diameter,
                        } => [f64::from(count), pitch * f, diameter * f][j],
                    }
                }
                Property::Wall(i) => {
                    let wall = p.wall.as_ref().ok_or("Missing wall")?;
                    [wall.length, wall.height, wall.thickness][i].metres()
                }
                Property::Opening(i, j) => {
                    let hole = p.wall.as_ref().ok_or("Missing wall")?.openings[i];
                    [hole.x, hole.sill, hole.width, hole.height][j].metres()
                }
                Property::Colour(i) => {
                    f64::from(p.wall.as_ref().ok_or("Missing wall")?.appearance.colour[i])
                }
                Property::Shading => {
                    match p.wall.as_ref().ok_or("Missing wall")?.appearance.shading {
                        wall::Shading::Flat => 0.,
                        wall::Shading::Sharp => 1.,
                        wall::Shading::Smooth => 2.,
                    }
                }
                Property::Parameter(i) => doc.behavior(at).ok_or("Missing behavior")?.parameters[i]
                    .value
                    .to_f64(),
            };
            if !channels[index].accepts(x) {
                return Err(format!("Invalid reading on {}", channels[index].name));
            }
            out[index] = x;
        }
    }
    Ok(())
}
