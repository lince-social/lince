use crate::store::{ComponentKinds, Entry};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "laboratory.water_photons",
    name: "Photon transmission in water",
    description: "Monoenergetic narrow-beam uncollided photons in homogeneous water",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "laboratory.water_photons.seeded",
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
    method: lince_laboratory::water_photons::METHOD,
    source: "NIST liquid water attenuation table, 100 keV row".as_bytes(),
    source_name: "NIST liquid water attenuation table, 100 keV row",
    file: false,
    fields: &[
        ("Energy (keV)", "100"),
        ("Thickness (cm)", "4"),
        ("Histories", "65536"),
        ("Random seed", "17"),
    ],
};
