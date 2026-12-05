//! A viewer accepts observations only. A single host applies a bounded set of
//! participant commands at the next physical step and fences reconnects by epoch.
use crate::{AreaId, AreaSpec, BodySpec, DynamicsDomain, Pose, TICK_NS, WorldCmd, WorldSettings};
use lince_wire::stepping::Stepping;
use std::collections::BTreeMap;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grant {
    Observe,
    Interact,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Denied,
    Epoch,
    Sequence,
    Conflict,
    Capacity,
    Closed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub epoch: u64,
    pub sequence: u64,
    pub inside: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observation {
    pub epoch: u64,
    pub ns: u64,
    pub x: f64,
    pub inside: bool,
    pub actions: u64,
}
struct Participant {
    grant: Grant,
    last: Option<(Request, Observation)>,
}
pub struct Host {
    world: DynamicsDomain,
    epoch: u64,
    area: AreaId,
    actions: u64,
    participants: BTreeMap<u64, Participant>,
}
impl Host {
    pub fn new(epoch: u64) -> Self {
        let mut world = DynamicsDomain::new("Shared Area", 140, WorldSettings::default());
        world.push(WorldCmd::SetArea {
            area: 1,
            spec: Box::new(AreaSpec::rect([0., 0.], [50., 50.])),
        });
        world.push(WorldCmd::AddBody {
            row: 1,
            spec: BodySpec::card(-150., 0., 10., 10.),
        });
        world.advance_to(TICK_NS);
        Self {
            world,
            epoch,
            area: 1,
            actions: 0,
            participants: BTreeMap::new(),
        }
    }
    /// Called by the owning session after identity and grants have been resolved.
    pub fn admit(&mut self, id: u64, grant: Grant) -> Result<(), Refusal> {
        if let Some(p) = self.participants.get_mut(&id) {
            p.grant = grant;
            return Ok(());
        }
        if self.participants.len() >= 64 {
            return Err(Refusal::Capacity);
        }
        self.participants
            .insert(id, Participant { grant, last: None });
        Ok(())
    }
    pub fn observe(&self, id: u64) -> Result<Observation, Refusal> {
        self.participants.get(&id).ok_or(Refusal::Denied)?;
        Ok(Observation {
            epoch: self.epoch,
            ns: self.world.now(),
            x: self.world.world().pose(1).ok_or(Refusal::Closed)?.pos[0],
            inside: self
                .world
                .world()
                .inside(1)
                .is_some_and(|v| v.contains(&self.area)),
            actions: self.actions,
        })
    }
    pub fn input(&mut self, id: u64, r: Request) -> Result<Observation, Refusal> {
        let p = self.participants.get(&id).ok_or(Refusal::Denied)?;
        if p.grant != Grant::Interact {
            return Err(Refusal::Denied);
        }
        if self.epoch != r.epoch {
            return Err(Refusal::Epoch);
        }
        if let Some((prev, ack)) = p.last {
            if prev.sequence == r.sequence {
                return if prev == r {
                    Ok(ack)
                } else {
                    Err(Refusal::Conflict)
                };
            }
        }
        let expected = p.last.map_or(Some(1), |(r, _)| r.sequence.checked_add(1));
        if expected != Some(r.sequence) {
            return Err(Refusal::Sequence);
        }
        let next = self
            .world
            .now()
            .checked_add(TICK_NS)
            .ok_or(Refusal::Closed)?;
        let actions = self.actions.checked_add(1).ok_or(Refusal::Closed)?;
        self.world.push(WorldCmd::Move {
            row: 1,
            pose: Pose::flat(if r.inside { 0. } else { -150. }, 0.),
        });
        self.world.advance_to(next);
        self.actions = actions;
        let observed = self.observe(id)?;
        self.participants.get_mut(&id).unwrap().last = Some((r, observed));
        Ok(observed)
    }
    pub fn renew_epoch(&mut self) -> Result<(), Refusal> {
        self.epoch = self.epoch.checked_add(1).ok_or(Refusal::Closed)?;
        for p in self.participants.values_mut() {
            p.last = None;
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct Viewer {
    latest: Option<Observation>,
}
impl Viewer {
    pub fn receive(&mut self, o: Observation) -> bool {
        if self
            .latest
            .is_some_and(|v| (o.epoch, o.ns) <= (v.epoch, v.ns))
        {
            return false;
        }
        self.latest = Some(o);
        true
    }
    pub fn cached(&self) -> Option<Observation> {
        self.latest
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_and_duplicate_requests_never_repeat_an_area_action() {
        let mut host = Host::new(8);
        host.admit(2, Grant::Interact).unwrap();
        host.admit(3, Grant::Observe).unwrap();
        let input = Request {
            epoch: 8,
            sequence: 1,
            inside: true,
        };
        let ack = host.input(2, input).unwrap();
        assert!(ack.inside);
        assert_eq!(host.input(2, input), Ok(ack));
        assert_eq!(host.input(3, input), Err(Refusal::Denied));
        assert_eq!(
            host.input(
                2,
                Request {
                    inside: false,
                    ..input
                }
            ),
            Err(Refusal::Conflict)
        );
        host.renew_epoch().unwrap();
        assert_eq!(host.input(2, input), Err(Refusal::Epoch));
        let mut viewer = Viewer::default();
        viewer.receive(host.observe(3).unwrap());
        assert!(!viewer.receive(ack));
        assert_eq!(viewer.cached().unwrap().actions, 1);
    }
}
