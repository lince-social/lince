use super::{Action, Cancel, Control, Stop, control::{Edit, FileAction, remote::Operation}};
use lince_content::{reactive::{RtExt, Signal}, rows::NodeIdx, vocab::ItemId, world::World};
use lince_scene::Pid;
use nucleus::geist::Call;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::RefCell, collections::HashMap, rc::{Rc, Weak}, sync::{Arc, mpsc},
};
#[cfg(test)]
pub(crate) mod capture_tests;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Exchange {
    path: String,
    #[serde(default)]
    examples: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Endpoint {
    socket: String,
}

pub(crate) fn describe() -> Value {
    json!({
        "studio":schemars::schema_for!(Action),
        "controller":schemars::schema_for!(Edit),
        "controller-file":json!(schemars::schema_for!(FileAction))["enum"],
        "controller-service":json!(schemars::schema_for!(Operation))["enum"],
        "studio_address":{
            "subject":"The mounted Laboratory placement UID with Geist open. No part.",
            "call":"Use <family>/<op> and supply the operation's args. Omit args for an operation without fields.",
            "controller-file":schemars::schema_for!(Exchange),
            "controller-service":schemars::schema_for!(Endpoint),
            "review":"Review the exact operation against this live draft. A receipt confirms queue admission. The studio shows the coordinator's result."
        }
    })
}

pub(crate) fn handles(member: &str) -> bool {
    matches!(member.split_once('/').map(|(name, _)| name),
        Some("studio" | "controller" | "controller-file" | "controller-service"))
}

fn decode(call: &Call) -> Result<Action, String> {
    let (family, name) = call.member.split_once('/').ok_or("Choose a studio operation")?;
    let mut command = json!({"op":name});
    if !call.args.is_null() {
        command["args"] = call.args.clone();
    }
    let invalid = |e: serde_json::Error| format!("Invalid studio arguments: {e}");
    let action = match family {
        "studio" => serde_json::from_value(command).map_err(invalid)?,
        "controller" => Action::Control(serde_json::from_value(command).map_err(invalid)?),
        "controller-file" => {
            let op = serde_json::from_value(json!(name)).map_err(invalid)?;
            let args: Exchange = serde_json::from_value(call.args.clone()).map_err(invalid)?;
            Action::Control(Edit::File(op, args.path, args.examples))
        }
        "controller-service" => {
            let op = serde_json::from_value(json!(name)).map_err(invalid)?;
            let args: Endpoint = serde_json::from_value(call.args.clone()).map_err(invalid)?;
            Action::Control(Edit::Service(op, args.socket))
        }
        _ => return Err("Choose a studio operation".into()),
    };
    match &action {
        Action::Control(Edit::File(_, path, _) | Edit::Request(path) | Edit::Reply(path)
            | Edit::Service(_, path)) if path.len() > 4096 || !std::path::Path::new(path).is_absolute() =>
            Err("Choose an absolute file or socket path".into()),
        _ => Ok(action),
    }
}

type Request = (Action, Stop, u64);

pub(super) struct Panel {
    pub(super) control: Rc<Control>,
    pub(super) tx: mpsc::SyncSender<Request>,
    pub(super) tools: Signal<bool>,
    pub(super) status: Signal<Arc<str>>,
    pub(super) busy: Signal<bool>,
    pub(super) generation: Signal<u64>,
    pub(super) interruptible: Signal<bool>,
}

pub(super) struct Mounted {
    page: NodeIdx,
    id: Pid,
    panel: Panel,
}

#[derive(Default)]
struct Studios(RefCell<HashMap<ItemId, Weak<Mounted>>>);

pub(super) fn finish(w: &World, item: ItemId, cancel: &Arc<Cancel>) {
    if let Some(studio) = w
        .ext::<Studios>()
        .and_then(|s| s.0.borrow().get(&item).and_then(Weak::upgrade))
    {
        let mut active = studio.panel.control.0.borrow_mut();
        if active
            .as_ref()
            .is_some_and(|job| Arc::ptr_eq(&job.cancel, cancel))
        {
            active.take();
        }
    }
}

impl Panel {
    pub(super) fn mount(self, w: &mut World, page: NodeIdx) -> Rc<Mounted> {
        let item = w.rows.item[page as usize];
        let mounted = Rc::new(Mounted { page, id: Pid::generate(), panel: self });
        let registry = w.ext::<Studios>().unwrap_or_else(|| {
            let registry = Rc::new(Studios::default());
            w.set_ext(registry.clone());
            registry
        });
        let current = Rc::downgrade(&mounted);
        registry.0.borrow_mut().insert(item, current.clone());
        w.on_cleanup(move |_| {
            let mut entries = registry.0.borrow_mut();
            if entries.get(&item).is_some_and(|active| active.ptr_eq(&current)) {
                entries.remove(&item);
            }
        });
        mounted
    }
}

impl Mounted {
    fn admission(&self, w: &World, action: &Action) -> Result<(u64, bool), String> {
        let replacing = w.peek(self.panel.busy).ok_or("Studio closed")?;
        if replacing && (w.peek(self.panel.interruptible) != Some(true)
            || !matches!(action, Action::Select(_) | Action::Restrict | Action::All
                | Action::Observe | Action::Source(_) | Action::Patch(_) | Action::Edit(_)
                | Action::Ramp { .. } | Action::Discard | Action::Release | Action::Pause
                | Action::MissingTree | Action::TuneRule { .. } | Action::SetLimits { .. }))
        {
            return Err("Wait for the previous studio operation".into());
        }
        let ticket = w.peek(self.panel.generation).and_then(|i| i.checked_add(1))
            .ok_or("Reopen the studio")?;
        Ok((ticket, replacing))
    }

