//! Local materialized Kanban cards can be grid placements without a physics
//! body. Admit only the actual Stage grab, using the same live rows and named
//! Areas that placed the card. Ordinary Dynamics and Cell receipts settle it.
use super::*;
use lince_content::{bus::{SubId, Value as Scalar}, reactive::RtExt, world::World};
use lince_stage::stage::{KanbanGesture as CardGesture, KanbanPoint as CardPoint};
use lince_wire::{AreaId, AreaRules, AreaSpec, ItemId};
use std::{cell::RefCell, rc::Rc, sync::atomic::{AtomicBool, Ordering}, time::Instant};

type Mail = tokio::sync::mpsc::Sender<topology::Job>;
struct Service(Mail);
pub(in crate::canvas_host) fn install(w: &mut World, tx: Mail) { w.set_ext(Rc::new(Service(tx))); }

#[derive(Clone)]
struct LocalColumn { board: Pid, pid: Pid, alive: Arc<AtomicBool> }

#[derive(Default)]
struct Gates {
    columns: RefCell<BTreeMap<ItemId, LocalColumn>>,
    pickup: RefCell<Option<(u64, CardPoint, BoardState)>>,
}

#[derive(Clone, PartialEq)]
struct BoardState {
    board: ItemId,
    sub: SubId,
    query: Arc<str>,
    revisions: BTreeMap<SubId, u64>,
    uid: Arc<str>,
    quantity: Scalar,
    columns: BTreeMap<ItemId, (Pid, AreaId, AreaRules)>,
}

fn board_state(w: &World, ws: u8, board: Pid, p: &CardPoint) -> Option<BoardState> {
    let workspace = crate::workspace::pid_of_stage(w, ws)?;
    if crate::workspace::active(w) != Some(workspace) || crate::practice::source(w, workspace).is_some()
        || !w.operation_allowed("move a task") || w.item_of_row(p.owner, p.key) != Some(p.item)
        || w.cell_source(p.item).is_some() { return None; }
    let card = w.items.get(&p.item)?;
    if card.owner != Some(p.owner) || card.record != Some(p.record) { return None; }
    let item = live::board_item(w, board)?;
    let board_view = projected(w, item)?;
    if w.cell_source(item).is_some() || w.cell_source(board_view.source).is_some()
        || !board_view.columns.iter().any(|c| c.item == p.owner && c.active && c.records.contains(&p.key)) { return None; }
    let rows = w.store.subs.get(&board_view.sub)?;
    if rows.records.get(&p.key) != Some(&p.record) { return None; }
    let ids = w.ext::<super::super::balloon::LocalIds>()?;
    let ids = ids.0.lock().ok()?;
    if ids.source(p.record).is_some() { return None; }
    let uid = ids.uid(p.record)?.clone();
    if !nucleus::valid_uid(&uid, "r") { return None; }
    let gates = w.ext::<Gates>()?;
    let registered = gates.columns.borrow();
    let mut revisions = BTreeMap::from([(board_view.sub, rows.rev)]);
    let mut columns = BTreeMap::new();
    for c in board_view.columns {
        let Some(scope) = registered.get(&c.item).filter(|s| s.board == board && s.alive.load(Ordering::Acquire)) else { continue };
        if !c.active || w.cell_source(c.item).is_some() { continue; }
        let mut ready = true;
        for (&id, sub) in &w.store.subs {
            if sub.owner != Some(c.item) { continue; }
            ready &= sub.closed.is_none() && !sub.reissued && !sub.paused && !sub.catching_up;
            revisions.insert(id, sub.rev);
        }
        let Some(area) = w.area_id(c.item, 0) else { continue };
        let Some(rules) = w.area_rules(c.item, 0) else { continue };
        if ready && rules.enabled && !w.area_status.contains_key(&area)
            && rules.filter.as_ref().is_none_or(|f| f.contains(p.record)) {
            columns.insert(c.item, (scope.pid, area, rules.clone()));
        }
    }
    let quantity = w.store.confirmed(p.record, crate::fields::QUANTITY);
    if !matches!(quantity, Scalar::Int(_) | Scalar::Float(_)) { return None; }
    Some(BoardState { board:item, sub:board_view.sub, query:board_view.query, revisions, uid, quantity, columns })
}

type Boundary = (AreaId, AreaSpec, AreaRules);
fn boundary(w: &World, state: &BoardState, p: &CardPoint) -> Option<(ItemId, Boundary)> {
    let mut found = None;
    for area in &p.areas {
        let rt = lince_dynamics::areas::AreaRt::new(area.id, area.spec.clone());
        if !rt.in_shape(p.centre, false) { continue; }
        let Some(rule) = w.area_rules(area.owner, area.key) else { continue };
        if !rule.enabled || (rule.entry.is_none() && rule.leaving.is_none()) { continue; }
        let (_, id, rules) = state.columns.get(&area.owner)?;
        if found.is_some() || area.key != 0 || *id != area.id || rule != rules { return None; }
        found = Some((area.owner, (*id, area.spec.clone(), rules.clone())));
    }
    found
}

