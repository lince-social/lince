//! Edit a three-terminal filter and inspect two placements on the same PWM stimulus.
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
const KIND: &str = "laboratory.filter_bench";
const KEY: &str = "filter_bench.definition.v1";
pub(crate) const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Reusable electrical subcircuit",
    description: "Edit a three-terminal filter and inspect two placements on the same PWM stimulus.",
    size: [610., 490.],
    group: StoreGroup::Castles,
};
pub(crate) const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "filter_bench.seeded",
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
            let panel = look::column(w, parent, 6.);
            let row = look::row(w, panel, 5.);
            let h = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::TITLE, look::INK),
                "Reusable electrical subcircuit",
            );
            w.rows.handlers.entry(h).or_default().drag = true;
            look::button(w, row, "Remove", move |w| w.remove(&[item]));
            controls(w, panel, cfg);
        }),
    );
    true
}
use lince_mixed_signal::subcircuit::{Parameters, TERMINALS, replay};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Config {
    r: f64,
    c: f64,
    k: f64,
    lx: f64,
    duty: u8,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            r: 1000.,
            c: 1e-6,
            k: 298.15,
            lx: 0.,
            duty: 50,
        }
    }
}
fn controls(w: &mut World, p: NodeIdx, cfg: Signal<Config>) {
    let initial = w.get(cfg);
    let mut field =
        |name: &str, x: f64| look::input(w, p, LayoutStyle::default(), name, &x.to_string(), 20);
    let r = field("Resistance at 298.15 K (Ω)", initial.r);
    let c = field("Capacitance (F)", initial.c);
    let k = field("Local temperature (K)", initial.k);
    let lx = field("Imposed illuminance (lx)", initial.lx);
    let d = field("PWM duty (%)", f64::from(initial.duty));
    let status = w.signal(Arc::<str>::from(
        "drive → R → sense → C → return · initially discharged",
    ));
    look::button(w, p, "Run both placements", move |w| {
        let v = |idx| look::field_text(w, idx).parse().unwrap_or(f64::NAN);
        let next = Config {
            r: v(r),
            c: v(c),
            k: v(k),
            lx: v(lx),
            duty: look::field_text(w, d).parse().unwrap_or(0),
        };
        let model = Parameters {
            ohms_at_298k: next.r,
            farads: next.c,
            kelvin: next.k,
            lux: next.lx,
        };
        let result = replay(model, &TERMINALS, next.duty).and_then(|samples| {
            let mut text = model.netlist()?;
            text.push_str("\nPhoto source 1 nA/lx (return → sense) · PWM period 1 ms");
            // How far the placements are from the integrated exponential and from each other.
            let (mut off, mut apart) = (0.0_f64, 0.0_f64);
            for s in &samples {
                text.push_str(&format!(
                    "\n{} µs · PWM {:.1} V · A {:.4} V · B {:.4} V · reference {:.4} V",
                    s.time_ns / 1000,
                    s.pwm_v,
                    s.sense_v[0],
                    s.sense_v[1],
                    s.reference_v
                ));
                for v in s.sense_v {
                    off = off.max((v - s.reference_v).abs());
                }
                apart = apart.max((s.sense_v[0] - s.sense_v[1]).abs());
            }
            text.push_str(&if off < 0.015 && apart < 1e-9 {
                "\nBoth placements follow the reference within 15 mV and agree with each other"
                    .to_owned()
            } else {
                format!(
                    "\nThe placements depart from the reference by up to {off:.4} V and from each other by up to {apart:.1e} V"
                )
            });
            Ok(text)
        });
        match result {
            Ok(s) => {
                w.set(cfg, next);
                w.set(status, s.into());
            }
            Err(s) => w.set(status, s.into()),
        }
    });
    look::value_label(
        w,
        p,
        LayoutStyle::default(),
        look::BODY,
        look::INK,
        "Subcircuit results",
        move |w| w.get(status),
    );
}
