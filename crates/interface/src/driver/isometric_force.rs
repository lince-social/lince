use crate::store::{ComponentKinds, Entry};
use lince_content::{vocab::ItemId, world::World};
use lince_laboratory::{isometric_force::Method, scalar_study::Study};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
/// The store kind: a canvas descriptor id takes letters, digits, '-' and '_' (the slug turns '.'
/// into '--'), so the worker method's `/1` revision stays out of it.
const KIND: &str = "science.isometric_force";
pub(crate) const ENTRY: Entry = Entry {
    kind: KIND,
    name: Method::TITLE,
    description: "Isometric cable force in a bounded numerical study",
    size: [680., 400.],
    group: StoreGroup::Castles,
};
pub(crate) const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "isometric_force.seed",
    seed_ops: |_, _| Vec::new(),
};
fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    super::specialist_study::open_with_projection::<Method>(
        w,
        item,
        title,
        settings,
        pid,
        Some(lince_laboratory::isometric_force::observer_projection),
    );
    true
}
