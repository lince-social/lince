//! The Showoff's delegated edit (stage 012; the workspace components' `scene::delegation`): the
//! Program's part.
//!
//! "Open the delegation example" starts a new store of `lince_scene::doc::bracket_assembly` in
//! the Program's data directory and delegates its first placement to Fiote, in the local
//! operator's name, for three edits from that revision (`lince_journal::model::delegation`).
//! Fiote's provider is a scripted Actor: each "Ask Fiote to …" hands it a request captured from
//! the document as it is then, and "Deliver Fiote's answer" has it answer its oldest request from
//! the offer it was given, and submits the answer through the desk. Until then the native
//! controls keep working. The native controls submit through the same desk, as the local
//! operator: a move by hand, and undo of the newest edit not undone, whoever made it.
//!
//! The delegations and the done edits are saved beside the store after every change, so "Save and
//! reopen" finds the receipts, both identities and undo again. Requests still waiting are dropped
//! with the process, as the desk drops them.

use std::collections::VecDeque;
use std::path::Path;
use std::time::{Duration, Instant};

use lince_journal::model::delegation::{
    Actor, Ask, Available, Desk, Done, Operation, Refused, Scripted,
};
use lince_journal::model::store::Refusal;
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{self, Coordinate, Decimal};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_workspace::scene::delegation::{self as view, Intent};

/// How far a move by hand takes a placement along X, in millimetres.
const STEP_MM: i128 = 100;
/// How far along X Fiote places its copy, and moves it, in metres.
const COPY_AT: f64 = 0.25;
const MOVE_BY: f64 = 0.1;
/// The delegations' file, in the store's folder.
const DESK: &str = "delegations";
/// The most requests the provider holds.
const MAX_ASKS: usize = 8;

/// What a session keeps of the delegated edit.
#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    desk: Desk,
    delegation: Option<Text>,
    /// Every placement named so far, in the order it was named.
    names: Vec<(SlotId, String)>,
    /// The original placement the delegation does not cover.
    outside: Option<SlotId>,
    /// Fiote's provider is absent.
    absent: bool,
    /// Requests handed to the provider, answered oldest first.
    asks: VecDeque<(Ask, Intent)>,
    /// The last native commit and the last provider answer, metered apart.
    commit_us: Option<u64>,
    provider: Option<Duration>,
}

