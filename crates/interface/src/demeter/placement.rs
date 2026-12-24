//! Per-placement ownership of Demeter's fields, Cell replies, journal state and solve polling.
use super::{
    Command, Control, DemeterCastle, Operation, Page, Reply, Value, controller, editor, navigation,
    pages, persistence, transport,
};
use controller::Effect;
use lince_content::{
    reactive::{RtExt, Signal},
    runs::RunState,
    vocab::ItemId,
    world::World,
};
use lince_scene::{Pid, Text};
use lince_spaces::demeter::{self as ui, Fields};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
};

struct Ticket {
    session: String,
    kind: Reply,
    target_run: Option<String>,
    read: Option<String>,
    writes: bool,
}

struct Castle {
    item: ItemId,
    workspace: Pid,
    state: RefCell<DemeterCastle>,
    page: RefCell<Page>,
    fields: Fields,
    captured: RefCell<BTreeMap<String, String>>,
    note: Signal<Arc<str>>,
    changed: Signal<()>,
    pending: RefCell<BTreeMap<u64, Ticket>>,
    timer: Cell<Option<u64>>,
    live: Cell<bool>,
    dirty: Cell<bool>,
    saved: RefCell<crate::saving::Settings>,
}

impl Castle {
    fn same_cell(&self, w: &World) -> bool {
        w.rt.signal_alive(self.changed.id)
            && w.items.contains_key(&self.item)
            && w.cell_source(self.item).is_none()
            && crate::practice::source(w, self.workspace).is_none()
    }

    fn active(&self, w: &World) -> bool {
        self.live.get() && self.same_cell(w) && crate::workspace::active(w) == Some(self.workspace)
    }

    fn redraw(&self, w: &mut World, persist: bool) {
        self.page.replace(pages::page(&self.state.borrow()));
        if persist {
            self.dirty.set(true);
        }
        w.notify(self.changed.id);
    }

    fn capture(&self, w: &World, force: bool) -> Result<(), String> {
        let (current, initial) = self.fields.values(w);
        if current.is_empty() {
            return Ok(());
        }
        if !force && (current == initial || *self.captured.borrow() == current) {
            return Ok(());
        }
        self.captured.replace(current.clone());
        self.dirty.set(true);
        editor::capture(
            &mut self.state.borrow_mut(),
            &current,
            &initial,
            &self.page.borrow().bounds,
        )
    }

    fn saved(&self) -> crate::saving::Settings {
        if self.dirty.replace(false) {
            if let Ok(settings) = persistence::save(&self.state.borrow()) {
                self.saved.replace(settings);
            }
        }
        self.saved.borrow().clone()
    }

    fn apply(self: &Rc<Self>, w: &mut World, op: Operation) {
        if !self.active(w) {
            return;
        }
        // Mounting and polling refresh the catalogue automatically. Capturing
        // unchanged fields here would turn every placeholder into a saved draft.
        if let Err(reason) = self.capture(w, !matches!(op, Operation::Refresh)) {
            w.set(self.note, reason.into());
            if !controller::can_navigate_with_invalid_draft(&op) {
                return;
            }
        }
        let effects = controller::act(&mut self.state.borrow_mut(), op);
        self.redraw(w, true);
        self.dispatch(w, effects);
    }

    fn dispatch(self: &Rc<Self>, w: &mut World, effects: Result<Vec<Effect>, String>) {
        let effects = match effects {
            Ok(effects) => effects,
            Err(reason) => {
                w.set(self.note, reason.into());
                return;
            }
        };
        for effect in effects {
            match effect {
                Effect::Request(command, kind) => self.request(w, command, kind),
                Effect::Status(message) => w.set(self.note, Arc::from(message)),
                Effect::OpenRecord(token) if self.active(w) => self.open_record(w, &token),
                Effect::ShoppingProtein(query) if self.active(w) => {
                    let name = format!("Shopping — {}", self.state.borrow().config.name);
                    navigation::shopping(w, self.item, &name, &query);
                }
                Effect::OpenShoppingRule(rule) if self.active(w) => {
                    navigation::rule(w, self.item, &rule)
                }
                Effect::Sources if self.active(w) => navigation::sources(w, self.item),
                _ => {}
            }
        }
        self.schedule(w);
    }

