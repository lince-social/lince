use crate::store::{ComponentKinds, Entry};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "laboratory.planet_position",
    name: "Planetary ephemeris",
    description: "Optional little-endian SPK type 2 file with target 3, center 0, frame 1",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "laboratory.planet_position.seeded",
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
    method: lince_laboratory::planet_position::METHOD,
    source: &[],
    source_name: "External NAIF de440s.bsp · EMB about SSB in J2000 · DE441 comparison limit 1 m",
    file: true,
    fields: &[
        ("Epoch time scale", "TDB"),
        ("Microseconds from J2000 noon", "0"),
    ],
};
