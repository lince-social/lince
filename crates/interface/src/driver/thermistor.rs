use crate::store::{ComponentKinds, Entry};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "laboratory.thermistor",
    name: "Electrothermal feedback",
    description: "Positive linear temperature-coefficient resistor at a bounded DC voltage step",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "laboratory.thermistor.seeded",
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
    method: lince_laboratory::thermistor::METHOD,
    source: "B44 teaching load in the one-node stage 148 thermal ladder".as_bytes(),
    source_name: "B44 teaching load in the one-node stage 148 thermal ladder",
    file: false,
    fields: &[
        ("Voltage (V)", "5"),
        ("Load at 293.15 K (Ω)", "10"),
        ("Temperature coefficient (/K)", "0.004"),
        ("Duration (s)", "5"),
        ("Thermal steps", "128"),
    ],
};
