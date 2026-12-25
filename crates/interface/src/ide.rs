use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_ide::runs::place;
use lince_ide::{Ide, IdeDef, LangTools, MAX_ROOTS, MAX_TABS, Root, Tab};
use lince_scene::{Pid, SceneOp, Text, Value};

use crate::saving::Settings;

pub const KIND: &str = "ide.castle";
pub const SEEDED: &str = "ide.seeded";

pub mod key {
    pub const ROOTS: &str = "ide.roots";
    pub const TABS: &str = "ide.tabs";
    pub const ACTIVE: &str = "ide.active";
    pub const IGNORED: &str = "ide.ignored";
    pub const AUTOSAVE: &str = "ide.autosave";
    pub const TOOLS: &str = "ide.tools";
    pub const SIDEBAR: &str = "ide.sidebar";
}

const MAX_NAME_BYTES: usize = 255;

pub fn is_kind(kind: &str) -> bool {
    kind == KIND
}

pub fn is_default(_kind: &str) -> bool {
    false
}

pub fn seed_ops(_workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    Vec::new()
}

pub fn starting_settings(_kind: &str) -> Settings {
    Vec::new()
}

pub struct Installed {
    pub ide: Ide,
    read: RefCell<HashMap<ItemId, (u64, Settings)>>,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ide::Installed").finish_non_exhaustive()
    }
}

pub(crate) fn pending_files(w: &World) -> bool {
    w.ext::<crate::store::Placing>()
        .is_some_and(|p| !p.components.docs.pending_files().is_empty())
}

pub(crate) fn request_exit(w: &mut World, end: std::sync::mpsc::Sender<()>) {
    let Some(p) = w
        .ext::<crate::store::Placing>()
        .filter(|_| pending_files(w))
    else {
        let _ = end.send(());
        return;
    };
    let docs = p.components.docs.clone();
    p.workspace.ask_quit(
        w,
        Rc::new(move |w, save| {
            let files = docs.pending_files();
            if files.iter().any(|d| d.borrow().saving()) {
                w.notices
                    .push("Wait for the current save before quitting.".into());
                return;
            }
            let paths = files
                .iter()
                .filter_map(|doc| doc.borrow().file.clone())
                .collect();
            let end = end.clone();
            w.within(w.rt.root(), |w| {
                if save {
                    for doc in &files {
                        lince_components::editor::save(w, doc);
                    }
                }
                finish_exit(w, paths, end, save, 200);
            });
        }),
    );
}

fn discard_drafts(w: &mut World, mut files: Vec<Arc<str>>, end: std::sync::mpsc::Sender<()>) {
    let Some(file) = files.pop() else {
        let _ = end.send(());
        return;
    };
    let id = w.run(
        None,
        None,
        &lince_ide::runs::IdeRun::DraftDrop { file }.spec(),
    );
    w.on_run_end(id, move |w, state| {
        w.forget_run(id);
        if matches!(state, lince_content::runs::RunState::Done(_)) {
            discard_drafts(w, files, end);
        } else {
            w.notices
                .push("Could not discard the draft. Lince is still open.".into());
        }
    });
}

fn finish_exit(
    w: &mut World,
    paths: Vec<Arc<str>>,
    end: std::sync::mpsc::Sender<()>,
    save: bool,
    left: u32,
) {
    let idle = w
        .ext::<Installed>()
        .is_none_or(|i| i.ide.stop_pending_drafts(w));
    let pending = w
        .ext::<crate::store::Placing>()
        .map(|p| p.components.docs.pending_files())
        .unwrap_or_default();
    if idle && (!save || pending.is_empty()) {
        discard_drafts(w, paths, end);
    } else if left > 0 && (!idle || pending.iter().any(|d| d.borrow().saving())) {
        w.after(50_000_000, move |w| {
            finish_exit(w, paths, end, save, left - 1)
        });
    } else {
        w.notices
            .push("Some files remain unsaved. Resolve any conflicts before quitting.".into());
    }
}

pub(crate) fn open_tab(w: &mut World, source: &str, name: &str) {
    let Some(i) = installed(w) else {
        return w
            .notices
            .push(Arc::from("The IDE is not available here yet."));
    };
    let (source, name): (Arc<str>, Arc<str>) = (Arc::from(source), Arc::from(name));
    if let Some(item) = i.ide.items().into_iter().find(|item| !w.is_inert(*item))
        && i.ide.open_tab(w, item, source.clone(), name.clone())
    {
        return;
    }
    let def = IdeDef {
        tabs: vec![Tab {
            source: source.clone(),
            name,
        }],
        active: Some(source),
        ..IdeDef::default()
    };
    let placement = crate::adding::new_placement(
        lince_scene::Content::Native {
            kind: lince_scene::Text::from(KIND),
        },
        [0.0, 0.0],
        lince_ide::SIZE,
        "IDE Castle",
    );
    crate::store::add(
        w,
        vec![crate::adding::NewItem {
            placement,
            area: None,
            settings: ide_settings(&def),
        }],
    );
}

