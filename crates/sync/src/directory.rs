use super::*;
use lince_controls::dropdown::{self, DropdownDef};

pub struct WorkspaceControls(pub Rc<dyn Fn(&mut W, Node)>);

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
pub(super) fn format_name(format: &str) -> &'static str {
    if format == "markdown" {
        "Markdown (.md)"
    } else {
        ".lingua"
    }
}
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

pub(super) fn practice(p: &Rc<Panel>, w: &mut W, body: Node) {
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
}

pub(super) fn personal(cfg: &Value) -> bool {
    cfg["enabled"] == true || !string(cfg, "path").is_empty()
}

pub(super) fn selection(data: &Value, settings: &Value, personal: bool) -> String {
    let id = string(settings, "protein");
    if id.is_empty() {
        return if personal {
            "Personal Records"
        } else {
            "Records"
        }
        .into();
    }
    rows(data, "proteins")
        .iter()
        .find(|r| string(r, "uid") == id)
        .and_then(|r| r["head"].as_str())
        .unwrap_or(id)
        .to_owned()
}

fn protein_picker(
    w: &mut W,
    body: Node,
    data: &Value,
    settings: &Value,
    personal: bool,
) -> Signal<Option<String>> {
    let selected = settings["protein"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let all = look::tr_text(if personal {
        "All personal Records"
    } else {
        "All Records with this file origin"
    });
    let mut options: Vec<Arc<str>> = vec![all.into()];
    let mut ids = vec![None];
    let mut occurrences = std::collections::HashMap::new();
    for row in rows(data, "proteins") {
        *occurrences
            .entry(string(row, "head").trim().to_lowercase())
            .or_insert(0usize) += 1;
    }
    for row in rows(data, "proteins") {
        if let Some(uid) = row["uid"].as_str() {
            let name = string(row, "head").trim();
            options.push(if name.is_empty() {
                uid.into()
            } else if occurrences[&name.to_lowercase()] > 1 || name == all {
                format!("{name} · {uid}").into()
            } else {
                name.into()
            });
            ids.push(Some(uid.to_owned()));
        }
    }
    if let Some(uid) = &selected
        && !ids.contains(&selected)
    {
        options.push(format!("Unavailable Protein · {uid}").into());
        ids.push(selected.clone());
    }
    let current = w.signal(selected);
    let keys = ids.clone();
    look::label(
        w,
        body,
        look::BODY,
        look::INK,
        look::tr_text("Records to export"),
    );
    dropdown::dropdown(
        w,
        body,
        DropdownDef {
            name: look::tr_text("Export Protein"),
            placeholder: all,
        },
        move |_| options.clone(),
        move |w| {
            let selected = w.get(current);
            keys.iter().position(|id| id == &selected)
        },
        move |w, at| {
            if let Some(id) = ids.get(at) {
                w.set(current, id.clone());
            }
        },
    );
    current
}

pub(super) struct Editor<'a> {
    pub data: &'a Value,
    pub settings: &'a Value,
    pub personal: bool,
    pub create: bool,
    pub status: Signal<Arc<str>>,
}

