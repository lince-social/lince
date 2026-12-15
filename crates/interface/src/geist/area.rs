//! The Stage has already decided the spatial crossing. A held drag is a
//! preview and a newly discovered occupant is a baseline. Neither fires an
//! action. Each event is bound to one Area and one specific local placement.
use super::*;
use lince_content::{content::AreaStatus,world::ShellEvent};
use lince_wire::dynamics::{AreaChange,AreaId};
use lince_workspace::areas::Areas;
use std::{cell::RefCell,collections::{BTreeMap, VecDeque}};

pub(super) const EVENTS: &[&str] = &["entered", "left"];

pub(super) fn fields() -> Value {
    json!({"member":{"text":{"bytes":26}}, "inside":"boolean",
        "generation":{"text":{"bytes":20}}, "tick":{"text":{"bytes":20}}})
}

pub(super) fn source(area:String, member:String) -> Call {
    Call { owner:"desktop".into(), subject:area, member:"area-event".into(),
        version:1, part:vec![member], args:Value::Null }
}

pub(super) fn trigger(data:&mut Value, call:Call, name:&str) -> Result<(),String> {
    use nucleus::geist::{Draft,Runtime,graph::Graph};
    if !EVENTS.contains(&name) { return Err("Choose entering or leaving".into()); }
    let mut draft:Draft=serde_json::from_value(data.clone()).map_err(|e|e.to_string())?;
    if draft.wake.is_some() { return Err("Remove the schedule before adding a crossing".into()); }
    if draft.runtime==Runtime::Rule && draft.initial.is_empty() && draft.memory.is_empty() {
        let mut graph=Graph::direct();
        graph.retain=draft.actions.iter().any(|v|v.review);
        graph.parent=Some(nucleus::json::sha256_hex(data).map_err(|e|e.to_string())?);
        draft.runtime=Runtime::Graph(Box::new(graph));
    }
    let Runtime::Graph(graph)=&mut draft.runtime else {
        return Err("Choose a connection graph or a stateless rule".into());
    };
    if graph.trigger.as_ref().is_some_and(|old|old.source!="boundary")
        || draft.reads.get("boundary").is_some_and(|old|*old!=call) {
        return Err("This draft already has a different source. Duplicate the connection and remove its old trigger first".into());
    }
    draft.reads.insert("boundary".into(),call);
    graph.trigger=Some(serde_json::from_value(json!({"source":"boundary","event":name,
        "max_age_ms":draft.budget_ms.min(5_000),"fields":fields()})).map_err(|e|e.to_string())?);
    if graph.roles.is_empty() { draft.validate()?; } else { draft.assign_roles()?; }
    *data=json!(draft);
    Ok(())
}

pub(super) fn available(w:&World, id:ItemId) -> bool {
    w.ext::<Areas>().is_some_and(|a|a.entry(id).is_some())
        && w.area_id(id,0).is_some() && local(w,id).is_some()
}

// Native item numbers can be recycled. Neither the durable placement nor
// its live instance alone is sufficient to authenticate a delayed decision.
fn local(w:&World, id:ItemId) -> Option<(Pid,u128)> {
    let registry = w.ext::<crate::areas::Placed>()?;
    let uid = registry.pid_of(id)?;
    if registry.item_of(uid)!=Some(id) || w.is_inert(id) || w.cell_source(id).is_some() {
        return None;
    }
    let item = w.items.get(&id)?;
    if item.presentational { return None; }
    Some((uid,*item.live_identity.get_or_init(||Pid::generate().0)))
}

#[derive(Clone,Copy)]
struct Edge {
    tick:u64,
    generation:u64,
    inside:bool,
    key:(u128,u128,AreaId),
}

#[derive(Default)]
struct Active {
    by_area:BTreeMap<AreaId,ItemId>,
    seen:BTreeMap<(ItemId,ItemId),Edge>,
    order:VecDeque<(ItemId,ItemId)>,
    next:u64,
}

