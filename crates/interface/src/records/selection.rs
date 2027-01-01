use super::{Installed, save_area_setting, text};
use crate::adapter::selection::{Changed, Link, Preset, Request};
use lince_components::protein::Areas;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::store::ReceiptState;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::text::keys::keysym;
use lince_content::vocab::{ItemId, Pose, Visible, layer};
use lince_content::world::{Builder, DeclareAt, ShellEvent, World};
use lince_controls::look;
use lince_records::kit;
use lince_scene::{Text, Value};
use lince_wire::{
    event::RecordInput,
    screen::{ScreenPin, command},
};
use lince_workspace::{
    RecordDelete,
    model::{Model, Op},
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, PoisonError};

mod panel;

const HIDDEN: &str = "area.hidden-records";
const STASH: &str = "area.assertion-stash";
type Exclusions = BTreeMap<ItemId, BTreeSet<u64>>;

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
struct Stash {
    entries: Vec<Preset>,
    active: usize,
}

impl Stash {
    fn current(&self) -> Option<Preset> {
        self.entries.get(self.active).cloned()
    }

    fn cycle(&mut self, previous: bool) {
        if self.entries.is_empty() {
            return;
        }
        let n = self.entries.len();
        self.active = if previous {
            (self.active + n - 1) % n
        } else {
            (self.active + 1) % n
        };
    }
}

#[derive(Clone)]
enum Step {
    Write(String),
    Visibility(Exclusions),
}

enum Pending {
    Write(Request),
    Replay(bool),
}

#[derive(Default)]
struct History {
    pending: VecDeque<Pending>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    busy: bool,
}

#[derive(Clone, Copy)]
enum Direction {
    New,
    Undo,
    Redo,
}

impl History {
    fn remember(&mut self, step: Step, direction: Direction) {
        if matches!(direction, Direction::New) {
            self.redo.clear();
        }
        let stack = if matches!(direction, Direction::Undo) {
            &mut self.redo
        } else {
            &mut self.undo
        };
        stack.push(step);
        if stack.len() > 50 {
            stack.remove(0);
        }
    }
}

#[derive(Default)]
struct State {
    selected: RefCell<Vec<ItemId>>,
    history: RefCell<HashMap<u8, History>>,
    stashes: RefCell<HashMap<u8, Stash>>,
    areas: RefCell<BTreeMap<ItemId, u8>>,
    panel: RefCell<Option<(ItemId, bool)>>,
    capture: RefCell<Option<(u8, Vec<u64>)>>,
    amount: RefCell<Option<lince_content::reactive::Signal<Arc<str>>>>,
}