pub(super) fn edit(
    p: &Rc<Panel>,
    w: &mut W,
    body: Node,
    editor: Editor<'_>,
    saved: impl Fn(&mut W) + Clone + 'static,
) -> Node {
    let Editor {
        data,
        settings,
        personal,
        create,
        status,
    } = editor;
    let identity = (create && !personal).then(|| look::wrap_row(w, body));
    let name_field = if personal {
        if !create {
            section(w, body, "Personal folder");
        }
        None
    } else {
        let column = identity.map_or(body, |row| look::form_column(w, row, 208.));
        Some(field(
            w,
            column,
            look::tr_text("Name"),
            string(settings, "name"),
            128,
        ))
    };
    let origin = if let Some(row) = identity {
        let column = look::form_column(w, row, 216.);
        let origin = field(w, column, look::tr_text("File origin (optional)"), "", 64);
        note(
            w,
            body,
            look::tr_text(
                "Use a permanent ID such as institute, or leave blank to generate one. Records with this origin belong to this sync.",
            ),
        );
        Some(origin)
    } else {
        let id = if personal {
            nucleus::sync::PERSONAL_FILE_ORIGIN
        } else {
            string(settings, "uid")
        };
        note(w, body, &format!("File origin · {id}"));
        None
    };
    let protein = protein_picker(w, body, data, settings, personal);
    look::label(
        w,
        body,
        look::BODY,
        look::INK,
        look::tr_text("Folder on this computer"),
    );
    let folder = w.signal(None::<(String, Arc<str>)>);
    let path = string(settings, "path").to_owned();
    let shown: Arc<str> = if path.is_empty() {
        look::tr_text("Choose folder…").into()
    } else {
        path.as_str().into()
    };
    let choose_folder = folder_box(
        w,
        body,
        look::tr_text("Sync directory"),
        look::tr_text("Choose a folder to read and write files"),
        p.item,
        move |w| {
            w.get(folder)
                .map_or_else(|| shown.clone(), |(_, name)| name)
        },
        move |w, grant, name| w.set(folder, Some((grant.to_owned(), name.into()))),
    );
    let options = look::wrap_row(w, body);
    let format = look::form_column(w, options, 228.);
    look::label(
        w,
        format,
        look::SMALL,
        look::INK,
        look::tr_text("File format"),
    );
    let markdown = w.signal(settings["format"] == "markdown");
    dropdown::dropdown(
        w,
        format,
        DropdownDef {
            name: look::tr_text("File format"),
            placeholder: "Lingua",
        },
        |_| {
            vec![
                look::tr_text("Lingua (.lingua) · includes subfolders").into(),
                "Markdown (.md)".into(),
            ]
        },
        move |w| Some(usize::from(w.get(markdown))),
        move |w, i| w.set(markdown, i == 1),
    );
    let seconds = settings["interval_secs"].as_u64().unwrap_or(5).to_string();
    let timing = look::form_column(w, options, 176.);
    let interval_field = field(
        w,
        timing,
        look::tr_text("Check interval (seconds)"),
        &seconds,
        5,
    );
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::WARNING,
        look::tr_text(
            "Sync runs both ways. Editing or deleting a synced file or Record can change or delete its counterpart.",
        ),
    );
    let enabled = create || settings["enabled"] == true;
    let uid = string(settings, "uid").to_owned();
    let busy = p.busy;
    let p = p.clone();
    let label = if create {
        "Create and start"
    } else if enabled {
        "Save changes"
    } else {
        "Save and stay paused"
    };
    let save = move |w: &mut W, enabled| {
        let folder = w.get(folder).map(|(g, _)| g);
        let protein = w.get(protein);
        let interval = value(w, interval_field).trim().to_owned();
        let format = if w.get(markdown) {
            "markdown"
        } else {
            "lingua"
        }
        .to_owned();
        let name = name_field
            .map(|n| value(w, n).trim().to_owned())
            .unwrap_or_default();
        let uid = origin
            .map(|n| value(w, n).trim().to_owned())
            .unwrap_or_else(|| uid.clone());
        let error = if !personal && (name.is_empty() || name.len() > 128) {
            w.set_focus(name_field);
            Some("Enter a name of up to 128 bytes")
        } else if origin.is_some()
            && !uid.is_empty()
            && (!nucleus::sync::valid_file_origin(&uid)
                || uid == nucleus::sync::PERSONAL_FILE_ORIGIN)
        {
            w.set_focus(origin);
            Some(
                "Choose an origin starting with a lowercase letter. Use lowercase letters, digits and hyphens. Personal is reserved.",
            )
        } else if folder.is_none() && path.is_empty() {
            w.set_focus(Some(choose_folder));
            Some("Choose a sync folder")
        } else if !interval
            .parse::<u64>()
            .is_ok_and(|n| (1..=86400).contains(&n))
        {
            w.set_focus(Some(interval_field));
            Some("Choose an interval between 1 and 86400 seconds")
        } else {
            None
        };
        if let Some(error) = error {
            w.set(status, look::tr_text(error).into());
            return;
        }
        let command = if personal {
            Command::Save {
                protein: protein.unwrap_or_default(),
                folder,
                format,
                interval,
            }
        } else {
            Command::Binding {
                uid,
                create,
                name,
                folder,
                protein,
                format,
                enabled,
                interval,
            }
        };
        let saved = saved.clone();
        p.call(w, Request::Directory(command), move |w, _| saved(w));
    };
    let actions = look::wrap_row(w, body);
    if create && !personal {
        let paused = save.clone();
        look::action_button(
            w,
            actions,
            look::tr_text("Create paused"),
            busy,
            look::ActionStyle::Normal,
            move |w| paused(w, false),
        );
    }
    look::action_button(
        w,
        actions,
        look::tr_text(label),
        busy,
        look::ActionStyle::Primary,
        move |w| save(w, enabled),
    );
    actions
}