impl Active {
    fn record(&mut self, pair:(ItemId,ItemId), key:(u128,u128,AreaId), tick:u64, inside:bool)
        -> bool {
        if let Some(old) = self.seen.get(&pair).filter(|v|v.key==key)
            && (tick<old.tick || old.inside==inside)
        {
            return false;
        }
        // Eviction retires queued guards. No event becomes current again
        // after an exit/re-entry pair, even for a recycled item number.
        if !self.seen.contains_key(&pair) {
            if self.seen.len()>=65_536 && let Some(retired)=self.order.pop_front() {
                self.seen.remove(&retired);
            }
            self.order.push_back(pair);
        }
        let Some(generation)=self.next.checked_add(1) else { return false; };
        self.next=generation;
        self.seen.insert(pair,Edge{tick,generation,inside,key});
        true
    }
}

#[derive(Default)]
struct State(RefCell<Active>);

pub(crate) fn forget(w:&World, gone:&[ItemId]) {
    if let Some(state)=w.ext::<State>() {
        let mut data=state.0.borrow_mut();
        data.by_area.retain(|_,id|!gone.contains(id));
        data.seen.retain(|(a,m),_|!gone.contains(a)&&!gone.contains(m));
        data.order.retain(|(a,m)|!gone.contains(a)&&!gone.contains(m));
    }
}

pub(crate) fn install(w:&mut World) {
    if w.ext::<State>().is_some() { return; }
    w.set_ext(Rc::new(State::default()));
    let root=w.rt.root();
    w.within(root, |w|w.on_shell(Rc::new(|w,event| {
        let (member,change,fire)=match event {
            ShellEvent::AreaCrossing {item,change}=>(*item,change,true),
            ShellEvent::AreaMembership {item,change}=>(*item,change,false),
            _=>return,
        };
        if !change.held { crossing(w,member,change,fire); }
    })));
}

fn crossing(w:&mut World, member:ItemId, change:&AreaChange, fire:bool) {
    let Some(state)=w.ext::<State>() else { return; };
    let Some(areas)=w.ext::<Areas>() else { return; };
    let Some((member_uid, member_instance))=local(w,member) else { return; };
    for (ids,inside,name) in [(&change.left,false,"left"),(&change.entered,true,"entered")] {
        for &id in ids.iter() {
            let area = state.0.borrow().by_area.get(&id).copied()
                .filter(|&v|w.area_id(v,0)==Some(id)).or_else(||
                    areas.all().iter().find(|e| w.area_id(e.item,0)==Some(id)).map(|e|e.item));
            let Some(area)=area.filter(|&a| a!=member) else { continue; };
            let Some((uid,instance))=local(w,area) else { continue; };
            {
                let mut data=state.0.borrow_mut();
                if data.by_area.insert(id,area).is_none() && data.by_area.len()>8192 {
                    data.by_area.retain(|key,owner|w.area_id(*owner,0)==Some(*key));
                }
                if !data.record((area,member),(instance,member_instance,id),change.tick,inside) {
                    continue;
                }
            }
            // Only a settled crossing can emit. Silent membership updates
            // still retire an old member generation, including on removal.
            if !fire { continue; }
            let uid=uid.ulid();
            if !events::listens(w,&uid) { continue; }
            let call=source(uid,member_uid.ulid());
            let Ok(guard)=read(w,&call) else { continue; };
            let payload=json!({"member":call.part[0],"inside":inside,
                              "generation":guard["generation"],"tick":change.tick.to_string()});
            events::emit(w,call,guard,name,payload);
        }
    }
}

