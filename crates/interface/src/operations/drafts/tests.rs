use lince_incremental::counts::exact::{DoorSet, door_set, panel_placement};
use lince_incremental::counts::{ExactSolid, Pick, Recipe as TakeoffRecipe, Takeoff};
use lince_scene::doc::DocOp;
use lince_scene::doc::finish::Shape;
use lince_scene::ids::SlotId;

use super::*;

/// The door set's item that hangs the panels.
const HANG: usize = 0;

fn kernel(shape: &Shape) -> Result<ExactSolid, String> {
    lince_world::exact_finish::evaluate(&shape.features)
        .map(|s| ExactSolid {
            size: s.size,
            area: s.area(),
            volume: s.volume(),
        })
        .map_err(|f| f.to_string())
}

fn q(n: i128, d: i128) -> Q {
    Q::new(n, d).expect("a rational")
}

struct Bench {
    set: DoorSet,
    takeoff: Takeoff,
    drafts: Drafts,
}

impl Bench {
    fn new() -> Bench {
        let set = door_set();
        let recipe = door_set_recipe(set.panel, set.bracket, set.handle).expect("the recipe");
        let mut takeoff = Takeoff::new(TakeoffRecipe::parts());
        takeoff
            .sync_exact(&set.doc, &Pick::Everything, &kernel)
            .expect("fixture B50");
        let mut drafts = Drafts::new(recipe);
        let first = drafts.begin(&takeoff.table());
        drafts.apply(first).expect("the first refresh");
        Bench {
            set,
            takeoff,
            drafts,
        }
    }

    fn table(&mut self) -> Table {
        self.takeoff
            .sync_exact(&self.set.doc, &Pick::Everything, &kernel)
            .expect("valid");
        self.takeoff.table()
    }

    fn add_panel(&mut self) -> DocOp {
        DocOp::Place {
            slot: SlotId::generate(),
            placement: panel_placement(self.set.panel, 4.0),
        }
        .apply(&mut self.set.doc)
        .expect("a fifth panel")
    }

    fn amount(&self, index: usize) -> Option<Q> {
        self.drafts.drafts().get(&index).and_then(Draft::amount)
    }
}

/// The first refresh makes one draft an item, with exact signed amounts.
#[test]
fn the_recipe_makes_one_draft_an_item() {
    let b = Bench::new();
    assert_eq!(b.drafts.drafts().len(), 5);
    assert_eq!(b.amount(HANG), Some(Q::int(3)), "4 panels × ¾ h");
    assert_eq!(b.amount(PAINT), Some(q(1608, 1000)), "16.08 m² × 0.1 L");
    assert_eq!(b.amount(BRACKETS), Some(Q::int(8)));
    assert_eq!(b.amount(3), Some(Q::int(16)));
    assert_eq!(b.amount(4), Some(Q::int(4)));
    assert_eq!(signed(Kind::Need, q(1608, 1000)), "-1.608");
    assert_eq!(signed(Kind::Task, Q::int(3)), "3");
}

