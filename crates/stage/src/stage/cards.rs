//! Cards the Stage places for an owner item (design: `05y` §2–§4; `lince_wire::cards`).
//!
//! `ShellRequest::Spawn` makes a placement per result row in the owner's workspace and answers
//! with `UiEvent::Spawned`, then each new card's `Configure` (the order wire documents; Demand
//! follows as views see the cards). The targets come from the owner's arrangement
//! (`shell::arrange`) and are recomputed when the arrangement, the order or a card's natural size
//! changes.
//!
//! - **Idempotent per (owner, row key):** a row already placed for that owner creates nothing;
//!   `Spawned` returns the existing item (Content rebuilding an Area, a restart, a repeated batch).
//! - **Members:** a card the user changed is an ordinary saved placement (the Program's
//!   `Member { owner, key, record }`). The Program binds it with [`Stage::bind_member`] before
//!   the rows arrive; Spawn then returns it and the arrangement leaves it where the user put it.
//!   Derived cards are not saved: the first time the user moves or resizes one, the Stage saves
//!   its Member placement itself (`shell::saved`), and from then on it is a member.
//!
//! - **Graph** (the relation view, `05g` §5–6, C13): the cards are bodies of the workspace's
//!   Dynamics world, under the graph forces of the owner's own Area (`own_cards_only`, the cards
//!   naming it as their source), and the owner's `SetEdges` are their links. Members the user
//!   placed are pinned bodies (R27). With `SpawnMode::AfterPhysics` a batch is settled in
//!   Dynamics' scratch world, collisions included, while its placements stay hidden; they appear
//!   at rest with `DynEvent::Placed` and the snapshot published with it. Otherwise the cards start
//!   on a spiral around the owner and the layout moves them in view. A drag holds the card
//!   (kinematic, pushing its neighbours) and releases it into the layout.
//!
//! - **Areas inside an owner** (`ShellRequest::Areas`: a Kanban's columns, group Areas) are
//!   Areas of the workspace's world, replaced whole and kept by key; each new one is answered with
//!   `UiEvent::AreaOf`. Columns side by side never share a card on their common edge (the right
//!   edge does not count as inside). They follow the owner when the user moves it.
//! - **`SpawnMode::InAreas`**: a new card belongs to one of the named Areas (all the owner's when
//!   none is named), the same one for the same Record. A graph's cards are bodies from its centre;
//!   a grid or groups owner lays each Area's cards out by its own arithmetic inside the Area's
//!   rectangle, and a card keeps its Area across reflows (DS-57).
//! - **`SetSummary`**: a card's stored title and colour (the Member placement's summary, the
//!   proxy's colour).

mod area_navigation;
mod area_targets;
pub mod kanban;
mod plane;
use super::Stage;
use crate::host::Host;
use crate::shell::DynState;
use crate::shell::arrange::{AnchoredCard, AnchoredRule, Card, anchored, arrange, graph_seeds};
use crate::shell::placements::{Authority, ContentRef, Pose, Row};
use lince_wire::{
    AreaDef, AreaId, AreaSpec, Arrangement, BatchId, BodyKind, BodySpec, CardPoint, DynCmd, Force,
    ForceKind, ForceLaw, GraphLayout, ItemId, Reach, SpawnMode, SpawnRow, UiEvent, WorldId,
    WorldSettings,
};
use std::collections::HashMap;
use std::sync::Arc;

/// Area ids the Stage gives start here, clear of ids other components chose by hand.
const FIRST_AREA: AreaId = 1 << 20;

/// The pull of an Area that attracts its cards (`AreaDef::attract`): the product's default group
/// attraction (`05y` §4), an acceleration in units per second squared.
const ATTRACTION: f64 = 100.0;

/// One card of an owner.
#[derive(Debug)]
struct CardRec {
    /// The result row's key.
    key: u64,
    item: ItemId,
    /// The card as the arrangement sees it.
    card: Card,
    /// Placed by the user: the arrangement leaves it alone.
    member: bool,
    /// The row's stored summary, for the Member placement the first change saves.
    title: Arc<str>,
    colour: u32,
    /// The Record the row shows (a body's identity in Dynamics).
    record: u64,
    /// The Area of the owner the card belongs to (`SpawnMode::InAreas`, DS-57): a grid or groups
    /// owner lays it out inside that Area's rectangle. Kept across reflows; a card whose Area goes
    /// takes another of the owner's.
    area: Option<AreaId>,
}

/// One owner's cards.
#[derive(Debug)]
pub(crate) struct Owner {
    arrangement: Arrangement,
    /// The derived members last given to the placement layout, in query order.
    layout_rows: Vec<ItemId>,
    /// In spawn order.
    cards: Vec<CardRec>,
    /// Under a graph arrangement: the owner's own Area in its workspace's world.
    graph: Option<GraphOwner>,
    /// Areas inside the owner: (Content's key, the Area's id, its definition).
    areas: Vec<(u32, AreaId, AreaDef)>,
    /// Under an anchored arrangement (DS-93): each card's point in the layout's node and its
    /// string's colour, by row key; the side of its point a card the user dropped rests on (a unit
    /// direction in the node's space); and the rows of the strings' ends at the points — rows of
    /// the Stage's own, with no size and no content.
    points: HashMap<u64, CardPoint>,
    sides: HashMap<u64, [f32; 2]>,
    /// The previous anchor and destination, in the owner's space. Clock motion carries the
    /// destination around the dial so the whole group doesn't have to find new slots.
    anchored_targets: HashMap<u64, ([f32; 2], [f32; 2])>,
    strings: Vec<Row>,
}

/// The Dynamics side of a graph owner.
#[derive(Clone, Copy, Debug, PartialEq)]
struct GraphOwner {
    world: WorldId,
    area: AreaId,
}

/// A derived card the user just changed for the first time: what its Member placement needs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NewMember {
    pub owner: ItemId,
    pub key: u64,
    pub title: Arc<str>,
    pub colour: u32,
}

/// Every owner's cards, and which owner a card belongs to.
#[derive(Debug)]
pub(crate) struct Cards {
    kanban: kanban::Watch,
    /// Held result rows and their original unscrolled offsets. On Escape or a
    /// click without travel the free layout recovers its precise original place.
    lifted_layout_rows: HashMap<ItemId, (ItemId, [f32; 2])>,
    owners: HashMap<ItemId, Owner>,
    owner_of: HashMap<ItemId, ItemId>,
    window_sources: HashMap<ItemId, Option<u32>>,
    /// Members bound before their rows arrived: (owner, key) → item.
    bound: HashMap<(ItemId, u64), ItemId>,
    /// The workspaces whose Dynamics world the Stage made, by workspace.
    worlds: Vec<bool>,
    configured: HashMap<u8, WorldSettings>,
    next_area: AreaId,
    next_batch: BatchId,
    /// Batches settling in Dynamics: their owner.
    batches: HashMap<BatchId, ItemId>,
    /// The cards a drag holds in Dynamics — the dragged one and the graph cards among its
    /// companions (DS-62), or a resized figure's (DS-69) — with the authority each had, and the
    /// newest targets not yet sent (at most one Hold per card per Stage turn).
    held: HashMap<Row, Authority>,
    hold_targets: HashMap<Row, Pose>,
    /// Held cards whose box a resize changed since the turn's end: their colliders follow once
    /// per turn (DS-69).
    resize_targets: Vec<Row>,
    /// The drawn Area watched for its force arrows (`super::area_watch`).
    pub(crate) watch: super::area_watch::AreaWatch,
    /// The drawn Areas whose force target follows an anchor ([`area_targets`]).
    targets: area_targets::AreaTargets,
}

impl Default for Cards {
    fn default() -> Self {
        Cards {
            kanban: kanban::Watch::default(),
            lifted_layout_rows: HashMap::new(),
            owners: HashMap::new(),
            owner_of: HashMap::new(),
            window_sources: HashMap::new(),
            bound: HashMap::new(),
            worlds: Vec::new(),
            configured: HashMap::new(),
            next_area: FIRST_AREA,
            next_batch: 1,
            batches: HashMap::new(),
            held: HashMap::new(),
            hold_targets: HashMap::new(),
            resize_targets: Vec::new(),
            watch: Default::default(),
            targets: Default::default(),
        }
    }
}

impl Cards {
    /// The Area of `owner`'s first drawn Area, if it has one (`super::area_watch`).
    pub(crate) fn drawn_area_of(&self, owner: ItemId) -> Option<AreaId> {
        self.owners
            .get(&owner)?
            .areas
            .iter()
            .find(|(_, _, def)| def.drawn.is_some())
            .map(|(_, id, _)| *id)
    }
}

impl Cards {
    /// Whether `item` is a card some owner places (derived or a member).
    pub(crate) fn is_card(&self, item: ItemId) -> bool {
        self.owner_of.contains_key(&item)
    }

    /// The user changed `item`: a derived card becomes a member. Returns what its Member
    /// placement needs, once; `None` for a card that already is a member, or not a card.
    pub(crate) fn make_member(&mut self, item: ItemId) -> Option<NewMember> {
        let owner = *self.owner_of.get(&item)?;
        let c = self
            .owners
            .get_mut(&owner)?
            .cards
            .iter_mut()
            .find(|c| c.item == item)?;
        if c.member {
            return None;
        }
        c.member = true;
        Some(NewMember {
            owner,
            key: c.key,
            title: c.title.clone(),
            colour: c.colour,
        })
    }

