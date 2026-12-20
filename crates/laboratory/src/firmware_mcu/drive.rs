//! One pinned RV32I proportional controller driving a six-volt PWM bridge.
//! The two ADC channels sense the loaded demand and the tachometer voltage.
//! Sample, run to the timer boundary, exchange one winding/shaft impulse,
//! then feed the rigid body's actual velocity back into the next interval.
mod sensor;
use super::{BOARD, Cpu, LAB_IO, QUANTUM_NS, board::Job, elf, image_hash, invoke};
use lince_dynamics::rapier::{
    math::Vector,
    prelude::{MassProperties, PhysicsWorld, RigidBodyBuilder},
};
use lince_network_solver::motor::Motor;
use lince_wire::time::thread_cpu_ns;
pub use sensor::{DrivePlan, Mode, PortCost, SignalNets, Switch};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Instant;

const PERIOD: u64 = 4096;
const TICKS: u64 = PERIOD * 50;
const DT_NS: u64 = TICKS * QUANTUM_NS;
const MAX_STEPS: usize = 128;
const QUARTER: usize = 8;
pub const DEVICE_STEPS: usize = QUARTER * 4;
const MAX_PER_STEP: usize = 24;

// The virtual timer and PWM carrier use the same 40 MHz counter. Keep the
// compare in x2 so the probe can link the register write to the output.
fn controller() -> Vec<u8> {
    elf(&[
        LAB_IO | 0xb7, // lui x1, LAB_IO
        0x00032237,    // lui x4, 0x32  (204800 ticks)
        0x0040a423,    // sw x4, 8(x1)
        0x0000a103,    // loop: lw x2, 0(x1)
        0x0040a183,    // lw x3, 4(x1)
        0x00317463,    // bgeu x2, x3, +8
        0x00018113,    // addi x2, x3, 0
        0x40310133,    // sub x2, x2, x3
        0x0020a823,    // sw x2, 16(x1)
        0x10500073,    // wfi
        0xfe5ff06f,    // jal x0, -28
    ])
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Sample {
    pub ns: u64,
    pub adc: [u32; 2],
    pub x2: u32,
    pub compare_ns: u64,
    pub duty: f64,
    pub amps: f64,
    pub back_emf: f64,
    pub torque: f64,
    pub speed: f64,
    pub angle: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlLoop {
    pub flash: String,
    pub steps: Vec<Sample>,
    pub volts: Vec<f64>,
    pub switches: Vec<Switch>,
    pub ports: [PortCost; 3],
    pub mcu_bytes: usize,
    pub body_bytes: usize,
    pub retired: usize,
    pub mcu_wall_ns: u64,
    pub mcu_cpu_ns: u64,
    pub shaft_cpu_ns: u64,
    pub body_cpu_ns: u64,
    pub unknowns: usize,
    pub retained_bytes: usize,
    pub max_speed_error: f64,
    pub energy_residual: f64,
    pub analytic_current_error: f64,
    pub analytic_speed_error: f64,
}

/// Count high ticks in the actual PWM interval. This accounts for the
/// previous compare value up to the retirement of the new store.
fn pwm(start: u64, store: u64, end: u64, old: u32, new: u32) -> f64 {
    let high = |ns, duty| {
        let t: u64 = ns / QUANTUM_NS;
        let threshold = u64::from(duty);
        (t / PERIOD) * threshold + (t % PERIOD).min(threshold)
    };
    let ticks = high(store, old) - high(start, old) + high(end, new) - high(store, new);
    ticks as f64 / TICKS as f64
}

fn execute_step(cpu: &mut Cpu, inputs: [f64; 2]) -> Result<(usize, u64, f64), String> {
    let start = cpu.ns;
    let old = cpu.duty;
    let mut store = None;
    cpu.sample(inputs)?;
    for n in 1..=MAX_PER_STEP {
        let pc = cpu.pc;
        if cpu.retire()? {
            return Err("controller halted before the timer interrupt".into());
        }
        if pc == 0x42000020 {
            store = Some(cpu.ns);
        }
        if cpu.ns == start + DT_NS {
            let at = store.ok_or("timer fired before PWM update")?;
            if cpu.r[2] != cpu.adc[0].saturating_sub(cpu.adc[1]) || cpu.r[2] != cpu.duty {
                return Err("controller diverged from the saturating difference law".into());
            }
            return Ok((n, at, pwm(start, at, cpu.ns, old, cpu.duty)));
        }
    }
    Err("controller missed its timer deadline".into())
}

// Independent closed-form reference for the two real poles of the
// unloaded winding with this flywheel. Apply the same interval voltage.
fn reference(m: Motor, state: (f64, f64), voltage: f64) -> (f64, f64) {
    let k = m.newton_metres_per_amp;
    let j = m.rotor_kg_m2 + m.load_kg_m2;
    let w = voltage * k / (m.ohms * m.viscous_nm_s + k * k);
    let current = m.viscous_nm_s * w / k;
    let (i0, w0) = (state.0 - current, state.1 - w);
    let (a, b, c, d) = (
        -m.ohms / m.henries,
        -k / m.henries,
        k / j,
        -m.viscous_nm_s / j,
    );
    let mean = (a + d) * 0.5;
    let gap = ((a - mean).powi(2) + b * c).sqrt();
    let dt = DT_NS as f64 * 1e-9;
    let envelope = (mean * dt).exp();
    let carry = envelope * (gap * dt).cosh();
    let response = envelope * (gap * dt).sinh() / gap;
    (
        current + carry * i0 + response * ((a - mean) * i0 + b * w0),
        w + carry * w0 + response * (c * i0 + (d - mean) * w0),
    )
}

pub(super) fn solve(image: &[u8], input: Vec<f64>) -> Result<Vec<u8>, String> {
    run(image, &input, None)
}

pub(super) fn switched(image: &[u8], plan: DrivePlan) -> Result<Vec<u8>, String> {
    run(image, &[], Some(sensor::Sensor::new(plan)?))
}

fn run(image: &[u8], input: &[f64], mut sensor: Option<sensor::Sensor>) -> Result<Vec<u8>, String> {
    let count = if sensor.is_some() {
        DEVICE_STEPS
    } else {
        input.len()
    };
    if count == 0 || count > MAX_STEPS || image != controller() {
        return Err("expected the pinned controller and 1–128 demand samples".into());
    }
    let start = thread_cpu_ns();
    let wall = Instant::now();
    let mut cpu = Cpu::boot(image, false, 132)?;
    for _ in 0..3 {
        cpu.retire()?;
    }
    let mcu_wall_ns = wall.elapsed().as_nanos() as u64;
    let mcu_cpu_ns = thread_cpu_ns().saturating_sub(start);
    let origin = cpu.ns;
    let start = thread_cpu_ns();
    let motor = Motor::default();
    let mut shaft = motor.connect(0., false).map_err(|e| format!("{e:?}"))?;
    let shaft_cpu_ns = thread_cpu_ns().saturating_sub(start);
    let start = thread_cpu_ns();
    let mut world = PhysicsWorld::new();
    world.gravity = Vector::ZERO;
    world.integration_parameters.dt = (DT_NS as f64 * 1e-9) as _;
    let body = world.bodies.insert(
        RigidBodyBuilder::dynamic()
            .can_sleep(false)
            .additional_mass_properties(MassProperties::new(
                Vector::ZERO,
                1.,
                Vector::splat(motor.load_kg_m2 as _),
            ))
            .build(),
    );
    world.bodies[body].recompute_mass_properties_from_colliders(&world.colliders);
    let body_cpu_ns = thread_cpu_ns().saturating_sub(start);
    let (unknowns, retained_bytes) = shaft.solve_size();
    let mut report = ControlLoop {
        flash: image_hash(image),
        steps: Vec::with_capacity(count),
        volts: Vec::with_capacity(count),
        switches: Vec::new(),
        ports: Default::default(),
        // Component state only. Do not attribute the allocator, worker,
        // physics scratch or inactive GPIO solver to the controller.
        mcu_bytes: size_of::<Cpu>()
            + cpu.memory.capacity() * size_of::<super::Segment>()
            + cpu.memory.iter().map(|s| s.data.capacity()).sum::<usize>(),
        body_bytes: size_of::<PhysicsWorld>() + std::mem::size_of_val(&world.bodies[body]),
        retired: 3,
        mcu_wall_ns,
        mcu_cpu_ns,
        shaft_cpu_ns,
        body_cpu_ns,
        unknowns,
        retained_bytes,
        max_speed_error: 0.,
        energy_residual: 0.,
        analytic_current_error: 0.,
        analytic_speed_error: 0.,
    };
    let mut exact = (0., 0.);
    let mut speed: f64 = 0.;
    let mut angle = 0.;
    for k in 0..count {
        let volts = if let Some(sensor) = &mut sensor {
            sensor.step(k, &cpu, &mut report)?
        } else {
            let volts = input[k];
            report.volts.push(volts);
            volts
        };
        let feedback = (speed * motor.newton_metres_per_amp).clamp(0., 3.3);
        let start = thread_cpu_ns();
        let wall = Instant::now();
        let (retired, at, duty) = execute_step(&mut cpu, [volts, feedback])?;
        report.mcu_wall_ns += wall.elapsed().as_nanos() as u64;
        report.mcu_cpu_ns += thread_cpu_ns() - start;
        report.retired += retired;
        let now = cpu.ns - origin;
        let start = thread_cpu_ns();
        shaft.set_drive(6. * duty).map_err(|e| format!("{e:?}"))?;
        let step = shaft.advance(now, 0.).map_err(|e| format!("{e:?}"))?;
        report.shaft_cpu_ns += thread_cpu_ns() - start;
        let (n, bytes) = shaft.solve_size();
        report.unknowns = report.unknowns.max(n);
        report.retained_bytes = report.retained_bytes.max(bytes);
        let start = thread_cpu_ns();
        world.bodies[body]
            .apply_torque_impulse(Vector::new(0., 0., step.load_impulse_nm_s as _), true);
        world.step();
        speed = world.bodies[body].angvel().z as f64;
        angle += speed * DT_NS as f64 * 1e-9;
        report.body_cpu_ns += thread_cpu_ns() - start;
        report.max_speed_error = report
            .max_speed_error
            .max((speed - step.radians_per_s).abs());
        report.energy_residual +=
            step.supply_j - step.losses_j - step.storage_change_j - step.load_work_j;
        exact = reference(motor, exact, 6. * duty);
        report.analytic_current_error = report
            .analytic_current_error
            .max((exact.0 - step.amps).abs());
        report.analytic_speed_error = report.analytic_speed_error.max((exact.1 - speed).abs());
        report.steps.push(Sample {
            ns: now,
            adc: cpu.adc,
            x2: cpu.r[2],
            compare_ns: at - origin,
            duty,
            amps: step.amps,
            torque: step.torque_nm,
            back_emf: step.back_emf_v,
            speed,
            angle,
        });
    }
    report.retained_bytes += std::mem::size_of_val(&shaft);
    serde_json::to_vec(&report).map_err(|e| e.to_string())
}

pub fn drive(
    scratch: &Path,
    input: Vec<f64>,
    cancel: &lince_worker::Cancel,
) -> Result<ControlLoop, String> {
    if input.is_empty() || input.len() > MAX_STEPS {
        return Err("choose 1–128 mechanical intervals".into());
    }
    invoke(scratch, &controller(), BOARD, &Job::Motor { input }, cancel)
}

/// Replace the sensor only at mechanical boundaries. One boot, one shaft
/// and one rigid world serve all four segments of the selected route.
pub fn drive_plan(
    scratch: &Path,
    plan: DrivePlan,
    cancel: &lince_worker::Cancel,
) -> Result<ControlLoop, String> {
    invoke(
        scratch,
        &controller(),
        BOARD,
        &Job::SwitchedMotor { plan },
        cancel,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use Mode::{Authored, Functional, Wired};

    #[test]
    fn single_rv32i_motor_loop_regression() {
        // With no tachometer motion, zero requested voltage leaves the
        // shaft at rest. A positive step must drive that same shaft.
        let bytes=solve(&controller(),vec![0.,0.,1.,1.]).unwrap();
        let record:ControlLoop=serde_json::from_slice(&bytes).unwrap();
        assert_eq!(record.steps.len(),4);
        for sample in &record.steps[..2] {
            assert_eq!((sample.x2,sample.duty,sample.speed),(0,0.,0.));
        }
        let third=&record.steps[2];
        assert!(third.amps>0. && third.speed>0. && third.duty>0.);
        assert_eq!(third.x2,third.adc[0]-third.adc[1]);
        assert_eq!(third.ns,3*DT_NS);
    }

    #[test]
    fn one_boot_and_one_load_through_three_port_changes() {
        let image = controller();
        let run = |plan| -> ControlLoop {
            serde_json::from_slice(&switched(&image, plan).unwrap()).unwrap()
        };
        let mut plan = DrivePlan {
            authored: SignalNets {
                source: 2,
                adc: 2,
                revision: 1,
            },
            wired: SignalNets {
                source: 7,
                adc: 7,
                revision: 2,
            },
            initial_volts: 1.,
            modes: [Authored, Functional, Wired, Authored],
        };
        let live = run(plan);
        assert_eq!((live.steps.len(), live.switches.len()), (32, 3));
        for mode in [Authored, Functional, Wired] {
            let fixed = run(DrivePlan {
                modes: [mode; 4],
                ..plan
            });
            assert!(fixed.switches.is_empty());
            assert_eq!(live.flash, fixed.flash);
            assert_eq!(live.steps, fixed.steps, "{mode:?}");
        }
        let mut retired = 3;
        let mut angle = 0.;
        let mut old = 0;
        for (k, step) in live.steps.iter().enumerate() {
            let start = k as u64 * 5_120_000;
            if [8, 16, 24].contains(&k) {
                let e = &live.switches[k / 8 - 1];
                assert_eq!((e.from, e.to), (plan.modes[k / 8 - 1], plan.modes[k / 8]));
                assert_eq!(
                    (e.ns, e.pc, e.x2, e.retired),
                    (start, 0x42000028, old, retired)
                );
            }
            let voltage = if k < 16 { 100. / 101. } else { 200. / 101. };
            assert!((live.volts[k] - voltage).abs() < 1e-8);
            assert_eq!(step.adc[0], (voltage * 4095. / 3.3).round() as u32);
            assert_eq!(step.x2, step.adc[0].saturating_sub(step.adc[1]));
            let before_store = 5 + usize::from(k > 0) + usize::from(step.adc[0] < step.adc[1]);
            retired += before_store + 1;
            assert_eq!(step.compare_ns, start + before_store as u64 * 25);
            assert_eq!(step.ns, start + 5_120_000);
            // The PWM carrier starts three ticks before the controller loop.
            let high = |compare: u32| compare.saturating_sub(3).min(before_store as u32);
            let ticks = 50 * step.x2 + high(old) - high(step.x2);
            assert_eq!(step.duty, f64::from(ticks) / 204_800.);
            old = step.x2;
            angle += step.speed * 0.00512;
            assert!((step.angle - angle).abs() < 1e-10);
        }
        assert_eq!(live.retired, retired);
        assert!(angle > 0. && live.steps[0].amps > 0.);
        assert!(live.max_speed_error <= 1e-4);
        // Reopen the recorded plan without live board state. Ignore only
        // runtime counters; every tick and handoff must be identical.
        let offline = run(serde_json::from_slice(&serde_json::to_vec(&plan).unwrap()).unwrap());
        assert_eq!(offline.switches, live.switches);
        assert_eq!(offline.steps, live.steps);
        plan.wired.adc = 8;
        assert!(switched(&image, plan).unwrap_err().contains("jumper"));
    }
}