    fn schedule(self: &Rc<Self>, w: &mut World) {
        if self.timer.get().is_some() || !self.active(w) {
            return;
        }
        let state = self.state.borrow();
        if (state.ready && !state.running)
            || self
                .pending
                .borrow()
                .values()
                .any(|r| r.session == state.session)
        {
            return;
        }
        let delay = if state.ready {
            250_000_000
        } else {
            2_000_000_000
        };
        drop(state);
        let weak = Rc::downgrade(self);
        self.timer.set(Some(w.after(delay, move |w| {
            let Some(c) = weak.upgrade() else { return };
            c.timer.set(None);
            if !c.active(w) {
                return;
            }
            let next = controller::poll(&c.state.borrow());
            if let Some((cmd, reply)) = next {
                c.request(w, cmd, reply);
            } else if !c.state.borrow().ready {
                c.apply(w, Operation::Refresh);
            }
        })));
    }

    fn request(self: &Rc<Self>, w: &mut World, command: Command, kind: Reply) {
        if !self.same_cell(w) {
            return;
        }
        let session = self.state.borrow().session.clone();
        let writes = !matches!(
            &command,
            Command::Catalog
                | Command::FoodComposition { .. }
                | Command::Inspect { .. }
                | Command::ProfileRecord { profile: None, .. }
                | Command::Shopping { .. }
                | Command::Poll { .. }
                | Command::Project { .. }
                | Command::Recommend { .. }
        );
        let target_run = match &command {
            Command::Accept { run, .. }
            | Command::Project { run, .. }
            | Command::Cancel { run }
            | Command::Poll { run } => Some(run.clone()),
            _ => None,
        };
        if writes
            && self
                .pending
                .borrow()
                .values()
                .any(|p| p.session == session && p.writes)
        {
            w.set(
                self.note,
                "Wait for the current plan change to finish.".into(),
            );
            return;
        }
        let body = match serde_json::to_string(&command) {
            Ok(body) if body.len() <= transport::MAX_BODY => body,
            _ => {
                w.set(
                    self.note,
                    "The meal plan exceeds the supported size.".into(),
                );
                return;
            }
        };
        let same_page = |old: &Ticket| {
            old.session == session
                && std::mem::discriminant(&old.kind) == std::mem::discriminant(&kind)
        };
        if !writes
            && self.pending.borrow().values().any(|old| {
                same_page(old) && (old.writes || old.read.as_deref() == Some(body.as_str()))
            })
        {
            return;
        }
        let obsolete: Vec<_> = self
            .pending
            .borrow()
            .iter()
            .filter(|(_, old)| !old.writes && same_page(old))
            .map(|(&id, _)| id)
            .collect();
        for id in obsolete {
            self.pending.borrow_mut().remove(&id);
            w.stop(id);
        }
        let id = w.run(
            Some(self.item),
            None,
            &format!("{}{body}", transport::PREFIX),
        );
        self.pending.borrow_mut().insert(
            id,
            Ticket {
                session,
                kind,
                target_run,
                read: (!writes).then_some(body),
                writes,
            },
        );
        let c = self.clone();
        w.on_run_end(id, move |w, result| {
            let pending = c.pending.borrow_mut().remove(&id);
            w.forget_run(id);
            let Some(ticket) = pending else { return };
            if !c.same_cell(w) {
                return;
            }
            {
                let s = c.state.borrow();
                if s.session != ticket.session
                    || ticket
                        .target_run
                        .as_ref()
                        .is_some_and(|r| s.run.as_ref() != Some(r))
                {
                    drop(s);
                    c.schedule(w);
                    return;
                }
            }
            let answer = result.reply().and_then(|reply| reply.get::<Arc<Value>>());
            let effects = if let Some(data) = answer {
                let status_only = matches!(ticket.kind, Reply::Poll)
                    && !data["result"].is_object()
                    && !data["managed_tasks"].is_array();
                if !status_only {
                    let _ = c.capture(w, false);
                }
                // Suggested references from the first catalogue are defaults
                // until the user starts editing. Preserve any pending save.
                let state = c.state.borrow();
                let initial_catalog = matches!(ticket.kind, Reply::Catalog)
                    && !state.ready
                    && state.plan.is_none()
                    && state.edit_version == 0;
                let running = state.running;
                drop(state);
                let effects =
                    controller::reply(&mut c.state.borrow_mut(), ticket.kind, (**data).clone());
                if !status_only || running != c.state.borrow().running {
                    c.redraw(w, !initial_catalog);
                }
                effects
            } else {
                controller::failed(&mut c.state.borrow_mut(), &ticket.kind);
                c.redraw(w, true);
                Err(match result {
                    RunState::Failed(error) => error.to_string(),
                    _ => "The Cell returned no meal plan data.".into(),
                })
            };
            c.dispatch(w, effects);
        });
    }

