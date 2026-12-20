//! A local, advisory schedule. Responses are decisions about the exact
//! forecast reviewed. They cannot issue commands, post stock or drive.
use super::*;

pub struct Proposal {
    pub text: String,
    pub decide: Box<dyn Fn(&mut World, bool) -> Result<String, String>>,
}
pub fn offer(w: &mut World, proposal: Proposal) {
    w.set_ext(Rc::new(proposal));
}

fn reviewed(
    chosen: &RefCell<Option<Rc<Proposal>>>,
    current: Option<Rc<Proposal>>,
) -> Result<Rc<Proposal>, &'static str> {
    let seen = chosen
        .borrow_mut()
        .take()
        .ok_or("Review the current proposal first.")?;
    if !current.is_some_and(|p| Rc::ptr_eq(&p, &seen)) {
        return Err("The proposal changed. Review it again.");
    }
    Ok(seen)
}

pub(super) fn panel(w: &mut World, parent: NodeIdx) {
    form::title(w, parent, "Service schedule");
    form::note(
        w,
        parent,
        "Review a proposal from a Service study. The decision stays with the open project. Acting on it remains manual.",
    );
    let status = w.signal(Arc::<str>::from("No schedule reviewed."));
    let chosen = Rc::new(RefCell::new(None::<Rc<Proposal>>));
    let row = look::wrap_row(w, parent);
    let shown = chosen.clone();
    look::button(w, row, "Review service schedule", move |w| {
        let latest = w.ext::<Proposal>();
        let description = latest
            .as_ref()
            .map_or("Offer a schedule from the project.", |p| p.text.as_str());
        w.set(status, Arc::<str>::from(description));
        *shown.borrow_mut() = latest;
    });
    for (label, accept) in [("Adopt schedule", true), ("Decline schedule", false)] {
        let chosen = chosen.clone();
        look::button(w, row, label, move |w| {
            let p = match reviewed(&chosen, w.ext::<Proposal>()) {
                Ok(p) => p,
                Err(e) => {
                    w.set(status, Arc::from(e));
                    return;
                }
            };
            let reply = (p.decide)(w, accept).unwrap_or_else(|e| e);
            w.set(status, Arc::from(reply));
        });
    }
    look::status(w, parent, "Proposed service schedule", move |w| {
        w.get(status)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn karma_requires_the_same_reviewed_offer_for_each_response() {
        let offer = || {
            Rc::new(Proposal {
                text: "reduced video".into(),
                decide: Box::new(|_, _| panic!("review must not dispatch")),
            })
        };
        let old = offer();
        let current = offer();
        let shown = RefCell::new(Some(old));
        assert!(reviewed(&shown, Some(current.clone())).is_err());
        assert!(shown.borrow().is_none());
        *shown.borrow_mut() = Some(current.clone());
        let selected = reviewed(&shown, Some(current.clone())).unwrap();
        assert!(Rc::ptr_eq(&current, &selected));
        assert!(reviewed(&shown, Some(current)).is_err());
    }
}
