use std::path::Path;
use std::sync::Arc;

use lince_journal::model::codec::Hash;
use lince_journal::model::query::{
    Bounds, Captured, Cursor, Fields, Query, Refused, Reply, Server, Tally, fixture,
};
use lince_journal::model::{Edit, ModelStore};
use lince_scene::model::Text;
use lince_workspace::scene::authorized as view;

const PAGE: usize = 8;

type Delivered = ((view::Who, u64, usize), Hash);

#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    fixture: Option<fixture::Fixture>,
    server: Option<Server>,
    who: view::Who,
    last: Option<Reply>,
    reply: Option<view::Reply>,
    first: Option<Reply>,
    page: usize,
    delivered: usize,
    hidden: usize,
    before: Vec<Delivered>,
    same: Option<bool>,
    captured: Option<Captured>,
    capture: Option<view::Capture>,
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

pub(super) fn view(s: &State) -> view::View {
    let name = s.who.name();
    let grant = s.server.as_ref().and_then(|server| {
        let g = server.grant_of(name)?;
        let mask = server.mask(name)?;
        Some(view::Grant {
            sources: g.sources.len(),
            fields: fields_text(g.fields),
            epoch: mask.epoch,
        })
    });
    view::View {
        room: s.store.as_ref().map(|store| view::Room {
            placements: store.document().placements.len(),
            hidden: s.hidden,
        }),
        who: s.who,
        grant,
        reply: s.reply.clone(),
        same_bytes: s.same,
        capture: s.capture,
    }
}

fn forget_pages(s: &mut State) {
    s.last = None;
    s.reply = None;
    s.first = None;
    s.page = 0;
    s.delivered = 0;
    s.same = None;
    s.captured = None;
    s.capture = None;
}

fn ask(s: &mut State, after: Option<Cursor>) -> Result<String, String> {
    let continued = after.is_some();
    let answer = s
        .server
        .as_ref()
        .ok_or(view::NO_ROOM)?
        .query(
            s.who.name(),
            &Query {
                region: Some(fixture::REGION),
                limit: PAGE,
                after,
                ..Query::default()
            },
        )
        .map_err(|e| e.to_string())?;
    let reply = answer.reply;
    let bytes = reply.encode().len();
    let digest = reply.digest();
    let (page, before) = if continued {
        (s.page.saturating_add(1), s.delivered)
    } else {
        (0, 0)
    };
    let count = reply.items.len();
    s.reply = Some(view::Reply {
        first: before.saturating_add(1),
        last: if count == 0 {
            0
        } else {
            before.saturating_add(count)
        },
        total: reply.total,
        bytes,
        fields: fields_text(reply.fields),
        regranted: reply.regranted,
        bounds: reply.bounds.as_ref().map(bounds_text),
        cells: answer.work.cells,
        candidates: answer.work.candidates,
        linear: answer.work.linear,
        more: reply.next.is_some(),
    });
    let key = (s.who, reply.epoch, page);
    if s.hidden == 0 {
        s.before.retain(|(k, _)| *k != key);
        s.before.push((key, digest));
        s.same = None;
    } else {
        s.same = s
            .before
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, d)| *d == digest);
    }
    if !continued {
        s.first = Some(reply.clone());
    }
    s.page = page;
    s.delivered = before.saturating_add(count);
    let said = view::answered(s.who, count, reply.total);
    s.last = Some(reply);
    Ok(said)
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
        view::Action::AskAs(who) => {
            s.store.as_ref().ok_or(view::NO_ROOM)?;
            s.who = *who;
            forget_pages(s);
            Ok(format!("{}.", who.caption(true)))
        }
        view::Action::Query => ask(s, None),
        view::Action::Next => {
            let cursor = s
                .last
                .as_ref()
                .and_then(|r| r.next.clone())
                .ok_or(view::NO_NEXT)?;
            ask(s, Some(cursor))
        }
        view::Action::Narrow => {
            let (Some(store), Some(f), Some(server)) =
                (s.store.as_ref(), s.fixture.as_ref(), s.server.as_mut())
            else {
                return Err(view::NO_ROOM.into());
            };
            let grant = fixture::narrowed(f, s.who.name()).ok_or(view::NOT_NARROWED)?;
            server.grant(store.document(), s.who.name(), grant);
            Ok(match s.who {
                view::Who::Editor => view::NARROWED_EDITOR,
                _ => view::NARROWED_VISITOR,
            }
            .into())
        }
        view::Action::Hide => {
            let (Some(store), Some(server)) = (s.store.as_mut(), s.server.as_mut()) else {
                return Err(view::NO_ROOM.into());
            };
            let ops = fixture::hidden(store.document(), fixture::HIDDEN).ok_or(view::NO_ROOM)?;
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
            let host = server.visible(fixture::HOST);
            s.hidden = s.hidden.saturating_add(fixture::HIDDEN);
            s.same = None;
            Ok(view::hidden(fixture::HIDDEN, host))
        }
        view::Action::Capture => {
            let last = s.last.as_ref().ok_or(view::NO_FIRST)?;
            let captured = Captured::of(last);
            let n = captured.members.len();
            s.capture = Some(view::Capture {
                members: n,
                current: n,
                changed: 0,
                unavailable: 0,
            });
            s.captured = Some(captured);
            Ok(view::captured(n))
        }
        view::Action::Check => {
            let captured = s.captured.as_ref().ok_or(view::NO_CAPTURE)?;
            let standings = s
                .server
                .as_ref()
                .ok_or(view::NO_ROOM)?
                .check(s.who.name(), captured)
                .map_err(|e| e.to_string())?;
            let t = Tally::of(&standings);
            let c = view::Capture {
                members: captured.members.len(),
                current: t.current,
                changed: t.changed,
                unavailable: t.unavailable,
            };
            s.capture = Some(c);
            Ok(view::capture_line(&c))
        }
        view::Action::Late => {
            let first = s.first.as_ref().ok_or(view::NO_FIRST)?;
            let server = s.server.as_ref().ok_or(view::NO_ROOM)?;
            match server.attach(s.who.name(), first) {
                Ok(()) => Ok(view::ATTACHED.into()),
                Err(Refused::Stale { .. }) => Ok(view::LATE_REFUSED.into()),
                Err(e) => Err(e.to_string()),
            }
        }
    }
}
