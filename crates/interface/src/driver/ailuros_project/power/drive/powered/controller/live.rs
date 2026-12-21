//! The only entry to the physical drive. No persistent field or event
//! can open this window. A local edit drops it along with any requester.
use super::*;
use crate::driver::ailuros_project::{caption, group};
use lince_ailuros::{
    firmware::{origin, record},
    local::Config,
    motion::Owner,
    project::revision,
    serial::drives::{Control, Monitor, State},
};
use lince_content::reactive::Signal;
use lince_life::karma::ailuros::drive::{Caller, Window};
use std::{cell::RefCell, rc::Weak};

pub(super) fn installed(s: &Session, id: &str) -> Result<(Config, String), String> {
    let (choice, envelope) = limits::current(s, id)?;
    let config = envelope.profile()?;
    let c = limits::target(s, &choice.folder)?;
    let read = |name: &str| {
        s.bytes_of(&c.path(name))
            .ok_or_else(|| format!("Missing {}.", c.path(name)))
    };
    if read("src/configured.rs")? != envelope.source()?.as_bytes() {
        return Err("Apply the recalculated profile and install that revision first.".into());
    }
    let rev = revision::Revision::parse(read(revision::REVISION)?)?.bound()?;
    let build = record::Record::read(read(record::FILE)?)?;
    let evidence = origin::ProjectRecord::read(read(origin::INSTALLATION_FILE)?)?;
    origin::standing(&evidence, Some(&rev))?;
    let origin::ProjectRecord::Installation(done) = evidence else {
        return Err("An installation record is required.".into());
    };
    let root = c.path("");
    let sources: BTreeMap<_, _> = s
        .sources()
        .iter()
        .filter(|(path, _)| {
            path.strip_prefix(&root).is_some_and(|inside| {
                !inside.starts_with(record::BUILD) && !origin::is_device_record(inside)
            })
        })
        .map(|(path, staged)| (path.clone(), staged.digest.clone()))
        .collect();
    let a = &build.artifact;
    let images: Vec<_> = a
        .images
        .iter()
        .map(|i| (i.offset, i.sha384.clone()))
        .collect();
    if build.project != s.project().to_string()
        || done.project != build.project
        || build.folder != c.folder
        || done.folder != c.folder
        || build.placement != c.placement
        || done.placement != c.placement
        || build.sources != sources
        || a.build.as_ref().and_then(|b| b.revision.as_ref()) != Some(&rev)
        || done.artifact_fingerprint != a.fingerprint()?
        || done.device_mac.is_empty()
        || done.chip != a.chip
        || images.is_empty()
        || images != done.images
        || done.started.as_deref().is_none_or(str::is_empty)
    {
        return Err("Check the current target build, installed image, device and board revision. Bench, stale or simulated evidence cannot activate a drive.".into());
    }
    Ok((
        config,
        format!(
            "{} · {} · {:016x} · {} and {}",
            c.folder, done.device_mac, envelope.identity, envelope.serials[0], envelope.serials[1]
        ),
    ))
}
fn owner(from: Caller) -> Owner {
    match from {
        Caller::Workspace => Owner::Workspace,
        Caller::Karma => Owner::Karma,
        Caller::Delegate => Owner::Delegate,
    }
}
fn caller(s: &str) -> Result<Caller, String> {
    match s.trim() {
        "workspace" => Ok(Caller::Workspace),
        "karma" => Ok(Caller::Karma),
        "delegate" => Ok(Caller::Delegate),
        _ => Err("Choose workspace, karma or delegate for this one window.".into()),
    }
}
enum Destination {
    ReadOnly(Monitor),
    Physical(Control, Caller),
}
struct Connection {
    view: Weak<Castle>,
    attachment: u64,
    generation: lince_ailuros_project::Generation,
    route: Destination,
    label: String,
    window: std::cell::OnceCell<Rc<Window>>,
}
impl Connection {
    fn current(&self, w: &mut World) -> bool {
        self.view.upgrade().is_some_and(|v| {
            !v.gone.get()
                && w.get(v.attached) == self.attachment
                && v.shared(w).is_some_and(|s| {
                    let _ = w.get(s.turn);
                    s.session.borrow().generation() == self.generation
                })
        })
    }
    fn observe(&self) -> State {
        match &self.route {
            Destination::ReadOnly(m) => m.observe(),
            Destination::Physical(c, _) => c.observe(),
        }
    }
    fn withdraw(&self) {
        if let Destination::Physical(link, _) = &self.route {
            link.withdraw()
        }
    }
    fn request(
        &self,
        w: &mut World,
        from: Caller,
        speed: f64,
        yaw: f64,
        lease: u64,
    ) -> Result<(), String> {
        if !self.current(w) {
            self.withdraw();
            return Err("Activation ended after a change to the assembly or view.".into());
        }
        let Destination::Physical(link, allowed) = &self.route else {
            return Err("A monitor cannot send a movement request.".into());
        };
        if from != *allowed {
            return Err(format!("Only {allowed:?} holds this window."));
        }
        link.request(owner(from), speed, yaw, lease)
    }
    fn expose(this: &Rc<Self>, w: &mut World) {
        let Destination::Physical(_, caller) = &this.route else {
            return;
        };
        let available = Rc::downgrade(this);
        let send = Rc::downgrade(this);
        let cancel = Rc::downgrade(this);
        let window = Window {
            caller: *caller,
            label: this.label.clone(),
            active: Box::new(move |w| available.upgrade().is_some_and(|link| link.current(w))),
            demand: Box::new(move |w, from, v, y, t| {
                send.upgrade()
                    .ok_or("That activation has ended.")?
                    .request(w, from, v, y, t)
            }),
            release: Box::new(move || {
                if let Some(link) = cancel.upgrade() {
                    link.withdraw()
                }
            }),
        };
        this.window.get_or_init(|| window.register(w));
    }
}
type Held = Rc<RefCell<Option<Rc<Connection>>>>;

