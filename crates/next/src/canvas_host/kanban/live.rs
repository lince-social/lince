//! Column placements own their cards. The board's live Protein provides row
//! order; a column's active Area filter supplies membership at its own pose.
use super::*;
use lince_components::{card,kanban::COLUMNS};
use lince_content::{bus::{SubId,Value as CellValue},place::{SpawnMode,SpawnRow},reactive::{RtExt,Signal},style::{LayoutStyle,Sizing},vocab::ItemId,world::World};
use lince_controls::look;
use std::{cell::RefCell,rc::{Rc,Weak}};

type Records=BTreeSet<u64>;
#[derive(Clone,Default,PartialEq)]
struct Members{
    source:bool,
    targets:Option<Vec<String>>,
    placements:BTreeMap<usize,ItemId>,
    columns:BTreeMap<usize,(String,Option<Arc<Records>>)>,
}
struct Live{
    feed:Signal<Option<(ItemId,SubId)>>,
    members:Signal<Members>,
}
#[derive(Default)]
struct Boards(RefCell<BTreeMap<Pid,Weak<Live>>>);
fn live(w:&mut World,owner:Pid)->Rc<Live>{
    let boards=w.ext::<Boards>().unwrap_or_else(||{let all=Rc::new(Boards::default());w.set_ext(all.clone());all});
    if let Some(shared)=boards.0.borrow().get(&owner).and_then(Weak::upgrade){return shared;}
    let root=w.rt.root();let state=w.within(root,|w|Rc::new(Live{feed:w.signal(None),members:w.signal(Members::default())}));
    boards.0.borrow_mut().retain(|_,old|old.strong_count()!=0);boards.0.borrow_mut().insert(owner,Rc::downgrade(&state));state
}
pub(super) fn board_item(w:&World, pid:Pid)->Option<ItemId>{
    let boards=w.ext::<Boards>()?;
    let board=boards.0.borrow().get(&pid)?.upgrade()?;
    w.peek(board.feed).flatten().map(|(item,_)|item)
}
fn selected(m:&Members,record:u64)->Option<usize>{
    if !m.source{return None;}
    let matches=|records:&Option<Arc<Records>>|records.as_ref().is_none_or(|rows|rows.contains(&record));
    match &m.targets{
        Some(ids)=>ids.iter().find_map(|id|m.columns.iter().find(|(_, (target,rows))|target==id&&matches(rows)).map(|(slot,_)|*slot)),
        None=>m.columns.iter().find(|(_,(_,rows))|matches(rows)).map(|(slot,_)|*slot),
    }
}
fn saved<'a>(n:&'a NewItem,key:&str)->Option<&'a Value>{n.settings.iter().find(|(k,_)|k.as_ref()==key).map(|(_,v)|v)}
pub(crate) fn declare(w:&mut World,item:ItemId,n:&NewItem)->bool{
    if !matches!(&n.placement.content,Content::Native{kind} if kind.as_ref()=="kanban"){return false;}
    if let Some(host)=remote::board_source(n){return remote::declare(w,item,n,host);}
    if saved(n,MATERIALIZED)!=Some(&Value::Bool(true)){
        // Existing local boards retain their original inline regions. A Canvas
        // edit or copy materializes the authored blueprint in one journal batch.
        if saved(n,"kanban.authored")!=Some(&Value::Bool(true)) && saved(n,STATE).is_none(){return false;}
        let Some(placing)=w.ext::<crate::store::Placing>()else{return false;};
        let def=crate::tool_settings::kanban_def(&n.settings,w.own_sub());
        let regions=match saved(n,STATE){
            Some(Value::Text(raw))=>read(raw,n.placement.pid).ok().map(|b|b.areas.iter().enumerate().filter_map(|(key,r)|{
                let size=r.geometry.size.map(|n|n as f32);let(a,settings,name)=region::decode(r,Pid::NIL).ok()?;
                if r.spatial.elevation!=0.||r.spatial.rotation!=[0.,0.,0.,1.]||r.layout.is_some(){return None;}
                let mut def=crate::areas::def(&crate::areas::from_saved(&name,size,Some(&a),&settings),size,None);def.key=key as u32;
                def.rect=[(n.placement.natural[0]-size[0])*0.5+r.geometry.position[0] as f32,(n.placement.natural[1]-size[1])*0.5+r.geometry.position[1] as f32,size[0],size[1]];Some(def)
            }).collect::<Vec<_>>()).unwrap_or_default(),
            _=>vec![],
        };
        let (build,bind)=lince_components::kanban::blueprint_parts(def,placing.tools.kanbans.clone(),Some(regions.into()));
        w.add_bound_item(item,&n.placement.summary.title,build,bind);
        let tools=placing.tools.clone();crate::saving::watch(w,item,n.placement.pid,&n.settings,Rc::new(move|w,item|tools.settings(w,item).map_or_else(Vec::new,|k|crate::tool_settings::settings_of(&k,crate::store::EDITOR_SOURCE))));
        return true;
    }
    let shared=live(w,n.placement.pid);
    let scope=w.kept_scope(item);let start=match saved(n,QUERY){Some(Value::Text(t))=>t.clone(),_=>crate::tool_settings::kanban_query()};
    let q=w.within(scope,|w|w.signal(start));let sub=w.own_sub();let bind=shared.clone();
    w.within(scope,|w|{
        w.set(bind.feed,Some((item,sub)));
        let bind=bind.clone();w.on_cleanup(move|w|if w.peek(bind.feed)==Some(Some((item,sub))){w.set(bind.feed,None);});
        w.effect(move|w|{let q=w.get(q);w.untrack(|w|w.hold_query(item,sub,q,crate::bus::everything()));});
    });
    w.add_item(item,&n.placement.summary.title,Rc::new(move|w,_,root|{
        look::label(w,root,look::BODY,look::INK,"Kanban");
        let current=w.peek(q).unwrap_or_default();
        let query=look::input(w,root,LayoutStyle::default().w(Sizing::Fill(1.)),"Board Protein",&current,65536);
        look::button(w,root,"Apply board Protein",move|w|{let text=w.field_text(query).unwrap_or("").trim().to_owned();if !text.is_empty()&&text.len()<=65536{w.set(q,text.into());}});
        for (index,(name,qty,concept)) in COLUMNS.into_iter().enumerate(){
            let state=shared.clone();
            look::status(w,root,name,move|w|{let members=w.get(state.members);let count=w.sub_keys(sub).into_iter().filter(|k|selected(&members,w.sub_record(sub,*k).unwrap_or(*k))==Some(index+1)).count();count.to_string().into()});
            look::button(w,root,&format!("Add a task to {name}"),move|w|{
                let mut fields=Vec::new();
                if let Some(q)=w.schema.id("quantity"){fields.push((q,CellValue::Int(qty)));}
                if let Some(c)=w.schema.id("concept"){fields.push((c,CellValue::Text(concept.into())));}w.create_record(fields);
            });
        }
    }));
    crate::saving::watch(w,item,n.placement.pid,&n.settings,Rc::new(move|w,_|vec![(QUERY.into(),Value::Text(w.peek(q).unwrap_or_default()))]));
    true
}

