use crate::{
    lab_form,
    store::{ComponentKinds, Entry},
};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "workspace.thermal_fidelity",
    name: "Thermal model transition",
    description: "Thermal model transition",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.thermal_fidelity.seeded",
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
use lince_network_solver::thermal_model;
use lince_world::transient_heat::Slab;
use serde::{Deserialize, Serialize};
const INITIAL: &str = "0.02 10 10 20 2";
#[derive(Serialize, Deserialize)]
struct State {
    model: String,
    nanos: u64,
    revision: u64,
    nodes: Vec<f64>,
    reference: Vec<f64>,
    coarse: bool,
    error: f64,
}
fn slab(spec: &str) -> Result<(Slab, f64), String> {
    let v = spec
        .split_whitespace()
        .map(|s| s.parse::<f64>().map_err(|_| "bad number"))
        .collect::<Result<Vec<_>, _>>()?;
    let &[length, k, film, source_w, tol] = v.as_slice() else {
        return Err("expected thickness, conductivity, film, power and mapping tolerance".into());
    };
    if ![length, k, film, tol]
        .iter()
        .all(|x| x.is_finite() && *x > 0.)
        || !source_w.is_finite()
    {
        return Err("invalid material or operating condition".into());
    }
    Ok((
        Slab {
            length,
            area: 0.1,
            k,
            density: 1000.,
            cp: 500.,
            source_w,
            ambient: 293.15,
            film,
            emissivity: 0.,
        },
        tol,
    ))
}
fn state(text: &str) -> Result<State, String> {
    if text.starts_with('{') {
        serde_json::from_str(text).map_err(|e| e.to_string())
    } else {
        slab(text)?;
        Ok(State {
            model: text.into(),
            nanos: 0,
            revision: 1,
            nodes: vec![293.15; 33],
            reference: vec![293.15; 33],
            coarse: false,
            error: 0.,
        })
    }
}
fn describe(text: &str) -> Result<String, String> {
    let s = state(text)?;
    let (law, tol) = slab(&s.model)?;
    let t = Slab::mean(&s.nodes);
    let r = Slab::mean(&s.reference);
    Ok(format!(
        "Slab@{} · {} · {:.3} s\nTemperature {t:.5} K · fine reference {r:.5} K · difference {:.5} K\nStored energy {:.6} J (zero at 0 K) · discarded spatial spread {:.6} K\nBiot {:.5}, limit 0.1 · allowed deviation {tol} K",
        s.revision,
        if s.coarse {
            "M6 thermal R–C"
        } else {
            "spatial conduction"
        },
        s.nanos as f64 * 1e-9,
        t - r,
        law.capacity() * t,
        s.error,
        law.biot()
    ))
}
/// The slab's model, its one field.
fn fields_of(doc: &str) -> Vec<Option<String>> {
    state(doc).map_or_else(|_| Vec::new(), |s| vec![Some(s.model)])
}
const FORM: lab_form::Form = lab_form::Form {
    initial: INITIAL,
    fields: &[(
        "Thickness (m), k (W/m K), h (W/m² K), power (W), tolerance (K)",
        INITIAL,
    )],
    actions: &[
        "Reset slab",
        "Advance 1 s",
        "Switch to lumped",
        "Refine to spatial",
    ],
    describe,
    edit: |old, a, v| {
        let mut s = if a == "Reset slab" {
            state(&v[0])?
        } else {
            state(old)?
        };
        if s.model != v[0] {
            return Err("apply changed source with Reset slab".into());
        }
        let (law, tol) = slab(&s.model)?;
        match a {
            "Switch to lumped" if !s.coarse => {
                let p = thermal_model::project(&s.nodes, law.capacity(), law.biot(), tol)?;
                s.error = p.max_error_k;
                s.nodes.fill(p.kelvin);
                s.coarse = true;
                s.revision += 1;
            }
            "Refine to spatial" if s.coarse => {
                s.coarse = false;
                s.revision += 1;
            }
            "Advance 1 s" => {
                let next = s.nanos.checked_add(1_000_000_000).ok_or("clock overflow")?;
                for _ in 0..8 {
                    s.reference = law.advance(&s.reference, 0.125)?.temperature
                }
                if s.coarse {
                    let p = thermal_model::project(&s.nodes, law.capacity(), law.biot(), tol)?;
                    let t = thermal_model::advance(
                        148,
                        s.revision,
                        s.nanos,
                        next,
                        p,
                        2. * law.film * law.area,
                        law.ambient,
                        law.source_w,
                    )
                    .map_err(|e| format!("M6 step refused: {e:?}"))?;
                    s.nodes.fill(t)
                } else {
                    s.nodes = law.advance(&s.nodes, 1.)?.temperature
                }
                s.nanos = next;
            }
            _ => {}
        }
        let doc = serde_json::to_string(&s).map_err(|e| e.to_string())?;
        let shown = describe(&doc)?;
        Ok((doc, shown))
    },
    fields_of,
};
