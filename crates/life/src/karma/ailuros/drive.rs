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
impl Window {
    /// Bind the panel to a particular activation. A later registration must never retarget
    /// a request already associated with a different controller.
    pub fn register(self, w: &mut World) -> Rc<Self> {
        let link = Rc::new(self);
        w.set_ext(link.clone());
        link
    }

    pub fn request(
        self: &Rc<Self>,
        w: &mut World,
        from: Caller,
        forward: f64,
        yaw: f64,
        lease: u64,
    ) -> Result<(), String> {
        if self.caller != from {
            return Err("This caller does not hold the drive window.".into());
        }
        if !w.ext::<Window>().is_some_and(|link| Rc::ptr_eq(&link, self)) || !(self.active)(w) {
            (self.release)();
            return Err("That drive activation has ended. Attach to a new window.".into());
        }
        (self.demand)(w, from, forward, yaw, lease)
    }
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
        self.0.request(w, Caller::Delegate, forward_mm_s, left_rad_s, lease_ns)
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
            link.request(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Probe {
        active: Cell<bool>,
        requests: RefCell<Vec<(Caller, f64, f64, u64)>>,
        releases: Cell<usize>,
    }

    impl Probe {
        fn attach(self: &Rc<Self>, w: &mut World, caller: Caller) -> Rc<Window> {
            let (active, send, release) = (self.clone(), self.clone(), self.clone());
            self.active.set(true);
            Window {
                caller,
                label: "identical synthetic label".into(),
                active: Box::new(move |_| active.active.get()),
                demand: Box::new(move |_, owner, v, yaw, t| {
                    send.requests.borrow_mut().push((owner, v, yaw, t));
                    Ok(())
                }),
                release: Box::new(move || {
                    release.active.set(false);
                    release.releases.set(release.releases.get() + 1);
                }),
            }.register(w)
        }
    }

    #[test]
    fn retained_drive_callers_do_not_follow_a_replacement_window() {
        use lince_stage::harness::{NullStageConfig, spawn_null};
        let fonts = lince_stage::text::font::ui_font_db().unwrap();
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let cfg = NullStageConfig { fonts: Some(fonts.clone()), ..Default::default() };
        let (stage, grants, ()) = spawn_null(cfg, ends, |_| ()).unwrap();
        let mut content = lince_content::content::Content::new(grants, fonts).unwrap();
        let w = &mut content.w;
        assert!(Delegate::current(w).is_err());
        let lease = 50_000_000;
        for caller in [Caller::Workspace, Caller::Karma, Caller::Delegate] {
            let first = Rc::new(Probe::default());
            let local = first.attach(w, caller);
            let saved = Delegate::current(w).ok();
            assert_eq!(saved.is_some(), caller == Caller::Delegate);
            for from in [Caller::Workspace, Caller::Karma, Caller::Delegate] {
                assert_eq!(local.request(w, from, 50., 0.2, lease).is_ok(), from == caller);
            }
            assert_eq!(*first.requests.borrow(), [(caller, 50., 0.2, lease)]);
            // The old registration expires before changing pods.
            first.active.set(false);
            assert!(local.request(w, caller, 30., 0., lease).is_err());
            assert_eq!(first.releases.get(), 1);
            assert!(Delegate::current(w).is_err());
            let other = Rc::new(Probe::default());
            let replacement = other.attach(w, caller);
            assert_eq!(local.label, replacement.label);
            // Even a stale positive status cannot restore an old registration.
            first.active.set(true);
            assert!(local.request(w, caller, 40., 0., lease).is_err());
            if let Some(delegate) = saved {
                first.active.set(true);
                assert!(delegate.request(w, 40., 0., lease).is_err());
                delegate.withdraw();
            }
            assert_eq!(first.requests.borrow().len(), 1);
            assert!(other.requests.borrow().is_empty());
            assert_eq!(other.releases.get(), 0);
            if caller == Caller::Delegate {
                Delegate::current(w).unwrap().request(w, 20., -0.1, lease).unwrap();
            } else {
                replacement.request(w, caller, 20., -0.1, lease).unwrap();
            }
            assert_eq!(*other.requests.borrow(), [(caller, 20., -0.1, lease)]);
            (replacement.release)();
            assert!(!other.active.get());
        }
        stage.stop().unwrap();
    }
}
