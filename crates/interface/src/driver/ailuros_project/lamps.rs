//! The lamps of the room: the [blinking lamp](../../../../../institute/trails/ailuros/Blink.lingua)
//! solved as a circuit, and its timed behavior on the kernel's event agenda.
//!
//! **A copy is one lamp.** Each copy the room places owns one [`Lamp`]. While it runs **in
//! detail** the native solver integrates its circuit — an inverting Schmitt trigger whose feedback
//! through R1 and C1 makes the oscillation — and its light changes when the capacitor crosses a
//! threshold: nothing but the circuit decides when. The trigger is the mixed-signal capability of
//! [`lince_mixed_signal::trigger`], expanded from its own `ailuros.behavior/1` definition and
//! supplied by the lamp's 5 V battery, so the battery's demand is the trigger's output current
//! counted once; the light is the synthetic LED read as a current indicator. While it runs
//! **timed** it is one armed timer on [`Agenda`]: an edge is processed only when it is due, and
//! between deadlines nothing runs.
//! `Active solvers` is the number of copies in detail, and `Edge count` the number of light
//! changes the copies actually emitted — the initial display and the frames drawn are not changes.
//!
//! **Phase carries across a switch.** Going timed, the next deadline comes from the capacitor's
//! actual voltage: `τ ln((5 − V) / (5/3))` while charging and `τ ln(V / (5/3))` while discharging.
//! Going back to detail, the voltage is rebuilt from the time `u` spent in the current half-cycle:
//! `5 − (10/3) e^(−u/τ)` while high and `(10/3) e^(−u/τ)` while low, and the timer's pending edge
//! is retired when the solver takes ownership.

use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::world::World;
use lince_kernel::agenda::{Agenda, Job};
use lince_mixed_signal::behavior::{Analysis, Inputs, OccurrenceKey};
use lince_mixed_signal::trigger::{self, Cause, Input, Level, Trigger};
use lince_network_solver::{Element, Group, Model, groups};
use lince_wire::stepping::Stamp;

use lince_ailuros_project::power::{self, Accounting, Question};

use super::Shared;

/// The trigger output: the 5 V rail while high, the return while low.
const Q: u64 = 1;
/// The capacitor.
const SENSE: u64 = 2;
const ANODE: u64 = 3;
const RET: u64 = 0;
/// The battery's positive terminal, the trigger's supply.
const VCC: u64 = 4;
/// The 5 V battery from VCC to RET.
const BATTERY: u64 = 0;
const R1: u64 = 1;
const C1: u64 = 2;
const R2: u64 = 3;
const LED: u64 = 4;
/// The trigger switches Q low on the rising crossing of 10/3 V…
const UPPER: f64 = 10. / 3.;
/// …and high on the falling crossing of 5/3 V.
const LOWER: f64 = 5. / 3.;
const RAIL: f64 = 5.;
/// The agenda source of the lamps' own edges: scheduled, never [`lince_wire::stepping::SOURCE_INPUT`].
const SOURCE: u32 = 1;
/// The one timer each lamp arms.
const TIMER: u16 = 0;

/// The lamp's circuit values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Circuit {
    pub(crate) r1_ohms: f64,
    pub(crate) c1_farads: f64,
    pub(crate) r2_ohms: f64,
}

impl Circuit {
    /// The values `Blink.lingua` gives: each half-cycle lasts `τ ln 2`, about 500 ms.
    pub(crate) const BLINK: Circuit = Circuit {
        r1_ohms: 72_134.752,
        c1_farads: 10e-6,
        r2_ohms: 300.,
    };

    /// `τ = R1 C1`, ns.
    fn tau_ns(&self) -> f64 {
        self.r1_ohms * self.c1_farads * 1e9
    }

    /// One half-cycle of the circuit, `τ ln 2`, ns.
    pub(crate) fn half_ns(&self) -> f64 {
        self.tau_ns() * std::f64::consts::LN_2
    }

    /// The solved circuit with the capacitor at `sense` volts and Q `high`, and its trigger
    /// attached.
    fn group(&self, sense: f64, high: bool, authority: u64) -> Result<(Group, Trigger), String> {
        let definition = trigger::blink_definition(Input::Continuous);
        let key = OccurrenceKey {
            occurrence: "lamp".to_owned(),
            ports: vec![VCC, RET, SENSE, Q],
            first_private_node: VCC + 1,
            first_element: LED + 1,
        };
        let expansion = definition
            .expand(&key, &Inputs::new(&definition, 1, Analysis::Transient))
            .map_err(|e| format!("the lamp's trigger does not expand: {e}"))?;
        let bound = expansion
            .trigger
            .clone()
            .ok_or_else(|| "the lamp's trigger did not expand".to_owned())?;
        let mut parts = vec![
            Element {
                id: BATTERY,
                a: VCC,
                b: RET,
                model: Model::Voltage { volts: RAIL },
            },
            Element {
                id: R1,
                a: Q,
                b: SENSE,
                model: Model::Resistor {
                    ohms: self.r1_ohms,
                },
            },
            Element {
                id: C1,
                a: SENSE,
                b: RET,
                model: Model::Capacitor {
                    farads: self.c1_farads,
                    initial_volts: sense,
                },
            },
            Element {
                id: R2,
                a: Q,
                b: ANODE,
                model: Model::Resistor {
                    ohms: self.r2_ohms,
                },
            },
            Element {
                id: LED,
                a: ANODE,
                b: RET,
                model: trigger::led(),
            },
        ];
        parts.extend(expansion.elements);
        let mut group = groups(authority, 1, &parts, &[RET])
            .map_err(|e| format!("the lamp circuit does not solve: {e:?}"))?
            .into_iter()
            .next()
            .ok_or_else(|| "the lamp circuit has no group".to_owned())?;
        let level = if high { Level::High } else { Level::Low };
        let trigger = Trigger::resume(bound, &mut group, level)
            .map_err(|e| format!("the lamp's trigger cannot drive: {e:?}"))?;
        Ok((group, trigger))
    }

