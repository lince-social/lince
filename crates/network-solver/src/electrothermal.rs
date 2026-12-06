//! Heat produced by a simulated circuit (Workspace stage 162; contract 21, the 21.T05 and 21.P04
//! subset; D19.5 lumped heat, D15a.5 computed reductions, architecture M6).
//!
//! **The selected method** is [`METHOD`], `electrothermal-joule-rc/1`: the bounded B44 device (a
//! supply, a switch, a constant-resistance lamp load and an RC timer) maps the loss of each of its
//! lossy elements, through [`Model::Heat`], onto the one-section thermal RC ladder of stage 148
//! (a capacity to ambient through one film resistance). The circuit and its ladder are one M6 group,
//! solved together by the same Newton and SDIRK2 step: a heat element is linearised about its
//! source's voltage like a diode. The coupling is one way, electrical loss to heat; the
//! temperature does not feed back into the circuit (that is stage 163).
//!
//! **The independent reference** is [`Reduction`]: the exact piecewise-exponential solution of the
//! same linear device between events (D15a.5's exact exponential integration), with its state
//! maps both ways and its error estimate. It never calls the solver.
//!
//! **The balances.** Electrical energy in (the supply's power, integrated by the trapezoid rule over
//! the frames) equals the change of the timer's stored energy plus the mapped heat; the mapped
//! heat equals the change of the ladder's stored heat plus the heat lost to ambient (the ambient
//! source's through value). [`Balance`] keeps all five and the residuals.
//!
//! **Illumination** stays on its own behaviour setting ([`Glow`]): an authored glow has only its
//! authored light, adds no heat, and binding a radiation input is refused as unsupported.
//!
//! The thermal unknowns are temperature excesses over the device's ambient: the group's reference
//! is the electrical ground and the thermal datum at once. Nothing flows between the two domains
//! through it: a heat element reads its source's terminals and draws nothing from them.

use crate::{Element, ElementId, Error, Group, Model, Node, domains::fixtures::Reading, groups};

/// A method's published card: version, covered inputs and conditions, the independent
/// reference, and the error and resource bounds it was validated within.
#[derive(Clone, Copy, Debug)]
pub struct Card {
    pub id: &'static str,
    pub version: u32,
    pub inputs: &'static str,
    pub conditions: &'static str,
    pub reference: &'static str,
    pub error: &'static str,
    pub resources: &'static str,
    pub unsupported: &'static [&'static str],
}

/// Stage 162's selected method.
pub const METHOD: Card = Card {
    id: "electrothermal-joule-rc",
    version: 1,
    inputs: "B44 device: supply 0–48 V, switch on/off resistance, lamp load 1 Ω–10 kΩ (constant), \
             RC timer; one-section thermal ladder: film 0.1–100 K/W, capacity 0.1–1000 J/K",
    conditions: "one-way loss-to-heat coupling; lumped ladder valid for Bi < 0.1 (stage 148); \
                 device temperature at most its rated limit; electrical and thermal time \
                 constants apart (neither equal nor 2:1)",
    reference: "exact piecewise-exponential solution of the same linear device between events \
                (D15a.5), independent of the M6 solver",
    error: "temperature within 0.01 K + 0.1 % of the excess; each energy balance within \
            0.2 % of the electrical energy in + 1 mJ; mapped heat within 0.2 % of the reference",
    resources: "one group of at most 16 unknowns; at most 4096 frames and 200 000 solver steps a \
                run; one checkpoint of under 2 KiB",
    unsupported: &[
        "temperature feedback into the circuit (stage 163)",
        "radiation from an authored glow",
        "multi-section ladders against a reference",
        "a reduced 075 timer backend: it carries no element losses",
    ],
};

/// The writer of the device's group.
const AUTHORITY: u64 = 162;

