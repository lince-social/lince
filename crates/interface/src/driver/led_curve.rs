use crate::store::{ComponentKinds, Entry};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "laboratory.led_curve",
    name: "LED characteristic",
    description: "Fixture LED_RED model with saturation current, ideality factor and series resistance at 300 K",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "laboratory.led_curve.seeded",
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
    method: lince_laboratory::led_curve::METHOD,
    source: include_bytes!("../../../ecad/fixtures/parts/spice/LED_Red.lib"),
    source_name: "LED_RED stage 113 authored SPICE model",
    file: false,
    fields: &[("Terminal voltage (V)", "1.8"), ("Temperature (K)", "300")],
};