    /// The time left in the current half-cycle when the capacitor is at `sense` volts, ns.
    fn remaining_ns(&self, sense: f64, high: bool) -> f64 {
        let ratio = if high {
            (RAIL - sense) / LOWER
        } else {
            sense / LOWER
        };
        (self.tau_ns() * ratio.max(1.).ln()).max(0.)
    }

    /// The capacitor's voltage `elapsed` ns into a half-cycle, on this orbit.
    fn voltage_after(&self, elapsed_ns: f64, high: bool) -> f64 {
        let decay = (-elapsed_ns.max(0.) / self.tau_ns()).exp();
        if high {
            RAIL - UPPER * decay
        } else {
            UPPER * decay
        }
    }
}

/// What runs a lamp now.
enum Behavior {
    /// The circuit, solved: its group, its trigger, and the program instant the group's own time
    /// zero stands for.
    Detailed {
        group: Box<Group>,
        trigger: Box<Trigger>,
        origin_ns: u64,
    },
    /// The timed light: the instant of its next edge and the agenda generation that edge carries.
    Timed { due_ns: u64, generation: u32 },
    /// Its supply is cut: dark, no circuit, no timer, nothing pending (Blink, Isolation).
    Unpowered,
}

/// One copy's lamp.
struct Lamp {
    behavior: Behavior,
    /// Whether the light is on: in detail, the LED read as a current indicator (lit above 5 mA,
    /// [`trigger::lit`]); timed, the timer's own state.
    on: bool,
    /// Light changes this lamp emitted.
    edges: u32,
    /// The instant this lamp started, and the generation its next timer takes.
    started_ns: u64,
    generations: u32,
}

/// Every lamp of one room, one agenda and the counts the Castle shows.
pub(crate) struct Lamps {
    circuit: Circuit,
    /// The timed half-period: the circuit's `τ ln 2` rounded to the millisecond, as the timed
    /// alternative proposes it.
    half_ns: u64,
    lamps: Vec<Lamp>,
    agenda: Agenda,
    /// Agenda entries processed: due edges, and retired entries dropped at the head.
    events: u64,
    /// Integration steps the solver took for the lamps in detail.
    steps: u64,
    /// Where the lamps were last advanced to.
    at_ns: u64,
    /// The room's power accounting (12): a lamp in detail is an electrical load; a timed lamp's
    /// whole-cycle energy is counted once by the interval model the moment it takes over, and the
    /// electrical load leaves at the same moment.
    accounting: Accounting,
}

impl Lamps {
    pub(crate) fn new(circuit: Circuit) -> Lamps {
        Lamps {
            circuit,
            half_ns: ((circuit.half_ns() / 1e6).round() * 1e6) as u64,
            lamps: Vec::new(),
            agenda: Agenda::default(),
            events: 0,
            steps: 0,
            at_ns: 0,
            accounting: Accounting::new(),
        }
    }

    /// The accounting's name for lamp `index`.
    fn object(index: usize) -> String {
        format!("copy {}", index + 1)
    }

    /// One whole cycle of this circuit, analytically ([`power::lamp_energy`]): the LED branch at
    /// `(5 V − 2 V) / R2` for one half-period, and C1 charged from 5/3 V to 10/3 V at the source.
    fn cycle_energy(&self) -> lince_ailuros_project::objects::Quantity {
        power::lamp_energy(
            1,
            RAIL,
            (RAIL - 2.0) / self.circuit.r2_ohms,
            self.half_ns as f64 / 1e9,
            self.circuit.c1_farads,
            LOWER,
            UPPER,
        )
    }

