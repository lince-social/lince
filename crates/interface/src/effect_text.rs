//! Text kept legible over an active effect (the old `shader_effects/text_protection.rs`; `02c`
//! §7.2 "Legibility over effects"; stage DR-92).
//!
//! An item that shows a surface effect has the effect's picture as its backdrop and its own
//! content over it, each text on a scrim (`lince_content::over_effect`). An item is encoded that
//! way only **once its effect passed the Stage's check**: a program that fails never draws, and
//! its item must keep its own backdrop. So this follows two things, at the end of each turn in
//! which component code ran:
//!
//! - which items show which effect (`effects::Installed::shown_reports`: the item, the report
//!   that names the program's text, mesh or not), and
//! - which of those effects the Stage answered with no findings (`ShellEvent::EffectChecked`),
//!   by Record. Once a program of a Record's effect has passed, its items stay protected while
//!   they show that effect: the Stage keeps showing the last program that was ready while an
//!   edited one is checked, and after one that fails (R33), so the picture stays under the text.
//!
//! A mesh effect is never protected here: it goes onto a material while its workspace shows in
//! 3D, and then nothing is drawn on the item.
//!
//! **Gated.** The Stage draws content over an effect only behind its gate of unvalidated GPU
//! paths (`lince_wire::unvalidated`, path `over-effect`); with the gate closed nothing is
//! installed, an item with an effect shows the effect alone, as before.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::{ShellEvent, World};

/// What the follower keeps between turns.
#[derive(Default)]
struct State {
    /// The Records whose effect has had a program pass the Stage's check while it was shown.
    passed: RefCell<HashSet<u64>>,
    /// The items encoded over their effect now.
    over: RefCell<HashSet<ItemId>>,
}

/// The items that should be encoded over their effect: those showing a surface effect of a
/// Record one of whose programs passed the Stage's check.
fn protected(shown: &[(ItemId, (u64, u64), bool)], passed: &HashSet<u64>) -> HashSet<ItemId> {
    shown
        .iter()
        .filter(|(_, report, mesh)| !*mesh && passed.contains(&report.0))
        .map(|(item, ..)| *item)
        .collect()
}

/// Installs the follower, once, after `effects::install`. Nothing where the Stage does not draw
/// content over an effect.
pub fn install(w: &mut World) {
    if !lince_wire::unvalidated::allows(lince_wire::unvalidated::path::OVER_EFFECT) {
        return;
    }
    let state = Rc::new(State::default());
    let root = w.rt.root();
    let heard = state.clone();
    w.within(root, |w| {
        w.on_shell(Rc::new(move |_: &mut World, ev: &ShellEvent| {
            if let ShellEvent::EffectChecked {
                effect,
                diagnostics,
                ..
            } = ev
                && diagnostics.is_empty()
            {
                heard.passed.borrow_mut().insert(*effect);
            }
        }));
    });
    w.on_turn_end(Rc::new(move |w: &mut World| {
        let Some(effects) = w.ext::<crate::effects::Installed>() else {
            return;
        };
        let shown = effects.shown_reports();
        if shown.is_empty() && state.over.borrow().is_empty() {
            state.passed.borrow_mut().clear();
            return;
        }
        state
            .passed
            .borrow_mut()
            .retain(|record| shown.iter().any(|(_, r, _)| r.0 == *record));
        let want = protected(&shown, &state.passed.borrow());
        let was = std::mem::replace(&mut *state.over.borrow_mut(), want.clone());
        for item in was.difference(&want) {
            w.set_over_effect(*item, false);
        }
        for item in want.difference(&was) {
            w.set_over_effect(*item, true);
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_surface_effects_that_passed_their_check_are_protected() {
        let shown = [
            (1, (10, 100), false),
            (2, (20, 200), false),
            (3, (30, 300), true),
            (4, (40, 400), false),
        ];
        let passed: HashSet<u64> = [10, 30].into_iter().collect();
        assert_eq!(protected(&shown, &passed), [1].into_iter().collect());
        assert!(protected(&shown, &HashSet::new()).is_empty());
    }
}
