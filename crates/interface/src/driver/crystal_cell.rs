use crate::{
    lab_form,
    store::{ComponentKinds, Entry},
};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "workspace.crystal_cell",
    name: "Periodic crystal cell",
    description: "Periodic crystal cell",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.crystal_cell.seeded",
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
use lince_specimen::crystal::{Crystal, read_cif, reference};
use serde::{Deserialize, Serialize};

const FIXTURE: &str = include_str!("../../../specimen/tests/data/cell.cif");
#[derive(Serialize, Deserialize)]
struct Saved {
    cif: String,
    copies: [u16; 3],
}
impl Saved {
    fn load(text: &str) -> Result<Self, String> {
        if text.is_empty() {
            Ok(Self {
                cif: FIXTURE.to_string(),
                copies: [1; 3],
            })
        } else {
            serde_json::from_str(text).map_err(|e| e.to_string())
        }
    }
}
fn words<const N: usize>(s: &str) -> Result<[&str; N], String> {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| format!("expected {N} values"))
}
fn preview(crystal: &Crystal<'_>, copies: [u16; 3]) -> Result<String, String> {
    use std::fmt::Write;
    let images = crystal.supercell(copies, 4096)?;
    let basis = crystal.lattice_vectors();
    let mut out = format!(
        "{} source sites · {} symmetry operators · {} images\nLattice vectors in Å: {:?}\n",
        crystal.sites().len(),
        crystal.operators().len(),
        images.len(),
        basis
    );
    for site in crystal.sites() {
        writeln!(
            out,
            "{} · fractional {:?} · occupancy {}",
            site.label,
            site.fractional.map(|p| p.value),
            site.occupancy.value
        )
        .unwrap();
    }
    for image in images.iter().take(64) {
        let xyz: [f64; 3] =
            std::array::from_fn(|i| (0..3).map(|j| basis[j][i] * image.fractional[j]).sum());
        writeln!(
            out,
            "{} · operator {} · tile {:?} · {:.3?} Å",
            crystal.sites()[image.source_site].label,
            image.operator + 1,
            image.lattice,
            xyz
        )
        .unwrap();
    }
    if images.len() > 64 {
        writeln!(out, "Showing the first 64 of {} images.", images.len()).unwrap();
    }
    let masses = |z| match z {
        6 => Some(12.011),
        8 => Some(15.999),
        _ => None,
    };
    let checks = reference::compare(crystal, masses, 1e-6, 0.001)?;
    if let Some(counts) = checks.formula {
        for (z, c) in counts {
            writeln!(
                out,
                "Z={z} · expanded {} · formula {} · {}",
                c.expanded,
                c.stated,
                if c.within_tolerance() {
                    "match"
                } else {
                    "mismatch"
                }
            )
            .unwrap();
        }
    }
    if let Ok(d) = crystal.density_g_cm3(masses) {
        writeln!(out, "Ideal cell density {d:.6} g/cm³").unwrap();
    }
    Ok(out)
}
fn describe(text: &str) -> Result<String, String> {
    let s = Saved::load(text)?;
    preview(&read_cif(&s.cif)?, s.copies)
}
/// The accepted cell and supercell; the site fields name an edit to make, not the document.
fn fields_of(text: &str) -> Vec<Option<String>> {
    let Ok(s) = Saved::load(text) else {
        return Vec::new();
    };
    let cell = read_cif(&s.cif).ok().map(|c| {
        c.cell()
            .iter()
            .map(|n| n.value.to_string())
            .collect::<Vec<_>>()
            .join(" ")
    });
    let [x, y, z] = s.copies;
    vec![None, None, None, cell, Some(format!("{x} {y} {z}"))]
}
fn edit(text: &str, action: &str, v: &[String]) -> Result<(String, String), String> {
    let mut s = Saved::load(text)?;
    let mut c = read_cif(&s.cif)?;
    match action {
        "Apply site edit" => c.edit_site(
            &v[0],
            words(&v[1])?,
            (!v[2].is_empty()).then_some(v[2].as_str()),
        )?,
        "Apply cell" => c.set_cell(words(&v[3])?)?,
        "Preview supercell" => {
            let [x, y, z] = words(&v[4])?;
            let num = |s: &str| s.parse::<u16>().map_err(|_| "invalid repeat count");
            s.copies = [num(x)?, num(y)?, num(z)?];
        }
        _ => return Err("unknown crystal edit".into()),
    }
    let mut cif = Vec::new();
    c.write_to(&mut cif)?;
    let report = preview(&c, s.copies)?;
    s.cif = String::from_utf8(cif).map_err(|e| e.to_string())?;
    Ok((
        serde_json::to_string(&s).map_err(|e| e.to_string())?,
        report,
    ))
}
const FORM: (lab_form::Form, lab_form::FileExchange) = (
    lab_form::Form {
        initial: "",
        fields: &[
            ("Site label", "O1"),
            ("Fractional x y z", ".25 .1 .2"),
            ("Occupancy", ".5"),
            ("Cell a b c (Å), α β γ (degrees)", "5 5 8 90 90 120"),
            ("Supercell x y z", "2 1 1"),
        ],
        actions: &["Apply site edit", "Apply cell", "Preview supercell"],
        describe,
        edit,
        fields_of,
    },
    lab_form::FileExchange {
        read: |text| {
            serde_json::to_string(&Saved {
                cif: text.into(),
                copies: [1; 3],
            })
            .map_err(|e| e.to_string())
        },
        write: |source| Ok(Saved::load(source)?.cif),
    },
);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supercell_retains_source_across_reopen() {
        let v = ["O1", ".125 .1 .2", ".5", "5 5 8 90 90 120", "2 3 1"].map(str::to_string);
        let (edited, _) = edit("", "Apply site edit", &v).unwrap();
        let (saved, shown) = edit(&edited, "Preview supercell", &v).unwrap();
        assert!(shown.contains("18 images"));
        assert!(
            Saved::load(&saved)
                .unwrap()
                .cif
                .contains("preserve this text")
        );
        assert_eq!(describe(&saved).unwrap(), shown);
    }
}
