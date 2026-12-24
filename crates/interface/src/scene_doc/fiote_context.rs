use std::path::Path;
use std::sync::Arc;

use lince_journal::model::context::{
    self, CAP, Continuation, Request, Served, Session, display_corner,
};
use lince_journal::model::delegation::Operation;
use lince_journal::model::query::{Bounds, Fields, Server, fixture};
use lince_journal::model::{Desk, Edit, ModelStore};
use lince_scene::doc::{Coordinate, DocOp, Occurrence};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_workspace::scene::fiote_context as view;

const CORNER_CAP: usize = 2_048;
const BUDGET: u32 = 3;

#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    fixture: Option<fixture::Fixture>,
    server: Option<Server>,
    reader: view::Reader,
    sessions: Vec<(view::Reader, Session)>,
    fiote: Vec<(view::Reader, Session)>,
    desk: Desk,
    delegations: Vec<(view::Reader, Text)>,
    chosen: Option<view::Chosen>,
    selection: Vec<Occurrence>,
    hidden: Vec<SlotId>,
    continuation: Option<Continuation>,
    shown: Option<view::Shown>,
    handed: Option<view::Handed>,
}

fn cap_of(chosen: view::Chosen) -> usize {
    match chosen {
        view::Chosen::Corner => CORNER_CAP,
        view::Chosen::Many => CAP,
    }
}

fn session_of(list: &mut Vec<(view::Reader, Session)>, reader: view::Reader) -> &mut Session {
    let at = match list.iter().position(|(r, _)| *r == reader) {
        Some(at) => at,
        None => {
            list.push((reader, Session::new(reader.name())));
            list.len().saturating_sub(1)
        }
    };
    &mut list[at].1
}

fn fields_text(fields: Fields) -> Arc<str> {
    let names = fields.names();
    if names.is_empty() {
        Arc::from("none")
    } else {
        Arc::from(names.join(", "))
    }
}

fn bounds_text(b: &Bounds) -> Arc<str> {
    Arc::from(format!(
        "x {:.2} to {:.2} · y {:.2} to {:.2} · z {:.2} to {:.2} m",
        b.min[0], b.max[0], b.min[1], b.max[1], b.min[2], b.max[2]
    ))
}

fn short(revision: &[u8; 32]) -> Arc<str> {
    Arc::from(
        revision
            .iter()
            .take(6)
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
    )
}

fn frame_of(served: &Served) -> Option<context::Frame> {
    match served {
        Served::Whole(c) => c.frame,
        Served::Delta(d) => d.frame,
    }
}

fn frame_name(
    frame: Option<&context::Frame>,
    session: &Session,
    server: &Server,
) -> Option<Arc<str>> {
    let f = frame?;
    let Some(alias) = f.anchor else {
        return Some(Arc::from("root"));
    };
    let name = session
        .projected_item(server, alias)
        .and_then(|item| item.name.as_ref())
        .map_or_else(|| "a placement".to_string(), |name| name.to_string());
    Some(Arc::from(name))
}

fn shown_of(served: &Served, cap: usize, frame: Option<Arc<str>>) -> view::Shown {
    let o = served.omitted();
    let omitted = view::Omitted {
        fields: fields_text(o.fields),
        unavailable: o.unavailable,
        members: o.members,
        nearby: o.nearby,
    };
    let bytes = served.encode().len();
    let revision = short(&served.revision());
    match served {
        Served::Whole(c) => {
            let given = u64::try_from(c.members.len()).unwrap_or(u64::MAX);
            let (first, last) = if given == 0 {
                (0, 0)
            } else {
                (c.first.saturating_add(1), c.first.saturating_add(given))
            };
            view::Shown {
                delta: None,
                total: c.total,
                first,
                last,
                frame,
                bounds: c.bounds.as_ref().map(bounds_text),
                nearby: c.nearby.len(),
                omitted,
                bytes,
                cap,
                revision,
                more: c.next.is_some(),
            }
        }
        Served::Delta(d) => view::Shown {
            delta: Some((d.changed.len(), d.removed.len())),
            total: d.total,
            first: 0,
            last: 0,
            frame,
            bounds: d.bounds.as_ref().map(bounds_text),
            nearby: d.nearby.as_ref().map_or(0, Vec::len),
            omitted,
            bytes,
            cap,
            revision,
            more: false,
        },
    }
}

