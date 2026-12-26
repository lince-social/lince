use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use lince_content::reactive::RtExt;
use lince_content::vocab::DragBytes;
use lince_content::vocab::ItemId;
use lince_content::vocab::{FileGrant, FileMode, FileScope};
use lince_content::world::{ShellEvent, World};
use lince_files::command::{self, CommandDef};
use lince_files::document::{self, DocumentDef, Place};
use lince_files::drop::{self, Choice, Dropped, PlaceDropped, Shape};
use lince_files::explorer::{self, ExplorerDef, OpenFile, Root};
use lince_files::operation::{self, OperationDef};
use lince_files::runs::place;
use lince_files::{Files, Kind};
use lince_scene::{Content, Pid, SceneOp, Text, Value};
use lince_workspace::model::Op;
use lince_workspace::palette;

use crate::adapter::rows::Interner;
use crate::adding::NewItem;
use crate::saving::Settings;

pub const EXPLORER: &str = "files.explorer";
pub const OPERATION: &str = "files.operation";
pub const COMMAND: &str = "files.command";
pub const DOCUMENT: &str = "files.document";
pub const SEEDED: &str = "files.seeded";

pub mod key {
    pub const ROOTS: &str = "explorer.roots";
    pub const GRID: &str = "explorer.grid";
    pub const IGNORED: &str = "explorer.ignored";
    pub const RECORD: &str = "record.id";
    pub const UID: &str = "record.uid";
    pub const CWD: &str = "command.cwd";
    pub const SHOW_OUTPUT: &str = "command.show-output";
    pub const AREA: &str = "command.area";
    pub const DOC_SOURCE: &str = "document.source";
    pub const DOC_PLACES: &str = "document.places";
    pub const DOC_ZOOM: &str = "document.zoom";
}

pub const DROP_REQUESTER: ItemId = 0xFFFF_FF00;
const EDITOR_SIZE: [f32; 2] = [760.0, 560.0];
const MAX_NAME_BYTES: usize = 255;

pub fn is_kind(kind: &str) -> bool {
    kind == EXPLORER || kind == OPERATION || kind == COMMAND || kind == DOCUMENT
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
    pub files: Files,
    uids: Arc<Mutex<Interner>>,
    saved: RefCell<HashMap<ItemId, (u64, Text)>>,
    areas: RefCell<HashMap<ItemId, Pid>>,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("files::Installed").finish_non_exhaustive()
    }
}

pub fn install(w: &mut World, uids: Arc<Mutex<Interner>>) -> Rc<Installed> {
    let files = Files::install(w);
    files.set_commands(operation::Commands {
        list: Rc::new(list_commands),
        run: Rc::new(run_command),
    });
    files.set_command_close(Rc::new(close_command));
    files.set_command_resized(Rc::new(follow_command));
    let installed = Rc::new(Installed {
        files,
        uids,
        saved: RefCell::default(),
        areas: RefCell::default(),
    });
    w.set_ext(installed.clone());
    w.set_ext(Rc::new(lince_component_hosts::CommandSource(Rc::new(
        |w, parent, record, height, raw| {
            if let Some(p) = w.ext::<crate::store::Placing>() {
                lince_ide::command::tools(w, parent, record, &p.components.docs, height, raw);
            } else {
                raw(w, parent);
            }
        },
    ))));
    w.set_ext(Rc::new(lince_components::editor::GrantedFile(Rc::new(
        project_first,
    ))));
    let root = w.rt.root();
    let open = w.rt.event_name(explorer::OPEN_FILE);
    let place = w.rt.event_name(drop::PLACE_DROPPED);
    let extract = w.rt.event_name(explorer::EXTRACT);
    w.within(root, |w| {
        w.listen(open, |w, msg| {
            if let Some(file) = msg.payload.downcast_ref::<OpenFile>() {
                open_file(w, file);
            }
        });
        w.listen(place, |w, msg| {
            if let Some(choice) = msg.payload.downcast_ref::<PlaceDropped>() {
                place_dropped(w, choice);
            }
        });
        w.listen(extract, |w, msg| {
            if let Some(def) = msg.payload.downcast_ref::<ExplorerDef>() {
                let placement = crate::adding::new_placement(
                    Content::Native {
                        kind: Text::from(EXPLORER),
                    },
                    [0.0, 0.0],
                    explorer::SIZE,
                    "File Explorer Castle",
                );
                crate::store::add(
                    w,
                    vec![NewItem {
                        placement,
                        area: None,
                        settings: explorer_settings(def),
                    }],
                );
            }
        });
        w.on_shell(Rc::new(|w: &mut World, ev: &ShellEvent| match ev {
            ShellEvent::FileGranted { item, grants } if *item == DROP_REQUESTER => {
                let at = crate::sands::take_outside_drop(w);
                if let Some(g) = grants.first() {
                    dropped(
                        w,
                        Dropped::File {
                            place: Arc::from(&*g.source),
                            name: Arc::from(&*g.name),
                        },
                        at,
                    );
                }
            }
            ShellEvent::FileRefused { item, reason } if *item == DROP_REQUESTER => {
                crate::sands::take_outside_drop(w);
                w.notices.push(Arc::from(&**reason));
            }
            ShellEvent::Dropped { at, data, .. } if at.over_item.is_none() => {
                let what = data.iter().find_map(|d| match &d.data {
                    DragBytes::Grant(source) => Some(Dropped::File {
                        place: Arc::from(&**source),
                        name: Arc::from(place::name_of(source)),
                    }),
                    DragBytes::Bytes(bytes) if d.mime.starts_with("text/plain") => {
                        std::str::from_utf8(bytes)
                            .ok()
                            .and_then(|t| drop::text(t).ok())
                            .map(Dropped::Text)
                    }
                    DragBytes::Bytes(_) => None,
                });
                if let Some(what) = what {
                    dropped(w, what, Some(at.world));
                }
            }
            _ => {}
        }));
    });
    installed
}

