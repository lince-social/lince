//! Mount an exact mechanical channel offered by the bench. This editor
//! never issues Keep or accepts a model-selected address.
use super::*;
use nucleus::geist::Revision;
use std::{cell::RefCell, sync::atomic::{AtomicBool, Ordering}};

type Disconnect = Rc<RefCell<Option<Box<dyn FnOnce() -> tokio::task::JoinHandle<()>>>>>;

#[derive(PartialEq)]
struct Port {
    subject: String,
    target: String,
    pin: Value,
    axis: usize,
    impulse: bool,
    port: usize,
    channel: Value,
    label: String,
}

#[derive(Clone, Copy)]
struct Fields {
    subject: NodeIdx,
    selection: NodeIdx,
    axis: NodeIdx,
    mode: Signal<usize>,
    value: NodeIdx,
    intervals: NodeIdx,
    period: NodeIdx,
    chosen: Signal<Option<Arc<Port>>>,
    candidate: Signal<Option<(String,String)>>,
    e: Editor,
}

impl Fields {
    fn subject(self, w: &World) -> Result<String,String> {
        let id = look::field_text(w,self.subject).trim().to_owned();
        Pid::from_ulid(&id).ok_or("Choose the UID of a local bench")?;
        Ok(id)
    }

    fn select(self, w: &mut World) -> Result<(),String> {
        let offer = w.peek(self.e.reply).ok_or("Inspect a mechanical selection first")?;
        let subject = self.subject(w)?;
        if offer["guard"]["subject"] != subject || !offer["pin"]["motion"].is_string() {
            return Err("Inspect a writable mechanical part on this bench first".into());
        }
        let row = offer["selection"].as_array().filter(|a| a.len()==1)
            .and_then(|a| a.first()).ok_or("Choose one occurrence for this drive")?;
        let target = row["target"].as_str().filter(|s| s.starts_with('@'))
            .ok_or("Select a writable occurrence")?.to_owned();
        let axis = look::field_text(w,self.axis).trim().parse::<usize>().map_err(|_| "Choose a zero-based axis")?;
        let kind = if w.peek(self.mode)==Some(1) { "impulse" } else { "effort" };
        let port = row["axes"].get(axis).and_then(|p| p[kind].as_u64())
            .ok_or("This occurrence does not offer that axis")? as usize;
        let channel = offer["physical"]["schema"]["outputs"].get(port).cloned()
            .ok_or("No drive exists on this axis")?;
        let label = format!("{} · #{} {} · {} … {} {}",
            row["name"].as_str().unwrap_or_default(),port,channel["name"].as_str().unwrap_or_default(),
            channel["min"],channel["max"],channel["unit"].as_str().unwrap_or_default());
        w.set_field_text(self.selection,&target);
        w.set(self.chosen,Some(Arc::new(Port {
            subject,target,pin:offer["pin"].clone(),axis,impulse:kind=="impulse",port,channel,label,
        })));
        Ok(())
    }

    fn command(self, w: &World, installed: bool) -> Result<(Call,Arc<Port>),String> {
        let selection = w.peek(self.chosen).flatten().ok_or("Choose an offered axis first")?;
        if selection.subject!=self.subject(w)? || selection.target!=look::field_text(w,self.selection)
            || Some(selection.axis)!=look::field_text(w,self.axis).trim().parse().ok()
            || selection.impulse!=(w.peek(self.mode)==Some(1)) {
            return Err("Inspect the changed part and choose its axis again".into());
        }
        let period = look::field_text(w,self.period).trim().parse::<u64>().ok()
            .filter(|v| (1..=1000).contains(v)).ok_or("Choose a period of 1 to 1000 ms")?;
        let n = look::field_text(w,self.intervals).trim().parse::<u32>().ok()
            .filter(|v| (1..=10_000).contains(v)).ok_or("Choose 1 to 10000 intervals")?;
        let mut args = json!({"selection":selection.target,"pin":selection.pin,
                             "simulate":true,"period_ns":period*1_000_000,"periods":n});
        if installed {
            args["installed"]=json!(true);
        } else {
            let channel = &selection.channel;
            let min = channel["min"].as_f64().ok_or("Missing drive minimum")?;
            let max = channel["max"].as_f64().ok_or("Missing drive maximum")?;
            let command = look::field_text(w,self.value).trim().parse::<f64>().ok()
                .filter(|v| (min..=max).contains(v)).ok_or("Choose a command inside the displayed limits")?;
            args["drive"]=json!([{"port":selection.port,"value":command}]);
        }
        Ok((Call {owner:"desktop".into(),version:1,part:vec![],subject:selection.subject.clone(),
                member:"bench/preview".into(),args},selection))
    }

