//! A temporary local caller. This path has no Cell operation, journal
//! handler, saved form, simulation callback or power to grant a window.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Caller {
    Workspace,
    Karma,
    Delegate,
}

pub struct Window {
    pub caller: Caller,
    pub label: String,
    pub active: Box<dyn Fn(&mut World) -> bool>,
    pub demand: Box<dyn Fn(&mut World, Caller, f64, f64, u64) -> Result<(), String>>,
    pub release: Box<dyn Fn()>,
}
/// Hand a local delegate the particular live window that the operator
/// chose. A retained delegate cannot follow a later replacement window.
pub struct Delegate(Rc<Window>);
impl Delegate {
    pub fn current(w: &mut World) -> Result<Self, String> {
        let link = w.ext::<Window>().ok_or("No activation.")?;
        if link.caller != Caller::Delegate || !(link.active)(w) {
            return Err("Activate a delegate at the paired controller first.".into());
        }
        Ok(Self(link))
    }
    pub fn request(
        &self,
        w: &mut World,
        forward_mm_s: f64,
        left_rad_s: f64,
        lease_ns: u64,
    ) -> Result<(), String> {
        (self.0.demand)(w, Caller::Delegate, forward_mm_s, left_rad_s, lease_ns)
    }
    pub fn withdraw(&self) {
        (self.0.release)()
    }
}
pub(super) fn panel(w: &mut World, parent: NodeIdx) {
    form::title(w, parent, "Local drive request");
    form::note(
        w,
        parent,
        "First activate Karma in the open Ailuros controller and hold the local enable. Attach to that one window. Each request expires independently.",
    );
    let state = w.signal(Arc::<str>::from("No drive attached."));
    let selected = Rc::new(RefCell::new(None::<Rc<Window>>));
    let row = look::wrap_row(w, parent);
    let fields = ["Forward mm/s", "Left rad/s", "Lease ns"].map(|name| {
        let box_ = look::column(w, row, 2.);
        form::note(w, box_, name);
        look::input(
            w,
            box_,
            LayoutStyle::default().w(Sizing::Fixed(112.)),
            name,
            "",
            30,
        )
    });
    let row = look::wrap_row(w, parent);
    let target = selected.clone();
    look::button(w, row, "Attach Karma to drive", move |w| {
        target.borrow_mut().take();
        for field in fields {
            w.set_field_text(field, "");
        }
        let link = w
            .ext::<Window>()
            .filter(|link| link.caller == Caller::Karma && (link.active)(w));
        let label = link.as_ref().map_or_else(
            || "No open Karma window.".to_owned(),
            |a| format!("Attached · {}", a.label),
        );
        *target.borrow_mut() = link;
        w.set(state, label.into());
    });
    let target = selected.clone();
    look::button(w, row, "Request move from Karma", move |w| {
        let [v, y, t] = fields.map(|id| look::field_text(w, id));
        for field in fields {
            w.set_field_text(field, "");
        }
        let result = (|| {
            let borrow = target.borrow();
            let link = borrow.as_ref().ok_or("Attach to a local window first.")?;
            (link.demand)(
                w,
                Caller::Karma,
                v.trim().parse().map_err(|_| "Give mm/s.")?,
                y.trim().parse().map_err(|_| "Give rad/s.")?,
                t.trim().parse().map_err(|_| "Give whole ns.")?,
            )
        })();
        w.set(
            state,
            match result {
                Ok(()) => "One request submitted. Check the local controller report.".into(),
                Err(why) => Arc::from(why),
            },
        );
    });
    look::button(w, row, "Withdraw Karma request", move |w| {
        if let Some(window) = selected.borrow_mut().take() {
            (window.release)();
            w.set(
                state,
                "Withdrawal requested. Check the local controller report.".into(),
            );
        }
    });
    look::status(w, parent, "Karma drive request", move |w| w.get(state));
}
