//! The worker allowance bench: one worker of a kind of study held from the Laboratory, as a long
//! run would hold it, until it is released. A study of that kind asked for while its allowance is
//! full is refused with the reason; released, it is admitted again. The kinds: the science studies
//! (164–167, 172–176: two runs at once), the specialist studies (168–171: one) and the scalar
//! studies (178, 180–182: two).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_worker::Lease;

/// What takes one worker of a kind.
type Hold = fn() -> Result<Lease, String>;
/// Each kind, the button that holds one of its workers, and what takes one.
const KINDS: [(&str, &str, Hold); 3] = [
    (
        "science",
        "Hold a science study worker",
        super::science_study::hold,
    ),
    (
        "specialist",
        "Hold a specialist study worker",
        crate::specialist_study::hold,
    ),
    (
        "scalar",
        "Hold a scalar study worker",
        super::specialist_study::hold,
    ),
];

fn holding(held: &[Vec<Lease>; 3]) -> String {
    format!(
        "Holding {} science, {} specialist and {} scalar study workers",
        held[0].len(),
        held[1].len(),
        held[2].len()
    )
}

pub(super) fn controls(w: &mut World, parent: NodeIdx) {
    let held = Rc::new(RefCell::new(<[Vec<Lease>; 3]>::default()));
    let status = w.signal(Arc::<str>::from(holding(&held.borrow())));
    let row = look::wrap_row(w, parent);
    for (i, (kind, label, hold)) in KINDS.into_iter().enumerate() {
        let held = held.clone();
        look::button(w, row, label, move |w| {
            let line = match hold() {
                Ok(lease) => {
                    held.borrow_mut()[i].push(lease);
                    holding(&held.borrow())
                }
                Err(e) => format!("No {kind} study worker held: {e}"),
            };
            w.set(status, line.into());
        });
    }
    look::button(w, row, "Release held study workers", move |w| {
        *held.borrow_mut() = Default::default();
        w.set(status, holding(&held.borrow()).into());
    });
    look::status(w, parent, "Held study workers", move |w| w.get(status));
}