pub(super) fn view(s: &State) -> view::View {
    view::View {
        room: s
            .store
            .as_ref()
            .map(|store| store.document().placements.len()),
        reader: s.reader,
        selection: s.chosen.map(|chosen| view::Selection {
            chosen,
            occurrences: s.selection.len(),
            cap: cap_of(chosen),
        }),
        shown: s.shown.clone(),
        since: s
            .sessions
            .iter()
            .any(|(r, session)| *r == s.reader && session.latest().is_some()),
        handed: s.handed,
    }
}

fn select(s: &mut State, chosen: view::Chosen) -> Result<String, String> {
    let (Some(store), Some(f), Some(server)) =
        (s.store.as_mut(), s.fixture.as_ref(), s.server.as_mut())
    else {
        return Err(view::NO_ROOM.into());
    };
    match chosen {
        view::Chosen::Corner => s.selection = display_corner(f),
        view::Chosen::Many => {
            if s.hidden.is_empty() {
                let ops =
                    fixture::hidden(store.document(), fixture::HIDDEN).ok_or(view::NO_ROOM)?;
                let edit = Edit {
                    request: Text::from(nucleus::new_uid("request")),
                    actor: None,
                    ops,
                };
                store.accept(&edit).map_err(|e| e.to_string())?;
                server.note(store.document(), &edit.ops);
                if store.snapshot_due() {
                    store.snapshot().map_err(|e| e.to_string())?;
                }
                s.hidden = edit.ops.iter().filter_map(DocOp::slot).collect();
            }
            s.selection = s.hidden.iter().map(|slot| Occurrence::top(*slot)).collect();
        }
    }
    s.chosen = Some(chosen);
    s.shown = None;
    s.continuation = None;
    s.handed = None;
    Ok(match chosen {
        view::Chosen::Corner => view::SELECTED_CORNER,
        view::Chosen::Many => view::SELECTED_MANY,
    }
    .into())
}

fn ask(s: &mut State, since: bool) -> Result<String, String> {
    let (Some(store), Some(server)) = (s.store.as_ref(), s.server.as_ref()) else {
        return Err(view::NO_ROOM.into());
    };
    let chosen = s.chosen.ok_or(view::NO_SELECTION)?;
    let cap = cap_of(chosen);
    let reader = s.reader;
    let session = session_of(&mut s.sessions, reader);
    let since = if since {
        Some(session.latest().ok_or(view::NO_SINCE)?)
    } else {
        None
    };
    let served = session
        .serve(
            server,
            store.document(),
            &Request {
                selection: &s.selection,
                outside: 0,
                cap,
                since,
            },
        )
        .map_err(|e| e.to_string())?;
    let frame = frame_name(frame_of(&served).as_ref(), session, server);
    let shown = shown_of(&served, cap, frame);
    s.continuation = match &served {
        Served::Whole(c) => c.next.clone(),
        Served::Delta(_) => None,
    };
    let said = view::gave(reader, &shown);
    s.shown = Some(shown);
    Ok(said)
}

fn next(s: &mut State) -> Result<String, String> {
    let (Some(store), Some(server)) = (s.store.as_ref(), s.server.as_ref()) else {
        return Err(view::NO_ROOM.into());
    };
    let chosen = s.chosen.ok_or(view::NO_SELECTION)?;
    let continuation = s.continuation.clone().ok_or(view::NO_NEXT)?;
    let session = session_of(&mut s.sessions, s.reader);
    match session.resume(server, store.document(), &continuation) {
        Ok(page) => {
            let served = Served::Whole(page);
            let frame = frame_name(frame_of(&served).as_ref(), session, server);
            s.continuation = match &served {
                Served::Whole(c) => c.next.clone(),
                Served::Delta(_) => None,
            };
            s.shown = Some(shown_of(&served, cap_of(chosen), frame));
            Ok(view::PAGED.into())
        }
        Err(context::Refused::Expired) => {
            s.continuation = None;
            if let Some(shown) = &mut s.shown {
                shown.more = false;
            }
            Ok(view::EXPIRED.into())
        }
        Err(e) => Err(e.to_string()),
    }
}

