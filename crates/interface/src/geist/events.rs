//! Preserve Content's activation semantics. Only the native input path can
//! emit. Mount identity and membership are checked again by the Cell.
use super::*;
use engine::geist::{Emitter, NativeEvent};
use lince_content::NativeEvent as Gesture;
use std::{cell::RefCell,collections::BTreeMap};
use tokio::sync::{mpsc,OwnedSemaphorePermit,Semaphore};

type Key = [u8;32];
type Payload = (NativeEvent, OwnedSemaphorePermit, Arc<()>);
type Slot = (mpsc::OwnedPermit<Payload>, OwnedSemaphorePermit, Arc<()>);

pub(super) fn arguments() -> Value {
    lince_laboratory::geist_owner_arguments!(tuple Gesture {
        "value" => Value(point:[f32;2],phase:lince_wire::ValuePhase),
    } in json!({}))
}

/// Keep a source ordered across its entire decision, including async approval.
/// Reuse its mailbox until idle. Aggregate admission covers queued, active and
/// reserved edges even if the control tree changes faster than events drain.
struct Mailbox {
    sender: mpsc::Sender<Payload>,
    active: Arc<()>,
}

impl Mailbox {
    fn reserve(&self, limit:&Arc<Semaphore>) -> Option<Slot> {
        Some((self.sender.clone().try_reserve_owned().ok()?,
            limit.clone().try_acquire_owned().ok()?, self.active.clone()))
    }
}

/// One hardware gesture can drive several independent subscriptions. The
/// destination holds its own cancellation flag. Retiring one destination
/// cannot cancel another, while losing the source cancels them all.
struct Press {
    occurrence:String,
    node:NodeIdx,
    generation:u32,
    active:Vec<std::sync::Weak<std::sync::atomic::AtomicBool>>,
}

impl Drop for Press {
    fn drop(&mut self) {
        for token in self.active.iter().filter_map(|candidate|candidate.upgrade()) {
            token.store(true,std::sync::atomic::Ordering::Release);
        }
    }
}

pub(crate) fn hold(w:&World, occurrence:&str, cancelled:&Arc<std::sync::atomic::AtomicBool>)
    -> Result<(),String> {
    let channel=w.ext::<Channel>().ok_or("The input session closed")?;
    let mut slot=channel.press.borrow_mut();
    let press=slot.as_mut().filter(|p| p.occurrence==occurrence)
        .ok_or("The button is no longer held")?;
    if w.pressed.is_none_or(|(_,node)|node!=press.node)
        || !w.rows.is_live(press.node) || w.rows.ver[press.node as usize]!=press.generation
        || !w.control_permitted(press.node) {
        slot.take();
        return Err("The pressed control changed".into());
    }
    press.active.retain(|c|c.strong_count()!=0);
    if press.active.len()>=1024 {return Err("The held gesture is at capacity".into());}
    press.active.push(Arc::downgrade(cancelled));
    Ok(())
}

struct Channel {
    emitter: Emitter,
    mailboxes: RefCell<BTreeMap<Key,Mailbox>>,
    limit: Arc<Semaphore>,
    // Content has a single pressed target. Reserve its release or
    // cancellation before allowing its opening edge into the queue.
    release: RefCell<Option<(Key,Slot)>>,
    press: RefCell<Option<Press>>,
    latest: RefCell<Value>,
}

pub(super) fn attach(w:&mut World, emitter:Emitter) {
    w.set_ext(Rc::new(Channel {
        emitter, mailboxes:Default::default(), limit:Arc::new(Semaphore::new(256)),
        release:Default::default(), press:Default::default(), latest:Default::default(),
    }));
}

