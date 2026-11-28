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
    uid: String,
    head: String,
    revision: String,
}

#[derive(Clone, Default)]
struct Column {
    total: usize,
    cards: Vec<Card>,
    armed: Option<lince_wire::AreaId>,
}

#[derive(Clone)]
pub(super) struct Board {
    owner: ItemId,
    sub: lince_content::bus::SubId,
    query: Arc<str>,
    columns: [Column; 7],
}

fn snapshot(w: &World, owner: ItemId) -> Option<Board> {
    use lince_content::bus::Value;
    if w.cell_source(owner).is_some() { return None; }
    let placed = w.placed.get(&owner)?;
    let sub = lince_components::protein::Areas::sub(w,owner)?;
    let rows = w.store.subs.get(&sub)?;
    if rows.owner != Some(owner) || rows.closed.is_some() || rows.paused || rows.catching_up || rows.reissued { return None; }
    let ids = w.ext::<crate::canvas_host::balloon::LocalIds>()?;
    let ids = ids.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut columns: [Column; 7] = std::array::from_fn(|index| {
        let key = index as u32 + 1;
        let (_, quantity, concept) = COLUMNS[index];
        let armed = w.area_id(owner,key).filter(|id| !w.area_status.contains_key(id)
            && w.area_rules(owner,key) == Some(&column_rules(quantity,concept))
            && w.operation_allowed("move a task"));
        Column { armed, ..Default::default() }
    });
    for key in &rows.keys {
        let Some(item) = placed.items.get(key).and_then(|id| w.items.get(id)) else { continue };
        let Some(record) = item.record else { continue };
        if item.owner != Some(owner) || rows.records.get(key) != Some(&record)
            || w.cell_source(item.id).is_some() || ids.source(record).is_some()
            || w.store.has_overlay(record,crate::fields::HEAD) || w.store.has_overlay(record,crate::fields::QUANTITY) {continue}
        let Some(uid) = ids.uid(record).filter(|id|nucleus::valid_uid(id,"r")) else {continue};
        let value=w.store.confirmed(record,crate::fields::QUANTITY);
        let Some(index)=COLUMNS.iter().position(|col|match &value {
            Value::Int(n)=>col.1==*n,
            Value::Float(n)=>col.1 as f64==*n,
            _=>false,
        }) else {continue};
        let quantity=COLUMNS[index].1;
        let column = &mut columns[index];
        column.total += 1;
        if column.cards.len() == 8 {continue}
        let Value::Text(head) = w.store.confirmed(record,crate::fields::HEAD) else {continue};
        if head.len()>16_384 {continue}
        let Ok(revision)=model::revision(&serde_json::json!([uid.as_ref(),head.as_ref(),quantity])) else {continue};
        column.cards.push(Card {
            uid: uid.to_string(), head: head.chars().filter(|c|!c.is_control()).take(96).collect(), revision,
        });
    }
    Some(Board { owner, sub, query: rows.query.clone(), columns })
}

pub(super) type Boards = BTreeMap<(String,String), Board>;

pub(super) fn refresh(adder: &Adder, s: &mut Session, scene: &Scene) {
    s.boards.clear();
    if s.model.blanked || s.pattern.is_some() || s.released() {return}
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
    Some([quad.map([x,y],false).ok()?,quad.map([x+w,y],false).ok()?,
          quad.map([x+w,y+h],false).ok()?,quad.map([x,y+h],false).ok()?])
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
                surface.parts.push(projection::Part {owner,points,card:true,caption:caption.clone()});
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
    sub: lince_content::bus::SubId,
    query: Arc<str>,
    column: usize,
    card: Card,
    record_revision: String,
    choices: Vec<Option<(lince_wire::AreaId,TransitionPreview)>>,
    source_area: lince_wire::AreaId,
}

async fn record_revision(cell:&cell::CellRuntime, card:&Card, column:usize)->Result<String,String>{
    use store::records::{RecordSelection,read};
    let row=read::<Option<String>>(&cell.store.pool,RecordSelection::Uid(&card.uid),false).await
        .map_err(|e|e.to_string())?.pop().ok_or("The selected task was removed.")?;
    if let Some(organ)=&row.organ_uid {
        let local=store::organs::local(&cell.store.pool).await.map_err(|e|e.to_string())?.ok_or("Local Organ unavailable.")?;
        if *organ!=local.uid{return Err("Choose a task from the local Organ.".into())}
    }
    let q=COLUMNS[column].1;
    if !row.quantity.exact_numeric_cmp(nucleus::DecimalValue::from_integer(i128::from(q))).is_eq()
        || model::revision(&serde_json::json!([row.uid,row.head,q]))?!=card.revision {
        return Err("The task changed. Refresh the projection and select it again.".into())
    }
    model::revision(&serde_json::json!([row.uid,row.head,row.quantity,row.updated_at]))
}

impl Selection {
    pub(super) fn begin(cell:&cell::CellRuntime,board:&Board,column:usize,card:&Card)->Result<Self,String>{
        let source_area=board.columns[column].armed.ok_or("Enable the source column’s rules before moving a task.")?;
        Handle::current().block_on(async {
            let revision=record_revision(cell,card,column).await?;
            let mut choices=Vec::with_capacity(7);
            for (index,destination) in board.columns.iter().enumerate(){
                let choice=if let Some(area)=destination.armed.filter(|_|index!=column){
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
            Ok(Self{owner:board.owner,sub:board.sub,query:board.query.clone(),card:card.clone(),column,record_revision:revision,choices,source_area})
        })
    }

    pub(super) fn apply(mut self,cell:&cell::CellRuntime, board:&Board, destination:usize)->Result<adapter::Outcome,String>{
        if board.owner!=self.owner || board.sub!=self.sub || board.query!=self.query
            || board.columns[self.column].armed!=Some(self.source_area)
            || !board.columns[self.column].cards.contains(&self.card){return Err("The board, source column or task changed during selection.".into())}
        let (area,preview)=self.choices.get_mut(destination).and_then(Option::take).ok_or("Release over another approved column of this board.")?;
        if board.columns[destination].armed!=Some(area){return Err("The destination column's rules changed during selection.".into())}
        Handle::current().block_on(async {
            if record_revision(cell,&self.card,self.column).await?!=self.record_revision {return Err("Task changed during selection.".into())}
            let receipt=nucleus::new_uid("area");
            cell.engine.act(Action::ApplyAreaTransition{request_id:receipt.clone(),preview},None).await.map_err(|e|e.to_string())?;
            Ok(adapter::Outcome::TaskTransitionRequested{record:self.card.uid,column:destination,receipt})
        })
    }
}
