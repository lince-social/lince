//! Column placements own their cards. The board's live Protein provides row
//! order; a column's active Area filter supplies membership at its own pose.
use super::*;
use lince_components::card;
use lince_content::{bus::SubId,place::{SpawnMode,SpawnRow},reactive::{RtExt,Signal},style::{LayoutStyle,Sizing},vocab::ItemId,world::World};
use lince_controls::look;
use std::{cell::RefCell,rc::{Rc,Weak}};

type Records=BTreeSet<u64>;
#[derive(Clone,PartialEq)]
struct Column {
    id:String,
    records:Option<Arc<Records>>,
    placed:bool,
}
#[derive(Clone,Default,PartialEq)]
pub(super) struct Members{
    source:bool,
    at_source:bool,
    targets:Option<Vec<String>>,
    pub(super) placements:BTreeMap<usize,ItemId>,
    columns:BTreeMap<usize,Column>,
}
/// Each version has its own subscription ID. Late replies from a replaced
/// source query or removed filter cannot become this column's membership.
#[derive(Default)]
struct ColumnFeed(Option<(Arc<str>,SubId)>);

impl ColumnFeed {
    fn records(&mut self,w:&mut World,item:ItemId,query:Option<Arc<str>>)->Option<Arc<Records>> {
        if self.0.as_ref().map(|(text,_)|text)!=query.as_ref() {
            if let Some((_,id))=self.0.take(){w.unsubscribe(id);}
            if let Some(text)=query {
                let id=w.own_sub();
                w.untrack(|w|w.hold_query(item,id,text.clone(),crate::bus::everything()));
                self.0=Some((text,id));
            }
        }
        let (query,sub)=self.0.as_ref()?;
        let keys=w.sub_keys(*sub);
        let feed=w.store.subs.get(sub)?;
        if feed.rev==0 || feed.query!=*query || feed.owner!=Some(item) || feed.closed.is_some()
            || feed.paused || feed.catching_up || feed.reissued {return None}
        Some(Arc::new(keys.iter().filter_map(|k|feed.records.get(k).copied()).collect()))
    }
}

pub(super) struct Live{
    pub(super) feed:Signal<Option<(ItemId,SubId)>>,
    pub(super) members:Signal<Members>,
    /// What `members` is made from. Its writers (the regions' registrations, the source's switch,
    /// each column's membership) run as effects of the same turn, whose writes are deferred: a
    /// copy read from the signal and written back would drop the others' changes (a column then
    /// never knew its Records, so a card stayed at the source). They change this, then write it.
    master:RefCell<Members>,
    /// The board's Protein, as its item saves it (the source Area's Protein of the old board).
    query:RefCell<Option<Signal<Arc<str>>>>,
}
#[derive(Default)]
struct Boards(RefCell<BTreeMap<Pid,Weak<Live>>>);
fn live(w:&mut World,owner:Pid)->Rc<Live>{
    let boards=w.ext::<Boards>().unwrap_or_else(||{let all=Rc::new(Boards::default());w.set_ext(all.clone());all});
    if let Some(shared)=boards.0.borrow().get(&owner).and_then(Weak::upgrade){return shared;}
    let root=w.rt.root();let state=w.within(root,|w|Rc::new(Live{feed:w.signal(None),members:w.signal(Members::default()),master:RefCell::default(),query:RefCell::new(None)}));
    boards.0.borrow_mut().retain(|_,old|old.strong_count()!=0);boards.0.borrow_mut().insert(owner,Rc::downgrade(&state));state
}
/// Changes the board's membership with `f` and publishes it whole.
fn edit_members(w:&mut World,live:&Live,f:impl FnOnce(&mut Members)){
    let now={let mut m=live.master.borrow_mut();f(&mut m);m.clone()};
    w.set(live.members,now);
}
pub(super) fn board_item(w:&World, pid:Pid)->Option<ItemId>{
    let boards=w.ext::<Boards>()?;
    let board=boards.0.borrow().get(&pid)?.upgrade()?;
    w.peek(board.feed).flatten().map(|(item,_)|item)
}
pub(super) fn source_rows(w:&mut World,owner:ItemId,sub:SubId)->Vec<(u64,u64)> {
    let keys=w.sub_keys(sub);
    let Some(rows)=w.store.subs.get(&sub) else{return vec![]};
    if rows.owner!=Some(owner) || rows.closed.is_some() || rows.paused || rows.catching_up || rows.reissued {
        return vec![]
    }
    keys.into_iter().filter_map(|key|Some((key,*rows.records.get(&key)?))).collect()
}

