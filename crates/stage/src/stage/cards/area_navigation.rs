use super::Stage;
use crate::host::Host;
use crate::shell::placements::{ContentRef, Row, pl_flags};
use lince_scene::{PlacementFlags, WorldPos};
use lince_wire::cards::{AreaDestination, AreaNavigation, DrawnArea};
use lince_wire::{AreaDef, AreaId, ItemId, Shape};
use lince_world::math::{DVec3, Quat};

struct Area<'a> {
    workspace: u8,
    centre: DVec3,
    orient: Quat,
    scale: f64,
    id: AreaId,
    drawn: &'a DrawnArea,
    name: &'a str,
    navigation: &'a AreaNavigation,
}

impl Area<'_> {
    fn local(&self, p: DVec3) -> DVec3 {
        self.orient.conjugate().rotate_d(p - self.centre) * (1.0 / self.scale)
    }

    fn contains_outline(&self, p: DVec3) -> bool {
        match &self.drawn.shape {
            Shape::Rect { half } => p.x.abs() <= half[0] && p.y.abs() <= half[1],
            Shape::Ellipse { half } => {
                half[0] > 0.0
                    && half[1] > 0.0
                    && (p.x / half[0]).powi(2) + (p.y / half[1]).powi(2) <= 1.0
            }
            Shape::Polygon(points) => edges(points).fold(false, |inside, ([ax, ay], [bx, by])| {
                if (ay > p.y) != (by > p.y) && p.x < (bx - ax) * (p.y - ay) / (by - ay) + ax {
                    !inside
                } else {
                    inside
                }
            }),
        }
    }

    fn entered(&self, from: DVec3, to: DVec3, spatial: bool) -> bool {
        let from = self.local(from);
        let to = self.local(to);
        if !spatial {
            return !self.contains_outline(from) && self.contains_outline(to);
        }
        let depth = self.drawn.depth;
        if from.z.abs() <= depth && self.contains_outline(from) {
            return false;
        }
        let delta = to - from;
        let mut range = (0.0, 1.0);
        if !clip_axis(from.z, delta.z, depth, &mut range) {
            return false;
        }
        let start = from + delta * range.0;
        let end = from + delta * range.1;
        if self.contains_outline(start) || self.contains_outline(end) {
            return true;
        }
        let ray = end - start;
        match &self.drawn.shape {
            Shape::Rect { half } => {
                let mut range = (0.0, 1.0);
                clip_axis(start.x, ray.x, half[0], &mut range)
                    && clip_axis(start.y, ray.y, half[1], &mut range)
            }
            Shape::Ellipse { half } if half[0] > 0.0 && half[1] > 0.0 => {
                let p = DVec3::new(start.x / half[0], start.y / half[1], 0.0);
                let v = DVec3::new(ray.x / half[0], ray.y / half[1], 0.0);
                let speed = v.length_squared();
                speed > 0.0 && (p + v * (-p.dot(v) / speed).clamp(0.0, 1.0)).length_squared() <= 1.0
            }
            Shape::Polygon(points) => edges(points).any(|([ax, ay], [bx, by])| {
                let edge = DVec3::new(bx - ax, by - ay, 0.0);
                let to_edge = DVec3::new(ax - start.x, ay - start.y, 0.0);
                let denom = ray.cross(edge).z;
                denom != 0.0
                    && (0.0..=1.0).contains(&(to_edge.cross(edge).z / denom))
                    && (0.0..=1.0).contains(&(to_edge.cross(ray).z / denom))
            }),
            _ => false,
        }
    }
}

fn edges(points: &[[f64; 2]]) -> impl Iterator<Item = ([f64; 2], [f64; 2])> + '_ {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
}

fn clip_axis(start: f64, delta: f64, half: f64, range: &mut (f64, f64)) -> bool {
    if delta == 0.0 {
        return start.abs() <= half;
    }
    let a = (-half - start) / delta;
    let b = (half - start) / delta;
    range.0 = range.0.max(a.min(b));
    range.1 = range.1.min(a.max(b));
    range.0 <= range.1
}