fn move_one(s: &mut State) -> Result<String, String> {
    let (Some(store), Some(server)) = (s.store.as_mut(), s.server.as_mut()) else {
        return Err(view::NO_ROOM.into());
    };
    let target = s
        .selection
        .iter()
        .rev()
        .find(|o| o.path.is_empty())
        .map(|o| o.placement)
        .ok_or(view::NO_SELECTION)?;
    let doc = store.document();
    let placement = doc.placements.get(&target).ok_or(view::NO_SELECTION)?;
    let name = doc
        .definitions
        .get(&placement.definition)
        .map_or_else(|| "a placement".to_string(), |d| d.name.to_string());
    let mut to = placement.pose.coordinates();
    to[0] = Coordinate::binary(to[0].metres + 0.25);
    let done = s
        .desk
        .native(store, &Operation::Move { target, to })
        .map_err(|e| e.to_string())?;
    server.note(store.document(), &done.ops);
    if store.snapshot_due() {
        store.snapshot().map_err(|e| e.to_string())?;
    }
    Ok(view::moved(&name))
}

fn hand(s: &mut State) -> Result<String, String> {
    let (Some(store), Some(server)) = (s.store.as_ref(), s.server.as_ref()) else {
        return Err(view::NO_ROOM.into());
    };
    match s.chosen {
        None => return Err(view::NO_SELECTION.into()),
        Some(view::Chosen::Many) => return Err(view::TOO_WIDE.into()),
        Some(view::Chosen::Corner) => {}
    }
    let reader = s.reader;
    let id = match s.delegations.iter().find(|(r, _)| *r == reader) {
        Some((_, id)) => id.clone(),
        None => {
            let mut scope: Vec<SlotId> = s.selection.iter().map(|o| o.placement).collect();
            scope.sort_unstable();
            scope.dedup();
            let d = s
                .desk
                .delegate(store, reader.name(), "Fiote", scope, BUDGET)
                .map_err(|e| e.to_string())?;
            s.delegations.push((reader, d.id.clone()));
            d.id
        }
    };
    let session = session_of(&mut s.fiote, reader);
    let ask = s
        .desk
        .ask_in_context(store, &id, server, session, &s.selection, CORNER_CAP)
        .map_err(|e| e.to_string())?;
    let context = ask.context.ok_or(view::NO_SELECTION)?;
    let handed = view::Handed {
        delta: match &context {
            Served::Whole(_) => None,
            Served::Delta(d) => Some((d.changed.len(), d.removed.len())),
        },
        total: context.total(),
        unavailable: context.omitted().unavailable,
    };
    s.handed = Some(handed);
    Ok(view::asked(&handed))
}

pub(super) fn run(s: &mut State, action: &view::Action, dir: &Path) -> Result<String, String> {
    match action {
        view::Action::Load => {
            *s = State::default();
            if dir.exists() {
                std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let f = fixture::b34();
            let store = ModelStore::create_dir(dir, f.doc.clone()).map_err(|e| e.to_string())?;
            s.server = Some(fixture::server(&f, store.document()));
            s.store = Some(store);
            s.fixture = Some(f);
            Ok(view::LOADED.into())
        }
        view::Action::ReadAs(reader) => {
            s.store.as_ref().ok_or(view::NO_ROOM)?;
            s.reader = *reader;
            s.shown = None;
            s.continuation = None;
            s.handed = None;
            Ok(format!("{}.", reader.caption(true)))
        }
        view::Action::Select(chosen) => select(s, *chosen),
        view::Action::Whole => ask(s, false),
        view::Action::Since => ask(s, true),
        view::Action::Next => next(s),
        view::Action::Move => move_one(s),
        view::Action::Hand => hand(s),
    }
}
