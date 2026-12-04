//! Saved directory bindings and the primary flat-file export: the old Sync Castle's "Personal
//! folder" (`native/sync_castle.rs`) and "Folder syncs" (`sync_castle/directories.rs`).
use super::*;
use lince_controls::dropdown::{self, DropdownDef};

pub enum Command {
    PracticeFile {
        edit: bool,
    },
    Enable(bool),
    Save {
        protein: String,
        folder: Option<String>,
        format: String,
        interval: String,
    },
    Binding {
        uid: String,
        create: bool,
        name: String,
        folder: Option<String>,
        protein: Option<String>,
        format: String,
        enabled: bool,
        interval: String,
    },
    SetEnabled {
        uid: String,
        enabled: bool,
    },
    Remove(String),
}
/// The old Personal folder's buttons (`information::action_button`): "Panel background", a 1 px
/// accent line, padding 10 × 7, a 15 px label; the column's width.
fn action(w: &mut W, p: Node, label: &str, f: impl Fn(&mut W) + 'static) -> Node {
    let n = w.label(
        p,
        LayoutStyle::default().pad_xy(10., 7.),
        look::text(15., look::INK),
        label,
    );
    w.set_visual(
        n,
        Visual {
            fill: look::SURFACE,
            border: look::LINE,
            border_colour: look::ACCENT,
            ..Visual::NONE
        },
    );
    look::make_button(w, n, Some(label.into()), f);
    n
}
/// The old names of the two formats.
fn format_name(format: &str) -> &'static str {
    if format == "markdown" {
        "Markdown (.md)"
    } else {
        ".lingua"
    }
}
/// What the old Castle said of the personal folder (`config_status`).
fn config_status(cfg: &Value) -> &'static str {
    if cfg["enabled"] != true {
        "Stopped"
    } else if string(cfg, "path").is_empty() {
        "Choose a directory and save"
    } else {
        "Running"
    }
}
/// The old directory editor's place, picker-only: the editor's box (16 px Ink, padding 4, the
/// accent border) showing the folder, its tooltip the old one; a press opens the folder picker
/// (grants only: nothing here names a path to the Program).
fn folder_box(
    w: &mut W,
    parent: Node,
    name: &str,
    tip: &str,
    item: ItemId,
    shown: impl FnMut(&mut W) -> Arc<str> + 'static,
    done: impl Fn(&mut W, &str, &str) + 'static,
) -> Node {
    let n = w.bound_label(
        parent,
        LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .pad(look::INPUT_PAD),
        look::input_text(),
        shown,
    );
    w.set_visual(n, look::field_visual());
    let choose = chooser(w, item, FileMode::ReadWrite, FileScope::Folder, done);
    look::make_button(w, n, Some(name.into()), choose);
    look::tip(w, n, tip, true);
    n
}

pub(super) fn mount(p: &Rc<Panel>, w: &mut W, body: Node) {
    section(w, body, "Personal folder");
    if w.cell_source(p.item).is_some() {
        for (name, operation, edit) in [
            ("Export practice Records", "export Records to files", false),
            ("Apply the example file edit", "apply a file edit", true),
        ] {
            let panel = p.clone();
            button(w, body, name, move |w| {
                if !w.operation_allowed(operation) {
                    return;
                }
                let item = panel.item;
                panel.call(
                    w,
                    Request::Directory(Command::PracticeFile { edit }),
                    move |w, v| {
                        if v["confirmed"] == true {
                            w.report_operation(item, operation);
                        }
                    },
                );
            });
        }
    }
    let snap = w.signal(Value::Null);
    let generation = w.signal(0u32);
    let panel = p.clone();
    w.effect(move |w| {
        w.get(generation);
        w.untrack(|w| {
            panel.watch(w, Page::Directory, move |w, data| {
                if !data.is_null() {
                    w.set(snap, data.clone());
                }
            })
        });
    });
    sections(p, w, body, snap, generation);
}
/// The two sections over `snap`, the Program's directory data; "Reload settings" counts
/// `generation` up.
fn sections(p: &Rc<Panel>, w: &mut W, body: Node, snap: Signal<Value>, generation: Signal<u32>) {
    personal(p, w, body, snap, generation);
    folders(p, w, body, snap);
}

