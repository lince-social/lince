use super::*;
use lince_content::reactive::{ScopeId,Signal};
use lince_controls::look;
use lince_sync::{self as ui, Delivery, Page, Panel, Request};
use nucleus::geist::Revision;
use std::{cell::{Cell,RefCell},collections::BTreeMap,time::Instant};
mod catalog;
mod typed;

#[derive(Default)]
struct Registry(RefCell<BTreeMap<ItemId,Rc<Endpoint>>>);

struct Preparation {
    started: Instant,
    source: Option<Arc<str>>,
    delivery: Delivery,
    capture: Option<String>,
}

struct Endpoint {
    panel: Rc<Panel>,
    body: NodeIdx,
    scope: ScopeId,
    instance: String,
    full: bool,
    revision: Cell<u64>,
    armed: Cell<bool>,
    preparing: Signal<bool>,
    watching: Signal<bool>,
    held: RefCell<Option<Preparation>>,
    timer: Cell<Option<u64>>,
    stream: RefCell<Option<(Revision,ScopeId)>>,
}

impl Endpoint {
    fn clear(&self,w:&mut World) {
        if let Some(timer)=self.timer.take() { w.cancel_timer(timer); }
        self.armed.set(false);
        if w.peek(self.preparing).is_some() { w.set(self.preparing,false); }
        self.held.take();
        self.revision.set(self.revision.get().saturating_add(1));
    }
    fn stop(&self,w:&mut World) {
        if w.peek(self.watching).is_some() { w.set(self.watching,false); }
        if let Some((_,scope)) = self.stream.take() && w.rt.scope_alive(scope) {
            w.dispose(scope);
        }
    }
    fn withdraw(&self,w:&mut World) {
        self.revision.set(self.revision.get().saturating_add(1));
        self.stop(w);
    }
    fn accepts(&self,w:&World,page:Page)->bool {
        w.peek(self.panel.page)==Some(page) || (w.peek(self.panel.page)==Some(Page::Organs) && page==Page::Access) || self.full &&
            matches!(page,Page::Directory|Page::Files|Page::Offers|Page::Plugins|Page::Workspace)
    }
}

pub(super) fn describe()->Value {
    let mut schema = catalog::describe();
    schema["sync_address"] = json!({
        "subject":"Mounted Sync, Transfer, Location or Xeno configuration panel UID. No part.",
        "direct":"Use sync-<family>/<Command> with its named arguments. Use enabled for Enable, uid for Remove, id for Stop and record for CancelMove. Existing directories use their saved folder. Binding only updates an existing UID.",
        "wrapper":"Use sync-request/<Request> with command and args. Watch takes page. Capture takes selected_only, host and colours. Use true for selected_only to limit capture to the current selection. Prepare CompareSelection privately on the panel.",
        "private":"For files, camera, private forms or credentials open the target from Advanced → Automation in Xeno, then choose Prepare next action on that panel. Confirm there, use null arguments for the prepared command, then review the decision within 60 seconds. Keep private arguments out of behavior drafts.",
        "stream":"A new reviewed subscription replaces the previous behavior subscription. Stop watching on the panel or release the binding.",
        "pages":["Directory","Files","Offers","Plugins","Workspace","Access","Transfers","Location","Organs"]
    });
    schema
}

pub(super) fn install(w:&mut World) {
    w.set_ext(Rc::new(Registry::default()));
    w.set_ext(Rc::new(ui::Behaviors {mount:Rc::new(mount),capture:Rc::new(prepare)}));
}