pub(super) fn selected(m:&Members,record:u64)->Option<usize>{
    if !m.source{return None;}
    if m.at_source{return Some(0)}
    // A column whose membership has not arrived yet holds back only the Records no other column
    // claims: a card goes to its column as soon as that column knows it, without waiting for the
    // slowest one.
    let mut chosen:Option<(usize,&str)>=None;
    let mut waiting=false;
    for (&slot,col) in &m.columns {
        if m.targets.as_ref().is_some_and(|ids|!ids.contains(&col.id)){continue}
        let Some(records)=col.records.as_ref() else{waiting=true;continue};
        if records.contains(&record) && chosen.is_none_or(|(_,id)|col.id.as_str()<id) {
            chosen=Some((slot,col.id.as_str()));
        }
    }
    match chosen{Some((slot,_))=>Some(slot),None if waiting=>None,None=>Some(0)}
}
fn saved<'a>(n:&'a NewItem,key:&str)->Option<&'a Value>{n.settings.iter().find(|(k,_)|k.as_ref()==key).map(|(_,v)|v)}
pub(crate) fn declare(w:&mut World,item:ItemId,n:&NewItem)->bool{
    if matches!(&n.placement.content,Content::Native{kind} if kind.as_ref()==HEADER_KIND){
        // A header Sand of its own: its column's header, fed by its board.
        let (Some(Value::Pid(owner)),Some(Value::Int(slot)))=(saved(n,OWNER),saved(n,HEADER_SLOT))else{return false};
        let Ok(slot)=usize::try_from(*slot)else{return false};
        let shared=live(w,*owner);
        w.add_item(item,&n.placement.summary.title,super::headers::single(shared,slot));
        return true;
    }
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
    *shared.query.borrow_mut()=Some(q);
    w.within(scope,|w|{
        w.set(bind.feed,Some((item,sub)));
        let bind=bind.clone();w.on_cleanup(move|w|if w.peek(bind.feed)==Some(Some((item,sub))){w.set(bind.feed,None);});
        w.effect(move|w|{let q=w.get(q);w.untrack(|w|w.hold_query(item,sub,q,crate::bus::everything()));});
    });
    // The board's item is its first column's header when the others are items of their own, as
    // the old board's owner Sand was; otherwise the strip of all seven.
    w.add_item(item,&n.placement.summary.title,super::headers::builder(shared.clone(),saved(n,HEADER_ITEMS)==Some(&Value::Bool(true))));
    crate::saving::watch(w,item,n.placement.pid,&n.settings,Rc::new(move|w,_|vec![(QUERY.into(),Value::Text(w.peek(q).unwrap_or_default()))]));
    true
}

