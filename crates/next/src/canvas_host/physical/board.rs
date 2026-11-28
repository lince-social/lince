//! Project only rows the assigned Kanban actually placed. The preview and the
//! camera gesture share the same bounded layout, in calibrated surface space.
use super::*;
use engine::{actions::Action, area_transition::{RecordChanges, TransitionPreview}};
use lince_components::kanban::{COLUMNS, column_rules};
use std::sync::mpsc;

pub(crate) struct Read {
    pub workspace: Pid,
    pub placements: BTreeMap<Pid, String>,
    reply: mpsc::Sender<BTreeMap<String, Board>>,
}

impl Read {
    pub(crate) fn answer(self, w: &mut World, owners: Vec<(String, ItemId)>) {
        let mut boards = BTreeMap::new();
        if crate::workspace::active(w) == Some(self.workspace) {
            for (id, owner) in owners {
                if let Some(board) = snapshot(w, owner) { boards.insert(id, board); }
            }
        }
        let _ = self.reply.send(boards);
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Card {
    item: ItemId,
    key: u64,
    record: u64,
    uid: String,
    head: String,
    quantity: nucleus::DecimalValue,
    head_revision: String,
}

#[derive(Clone)]
struct Armed {
    area: lince_wire::AreaId,
    filter: Option<Arc<lince_wire::RecordSet>>,
}

#[derive(Clone, Default)]
struct Column {
    total: usize,
    cards: Vec<Card>,
    armed: Option<Armed>,
}

impl Column {
    fn area_for(&self, record: u64) -> Option<lince_wire::AreaId> {
        let armed = self.armed.as_ref()?;
        armed.filter.as_ref().is_none_or(|set|set.contains(record)).then_some(armed.area)
    }
}

#[derive(Clone)]
pub(super) struct Board {
    owner: ItemId,
    source: ItemId,
    sub: lince_content::bus::SubId,
    query: Arc<str>,
    columns: [Column; 7],
}

fn armed(w: &World, owner: ItemId, key: u32, index: usize) -> Option<Armed> {
    let area = w.area_id(owner,key)?;
    let rules = w.area_rules(owner,key)?;
    let (_,quantity,concept) = COLUMNS[index];
    let canonical = column_rules(quantity,concept);
    if !rules.enabled || w.area_status.contains_key(&area) || !w.operation_allowed("move a task")
        || rules.entry != canonical.entry || rules.leaving != canonical.leaving {
        return None;
    }
    Some(Armed {area, filter:rules.filter.clone()})
}

fn observed_quantity(value: lince_content::bus::Value) -> Option<nucleus::DecimalValue> {
    use lince_content::bus::Value;
    match value {
        Value::Int(n) => Some(nucleus::DecimalValue::from_integer(i128::from(n))),
        Value::Float(n) if n.is_finite() => nucleus::DecimalValue::parse_inferred(&n.to_string()).ok(),
        _ => None,
    }
}

fn snapshot(w: &World, owner: ItemId) -> Option<Board> {
    use crate::canvas_host::kanban;
    use lince_content::bus::Value;
    if w.cell_source(owner).is_some() {return None}
    let authored = kanban::projected(w,owner);
    let (source,sub) = match &authored {
        Some(board) => (board.source,board.sub),
        None => (owner,lince_components::protein::Areas::sub(w,owner)?),
    };
    let rows = w.store.subs.get(&sub)?;
    if w.cell_source(source).is_some() || rows.owner != Some(source) || rows.closed.is_some()
        || rows.paused || rows.catching_up || rows.reissued {return None}
    let ids = w.ext::<crate::canvas_host::balloon::LocalIds>()?;
    let ids = ids.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut columns: [Column;7] = Default::default();

    // A source row key identifies the particular card that was placed. Its Record
    // can also occur under other row keys or on a completely different board.
    let add = |columns: &mut [Column;7], placement, key, authored_column: Option<usize>| {
        let Some(item) = w.item_of_row(placement,key).and_then(|id|w.items.get(&id)) else {return};
        let Some(record) = item.record else {return};
        if item.owner != Some(placement) || rows.records.get(&key) != Some(&record)
            || w.cell_source(item.id).is_some() || ids.source(record).is_some()
            || w.store.has_overlay(record,crate::fields::HEAD) || w.store.has_overlay(record,crate::fields::QUANTITY) {return}
        let Some(uid) = ids.uid(record).filter(|id|nucleus::valid_uid(id,"r")) else {return};
        let Some(quantity) = observed_quantity(w.store.confirmed(record,crate::fields::QUANTITY)) else {return};
        let index = authored_column.or_else(||COLUMNS.iter().position(|col|
            quantity.exact_numeric_cmp(nucleus::DecimalValue::from_integer(i128::from(col.1))).is_eq()));
        let Some(column) = index.and_then(|i|columns.get_mut(i)) else {return};
        column.total += 1;
        if column.cards.len() == 8 {return}
        let Value::Text(head) = w.store.confirmed(record,crate::fields::HEAD) else {return};
        if head.len()>16_384 {return}
        let Ok(head_revision)=model::revision(&serde_json::json!([uid.as_ref(),head.as_ref()])) else {return};
        column.cards.push(Card {item:item.id,key,record,uid:uid.to_string(),quantity,head_revision,
            head:head.chars().filter(|c|!c.is_control()).take(96).collect()});
    };

    if let Some(board) = authored {
        if board.columns.len()!=columns.len() || rows.query!=board.query {return None}
        for (index,region) in board.columns.into_iter().enumerate() {
            if !region.active || w.cell_source(region.item).is_some() {continue}
            columns[index].armed = armed(w,region.item,0,index);
            for key in region.records {add(&mut columns,region.item,key,Some(index));}
        }
    } else {
        for (index,column) in columns.iter_mut().enumerate() {
            column.armed = armed(w,owner,index as u32+1,index);
        }
        for &key in &rows.keys {add(&mut columns,owner,key,None);}
    }
    Some(Board {owner,source,sub,query:rows.query.clone(),columns})
}

pub(super) type Boards = BTreeMap<(String,String), Board>;

pub(super) fn refresh(adder: &Adder, s: &mut Session, scene: &Scene) {
    s.boards.clear();
    if s.model.blanked || (s.pattern.is_some() && s.outputs.values().all(|o|o.pattern)) || s.released() {return}
    let assigned: BTreeSet<_> = s.bindings.iter()
        .filter(|b| s.model.surface(&b.surface,s.ws).is_ok_and(|surface|s.model.connections.contains_key(&surface.projector)))
        .map(|b|b.placement.as_str()).collect();
    if assigned.is_empty() {return}
    let placements: BTreeMap<_,_> = scene.placements.values()
        .filter(|p|p.workspace == s.workspace && matches!(&p.content,lince_scene::Content::Native{kind} if &**kind=="kanban")
            && !crate::canvas_host::snapshot::protected(scene,p))
        .filter_map(|p| {let id=placement_id(scene,p.pid); assigned.contains(id.as_str()).then_some((p.pid,id))}).collect();
    if placements.is_empty() {return}
    let (reply, rx) = mpsc::channel();
    if !adder.physical_boards(Read {workspace:s.workspace, placements, reply}) {return}
    let Ok(boards) = rx.recv_timeout(Duration::from_secs(1)) else {return};
    let mut budgets = BTreeMap::new();
    for b in &s.bindings {
        let Some(mut board) = boards.get(&b.placement).cloned() else {continue};
        let budget = budgets.entry(&b.surface).or_insert(64usize);
        for column in &mut board.columns {
            column.cards.truncate(*budget);
            *budget -= column.cards.len();
        }
        s.boards.insert((b.surface.clone(),b.placement.clone()),board);
    }
}

type Rect = [f64;4];
fn contains([x,y,w,h]:Rect,p:[f64;2]) -> bool {
    p[0]>=x && p[0]<x+w && p[1]>=y && p[1]<y+h
}
pub(super) fn corners(quad:&model::Quad,[x,y,w,h]:Rect)->Option<[[f64;2];4]> {
    let right=(x+w).min(1.);
    let bottom=(y+h).min(1.);
    let x=x.max(0.);
    let y=y.max(0.);
    if right<=x || bottom<=y{return None}
    Some([quad.map([x,y],false).ok()?,quad.map([right,y],false).ok()?,
          quad.map([right,bottom],false).ok()?,quad.map([x,bottom],false).ok()?])
}
fn column_rect([x,y,w,h]:Rect,index:usize)->Rect {
    let step=w/7.;
    [x+(index as f64+0.025)*step,y+0.02*h,step*0.95,h*0.96]
}
fn card_rect([x,y,w,h]:Rect,index:usize)->Rect {
    [x+0.04*w,y+(0.14+index as f64*0.10)*h,w*0.92,h*0.085]
}

impl Board {
    pub(super) fn project(&self, rect:Rect, quad:&model::Quad, surface:&mut projection::Surface, captions:&mut Vec<String>) {
        let owner=surface.bounds.len()-1;
        for (i,col) in self.columns.iter().enumerate() {
            let region=column_rect(rect,i);
            let Some(points)=corners(quad,region) else {continue};
            let name=format!("{} ({})",COLUMNS[i].0,col.total);
            surface.parts.push(projection::Part {owner, points, card:false, caption:name.clone()});
            let mut titles=Vec::new();
            for (j,card) in col.cards.iter().enumerate() {
                let Some(points)=corners(quad,card_rect(region,j)) else {continue};
                let caption=if card.head.is_empty(){card.uid.clone()}else{card.head.clone()};
                surface.parts.push(projection::Part {owner,points,card:true,caption:format!("{}\nQuantity: {}",caption,card.quantity)});
                titles.push(caption);
            }
            if col.total>titles.len(){titles.push(format!("{} more",col.total-titles.len()));}
            captions.push(format!("{name} · {}",titles.join(" · ")).trim_end_matches(" · ").to_owned());
        }
    }

    pub(super) fn pick(&self,rect:Rect,local:[f64;2])->Option<(usize,&Card)> {
        for (i,column) in self.columns.iter().enumerate() {
            let col=column_rect(rect,i);
            if !contains(col,local) {continue}
            return column.cards.iter().enumerate().find(|(j,_)|contains(card_rect(col,*j),local)).map(|(_,c)|(i,c));
        }
        None
    }
    pub(super) fn column(&self,rect:Rect,local:[f64;2])->Option<usize> {
        (0..7).find(|&i| contains(column_rect(rect,i),local))
    }
}

// The Cell guards ApplyAreaTransition with the exact state its preview observed.
// Take that preview during selection, before the user chooses the destination.
pub(super) struct Selection {
    owner: ItemId,
    source: ItemId,
    sub: lince_content::bus::SubId,
    query: Arc<str>,
    column: usize,
    card: Card,
    record_revision: String,
    choices: Vec<Option<(lince_wire::AreaId,TransitionPreview)>>,
    source_area: lince_wire::AreaId,
}

async fn record_revision(cell:&cell::CellRuntime, card:&Card)->Result<String,String>{
    use store::records::{RecordSelection,read};
    let row=read::<Option<String>>(&cell.store.pool,RecordSelection::Uid(&card.uid),false).await
        .map_err(|e|e.to_string())?.pop().ok_or("The selected task was removed.")?;
    if let Some(organ)=&row.organ_uid {
        let local=store::organs::local(&cell.store.pool).await.map_err(|e|e.to_string())?.ok_or("Local Organ unavailable.")?;
        if *organ!=local.uid{return Err("Choose a task from the local Organ.".into())}
    }
    if !row.quantity.exact_numeric_cmp(card.quantity).is_eq()
        || model::revision(&serde_json::json!([row.uid,row.head]))?!=card.head_revision {
        return Err("The task changed. Refresh the projection and select it again.".into())
    }
    model::revision(&serde_json::json!([row.uid,row.head,row.quantity,row.updated_at]))
}

impl Selection {
    pub(super) fn begin(cell:&cell::CellRuntime,board:&Board,column:usize,card:&Card)->Result<Self,String>{
        let source_area=board.columns[column].area_for(card.record)
            .ok_or("The source column has no active Kanban transition for this task.")?;
        Handle::current().block_on(async {
            let revision=record_revision(cell,card).await?;
            let mut choices=Vec::with_capacity(7);
            for (index,destination) in board.columns.iter().enumerate(){
                let choice=if let Some(area)=destination.area_for(card.record).filter(|_|index!=column){
                    let (_,q,concept)=COLUMNS[index];
                    let changes=RecordChanges{quantity:Some(format!("={q}")),assert:vec![concept.into()],
                        retract:vec![COLUMNS[column].2.into()],..Default::default()};
                    let preview=cell.engine.act(Action::PreviewAreaTransition{target:card.uid.clone(),changes,constraints:Default::default()},None).await
                        .ok().and_then(|r|r.data).and_then(|v|serde_json::from_value::<TransitionPreview>(v).ok());
                    preview.filter(|p|p.target==card.uid).map(|p|(area,p))
                }else{None};
                choices.push(choice);
            }
            if choices.iter().all(Option::is_none){return Err("No active destination column has an approved transition for this task.".into())}
            Ok(Self{owner:board.owner,source:board.source,sub:board.sub,query:board.query.clone(),card:card.clone(),column,record_revision:revision,choices,source_area})
        })
    }

    pub(super) fn apply(mut self,cell:&cell::CellRuntime, board:&Board, destination:usize)->Result<adapter::Outcome,String>{
        if board.owner!=self.owner || board.source!=self.source || board.sub!=self.sub || board.query!=self.query
            || board.columns[self.column].area_for(self.card.record)!=Some(self.source_area)
            || !board.columns[self.column].cards.contains(&self.card){return Err("The board, source column or task changed during selection.".into())}
        let (area,preview)=self.choices.get_mut(destination).and_then(Option::take).ok_or("Release over another approved column of this board.")?;
        if board.columns[destination].area_for(self.card.record)!=Some(area){return Err("The destination column's rules changed during selection.".into())}
        Handle::current().block_on(async {
            if record_revision(cell,&self.card).await?!=self.record_revision {return Err("Task changed during selection.".into())}
            let receipt=nucleus::new_uid("area");
            cell.engine.act(Action::ApplyAreaTransition{request_id:receipt.clone(),preview},None).await.map_err(|e|e.to_string())?;
            Ok(adapter::Outcome::TaskTransitionRequested{record:self.card.uid,column:destination,receipt})
        })
    }
}
