//! Host-only projection and request construction. A short reply is insufficient
//! by itself. Region search also bounds the work behind the reply.
use super::Digest;
use lince_journal::Storage;
use lince_journal::model::{
    Chunks, Desk, ModelStore, Revision,
    context::{CAP, Continuation, MAX_SELECTION, MIN_CAP, NEAR, Request, Served, Session},
    delegation::{Done, Operation, Reading},
    query::{Bounds, Captured, ProjectionIdentity, RegionCursor, Server},
};
use lince_scene::doc::{Document, Occurrence};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug)]
pub struct Region {
    pub read: Captured,
    pub complete: bool,
    pub cells: u64,
    pub candidates: u64,
    pub slices: u16,
    pub revision: u64,
    pub limit: Option<&'static str>,
    principal: String,
    identity: ProjectionIdentity,
    bounds: Bounds,
    cursor: Option<RegionCursor>,
}

impl Region {
    pub fn current(&self, server: &Server, principal: &str) -> bool {
        self.principal == principal
            && server.projection_identity(principal).as_ref() == Some(&self.identity)
            && server.projection_revision(principal) == Some((self.read.epoch, self.revision))
    }

    pub fn resume(&mut self, server: &Server, slices: u16) -> Result<(), String> {
        if !self.current(server, &self.principal) {
            self.cursor = None;
            self.read.members.clear();
            self.complete = false;
            return Err("unavailable".into());
        }
        if slices == 0 || slices > 256 || self.slices.saturating_add(slices) > 256 {
            return Err("region slice budget exceeded".into());
        }
        for _ in 0..slices {
            if self.complete || self.read.members.len() > 65_536 - 4096 {
                break;
            }
            let page = server
                .region_slice(&self.principal, self.bounds, self.cursor.take())
                .map_err(|_| "unavailable")?;
            self.slices += 1;
            self.cells += page.work.cells;
            self.candidates += page.work.candidates;
            self.read.members.extend(page.read.members);
            self.cursor = page.next;
            self.complete = self.cursor.is_none();
        }
        self.limit = if self.complete {
            self.read.members.sort_by(|a, b| a.0.cmp(&b.0));
            None
        } else if self.read.members.len() > 65_536 - 4096 {
            Some("selection capacity")
        } else {
            Some("work slices")
        };
        Ok(())
    }

    /// Derived results count only authorized rows, carry an exact read set and
    /// require complete coverage to certify a nearest match or an empty result.
    pub fn nearest(
        &self,
        server: &Server,
        to: [f64; 3],
    ) -> Result<Option<(Occurrence, f64)>, String> {
        if !self.complete
            || !self.current(server, &self.principal)
            || !to.iter().all(|v| v.is_finite())
        {
            return Err("incomplete or unavailable region".into());
        }
        let mut nearest: Option<(Occurrence, f64)> = None;
        for (key, _) in &self.read.members {
            let p = server
                .item(&self.principal, key)
                .map_err(|_| "unavailable")?
                .and_then(|item| item.placed.as_ref())
                .ok_or("unavailable")?;
            let d = (p.at[0] - to[0])
                .hypot(p.at[1] - to[1])
                .hypot(p.at[2] - to[2]);
            if nearest.as_ref().is_none_or(|(_, v)| *v > d) {
                nearest = Some((key.clone(), d));
            }
        }
        Ok(nearest)
    }
}

