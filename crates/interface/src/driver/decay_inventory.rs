use crate::store::{ComponentKinds, Entry};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "laboratory.decay_inventory",
    name: "Decay inventory",
    description: "Single-parent Bateman solution",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "laboratory.decay_inventory.seeded",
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
    method: lince_laboratory::decay_inventory::METHOD,
    source: "I-131 parent inventory, EPA 2021 archived half-life table".as_bytes(),
    source_name: "I-131 parent inventory, EPA 2021 archived half-life table",
    file: false,
    fields: &[
        ("Initial parent atoms", "100000"),
        ("Elapsed days", "8.02"),
        ("Numerical intervals", "128"),
    ],
};
