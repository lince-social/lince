//! Stage 127: an Area's physical force law, a uniform in-plane acceleration in the Area's own
//! axes with an explicit metre calibration, on a world stepped on its own. An eligible body
//! inside the Area and one outside it; the binding is made, turned with the Area and taken back;
//! the readout shows both trajectories, which body is awake and the acceleration applied.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_dynamics::{
    AreaSpec, BodySpec, Outbox, RecordSet, World as Physics, WorldCmd, WorldSettings,
};
use lince_wire::AreaAcceleration;
use std::{cell::RefCell, rc::Rc, sync::Arc};

const AREA: u32 = 9;
/// The Record both bodies show, which the Area's filter selects.
const RECORD: u64 = 7;
const BODIES: [(u32, f64, &str); 2] =
    [(1, 0.0, "Inside the Area"), (2, 1000.0, "Outside the Area")];
/// The calibration: canvas units to the metre.
const UNITS_PER_METRE: f64 = 100.0;
const STEPS: usize = 12;

pub(super) struct Bench {
    world: Physics,
    spec: AreaSpec,
    out: Outbox,
}

impl Default for Bench {
    fn default() -> Self {
        // No drag, so the field's effect reads directly from the velocities.
        let settings = WorldSettings {
            damping: 0.0,
            ..WorldSettings::default()
        };
        let mut world = Physics::new(127, settings);
        let mut out = Outbox::default();
        for (row, x, _) in BODIES {
            let mut spec = BodySpec::card(x, 0.0, 280.0, 112.0);
            spec.record = Some(RECORD);
            world.apply(WorldCmd::AddBody { row, spec }, &mut out);
        }
        let mut spec = AreaSpec::rect([0.0, 0.0], [300.0, 300.0]);
        spec.selector = Some(Arc::new(RecordSet::from_query_order([RECORD])));
        world.apply(
            WorldCmd::SetArea {
                area: AREA,
                spec: Box::new(spec.clone()),
            },
            &mut out,
        );
        for _ in 0..200 {
            if world.at_rest() {
                break;
            }
            world.step(&mut out);
        }
        Self { world, spec, out }
    }
}

impl Bench {
    fn set_area(&mut self) {
        self.world.apply(
            WorldCmd::SetArea {
                area: AREA,
                spec: Box::new(self.spec.clone()),
            },
            &mut self.out,
        );
    }

    fn action(&mut self, a: &str) {
        match a {
            "Bind 2 m/s² along the Area's x" => {
                self.spec.acceleration = AreaAcceleration::new([2.0, 0.0], UNITS_PER_METRE);
                self.set_area();
            }
            "Turn the Area a quarter turn" => {
                self.spec.angle = std::f64::consts::FRAC_PI_2;
                self.set_area();
            }
            "Unbind the field" => {
                self.spec.acceleration = None;
                self.set_area();
            }
            "Advance 12 ticks" => {
                for _ in 0..STEPS {
                    self.world.step(&mut self.out);
                }
            }
            _ => *self = Self::default(),
        }
        // Only the readout is kept of what the world reports.
        self.out = Outbox::default();
    }
}

pub(super) fn show(
    w: &mut World,
    parent: NodeIdx,
    bench: &Rc<RefCell<Bench>>,
    revision: Signal<u64>,
) {
    let b = bench.borrow();
    look::label(w, parent, look::TITLE, look::INK, "Area force law");
    let field = if b.spec.acceleration.is_some() {
        "2 m/s² along its x at 100 units/m"
    } else {
        "no field"
    };
    look::paragraph(
        w,
        parent,
        look::BODY,
        look::INK,
        &format!(
            "Tick {} · Area turned {:.0}° · {field}",
            b.world.tick(),
            b.spec.angle.to_degrees()
        ),
    );
    for (row, _, name) in BODIES {
        if let (Some(p), Some(v)) = (b.world.pose(row), b.world.vel(row)) {
            let state = if b.world.is_sleeping(row).unwrap_or(false) {
                "asleep"
            } else {
                "awake"
            };
            look::paragraph(
                w,
                parent,
                look::BODY,
                look::INK,
                &format!(
                    "{name} · x {:.4} · y {:.4} · velocity {:.4}, {:.4} units/s · {state}",
                    p.pos[0], p.pos[1], v.lin[0], v.lin[1]
                ),
            );
        }
    }
    let mut applied = Vec::new();
    b.world.area_forces(AREA, &mut applied);
    if applied.is_empty() {
        look::paragraph(w, parent, look::BODY, look::INK, "No acceleration applied");
    }
    for (row, a) in applied {
        look::paragraph(
            w,
            parent,
            look::BODY,
            look::INK,
            &format!("Applied to body {row}: {:.1}, {:.1} units/s²", a[0], a[1]),
        );
    }
    drop(b);
    let row = look::wrap_row(w, parent);
    for label in [
        "Bind 2 m/s² along the Area's x",
        "Turn the Area a quarter turn",
        "Unbind the field",
        "Advance 12 ticks",
        "Reset the force-law world",
    ] {
        let bench = bench.clone();
        look::button(w, row, label, move |w| {
            bench.borrow_mut().action(label);
            let next = w.get(revision) + 1;
            w.set(revision, next);
        });
    }
}