    /// The interval model takes lamp `index` over: its cycle energy counted once, its electrical
    /// load removed.
    fn interval_takes_over(&mut self, index: usize) -> Result<(), String> {
        let energy = self.cycle_energy();
        self.accounting
            .adopt_interval(&Self::object(index), energy)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// The room's accounting, as `Lamp power` reads it: loads in detail, estimates counted once.
    pub(crate) fn accounting(&self) -> &Accounting {
        &self.accounting
    }

    /// What can be said of lamp `index`'s power, question by question: whole-cycle energy from
    /// the interval model of a timed lamp, the circuit's own demand for a lamp in detail, and for
    /// a question the interval model cannot answer, the model it would need. Never a zero for a
    /// missing answer.
    pub(crate) fn power_text(&self, index: usize) -> String {
        let object = Self::object(index);
        match self.lamps.get(index).map(|l| &l.behavior) {
            None => format!("there is no lamp {}", index + 1),
            Some(Behavior::Unpowered) => format!("{object} · unpowered · nothing counted · 0 mA"),
            Some(Behavior::Detailed { .. }) => format!(
                "{object} · detailed circuit, counted as an electrical load · battery {:.3} mA now · \
                 no interval estimate counted",
                self.supply_amps(index).unwrap_or(f64::NAN) * 1e3
            ),
            Some(Behavior::Timed { .. }) => {
                let answers: Vec<String> = [
                    ("cycle energy", Question::CycleEnergy),
                    ("startup", Question::Startup),
                    ("interrupted cycle", Question::InterruptedCycle),
                    ("peak demand", Question::PeakDemand),
                    ("shared rail", Question::SharedRail),
                ]
                .into_iter()
                .map(|(name, question)| match self.accounting.ask(&object, question) {
                    Ok(q) => format!("{name} {:.6} mJ per cycle, counted once", q.value * 1e3),
                    Err(e) => format!("{name}: {e}"),
                })
                .collect();
                format!("{object} · timed light · {}", answers.join(" · "))
            }
        }
    }

    /// A new lamp in detail at `now`: Q high and the capacitor at 5/3 V, so it begins on.
    pub(crate) fn add(&mut self, now: u64) -> Result<usize, String> {
        let index = self.lamps.len();
        let (group, trigger) = self.circuit.group(LOWER, true, 13 + index as u64)?;
        self.accounting.add_electrical(&Self::object(index));
        self.lamps.push(Lamp {
            behavior: Behavior::Detailed {
                group: Box::new(group),
                trigger: Box::new(trigger),
                origin_ns: now,
            },
            on: true,
            edges: 0,
            started_ns: now,
            generations: 0,
        });
        Ok(index)
    }

    /// A new lamp on the timed behavior at `now`: on, with its first edge one half-period later.
    pub(crate) fn add_timed(&mut self, now: u64) -> usize {
        let index = self.lamps.len();
        self.lamps.push(Lamp {
            behavior: Behavior::Timed {
                due_ns: now,
                generation: 0,
            },
            on: true,
            edges: 0,
            started_ns: now,
            generations: 0,
        });
        self.arm(index, now.saturating_add(self.half_ns));
        // A copy placed timed is the interval model's from its start: counted once, no load.
        self.accounting.release(&Self::object(index), false);
        let _ = self.interval_takes_over(index);
        index
    }

    /// One more lamp for a copy placed at `now`: timed when the room's behavior is pinned to the
    /// timed light, and in detail otherwise.
    pub(crate) fn place_at(&mut self, now: u64, timed: bool) -> Result<usize, String> {
        if timed {
            Ok(self.add_timed(now))
        } else {
            self.add(now)
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.lamps.len()
    }

    /// The lamps from `len` on go, for copies that were never placed (a later lamp or the scene
    /// edit was refused). A timer one of them armed is dropped when it comes due: no lamp holds
    /// its index, or the lamp that does holds a timer of its own with its own deadline.
    pub(crate) fn retire_from(&mut self, len: usize) {
        for index in len..self.lamps.len() {
            self.accounting.release(&Self::object(index), false);
        }
        self.lamps.truncate(len);
    }

    /// Lamps solved in detail: one electrical group each.
    pub(crate) fn solvers(&self) -> usize {
        self.lamps
            .iter()
            .filter(|l| matches!(l.behavior, Behavior::Detailed { .. }))
            .count()
    }

    /// Whether lamp `index` is solved in detail.
    pub(crate) fn detailed(&self, index: usize) -> Option<bool> {
        self.lamps
            .get(index)
            .map(|l| matches!(l.behavior, Behavior::Detailed { .. }))
    }

    pub(crate) fn edges(&self, index: usize) -> Option<u32> {
        self.lamps.get(index).map(|l| l.edges)
    }

    pub(crate) fn total_edges(&self) -> u64 {
        self.lamps.iter().map(|l| u64::from(l.edges)).sum()
    }

    pub(crate) fn on(&self, index: usize) -> Option<bool> {
        self.lamps.get(index).map(|l| l.on)
    }

    pub(crate) fn events(&self) -> u64 {
        self.events
    }

    pub(crate) fn steps(&self) -> u64 {
        self.steps
    }

    /// Timers with an edge still pending; a retired generation is not one of them.
    pub(crate) fn live_timers(&self) -> u64 {
        self.agenda.generations().live
    }

    /// Timer generations retired when a solver took a lamp over.
    #[cfg(test)]
    pub(crate) fn cancelled_timers(&self) -> u64 {
        self.agenda.generations().cancelled
    }

    pub(crate) fn at_ns(&self) -> u64 {
        self.at_ns
    }

    /// How long the room has run: from the first copy's start to the last advance.
    pub(crate) fn elapsed_ns(&self) -> u64 {
        self.lamps
            .first()
            .map_or(0, |l| self.at_ns.saturating_sub(l.started_ns))
    }

    /// The capacitor's voltage of a lamp in detail.
    pub(crate) fn sense(&self, index: usize) -> Option<f64> {
        match &self.lamps.get(index)?.behavior {
            Behavior::Detailed { group, .. } => group.volts(SENSE).ok(),
            Behavior::Timed { .. } | Behavior::Unpowered => None,
        }
    }

    /// The battery's demand of a lamp in detail, amperes: the trigger's supply is the only
    /// high-side path, so R1's current is counted once beside the LED's.
    pub(crate) fn supply_amps(&self, index: usize) -> Option<f64> {
        match &self.lamps.get(index)?.behavior {
            Behavior::Detailed { group, .. } => group.amps(BATTERY).ok().map(f64::abs),
            Behavior::Timed { .. } => None,
            // No supply, no demand: the one electrical figure an unpowered lamp states exactly.
            Behavior::Unpowered => Some(0.0),
        }
    }

    /// A request for the internal current of lamp `index`: the battery's demand, which only the
    /// circuit holds. A timed lamp keeps its light, its phase and its next edge and nothing
    /// electrical, so the request is refused — never answered with a guess — until the circuit
    /// is active for that copy (13, `divider_equivalent`: "a closed timed lamp also refuses a
    /// request for internal current until the circuit is active").
    pub(crate) fn internal_current(&self, index: usize) -> Result<f64, String> {
        let lamp = self
            .lamps
            .get(index)
            .ok_or_else(|| format!("there is no lamp copy {}", index + 1))?;
        match &lamp.behavior {
            Behavior::Detailed { group, .. } => group
                .amps(BATTERY)
                .map(f64::abs)
                .map_err(|e| format!("the lamp circuit cannot be read: {e:?}")),
            Behavior::Unpowered => Ok(0.0),
            Behavior::Timed { .. } => Err(format!(
                "copy {} runs as a timed light, which holds its light, phase and next edge but no \
                 current: the internal current is refused until its circuit is active (Run in \
                 detail)",
                index + 1
            )),
        }
    }

    /// When the next light change of lamp `index` is due, for a timed lamp.
    pub(crate) fn due(&self, index: usize) -> Option<u64> {
        match self.lamps.get(index)?.behavior {
            Behavior::Timed { due_ns, .. } => Some(due_ns),
            Behavior::Detailed { .. } | Behavior::Unpowered => None,
        }
    }

    /// How far lamp `index`'s next timed edge is from the uninterrupted timed schedule that
    /// started with it, ns: near zero when the phase continued, up to a half-period when it
    /// restarted.
    pub(crate) fn phase_error_ns(&self, index: usize) -> Option<f64> {
        let lamp = self.lamps.get(index)?;
        let Behavior::Timed { due_ns, .. } = lamp.behavior else {
            return None;
        };
        let expected = lamp.started_ns as f64 + f64::from(lamp.edges + 1) * self.half_ns as f64;
        Some((due_ns as f64 - expected).abs())
    }

    /// The earliest instant a timed lamp is due.
    pub(crate) fn next_due(&self) -> Option<u64> {
        self.lamps
            .iter()
            .filter_map(|l| match l.behavior {
                Behavior::Timed { due_ns, .. } => Some(due_ns),
                Behavior::Detailed { .. } | Behavior::Unpowered => None,
            })
            .min()
    }

    /// Arms lamp `index`'s timer at `due` with a fresh generation.
    fn arm(&mut self, index: usize, due: u64) {
        let lamp = &mut self.lamps[index];
        lamp.generations = lamp.generations.wrapping_add(1);
        let generation = lamp.generations;
        lamp.behavior = Behavior::Timed {
            due_ns: due,
            generation,
        };
        self.agenda.push(
            Stamp::new(due, 0, SOURCE),
            index as u32,
            Job::Fire {
                timer: TIMER,
                generation,
            },
            None,
        );
    }

    /// Every lamp advanced to `now`; the light changes emitted on the way.
    pub(crate) fn advance(&mut self, now: u64) -> Result<u64, String> {
        let mut emitted = 0;
        for lamp in &mut self.lamps {
            let Behavior::Detailed {
                group,
                trigger,
                origin_ns,
            } = &mut lamp.behavior
            else {
                continue;
            };
            let target = now.saturating_sub(*origin_ns);
            if group.time_ns() >= target {
                continue;
            }
            // The trigger switches on the next microstep of each crossing it locates; the
            // capacitor's charge carries.
            let run = trigger
                .run_to(group, target)
                .map_err(|e| format!("the lamp circuit stopped solving: {e:?}"))?;
            self.steps += run.steps;
            let crossings = run
                .edges
                .iter()
                .filter(|e| e.cause == Cause::Crossing)
                .count() as u32;
            lamp.edges += crossings;
            emitted += u64::from(crossings);
            lamp.on = trigger::lit(
                group
                    .amps(LED)
                    .map_err(|e| format!("the LED cannot be read: {e:?}"))?,
            );
        }
        while let Some(head) = self.agenda.peek().copied() {
            if head.stamp.time > now {
                break;
            }
            let _ = self.agenda.pop();
            self.events += 1;
            let index = head.node as usize;
            let Job::Fire { generation, .. } = head.job else {
                continue;
            };
            let Some(lamp) = self.lamps.get_mut(index) else {
                continue;
            };
            // A retired or superseded generation is dropped here and changes nothing.
            let Behavior::Timed {
                due_ns,
                generation: live,
            } = lamp.behavior
            else {
                continue;
            };
            if live != generation || due_ns != head.stamp.time {
                continue;
            }
            lamp.on = !lamp.on;
            lamp.edges += 1;
            emitted += 1;
            let next = due_ns.saturating_add(self.half_ns);
            lamp.behavior = Behavior::Timed {
                due_ns: next,
                generation,
            };
            self.agenda.push(
                Stamp::new(next, 0, SOURCE),
                head.node,
                Job::Fire {
                    timer: TIMER,
                    generation,
                },
                Some(head.id),
            );
        }
        self.at_ns = self.at_ns.max(now);
        Ok(emitted)
    }

    /// Lamp `index` goes timed at `now`, its next deadline derived from the capacitor's actual
    /// voltage. Its group is released. A lamp already timed is left as it is.
    pub(crate) fn time(&mut self, index: usize, now: u64) -> Result<(), String> {
        self.advance(now)?;
        let (sense, high) = match self.lamps.get(index).map(|l| &l.behavior) {
            Some(Behavior::Detailed { group, trigger, .. }) => (
                group
                    .volts(SENSE)
                    .map_err(|e| format!("the capacitor cannot be read: {e:?}"))?,
                trigger.output() == Some(Level::High),
            ),
            Some(Behavior::Timed { .. } | Behavior::Unpowered) => return Ok(()),
            None => return Err(format!("there is no lamp {}", index + 1)),
        };
        let remaining = self.circuit.remaining_ns(sense, high);
        self.lamps[index].on = high;
        self.arm(index, now.saturating_add(remaining.round() as u64));
        self.interval_takes_over(index)
    }

    /// Lamp `index` goes into detail at `now`: the capacitor's voltage is rebuilt from the time
    /// spent in the current half-cycle and the timer's pending edge is retired. Returns the
    /// rebuilt voltage. A lamp already in detail is left as it is.
    pub(crate) fn detail(&mut self, index: usize, now: u64) -> Result<f64, String> {
        self.advance(now)?;
        let (due, generation, on) = match self.lamps.get(index) {
            Some(Lamp {
                behavior: Behavior::Timed { due_ns, generation },
                on,
                ..
            }) => (*due_ns, *generation, *on),
            Some(Lamp {
                behavior: Behavior::Unpowered,
                ..
            }) => {
                return Err(format!(
                    "copy {} has no power: restore its supply before running it in detail",
                    index + 1
                ));
            }
            Some(_) => {
                return self
                    .sense(index)
                    .ok_or_else(|| "the capacitor cannot be read".to_owned());
            }
            None => return Err(format!("there is no lamp {}", index + 1)),
        };
        let remaining = due.saturating_sub(now) as f64;
        let elapsed = self.circuit.half_ns() - remaining;
        let sense = self.circuit.voltage_after(elapsed, on);
        let (group, trigger) = self.circuit.group(sense, on, 13 + index as u64)?;
        self.agenda.retire_timer(index as u32, TIMER, generation);
        // The circuit takes the lamp back: the interval estimate leaves, the load returns.
        self.accounting.release(&Self::object(index), true);
        self.lamps[index].behavior = Behavior::Detailed {
            group: Box::new(group),
            trigger: Box::new(trigger),
            origin_ns: now,
        };
        Ok(sense)
    }

    /// Lamp `index` loses its supply at `now`: it goes dark at once, its circuit is released or its
    /// pending edge retired, and nothing of it stays scheduled. Going dark is a light change.
    /// Every other lamp keeps its own state and schedule. An unpowered lamp stays as it is.
    pub(crate) fn cut(&mut self, index: usize, now: u64) -> Result<(), String> {
        self.advance(now)?;
        let lamp = self
            .lamps
            .get(index)
            .ok_or_else(|| format!("there is no lamp {}", index + 1))?;
        if let Behavior::Timed { generation, .. } = lamp.behavior {
            self.agenda.retire_timer(index as u32, TIMER, generation);
        }
        if matches!(lamp.behavior, Behavior::Unpowered) {
            return Ok(());
        }
        // No supply: neither a load nor an estimate stays counted for it.
        self.accounting.release(&Self::object(index), false);
        let lamp = &mut self.lamps[index];
        if lamp.on {
            lamp.edges += 1;
        }
        lamp.on = false;
        lamp.behavior = Behavior::Unpowered;
        Ok(())
    }

    /// Lamp `index`'s supply returns at `now`: like a lamp just powered, it comes on with its
    /// capacitor discharged to the lower threshold, on the timed light, its next edge one
    /// half-period later. A lamp that has power is left as it is.
    pub(crate) fn restore(&mut self, index: usize, now: u64) -> Result<(), String> {
        self.advance(now)?;
        match self.lamps.get(index).map(|l| &l.behavior) {
            Some(Behavior::Unpowered) => (),
            Some(_) => return Ok(()),
            None => return Err(format!("there is no lamp {}", index + 1)),
        }
        let lamp = &mut self.lamps[index];
        lamp.on = true;
        lamp.edges += 1;
        self.arm(index, now.saturating_add(self.half_ns));
        self.interval_takes_over(index)
    }

    /// Whether lamp `index` has its supply.
    pub(crate) fn powered(&self, index: usize) -> Option<bool> {
        self.lamps
            .get(index)
            .map(|l| !matches!(l.behavior, Behavior::Unpowered))
    }
}

/// How often a lamp in detail is woken to integrate on, ns: a solver integrates continuously,
/// so it cannot sleep until its next edge the way a timer does.
const TICK_NS: u64 = 50_000_000;

/// The lamps' clock now: the program's clock less what pausing took out of it, or the instant it
/// was paused at.
pub(crate) fn now(shared: &Shared) -> u64 {
    match shared.work.paused_at.get() {
        Some(at) => at,
        None => lince_wire::now_ns().saturating_sub(shared.work.behind_ns.get()),
    }
}

/// The lamps advanced to now, the counts written, and the next wake-up asked for.
pub(crate) fn run(w: &mut World, shared: &Rc<Shared>) {
    let at = now(shared);
    let advanced = shared.work.lamps.borrow_mut().advance(at);
    if let Err(why) = advanced {
        w.notices.push(Arc::from(format!("The lamps stopped: {why}")));
    }
    publish(w, shared);
    schedule(w, shared);
}

/// `Active solvers` and `Edge count` written from what the lamps did.
pub(crate) fn publish(w: &mut World, shared: &Rc<Shared>) {
    let (solvers, edges, progress) = {
        let lamps = shared.work.lamps.borrow();
        (
            lamps.solvers() as u32,
            lamps.total_edges(),
            lamps.events() + lamps.steps(),
        )
    };
    if w.peek(shared.work.solvers) != Some(solvers) {
        w.set(shared.work.solvers, solvers);
    }
    if w.peek(shared.work.edges) != Some(edges) {
        w.set(shared.work.edges, edges);
    }
    if w.peek(shared.work.progress) != Some(progress) {
        w.set(shared.work.progress, progress);
    }
}

/// One wake-up: at the earliest due edge of a timed lamp, or a tick later while a lamp is in
/// detail. With nothing due and nothing solving, none, so a room at rest costs nothing.
fn schedule(w: &mut World, shared: &Rc<Shared>) {
    if let Some(id) = shared.work.wake.take() {
        w.cancel_timer(id);
    }
    if shared.work.paused_at.get().is_some() {
        return;
    }
    let at = now(shared);
    let next = {
        let lamps = shared.work.lamps.borrow();
        let due = lamps.next_due();
        if lamps.solvers() > 0 {
            Some(due.map_or(at + TICK_NS, |d| d.min(at + TICK_NS)))
        } else {
            due
        }
    };
    let Some(next) = next else { return };
    // The work lands after the view that started it may have gone: the session owns its lamps, and
    // finds them again by its project.
    let project = shared.project.clone();
    let id = w.after(next.saturating_sub(at), move |w| {
        if let Some(shared) = super::shared_of(w, &project) {
            run(w, &shared);
        }
    });
    shared.work.wake.set(Some(id));
}

/// `Pause`: the lamps' clock stops where it is; nothing is due while it is stopped.
pub(crate) fn pause(w: &mut World, shared: &Rc<Shared>) {
    if shared.work.paused_at.get().is_none() {
        run(w, shared);
        shared.work.paused_at.set(Some(now(shared)));
    }
    if let Some(id) = shared.work.wake.take() {
        w.cancel_timer(id);
    }
    w.set(shared.work.paused, true);
    shared.changed(w);
}

/// `Resume`: the lamps' clock goes on from the instant it was paused at.
pub(crate) fn resume(w: &mut World, shared: &Rc<Shared>) {
    if let Some(at) = shared.work.paused_at.take() {
        shared
            .work
            .behind_ns
            .set(lince_wire::now_ns().saturating_sub(at));
    }
    w.set(shared.work.paused, false);
    run(w, shared);
    shared.changed(w);
}

/// `Single step`: the paused lamps' clock moves `ns` on, and only what falls due in that interval
/// happens. A step that crosses no edge changes no count.
pub(crate) fn step(w: &mut World, shared: &Rc<Shared>, ns: u64) -> String {
    if shared.work.paused_at.get().is_none() {
        pause(w, shared);
    }
    let from = now(shared);
    let to = from.saturating_add(ns);
    shared.work.paused_at.set(Some(to));
    let before = shared.work.lamps.borrow().total_edges();
    let advanced = shared.work.lamps.borrow_mut().advance(to);
    publish(w, shared);
    shared.changed(w);
    match advanced {
        Ok(_) => format!(
            "Stepped the paused lamps {} ms, to {:.3} s: {} light change(s) fell due.",
            ns as f64 / 1e6,
            to as f64 / 1e9,
            shared.work.lamps.borrow().total_edges() - before
        ),
        Err(why) => format!("The step stopped: {why}"),
    }
}

/// Every copy in `indices` goes timed now, its phase carried from its circuit.
pub(crate) fn time(w: &mut World, shared: &Rc<Shared>, indices: &[usize]) -> Result<(), String> {
    let at = now(shared);
    let done = {
        let mut lamps = shared.work.lamps.borrow_mut();
        indices.iter().try_for_each(|i| lamps.time(*i, at))
    };
    run(w, shared);
    done
}

/// Copy `index` goes into detail now, its capacitor rebuilt from its phase; the rebuilt voltage.
pub(crate) fn detail(w: &mut World, shared: &Rc<Shared>, index: usize) -> Result<f64, String> {
    let at = now(shared);
    let done = shared.work.lamps.borrow_mut().detail(index, at);
    run(w, shared);
    done
}

/// Copy `index` loses its supply now ([`Lamps::cut`]), or has it back ([`Lamps::restore`]).
pub(crate) fn power(w: &mut World, shared: &Rc<Shared>, index: usize, on: bool) -> Result<(), String> {
    let at = now(shared);
    let done = {
        let mut lamps = shared.work.lamps.borrow_mut();
        if on { lamps.restore(index, at) } else { lamps.cut(index, at) }
    };
    run(w, shared);
    done
}

/// The copy the one selection names, by its place in the room.
pub(crate) fn selected_copy(shared: &Shared) -> Option<usize> {
    let selected = shared.selected()?;
    shared
        .work
        .room
        .borrow()
        .placements
        .iter()
        .position(|p| *p == selected)
}

/// The copy the detail controls act on: the entered one, else the selected one.
pub(crate) fn acted_on(shared: &Shared) -> Option<usize> {
    shared
        .work
        .detail
        .entered()
        .or_else(|| selected_copy(shared))
}

/// `Lamp phase`: the copy acted on — on or off, its behavior, its next edge and how far that
/// edge is from the uninterrupted schedule, or its capacitor and supply while in detail.
pub(crate) fn phase_text(shared: &Shared) -> Arc<str> {
    let lamps = shared.work.lamps.borrow();
    let Some(index) = acted_on(shared).filter(|i| *i < lamps.len()) else {
        return Arc::from(format!(
            "no copy entered or selected · {} copy(ies), {} in detail",
            lamps.len(),
            lamps.solvers()
        ));
    };
    let light = if lamps.on(index) == Some(true) {
        "on"
    } else {
        "off"
    };
    let edges = lamps.edges(index).unwrap_or(0);
    let at = lamps.at_ns();
    if lamps.powered(index) == Some(false) {
        return Arc::from(format!(
            "copy {} · light off · {edges} change(s) · unpowered · nothing pending · 0 mA",
            index + 1
        ));
    }
    Arc::from(match lamps.detailed(index) {
        Some(true) => format!(
            "copy {} · light {light} · {edges} change(s) · detailed circuit · capacitor {:.6} V · \
             supply {:.3} mA",
            index + 1,
            lamps.sense(index).unwrap_or(f64::NAN),
            lamps.supply_amps(index).unwrap_or(f64::NAN) * 1e3
        ),
        _ => {
            let due = lamps.due(index).unwrap_or(at);
            let error = lamps.phase_error_ns(index).unwrap_or(f64::INFINITY);
            format!(
                "copy {} · light {light} · {edges} change(s) · timed light · next edge in {:.1} ms \
                 · {} ({:.3} ms from the uninterrupted schedule)",
                index + 1,
                due.saturating_sub(at) as f64 / 1e6,
                if error <= 2e6 {
                    "phase continuous"
                } else {
                    "phase restarted"
                },
                error / 1e6
            )
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn close(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} vs {expected} (tolerance {tolerance})"
        );
    }

    /// `detail_transfer` as `Blink.lingua` tables it: the circuit runs to 250 ms, the timer takes
    /// over with its deadline from the actual voltage, and at 3.75 s the circuit takes over again
    /// with the voltage rebuilt from the phase. The expectations are the analytic ones the Record
    /// states, not values this code computed.
    #[test]
    fn a_lamp_carries_its_phase_from_the_circuit_to_the_timer_and_back() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let lamp = lamps.add(0).unwrap();
        assert_eq!(lamps.solvers(), 1);
        lamps.advance(250 * MS).unwrap();
        // 250 ms: light on, capacitor about 2.642977 V, next edge near 500 ms.
        assert_eq!(lamps.on(lamp), Some(true));
        close(lamps.sense(lamp).unwrap(), 2.642977, 1e-3);
        assert_eq!(lamps.edges(lamp), Some(0));
        lamps.time(lamp, 250 * MS).unwrap();
        assert_eq!(lamps.solvers(), 0, "the timer releases the group");
        close(lamps.due(lamp).unwrap() as f64, 500. * MS as f64, 2. * MS as f64);
        // Between deadlines nothing is processed and nothing is integrated.
        let (events, steps) = (lamps.events(), lamps.steps());
        assert_eq!(lamps.advance(499 * MS).unwrap(), 0);
        assert_eq!((lamps.events(), lamps.steps()), (events, steps));
        // 3.75 s: light off, seven edges delivered since startup, capacitor rebuilt about
        // 2.357023 V; the timer's pending edge is retired, not left live.
        lamps.advance(3_750 * MS).unwrap();
        assert_eq!(lamps.edges(lamp), Some(7));
        assert_eq!(lamps.on(lamp), Some(false));
        assert_eq!(lamps.live_timers(), 1);
        let rebuilt = lamps.detail(lamp, 3_750 * MS).unwrap();
        close(rebuilt, 2.357023, 1e-3);
        assert_eq!(lamps.live_timers(), 0);
        assert_eq!(lamps.cancelled_timers(), 1);
        assert_eq!(lamps.solvers(), 1);
        // 4 s: the eighth edge turns the light on exactly once, located by the solver.
        lamps.advance(3_990 * MS).unwrap();
        assert_eq!(lamps.edges(lamp), Some(7));
        lamps.advance(4_010 * MS).unwrap();
        assert_eq!(lamps.edges(lamp), Some(8));
        assert_eq!(lamps.on(lamp), Some(true));
        // While on, the battery delivers about 10 mA to the LED plus R1's current.
        let amps = lamps.supply_amps(lamp).unwrap();
        assert!((0.0095..0.0115).contains(&amps), "{amps} A");
    }

    /// A timed lamp refuses a request for its internal current until its circuit is active, then
    /// answers it from the circuit: entered at the start of an on half-cycle the capacitor is at
    /// 5/3 V, so by hand the battery delivers the LED's 10 mA (2.000 V across it, 3 V over 300 Ω)
    /// plus R1's (5 − 5/3) V / 72,134.752 Ω. Timed again, it refuses again.
    #[test]
    fn a_timed_lamp_refuses_internal_current_until_its_circuit_is_active() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let lamp = lamps.add_timed(0);
        let refused = lamps.internal_current(lamp).unwrap_err();
        assert!(refused.contains("refused until its circuit is active"), "{refused}");
        assert!(lamps.internal_current(lamp + 1).is_err(), "no such copy");

        let sense = lamps.detail(lamp, 0).unwrap();
        close(sense, 5. / 3., 1e-3);
        let by_hand = 0.010 + (5. - 5. / 3.) / 72_134.752;
        let amps = lamps.internal_current(lamp).unwrap();
        assert!((amps - by_hand).abs() <= 1e-6, "{amps} A against {by_hand} A");

        lamps.time(lamp, 0).unwrap();
        assert!(lamps.internal_current(lamp).is_err(), "timed again, refused again");
    }

    /// The room: 256 copies, all on at time zero, each changes 120 times in `0 < t ≤ 60 s` and
    /// 30,720 in all, with no solver and no integration step; between deadlines with the inputs
    /// unchanged nothing is processed.
    #[test]
    fn a_room_of_timed_lamps_changes_120_times_a_copy_in_a_minute() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        for _ in 0..256 {
            lamps.add(0).unwrap();
        }
        assert_eq!(lamps.solvers(), 256);
        for lamp in 0..256 {
            lamps.time(lamp, 0).unwrap();
        }
        assert_eq!(lamps.solvers(), 0);
        assert_eq!(lamps.live_timers(), 256);
        assert_eq!(lamps.advance(250 * MS).unwrap(), 0);
        assert_eq!(lamps.events(), 0, "no event between deadlines");
        assert_eq!(lamps.advance(60_250 * MS).unwrap(), 30_720);
        assert_eq!(lamps.total_edges(), 30_720);
        assert!((0..256).all(|lamp| lamps.edges(lamp) == Some(120)));
        assert_eq!(lamps.events(), 30_720, "one event per change, none between");
        assert_eq!(lamps.steps(), 0, "no integration step for a timed lamp");
        let events = lamps.events();
        assert_eq!(lamps.advance(60_450 * MS).unwrap(), 0);
        assert_eq!(lamps.events(), events);
        // A copy added later on the timed behavior starts on and keeps its own count.
        let late = lamps.add_timed(60_450 * MS);
        lamps.advance(61_000 * MS).unwrap();
        assert_eq!(lamps.edges(late), Some(1));
        assert_eq!(lamps.on(late), Some(false));
        assert_eq!(lamps.phase_error_ns(late), Some(0.));
    }

