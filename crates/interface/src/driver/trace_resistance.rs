use crate::store::{ComponentKinds, Entry};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "laboratory.trace_resistance",
    name: "Routed trace resistance",
    description: "Uniform rectangular top-copper track at DC, 20 °C, authored 35 µm thickness and resistivity 1.724e-8 Ω·m",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "laboratory.trace_resistance.seeded",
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
    method: lince_laboratory::trace_resistance::METHOD,
    source: include_bytes!("../../../ecad/tests/fixtures/b43.json"),
    source_name: "B43 copper route revision 1",
    file: false,
    fields: &[
        ("Copper ID", "4"),
        ("Thickness (µm)", "35"),
        ("Load (Ω)", "10"),
        ("Supply (V)", "5"),
    ],
};