fn number(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

impl State {
    fn name(&self, slot: SlotId) -> String {
        self.names
            .iter()
            .find(|(s, _)| *s == slot)
            .map(|(_, n)| n.clone())
            .unwrap_or_else(|| "a placement".into())
    }

    /// The placements of the document, in the order they were named.
    fn present(&self) -> Vec<(SlotId, String)> {
        let Some(store) = &self.store else {
            return Vec::new();
        };
        self.names
            .iter()
            .filter(|(slot, _)| store.document().placements.contains_key(slot))
            .cloned()
            .collect()
    }

    /// Names every placement: the delegated one first, then the other original one, then the
    /// copies in the order they were made. A copy removed keeps its name for its receipts.
    fn rename(&mut self) {
        let Some(store) = &self.store else { return };
        let mut order: Vec<SlotId> = Vec::new();
        if let Some(d) = self
            .delegation
            .as_deref()
            .and_then(|id| self.desk.delegation(id))
        {
            order.extend(d.scope.first().copied());
        }
        let created: Vec<SlotId> = self
            .desk
            .history()
            .iter()
            .flat_map(|d| d.created.iter().copied())
            .collect();
        for slot in store.document().placements.keys() {
            if !order.contains(slot) && !created.contains(slot) {
                order.push(*slot);
            }
        }
        for slot in created {
            if !order.contains(&slot) {
                order.push(slot);
            }
        }
        self.outside = order.get(1).copied();
        self.names = order
            .into_iter()
            .enumerate()
            .map(|(i, slot)| (slot, format!("{} {}", view::PLACEMENT, i + 1)))
            .collect();
    }

    fn entry_of(&self, request: &str) -> Option<u64> {
        self.desk
            .history()
            .iter()
            .find(|d| &*d.receipt.request == request)
            .map(|d| d.receipt.seq)
    }

    /// An available operation, in words.
    fn operation(&self, a: &Available) -> String {
        match a {
            Available::PlaceCopy { source } => format!("place a copy of {}", self.name(*source)),
            Available::Move { target } => format!("move {}", self.name(*target)),
            Available::Undo { request } => match self.entry_of(request) {
                Some(entry) => format!("undo entry {entry}"),
                None => "undo an edit".into(),
            },
            Available::Place { asset, parent } => {
                let part = self
                    .store
                    .as_ref()
                    .and_then(|s| s.document().definitions.get(asset))
                    .map_or_else(|| "a part".to_string(), |d| d.name.to_string());
                match parent {
                    Some(frame) => format!("place a new {part} in {}", self.name(*frame)),
                    None => format!("place a new {part}"),
                }
            }
        }
    }

    /// What a done edit did, in words.
    fn what(&self, done: &Done) -> String {
        if let Some(undone) = &done.undoes {
            return match self.entry_of(undone) {
                Some(entry) => format!("undo of entry {entry}"),
                None => "undo of an edit".into(),
            };
        }
        if let Some(slot) = done.created.first() {
            return format!("created {}", self.name(*slot));
        }
        if let Some(slot) = done.changed.first() {
            return format!("moved {}", self.name(*slot));
        }
        "an edit".into()
    }

    /// Why an answer or a request was refused, in words.
    fn why(&self, refused: &Refused) -> String {
        match refused {
            Refused::OutOfScope(slot) => {
                format!("{} is outside the delegation's scope", self.name(*slot))
            }
            Refused::Store(Refusal::Conflict { .. }) => {
                "what it read changed since it asked".into()
            }
            other => other.to_string(),
        }
    }

    /// The request to undo by hand: the newest edit not undone that is not itself an undo, when
    /// its inverse still applies.
    fn last_undo(&self) -> Option<Text> {
        let store = self.store.as_ref()?;
        let request = self
            .desk
            .history()
            .iter()
            .rev()
            .find(|d| d.undoes.is_none() && d.undone_by.is_none())
            .map(|d| d.receipt.request.clone())?;
        let offer = self.desk.inspect(store, None).ok()?;
        offer
            .available
            .contains(&Available::Undo {
                request: request.clone(),
            })
            .then_some(request)
    }

    fn save(&self, dir: &Path) -> Result<(), String> {
        self.desk.save(&dir.join(DESK)).map_err(|e| e.to_string())
    }
}

pub(super) fn view(s: &State) -> view::View {
    let (Some(store), Some(id)) = (&s.store, &s.delegation) else {
        return view::View::default();
    };
    let Some(d) = s.desk.delegation(id) else {
        return view::View::default();
    };
    let doc = store.document();
    let rows = s
        .present()
        .into_iter()
        .map(|(slot, name)| view::Row {
            name: name.into(),
            x: number(doc.placements[&slot].pose.metres()[0]).into(),
            in_scope: d.covers(doc, slot),
        })
        .collect();
    let list = |available: &[Available]| -> String {
        if available.is_empty() {
            return "nothing".into();
        }
        available
            .iter()
            .map(|a| s.operation(a))
            .collect::<Vec<_>>()
            .join(" · ")
    };
    let fiote_sees = match s.desk.inspect(store, Some(id)) {
        Ok(offer) => list(offer.available.as_slice()),
        Err(why) => format!("nothing: {why}"),
    };
    let native_sees = match s.desk.inspect(store, None) {
        Ok(offer) => list(offer.available.as_slice()),
        Err(why) => format!("nothing: {why}"),
    };
    let receipts = s
        .desk
        .history()
        .iter()
        .map(|done| view::Receipt {
            entry: done.receipt.seq,
            actor: match done
                .delegation
                .as_deref()
                .and_then(|id| s.desk.delegation(id))
            {
                Some(d) => format!("{} for {}", d.agent, d.delegator).into(),
                None => view::DELEGATOR.into(),
            },
            what: s.what(done).into(),
            undone: done.undone_by.is_some(),
        })
        .collect();
    let meter = match (s.commit_us, s.provider) {
        (None, None) => None,
        (commit, provider) => {
            let ms = |us: u64| number(us as f64 / 1_000.0);
            Some(
                format!(
                    "Last native commit {} ms · last provider answer {} ms, metered apart",
                    commit.map_or("none".into(), ms),
                    provider.map_or("none".into(), |p| ms(
                        u64::try_from(p.as_micros()).unwrap_or(u64::MAX)
                    )),
                )
                .into(),
            )
        }
    };
    view::View {
        store: Some(view::Store {
            revision: store.revision().short().into(),
            entries: store.seen(),
            grant: view::Grant {
                delegator: d.delegator.clone(),
                agent: d.agent.clone(),
                source: d.source.short().into(),
                scope: d.scope.iter().map(|slot| s.name(*slot).into()).collect(),
                used: d.used,
                budget: d.budget,
                revoked: d.revoked,
            },
            provider: !s.absent,
            rows,
            fiote_sees: fiote_sees.into(),
            native_sees: native_sees.into(),
            waiting: s
                .asks
                .iter()
                .map(|(_, intent)| intent.what().into())
                .collect(),
            receipts,
            can_undo: s.last_undo().is_some(),
            meter,
        }),
    }
}

/// The scripted Actor: it answers from the offer it was given alone.
fn script(intent: Intent, outside: Option<SlotId>, ask: &Ask) -> Result<Operation, Text> {
    let along = |metres: [f64; 3], by: f64| {
        [
            Coordinate::binary(metres[0] + by),
            Coordinate::binary(metres[1]),
            Coordinate::binary(metres[2]),
        ]
    };
    match intent {
        Intent::PlaceCopy => {
            let t = ask.offer.targets.first().ok_or("nothing is in scope")?;
            Ok(Operation::PlaceCopy {
                source: t.slot,
                at: along(t.metres, COPY_AT),
            })
        }
        Intent::MoveCopy => {
            let mine = ask
                .offer
                .receipts
                .iter()
                .rev()
                .flat_map(|d| d.created.iter())
                .find_map(|slot| ask.offer.targets.iter().find(|t| t.slot == *slot));
            let t = mine
                .or_else(|| ask.offer.targets.first())
                .ok_or("nothing is in scope")?;
            Ok(Operation::Move {
                target: t.slot,
                to: along(t.metres, MOVE_BY),
            })
        }
        Intent::MoveOutside => {
            // A target the Actor holds from elsewhere: its offer does not list it.
            let target = outside.ok_or("no other placement")?;
            Ok(Operation::Move {
                target,
                to: along([0.0; 3], MOVE_BY),
            })
        }
    }
}

/// A move of the placement in `slot` one step further along X, from where `doc` has it.
fn step(doc: &doc::Document, slot: SlotId) -> Result<Operation, String> {
    let pose = doc.placements.get(&slot).ok_or(view::NO_EXAMPLE)?.pose;
    let mut metres = pose.coordinates();
    metres[0] = match metres[0].typed.and_then(|d| d.rescale(3)) {
        Some(d) => Coordinate::typed(Decimal {
            mantissa: d.mantissa + STEP_MM,
            scale: 3,
        }),
        None => Coordinate::binary(metres[0].metres + STEP_MM as f64 / 1_000.0),
    };
    Ok(Operation::Move {
        target: slot,
        to: metres,
    })
}

fn open(s: &mut State, dir: &Path) -> Result<String, String> {
    // The store there is closed first: it holds the folder's lock.
    *s = State::default();
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let (example, ids) = doc::bracket_assembly();
    let store = ModelStore::create_dir(dir, example).map_err(|e| e.to_string())?;
    let mut desk = Desk::default();
    let d = desk
        .delegate(
            &store,
            view::DELEGATOR,
            view::AGENT,
            vec![ids.first],
            view::BUDGET,
        )
        .map_err(|e| e.to_string())?;
    s.store = Some(store);
    s.desk = desk;
    s.delegation = Some(d.id);
    s.rename();
    s.save(dir)?;
    Ok(view::READY.into())
}

fn ask(s: &mut State, intent: Intent) -> Result<String, String> {
    let id = s.delegation.clone().ok_or(view::NO_EXAMPLE)?;
    let store = s.store.as_ref().ok_or(view::NO_EXAMPLE)?;
    if s.absent {
        return Ok(view::NO_PROVIDER.into());
    }
    match s.desk.ask(store, &id) {
        Ok(ask) => {
            s.asks.push_back((ask, intent));
            while s.asks.len() > MAX_ASKS {
                s.asks.pop_front();
            }
            Ok(view::asked(intent.what()))
        }
        Err(why) => Ok(view::cannot_ask(&s.why(&why))),
    }
}

fn deliver(s: &mut State, dir: &Path) -> Result<String, String> {
    if s.store.is_none() {
        return Err(view::NO_EXAMPLE.into());
    }
    let Some((ask, intent)) = s.asks.front().cloned() else {
        return Ok(view::NOTHING_WAITING.into());
    };
    if s.absent {
        // The request waits for a provider; nothing else does.
        return Ok(view::NO_PROVIDER.into());
    }
    s.asks.pop_front();
    let outside = s.outside;
    let mut fiote =
        Scripted(move |ask: &Ask| -> Result<Operation, Text> { script(intent, outside, ask) });
    let started = Instant::now();
    let answer = fiote.answer(&ask);
    s.provider = Some(started.elapsed());
    let result = match (answer, s.store.as_mut()) {
        (Ok(operation), Some(store)) => s.desk.answer(store, &ask.request, &operation),
        (Ok(_), None) => return Err(view::NO_EXAMPLE.into()),
        (Err(why), _) => {
            let _ = s.desk.cancel(&ask.request);
            Err(Refused::Provider(why))
        }
    };
    s.rename();
    match result {
        Ok(done) => {
            s.commit_us = Some(done.commit_us);
            s.save(dir)?;
            Ok(view::accepted(&s.what(&done)))
        }
        Err(why) => Ok(view::refused(&s.why(&why))),
    }
}

fn by_hand(s: &mut State, operation: &Operation, dir: &Path) -> Result<Done, String> {
    let store = s.store.as_mut().ok_or(view::NO_EXAMPLE)?;
    let result = s.desk.native(store, operation);
    s.rename();
    match result {
        Ok(done) => {
            s.commit_us = Some(done.commit_us);
            s.save(dir)?;
            Ok(done)
        }
        Err(why) => Err(s.why(&why)),
    }
}

/// The desk keeps a bounded suffix. Check each retained operation against the journal
/// that owns the bracket document, including its request, actor and versioned detail.
fn verify_receipts(store: &ModelStore, history: &[Done]) -> Result<(), String> {
    if history.is_empty() && store.seen() != 0 {
        return Err("The delegated edit history is missing.".into());
    }
    for (offset, done) in history.iter().rev().enumerate() {
        let receipt = &done.receipt;
        let edit = Edit {
            request: receipt.request.clone(),
            actor: receipt.actor,
            ops: done.ops.clone(),
        };
        if store.seen().checked_sub(offset as u64) != Some(receipt.seq)
            || store.receipt(&receipt.request) != Some(receipt)
            || receipt.digest != edit.digest()
            || (offset == 0 && receipt.revision != store.revision())
        {
            return Err(format!(
                "Entry {} does not match its saved edit.",
                receipt.seq
            ));
        }
    }
    Ok(())
}

fn reopen(s: &mut State, dir: &Path) -> Result<String, String> {
    let store = s.store.as_mut().ok_or(view::NO_EXAMPLE)?;
    store.snapshot().map_err(|e| e.to_string())?;
    s.save(dir)?;
    let absent = s.absent;
    // Closed first: the store holds the folder's lock.
    *s = State::default();
    let (store, _) = ModelStore::open_dir(dir).map_err(|e| e.to_string())?;
    let desk = Desk::open(&dir.join(DESK)).map_err(|e| e.to_string())?;
    verify_receipts(&store, desk.history())?;
    let receipts = (1..=store.seen())
        .filter(|seq| store.receipt_at(*seq).is_some())
        .count();
    s.delegation = desk.delegations().last().map(|d| d.id.clone());
    s.desk = desk;
    s.store = Some(store);
    s.absent = absent;
    s.rename();
    Ok(view::reopened(receipts))
}

pub(super) fn run(s: &mut State, action: &view::Action, dir: &Path) -> Result<String, String> {
    match action {
        view::Action::Open => open(s, dir),
        view::Action::Ask(intent) => ask(s, *intent),
        view::Action::Deliver => deliver(s, dir),
        view::Action::Cancel => {
            if s.store.is_none() {
                return Err(view::NO_EXAMPLE.into());
            }
            let Some(request) = s.desk.pending().first().map(|a| a.request.clone()) else {
                return Ok(view::NOTHING_WAITING.into());
            };
            s.desk.cancel(&request).map_err(|e| e.to_string())?;
            Ok(view::CANCELLED.into())
        }
        view::Action::Revoke => {
            let id = s.delegation.clone().ok_or(view::NO_EXAMPLE)?;
            s.desk.revoke(&id).map_err(|e| e.to_string())?;
            s.save(dir)?;
            Ok(view::REVOKED.into())
        }
        view::Action::Provider => {
            if s.store.is_none() {
                return Err(view::NO_EXAMPLE.into());
            }
            s.absent = !s.absent;
            Ok(if s.absent {
                view::DISCONNECTED
            } else {
                view::CONNECTED
            }
            .into())
        }
        view::Action::Move { placement } => {
            let (slot, name) = s
                .present()
                .get(*placement)
                .cloned()
                .ok_or(view::NO_EXAMPLE)?;
            let store = s.store.as_ref().ok_or(view::NO_EXAMPLE)?;
            let operation = step(store.document(), slot)?;
            by_hand(s, &operation, dir)?;
            Ok(view::moved(&name))
        }
        view::Action::Undo => {
            let Some(request) = s.last_undo() else {
                return Ok(view::NOTHING_TO_UNDO.into());
            };
            let what = s
                .desk
                .history()
                .iter()
                .find(|d| d.receipt.request == request)
                .map(|d| s.what(d))
                .unwrap_or_else(|| "an edit".into());
            by_hand(s, &Operation::Undo { request }, dir)?;
            Ok(view::undid(&what))
        }
        view::Action::Reopen => reopen(s, dir),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::pid::Pid;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lince-012-{name}-{}-{}",
            std::process::id(),
            Pid::generate().ulid()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn store_of(s: &State) -> view::Store {
        view(s).store.expect("a store")
    }

    #[test]
    fn a_saved_fiote_copy_and_its_manual_move_match_their_own_receipts() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("desk");
        let mut s = State::default();
        for action in [
            view::Action::Open,
            view::Action::Ask(Intent::PlaceCopy),
            view::Action::Deliver,
            view::Action::Reopen,
            view::Action::Provider,
            view::Action::Move { placement: 2 },
            view::Action::Reopen,
        ] {
            run(&mut s, &action, &dir).unwrap();
        }
        let store = s.store.as_ref().unwrap();
        let mut history = s.desk.history().to_vec();
        assert_eq!(history.len(), 2);
        assert!(history[0].delegation.is_some() && history[1].delegation.is_none());
        assert_eq!(history[0].created, history[1].changed);
        assert_eq!(store_of(&s).rows[2].x.as_ref(), "0.35");
        assert!(verify_receipts(store, &history[..1]).is_err());
        history[1].ops.clear();
        assert!(verify_receipts(store, &history).is_err());
    }

    /// A native move invalidates Fiote's pending copy. A fresh request creates it, and
    /// the operator undoes it by hand. Exercise cancellation, scope, supersession, an
    /// absent provider and revocation, then reopen with receipts and undo intact.
    #[test]
    fn fiote_edits_under_the_delegation_and_the_operator_continues_by_hand() {
        let dir = scratch("delegation");
        let mut s = State::default();
        let deliver = view::Action::Deliver;
        assert_eq!(
            run(&mut s, &deliver, &dir),
            Err(view::NO_EXAMPLE.to_string())
        );
        assert_eq!(
            run(&mut s, &view::Action::Open, &dir),
            Ok(view::READY.into())
        );
        let st = store_of(&s);
        assert_eq!(st.grant.scope, vec![Arc::<str>::from("Bracket assembly 1")]);
        assert_eq!(
            &*st.fiote_sees,
            "place a copy of Bracket assembly 1 · move Bracket assembly 1"
        );
        assert!(st.native_sees.contains("move Bracket assembly 2"));

        // A copy reads the complete source, including the absence of overrides and
        // hidden paths. Even an unrelated move invalidates its revision guard.
        let expected = s.store.as_ref().unwrap().revision();
        assert_eq!(
            run(&mut s, &view::Action::Ask(Intent::PlaceCopy), &dir),
            Ok(view::asked(Intent::PlaceCopy.what()))
        );
        assert_eq!(store_of(&s).waiting.len(), 1);
        assert_eq!(
            run(&mut s, &view::Action::Move { placement: 1 }, &dir),
            Ok(view::moved("Bracket assembly 2"))
        );
        let moved = store_of(&s);
        let current = s.store.as_ref().unwrap().revision();
        assert_ne!(current, expected);
        assert_eq!(moved.entries, 1);
        assert_eq!(&*moved.rows[1].x, "0.6");
        let stale = Refusal::Stale { expected, current };
        assert_eq!(
            run(&mut s, &deliver, &dir),
            Ok(view::refused(&stale.to_string()))
        );
        let refused = store_of(&s);
        assert!(refused.waiting.is_empty() && s.desk.pending().is_empty());
        assert_eq!(refused.revision, moved.revision);
        assert_eq!(refused.rows, moved.rows);
        assert_eq!(refused.receipts, moved.receipts);
        assert_eq!(refused.grant, st.grant);
        assert_eq!(refused.grant.used, 0);

        // Only an explicit new request may copy from the updated document.
        assert_eq!(
            run(&mut s, &view::Action::Ask(Intent::PlaceCopy), &dir),
            Ok(view::asked(Intent::PlaceCopy.what()))
        );
        assert_eq!(
            run(&mut s, &deliver, &dir),
            Ok(view::accepted("created Bracket assembly 3"))
        );
        let st = store_of(&s);
        assert_eq!(st.entries, 2);
        let fiote = st.receipts.last().expect("a receipt");
        assert_eq!(&*fiote.actor, "Fiote for Local operator");
        assert_eq!(&*st.receipts[0].actor, "Local operator");
        assert_eq!(st.grant.used, 1);
        assert!(
            st.rows
                .iter()
                .any(|r| &*r.name == "Bracket assembly 3" && &*r.x == "0.25" && r.in_scope)
        );

        // The operator undoes Fiote's copy by hand.
        assert_eq!(
            run(&mut s, &view::Action::Undo, &dir),
            Ok(view::undid("created Bracket assembly 3"))
        );
        let st = store_of(&s);
        assert!(st.receipts[1].undone);
        assert_eq!(&*st.receipts[2].what, "undo of entry 2");
        assert!(st.rows.iter().all(|r| &*r.name != "Bracket assembly 3"));

        // A cancelled request's late answer changes nothing.
        run(&mut s, &view::Action::Ask(Intent::PlaceCopy), &dir).expect("asked");
        assert_eq!(
            run(&mut s, &view::Action::Cancel, &dir),
            Ok(view::CANCELLED.into())
        );
        let entries = store_of(&s).entries;
        assert_eq!(
            run(&mut s, &deliver, &dir),
            Ok(view::refused("the request was cancelled"))
        );
        assert_eq!(store_of(&s).entries, entries);

        // A target outside the scope.
        run(&mut s, &view::Action::Ask(Intent::MoveOutside), &dir).expect("asked");
        assert_eq!(
            run(&mut s, &deliver, &dir),
            Ok(view::refused(
                "Bracket assembly 2 is outside the delegation's scope"
            ))
        );

        // A superseded request, then the newer one lands.
        run(&mut s, &view::Action::Ask(Intent::PlaceCopy), &dir).expect("asked");
        run(&mut s, &view::Action::Ask(Intent::MoveCopy), &dir).expect("asked");
        assert_eq!(
            run(&mut s, &deliver, &dir),
            Ok(view::refused("a newer request superseded it"))
        );
        assert_eq!(
            run(&mut s, &deliver, &dir),
            Ok(view::accepted("moved Bracket assembly 1"))
        );
        assert_eq!(store_of(&s).entries, entries + 1);

        // The provider absent: nothing is asked, and a native move goes on.
        run(&mut s, &view::Action::Provider, &dir).expect("disconnected");
        assert_eq!(
            run(&mut s, &view::Action::Ask(Intent::PlaceCopy), &dir),
            Ok(view::NO_PROVIDER.into())
        );
        assert!(store_of(&s).waiting.is_empty());
        assert_eq!(
            run(&mut s, &view::Action::Move { placement: 0 }, &dir),
            Ok(view::moved("Bracket assembly 1"))
        );
        run(&mut s, &view::Action::Provider, &dir).expect("connected");

        // Revoked while the provider waits: the late answer changes nothing.
        run(&mut s, &view::Action::Ask(Intent::PlaceCopy), &dir).expect("asked");
        assert_eq!(
            run(&mut s, &view::Action::Revoke, &dir),
            Ok(view::REVOKED.into())
        );
        let entries = store_of(&s).entries;
        assert_eq!(
            run(&mut s, &deliver, &dir),
            Ok(view::refused("the delegation was revoked"))
        );
        assert_eq!(store_of(&s).entries, entries);
        assert!(store_of(&s).grant.revoked);
        assert_eq!(
            run(&mut s, &view::Action::Ask(Intent::PlaceCopy), &dir),
            Ok(view::cannot_ask("the delegation was revoked"))
        );

        // Saved and reopened: receipts, identities and undo are kept.
        let before = store_of(&s);
        assert_eq!(
            run(&mut s, &view::Action::Reopen, &dir),
            Ok(view::reopened(before.receipts.len()))
        );
        let after = store_of(&s);
        assert_eq!(after.receipts, before.receipts);
        assert_eq!(after.grant, before.grant);
        assert_eq!(after.revision, before.revision);
        assert!(after.can_undo);
        assert_eq!(
            run(&mut s, &view::Action::Undo, &dir),
            Ok(view::undid("moved Bracket assembly 1"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
