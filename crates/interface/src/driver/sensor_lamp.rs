//! Wire a proximity sensor to a lamp and compare the driven and constant lenses.
mod housing;
use super::action_binding::controller;
use crate::store::{ComponentKinds, Entry};
pub(crate) use housing::ENTRY as HOUSING;
pub(super) use housing::power;
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_laboratory::geist::control::Channel;
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
use serde::{Deserialize, Serialize};
use std::{rc::Rc, sync::Arc};
const KIND: &str = "laboratory.sensor_lamp";
const KEY: &str = "sensor_lamp.definition.v1";
pub(crate) const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Sensor and lamp",
    description: "Wire a proximity sensor to a lamp and compare the driven and constant lenses.",
    size: [720., 480.],
    group: StoreGroup::Castles,
};
pub(crate) const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND || k == housing::KIND,
    is_default: |_| false,
    declare,
    forget: housing::forget,
    starting: |_| Vec::new(),
    seeded: "sensor_lamp.seeded",
    seed_ops: |_, _| Vec::new(),
};
fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    ws: u8,
) -> bool {
    if kind == housing::KIND {
        housing::declare(w, item, title, settings, pid, ws);
        return true;
    }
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
    let (emitted, gate) = housing::register(w, item, ws, pid);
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
            let panel = controller::scroll(w, parent);
            let row = look::row(w, panel, 5.);
            let h = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::TITLE, look::INK),
                "Sensor and lamp",
            );
            w.rows.handlers.entry(h).or_default().drag = true;
            // Removed from its own button, it leaves the housings' sources too (as a removal
            // through the delete dialog does), so a bound lens reports its source unavailable.
            look::button(w, row, "Remove", move |w| {
                w.remove(&[item]);
                crate::store::forget(w, &[item]);
            });
            look::label(
                w,
                panel,
                look::SMALL,
                look::MUTED,
                &format!("Source placement {}", pid.ulid()),
            );
            if !w.is_inert(item) {
                look::button(w, panel, "Place three lamp housings", move |w| {
                    let constant = w.get(cfg).constant;
                    if let Err(reason) = housing::place(w, item, ws, pid, constant) {
                        w.notices.push(reason.into());
                    }
                });
                let local = w.cell_source(item).is_none().then_some(pid);
                controls(w, panel, cfg, emitted, gate, local);
            }
        }),
    );
    true
}

