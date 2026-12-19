//! The IDE (`lince-ide`) in the program, on the component seam (P-69, `store::COMPONENTS`): added
//! from the store, and saved with its project folders, its tabs and which one shows, autosave,
//! whether ignored files are listed, and each language's commands.
//!
//! **A folder and a tab are saved as their grant's source and their name** (`file:<token>`, or a
//! place inside a granted folder, which says nothing of the path), as the code editor saves a
//! picked file and the file explorer its roots. The grant itself lives in the backend: after a
//! restart it is there again only where the Program keeps grants (`grants`, P-39); any other tab
//! says its grant is gone, and the user closes it and opens the file again.
//!
//! **A tab may instead be a member of an open Ailuros project** (`ailuros:<project>/<path>`, "Edit
//! in IDE"): it has no grant, is read from and saved to the project's session, and after a restart
//! shows its text again once that project is open ([`open_tab`], [`follow`]).
//!
//! **The component is installed at its first item** (it needs the code editor's documents, which the
//! Program's components hold): a tab and an editor of its own on one file are one text.
//!
//! **A moved file keeps its tab**: the Program's "source-moved" (the file explorer moved or
//! renamed something) re-points the tabs at or under the old place.
//!
//! The IDE has no default elements.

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

/// The saved scene's kind of an IDE (`Content::Native`).
pub const KIND: &str = "ide.castle";
/// The workspace setting that says the IDE has seen it (it has no default elements).
pub const SEEDED: &str = "ide.seeded";

/// The settings of an IDE.
pub mod key {
    /// The project folders and the tabs, as JSON (`[{"source","name"}]`, at most 16 each).
    pub const ROOTS: &str = "ide.roots";
    pub const TABS: &str = "ide.tabs";
    /// The source of the tab that shows.
    pub const ACTIVE: &str = "ide.active";
    pub const IGNORED: &str = "ide.ignored";
    /// Autosave's seconds: 0, 2 or 5.
    pub const AUTOSAVE: &str = "ide.autosave";
    /// Each language's commands, as JSON (`{"rust":{"server":[..],"formatter":[..],"linter":[..]}}`).
    /// A saved key, kept as written ("tools" here are the language tools): saved workspaces hold it.
    pub const TOOLS: &str = "ide.tools";
    /// The embedded Explorer's width in px (its divider dragged; 180 to 600).
    pub const SIDEBAR: &str = "ide.sidebar";
}

/// The longest name kept.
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

/// A new IDE starts with no folders and no tabs.
pub fn starting_settings(_kind: &str) -> Settings {
    Vec::new()
}

/// What the program keeps of the IDE in Content (`World::ext`).
pub struct Installed {
    pub ide: Ide,
    /// What each IDE last saved, with the revision of its state it was read at: the reader runs
    /// at every turn's end, and builds its settings again only when the state moved.
    read: RefCell<HashMap<ItemId, (u64, Settings)>>,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ide::Installed").finish_non_exhaustive()
    }
}

/// Opens `source` (a project member's key, or a granted file) as a tab of the first IDE, or of a
/// new IDE Castle placed for it when there is none: the "Edit in IDE" route.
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

/// Every IDE showing a tab of `source` shows it: a selection made in another view is followed.
pub(crate) fn follow(w: &mut World, source: &str) {
    if let Some(i) = w.ext::<Installed>() {
        i.ide.follow(w, source);
    }
}

/// The installed component, installed now if this is its first item; `None` before the Program's
/// components are (their documents are the IDE's).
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

/// The `{"source","name"}` pairs of JSON `text`: one that does not read as a place with a name is
/// left out. A tab may also be a member of an Ailuros project (`ailuros:<project>/<path>`), read
/// from its session again when the project opens.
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

/// An IDE from its saved settings, its text in monospace face `face`: what does not read is left
/// out, and the limits hold.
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

/// The settings that save an IDE.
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

/// Declares item `item` of the IDE's kind, the placement `pid` with `settings`: its builder from
/// its settings, its state watched for saving; false for another kind (or before the Program's
/// components are installed).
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

/// Items removed: what the IDE kept for them goes.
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
