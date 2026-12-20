//! A loaded controller study is an inert proposal. This crate can bind
//! only the simulator and a read-only observation sink. A local board
//! session belongs to the device service and cannot accept this request.
#[path = "../../ailuros/firmware/c3/src/motion.rs"]
pub mod core;
pub mod odometry;
use self::core::{Limits, Mode, Observation, Owner, Pair, Request};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutePoint {
    pub delivered: u64,
    pub issued: u64,
    pub until: u64,
    pub forward_mm_s: f64,
    pub yaw_rad_s: f64,
    pub requester: String,
}
impl RoutePoint {
    pub fn parse(text: &str) -> Result<Vec<Self>, String> {
        let mut points = Vec::new();
        for line in text.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let parts = line.split_whitespace().collect::<Vec<_>>();
            let [at, issued, until, speed, yaw, requester] = parts.as_slice() else {
                return Err(
                    "Enter delivery, issue and end in ns, mm/s, rad/s and requester.".into(),
                );
            };
            let ns = |s: &str| s.parse().map_err(|_| "Use integer request times in ns.");
            let p = Self {
                delivered: ns(at)?,
                issued: ns(issued)?,
                until: ns(until)?,
                forward_mm_s: speed.parse().map_err(|_| "Give speed in mm/s.")?,
                yaw_rad_s: yaw.parse().map_err(|_| "Give steering in rad/s.")?,
                requester: requester.to_string(),
            };
            p.command(1)?;
            points.push(p);
        }
        if points.is_empty()
            || points.len() > 256
            || points.windows(2).any(|w| w[0].delivered >= w[1].delivered)
        {
            return Err("Give 1 to 256 requests in increasing delivery order.".into());
        }
        Ok(points)
    }
    pub fn text(&self) -> String {
        format!(
            "{} {} {} {} {} {}",
            self.delivered,
            self.issued,
            self.until,
            self.forward_mm_s,
            self.yaw_rad_s,
            self.requester
        )
    }
    fn command(&self, sequence: u64) -> Result<Request, String> {
        if self.until <= self.issued
            || !self.forward_mm_s.is_finite()
            || !self.yaw_rad_s.is_finite()
        {
            return Err("Enter finite speeds and a positive request lease.".into());
        }
        let owner = match self.requester.as_str() {
            "workspace" => Owner::Workspace,
            "karma" => Owner::Karma,
            "delegate" => Owner::Delegate,
            _ => return Err("Choose workspace, karma or delegate as simulated requester.".into()),
        };
        Ok(Request {
            owner,
            sequence,
            issued_ns: self.issued,
            until_ns: self.until,
            forward_m_s: 0.001 * self.forward_mm_s,
            yaw_rad_s: self.yaw_rad_s,
        })
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Destination {
    #[default]
    Simulation,
    Monitor,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Tick {
    pub ns: u64,
    pub counts: [i64; 2],
    pub speed: [f64; 2],
    pub current: [f64; 2],
    pub kelvin: [f64; 2],
    pub at: [f64; 2],
    pub goal: [f64; 2],
    pub filtered: [f64; 2],
    pub duty: [f64; 2],
    pub error: [f64; 2],
    pub saturated: [bool; 2],
    pub missed: u64,
    pub state: String,
    pub reason: Option<String>,
    pub request_age: Option<u64>,
    pub sensor_age: Option<u64>,
    pub request: Option<String>,
    pub refused: bool,
}
impl Tick {
    pub fn line(&self) -> String {
        format!(
            "{} ns · {} · {} · {}\nRequest {} · age {:?} ns · observation age {:?} ns\nCounts {:?} · measured {:.5?} rad/s · filtered {:.5?} · target {:.5?} · error {:.5?}\nDuty {:.6?} · saturated {:?} · missed {} · {:.5?} A · {:.5?} K · position {:.5?} m",
            self.ns,
            self.state,
            self.reason.as_deref().unwrap_or("no trip"),
            if self.refused {
                "request rejected"
            } else {
                "simulation"
            },
            self.request.as_deref().unwrap_or("no new request"),
            self.request_age,
            self.sensor_age,
            self.counts,
            self.speed,
            self.filtered,
            self.goal,
            self.error,
            self.duty,
            self.saturated,
            self.missed,
            self.current,
            self.kelvin,
            self.at
        )
    }
}

pub struct VirtualPair {
    controller: Pair,
    identity: u64,
    destination: Destination,
    sequence: u64,
}
impl VirtualPair {
    pub fn new(l: Limits, end: u64) -> Result<Self, String> {
        let mut controller = Pair::new(l);
        controller
            .enable(0, end, l.identity)
            .map_err(|r| format!("Simulation limits · {r:?}"))?;
        Ok(Self {
            controller,
            identity: l.identity,
            destination: Destination::Simulation,
            sequence: 0,
        })
    }
    pub fn monitor(&mut self) {
        self.destination = Destination::Monitor;
    }
    pub fn destination(&self) -> Destination {
        self.destination
    }
    pub fn replace(&mut self, settings: Limits) {
        self.controller = Pair::new(settings);
        self.identity = settings.identity;
        self.destination = Destination::Simulation;
        self.sequence = 0;
    }
    pub fn supervise(&mut self, ns: u64) -> Option<core::Reason> {
        self.controller
            .supervise(ns)
            .and_then(|output| output.reason)
    }
    pub fn trip(&mut self, at: u64, cause: core::Reason) {
        self.controller.trip(at, cause);
    }
    pub fn update(
        &mut self,
        ns: u64,
        observation: Observation,
        counts: [i64; 2],
        proposal: Option<&RoutePoint>,
    ) -> Result<Tick, String> {
        if observation.identity != self.identity {
            self.trip(ns, core::Reason::WrongPod)
        }
        let request = proposal
            .map(|p| {
                self.sequence = self.sequence.saturating_add(1);
                p.command(self.sequence)
            })
            .transpose()?;
        let applied = self.controller.update(ns, Some(observation), request);
        let refused = proposal.is_some() && applied.mode != Mode::Following;
        Ok(Tick {
            ns,
            counts,
            speed: observation.wheel_rad_s,
            current: observation.current_a,
            kelvin: observation.temperature_k,
            at: observation.location_m,
            goal: applied.goal,
            filtered: applied.filtered,
            duty: applied.duty,
            error: applied.error,
            saturated: applied.saturated,
            missed: applied.skipped,
            state: format!("{:?}", applied.mode),
            reason: applied.reason.map(|r| format!("{r:?}")),
            request_age: applied.command_age_ns,
            sensor_age: applied.observation_age_ns,
            request: proposal.map(RoutePoint::text),
            refused,
        })
    }
}