fn dropped(w: &mut World, what: Dropped, at: Option<[f64; 2]>) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let workspace = w
        .ext::<crate::store::Placing>()
        .map_or(0, |p| p.canvas.get());
    if let Err(why) = i.files.dropped(w, workspace, what, at) {
        w.notices.push(Arc::from(why));
    }
}

#[cfg(target_os = "linux")]
pub fn drag_over(w: &mut World, on: bool) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let workspace = w
        .ext::<crate::store::Placing>()
        .map_or(0, |p| p.canvas.get());
    i.files.drag_over(w, workspace, on);
}

pub fn canvas_drop(w: &mut World, mime: &str, bytes: &[u8]) {
    let at = crate::sands::take_outside_drop(w);
    let textual = mime.starts_with("text/") || matches!(mime, "UTF8_STRING" | "STRING" | "TEXT");
    let what = if textual {
        let Ok(t) = std::str::from_utf8(bytes) else {
            return w
                .notices
                .push(Arc::from("Drop nonempty UTF-8 text of at most 16 KiB."));
        };
        let first = t
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .unwrap_or("");
        match drop::link(first) {
            Ok(url) if mime.eq_ignore_ascii_case("text/uri-list") || t.trim() == first => {
                Dropped::Link(url)
            }
            _ if mime.eq_ignore_ascii_case("text/uri-list") => {
                return w
                    .notices
                    .push(Arc::from("Drop a local file or an HTTP(S) link."));
            }
            _ => match drop::text(t) {
                Ok(text) => Dropped::Text(text),
                Err(why) => return w.notices.push(Arc::from(why)),
            },
        }
    } else {
        match drop::mime_extension(mime) {
            Some(extension) => Dropped::File {
                place: Arc::from(""),
                name: Arc::from(format!("dropped.{extension}")),
            },
            None => {
                return w
                    .notices
                    .push(Arc::from("No Sand accepts what was dropped."));
            }
        }
    };
    dropped(w, what, at);
}