    /// A member card's placement was taken away (an undo, DS-84): the card is derived again and
    /// its owner's arrangement places it. Returns its owner; `None` for an item that is not a
    /// member card.
    pub(crate) fn unmake_member(&mut self, item: ItemId) -> Option<ItemId> {
        let owner = *self.owner_of.get(&item)?;
        let c = self
            .owners
            .get_mut(&owner)?
            .cards
            .iter_mut()
            .find(|c| c.item == item && c.member)?;
        c.member = false;
        Some(owner)
    }

    /// The card of `owner`'s result row `key`, if it is spawned.
    pub(crate) fn card(&self, owner: ItemId, key: u64) -> Option<ItemId> {
        self.owners
            .get(&owner)?
            .cards
            .iter()
            .find(|c| c.key == key)
            .map(|c| c.item)
    }
}

fn new_owner() -> Owner {
    Owner {
        arrangement: Arrangement::grid(3, 220.0, 16.0),
        layout_rows: Vec::new(),
        cards: Vec::new(),
        graph: None,
        areas: Vec::new(),
        points: HashMap::new(),
        sides: HashMap::new(),
        anchored_targets: HashMap::new(),
        strings: Vec::new(),
    }
}

/// Carry the centre through the anchor's change of angle, keeping the card itself upright.
fn carry_anchored_target(
    pivot: [f32; 2],
    from: [f32; 2],
    at: [f32; 2],
    centre: [f32; 2],
) -> [f32; 2] {
    if from == at {
        return centre;
    }
    let a = [from[0] - pivot[0], from[1] - pivot[1]];
    let b = [at[0] - pivot[0], at[1] - pivot[1]];
    let dot = a[0] * b[0] + a[1] * b[1];
    let cross = a[0] * b[1] - a[1] * b[0];
    let (sin, cos) = cross.atan2(dot).sin_cos();
    let x = centre[0] - pivot[0];
    let y = centre[1] - pivot[1];
    [pivot[0] + cos * x - sin * y, pivot[1] + sin * x + cos * y]
}

/// The body of a card: dynamic, or pinned where the user placed it (a member, R27).
fn body(pose: Pose, size: [f32; 2], member: bool, record: u64, area: AreaId) -> BodySpec {
    BodySpec {
        pose,
        size: [f64::from(size[0]), f64::from(size[1])],
        kind: if member {
            BodyKind::Pinned
        } else {
            BodyKind::Dynamic
        },
        group: None,
        record: Some(record),
        source: Some(area),
        flags: 0,
    }
}

impl<H: Host> Stage<H> {
    /// `ShellRequest::Spawn`: a placement per row, placed by the owner's arrangement (a grid of
    /// three columns until Content names one).
    pub fn spawn_cards(&mut self, owner: ItemId, batch: u32, rows: &[SpawnRow], mode: &SpawnMode) {
        let Some(owner_row) = self.item_row(owner) else {
            return;
        };
        self.area_body_leave_item(owner);
        let ws = self.shell.placements.workspace[owner_row as usize];
        let mut spawned = Vec::with_capacity(rows.len());
        let mut fresh = Vec::new();
        for r in rows {
            let card = Card {
                order: r.order,
                group: r.group,
                size: r.size,
            };
            let area = match mode {
                SpawnMode::InAreas { areas } => self.pick_area(owner, areas, r.record),
                _ => None,
            };
            if let Some(c) = self
                .cards
                .owners
                .get_mut(&owner)
                .and_then(|o| o.cards.iter_mut().find(|c| c.key == r.key))
            {
                c.card.order = r.order;
                c.card.group = r.group;
                c.title = r.title.clone();
                c.colour = r.colour;
                if c.area.is_none() {
                    c.area = area;
                }
                let item = c.item;
                spawned.push((r.key, item));
                if let Some(row) = self.item_row(item) {
                    self.set_row_title(row, &r.title);
                }
                continue;
            }
            if let Some(item) = self.cards.bound.remove(&(owner, r.key)) {
                self.cards
                    .owners
                    .entry(owner)
                    .or_insert_with(new_owner)
                    .cards
                    .push(CardRec {
                        key: r.key,
                        item,
                        card,
                        member: true,
                        title: r.title.clone(),
                        colour: r.colour,
                        record: r.record,
                        area: None,
                    });
                if let Some(g) = self.cards.owners.get(&owner).and_then(|o| o.graph)
                    && let Some(row) = self.item_row(item)
                {
                    let h = self.shell.placements.half_ext[row as usize];
                    let b = BodySpec {
                        group: self.shell.groups.of(row),
                        ..body(
                            self.shell.placements.resolved[row as usize],
                            [2.0 * h[0], 2.0 * h[1]],
                            true,
                            r.record,
                            g.area,
                        )
                    };
                    self.links.dyn_cmd.send(DynCmd::AddBody {
                        world: g.world,
                        row,
                        body: b,
                    });
                }
                self.cards.owner_of.insert(item, owner);
                spawned.push((r.key, item));
                if let Some(row) = self.item_row(item) {
                    self.set_row_title(row, &r.title);
                }
                continue;
            }
            let half = [r.size[0].max(1.0) * 0.5, r.size[1].max(1.0) * 0.5, 0.0];
            let Some(item) = self.add_item_quiet(
                ws,
                Pose::flat(0.0, 0.0),
                half,
                r.colour,
                Authority::Authored,
            ) else {
                self.counters.requests_ignored += 1;
                continue;
            };
            self.cards
                .owners
                .entry(owner)
                .or_insert_with(new_owner)
                .cards
                .push(CardRec {
                    key: r.key,
                    item,
                    card,
                    member: false,
                    title: r.title.clone(),
                    colour: r.colour,
                    record: r.record,
                    area,
                });
            self.cards.owner_of.insert(item, owner);
            spawned.push((r.key, item));
            fresh.push(item);
            if let Some(row) = self.item_row(item) {
                self.set_row_title(row, &r.title);
            }
        }
        let graph = self.cards.owners.get(&owner).and_then(|o| o.graph);
        if graph.is_some() && !fresh.is_empty() {
            // A graph query can finish after its editor opened. Only fresh cards
            // were appended here. Keep them with the graph, under that editor.
            let owners = &self.cards.owner_of;
            self.shell.stack_appended_children(
                owner_row,
                fresh.len(),
                |c| matches!(c, ContentRef::Native(item) if owners.get(&item) == Some(&owner)),
            );
        }
        self.links.ui_tx.send(UiEvent::Spawned {
            owner,
            batch,
            items: spawned,
        });
        match graph {
            Some(g) => self.spawn_bodies(owner, g, &fresh, mode),
            None => self.place_cards(owner),
        }
        for item in fresh {
            self.send_configure(item);
        }
    }

    /// New cards of a graph owner become bodies: settled in Dynamics before they are shown
    /// (`AfterPhysics`), or started on a spiral around the owner and moved by the layout in view.
    fn spawn_bodies(&mut self, owner: ItemId, g: GraphOwner, items: &[ItemId], mode: &SpawnMode) {
        let Some(owner_row) = self.item_row(owner) else {
            return;
        };
        let p = self.shell.placements.resolved[owner_row as usize].pos;
        let clearance = match self.cards.owners.get(&owner).map(|o| &o.arrangement) {
            Some(Arrangement::Graph(l)) => l.clearance,
            _ => GraphLayout::default().clearance,
        };
        let mut rows = Vec::with_capacity(items.len());
        let mut sizes = Vec::with_capacity(items.len());
        let mut records = Vec::with_capacity(items.len());
        for &item in items {
            let Some(row) = self.item_row(item) else {
                continue;
            };
            let h = self.shell.placements.half_ext[row as usize];
            let record = self
                .cards
                .owners
                .get(&owner)
                .and_then(|o| o.cards.iter().find(|c| c.item == item))
                .map_or(0, |c| c.record);
            rows.push((item, row));
            sizes.push([2.0 * h[0], 2.0 * h[1]]);
            records.push(record);
        }
        let mut seeds = graph_seeds([p[0], p[1]], &sizes, clearance);
        if let SpawnMode::InAreas { areas } = mode {
            for (k, seed) in seeds.iter_mut().enumerate() {
                if let Some(c) = self.in_area_seed(owner, areas, records[k]) {
                    let off = graph_seeds([0.0, 0.0], &sizes[..=k], clearance)[k];
                    *seed = [c[0] + off[0] * 0.25, c[1] + off[1] * 0.25];
                }
            }
        }
        let mut bodies = Vec::with_capacity(rows.len());
        for (k, &(item, row)) in rows.iter().enumerate() {
            self.move_item(item, seeds[k][0], seeds[k][1]);
            self.shell.placements.authority[row as usize] = Authority::Physics;
            bodies.push((
                row,
                body(
                    Pose::flat(seeds[k][0], seeds[k][1]),
                    sizes[k],
                    false,
                    records[k],
                    g.area,
                ),
            ));
        }
        match *mode {
            SpawnMode::AfterPhysics { ticks } => {
                for &(_, row) in &rows {
                    self.set_hidden(row, true);
                }
                let batch = self.cards.next_batch;
                self.cards.next_batch += 1;
                self.cards.batches.insert(batch, owner);
                let ticks = if ticks == 0 {
                    SpawnMode::DEFAULT_TICKS
                } else {
                    ticks.min(SpawnMode::MAX_TICKS)
                };
                self.links.dyn_cmd.send(DynCmd::SettleBatch {
                    world: g.world,
                    batch,
                    bodies,
                    ticks,
                });
            }
            _ => {
                for (row, body) in bodies {
                    self.links.dyn_cmd.send(DynCmd::AddBody {
                        world: g.world,
                        row,
                        body,
                    });
                }
            }
        }
        self.send_links(self.shell.placements.workspace[owner_row as usize]);
    }