/// The bounded B44 device: its circuit and its thermal region, SI throughout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Device {
    pub supply_volts: f64,
    pub switch_on_ohms: f64,
    pub switch_off_ohms: f64,
    pub load_ohms: f64,
    pub timer_ohms: f64,
    pub timer_farads: f64,
    /// Film resistance from the device to ambient (K/W).
    pub film_k_per_w: f64,
    /// Lumped heat capacity of the device (J/K).
    pub capacity_j_per_k: f64,
    /// The Biot number of the device body, declared by its author (stage 148's validity).
    pub biot: f64,
    pub ambient_k: f64,
    pub initial_k: f64,
    /// The rated limit: a run stops, incomplete, when the device passes it.
    pub limit_k: f64,
}

impl Default for Device {
    fn default() -> Self {
        Self {
            supply_volts: 12.,
            switch_on_ohms: 0.05,
            switch_off_ohms: 1e9,
            load_ohms: 24.,
            timer_ohms: 10_000.,
            timer_farads: 100e-6,
            film_k_per_w: 4.,
            capacity_j_per_k: 5.,
            biot: 0.02,
            ambient_k: 293.15,
            initial_k: 293.15,
            limit_k: 398.15,
        }
    }
}

/// The element ids and nets of one occurrence of the device, offset by its base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ids {
    pub reference: Node,
    pub supply: ElementId,
    pub switch: ElementId,
    pub load: ElementId,
    pub timer_resistor: ElementId,
    pub timer_capacitor: ElementId,
    pub heat: [ElementId; 3],
    pub capacity: ElementId,
    pub film: ElementId,
    pub ambient: ElementId,
    pub timer_node: Node,
    pub device_node: Node,
}

impl Ids {
    pub fn at(base: u64) -> Result<Self, Error> {
        let at = |k: u64| base.checked_add(k).ok_or(Error::ResourceLimit);
        Ok(Self {
            reference: base,
            supply: at(1)?,
            switch: at(2)?,
            load: at(3)?,
            timer_resistor: at(4)?,
            timer_capacitor: at(5)?,
            heat: [at(10)?, at(11)?, at(12)?],
            capacity: at(13)?,
            film: at(14)?,
            ambient: at(15)?,
            timer_node: at(3)?,
            device_node: at(10)?,
        })
    }
}

impl Device {
    fn valid(&self) -> bool {
        let positive = |v: f64| v.is_finite() && v > 0.;
        self.supply_volts.is_finite()
            && (0.0..=48.).contains(&self.supply_volts.abs())
            && positive(self.switch_on_ohms)
            && positive(self.switch_off_ohms)
            && self.switch_off_ohms >= self.switch_on_ohms
            && (1.0..=10_000.).contains(&self.load_ohms)
            && positive(self.timer_ohms)
            && positive(self.timer_farads)
            && (0.1..=100.).contains(&self.film_k_per_w)
            && (0.1..=1000.).contains(&self.capacity_j_per_k)
            && self.biot.is_finite()
            && positive(self.ambient_k)
            && positive(self.initial_k)
            && self.limit_k.is_finite()
            && self.limit_k > self.initial_k
    }

