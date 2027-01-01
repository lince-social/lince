use super::{Cards, Stage, body};
use crate::host::Host;
use crate::shell::EdgeRec;
use crate::shell::placements::{Authority, Pose, Row, pl_flags};
use crate::time::{Ns, now_ns};
use lince_wire::cards::OrbitPage;
use lince_wire::{Arrangement, DynCmd, ItemId, OverlayShape, SpawnMode};
use std::collections::{HashMap, HashSet, VecDeque};

type Point = [f64; 2];

#[derive(Debug)]
struct Ghost {
    item: ItemId,
    row: Row,
    record: u64,
    from: f32,
    anchor: Option<(Row, Point)>,
}

#[derive(Debug)]
struct Follow {
    view: u32,
    row: Row,
    offset: Point,
    camera: (Point, f64),
}

#[derive(Debug)]
pub(super) struct Page {
    workspace: u8,
    start: Ns,
    duration: Ns,
    arriving: Vec<(Row, f32)>,
    leaving: Vec<Ghost>,
    edges: Vec<EdgeRec>,
    labels: Vec<OverlayShape>,
    follow: Option<Follow>,
}

fn drift(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn xy(pose: Pose) -> Point {
    [pose.pos[0], pose.pos[1]]
}

fn direction(id: u64) -> f64 {
    let h = id.wrapping_mul(0x9e3779b97f4a7c15);
    (h >> 11) as f64 / ((1_u64 << 53) as f64)
}

fn seed_positions(
    positions: &mut HashMap<u64, Point>,
    arriving: &[u64],
    links: &[(u64, u64, u32)],
    center: Point,
    distance: f64,
) {
    if arriving.is_empty() {
        return;
    }
    let mut neighbours = HashMap::<u64, Vec<u64>>::new();
    for &(a, b, _) in links {
        neighbours.entry(a).or_default().push(b);
        neighbours.entry(b).or_default().push(a);
    }
    let mut queue = VecDeque::new();
    for &id in arriving {
        if !positions.contains_key(&id)
            && let Some(&root) = neighbours
                .get(&id)
                .and_then(|ns| ns.iter().find(|n| positions.contains_key(*n)))
        {
            queue.push_back((id, root));
        }
    }
    while let Some((id, root)) = queue.pop_front() {
        if positions.contains_key(&id) {
            continue;
        }
        let p = positions[&root];
        let ns = &neighbours[&root];
        let back = ns.iter().find_map(|n| positions.get(n));
        let angle = if let Some(prev) = back {
            let d = drift(p, *prev);
            d[1].atan2(d[0]) + (direction(id) - 0.5) * if ns.len() > 2 { 4.3 } else { 0.96 }
        } else {
            direction(id) * std::f64::consts::TAU
        };
        let span = back.map_or(distance, |prev| (p[0] - prev[0]).hypot(p[1] - prev[1]));
        let len = (span * 0.79).clamp(58f64.min(distance * 0.85), distance * 0.88);
        positions.insert(id, [p[0] + len * angle.cos(), p[1] + len * angle.sin()]);
        for &next in &neighbours[&id] {
            if !positions.contains_key(&next) {
                queue.push_back((next, id));
            }
        }
    }
    for (i, &id) in arriving.iter().enumerate() {
        positions.entry(id).or_insert_with(|| {
            let r = 34. * ((i + 1) as f64).sqrt();
            let a = direction(id) * std::f64::consts::TAU;
            [center[0] + r * a.cos(), center[1] + r * a.sin()]
        });
    }
}

fn anchor_exits(exits: &mut [Ghost], edges: &[EdgeRec], poses: &[Pose]) {
    let departing: HashSet<_> = exits.iter().map(|g| g.row).collect();
    let mut next = HashMap::<Row, Vec<Row>>::new();
    let mut anchor = HashMap::new();
    let mut queue = VecDeque::new();
    for e in edges {
        for (a, b) in [(e.a, e.b), (e.b, e.a)] {
            if !departing.contains(&a) {
                continue;
            }
            if departing.contains(&b) {
                next.entry(b).or_default().push(a);
            } else if anchor.insert(a, b).is_none() {
                queue.push_back(a);
            }
        }
    }
    while let Some(row) = queue.pop_front() {
        let root = anchor[&row];
        for &child in next.get(&row).into_iter().flatten() {
            if let std::collections::hash_map::Entry::Vacant(e) = anchor.entry(child) {
                e.insert(root);
                queue.push_back(child);
            }
        }
    }
    for g in exits {
        g.anchor = anchor
            .get(&g.row)
            .map(|&r| (r, drift(xy(poses[g.row as usize]), xy(poses[r as usize]))));
    }
}

fn ghost_label(shape: &OverlayShape, leaving: &HashSet<ItemId>) -> bool {
    match shape {
        OverlayShape::OrbitTitle { item, .. } => leaving.contains(item),
        OverlayShape::EdgeLabel { a, b, .. } => leaving.contains(a) || leaving.contains(b),
        _ => false,
    }
}

impl Cards {
    pub(crate) fn add_page_labels(&self, owner: ItemId, shapes: &mut Vec<OverlayShape>) {
        if let Some(page) = self.pages.get(&owner) {
            shapes.extend_from_slice(&page.labels);
        }
    }
}

impl<H: Host> Stage<H> {
    pub(crate) fn orbit_edges_unchanged(
        &self,
        owner: ItemId,
        ws: u8,
        edges: &mut Vec<EdgeRec>,
    ) -> bool {
        if !self.cards.orbit(owner) {
            return false;
        }
        if let Some(page) = self.cards.pages.get(&owner) {
            edges.extend_from_slice(&page.edges);
        }
        edges.sort_unstable_by_key(|e| (e.a, e.b));
        self.shell.workspaces[ws as usize]
            .edge_sets
            .iter()
            .find(|(id, _)| *id == Some(owner))
            .map_or(edges.is_empty(), |(_, previous)| previous == edges)
    }

    pub(crate) fn orbit_page(&mut self, owner: ItemId, batch: u32, page: OrbitPage) {
        let Some(owner_row) = self.item_row(owner) else {
            return;
        };
        let Some((graph, cfg)) = self.cards.owners.get(&owner).and_then(|o| {
            let Arrangement::Graph(layout) = &o.arrangement else {
                return None;
            };
            Some((o.graph?, layout.orbit?))
        }) else {
            self.despawn_cards(owner, &page.leave);
            self.spawn_cards(owner, batch, &page.enter, &SpawnMode::AtSource);
            return;
        };
        let ws = self.shell.placements.workspace[owner_row as usize];
        let duration_ms = if self.appearance().motion {
            cfg.page_ms
        } else {
            0
        };
        let mut leaving = self
            .cards
            .pages
            .remove(&owner)
            .map(|p| p.leaving)
            .unwrap_or_default();
        let mut remove = Vec::new();
        let gone: HashSet<_> = page.leave.into_iter().collect();
        let mut retired = Vec::new();
        if let Some(o) = self.cards.owners.get_mut(&owner) {
            o.cards.retain(|c| {
                if !gone.contains(&c.key) {
                    return true;
                }
                retired.push((c.item, c.record));
                false
            });
        }
        for (item, record) in retired {
            self.cards.owner_of.remove(&item);
            self.frames.forget(item);
            if let Some(row) = self.item_row(item) {
                self.unselect_row(row);
                self.cards.held.remove(&row);
                self.cards.hold_targets.remove(&row);
                self.cards.resize_targets.retain(|&r| r != row);
                self.shell.placements.authority[row as usize] = Authority::Authored;
                self.shell.placements.flags[row as usize] |=
                    pl_flags::PRESENTATION | pl_flags::DEPARTING;
                self.recycle_after_body(row, item);
                remove.push(row);
                leaving.push(Ghost {
                    item,
                    row,
                    record,
                    from: 1.,
                    anchor: None,
                });
            }
        }

        let mut positions = HashMap::new();
        let mut by_record = HashMap::new();
        for c in &self.cards.owners[&owner].cards {
            if let Some(row) = self.item_row(c.item) {
                by_record.insert(c.record, row);
                positions.insert(c.record, xy(self.shell.placements.resolved[row as usize]));
            }
        }
        let entering: Vec<_> = page.enter.iter().map(|c| c.record).collect();
        let records: HashSet<_> = entering.iter().copied().collect();
        let mut returning = HashMap::new();
        for g in &mut leaving {
            g.from = self.shell.placements.opacity[g.row as usize];
        }
        leaving.retain(|g| {
            if records.contains(&g.record) {
                positions.insert(g.record, xy(self.shell.placements.resolved[g.row as usize]));
                returning.insert(g.record, g.from);
                self.retire_ghost(g);
                return false;
            }
            true
        });
        let center = xy(self.shell.placements.resolved[owner_row as usize]);
        seed_positions(
            &mut positions,
            &entering,
            &page.links,
            center,
            cfg.link_distance,
        );
        self.insert_cards(owner, batch, &page.enter, &SpawnMode::AtSource, true);
        let mut add = Vec::with_capacity(page.enter.len());
        for c in &self.cards.owners[&owner].cards {
            if records.contains(&c.record)
                && let Some(row) = self.item_row(c.item)
            {
                by_record.insert(c.record, row);
            }
        }
        for card in &page.enter {
            let Some(&row) = by_record.get(&card.record) else {
                continue;
            };
            let [x, y] = positions[&card.record];
            if let crate::shell::placements::ContentRef::Native(item) =
                self.shell.placements.content[row as usize]
            {
                self.move_item(item, x, y);
            }
            self.shell.placements.authority[row as usize] = Authority::Physics;
            self.orbit_opacity(row, returning.get(&card.record).copied().unwrap_or(0.));
            add.push((
                row,
                body(Pose::flat(x, y), card.size, false, card.record, graph.area),
            ));
        }
        let arriving = by_record
            .values()
            .filter_map(|&row| {
                let opacity = self.shell.placements.opacity[row as usize];
                (opacity < 1.).then_some((row, opacity))
            })
            .collect();

        let retiring: HashSet<_> = leaving.iter().map(|g| g.row).collect();
        let items: HashSet<_> = leaving.iter().map(|g| g.item).collect();
        let workspace = &self.shell.workspaces[ws as usize];
        let visible = |r: Row| !self.shell.placements.hidden(r);
        let edges: Vec<_> = workspace
            .edge_sets
            .iter()
            .find(|(id, _)| *id == Some(owner))
            .into_iter()
            .flat_map(|(_, set)| set)
            .filter(|e| {
                (retiring.contains(&e.a) || retiring.contains(&e.b)) && visible(e.a) && visible(e.b)
            })
            .copied()
            .collect();
        anchor_exits(&mut leaving, &edges, &self.shell.placements.resolved);
        let labels = workspace
            .overlay
            .sets
            .iter()
            .find(|(id, _)| *id == owner)
            .into_iter()
            .flat_map(|(_, shapes)| shapes)
            .filter(|s| ghost_label(s, &items))
            .cloned()
            .collect();
        let mut live_edges: Vec<_> = page
            .links
            .iter()
            .filter_map(|&(from, to, colour)| {
                Some(EdgeRec {
                    a: *by_record.get(&from)?,
                    b: *by_record.get(&to)?,
                    colour,
                    style: lince_wire::StyleId(0),
                    flags: lince_wire::prim_flags::ARROW_B,
                })
            })
            .collect();
        live_edges.extend_from_slice(&edges);
        live_edges.sort_unstable_by_key(|e| (e.a, e.b));
        let follow = page
            .root
            .and_then(|id| by_record.get(&id).copied())
            .and_then(|row| {
                if !cfg.center_selected || !self.cards.held.is_empty() {
                    return None;
                }
                let view = *workspace.shown_by.iter().find(|&&v| {
                    !self.is_spatial(v) && !self.shell.views[v as usize].is_overlay()
                })?;
                let camera = self.view_camera(view)?;
                let offset = drift(xy(self.shell.placements.resolved[row as usize]), camera.0);
                Some(Follow {
                    view,
                    row,
                    offset,
                    camera,
                })
            });
        self.shell.set_edge_set(ws, Some(owner), live_edges);
        self.links.dyn_cmd.send(DynCmd::OrbitPage {
            world: graph.world,
            area: graph.area,
            remove,
            add,
            links: self.workspace_links(ws),
            duration_ms,
        });
        let start = now_ns();
        let state = Page {
            workspace: ws,
            start,
            duration: Ns::from(duration_ms) * 1_000_000,
            arriving,
            leaving,
            edges,
            labels,
            follow,
        };
        self.cards.pages.insert(owner, state);
        self.cards.page_next = Some(start);
        self.damage_workspace(ws);
    }

    fn retire_ghost(&mut self, ghost: &Ghost) {
        if self.item_row(ghost.item) != Some(ghost.row) {
            return;
        }
        self.set_hidden(ghost.row, true);
        if !self
            .shell
            .awaiting_removal
            .contains(&(ghost.row, ghost.item))
        {
            self.recycle_later(ghost.row, ghost.item);
        }
    }

    pub(super) fn stop_page_follow_for(&mut self, row: Row) {
        if let crate::shell::placements::ContentRef::Native(item) =
            self.shell.placements.content[row as usize]
            && let Some(owner) = self.cards.owner_of.get(&item)
            && let Some(page) = self.cards.pages.get_mut(owner)
        {
            page.follow = None;
        }
    }

    pub(super) fn end_orbit_page(&mut self, owner: ItemId) {
        if let Some(page) = self.cards.pages.remove(&owner) {
            self.finish_orbit_page(owner, page);
        }
    }

    fn finish_orbit_page(&mut self, owner: ItemId, page: Page) {
        for (row, _) in page.arriving {
            self.write_row_opacity(row, 1.);
        }
        let ws = page.workspace;
        let items: HashSet<_> = page.leaving.iter().map(|g| g.item).collect();
        if !items.is_empty() {
            let workspace = &self.shell.workspaces[ws as usize];
            let flags = &self.shell.placements.flags;
            let keep = workspace
                .edge_sets
                .iter()
                .find(|(id, _)| *id == Some(owner))
                .into_iter()
                .flat_map(|(_, edges)| edges)
                .filter(|e| (flags[e.a as usize] | flags[e.b as usize]) & pl_flags::DEPARTING == 0)
                .copied()
                .collect();
            self.shell.set_edge_set(ws, Some(owner), keep);
            let overlay = &mut self.shell.workspaces[ws as usize].overlay;
            if let Some((_, shapes)) = overlay.sets.iter_mut().find(|(id, _)| *id == owner) {
                shapes.retain(|s| !ghost_label(s, &items));
                overlay.dirty = true;
            }
            for g in &page.leaving {
                self.retire_ghost(g);
            }
        }
        self.damage_workspace(ws);
    }

    pub(crate) fn orbit_pages_due(&mut self) -> bool {
        let Some(due) = self.cards.page_next else {
            return false;
        };
        let now = now_ns();
        if now < due {
            return false;
        }
        let mut expired = Vec::new();
        for (&owner, page) in &self.cards.pages {
            let ws = &self.shell.workspaces[page.workspace as usize];
            if now.saturating_sub(page.start) >= page.duration + 100_000_000
                || ws.shown_by.is_empty()
            {
                expired.push(owner);
                continue;
            }
            for &view in &ws.shown_by {
                let output = self.shell.views[view as usize].output;
                self.outputs[output as usize].dirty = true;
            }
        }
        for owner in expired {
            self.end_orbit_page(owner);
        }
        self.cards.page_next = (!self.cards.pages.is_empty())
            .then_some(now.saturating_add(super::super::appearance::STEP_NS));
        true
    }

    pub(crate) fn present_orbit_pages(&mut self, output: usize, now: Ns) {
        if self.cards.pages.is_empty() {
            return;
        }
        let mut pages = std::mem::take(&mut self.cards.pages);
        let mut finished = Vec::new();
        for (&owner, page) in &mut pages {
            let views = &self.shell.workspaces[page.workspace as usize].shown_by;
            if !views
                .iter()
                .any(|&v| self.shell.views[v as usize].output as usize == output)
            {
                continue;
            }
            let elapsed = now.saturating_sub(page.start);
            let t = if page.duration == 0 {
                1.
            } else {
                (elapsed as f64 / page.duration as f64).min(1.)
            };
            let rate = t * t * (3. - 2. * t);
            for &(row, from) in &page.arriving {
                self.write_row_opacity(row, from + (1. - from) * rate as f32);
            }
            for g in &page.leaving {
                if let Some((anchor, offset)) = g.anchor {
                    let at = self.shell.placements.resolved[anchor as usize].pos;
                    let target = [at[0] + offset[0], at[1] + offset[1]];
                    if xy(self.shell.placements.resolved[g.row as usize]) != target {
                        self.move_item(g.item, target[0], target[1]);
                    }
                }
                self.write_row_opacity(g.row, g.from * (1. - rate as f32));
            }
            let final_pose = self.snaps[1].as_ref().is_some_and(|s| {
                s.t_ns >= page.start && (s.settled || s.t_ns - page.start >= page.duration)
            });
            if let Some(f) = &mut page.follow {
                if self.view_camera(f.view) != Some(f.camera)
                    || self.shell.views[f.view as usize].workspace != page.workspace
                    || self.is_spatial(f.view)
                {
                    page.follow = None;
                } else if page.duration != 0 || final_pose {
                    let p = xy(self.shell.placements.resolved[f.row as usize]);
                    let center = [0, 1].map(|i| p[i] - f.offset[i] * (1. - rate));
                    if center != f.camera.0 {
                        self.set_camera(f.view, center, f.camera.1);
                        f.camera = self.view_camera(f.view).unwrap();
                    }
                }
            }
            if t >= 1. && (page.follow.is_none() || final_pose) {
                finished.push(owner);
            }
        }
        for owner in finished {
            self.finish_orbit_page(owner, pages.remove(&owner).unwrap());
        }
        if pages.is_empty() {
            self.cards.page_next = None;
        }
        self.cards.pages = pages;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{headless::HeadlessOutput, null::NullHost};
    use crate::stage::{StageConfig, StageLinks, StageStatus};
    use crate::sync::{ThreadStats, mailbox};
    use lince_wire::{DynamicsEnds, EdgeSpec, GraphLayout, NO_GROUP, SpawnRow};
    use std::sync::Arc;

    const FILL: u32 = 0xff86aa98;
    const LINK: u32 = 0x60a6a6b3;

    fn row(record: u64) -> SpawnRow {
        SpawnRow {
            key: record,
            record,
            order: record as u32,
            group: [NO_GROUP; 2],
            size: [22.; 2],
            title: record.to_string().into(),
            colour: FILL,
        }
    }

    fn scene() -> (Stage<NullHost>, DynamicsEnds, ItemId) {
        let (ends, _content, dynamics) = lince_wire::channels().unwrap();
        let (tx, _requests) = mailbox(16, None);
        let (_done, rx) = mailbox(16, None);
        let (_ctl, ctl) = mailbox(16, None);
        let (mut stage, _grants) = Stage::new_null(
            NullHost::new(&[HeadlessOutput::reference_e()]).unwrap(),
            StageLinks::new(ends, tx, rx, ctl),
            StageConfig::default(),
            ThreadStats::new(),
            Arc::new(StageStatus::default()),
        )
        .unwrap();
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [0., 0.], 1.);
        let owner = stage
            .add_item(
                ws,
                Pose::flat(0., 0.),
                [600., 600., 0.],
                0,
                Authority::Authored,
            )
            .unwrap();
        stage.arrange_cards(
            owner,
            Arrangement::Graph(GraphLayout {
                orbit: Some(Default::default()),
                ..Default::default()
            }),
        );
        stage.spawn_cards(owner, 1, &[row(1), row(2), row(3)], &SpawnMode::AtSource);
        let items: Vec<_> = stage.cards.owners[&owner]
            .cards
            .iter()
            .map(|c| c.item)
            .collect();
        for (&item, x) in items.iter().zip([-100., 0., 100.]) {
            stage.move_item(item, x, 0.);
        }
        let edges: Vec<_> = items
            .windows(2)
            .map(|pair| EdgeSpec {
                a: pair[0],
                b: pair[1],
                style: lince_wire::StyleId(0),
                flags: lince_wire::prim_flags::ARROW_B,
                colour: LINK,
            })
            .collect();
        stage.set_edges_of(owner, &edges);
        (stage, dynamics, owner)
    }

    fn shifted() -> OrbitPage {
        OrbitPage {
            root: Some(3),
            enter: vec![row(4)],
            leave: vec![1],
            links: vec![(2, 3, LINK), (3, 4, LINK)],
        }
    }

    fn placement(s: &Stage<NullHost>, owner: ItemId, record: u64) -> (ItemId, Row) {
        let item = s.cards.owners[&owner]
            .cards
            .iter()
            .find(|c| c.record == record)
            .unwrap()
            .item;
        (item, s.item_row(item).unwrap())
    }

    #[test]
    fn crossing_relation_names_stay_at_their_midpoints_in_both_views() {
        let (mut s, _dynamics, owner) = scene();
        s.spawn_cards(owner, 2, &[row(4)], &SpawnMode::AtSource);
        let [a, b, c, d] = [1, 2, 3, 4].map(|id| placement(&s, owner, id).0);
        let link = |a, b| OverlayShape::EdgeLabel {
            a,
            b,
            text: "next".into(),
            colour: LINK,
        };
        s.set_overlay_of(owner, None, vec![link(a, b), link(c, d)]);
        let world = s.world_install(0, Default::default());
        let camera = lince_world::camera::Camera::from_yaw_pitch(
            lince_world::math::DVec3::new(0., 0., 1000.),
            0.,
            -std::f32::consts::FRAC_PI_2,
            1.,
            0.5,
            1.5,
        );
        for spatial in [false, true] {
            if spatial {
                s.set_spatial(0, world, camera);
            }
            for (x, y) in [(0., 0.), (40., -30.)] {
                s.move_item(a, x - 100., y);
                s.move_item(b, x + 100., y);
                s.move_item(c, x, y - 100.);
                s.move_item(d, x, y + 100.);
                s.overlay_tick(0);
                let names = &s.shell.workspaces[0].overlay.points;
                assert_eq!(names.len(), 2);
                for name in names {
                    assert_eq!(name.at, [x, y]);
                    assert_eq!(name.scale, 0.8);
                }
            }
        }
    }

    #[test]
    fn spatial_graph_labels_use_the_room_camera_instead_of_the_previous_flat_view() {
        let (mut s, _dynamics, owner) = scene();
        let a = placement(&s, owner, 1).0;
        let b = placement(&s, owner, 2).0;
        s.set_overlay_of(
            owner,
            None,
            vec![
                OverlayShape::OrbitTitle {
                    item: a,
                    text: "One".into(),
                    colour: FILL,
                },
                OverlayShape::EdgeLabel {
                    a,
                    b,
                    text: "next".into(),
                    colour: LINK,
                },
            ],
        );
        s.set_camera(0, [20000., 0.], 0.1);
        s.overlay_tick(0);
        assert!(s.shell.workspaces[0].overlay.points.is_empty());
        let world = s.world_install(0, Default::default());
        let mut cam = lince_world::camera::Camera::from_yaw_pitch(
            lince_world::math::DVec3::new(0., 0., 1000.),
            0.,
            -std::f32::consts::FRAC_PI_2,
            1.,
            0.5,
            1.5,
        );
        s.set_spatial(0, world, cam);
        s.overlay_tick(0);
        let labels = &s.shell.workspaces[0].overlay.points;
        assert_eq!(labels.len(), 2);
        assert!(labels[0].orbit && labels[1].under);
        assert_eq!((labels[0].scale, labels[1].scale), (1., 0.8));
        cam.pos.x = 20000.;
        s.set_spatial_camera(0, cam);
        s.overlay_tick(0);
        assert!(s.shell.workspaces[0].overlay.points.is_empty());
        s.set_flat(0);
        s.set_camera(0, [0., 0.], 1.);
        s.overlay_tick(0);
        assert_eq!(s.shell.workspaces[0].overlay.points.len(), 2);
    }

    #[test]
    fn spatial_canvas_inherits_and_updates_the_workspace_theme() {
        use crate::shell::Background;
        use lince_world::world::Pattern;

        let (mut s, _dynamics, _) = scene();
        let pink = Background {
            bg: [0.95, 0.78, 0.85, 1.],
            line: [0.86, 0.62, 0.71, 1.],
            strength: 0.25,
            spacing: 40.,
            thickness: 1.5,
        };
        assert!(s.set_background(0, pink));
        let k = s.world_install(0, Default::default());
        let w = &s.spatial.worlds[k].world;
        let material = w.material(w.ground_material).unwrap();
        assert_eq!(material.colour, pink.bg);
        assert_eq!(material.pattern_colour, pink.line);
        assert_eq!(
            material.pattern,
            Pattern::Ground {
                spacing: 40.,
                thickness_px: 1.5,
                reach: 0.25,
            }
        );
        let old = w.serials.world;
        assert!(s.set_background(0, pink));
        assert_eq!(s.spatial.worlds[k].world.serials.world, old);
        let next = Background::default();
        assert!(s.set_background(0, next));
        let w = &s.spatial.worlds[k].world;
        assert_ne!(w.serials.world, old);
        let material = w.material(w.ground_material).unwrap();
        assert_eq!(material.colour, next.bg);
        assert_eq!(material.pattern_colour, next.line);
    }

    #[test]
    fn orbit_reranking_keeps_title_priority_and_still_accepts_edits() {
        let (mut s, _dynamics, owner) = scene();
        s.set_camera(0, [0., 0.], 0.45);
        let a = placement(&s, owner, 1).0;
        let b = placement(&s, owner, 2).0;
        let title = |item, text: &str| OverlayShape::OrbitTitle {
            item,
            text: text.into(),
            colour: FILL,
        };
        let edge = OverlayShape::EdgeLabel {
            a,
            b,
            text: "next".into(),
            colour: LINK,
        };
        s.set_overlay_of(
            owner,
            None,
            vec![title(a, "One"), edge.clone(), title(b, "Two")],
        );
        let before = s.shell.workspaces[0].overlay.sets.clone();
        assert!(!before.is_empty());
        s.shell.workspaces[0].overlay.dirty = false;
        s.set_overlay_of(
            owner,
            None,
            vec![title(b, "Two"), title(a, "One"), edge.clone()],
        );
        assert_eq!(s.shell.workspaces[0].overlay.sets, before);
        assert!(!s.shell.workspaces[0].overlay.dirty);
        s.set_overlay_of(owner, None, vec![title(b, "Two"), title(a, "Edited"), edge]);
        assert!(s.shell.workspaces[0].overlay.dirty);
        assert_ne!(s.shell.workspaces[0].overlay.sets, before);
    }

    #[test]
    fn orbit_reordering_has_no_physics_or_camera_work_and_paging_only_fades_the_difference() {
        let (mut s, mut dynamics, owner) = scene();
        let (first, a) = placement(&s, owner, 1);
        let second = placement(&s, owner, 2);
        let (root, c) = placement(&s, owner, 3);
        s.links.dyn_cmd.flush();
        while dynamics.cmd_rx.recv().is_some() {}
        s.reorder_cards(
            owner,
            &[
                (3, 0, [NO_GROUP; 2]),
                (1, 1, [NO_GROUP; 2]),
                (2, 2, [NO_GROUP; 2]),
            ],
        );
        let edge = |a, b| EdgeSpec {
            a,
            b,
            style: lince_wire::StyleId(0),
            flags: lince_wire::prim_flags::ARROW_B,
            colour: LINK,
        };
        s.set_edges_of(owner, &[edge(second.0, root), edge(first, second.0)]);
        s.links.dyn_cmd.flush();
        assert!(dynamics.cmd_rx.recv().is_none());
        assert_eq!(s.view_camera(0), Some(([0., 0.], 1.)));
        assert!(s.cards.page_next.is_none());
        s.orbit_page(owner, 2, shifted());
        let (_, d) = placement(&s, owner, 4);
        assert_eq!(placement(&s, owner, 2), second);
        assert_eq!(placement(&s, owner, 3), (root, c));
        s.links.dyn_cmd.flush();
        let Some(DynCmd::OrbitPage {
            remove,
            add,
            links,
            duration_ms,
            ..
        }) = dynamics.cmd_rx.recv()
        else {
            panic!()
        };
        assert_eq!(duration_ms, 625);
        assert_eq!(remove, vec![a]);
        assert_eq!(add.len(), 1);
        assert_eq!(add[0].0, d);
        assert_eq!(links.len(), 2);
        assert!(links.iter().all(|&(x, y)| x != a && y != a));
        assert!(dynamics.cmd_rx.recv().is_none());
        assert_eq!(s.shell.workspaces[0].edges.len(), 3);
        assert_eq!(s.shell.placements.opacity[d as usize], 0.);
        assert_ne!(
            s.shell.placements.flags[a as usize] & pl_flags::DEPARTING,
            0
        );
        assert!(!s.cards.is_card(first));
        let start = s.cards.pages[&owner].start;
        s.bodies_removed(&[a]);
        assert!(!s.shell.placements.hidden(a));
        s.present_orbit_pages(0, start + 151_000_000);
        s.present_orbit_pages(0, start + 312_500_000);
        for r in [a, d] {
            assert_eq!(s.shell.placements.opacity[r as usize], 0.5);
            assert_eq!(s.shell.placements.summary_colour[r as usize], FILL);
        }
        assert_eq!(s.shell.placements.opacity[c as usize], 1.);
        assert_eq!(s.view_camera(0), Some(([50., 0.], 1.)));
        s.move_item(root, 84., 22.);
        let mut snap = dynamics.snapshots.buffer();
        snap.t_ns = start + 625_000_000;
        snap.settled = true;
        s.snaps[1] = Some(snap);
        s.present_orbit_pages(0, start + 625_000_000);
        assert_eq!(s.view_camera(0), Some(([84., 22.], 1.)));
        assert!(s.cards.pages.is_empty());
        assert!(s.cards.page_next.is_none());
        assert!(s.shell.placements.hidden(a));
        assert_eq!(s.shell.placements.opacity[d as usize], 1.);
        assert_eq!(s.shell.workspaces[0].edges.len(), 2);
        assert!(s.shell.recycle.contains(&(a, first)));
    }

    #[test]
    fn orbit_reversing_mid_page_keeps_both_opacities_and_manual_pan_wins() {
        let (mut s, _dynamics, owner) = scene();
        let (_, a) = placement(&s, owner, 1);
        s.orbit_page(owner, 2, shifted());
        let start = s.cards.pages[&owner].start;
        let (_, d) = placement(&s, owner, 4);
        s.present_orbit_pages(0, start + 156_250_000);
        let before = s.shell.placements.opacity[a as usize];
        let pos = s.shell.placements.resolved[a as usize].pos;
        assert!(before > 0.5 && before < 1.);
        s.orbit_page(
            owner,
            3,
            OrbitPage {
                root: Some(2),
                enter: vec![row(1)],
                leave: vec![4],
                links: vec![(1, 2, LINK), (2, 3, LINK)],
            },
        );
        let (_, returned) = placement(&s, owner, 1);
        assert_eq!(s.shell.placements.resolved[returned as usize].pos, pos);
        assert!(s.shell.placements.hidden(a));
        assert_eq!(s.shell.placements.opacity[returned as usize], before);
        assert_eq!(s.shell.placements.opacity[d as usize], 1. - before);
        s.set_camera(0, [500., 300.], 0.6);
        let start = s.cards.pages[&owner].start;
        s.present_orbit_pages(0, start + 625_000_000);
        assert_eq!(s.view_camera(0), Some(([500., 300.], 0.6)));
        assert!(s.cards.pages.is_empty());
        assert_eq!(s.shell.workspaces[0].edges.len(), 2);
        assert_eq!(s.shell.placements.opacity[returned as usize], 1.);
        assert!(s.shell.placements.hidden(d));
    }
}