    fn preview(self, w: &mut World, installed: bool, stop: &Disconnect) -> Result<(),String> {
        let (call,_) = self.command(w,installed)?;
        let e = self.e;
        let backend = w.ext::<crate::driver::furnish_room::live::Setup>()
            .ok_or("Open a Cell first")?.0.clone();
        let handle = backend.runtime().ok_or("Waiting for the Cell")?;
        let engine = backend.engine().ok_or("Waiting for the Cell")?;
        let (attachment, owner) = engine.behaviors.attachment("desktop")?;
        let revision = Revision {uid:nucleus::new_uid("motion"),revision:1};
        let cancelled = Arc::new(AtomicBool::new(false));
        let generation = w.peek(e.generation).ok_or("Editor closed")?.wrapping_add(1);
        let poster = w.poster();
        let previous = stop.borrow_mut().take().map(|close| close());
        let terminate = cancelled.clone();
        let release = owner.clone();
        let token = revision.clone();
        let runtime = handle.clone();
        *stop.borrow_mut() = Some(Box::new(move || {
            terminate.store(true,Ordering::Release);
            runtime.spawn(async move { let _ = release.handle(None,Intent::Release(token)).await; })
        }));
        w.set(e.generation,generation);
        w.set(self.candidate,None);
        e.say(w,"Preparing private motion…");
        handle.spawn(async move {
            if let Some(previous) = previous { let _ = previous.await; }
            let result: Result<_,String> = async {
                let review = owner.handle(None,Intent::Check(call.clone())).await?;
                if review["review"] != false || review["guard"].is_null() {
                    return Err("Only a private motion preview is available here".into());
                }
                if cancelled.load(Ordering::Acquire)
                    || engine.behaviors.attachment("desktop")?.0!=attachment {
                    return Err("The preview was stopped or the bench changed".into());
                }
                let response = owner.handle(None,Intent::Apply {
                    call:call.clone(),guard:review["guard"].clone(),binding:revision.clone(),
                    ticket:nucleus::new_uid("motion"),
                    expires_at_ms:nucleus::execution::now().timestamp_millis().saturating_add(30_000),
                }).await?;
                let id = response["outcome"]["candidate"].as_str().ok_or("No motion preview was returned")?.to_owned();
                Ok((id,pages(response)))
            }.await;
            if cancelled.load(Ordering::Acquire) || result.is_err() {
                let _ = owner.handle(None,Intent::Release(revision)).await;
            }
            poster.post(move |w| {
                if cancelled.load(Ordering::Acquire) || !w.rt.signal_alive(self.candidate.id) { return; }
                if let Ok((id,_)) = &result {
                    w.set(self.candidate,Some((call.subject,id.clone())));
                }
                if w.peek(e.generation)!=Some(generation) { return; }
                match result {
                    Err(reason) => e.say(w,reason),
                    Ok((_,(reply,text))) => {
                        w.set(e.page,0);
                        w.set_always(e.catalogue,Arc::new(Catalogue::default()));
                        w.set(e.reply,reply);
                        w.set(e.formatted,text);
                        e.say(w,"Motion is on the bench. The saved placement is unchanged.");
                    }
                }
            });
        });
        Ok(())
    }
}

