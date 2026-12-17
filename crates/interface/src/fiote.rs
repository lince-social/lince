//! Fiote placements, scoped Record entry points and shared character settings.
mod character;
pub(crate) mod login;
use crate::{
    adapter::rows::Interner,
    adding::{NewItem, new_placement},
    store,
};
use lince_content::{reactive::RtExt, vocab::ItemId, world::World};
use lince_fiote_castle::session::Panel;
use lince_scene::{Content, Pid, SceneOp, Text, Value};
use std::{
    path::Path,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};
pub const KIND: &str = "fiote.dashboard";
/// The old Fiote Castle's size, name and words.
const SIZE: [f32; 2] = [880., 660.];
pub const ENTRY: store::Entry = store::Entry {
    kind: KIND,
    name: "Fiote Castle",
    description: "See your Fiotes, follow their work in Record threads, and configure their connections.",
    size: SIZE,
    group: lince_workspace::model::StoreGroup::Castles,
};
pub const COMPONENTS: store::ComponentKinds = store::ComponentKinds {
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
pub fn restore_colors(w: &mut World, item: ItemId, saved: &[(Text, Value)]) {
    let Some(colors) = saved.iter().find_map(|(key, value)| match value {
        Value::Text(s) if &**key == "fiote.colors" => {
            serde_json::from_str::<lince_fiote_castle::character::Palette>(s).ok()
        }
        _ => None,
    }) else {
        return;
    };
    if let Some(c) = w.ext::<lince_fiote_castle::character::Character>() {
        let local = c.local(w, item);
        w.set(local, Some(colors));
    }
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
    if text("fiote.open") == "account" {
        panel.open_account(w);
    }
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
struct ThreadAgent {
    panel: Rc<Panel>,
    source: Option<Text>,
}
impl lince_boards::threads::ThreadAgent for ThreadAgent {
    fn workspace_turn(&self, w: &mut World, stop: bool) {
        if self.source.is_none() {
            crate::canvas_host::desk::turn(w, self.panel.target(), stop);
        }
    }
    fn workspace_access(&self, w: &mut World, parent: lince_content::rows::NodeIdx) {
        if self.source.is_none() {
            crate::canvas_host::desk::controls(w, parent, self.panel.target());
        }
    }
    fn watch(&self, w: &mut World) {
        self.panel.watch(w);
    }
    fn controls(&self, w: &mut World, parent: lince_content::rows::NodeIdx) {
        self.panel.thread_controls(w, parent);
    }
    fn commands(&self, w: &mut World) -> Vec<(String, String, String, String)> {
        self.panel.commands(w)
    }
    fn account(&self, w: &mut World) {
        let (record, thread) = self.panel.target();
        open(w, &record, &thread, self.source.as_ref(), true);
    }
}
/// What placing a Fiote Castle adds (the old `AddFiote` and `open_fiote`): its Area of influence,
/// 880 × 660, named "Fiote Castle", and the Castle `title` covering it, one group. The Area does
/// nothing to what is near it; in edit mode its outline and name show around the Castle.
pub(crate) fn placed(
    title: &str,
    settings: crate::saving::Settings,
) -> (Vec<NewItem>, lince_scene::Group) {
    use lince_workspace::areas::{Outline, Spec};
    let group = lince_scene::Group {
        pid: Pid::generate(),
        parent: None,
        name: Some(ENTRY.name.into()),
        orientation: None,
    };
    let mut spec = Spec::new(Outline::Square);
    spec.name = ENTRY.name.into();
    let mut area = new_placement(Content::Area, [0., 0.], SIZE, ENTRY.name);
    area.summary.colour = 0;
    area.group = Some(group.pid);
    let record = crate::areas::record_of(area.pid, &spec, SIZE);
    let mut castle = new_placement(Content::Native { kind: KIND.into() }, [0., 0.], SIZE, title);
    castle.group = Some(group.pid);
    let items = vec![
        NewItem {
            placement: area,
            area: Some(record),
            settings: crate::areas::settings_of(&spec),
        },
        NewItem {
            placement: castle,
            area: None,
            settings,
        },
    ];
    (items, group)
}
pub(crate) fn open(
    w: &mut World,
    record: &str,
    thread: &str,
    source: Option<&Text>,
    account: bool,
) {
    let mut settings = fields(record, thread);
    if account {
        settings.push(("fiote.open".into(), Value::Text("account".into())));
    }
    if let Some(cell) = source {
        settings.push((crate::practice::KEY.into(), Value::Text(cell.clone())));
    }
    let (items, group) = placed("Fiote", settings);
    store::add_grouped(w, items, vec![group], None);
}
pub fn install(w: &mut World, uids: Arc<Mutex<Interner>>, data: &Path) {
    login::install(w);
    w.set_ext(Rc::new(crate::canvas_host::balloon::LocalIds(uids.clone())));
    w.set_ext(Rc::new(lince_fiote_castle::session::Browser(Rc::new(move|w,url,status|{
        let host=url.strip_prefix("https://").or_else(||url.strip_prefix("http://"))
            .and_then(|s|s.split(['/', '?','#']).next()).filter(|host|!host.is_empty());
        if host.is_none() || url.len()>16_384 || url.chars().any(|c|c.is_control() || c.is_whitespace() || c=='\\') {
            w.set(status,"This sign-in address cannot be opened".into());return;
        }
        let poster=w.poster();let url=url.to_owned();
        let launched=std::thread::Builder::new().name("fiote-browser".into()).spawn(move||{
            let opened=std::process::Command::new("xdg-open").arg(url).stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s|s.success());
            poster.post(move|w|if w.rt.signal_alive(status.id){w.set(status,if opened {"Continue sign-in in the browser"}else{"Could not open the browser. Copy the private address to continue."}.into());});
        });
        if launched.is_err(){w.set(status,"Could not start the browser launcher".into());}
    }))));
    let records = uids.clone();
    w.set_ext(Rc::new(lince_boards::threads::AgentHost(Rc::new(
        move |w, item, record, thread| {
            let ids = records.lock().unwrap_or_else(PoisonError::into_inner);
            let uid = ids.uid(record)?;
            let thread = ids.uid(thread)?;
            let panel = Panel::new(w, item, uid, thread, uid);
            Some(Rc::new(ThreadAgent {
                panel,
                source: ids.source(record).cloned(),
            }))
        },
    ))));
    let ids = uids.clone();
    w.set_ext(Rc::new(lince_fiote_castle::session::Conversations(
        Rc::new(move |w, parent, item, uid, thread, changed, catalog| {
            let Some(view) = w.ext::<lince_component_hosts::ThreadsWithCatalog>() else {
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
            let catalog_ids = ids.clone();
            let catalog = Rc::new(move |w: &mut World| {
                let tabs = catalog(w);
                let mut ids = catalog_ids.lock().unwrap_or_else(PoisonError::into_inner);
                let mut intern = |id: &str| match &source {
                    Some(s) => ids.scoped_id(s, id),
                    None => ids.id(id),
                };
                tabs.into_iter()
                    .filter(|(t, ..)| nucleus::valid_uid(t, "r"))
                    .map(
                        |(thread, task, title, working)| lince_component_hosts::ConversationTab {
                            thread: intern(&thread),
                            task: nucleus::valid_uid(&task, "r").then(|| intern(&task)),
                            title,
                            working,
                        },
                    )
                    .collect()
            });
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
                catalog,
            );
        }),
    )));
    character::install(w, data);
    w.set_ext(Rc::new(lince_component_hosts::FioteBalloon(Rc::new(
        lince_fiote_castle::character::balloon,
    ))));
    w.set_ext(Rc::new(lince_component_hosts::FioteAppearance(Rc::new(
        lince_fiote_castle::character::Character::settings,
    ))));
    w.set_ext(Rc::new(lince_component_hosts::FioteControls(Rc::new(
        move |w, root, record| {
            let ids = uids.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(uid) = ids.uid(record).cloned() else {
                return;
            };
            let cell = ids.source(record).cloned();
            lince_controls::look::button(w, root, "Fiote", move |w| {
                open(w, &uid, "", cell.as_ref(), false);
            });
        },
    ))));
}