/// "File sync: on / off"; while on, the old controls: the chosen Protein (16 px), the choices of
/// Protein, "Directory" and its folder, the format and its two buttons, "Save directory"; then
/// "Reload settings" and the 14 px status. The choices are a draft kept across the data's updates
/// until saved or reloaded, as the old Castle kept them.
fn personal(p: &Rc<Panel>, w: &mut W, body: Node, snap: Signal<Value>, generation: Signal<u32>) {
    let loaded = w.signal(false);
    let protein = w.signal(String::new());
    let format = w.signal("lingua".to_owned());
    let folder = w.signal(None::<(String, Arc<str>)>);
    let note = w.signal(None::<Arc<str>>);
    w.effect(move |w| {
        let data = w.get(snap);
        if data.is_null() {
            return;
        }
        w.untrack(|w| {
            let cfg = &data["config"];
            if !w.peek(loaded).unwrap_or(false) {
                w.set(protein, string(cfg, "protein").to_owned());
                w.set(
                    format,
                    cfg["format"]
                        .as_str()
                        .filter(|f| *f == "markdown")
                        .unwrap_or("lingua")
                        .to_owned(),
                );
                w.set(folder, None);
                w.set(loaded, true);
            }
            if w.peek(note).flatten().is_some_and(|s| &*s != "Saving…") {
                w.set(note, None);
            }
        });
    });
    let status = p.status;
    let pending = p.clone();
    w.effect(move |w| {
        let s = w.get(status);
        w.untrack(|w| {
            if pending.pending.get().is_none()
                && !s.is_empty()
                && w.peek(note).flatten().is_some_and(|n| &*n == "Saving…")
            {
                w.set(note, Some(s));
            }
        });
    });
    let view = look::stack(w, body);
    let panel = p.clone();
    w.effect(move|w|{
        let data=w.get(snap);
        let enabled=data["config"]["enabled"]==true;
        let names:Vec<(String,String)>=rows(&data,"proteins").iter().filter_map(|r|{let uid=r["uid"].as_str()?;Some((uid.to_owned(),r["head"].as_str().unwrap_or(uid).to_owned()))}).collect();
        let panel=panel.clone();
        w.untrack(|w|{
            let p=panel.clone();
            action(w,view,if enabled{"File sync: on"}else{"File sync: off"},move|w|{
                if enabled&&!w.operation_allowed("stop a folder sync"){return;}
                let item=p.item;w.set(note,Some("Saving…".into()));
                p.call(w,Request::Directory(Command::Enable(!enabled)),move|w,_|{w.set(note,Some("Saved".into()));if enabled{w.report_operation(item,"stop a folder sync");}});
            });
            if enabled{
                let controls=look::stack(w,view);
                let known=names.clone();
                let selected=w.bound_label(controls,LayoutStyle::default(),look::text(16.,look::INK),move|w|{
                    let uid=w.get(protein);if uid.is_empty(){return "All local Records".into();}
                    known.iter().find(|(id,_)|*id==uid).map_or(uid.as_str(),|(_,name)|name.as_str()).into()
                });
                look::tip(w,selected,"Sync all local Records, or choose a saved Protein without aggregation to limit which Records are written to the directory.",true);
                let library=look::column(w,controls,4.);
                for (uid,name) in std::iter::once((String::new(),"All local Records".to_owned())).chain(names.iter().cloned()){
                    action(w,library,&name,move|w|w.set(protein,uid.clone()));
                }
                look::label(w,controls,look::BODY,look::INK,"Directory");
                folder_box(w,controls,"Sync directory","Absolute directory on this computer. Files and Records sync both ways.",panel.item,
                    move|w|match w.get(folder){Some((_,name))=>name,None=>string(&w.get(snap)["config"],"path").into()},
                    move|w,grant,name|w.set(folder,Some((grant.to_owned(),name.into()))));
                w.bound_label(controls,LayoutStyle::default(),look::text(look::BODY,look::INK),move|w|format_name(&w.get(format)).into());
                for (key,name) in [("lingua",".lingua"),("markdown","Markdown (.md)")]{action(w,controls,name,move|w|w.set(format,key.to_owned()));}
                let seconds=data["config"]["interval_secs"].as_u64().unwrap_or(5).to_string();
                let interval=field(w,controls,"Check interval (seconds)",&seconds,5);
                let p=panel.clone();
                action(w,controls,"Save directory",move|w|{
                    let (protein,folder,format)=(w.get(protein),w.get(folder).map(|(g,_)|g),w.get(format));
                    w.set(note,Some("Saving…".into()));
                    p.call(w,Request::Directory(Command::Save{protein,folder,format,interval:value(w,interval)}),move|w,_|w.set(note,Some("Saved".into())));
                });
            }
            action(w,view,"Reload settings",move|w|{w.set(loaded,false);w.set(note,None);let n=w.peek(generation).unwrap_or(0);w.set(generation,n.wrapping_add(1));});
        });
    });
    let line = w.bound_label(
        body,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::BODY, look::INK),
        move |w| {
            if let Some(s) = w.get(note) {
                return s;
            }
            if !w.get(loaded) {
                return "Loading…".into();
            }
            config_status(&w.get(snap)["config"]).into()
        },
    );
    w.semantics(
        line,
        Semantics {
            role: Role::Label,
            name: Some("File sync status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
}

/// The old "Folder syncs": the 18 px heading, "Add folder sync", the 13 px status, each binding
/// ("name · state" at 16 px, its directory and "format · File origin …" at 13 px, five conflicts,
/// Edit, Start or Stop, Remove with its confirmation) and the editor under them.
fn folders(p: &Rc<Panel>, w: &mut W, body: Node, snap: Signal<Value>) {
    let part = look::stack(w, body);
    section(w, part, "Folder syncs");
    let edit = w.signal(None::<Option<String>>);
    let removal = w.signal(None::<String>);
    let note = w.signal(Arc::<str>::from(""));
    button(w, part, "Add folder sync", move |w| w.set(edit, Some(None)));
    let line = w.bound_label(
        part,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::SMALL, look::INK),
        move |w| w.get(note),
    );
    w.semantics(
        line,
        Semantics {
            role: Role::Label,
            name: Some("Folder syncs status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    let list = look::stack(w, part);
    let editor = look::stack(w, part);
    let panel = p.clone();
    w.effect(move |w| {
        let data = w.get(snap);
        let removing = w.get(removal);
        let panel = panel.clone();
        w.untrack(|w| {
            for entry in rows(&data, "directories") {
                let s = &entry["settings"];
                let uid = string(s, "uid").to_owned();
                let on = s["enabled"] == true;
                let conflicts = rows(entry, "conflicts");
                let state = if !on {
                    "Stopped"
                } else if entry["checked"] != true {
                    "Starting"
                } else if conflicts.is_empty() {
                    "Running"
                } else {
                    "Needs attention"
                };
                let row = look::stack(w, list);
                look::label(
                    w,
                    row,
                    16.,
                    look::INK,
                    &format!("{} · {state}", string(s, "name")),
                );
                note_line(w, row, string(s, "path"));
                note_line(
                    w,
                    row,
                    &format!("{} · File origin {uid}", format_name(string(s, "format"))),
                );
                for c in conflicts.iter().take(5) {
                    note_line(
                        w,
                        row,
                        &format!("{} · {}", string(c, "path"), string(c, "reason")),
                    );
                }
                if conflicts.len() > 5 {
                    note_line(w, row, &format!("{} more conflicts", conflicts.len() - 5));
                }
                let buttons = look::wrap_row(w, row);
                let id = uid.clone();
                button(w, buttons, "Edit", move |w| {
                    w.set(edit, Some(Some(id.clone())))
                });
                let (p, id) = (panel.clone(), uid.clone());
                button(w, buttons, if on { "Stop" } else { "Start" }, move |w| {
                    if on && !w.operation_allowed("stop a folder sync") {
                        return;
                    }
                    let item = p.item;
                    p.call(
                        w,
                        Request::Directory(Command::SetEnabled {
                            uid: id.clone(),
                            enabled: !on,
                        }),
                        move |w, _| {
                            if on {
                                w.report_operation(item, "stop a folder sync");
                            }
                        },
                    );
                });
                if removing.as_deref() == Some(uid.as_str()) {
                    let (p, id) = (panel.clone(), uid.clone());
                    button(w, buttons, "Confirm removal", move |w| {
                        w.set(removal, None);
                        p.send(w, Request::Directory(Command::Remove(id.clone())));
                    });
                    button(w, buttons, look::tr(look::Tr::Cancel), move |w| {
                        w.set(removal, None)
                    });
                } else {
                    let id = uid.clone();
                    button(w, buttons, "Remove", move |w| {
                        w.set(removal, Some(id.clone()))
                    });
                }
            }
        });
    });
    let panel = p.clone();
    w.effect(move |w| {
        let Some(which) = w.get(edit) else { return };
        let data = w.untrack(|w| w.get(snap));
        let panel = panel.clone();
        w.untrack(|w| {
            let settings = which
                .as_ref()
                .and_then(|uid| {
                    rows(&data, "directories")
                        .iter()
                        .map(|e| &e["settings"])
                        .find(|s| s["uid"] == *uid.as_str())
                })
                .cloned();
            if which.is_some() && settings.is_none() {
                note_line(w, editor, "Directory binding no longer exists");
                return;
            }
            let s = settings.unwrap_or(Value::Null);
            let create = which.is_none();
            let name = field(w, editor, "Name", string(&s, "name"), 256);
            let origin = if create {
                Some(field(w, editor, "File origin (e.g. institute)", "", 128))
            } else {
                note_line(w, editor, &format!("File origin {}", string(&s, "uid")));
                None
            };
            look::label(w, editor, look::SMALL, look::INK, "Absolute directory");
            let folder = w.signal(None::<(String, Arc<str>)>);
            let saved: Arc<str> = string(&s, "path").into();
            folder_box(
                w,
                editor,
                "Absolute directory",
                "Absolute directory on this computer. Files and Records sync both ways.",
                panel.item,
                move |w| w.get(folder).map_or(saved.clone(), |(_, name)| name),
                move |w, grant, name| w.set(folder, Some((grant.to_owned(), name.into()))),
            );
            let format = w.signal(
                s["format"]
                    .as_str()
                    .filter(|f| *f == "markdown")
                    .unwrap_or("lingua")
                    .to_owned(),
            );
            w.bound_label(
                editor,
                LayoutStyle::default(),
                look::text(look::BODY, look::INK),
                move |w| format_name(&w.get(format)).into(),
            );
            let formats = look::wrap_row(w, editor);
            for (key, label) in [
                ("lingua", ".lingua (includes subfolders)"),
                ("markdown", "Markdown (.md)"),
            ] {
                button(w, formats, label, move |w| w.set(format, key.to_owned()));
            }
            let mut proteins: Vec<(String, String)> = rows(&data, "proteins")
                .iter()
                .filter_map(|r| {
                    let uid = r["uid"].as_str()?;
                    Some((r["head"].as_str().unwrap_or(uid).to_owned(), uid.to_owned()))
                })
                .collect();
            proteins.sort();
            look::label(w, editor, look::BODY, look::INK, "Export Protein");
            let protein = w.signal(s["protein"].as_str().map(str::to_owned));
            let all: Arc<str> = "All Records with this file origin".into();
            let mut options = vec![all.clone()];
            options.extend(proteins.iter().map(|(name, _)| Arc::from(name.as_str())));
            let uids: Vec<Option<String>> = std::iter::once(None)
                .chain(proteins.iter().map(|(_, uid)| Some(uid.clone())))
                .collect();
            let at = uids.clone();
            dropdown::dropdown(
                w,
                editor,
                DropdownDef {
                    name: "Export Protein",
                    placeholder: &all,
                },
                move |_| options.clone(),
                move |w| {
                    let now = w.get(protein);
                    Some(at.iter().position(|u| *u == now).unwrap_or(0))
                },
                move |w, i| {
                    if let Some(u) = uids.get(i) {
                        w.set(protein, u.clone());
                    }
                },
            );
            let controls = look::wrap_row(w, editor);
            let seconds = s["interval_secs"].as_u64().unwrap_or(5).to_string();
            let interval = field(w, editor, "Check interval (seconds)", &seconds, 5);
            let enabled = s["enabled"] == true;
            let uid = string(&s, "uid").to_owned();
            button(w, controls, "Save", move |w| {
                let uid = origin.map(|n| value(w, n)).unwrap_or_else(|| uid.clone());
                let op = Command::Binding {
                    uid,
                    create,
                    name: value(w, name),
                    folder: w.get(folder).map(|(g, _)| g),
                    protein: w.get(protein),
                    format: w.get(format),
                    enabled,
                    interval: value(w, interval),
                };
                panel.call(w, Request::Directory(op), move |w, _| {
                    w.set(edit, None);
                    w.set(note, "Saved".into());
                });
            });
            button(w, controls, look::tr(look::Tr::Cancel), move |w| {
                w.set(edit, None)
            });
        });
    });
}
fn note_line(w: &mut W, p: Node, s: &str) {
    look::paragraph(w, p, look::SMALL, look::INK, s);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::testing::double;
    use serde_json::json;

    /// The old personal folder: off, its switch alone; on, the Protein, the directory, the format
    /// and "Save directory", the status saying what is missing.
    #[test]
    fn the_personal_folder_switch_shows_the_old_controls_while_on() {
        let kept = Rc::new(Cell::new(None::<Signal<Value>>));
        let k = kept.clone();
        let mut d = double(move |w, item, root| {
            w.set_ext(Rc::new(Host(Rc::new(|_, _, _| Err("offline".into())))));
            let p = Panel::new(w, item, Page::Directory);
            let (snap, generation) = (w.signal(Value::Null), w.signal(0u32));
            sections(&p, w, root, snap, generation);
            k.set(Some(snap));
        });
        let snap = kept.get().expect("built");
        assert!(
            d.find(Role::Label, "File sync status")
                .is_some_and(|n| d.c.w.text_of(n).as_deref() == Some("Loading…"))
        );
        d.w().set(snap,json!({"config":{"enabled":false},"proteins":[{"uid":"r_n","head":"Notes"}],"directories":[{"settings":{"uid":"institute","name":"Shared","path":"/x","format":"markdown","enabled":true},"checked":true,"conflicts":[]}]}));
        d.pump();
        assert!(d.find(Role::Button, "File sync: off").is_some());
        assert!(
            d.find(Role::Button, "Save directory").is_none(),
            "its controls only while on"
        );
        assert!(
            d.find(Role::Label, "Shared · Running").is_some(),
            "a folder sync"
        );
        d.w().set(snap,json!({"config":{"enabled":true,"path":""},"proteins":[{"uid":"r_n","head":"Notes"}],"directories":[]}));
        d.pump();
        for name in [
            "File sync: on",
            "All local Records",
            "Notes",
            "Sync directory",
            ".lingua",
            "Markdown (.md)",
            "Save directory",
            "Reload settings",
        ] {
            assert!(d.find(Role::Button, name).is_some(), "{name}");
        }
        assert!(d.find(Role::Label, "File sync status").is_some_and(|n|d.c.w.text_of(n).as_deref()==Some("Choose a directory and save")));
        d.click(Role::Button, "Notes").expect("a Protein");
        d.pump();
        assert!(d.find(Role::Button, "Edit").is_none());
        d.click(Role::Button, "Add folder sync")
            .expect("the editor");
        d.pump();
        assert!(
            d.find(Role::ComboBox, "Export Protein").is_some(),
            "the old editor"
        );
    }
}
