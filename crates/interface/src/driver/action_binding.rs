//! Map a focused keyboard or numeric control to the lamp's public brightness action.
pub(super) mod controller;
mod delegated;
use crate::store::{ComponentKinds, Entry};
pub(crate) use delegated::Connection;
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
const KIND: &str = "laboratory.action_binding";
const KEY: &str = "action_binding.definition.v1";
pub(crate) const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Lamp action binding",
    description: "Map a focused keyboard or numeric control to the lamp's public brightness action.",
    size: [700., 500.],
    group: StoreGroup::Castles,
};
pub(crate) const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "action_binding.seeded",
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
            let panel = controller::scroll(w, parent);
            let row = look::row(w, panel, 5.);
            let h = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::TITLE, look::INK),
                "Lamp action binding",
            );
            w.rows.handlers.entry(h).or_default().drag = true;
            look::button(w, row, "Remove", move |w| {
                w.remove(&[item]);
                crate::store::forget(w, &[item]);
            });
            if !w.is_inert(item) {
                let local = w.cell_source(item).is_none();
                controls(w, panel, cfg, pid, local);
            }
        }),
    );
    true
}

use lince_kernel::{
    Activity, ControlMap, Dim, End, Port, PortId, Quantity, Stepping, Ty, Value as Reading,
    control_map,
};
use std::cell::RefCell;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Config {
    key: u32,
    maximum_lumens: f64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            key: 0x20,
            maximum_lumens: 800.,
        }
    }
}
struct Binding {
    activity: Activity,
    input: PortId,
    out: End,
    level: f64,
}
impl Binding {
    fn new(c: &Config) -> Result<Self, String> {
        if !(0.0..=100_000.).contains(&c.maximum_lumens) {
            return Err("Brightness range must be 0–100000 lm.".into());
        }
        let map = ControlMap {
            name: "Set lamp brightness".into(),
            input: Port::input("level", Ty::real(Dim::NONE)),
            output: Port::output("brightness", Ty::real(Dim::LUMINOUS)),
            gain: Quantity::new(c.maximum_lumens, Dim::LUMINOUS),
            offset: Quantity::new(0., Dim::LUMINOUS),
        };
        let mut a = Activity::new("Lamp controller", 32);
        let n = a
            .add(
                "Lamp",
                1,
                Arc::new(control_map(&map).map_err(|e| e.to_string())?),
            )
            .map_err(|e| e.to_string())?;
        let i = a.end(n, "level").map_err(|e| e.to_string())?;
        let out = a.end(n, "brightness").map_err(|e| e.to_string())?;
        let input = a
            .expose(i, "normalized brightness")
            .map_err(|e| e.to_string())?;
        a.run_to(0);
        Ok(Self {
            activity: a,
            input,
            out,
            level: 0.,
        })
    }
    fn observe(
        &self,
        pid: Pid,
        c: &Config,
    ) -> Result<lince_laboratory::geist::control::store::Snapshot, String> {
        let actual = match self.activity.value(self.out) {
            Some(Reading::Real(v)) => v,
            None if self.level == 0. => 0.,
            _ => return Err("No live brightness".into()),
        };
        controller::observation(
            format!("lince.lamp.level.{pid}"),
            c.maximum_lumens.to_bits(),
            Channel::real("level", "1", 0., 1.),
            self.level,
            [
                (Channel::real("brightness", "lm", 0., 100_000.), actual),
                (
                    Channel::real("maximum", "lm", 0., 100_000.),
                    c.maximum_lumens,
                ),
            ],
        )
    }
    fn invoke(&mut self, level: f64) -> Result<f64, String> {
        if !(0.0..=1.).contains(&level) {
            return Err("Level must be between zero and one.".into());
        }
        self.activity
            .set_input(self.input, Reading::Real(level))
            .map_err(|e| format!("{e:?}"))?;
        self.activity.run_to(self.activity.now());
        match self.activity.value(self.out) {
            Some(Reading::Real(v)) if v.is_finite() => {
                self.level = level;
                Ok(v)
            }
            _ => Err("Missing brightness output".into()),
        }
    }
}
fn controls(w: &mut World, p: NodeIdx, cfg: Signal<Config>, pid: Pid, local: bool) {
    let c = w.get(cfg);
    let a = Rc::new(RefCell::new(Binding::new(&c)));
    let key = look::input(
        w,
        p,
        LayoutStyle::default(),
        "Control key (Space or one character)",
        &if c.key == 32 {
            "Space".into()
        } else {
            char::from_u32(c.key).unwrap_or(' ').to_string()
        },
        12,
    );
    let gain = look::input(
        w,
        p,
        LayoutStyle::default(),
        "Maximum luminous flux (lm)",
        &c.maximum_lumens.to_string(),
        16,
    );
    let numeric = look::input(
        w,
        p,
        LayoutStyle::default(),
        "Normalized action level (0–1)",
        "1",
        16,
    );
    let status = w.signal(Arc::<str>::from("Lamp off · 0 lm"));
    let held = w.signal(false);
    let serial = Rc::new(std::cell::Cell::new(0u64));
    let invoke: controller::Invoke = {
        let a = a.clone();
        Rc::new(move |w, x| {
            let v = a
                .borrow_mut()
                .as_mut()
                .map_err(|e| e.to_string())?
                .invoke(x)?;
            if w.rt.signal_alive(status.id) {
                w.set(status, format!("Lamp action · {v:.2} lm").into());
            }
            Ok(())
        })
    };
    let policy = local.then(|| {
        let owner = a.clone();
        controller::Panel::new(
            w,
            serial.clone(),
            Rc::new(move |w| {
                let cfg = w.peek(cfg).ok_or("Closed lamp mapping")?;
                owner
                    .borrow()
                    .as_ref()
                    .map_err(|e| e.to_string())?
                    .observe(pid, &cfg)
            }),
            invoke.clone(),
        )
    });
    let send = {
        let serial = serial.clone();
        let panel = policy.clone();
        Rc::new(move |w: &mut World, x: f64| {
            if let Some(panel) = &panel {
                panel.manual(w);
            }
            serial.set(serial.get().wrapping_add(1));
            if let Err(e) = invoke(w, x) {
                w.set(status, e.into());
            }
        })
    };
    let save = a.clone();
    let mapping_serial = serial.clone();
    let change_mapping = policy.clone();
    look::button(w, p, "Save control mapping", move |w| {
        let name = look::field_text(w, key);
        let mut chars = name.chars();
        let mapped = if name.eq_ignore_ascii_case("space") {
            32
        } else if let Some(ch) = chars.next()
            && chars.next().is_none()
        {
            u32::from(ch)
        } else {
            w.set(status, "Choose Space or one character.".into());
            return;
        };
        let next = Config {
            key: mapped,
            maximum_lumens: look::field_text(w, gain).parse().unwrap_or(f64::NAN),
        };
        match Binding::new(&next) {
            Ok(b) => {
                if let Some(panel) = &change_mapping {
                    panel.manual(w);
                }
                mapping_serial.set(mapping_serial.get().wrapping_add(1));
                *save.borrow_mut() = Ok(b);
                w.set(held, false);
                w.set(cfg, next);
                w.set(status, "Mapping saved. Lamp off.".into());
            }
            Err(e) => w.set(status, e.into()),
        }
    });
    let action = send.clone();
    look::button(w, p, "Invoke brightness action", move |w| {
        let x = look::field_text(w, numeric).parse().unwrap_or(f64::NAN);
        action(w, x);
    });
    let detector = look::label(w, p, look::BODY, look::INK, "Proximity sensor area");
    let sensor = send.clone();
    w.on_hover(detector, move |w, _, inside| {
        sensor(w, if inside { 1. } else { 0. })
    });
    if let Some(panel) = &policy {
        delegated::controls(w, p, pid, &serial, send.clone(), status, panel.clone());
    }
    let focus = look::button(w, p, "Focus lamp controller", |_| {});
    let press = send.clone();
    look::on_key(w, focus, move |w, _, code, repeat| {
        if code == 0xff1b {
            w.set_focus(None);
            return true;
        }
        if code != w.get(cfg).key {
            return false;
        }
        if !repeat {
            w.set(held, true);
            press(w, 1.);
        }
        true
    });
    let release = send.clone();
    w.rows.handlers.entry(focus).or_default().key_release = Some(Rc::new(move |w, _, code| {
        if code == w.get(cfg).key && w.get(held) {
            w.set(held, false);
            release(w, 0.);
        }
    }));
    w.effect(move |w| {
        if w.focus_tracked() != Some(focus) && w.get(held) {
            w.set(held, false);
            send(w, 0.);
        }
    });
    look::value_label(
        w,
        p,
        LayoutStyle::default(),
        look::BODY,
        look::INK,
        "Lamp action status",
        move |w| w.get(status),
    );
    if let Some(panel) = policy {
        panel.build(w, p);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_gain_and_cancel() {
        let mut b = Binding::new(&Config::default()).unwrap();
        assert_eq!(b.invoke(0.25).unwrap(), 200.);
        assert_eq!(b.invoke(0.).unwrap(), 0.);
        assert!(b.invoke(1.1).is_err());
    }
}
