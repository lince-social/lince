//! Physical Area membership is expressed in a declared frame in metres.
//! Callers resolve Workspace, Protein and explicit selection to authorized
//! occurrences first. The existing canvas Area and its shields still decide
//! canvas reach and immunity. A label or a row index is never an identity.

mod index;
pub use index::Index;

use crate::geom::Frame;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Subject {
    pub id: u128,
    pub incarnation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Listed,
    Inside,
    Both,
    Either,
}

impl Selection {
    pub fn matches(self, listed: bool, inside: bool, excluded: bool) -> bool {
        !excluded
            && match self {
                Self::Listed => listed,
                Self::Inside => inside,
                Self::Both => listed && inside,
                Self::Either => listed || inside,
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub frame: Frame,
    pub z_m: f64,
    pub half_m: [f64; 3],
    /// Positive, or zero to disable hysteresis.
    pub margin_m: f64,
}

impl Volume {
    pub fn local(self, p: [f64; 3]) -> [f64; 3] {
        let [x, y] = self.frame.to_local([p[0], p[1]]);
        [x, y, p[2] - self.z_m]
    }

    fn valid(self) -> bool {
        let f = self.frame;
        self.margin_m >= 0.0
            && self.z_m.is_finite()
            && f.centre.iter().all(|x| x.is_finite())
            && (f.cos * f.cos + f.sin * f.sin - 1.0).abs() < 1e-9
            && self
                .half_m
                .iter()
                .all(|h| h.is_finite() && *h > self.margin_m)
    }

    pub fn inside(self, p: [f64; 3], previous: bool) -> bool {
        let m = if previous {
            self.margin_m
        } else {
            -self.margin_m
        };
        self.local(p).into_iter().zip(self.half_m).all(|(x, h)| {
            if previous && m > 0.0 {
                x.abs() < h + m
            } else {
                x.abs() <= h + m
            }
        })
    }

    /// Intersection in relative coordinates. Exact for linear movement of
    /// either point or centre with fixed dimensions and orientation.
    fn interval(self, a: [f64; 3], b: [f64; 3], margin: f64) -> Option<[f64; 2]> {
        let (mut start, mut end) = (0.0_f64, 1.0_f64);
        for ((x, y), h) in a.into_iter().zip(b).zip(self.half_m) {
            let half = h + margin;
            let delta = y - x;
            if delta == 0.0 {
                if x.abs() > half {
                    return None;
                }
                continue;
            }
            let t1 = (-half - x) / delta;
            let t2 = (half - x) / delta;
            start = start.max(t1.min(t2));
            end = end.min(t1.max(t2));
            if start > end {
                return None;
            }
        }
        Some([start, end])
    }

    /// Rotate a traveling local field to the physical world frame.
    pub fn field(self, point: [f64; 3], at_ns: u64, wave: Wave) -> Result<[f64; 3], &'static str> {
        if !self.valid()
            || !wave.width_m.is_finite()
            || wave.width_m <= 0.0
            || !wave.metres_per_s.is_finite()
            || !wave.magnitude_n.is_finite()
            || !point.into_iter().all(f64::is_finite)
        {
            return Err("invalid field");
        }
        if !self.inside(point, false) {
            return Ok([0.0; 3]);
        }
        let distance = self.local(point)[0] - wave.metres_per_s * (at_ns as f64 * 1e-9);
        let scale = (1.0 - distance.abs() / wave.width_m).max(0.0);
        let [x, y] = self.frame.dir_to_world([wave.magnitude_n * scale, 0.0]);
        Ok([x, y, 0.0])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wave {
    pub width_m: f64,
    pub metres_per_s: f64,
    pub magnitude_n: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Granted,
    Unavailable,
    Pending,
}

#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub subject: Subject,
    pub point_m: [f64; 3],
    pub listed: bool,
    pub excluded: bool,
    pub permission: Permission,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Included,
    Excluded,
    Outside,
    Unavailable,
    Pending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Transition {
    Enter,
    Stay,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Motion,
    Boundary,
    Filter,
    Grant,
    Deletion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub subject: Subject,
    pub generation: u64,
    pub at_ns: u64,
    pub transition: Transition,
    pub cause: Cause,
    /// An entire visit passed before the next supported decision boundary.
    pub transient: bool,
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    local: [f64; 3],
    inside: bool,
    status: Status,
    generation: u64,
    listed: bool,
    excluded: bool,
    permission: Permission,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Revisions {
    pub geometry: u64,
    pub filter: u64,
    pub role: u64,
    pub permission: u64,
}

/// Entries are the authorized candidates in the swept old/new volume,
/// explicit selections and previous members. Missing previous members exit.
/// A revision invalidates stationary candidates as well as moving ones.
#[derive(Clone, Default)]
pub struct Tracker {
    slots: BTreeMap<Subject, Slot>,
    previous: Option<(u64, Revisions, Volume, Selection)>,
    next: u64,
    pub visited: usize,
}

impl Tracker {
    pub fn status(&self, who: Subject) -> Option<Status> {
        self.slots.get(&who).map(|slot| slot.status)
    }

    pub fn generation(&self, who: Subject) -> Option<u64> {
        self.slots
            .get(&who)
            .filter(|s| s.status == Status::Included)
            .map(|s| s.generation)
    }

    pub fn update(
        &mut self,
        now: u64,
        revisions: Revisions,
        area: Volume,
        selection: Selection,
        candidates: &[Candidate],
    ) -> Result<Vec<Change>, &'static str> {
        self.update_scoped(now, revisions, area, selection, candidates, None)
    }

    /// A scope is the owner's complete affected set for a role or grant
    /// revision. None conservatively rotates all memberships. A change of
    /// the actual per-member permission always wins over this hint.
    pub fn update_scoped(
        &mut self, now: u64, revisions: Revisions, area: Volume, selection: Selection,
        candidates: &[Candidate], changed: Option<&BTreeSet<Subject>>,
    ) -> Result<Vec<Change>, &'static str> {
        if !area.valid() || candidates.len() > 65_536 {
            return Err("invalid volume or candidate budget");
        }
        if let Some((then, rev, old, mode)) = self.previous {
            if now < then {
                return Err("geometry clock reversed");
            }
            if (rev, old, mode) == (revisions, area, selection) {
                // A direct caller supplies a full candidate slice. Refuse
                // stale edits without letting a cached grant survive one.
                // Index::update enforces the same rule from its dirty set.
                let mut ids = BTreeSet::new();
                if candidates.len() != self.slots.len()
                    || candidates.iter().any(|c| {
                        !ids.insert(c.subject) || self.slots.get(&c.subject).is_none_or(|s| {
                            s.local != area.local(c.point_m)
                                || s.listed != c.listed
                                || s.excluded != c.excluded
                                || s.permission != c.permission
                        })
                    })
                {
                    return Err("edited candidates need a new revision");
                }
                self.previous = Some((now, revisions, area, selection));
                self.visited = 0;
                return Ok(Vec::new());
            }
        }
        let renewed = self.previous.is_some_and(|(_, rev, _, _)| {
            rev.permission != revisions.permission || rev.role != revisions.role
        });
        let old = self.previous.map_or(area, |p| p.2);
        let then = self.previous.map_or(now, |p| p.0);
        let can_sweep = old.half_m == area.half_m
            && old.margin_m == area.margin_m
            && old.frame.cos == area.frame.cos
            && old.frame.sin == area.frame.sin;
        let mut next = self.next;
        let mut map = BTreeMap::new();
        let mut changes = Vec::new();
        let mut ordered = candidates.to_vec();
        ordered.sort_unstable_by_key(|c| c.subject);
        for c in ordered {
            let subject = c.subject;
            let renewed = renewed && changed.is_none_or(|set| set.contains(&subject));
            let local = area.local(c.point_m);
            if !local.into_iter().all(f64::is_finite) || map.contains_key(&subject) {
                return Err("invalid or ambiguous subject");
            }
            let previous = self.slots.get(&subject);
            let was = previous.is_some_and(|p| p.status == Status::Included);
            let mut inside = area.inside(c.point_m, previous.is_some_and(|p| p.inside));
            // A point can pass all the way through the entry surface and
            // stop in the exit deadband before the next observation.
            if !inside
                && can_sweep
                && then < now
                && area.inside(c.point_m, true)
                && previous.is_some_and(|p| area.interval(p.local, local, -area.margin_m).is_some())
            {
                inside = true;
            }
            let status = if c.excluded {
                Status::Excluded
            } else if !selection.matches(c.listed, inside, false) {
                Status::Outside
            } else {
                match c.permission {
                    Permission::Granted => Status::Included,
                    Permission::Unavailable => Status::Unavailable,
                    Permission::Pending => Status::Pending,
                }
            };
            let eligible = status == Status::Included;
            let cause = if renewed || previous.is_some_and(|p| p.permission != c.permission) {
                Cause::Grant
            } else if self.previous.is_some_and(|p| p.3 != selection)
                || previous.is_some_and(|p| p.listed != c.listed || p.excluded != c.excluded)
            {
                Cause::Filter
            } else if old != area {
                Cause::Boundary
            } else {
                Cause::Motion
            };
            let mut generation = previous.map_or(0, |p| p.generation);
            let swept = previous.filter(|_| {
                can_sweep
                    && then < now
                    && matches!(cause, Cause::Boundary | Cause::Motion)
                    && c.permission == Permission::Granted
                    && selection.matches(c.listed, true, c.excluded)
                    && !selection.matches(c.listed, false, c.excluded)
            });
            let mut enter = now;
            let mut exit = now;
            let mut transient = false;
            if let Some(p) = swept {
                let stamp = |fraction: f64| {
                    then.saturating_add(((now - then) as f64 * fraction).round() as u64)
                        .min(now)
                };
                if let Some([start, _]) = area.interval(p.local, local, -area.margin_m) {
                    enter = stamp(start);
                    transient = !was && !eligible && !p.inside;
                }
                if let Some([_, end]) = area.interval(p.local, local, area.margin_m) {
                    exit = stamp(end);
                }
            }
            // A stationary member can keep its label and location while the
            // delegated role is replaced. Retire its old grant before issuing
            // a new generation, including at the same simulated timestamp.
            if renewed && was && eligible {
                changes.push(Change {
                    subject,
                    generation,
                    at_ns: now,
                    transition: Transition::Exit,
                    cause,
                    transient: false,
                });
            }
            let was = was && !(renewed && eligible);
            if !was && (eligible || transient) {
                next = next
                    .checked_add(1)
                    .ok_or("membership generation exhausted")?;
                generation = next;
                changes.push(Change {
                    subject,
                    generation,
                    at_ns: enter,
                    transition: Transition::Enter,
                    cause,
                    transient,
                });
            }
            if was || transient {
                changes.push(Change {
                    subject,
                    generation,
                    at_ns: if eligible { now } else { exit },
                    transition: if eligible {
                        Transition::Stay
                    } else {
                        Transition::Exit
                    },
                    cause,
                    transient,
                });
            }
            map.insert(
                subject,
                Slot {
                    local,
                    status,
                    generation,
                    inside,
                    listed: c.listed,
                    excluded: c.excluded,
                    permission: c.permission,
                },
            );
        }
        for (&subject, p) in &self.slots {
            if p.status == Status::Included && !map.contains_key(&subject) {
                changes.push(Change {
                    subject,
                    generation: p.generation,
                    at_ns: now,
                    transition: Transition::Exit,
                    cause: Cause::Deletion,
                    transient: false,
                });
            }
        }
        changes.sort_unstable_by_key(|c| {
            (
                c.at_ns,
                c.transition != Transition::Exit || c.transient,
                c.subject,
                c.transition,
            )
        });
        self.next = next;
        self.visited = map.len();
        self.slots = map;
        self.previous = Some((now, revisions, area, selection));
        Ok(changes)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Channel {
    pub subject: Subject,
    pub port: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Claim {
    pub binding: u64,
    pub generation: u64,
    pub priority: i32,
    pub until_ns: u64,
    pub preemptible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub claim: Claim,
    pub channels: Vec<Channel>,
}

#[derive(Clone, Debug, Default)]
pub struct Arbiter {
    leases: BTreeMap<Channel, Claim>,
}

impl Arbiter {
    pub fn owner(&self, channel: Channel) -> Option<Claim> {
        self.leases.get(&channel).copied()
    }

    pub fn release(&mut self, binding: u64) {
        self.leases.retain(|_, claim| claim.binding != binding);
    }

    /// Resolve one round for an authorized set. Single and multi-channel
    /// requests share one priority order. A successful preemption retires all leases of
    /// the displaced activation, including its remaining timer sequence.
    pub fn resolve(
        &mut self,
        now: u64,
        active: impl Fn(Channel, Claim) -> bool,
        groups: &mut [Group],
        budget: &mut usize,
    ) -> Result<Vec<(u64, bool)>, &'static str> {
        let retired: BTreeSet<_> = self
            .leases
            .iter()
            .filter_map(|(&channel, &claim)| {
                (claim.until_ns <= now || !active(channel, claim)).then_some(claim.binding)
            })
            .collect();
        let mut priorities = BTreeSet::new();
        let mut bindings = BTreeSet::new();
        let mut count = 0;
        for g in &*groups {
            count += g.channels.len();
            if g.claim.until_ns <= now
                || g.channels.is_empty()
                || count > 4096
                || !bindings.insert(g.claim.binding)
            {
                return Err("invalid group, binding or lease");
            }
            for &channel in &g.channels {
                if !priorities.insert((channel, g.claim.priority))
                    || self.owner(channel).is_some_and(|old| {
                        !retired.contains(&old.binding)
                            && old.binding != g.claim.binding && old.priority == g.claim.priority
                    })
                {
                    return Err("equal priority on shared channel");
                }
            }
        }
        self.leases.retain(|_, claim| !retired.contains(&claim.binding));
        groups.sort_unstable_by_key(|g| {
            (
                std::cmp::Reverse(g.claim.priority),
                g.claim.binding,
            )
        });
        let mut result = Vec::with_capacity(groups.len());
        let mut reserved = BTreeSet::new();
        for g in groups {
            let won = *budget >= g.channels.len()
                && g.channels.iter().all(|&c| {
                    !reserved.contains(&c)
                        && active(c, g.claim)
                        && self.owner(c).is_none_or(|old| {
                            old.binding == g.claim.binding && old.generation == g.claim.generation
                                || old.preemptible && old.priority < g.claim.priority
                        })
                });
            if won {
                self.release(g.claim.binding);
                for &c in &g.channels {
                    if let Some(old) = self.owner(c)
                        && old.binding != g.claim.binding
                    {
                        self.release(old.binding);
                    }
                    self.leases.insert(c, g.claim);
                    reserved.insert(c);
                }
                *budget -= g.channels.len();
            }
            result.push((g.claim.binding, won));
        }
        Ok(result)
    }
}

/// SI forces already resolved to one frame. Both limits are Euclidean norms.
pub fn combine(
    inputs: &mut [(u64, [f64; 3], f64)],
    limit_n: f64,
) -> Result<([f64; 3], [f64; 3]), &'static str> {
    fn bound(v: [f64; 3], max: f64) -> Result<[f64; 3], &'static str> {
        let norm = v[0].hypot(v[1]).hypot(v[2]);
        if !norm.is_finite() || !max.is_finite() || max < 0.0 {
            return Err("invalid force or bound");
        }
        Ok(if norm <= max {
            v
        } else {
            v.map(|x| x * (max / norm))
        })
    }
    inputs.sort_unstable_by_key(|item| item.0);
    let mut previous = None;
    let mut sum = [0.0; 3];
    for &(binding, v, max) in &*inputs {
        if previous == Some(binding) {
            return Err("duplicate contributor");
        }
        previous = Some(binding);
        for (s, x) in sum.iter_mut().zip(bound(v, max)?) {
            *s += x;
        }
    }
    Ok((sum, bound(sum, limit_n)?))
}

/// Buoyancy-only densities do not mutate water stocks.
pub fn buoyancy(parts: &[(f64, f64)]) -> Result<f64, &'static str> {
    let mut force = 0.0;
    for &(density, submerged_m3) in parts {
        force += density * 9.81 * submerged_m3;
        if !force.is_finite() || density < 0.0 || submerged_m3 < 0.0 {
            return Err("invalid displacement or density");
        }
    }
    Ok(force)
}

pub fn drag(
    k_ns_per_m: f64,
    immersed: f64,
    relative_m_s: f64,
    conservative: bool,
    medium_force_n: Option<&mut f64>,
) -> Result<f64, &'static str> {
    let force = -k_ns_per_m * immersed * relative_m_s;
    if k_ns_per_m < 0.0 || !force.is_finite() || !(0.0..=1.0).contains(&immersed) {
        return Err("invalid drag");
    }
    if conservative {
        let receiver = medium_force_n.ok_or("fluid cannot receive reaction")?;
        if !(*receiver - force).is_finite() {
            return Err("non-finite reaction");
        }
        *receiver -= force;
    }
    Ok(force)
}

/// At fixed volume an explicit reservoir must supply or receive the mass.
pub fn exchange_mass(
    volume_m3: f64,
    density: &mut f64,
    desired: f64,
    reservoir_kg: &mut f64,
) -> Result<f64, &'static str> {
    let delta = (desired - *density) * volume_m3;
    let remaining = *reservoir_kg - delta;
    if volume_m3 <= 0.0
        || desired < 0.0
        || *density < 0.0
        || *reservoir_kg < 0.0
        || remaining < 0.0
        || !remaining.is_finite()
        || !delta.is_finite()
    {
        return Err("unsupported mass transfer");
    }
    *density = desired;
    *reservoir_kg = remaining;
    Ok(delta)
}

#[cfg(test)]
mod tests;