    /// The device's elements for an occurrence at `base`: its circuit, its three heat elements
    /// (switch, load and timer resistor losses into the device) and its ladder. `closed` and
    /// `load_ohms` are the switch's and the load's present values; `timer_volts` and
    /// `excess_k` the stored values the timer and the ladder start from.
    pub fn elements(
        &self,
        base: u64,
        closed: bool,
        load_ohms: f64,
        timer_volts: f64,
        excess_k: f64,
    ) -> Result<Vec<Element>, Error> {
        let ids = Ids::at(base)?;
        let n = |k: u64| base.checked_add(k).ok_or(Error::ResourceLimit);
        let element = |id, a, b, model| Element { id, a, b, model };
        Ok(vec![
            element(
                ids.supply,
                n(1)?,
                ids.reference,
                Model::Voltage {
                    volts: self.supply_volts,
                },
            ),
            element(ids.switch, n(1)?, n(2)?, self.switch(closed)),
            element(
                ids.load,
                n(2)?,
                ids.reference,
                Model::Resistor { ohms: load_ohms },
            ),
            element(
                ids.timer_resistor,
                n(2)?,
                ids.timer_node,
                Model::Resistor {
                    ohms: self.timer_ohms,
                },
            ),
            element(
                ids.timer_capacitor,
                ids.timer_node,
                ids.reference,
                Model::Capacitor {
                    farads: self.timer_farads,
                    initial_volts: timer_volts,
                },
            ),
            element(
                ids.heat[0],
                ids.reference,
                ids.device_node,
                Model::Heat { source: ids.switch },
            ),
            element(
                ids.heat[1],
                ids.reference,
                ids.device_node,
                Model::Heat { source: ids.load },
            ),
            element(
                ids.heat[2],
                ids.reference,
                ids.device_node,
                Model::Heat {
                    source: ids.timer_resistor,
                },
            ),
            element(
                ids.capacity,
                ids.device_node,
                ids.reference,
                Model::Capacitor {
                    farads: self.capacity_j_per_k,
                    initial_volts: excess_k,
                },
            ),
            element(
                ids.film,
                ids.device_node,
                n(11)?,
                Model::Resistor {
                    ohms: self.film_k_per_w,
                },
            ),
            // Ambient is the datum: the source holds the ambient node at zero excess, and its
            // through value is the heat the device loses.
            element(
                ids.ambient,
                n(11)?,
                ids.reference,
                Model::Voltage { volts: 0. },
            ),
        ])
    }

    fn switch(&self, closed: bool) -> Model {
        Model::Switch {
            closed,
            on_ohms: self.switch_on_ohms,
            off_ohms: self.switch_off_ohms,
        }
    }

    /// The device's group at `base`, refusing a device outside the method's envelope and a
    /// split into more than one group.
    pub fn group(
        &self,
        base: u64,
        closed: bool,
        load_ohms: f64,
        timer_volts: f64,
        excess_k: f64,
    ) -> Result<Group, Error> {
        if !self.valid() || !(1.0..=10_000.).contains(&load_ohms) {
            return Err(Error::InvalidModel);
        }
        if !(0.0..0.1).contains(&self.biot) {
            return Err(Error::IncompatibleState);
        }
        let ids = Ids::at(base)?;
        let elements = self.elements(base, closed, load_ohms, timer_volts, excess_k)?;
        let mut found = groups(AUTHORITY, 1, &elements, &[ids.reference])?;
        if found.len() != 1 {
            return Err(Error::IncompatibleState);
        }
        found.pop().ok_or(Error::IncompatibleState)
    }
}

/// An authored glow beside the device: light only. It is its own behaviour setting and is never
/// read by the thermal model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    pub on: bool,
    pub lumens: f64,
}

impl Glow {
    /// The glow's authored light: unchanged by any load, switch or temperature.
    pub fn light_lumens(&self) -> f64 {
        if self.on { self.lumens } else { 0. }
    }
    /// The heat the glow adds to the device: none, unless a validated radiation input is bound.
    pub fn heat_w(&self) -> f64 {
        0.
    }
    /// Binding the glow's light as a radiation input to the device is not a validated transfer
    /// of this method.
    pub fn bind_radiation(&self) -> Result<(), Error> {
        Err(Error::IncompatibleState)
    }
}

/// A change at a time in a run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// The lamp load's resistance (Ω).
    Load(f64),
    /// The switch opened (`false`) or closed (`true`).
    Switch(bool),
}

/// What a run does: the frames it is advanced by, the events, and its end.
#[derive(Clone, Debug, PartialEq)]
pub struct Protocol {
    pub frame_ns: u64,
    pub end_ns: u64,
    /// In time order, each at a whole frame.
    pub events: Vec<(u64, Event)>,
}

/// A run's admitted resources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quota {
    pub unknowns: usize,
    pub frames: u64,
    pub steps: u64,
}

impl Default for Quota {
    fn default() -> Self {
        Self {
            unknowns: 16,
            frames: 4096,
            steps: 200_000,
        }
    }
}

