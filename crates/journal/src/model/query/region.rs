//! A bounded scan of the authorized spatial projection for planning work.
//! Ordinary query pages include exact totals. This scan never computes totals
//! up front and only a completed scan establishes absence.
use super::{
    Bounds, Captured, Cell, Fields, Occurrence, Principal, Refused, Server, Work, cell_of,
};
use std::ops::Bound::{Excluded, Unbounded};
use std::sync::Arc;

/// A process-local cache discriminator. Never encoded into receipts or requests.
/// Cloning a Server creates an independent projection history.
#[derive(Clone, Default, Debug)]
pub struct ProjectionIdentity(Arc<()>);

impl PartialEq for ProjectionIdentity {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ProjectionIdentity {}

#[derive(Clone, Debug)]
pub struct RegionCursor {
    identity: ProjectionIdentity,
    principal: Principal,
    epoch: u64,
    revision: u64,
    region: Bounds,
    cell: Cell,
    after: Option<Occurrence>,
}

#[derive(Clone, Debug)]
pub struct RegionPage {
    pub read: Captured,
    pub work: Work,
    pub next: Option<RegionCursor>,
    pub revision: u64,
}

impl RegionCursor {
    fn advance(&mut self, low: Cell, high: Cell) -> bool {
        self.after = None;
        for i in 0..3 {
            if self.cell[i] < high[i] {
                self.cell[i] += 1;
                return true;
            }
            self.cell[i] = low[i];
        }
        false
    }
}

impl Server {
    pub fn projection_identity(&self, principal: &str) -> Option<ProjectionIdentity> {
        self.projections
            .get(principal)
            .map(|_| self.identity.clone())
    }

    pub fn serves_document(&self, principal: &str, document: &super::Document) -> bool {
        self.projections
            .get(principal)
            .is_some_and(|p| p.document == document.id && p.root == document.root)
    }

    /// Exact work the normal nearest-neighbours query will do. A wide selection
    /// may force the grid to fall back to a linear scan. Refuse that cost before
    /// allocating keys or computing distances in a bounded planning interval.
    pub fn near_work(&self, principal: &str, bounds: &Bounds) -> Result<Work, Refused> {
        let p = self.projections.get(principal).ok_or(Refused::NoGrant)?;
        if !p.grant.fields.has(Fields::POSE) {
            return Err(Refused::Field(Fields::POSE));
        }
        if !bounds.valid() {
            return Err(Refused::Unbounded);
        }
        p.grid.bounded_work(bounds).ok_or(Refused::Unbounded)
    }

    /// Caller-local invalidation stamp. Includes visible insertions into an
    /// empty region, never edits hidden from this principal.
    pub fn projection_revision(&self, principal: &str) -> Option<(u64, u64)> {
        self.projections
            .get(principal)
            .map(|p| (p.epoch, p.visible_revision))
    }

    /// One slice of up to 256 cells and 4096 candidates. Unlike the ordinary
    /// query cursor, the frontier is invalid across projection changes.
    pub fn region_slice(
        &self,
        principal: &str,
        region: Bounds,
        resume: Option<RegionCursor>,
    ) -> Result<RegionPage, Refused> {
        let p = self.projections.get(principal).ok_or(Refused::NoGrant)?;
        if !p.grant.fields.has(Fields::POSE) {
            return Err(Refused::Field(Fields::POSE));
        }
        if !region.valid() || p.visible_revision == u64::MAX {
            return Err(Refused::Unbounded);
        }
        let low = cell_of(region.min, p.grid.edge());
        let high = cell_of(region.max, p.grid.edge());
        let mut cursor = resume.unwrap_or_else(|| RegionCursor {
            identity: self.identity.clone(),
            principal: Principal::from(principal),
            epoch: p.epoch,
            revision: p.visible_revision,
            region,
            cell: low,
            after: None,
        });
        if &*cursor.principal != principal || cursor.region != region {
            return Err(Refused::Unbounded);
        }
        if cursor.identity != self.identity
            || cursor.epoch != p.epoch
            || cursor.revision != p.visible_revision
        {
            return Err(Refused::Stale {
                made: cursor.epoch,
                now: p.epoch,
            });
        }
        let mut work = Work::default();
        let mut members = Vec::new();
        let next = 'scan: loop {
            if work.cells == 256 || work.candidates == 4096 {
                break Some(cursor);
            }
            work.cells += 1;
            if let Some(keys) = p.grid.occupants(cursor.cell) {
                let start = cursor.after.take().map_or(Unbounded, Excluded);
                for key in keys.range((start, Unbounded)) {
                    if work.candidates == 4096 {
                        break 'scan Some(cursor);
                    }
                    work.candidates += 1;
                    cursor.after = Some(key.clone());
                    let entry = &p.entries[key];
                    if region.contains(entry.point) {
                        members.push((key.clone(), entry.item.revision()));
                    }
                }
            }
            if !cursor.advance(low, high) {
                break None;
            }
        };
        Ok(RegionPage {
            read: Captured {
                epoch: p.epoch,
                members,
            },
            work,
            next,
            revision: p.visible_revision,
        })
    }
}