fn place_dropped(w: &mut World, choice: &PlaceDropped) {
    match (&choice.what, choice.choice) {
        (Dropped::File { place, name }, Choice::Project) if !place.is_empty() => {
            open_ailuros(
                w,
                place,
                name,
                choice.at,
                crate::driver::ailuros_project::opening::chosen,
            );
        }
        (Dropped::File { place, name }, Choice::Show(Shape::Document))
        | (Dropped::File { place, name }, Choice::Show(Shape::Text))
            if !place.is_empty() =>
        {
            let as_document = choice.choice == Choice::Show(Shape::Document);
            let (kind, size, key) = if as_document {
                (DOCUMENT, document::SIZE, key::DOC_SOURCE)
            } else {
                ("editor", EDITOR_SIZE, crate::store::EDITOR_SOURCE)
            };
            let placement = crate::adding::new_placement(
                Content::Native {
                    kind: Text::from(kind),
                },
                [0.0, 0.0],
                size,
                name,
            );
            crate::store::add_at(
                w,
                vec![NewItem {
                    placement,
                    area: None,
                    settings: vec![(Text::from(key), Value::Text(Text::from(&**place)))],
                }],
                choice.at,
            );
        }
        (Dropped::Link(url), Choice::Show(Shape::Document)) => {
            let placement = crate::adding::new_placement(
                Content::Native {
                    kind: Text::from(DOCUMENT),
                },
                [0.0, 0.0],
                document::SIZE,
                "Document",
            );
            crate::store::add_at(
                w,
                vec![NewItem {
                    placement,
                    area: None,
                    settings: vec![(Text::from(key::DOC_SOURCE), Value::Text(Text::from(&**url)))],
                }],
                choice.at,
            );
        }
        (Dropped::Text(text), Choice::EditableText)
        | (Dropped::Link(text), Choice::EditableText) => {
            crate::sands::text_sand(w, text, choice.at)
        }
        (Dropped::File { place, .. }, Choice::EditableText) if !place.is_empty() => {
            let id = w.fetch(place, 1 << 20);
            let root = w.rt.root();
            let done = std::cell::Cell::new(false);
            let at = choice.at;
            w.within(root, |w| {
                w.effect(move |w| {
                    if done.get() {
                        return;
                    }
                    let Some(got) = w.fetched(id) else { return };
                    done.set(true);
                    w.untrack(|w| match got.as_deref().map(std::str::from_utf8) {
                        Ok(Ok(text)) => crate::sands::text_sand(w, text, at),
                        Ok(Err(_)) => w.notices.push(Arc::from("This file is not UTF-8 text")),
                        Err(why) => w.notices.push(why.clone()),
                    });
                });
            });
        }
        _ => {}
    }
}

type ProjectSettings = fn(&str, &str) -> Vec<(Text, Value)>;

fn open_ailuros(
    w: &mut World,
    place: &str,
    name: &str,
    at: Option<[f64; 2]>,
    settings: ProjectSettings,
) {
    if let Some(item) = ailuros_item(place, name, settings) {
        crate::store::add_at(w, vec![item], at);
    }
}

fn offers_project(grant: &FileGrant) -> bool {
    grant.scope == FileScope::File
        && grant.mode != FileMode::Create
        && place::is_place(&grant.source)
        && drop::is_project(&grant.name)
}

fn project_first(
    w: &mut World,
    grant: &FileGrant,
    as_text: lince_components::editor::AsText,
) -> bool {
    if !offers_project(grant) {
        return false;
    }
    crate::driver::ailuros_project::keep_as_text(w, &grant.source, as_text);
    open_ailuros(
        w,
        &grant.source,
        &grant.name,
        None,
        crate::driver::ailuros_project::offered,
    );
    true
}

fn ailuros_item(place: &str, name: &str, settings: ProjectSettings) -> Option<NewItem> {
    if !place::is_place(place) {
        return None;
    }
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(crate::driver::ailuros_project::ENTRY.kind),
        },
        [0.0, 0.0],
        crate::driver::ailuros_project::ENTRY.size,
        name,
    );
    Some(NewItem {
        placement,
        area: None,
        settings: settings(place, name),
    })
}

fn open_file(w: &mut World, file: &OpenFile) {
    if !place::is_place(&file.place) {
        return;
    }
    if drop::is_project(&file.name) {
        open_ailuros(
            w,
            &file.place,
            &file.name,
            None,
            crate::driver::ailuros_project::offered,
        );
        return;
    }
    let lower = file.name.to_ascii_lowercase();
    if lower.ends_with(".pdf") || lower.ends_with(".epub") {
        let placement = crate::adding::new_placement(
            Content::Native {
                kind: Text::from(DOCUMENT),
            },
            [0.0, 0.0],
            document::SIZE,
            &file.name,
        );
        let settings = vec![(
            Text::from(key::DOC_SOURCE),
            Value::Text(Text::from(&*file.place)),
        )];
        crate::store::add(
            w,
            vec![NewItem {
                placement,
                area: None,
                settings,
            }],
        );
        return;
    }
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from("editor"),
        },
        [0.0, 0.0],
        EDITOR_SIZE,
        &file.name,
    );
    let settings = vec![(
        Text::from(crate::store::EDITOR_SOURCE),
        Value::Text(Text::from(&*file.place)),
    )];
    crate::store::add(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings,
        }],
    );
}