use lince_kernel::{
    Activity, Checked, Dim, End, Form, Port, PortId, Stepping, Ty, Value as Reading, check,
    form::{Effect, Op, Trigger},
};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Config {
    wired: bool,
    flux: f64,
    constant: f64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            wired: true,
            flux: 800.,
            constant: 120.,
        }
    }
}
fn sensor() -> Result<Checked, String> {
    let mut f = Form::new("Proximity sensor");
    let input = f.port(Port::input("occupied", Ty::Bool));
    let output = f.port(Port::output("trigger", Ty::Bool));
    let v = f.push(Op::Input(input));
    f.react(
        Trigger::Input(input),
        None,
        vec![Effect::Emit {
            port: output,
            value: v,
            delay: 0,
        }],
    );
    check(f).map_err(|e| e.to_string())
}
fn lamp(flux: f64) -> Result<Checked, String> {
    if !flux.is_finite() || flux < 0. {
        return Err("Invalid luminous flux.".into());
    }
    let mut f = Form::new("Lamp");
    let input = f.port(Port::input("switch", Ty::Bool));
    let ty = Ty::real(Dim::LUMINOUS);
    let output = f.port(Port::output("luminous flux", ty));
    let lit = f.slot("lit", Ty::Bool, Reading::Bool(false));
    let on = f.push(Op::Input(input));
    let bright = f.push(Op::Const(Reading::Real(flux), ty));
    let dark = f.push(Op::Const(Reading::Real(0.), ty));
    let out = f.push(Op::Select(on, bright, dark));
    f.react(
        Trigger::Input(input),
        None,
        vec![
            Effect::Set(lit, on),
            Effect::Emit {
                port: output,
                value: out,
                delay: 0,
            },
        ],
    );
    check(f).map_err(|e| e.to_string())
}
struct Bench {
    engine: Activity,
    gate: PortId,
    flux: End,
}
impl Bench {
    fn new(c: &Config) -> Result<Self, String> {
        let mut engine = Activity::new("Sensor and lamp", 64);
        let s = engine
            .add("Sensor", 1, Arc::new(sensor()?))
            .map_err(|e| e.to_string())?;
        let l = engine
            .add("Driven housing", 2, Arc::new(lamp(c.flux)?))
            .map_err(|e| e.to_string())?;
        let ends = |node, p| engine.end(node, p).map_err(|e| e.to_string());
        let input = ends(s, "occupied")?;
        let out = ends(s, "trigger")?;
        let switch = ends(l, "switch")?;
        let flux = ends(l, "luminous flux")?;
        if c.wired {
            engine.connect(out, switch, 0).map_err(|e| e.to_string())?;
        }
        let gate = engine
            .expose(input, "occupied")
            .map_err(|e| e.to_string())?;
        engine.run_to(0);
        Ok(Self { engine, gate, flux })
    }
    fn update(&mut self, occupied: bool, constant: f64) -> Result<String, String> {
        self.engine
            .set_input(self.gate, Reading::Bool(occupied))
            .map_err(|e| format!("{e:?}"))?;
        self.engine.run_to(self.engine.now());
        let Some(Reading::Real(flux)) = self.engine.value(self.flux) else {
            return Err("Missing lamp output.".into());
        };
        let lux = flux / (4. * std::f64::consts::PI);
        Ok(format!(
            "Driven lens {flux:.1} lm · constant lens {constant:.1} lm · light sensor at 1 m {lux:.2} lx (isotropic) · next wake {:?}",
            self.engine.next_due()
        ))
    }
}
fn controls(
    w: &mut World,
    p: NodeIdx,
    cfg: Signal<Config>,
    emitted: Signal<f64>,
    gate: Signal<bool>,
    local: Option<Pid>,
) {
    let c = w.get(cfg);
    let bench = Rc::new(std::cell::RefCell::new(Bench::new(&c)));
    let status = w.signal(Arc::<str>::from("Trigger or clear the sensor."));
    let serial = Rc::new(std::cell::Cell::new(0u64));
    let occupied = Rc::new(std::cell::Cell::new(w.peek(gate).unwrap_or(false)));
    let invoke: controller::Invoke = {
        let bench = bench.clone();
        let level = occupied.clone();
        Rc::new(move |w, value| {
            if value != 0. && value != 1. {
                return Err("Use 0 or 1 for the proximity input".into());
            }
            let state = value == 1.;
            let c = w.peek(cfg).ok_or("Closed sensor source")?;
            let mut owner = bench.borrow_mut();
            let b = owner.as_mut().map_err(|e| e.to_string())?;
            let description = b.update(state, c.constant)?;
            let Some(Reading::Real(lm)) = b.engine.value(b.flux) else {
                return Err("Lamp output unavailable".into());
            };
            level.set(state);
            w.set(emitted, lm);
            w.set(gate, state && c.wired);
            if w.rt.signal_alive(status.id) {
                w.set(status, description.into());
            }
            Ok(())
        })
    };
    let policy = local.map(|pid| {
        let level = occupied.clone();
        controller::Panel::new(
            w,
            serial.clone(),
            Rc::new(move |w| {
                let c = w.peek(cfg).ok_or("Closed sensor source")?;
                sense(
                    pid,
                    &c,
                    level.get(),
                    w.peek(emitted).ok_or("No lamp output")?,
                )
            }),
            invoke.clone(),
        )
    });
    let row = look::row(w, p, 5.);
    for (title, state) in [("Trigger sensor", true), ("Clear sensor", false)] {
        let invoke = invoke.clone();
        let panel = policy.clone();
        let serial = serial.clone();
        look::button(w, row, title, move |w| {
            if let Some(panel) = &panel {
                panel.manual(w);
            }
            serial.set(serial.get().wrapping_add(1));
            if let Err(e) = invoke(w, u8::from(state).into()) {
                w.set(status, e.into());
            }
        });
    }
    let wiring = policy.clone();
    let b = bench.clone();
    look::button(w, p, "Connect or disconnect sensor", move |w| {
        if let Some(panel) = &wiring {
            panel.manual(w);
        }
        serial.set(serial.get().wrapping_add(1));
        occupied.set(false);
        let mut c = w.get(cfg);
        c.wired = !c.wired;
        *b.borrow_mut() = Bench::new(&c);
        w.set(emitted, 0.);
        w.set(gate, false);
        w.set(
            status,
            if c.wired {
                "Sensor.trigger → Lamp.switch".into()
            } else {
                "Sensor disconnected".into()
            },
        );
        w.set(cfg, c);
    });
    look::value_label(
        w,
        p,
        LayoutStyle::default(),
        look::BODY,
        look::INK,
        "Sensor and lamp status",
        move |w| w.get(status),
    );
    if let Some(panel) = policy {
        panel.build(w, p);
    }
}

