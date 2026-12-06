use crate::{
    lab_form,
    store::{ComponentKinds, Entry},
};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "workspace.crystal_tensor",
    name: "Oriented elastic properties",
    description: "Oriented elastic properties",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.crystal_tensor.seeded",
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
use lince_specimen::properties::{Evidence, elastic::Stiffness};
const INITIAL: &str =
    "165.7 63.9 79.6 GPa|45|silicon-reference|Zhang et al. 2014, DOI 10.1107/S1600577514004962";
fn describe(s: &str) -> Result<String, String> {
    let parts: Vec<_> = s.split('|').collect();
    let &[constants, angle, revision, reference] = parts.as_slice() else {
        return Err("expected constants, angle, specimen revision and source".into());
    };
    let values: Vec<_> = constants.split_whitespace().collect();
    let &[a, b, c, unit] = values.as_slice() else {
        return Err("expected C11 C12 C44 unit".into());
    };
    let value = |s: &str| {
        s.parse::<f64>()
            .map_err(|_| "invalid numeric property".to_owned())
    };
    let (si, co) = value(angle)?.to_radians().sin_cos();
    if revision.trim().is_empty() || reference.trim().is_empty() {
        return Err("specimen revision and provenance required".into());
    }
    let material = Stiffness::cubic(value(a)?, value(b)?, value(c)?, unit)?;
    let out=material.report([[co,-si,0.],[si,co,0.],[0.,0.,1.]],Evidence{specimen_revision:revision.into(),data_source:reference.into(),conditions:format!("Active rotation of cubic crystal about positive specimen z by {angle} degrees. Linear elasticity, random aggregate; engineering Voigt indices xx yy zz yz xz xy.")})?;
    Ok(out.to_string())
}
const FORM: lab_form::Form = lab_form::Form {
    initial: INITIAL,
    fields: &[
        ("C11 C12 C44 and unit", "165.7 63.9 79.6 GPa"),
        ("Rotation about specimen z (degrees)", "45"),
        ("Specimen revision", "silicon-reference"),
        (
            "Elastic evidence source",
            "Zhang et al. 2014, DOI 10.1107/S1600577514004962",
        ),
    ],
    actions: &["Derive properties", "Isotropic control"],
    describe,
    edit: |_, a, v| {
        let doc = if a == "Isotropic control" {
            "100 40 30 GPa|45|isotropic-control|authored K=60 GPa, G=30 GPa".to_owned()
        } else {
            v.join("|")
        };
        let shown = describe(&doc)?;
        Ok((doc, shown))
    },
    fields_of: |d| lab_form::joined::<4>(d, '|'),
};