fn report(
    w: &mut World,
    weak: Weak<RefCell<Option<Rc<Connection>>>>,
    window: Weak<Connection>,
    status: Signal<Arc<str>>,
) {
    let (Some(held), Some(connection)) = (weak.upgrade(), window.upgrade()) else {
        return;
    };
    if !held.borrow().as_ref().is_some_and(|v| Rc::ptr_eq(v, &connection)) {
        return;
    }
    if !connection.current(w) {
        connection.withdraw();
        held.borrow_mut().take();
        w.set(status,"Simulation · connection closed after the assembly or view changed. Recheck the machine before a new activation.".into());
        return;
    }
    let state = connection.observe();
    let last = state
        .latest
        .map_or_else(|| "Awaiting the board.".into(), |r| r.line());
    let label = if state.ended {
        "Closed · last report"
    } else {
        match connection.route {
            Destination::ReadOnly(_) => "Monitoring only",
            Destination::Physical(_, _) => "Physical controller",
        }
    };
    w.set(
        status,
        format!("{label} · {}\n{}\n{last}", connection.label, state.message).into(),
    );
    if state.ended {
        held.borrow_mut().take();
        return;
    }
    w.after(40_000_000, move |w| report(w, weak, window, status));
}
fn demand(w: &mut World, held: &Held, from: Caller, fields: [NodeIdx; 3]) -> Result<(), String> {
    let [v, y, t] = fields.map(|id| look::field_text(w, id));
    for id in fields {
        w.set_field_text(id, "");
    }
    let link = held
        .borrow()
        .clone()
        .ok_or("Activate the physical controller and hold the local enable first.")?;
    let (v, y, lease) = (
        forms::number(&v)?,
        forms::number(&y)?,
        t.trim().parse().map_err(|_| "Enter a lease in whole ns.")?,
    );
    link.window
        .get()
        .ok_or("A monitor cannot send a movement request.")?
        .request(w, from, v, y, lease)
}