    /// The owner's box in world units: top-left and scale (owners are not rotated).
    fn owner_frame(&self, owner: ItemId) -> Option<([f64; 2], f64)> {
        let row = self.item_row(owner)?;
        let p = self.shell.placements.resolved[row as usize];
        let h = self.shell.placements.half_ext[row as usize];
        let s = f64::from(p.scale);
        Some((
            [
                p.pos[0] - f64::from(h[0]) * s,
                p.pos[1] - f64::from(h[1]) * s,
            ],
            s,
        ))
    }

    /// An Area inside the owner as Dynamics holds it.
    fn inner_area(&self, owner: ItemId, def: &AreaDef) -> Option<AreaSpec> {
        let (tl, s) = self.owner_frame(owner)?;
        let [x, y, w, h] = def.rect.map(f64::from);
        let mut spec = AreaSpec::rect(
            [tl[0] + (x + w * 0.5) * s, tl[1] + (y + h * 0.5) * s],
            [w * 0.5 * s, h * 0.5 * s],
        );
        spec.exclude_right_edge = true;
        spec.sort = def.sort;
        if def.attract {
            spec.forces.push(Force {
                kind: ForceKind::Attract,
                law: ForceLaw::Simple,
                strength: ATTRACTION,
                target: None,
            });
        }
        spec.immunity = def.immunity;
        if let Some(drawn) = &def.drawn {
            drawn.apply(&mut spec, s);
            if let Some(excluded) = self.kanban_edge(owner) {
                spec.exclude_right_edge = excluded;
            }
            self.bind_target(owner, drawn, s, &mut spec);
            spec.members = self.rows_of(&drawn.members);
            spec.immune = self.rows_of(&drawn.immune);
        }
        Some(spec)
    }

