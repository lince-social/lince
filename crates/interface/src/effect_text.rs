use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::{ShellEvent, World};

#[derive(Default)]
struct State {
    passed: RefCell<HashSet<u64>>,
    over: RefCell<HashSet<ItemId>>,
}

fn protected(shown: &[(ItemId, (u64, u64), bool)], passed: &HashSet<u64>) -> HashSet<ItemId> {
    shown
        .iter()
        .filter(|(_, report, mesh)| !*mesh && passed.contains(&report.0))
        .map(|(item, ..)| *item)
        .collect()
}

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