fn mount(w:&mut World,panel:&Rc<Panel>,body:NodeIdx,full:bool) {
    let Some(registry) = w.ext::<Registry>() else { return };
    let id = panel.item;
    let endpoint = Rc::new(Endpoint {
        panel:panel.clone(),body,scope:w.current_scope(),full,instance:Pid::generate().ulid(),
        revision:Cell::new(1),armed:Cell::new(false),held:RefCell::default(),
        timer:Cell::new(None),stream:RefCell::default(),
        preparing:w.signal(false),watching:w.signal(false),
    });
    registry.0.borrow_mut().insert(id,endpoint.clone());
    w.part_key(body,"geist-authority");
    let row=look::wrap_row(w,body);
    w.part_key(row, "geist-authority");
    if full || panel.show_preparation.get() {
    let arm=endpoint.clone();
    look::text_button(w,row,look::tr_text("Prepare next action"),move |w| {
        arm.clear(w);
        arm.armed.set(true);
        w.set(arm.preparing,true);
        let weak=Rc::downgrade(&arm);
        arm.timer.set(Some(w.after(60_000_000_000,move |w| {
            if let Some(slot)=weak.upgrade() {
                slot.timer.take();
                slot.clear(w);
                w.set(slot.panel.status,"Preparation expired".into());
            }
        })));
        w.set(arm.panel.status,"Choose one action in this panel. It waits for behavior review for up to 60 seconds.".into());
    });
    }
    let state=endpoint.clone();
    w.effect(move |w| {
        if w.get(state.preparing) {
            let cancel=state.clone();
            look::button(w,row,look::tr_text("Cancel preparation"),move |w| {
                cancel.clear(w);
                w.set(cancel.panel.status,"Preparation cleared".into());
            });
        }
        if w.get(state.watching) {
            let cancel=state.clone();
            look::button(w,row,look::tr_text("Stop behavior watch"),move |w| cancel.withdraw(w));
        }
    });
    w.on_cleanup(move |w| {
        endpoint.clear(w);
        let mut slots = registry.0.borrow_mut();
        if slots.get(&id).is_some_and(|slot| Rc::ptr_eq(slot,&endpoint)) { slots.remove(&id); }
    });
}

fn endpoint(w:&World,id:ItemId)->Option<Rc<Endpoint>> {
    w.ext::<Registry>()?.0.borrow().get(&id).cloned()
}

pub(super) fn organ_body(w: &World, id: ItemId) -> Option<NodeIdx> {
    let slot = endpoint(w, id)?;
    if slot.full || !slot.accepts(w, Page::Organs) || !w.rows.is_live(slot.body) {
        return None;
    }
    let root = w.items.get(&id)?.root;
    let mut node = slot.body;
    while node != root {
        if !w.rows.is_live(node) || w.rows.item[node as usize] != id {
            return None;
        }
        node = w.rows.parent[node as usize];
    }
    w.rows.children(slot.body)
        .flat_map(|container| w.rows.children(container))
        .find(|page| w.rows.part_keys.get(page).is_some_and(|key| &**key == "organ-pairing-review"))
}

fn capture_guard(w:&World,request:&Request)->Result<Option<String>,String> {
    let selected=match request {
        Request::Workspace(ui::workspace::Command::Capture{selected_only,..})=>*selected_only,
        Request::Workspace(ui::workspace::Command::CompareSelection{..})=>true,
        Request::Workspace(ui::workspace::Command::Operation{op,..})=>{
            let command=serde_json::from_value(op.clone()).map_err(|_|"Review this operation on the sharing panel")?;
            let action=engine::actions::Action::Workspace { request:engine::workspace_sync::Request{
                client:Default::default(),command,
            }};
            if !action.observes_state() {
                return Err("Submit shared workspace changes directly on the sharing panel.".into());
            }
            return Ok(None);
        }
        Request::Workspace(ui::workspace::Command::Component{..}
            |ui::workspace::Command::EditBoardField{..})=>{
            return Err("Submit shared workspace changes directly on the sharing panel.".into());
        }
        _=>return Ok(None),
    };
    let expected=crate::sync::expected(w,selected)?;
    nucleus::json::sha256_hex(&expected).map(Some).map_err(|e|e.to_string())
}

fn prepare(w:&mut World,panel:&Rc<Panel>,delivery:Delivery) -> Option<Delivery> {
    let Some(slot) = endpoint(w,panel.item) else {return Some(delivery)};
    if !Rc::ptr_eq(&slot.panel,panel) || matches!(&delivery.request,Request::Watch(_))
        || !slot.armed.replace(false) {
        return Some(delivery);
    }
    let target=catalog::identify(&delivery.request);
    if !slot.accepts(w,target.page) || target.stream()!=delivery.stream {
        slot.clear(w);
        w.set(panel.status,"Use the matching sharing panel. No action was sent.".into());
        return None;
    }
    let capture=match capture_guard(w,&delivery.request) {
        Ok(capture)=>capture,
        Err(reason)=>{
            slot.clear(w);
            w.set(panel.status,reason.into());
            return None;
        }
    };
    slot.revision.set(slot.revision.get().saturating_add(1));
    slot.held.replace(Some(Preparation {
        started:Instant::now(),source:w.cell_source(panel.item).cloned(),delivery,capture,
    }));
    w.set(panel.status,format!("Prepared {}/{} once. Review this action with null arguments before expiry.",
        target.family,target.member).into());
    None
}