pub(crate) fn follow(w: &mut World, source: &str) {
    if let Some(i) = w.ext::<Installed>() {
        i.ide.follow(w, source);
    }
}

fn installed(w: &mut World) -> Option<Rc<Installed>> {
    if let Some(i) = w.ext::<Installed>() {
        return Some(i);
    }
    let docs = w.ext::<crate::store::Placing>()?.components.docs.clone();
    let i = Rc::new(Installed {
        ide: Ide::install(w, docs),
        read: RefCell::default(),
    });
    w.set_ext(i.clone());
    let (root, moved, ide) = (
        w.rt.root(),
        w.rt.event_name(lince_component_hosts::SOURCE_MOVED),
        i.ide.clone(),
    );
    w.within(root, |w| {
        w.listen(moved, move |w, msg| {
            if let Some(m) = msg
                .payload
                .downcast_ref::<lince_component_hosts::SourceMoved>()
            {
                ide.moved(w, &m.from, &m.to);
            }
        });
    });
    Some(i)
}

fn text<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a str> {
    settings
        .iter()
        .find(|(k, _)| &**k == key)
        .and_then(|(_, v)| {
            if let Value::Text(t) = v {
                Some(&**t)
            } else {
                None
            }
        })
}

fn pairs(text: Option<&str>, folder: bool) -> Vec<(Arc<str>, Arc<str>)> {
    text.and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|r| {
            let source = r
                .get("source")?
                .as_str()
                .filter(|s| {
                    if folder {
                        place::is_place(s) && place::rel_of(s).is_empty()
                    } else {
                        place::is_place(s) || lince_components::editor::is_project_member(s)
                    }
                })?;
            let name = r
                .get("name")?
                .as_str()
                .filter(|n| !n.is_empty() && n.len() <= MAX_NAME_BYTES)?;
            Some((Arc::from(source), Arc::from(name)))
        })
        .collect()
}

fn command(v: Option<&serde_json::Value>) -> Vec<Arc<str>> {
    v.and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|s| s.as_str().map(Arc::from)).collect())
        .unwrap_or_default()
}

pub fn ide_def(settings: &[(Text, Value)], face: u16) -> IdeDef {
    let roots: Vec<Root> = pairs(text(settings, key::ROOTS), true)
        .into_iter()
        .take(MAX_ROOTS)
        .map(|(source, name)| Root { source, name })
        .collect();
    let tabs: Vec<Tab> = pairs(text(settings, key::TABS), false)
        .into_iter()
        .take(MAX_TABS)
        .map(|(source, name)| Tab { source, name })
        .collect();
    let active = text(settings, key::ACTIVE)
        .filter(|a| tabs.iter().any(|t| &*t.source == *a))
        .map(Arc::from);
    let autosave = settings
        .iter()
        .find(|(k, _)| &**k == key::AUTOSAVE)
        .and_then(|(_, v)| {
            if let Value::Int(i) = v {
                Some(*i)
            } else {
                None
            }
        })
        .filter(|s| matches!(s, 2 | 5))
        .unwrap_or(0) as u16;
    let tools = text(settings, key::TOOLS)
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
        .iter()
        .map(|(language, t)| {
            (
                Arc::<str>::from(language.as_str()),
                LangTools {
                    server: command(t.get("server")),
                    formatter: command(t.get("formatter")),
                    linter: command(t.get("linter")),
                },
            )
        })
        .filter(|(language, t)| language.len() <= 64 && t.valid())
        .take(32)
        .collect();
    let sidebar = settings
        .iter()
        .find(|(k, _)| &**k == key::SIDEBAR)
        .and_then(|(_, v)| {
            if let Value::Int(i) = v {
                Some(*i)
            } else {
                None
            }
        })
        .filter(|w| (180..=600).contains(w))
        .unwrap_or(0) as u16;
    IdeDef {
        roots,
        tabs,
        active,
        ignored: settings
            .iter()
            .any(|(k, v)| &**k == key::IGNORED && matches!(v, Value::Bool(true))),
        autosave,
        tools,
        face,
        sidebar,
    }
}

fn json_text(v: &serde_json::Value) -> Value {
    Value::Text(Text::from(v.to_string().as_str()))
}