pub fn region(
    server: &Server,
    principal: &str,
    bounds: Bounds,
    slices: u16,
) -> Result<Region, String> {
    let (epoch, revision) = server.projection_revision(principal).ok_or("unavailable")?;
    let mut result = Region {
        read: Captured {
            epoch,
            members: Vec::new(),
        },
        complete: false,
        cells: 0,
        candidates: 0,
        revision,
        slices: 0,
        principal: principal.into(),
        identity: server.projection_identity(principal).ok_or("unavailable")?,
        bounds,
        cursor: None,
        limit: None,
    };
    result.resume(server, slices)?;
    Ok(result)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Relation {
    Support,
    Upstream,
    Feeder,
    Composition,
    Transformation,
}

/// Edges must come from the owner's projection under this same authorized
/// scope. A missing dependency can be represented only by None.
pub struct Dependencies {
    principal: String,
    stamp: (u64, u64),
    identity: ProjectionIdentity,
    relation: Relation,
    frontier: VecDeque<Occurrence>,
    seen: BTreeSet<Occurrence>,
    edges: usize,
    unknown: bool,
    slices: u16,
    frontier_bytes: usize,
    read: Captured,
}

impl Dependencies {
    pub fn start(
        server: &Server,
        principal: &str,
        root: Occurrence,
        relation: Relation,
    ) -> Result<Self, String> {
        let stamp = server.projection_revision(principal).ok_or("unavailable")?;
        if server
            .item(principal, &root)
            .map_err(|_| "unavailable")?
            .is_none()
        {
            return Err("unavailable".into());
        }
        Ok(Self {
            principal: principal.into(),
            stamp,
            identity: server.projection_identity(principal).ok_or("unavailable")?,
            relation,
            frontier_bytes: 16 * (1 + root.path.len()),
            slices: 0,
            frontier: VecDeque::from([root.clone()]),
            seen: BTreeSet::from([root]),
            edges: 0,
            unknown: false,
            read: Captured {
                epoch: stamp.0,
                members: Vec::new(),
            },
        })
    }

    /// Expand up to 256 authorized edges. Keep the edge offset on the current
    /// subject so a very large fan-out cannot monopolize a planning interval.
    pub fn advance(
        &mut self,
        server: &Server,
        mut adjacent: impl FnMut(&Occurrence, Relation, usize) -> Option<Option<Occurrence>>,
    ) -> Result<bool, String> {
        if server.projection_revision(&self.principal) != Some(self.stamp)
            || server.projection_identity(&self.principal).as_ref() != Some(&self.identity)
        {
            self.frontier.clear();
            self.read.members.clear();
            self.unknown = true;
            return Err("unavailable".into());
        }
        if self.slices >= 256 {
            self.unknown = true;
            return Err("dependency slice budget exhausted".into());
        }
        self.slices += 1;
        for _ in 0..256 {
            let Some(key) = self.frontier.front() else {
                break;
            };
            if self.edges == 0 {
                let member = server
                    .item(&self.principal, key)
                    .map_err(|_| "unavailable")?
                    .ok_or("unavailable")?;
                self.read.members.push((key.clone(), member.revision()));
            }
            let Some(dependency) = adjacent(key, self.relation, self.edges) else {
                self.frontier.pop_front();
                self.edges = 0;
                continue;
            };
            self.edges += 1;
            let Some(next) = dependency else {
                self.unknown = true;
                continue;
            };
            if server
                .item(&self.principal, &next)
                .map_err(|_| "unavailable")?
                .is_none()
            {
                self.unknown = true;
                continue;
            }
            if self.seen.insert(next.clone()) {
                self.frontier_bytes = self
                    .frontier_bytes
                    .saturating_add(16 * (1 + next.path.len()));
                if self.seen.len() > 4096 || self.frontier_bytes > (1 << 20) {
                    self.unknown = true;
                    return Err("frontier budget exhausted".into());
                }
                self.frontier.push_back(next);
            }
        }
        Ok(self.frontier.is_empty())
    }

    pub fn finish(self, server: &Server) -> Result<Captured, String> {
        if self.unknown
            || !self.frontier.is_empty()
            || server.projection_revision(&self.principal) != Some(self.stamp)
            || server.projection_identity(&self.principal).as_ref() != Some(&self.identity)
        {
            return Err("dependency coverage unresolved".into());
        }
        Ok(self.read)
    }
}

#[derive(Clone, Copy)]
pub struct Question<'a> {
    pub task: Digest,
    /// Mandatory goals, invariant clauses, balance, receipts and operation schemas.
    pub objectives: &'a str,
    pub tools: &'a [u8],
    pub images: &'a [u8],
    pub cap: usize,
    pub token_limit: usize,
    pub reply_tokens: usize,
}

