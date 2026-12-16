//! Reviewed controls for the Simulation Castle. Every request goes through the
//! same typed command, adapter and completion handler as a panel action.
use super::*;
use lince_spaces::simulation::{Castle, Command, Draft, Operation};
use nucleus::geist::Revision;
use std::{cell::{Cell, RefCell}, collections::BTreeMap, rc::Weak};

struct Slot {
    panel: Weak<Castle>,
    instance: String,
    generation: Cell<u64>,
    run: RefCell<Option<(Revision, u64)>>,
    observer: RefCell<Option<(Revision, u64)>>,
}

#[derive(Default)]
struct Registry(RefCell<BTreeMap<ItemId, Rc<Slot>>>);

pub(crate) fn register(w: &mut World, id: ItemId, panel: &Rc<Castle>) {
    let registry = w.ext::<Registry>().unwrap_or_else(|| {
        let registry = Rc::new(Registry::default());
        w.set_ext(registry.clone());
        registry
    });
    let slot = Rc::new(Slot {
        panel: Rc::downgrade(panel), instance: Pid::generate().ulid(),
        generation: Cell::new(0), run: Default::default(), observer: Default::default(),
    });
    let old = registry.0.borrow_mut().insert(id, slot.clone());
    if let Some(old) = old { old.retire(w, None); }
    w.on_cleanup(move |w| {
        if registry.0.borrow().get(&id).is_some_and(|current| Rc::ptr_eq(current, &slot)) {
            registry.0.borrow_mut().remove(&id);
            slot.retire(w, None);
        }
    });
}

impl Slot {
    fn retire(&self, w: &mut World, binding: Option<&Revision>) -> usize {
        let mut stopped = 0;
        let take = |lease: &RefCell<Option<(Revision, u64)>>| {
            let mut current = lease.borrow_mut();
            current.take_if(|(owner, _)| binding.is_none_or(|b| owner == b))
        };
        if let Some((_, id)) = take(&self.observer) {
            w.forget_run(id);
            stopped += 1;
        }
        if let Some((_, id)) = take(&self.run)
            && self.panel.upgrade().is_some_and(|panel| panel.active(w) == Some(id))
        {
            w.stop(id);
            stopped += 1;
        }
        if stopped != 0 { self.generation.set(self.generation.get().saturating_add(1)); }
        stopped
    }
}

pub(super) fn release(w: &mut World, binding: &Revision) -> usize {
    let Some(registry) = w.ext::<Registry>() else { return 0; };
    let slots: Vec<_> = registry.0.borrow().values().cloned().collect();
    slots.into_iter().map(|slot| slot.retire(w, Some(binding))).sum()
}

fn current(w: &World, id: ItemId) -> Option<(Rc<Slot>, Rc<Castle>)> {
    if !w.control_permitted(w.items.get(&id)?.root) { return None; }
    let slot = w.ext::<Registry>()?.0.borrow().get(&id)?.clone();
    let panel = slot.panel.upgrade()?;
    Some((slot, panel))
}

pub(super) fn discover(w: &World, id: ItemId) -> Option<Value> {
    let (slot, panel) = current(w, id)?;
    Some(json!({"generation":slot.generation.get(),"job":panel.active(w),
        "observing":slot.observer.borrow().is_some()}))
}