pub(crate) fn declare_region(w:&mut World,item:ItemId,n:&NewItem,ws:u8)->bool{
    let (Some(Value::Pid(owner)),Some(Value::Int(slot)),Some(Value::Text(raw)))=(saved(n,OWNER),saved(n,SLOT),saved(n,SOURCE))else{return false};
    let Ok(r)=serde_json::from_str::<Region>(raw)else{return false};let Ok(slot)=usize::try_from(*slot)else{return false};
    let shared=live(w,*owner);
    let layout = region::declare_layout(w, item, n, &r);
    crate::areas::declare(w,item,n,ws);
    let Some(entry)=crate::areas::install(w).entry(item)else{return true;};
    if remote::area(w,item,n,*owner,slot,&r,&entry){return true;}
    let spatial=super::spatial_region(&n.placement,&n.settings);
    if spatial && let Some(builder)=w.items.get(&item).and_then(|p|p.builder.clone()){
        w.set_builder(item,Rc::new(move|w,i,root|{builder(w,i,root);look::paragraph(w,root,look::SMALL,look::MUTED,"This spatial Kanban region retains its pose. Card placement and Record crossings require a coplanar region.");}));
    }
    let scope=w.kept_scope(item);let id=r.id.clone();let cfg=region::config(&r).unwrap_or_default();
    let remote_filter=remote::boundary(n).0;
    if slot>0 && !spatial && remote::boundary(n)==(false,false) && !n.settings.iter().any(|(k,_)|k.as_ref()==crate::practice::KEY) {
        w.within(scope, |w| super::gesture::attach(w,item,*owner,n.placement.pid,ws));
    }
    let filter_sub=w.own_sub();
    w.within(scope,|w|{
        let s=shared.clone();
        let mut registered=w.peek(s.members).unwrap_or_default();registered.placements.insert(slot,item);w.set(s.members,registered);
        if slot==0{
            let targets=cfg["protein"]["spawn_targets"].as_array().filter(|ids|!ids.is_empty()).map(|ids|ids.iter().filter_map(Json::as_str).map(str::to_owned).collect::<Vec<_>>());
            let enabled=cfg["protein"]["enabled"]!=false;
            w.effect(move|w|{let active=w.with(entry.spec,|s|s.enabled)&&enabled&&!spatial;let mut m=w.peek(s.members).unwrap_or_default();m.source=active;m.targets=targets.clone();w.set(s.members,m);});
        }else{
            w.effect(move|w|{
                let spec=w.get(entry.spec);
                if !remote_filter && !spec.filter.is_empty(){let query=spec.filter.clone();w.untrack(|w|w.hold_query(item,filter_sub,query,crate::bus::everything()));}
                let rows=(!spec.filter.is_empty()).then(||Arc::new(w.sub_keys(filter_sub).iter().map(|k|w.sub_record(filter_sub,*k).unwrap_or(*k)).collect::<Records>()));
                let mut m=w.peek(s.members).unwrap_or_default();if spec.enabled&&!spatial&&!remote_filter{m.columns.insert(slot,(id.clone(),rows));}else{m.columns.remove(&slot);}w.set(s.members,m);
            });
        }
        let s=shared.clone();w.on_cleanup(move|w|{let mut m=w.peek(s.members).unwrap_or_default();if m.placements.get(&slot)!=Some(&item){return;}m.placements.remove(&slot);if slot==0{m.source=false;}else{m.columns.remove(&slot);}w.set(s.members,m);});
        let width=cfg["protein"]["width"].as_f64().unwrap_or(320.).clamp(80.,8000.) as f32;
        region::arrange_cards(w, item, width, layout, slot != 0 && !spatial,
            r.layout.is_some() || saved(n,crate::containers::RULES_KEY).is_some());
        let views=Rc::new(card::ViewStore::new(w));let builder=card::record_card(views);
        let mut prior=BTreeMap::new();let head=w.schema.id("head");let shared=shared.clone();
        let listener=shared.clone();
        w.on_shell(Rc::new(move|w,event|{
            if let lince_content::world::ShellEvent::AreaCrossing{item:card,change}=event
                && !change.held && !change.entered.is_empty() && !change.left.is_empty()
                && w.items.get(card).is_some_and(|p|p.owner==Some(item))
                && let Some(Some((board,_)))=w.peek(listener.feed){w.report_operation(board,"move a task");}
        }));
        w.effect(move|w|{
            let feed=w.get(shared.feed);let m=w.get(shared.members);let mut now=BTreeMap::new();let mut spawned=Vec::new();let mut moved=Vec::new();
            if !spatial && m.source && let Some((_,sub))=feed{
                for key in w.sub_keys(sub){
                    let record=w.sub_record(sub,key).unwrap_or(key);
                    if selected(&m,record).unwrap_or(0)!=slot{continue;}
                    let order=now.len() as u32;now.insert(key,order);
                    if let Some(old)=prior.get(&key){if *old!=order{moved.push((key,order,[u32::MAX;2]));}}
                    else{spawned.push(SpawnRow{key,record,order,group:[u32::MAX;2],size:[width,220.],title:head.map_or_else(||"Task".into(),|h|w.store.peek(record,h).display()),colour:w.theme().colour(look::PANEL)});}
                }
            }
            w.despawn(item,prior.keys().filter(|k|!now.contains_key(*k)).copied().collect());w.reorder(item,moved);
            w.spawn(item,spawned,SpawnMode::AtSource,builder.clone());prior=now;
        });
    });
    true
}