pub(super) fn controls(w: &mut World, p: NodeIdx, e: Editor, uid: String) {
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Select one local part. Names are resolved to the exact occurrence. A level is held each interval and an impulse acts once at the start. Inspect the unit and limit before previewing. Keep and Undo stay on the bench.");
    let subject = input(w,p,"Drive bench UID",&uid);
    let selection = input(w,p,"Part name or @path","Carriage");
    let row = look::wrap_row(w,p);
    let inspect = move |w:&World,args:Value| Ok(json!({"do":"read","call":{
        "owner":"desktop","subject":look::field_text(w,subject).trim(),"member":"bench","version":1,"args":args
    }}));
    e.command(w,row,"Browse parts",move|w|inspect(w,json!({"catalog":{}})));
    e.command(w,row,"Next parts",move|w| {
        let page = w.peek(e.reply).ok_or("Browse parts first")?;
        if page["guard"]["subject"] != look::field_text(w,subject).trim() {
            return Err("Browse the selected bench first".into());
        }
        let offset = page["next"].as_u64().ok_or("No further parts")?;
        inspect(w,json!({"catalog":{"offset":offset}}))
    });
    e.command(w,row,"Inspect mechanical ports",move|w| {
        let text=look::field_text(w,selection);
        if text.trim().is_empty() { return Err("Choose a part name or @path".into()); }
        inspect(w,json!({"selection":text.trim()}))
    });
    let axis = input(w,p,"Axis from the selection, starting at 0","0");
    let mode = w.signal(0usize);
    lince_controls::select(w,p,"Mechanical input",vec![Arc::from("Force or torque"),Arc::from("Single impulse")],mode);
    let chosen = w.signal(None::<Arc<Port>>);
    let fields = Fields {
        subject,selection,axis,mode,chosen,e,candidate:w.signal(None),
        value:input(w,p,"Value in the displayed unit","0.2"),
        period:input(w,p,"Interval in ms","20"),intervals:input(w,p,"Intervals","25"),
    };
    look::button(w,p,"Choose offered axis",move |w| {
        if let Err(message) = fields.select(w) { e.say(w,message); }
    });
    look::status(w,p,"Drive mapping",move|w| match w.get(chosen) {
        Some(port)=>Arc::from(port.label.as_str()),
        None=>Arc::from("Inspect the part and choose its axis."),
    });
    let close: Disconnect = Rc::new(RefCell::new(None));
    let retired = close.clone();
    w.on_cleanup(move |_| { if let Some(stop) = retired.borrow_mut().take() { drop(stop()); } });
    let row = look::wrap_row(w,p);
    for (name,installed) in [("Preview input",false),("Preview installed controller",true)] {
        let close = close.clone();
        look::button(w,row,name,move|w| {
            if let Err(message) = fields.preview(w,installed,&close) { e.say(w,message); }
        });
    }
    look::button(w,row,"Stop preview",move|w| {
        if let Some(stop) = close.borrow_mut().take() { drop(stop()); }
        w.set(fields.candidate,None);
        e.say(w,"Requested release on this bench.");
    });
    e.command(w,row,"Read shown sample",move|w| {
        let (subject,id) = w.peek(fields.candidate).flatten().ok_or("Preview an input here first")?;
        Ok(json!({"do":"read","call":{"owner":"desktop","member":"bench","subject":subject,
            "version":1,"args":{"playback":id}}}))
    });
    let source = input(w,p,"Rule value path, blank for the current value","/event/value");
    look::button(w,p,"Add drive action to draft",move|w| {
        e.update(w,|w,draft| {
            let (call,port) = fields.command(w,false)?;
            let path = look::field_text(w,source);
            let mut action = json!({"call":call});
            if !path.trim().is_empty() {
                if !path.trim().starts_with('/') { return Err("Enter a JSON pointer to a numeric reading".into()); }
                action["slots"] = json!({"/drive/0/value":{
                    "value":{"read":path.trim()},
                    "domain":{"number":{"min":port.channel["min"],"max":port.channel["max"],"unit":port.channel["unit"]}}
                }});
            }
            if draft["actions"].is_null() { draft["actions"]=json!([]); }
            draft["actions"].as_array_mut().ok_or("Use an action list")?.push(action);
            Ok(())
        });
    });
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "A Rule can use /event/value, a model output or another numeric reading. Only the value varies. The selected path, writable port, unit, limits and period stay pinned.");
}