impl Channel {
    fn send(&self, w:&World, handle:tokio::runtime::Handle, engine:Arc<engine::Engine>,
            event:NativeEvent) -> Result<(), &'static str> {
        let key=nucleus::json::sha256(&event.source).map_err(|_|"Invalid event source")?;
        let full = "Native event queue is full";
        let slot = if matches!(event.name.as_str(),"cancelled"|"released") {
            let Some((_,slot))=self.release.borrow_mut().take_if(|(k,_)|*k==key)
                else { return Err("The opening gesture was not admitted"); };
            slot
        } else {
            if event.name=="pressed" {
                self.release.borrow_mut().take();
            }
            let mut lanes=self.mailboxes.borrow_mut();
            // A message keeps an extra reference until delivery finishes.
            // Only retire empty channels, even during a long-running call.
            if lanes.len() >= 64 && !lanes.contains_key(&key) {
                lanes.retain(|_,lane|Arc::strong_count(&lane.active)>1);
                if lanes.len() >= 64 { return Err("All native event sources are busy"); }
            }
            let lane=lanes.entry(key).or_insert_with(|| {
                let (tx,mut rx) = mpsc::channel::<Payload>(64);
                let emitter = self.emitter.clone();
                let poster = w.poster();
                handle.spawn(async move {
                    while let Some((event,_permit,_active)) = rx.recv().await {
                        let value = emitter.deliver(&engine,event).await
                            .unwrap_or_else(|reason|json!({"refused":reason}));
                        if !value.as_array().is_some_and(Vec::is_empty) {
                            poster.post(move |w| if let Some(c) = w.ext::<Channel>() {
                                c.latest.replace(value);
                            });
                        }
                    }
                });
                Mailbox { sender:tx, active:Arc::new(()) }
            });
            let slot=lane.reserve(&self.limit).ok_or(full)?;
            if event.name=="pressed" {
                let (_,node)=w.pressed.ok_or("The source is no longer pressed")?;
                self.release.replace(Some((key,lane.reserve(&self.limit).ok_or(full)?)));
                self.press.replace(Some(Press {occurrence:event.occurrence.clone(),
                    node,generation:w.rows.ver[node as usize],active:Vec::new()}));
            }
            slot
        };
        let (position,permit,active)=slot;
        position.send((event,permit,active));
        Ok(())
    }
}

pub(super) fn latest(w:&World) -> Value {
    w.ext::<Channel>().map(|c| c.latest.borrow().clone()).unwrap_or_default()
}

pub(super) fn listens(w:&World,subject:&str)->bool {
    let Some(channel)=w.ext::<Channel>() else { return false; };
    let Some(setup)=w.ext::<crate::driver::furnish_room::live::Setup>() else {return false;};
    setup.0.engine().is_some_and(|engine|channel.emitter.listens(&engine,subject))
}

pub(super) fn names(handlers:&lince_content::rows::Handlers) -> Vec<&'static str> {
    let mut events = vec![];
    if handlers.click.is_some() && !handlers.pick { events.push("activated"); }
    if handlers.press.is_some() || handlers.click.is_some() {
        events.extend(["pressed","released","cancelled"]);
    }
    if handlers.value.is_some() { events.push("value"); }
    events
}

fn describe(w:&World, p:&control::Part) -> Result<Value,String> {
    if !w.control_permitted(p.node) { return Err("Unavailable gesture source".into()); }
    let handlers = w.rows.handlers.get(&p.node).ok_or("No gesture source")?;
    Ok(json!({"incarnation":p.stamp, "events":names(handlers)}))
}

pub(super) fn read(w:&World,call:&Call) -> Result<Value,String> {
    if call.part.first().is_some_and(|p|p=="media") {
        return super::media::event(w,call);
    }
    describe(w,&control::resolve(w,call)?)
}

pub(crate) fn emit(w:&World, call:Call, guard:Value, event:&str, payload:Value) {
    emit_timed(w,call,guard,event,payload,None);
}

/// Translate once at capture. Waiting in the main thread or in the Cell's
/// mailbox can consume a sample's lifetime but can never renew it.
pub(super) fn emit_timed(w:&World, call:Call, guard:Value, event:&str, payload:Value,
    interval:Option<(u64,u64)>) {
    let Some(channel) = w.ext::<Channel>() else { return };
    let Some(setup) = w.ext::<crate::driver::furnish_room::live::Setup>() else { return };
    let (Some(handle),Some(engine)) = (setup.0.runtime(),setup.0.engine()) else { return };
    if !channel.emitter.listens(&engine,&call.subject) { return; }
    let Ok(mut event) = channel.emitter.capture(call,guard,event,payload) else { return };
    if let Some((end,until))=interval {
        let now=lince_wire::now_ns();
        if end>now || until<=now {return;}
        event.expires_at_ms=Some(event.at_ms.saturating_add(((until-now)/1_000_000) as i64));
        event.at_ms=event.at_ms.saturating_sub((now-end).div_ceil(1_000_000) as i64);
    }
    if let Err(reason)=channel.send(w,handle,engine,event) {
        channel.latest.replace(json!({"refused":reason}));
    }
}