impl Question<'_> {
    fn prefix(&self) -> Result<Vec<u8>, String> {
        if !(MIN_CAP..=CAP).contains(&self.cap)
            || self.objectives.is_empty()
            || self.reply_tokens > self.token_limit
        {
            return Err("invalid mandatory request or reply budget".into());
        }
        let mut bytes = b"GEIST\x01".to_vec();
        bytes.extend(self.task);
        for part in [self.objectives.as_bytes(), self.tools, self.images] {
            if bytes.len().saturating_add(part.len()).saturating_add(4) > self.cap {
                return Err("mandatory context exceeds the byte budget".into());
            }
            bytes.extend((part.len() as u32).to_le_bytes());
            bytes.extend(part);
        }
        if bytes.len().saturating_add(MIN_CAP) > self.cap {
            return Err("mandatory context leaves insufficient room for a page".into());
        }
        Ok(bytes)
    }
}

pub struct Page {
    pub encoded: Vec<u8>,
    pub tokens: usize,
    pub total: u64,
    pub omitted: u64,
    pub revision: Digest,
    pub next: Option<Continuation>,
    /// Finest positive separation of two delivered selected coordinates
    /// along a local axis, converted to metres. This is neither an estimate
    /// of object dimensions nor the resolution of omitted geometry.
    pub smallest_axis_gap_m: Option<f64>,
    task: Digest,
    principal: String,
    stamp: (u64, u64),
    identity: ProjectionIdentity,
    request: Option<String>,
    selection: Option<Digest>,
    source: Option<Revision>,
    header: Digest,
    wire: Digest,
}

fn smallest_axis_gap(served: &Served) -> Option<f64> {
    let (members, frame) = match served {
        Served::Whole(context) => (&context.members, context.frame.as_ref()?),
        Served::Delta(delta) => (&delta.changed, delta.frame.as_ref()?),
    };
    let mut coordinates = Vec::with_capacity(members.len());
    let mut best = f64::INFINITY;
    for axis in 0..3 {
        coordinates.clear();
        coordinates.extend(members.iter().filter_map(|m| m.placed.map(|p| p.at[axis])));
        coordinates.sort_unstable_by(f64::total_cmp);
        for pair in coordinates.windows(2) {
            if pair[1] > pair[0] {
                best = best.min((pair[1] - pair[0]) * frame.scale);
            }
        }
    }
    (best.is_finite() && best > 0.).then_some(best)
}

// Bind retries to the exact ordered request without retaining another copy
// of every selected slot and its path in the host's pending queue.
fn selection_key(selection: &[Occurrence]) -> Result<Digest, String> {
    if selection.len() > MAX_SELECTION {
        return Err("selection capacity".into());
    }
    let mut hash = blake3::Hasher::new();
    for key in selection {
        if key.path.len() > lince_scene::doc::MAX_DEPTH {
            return Err("selection depth".into());
        }
        hash.update(&key.placement.pid().0.to_le_bytes());
        hash.update(&(key.path.len() as u64).to_le_bytes());
        for slot in &key.path {
            hash.update(&slot.pid().0.to_le_bytes());
        }
    }
    Ok(*hash.finalize().as_bytes())
}