fn targets(w: &World, items: &[ItemId]) -> Vec<u64> {
    let installed = w.ext::<Installed>();
    items
        .iter()
        .filter_map(|item| {
            let i = w.items.get(item)?;
            i.record.or_else(|| {
                let app = installed.as_ref()?;
                app.records
                    .views()
                    .def(*item)
                    .map(|view| view.record)
                    .or_else(|| app.saved.borrow().get(item).map(|&(record, _)| record))
            })
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn owner_workspace(w: &World, area: ItemId) -> u8 {
    w.ext::<lince_workspace::areas::Areas>()
        .and_then(|a| a.entry(area))
        .map_or(w.location.workspace, |e| e.workspace)
}

fn state(w: &World) -> Rc<State> {
    w.ext::<State>().expect("installed Record selection")
}

fn remember(w: &World, ws: u8, step: Step, direction: Direction) {
    state(w)
        .history
        .borrow_mut()
        .entry(ws)
        .or_default()
        .remember(step, direction);
}

fn visibility(w: &mut World, ws: u8, next: Exclusions, direction: Direction) {
    let mut before = Exclusions::new();
    let Some(installed) = w.ext::<Installed>() else {
        return;
    };
    for (area, set) in next {
        let Some(signal) = Areas::hidden(w, area) else {
            continue;
        };
        let Some(old) = w.peek(signal) else { continue };
        if *old == set {
            continue;
        }
        let saved = {
            let ids = installed
                .uids
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let uids = set
                .iter()
                .filter_map(|key| ids.uid(*key).map(|uid| uid.as_ref()))
                .collect::<Vec<_>>();
            serde_json::to_string(&uids).unwrap()
        };
        before.insert(area, (*old).clone());
        w.set(signal, Arc::new(set));
        save_area_setting(w, area, HIDDEN, Text::from(saved.as_str()));
    }
    if !before.is_empty() {
        remember(w, ws, Step::Visibility(before), direction);
    }
}

fn hide(w: &mut World, items: &[ItemId]) {
    let mut changed = Exclusions::new();
    for item in items {
        let Some(row) = w.items.get(item) else {
            continue;
        };
        let (Some(owner), Some(record)) = (row.owner, row.record) else {
            continue;
        };
        let Some(hidden) = Areas::hidden(w, owner) else {
            continue;
        };
        changed
            .entry(owner)
            .or_insert_with(|| w.peek(hidden).map(|s| (*s).clone()).unwrap_or_default())
            .insert(record);
    }
    visibility(w, w.location.workspace, changed, Direction::New);
}

pub(super) fn forget(w: &World, items: &[ItemId]) {
    let Some(st) = w.ext::<State>() else { return };
    let mut areas = st.areas.borrow_mut();
    for item in items {
        areas.remove(item);
    }
}

pub(super) fn restore(w: &mut World, area: ItemId, settings: &[(Text, Value)]) {
    let Some(st) = w.ext::<State>() else { return };
    let Some(hidden) = Areas::hidden(w, area) else {
        return;
    };
    let ws = owner_workspace(w, area);
    st.areas.borrow_mut().insert(area, ws);
    if let Some(saved) = text(settings, HIDDEN)
        && let Ok(uids) = serde_json::from_str::<Vec<String>>(saved)
        && let Some(i) = w.ext::<Installed>()
    {
        let mut ids = i.uids.lock().unwrap_or_else(PoisonError::into_inner);
        let hidden_ids = uids.iter().map(|uid| ids.id(uid)).collect();
        drop(ids);
        w.set(hidden, Arc::new(hidden_ids));
    }
    if let Some(saved) = text(settings, STASH)
        && let Ok(stash) = serde_json::from_str::<Stash>(saved)
        && stash.entries.len() <= 40
        && stash.active < stash.entries.len()
    {
        st.stashes.borrow_mut().entry(ws).or_insert(stash);
    }
}

fn save_stash(w: &mut World, stash: Stash) {
    let st = state(w);
    let ws = w.location.workspace;
    let raw = serde_json::to_string(&stash).unwrap();
    st.stashes.borrow_mut().insert(ws, stash);
    for (&area, &owner) in st.areas.borrow().iter() {
        if owner == ws && Areas::def(w, area).is_some() {
            save_area_setting(w, area, STASH, Text::from(raw.as_str()));
        }
    }
}

fn stash(w: &World) -> Stash {
    state(w)
        .stashes
        .borrow()
        .get(&w.location.workspace)
        .cloned()
        .unwrap_or_default()
}

fn resume(w: &mut World, ws: u8) {
    let st = state(w);
    loop {
        let next = {
            let mut histories = st.history.borrow_mut();
            let h = histories.entry(ws).or_default();
            if h.busy || h.pending.is_empty() {
                return;
            }
            if w.location.workspace != ws {
                h.pending.clear();
                w.notices
                    .push("Cancelled queued Record edits after switching workspaces.".into());
                return;
            }
            h.pending.pop_front()
        };
        match next {
            Some(Pending::Write(request)) => send(w, request, Direction::New),
            Some(Pending::Replay(redo)) => replay(w, redo),
            None => return,
        }
    }
}

fn send(w: &mut World, request: Request, direction: Direction) {
    let ws = w.location.workspace;
    let st = state(w);
    {
        let mut histories = st.history.borrow_mut();
        let h = histories.entry(ws).or_default();
        if h.busy {
            h.pending.push_back(Pending::Write(request));
            return;
        }
        h.busy = true;
    }
    let replay = match &request {
        Request::Replay(previous) => Some(previous.clone()),
        _ => None,
    };
    let id = w.action(None, &request.encode());
    w.on_receipt(id, move |w, result| {
        st.history.borrow_mut().entry(ws).or_default().busy = false;
        let changed = complete(w, ws, direction, replay, id, result);
        if !changed {
            let mut histories = st.history.borrow_mut();
            let h = histories.entry(ws).or_default();
            if matches!(h.pending.front(), Some(Pending::Replay(_))) {
                h.pending.pop_front();
            }
        }
        resume(w, ws);
    });
}

fn complete(
    w: &mut World,
    ws: u8,
    direction: Direction,
    replay: Option<String>,
    id: lince_content::bus::MutationId,
    result: Result<(), Arc<str>>,
) -> bool {
    let st = state(w);
    if let Err(why) = result {
        if let Some(previous) = replay {
            let mut histories = st.history.borrow_mut();
            let h = histories.entry(ws).or_default();
            if matches!(direction, Direction::Undo) {
                h.undo.push(Step::Write(previous));
            } else {
                h.redo.push(Step::Write(previous));
            }
        }
        w.notices.push(why);
        return false;
    }
    let Some(ReceiptState::Accepted {
        reply: Some(reply), ..
    }) = w.receipt(id)
    else {
        return false;
    };
    let Some(changed) = reply.get::<Changed>() else {
        return false;
    };
    if let Some(ref links) = changed.links {
        if ws == w.location.workspace {
            panel::cut(w, links.clone());
        }
        return false;
    }
    if !changed.deleted.is_empty() {
        super::drawer::deleted(w, &changed.deleted);
    }
    if let Some(ticket) = &changed.ticket {
        remember(w, ws, Step::Write(ticket.clone()), direction);
    }
    if let Some(error) = &changed.error {
        w.notices.push(
            format!(
                "{} changed, {} skipped. {error}",
                changed.count, changed.failed
            )
            .into(),
        );
    } else if changed.count == 0 {
        w.notices.push("The selection already matches.".into());
    } else if !changed.deleted.is_empty() {
        w.notices
            .push(format!("Deleted {}.", panel::count(changed.deleted.len(), "Record")).into());
    } else {
        let action = match direction {
            Direction::New => "Applied",
            Direction::Undo => "Undid",
            Direction::Redo => "Redid",
        };
        let noun = if changed.count == 1 {
            "change"
        } else {
            "changes"
        };
        w.notices
            .push(format!("{action} {} Record {noun}.", changed.count).into());
    }
    changed.ticket.is_some()
}

fn replay(w: &mut World, redo: bool) {
    let ws = w.location.workspace;
    let st = state(w);
    let step = {
        let mut histories = st.history.borrow_mut();
        let h = histories.entry(ws).or_default();
        if h.busy {
            h.pending.push_back(Pending::Replay(redo));
            return;
        }
        if redo { h.redo.pop() } else { h.undo.pop() }
    };
    let direction = if redo {
        Direction::Redo
    } else {
        Direction::Undo
    };
    match step {
        Some(Step::Write(ticket)) => send(w, Request::Replay(ticket), direction),
        Some(Step::Visibility(set)) => visibility(w, ws, set, direction),
        None => w.notices.push(
            if redo {
                "No Record edit to redo."
            } else {
                "No Record edit to undo."
            }
            .into(),
        ),
    }
}

fn apply(w: &mut World, records: Vec<u64>, target: Option<u64>, remove: bool) {
    if records.is_empty() {
        w.notices.push("Select one or more Records first.".into());
        return;
    }
    let Some(preset) = stash(w).current() else {
        panel::presets(w, records);
        return;
    };
    send(
        w,
        Request::Apply {
            records,
            preset,
            target,
            remove,
        },
        Direction::New,
    );
}

fn command(w: &mut World, cmd: u32) {
    let records = targets(w, &state(w).selected.borrow());
    match cmd {
        command::RECORD_UNDO | command::RECORD_REDO => replay(w, cmd == command::RECORD_REDO),
        command::RECORD_STASH => panel::presets(w, records),
        command::RECORD_NEXT | command::RECORD_PREVIOUS => {
            let mut choices = stash(w);
            choices.cycle(cmd == command::RECORD_PREVIOUS);
            if let Some(entry) = choices.current() {
                save_stash(w, choices);
                w.notices
                    .push(format!("Active assertion  {}", panel::label(&entry)).into());
            } else {
                panel::presets(w, records);
            }
        }
        command::RECORD_APPLY | command::RECORD_RETRACT => {
            apply(w, records, None, cmd == command::RECORD_RETRACT)
        }
        command::RECORD_QUANTITY => panel::amount(w, records),
        command::RECORD_NEGATIVE | command::RECORD_ZERO | command::RECORD_POSITIVE => {
            let value = match cmd {
                command::RECORD_NEGATIVE => "-1",
                command::RECORD_ZERO => "0",
                _ => "1",
            };
            if records.is_empty() {
                w.notices.push("Select one or more Records first.".into());
                return;
            }
            send(w, Request::Quantity(records, value.into()), Direction::New);
        }
        _ => {}
    }
}

fn input(w: &mut World, event: &RecordInput) {
    let st = state(w);
    match event {
        RecordInput::Quantity {
            items,
            value,
            commit,
        } => {
            if *commit {
                let Some((ws, records)) = st.capture.borrow_mut().take() else {
                    return;
                };
                panel::dismiss(w, false);
                if ws == w.location.workspace && records == targets(w, items) && !records.is_empty()
                {
                    send(
                        w,
                        Request::Quantity(records, value.trim_end_matches('.').into()),
                        Direction::New,
                    );
                }
            } else {
                let mut capture = st.capture.borrow_mut();
                let (_, records) =
                    capture.get_or_insert_with(|| (w.location.workspace, targets(w, items)));
                if records.is_empty() {
                    return;
                }
                let count = records.len();
                drop(capture);
                panel::preview(w, count, value);
            }
        }
        RecordInput::Cancel => {
            st.capture.borrow_mut().take();
            panel::dismiss(w, false);
        }
        RecordInput::Link { items, target } => {
            let destination = target.and_then(|item| w.items.get(&item)?.record);
            if target.is_some() && destination.is_none() {
                return;
            }
            apply(w, targets(w, items), destination, false);
        }
        RecordInput::Cut { pairs } => {
            let pairs = pairs
                .iter()
                .filter_map(|(a, b)| Some((w.items.get(a)?.record?, w.items.get(b)?.record?)))
                .collect::<Vec<_>>();
            if !pairs.is_empty() {
                send(
                    w,
                    Request::Cross {
                        pairs,
                        cut_single: true,
                    },
                    Direction::New,
                );
            }
        }
    }
}

pub(super) fn install(w: &mut World) {
    if w.ext::<State>().is_some() {
        return;
    }
    w.set_ext(Rc::new(State::default()));
    w.set_ext(Rc::new(RecordDelete(Rc::new(|w, items, model| {
        let records = targets(w, items);
        if records.is_empty() {
            return false;
        }
        panel::delete(w, items.to_vec(), records, model.clone());
        true
    }))));
    w.on_shell(Rc::new(|w, ev| match ev {
        ShellEvent::Selection { items, .. }
            if !matches!(*state(w).panel.borrow(), Some((_, true))) =>
        {
            *state(w).selected.borrow_mut() = items.clone()
        }
        ShellEvent::RecordInput(ev) => input(w, ev),
        ShellEvent::WorkspaceActive { .. } | ShellEvent::Mode { .. } => {
            state(w).capture.borrow_mut().take();
            panel::dismiss(w, true);
        }
        _ => {}
    }));
    for cmd in command::RECORD_QUANTITY..=command::RECORD_REDO {
        w.on_command(cmd, Rc::new(move |w, _, _| command(w, cmd)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::harness::{StageDouble, headless_content};

    #[test]
    fn record_selection_uses_distinct_records_and_preserves_selection_between_commands() {
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(c, block, [1600., 900.]);
        install(d.w());
        for (item, record) in [(1, 91), (2, 92), (3, 91)] {
            d.w().add_item(item, "Node", Rc::new(|_, _, _| {}));
            d.w().items.get_mut(&item).unwrap().record = Some(record);
        }
        let items = vec![1, 2, 3];
        d.w().shell_event(&ShellEvent::Selection {
            items: items.clone(),
            windows: vec![],
            workspace: Some(0),
        });
        input(
            d.w(),
            &RecordInput::Quantity {
                items: items.clone(),
                value: String::new(),
                commit: false,
            },
        );
        input(
            d.w(),
            &RecordInput::Quantity {
                items: items.clone(),
                value: "-186.5".to_owned(),
                commit: false,
            },
        );
        assert!(d.w().store.out.is_empty());
        input(
            d.w(),
            &RecordInput::Quantity {
                items: items.clone(),
                value: "-186.5".to_owned(),
                commit: true,
            },
        );
        assert_eq!(*state(d.w()).selected.borrow(), items);
        let changes = d
            .w()
            .store
            .out
            .iter()
            .filter_map(|entry| match entry {
                lince_content::bus::Request::Action { action, .. } => Request::parse(action),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            matches!(&changes[..],[Request::Quantity(records,value)] if records==&[91,92] && value=="-186.5")
        );
    }

    #[test]
    fn record_selection_immediate_undo_waits_for_the_right_receipt() {
        use lince_content::bus::{Body, Envelope, Receipt, Reply, Request as BusRequest};
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(c, block, [1600., 900.]);
        let w = d.w();
        install(w);
        let finish = |w: &mut World, ticket: Option<&str>| {
            let BusRequest::Action { id, .. } = w.store.out.last().unwrap() else {
                unreachable!()
            };
            let changed = Changed {
                ticket: ticket.map(str::to_owned),
                count: usize::from(ticket.is_some()),
                ..Default::default()
            };
            w.apply_envelope(&Envelope {
                stamp: 1,
                body: Body::Receipt(Receipt::Done {
                    id: *id,
                    result: Ok(Some(Reply::new(changed))),
                }),
            });
        };
        send(w, Request::Quantity(vec![1], "2".into()), Direction::New);
        send(w, Request::Quantity(vec![2], "3".into()), Direction::New);
        replay(w, false);
        assert_eq!(w.store.out.len(), 1);
        finish(w, Some("first"));
        assert_eq!(w.store.out.len(), 2);
        finish(w, Some("second"));
        assert_eq!(w.store.out.len(), 3);
        let BusRequest::Action { action, .. } = w.store.out.last().unwrap() else {
            unreachable!()
        };
        assert!(matches!(Request::parse(action),Some(Request::Replay(id)) if id=="second"));
        finish(w, Some("redo"));
        send(w, Request::Quantity(vec![1], "2".into()), Direction::New);
        replay(w, false);
        finish(w, None);
        assert_eq!(w.store.out.len(), 4);
    }

    #[test]
    fn record_selection_remove_from_view_is_local_and_reversible() {
        use crate::adapter::rows::Interner;
        use lince_content::rows::Role;
        use lince_content::vocab::Lod;
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(c, block, [1600., 900.]);
        let ids = Arc::new(std::sync::Mutex::new(Interner::default()));
        let record = ids.lock().unwrap().id("r_a");
        let _records = super::super::install(d.w(), ids);
        let _components = lince_components::Components::install(d.w());
        for area in [10, 11] {
            let relation = super::super::relation_area();
            let sub = d.w().own_sub();
            assert!(super::super::declare_drawn_protein(
                d.w(),
                area,
                &relation,
                0,
                sub
            ));
        }
        d.w().add_item(90, "Node", Rc::new(|_, _, _| {}));
        let node = d.w().items.get_mut(&90).unwrap();
        node.owner = Some(10);
        node.record = Some(record);
        let scope = d.w().rt.root();
        let model = Rc::new(Model::new(d.w(), scope));
        let delete = d.w().ext::<RecordDelete>().unwrap();
        assert!((delete.0)(d.w(), &[90], &model));
        let (popup, modal) = state(d.w()).panel.borrow().unwrap();
        assert!(modal);
        d.place(popup, [100., 100.], [448., 290.], Lod::Live);
        d.pump();
        d.attach();
        assert!(d.find(Role::Button, "Delete 1 Record…").is_some());
        d.click(Role::Button, "Remove 1 node from this view")
            .unwrap();
        d.pump();
        let area = Areas::hidden(d.w(), 10).unwrap();
        let other = Areas::hidden(d.w(), 11).unwrap();
        assert!(d.w().peek(area).unwrap().contains(&record));
        assert!(d.w().peek(other).unwrap().is_empty());
        replay(d.w(), false);
        assert!(d.w().peek(area).unwrap().is_empty());
        replay(d.w(), true);
        assert!(d.w().peek(area).unwrap().contains(&record));
        assert!(d.w().store.out.iter().all(|r| !matches!(r, lince_content::bus::Request::Action{action,..} if Request::parse(action).is_some())));
    }

    #[test]
    fn record_selection_stash_wraps_and_replay_preserves_redo_until_the_next_change() {
        let mut stash = Stash {
            entries: vec![Preset::default(), Preset::default()],
            active: 0,
        };
        stash.cycle(true);
        assert_eq!(stash.active, 1);
        stash.cycle(false);
        assert_eq!(stash.active, 0);
        let mut history = History::default();
        history.remember(Step::Write("undo".into()), Direction::New);
        history.undo.pop();
        history.remember(Step::Write("redo".into()), Direction::Undo);
        assert_eq!(history.redo.len(), 1);
        history.remember(Step::Write("next".into()), Direction::New);
        assert!(history.redo.is_empty());
    }
}