pub(super) fn describe() -> Value {
    let operations = json!(schemars::schema_for!(Operation));
    let commands = json!(schemars::schema_for!(Command));
    let envelope = lince_laboratory::geist_owner_arguments!(struct Arguments { command: Command });
    let payloads = lince_laboratory::geist_owner_arguments!(Command {
        "Start" => Start { draft: Draft, operation: Operation },
        "Control" => Control { id: u64, operation: Operation, through: String },
        "Observe" => Observe { records: Vec<(String, i64)> },
    });
    let mut result = json!({
        "simulation-native":operations["enum"],
        "simulation-command":["Start","Control","Observe"],
        "simulation_operation_schema":operations,
        "simulation_command_schema":commands,
        "simulation_payloads":payloads,
        "simulation_arguments":{},
        "simulation_address":{
            "subject":"Mounted Simulation Castle placement UID. No part.",
            "operation":"Use simulation-native/<Operation> with null to resolve the current panel action, or supply the exact matching command.",
            "command":"Use simulation-command/Start, Control or Observe with command. Use the panel's selected draft, active job, or captured Record revisions.",
            "result":"Review required. The receipt acknowledges the queue. Inspect the Castle for execution progress and results. Releasing the binding stops its ongoing job and observation."
        }
    });
    for family in ["simulation-native", "simulation-command"] {
        let fields: BTreeMap<_, _> = result[family].as_array().expect("Simulation variants").iter()
            .map(|name| (name.as_str().unwrap().to_owned(), &envelope)).collect();
        result["simulation_arguments"][family] = json!(fields);
    }
    result
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    command: Command,
}

fn operation(name: &str) -> Result<Operation, String> {
    serde_json::from_value(json!(name)).map_err(|_| "Unknown Simulation operation".into())
}

pub(super) fn invoke(w: &mut World, call: &Call, binding: Option<Revision>) -> Result<Value, String> {
    if call.owner != "desktop" || call.version != 1 || !call.part.is_empty() {
        return Err("Choose a Simulation Castle placement without a part".into());
    }
    let id = item(w, &call.subject)?;
    let (slot, panel) = current(w, id).ok_or("Mount the Simulation Castle first")?;
    let (family, name) = call.member.split_once('/').ok_or("Choose a Simulation command")?;
    let command = if family == "simulation-native" && call.args.is_null() {
        panel.command(w, operation(name)?)?
    } else {
        serde_json::from_value::<Arguments>(call.args.clone()).map_err(|e| e.to_string())?.command
    };
    let (kind, op) = match &command {
        Command::Start { operation, .. } => ("Start", Some(*operation)),
        Command::Control { operation, .. } => ("Control", Some(*operation)),
        Command::Observe { records } => {
            if records.iter().any(|(uid, _)| !nucleus::valid_uid(uid, "r")) {
                return Err("Choose valid captured Records".into());
            }
            ("Observe", None)
        }
    };
    match family {
        "simulation-native" if op == Some(operation(name)?) => {}
        "simulation-command" if kind == name => {}
        _ => return Err("A different Simulation command requires a fresh review".into()),
    }
    panel.review(w, &command)?;
    let generation = slot.generation.get();
    let next = generation.checked_add(1).ok_or("Reopen this Castle")?;
    let Some(binding) = binding else {
        // Pin the actual mounted draft even when the caller chose a short
        // operation, and keep its contents out of the review receipt.
        let guard = nucleus::json::sha256_hex(&(call, &slot.instance, generation,
            w.cell_source(id).map(|cell| cell.as_ref()), panel.active(w), panel.snapshot(), &command))
            .map_err(|e| e.to_string())?;
        return Ok(json!({"review":true,"guard":guard}));
    };
    if kind == "Observe" && slot.observer.borrow().as_ref().is_some_and(|(owner, _)| *owner != binding) {
        return Err("Another binding is observing this Castle".into());
    }
    let queued = panel.submit(w, &command)?;
    slot.generation.set(next);
    match command {
        Command::Start { .. } => *slot.run.borrow_mut() = Some((binding, queued)),
        Command::Control { .. } => {}
        Command::Observe { .. } => {
            let previous = slot.observer.replace(Some((binding, queued)));
            if let Some((_, old)) = previous { w.forget_run(old); }
            let holder = Rc::downgrade(&slot);
            w.on_run_end(queued, move |w, _| {
                if let Some(slot) = holder.upgrade() {
                    slot.observer.borrow_mut().take_if(|(_, id)| *id == queued);
                }
                w.forget_run(queued);
            });
        }
    }
    Ok(json!({"queued":true,"id":queued,"subject":call.subject,"generation":next,
        "command":kind,"operation":op}))
}