/// Why a run ended before its protocol did. The evidence up to that time is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Cancelled {
        at_ns: u64,
    },
    Quota {
        at_ns: u64,
    },
    /// The device passed its rated limit: outside the method's validity.
    OutOfRange {
        at_ns: u64,
    },
}

/// The energy accounts of a run (J).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Balance {
    pub electrical_in_j: f64,
    pub electrical_stored_j: f64,
    pub heat_mapped_j: f64,
    pub heat_stored_j: f64,
    pub heat_lost_j: f64,
    /// The reference's mapped heat over the same time.
    pub reference_heat_j: f64,
}

impl Balance {
    /// Electrical energy in less stored electrical energy less mapped heat.
    pub fn electrical_residual_j(&self) -> f64 {
        self.electrical_in_j - self.electrical_stored_j - self.heat_mapped_j
    }
    /// Mapped heat less stored heat less heat lost.
    pub fn thermal_residual_j(&self) -> f64 {
        self.heat_mapped_j - self.heat_stored_j - self.heat_lost_j
    }
    /// Electrical energy in less everything stored and lost.
    pub fn total_residual_j(&self) -> f64 {
        self.electrical_in_j - self.electrical_stored_j - self.heat_stored_j - self.heat_lost_j
    }
    /// The method's balance tolerance for this run.
    pub fn tolerance_j(&self) -> f64 {
        0.002 * self.electrical_in_j.abs() + 1e-3
    }
    /// Whether all three balances and the mapped heat hold within the method's bounds.
    pub fn holds(&self) -> bool {
        let t = self.tolerance_j();
        [
            self.electrical_residual_j(),
            self.thermal_residual_j(),
            self.total_residual_j(),
        ]
        .iter()
        .all(|r| r.is_finite() && r.abs() <= t)
            && (self.heat_mapped_j - self.reference_heat_j).abs()
                <= 0.002 * self.reference_heat_j.abs() + 1e-3
    }
}

/// One instant of a run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub time_ns: u64,
    pub kelvin: f64,
    pub reference_kelvin: f64,
    pub heat_w: f64,
    pub reference_heat_w: f64,
    pub electrical_w: f64,
    pub lost_w: f64,
}

/// A run's evidence.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub groups: usize,
    pub unknowns: usize,
    pub frames: u64,
    pub steps: u64,
    pub reached_ns: u64,
    pub balance: Balance,
    /// The largest |T − T_reference| over every frame (K).
    pub max_error_k: f64,
    /// The largest excess over ambient (K), for the relative bound.
    pub max_excess_k: f64,
    /// A sample at the start, at every event (before and after) and at every whole second.
    pub samples: Vec<Sample>,
    /// The checkpoint's replay fingerprint at the end.
    pub fingerprint: u64,
    pub checkpoint_bytes: usize,
    pub stopped: Option<Stop>,
}

impl Run {
    /// Whether every frame's temperature is within the method's bound of the reference.
    pub fn within_reference(&self) -> bool {
        self.max_error_k.is_finite() && self.max_error_k <= 0.01 + 0.001 * self.max_excess_k
    }
    /// The last sample at or before `ns`.
    pub fn at(&self, ns: u64) -> Option<&Sample> {
        self.samples.iter().rev().find(|s| s.time_ns <= ns)
    }
}

/// D15a.5's computed reduction of the linear device: between events, the timer voltage and the
/// device's excess are exact sums of exponentials. One piece holds from its start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reduction {
    /// Timer voltage: `c + d·E`, with `E = exp(−s/τe)`.
    c: f64,
    d: f64,
    tau_e: f64,
    tau_th: f64,
    /// Heat (W): `a0 + a1·E + a2·E²`.
    a: [f64; 3],
    /// Supply power (W): `e0 + e1·E`.
    e: [f64; 2],
    /// Particular excess (K) of each heat term, and the start excess.
    p: [f64; 3],
    excess0: f64,
}