pub(crate) struct ProjectedColumn {
    pub item:ItemId,
    pub active:bool,
    /// Source row keys of this column's current members, in source order.
    pub records:Vec<u64>,
}
pub(crate) struct ProjectedBoard {
    pub source:ItemId,
    pub sub:SubId,
    pub query:Arc<str>,
    pub columns:Vec<ProjectedColumn>,
}
pub(crate) fn projected(w:&World,board:ItemId)->Option<ProjectedBoard>{
    let boards=w.ext::<Boards>()?;
    let live=boards.0.borrow().values().filter_map(Weak::upgrade)
        .find(|board_state|w.peek(board_state.feed).flatten().is_some_and(|(item,_)|item==board))?;
    let (source,sub)=w.peek(live.feed).flatten()?;
    let members=w.peek(live.members)?;
    let rows=w.store.subs.get(&sub)?;
    if rows.owner!=Some(source)||rows.closed.is_some()||rows.paused||rows.catching_up||rows.reissued{return None;}
    let mut columns=Vec::with_capacity(7);
    for slot in 1..8{
        let item=*members.placements.get(&slot)?;
        let active=members.source&&members.columns.contains_key(&slot);
        columns.push(ProjectedColumn{item,active,records:Vec::new()});
    }
    for key in &rows.keys{
        let record=rows.records.get(key).copied().unwrap_or(*key);
        if let Some(slot)=selected(&members,record){columns[slot-1].records.push(*key);}
    }
    Some(ProjectedBoard{source,sub,query:rows.query.clone(),columns})
}