pub(super) fn release(w:&mut World,binding:&Revision) -> usize {
    let Some(registry)=w.ext::<Registry>() else {return 0};
    let endpoints=registry.0.borrow().values().cloned().collect::<Vec<_>>();
    let mut stopped=0;
    for endpoint in endpoints {
        if endpoint.stream.borrow().as_ref().is_some_and(|(current,_)|current==binding) {
            endpoint.withdraw(w);
            stopped+=1;
        }
    }
    stopped
}

pub(super) fn invoke(w:&mut World,call:&Call,session:bool,binding:Option<Revision>) -> Result<Value,String> {
    if call.owner!="desktop" || call.version!=1 || !call.part.is_empty() {
        return Err("Choose a Sync placement without a part".into());
    }
    let id=item(w,&call.subject)?;
    let slot=endpoint(w,id).ok_or("Mount the corresponding sharing panel first")?;
    if !w.control_permitted(w.items[&id].root) || !w.rt.scope_alive(slot.scope)
        || w.ext::<ui::Host>().is_none() || slot.panel.pending.get().is_some() {
        return Err("The current sharing panel is unavailable or busy".into());
    }
    let (family,name)=call.member.split_once('/').ok_or("Choose a sharing command")?;
    let ordinary=(!call.args.is_null()).then(||typed::parse(family,name,&call.args)).transpose()?;
    let (target,capture)=if let Some(request)=ordinary.as_ref() {
        if slot.armed.get() || slot.held.borrow().is_some() {
            return Err("Finish or cancel the private preparation first".into());
        }
        (catalog::identify(request),capture_guard(w,request)?)
    } else {
        let held=slot.held.borrow();
        let private=held.as_ref().ok_or("Prepare the exact action on this panel")?;
        if private.started.elapsed()>=Duration::from_secs(60) || !w.rt.scope_alive(private.delivery.scope)
            || private.source.as_ref()!=w.cell_source(id) {
            return Err("The private selection expired".into());
        }
        let capture=capture_guard(w,&private.delivery.request)?;
        if private.capture!=capture {
            return Err("The workspace or selection changed. Prepare the action again.".into());
        }
        (catalog::identify(&private.delivery.request),capture)
    };
    if !target.matches(family,name) || !slot.accepts(w,target.page)
        || ordinary.is_none() && target.family!=family {
        return Err("Wrong panel or prepared operation".into());
    }
    let source=w.cell_source(id).cloned();
    if target.member=="PracticeFile" && source.is_none() {
        return Err("Practice export requires a practice Cell".into());
    }
    if (target.family=="sync-plugin" && source.is_some()) ||
        (matches!(target.member,"Cameras"|"ScanCamera") && (!session || source.is_some())) {
        return Err("This operation is unavailable in the current session".into());
    }
    let revision=slot.revision.get();
    let next=revision.checked_add(1).ok_or("Sharing revision exhausted")?;
    let stream=target.stream();
    let Some(binding)=binding else {
        let guard=nucleus::json::sha256_hex(&(call,&slot.instance,revision,source.as_deref(),
            target.family,target.member,capture)).map_err(|e|e.to_string())?;
        return Ok(json!({"guard":guard,"review":true}));
    };
    let delivery=match ordinary {
        Some(request)=> {
            let status=slot.panel.status;
            Delivery {request,scope:slot.scope,stream,complete:Rc::new(move |w,data| {
                if stream && !data.is_null() { w.set(status,"Sharing update received".into()); }
            })}
        }
        None=> {
            let private=slot.held.take().ok_or("Preparation withdrawn")?;
            w.set(slot.preparing,false);
            if let Some(timer)=slot.timer.take() { w.cancel_timer(timer); }
            private.delivery
        }
    };
    slot.revision.set(next);
    let scope=if stream {w.new_scope_in(delivery.scope)} else { delivery.scope };
    let sent=w.within(scope,|w|slot.panel.dispatch(w,delivery));
    if let Err(e)=sent {
        if stream { w.dispose(scope); }
        return Err(e);
    }
    if stream {
        slot.stop(w);
        slot.stream.replace(Some((binding,scope)));
        w.set(slot.watching,true);
    }
    Ok(json!({"queued":true,"revision":next,"member":call.member,"stream":stream}))
}