pub(super) fn controls(w: &mut World, parent: NodeIdx, v: &Rc<Castle>) {
    let body = group(w, parent, "Local drive");
    caption(
        w,
        body,
        "Simulation is the default. Monitoring only reads reported state. Use the dedicated host cable on the configured paired target. Verify the independent stop and restrain the machine before physical work.",
    );
    caption(
        w,
        body,
        "Release enable, choose one caller and open a short window. Press and hold the machine enable when pending. Release it or use the local stop to interrupt a move. No command renews itself.",
    );
    let row = look::wrap_row(w, body);
    let port = forms::input(w, row, "Controller port", "", 155.);
    let profile = forms::input(w, row, "Operating study", "", 115.);
    let issuer = forms::input(w, row, "workspace, karma or delegate", "workspace", 140.);
    let window = forms::input(w, row, "Window ns", "", 115.);
    let status = w.signal(Arc::<str>::from("Simulation · no port open."));
    look::status(w, body, "Local controller report", move |w| w.get(status));
    let row = look::wrap_row(w, body);
    let buttons = look::wrap_row(w, body);
    let motion = look::wrap_row(w, body);
    let fields = ["Forward mm/s", "Turn left rad/s", "Lease ns"]
        .map(|s| forms::input(w, motion, s, "", 105.));
    let held: Held = Rc::default();
    let gate = held.clone();
    w.on_cleanup(move |_| {
        gate.borrow_mut().take();
    });
    let gate = held.clone();
    let view = v.clone();
    w.effect(move |w| {
        if let Some(s) = view.shared(w) {
            let _ = w.get(s.turn);
        }
        let open = gate.borrow().clone();
        if let Some(link) = open
            && !link.current(w)
        {
            link.withdraw();
            gate.borrow_mut().take();
            w.set(
                status,
                "Simulation · previous activation withdrawn after the project changed.".into(),
            );
        }
    });
    for (name, physical) in [("Monitor only", false), ("Request local activation", true)] {
        let control = held.clone();
        let view = v.clone();
        look::button(w, row, name, move |w| {
            if control.borrow().is_some() {
                return view.say(w, "End the current connection before opening another.");
            }
            let Some(shared) = view.shared(w) else {
                return view.say(w, "Open a project first.");
            };
            for id in fields {
                w.set_field_text(id, "");
            }
            let path = look::field_text(w, port);
            let open = (|| -> Result<(Destination, String), String> {
                if !physical {
                    return Ok((Destination::ReadOnly(Monitor::connect(&path)?), path));
                }
                if w.ext::<Window>().is_some_and(|link| (link.active)(w)) {
                    return Err("Another local activation is open. Withdraw it before requesting a new window.".into());
                }
                let id = look::field_text(w, profile);
                let (config, target) = installed(&shared.session.borrow(), id.trim())?;
                let from = caller(&look::field_text(w, issuer))?;
                let ns = look::field_text(w, window)
                    .trim()
                    .parse()
                    .map_err(|_| "Set a finite window in ns.")?;
                let link = Control::arm(&path, config, owner(from), ns)?;
                Ok((
                    Destination::Physical(link, from),
                    format!("{target} · {path} · {from:?} · {ns} ns"),
                ))
            })();
            match open {
                Err(e) => view.say(w, e),
                Ok((route, label)) => {
                    let new = Rc::new(Connection {
                        view: Rc::downgrade(&view),
                        attachment: w.get(view.attached),
                        generation: shared.session.borrow().generation(),
                        route,
                        label,
                        window: std::cell::OnceCell::new(),
                    });
                    Connection::expose(&new, w);
                    let window = Rc::downgrade(&new);
                    *control.borrow_mut() = Some(new);
                    report(w, Rc::downgrade(&control), window, status)
                }
            }
        });
    }
    let control = held.clone();
    look::button(w, buttons, "Withdraw or disconnect", move |w| {
        let ongoing = control.borrow().clone();
        if let Some(link) = ongoing {
            if matches!(link.route, Destination::ReadOnly(_)) {
                control.borrow_mut().take();
                w.set(status, "Simulation · monitor disconnected.".into());
            } else {
                link.withdraw();
                w.set(status, "Withdrawal requested · awaiting the board.".into());
            }
        }
    });
    for (from, title) in [
        (Caller::Workspace, "Request Workspace move"),
        (Caller::Delegate, "Request delegated move"),
    ] {
        let view = v.clone();
        let control = held.clone();
        look::button(w, motion, title, move |w| {
            match demand(w, &control, from, fields) {
                Ok(()) => view.say(
                    w,
                    "One request submitted. Check the local report for the result.",
                ),
                Err(e) => view.say(w, e),
            }
        });
    }
    caption(
        w,
        body,
        "For Karma, attach in Ailuros Signals. Delegates and Workspace use the same bounded request. Editing a project or closing this view withdraws the connection.",
    );
}