fn list_commands(w: &mut World) -> Vec<operation::Command> {
    let Some(p) = w.ext::<crate::store::Placing>() else {
        return Vec::new();
    };
    let m = p.workspace.model();
    let (commands, pages) = (w.get(m.commands), w.get(m.lesson_pages));
    palette::suggest("/", &Vec::new(), &commands, &pages)
        .into_iter()
        .map(|s| operation::Command {
            path: s.text,
            row: s.row,
        })
        .collect()
}

fn run_command(w: &mut World, path: &str) -> Result<(), Arc<str>> {
    let p = w
        .ext::<crate::store::Placing>()
        .ok_or_else(|| Arc::<str>::from(operation::EXACT))?;
    let m = p.workspace.model();
    if let Some((_, _, tab)) = palette::COMMANDS.iter().find(|(c, _, _)| *c == path) {
        w.set(p.workspace.panel_state().tab, *tab);
        w.set_edit_mode(true);
        return Ok(());
    }
    if let Some(&(_, _, _, id)) = palette::STAGE_COMMANDS.iter().find(|(c, ..)| *c == path) {
        w.stage_command(id);
        return Ok(());
    }
    if let Some(page) = path.strip_prefix(palette::PRACTICE)
        && w.with(m.lesson_pages, |pages| {
            pages.iter().any(|l| *l.page == *page)
        })
    {
        m.push(Op::Tutorial(lince_workspace::tutorial::TutorialOp::Start {
            page: page.into(),
            mode: lince_workspace::tutorial::Mode::Free,
        }));
        return Ok(());
    }
    let commands = w.peek(m.commands).unwrap_or_default();
    match commands.iter().find(|c| *c.path == *path) {
        Some(c) => match &c.unavailable {
            None => {
                m.push(Op::RunCommand(c.path.clone()));
                Ok(())
            }
            Some(reason) => Err(reason.clone()),
        },
        None => Err(Arc::from(operation::EXACT)),
    }
}

fn int(settings: &[(Text, Value)], key: &str) -> Option<i64> {
    settings
        .iter()
        .find(|(k, _)| &**k == key)
        .and_then(|(_, v)| {
            if let Value::Int(i) = v {
                Some(*i)
            } else {
                None
            }
        })
}

fn record_of(uids: &Mutex<Interner>, settings: &[(Text, Value)]) -> Option<(u64, Option<Text>)> {
    match settings
        .iter()
        .find(|(k, _)| &**k == key::UID)
        .and_then(|(_, v)| {
            if let Value::Text(t) = v {
                Some(t)
            } else {
                None
            }
        })
        .filter(|t| !t.is_empty())
    {
        Some(uid) => Some((
            uids.lock().unwrap_or_else(PoisonError::into_inner).id(uid),
            Some(uid.clone()),
        )),
        None => int(settings, key::RECORD).map(|r| (r as u64, None)),
    }
}

fn uid_of(i: &Installed, item: ItemId, record: u64) -> Option<Text> {
    if let Some((r, uid)) = i.saved.borrow().get(&item)
        && *r == record
    {
        return Some(uid.clone());
    }
    let uid = i
        .uids
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .uid(record)
        .cloned()?;
    i.saved.borrow_mut().insert(item, (record, uid.clone()));
    Some(uid)
}

pub fn command_def(
    settings: &[(Text, Value)],
    record: Option<u64>,
    sub: lince_content::bus::SubId,
) -> CommandDef {
    let mut d = CommandDef::new(record, sub);
    if let Some(cwd) = text(settings, key::CWD).filter(|c| c.len() <= command::MAX_CWD_BYTES) {
        d.cwd = Arc::from(cwd);
    }
    d.show_output = !settings
        .iter()
        .any(|(k, v)| &**k == key::SHOW_OUTPUT && matches!(v, Value::Bool(false)));
    d
}

pub fn command_settings(d: &CommandDef, uid: Option<&Text>) -> Settings {
    let mut s = Vec::new();
    if let Some(r) = d.record {
        s.push((Text::from(key::RECORD), Value::Int(r as i64)));
        if let Some(uid) = uid {
            s.push((Text::from(key::UID), Value::Text(uid.clone())));
        }
    }
    s.push((Text::from(key::CWD), Value::Text(Text::from(&*d.cwd))));
    s.push((Text::from(key::SHOW_OUTPUT), Value::Bool(d.show_output)));
    s
}

