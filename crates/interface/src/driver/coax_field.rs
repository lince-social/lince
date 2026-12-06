use crate::store::{ComponentKinds, Entry};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "laboratory.coax_field",
    name: "Coaxial electric field",
    description: "Axisymmetric homogeneous electrostatic dielectric between perfectly conducting concentric cylinders",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "laboratory.coax_field.seeded",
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
    super::science_study::open(w, item, title, settings, pid, &SETUP);
    true
}
const SETUP: super::science_study::Setup = super::science_study::Setup {
    method: lince_laboratory::coax_field::SECTION,
    source: "Concentric electrodes revision 1".as_bytes(),
    source_name: "Concentric electrodes revision 1",
    file: false,
    fields: &[
        ("Inner radius (mm)", "1"),
        ("Outer radius (mm)", "4"),
        ("Potential (V)", "5"),
        ("Relative permittivity", "2"),
        ("Radial intervals", "32"),
    ],
};
