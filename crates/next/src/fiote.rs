//! Fiote placements, scoped Record entry points and shared character settings.
mod character;
use crate::{
    adapter::rows::Interner,
    adding::{NewItem, new_placement},
    store,
};
use lince_content::{reactive::RtExt, vocab::ItemId, world::World};
use lince_scene::{Content, Pid, SceneOp, Text, Value};
use lince_tools_fiote::session::Panel;
use std::{
    path::Path,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};
pub const KIND: &str = "fiote.dashboard";
const SIZE: [f32; 2] = [680., 720.];
pub const ENTRY: store::Entry = store::Entry {
    kind: KIND,
    name: "Fiotes",
    description: "Conversations, connections and settings for your Fiotes.",
    size: SIZE,
    group: lince_tools_workspace::model::StoreGroup::Castles,
};
pub const TOOLS: store::ToolKinds = store::ToolKinds {
    is_kind: |s| s == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "fiote.seeded",
    seed_ops: |pid, _| {
        vec![SceneOp::Setting {
            pid,
            key: "fiote.seeded".into(),
            value: Some(Value::Bool(true)),
        }]
    },
};
fn fields(record: &str, thread: &str) -> crate::saving::Settings {
    vec![
        ("fiote.record".into(), Value::Text(record.into())),
        ("fiote.thread".into(), Value::Text(thread.into())),
    ]
}
fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    saved: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let text = |name: &str| {
        saved
            .iter()
            .find_map(|(k, v)| match v {
                Value::Text(s) if &**k == name => Some(s.as_ref()),
                _ => None,
            })
            .unwrap_or("")
    };
    let view = if text("fiote.record").is_empty() {
        pid.to_string()
    } else {
        text("fiote.record").to_owned()
    };
    let scope = w.kept_scope(item);
    let panel = w.within(scope, |w| {
        Panel::new(
            w,
            item,
            text("fiote.record"),
            text("fiote.thread"),
            if text("fiote.view").is_empty() {
                &view
            } else {
                text("fiote.view")
            },
        )
    });
    w.add_item(item, title, panel.builder());
    crate::saving::watch(
        w,
        item,
        pid,
        saved,
        Rc::new(move |_, _| {
            let (r, t) = panel.target();
            let mut saved = fields(&r, &t);
            saved.push(("fiote.view".into(), Value::Text(panel.view_id().into())));
            saved
        }),
    );
    true
}
pub fn install(w: &mut World, uids: Arc<Mutex<Interner>>, data: &Path) {
    let ids = uids.clone();
    w.set_ext(Rc::new(lince_tools_fiote::session::Conversations(Rc::new(
        move |w, parent, item, uid, thread, changed| {
            let Some(view) = w.ext::<lince_tool_hosts::ThreadsAt>() else {
                return;
            };
            let source = w.cell_source(item).cloned();
            let (record, initial) = {
                let mut book = ids.lock().unwrap_or_else(PoisonError::into_inner);
                let mut intern = |uid: &str| match &source {
                    Some(s) => book.scoped_id(s, uid),
                    None => book.id(uid),
                };
                (intern(uid), (!thread.is_empty()).then(|| intern(thread)))
            };
            let ids = ids.clone();
            (view.0)(
                w,
                parent,
                record,
                initial,
                Rc::new(move |w, id| {
                    let uid = ids
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .uid(id)
                        .cloned();
                    if let Some(uid) = uid {
                        changed(w, uid.to_string());
                    }
                }),
            );
        },
    ))));
    character::install(w, data);
    w.set_ext(Rc::new(lince_tool_hosts::FioteBalloon(Rc::new(
        lince_tools_fiote::character::balloon,
    ))));
    w.set_ext(Rc::new(lince_tool_hosts::FioteAppearance(Rc::new(
        lince_tools_fiote::character::Character::settings,
    ))));
    w.set_ext(Rc::new(lince_tool_hosts::FioteControls(Rc::new(
        move |w, root, record| {
            let ids = uids.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(uid) = ids.uid(record).cloned() else {
                return;
            };
            let cell = ids.source(record).cloned();
            lince_controls::look::button(w, root, "Fiote", move |w| {
                let placement = new_placement(
                    Content::Native { kind: KIND.into() },
                    [0., 0.],
                    SIZE,
                    "Fiote",
                );
                let mut settings = fields(&uid, "");
                if let Some(cell) = &cell {
                    settings.push((crate::practice::KEY.into(), Value::Text(cell.clone())));
                }
                store::add(
                    w,
                    vec![NewItem {
                        placement,
                        area: None,
                        settings,
                    }],
                );
            });
        },
    ))));
}