const MAX_SOURCE_BYTES: usize = 8192;
const MAX_PLACES_BYTES: usize = 1 << 20;

pub fn document_def(settings: &[(Text, Value)]) -> DocumentDef {
    let source = text(settings, key::DOC_SOURCE)
        .filter(|s| s.len() <= MAX_SOURCE_BYTES && !s.contains('\0'))
        .unwrap_or("");
    let places = text(settings, key::DOC_PLACES)
        .filter(|t| t.len() <= MAX_PLACES_BYTES)
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|p| {
            let source = p
                .get("source")?
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= MAX_SOURCE_BYTES)?;
            let number = |k: &str| {
                p.get(k)
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
            };
            Some((
                Arc::<str>::from(source),
                Place {
                    section: number("section")?,
                    strip: number("strip").unwrap_or(0),
                    pages: p
                        .get("pages")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                },
            ))
        })
        .collect::<Vec<_>>();
    let places = places[places.len().saturating_sub(document::MAX_PLACES)..].to_vec();
    let zoom = match settings.iter().find(|(k, _)| &**k == key::DOC_ZOOM) {
        Some((_, Value::Float(z)))
            if z.is_finite()
                && (f64::from(document::ZOOM[0])..=f64::from(document::ZOOM[1])).contains(z) =>
        {
            *z as f32
        }
        _ => 1.0,
    };
    DocumentDef {
        source: Arc::from(source),
        places,
        zoom,
    }
}

pub fn document_settings(d: &DocumentDef) -> Settings {
    let places: Vec<serde_json::Value> = d.places.iter().map(|(s, p)| serde_json::json!({ "source": &**s, "section": p.section, "strip": p.strip, "pages": p.pages })).collect();
    vec![
        (
            Text::from(key::DOC_SOURCE),
            Value::Text(Text::from(&*d.source)),
        ),
        (
            Text::from(key::DOC_PLACES),
            Value::Text(Text::from(
                serde_json::to_string(&places).unwrap_or_default().as_str(),
            )),
        ),
        (Text::from(key::DOC_ZOOM), Value::Float(f64::from(d.zoom))),
    ]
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

fn flag(settings: &[(Text, Value)], key: &str) -> bool {
    settings
        .iter()
        .any(|(k, v)| &**k == key && matches!(v, Value::Bool(true)))
}

pub fn explorer_def(settings: &[(Text, Value)]) -> ExplorerDef {
    let roots = text(settings, key::ROOTS)
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|r| {
            let source = r
                .get("source")?
                .as_str()
                .filter(|s| place::is_place(s) && place::rel_of(s).is_empty())?;
            let name = r
                .get("name")?
                .as_str()
                .filter(|n| !n.is_empty() && n.len() <= MAX_NAME_BYTES)?;
            Some(Root {
                source: Arc::from(source),
                name: Arc::from(name),
            })
        })
        .take(explorer::MAX_ROOTS)
        .collect();
    ExplorerDef {
        roots,
        grid: flag(settings, key::GRID),
        ignored: flag(settings, key::IGNORED),
    }
}

pub fn explorer_settings(d: &ExplorerDef) -> Settings {
    let roots: Vec<serde_json::Value> = d
        .roots
        .iter()
        .map(|r| serde_json::json!({ "source": &*r.source, "name": &*r.name }))
        .collect();
    vec![
        (
            Text::from(key::ROOTS),
            Value::Text(Text::from(
                serde_json::to_string(&roots).unwrap_or_default().as_str(),
            )),
        ),
        (Text::from(key::GRID), Value::Bool(d.grid)),
        (Text::from(key::IGNORED), Value::Bool(d.ignored)),
    ]
}

