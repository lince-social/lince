use crate::{
    lab_form,
    store::{ComponentKinds, Entry},
};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "workspace.steady_heat",
    name: "Steady heat flow",
    description: "Steady heat flow",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.steady_heat.seeded",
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
use lince_world::steady_heat::{self, Face};
const INITIAL: &str = "slab@1|0.1 0.2 2|fixed 400|film 300 20 0|8";
fn val(s: &str) -> Result<f64, String> {
    s.parse().map_err(|_| "invalid numeric boundary".into())
}
fn face(s: &str) -> Result<Face, String> {
    match s.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["fixed", k] => Ok(Face::Fixed(val(k)?)),
        ["film", k, h, e] => Ok(Face::Film {
            ambient: val(k)?,
            h: val(h)?,
            emissivity: val(e)?,
        }),
        _ => Err("expected fixed K or film ambient_K h emissivity".into()),
    }
}
fn describe(s: &str) -> Result<String, String> {
    let p: Vec<_> = s.split('|').collect();
    let &[id, shape, left, right, n] = p.as_slice() else {
        return Err("invalid source".into());
    };
    if id.trim().is_empty() {
        return Err("source region required".into());
    }
    let dimensions: Vec<_> = shape.split_whitespace().collect();
    let &[l, a, k] = dimensions.as_slice() else {
        return Err("expected length area conductivity".into());
    };
    let n: usize = n
        .parse()
        .ok()
        .filter(|n| (1..=4096).contains(n))
        .ok_or("Axial cells must be a whole number from 1 to 4096.")?;
    let field = steady_heat::solve(val(l)?, val(a)?, val(k)?, [face(left)?, face(right)?], n)?;
    let mut out = format!(
        "Solved {id} · {n} axial cells · {shape}\nLeft {left} · Right {right}\nHeat flux {0:.5} W/m² · integrated power {1:.5} W\nBoundary residual {2:.3e}\nPosition (m)     temperature (K)",
        field.flux, field.power, field.residual
    );
    for (i, (x, t)) in field.samples.iter().enumerate() {
        if i % (n / 8).max(1) == 0 || i == n {
            out.push_str(&format!("\n{x:.5}     {t:.4}"));
        }
    }
    Ok(out)
}
const FORM: lab_form::Form = lab_form::Form {
    initial: INITIAL,
    fields: &[
        ("Source region and revision", "slab@1"),
        (
            "Thickness (m), area (m²), conductivity (W/m K)",
            "0.1 0.2 2",
        ),
        ("Left boundary", "fixed 400"),
        ("Right boundary", "film 300 20 0"),
        ("Axial cells", "8"),
    ],
    actions: &["Solve"],
    describe,
    edit: |_, _, v| {
        let doc = v.join("|");
        let r = describe(&doc)?;
        Ok((doc, r))
    },
    fields_of: |d| lab_form::joined::<5>(d, '|'),
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_identifies_the_solved_inputs_and_rejects_invalid_counts() {
        let before = describe(INITIAL).unwrap();
        let edited = INITIAL.replace("fixed 400", "fixed 600");
        let after = describe(&edited).unwrap();
        assert!(before.contains("Left fixed 400") && before.contains("200.00000 W"));
        assert!(after.contains("Left fixed 600") && after.contains("600.00000 W"));
        for count in ["oops", "0", "4097"] {
            let invalid = edited.replace("|8", &format!("|{count}"));
            assert!(describe(&invalid).unwrap_err().contains("Axial cells"));
        }
    }
}