    fn open_record(self: &Rc<Self>, w: &mut World, token: &str) {
        let session = self.state.borrow().session.clone();
        let id = w.run(
            Some(self.item),
            None,
            &format!("{}{token}", transport::REFERENCE),
        );
        let c = self.clone();
        w.on_run_end(id, move |w, result| {
            w.forget_run(id);
            if !c.active(w) || c.state.borrow().session != session {
                return;
            }
            if let Some(uid) = result
                .reply()
                .and_then(|r| r.get::<Arc<Value>>())
                .and_then(|v| v.as_str())
            {
                navigation::open_record(w, c.item, uid);
            } else if let RunState::Failed(error) = result {
                w.set(c.note, error.clone());
            }
        });
    }
}

pub(crate) fn declare(
    w: &mut World,
    item: ItemId,
    title: &str,
    settings: &[(Text, lince_scene::Value)],
    pid: Pid,
    ws: u8,
) {
    let state = match persistence::restore(settings) {
        Ok(s) => s,
        Err(reason) => {
            w.add_item(
                item,
                title,
                Rc::new(move |w, _, root| {
                    lince_controls::look::paragraph(
                        w,
                        root,
                        lince_controls::look::BODY,
                        lince_controls::look::WARNING,
                        &reason,
                    );
                }),
            );
            return;
        }
    };
    let workspace = crate::workspace::pid_of_stage(w, ws)
        .or_else(|| crate::workspace::active(w))
        .unwrap_or(Pid::NIL);
    let saved = persistence::save(&state).unwrap_or_default();
    let page = pages::page(&state);
    let kept = w.kept_scope(item);
    let c = w.within(kept, |w| {
        Rc::new(Castle {
            item,
            workspace,
            state: RefCell::new(state),
            page: RefCell::new(page),
            fields: Fields::default(),
            captured: Default::default(),
            note: w.signal("Choose a saved plan or create one.".into()),
            changed: w.signal(()),
            pending: Default::default(),
            timer: Cell::new(None),
            live: Cell::new(false),
            dirty: Cell::new(false),
            saved: RefCell::new(saved),
        })
    });
    let castle = c.clone();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let c = castle.clone();
            if !c.same_cell(w) {
                lince_controls::look::paragraph(
                    w,
                    root,
                    lince_controls::look::BODY,
                    lince_controls::look::MUTED,
                    "Open Demeter in a local Cell workspace.",
                );
                return;
            }
            c.live.set(true);
            let part = |pick: fn(&Page) -> &Vec<Control<Operation>>| {
                let c = c.clone();
                Rc::new(move |w: &mut World| {
                    w.track_signal(c.changed.id);
                    pick(&c.page.borrow()).clone()
                }) as ui::Controls<Operation>
            };
            let parts = ui::Parts {
                pages: part(|p| &p.pages),
                body: part(|p| &p.controls),
                actions: pages::actions(),
                credits: pages::CREDITS,
            };
            let press = c.clone();
            let edit = c.clone();
            ui::panel(
                w,
                root,
                c.note,
                c.fields.clone(),
                parts,
                Rc::new(move |w, op| press.apply(w, op)),
                Rc::new(move |w| {
                    let _ = edit.capture(w, true);
                }),
            );
            let cleanup = c.clone();
            w.on_cleanup(move |w| {
                cleanup.live.set(false);
                if let Some(timer) = cleanup.timer.take() {
                    w.cancel_timer(timer);
                }
            });
            if c.active(w) {
                if !c.state.borrow().ready && c.pending.borrow().is_empty() {
                    c.apply(w, Operation::Refresh);
                } else {
                    c.schedule(w);
                }
            }
        }),
    );
    crate::saving::watch(w, item, pid, settings, Rc::new(move |_, _| c.saved()));
}
