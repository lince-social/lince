use lince_content::vocab::ItemId;
pub use lince_content::vocab::{POPUP_GAP as GAP, POPUP_MARGIN as MARGIN, place_popup};
use std::cell::Cell;

pub const ITEM_BASE: ItemId = 0xC000_0000;

thread_local! {
    static NEXT: Cell<ItemId> = const { Cell::new(ITEM_BASE) };
}

pub fn next_item() -> ItemId {
    NEXT.with(|n| {
        let id = n.get();
        n.set(id.wrapping_add(1).max(ITEM_BASE));
        id
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::vocab::PopupSide;

    #[test]
    fn a_popup_goes_below_its_control_and_flips_when_there_is_no_room() {
        let out = [0.0, 0.0, 800.0, 600.0];
        assert_eq!(
            place_popup(
                [100.0, 100.0, 200.0, 30.0],
                [160.0, 120.0],
                out,
                PopupSide::Below
            ),
            [100.0, 134.0, 200.0, 120.0]
        );
        assert_eq!(
            place_popup(
                [100.0, 520.0, 200.0, 30.0],
                [200.0, 120.0],
                out,
                PopupSide::Below
            ),
            [100.0, 396.0, 200.0, 120.0]
        );
        let r = place_popup(
            [700.0, 100.0, 90.0, 30.0],
            [300.0, 100.0],
            out,
            PopupSide::Below,
        );
        assert_eq!(r[0] + r[2], 792.0);
        assert_eq!(
            place_popup(
                [100.0, 280.0, 100.0, 30.0],
                [100.0, 900.0],
                out,
                PopupSide::Below
            ),
            [100.0, 314.0, 100.0, 278.0]
        );
    }

    #[test]
    fn ids_are_fresh_and_above_the_base() {
        let a = next_item();
        let b = next_item();
        assert!(a >= ITEM_BASE && b > a);
    }
}