/// Completion check: one component added gives the expected draft difference (the panel's two
/// items, the others not evaluated); a manual override survives the refresh; a late result
/// cannot overwrite it or the newer drafts.
#[test]
fn adding_a_component_refreshes_only_its_drafts_and_keeps_the_manual_field() {
    let mut b = Bench::new();
    b.drafts
        .set_override(PAINT, Q::int(2), "whole litres")
        .expect("paint overridden");
    let before = b.drafts.drafts().clone();
    // A refresh begun on the old takeoff, still in flight when the panel is added.
    let old = b.table();
    let late = b.drafts.begin(&old);

    let undo = b.add_panel();
    let new = b.table();
    let refresh = b.drafts.begin(&new);
    assert_eq!(refresh.source(), new.revision);
    let applied = b.drafts.apply(refresh).expect("the latest refresh applies");
    assert_eq!(
        applied.evaluated, 2,
        "only the panel's items are derived again"
    );
    assert_eq!(applied.changed, vec![HANG, PAINT]);
    assert!(applied.added.is_empty(), "no draft is made twice");
    assert_eq!(b.amount(HANG), Some(q(15, 4)), "5 panels × ¾ h");
    let paint = &b.drafts.drafts()[&PAINT];
    assert_eq!(paint.derived, Ok(q(201, 100)), "20.1 m² × 0.1 L");
    assert_eq!(paint.amount(), Some(Q::int(2)), "the override stands");
    assert_eq!(paint.note, "whole litres");
    assert!(
        paint.stale_override(),
        "the source moved under the override"
    );
    for index in [BRACKETS, 3, 4] {
        assert_eq!(b.drafts.drafts()[&index], before[&index]);
    }

    // The late result read the old source: refused, nothing changes.
    let kept = b.drafts.drafts().clone();
    let revision = b.drafts.revision();
    assert_eq!(late.generation(), 2);
    assert_eq!(
        b.drafts.apply(late),
        Err(Refused::Superseded {
            generation: 2,
            latest: 3
        })
    );
    assert_eq!(b.drafts.drafts(), &kept);
    assert_eq!(b.drafts.revision(), revision);

    // An override set while a refresh is in flight survives that refresh.
    undo.apply(&mut b.set.doc).expect("the panel goes");
    let back = b.table();
    let refresh = b.drafts.begin(&back);
    b.drafts
        .set_override(HANG, Q::int(4), "two fitters")
        .expect("hanging overridden");
    b.drafts.apply(refresh).expect("applies");
    assert_eq!(b.amount(HANG), Some(Q::int(4)));
    assert_eq!(b.drafts.drafts()[&HANG].derived, Ok(Q::int(3)));
    assert_eq!(b.drafts.source(), Some(back.revision));
}

/// A cancelled refresh does not apply; an accepted draft keeps its amount and the refresh notes
/// the difference for reconciliation.
#[test]
fn cancelled_refreshes_and_accepted_drafts_hold() {
    let mut b = Bench::new();
    assert_eq!(b.drafts.accept(HANG), Ok(Q::int(3)));
    assert!(b.drafts.set_override(HANG, Q::int(5), "").is_err());
    b.add_panel();
    let table = b.table();
    let cancelled = b.drafts.begin(&table);
    b.drafts.cancel(&cancelled);
    assert_eq!(b.drafts.apply(cancelled), Err(Refused::Cancelled(2)));
    let refresh = b.drafts.begin(&table);
    let applied = b.drafts.apply(refresh).expect("applies");
    assert_eq!(applied.held, vec![HANG]);
    assert_eq!(applied.changed, vec![PAINT]);
    assert_eq!(
        b.amount(HANG),
        Some(Q::int(3)),
        "accepted work is not rewritten"
    );
    assert_eq!(b.drafts.drafts()[&HANG].derived, Ok(q(15, 4)));
}

/// A takeoff line whose measure is missing leaves the draft visibly missing, not zero.
#[test]
fn a_missing_measure_is_named() {
    let set = door_set();
    let recipe = Recipe {
        name: "Handle finish".into(),
        revision: 1,
        items: vec![Item {
            name: "Polish".into(),
            kind: Kind::Task,
            definition: set.handle,
            basis: Basis::Area,
            per: Q::int(1),
            unit: "h".into(),
        }],
    };
    let mut takeoff = Takeoff::new(TakeoffRecipe::parts());
    takeoff
        .sync_exact(&set.doc, &Pick::Everything, &kernel)
        .expect("valid");
    let mut drafts = Drafts::new(recipe);
    let refresh = drafts.begin(&takeoff.table());
    drafts.apply(refresh).expect("applies");
    let draft = &drafts.drafts()[&0];
    assert!(matches!(&draft.derived, Err(why) if why.starts_with("area unknown")));
    assert_eq!(draft.amount(), None);
    assert!(drafts.accept(0).is_err());
}
