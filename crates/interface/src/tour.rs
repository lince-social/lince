use lince_world::scale::frame::FrameKey;
use lince_world::scale::navigation::{Navigation, ViewId, Views};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Public,
    Private,
    Offline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub name: &'static str,
    pub parent: Option<u64>,
    pub access: Access,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Atlas {
    pub places: Vec<Place>,
    pub revoked: Vec<u64>,
}

const SUBJECT: FrameKey = FrameKey(111);

pub fn view(i: u64) -> ViewId {
    ViewId {
        subject: SUBJECT,
        context: i,
    }
}

impl Atlas {
    fn place(&self, i: u64) -> Option<&Place> {
        usize::try_from(i).ok().and_then(|i| self.places.get(i))
    }

    pub fn name(&self, i: u64) -> &'static str {
        match self.place(i) {
            Some(p) if p.access != Access::Private => p.name,
            _ => "a private subject",
        }
    }

    fn within(&self, a: u64, b: u64) -> bool {
        let mut at = Some(a);
        for _ in 0..=self.places.len() {
            match at {
                Some(x) if x == b => return true,
                Some(x) => at = self.place(x).and_then(|p| p.parent),
                None => return false,
            }
        }
        false
    }
}

impl Views for Atlas {
    fn available(&self, id: ViewId) -> bool {
        id.subject == SUBJECT
            && !self.revoked.contains(&id.context)
            && self
                .place(id.context)
                .is_some_and(|p| p.access == Access::Public)
    }
    fn inside(&self, from: ViewId, target: ViewId) -> bool {
        self.place(target.context)
            .is_some_and(|p| p.parent == Some(from.context))
    }
    fn surroundings(&self, from: ViewId) -> Option<ViewId> {
        self.place(from.context)?.parent.map(view)
    }
}

