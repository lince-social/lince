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
        let mut pages = std::mem::take(&mut self.cards.pages);
        let mut finished = Vec::new();
        for (&owner, page) in &mut pages {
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
            if let Some(f) = &mut page.follow {
                if self.view_camera(f.view) != Some(f.camera)
                    || self.shell.views[f.view as usize].workspace != page.workspace
                {
                    page.follow = None;
                } else {
                    let p = xy(self.shell.placements.resolved[f.row as usize]);
                    let center = [0, 1].map(|i| p[i] - f.offset[i] * (1. - rate));
                    if center != f.camera.0 {
                        self.set_camera(f.view, center, f.camera.1);
                        f.camera.0 = center;
                    }
                }
            }
            if t >= 1. {
                finished.push(owner);
            }
        }
        for owner in finished {
            self.finish_orbit_page(owner, pages.remove(&owner).unwrap());
        }
        self.cards.page_next =
            (!pages.is_empty()).then_some(now.saturating_add(super::super::appearance::STEP_NS));
        self.cards.pages = pages;
        true
    }
}
