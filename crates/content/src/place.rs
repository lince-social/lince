use crate::world::{Builder, World};
pub use lince_wire::cards::OrbitPage;
use lince_wire::dynamics::{AreaId, AreaRules, CrossingReview, WorldId};
use lince_wire::{DynCmd, ItemId, ShellRequest};

pub use lince_wire::{
    AnchoredLayout, AreaDef, Arrangement, CardPoint, NO_GROUP, SpawnMode, SpawnRow,
};

pub const PICK_RECORD: &str = "pick-record";

pub fn pick_record(w: &mut World, area: ItemId, record: crate::bus::RecordId) {
    use crate::reactive::RtExt;
    let name = w.rt.event_name(PICK_RECORD);
    w.emit(w.rt.root(), name, std::rc::Rc::new((area, record)));
}

#[derive(Default)]
pub struct Owned {
    pub items: rustc_hash::FxHashMap<u64, ItemId>,
    pub(crate) waiting: rustc_hash::FxHashMap<u32, Vec<SpawnRow>>,
    pub builder: Option<Builder>,
    pub areas: rustc_hash::FxHashMap<u32, (WorldId, AreaId)>,
    next_batch: u32,
    rules_sent: rustc_hash::FxHashMap<u32, Option<AreaRules>>,
}

impl World {
    pub fn set_card_summary(&mut self, item: ItemId, title: std::sync::Arc<str>, colour: u32) {
        self.shell.push(ShellRequest::SetSummary {
            item,
            title,
            colour,
        });
    }

    pub fn spawn(&mut self, owner: ItemId, rows: Vec<SpawnRow>, mode: SpawnMode, builder: Builder) {
        if rows.is_empty() {
            return;
        }
        let batch = self.register_spawn(owner, &rows, builder);
        self.shell.push(ShellRequest::Spawn {
            owner,
            batch,
            rows,
            mode,
        });
    }

    fn register_spawn(&mut self, owner: ItemId, rows: &[SpawnRow], builder: Builder) -> u32 {
        let o = self.placed.entry(owner).or_default();
        o.builder = Some(builder);
        o.next_batch += 1;
        o.waiting.insert(o.next_batch, rows.to_vec());
        o.next_batch
    }

    pub fn orbit_page(&mut self, owner: ItemId, mut page: OrbitPage, builder: Builder) {
        self.forget_cards(owner, &page.leave);
        let batch = self.register_spawn(owner, &page.enter, builder);
        for (_, _, colour) in &mut page.links {
            *colour = self.theme_of(owner).colour(*colour);
        }
        self.shell.push(ShellRequest::OrbitPage {
            owner,
            batch,
            page: Box::new(page),
        });
    }

    fn forget_cards(&mut self, owner: ItemId, keys: &[u64]) {
        if keys.is_empty() {
            return;
        }
        let mut items = Vec::new();
        if let Some(o) = self.placed.get_mut(&owner) {
            if !o.waiting.is_empty() {
                let gone: rustc_hash::FxHashSet<_> = keys.iter().copied().collect();
                for rows in o.waiting.values_mut() {
                    rows.retain(|r| !gone.contains(&r.key));
                }
            }
            for k in keys {
                if let Some(i) = o.items.remove(k) {
                    items.push(i);
                }
            }
        }
        for i in items {
            self.release_item(i);
            self.items.remove(&i);
            self.items_gen += 1;
        }
        if let Some(sig) = self.placed_sig {
            crate::reactive::RtExt::notify(self, sig);
        }
    }

    pub fn despawn(&mut self, owner: ItemId, keys: Vec<u64>) {
        if !keys.is_empty() {
            self.forget_cards(owner, &keys);
            self.shell.push(ShellRequest::Despawn { owner, keys });
        }
    }

    pub fn reorder(&mut self, owner: ItemId, rows: Vec<(u64, u32, [u32; 2])>) {
        if !rows.is_empty() {
            self.shell.push(ShellRequest::Reorder { owner, rows });
        }
    }

    pub fn arrange(&mut self, owner: ItemId, arrangement: Arrangement) {
        self.shell
            .push(ShellRequest::Arrange { owner, arrangement });
    }

    pub fn card_anchors(&mut self, owner: ItemId, points: Vec<CardPoint>) {
        self.shell.push(ShellRequest::CardAnchors { owner, points });
    }

    pub fn kanban_area(
        &mut self,
        owner: ItemId,
        area: AreaDef,
        exclude_right_edge: bool,
        oriented: bool,
    ) {
        self.shell.push(ShellRequest::KanbanArea {
            owner,
            area: Box::new(area),
            exclude_right_edge,
            oriented,
        });
    }

