//! The Laboratory's furnished room (Workspace stage 041): Fiote furnishes a bounded room through
//! the native command path, and the operator continues by hand.
//!
//! `lince_journal::model::delegation::room`'s fixture on a new store in a scratch directory: a
//! living room four metres wide, 2.7 high and five deep with a rug in it, a hall beside it, and a
//! furniture catalogue that supplies a sofa, a table, a lamp and a piano. The local operator
//! grants Fiote the living room with the sofa, the table and the lamp. Three requests wait side by
//! side, each with Fiote's context of the selection (the room, the rug and the hall, which is
//! outside the room and counted as unavailable). Fiote, a scripted Actor that answers from the
//! offer and the brief alone, places the sofa and the table; the lamp's request is cancelled and
//! its late answer changes nothing; a lamp outside the room and a piano are refused. The operator
//! moves the table by hand through the same command path; the store and its delegations are
//! saved and reopened, the receipts kept, and Fiote places the lamp in the reopened room. No
//! model provider is contacted, and nothing is kept: the scratch directory goes with the run.

pub(crate) mod live;

use std::path::Path;
use std::time::{Duration, Instant};

use lince_journal::model::ModelStore;
use lince_journal::model::context::{CAP, Served, Session};
use lince_journal::model::delegation::room::{self, RoomFixture, tenths};
use lince_journal::model::delegation::{
    Actor, Ask, Available, Desk, Done, Operation, Reading, Refused, Scripted,
};
use lince_journal::model::query::{Fields, Grant, Server, Source};
use lince_scene::doc::{Coordinate, Occurrence};
use lince_scene::model::Text;

/// The panel's button.
pub const TITLE: &str = "Furnish a room";
/// The status while the run is under way.
pub const WORKING: &str = "Furnish a room: Fiote is furnishing the living room…";
/// The status when the run's thread could not start.
pub const NO_THREAD: &str = "Furnish a room: the run could not start.";

const OPERATOR: &str = "Local operator";
const AGENT: &str = "Fiote";
const BUDGET: u32 = 8;
/// What the operator asks Fiote for, and where Fiote puts it, in tenths of a metre of the room.
const SOFA: (&str, [i128; 3]) = ("a sofa against the back wall", [10, 0, 42]);
const TABLE: (&str, [i128; 3]) = ("a table on the rug", [20, 0, 15]);
const LAMP: (&str, [i128; 3]) = ("a lamp in the corner", [35, 0, 5]);
const OUTSIDE: (&str, [i128; 3]) = ("a lamp by the window", [50, 0, 5]);
/// Where the operator moves the table by hand.
const BY_HAND: [i128; 3] = [24, 0, 15];

/// The run: the status line and the lines under it. Blocks its thread (call it off the Content
/// thread).
pub fn showcase() -> (String, Vec<String>) {
    let mut lines = Vec::new();
    let dir = match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(e) => return (format!("{TITLE}: {e}"), lines),
    };
    match run(dir.path(), &mut lines) {
        Ok(status) => (status, lines),
        Err(e) => (format!("{TITLE}: {e}"), lines),
    }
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

fn at(tenth: [i128; 3]) -> [Coordinate; 3] {
    tenth.map(tenths)
}

fn metres(at: &[Coordinate; 3]) -> String {
    format!(
        "{}, {}, {} m",
        number(at[0].metres),
        number(at[1].metres),
        number(at[2].metres)
    )
}

/// Fiote's scripted answer: the permitted asset its brief names, from the offer alone, placed in
/// the frame the offer lets it place in, at `at`.
fn furnisher(at: [Coordinate; 3]) -> impl FnMut(&Ask) -> Result<Operation, Text> {
    move |ask: &Ask| -> Result<Operation, Text> {
        let brief = ask.brief.as_deref().ok_or("no brief")?.to_lowercase();
        let asset = ask
            .offer
            .assets
            .iter()
            .find(|a| brief.contains(&a.name.to_lowercase()))
            .ok_or("no permitted asset matches the brief")?;
        let parent = ask
            .offer
            .available
            .iter()
            .find_map(|a| match a {
                Available::Place { asset: key, parent } if *key == asset.key => Some(*parent),
                _ => None,
            })
            .ok_or("the asset cannot be placed")?;
        Ok(Operation::Place {
            asset: asset.key,
            parent,
            at,
        })
    }
}

/// The run's meters: the native commits and the provider's answers, apart.
#[derive(Default)]
struct Meter {
    commit_us: u64,
    provider: Duration,
}

/// Fiote answers `ask` with a piece at `at`; the desk applies the answer.
fn deliver(
    desk: &mut Desk,
    store: &mut ModelStore,
    ask: &Ask,
    at: [Coordinate; 3],
    meter: &mut Meter,
) -> Result<Done, Refused> {
    let started = Instant::now();
    let answer = Scripted(furnisher(at)).answer(ask);
    meter.provider = meter.provider.saturating_add(started.elapsed());
    let operation = answer.map_err(Refused::Provider)?;
    let done = desk.answer(store, &ask.request, &operation)?;
    meter.commit_us = meter.commit_us.saturating_add(done.commit_us);
    Ok(done)
}