pub(super) fn gesture(w:&World, n:NodeIdx, gesture:Gesture) {
    let Some(channel) = w.ext::<Channel>() else { return };
    if matches!(gesture,Gesture::Released|Gesture::Cancelled) {
        // This release is local and synchronous, even when the owner is
        // gone or the event mailbox is full. Do not renew a stale press.
        if channel.press.borrow_mut().take_if(|p|p.node==n).is_none() {return;}
    } else if matches!(gesture,Gesture::Pressed) {
        channel.press.borrow_mut().take();
    }
    if !w.rows.is_live(n) { return; }
    let Some(setup) = w.ext::<crate::driver::furnish_room::live::Setup>() else { return };
    let Some(engine) = setup.0.engine() else { return };
    let item = w.rows.item[n as usize];
    let Some(subject) = subject(w,item) else { return };
    if !channel.emitter.listens(&engine,&subject) { return; }
    let Ok(parts) = control::catalog(w,item) else { return };
    let Some(p) = parts.into_iter().find(|p|p.node==n) else { return };
    let Ok(guard) = describe(w,&p) else { return };
    let (event, payload) = match gesture {
        Gesture::Activated => ("activated",json!({})),
        Gesture::Pressed => ("pressed",json!({})),
        Gesture::Released => ("released",json!({})),
        Gesture::Cancelled => ("cancelled",json!({})),
        Gesture::Value(v,phase) => ("value",json!({"x":v[0], "y":v[1], "phase":format!("{phase:?}")})),
    };
    if !guard["events"].as_array().is_some_and(|values|values.iter().any(|v|v==event)) { return; }
    emit(w, Call { owner:"desktop".into(), version:1, subject, member:"event".into(),
        part:p.path, args:Value::Null }, guard, event, payload);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{harness::{StageDouble,headless_content},vocab::Lod};
    use std::sync::atomic::{AtomicBool,Ordering};

    #[test]
    fn a_press_cannot_outlive_focus_or_its_button() {
        let (content,block)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage=StageDouble::new(content,block,[1024.,768.]);
        super::super::install(stage.w());
        let owners=engine::geist::Registry::default();
        let lease=owners.attach("desktop".into(),Arc::new(super::super::Desktop {
            files:super::super::files::Service::new(Default::default()),
            insight:super::super::insight::Service::new(std::sync::Weak::new()),
            poster:stage.w().poster(),session:false,capacity:Semaphore::new(1),
            releases:Arc::new(Semaphore::new(1)),
        })).unwrap();
        attach(stage.w(),lease.emitter());
        stage.w().add_item(1,"Held preview",Rc::new(|w,_,root|{
            let node=lince_controls::look::button(w,root,"Hold",|_|{});
            w.part_key(node,"hold");
        }));
        stage.place(1,[0.,0.],[450.,340.],Lod::Live);
        stage.attach();
        let w=stage.w();
        let channel=w.ext::<Channel>().unwrap();
        let node=control::catalog(w,1).unwrap().into_iter().find(|p|p.path==["key/hold"]).unwrap().node;
        let begin=|w:&mut World, id:&str| {
            w.set_focus(Some(node));
            w.pressed=Some((1,node));
            channel.press.replace(Some(Press {occurrence:id.into(),node,
                generation:w.rows.ver[node as usize],active:Vec::new()}));
        };
        let first=Arc::new(AtomicBool::new(false));
        let other=Arc::new(AtomicBool::new(false));
        begin(w,"first");
        hold(w,"first",&first).unwrap();
        hold(w,"first",&other).unwrap();
        first.store(true,Ordering::Release);
        assert!(!other.load(Ordering::Acquire));
        w.set_focus(None);
        assert!(other.load(Ordering::Acquire));
        begin(w,"next");
        let next=Arc::new(AtomicBool::new(false));
        assert!(hold(w,"first",&next).is_err());
        hold(w,"next",&next).unwrap();
        w.release_item(1);
        assert!(next.load(Ordering::Acquire));
        assert!(channel.press.borrow().is_none());
    }
}
