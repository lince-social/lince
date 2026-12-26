use crate::store::{ComponentKinds, Entry};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
use serde::{Deserialize, Serialize};
use std::{rc::Rc, sync::Arc};
const KIND: &str = "laboratory.motor_bench";
const KEY: &str = "motor_bench.definition.v1";
pub(crate) const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Motor and rigid load",
    description: "Step a six-volt winding and its rigid flywheel under an opposing torque.",
    size: [580., 425.],
    group: StoreGroup::Castles,
};
pub(crate) const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "motor_bench.seeded",
    seed_ops: |_, _| Vec::new(),
};
fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let data: Config = settings
        .iter()
        .find_map(|(k, v)| {
            if k.as_ref() == KEY
                && let Value::Text(s) = v
            {
                serde_json::from_str(s).ok()
            } else {
                None
            }
        })
        .unwrap_or_default();
    let scope = w.kept_scope(item);
    let cfg = w.within(scope, |w| w.signal(data));
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w, _| {
            w.peek(cfg)
                .and_then(|c| serde_json::to_string(&c).ok())
                .map(|s| vec![(KEY.into(), Value::Text(s.into()))])
                .unwrap_or_default()
        }),
    );
    w.add_item(
        item,
        title,
        Rc::new(move |w, item, parent| {
            let panel = look::castle_frame(w, parent, "");
            let row = look::row(w, panel, look::COLUMN_GAP);
            let h = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::TITLE, look::INK),
                "Motor and rigid load",
            );
            w.rows.handlers.entry(h).or_default().drag = true;
            let remove = look::button(w, row, "Remove", move |w| w.remove(&[item]));
            look::bind_action_style(w, remove, look::ActionStyle::Destructive, |_| false);
            let body = look::form_body(w, panel);
            controls(w, body, cfg);
        }),
    );
    true
}
use lince_dynamics::rapier::{
    math::Vector,
    prelude::{MassProperties, PhysicsWorld, RigidBodyBuilder, RigidBodyHandle},
};
use lince_network_solver::motor::{Motor, Shaft};
use std::cell::RefCell;
#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Config {
    locked: bool,
}
struct Rig {
    windings: Shaft,
    real: PhysicsWorld,
    body: RigidBodyHandle,
    time: u64,
    residual: f64,
}
impl Rig {
    fn new(locked: bool) -> Result<Self, String> {
        let m = Motor::default();
        let mut real = PhysicsWorld::new();
        real.gravity = Vector::ZERO;
        let builder = if locked {
            RigidBodyBuilder::fixed()
        } else {
            RigidBodyBuilder::dynamic()
                .can_sleep(false)
                .additional_mass_properties(MassProperties::new(
                    Vector::ZERO,
                    1.,
                    Vector::splat(m.load_kg_m2 as _),
                ))
        };
        let body = real.bodies.insert(builder.build());
        real.bodies[body].recompute_mass_properties_from_colliders(&real.colliders);
        Ok(Self {
            windings: m.connect(6., locked).map_err(|e| format!("{e:?}"))?,
            real,
            body,
            time: 0,
            residual: 0.,
        })
    }
    fn step(&mut self, dt: u64, load: f64) -> Result<String, String> {
        let end = self.time.checked_add(dt).ok_or("time overflow")?;
        let x = self
            .windings
            .advance(end, load)
            .map_err(|e| format!("{e:?}"))?;
        self.real.integration_parameters.dt = (dt as f64 * 1e-9) as _;
        self.real.bodies[self.body]
            .apply_torque_impulse(Vector::new(0., 0., x.load_impulse_nm_s as _), true);
        self.real.step();
        self.time = end;
        self.residual += x.supply_j - x.losses_j - x.storage_change_j - x.load_work_j;
        let speed = self.real.bodies[self.body].angvel().z;
        Ok(format!(
            "{} ms · winding {:.4} A · back-EMF {:.4} V\nshaft {:.4} rad/s · rigid load {:.4} rad/s · torque {:.4} N·m\nsource {:.5} W · mechanical {:.5} W · cumulative energy residual {:.3e} J",
            end / 1_000_000,
            x.amps,
            x.back_emf_v,
            x.radians_per_s,
            speed,
            x.torque_nm,
            6. * x.amps,
            x.torque_nm * x.radians_per_s,
            self.residual
        ))
    }
}
fn controls(w: &mut World, p: NodeIdx, cfg: Signal<Config>) {
    let rig = Rc::new(RefCell::new(Rig::new(w.get(cfg).locked)));
    let status = w.signal(Arc::<str>::from(
        "6 V · 2 Ω · 40 mH · rotor 0.001 kg·m² · load 0.002 kg·m²",
    ));
    let resets = look::wrap_row(w, p);
    for (name, locked) in [("Reset free flywheel", false), ("Reset locked shaft", true)] {
        let rig = rig.clone();
        look::button(w, resets, name, move |w| {
            *rig.borrow_mut() = Rig::new(locked);
            w.set(cfg, Config { locked });
            w.set(status, name.into());
        });
    }
    let item = w.rows.item[p as usize];
    look::button(w, resets, "Edit DC shaft model", move |w| {
        let locked = w.peek(cfg).unwrap_or_default().locked;
        if let Err(why) = super::mechanism::arm(w, item, Some(locked)) {
            w.set(status, why.into());
        }
    });
    look::paragraph(
        w,
        p,
        look::SMALL,
        look::MUTED,
        "The editable copy keeps shaft inertia and lock state. It uses a DC winding with 1 mΩ leads and omits inductance, drag and opposing load.",
    );
    let load = look::field(w, p, "Opposing torque (N·m, −0.3 to 0.3)", "0", 18);
    let steps = look::wrap_row(w, p);
    for (name, dt) in [
        ("Advance 5 ms", 5_000_000u64),
        ("Advance 10 ms", 10_000_000),
        ("Advance 20 ms", 20_000_000),
    ] {
        let rig = rig.clone();
        look::button(w, steps, name, move |w| {
            let val = look::field_text(w, load)
                .trim()
                .parse::<f64>()
                .unwrap_or(f64::NAN);
            if !(-0.3..=0.3).contains(&val) {
                w.set(
                    status,
                    "Choose an opposing torque between −0.3 and 0.3 N·m".into(),
                );
                w.set_focus(Some(load));
                return;
            }
            let out = match rig.borrow_mut().as_mut() {
                Ok(r) => r.step(dt, val).unwrap_or_else(|e| e),
                Err(e) => e.clone(),
            };
            w.set(status, out.into());
        });
    }
    look::value_label(
        w,
        p,
        LayoutStyle::default(),
        look::BODY,
        look::INK,
        "Motor and load readout",
        move |w| w.get(status),
    );
}