impl Reduction {
    /// The piece of `device` from a stored timer voltage and excess (the state map from the
    /// group: the timer capacitor's and the capacity's storage), with the switch and load given.
    pub fn new(
        device: &Device,
        closed: bool,
        load_ohms: f64,
        timer_volts: f64,
        excess_k: f64,
    ) -> Result<Self, Error> {
        let vs = device.supply_volts;
        let rs = if closed {
            device.switch_on_ohms
        } else {
            device.switch_off_ohms
        };
        let (rl, rt, ct) = (load_ohms, device.timer_ohms, device.timer_farads);
        let g = 1. / rs + 1. / rl + 1. / rt;
        // Node 2: v2 = alpha + beta·vc.
        let alpha = vs / (rs * g);
        let beta = 1. / (rt * g);
        let tau_e = rt * ct / (1. - beta);
        let c = alpha / (1. - beta);
        let d = timer_volts - c;
        // v2 = m + n·E; the switch drop vs − v2; the timer resistor's drop v2 − vc.
        let (m, n) = (alpha + beta * c, beta * d);
        let (sw0, sw1) = (vs - m, -n);
        let (t0, t1) = (m - c, n - d);
        let a = [
            sw0 * sw0 / rs + m * m / rl + t0 * t0 / rt,
            2. * (sw0 * sw1 / rs + m * n / rl + t0 * t1 / rt),
            sw1 * sw1 / rs + n * n / rl + t1 * t1 / rt,
        ];
        let e = [vs * sw0 / rs, vs * sw1 / rs];
        let tau_th = device.film_k_per_w * device.capacity_j_per_k;
        let mut p = [0_f64; 3];
        for (k, (pk, ak)) in p.iter_mut().zip(a).enumerate() {
            let denominator = 1. - k as f64 * tau_th / tau_e;
            if denominator.abs() < 1e-3 {
                return Err(Error::IncompatibleState);
            }
            *pk = ak * device.film_k_per_w / denominator;
        }
        if ![tau_e, c, d]
            .iter()
            .chain(&a)
            .chain(&e)
            .chain(&p)
            .all(|v| v.is_finite())
        {
            return Err(Error::NonConverged);
        }
        Ok(Self {
            c,
            d,
            tau_e,
            tau_th,
            a,
            e,
            p,
            excess0: excess_k,
        })
    }
    fn decay(&self, s: f64) -> f64 {
        (-s / self.tau_e).exp()
    }
    /// Timer voltage `s` seconds into the piece.
    pub fn timer_volts(&self, s: f64) -> f64 {
        self.c + self.d * self.decay(s)
    }
    /// The device's excess over ambient `s` seconds into the piece.
    pub fn excess_k(&self, s: f64) -> f64 {
        let e = self.decay(s);
        let forced = self.p[0] + self.p[1] * e + self.p[2] * e * e;
        let start = self.p.iter().sum::<f64>();
        forced + (self.excess0 - start) * (-s / self.tau_th).exp()
    }
    /// The heat the device's losses deliver `s` seconds into the piece (W).
    pub fn heat_w(&self, s: f64) -> f64 {
        let e = self.decay(s);
        self.a[0] + self.a[1] * e + self.a[2] * e * e
    }
    /// The heat delivered over the first `s` seconds of the piece (J).
    pub fn heat_j(&self, s: f64) -> f64 {
        let t = self.tau_e;
        self.a[0] * s
            + self.a[1] * t * -(-s / t).exp_m1()
            + self.a[2] * 0.5 * t * -(-2. * s / t).exp_m1()
    }
    /// The supply's energy over the first `s` seconds of the piece (J).
    pub fn supply_j(&self, s: f64) -> f64 {
        let t = self.tau_e;
        self.e[0] * s + self.e[1] * t * -(-s / t).exp_m1()
    }
    /// The state map back to the group: the timer capacitor's and the capacity's storage.
    pub fn storage(&self, s: f64) -> (f64, f64) {
        (self.timer_volts(s), self.excess_k(s))
    }
}

/// The device's present switch and load, which the reference and a rebuilt group need.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Setting {
    closed: bool,
    load_ohms: f64,
}