pub(super) fn attach(w: &mut World, item: ItemId, board: Pid, pid: Pid, ws: u8) {
    let Some(adder) = w.ext::<crate::store::Placing>().and_then(|p| p.adder.clone()) else { return };
    let gates = w.ext::<Gates>().unwrap_or_else(|| {
        let gates = Rc::new(Gates::default()); w.set_ext(gates.clone()); gates
    });
    let alive = Arc::new(AtomicBool::new(true));
    gates.columns.borrow_mut().insert(item, LocalColumn { board, pid, alive: alive.clone() });
    let poster = w.poster();
    let observing = alive.clone();
    let observer: lince_stage::stage::KanbanObserver = Arc::new(move |event| {
        let observing = observing.clone();
        poster.post(move |w| {
            if observing.load(Ordering::Acquire) && event.point.owner == item {
                gesture(w, ws, board, event);
            }
        });
    });
    adder.desktop(Box::new(move |stage| stage.watch_kanban_column(item, board, Some(observer))));
    w.on_cleanup(move |w| {
        alive.store(false, Ordering::Release);
        if !gates.columns.borrow().get(&item).is_some_and(|s| Arc::ptr_eq(&s.alive, &alive)) { return; }
        gates.columns.borrow_mut().remove(&item);
        gates.pickup.borrow_mut().take();
        if let Some(owner) = live::board_item(w, board) { w.cancel_planar_drop(owner); }
        adder.desktop(Box::new(move |stage| stage.watch_kanban_column(item, board, None)));
    });
}

fn gesture(w: &mut World, ws: u8, board: Pid, event: CardGesture) {
    let Some(gates) = w.ext::<Gates>() else { return };
    let previous = gates.pickup.borrow_mut().take();
    if Instant::now() >= event.deadline || !event.alive.load(Ordering::Acquire)
        || w.store.has_overlay(event.point.record, crate::fields::QUANTITY) { return; }
    let Some(state) = board_state(w, ws, board, &event.point) else { return };
    let Some((column, bound)) = boundary(w, &state, &event.point) else { return };
    if !event.released {
        w.cancel_planar_drop(state.board);
        if column == event.point.owner {
            *gates.pickup.borrow_mut() = Some((event.press, event.point, state));
        }
        return;
    }
    let Some((press, pickup, before)) = previous else { return };
    if press != event.press || state != before || column == pickup.owner || pickup.item != event.point.item
        || pickup.row != event.point.row || pickup.key != event.point.key || pickup.record != event.point.record { return; }
    let Some((source, start)) = boundary(w, &before, &pickup) else { return };
    if source != pickup.owner || (start.2.leaving.is_none() && bound.2.entry.is_none()) { return; }
    let Some(workspace) = crate::workspace::pid_of_stage(w, ws) else { return };
    let Some(service) = w.ext::<Service>() else { return };
    let source_pid = state.columns[&source].0;
    let destination_pid = state.columns[&column].0;
    let drop = lince_wire::dynamics::PlanarDrop { press, row: pickup.row, record: pickup.record,
        from: pickup.centre, to: event.point.centre, source: start, destination: bound };
    let poster = w.poster();
    let ticket = Request { workspace, board, source:source_pid, destination:destination_pid, uid:state.uid.clone(),
        quantity:state.quantity.clone(), reply:Box::new(move |allowed| {
            if !allowed { return; }
            poster.post(move |w| {
                let valid = move |w: &World| Instant::now() < event.deadline && event.alive.load(Ordering::Acquire)
                    && board_state(w, ws, board, &pickup).as_ref() == Some(&before);
                if valid(w) { w.submit_planar_drop(ws.into(), state.board, drop, valid); }
            });
        }) };
    let _ = service.0.try_send(topology::Job::Planar(ticket));
}

pub(crate) struct Request {
    workspace: Pid, board: Pid, source: Pid, destination: Pid, uid: Arc<str>, quantity: Scalar,
    reply: Box<dyn FnOnce(bool) + Send>,
}

pub(in crate::canvas_host) fn handle(host: &mut Host, req: Request) {
    let allowed = (|| {
        let (view, _, scene) = host.read().ok()?;
        if view.active != Some(req.workspace) || crate::trash::trashed_at(&scene, req.workspace).is_some()
            || scene.settings.contains_key(&(req.workspace, crate::practice::KEY.into())) { return None; }
        let board = scene.placements.get(&req.board)?;
        if board.workspace != req.workspace || snapshot::protected(&scene, board)
            || !matches!(&board.content, Content::Native { kind } if kind.as_ref() == "kanban") { return None; }
        for pid in [req.source, req.destination] {
            let n = super::super::saved(&scene, pid)?;
            if n.placement.workspace != req.workspace || snapshot::protected(&scene, &n.placement)
                || !matches!(&n.placement.content, Content::Area) || owner(&scene, pid) != Some(req.board)
                || spatial_region(&n.placement, &n.settings) || remote::boundary(&n) != (false,false) { return None; }
        }
        Handle::current().block_on(async {
            let row = store::records::read::<Option<String>>(&host.cell.store.pool,
                store::records::RecordSelection::Uid(&req.uid), false).await.ok()?.pop()?;
            if let Some(organ) = row.organ_uid && organ != store::organs::local(&host.cell.store.pool).await.ok()??.uid { return None; }
            let quantity = match req.quantity {
                Scalar::Int(i) => nucleus::DecimalValue::from_integer(i128::from(i)),
                Scalar::Float(f) if f.is_finite() => nucleus::DecimalValue::parse_inferred(&f.to_string()).ok()?,
                _ => return None,
            };
            row.quantity.exact_numeric_cmp(quantity).is_eq().then_some(())
        })
    })().is_some();
    (req.reply)(allowed);
}