fn settings_of(kind: &Kind, uid: Option<&Text>) -> Settings {
    match kind {
        Kind::Explorer(d) => explorer_settings(d),
        Kind::Operation(_) => Vec::new(),
        Kind::Command(d) => command_settings(d, uid),
        Kind::Document(d) => document_settings(d),
    }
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
    let Some(i) = w.ext::<Installed>() else {
        return false;
    };
    let declared = match kind {
        EXPLORER => Kind::Explorer(explorer_def(settings)),
        OPERATION => Kind::Operation(OperationDef { sub: w.own_sub() }),
        COMMAND => {
            let record = record_of(&i.uids, settings);
            if let Some((r, Some(uid))) = &record {
                i.saved.borrow_mut().insert(item, (*r, uid.clone()));
            }
            if let Some(area) =
                text(settings, key::AREA).and_then(|t| u128::from_str_radix(t, 16).ok())
            {
                i.areas.borrow_mut().insert(item, Pid(area));
            }
            Kind::Command(command_def(settings, record.map(|(r, _)| r), w.own_sub()))
        }
        DOCUMENT => Kind::Document(document_def(settings)),
        _ => return false,
    };
    let (installed, kept) = (i.clone(), declared.clone());
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w: &mut World, item| {
            let kind = installed
                .files
                .settings(w, item)
                .unwrap_or_else(|| kept.clone());
            let uid = match &kind {
                Kind::Command(CommandDef {
                    record: Some(r), ..
                }) => uid_of(&installed, item, *r),
                _ => None,
            };
            let mut settings = settings_of(&kind, uid.as_ref());
            if let Some(area) = installed.areas.borrow().get(&item) {
                settings.push((Text::from(key::AREA), area_text(*area)));
            }
            settings
        }),
    );
    w.add_item(item, title, i.files.builder(declared));
    true
}

pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    for &item in items {
        i.files.close(w, item);
        i.saved.borrow_mut().remove(&item);
        i.areas.borrow_mut().remove(&item);
    }
}

const COMMAND_NAME: &str = "Command Castle";

fn area_text(pid: Pid) -> Value {
    Value::Text(Text::from(format!("{:032x}", pid.0).as_str()))
}

pub(crate) fn placed(title: &str, mut settings: Settings) -> (Vec<NewItem>, lince_scene::Group) {
    use lince_workspace::areas::{Outline, Spec};
    let group = lince_scene::Group {
        pid: Pid::generate(),
        parent: None,
        name: Some(COMMAND_NAME.into()),
        orientation: None,
    };
    let mut spec = Spec::new(Outline::Square);
    spec.name = COMMAND_NAME.into();
    let mut area =
        crate::adding::new_placement(Content::Area, [0.0, 0.0], command::SIZE, COMMAND_NAME);
    area.summary.colour = 0;
    area.group = Some(group.pid);
    let record = crate::areas::record_of(area.pid, &spec, command::SIZE);
    settings.retain(|(k, _)| &**k != key::AREA);
    settings.push((Text::from(key::AREA), area_text(area.pid)));
    let mut castle = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(COMMAND),
        },
        [0.0, 0.0],
        command::SIZE,
        title,
    );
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

pub fn add_command(w: &mut World, title: &str, settings: Settings) -> bool {
    let (items, group) = placed(title, settings);
    crate::store::add_grouped(w, items, vec![group], None)
}

fn close_command(w: &mut World, item: ItemId) {
    let area = w
        .ext::<Installed>()
        .and_then(|i| i.areas.borrow().get(&item).copied());
    w.remove(&[item]);
    crate::store::forget(w, &[item]);
    let Some(area) = area else { return };
    let Some(adder) = w
        .ext::<crate::store::Placing>()
        .and_then(|p| p.adder.clone())
    else {
        return;
    };
    let areas: Vec<ItemId> = crate::areas::install(w)
        .all()
        .iter()
        .map(|e| e.item)
        .collect();
    let poster = w.poster();
    adder.pids(
        areas.clone(),
        Box::new(move |pids| {
            if let Some(found) = pids.iter().position(|p| *p == Some(area)).map(|k| areas[k]) {
                poster.post(move |w: &mut World| {
                    w.remove(&[found]);
                    crate::store::forget(w, &[found]);
                });
            }
        }),
    );
}

