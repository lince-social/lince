//! Comparisons under identical external events and independent observations.
pub mod bridge;
pub mod chair;
pub mod portable;
pub mod study;

use super::goals::{Constraint, Target, Unit, Verdict};
use super::runtime::{self, Decision, Room, VisitPlan, VisitTrial, Will};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaterPolicy {
    Wait,
    PumpNow,
    Reconsider,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tank {
    pub policy: WaterPolicy,
    pub rain_l: u8,
    pub at_60_l: u8,
    pub at_90_l: u8,
    pub decisions: [Decision<u8>; 2],
    pub cost: u8,
    pub feasible: bool,
}

/// At t=0 future rain is a forecast. Only the committed gauge value is read at 60 s.
pub fn tank(policy: WaterPolicy, rain_l: u8) -> Result<Tank, String> {
    if rain_l > 6 {
        return Err("inflow outside fixture".into());
    }
    let mut level = 4;
    let mut cost = 0;
    let mut decisions = [Decision::Pass; 2];
    if policy == WaterPolicy::PumpNow {
        decisions[0] = Decision::Apply(2);
        level += 2;
        cost += 1;
    }
    level += rain_l;
    let at_60_l = level;
    if policy == WaterPolicy::Reconsider && level < 6 {
        decisions[1] = Decision::Apply(2);
        level += 2;
        cost += 1;
    }
    Ok(Tank {
        policy,
        rain_l,
        at_60_l,
        at_90_l: level,
        decisions,
        cost,
        feasible: (6..=10).contains(&level),
    })
}

pub fn waiting() -> Result<Vec<Tank>, String> {
    let mut outcomes = Vec::new();
    for rain in [3, 0] {
        for policy in [
            WaterPolicy::Wait,
            WaterPolicy::PumpNow,
            WaterPolicy::Reconsider,
        ] {
            outcomes.push(tank(policy, rain)?);
        }
    }
    Ok(outcomes)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comparison {
    pub actual: Room,
    pub ordinary: Room,
    pub difference_ns: Option<u64>,
    pub replay_equal: bool,
    pub checkpoint_equal: bool,
    /// The exact owner snapshot during the greeting, carried across worker launches.
    pub checkpoint: Vec<u8>,
    pub targets: Vec<Constraint>,
}

impl Comparison {
    /// Score only recorded instants. Every knot and both boundaries must be
    /// present, so a missing sample can never be treated as zero tracking error.
    pub(super) fn track(&mut self, targets: &[Target]) -> bool {
        let samples = &self.actual.visit.samples;
        self.targets = targets
            .iter()
            .enumerate()
            .map(|(index, target)| {
                let mut check = Constraint {
                    name: format!("left angle target {}", index + 1),
                    unit: Unit::Radian,
                    worst: None,
                    at_ns: target.from_ns,
                    verdict: Verdict::Unresolved,
                    source: "left hinge / gravity / committed samples".into(),
                };
                let edges = target.knots.iter().map(|k| k.0).chain([target.through_ns]);
                for t in edges {
                    if samples.binary_search_by_key(&t, |s| s.at_ns).is_err() {
                        check.at_ns = t;
                        return check;
                    }
                }
                let first = samples.partition_point(|s| s.at_ns < target.from_ns);
                for sample in samples[first..]
                    .iter()
                    .take_while(|s| s.at_ns <= target.through_ns)
                {
                    let error = target
                        .at(sample.at_ns)
                        .map(|x| (sample.left.angle - x).abs());
                    let Some(error) = error.filter(|v| v.is_finite()) else {
                        check.worst = None;
                        check.at_ns = sample.at_ns;
                        return check;
                    };
                    if check.worst.is_none_or(|x| error > x) {
                        check.at_ns = sample.at_ns;
                        check.worst = Some(error);
                    }
                }
                if let Some(error) = check.worst {
                    check.verdict = if error <= target.tolerance {
                        Verdict::Pass
                    } else {
                        Verdict::Fail
                    };
                }
                check
            })
            .collect();
        self.targets.iter().all(|c| c.verdict == Verdict::Pass)
    }
}

const GREETING_CHECKPOINT_NS: u64 = 3_150_000_000;

pub fn compare(will: Will, plan: VisitPlan) -> Result<Comparison, String> {
    compare_from(will, plan, None)
}

pub(super) fn compare_from(
    will: Will,
    plan: VisitPlan,
    restart: Option<&[u8]>,
) -> Result<Comparison, String> {
    let mut fork = VisitTrial::with_plan(will, plan.clone())?;
    fork.advance_to(plan.end_ns.min(GREETING_CHECKPOINT_NS))?;
    let checkpoint = fork.save()?;
    let snapshot = restart.unwrap_or(&checkpoint);
    if snapshot != checkpoint.as_slice() {
        return Err("saved checkpoint does not match this visit prefix".into());
    }
    let uninterrupted = fork.finish()?;
    let restored = VisitTrial::reopen(snapshot)?.finish()?;
    let checkpoint_equal = restored == uninterrupted;
    let actual = if restart.is_some() {
        restored
    } else {
        uninterrupted
    };
    let replay = actual.visit.replay()?;
    let ordinary = actual.visit.ordinary()?;
    Ok(Comparison {
        difference_ns: actual.visit.first_difference(&ordinary.visit),
        checkpoint_equal,
        checkpoint,
        targets: vec![],
        replay_equal: replay.visit.samples == actual.visit.samples
            && replay.left == actual.left
            && replay.right == actual.right
            && replay.work_j == actual.work_j
            && replay.matched_cycles == actual.matched_cycles
            && replay.synchronous == actual.synchronous,
        actual,
        ordinary,
    })
}

pub fn room(will: Will) -> Result<Comparison, String> {
    compare(will, runtime::VisitPlan::for_will(will))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pass_is_an_economical_choice_until_the_forecast_fails() {
        let t = waiting().unwrap();
        assert_eq!((t[0].at_90_l, t[0].cost), (7, 0));
        assert!(t[1].feasible && t[1].cost > t[0].cost);
        assert!(!t[3].feasible);
        assert!(t[5].feasible);
        assert_eq!(t[5].decisions, [Decision::Pass, Decision::Apply(2)]);
    }
}

/// Owner-authorized furnishings are imported as lots into an already constructed room.
/// The visitor and the chair's load are temporary external inputs. Their mass is not stock.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Furnishing {
    pub lot: u64,
    pub name: String,
    pub at_m: [f64; 3],
    pub grams: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Household {
    pub site: super::site::Report,
    pub index: usize,
    pub inventory: Vec<Furnishing>,
    pub ledger: super::site::Ledger,
    pub visit: Comparison,
    pub chair: chair::Comparison,
    pub clock: super::wind::Clock,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timeline: Vec<OccupiedSample>,
    pub steps: u64,
    pub feasible: bool,
}

pub fn furnished_stock(
    study: &super::site::Study,
    plan: &super::site::Plan,
) -> Result<(super::site::Ledger, Vec<Furnishing>), String> {
    use super::site::stock::{Boundary, Change, Component, Lot, Product};
    let mut ledger = plan.ledger.clone();
    let beam = plan.members.first().ok_or("No installed support")?;
    let house = ledger.lot(beam.lot).ok_or("Beam lot missing")?.at;
    let [x, y] = plan.layout.site;
    let floor = plan
        .panels
        .iter()
        .find(|p| p.name == "Floor")
        .ok_or("Missing finished floor")?
        .centre_m[2];
    let mut inventory = Vec::new();
    let mut outputs = Vec::new();
    let items = [
        ("Clock", 2_000, [0.5, 0.3, 1.8]),
        ("Left pendulum", 1_000, [1.5, 0.3, 2.0]),
        ("Right pendulum", 1_000, [2.5, 0.3, 2.0]),
        ("Lamp and controller", 500, [3.5, 0.3, 1.8]),
        ("Chair frame", 6_000, [2.0, 1.5, 0.0]),
        ("Seat ballast", 2_000, [2.0, 1.5, 0.3]),
        ("Outriggers", 2 * 300, [3.5, 1.8, 0.0]),
        ("Rubber feet", 4 * 50, [3.5, 2.0, 0.0]),
        ("Stiffeners", 2 * 200, [3.5, 2.2, 0.0]),
    ];
    for (i, (name, grams, [e, n, h])) in items.into_iter().enumerate() {
        let lot = 1_000_000 + i as u64;
        let (east, north) = if plan.layout.rotated {
            (3. - n, e)
        } else {
            (e, n)
        };
        let at_m = [x as f64 + east, y as f64 + north, floor + h];
        inventory.push(Furnishing {
            name: name.into(),
            lot,
            at_m,
            grams,
        });
        let component = if name == "Rubber feet" {
            Component::Rubber
        } else {
            Component::Metal
        };
        outputs.push(Product {
            lot: Lot::single(lot, name, house, component, grams),
            from: Vec::new(),
        });
    }
    let now = plan.duration_s;
    let shipment = 1_000_000;
    let change = Change {
        transaction: shipment,
        holder: 1,
        geometry: study.registration.revision,
        until_s: now.checked_add(1).ok_or("Shipment expiry")?,
        inputs: Vec::new(),
        outputs,
        boundary: Boundary::Import { shipment },
    };
    ledger.reserve(ledger.revision(), now, change.clone())?;
    ledger.commit(&change, study.registration.revision, now)?;
    ledger.audit()?;
    Ok((ledger, inventory))
}

/// Dedicated scope for the explicit import, distinct from the local-material-only plans.
pub fn household(study: &super::site::Study, stop: impl Fn() -> bool) -> Result<Household, String> {
    household_from(study, stop, None, u64::MAX)
}

pub(super) fn household_from(
    study: &super::site::Study,
    stop: impl Fn() -> bool,
    restart: Option<&[u8]>,
    material_limit: u64,
) -> Result<Household, String> {
    let site = super::site::run_budgeted(study, &stop, material_limit)?;
    let index = *site
        .frontier
        .first()
        .ok_or("No feasible site for an occupied room")?;
    let plan = &site.alternatives[index];
    let (ledger, inventory) = furnished_stock(study, plan)?;
    if ledger.drawn_g()? > material_limit {
        return Err("furnishing exceeds material reservation".into());
    }
    let occupied = rehearse(&inventory, site.expanded, restart, stop)?;
    Ok(Household {
        site,
        index,
        inventory,
        ledger,
        visit: occupied.visit,
        chair: occupied.chair,
        clock: occupied.clock,
        timeline: occupied.timeline,
        steps: occupied.steps,
        feasible: occupied.feasible,
    })
}

/// One time coordinate for the clock and the two receiver branches.
/// Only actual solver observations are joined. There is no interpolation.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct OccupiedSample {
    pub at_ns: u64,
    pub clock_frame_rad: f64,
    pub clock_bob_rad: f64,
    pub clock_reference_rad: f64,
    pub actual: runtime::Sample,
    pub ordinary: runtime::Sample,
}

struct Occupied {
    visit: Comparison,
    chair: chair::Comparison,
    clock: super::wind::Clock,
    timeline: Vec<OccupiedSample>,
    steps: u64,
    feasible: bool,
}

fn synchronize(
    visit: &Comparison,
    clock: &super::wind::Clock,
) -> Result<Vec<OccupiedSample>, String> {
    let actual = &visit.actual.visit;
    let ordinary = &visit.ordinary.visit;
    let mut timeline = Vec::new();
    for &(at_ns, clock_frame_rad, clock_bob_rad, clock_reference_rad) in &clock.trace {
        if at_ns > actual.plan.end_ns {
            break;
        }
        let sample = |trace: &runtime::Visit| {
            trace
                .samples
                .binary_search_by_key(&at_ns, |s| s.at_ns)
                .map(|i| trace.samples[i])
                .map_err(|_| "A clock reading has no matching receiver observation")
        };
        timeline.push(OccupiedSample {
            at_ns,
            clock_frame_rad,
            clock_bob_rad,
            clock_reference_rad,
            actual: sample(actual)?,
            ordinary: sample(ordinary)?,
        });
    }
    if !timeline.iter().any(|s| {
        s.at_ns == GREETING_CHECKPOINT_NS
            && s.actual.delivered
            && s.actual.visible
            && !s.actual.firmware
            && !s.ordinary.delivered
    }) || !timeline.iter().any(|s| {
        s.at_ns == 4_000_000_000 && s.actual.firmware && s.actual.delivered && s.ordinary.delivered
    }) {
        return Err("The active greeting or ordinary firmware handoff is missing".into());
    }
    Ok(timeline)
}

fn rehearse(
    inventory: &[Furnishing],
    expanded: usize,
    restart: Option<&[u8]>,
    stop: impl Fn() -> bool,
) -> Result<Occupied, String> {
    if stop() {
        return Err("Arrivals cancelled".into());
    }
    let mut input = VisitPlan::for_will(Will::Welcome);
    let mass = |name: &str| {
        inventory
            .iter()
            .find(|f| f.name == name)
            .map(|f| f.grams)
            .ok_or("Missing fixture")
    };
    if mass("Clock")? != 2_000
        || mass("Lamp and controller")? != 500
        || mass("Left pendulum")? != mass("Right pendulum")?
        || mass("Chair frame")? + mass("Seat ballast")? != 8000
    {
        return Err("The room requires different mass properties".into());
    }
    input.model.mass_kg = mass("Left pendulum")? as f64 / 1_000.;
    let visit = compare_from(Will::Welcome, input, restart)?;
    let clock = super::wind::clock_at(false, Some(GREETING_CHECKPOINT_NS))?;
    let timeline = synchronize(&visit, &clock)?;
    if stop() {
        return Err("Chair trial cancelled".into());
    }
    // Compare a private repair branch against unchanged furniture. The chair's transfer
    // function assumes a mass-neutral swap. Spare counts are derived from received lots.
    let chair = chair::with_stock(chair::Spares {
        outriggers: (mass("Outriggers")? / 300)
            .try_into()
            .map_err(|_| "outrigger count")?,
        rubber_feet: (mass("Rubber feet")? / 50)
            .try_into()
            .map_err(|_| "foot count")?,
        stiffeners: (mass("Stiffeners")? / 200)
            .try_into()
            .map_err(|_| "stiffener count")?,
    })?;
    let steps = (expanded as u64)
        .checked_add(chair.simulated_steps)
        .and_then(|n| n.checked_add(8 * (visit.actual.visit.plan.end_ns / 1_000_000)))
        .and_then(|n| n.checked_add(clock.simulated_steps))
        .ok_or("Occupied trial step count overflow")?;
    let active = &visit.actual.visit;
    let ordinary = &visit.ordinary.visit;
    let feasible = visit.replay_equal
        && visit.checkpoint_equal
        && visit.actual.goal_met()
        && visit.difference_ns == Some(2_700_000_000)
        && active.impulses == 1
        && active.override_edges.len() == 8
        && ordinary.impulses == 0
        && ordinary.evaluations == 0
        && ordinary.log.is_empty()
        && ordinary.override_edges.is_empty()
        && active.samples.len() == ordinary.samples.len()
        && active
            .samples
            .iter()
            .zip(&ordinary.samples)
            .all(|(on, off)| on.at_ns == off.at_ns && on.right == off.right)
        && clock.working
        && chair.feasible;
    Ok(Occupied {
        visit,
        chair,
        clock,
        timeline,
        steps,
        feasible,
    })
}

impl Household {
    /// Check the occupied portion against the selected site and its actual
    /// imported lots. Site geometry is checked by the site owner separately.
    pub fn verify_occupancy(&self, study: &super::site::Study) -> Result<(), String> {
        if self.site.frontier.first() != Some(&self.index) || !self.feasible {
            return Err("Occupied room is not the selected feasible plan".into());
        }
        let plan = self
            .site
            .alternatives
            .get(self.index)
            .ok_or("Missing occupied site")?;
        let (ledger, items) = furnished_stock(study, plan)?;
        if ledger != self.ledger || super::encode(&items)? != super::encode(&self.inventory)? {
            return Err("Furnishing identity or stock changed".into());
        }
        let fresh = rehearse(
            &items,
            self.site.expanded,
            Some(&self.visit.checkpoint),
            || false,
        )?;
        let expected = (&fresh.visit, &fresh.clock, &fresh.chair, &fresh.timeline);
        let offered = (&self.visit, &self.clock, &self.chair, &self.timeline);
        if !fresh.feasible
            || self.steps != fresh.steps
            || super::fingerprint(&expected, 32 << 20)? != super::fingerprint(&offered, 32 << 20)?
        {
            return Err(
                "Clock, chair, paired visit or checkpoint differs from owner replay".into(),
            );
        }
        // Fork before the first entry, remove only the controller and
        // continue the original external event stream. A restart in the
        // middle of a greeting would retain an already delivered impulse.
        let trace = &fresh.visit.actual.visit;
        let mut before = VisitTrial::with_plan(Will::Welcome, trace.plan.clone())?;
        before.advance_to(2_699_000_000)?;
        let mut passive = VisitTrial::reopen(&before.save()?)?;
        passive.release();
        let off = passive.finish()?;
        if off.visit.samples != fresh.visit.ordinary.visit.samples
            || !off.visit.log.is_empty()
            || off.visit.energy_j != fresh.visit.ordinary.visit.energy_j
            || trace.first_difference(&off.visit) != fresh.visit.difference_ns
        {
            return Err("Pre-entry counterfactual disagrees with ordinary receiver replay".into());
        }
        Ok(())
    }
}