fn seconds(ns: u64) -> f64 {
    ns as f64 * 1e-9
}

fn observe(
    g: &Group,
    ids: &Ids,
    device: &Device,
    reference: &Reduction,
    since_ns: u64,
    time_ns: u64,
) -> Result<Sample, Error> {
    let heat_w = ids
        .heat
        .iter()
        .map(|&id| g.amps(id))
        .sum::<Result<f64, Error>>()?;
    let s = seconds(time_ns.checked_sub(since_ns).ok_or(Error::PastTime)?);
    Ok(Sample {
        time_ns,
        kelvin: device.ambient_k + g.volts(ids.device_node)?,
        reference_kelvin: device.ambient_k + reference.excess_k(s),
        heat_w,
        reference_heat_w: reference.heat_w(s),
        electrical_w: -device.supply_volts * g.amps(ids.supply)?,
        lost_w: g.amps(ids.ambient)?,
    })
}

/// Runs `device` through `protocol` as one M6 group, beside its reference, within `quota`.
/// A cancellation, an exhausted quota or the rated limit ends the run early with the evidence
/// gathered so far; an invalid device or protocol is refused before anything runs.
pub fn run(
    device: &Device,
    protocol: &Protocol,
    quota: Quota,
    cancel: impl Fn() -> bool,
) -> Result<Run, Error> {
    let frame = protocol.frame_ns;
    if frame == 0
        || protocol.end_ns == 0
        || !protocol.events.iter().map(|e| e.0).is_sorted()
        || protocol
            .events
            .iter()
            .any(|&(t, _)| t > protocol.end_ns || t % frame != 0)
    {
        return Err(Error::InvalidModel);
    }
    let frames = protocol.end_ns.div_ceil(frame);
    if frames > quota.frames {
        return Err(Error::ResourceLimit);
    }
    let ids = Ids::at(0)?;
    let mut setting = Setting {
        closed: true,
        load_ohms: device.load_ohms,
    };
    let excess0 = device.initial_k - device.ambient_k;
    let mut g = device.group(0, setting.closed, setting.load_ohms, 0., excess0)?;
    if g.unknowns() > quota.unknowns {
        return Err(Error::ResourceLimit);
    }
    let mut reference = Reduction::new(device, setting.closed, setting.load_ohms, 0., excess0)?;
    let mut piece_ns = 0_u64;
    let mut balance = Balance::default();
    let start_stored = 0.5 * device.timer_farads * g.volts(ids.timer_node)?.powi(2);
    let start_heat = device.capacity_j_per_k * g.volts(ids.device_node)?;
    let mut last = observe(&g, &ids, device, &reference, piece_ns, 0)?;
    let mut samples = vec![last];
    let (mut steps, mut done_frames) = (0_u64, 0_u64);
    let (mut max_error, mut max_excess) = (0_f64, 0_f64);
    let mut stopped = None;
    let mut events = protocol.events.iter().peekable();
    let mut reference_before = 0_f64;
    while g.time_ns() < protocol.end_ns {
        let now = g.time_ns();
        // Events due now apply at the frame's start, after the last frame's sample.
        while let Some(&&(at, event)) = events.peek() {
            if at > now {
                break;
            }
            events.next();
            let s = seconds(now.saturating_sub(piece_ns));
            let (vc, excess) = reference.storage(s);
            reference_before += reference.heat_j(s);
            match event {
                Event::Load(ohms) => {
                    if !(1.0..=10_000.).contains(&ohms) {
                        return Err(Error::InvalidModel);
                    }
                    setting.load_ohms = ohms;
                    g.edit(g.revision(), ids.load, Model::Resistor { ohms })?;
                }
                Event::Switch(closed) => {
                    setting.closed = closed;
                    g.edit(g.revision(), ids.switch, device.switch(closed))?;
                }
            }
            reference = Reduction::new(device, setting.closed, setting.load_ohms, vc, excess)?;
            piece_ns = now;
            last = observe(&g, &ids, device, &reference, piece_ns, now)?;
            samples.push(last);
        }
        if cancel() {
            stopped = Some(Stop::Cancelled { at_ns: now });
            break;
        }
        if steps > quota.steps {
            stopped = Some(Stop::Quota { at_ns: now });
            break;
        }
        let next = now.saturating_add(frame).min(protocol.end_ns);
        let advanced = match g.advance(g.revision(), next, None, &cancel) {
            Err(Error::Cancelled) => {
                stopped = Some(Stop::Cancelled { at_ns: now });
                break;
            }
            other => other?,
        };
        steps = steps.saturating_add(advanced.steps);
        done_frames = done_frames.saturating_add(1);
        let sample = observe(&g, &ids, device, &reference, piece_ns, next)?;
        let h = seconds(next.saturating_sub(now));
        balance.electrical_in_j += 0.5 * h * (last.electrical_w + sample.electrical_w);
        balance.heat_mapped_j += 0.5 * h * (last.heat_w + sample.heat_w);
        balance.heat_lost_j += 0.5 * h * (last.lost_w + sample.lost_w);
        max_error = max_error.max((sample.kelvin - sample.reference_kelvin).abs());
        max_excess = max_excess.max((sample.kelvin - device.ambient_k).abs());
        last = sample;
        if next % 1_000_000_000 == 0 {
            samples.push(sample);
        }
        if sample.kelvin > device.limit_k {
            stopped = Some(Stop::OutOfRange { at_ns: next });
            break;
        }
    }
    let end = g.time_ns();
    if samples.last().is_none_or(|s| s.time_ns != end) {
        samples.push(last);
    }
    balance.reference_heat_j =
        reference_before + reference.heat_j(seconds(end.saturating_sub(piece_ns)));
    balance.electrical_stored_j =
        0.5 * device.timer_farads * g.volts(ids.timer_node)?.powi(2) - start_stored;
    balance.heat_stored_j = device.capacity_j_per_k * g.volts(ids.device_node)? - start_heat;
    let state = g.get_state();
    Ok(Run {
        groups: 1,
        unknowns: g.unknowns(),
        frames: done_frames,
        steps,
        reached_ns: end,
        balance,
        max_error_k: max_error,
        max_excess_k: max_excess,
        samples,
        fingerprint: state.fingerprint(),
        checkpoint_bytes: g.retained_bytes(),
        stopped,
    })
}