impl Page {
    pub fn current(&self, server: &Server, principal: &str, task: Digest) -> bool {
        self.principal == principal
            && server.projection_identity(principal).as_ref() == Some(&self.identity)
            && self.task == task
            && self.encoded.len() <= CAP
            && self.wire == crate::geist::digest(&self.encoded)
            && server.projection_revision(principal) == Some(self.stamp)
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Stats {
    pub pages: u64,
    pub bytes: u64,
    pub tokens: u64,
    pub candidates: u64,
    pub cells: u64,
    pub continuations: u64,
    pub cache_hits: u64,
    pub nearby_cells: u64,
    pub nearby_candidates: u64,
}

pub struct Host {
    principal: String,
    session: Session,
    task: Option<Digest>,
    epoch: Option<u64>,
    identity: Option<ProjectionIdentity>,
    scope: Option<String>,
    regions: BTreeMap<[u64; 6], Region>,
    pub stats: Stats,
}

impl Host {
    pub fn new(principal: &str) -> Self {
        Self {
            principal: principal.into(),
            session: Session::new(principal),
            task: None,
            epoch: None,
            identity: None,
            scope: None,
            regions: BTreeMap::new(),
            stats: Stats::default(),
        }
    }

    fn refresh(
        &mut self,
        server: &Server,
        task: Digest,
        scope: Option<&str>,
    ) -> Result<(), String> {
        let epoch = server.epoch(&self.principal);
        let identity = server.projection_identity(&self.principal);
        if epoch.is_none()
            || epoch != self.epoch
            || identity != self.identity
            || self.task != Some(task)
            || self.scope.as_deref() != scope
        {
            self.regions.clear();
            self.session = Session::new(&self.principal);
            self.epoch = epoch;
            self.identity = identity;
            self.task = Some(task);
            self.scope = scope.map(str::to_owned);
        }
        epoch.map(|_| ()).ok_or_else(|| "unavailable".into())
    }

    pub fn lookup(
        &mut self,
        server: &Server,
        task: Digest,
        bounds: Bounds,
        slices: u16,
    ) -> Result<&Region, String> {
        self.refresh(server, task, None)?;
        let [a, b, c] = bounds.min.map(f64::to_bits);
        let [d, e, f] = bounds.max.map(f64::to_bits);
        let key = [a, b, c, d, e, f];
        if let Some(cached) = self.regions.get_mut(&key)
            && cached.current(server, &self.principal)
        {
            if cached.complete {
                self.stats.cache_hits += 1;
            } else {
                let (cells, candidates) = (cached.cells, cached.candidates);
                cached.resume(server, slices)?;
                self.stats.continuations += 1;
                self.stats.cells += cached.cells - cells;
                self.stats.candidates += cached.candidates - candidates;
            }
        } else {
            let r = region(server, &self.principal, bounds, slices)?;
            self.stats.cells += r.cells;
            self.stats.candidates += r.candidates;
            if self.regions.len() >= 8 {
                self.regions.clear();
            }
            self.regions.insert(key, r);
        }
        Ok(&self.regions[&key])
    }

    fn preflight(
        &mut self,
        server: &Server,
        doc: &Document,
        selection: &[Occurrence],
        allowed: impl Fn(&Occurrence) -> bool,
    ) -> Result<(), String> {
        if !server.serves_document(&self.principal, doc) {
            return Err("unavailable".into());
        }
        if selection.len() > MAX_SELECTION {
            return Err("selection capacity".into());
        }
        let mut extent: Option<Bounds> = None;
        for key in selection.iter().filter(|key| allowed(key)) {
            if let Some(p) = server
                .item(&self.principal, key)
                .map_err(|_| "unavailable")?
                .and_then(|i| i.placed)
            {
                extent
                    .get_or_insert_with(|| Bounds::around(p.at))
                    .grow(p.at);
            }
        }
        if let Some(extent) = extent {
            let nearby = Bounds {
                min: extent.min.map(|v| v - NEAR),
                max: extent.max.map(|v| v + NEAR),
            };
            let work = server
                .near_work(&self.principal, &nearby)
                .map_err(|_| "nearby context exceeds a work slice, narrow the selection")?;
            self.stats.nearby_cells += work.cells;
            self.stats.nearby_candidates += work.candidates;
        }
        Ok(())
    }

    fn finish(
        &mut self,
        server: &Server,
        question: Question<'_>,
        served: Served,
        count: impl FnOnce(&[u8]) -> Option<usize>,
        request: Option<String>,
    ) -> Result<Page, String> {
        let mut encoded = question.prefix()?;
        let header = crate::geist::digest(&encoded);
        encoded.extend(served.encode());
        let tokens = count(&encoded);
        if encoded.len() > question.cap
            || tokens
                .and_then(|n| n.checked_add(question.reply_tokens))
                .is_none_or(|n| n > question.token_limit)
        {
            // No alias first introduced by a refused message may appear alone later.
            self.session = Session::new(&self.principal);
            return Err("final encoding exceeds the byte or token budget".into());
        }
        let tokens = tokens.ok_or("tokenizer unavailable")?;
        let stamp = server
            .projection_revision(&self.principal)
            .ok_or("unavailable")?;
        self.stats.pages += 1;
        self.stats.bytes += encoded.len() as u64;
        self.stats.tokens = self.stats.tokens.saturating_add(tokens as u64);
        let next = match &served {
            Served::Whole(c) => c.next.clone(),
            Served::Delta(_) => None,
        };
        Ok(Page {
            total: served.total(),
            omitted: served.omitted().members,
            revision: served.revision(),
            smallest_axis_gap_m: smallest_axis_gap(&served),
            next,
            task: question.task,
            stamp,
            identity: server
                .projection_identity(&self.principal)
                .ok_or("unavailable")?,
            source: None,
            header,
            wire: crate::geist::digest(&encoded),
            encoded,
            tokens,
            request,
            selection: None,
            principal: self.principal.clone(),
        })
    }

    pub fn page(
        &mut self,
        server: &Server,
        doc: &Document,
        selection: &[Occurrence],
        question: Question<'_>,
        count: impl FnOnce(&[u8]) -> Option<usize>,
    ) -> Result<Page, String> {
        self.refresh(server, question.task, None)?;
        self.preflight(server, doc, selection, |_| true)?;
        let cap = question.cap - question.prefix()?.len();
        let since = self.session.latest();
        let served = self
            .session
            .serve(
                server,
                doc,
                &Request {
                    selection,
                    outside: 0,
                    cap,
                    since,
                },
            )
            .map_err(|e| e.to_string())?;
        self.finish(server, question, served, count, None)
    }

    pub fn resume(
        &mut self,
        server: &Server,
        doc: &Document,
        page: &Page,
        question: Question<'_>,
        count: impl FnOnce(&[u8]) -> Option<usize>,
    ) -> Result<Page, String> {
        if !page.current(server, &self.principal, question.task)
            || !server.serves_document(&self.principal, doc)
            || self.epoch != Some(page.stamp.0)
            || self.task != Some(question.task)
            || self.scope.is_some()
            || page.header != crate::geist::digest(&question.prefix()?)
            || page.request.is_some()
        {
            return Err("unavailable".into());
        }
        let next = page.next.as_ref().ok_or("last context page")?;
        let served = self
            .session
            .resume(server, doc, next)
            .map_err(|e| e.to_string())?;
        self.finish(server, question, Served::Whole(served), count, None)
    }

    /// Use the Desk's own scope filtering on this path. Provider replies remain
    /// host-side proposals. No offer or document is sent outside the envelope.
    pub fn queue<S: Storage, C: Chunks>(
        &mut self,
        desk: &mut Desk,
        store: &ModelStore<S, C>,
        server: &Server,
        delegation: &str,
        selection: &[Occurrence],
        question: Question<'_>,
        count: impl FnOnce(&[u8]) -> Option<usize>,
    ) -> Result<Page, String> {
        self.refresh(server, question.task, Some(delegation))?;
        let selection_id = selection_key(selection)?;
        let d = desk
            .delegation(delegation)
            .filter(|d| !d.revoked && &*d.delegator == self.principal.as_str())
            .ok_or("unavailable")?;
        self.preflight(server, store.document(), selection, |o| {
            d.covers(store.document(), o.placement)
        })?;
        let cap = question.cap - question.prefix()?.len();
        let reading = Reading {
            server,
            session: &mut self.session,
            selection,
            cap,
        };
        let ask = desk
            .queue(store, delegation, question.objectives, Some(reading))
            .map_err(|e| e.to_string())?;
        let request = ask.request.to_string();
        let page = ask
            .context
            .ok_or_else(|| "missing scoped context".to_string())
            .and_then(|served| self.finish(server, question, served, count, Some(request.clone())));
        if page.is_err() {
            let _ = desk.cancel(&request);
        }
        page.map(|mut page| {
            // Ask.source is the revision at *delegation*. This exact request
            // may be the second or later operation under that grant.
            page.source = Some(store.revision());
            page.selection = Some(selection_id);
            page
        })
    }

    /// Replace a lost Fiote conversation while the journal owner is still
    /// running. Retire the old request before generating fresh aliases and
    /// current evidence. The existing delegation and its remaining edit
    /// budget stay with the Desk. A changed grant needs a new request.
    pub fn restart<S: Storage, C: Chunks>(
        &mut self,
        desk: &mut Desk,
        store: &ModelStore<S, C>,
        server: &Server,
        previous: &Page,
        selection: &[Occurrence],
        question: Question<'_>,
        count: impl FnOnce(&[u8]) -> Option<usize>,
    ) -> Result<Page, String> {
        let request = previous.request.as_deref().ok_or("unavailable")?;
        if previous.principal != self.principal
            || previous.task != question.task
            || previous.header != crate::geist::digest(&question.prefix()?)
            || previous.selection != Some(selection_key(selection)?)
        {
            return Err("unavailable".into());
        }
        let delegation = desk
            .pending()
            .iter()
            .find(|ask| {
                &*ask.request == request
                    && &*ask.delegator == self.principal.as_str()
                    && ask
                        .context
                        .as_ref()
                        .is_some_and(|c| c.revision() == previous.revision)
            })
            .ok_or("unavailable")?
            .delegation
            .clone();
        desk.cancel(request).map_err(|e| e.to_string())?;
        self.session = Session::new(&self.principal);
        if server.projection_identity(&self.principal).as_ref() != Some(&previous.identity)
            || server.epoch(&self.principal) != Some(previous.stamp.0)
        {
            return Err("unavailable".into());
        }
        self.queue(desk, store, server, &delegation, selection, question, count)
    }

    pub fn answer<S: Storage, C: Chunks>(
        &self,
        desk: &mut Desk,
        store: &mut ModelStore<S, C>,
        server: &mut Server,
        page: &Page,
        task: Digest,
        action: &Operation,
    ) -> Result<Done, String> {
        let request = page.request.as_deref().ok_or("not a delegated page")?;
        if self.principal != page.principal || page.task != task {
            return Err("unavailable".into());
        }
        if !page.current(server, &self.principal, task)
            || self.task != Some(task)
            || page.source != Some(store.revision())
            || !server.serves_document(&self.principal, store.document())
            || !desk.pending().iter().any(|a| {
                &*a.request == request
                    && &*a.delegator == self.principal.as_str()
                    && self.scope.as_deref() == Some(&*a.delegation)
                    && a.context
                        .as_ref()
                        .is_some_and(|c| c.revision() == page.revision)
            })
        {
            let _ = desk.cancel(request);
            return Err("unavailable".into());
        }
        let done = desk
            .answer(store, request, action)
            .map_err(|e| e.to_string())?;
        server.note(store.document(), &done.ops);
        Ok(done)
    }
}

/// An authorized host read of a document. Only the encoded page belongs in a
/// provider request. Keep exact member revisions and projection identity local.
pub struct SceneCapture {
    pub page: Page,
    pub read: Captured,
    pub slices: u16,
    pub cells: u64,
    pub candidates: u64,
    revision: Digest,
}

impl SceneCapture {
    /// A live model read is bound to the exact journal root it came from.
    /// A private document alone cannot answer this stronger question.
    pub fn current_for<S: Storage, C: Chunks>(
        &self,
        store: &ModelStore<S, C>,
        server: &Server,
        principal: &str,
        task: Digest,
    ) -> bool {
        self.page.source == Some(store.revision())
            && server.serves_document(principal, store.document())
            && self.current(server, principal, task)
    }

    /// Delivered centres are points in the document root frame, in metres.
    /// They say nothing about the subjects' extent or unobserved surfaces.
    pub fn centres<S: Storage, C: Chunks>(
        &self,
        store: &ModelStore<S, C>,
        server: &Server,
        principal: &str,
        task: Digest,
    ) -> Result<Vec<(Occurrence, [f64; 3])>, String> {
        if !self.current_for(store, server, principal, task) {
            return Err("unavailable".into());
        }
        self.read
            .members
            .iter()
            .map(|(key, revision)| {
                let item = server
                    .item(principal, key)
                    .map_err(|_| "unavailable")?
                    .filter(|i| i.revision() == *revision)
                    .ok_or("unavailable")?;
                Ok((key.clone(), item.placed.ok_or("unavailable")?.at))
            })
            .collect()
    }

    pub fn current(&self, server: &Server, principal: &str, task: Digest) -> bool {
        self.page.current(server, principal, task) && self.revision == self.read.revision()
    }
}

impl Host {
    /// Capture an existing user model through an already-granted projection.
    /// No default grant or access to the caller's other scenes is implied.
    pub fn capture_store<S: Storage, C: Chunks>(
        &mut self,
        server: &Server,
        store: &ModelStore<S, C>,
        bounds: Bounds,
        slices: u16,
        question: Question<'_>,
        count: impl FnOnce(&[u8]) -> Option<usize>,
    ) -> Result<SceneCapture, String> {
        let mut result = self.capture(server, store.document(), bounds, slices, question, count)?;
        result.page.source = Some(store.revision());
        Ok(result)
    }

    /// First promote a complete region, then ask for a budgeted projection of it.
    /// If incomplete, another call with the same bounds resumes the frontier.
    /// Mutations must go through Server::note before querying the changed document.
    pub fn capture(
        &mut self,
        server: &Server,
        doc: &Document,
        bounds: Bounds,
        slices: u16,
        question: Question<'_>,
        count: impl FnOnce(&[u8]) -> Option<usize>,
    ) -> Result<SceneCapture, String> {
        if !server.serves_document(&self.principal, doc) {
            return Err("unavailable".into());
        }
        let area = self.lookup(server, question.task, bounds, slices)?;
        if !area.complete {
            return Err(format!(
                "incomplete region · {}",
                area.limit.unwrap_or("unknown limit")
            ));
        }
        let (slices, cells, candidates) = (area.slices, area.cells, area.candidates);
        let read = area.read.clone();
        let selected: Vec<_> = read.members.iter().map(|(key, _)| key.clone()).collect();
        let page = self.page(server, doc, &selected, question, count)?;
        Ok(SceneCapture {
            page,
            revision: read.revision(),
            read,
            slices,
            cells,
            candidates,
        })
    }
}

/// Repeatable measurements for the private survey supplied with a study.
/// These attest to one bounded request, not a live grant or a model edit.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ContextEvidence {
    pub task: Digest,
    pub read_digest: Digest,
    pub page_digest: Digest,
    pub page_revision: Digest,
    pub visible_trees: usize,
    pub candidates: u64,
    pub cells: u64,
    pub nearby_candidates: u64,
    pub nearby_cells: u64,
    pub slices: u16,
    pub page_bytes: usize,
    /// This offline request uses a fixed one-token-per-byte tokenizer.
    pub byte_tokens: usize,
    pub omitted: u64,
    pub complete: bool,
    pub current: bool,
    pub cache_hits: u64,
}

/// A private document projects only the survey observations already authorized
/// in the submitted study. Stable, camera-scoped identities are local to this
/// branch. They confer no authority over similarly named live scene objects.
pub(super) fn measure(study: &super::Study, task: Digest) -> Result<ContextEvidence, String> {
    use lince_journal::model::query::{Fields, Grant, Source};
    use lince_scene::{
        Pid,
        doc::{Calibration, Coordinate, Definition, DefinitionKind, Placement, Pose},
        ids::{DocumentId, ObjectId, OccurrenceId, RevisionId, SlotId},
    };

    const PRINCIPAL: &str = "captured survey";
    let namespace = crate::geist::digest(study.capture.camera.as_bytes());
    let ns = u64::from_le_bytes(namespace[..8].try_into().expect("fixed-length digest"));
    let make = |kind: u16, id: u64| Pid::from_parts(ns, kind, id);
    let mut doc = Document {
        id: DocumentId(make(1, 1)),
        root: OccurrenceId(make(2, 1)),
        calibration: Calibration::DEFAULT,
        canvas: None,
        definitions: BTreeMap::new(),
        placements: BTreeMap::new(),
    };
    let mut bounds = Bounds {
        min: [0.; 3],
        max: [study.size[0] as f64, study.size[1] as f64, 0.],
    };
    for tree in study.trees.iter().filter(|t| t.present) {
        bounds.grow(tree.base_m);
        let key = RevisionId(make(3, tree.id));
        let label = format!(
            "T{:02} · revision {} · {}",
            tree.id,
            tree.revision,
            if tree.protected {
                "protected"
            } else {
                "inventory"
            }
        );
        doc.definitions.insert(
            key,
            Definition {
                part: ObjectId(make(4, tree.id)),
                name: label.as_str().into(),
                kind: DefinitionKind::Part,
                source: None,
                requires: Vec::new(),
                local_only: false,
                slots: BTreeMap::new(),
            },
        );
        doc.placements.insert(
            SlotId(make(5, tree.id)),
            Placement::new(key, Pose::at(tree.base_m.map(Coordinate::binary))),
        );
    }
    doc.validate()
        .map_err(|e| format!("invalid survey projection · {e:?}"))?;
    let extent = (0..3)
        .map(|axis| bounds.max[axis] - bounds.min[axis])
        .fold(0., f64::max);
    let mut server = Server::new(((extent + 2. * NEAR) / 4.).max(1.));
    server.grant(
        &doc,
        PRINCIPAL,
        Grant::new([Source::Local], Fields::POSE.with(Fields::NAME)),
    );
    let mut host = Host::new(PRINCIPAL);
    let brief = serde_json::to_string(&study.brief).map_err(|e| e.to_string())?;
    let objectives = format!(
        "Protect restricted trees and drainage. Inspect continuous timber and access. Mode {:?}. Site {} × {} m. Survey generation {}. Capture age at most {} ns. {} trees lack a measured height. Constraints {brief}",
        study.mode,
        study.size[0],
        study.size[1],
        study.calibration,
        study
            .now_ns
            .checked_sub(study.capture.interval().ok_or("unavailable survey")?[0])
            .ok_or("invalid survey time")?,
        study
            .trees
            .iter()
            .filter(|t| t.present && t.length_mm.is_none())
            .count()
    );
    let question = Question {
        task,
        objectives: &objectives,
        tools: b"InspectTree(id, revision), ReadSiteArea(east_m, north_m, radius_m)",
        images: &[],
        cap: CAP,
        token_limit: CAP + 256,
        reply_tokens: 256,
    };
    let capture = host.capture(&server, &doc, bounds, 1, question, |bytes| {
        Some(bytes.len())
    })?;
    let warm = host.lookup(&server, task, bounds, 1)?;
    let complete = warm.complete
        && warm.read == capture.read
        && capture.read.members.len() == doc.placements.len();
    let current = capture.current(&server, PRINCIPAL, task);
    if !complete || !current {
        return Err("survey projection could not establish current inventory".into());
    }
    Ok(ContextEvidence {
        task,
        read_digest: capture.revision,
        page_digest: capture.page.wire,
        page_revision: capture.page.revision,
        visible_trees: capture.read.members.len(),
        candidates: capture.candidates,
        cells: capture.cells,
        nearby_candidates: host.stats.nearby_candidates,
        nearby_cells: host.stats.nearby_cells,
        slices: capture.slices,
        page_bytes: capture.page.encoded.len(),
        byte_tokens: capture.page.tokens,
        omitted: capture.page.omitted,
        complete,
        current,
        cache_hits: host.stats.cache_hits,
    })
}
