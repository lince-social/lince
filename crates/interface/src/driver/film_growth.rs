use crate::store::{ComponentKinds, Entry};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "laboratory.film_growth",
    name: "Oxide growth",
    description: "Isothermal planar Deal–Grove law with authored A=0.20 µm, B=0.01 µm²/h",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "laboratory.film_growth.seeded",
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
    method: lince_laboratory::film_growth::SECTION,
    source: "Oxide coupon revision 1".as_bytes(),
    source_name: "Oxide coupon revision 1",
    file: false,
    fields: &[
        ("Process", "planar oxidation"),
        ("Layer", "oxide-top"),
        ("Initial oxide (µm)", "0.05"),
        ("Duration (h)", "2"),
        ("Time intervals", "64"),
    ],
};
