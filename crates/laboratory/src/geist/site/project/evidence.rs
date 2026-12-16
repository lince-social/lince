//! A compact projection of one authorized, immutable site generation. The
//! host authenticates the branch head on every page. No geometry, weights,
//! raw captures or unpublished reservations leave as a side effect of paging.
use super::{Component, Digest, Origin, Outcome, Reply, Terrain, digest, fingerprint};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
mod related;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Projection {
    /// A field-limited region contains only fully enclosed proxies. It
    /// exposes neither original identifiers nor relations across the edge.
    Region {
        bounds_m:[[f64;3];2],
        names:bool,
        centres:bool,
        extents:bool,
    },
    Parts { parent: Option<u64>, bounds_m: Option<[[f64; 3]; 2]> },
    Nearby { point_m: [f64;3], radius_m: f64, nearest: usize },
    Watershed { outlet: usize },
    Balances,
    Family { lot: u64 },
    Installation,
    Observations { camera: String },
    /// Reconstruct historical stock at a settled second. Holds are available
    /// only for a current reading and never inferred from a past posting.
    Stock { component: Component, at_s: Option<u64> },
    Terrain { from: [usize; 2], until: [usize; 2] },
    Construction { step: u64, at_s: Option<u64> },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteQuery {
    pub task: String,
    pub projection: Projection,
    pub limit: usize,
    pub bytes: usize,
    pub token_limit: usize,
    pub reply_tokens: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteCursor {
    position: usize,
    slices: u16,
    seal: Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum EvidenceRow {
    Region {
        alias: Digest,
        #[serde(skip_serializing_if="Option::is_none")]
        name: Option<String>,
        #[serde(skip_serializing_if="Option::is_none")]
        centre_m: Option<[f64;3]>,
        #[serde(skip_serializing_if="Option::is_none")]
        extent_m: Option<[f64;3]>,
    },
    Part {
        id: u64, revision: u64, name: String, parent: Option<u64>, origin: Origin,
        centre_m: [f64; 3], extent_m: [f64; 3], stock: Option<super::StockRef>,
    },
    Subject {
        id: u64, capture: Digest, last_seen: Digest, visible: bool, promoted: bool,
        centre_m: [f64; 3], extent_m: [f64; 3], sigma_m: f64, class: String,
        fidelity: super::Fidelity,
    },
    Lot {
        id: u64, location: u64, holder: u64, position_mm: [i64; 2], grams: u64,
        uncertainty_g: u64, standing: bool, reserved_g: Option<u64>, available_g: Option<u64>,
    },
    Near { id: u64, revision: u64, name: String, distance_m: f64, nearest_m: [f64;3] },
    Balance { component: Component, grams: super::Balance },
    FamilyLot {
        lot: u64, name: String, opening: u64, current: Option<u64>, part: Option<(u64,u64)>,
        timber_subject: Option<u64>, captured: Option<Digest>, protected: bool,
        selected: bool, origin: bool, destination: bool,
    },
    Flow {
        transaction: u64, posted_s: Option<u64>, receipt: Option<Digest>,
        source: Option<u64>, destination: Option<u64>, component: Component, grams: u64,
    },
    Watershed { outlet: usize, terrain: Digest, area_m2: f64, assumptions: String },
    Receiver { cell: usize, drains_to: Option<usize> },
    Assessment {
        name: String, survey: Digest, terrain_changed: bool, capture_changed: bool,
        changed_members: usize, added_parts: usize, support: Option<crate::geist::site::Support>,
    },
    Changed { part: u64, revision: Option<u64> },
    Assumption { note: String },
    Cell {
        cell: [usize; 2], elevation_m: f64, protected: bool, drainage: bool,
    },
    Work {
        id: u64, label: String, prerequisites: Vec<u64>, tool: String, trips: u64,
        from_s: u64, until_s: u64, transaction: Option<u64>, completed: bool,
    },
}

#[derive(Serialize)]
pub struct SitePage {
    pub head: Digest,
    pub revision: u64,
    pub epoch: u64,
    pub query: Digest,
    pub covered: usize,
    pub rows: Vec<EvidenceRow>,
    pub inspected: usize,
    pub index_rows: usize,
    pub index_bytes: usize,
    pub cache_hit: bool,
    pub complete: bool,
    pub limited_by: Option<&'static str>,
    pub next: Option<SiteCursor>,
}

enum Rows {
    Items(Vec<EvidenceRow>),
    Terrain(Terrain, [usize; 2], [usize; 2]),
}

pub struct SiteIndex {
    principal: Digest,
    head: Digest,
    query: Digest,
    revision: u64,
    epoch: u64,
    created: Instant,
    secret: Digest,
    rows: Rows,
    bytes: usize,
    built: usize,
}

impl SiteIndex {
    pub fn bytes(&self) -> usize { self.bytes }
    pub fn expired(&self) -> bool { self.created.elapsed() >= Duration::from_secs(300) }

    pub fn new(
        principal: Digest, head: Digest, reply: &Reply, query: &SiteQuery,
        stop: impl Fn() -> bool,
    ) -> Result<Self, String> {
        query.capacity()?;
        if principal == [0; 32] || head == [0; 32] {
            return Err("Unavailable site".into());
        }
        let world = &reply.world;
        let mut built = 0usize;
        let mut items = Vec::new();
        let mut bytes = 4096;
        let mut terrain = None;
        let mut visit = |row: EvidenceRow| -> Result<(), String> {
            if stop() {
                return Err("Site projection cancelled".into());
            }
            bytes += 512 + fingerprint(&row, 32_768)?.1 as usize;
            if bytes > 32 << 20 {
                return Err("Narrow the site selection to fit the index budget".into());
            }
            items.push(row);
            Ok(())
        };
        match &query.projection {
            Projection::Region{bounds_m,names,centres,extents}=>{
                for part in world.parts.values() {
                    if stop(){return Err("Site projection cancelled".into());}
                    let own=part.bounds();
                    if !(0..3).all(|i| own[0][i]>=bounds_m[0][i] && own[1][i]<=bounds_m[1][i]) {
                        continue;
                    }
                    built+=1;
                    visit(EvidenceRow::Region {
                        alias:digest(&("region/v1",principal,part.id))?,
                        name:names.then(||part.name.clone()),
                        centre_m:centres.then_some(part.centre_m),
                        extent_m:extents.then_some(part.extent_m),
                    })?;
                }
            }
            Projection::Nearby { point_m, radius_m, nearest } => {
                built=related::nearby(world,*point_m,*radius_m,*nearest,&mut visit)?;
            }
            Projection::Watershed { outlet } => {
                built=related::watershed(world,*outlet,&mut visit,&stop)?;
            }
            Projection::Balances => {
                let ledger = world.ledger.as_ref().ok_or("Unavailable stock")?;
                built = ledger.opening().len() + ledger.postings().len() + ledger.pending().count();
                for (component,grams) in ledger.balances()? {
                    visit(EvidenceRow::Balance {component,grams})?;
                }
            }
            Projection::Family { lot } => {
                built=related::family(world,*lot,&mut visit,&stop)?;
            }
            Projection::Installation => {
                built=related::installation(world,&mut visit)?;
            }
            Projection::Parts { parent, bounds_m } => {
                if bounds_m.is_some_and(|bounds| (0..3).any(|axis| {
                    !bounds[0][axis].is_finite() || !bounds[1][axis].is_finite()
                        || bounds[0][axis] >= bounds[1][axis]
                })) {
                    return Err("Invalid local search box".into());
                }
                for p in world.parts.values() {
                    built += 1;
                    if parent.is_some_and(|id| p.parent != Some(id))
                        || bounds_m.is_some_and(|b| !p.intersects(b))
                    {
                        continue;
                    }
                    visit(EvidenceRow::Part {
                        id: p.id, revision: p.revision, name: p.name.clone(),
                        parent: p.parent, origin: p.origin.clone(), centre_m: p.centre_m,
                        extent_m: p.extent_m, stock: p.stock,
                    })?;
                }
            }
            Projection::Observations { camera } => {
                let layer = world.observations.get(camera).ok_or("Unavailable observation")?;
                for (&id, track) in &layer.tracks {
                    built += 1;
                    visit(EvidenceRow::Subject {
                        id, capture: layer.pin.digest, last_seen: track.last_seen,
                        visible: track.visible, promoted: track.promoted,
                        centre_m: track.at_m, extent_m: track.extent_m,
                        sigma_m: track.sigma_m, class: track.name.clone(), fidelity: track.fidelity,
                    })?;
                }
            }
            Projection::Stock { component, at_s } => {
                let ledger = world.ledger.as_ref().ok_or("Unavailable stock")?;
                let mut holds = std::collections::BTreeMap::<u64, u64>::new();
                if at_s.is_none() {
                    for portion in ledger.pending().flat_map(|c| &c.inputs) {
                        if portion.component == *component {
                            let h = holds.entry(portion.lot).or_default();
                            *h = h.checked_add(portion.grams).ok_or("Reservation overflow")?;
                        }
                    }
                }
                let mut record = |lot: &crate::geist::site::stock::Lot| -> Result<(), String> {
                    built += 1;
                    if let Some(&grams) = lot.grams.get(component) {
                        let place = ledger.location(lot.at).ok_or("Unavailable location")?;
                        let held = holds.get(&lot.id).copied().unwrap_or_default();
                        let standing = world.standing(lot.id);
                        let free = grams.checked_sub(held).ok_or("Overdrawn hold")?;
                        visit(EvidenceRow::Lot {
                            id: lot.id, location: lot.at, holder: place.custodian,
                            position_mm: place.east_north_mm, grams,
                            uncertainty_g: ledger.portion_uncertainty_g(lot,grams)?,
                            standing, reserved_g: at_s.is_none().then_some(held),
                            available_g: at_s.is_none().then_some(if standing {0} else {free}),
                        })?;
                    }
                    Ok(())
                };
                if let Some(t) = at_s {
                    if *t > ledger.time_s() {
                        return Err("Choose a time at or before the last settled inventory".into());
                    }
                    for lot in ledger.stock_at(*t)?.values() {
                        record(lot)?;
                    }
                } else {
                    for lot in ledger.stock() {
                        record(lot)?;
                    }
                }
            }
            Projection::Terrain { from, until } => {
                let t = world.terrain.as_ref().ok_or("Unavailable surface")?;
                if (0..2).any(|i| from[i] >= until[i] || until[i] > t.size[i]) {
                    return Err("Choose a nonempty window inside the measured grid".into());
                }
                built = t.heights_m.len();
                bytes += built * 8 + (t.protected.len() + t.drainage.len()) * 64;
                if bytes > 32 << 20 {
                    return Err("Terrain exceeds the site index budget".into());
                }
                terrain = Some(Rows::Terrain(t.clone(), *from, *until));
            }
            Projection::Construction { step, at_s } => {
                let (steps,end) = if *step == 0 {
                    let installed = world.construction.as_ref().ok_or("No retained construction")?;
                    (&installed.schedule,installed.duration_s)
                } else {
                    let work = reply.receipts.iter().find_map(|r| match &r.outcome {
                        Outcome::Construction(c) if r.step == *step => c.selected.as_deref(),
                        _ => None,
                    }).ok_or("Select a construction receipt or choose 0 for the saved schedule")?;
                    (&work.steps,work.duration_s)
                };
                let time = at_s.unwrap_or(end);
                if time>end { return Err("Choose a second inside the construction schedule".into()); }
                for s in steps {
                    built += 1;
                    if s.from_s <= time {
                        visit(EvidenceRow::Work {
                            id: s.id, label: s.label.clone(), prerequisites: s.after.clone(),
                            tool: s.tool.clone(), trips: s.trips, from_s: s.from_s, until_s: s.until_s,
                            transaction: s.transaction, completed: s.until_s <= time,
                        })?;
                    }
                }
            }
        }
        let mut secret = [0u8; 32];
        if rustix::rand::getrandom(&mut secret, rustix::rand::GetRandomFlags::NONBLOCK)
            .map_err(|e| e.to_string())? != secret.len()
        {
            return Err("Could not reserve a private cursor".into());
        }
        Ok(Self {
            principal, head, query: digest(query)?, revision: world.revision, epoch: world.grant_epoch,
            created: Instant::now(), secret, rows: terrain.unwrap_or(Rows::Items(items)), bytes, built,
        })
    }

    fn cursor(&self, position: usize, slices: u16) -> SiteCursor {
        let mut h = blake3::Hasher::new_keyed(&self.secret);
        h.update(&self.principal);
        h.update(&self.head);
        h.update(&self.query);
        h.update(&(position as u64).to_le_bytes());
        h.update(&slices.to_le_bytes());
        SiteCursor { position, slices, seal: *h.finalize().as_bytes() }
    }

    pub fn page(
        &self, principal: Digest, head: Digest, query: &SiteQuery,
        cursor: Option<SiteCursor>, cache_hit: bool,
    ) -> Result<SitePage, String> {
        let cap = query.capacity()?;
        if self.expired() || self.head != head || self.principal != principal || self.query != digest(query)? {
            return Err("Unavailable or expired site projection".into());
        }
        let (mut index, slices) = if let Some(c) = cursor {
            if c.slices >= 256 || c.seal != self.cursor(c.position, c.slices).seal {
                return Err("Expired site continuation".into());
            }
            (c.position, c.slices + 1)
        } else { (0, 1) };
        let mut rows = vec![];
        let mut size = 0;
        let mut inspected = 0;
        let (length, slice) = match &self.rows {
            Rows::Items(items) => (items.len(), 4096),
            Rows::Terrain(_, a, b) => ((b[0] - a[0]) * (b[1] - a[1]), 256),
        };
        let mut limited_by = None;
        while index < length {
            if rows.len() == query.limit || inspected >= slice {
                limited_by = Some("item budget");
                break;
            }
            inspected += 1;
            let row = match &self.rows {
                Rows::Items(items) => items[index].clone(),
                Rows::Terrain(t, a, b) => {
                    let width = b[0] - a[0];
                    let cell = [a[0] + index % width, a[1] + index / width];
                    let i = t.index(cell);
                    EvidenceRow::Cell { cell, elevation_m: t.heights_m[i],
                        protected: t.protected.contains(&i), drainage: t.drainage.contains(&i) }
                }
            };
            size += fingerprint(&row, 32768)?.1 as usize + 1;
            if size > cap {
                if rows.is_empty() {
                    return Err("A site row does not fit the selected context budget".into());
                }
                limited_by = Some("byte or token budget");
                break;
            }
            rows.push(row);
            index += 1;
        }
        let complete = index == length;
        if !complete && slices == 256 {
            limited_by = Some("slice limit");
        }
        let mut page = SitePage {
            head, revision: self.revision, epoch: self.epoch, query: self.query,
            covered: index, rows, inspected, index_rows: self.built, index_bytes: self.bytes, cache_hit,
            complete, limited_by,
            next: (!complete && slices < 256).then(|| self.cursor(index, slices)),
        };
        // Include the actual envelope. The cursor may appear when dropping a
        // final row and its encoded size depends on the authentication bytes.
        while let Some(excess)= (fingerprint(&page,65536)?.1 as usize)
            .checked_sub(cap).filter(|n|*n>0)
        {
            let mut removed=0;
            while removed<excess {
                if page.rows.len()<=1 {
                    return Err("A site row does not fit the selected context budget".into());
                }
                let row=page.rows.pop().ok_or("Missing site row")?;
                removed+=fingerprint(&row,32768)?.1 as usize+1;
                page.covered-=1;
            }
            page.complete=false;
            page.limited_by=Some(if slices==256 {"slice limit"}else{"byte or token budget"});
            page.next=(slices<256).then(||self.cursor(page.covered,slices));
        }
        Ok(page)
    }
}

impl SiteQuery {
    pub fn validate_region(&self)->Result<(),String>{
        if !matches!(&self.projection,Projection::Region{..}) {
            return Err("Choose an explicit field-limited region".into());
        }
        self.capacity().map(|_|())
    }

    fn capacity(&self) -> Result<usize, String> {
        if let Projection::Region{bounds_m,names,centres,extents}=&self.projection
            && (!(*names || *centres || *extents) || (0..3).any(|i|
                !bounds_m[0][i].is_finite() || !bounds_m[1][i].is_finite()
                    || bounds_m[0][i]>=bounds_m[1][i]))
        {
            return Err("Choose a nonempty local region and at least one visible field".into());
        }
        // A conservative byte-token upper bound is available even if the
        // host has no tokenizer. Leave space for the caller's requested reply.
        let cap = self.bytes.min(self.token_limit.saturating_sub(self.reply_tokens));
        if !(1..=256).contains(&self.limit) || !(1024..=32768).contains(&self.bytes)
            || self.task.trim().is_empty() || self.task.len() > 4096 || cap < 1024
        {
            return Err("Choose a task and a bounded site context with reply space".into());
        }
        Ok(cap)
    }
}