/// The bench's protocol: 20 s at the authored 24 Ω lamp, then 20 s at 12 Ω, in 20 ms frames.
pub fn load_step() -> Protocol {
    Protocol {
        frame_ns: 20_000_000,
        end_ns: 40_000_000_000,
        events: vec![(20_000_000_000, Event::Load(12.))],
    }
}

/// The domain table's exhibit: the device heated from ambient at its authored load, read at
/// `ns` against the reference.
pub fn exhibit(ns: u64) -> Result<Vec<Reading>, Error> {
    let device = Device::default();
    let ids = Ids::at(0)?;
    let mut g = device.group(0, true, device.load_ohms, 0., 0.)?;
    g.advance_to(ns)?;
    let reference = Reduction::new(&device, true, device.load_ohms, 0., 0.)?;
    let s = seconds(ns);
    let heat = ids
        .heat
        .iter()
        .map(|&id| g.amps(id))
        .sum::<Result<f64, Error>>()?;
    let reference_heat = reference.heat_w(s);
    let excess = reference.excess_k(s);
    Ok(vec![
        Reading {
            quantity: "Device temperature",
            unit: "K",
            actual: device.ambient_k + g.volts(ids.device_node)?,
            reference: device.ambient_k + excess,
            tolerance: 0.01 + 0.001 * excess.abs(),
        },
        Reading {
            quantity: "Heat from the circuit's losses",
            unit: "W",
            actual: heat,
            reference: reference_heat,
            tolerance: 1e-4 + 1e-3 * reference_heat.abs(),
        },
    ])
}

#[cfg(test)]
mod tests;
