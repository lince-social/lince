use crate::{
    lab_form,
    store::{ComponentKinds, Entry},
};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "workspace.heat_history",
    name: "Thermal history",
    description: "Thermal history",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.heat_history.seeded",
    seed_ops: |_, _| vec![],
};
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != ENTRY.kind {
        return false;
    }
    lab_form::open(w, item, title, settings, pid, &FORM);
    true
}
use lince_world::transient_heat::Slab;
use serde::{Deserialize, Serialize};
const SOURCE: &str = "slab@1|0.02 0.1 10 1000 500|350 300 10 0 0|16 2";
#[derive(Deserialize, Serialize)]
struct History {
    source: String,
    t: f64,
    field: Vec<f64>,
    lost: f64,
    balance: f64,
    points: Vec<(f64, f64)>,
    cancelled: bool,
}
fn parameters(s: &str) -> Result<(&str, Slab, f64, usize, f64), String> {
    let p: Vec<_> = s.split('|').collect();
    let &[id, geometry, bc, timing] = p.as_slice() else {
        return Err("expected region, material, boundary and time controls".into());
    };
    let nums = |s: &str| {
        s.split_whitespace()
            .map(|x| x.parse::<f64>().map_err(|_| "invalid number"))
            .collect::<Result<Vec<_>, _>>()
    };
    let g = nums(geometry)?;
    let b = nums(bc)?;
    let t = nums(timing)?;
    let &[length, area, k, density, cp] = g.as_slice() else {
        return Err("five material inputs required".into());
    };
    let &[initial, ambient, film, emissivity, source_w] = b.as_slice() else {
        return Err("five thermal inputs required".into());
    };
    let &[n, dt] = t.as_slice() else {
        return Err("expected cells and time step".into());
    };
    if id.trim().is_empty()
        || !(2.0..=256.).contains(&n)
        || n.fract() != 0.
        || !(1e-6..=3600.).contains(&dt)
    {
        return Err("invalid region, mesh or time step".into());
    }
    Ok((
        id,
        Slab {
            length,
            area,
            k,
            density,
            cp,
            source_w,
            ambient,
            film,
            emissivity,
        },
        initial,
        n as usize,
        dt,
    ))
}
fn reset(s: &str) -> Result<History, String> {
    let (_, slab, t, n, dt) = parameters(s)?;
    let field = vec![t; n + 1];
    slab.advance(&field, dt)?;
    Ok(History {
        source: s.into(),
        t: 0.,
        field,
        lost: 0.,
        balance: 0.,
        points: vec![(0., t)],
        cancelled: false,
    })
}
fn read(s: &str) -> Result<History, String> {
    if s.starts_with('{') {
        serde_json::from_str(s).map_err(|e| e.to_string())
    } else {
        reset(s)
    }
}
fn describe(s: &str) -> Result<String, String> {
    let h = read(s)?;
    let (id, slab, initial, n, _) = parameters(&h.source)?;
    if h.field.len() != n + 1 {
        return Err("stored mesh mismatch".into());
    }
    let mean = Slab::mean(&h.field);
    let bi = slab.biot();
    let mut r = format!(
        "Source {id} · time {:.3} s · {}\nTemperature (K): surface {:.5}, centre {:.5}, mean {mean:.5}\nSource {:.5} J · outward {:.5} J · balance residual {:.3e} J\nConvection Bi = {bi:.5}",
        h.t,
        if h.cancelled { "cancelled" } else { "ready" },
        h.field[0],
        h.field[n / 2],
        h.t * slab.source_w,
        h.lost,
        h.balance
    );
    if bi < 0.1 && slab.film > 0. && slab.emissivity == 0. && slab.source_w == 0. {
        let exact = slab.ambient
            + (initial - slab.ambient)
                * (-2. * slab.film * slab.area * h.t / slab.capacity()).exp();
        r.push_str(&format!(" · lumped reference {exact:.5} K"))
    }
    for (time, t) in h.points.iter().rev().take(8).rev() {
        r.push_str(&format!("\n{time:.3} s     {t:.5} K"))
    }
    Ok(r)
}
/// The history's source, joined as its four fields.
fn fields_of(doc: &str) -> Vec<Option<String>> {
    read(doc).map_or_else(|_| Vec::new(), |h| lab_form::joined::<4>(&h.source, '|'))
}
const FORM: lab_form::Form = lab_form::Form {
    initial: SOURCE,
    fields: &[
        ("Region@revision", "slab@1"),
        (
            "Thickness area conductivity density cp (SI)",
            "0.02 0.1 10 1000 500",
        ),
        (
            "Initial K, ambient K, film W/m²K, emissivity, source W",
            "350 300 10 0 0",
        ),
        ("Axial cells and time step (s)", "16 2"),
    ],
    actions: &[
        "Apply / reset",
        "Advance one step",
        "Advance 20 steps",
        "Cancel",
    ],
    describe,
    edit: |old, a, v| {
        let source = v.join("|");
        let mut h = if a == "Apply / reset" {
            reset(&source)?
        } else {
            read(old)?
        };
        if a == "Cancel" {
            h.cancelled = true
        } else if a != "Apply / reset" {
            if h.source != source {
                return Err("source changed: reset before advancing".into());
            }
            if h.cancelled {
                return Err("cancelled: reset before advancing".into());
            }
            let (_, slab, _, _, dt) = parameters(&h.source)?;
            for _ in 0..if a == "Advance 20 steps" { 20 } else { 1 } {
                let next = slab.advance(&h.field, dt)?;
                h.t += dt;
                h.lost += next.lost_j;
                h.balance += next.imbalance_j;
                h.field = next.temperature;
                h.points.push((h.t, Slab::mean(&h.field)));
                if h.points.len() > 128 {
                    h.points.remove(0);
                }
            }
        }
        let doc = serde_json::to_string(&h).map_err(|e| e.to_string())?;
        let r = describe(&doc)?;
        Ok((doc, r))
    },
    fields_of,
};