    pub fn areas(&mut self, owner: ItemId, areas: Vec<AreaDef>) {
        self.shell.push(ShellRequest::Areas { owner, areas });
    }

    pub fn hole(&mut self, item: ItemId, workspace: Option<u8>, part: [f32; 4]) {
        self.shell.push(ShellRequest::Hole {
            item,
            workspace,
            part,
        });
    }

    pub fn item_record(&mut self, item: ItemId, record: Option<u64>) {
        self.shell.push(ShellRequest::ItemRecord { item, record });
    }

    pub fn item_of_row(&self, owner: ItemId, key: u64) -> Option<ItemId> {
        self.placed
            .get(&owner)
            .and_then(|o| o.items.get(&key).copied())
    }

    pub fn area_rules(&self, owner: ItemId, key: u32) -> Option<&AreaRules> {
        self.placed.get(&owner)?.rules_sent.get(&key)?.as_ref()
    }

    pub fn set_area_rules(&mut self, owner: ItemId, key: u32, rules: Option<AreaRules>) -> bool {
        let Some(o) = self.placed.get_mut(&owner) else {
            return false;
        };
        let Some(&(world, area)) = o.areas.get(&key) else {
            return false;
        };
        if o.rules_sent.get(&key) == Some(&rules) {
            return true;
        }
        o.rules_sent.insert(key, rules.clone());
        self.dyn_out.push(DynCmd::SetRules {
            world,
            area,
            rules: rules.map(Box::new),
        });
        true
    }

    pub fn spawned(&mut self, owner: ItemId, batch: u32, items: Vec<(u64, ItemId)>) {
        if let Some(s) = self.placed_sig {
            crate::reactive::RtExt::notify(self, s);
        }
        {
            {
                let Some(o) = self.placed.get_mut(&owner) else {
                    return;
                };
                let rows = o.waiting.remove(&batch).unwrap_or_default();
                let Some(builder) = o.builder.clone() else {
                    return;
                };
                let received: rustc_hash::FxHashMap<_, _> = items.into_iter().collect();
                for r in &rows {
                    if let Some(&item) = received.get(&r.key) {
                        o.items.insert(r.key, item);
                    }
                }
                for r in rows {
                    let Some(&item) = received.get(&r.key) else {
                        continue;
                    };
                    self.add_item(item, &r.title, builder.clone());
                    if let Some(it) = self.items.get_mut(&item) {
                        it.record = Some(r.record);
                        it.owner = Some(owner);
                    }
                }
            }
        }
    }

    pub(crate) fn card_plane_gone(&mut self, item: ItemId, area: AreaId) {
        let Some(o) = self.placed.get_mut(&item) else {
            return;
        };
        if o.areas.get(&0).is_some_and(|a| a.1 == area) {
            o.areas.remove(&0);
            o.rules_sent.remove(&0);
            if let Some(s) = self.placed_sig {
                crate::reactive::RtExt::notify(self, s);
            }
        }
    }

    pub fn area_of(&mut self, item: ItemId, key: u32, world: WorldId, area: AreaId) {
        let o = self.placed.entry(item).or_default();
        if o.areas.insert(key, (world, area)) != Some((world, area)) {
            o.rules_sent.remove(&key);
        }
        if let Some(s) = self.placed_sig {
            crate::reactive::RtExt::notify(self, s);
        }
    }
}

struct PlanarGate {
    world: WorldId,
    press: u64,
    record: u64,
    board: ItemId,
    valid: Box<dyn Fn(&World) -> bool>,
    deciding: bool,
}

#[derive(Default)]
struct PendingPlanarDrop(std::cell::RefCell<Option<PlanarGate>>);

impl World {
    pub fn submit_planar_drop(
        &mut self,
        world: WorldId,
        board: ItemId,
        drop: lince_wire::dynamics::PlanarDrop,
        valid: impl Fn(&World) -> bool + 'static,
    ) {
        let pending = self.ext::<PendingPlanarDrop>().unwrap_or_else(|| {
            let pending = std::rc::Rc::new(PendingPlanarDrop::default());
            self.set_ext(pending.clone());
            pending
        });
        *pending.0.borrow_mut() = Some(PlanarGate {
            world,
            board,
            press: drop.press,
            record: drop.record,
            valid: Box::new(valid),
            deciding: false,
        });
        self.dyn_out.push(DynCmd::PlanarDrop {
            world,
            drop: Box::new(drop),
        });
    }

    pub fn cancel_planar_drop(&mut self, board: ItemId) {
        if let Some(pending) = self.ext::<PendingPlanarDrop>() {
            let mut gate = pending.0.borrow_mut();
            if gate.as_ref().is_some_and(|g| g.board == board) {
                gate.take();
            }
        }
    }