/// As the old board showed its Areas: the source Area only in edit mode, and a column's name,
/// effects and summary only in edit mode — out of it, the column is its outline and its tint.
fn in_edit_mode(w:&mut World,item:ItemId,slot:usize,entry:&lince_tools_workspace::areas::Entry){
    let Some(full)=w.items.get(&item).and_then(|p|p.builder.clone())else{return};
    let (edit,spec)=(crate::areas::install(w).edit,entry.spec);
    w.set_builder(item,Rc::new(move|w,i,root|{
        let full=full.clone();
        w.effect(move|w|{
            let editing=w.get(edit);
            let full=full.clone();
            w.untrack(move|w|{
                w.hit_dirty.insert(i);
                if editing{return full(w,i,root);}
                if let Some(it)=w.items.get_mut(&i){
                    it.body=if slot==0{lince_content::world::BodyHit::None}else{lince_content::world::BodyHit::Band(lince_tools_workspace::areas::view::BAND)};
                }
                if slot==0{return;}
                let frame=w.node(root,lince_content::rows::NodeKind::Box,LayoutStyle::default().w(Sizing::Fill(1.)).h(Sizing::Fill(1.)),lince_content::style::Visual::NONE);
                // Out of edit mode the old column was its fill alone: its outline, at half the
                // Area's opacity in its own colour, did not show against it.
                w.effect(move|w|{
                    let spec=w.get(spec);let size=w.item_size(i);
                    let (fill,radius)=lince_tools_workspace::areas::view::background(&spec,size);
                    w.untrack(|w|w.set_visual(frame,lince_content::style::Visual{fill,radius,..lince_content::style::Visual::NONE}));
                });
            });
        });
    }));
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
    let screen_pinned = n.placement.pin.is_some();
    in_edit_mode(w,item,slot,&entry);
    if screen_pinned && let Some(builder)=w.items.get(&item).and_then(|p|p.builder.clone()){
        w.set_builder(item,Rc::new(move|w,i,root|{
            builder(w,i,root);
            look::paragraph(w,root,look::SMALL,look::MUTED,"Screen-pinned regions cannot place Kanban cards.");
        }));
    }
    let scope=w.kept_scope(item);let id=r.id.clone();let cfg=region::config(&r).unwrap_or_default();
    let remote_filter=remote::boundary(n).0;
    if slot>0 && !screen_pinned && remote::boundary(n)==(false,false) && !n.settings.iter().any(|(k,_)|k.as_ref()==crate::practice::KEY) {
        w.within(scope, |w| super::gesture::attach(w,item,*owner,n.placement.pid,ws));
    }
    w.within(scope,|w|{
        let s=shared.clone();
        edit_members(w,&s,|m|{m.placements.insert(slot,item);});
        if slot==0{
            let targets=cfg["protein"]["spawn_targets"].as_array().filter(|ids|!ids.is_empty()).map(|ids|ids.iter().filter_map(Json::as_str).map(str::to_owned).collect::<Vec<_>>());
            let at_source=cfg["protein"]["placement"]=="Source";
            let enabled=cfg["protein"]["enabled"]!=false;
            w.effect(move|w|{let active=w.with(entry.spec,|s|s.enabled)&&enabled;edit_members(w,&s,|m|{m.source=active;m.at_source=at_source;m.targets=targets.clone();});});
        }else{
            let rules=serde_json::from_value::<Vec<nucleus::property_rule::PropertyRule>>(cfg["rules"].clone()).unwrap_or_default();
            let all=cfg["match_all"]==true;
            let filter_enabled=cfg.get("filter").is_none_or(|f|f["enabled"]!=false);
            let mut feed=ColumnFeed::default();
            w.effect(move|w|{
                let spec=w.get(entry.spec);
                let active=spec.enabled && !remote_filter && filter_enabled;
                let uses_rules=active && spec.filter.trim().is_empty() && !rules.is_empty();
                let query=if uses_rules {
                    w.get(s.feed).and_then(|(_,sub)|{
                        let _=w.sub_keys(sub);
                        let source=&w.store.subs.get(&sub)?.query;
                        Some(crate::adapter::kanban::spec(source,all,&rules).into())
                    })
                }else{
                    (active && !spec.filter.trim().is_empty()).then(||spec.filter.clone())
                };
                let waiting=uses_rules || query.is_some();
                let records=feed.records(w,item,query).or_else(||(!waiting).then(||Arc::new(Records::new())));
                edit_members(w,&s,|m|{
                    if spec.enabled && !remote_filter {
                        m.columns.insert(slot,Column{id:id.clone(),records,placed:!screen_pinned});
                    }else{m.columns.remove(&slot);}
                });
            });
        }
        let s=shared.clone();w.on_cleanup(move|w|{if s.master.borrow().placements.get(&slot)!=Some(&item){return;}edit_members(w,&s,|m|{m.placements.remove(&slot);if slot==0{m.source=false;}else{m.columns.remove(&slot);}});});
        let width=cfg["protein"]["width"].as_f64().unwrap_or(320.).clamp(80.,8000.) as f32;
        region::arrange_cards(w, item, width, layout, slot != 0 && !spatial, spatial && !screen_pinned,
            r.layout.is_some() || saved(n,crate::containers::RULES_KEY).is_some());
        // The old Kanban's cards were Record Castle rows: the Record card and its actions.
        let views=Rc::new(card::ViewStore::new(w));let builder=lince_components::protein::record_card_builder(views);
        let mut prior=BTreeMap::new();let head=w.schema.id("head");let shared=shared.clone();
        let listener=shared.clone();
        w.on_shell(Rc::new(move|w,event|{
            if let lince_content::world::ShellEvent::AreaCrossing{item:card,change}=event
                && !spatial && !change.held && !change.entered.is_empty() && !change.left.is_empty()
                && w.items.get(card).is_some_and(|p|p.owner==Some(item))
                && let Some(Some((board,_)))=w.peek(listener.feed){w.report_operation(board,"move a task");}
        }));
        w.effect(move|w|{
            let feed=w.get(shared.feed);let m=w.get(shared.members);let mut now=BTreeMap::new();let mut spawned=Vec::new();let mut moved=Vec::new();
            if !screen_pinned && m.source && let Some((source,sub))=feed{
                for (key,record) in source_rows(w,source,sub){
                    if selected(&m,record)!=Some(slot){continue;}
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

/// The board whose Live `pick` chooses.
fn find_board(w:&World,pick:impl Fn(&World,&Live)->bool)->Option<Rc<Live>>{
    let boards=w.ext::<Boards>()?;
    let found=boards.0.borrow().values().filter_map(Weak::upgrade).find(|b|pick(w,b));
    found
}

/// The old Area panel's "Protein" section of a Kanban's source Area (the board's Protein): its
/// 18 px heading, "Configure Protein" (the Protein Castle on the board's query, whose run the
/// board saves) and its status. False when `area` is not a board's source Area.
pub(crate) fn source_section(w:&mut World,parent:lince_content::rows::NodeIdx,area:ItemId)->bool{
    let Some(board)=find_board(w,|w,b|w.peek(b.members).is_some_and(|m|m.placements.get(&0)==Some(&area)))else{return false};
    let col=look::column(w,parent,look::CASTLE_GAP);
    look::label(w,col,18.,look::INK,"Protein");
    let b=board.clone();
    look::button(w,col,lince_tools_records::rules::CONFIGURE_PROTEIN,move|w|{
        let Some(Some((host,_)))=w.peek(b.feed)else{return};
        let (name,root)=(w.rt.event_name(lince_tools_records::protein::EDIT_QUERY),w.rt.root());
        w.emit(root,name,Rc::new(host));
    });
    let status=w.bound_label(col,LayoutStyle::default().w(Sizing::Fill(1.)),look::text(14.,look::INK),move|w|{
        let running=w.get(board.members).source;
        let Some((host,sub))=w.get(board.feed)else{return Arc::from("Stopped")};
        if !running{return Arc::from("Stopped");}
        let keys=w.sub_keys(sub);
        match w.store.subs.get(&sub){
            Some(s) if s.owner==Some(host)&&s.closed.is_some()=>Arc::from(format!("Closed: {}",s.closed.as_deref().unwrap_or_default())),
            Some(s) if s.owner==Some(host)&&s.rev>0&&!s.catching_up=>Arc::from(format!("Live · {} records · 1 / {}",keys.len(),keys.len().div_ceil(200).max(1))),
            _=>Arc::from("Loading…"),
        }
    });
    w.semantics(status,lince_content::rows::Semantics{role:lince_content::rows::Role::Label,name:Some("Protein status".into()),..Default::default()});
    true
}

/// Board `board` takes `query`, run in its Protein Castle, as its Protein: saved with its item.
/// False when `board` is not a board.
pub(crate) fn set_query(w:&mut World,board:ItemId,query:&Arc<str>)->bool{
    let Some(live)=find_board(w,|w,b|w.peek(b.feed).flatten().is_some_and(|(item,_)|item==board))else{return false};
    let Some(q)=*live.query.borrow()else{return false};
    if w.peek(q).as_deref()!=Some(&**query){w.set(q,query.clone());}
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
        let active=members.source&&members.columns.get(&slot).is_some_and(|c|c.placed);
        columns.push(ProjectedColumn{item,active,records:Vec::new()});
    }
    for key in &rows.keys{
        let record=rows.records.get(key).copied().unwrap_or(*key);
        if let Some(slot)=selected(&members,record).and_then(|slot|slot.checked_sub(1)){columns[slot].records.push(*key);}
    }
    Some(ProjectedBoard{source,sub,query:rows.query.clone(),columns})
}