fn sense(
    pid: Pid,
    c: &Config,
    occupied: bool,
    flux: f64,
) -> Result<lince_laboratory::geist::control::store::Snapshot, String> {
    controller::observation(
        format!("lince.lamp.sensor.{pid}"),
        c.flux.to_bits() ^ (u64::from(c.wired) << 63),
        Channel::boolean("occupied"),
        u8::from(occupied).into(),
        [
            (Channel::real("driven lens", "lm", 0., f64::MAX), flux),
            (
                Channel::real("illuminance at 1 m", "lx", 0., f64::MAX),
                flux / (4. * std::f64::consts::PI),
            ),
            (Channel::boolean("connected"), u8::from(c.wired).into()),
            (Channel::real("maximum", "lm", 0., f64::MAX), c.flux),
            (
                Channel::real("constant lens", "lm", 0., f64::MAX),
                c.constant,
            ),
        ],
    )
}
/// Run the same event forms as the placed item. Check the ECAD movement
/// signal at the chosen time and the Schmitt receiver on both sides of its band.
pub(super) fn sample(
    ns: u64,
) -> Result<Vec<lince_network_solver::domains::fixtures::Reading>, lince_network_solver::Error> {
    use lince_ecad::{functional::Movement, powered::gate_state};
    use lince_network_solver::{Error, domains::fixtures::Reading as Sample};
    let mut motion = Movement::default();
    let entry = motion.sample(0, 0., 1.).map_err(|_| Error::InvalidModel)?;
    let held = motion.sample(ns, 2., 0.).map_err(|_| Error::InvalidModel)?;
    let cfg = Config::default();
    let mut bench = Bench::new(&cfg).map_err(|_| Error::InvalidModel)?;
    let mut flux = |active| {
        bench
            .update(active, cfg.constant)
            .map_err(|_| Error::InvalidModel)?;
        match bench.engine.value(bench.flux) {
            Some(Reading::Real(lm)) => Ok(lm),
            _ => Err(Error::InvalidModel),
        }
    };
    let bit = |quantity, value: bool, expected: bool| Sample {
        quantity,
        unit: "logic",
        actual: f64::from(u8::from(value)),
        reference: f64::from(u8::from(expected)),
        tolerance: 0.,
    };
    let on = gate_state(false, 3.);
    let retained = gate_state(on, 2.);
    Ok(vec![
        bit("Entry", entry, true),
        bit("Movement held", held, ns < 100_000_000),
        bit("Rising at 2 V", gate_state(false, 2.), false),
        bit("Rising at 3 V", on, true),
        bit("Falling at 2 V", retained, true),
        bit("Falling at 1.5 V", gate_state(retained, 1.5), false),
        Sample {
            quantity: "Occupied",
            unit: "lm",
            actual: flux(true)?,
            reference: 800.,
            tolerance: 0.,
        },
        Sample {
            quantity: "Cleared",
            unit: "lm",
            actual: flux(false)?,
            reference: 0.,
            tolerance: 0.,
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_boolean_attachment_obeys_the_live_wiring() {
        use lince_laboratory::geist::control::{Deployment, model::Model, store::Preview};
        let pid = Pid::generate();
        let mut config = Config::default();
        let source = sense(pid, &config, false, 0.).unwrap();
        let d = Deployment::direct(
            source.schema.clone(),
            Model::rule("1 - x0", source.values.len(), 1).unwrap(),
            100_000_000,
        )
        .unwrap();
        let answer = Preview::run(&d, &source).unwrap();
        let mut actual = Bench::new(&config).unwrap();
        actual
            .update(answer.commands[0].value == 1., config.constant)
            .unwrap();
        assert_eq!(actual.engine.value(actual.flux), Some(Reading::Real(800.)));
        config.wired = false;
        assert!(Preview::run(&d, &sense(pid, &config, false, 0.).unwrap()).is_err());
    }

    #[test]
    fn trigger_clear_and_quiesce() {
        let c = Config::default();
        let mut b = Bench::new(&c).unwrap();
        b.update(true, c.constant).unwrap();
        assert_eq!(b.engine.value(b.flux), Some(Reading::Real(800.)));
        b.update(false, c.constant).unwrap();
        assert_eq!(b.engine.value(b.flux), Some(Reading::Real(0.)));
        assert_eq!(b.engine.next_due(), None);
    }

    #[test]
    fn signal_exhibit_checks_both_sides_of_expiry_and_gate_hysteresis() {
        for ns in [1, 99_999_999, 100_000_000, 100_000_001] {
            let readings = sample(ns).unwrap();
            assert_eq!(readings.len(), 8);
            for reading in readings {
                assert!(reading.within_tolerance(), "{ns}: {reading:?}");
            }
        }
    }

    #[test]
    fn cleared_sensor_and_two_placed_housings_have_no_pending_redraw_or_wake() {
        use lince_content::{
            harness::{StageDouble, headless_content},
            rows::Action,
            vocab::Lod,
        };
        fn named(w: &World, item: ItemId, name: &str) -> NodeIdx {
            w.rows
                .semantics
                .iter()
                .find_map(|(&n, s)| {
                    (w.rows.item[n as usize] == item && s.name.as_deref() == Some(name))
                        .then_some(n)
                })
                .expect(name)
        }

        fn press(stage: &mut StageDouble, item: ItemId, label: &str) {
            let w = stage.w();
            let n = named(w, item, label);
            let Some(Action::Fn(click)) = w.rows.handlers[&n].click.clone() else {
                panic!("{label}")
            };
            click(w, n);
            stage.pump();
        }

        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1800., 1400.]);
        let source = Pid::generate();
        declare(stage.w(), 1, KIND, "Sensor", &[], source, 0);
        stage.place(1, [0., 0.], [800., 600.], Lod::Live);
        let driven = serde_json::json!({"Driven": source.ulid()});
        let settings = [(
            "lamp.lens-binding.v1".into(),
            Value::Text(driven.to_string().into()),
        )];
        housing::declare(stage.w(), 2, "Constant lamp", &[], Pid::generate(), 0);
        housing::declare(stage.w(), 3, "Driven lamp", &settings, Pid::generate(), 0);
        stage.place(2, [900., 0.], [800., 600.], Lod::Live);
        stage.place(3, [0., 700.], [800., 600.], Lod::Live);
        stage.pump();
        let lamp = |stage: &StageDouble, item| {
            let w = &stage.c.w;
            let n = named(w, item, "Lens brightness");
            w.rows.text[&n].text.clone()
        };
        let constant = lamp(&stage, 2);
        let dark = lamp(&stage, 3);
        let jobs = stage.w().jobs.stats.started;
        let quiet = |stage: &mut StageDouble| {
            let before = stage.stats.txns;
            assert_eq!(stage.w().next_timer(), None);
            assert!(!stage.c.has_work());
            assert!(!stage.w().run_timers(lince_wire::now_ns() + 60_000_000_000));
            assert_eq!(stage.pump(), 0);
            assert_eq!(stage.stats.txns, before);
            assert_eq!(stage.w().jobs.in_flight(), 0);
            assert_eq!(stage.w().jobs.stats.started, jobs);
            assert!(stage.frame_requests.is_empty());
            assert_eq!(stage.stats.frames_answered, 0);
        };
        quiet(&mut stage);
        press(&mut stage, 1, "Trigger sensor");
        let lit = lamp(&stage, 3);
        assert!(lit.contains("800.0 lm"));
        assert_ne!(lit, dark);
        assert_eq!(lamp(&stage, 2), constant);
        quiet(&mut stage);
        press(&mut stage, 1, "Clear sensor");
        assert_eq!(lamp(&stage, 3), dark);
        assert_eq!(lamp(&stage, 2), constant);
        quiet(&mut stage);
    }
}
