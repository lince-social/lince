//! A three-piece projection of a shared rectangular boundary into the existing Room wall proxies.
use super::*;
use nucleus::canvas::room::opening::Opening;
const RECIPE: &str = "room.doorway.boundary";
const CHILD: &str = "room.doorway.parent";
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Boundary {
    pub width: f64,
    pub height: f64,
    pub target: Opening,
    parts: Option<[Pid; 2]>,
}
pub(super) fn boundary(s: &Scene, p: &Placement) -> Option<Boundary> {
    if p.room?.role != RoomRole::Wall
        || !matches!(&p.content,Content::Native{kind} if kind.as_ref()==crate::sands::SQUARE)
        || s.settings.contains_key(&(p.pid, CHILD.into()))
    {
        return None;
    }
    match s.settings.get(&(p.pid, RECIPE.into())) {
        None => {
            let (width, height) = (f64::from(p.natural[0]), f64::from(p.depth));
            let target = Opening {
                left: width * 0.35,
                right: width * 0.65,
                lintel: height * 0.75,
            };
            target.surface(width, height)?;
            Some(Boundary {
                width,
                height,
                target,
                parts: None,
            })
        }
        Some(Value::List(v)) => match v.as_ref() {
            [
                Value::Float(width),
                Value::Float(height),
                Value::Float(left),
                Value::Float(right),
                Value::Float(lintel),
                Value::Pid(jamb),
                Value::Pid(top),
            ] => {
                let target = Opening {
                    left: *left,
                    right: *right,
                    lintel: *lintel,
                };
                target.surface(*width, *height)?;
                Some(Boundary {
                    width: *width,
                    height: *height,
                    target,
                    parts: Some([*jamb, *top]),
                })
            }
            _ => None,
        },
        _ => None,
    }
}
/// Whether wall `wall` is the same doorway in `then` (the view an opening was made from) as in
/// `now`: its size, its opening and its members. The rest of its placement is not asked: the
/// opening's pieces are worked out from the wall as it is now, so a wall saved again meanwhile
/// with the same shape (an Area of influence moving what it reaches, its rest saved as no user
/// action) leaves the opening the person shaped as true as before.
pub(super) fn unchanged(then: &Scene, now: &Scene, wall: Pid) -> bool {
    let shape = |s: &Scene| s.placements.get(&wall).and_then(|p| boundary(s, p));
    shape(then).is_some_and(|b| Some(b) == shape(now))
}

pub(super) fn edit(s: &Scene, p: &Placement, target: Opening) -> Result<Vec<SceneOp>, String> {
    let b = boundary(s, p).ok_or("Choose the original wall of a doorway.")?;
    let surface = target
        .surface(b.width, b.height)
        .ok_or("Opening does not fit the wall.")?;
    let [foot, _, lintel, _] = surface.opening.map(|i| surface.points[i]);
    let (left, right, height) = (foot[0], lintel[0], lintel[1]);
    let ids = b
        .parts
        .unwrap_or_else(|| [Pid::generate(), Pid::generate()]);
    if b.parts.is_some() {
        for id in ids {
            let child = s
                .placements
                .get(&id)
                .ok_or("A doorway member was removed.")?;
            if child.workspace != p.workspace
                || child.room != p.room
                || s.settings.get(&(id, CHILD.into())) != Some(&Value::Pid(p.pid))
            {
                return Err("A doorway member changed ownership.".into());
            }
        }
        if b.target == target {
            return Ok(Vec::new());
        }
    }
    let rot = glam::DQuat::from_array(
        p.orientation
            .unwrap_or(lince_scene::IDENTITY)
            .map(f64::from),
    );
    let previous_left = if b.parts.is_some() {
        b.target.left
    } else {
        b.width
    };
    let origin = glam::DVec3::from_array(p.pos.to_units())
        - rot * glam::DVec3::new(previous_left / 2., 0., b.height / 2.);
    let mut ops = Vec::new();
    for (id, x, z, width, h, title) in [
        (p.pid, left / 2., b.height / 2., left, b.height, "Left jamb"),
        (
            ids[0],
            (b.width + right) / 2.,
            b.height / 2.,
            b.width - right,
            b.height,
            "Right jamb",
        ),
        (
            ids[1],
            (left + right) / 2.,
            (b.height + height) / 2.,
            right - left,
            b.height - height,
            "Lintel",
        ),
    ] {
        let pos = WorldPos::from_units((origin + rot * glam::DVec3::new(x, 0., z)).to_array());
        let size = [width as f32, p.natural[1]];
        if size[0] < 1. || h < 1. {
            return Err("Each wall piece must be at least one unit thick.".into());
        }
        if id == p.pid || b.parts.is_some() {
            for value in [P::Pos(pos), P::Natural(size), P::Depth(h as f32)] {
                ops.push(SceneOp::SetPlacement { pid: id, value });
            }
        } else {
            let mut child = Placement::new(id, p.workspace, p.content.clone(), pos, size);
            child.room = p.room;
            child.depth = h as f32;
            child.orientation = p.orientation;
            child.summary.title = title.into();
            let mut settings = vec![
                (CHILD.into(), Value::Pid(p.pid)),
                (crate::sands::key::NAME.into(), Value::Text(title.into())),
            ];
            if let Some(v) = s.settings.get(&(p.pid, MATERIAL_KEY.into())) {
                settings.push((MATERIAL_KEY.into(), v.clone()));
            }
            ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: child,
                area: None,
                settings,
                at: ZAt::Top,
            })));
        }
    }
    ops.push(SceneOp::Setting {
        pid: p.pid,
        key: RECIPE.into(),
        value: Some(Value::List(
            vec![
                Value::Float(b.width),
                Value::Float(b.height),
                Value::Float(left),
                Value::Float(right),
                Value::Float(height),
                Value::Pid(ids[0]),
                Value::Pid(ids[1]),
            ]
            .into(),
        )),
    });
    Ok(ops)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_native_wall_keeps_its_member_ids_on_the_second_opening() {
        let mut s = Scene::new();
        let ws = Pid::generate();
        let id = Pid::generate();
        let room = Pid::generate();
        s.workspaces
            .insert(ws, lince_scene::Workspace::new(ws, "Test", 0));
        s.rooms.insert(
            room,
            Room {
                pid: room,
                workspace: ws,
                name: "Room".into(),
                home: WorldPos::ORIGIN,
                home_orient: lince_scene::IDENTITY,
                ambient: [1.; 4],
                parent: None,
            },
        );
        let mut p = Placement::new(
            id,
            ws,
            Content::Native {
                kind: crate::sands::SQUARE.into(),
            },
            WorldPos::from_units([0., 0., 130.]),
            [800., 16.],
        );
        p.depth = 260.;
        p.room = Some(RoomMember {
            room,
            role: RoomRole::Wall,
        });
        s.placements.insert(id, p);
        let mut target = Opening {
            left: 300.,
            right: 450.,
            lintel: 180.,
        };
        let ops = edit(&s, &s.placements[&id], target).unwrap();
        for op in ops {
            s.apply(&op).expect("valid scene operation");
        }
        let first = boundary(&s, &s.placements[&id]).unwrap();
        assert_eq!(first.target, target);
        target.right = 480.;
        let ops = edit(&s, &s.placements[&id], target).unwrap();
        for op in ops {
            s.apply(&op).expect("valid scene operation");
        }
        let next = boundary(&s, &s.placements[&id]).unwrap();
        assert_eq!(first.parts, next.parts);
        assert_eq!(s.placements.len(), 3);
        assert_eq!(next.target, target);
    }
}