pub(super) fn read(w:&mut World, call:&Call)->Result<Value,String> {
    let [member] = call.part.as_slice() else {
        return Err("Choose one member placement UID within the Area".into());
    };
    if call.version!=1 || call.owner!="desktop" || call.member!="area-event" || !call.args.is_null() {
        return Err("Use the native Area event with no arguments".into());
    }
    let area=item(w,&call.subject)?;
    let id=item(w,member)?;
    let (a,area_live)=local(w,area).ok_or("Area is not a local placement")?;
    let (m,member_live)=local(w,id).ok_or("The member was replaced")?;
    if a.ulid()!=call.subject || m.ulid()!=*member || area==id {
        return Err("Choose two distinct current placement UIDs".into());
    }
    let areas=w.ext::<Areas>().ok_or("No active Areas")?;
    let row=areas.entry(area).ok_or("Select a registered Area")?;
    let spec=w.peek(row.spec).ok_or("The Area closed")?;
    let physics=w.area_id(area,0).ok_or("The Area is not registered with the Stage")?;
    if !spec.enabled || spec.immune.contains(&id) || w.area_status(physics)!=AreaStatus::Active {
        return Err("Area disabled, suspended or member immune".into());
    }
    let listed=spec.members.contains(&id);
    let record=w.items.get(&id).and_then(|member|member.record);
    let filtered=!spec.filter.trim().is_empty();
    if filtered && !listed && !w.peek(row.selector).flatten()
        .is_some_and(|set|record.is_some_and(|r|set.contains(r))) {
        return Err("The current Area selector excludes the member".into());
    }
    let current=areas.inside(id).contains(&physics);
    let state=w.ext::<State>().ok_or("Area events are unavailable")?;
    let edge=state.0.borrow().seen.get(&(area,id)).copied()
        .filter(|v|v.key==(area_live,member_live,physics));
    if edge.is_some_and(|e|e.inside!=current) {
        return Err("Waiting for the settled membership revision".into());
    }
    // Bind the member's local record and selector contract by digest. A
    // filter can change without a spatial crossing. Never emit its text.
    let permission=nucleus::json::sha256_hex(&(listed,&*spec.filter,record)).map_err(|e|e.to_string())?;
    Ok(json!({"incarnation":Pid(area_live).ulid(),"member_instance":Pid(member_live).ulid(),
        "physics":physics,"events":EVENTS,"member":member,"inside":current,"permission":permission,
        "generation":edge.map_or(0,|v|v.generation).to_string(),"tick":edge.map_or(0,|v|v.tick).to_string()}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{harness::{headless_content,StageDouble},vocab::Lod};
    use lince_workspace::areas::{Outline,Spec};
    use std::time::Instant;

    mod identity {
        include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/support/karma.rs"));
    }

    // Keep Content's mailbox live while the independent Cell executor asks
    // the mounted desktop to re-resolve the source before each consequence.
    fn until(stage:&mut StageDouble, test:impl Fn(&mut World)->bool) {
        let start=Instant::now();
        loop {
            stage.pump();
            if test(stage.w()) { return; }
            assert!(start.elapsed()<Duration::from_secs(15),"Waiting for the Cell response");
            std::thread::yield_now();
        }
    }

    #[test]
    fn only_committed_crossings_reach_the_current_occupant() {
        let (content,block)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage=StageDouble::new(content,block,[1024.,768.]);
        let rt=tokio::runtime::Builder::new_multi_thread().worker_threads(2)
            .thread_stack_size(16<<20).enable_all().build().unwrap();
        let root=tempfile::tempdir().unwrap();
        let engine=Arc::new(rt.block_on(identity::engine()));
        let count=rt.block_on(async {
            let local=store::cells::local(&engine.store.pool).await.unwrap().unwrap();
            cell::geist::install(&engine,local.uid,root.path().into()).unwrap();
            engine.act(engine::actions::Action::CreateRecord {
                slug:Some("crossings".into()),kind:nucleus::RecordKind::Plain,
                head:"Crossings".into(),body:String::new(),quantity:0.,
            },None).await.unwrap().created.unwrap()
        });
        let backend=crate::scene_doc::network::Backend::default();
        backend.attach(rt.handle().clone(),&cell::CellRuntime {
            speech:None,commands:Default::default(),engine:engine.clone(),
            store:engine.store.clone(),lanes:Default::default(),wire:Default::default(),
            information:None,fiote:None,
        });
        crate::driver::furnish_room::live::install(stage.w(),backend,root.path());
        let lease=crate::geist::attach(&engine,stage.w().poster(),false).unwrap();
        let areas=Areas::of(stage.w());
        install(stage.w());
        let area=Pid::generate();
        let member=Pid::generate();
        for (id,pid,name) in [(1,area,"Room"),(2,member,"Chair")] {
            stage.w().add_item(id,name,Rc::new(|_,_,_|{}));
            crate::areas::placed(stage.w(),id,pid);
            stage.place(id,[100.*id as f32,10.],[80.,80.],Lod::Live);
        }
        let spec=Spec::new(Outline::Square);
        areas.insert(stage.w(),1,0,spec.clone());
        stage.w().areas(1,vec![crate::areas::def(&spec,[80.,80.],None)]);
        stage.attach();
        stage.pump();
        let id=stage.w().area_id(1,0).unwrap();
        let call=source(area.ulid(),member.ulid());
        assert_eq!(read(stage.w(),&call).unwrap()["generation"],"0");
        let active=engine.clone();
        let target=count.clone();
        let route=call.clone();
        let saving=rt.spawn(async move {
            for &name in EVENTS {
                let mut draft=json!({"name":format!("Room {name}"),"runtime":"rule","reads":{},
                    "actions":[{"call":{"owner":"engine","member":"add-quantity","version":1,
                        "subject":target,"args":{"delta":1.0}}}],"budget_ms":10_000});
                trigger(&mut draft,route.clone(),name).unwrap();
                let saved=active.geist(None,serde_json::from_value(
                    json!({"do":"install","draft":draft})).unwrap()).await.unwrap();
                active.geist(None,serde_json::from_value(json!({"do":"change",
                    "binding":saved["binding"],"change":"enable"})).unwrap()).await.unwrap();
            }
        });
        until(&mut stage,|_|saving.is_finished());
        rt.block_on(saving).unwrap();
        let emitter=lease.emitter();
        assert!(emitter.listens(&engine,&call.subject));
        let update=|stage:&mut StageDouble, tick:u64, enter:bool, held:bool, cross:bool| {
            let mut change=AreaChange{tick,held,..Default::default()};
            if enter { change.entered=Box::new([id]); } else { change.left=Box::new([id]); }
            stage.w().shell_event(&if cross {ShellEvent::AreaCrossing{item:2,change}}
                else {ShellEvent::AreaMembership{item:2,change}});
        };
        update(&mut stage,1,true,false,false);
        assert_eq!(read(stage.w(),&call).unwrap()["inside"],true);
        update(&mut stage,2,false,false,false);
        update(&mut stage,3,true,true,true);
        assert_eq!(read(stage.w(),&call).unwrap()["inside"],false);
        assert!(events::latest(stage.w()).is_null());
        update(&mut stage,4,true,false,true);
        let guard=read(stage.w(),&call).unwrap();
        update(&mut stage,4,true,false,true);
        assert_eq!(guard,read(stage.w(),&call).unwrap());
        until(&mut stage,|w|!events::latest(w).is_null());
        let entered=events::latest(stage.w());
        assert_eq!(entered[0]["status"],"committed","{entered}");
        assert_eq!(entered[0]["effects"],1);
        let stale=emitter.capture(call.clone(),guard.clone(),"entered",json!({
            "member":member.ulid(),"inside":true,"tick":"4","generation":guard["generation"]
        })).unwrap();
        update(&mut stage,5,false,false,true);
        assert_ne!(guard["generation"],read(stage.w(),&call).unwrap()["generation"]);
        until(&mut stage,|w|events::latest(w)!=entered);
        let left=events::latest(stage.w());
        assert_eq!(left[0]["status"],"committed","{left}");
        assert_eq!(left[0]["effects"],1);
        let active=engine.clone();
        let delivery=rt.spawn(async move {emitter.deliver(&active,stale).await.unwrap()});
        until(&mut stage,|_|delivery.is_finished());
        let refused=rt.block_on(delivery).unwrap();
        assert!(refused[0]["refused"].is_string(),"{refused}");
        assert_eq!(rt.block_on(store::facts::level(&engine.store.pool,&count)).unwrap(),
            nucleus::DecimalValue::from_integer(2));
        areas.edit(stage.w(),1,|s|s.immune=Arc::from([2]));
        assert!(read(stage.w(),&call).is_err());
        crate::areas::forget(stage.w(),&[2]);
        assert!(read(stage.w(),&call).is_err());
    }
}
