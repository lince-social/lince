//! The owner derives flow once from the complete permitted watershed, then
//! walks upstream across viewport boundaries. A cursor stays at the owner.
//! Individual receivers examine exactly eight neighboring edges at most.
use super::{Digest, World, digest, label};
use lince_world::site::Water;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

pub struct DrainageIndex {
    terrain: Digest,
    owner: String,
    grant: u64,
    size: [usize; 2],
    area: f64,
    water: Water,
}

pub struct Upstream {
    scope: Digest,
    outlet: usize,
    queue: VecDeque<usize>,
    visited: usize,
    closed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Contributor {
    pub cell: usize,
    pub drains_to: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Catchment {
    pub terrain: Digest,
    pub outlet: usize,
    pub contributors: Vec<Contributor>,
    pub inspected_edges: usize,
    pub complete: bool,
    pub area_m2: Option<f64>,
    pub assumptions: String,
}

impl Catchment {
    /// Explain a contributing edit using only the delivered edges. This is
    /// a witness for this terrain revision, never permission to change it.
    pub fn route(&self, from: usize) -> Result<Vec<usize>, String> {
        if !self.complete || self.area_m2.is_none() || self.contributors.len() > 32 * 256 {
            return Err("incomplete or unavailable catchment".into());
        }
        let links: BTreeMap<_, _> = self
            .contributors
            .iter()
            .map(|edge| (edge.cell, edge.drains_to))
            .collect();
        if links.len() != self.contributors.len() || links.get(&self.outlet) != Some(&None) {
            return Err("invalid catchment links".into());
        }
        let mut path = Vec::new();
        let mut cell = from;
        while path.len() < links.len() {
            path.push(cell);
            if cell == self.outlet {
                return Ok(path);
            }
            cell = links.get(&cell).copied().flatten().ok_or("unavailable")?;
        }
        Err("cyclic catchment links".into())
    }
}

impl World {
    pub fn drainage_index(&self) -> Result<DrainageIndex, String> {
        let t = self.terrain.as_ref().ok_or("missing terrain")?;
        Ok(DrainageIndex {
            terrain: digest(t)?,
            owner: self.owner.clone(),
            grant: self.grant_epoch,
            size: t.size,
            area: t.cell_m * t.cell_m,
            water: Water::derive(&t.grid()?),
        })
    }

    /// Private project operation. A partial answer leaves its area unknown.
    pub(super) fn contributors(
        &self,
        outlet: usize,
        slices: u16,
        stop: &dyn Fn() -> bool,
    ) -> Result<Catchment, String> {
        if !(1..=256).contains(&slices) {
            return Err("choose 1 to 256 upstream work slices".into());
        }
        let index = self.drainage_index()?;
        let task = digest(&("catchment", outlet))?;
        let mut walk = index.start(&self.owner, task, outlet)?;
        let mut answer = index.empty(outlet);
        for _ in 0..slices {
            if stop() {
                return Err("drainage query cancelled".into());
            }
            let mut page = index.page(
                &mut walk,
                &self.owner,
                task,
                |epoch, _| epoch == self.grant_epoch,
                |_| true,
            )?;
            answer.inspected_edges += page.inspected_edges;
            answer.contributors.append(&mut page.contributors);
            if page.complete {
                answer.complete = true;
                answer.area_m2 = page.area_m2;
                break;
            }
        }
        Ok(answer)
    }
}

impl DrainageIndex {
    fn scope(&self, principal: &str, task: Digest, outlet: usize) -> Result<Digest, String> {
        if !label(principal) || task == [0; 32] || outlet >= self.water.downstream.len() {
            return Err("unavailable".into());
        }
        digest(&(
            "upstream/1",
            &self.owner,
            principal,
            self.grant,
            self.terrain,
            task,
            outlet,
        ))
    }

    fn empty(&self, outlet: usize) -> Catchment {
        Catchment {
            terrain: self.terrain,
            outlet,
            contributors: Vec::new(),
            inspected_edges: 0,
            complete: false,
            area_m2: None,
            assumptions: Water::ASSUMPTIONS.into(),
        }
    }

    pub fn start(&self, principal: &str, task: Digest, outlet: usize) -> Result<Upstream, String> {
        Ok(Upstream {
            scope: self.scope(principal, task, outlet)?,
            outlet,
            queue: VecDeque::from([outlet]),
            visited: 0,
            closed: false,
        })
    }

    /// current() must check the host grant and the pinned terrain revision.
    /// A missing dependency retires the cursor and cannot disclose an area,
    /// count, hidden receiver or a supposedly complete dry result.
    pub fn page(
        &self,
        walk: &mut Upstream,
        principal: &str,
        task: Digest,
        current: impl Fn(u64, Digest) -> bool,
        permits: impl Fn(usize) -> bool,
    ) -> Result<Catchment, String> {
        let refuse = |walk: &mut Upstream| {
            walk.closed = true;
            walk.queue.clear();
            "unavailable".to_owned()
        };
        if walk.closed
            || self.scope(principal, task, walk.outlet).ok() != Some(walk.scope)
            || !current(self.grant, self.terrain)
        {
            return Err(refuse(walk));
        }
        let mut out = self.empty(walk.outlet);
        let [width, height] = self.size;
        for _ in 0..32 {
            let Some(cell) = walk.queue.pop_front() else {
                break;
            };
            if !permits(cell) {
                return Err(refuse(walk));
            }
            out.contributors.push(Contributor {
                cell,
                drains_to: if cell == walk.outlet {
                    None
                } else {
                    self.water.downstream[cell]
                },
            });
            walk.visited += 1;
            let x = cell % width;
            let y = cell / width;
            for row in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for col in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let i = row * width + col;
                    if i == cell {
                        continue;
                    }
                    out.inspected_edges += 1;
                    if self.water.downstream[i] == Some(cell) {
                        if !permits(i) {
                            return Err(refuse(walk));
                        }
                        if walk.queue.len() >= 65536 {
                            walk.closed = true;
                            walk.queue.clear();
                            return Err("drainage frontier budget exhausted".into());
                        }
                        walk.queue.push_back(i);
                    }
                }
            }
        }
        if !current(self.grant, self.terrain) {
            return Err(refuse(walk));
        }
        if walk.queue.is_empty() {
            walk.closed = true;
            if walk.visited != self.water.accumulation[walk.outlet] {
                return Err("inconsistent drainage evidence".into());
            }
            out.complete = true;
            out.area_m2 = Some(walk.visited as f64 * self.area);
        }
        Ok(out)
    }
}