    pub fn set_crossing_scope(&mut self, temporary: fn(&World) -> bool) {
        self.set_ext(std::rc::Rc::new(CrossingScope {
            temporary,
            approval: Default::default(),
        }));
    }

    pub fn allow_temporary_crossing(&self) {
        if let Some(scope) = self.ext::<CrossingScope>()
            && !self.gated()
            && (scope.temporary)(self)
        {
            scope
                .approval
                .set(Some((self.crossing_epoch(), std::time::Instant::now())));
        }
    }

    fn crossing_access(&self) -> Access {
        if self.gated() {
            return Access::Denied;
        }
        if let Some(scope) = self.ext::<CrossingScope>()
            && (scope.temporary)(self)
        {
            return match scope.approval.take() {
                Some((epoch, time))
                    if epoch == self.crossing_epoch()
                        && time.elapsed() < std::time::Duration::from_secs(30) =>
                {
                    Access::Temporary(time)
                }
                _ => Access::Denied,
            };
        }
        Access::Persistent
    }

    pub fn invalidate_crossings(&mut self) {
        if let Some(reviews) = self.ext::<ReviewedDrops>() {
            for (_, permit) in reviews.0.borrow_mut().drain(..) {
                if let Some(review) = permit.review {
                    review.revoke();
                }
            }
        }
        self.set_ext(std::rc::Rc::new(CrossingEpoch(
            self.crossing_epoch().wrapping_add(1),
        )));
    }

    fn crossing_epoch(&self) -> u64 {
        self.ext::<CrossingEpoch>().map_or(0, |epoch| epoch.0)
    }

    pub(crate) fn crossing_permit(
        &self,
        world: WorldId,
        row: u32,
        change: &lince_wire::Change,
    ) -> PlanarPermit {
        let mut rules = Vec::new();
        for &(area, edge) in &change.fired {
            let matched = self.placed.iter().find_map(|(&owner, owned)| {
                let (&key, _) = owned.areas.iter().find(|(_, id)| **id == (world, area))?;
                let rule = owned.rules_sent.get(&key)?.as_ref()?;
                if !rule.enabled
                    || rule
                        .filter
                        .as_ref()
                        .is_some_and(|f| !f.contains(change.record))
                {
                    return None;
                }
                match edge {
                    lince_wire::dynamics::Edge::Enter => rule.entry.as_ref()?,
                    lince_wire::dynamics::Edge::Exit => rule.leaving.as_ref()?,
                };
                Some((owner, key, area, rule.clone()))
            });
            if let Some(found) = matched {
                rules.push(found);
            } else {
                rules.clear();
                break;
            }
        }
        PlanarPermit {
            world,
            row: Some(row),
            press: 0,
            record: change.record,
            poster: self.poster(),
            epoch: self.crossing_epoch(),
            access: self.crossing_access(),
            crossing: Some(rules),
            review: None,
        }
    }

    pub fn reserve_crossing(
        &mut self,
        world: WorldId,
        row: u32,
        change: lince_wire::Change,
        review: CrossingReview,
    ) -> Option<bool> {
        let field = self.schema.id("quantity")?;
        if self.gated()
            || !review.valid()
            || change.fired.is_empty()
            || self.store.has_overlay(change.record, field)
        {
            return None;
        }
        let mut permit = self.crossing_permit(world, row, &change);
        let persistent = permit.persistent().ok()?;
        self.confirm_planar_write(&permit, 0, false)?;
        permit.review = Some(review);
        let pending = self.ext::<ReviewedDrops>().unwrap_or_else(|| {
            let pending = std::rc::Rc::new(ReviewedDrops::default());
            self.set_ext(pending.clone());
            pending
        });
        let mut all = pending.0.borrow_mut();
        all.retain(|(_, old)| old.review.as_ref().is_some_and(CrossingReview::valid));
        if all.len() >= 64 || all.iter().any(|(_, old)| old.record == permit.record) {
            return None;
        }
        all.push((change, permit));
        Some(persistent)
    }

    pub(crate) fn take_crossing(
        &self,
        review: &CrossingReview,
    ) -> Option<(lince_wire::Change, PlanarPermit)> {
        let pending = self.ext::<ReviewedDrops>()?;
        let mut all = pending.0.borrow_mut();
        let at = all
            .iter()
            .position(|(_, p)| p.review.as_ref() == Some(review))?;
        Some(all.swap_remove(at))
    }

    pub(crate) fn reviewed_write(
        &self,
        world: WorldId,
        row: u32,
        change: &lince_wire::Change,
        review: &CrossingReview,
    ) -> Option<PlanarPermit> {
        let (approved, permit) = self.take_crossing(review)?;
        if !review.valid()
            || review.digest().is_none()
            || world != permit.world
            || permit.row != Some(row)
            || &approved != change
        {
            return None;
        }
        self.confirm_planar_write(&permit, 0, false)?;
        Some(permit)
    }