    /// Blink, Isolation: in a room of 256 timed lamps, copy 1 loses power at 1.25 s and goes dark at
    /// once with no pending 1.5 s edge; its supply returns at 2.1 s and its next off edge is at
    /// 2.6 s. Another copy entered in detail is then the one lamp that owns a circuit while 255
    /// continue on events, and returning it to the timed light releases that circuit. The other
    /// copies' schedules never move.
    #[test]
    fn a_cut_lamp_goes_dark_alone_and_resumes_on_its_own_schedule() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        for _ in 0..256 {
            lamps.add_timed(0);
        }
        assert_eq!(lamps.live_timers(), 256);
        lamps.advance(1_250 * MS).unwrap();
        assert_eq!(lamps.on(0), Some(true), "on again after the 1.0 s edge");
        lamps.cut(0, 1_250 * MS).unwrap();
        assert_eq!(lamps.on(0), Some(false), "dark at once");
        assert_eq!(lamps.powered(0), Some(false));
        assert_eq!(lamps.due(0), None, "nothing pending for it");
        assert_eq!(lamps.live_timers(), 255, "its 1.5 s edge is retired");
        assert_eq!(lamps.supply_amps(0), Some(0.0));
        assert!(lamps.detail(0, 1_250 * MS).is_err(), "no circuit without a supply");
        let edges = lamps.edges(0);
        lamps.advance(2_000 * MS).unwrap();
        assert_eq!(lamps.edges(0), edges, "no edge while unpowered");
        assert_eq!(lamps.on(0), Some(false));
        assert_eq!(lamps.edges(1), Some(4), "the others keep their own schedule");

