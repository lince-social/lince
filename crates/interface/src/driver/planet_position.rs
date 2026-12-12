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

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{
        harness::{StageDouble, headless_content},
        rows::Role,
        vocab::Lod,
    };

    #[test]
    fn ephemeris_panel_refuses_a_third_worker_before_opening_the_kernel() {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1000., 900.]);
        assert!(declare(
            stage.w(),
            1,
            ENTRY.kind,
            ENTRY.name,
            &[],
            Pid::generate(),
            0
        ));
        stage.place(1, [0., 0.], [900., 800.], Lod::Live);
        stage.attach();
        stage.pump();
        let hold = super::super::science_study::hold;
        let first = hold().unwrap();
        let second = hold().unwrap();
        let refused = hold().unwrap_err();
        assert!(refused.contains("worker pool is full"));
        stage.click(Role::Button, "Run study").unwrap();
        stage.pump();
        let status = stage.find(Role::Label, "Study status").unwrap();
        assert_eq!(stage.w().rows.text[&status].text.as_ref(), refused);
        let accepted = stage.find(Role::Label, "Accepted study").unwrap();
        assert!(stage.w().rows.text[&accepted].text.is_empty());
        drop(first);
        let retry = hold().unwrap();
        assert_eq!(retry.memory(), second.memory());
        assert!(hold().is_err());
    }
}