impl<H: Host> Stage<H> {
    fn navigation_area<'a>(&self, owner: ItemId, id: AreaId, def: &'a AreaDef) -> Option<Area<'a>> {
        let drawn = def.drawn.as_deref()?;
        let (name, navigation) = drawn.navigation.as_ref()?;
        let row = self.item_row(owner)? as usize;
        let pl = &self.shell.placements;
        let pose = pl.resolved[row];
        let workspace = pl.workspace[row];
        let scale = f64::from(pose.scale);
        if pl.flags[row] & (pl_flags::HIDDEN | pl_flags::REMOVED | pl_flags::PINNED) != 0
            || self.is_screen_workspace(workspace)
            || !scale.is_finite()
            || scale <= 0.0
        {
            return None;
        }
        let [x, y, w, h] = def.rect.map(f64::from);
        let [hx, hy, _] = pl.half_ext[row].map(f64::from);
        let orient = Quat::from_array(pose.rot).normalize();
        let offset = DVec3::new(x + w * 0.5 - hx, y + h * 0.5 - hy, 0.0);
        Some(Area {
            workspace,
            centre: DVec3::from_array(pose.pos) + orient.rotate_d(offset * scale),
            orient,
            scale,
            id,
            drawn,
            name,
            navigation,
        })
    }

    fn navigation_areas(&self) -> impl Iterator<Item = Area<'_>> + '_ {
        self.cards.owners.iter().flat_map(move |(&owner, entry)| {
            entry
                .areas
                .iter()
                .filter_map(move |(_, id, def)| self.navigation_area(owner, *id, def))
        })
    }

    fn navigation_entry(
        &self,
        workspace: u8,
        from: DVec3,
        to: DVec3,
        sand: Option<ItemId>,
    ) -> Option<Area<'_>> {
        if from == to {
            return None;
        }
        self.navigation_areas()
            .filter(|area| {
                area.workspace == workspace
                    && area.drawn.active
                    && !area.navigation.is_empty()
                    && sand.is_none_or(|item| {
                        matches!(area.navigation.destination.as_ref(), Some(d) if !matches!(d, AreaDestination::Hosted(_)))
                            && !area.drawn.immune.contains(&item)
                    })
                    && area.entered(from, to, sand.is_none())
            })
            .min_by_key(|area| area.id)
    }

    fn navigation_destination(&self, source: &Area<'_>, current: DVec3) -> Option<(u8, DVec3)> {
        let (workspace, to) = match source.navigation.destination.as_ref()? {
            AreaDestination::Hosted(_) => return None,
            AreaDestination::Workspace(uid, to) => (
                self.workspace_of_pid(lince_scene::Pid::from_ulid(uid)?)?,
                DVec3::from_array(*to),
            ),
            AreaDestination::Position(to) => (source.workspace, DVec3::from_array(*to)),
            AreaDestination::Offset(offset) => {
                (source.workspace, current + DVec3::from_array(*offset))
            }
            AreaDestination::Area(name) => {
                let mut matches = self.navigation_areas().filter(|a| a.name == name.as_ref());
                let destination = matches.next()?;
                if matches.next().is_some() || destination.id == source.id {
                    return None;
                }
                (destination.workspace, destination.centre)
            }
        };
        to.is_finite().then_some((workspace, to))
    }

    pub(crate) fn player_area_entry(
        &self,
        workspace: u8,
        from: DVec3,
        to: DVec3,
    ) -> Option<(AreaNavigation, Option<(u8, DVec3)>)> {
        let source = self.navigation_entry(workspace, from, to, None)?;
        Some((
            source.navigation.clone(),
            self.navigation_destination(&source, to),
        ))
    }

    pub(crate) fn portal_sand_drop(&mut self, row: Row, [x, y]: [f64; 2]) {
        let i = row as usize;
        let pl = &self.shell.placements;
        let ContentRef::Native(item) = pl.content[i] else {
            return;
        };
        let body = self.shell.area_bodies.is_body(row);
        if !self.area_body_eligible(row, body)
            || self.tiled_member(row)
            || self.shell.tiling.bits(row) & PlacementFlags::WORLD_PINNED != 0
        {
            return;
        }
        let workspace = pl.workspace[i];
        let to = DVec3::from_array(pl.resolved[i].pos);
        let from = DVec3::new(x, y, to.z);
        let destination = self
            .navigation_entry(workspace, from, to, Some(item))
            .and_then(|area| self.navigation_destination(&area, to));
        let Some((ws, landing)) = destination else {
            return;
        };
        if ws != workspace {
            self.ask_portal_move(row, ws, WorldPos::from_units([landing.x, landing.y, to.z]));
        } else {
            self.move_item(item, landing.x, landing.y);
            if body {
                self.body_placed(row);
            }
        }
    }
}