fn follow_command(w: &mut World, item: ItemId) {
    let Some(area) = w
        .ext::<Installed>()
        .and_then(|i| i.areas.borrow().get(&item).copied())
    else {
        return;
    };
    let Some(adder) = w
        .ext::<crate::store::Placing>()
        .and_then(|p| p.adder.clone())
    else {
        return;
    };
    let areas: Vec<ItemId> = crate::areas::install(w)
        .all()
        .iter()
        .map(|e| e.item)
        .collect();
    let follower = adder.clone();
    adder.pids(
        areas.clone(),
        Box::new(move |pids| {
            if let Some(found) = pids.iter().position(|p| *p == Some(area)).map(|k| areas[k]) {
                follower.follow(item, found);
            }
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "file:0123456789abcdef0123456789abcdef";

    #[test]
    fn an_explorers_roots_and_view_round_trip() {
        let d = ExplorerDef {
            roots: vec![Root {
                source: ROOT.into(),
                name: "Projects \"x\"".into(),
            }],
            grid: true,
            ignored: false,
        };
        assert_eq!(explorer_def(&explorer_settings(&d)), d, "FE60");
        assert_eq!(explorer_def(&[]), ExplorerDef::default(), "a new explorer");
        let bad = serde_json::json!([{ "source": "/etc", "name": "etc" }, { "source": format!("{ROOT}/src"), "name": "src" }, { "source": ROOT, "name": "" }, { "source": ROOT, "name": "Kept" }]).to_string();
        let got = explorer_def(&[(
            Text::from(key::ROOTS),
            Value::Text(Text::from(bad.as_str())),
        )]);
        assert_eq!(
            got.roots,
            vec![Root {
                source: ROOT.into(),
                name: "Kept".into()
            }]
        );
        assert!(
            explorer_def(&[(Text::from(key::ROOTS), Value::Text(Text::from("not json")))])
                .roots
                .is_empty()
        );
        let many: Vec<serde_json::Value> = (0..40).map(|i| serde_json::json!({ "source": format!("file:{i:032x}"), "name": format!("r{i}") })).collect();
        let got = explorer_def(&[(
            Text::from(key::ROOTS),
            Value::Text(Text::from(
                serde_json::Value::Array(many).to_string().as_str(),
            )),
        )]);
        assert_eq!(got.roots.len(), explorer::MAX_ROOTS);
        assert!(
            is_kind(EXPLORER)
                && is_kind(OPERATION)
                && is_kind(COMMAND)
                && !is_kind("editor")
                && !is_default(EXPLORER)
        );
    }

    #[test]
    fn an_opened_or_dropped_project_places_the_castle_with_its_place_offered() {
        let place = format!("{ROOT}/Head.ailuros");
        let item = ailuros_item(&place, "Head.ailuros", crate::driver::ailuros_project::offered)
            .expect("a granted place");
        assert_eq!(
            item.placement.content,
            Content::Native {
                kind: Text::from(crate::driver::ailuros_project::ENTRY.kind)
            }
        );
        let (pending, name, source) = crate::driver::ailuros_project::kept_of(&item.settings);
        assert_eq!(pending.as_deref(), Some(place.as_str()));
        assert_eq!(name.as_deref(), Some("Head.ailuros"));
        assert_eq!(source, None, "offered, not opened: nothing is read before the choice");
        let dropped = ailuros_item(
            &place,
            "Head.ailuros",
            crate::driver::ailuros_project::opening::chosen,
        )
        .expect("a granted place");
        let (pending, name, source) = crate::driver::ailuros_project::kept_of(&dropped.settings);
        assert_eq!(pending, None, "the drop chooser already asked");
        assert_eq!(source.as_deref(), Some(place.as_str()));
        assert_eq!(name.as_deref(), Some("Head.ailuros"));
        assert!(
            ailuros_item(
                "/home/someone/Head.ailuros",
                "Head.ailuros",
                crate::driver::ailuros_project::offered
            )
            .is_none()
        );
        let (_, offers) = drop::offers(
            &Dropped::File {
                place: Arc::from(place.as_str()),
                name: Arc::from("Head.ailuros"),
            },
            true,
            true,
        );
        assert_eq!(offers[0].1, Choice::Project);
        assert!(drop::is_project("HEAD.AILUROS"));
    }

    #[test]
    fn ordinary_text_pdf_image_and_model_drops_never_reach_the_project_opener() {
        for (name, first) in [
            ("notes.txt", Shape::Text),
            ("paper.pdf", Shape::Document),
            ("photo.png", Shape::Image),
            ("room.glb", Shape::Model),
            ("Head.ailuros.txt", Shape::Text),
        ] {
            let (_, offered) = drop::offers(
                &Dropped::File {
                    place: Arc::from(format!("{ROOT}/{name}").as_str()),
                    name: Arc::from(name),
                },
                true,
                true,
            );
            assert_eq!(offered.first().map(|o| o.1), Some(Choice::Show(first)), "{name}");
            assert!(
                offered.iter().all(|o| o.1 != Choice::Project),
                "{name} is never offered as a project"
            );
            assert!(!drop::is_project(name), "{name} opens in its own element");
        }
        for project in ["Head.ailuros", "Head.AILUROS"] {
            assert!(drop::is_project(project), "{project}");
        }
        assert!(!drop::is_project("ailuros"));
    }

    #[test]
    fn a_project_granted_to_an_editor_is_offered_the_project_first_and_text_is_not() {
        let grant = |source: &str, name: &str, mode, scope| FileGrant {
            source: source.into(),
            name: name.into(),
            mode,
            scope,
        };
        let (file, read) = (FileScope::File, FileMode::Read);
        assert!(offers_project(&grant(ROOT, "Head.ailuros", read, file)));
        assert!(offers_project(&grant(
            ROOT,
            "HEAD.AILUROS",
            FileMode::ReadWrite,
            file
        )));
        assert!(!offers_project(&grant(ROOT, "notes.txt", read, file)));
        assert!(!offers_project(&grant(ROOT, "Head.ailuros.txt", read, file)));
        assert!(!offers_project(&grant(
            ROOT,
            "Head.ailuros",
            FileMode::Create,
            file
        )));
        assert!(!offers_project(&grant(
            ROOT,
            "Head.ailuros",
            read,
            FileScope::Folder
        )));
        assert!(!offers_project(&grant(
            "/home/someone/Head.ailuros",
            "Head.ailuros",
            read,
            file
        )));
    }

    #[test]
    fn a_command_castle_comes_back_with_its_command_and_settings() {
        let uids = Mutex::new(Interner::default());
        let id = uids.lock().expect("interner").id("r_cmd");
        let mut d = CommandDef::new(Some(id), 4);
        d.cwd = "~/work".into();
        d.show_output = false;
        let saved = command_settings(&d, Some(&Text::from("r_cmd")));
        let later = Mutex::new(Interner::default());
        let record = record_of(&later, &saved);
        assert_eq!(record, Some((id, Some(Text::from("r_cmd")))));
        assert_eq!(
            later.lock().expect("interner").uid(id).map(|u| &**u),
            Some("r_cmd")
        );
        assert_eq!(command_def(&saved, record.map(|(r, _)| r), 4), d, "CC40");
        assert_eq!(command_def(&[], None, 4), CommandDef::new(None, 4));
        let v = DocumentDef {
            source: "file:0123456789abcdef0123456789abcdef/book.pdf".into(),
            places: vec![(
                "file:0123456789abcdef0123456789abcdef/book.pdf".into(),
                Place {
                    section: 41,
                    strip: 2,
                    pages: true,
                },
            )],
            zoom: 1.5,
        };
        assert_eq!(document_def(&document_settings(&v)), v);
        assert_eq!(
            document_def(&[(Text::from(key::DOC_ZOOM), Value::Float(9.0))]),
            DocumentDef::default()
        );
        let long = "x".repeat(command::MAX_CWD_BYTES + 1);
        assert_eq!(
            &*command_def(
                &[(Text::from(key::CWD), Value::Text(Text::from(long.as_str())))],
                None,
                4
            )
            .cwd,
            "~"
        );
    }

    #[test]
    fn a_command_castle_is_placed_over_its_area_of_influence_in_one_group() {
        let (items, group) = placed(
            "Command Castle",
            vec![(Text::from(key::CWD), Value::Text(Text::from("~")))],
        );
        assert_eq!(items.len(), 2);
        let (area, castle) = (&items[0], &items[1]);
        assert_eq!(area.placement.content, Content::Area);
        assert!(area.area.is_some(), "the Area's own record");
        assert_eq!(
            castle.placement.content,
            Content::Native {
                kind: Text::from(COMMAND)
            }
        );
        assert_eq!(
            (area.placement.group, castle.placement.group),
            (Some(group.pid), Some(group.pid))
        );
        assert_eq!(group.name.as_deref(), Some("Command Castle"));
        assert_eq!(
            area.placement.natural, castle.placement.natural,
            "the Area is the castle's size"
        );
        assert_eq!(
            text(&castle.settings, key::AREA)
                .and_then(|t| u128::from_str_radix(t, 16).ok())
                .map(Pid),
            Some(area.placement.pid)
        );
        assert_eq!(text(&castle.settings, key::CWD), Some("~"));
    }
}