    pub(crate) fn begin_planar_write(
        &self,
        world: WorldId,
        press: u64,
        record: u64,
    ) -> Option<(ItemId, PlanarPermit)> {
        let pending = self.ext::<PendingPlanarDrop>()?;
        let mut pending = pending.0.borrow_mut();
        let gate = pending.as_mut()?;
        if (gate.world, gate.press, gate.record) != (world, press, record)
            || gate.deciding
            || self.store.has_overlay(record, self.schema.id("quantity")?)
            || !(gate.valid)(self)
        {
            return None;
        }
        gate.deciding = true;
        Some((
            gate.board,
            PlanarPermit {
                world,
                row: None,
                press,
                record,
                poster: self.poster(),
                epoch: self.crossing_epoch(),
                access: self.crossing_access(),
                crossing: None,
                review: None,
            },
        ))
    }

    fn confirm_planar_write(
        &self,
        permit: &PlanarPermit,
        mutation: crate::bus::MutationId,
        consume: bool,
    ) -> Option<()> {
        if self.gated()
            || permit.epoch != self.crossing_epoch()
            || permit.review.as_ref().is_some_and(|review| !review.valid())
        {
            return None;
        }
        let temporary = self
            .ext::<CrossingScope>()
            .is_some_and(|scope| (scope.temporary)(self));
        match permit.access {
            Access::Persistent if !temporary => (),
            Access::Temporary(at)
                if temporary && at.elapsed() < std::time::Duration::from_secs(30) => {}
            _ => return None,
        }
        if let Some(rules) = &permit.crossing {
            let field = self.schema.id("quantity")?;
            return (!rules.is_empty()
                && !self.store.has_other_overlay(permit.record, field, mutation)
                && rules.iter().all(|(owner, key, area, rule)| {
                    self.placed.get(owner).and_then(|o| o.areas.get(key))
                        == Some(&(permit.world, *area))
                        && self.area_rules(*owner, *key) == Some(rule)
                }))
            .then_some(());
        }
        let pending = self.ext::<PendingPlanarDrop>()?;
        let mut pending = pending.0.borrow_mut();
        let gate = pending.as_ref()?;
        if (gate.world, gate.press, gate.record) != (permit.world, permit.press, permit.record)
            || !gate.deciding
        {
            return None;
        }
        let field = self.schema.id("quantity")?;
        let valid =
            !self.store.has_other_overlay(permit.record, field, mutation) && (gate.valid)(self);
        if consume {
            pending.take();
        }
        valid.then_some(())
    }
}

struct CrossingScope {
    temporary: fn(&World) -> bool,
    approval: std::cell::Cell<Option<(u64, std::time::Instant)>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Access {
    Denied,
    Temporary(std::time::Instant),
    Persistent,
}

#[derive(Default)]
struct ReviewedDrops(std::cell::RefCell<Vec<(lince_wire::Change, PlanarPermit)>>);

struct CrossingEpoch(u64);
type CrossingRules = Vec<(ItemId, u32, AreaId, AreaRules)>;

#[derive(Clone, Debug)]
pub struct PlanarPermit {
    review: Option<CrossingReview>,
    row: Option<u32>,
    access: Access,
    epoch: u64,
    crossing: Option<CrossingRules>,
    world: WorldId,
    press: u64,
    record: u64,
    poster: crate::jobs::Poster,
}

impl PartialEq for PlanarPermit {
    fn eq(&self, other: &Self) -> bool {
        self.review == other.review
            && self.row == other.row
            && self.access == other.access
            && self.epoch == other.epoch
            && self.crossing == other.crossing
            && (self.world, self.press, self.record) == (other.world, other.press, other.record)
    }
}

impl PlanarPermit {
    pub fn persistent(&self) -> Result<bool, &'static str> {
        match self.access {
            Access::Persistent => Ok(true),
            Access::Temporary(_) => Ok(false),
            Access::Denied => {
                Err("Unlock the workspace and approve the next Record change before crossing.")
            }
        }
    }

    pub fn is_board(&self) -> bool {
        self.crossing.is_none()
    }

    pub fn review(&self) -> Option<&CrossingReview> {
        self.review.as_ref()
    }

    pub fn crossing_row(&self) -> Option<(u32, u64)> {
        self.row.map(|row| (row, self.record))
    }

    pub fn confirm(
        &self,
        mutation: crate::bus::MutationId,
        consume: bool,
        done: impl FnOnce(bool) + Send + 'static,
    ) {
        let permit = self.clone();
        self.poster
            .post(move |w| done(w.confirm_planar_write(&permit, mutation, consume).is_some()));
    }
}