    pub(super) fn enqueue(&self, w: &mut World, action: Action) -> Result<u64, String> {
        let (ticket, replacing) = self.admission(w, &action)?;
        let wait = replacing && matches!(&action, Action::Pause);
        let can_cancel = matches!(
            &action,
            Action::Run
                | Action::RunStudy(_)
                | Action::Epoch
                | Action::Replay
                | Action::Fiote { .. }
                | Action::Control(_)
        );
        let p = &self.panel;
        let stop = if wait {
            let active = p.control.0.borrow().clone().ok_or("No active job")?;
            active.provider.send_replace(true);
            active
        } else {
            let cancel = Cancel::new().map_err(|_| "No cancellation channel available")?;
            let updates = w.poster();
            let (generation, busy, status) = (p.generation, p.busy, p.status);
            Stop {
                progress: Some(Arc::new(move |message| {
                    updates.post(move |w| {
                        if w.peek(generation) == Some(ticket) && w.peek(busy) == Some(true) {
                            w.set(status, Arc::from(message));
                        }
                    });
                })),
                cancel: Arc::new(cancel),
                provider: tokio::sync::watch::channel(false).0,
            }
        };
        let open = matches!(&action, Action::Control(_));
        p.tx.try_send((action, stop.clone(), ticket))
            .map_err(|_| "Coordinator unavailable. Try again after the current operation.")?;
        if !wait && let Some(previous) = p.control.0.replace(Some(stop)) {
            previous.stop();
        }
        w.set(p.tools, open);
        w.set(p.generation, ticket);
        w.set(p.interruptible, can_cancel || wait);
        w.set(p.busy, true);
        w.set(p.status, Arc::from(if wait {
            "Pausing at the end of this trial or epoch. Cancel Geist stops it immediately."
        } else { "Geist · working…" }));
        Ok(ticket)
    }
}

pub(crate) fn invoke(w: &mut World, item: ItemId, call: &Call, apply: bool) -> Result<Value, String> {
    if !call.part.is_empty() || call.version != 1 {
        return Err("Choose the Laboratory placement with Geist open".into());
    }
    let studio = w.ext::<Studios>()
        .and_then(|s| s.0.borrow().get(&item).and_then(Weak::upgrade))
        .ok_or("The studio is closed")?;
    if !w.control_permitted(studio.page) || w.rows.item[studio.page as usize] != item {
        return Err("The studio is unavailable".into());
    }
    let action = decode(call)?;
    let (ticket, replacing) = studio.admission(w, &action)?;
    let guard = nucleus::json::sha256_hex(&(call, studio.id.ulid(), ticket, replacing))
        .map_err(|e| e.to_string())?;
    if !apply {
        return Ok(json!({"guard":guard,"review":true}));
    }
    let accepted = studio.enqueue(w, action)?;
    Ok(json!({"queued":true,"generation":accepted,"member":call.member}))
}