/// "Entry {n} · Fiote for Local operator · placed {piece} at {x}, {y}, {z} m in the living room".
fn placed(store: &ModelStore, done: &Done) -> String {
    let doc = store.document();
    let Some(placement) = done.created.first().and_then(|s| doc.placements.get(s)) else {
        return format!("Entry {} · an edit", done.receipt.seq);
    };
    let name = doc
        .definitions
        .get(&placement.definition)
        .map_or("a piece", |d| &*d.name);
    format!(
        "Entry {} · {AGENT} for {OPERATOR} · placed {name} at {} in the living room",
        done.receipt.seq,
        metres(&placement.pose.coordinates())
    )
}

fn queue(
    desk: &mut Desk,
    store: &ModelStore,
    id: &str,
    brief: &str,
    context: Option<(&Server, &mut Session, &[Occurrence])>,
) -> Result<Ask, String> {
    let reading = context.map(|(server, session, selection)| Reading {
        server,
        session,
        selection,
        cap: CAP,
    });
    desk.queue(store, id, brief, reading)
        .map_err(|e| e.to_string())
}

fn run(dir: &Path, lines: &mut Vec<String>) -> Result<String, String> {
    let path = dir.join("store");
    let desk_file = dir.join("delegations");
    let (doc, ids): (_, RoomFixture) = room::furnished_room();
    let mut store = ModelStore::create_dir(&path, doc).map_err(|e| e.to_string())?;
    let mut desk = Desk::default();
    let grant = room::grant(&ids);
    let size = grant.size();
    let d = desk
        .furnish(&store, OPERATOR, AGENT, grant, BUDGET)
        .map_err(|e| e.to_string())?;
    lines.push(format!(
        "Living room · {} × {} × {} m · furnished by {AGENT} for {OPERATOR} · {BUDGET} edits",
        number(size[0]),
        number(size[1]),
        number(size[2])
    ));
    let offer = desk
        .inspect(&store, Some(&d.id))
        .map_err(|e| e.to_string())?;
    let names: Vec<&str> = offer.assets.iter().map(|a| &*a.name).collect();
    lines.push(format!(
        "Permitted assets · {} · supplied, not permitted · Piano",
        names.join(", ")
    ));

    // Three requests wait side by side, each with Fiote's context of the selection.
    let mut server = Server::new(1.0);
    server.grant(
        store.document(),
        OPERATOR,
        Grant::new(
            [Source::Local, Source::Published(ids.catalogue)],
            Fields::ALL,
        ),
    );
    let mut session = Session::new(OPERATOR);
    let selection = [
        Occurrence::top(ids.room),
        Occurrence::top(ids.rug),
        Occurrence::top(ids.hall),
    ];
    let mut asks = Vec::new();
    for (brief, _) in [SOFA, TABLE, LAMP] {
        let context = Some((&server, &mut session, &selection[..]));
        asks.push(queue(&mut desk, &store, &d.id, brief, context)?);
    }
    if let Some(served) = asks.first().and_then(|a| a.context.as_ref()) {
        let given = match served {
            Served::Whole(c) => c.total,
            Served::Delta(d) => d.total,
        };
        lines.push(format!(
            "{AGENT}'s context · {} selected · {given} given · {} unavailable · {} bytes of at most {CAP}",
            selection.len(),
            served.omitted().unavailable,
            served.encode().len()
        ));
    }
    lines.push(format!(
        "Waiting for {AGENT} · {}",
        [SOFA, TABLE, LAMP].map(|(brief, _)| brief).join(" · ")
    ));

    // Fiote places the sofa and the table.
    let mut meter = Meter::default();
    let mut pieces = 0u32;
    let mut table = None;
    for (ask, (_, tenth)) in asks.iter().zip([SOFA, TABLE]) {
        let done = deliver(&mut desk, &mut store, ask, at(tenth), &mut meter)
            .map_err(|e| e.to_string())?;
        lines.push(placed(&store, &done));
        pieces = pieces.saturating_add(1);
        table = done.created.first().copied();
    }

    // The lamp's request is cancelled: its late answer changes nothing.
    let lamp = asks.get(2).ok_or("the lamp was not asked")?;
    desk.cancel(&lamp.request).map_err(|e| e.to_string())?;
    let before = store.revision();
    match deliver(&mut desk, &mut store, lamp, at(LAMP.1), &mut meter) {
        Err(why) => lines.push(format!(
            "Cancelled · {} · its late answer was refused: {why}",
            LAMP.0
        )),
        Ok(_) => return Err("a cancelled request changed the document".into()),
    }
    if store.revision() != before {
        return Err("a refused answer changed the document".into());
    }

    // A lamp outside the room, and a piano the grant does not permit.
    let ask = queue(&mut desk, &store, &d.id, OUTSIDE.0, None)?;
    if let Err(why) = deliver(&mut desk, &mut store, &ask, at(OUTSIDE.1), &mut meter) {
        lines.push(format!(
            "Refused · {} at {} · {why}",
            OUTSIDE.0,
            metres(&at(OUTSIDE.1))
        ));
    }
    let ask = queue(&mut desk, &store, &d.id, "a piano", None)?;
    let piano = Operation::Place {
        asset: ids.piano,
        parent: Some(ids.room),
        at: at([10, 0, 10]),
    };
    if let Err(why) = desk.answer(&mut store, &ask.request, &piano) {
        lines.push(format!("Refused · a piano · {why}"));
    }
    if store.revision() != before {
        return Err("a refused answer changed the document".into());
    }

    // The operator moves the table Fiote placed, by hand, through the same command path.
    let table = table.ok_or("Fiote placed no table")?;
    let moved = desk
        .native(
            &mut store,
            &Operation::Move {
                target: table,
                to: at(BY_HAND),
            },
        )
        .map_err(|e| e.to_string())?;
    meter.commit_us = meter.commit_us.saturating_add(moved.commit_us);
    lines.push(format!(
        "Entry {} · {OPERATOR} · moved the Table to {} by hand",
        moved.receipt.seq,
        metres(&at(BY_HAND))
    ));

    // Saved and reopened: the receipts, the room and the pieces are kept.
    desk.save(&desk_file).map_err(|e| e.to_string())?;
    store.snapshot().map_err(|e| e.to_string())?;
    let revision = store.revision();
    let receipts: Vec<_> = desk.history().iter().map(|d| d.receipt.clone()).collect();
    drop(store);
    let (mut store, _) = ModelStore::open_dir(&path).map_err(|e| e.to_string())?;
    let mut desk = Desk::open(&desk_file).map_err(|e| e.to_string())?;
    let kept = receipts
        .iter()
        .filter(|r| store.receipt(&r.request) == Some(*r))
        .count();
    if store.revision() != revision || kept != receipts.len() || desk.room_of(&d.id).is_none() {
        return Err("the reopened store differs".into());
    }
    let table_at = store
        .document()
        .placements
        .get(&table)
        .map(|p| metres(&p.pose.coordinates()))
        .ok_or("the table is gone")?;
    lines.push(format!(
        "Reopened · {kept} receipts kept · Sofa and Table in the living room · Table at {table_at} · revision {}",
        revision.short()
    ));

    // Fiote continues in the reopened room.
    let ask = queue(&mut desk, &store, &d.id, LAMP.0, None)?;
    let done =
        deliver(&mut desk, &mut store, &ask, at(LAMP.1), &mut meter).map_err(|e| e.to_string())?;
    lines.push(placed(&store, &done));
    pieces = pieces.saturating_add(1);

    let ms = |us: u64| number(us as f64 / 1_000.0);
    lines.push(format!(
        "Native commits {} ms · provider answers {} ms, metered apart",
        ms(meter.commit_us),
        ms(u64::try_from(meter.provider.as_micros()).unwrap_or(u64::MAX))
    ));
    Ok(format!(
        "{TITLE}: {AGENT} placed {pieces} pieces, 1 request cancelled, the Table moved by hand, reopened with {kept} receipts"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The showcase end to end, the card's check among it: Fiote places furniture, an
    /// outstanding request is cancelled, the operator moves a created piece by hand, and the
    /// result reopens.
    #[test]
    fn fiote_furnishes_and_the_operator_continues_by_hand() {
        let (status, lines) = showcase();
        assert_eq!(
            status,
            "Furnish a room: Fiote placed 3 pieces, 1 request cancelled, the Table moved by hand, reopened with 3 receipts",
            "{lines:?}"
        );
        let expected = [
            "Living room · 4 × 2.7 × 5 m · furnished by Fiote for Local operator · 8 edits",
            "Permitted assets · Sofa, Table, Lamp · supplied, not permitted · Piano",
            "Waiting for Fiote · a sofa against the back wall · a table on the rug · a lamp in the corner",
            "Entry 1 · Fiote for Local operator · placed Sofa at 1, 0, 4.2 m in the living room",
            "Entry 2 · Fiote for Local operator · placed Table at 2, 0, 1.5 m in the living room",
            "Cancelled · a lamp in the corner · its late answer was refused: the request was cancelled",
            "Refused · a lamp by the window at 5, 0, 0.5 m · the position is outside the room it furnishes",
            "Refused · a piano · the operation is not available on the document as it is",
            "Entry 3 · Local operator · moved the Table to 2.4, 0, 1.5 m by hand",
            "Entry 4 · Fiote for Local operator · placed Lamp at 3.5, 0, 0.5 m in the living room",
        ];
        for line in expected {
            assert!(lines.iter().any(|l| l == line), "{line} in {lines:?}");
        }
        assert!(lines.iter().any(|l| l.starts_with(
            "Fiote's context · 3 selected · 2 given · 1 unavailable · "
        )));
        assert!(lines.iter().any(|l| l.starts_with(
            "Reopened · 3 receipts kept · Sofa and Table in the living room · Table at 2.4, 0, 1.5 m · revision "
        )));
    }
}