pub fn showoff() -> Atlas {
    let place = |name, parent, access, bytes| Place {
        name,
        parent,
        access,
        bytes,
    };
    Atlas {
        places: vec![
            place("Showoff room", None, Access::Public, 2_048),
            place("Bracket assembly", Some(0), Access::Public, 1_024),
            place("Bracket screw", Some(1), Access::Public, 256),
            place("Lamp", Some(0), Access::Public, 512),
            place("Private safe", Some(0), Access::Private, 768),
            place("Archive shelf", Some(0), Access::Offline, 4_096),
        ],
        revoked: Vec::new(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub route: Vec<u64>,
    pub dwell: f64,
    pub transition: f64,
    pub reduced_motion: bool,
    pub cap: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Moving {
        hop: u64,
        enter: bool,
        elapsed: f64,
    },
    Dwelling {
        elapsed: f64,
    },
    Paused,
    Done,
    Stopped,
}

pub struct Tour {
    plan: Plan,
    nav: Navigation,
    start: u64,
    next: usize,
    target: Option<u64>,
    phase: Phase,
    leases: Vec<(ViewId, u64)>,
    visited: Vec<u64>,
    skipped: Vec<u64>,
    issued: u32,
    cancelled: u32,
}

impl Tour {
    pub fn start(plan: Plan, start: u64, atlas: &Atlas) -> Result<Tour, String> {
        let nav = Navigation::new(view(start), atlas)
            .map_err(|_| "the starting subject is not available".to_string())?;
        let mut tour = Tour {
            plan,
            nav,
            start,
            next: 0,
            target: None,
            phase: Phase::Done,
            leases: Vec::new(),
            visited: Vec::new(),
            skipped: Vec::new(),
            issued: 0,
            cancelled: 0,
        };
        tour.choose(atlas);
        Ok(tour)
    }

    #[cfg(test)]
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn current(&self) -> Option<u64> {
        self.nav.current().map(|v| v.context)
    }

    pub fn target(&self) -> Option<u64> {
        self.target
    }

    pub fn visited(&self) -> &[u64] {
        &self.visited
    }

    pub fn skipped(&self) -> &[u64] {
        &self.skipped
    }

    pub fn demand(&self) -> (usize, u64) {
        (
            self.leases.len(),
            self.leases
                .iter()
                .fold(0u64, |sum, (_, b)| sum.saturating_add(*b)),
        )
    }

    pub fn actions(&self) -> (u32, u32) {
        (self.issued, self.cancelled)
    }

    pub fn next_wake(&self) -> Option<f64> {
        match self.phase {
            Phase::Moving { elapsed, .. } => Some((self.plan.transition - elapsed).max(0.0)),
            Phase::Dwelling { elapsed } => Some((self.plan.dwell - elapsed).max(0.0)),
            Phase::Paused | Phase::Done | Phase::Stopped => None,
        }
    }

    fn choose(&mut self, atlas: &Atlas) {
        self.target = None;
        while let Some(&candidate) = self.plan.route.get(self.next) {
            self.next = self.next.saturating_add(1);
            if !atlas.available(view(candidate)) {
                self.skipped.push(candidate);
                continue;
            }
            if self.current() == Some(candidate) {
                continue;
            }
            self.target = Some(candidate);
            break;
        }
        match self.target {
            Some(_) => self.hop(atlas),
            None => {
                self.release();
                self.phase = Phase::Done;
            }
        }
    }

    fn hop(&mut self, atlas: &Atlas) {
        let (Some(target), Some(at)) = (self.target, self.current()) else {
            self.phase = Phase::Done;
            return;
        };
        if target == at {
            self.release();
            self.visited.push(target);
            self.phase = Phase::Dwelling { elapsed: 0.0 };
            return;
        }
        let (hop, enter) = if atlas.within(target, at) {
            let mut child = target;
            while let Some(p) = atlas.place(child).and_then(|p| p.parent) {
                if p == at {
                    break;
                }
                child = p;
            }
            (child, true)
        } else {
            match atlas.place(at).and_then(|p| p.parent) {
                Some(p) => (p, false),
                None => {
                    self.skipped.push(target);
                    self.choose(atlas);
                    return;
                }
            }
        };
        self.release();
        self.lease(atlas, view(hop));
        let neighbours: Vec<ViewId> = (0..atlas.places.len() as u64)
            .map(view)
            .filter(|v| atlas.inside(view(hop), *v))
            .collect();
        if let Ok(ahead) = Navigation::new(view(hop), atlas) {
            for v in ahead.prefetch(atlas, &neighbours) {
                self.lease(atlas, v);
            }
        }
        self.issued = self.issued.saturating_add(1);
        self.phase = Phase::Moving {
            hop,
            enter,
            elapsed: 0.0,
        };
        if self.plan.reduced_motion {
            self.arrive(atlas);
        }
    }

    fn lease(&mut self, atlas: &Atlas, v: ViewId) {
        let bytes = atlas.place(v.context).map_or(0, |p| p.bytes);
        let (_, used) = self.demand();
        if used.saturating_add(bytes) <= self.plan.cap && !self.leases.iter().any(|l| l.0 == v) {
            self.leases.push((v, bytes));
        }
    }

    fn release(&mut self) {
        self.leases.clear();
    }

    fn arrive(&mut self, atlas: &Atlas) {
        let Phase::Moving { hop, enter, .. } = self.phase else {
            return;
        };
        let reduced = self.plan.reduced_motion;
        let moved = if enter {
            self.nav.enter(view(hop), atlas, reduced, false)
        } else {
            self.nav.surroundings(atlas, reduced, false)
        };
        if moved.is_err() {
            if let Some(t) = self.target {
                self.skipped.push(t);
            }
            self.choose(atlas);
            return;
        }
        self.hop(atlas);
    }

    pub fn advance(&mut self, seconds: f64, atlas: &Atlas) {
        if !(seconds.is_finite() && seconds > 0.0) {
            return;
        }
        if !self.current().is_some_and(|c| atlas.available(view(c))) {
            self.nav.recover(atlas, Some(view(self.start)));
            self.release();
            self.phase = Phase::Stopped;
            return;
        }
        let mut left = seconds;
        for _ in 0..64 {
            match self.phase {
                Phase::Moving {
                    hop,
                    enter,
                    elapsed,
                } => {
                    let need = self.plan.transition - elapsed;
                    if left < need {
                        self.phase = Phase::Moving {
                            hop,
                            enter,
                            elapsed: elapsed + left,
                        };
                        return;
                    }
                    left -= need.max(0.0);
                    self.arrive(atlas);
                }
                Phase::Dwelling { elapsed } => {
                    let need = self.plan.dwell - elapsed;
                    if left < need {
                        self.phase = Phase::Dwelling {
                            elapsed: elapsed + left,
                        };
                        return;
                    }
                    left -= need.max(0.0);
                    self.choose(atlas);
                }
                Phase::Paused | Phase::Done | Phase::Stopped => return,
            }
        }
    }

    pub fn take_control(&mut self) {
        if let Phase::Moving { .. } = self.phase {
            self.cancelled = self.cancelled.saturating_add(1);
        }
        if matches!(self.phase, Phase::Moving { .. } | Phase::Dwelling { .. }) {
            self.phase = Phase::Paused;
        }
        self.release();
    }

    pub fn resume(&mut self, atlas: &Atlas) {
        if self.phase != Phase::Paused {
            return;
        }
        match self.target {
            Some(t) if atlas.available(view(t)) => self.hop(atlas),
            _ => self.choose(atlas),
        }
    }

    pub fn return_to_start(&mut self, atlas: &Atlas) -> Result<u64, String> {
        self.take_control();
        while self.current() != Some(self.start) {
            if self.nav.back(atlas, true, false).is_err() {
                break;
            }
        }
        if self.current() != Some(self.start) {
            self.nav = Navigation::new(view(self.start), atlas)
                .map_err(|_| "the starting subject is no longer available".to_string())?;
        }
        self.release();
        self.phase = Phase::Stopped;
        Ok(self.start)
    }

    pub fn said(&self, atlas: &Atlas) -> String {
        let at = self.current().map_or("nowhere", |c| atlas.name(c));
        match self.phase {
            Phase::Moving { hop, elapsed, .. } => format!(
                "Moving from {at} to {} ({:.2} of {:.2} s) toward {}",
                atlas.name(hop),
                elapsed,
                self.plan.transition,
                self.target.map_or("nothing", |t| atlas.name(t))
            ),
            Phase::Dwelling { elapsed } => {
                format!("At {at} ({elapsed:.2} of {:.2} s)", self.plan.dwell)
            }
            Phase::Paused => format!("Paused at {at}: you have control"),
            Phase::Done => format!("Tour done at {at}"),
            Phase::Stopped => format!("Tour stopped at {at}"),
        }
    }
}

pub fn showcase_plan(reduced_motion: bool) -> Plan {
    Plan {
        route: vec![2, 4, 3, 5, 1],
        dwell: 2.0,
        transition: 1.0,
        reduced_motion,
        cap: 4_096,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupting_a_transition_returns_to_the_start_and_releases_demand() {
        let atlas = showoff();
        let mut t = Tour::start(showcase_plan(false), 0, &atlas).unwrap();
        t.advance(0.5, &atlas);
        assert!(matches!(t.phase(), Phase::Moving { hop: 1, .. }));
        assert!(t.demand().0 >= 1);
        assert!(t.demand().1 <= 4_096);
        t.take_control();
        assert_eq!(t.phase(), Phase::Paused);
        assert_eq!(t.current(), Some(0));
        assert_eq!(t.actions(), (1, 1));
        assert_eq!(t.demand(), (0, 0));
        assert_eq!(t.next_wake(), None);
        t.advance(10.0, &atlas);
        assert_eq!(t.phase(), Phase::Paused);
        t.resume(&atlas);
        t.advance(2.0, &atlas);
        assert_eq!(t.current(), Some(2));
        assert_eq!(t.return_to_start(&atlas), Ok(0));
        assert_eq!(t.current(), Some(0));
        assert_eq!(t.demand(), (0, 0));
        assert_eq!(t.next_wake(), None);
    }

    #[test]
    fn private_offline_and_revoked_subjects_never_become_the_next_target() {
        let mut atlas = showoff();
        let mut t = Tour::start(showcase_plan(true), 0, &atlas).unwrap();
        assert_eq!(t.current(), Some(2));
        atlas.revoked.push(3);
        for _ in 0..10 {
            t.advance(2.0, &atlas);
        }
        assert_eq!(t.visited(), &[2, 1]);
        assert_eq!(t.skipped(), &[4, 3, 5]);
        assert_eq!(t.phase(), Phase::Done);
        assert_eq!(atlas.name(4), "a private subject");
        assert_eq!(t.demand(), (0, 0));
    }
}
