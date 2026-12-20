//! The operator freezes the specimen and the acceptance band before entering
//! a reading. Only the study owner resolves the corresponding field sample.
use super::{Attempt, Inputs, Key, Selection, Session, records};
use crate::driver::ailuros_project::{Castle, assembly::motion, caption, part::loads::network};
use lince_ailuros_project::{
    session::revision_of,
    study::measurement::{
        Setup,
        trial::{self, Reading, Trial},
    },
};
use lince_content::{rows::NodeIdx, world::World};
use lince_controls::look;
use lince_world::{connected_heat::Trace, elasticity::selected};
use std::rc::Rc;

fn heat(trace: &Trace, region: &str, ns: u64, selection: &Selection) -> Result<f64, String> {
    let mut matches = trace.frames.iter().filter(|f| {
        let at = f.seconds * 1e9;
        (0.0..=9_007_199_254_740_991.).contains(&at) && at.round() as u64 == ns
    });
    let f = matches
        .next()
        .ok_or_else(|| format!("No saved heat sample at {ns} ns."))?;
    if matches.next().is_some() {
        return Err("Choose an unambiguous heat sample time.".into());
    }
    let nodes = f
        .temperatures_k
        .get(region)
        .ok_or_else(|| format!("No heat region {region}."))?;
    let cells = selection.calculation.mesh["through_thickness"]
        .as_array()
        .and_then(|regions| regions.iter().find(|r| r["region"] == region))
        .and_then(|r| r["cells"].as_u64())
        .ok_or("Missing saved thermal mesh.")?;
    if !(2..=64).contains(&cells)
        || nodes.len() != cells as usize + 1
        || nodes.iter().any(|t| !t.is_finite() || *t <= 0.)
    {
        return Err("Review the saved temperatures and number of slab cells.".into());
    }
    // Equal cells. The two end nodes each have half an interior node's capacity.
    Ok(nodes.windows(2).map(|p| 0.5 * (p[0] + p[1])).sum::<f64>() / cells as f64)
}
fn prediction(s: &Session, t: &Trial, selection: &Selection) -> Result<f64, String> {
    t.current(s)?;
    if !selection.calculation.finished || selection.inputs != t.inputs {
        return Err("Repeat the study for these inputs first.".into());
    }
    let k = Key::new(&t.kind, &t.study)?;
    let x = match k.kind.as_str() {
        "heat" if selection.producer == network::SOLVER => {
            heat(&k.result::<Trace>(s)?.data, &t.quantity, t.at_ns, selection)?
        }
        "elastic" if selection.producer == selected::SOLVER => {
            let axis = match t.quantity.as_str() {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                _ => return Err("Choose x, y or z.".into()),
            };
            k.result::<selected::Field>(s)?.data.mean_loaded_mm[axis]
        }
        "motion" => {
            let trace = motion::trace(s, &k.id, &mut Inputs::default())?;
            let p = &trace.sample(t.at_ns)?.pose;
            if t.quantity == "wheel" {
                p.wheel_travel_m * 1000.
            } else {
                p.body_travel_m * 1000.
            }
        }
        _ => return Err("Select a current heat, elastic or motion result.".into()),
    };
    x.is_finite()
        .then_some(x)
        .ok_or_else(|| "No finite prediction at that sample.".into())
}

pub(in crate::driver::ailuros_project) fn freeze(
    s: &mut Session,
    k: &Key,
    values: [String; 5],
) -> Result<(), String> {
    let [id, specimen, quantity, time, limit] = values;
    Attempt::check(s, &k.kind, &k.id)?;
    let selection = Selection::current(s, &k.kind, &k.id)?;
    let t = Trial {
        id,
        specimen,
        quantity,
        kind: k.kind.clone(),
        study: k.id.clone(),
        unit: if k.kind == "heat" { "K" } else { "mm" }.into(),
        at_ns: time
            .parse()
            .map_err(|_| "Enter a nonnegative whole sample time in ns.")?,
        tolerance: limit
            .parse()
            .map_err(|_| "Give a positive absolute comparison limit.")?,
        revision: revision_of(s.project(), s.entry(), s.sources()).0,
        producer: selection.producer.clone(),
        input_basis: selection.input_basis(s)?,
        inputs: selection.inputs.clone(),
    };
    prediction(s, &t, &selection)?;
    t.freeze(s)
}

pub(in crate::driver::ailuros_project) fn review(s: &Session, id: &str) -> Result<String, String> {
    let r = trial::assess(s, id, |t, c| prediction(s, t, c))?;
    let t = &r.trial;
    let mut lines = vec![
        format!("{} · {} · {}", t.id, r.status.id(), r.reason),
        format!(
            "{} · {} {} · {} at {} ns · allowed difference {} {} · frozen at {}",
            t.specimen, t.kind, t.study, t.quantity, t.at_ns, t.tolerance, t.unit, t.revision
        ),
    ];
    if let Some(x) = r.predicted {
        lines.push(format!("Prediction · {x} {}", t.unit));
    }
    for o in &r.observations {
        lines.push(format!(
            "{} · measured {} {} · {}",
            o.id,
            o.value,
            t.unit,
            o.acquisition.describe()
        ));
    }
    Ok(lines.join("\n"))
}

pub(super) fn controls(w: &mut World, parent: NodeIdx, v: &Rc<Castle>, kind: NodeIdx, id: NodeIdx) {
    records::section(w, parent, v, "Physical comparison", move |w, body, v| {
        caption(
            w,
            body,
            "Freeze an absolute limit for the saved result. For heat choose a region mean in K. For elastic use the loaded face mean x, y or z in mm at 0 ns. For motion use body or wheel travel in mm at a saved sample.",
        );
        let spec = records::fields(
            w,
            body,
            [
                ("Physical trial name", "first", 116.),
                ("Physical specimen", "", 170.),
                ("Study quantity", "", 120.),
                ("Sample ns", "0", 140.),
                ("Allowed difference", "", 108.),
            ],
        );
        let trial = spec[0];
        let row = look::wrap_row(w, body);
        records::action(w, row, v, "Freeze physical comparison", move |w, s| {
            let key = Key::new(&records::string(w, kind), &records::string(w, id))?;
            freeze(s, &key, records::values(w, spec))?;
            Ok("Comparison frozen. Enter only an actual observation for this specimen.".into())
        });
        caption(
            w,
            body,
            "Use a new observation name for each reading. Give the original acquisition time in Unix milliseconds, or now for a live reading. Recording a value never starts a worker or a device.",
        );
        let measured = records::fields(
            w,
            body,
            [
                ("Study reading name", "", 126.),
                ("Measured study value", "", 122.),
                ("Study instrument", "", 150.),
                ("Study configuration", "", 200.),
                ("Study acquisition time", "", 150.),
                ("Study uncertainty", "", 110.),
            ],
        );
        let row = look::wrap_row(w, body);
        records::action(w, row, v, "Record study observation", move |w, s| {
            let (t, pin) = Trial::open(s, &records::string(w, trial))?;
            let [id, raw, instrument, config, time, error] = records::values(w, measured);
            let r = Reading {
                id,
                trial: t.id,
                trial_sha256: pin,
                value: raw
                    .parse()
                    .map_err(|_| format!("Enter the measured value in {}.", t.unit))?,
                acquisition: Setup::read(&instrument, &config, &time, &error, &t.unit)?,
            };
            r.record(s)?;
            Ok(format!("Recorded {} · {} {}", r.id, r.value, t.unit))
        });
        records::show(w, body, v, "Study observations", move |w, s| {
            review(s, &records::string(w, trial))
        });
    });
}
