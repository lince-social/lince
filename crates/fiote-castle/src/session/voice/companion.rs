use super::*;
use lince_content::reactive::ScopeId;

struct Active {
    panel: Rc<Panel>,
    across: bool,
    name: String,
    scope: ScopeId,
    input: MutationId,
}

struct Bridge {
    current: RefCell<Option<Active>>,
    changed: Signal<()>,
}

pub fn install(w: &mut World) {
    let changed = w.signal(());
    w.set_ext(Rc::new(Bridge {
        current: RefCell::new(None),
        changed,
    }));
}

pub fn toolbar(w: &mut World, row: NodeIdx) {
    let Some(bridge) = w.ext::<Bridge>() else {
        return;
    };
    w.effect(move |w| {
        w.get(bridge.changed);
        let active = bridge.current.borrow();
        if let Some(active) = active.as_ref() {
            let item = active.panel.item;
            let label = format!("Stop mic · {}", short(&active.name));
            w.untrack(|w| {
                let b = look::named_button(w, row, &label, "Stop listening to Fiote", move |w| {
                    stop(w, item)
                });
                w.part_key(b, "geist-authority");
                look::tip(
                    w,
                    b,
                    if active.across {
                        "Listening across workspaces"
                    } else {
                        "Listening in this workspace"
                    },
                    false,
                );
            });
        }
    });
}

fn short(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(24).collect()
}

pub fn switched(w: &mut World) {
    if let Some(bridge) = w.ext::<Bridge>() {
        let item = bridge
            .current
            .borrow()
            .as_ref()
            .filter(|a| !a.across)
            .map(|a| a.panel.item);
        if let Some(item) = item {
            stop(w, item);
        }
    }
}

pub fn stop(w: &mut World, item: ItemId) {
    let Some(bridge) = w.ext::<Bridge>() else {
        return;
    };
    let mut slot = bridge.current.borrow_mut();
    if !slot.as_ref().is_some_and(|a| a.panel.item == item) {
        return;
    }
    let active = slot.take().unwrap();
    drop(slot);
    let p = active.panel;
    p.voice.borrow_mut().automatic = false;
    p.cancel_inspection(w);
    p.stop_voice(w, &p.jobs.input);
    p.stop_voice(w, &p.jobs.output);
    if w.rt.scope_alive(active.scope) {
        w.dispose(active.scope);
    }
    w.notify(bridge.changed.id);
}

fn start(w: &mut World, item: ItemId, who: &Companion, across: bool, speak: bool) {
    let Some(bridge) = w.ext::<Bridge>() else {
        return;
    };
    if w.is_inert(item) || who.fiote.is_empty() || !w.items.contains_key(&item) {
        return;
    }
    if bridge.current.borrow().is_some() {
        w.notices
            .push("Stop the current Fiote microphone first".into());
        return;
    }
    let kept = w.kept_scope(item);
    let scope = w.new_scope_in(kept);
    let view = format!("companion-{}-{}", item, who.fiote);
    let panel = w.within(scope, |w| {
        Panel::new(w, item, &who.fiote, &who.thread, &view)
    });
    panel.voice.borrow_mut().automatic = speak;
    let request = Operation::Listen {
        mode: "Addressed".into(),
        target: Some(who.fiote.clone()),
        routing: false,
    };
    let input = match panel.queue_voice(w, request) {
        Ok(id) => id,
        Err(why) => {
            w.dispose(scope);
            w.notices.push(why.into());
            return;
        }
    };
    let name = who.name.clone();
    *bridge.current.borrow_mut() = Some(Active {
        panel,
        across,
        name,
        scope,
        input,
    });
    w.notify(bridge.changed.id);
    w.on_run_end(input, move |w, state| {
        let same = bridge
            .current
            .borrow()
            .as_ref()
            .is_some_and(|a| a.input == input);
        if same {
            if let RunState::Failed(reason) = state {
                w.notices.push(reason.clone());
            }
            stop(w, item);
        }
    });
}

pub fn controls(w: &mut World, parent: NodeIdx, item: ItemId, who: Companion) {
    let Some(bridge) = w.ext::<Bridge>() else {
        return;
    };
    let row = look::wrap_row(w, parent);
    w.part_key(row, "geist-authority");
    let speak = w.signal(true);
    let b = bridge.clone();
    look::bound_button(
        w,
        row,
        "Speak Fiote replies",
        move |w| {
            if w.get(speak) {
                "Voice on".into()
            } else {
                "Voice off".into()
            }
        },
        move |w| {
            let on = !w.get(speak);
            w.set(speak, on);
            if let Some(active) = b.current.borrow().as_ref().filter(|a| a.panel.item == item) {
                active.panel.voice.borrow_mut().automatic = on;
                if !on {
                    active.panel.stop_voice(w, &active.panel.jobs.output);
                }
            }
        },
    );
    let b = bridge.clone();
    w.effect(move |w| {
        w.get(b.changed);
        w.untrack(|w| {
            if let Some(active) = b.current.borrow().as_ref().filter(|a| a.panel.item == item) {
                w.set(speak, active.panel.voice.borrow().automatic);
                look::button(w, row, "Stop listening", move |w| stop(w, item));
            } else {
                for (label, across) in [("Listen here", false), ("Listen across Lince", true)] {
                    let target = who.clone();
                    let button = look::button(w, row, label, move |w| {
                        let on = w.get(speak);
                        start(w, item, &target, across, on);
                    });
                    look::tip(
                        w,
                        button,
                        if across {
                            "Keep listening when switching workspaces. Stop from the toolbar."
                        } else {
                            "Stop listening when leaving this workspace."
                        },
                        false,
                    );
                }
            }
        });
    });
    look::status(w, parent, "Fiote voice", move |w| {
        w.get(bridge.changed);
        let current = bridge.current.borrow();
        match current.as_ref(){
            Some(a) if a.panel.item==item=>{
                let detail=w.get(a.panel.voice_status);
                let scope=if a.across{"Across Lince"}else{"This workspace"};
                if detail.is_empty(){format!("{scope} · Starting microphone…").into()}else{format!("{scope} · {detail}").into()}
            }
            Some(a)=>format!("Listening to {} · Stop from the toolbar to switch",short(&a.name)).into(),
            None=>"Mic off · Say “Hey Fiote” after enabling listening. Set up models in Voice settings.".into()
        }
    });
}