    /// `ShellRequest::Areas`: the Areas inside `owner`, replaced whole. An Area keeps its id while
    /// its key stays; a new one is answered with `UiEvent::AreaOf`; one that left is removed.
    pub fn set_owner_areas(&mut self, owner: ItemId, areas: &[AreaDef]) {
        self.forget_card_plane(owner);
        let Some(owner_row) = self.item_row(owner) else {
            return;
        };
        self.area_body_leave_item(owner);
        self.track_target(owner, areas);
        let world = self.ensure_world(self.shell.placements.workspace[owner_row as usize]);
        let old = self
            .cards
            .owners
            .get_mut(&owner)
            .map(|o| std::mem::take(&mut o.areas))
            .unwrap_or_default();
        let mut next = Vec::with_capacity(areas.len());
        for def in areas {
            let known = old.iter().find(|(k, ..)| *k == def.key).map(|(_, a, _)| *a);
            let area = known.unwrap_or_else(|| {
                let a = self.cards.next_area;
                self.cards.next_area += 1;
                a
            });
            if let Some(spec) = self.inner_area(owner, def) {
                self.links.dyn_cmd.send(DynCmd::SetArea {
                    world,
                    area,
                    spec: Box::new(spec),
                });
            }
            if known.is_none() {
                self.links.ui_tx.send(UiEvent::AreaOf {
                    item: owner,
                    key: def.key,
                    world,
                    area,
                });
            }
            next.push((def.key, area, def.clone()));
        }
        for (key, area, _) in &old {
            if !areas.iter().any(|d| d.key == *key) {
                self.links.dyn_cmd.send(DynCmd::RemoveArea { area: *area });
            }
        }
        let o = self.cards.owners.entry(owner).or_insert_with(new_owner);
        o.areas = next;
        let lost: Vec<(usize, u64)> = o
            .cards
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.area
                    .is_some_and(|a| !o.areas.iter().any(|(_, id, _)| *id == a))
            })
            .map(|(k, c)| (k, c.record))
            .collect();
        let in_areas = o.cards.iter().any(|c| c.area.is_some());
        for (k, record) in lost {
            let area = self.pick_area(owner, &[], record);
            if let Some(c) = self
                .cards
                .owners
                .get_mut(&owner)
                .and_then(|o| o.cards.get_mut(k))
            {
                c.area = area;
            }
        }
        if in_areas {
            self.place_cards(owner);
        }
        if areas.iter().any(|d| d.drawn.is_some()) || old.iter().any(|(_, _, d)| d.drawn.is_some())
        {
            self.shell
                .area_bodies
                .mark(self.shell.placements.workspace[owner_row as usize]);
        }
    }

    /// The user moved or resized an owner: its Areas follow, and its arranged cards take their
    /// new targets.
    pub(crate) fn owner_moved(&mut self, owner: ItemId) {
        self.cancel_kanban_owner(owner);
        self.publish_card_plane(owner);
        self.layout_moved(owner);
        let Some(o) = self.cards.owners.get(&owner) else {
            return;
        };
        let areas = o.areas.clone();
        let graph = o.graph;
        let layout = match &o.arrangement {
            Arrangement::Graph(l) => Some(*l),
            _ => None,
        };
        for (_, area, def) in &areas {
            if let (Some(spec), Some(g)) = (
                self.inner_area(owner, def),
                self.item_row(owner)
                    .map(|r| WorldId::from(self.shell.placements.workspace[r as usize])),
            ) {
                self.links.dyn_cmd.send(DynCmd::SetArea {
                    world: g,
                    area: *area,
                    spec: Box::new(spec),
                });
            }
        }
        if let (Some(g), Some(l)) = (graph, layout)
            && let Some(spec) = self.graph_area(owner, l)
        {
            self.links.dyn_cmd.send(DynCmd::SetArea {
                world: g.world,
                area: g.area,
                spec: Box::new(spec),
            });
        }
        if areas.iter().any(|(_, _, d)| d.drawn.is_some())
            && let Some(row) = self.item_row(owner)
        {
            self.shell
                .area_bodies
                .mark(self.shell.placements.workspace[row as usize]);
        }
        self.place_cards(owner);
    }

    /// Whether `item` owns cards or Areas, or is part of a container's layout (DS-123).
    pub(crate) fn is_owner(&self, item: ItemId) -> bool {
        self.cards.owners.contains_key(&item) || self.in_layout(item)
    }

    /// `ShellRequest::SetSummary`: a card's stored title and colour changed (`05f` §11). The
    /// proxy shows the colour at once; the title is the Member placement's when the card is saved.
    pub fn set_card_summary(&mut self, item: ItemId, title: Arc<str>, colour: u32) {
        if let Some(row) = self.item_row(item) {
            self.set_row_title(row, &title);
        }
        if let Some(c) = self
            .cards
            .owner_of
            .get(&item)
            .and_then(|o| self.cards.owners.get_mut(o))
            .and_then(|o| o.cards.iter_mut().find(|c| c.item == item))
        {
            c.title = title;
            c.colour = colour;
        }
        if let Some(row) = self.item_row(item)
            && self.shell.placements.summary_colour[row as usize] != colour
        {
            self.shell.placements.summary_colour[row as usize] = colour;
            self.tables
                .roots
                .write(row, self.shell.placements.root(row));
            self.shell.workspaces[self.shell.placements.workspace[row as usize] as usize]
                .proxies
                .dirty = true;
            let b = crate::geom::Rect::from_xywh(
                0.0,
                0.0,
                2.0 * self.shell.placements.half_ext[row as usize][0],
                2.0 * self.shell.placements.half_ext[row as usize][1],
            );
            self.damage_row(row, &b);
        }
    }

    /// A row's stored title (DS-59): when it changes, its workspace's proxy stream is encoded
    /// again (render draws the title of a Summary row Content built nothing for) and its box is
    /// damaged.
    fn set_row_title(&mut self, row: Row, title: &Arc<str>) {
        let Some(slot) = self.shell.placements.summary_title.get_mut(row as usize) else {
            return;
        };
        if slot.as_deref() == Some(&**title) {
            return;
        }
        *slot = Some(title.clone());
        let ws = self.shell.placements.workspace[row as usize] as usize;
        if let Some(w) = self.shell.workspaces.get_mut(ws) {
            w.proxies.dirty = true;
        }
        let h = self.shell.placements.half_ext[row as usize];
        self.damage_row(
            row,
            &crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]),
        );
    }

    /// The Area of `owner` a card of `record` belongs to under `SpawnMode::InAreas`: one of the
    /// named Areas (all of the owner's when none is named), the same one for the same Record.
    fn pick_area(&self, owner: ItemId, areas: &[AreaId], record: u64) -> Option<AreaId> {
        let o = self.cards.owners.get(&owner)?;
        let pool: Vec<AreaId> = o
            .areas
            .iter()
            .map(|(_, a, _)| *a)
            .filter(|a| areas.is_empty() || areas.contains(a))
            .collect();
        if pool.is_empty() {
            return None;
        }
        let mut z = record.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        Some(pool[((z ^ (z >> 31)) % pool.len() as u64) as usize])
    }

    /// Where `SpawnMode::InAreas` starts a graph's card: the centre of the Area it belongs to.
    fn in_area_seed(&self, owner: ItemId, areas: &[AreaId], record: u64) -> Option<[f64; 2]> {
        let area = self.pick_area(owner, areas, record)?;
        let (_, _, def) = self
            .cards
            .owners
            .get(&owner)?
            .areas
            .iter()
            .find(|(_, a, _)| *a == area)?;
        let (tl, s) = self.owner_frame(owner)?;
        Some([
            tl[0] + (f64::from(def.rect[0]) + f64::from(def.rect[2]) * 0.5) * s,
            tl[1] + (f64::from(def.rect[1]) + f64::from(def.rect[3]) * 0.5) * s,
        ])
    }

    /// A batch Dynamics placed: its cards are shown (their poses came with the snapshot).
    pub(crate) fn batch_placed(&mut self, batch: BatchId, rows: &[Row]) {
        self.cards.batches.remove(&batch);
        for &row in rows {
            if self
                .shell
                .placements
                .flags
                .get(row as usize)
                .is_some_and(|f| f & crate::shell::placements::pl_flags::REMOVED == 0)
            {
                self.set_hidden(row, false);
            }
        }
    }

    /// Makes the Dynamics world of `workspace` once: physics on, the defaults (the Program may
    /// set its own with [`Stage::set_world_settings`]).
    pub(crate) fn ensure_world(&mut self, workspace: u8) -> WorldId {
        let i = workspace as usize;
        if self.cards.worlds.len() <= i {
            self.cards.worlds.resize(i + 1, false);
        }
        if !self.cards.worlds[i] {
            self.cards.worlds[i] = true;
            let settings = self
                .cards
                .configured
                .get(&workspace)
                .cloned()
                .unwrap_or_default();
            self.links.dyn_cmd.send(DynCmd::World {
                world: WorldId::from(workspace),
                settings,
            });
        }
        if let Some(ws) = self.shell.workspaces.get_mut(i)
            && ws.dynamics == DynState::Off
            && self
                .cards
                .configured
                .get(&workspace)
                .is_none_or(|settings| settings.physics)
        {
            ws.dynamics = DynState::Settled;
        }
        WorldId::from(workspace)
    }

    /// Configures the workspace immediately if its world exists, or when it gets its first body.
    pub fn configure_dynamics(&mut self, workspace: u8, settings: WorldSettings) {
        let current = self.cards.configured.entry(workspace).or_default();
        current.physics = settings.physics;
        current.rules_paused = settings.rules_paused;
        current.pending_limit = settings.pending_limit;
        current.cycle_limit = settings.cycle_limit;
        if self.cards.worlds.get(workspace as usize) == Some(&true) {
            let updated = current.clone();
            self.set_world_settings(workspace, updated);
        }
    }

    /// The settings of a workspace's Dynamics world (creates it if needed). World `w` is
    /// workspace `w`.
    pub fn set_world_settings(&mut self, workspace: u8, settings: WorldSettings) {
        let i = workspace as usize;
        if self.cards.worlds.len() <= i {
            self.cards.worlds.resize(i + 1, false);
        }
        self.cards.worlds[i] = true;
        self.cards.configured.insert(workspace, settings.clone());
        if let Some(ws) = self.shell.workspaces.get_mut(i)
            && ws.dynamics == DynState::Off
            && settings.physics
        {
            ws.dynamics = DynState::Settled;
        }
        self.links.dyn_cmd.send(DynCmd::World {
            world: WorldId::from(workspace),
            settings,
        });
    }

    /// The owner's own Area: centred on it, its box as the shape, the graph layout on, its own
    /// cards only, unlimited reach.
    fn graph_area(&self, owner: ItemId, layout: GraphLayout) -> Option<AreaSpec> {
        let row = self.item_row(owner)?;
        let p = self.shell.placements.resolved[row as usize];
        let h = self.shell.placements.half_ext[row as usize];
        let s = f64::from(p.scale);
        let mut spec = AreaSpec::rect(
            [p.pos[0], p.pos[1]],
            [f64::from(h[0]) * s, f64::from(h[1]) * s],
        );
        spec.graph = Some(layout);
        spec.own_cards_only = true;
        spec.reach = Reach::Unlimited;
        Some(spec)
    }

    /// The owner's cards become bodies of its workspace's world under its own Area's graph
    /// layout; Content learns the Area's id (`AreaOf`, key 0).
    fn graph_start(&mut self, owner: ItemId, layout: GraphLayout) {
        let Some(owner_row) = self.item_row(owner) else {
            return;
        };
        let workspace = self.shell.placements.workspace[owner_row as usize];
        let world = self.ensure_world(workspace);
        let known = self.cards.owners.get(&owner).and_then(|o| o.graph);
        let area = known.map_or_else(
            || {
                let a = self.cards.next_area;
                self.cards.next_area += 1;
                a
            },
            |g| g.area,
        );
        let Some(spec) = self.graph_area(owner, layout) else {
            return;
        };
        self.links.dyn_cmd.send(DynCmd::SetArea {
            world,
            area,
            spec: Box::new(spec),
        });
        if known.is_none() {
            self.links.ui_tx.send(UiEvent::AreaOf {
                item: owner,
                key: 0,
                world,
                area,
            });
        }
        let g = GraphOwner { world, area };
        let mut bodies = Vec::new();
        if let Some(o) = self.cards.owners.get_mut(&owner) {
            o.graph = Some(g);
            if known.is_none() {
                for c in &o.cards {
                    bodies.push((c.item, c.member, c.record));
                }
            }
        }
        for (item, member, record) in bodies {
            let Some(row) = self.item_row(item) else {
                continue;
            };
            let pl = &mut self.shell.placements;
            let h = pl.half_ext[row as usize];
            if !member {
                pl.authority[row as usize] = Authority::Physics;
            }
            let b = BodySpec {
                group: self.shell.groups.of(row),
                ..body(
                    pl.resolved[row as usize],
                    [2.0 * h[0], 2.0 * h[1]],
                    member,
                    record,
                    area,
                )
            };
            self.links.dyn_cmd.send(DynCmd::AddBody {
                world,
                row,
                body: b,
            });
        }
        self.send_links(workspace);
    }

    /// The owner leaves the graph arrangement: its cards stop being bodies, its Area goes.
    fn graph_stop(&mut self, owner: ItemId) {
        let Some(o) = self.cards.owners.get_mut(&owner) else {
            return;
        };
        let Some(g) = o.graph.take() else {
            return;
        };
        let items: Vec<ItemId> = o.cards.iter().map(|c| c.item).collect();
        for item in items {
            if let Some(row) = self.item_row(item) {
                self.links.dyn_cmd.send(DynCmd::RemoveBody { row });
                self.shell.placements.authority[row as usize] = Authority::Authored;
            }
        }
        self.links.dyn_cmd.send(DynCmd::RemoveArea { area: g.area });
        if let Some(row) = self.item_row(owner) {
            self.send_links(self.shell.placements.workspace[row as usize]);
        }
    }

    /// The links of a workspace's world: the edges of every graph owner in it whose two ends are
    /// bodies (R28), once.
    pub(crate) fn send_links(&mut self, workspace: u8) {
        let world = WorldId::from(workspace);
        if !self
            .cards
            .worlds
            .get(workspace as usize)
            .copied()
            .unwrap_or(false)
        {
            return;
        }
        let Some(ws) = self.shell.workspaces.get(workspace as usize) else {
            return;
        };
        let mut links: Vec<(Row, Row)> = Vec::new();
        for (owner, set) in &ws.edge_sets {
            let Some(owner) = owner else {
                continue;
            };
            if self
                .cards
                .owners
                .get(owner)
                .is_none_or(|o| o.graph.is_none())
            {
                continue;
            }
            links.extend(set.iter().map(|e| (e.a.min(e.b), e.a.max(e.b))));
        }
        links.sort_unstable();
        links.dedup();
        self.links.dyn_cmd.send(DynCmd::SetLinks {
            world,
            links: links.into(),
        });
    }

    /// An owner's edge set changed (`ShellRequest::SetEdges`): a graph owner's become links.
    pub(crate) fn graph_edges_changed(&mut self, owner: ItemId) {
        if self
            .cards
            .owners
            .get(&owner)
            .is_some_and(|o| o.graph.is_some())
            && let Some(row) = self.item_row(owner)
        {
            self.send_links(self.shell.placements.workspace[row as usize]);
        }
    }

    /// Whether the placement is a body of its workspace's world: a card of a graph owner, or an
    /// element a drawn Area made one (DS-130). The pointer holds, releases and resizes both the
    /// same way, and the row of either waits for Dynamics before it is given back.
    pub(crate) fn is_graph_body(&self, row: Row) -> bool {
        self.is_graph_card(row) || self.shell.area_bodies.is_body(row)
    }

    /// Whether the placement is a card of a graph owner: its layout's, never the user's to pin
    /// to the screen, tile or send to another workspace.
    pub(crate) fn is_graph_card(&self, row: Row) -> bool {
        let Some(crate::shell::placements::ContentRef::Native(item)) =
            self.shell.placements.content.get(row as usize).copied()
        else {
            return false;
        };
        self.cards
            .owner_of
            .get(&item)
            .and_then(|o| self.cards.owners.get(o))
            .is_some_and(|o| o.graph.is_some())
    }

    /// Where the drawn Areas of `workspace` that are on can move or sort items (DS-130): a box
    /// in world units per Area, `None` for one that reaches everywhere; empty when the workspace
    /// has none. O(the owners).
    pub(crate) fn drawn_reaches(&self, workspace: u8) -> Vec<Option<[f64; 4]>> {
        let mut out = Vec::new();
        for (&owner, o) in &self.cards.owners {
            if !o
                .areas
                .iter()
                .any(|(_, _, def)| def.drawn.as_ref().is_some_and(|d| d.active))
            {
                continue;
            }
            if self
                .item_row(owner)
                .is_none_or(|row| self.shell.placements.workspace[row as usize] != workspace)
            {
                continue;
            }
            let Some((tl, s)) = self.owner_frame(owner) else {
                continue;
            };
            for (_, _, def) in &o.areas {
                let Some(drawn) = def.drawn.as_ref().filter(|d| d.active) else {
                    continue;
                };
                let [x, y, w, h] = def.rect.map(f64::from);
                out.push(crate::shell::area_bodies::reach_box(
                    [tl[0] + (x + w * 0.5) * s, tl[1] + (y + h * 0.5) * s],
                    [w * 0.5 * s, h * 0.5 * s],
                    drawn.reach,
                    s,
                ));
            }
        }
        out
    }

    /// An element a drawn Area reaches becomes a body of its workspace's world (DS-130): moved by
    /// Dynamics from now on, like a graph's card.
    pub(crate) fn body_enrolled(&mut self, row: Row, body: BodySpec) {
        let world = self.ensure_world(self.shell.placements.workspace[row as usize]);
        self.shell.placements.authority[row as usize] = Authority::Physics;
        self.links
            .dyn_cmd
            .send(DynCmd::AddBody { world, row, body });
    }

    /// Such an element stops being a body (DS-130): an authored placement again — once the
    /// pointer lets it go, if it has it.
    pub(crate) fn body_dismissed(&mut self, row: Row) {
        self.links.dyn_cmd.send(DynCmd::RemoveBody { row });
        match self.cards.held.get_mut(&row) {
            Some(was) => {
                *was = Authority::Authored;
                self.cards.hold_targets.remove(&row);
                self.cards.resize_targets.retain(|&r| r != row);
            }
            None => self.shell.placements.authority[row as usize] = Authority::Authored,
        }
    }

    /// The Stage put such a body somewhere itself: Dynamics places it there, at rest.
    pub(crate) fn body_placed(&mut self, row: Row) {
        self.links.dyn_cmd.send(DynCmd::Move {
            row,
            pose: self.shell.placements.resolved[row as usize],
        });
    }

    /// The Record such a body shows changed (`Stage::set_item_record`).
    pub(crate) fn body_record(&mut self, row: Row, record: Option<u64>) {
        self.links.dyn_cmd.send(DynCmd::SetBody {
            row,
            change: lince_wire::BodyChange::Record(record),
        });
    }

    /// A graph card's collision group in Dynamics (`05al` §7, DS-50): members of one group never
    /// collide with each other. Nothing for a placement that is not a body.
    pub(crate) fn set_body_group(&mut self, row: Row, group: Option<lince_wire::GroupId>) {
        if self.is_graph_body(row) {
            self.links.dyn_cmd.send(DynCmd::SetBody {
                row,
                change: lince_wire::BodyChange::Group(group),
            });
        }
    }

    /// A drag picks up a graph card: it becomes kinematic in Dynamics and the Stage draws it at
    /// the pointer, never at the sampled pose (`05g` §2). A card held already stays held.
    pub(crate) fn hold_body(&mut self, row: Row) {
        if self.cards.held.contains_key(&row) {
            return;
        }
        let pose = self.shell.placements.resolved[row as usize];
        let was = std::mem::replace(
            &mut self.shell.placements.authority[row as usize],
            Authority::Held,
        );
        self.cards.held.insert(row, was);
        self.links.dyn_cmd.send(DynCmd::Hold { row, target: pose });
    }

    /// A held card's newest target; sent once per Stage turn.
    pub(crate) fn hold_moved(&mut self, row: Row) {
        if self.cards.held.contains_key(&row) {
            self.cards
                .hold_targets
                .insert(row, self.shell.placements.resolved[row as usize]);
        }
    }

    /// A held card's box changed size (a resize, DS-69): its collider follows at the turn's end.
    pub(crate) fn hold_resized(&mut self, row: Row) {
        if self.cards.held.contains_key(&row) && !self.cards.resize_targets.contains(&row) {
            self.cards.resize_targets.push(row);
        }
    }

    /// Sends the held cards' newest sizes and targets (the turn's end).
    pub(crate) fn flush_hold(&mut self) {
        for row in std::mem::take(&mut self.cards.resize_targets) {
            self.body_resized(row);
        }
        if self.cards.hold_targets.is_empty() {
            return;
        }
        let mut targets: Vec<(Row, Pose)> = self.cards.hold_targets.drain().collect();
        targets.sort_unstable_by_key(|t| t.0);
        for (row, target) in targets {
            self.links.dyn_cmd.send(DynCmd::Hold { row, target });
        }
    }

    /// The drag ends: the card joins the layout again with the drag's velocity (members stay
    /// pinned where they were put).
    pub(crate) fn release_body(&mut self, row: Row) {
        self.flush_hold();
        if let Some(was) = self.cards.held.remove(&row) {
            self.shell.placements.authority[row as usize] = was;
            self.links.dyn_cmd.send(DynCmd::Release { row });
        }
    }

    /// A graph card's box changed size by a gesture: its collider follows.
    pub(crate) fn body_resized(&mut self, row: Row) {
        let h = self.shell.placements.half_ext[row as usize];
        self.links.dyn_cmd.send(DynCmd::Resize {
            row,
            size: [f64::from(2.0 * h[0]), f64::from(2.0 * h[1])],
        });
    }

    /// `ShellRequest::Despawn`: the rows left the result; their cards go.
    pub fn despawn_cards(&mut self, owner: ItemId, keys: &[u64]) {
        let Some(o) = self.cards.owners.get_mut(&owner) else {
            return;
        };
        let mut gone = Vec::new();
        o.cards.retain(|c| {
            let leave = keys.contains(&c.key);
            if leave {
                gone.push(c.item);
            }
            !leave
        });
        let graph = o.graph.is_some();
        for item in gone {
            self.cards.owner_of.remove(&item);
            self.frames.forget(item);
            if let Some(row) = self.item_row(item) {
                if graph {
                    self.links.dyn_cmd.send(DynCmd::RemoveBody { row });
                }
                self.set_hidden(row, true);
                if graph {
                    self.recycle_after_body(row, item);
                } else {
                    self.recycle_later(row, item);
                }
            }
        }
        self.place_cards(owner);
    }

    /// Element `item` was removed (DS-36). A card leaves its owner: its body leaves the world and
    /// the owner's other cards close up. An owner's own Area and the Areas inside it leave the
    /// world, and its cards are returned, to be removed with it.
    pub(crate) fn cards_forget(&mut self, item: ItemId) -> Vec<ItemId> {
        self.clear_kanban_edge(item);
        self.forget_card_plane(item);
        self.cards.bound.retain(|_, i| *i != item);
        if let Some(row) = self.item_row(item)
            && self.shell.area_bodies.forget(row, item)
        {
            self.links.dyn_cmd.send(DynCmd::RemoveBody { row });
            self.cards.held.remove(&row);
            self.cards.hold_targets.remove(&row);
            self.cards.resize_targets.retain(|&r| r != row);
        }
        if let Some(owner) = self.cards.owner_of.remove(&item) {
            let graph = self
                .cards
                .owners
                .get(&owner)
                .is_some_and(|o| o.graph.is_some());
            if let Some(o) = self.cards.owners.get_mut(&owner) {
                o.cards.retain(|c| c.item != item);
            }
            if let Some(row) = self.item_row(item) {
                if graph {
                    self.links.dyn_cmd.send(DynCmd::RemoveBody { row });
                }
                self.cards.held.remove(&row);
                self.cards.hold_targets.remove(&row);
                self.cards.resize_targets.retain(|&r| r != row);
            }
            self.place_cards(owner);
        }
        let Some(mut o) = self.cards.owners.remove(&item) else {
            return Vec::new();
        };
        self.drop_strings(item, std::mem::take(&mut o.strings));
        let cards: Vec<ItemId> = o.cards.iter().map(|c| c.item).collect();
        for &c in &cards {
            self.cards.owner_of.remove(&c);
            if o.graph.is_some()
                && let Some(row) = self.item_row(c)
            {
                self.links.dyn_cmd.send(DynCmd::RemoveBody { row });
            }
        }
        if let Some(g) = o.graph {
            self.links.dyn_cmd.send(DynCmd::RemoveArea { area: g.area });
        }
        for (_, area, _) in &o.areas {
            self.links.dyn_cmd.send(DynCmd::RemoveArea { area: *area });
        }
        self.cards.batches.retain(|_, owner| *owner != item);
        if let Some(row) = self.item_row(item) {
            self.send_links(self.shell.placements.workspace[row as usize]);
            if o.areas.iter().any(|(_, _, d)| d.drawn.is_some()) {
                self.shell
                    .area_bodies
                    .mark(self.shell.placements.workspace[row as usize]);
            }
        }
        cards
    }

    /// `ShellRequest::Reorder`: new order and groups of rows already spawned.
    pub fn reorder_cards(&mut self, owner: ItemId, rows: &[(u64, u32, [u32; 2])]) {
        let Some(o) = self.cards.owners.get_mut(&owner) else {
            return;
        };
        for &(key, order, group) in rows {
            if let Some(c) = o.cards.iter_mut().find(|c| c.key == key) {
                c.card.order = order;
                c.card.group = group;
            }
        }
        self.place_cards(owner);
    }

    /// `ShellRequest::Arrange`: how the owner's cards are laid out from now on.
    pub fn arrange_cards(&mut self, owner: ItemId, arrangement: Arrangement) {
        self.area_body_leave_item(owner);
        let o = self.cards.owners.entry(owner).or_insert_with(new_owner);
        let layout = match &arrangement {
            Arrangement::Graph(l) => Some(*l),
            _ => None,
        };
        let container = match &arrangement {
            Arrangement::Container(rules) | Arrangement::Plane { rules, .. } => Some(*rules),
            _ => None,
        };
        let new_width = match &arrangement {
            Arrangement::Plane { card_width, .. } => *card_width,
            _ => None,
        };
        let old_width = match &o.arrangement {
            Arrangement::Plane { card_width, .. } => *card_width,
            _ => None,
        };
        let was_plane = matches!(o.arrangement, Arrangement::Plane { .. });
        let plane = matches!(arrangement, Arrangement::Plane { .. });
        let old_layout = if container.is_none() || was_plane != plane || old_width != new_width {
            std::mem::take(&mut o.layout_rows)
        } else {
            Vec::new()
        };
        let leaving: Vec<_> = if was_plane && !plane {
            o.cards
                .iter()
                .filter(|c| !c.member)
                .map(|c| c.item)
                .collect()
        } else {
            Vec::new()
        };
        o.arrangement = arrangement;
        let strings = if matches!(o.arrangement, Arrangement::Anchored(_)) {
            Vec::new()
        } else {
            o.anchored_targets.clear();
            std::mem::take(&mut o.strings)
        };
        let cards: Vec<ItemId> = if strings.is_empty() {
            Vec::new()
        } else {
            o.cards.iter().map(|c| c.item).collect()
        };
        self.drop_strings(owner, strings);
        for item in leaving {
            if let Some(row) = self.item_row(item) {
                let pos = self.shell.placements.resolved[row as usize].pos;
                let half = self.shell.placements.half_ext[row as usize];
                self.place_row_box(row, Pose::flat(pos[0], pos[1]), half);
                self.set_hidden(row, false);
            }
        }
        if !old_layout.is_empty() {
            self.layout_result_rows(owner, &old_layout, &[]);
        }
        if let Some(rules) = container {
            self.set_layout_rules(owner, Some(rules));
        }
        for item in cards {
            if let Some(row) = self.item_row(item) {
                self.set_hidden(row, false);
            }
        }
        match layout {
            Some(l) => self.graph_start(owner, l),
            None => self.graph_stop(owner),
        }
        self.publish_card_plane(owner);
        self.place_cards(owner);
    }

    /// A card reported its natural size: its line may grow and the cards below slide.
    pub(crate) fn card_natural_size(&mut self, item: ItemId, size: [f32; 2]) {
        self.layout_natural(item);
        let Some(&owner) = self.cards.owner_of.get(&item) else {
            return;
        };
        let graph = self
            .cards
            .owners
            .get(&owner)
            .is_some_and(|o| o.graph.is_some());
        if let Some(c) = self
            .cards
            .owners
            .get_mut(&owner)
            .and_then(|o| o.cards.iter_mut().find(|c| c.item == item))
        {
            if c.card.size == size {
                return;
            }
            c.card.size = size;
        }
        if graph {
            self.resize_item(item, size);
            if let Some(row) = self.item_row(item) {
                self.links.dyn_cmd.send(DynCmd::Resize {
                    row,
                    size: [f64::from(size[0]), f64::from(size[1])],
                });
            }
            return;
        }
        self.place_cards(owner);
    }

    /// A window Record is excluded until the actual window is known and grants capture.
    /// Restored Records default to excluded because their old surface no longer exists.
    pub fn capture_window_source(&mut self, item: ItemId, source: Option<u32>) {
        self.cards.window_sources.insert(item, source);
        self.refresh_family_capture(item);
    }
    pub(crate) fn refresh_window_views(&mut self, window: u32) {
        let views: Vec<_> = self
            .cards
            .window_sources
            .iter()
            .filter(|(_, source)| **source == Some(window))
            .map(|(&item, _)| item)
            .collect();
        for item in views {
            self.refresh_family_capture(item);
        }
    }

    /// Every owner in a card's layout must permit capture before its content can appear.
    pub(crate) fn refresh_family_capture(&mut self, root: ItemId) {
        let mut pending = vec![root];
        let mut visited = std::collections::HashSet::new();
        while let Some(item) = pending.pop() {
            if !visited.insert(item) {
                continue;
            }
            let Some(row) = self.item_row(item) else {
                continue;
            };
            let mut cursor = item;
            let mut depth = 0;
            let allowed = loop {
                let Some(r) = self.item_row(cursor) else {
                    break false;
                };
                if !self.capture_policy(r).1 {
                    break false;
                }
                if let Some(source) = self.cards.window_sources.get(&cursor) {
                    let granted = source
                        .and_then(|w| self.surfaces.windows.get(w as usize))
                        .is_some_and(|w| w.mapped && self.capture_policy(w.row).1);
                    if !granted {
                        break false;
                    }
                }
                let Some(owner) = self.cards.owner_of.get(&cursor) else {
                    break true;
                };
                depth += 1;
                if depth >= 64 {
                    break false;
                }
                cursor = *owner;
            };
            self.set_capture_allowed(row, allowed);
            if let Some(children) = self.cards.owners.get(&item) {
                pending.extend(children.cards.iter().map(|c| c.item));
            }
            pending.extend(
                self.cards
                    .bound
                    .iter()
                    .filter(|((owner, _), _)| *owner == item)
                    .map(|(_, id)| *id),
            );
        }
    }

    /// The Program binds a saved Member placement (an ordinary item it made) to `(owner, key)`
    /// before the row arrives: Spawn returns it instead of making a card.
    pub fn bind_member(&mut self, owner: ItemId, key: u64, item: ItemId) {
        self.area_body_leave_item(item);
        self.cards.owner_of.insert(item, owner);
        self.refresh_family_capture(item);
        if let Some(c) = self
            .cards
            .owners
            .get_mut(&owner)
            .and_then(|o| o.cards.iter_mut().find(|c| c.key == key))
        {
            c.item = item;
            c.member = true;
            self.cards.owner_of.insert(item, owner);
        } else {
            self.cards.bound.insert((owner, key), item);
        }
    }

    /// `owner`'s cards placed again by its arrangement (a member card made derived again, DS-84).
    pub(crate) fn cards_rearranged(&mut self, owner: ItemId) {
        self.place_cards(owner);
    }

    /// The edge set of an anchored owner's strings: apart from the owner's own (`SetEdges`).
    fn strings_key(owner: ItemId) -> u32 {
        owner | 1 << 31
    }

    /// `ShellRequest::CardAnchors` (DS-93): the points of `owner`'s anchored cards, replaced
    /// whole. A side is kept while its card keeps a point.
    pub fn set_card_anchors(&mut self, owner: ItemId, points: &[CardPoint]) {
        self.area_body_leave_item(owner);
        let o = self.cards.owners.entry(owner).or_insert_with(new_owner);
        let same_places = points.len() == o.points.len()
            && points.iter().all(|p| {
                o.points
                    .get(&p.key)
                    .is_some_and(|old| old.at == p.at && old.node == p.node)
            });
        o.points = points.iter().map(|p| (p.key, *p)).collect();
        let Owner { points, sides, .. } = o;
        sides.retain(|key, _| points.contains_key(key));
        if same_places {
            self.anchors_follow(owner);
        } else {
            self.place_cards(owner);
        }
    }

    /// Whether `row` is a card of an owner whose cards rest beside its points.
    pub(crate) fn is_anchored_card(&self, row: Row) -> bool {
        let Some(crate::shell::placements::ContentRef::Native(item)) =
            self.shell.placements.content.get(row as usize).copied()
        else {
            return false;
        };
        self.cards
            .owner_of
            .get(&item)
            .and_then(|o| self.cards.owners.get(o))
            .is_some_and(|o| matches!(o.arrangement, Arrangement::Anchored(_)))
    }

    /// The user dropped `row` (a move's end): an anchored card rests from now on on the side of
    /// its point it was dropped on, and its owner's cards take their places again. Nothing is
    /// saved and it is no member (TC42, TC46).
    pub(crate) fn card_dropped(&mut self, row: Row) {
        let Some(crate::shell::placements::ContentRef::Native(item)) =
            self.shell.placements.content.get(row as usize).copied()
        else {
            return;
        };
        let Some(&owner) = self.cards.owner_of.get(&item) else {
            return;
        };
        let Some(Arrangement::Anchored(layout)) =
            self.cards.owners.get(&owner).map(|o| o.arrangement.clone())
        else {
            return;
        };
        let (Some((tl, s)), Some(o)) = (self.owner_frame(owner), self.cards.owners.get(&owner))
        else {
            return;
        };
        let Some(key) = o.cards.iter().find(|c| c.item == item).map(|c| c.key) else {
            return;
        };
        if let Some(point) = o.points.get(&key) {
            let xf = self.nodes.composed(point.node.unwrap_or(layout.node));
            let at = xf
                .as_ref()
                .map_or(point.at, |x| crate::scene::nodes::apply(x, point.at));
            let p = self.shell.placements.resolved[row as usize].pos;
            let d = [
                ((p[0] - tl[0]) / s) as f32 - at[0],
                ((p[1] - tl[1]) / s) as f32 - at[1],
            ];
            let d = xf.as_ref().map_or(d, |x| {
                [x[0] * d[0] + x[1] * d[1], x[2] * d[0] + x[3] * d[1]]
            });
            let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
            if l > 1e-3
                && let Some(o) = self.cards.owners.get_mut(&owner)
            {
                o.sides.insert(key, [d[0] / l, d[1] / l]);
            }
        }
        self.place_cards(owner);
    }

    /// Something of `item`'s inner nodes changed: when it is an owner whose cards rest beside
    /// points of one of its nodes, they follow the node. One map lookup for any other item.
    pub(crate) fn anchors_follow(&mut self, item: ItemId) {
        if self
            .cards
            .owners
            .get(&item)
            .is_some_and(|o| matches!(o.arrangement, Arrangement::Anchored(_)))
        {
            let was = std::mem::replace(&mut self.shell.slides.riding, true);
            self.place_cards(item);
            self.shell.slides.riding = was;
        }
    }

    /// Follow a spin only if its node carries some of this owner's anchors.
    pub(crate) fn anchors_spin(&mut self, item: ItemId, slot: u32) {
        let rides_spin = |mut node| {
            while node != 0 {
                if node == slot {
                    return true;
                }
                node = self.nodes.parent_of(node).unwrap_or(0);
            }
            false
        };
        if let Some(o) = self.cards.owners.get(&item)
            && let Arrangement::Anchored(layout) = o.arrangement
            && (rides_spin(layout.node)
                || o.points.values().any(|p| p.node.is_some_and(rides_spin)))
        {
            self.anchors_follow(item);
        }
    }

    /// `item` moves under the pointer: when its cards rest beside its points, they move with it
    /// in the same turn (a few dozen cards at most). One map lookup for any other item.
    pub(crate) fn anchors_ride(&mut self, item: ItemId) {
        self.layout_ride(item);
        if self
            .cards
            .owners
            .get(&item)
            .is_some_and(|o| matches!(o.arrangement, Arrangement::Anchored(_)))
        {
            let was = std::mem::replace(&mut self.shell.slides.riding, true);
            self.place_cards(item);
            self.shell.slides.riding = was;
        }
    }

    /// The cards of an anchored owner take their places beside their points (DS-93): the points
    /// through the layout's node into the owner's space, the places by `shell::arrange::anchored`
    /// in the order of the keys, each card shown at its natural size (one with no point hidden),
    /// and each string's end moved to its point. A card the pointer holds stays under it.
    fn place_anchored(&mut self, owner: ItemId, layout: lince_wire::AnchoredLayout) {
        use crate::scene::nodes::apply;
        use crate::stage::input::Grab;
        let (Some((tl, s)), Some(owner_row)) = (self.owner_frame(owner), self.item_row(owner))
        else {
            return;
        };
        let ws = self.shell.placements.workspace[owner_row as usize];
        let xf = if layout.node == 0 {
            None
        } else {
            self.nodes.composed(layout.node)
        };
        let to_owner = |p: [f32; 2]| xf.as_ref().map_or(p, |x| apply(x, p));
        let pivot = to_owner(layout.centre);
        let k = xf
            .as_ref()
            .map_or(1.0, |x| (x[0] * x[0] + x[1] * x[1]).sqrt());
        let Some(o) = self.cards.owners.get(&owner) else {
            return;
        };
        let riding = self.shell.slides.riding;
        let mut with = Vec::new();
        let mut without: Vec<ItemId> = Vec::new();
        for card in &o.cards {
            let key = card.key;
            let Some(point) = o.points.get(&key) else {
                without.push(card.item);
                continue;
            };
            let px = point.node.map_or(xf, |slot| self.nodes.composed(slot));
            let at = px.as_ref().map_or(point.at, |x| apply(x, point.at));
            let side = o.sides.get(&key).map(|&v| {
                px.map_or(v, |x| {
                    [x[0] * v[0] + x[2] * v[1], x[1] * v[0] + x[3] * v[1]]
                })
            });
            let carried = if riding {
                o.anchored_targets.get(&key).and_then(|&(from, centre)| {
                    // The untransformed group also uses this path when it is moved as a whole.
                    (from == at || point.node.is_some())
                        .then(|| carry_anchored_target(pivot, from, at, centre))
                })
            } else {
                None
            };
            let moving = o
                .anchored_targets
                .get(&key)
                .is_none_or(|&(from, _)| from != at);
            let data = AnchoredCard {
                at,
                size: card.card.size,
                side,
                carried,
            };
            with.push((riding && moving, key, card.item, point.colour, data));
        }
        // Stationary cards keep their slots as moving neighbours pass them.
        with.sort_unstable_by_key(|&(moving, key, ..)| (moving, key));
        let list: Vec<_> = with.iter().map(|&(_, _, _, _, data)| data).collect();
        let rule = AnchoredRule {
            centre: pivot,
            radius: layout.radius * k,
            clearance: layout.clearance,
            reach: layout.reach,
            gap: layout.gap,
        };
        let centres = anchored(&rule, &list);
        if let Some(o) = self.cards.owners.get_mut(&owner) {
            o.anchored_targets = with
                .iter()
                .zip(&centres)
                .map(|(&(_, key, _, _, data), &centre)| (key, (data.at, centre)))
                .collect();
        }
        let world = |p: [f32; 2]| [tl[0] + f64::from(p[0]) * s, tl[1] + f64::from(p[1]) * s];
        for item in without {
            if let Some(row) = self.item_row(item) {
                self.set_hidden(row, true);
            }
        }
        let mut edges: Vec<crate::shell::EdgeRec> = Vec::new();
        for (n, (&(_, _, item, colour, AnchoredCard { size, at, .. }), centre)) in
            with.iter().zip(&centres).enumerate()
        {
            let Some(row) = self.item_row(item) else {
                continue;
            };
            let appears = self.shell.placements.flags[row as usize]
                & crate::shell::placements::pl_flags::HIDDEN
                != 0;
            self.set_hidden(row, false);
            let h = self.shell.placements.half_ext[row as usize];
            if (2.0 * h[0] - size[0]).abs() > 0.01 || (2.0 * h[1] - size[1]).abs() > 0.01 {
                self.resize_item(item, size);
            }
            if matches!(self.seat.grab, Grab::Move { row: r, .. } if r == row) {
                self.stop_row_slide(row);
            } else {
                let c = world(*centre);
                let now = self.shell.placements.resolved[row as usize].pos;
                if !layout.slide || appears {
                    self.stop_row_slide(row);
                    if appears || now[..2] != c {
                        self.move_item(item, c[0], c[1]);
                    }
                } else if !riding {
                    self.slide_row_to(row, c);
                } else if now[..2] != c || self.row_sliding(row) {
                    self.ride_row_to(row, c);
                }
            }
            if let Some(style) = layout.string
                && let Some(point) = self.string_row(owner, ws, n, world(at))
            {
                edges.push(crate::shell::EdgeRec {
                    a: point,
                    b: row,
                    style,
                    colour,
                    flags: 0,
                });
            }
        }
        let used = edges.len();
        let spare: Vec<Row> = self.cards.owners.get(&owner).map_or(Vec::new(), |o| {
            o.strings.iter().skip(used).copied().collect()
        });
        let had = self
            .shell
            .workspaces
            .get(ws as usize)
            .and_then(|w| {
                w.edge_sets
                    .iter()
                    .find(|(k, _)| *k == Some(Self::strings_key(owner)))
            })
            .map_or(0, |(_, e)| e.len());
        for row in spare {
            self.set_hidden(row, true);
        }
        self.shell
            .set_edge_set(ws, Some(Self::strings_key(owner)), edges);
        if had != used {
            self.damage_workspace(ws);
        }
    }

    /// The row of `owner`'s `n`-th string end, at world point `p`: one of its string rows, made
    /// when there is none yet (no size, no content: it draws nothing and is never hit).
    fn string_row(&mut self, owner: ItemId, ws: u8, n: usize, p: [f64; 2]) -> Option<Row> {
        let have = self.cards.owners.get(&owner)?.strings.get(n).copied();
        let row = match have {
            Some(row) => {
                self.set_hidden(row, false);
                let at = self.shell.placements.resolved[row as usize].pos;
                if at[0] != p[0] || at[1] != p[1] {
                    super::compose::damage_edges_in(
                        &self.shell,
                        &mut self.outputs,
                        row,
                        self.edge_width,
                    );
                    self.move_row(row, p[0], p[1]);
                    super::compose::damage_edges_in(
                        &self.shell,
                        &mut self.outputs,
                        row,
                        self.edge_width,
                    );
                }
                row
            }
            None => {
                let row = self.shell.add_placement(
                    ws,
                    Pose::flat(p[0], p[1]),
                    [0.0, 0.0, 0.0],
                    0,
                    Authority::Authored,
                )?;
                self.tables
                    .roots
                    .write(row, self.shell.placements.root(row));
                self.cards.owners.get_mut(&owner)?.strings.push(row);
                row
            }
        };
        Some(row)
    }

    /// An owner stops being anchored, or goes: its strings go, and their rows go back.
    fn drop_strings(&mut self, owner: ItemId, rows: Vec<Row>) {
        let Some(&first) = rows.first() else {
            return;
        };
        let ws = self.shell.placements.workspace[first as usize];
        self.shell
            .set_edge_set(ws, Some(Self::strings_key(owner)), Vec::new());
        self.damage_workspace(ws);
        for row in rows {
            self.shell.free_row(row);
            self.tables
                .roots
                .write(row, self.shell.placements.root(row));
        }
    }

    pub(crate) fn is_layout_result(&self, owner: ItemId, item: ItemId) -> bool {
        self.cards.owner_of.get(&item) == Some(&owner)
            && self.cards.owners.get(&owner).is_some_and(|o| {
                matches!(
                    o.arrangement,
                    Arrangement::Container(_) | Arrangement::Plane { .. }
                ) && o.layout_rows.contains(&item)
            })
    }

    /// A card leaving a scrolled column is picked up at its visible pose.
    /// While held, neither reflow nor a scroll can take the pointer's placement.
    pub(crate) fn lift_result_rows(&mut self, row: Row) {
        let mut owners = std::collections::BTreeSet::new();
        let mut reserved = None;
        let rows = std::iter::once(row)
            .chain(self.seat.moving.iter().map(|r| r.0))
            .chain(self.seat.resizing.iter().map(|r| r.0));
        for row in rows {
            let Some(crate::shell::placements::ContentRef::Native(item)) =
                self.shell.placements.content.get(row as usize).copied()
            else {
                continue;
            };
            let Some(&owner) = self.cards.owner_of.get(&item) else {
                continue;
            };
            if !self.cards.owners.get(&owner).is_some_and(|o| {
                matches!(
                    o.arrangement,
                    Arrangement::Container(_) | Arrangement::Plane { .. }
                )
            }) {
                continue;
            }
            if let Some(offset) = self.layout_result_offset(owner, item) {
                if self.holds_kanban_layout(item) {
                    reserved = Some(item);
                    continue;
                }
                self.cards.lifted_layout_rows.insert(item, (owner, offset));
                owners.insert(owner);
            }
        }
        for owner in owners {
            self.place_cards(owner);
        }
        if let Some(item) = reserved {
            self.layout_clips(item);
        }
    }

    pub(crate) fn drop_result_rows(&mut self) {
        let rows = std::mem::take(&mut self.cards.lifted_layout_rows);
        let owners: std::collections::BTreeSet<_> =
            rows.values().map(|(owner, _)| *owner).collect();
        for owner in owners {
            self.place_cards(owner);
            self.restore_free_result_offsets(owner, &rows);
        }
    }

    fn place_cards(&mut self, owner: ItemId) {
        let Some(owner_row) = self.item_row(owner) else {
            return;
        };
        let Some(o) = self.cards.owners.get(&owner) else {
            return;
        };
        if matches!(
            o.arrangement,
            Arrangement::Container(_) | Arrangement::Plane { .. }
        ) {
            if self.layout_reflowing() {
                return;
            }
            let mut order: Vec<_> = o
                .cards
                .iter()
                .filter(|c| !c.member && !self.cards.lifted_layout_rows.contains_key(&c.item))
                .map(|c| (c.card.order, c.key, c.item))
                .collect();
            order.sort_unstable();
            let rows: Vec<_> = order.into_iter().map(|(_, _, item)| item).collect();
            if rows != o.layout_rows {
                let o = self
                    .cards
                    .owners
                    .get_mut(&owner)
                    .expect("the owner of these rows");
                let previous = std::mem::replace(&mut o.layout_rows, rows.clone());
                self.layout_result_rows(owner, &previous, &rows);
            }
            return;
        }
        if let Arrangement::Anchored(layout) = o.arrangement {
            self.place_anchored(owner, layout);
            return;
        }
        let mut parts: Vec<(Option<AreaId>, [f32; 2], Vec<&CardRec>)> = Vec::new();
        for c in o.cards.iter().filter(|c| !c.member) {
            let (key, origin) = match c
                .area
                .and_then(|a| o.areas.iter().find(|(_, id, _)| *id == a))
            {
                Some((_, id, def)) => (Some(*id), [def.rect[0], def.rect[1]]),
                None => (None, [0.0, 0.0]),
            };
            match parts.iter_mut().find(|(k, ..)| *k == key) {
                Some((_, _, cards)) => cards.push(c),
                None => parts.push((key, origin, vec![c])),
            }
        }
        let mut targets: Vec<(ItemId, [f32; 2], [f32; 2])> = Vec::new();
        for (_, origin, cards) in &parts {
            let slots = arrange(
                &o.arrangement,
                &cards.iter().map(|c| c.card).collect::<Vec<Card>>(),
            );
            for (c, slot) in cards.iter().zip(slots) {
                if let Some(slot) = slot {
                    targets.push((
                        c.item,
                        [origin[0] + slot.centre[0], origin[1] + slot.centre[1]],
                        slot.size,
                    ));
                }
            }
        }
        let pl = &self.shell.placements;
        let p = pl.resolved[owner_row as usize];
        let h = pl.half_ext[owner_row as usize];
        let s = p.scale as f64;
        let tl = [p.pos[0] - h[0] as f64 * s, p.pos[1] - h[1] as f64 * s];
        for (item, centre, size) in targets {
            if self.holds_kanban_plane(item) {
                continue;
            }
            let Some(row) = self.item_row(item) else {
                continue;
            };
            let cur = self.shell.placements.half_ext[row as usize];
            if (cur[0] * 2.0 - size[0]).abs() > 0.01 || (cur[1] * 2.0 - size[1]).abs() > 0.01 {
                self.resize_item(item, size);
            }
            self.move_item(
                item,
                tl[0] + centre[0] as f64 * s,
                tl[1] + centre[1] as f64 * s,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::{NullStageConfig, spawn_null};

    #[test]
    fn graph_results_arriving_after_the_editor_stay_under_it_across_batches() {
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, snapshots) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            let mut add = |half| {
                s.add_item(ws, Pose::flat(0.0, 0.0), half, 0, Authority::Authored)
                    .unwrap()
            };
            let owner = add([600.0, 600.0, 0.0]);
            let editor = add([360.0, 340.0, 0.0]);
            s.arrange_cards(owner, Arrangement::Graph(GraphLayout::default()));
            let row = |key: u64| SpawnRow {
                key,
                record: key,
                order: key as u32,
                group: [lince_wire::NO_GROUP; 2],
                size: [320.0, 64.0],
                title: "result".into(),
                colour: 0,
            };
            let mut snapshots = Vec::new();
            // The second response includes an existing key alongside two new ones.
            for (batch, n) in [(1, 1), (2, 3)] {
                let rows: Vec<_> = (1..=n).map(row).collect();
                s.spawn_cards(owner, batch, &rows, &SpawnMode::AfterPhysics { ticks: 0 });
                let mut expected = vec![owner];
                expected.extend((1..=n).map(|key| s.cards.card(owner, key).unwrap()));
                expected.push(editor);
                let expected: Vec<_> = expected.iter().map(|&it| s.item_row(it).unwrap()).collect();
                let ranks: Vec<_> = expected
                    .iter()
                    .map(|&r| s.shell.placements.z_rank[r as usize])
                    .collect();
                snapshots.push((
                    expected,
                    s.shell.workspaces[ws as usize].z_list.clone(),
                    ranks,
                ));
            }
            snapshots
        })
        .unwrap();
        stage.stop().unwrap();
        for (expected, actual, ranks) in snapshots {
            assert_eq!(actual, expected);
            assert_eq!(ranks, (0..expected.len() as u32).collect::<Vec<_>>());
        }
    }
}