pub fn ide_settings(d: &IdeDef) -> Settings {
    let pair = |source: &str, name: &str| serde_json::json!({ "source": source, "name": name });
    let roots: Vec<serde_json::Value> = d.roots.iter().map(|r| pair(&r.source, &r.name)).collect();
    let tabs: Vec<serde_json::Value> = d.tabs.iter().map(|t| pair(&t.source, &t.name)).collect();
    let list = |c: &[Arc<str>]| {
        serde_json::Value::Array(
            c.iter()
                .map(|a| serde_json::Value::String(a.to_string()))
                .collect(),
        )
    };
    let tools: serde_json::Map<String, serde_json::Value> = d.tools.iter().map(|(l, t)| (l.to_string(), serde_json::json!({ "server": list(&t.server), "formatter": list(&t.formatter), "linter": list(&t.linter) }))).collect();
    let mut s = vec![
        (
            Text::from(key::ROOTS),
            json_text(&serde_json::Value::Array(roots)),
        ),
        (
            Text::from(key::TABS),
            json_text(&serde_json::Value::Array(tabs)),
        ),
    ];
    if let Some(a) = &d.active {
        s.push((Text::from(key::ACTIVE), Value::Text(Text::from(&**a))));
    }
    s.push((Text::from(key::IGNORED), Value::Bool(d.ignored)));
    s.push((Text::from(key::AUTOSAVE), Value::Int(i64::from(d.autosave))));
    s.push((
        Text::from(key::TOOLS),
        json_text(&serde_json::Value::Object(tools)),
    ));
    if d.sidebar != 0 {
        s.push((Text::from(key::SIDEBAR), Value::Int(i64::from(d.sidebar))));
    }
    s
}

pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let Some(i) = installed(w) else { return false };
    let def = ide_def(settings, w.mono_face);
    let (installed, declared) = (i.clone(), ide_settings(&def));
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w: &mut World, item| {
            let Some(revision) = installed.ide.revision(w, item) else {
                return declared.clone();
            };
            if let Some((r, s)) = installed.read.borrow().get(&item)
                && *r == revision
            {
                return s.clone();
            }
            let s = installed
                .ide
                .settings(w, item)
                .map_or_else(|| declared.clone(), |d| ide_settings(&d));
            installed
                .read
                .borrow_mut()
                .insert(item, (revision, s.clone()));
            s
        }),
    );
    w.add_item(item, title, i.ide.builder(def));
    true
}

pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    for &item in items {
        i.ide.close(w, item);
        i.read.borrow_mut().remove(&item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "file:0123456789abcdef0123456789abcdef";

    #[test]
    fn an_ide_comes_back_with_its_folders_tabs_and_commands() {
        let file: Arc<str> = place::join(ROOT, "src/main.rs");
        let d = IdeDef {
            roots: vec![Root {
                source: ROOT.into(),
                name: "lince \"x\"".into(),
            }],
            tabs: vec![
                Tab {
                    source: file.clone(),
                    name: "main.rs".into(),
                },
                Tab {
                    source: "file:fedcba9876543210fedcba9876543210".into(),
                    name: "notes.txt".into(),
                },
            ],
            active: Some(file),
            ignored: true,
            autosave: 5,
            tools: vec![(
                "rust".into(),
                LangTools {
                    server: vec!["rust-analyzer".into()],
                    formatter: vec!["rustfmt".into(), "--emit".into(), "stdout".into()],
                    linter: Vec::new(),
                },
            )],
            face: 3,
            sidebar: 320,
        };
        assert_eq!(ide_def(&ide_settings(&d), 3), d);
        assert_eq!(
            ide_def(&[], 3),
            IdeDef {
                face: 3,
                ..Default::default()
            }
        );
        assert_eq!(
            ide_def(&[(Text::from(key::AUTOSAVE), Value::Int(7))], 0).autosave,
            0
        );
        let bad = serde_json::json!([{ "source": "/etc", "name": "etc" }, { "source": format!("{ROOT}/src"), "name": "src" }, { "source": ROOT, "name": "Kept" }]).to_string();
        let got = ide_def(
            &[
                (
                    Text::from(key::ROOTS),
                    Value::Text(Text::from(bad.as_str())),
                ),
                (Text::from(key::TABS), Value::Text(Text::from(bad.as_str()))),
                (Text::from(key::ACTIVE), Value::Text(Text::from("/etc"))),
            ],
            0,
        );
        assert_eq!(
            got.roots,
            vec![Root {
                source: ROOT.into(),
                name: "Kept".into()
            }]
        );
        assert_eq!(got.tabs.len(), 2);
        assert_eq!(got.active, None);
        let many: Vec<serde_json::Value> = (0..40).map(|i| serde_json::json!({ "source": format!("file:{i:032x}"), "name": format!("f{i}") })).collect();
        let got = ide_def(
            &[(
                Text::from(key::TABS),
                Value::Text(Text::from(
                    serde_json::Value::Array(many).to_string().as_str(),
                )),
            )],
            0,
        );
        assert_eq!(got.tabs.len(), MAX_TABS);
        assert!(is_kind(KIND) && !is_kind("editor") && !is_default(KIND));
    }
}