        lamps.restore(0, 2_100 * MS).unwrap();
        assert_eq!(lamps.on(0), Some(true));
        assert_eq!(lamps.due(0), Some(2_600 * MS), "the next off edge is at 2.6 s");
        lamps.advance(2_600 * MS).unwrap();
        assert_eq!(lamps.on(0), Some(false));

        lamps.detail(5, 2_600 * MS).unwrap();
        assert_eq!(lamps.solvers(), 1, "exactly one lamp owns a circuit");
        assert_eq!(lamps.live_timers(), 255, "the other 255 continue on events");
        lamps.time(5, 2_700 * MS).unwrap();
        assert_eq!(lamps.solvers(), 0, "returning releases the circuit");
        // 12: one estimate counted per powered timed lamp, no electrical load left behind.
        assert_eq!(lamps.accounting().counted().len(), 256);
        assert!(lamps.accounting().electrical_loads().is_empty());
        assert_eq!(lamps.live_timers(), 256);
        assert_eq!(lamps.edges(1), Some(5));
    }

    /// 12 line 22: when the timed light takes a lamp over, its whole-cycle energy is counted once
    /// (25.083333 mJ by hand: 5 V × 10 mA × 0.5 s plus 10 µF × 5/3 V × 5 V) and its electrical load
    /// leaves at the same moment; startup, an interrupted cycle, peak demand and a shared rail
    /// each name the model they need, never a zero; back in detail the estimate leaves and the
    /// load returns.
    #[test]
    fn the_interval_model_counts_a_lamp_once_and_names_what_it_cannot_answer() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let lamp = lamps.add(0).unwrap();
        assert!(lamps.accounting().electrical_loads().contains("copy 1"));
        assert!(lamps.accounting().counted().is_empty());
        lamps.time(lamp, 250 * MS).unwrap();
        assert!(lamps.accounting().electrical_loads().is_empty(), "the load left");
        let counted = &lamps.accounting().counted()["copy 1"];
        close(counted.value, 0.025_083_333, 1e-6);
        let text = lamps.power_text(lamp);
        assert!(text.contains("cycle energy 25.083333 mJ per cycle, counted once"), "{text}");
        for model in ["startup-model", "interrupted-cycle-model", "peak-demand-model", "shared-rail-model"] {
            assert!(text.contains(model), "{model}: {text}");
        }
        assert!(lamps.time(lamp, 300 * MS).is_ok(), "already timed: nothing counted again");
        assert_eq!(lamps.accounting().counted().len(), 1);
        lamps.detail(lamp, 400 * MS).unwrap();
        assert!(lamps.accounting().counted().is_empty(), "the estimate left");
        assert!(lamps.accounting().electrical_loads().contains("copy 1"), "the load returned");
        assert!(lamps.power_text(lamp).contains("counted as an electrical load"));
    }
}
