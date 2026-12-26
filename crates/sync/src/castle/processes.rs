use super::*;
use directory::Command;
use nucleus::sync::PERSONAL_FILE_ORIGIN;

#[derive(Clone, PartialEq, Eq)]
struct Process {
    key: Key,
    name: String,
    direction: String,
    state: String,
    enabled: bool,
    attention: bool,
    available: bool,
}

fn folder<'a>(data: &'a Value, key: &Key) -> Option<(&'a Value, &'a Value)> {
    match key {
        Key::Personal => {
            let cfg = &data["config"];
            directory::personal(cfg).then_some((cfg, cfg))
        }
        Key::Folder(uid) => rows(data, "directories")
            .iter()
            .find(|row| row["settings"]["uid"] == uid.as_str())
            .map(|row| (&row["settings"], row)),
        Key::Plugin(_) => None,
    }
}

fn binding<'a>(data: &'a Value, uid: &str) -> Option<&'a Value> {
    rows(data, "bindings")
        .iter()
        .find(|entry| entry["binding"]["uid"] == uid)
}

fn providers(data: &Value) -> impl Iterator<Item = (String, &Value, bool)> {
    rows(data, "packages").iter().flat_map(|package| {
        let manifest = &package["manifest"];
        rows(manifest, "contributions")
            .iter()
            .filter(|c| c["feature"] == "sync")
            .map(move |c| {
                (
                    format!("{}/{}", string(manifest, "id"), string(c, "id")),
                    c,
                    package["enabled"] == true,
                )
            })
    })
}

fn from_folder(data: &Value, key: Key, cfg: &Value, status: &Value) -> Process {
    let personal = key == Key::Personal;
    let name = if personal {
        look::tr_text("Personal folder")
    } else {
        string(cfg, "name")
    }
    .to_owned();
    let path = string(cfg, "path");
    let enabled = cfg["enabled"] == true;
    let count = rows(status, "conflicts").len();
    let state = if path.is_empty() {
        "Choose a folder to finish setup".into()
    } else if count > 0 {
        let prefix = if enabled { "" } else { "Paused · " };
        format!(
            "{prefix}{count} conflict{}",
            if count == 1 { "" } else { "s" }
        )
    } else if !enabled {
        "Paused".into()
    } else if status["checked"] == true {
        "Checked · no conflicts".into()
    } else {
        "Enabled · awaiting first check".into()
    };
    let selection = directory::selection(data, cfg, personal);
    Process {
        key,
        name,
        state,
        enabled,
        direction: if path.is_empty() {
            format!("{selection} · No folder selected")
        } else {
            format!("{selection} · Two-way sync with {path}")
        },
        attention: path.is_empty() || count > 0,
        available: !path.is_empty(),
    }
}

fn from_plugin(data: &Value, entry: &Value) -> Process {
    let cfg = &entry["binding"];
    let provider = string(cfg, "provider");
    let available = providers(data).any(|(id, _, on)| on && id == provider);
    let enabled = cfg["enabled"] == true;
    let failed = entry["failed"].as_u64().unwrap_or_default();
    let pending = entry["pending"].as_u64().unwrap_or_default();
    let mut state = if !enabled {
        "Paused"
    } else if !available {
        "Plugin unavailable or disabled"
    } else {
        entry["status"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("Enabled")
    }
    .to_owned();
    if pending > 0 {
        state.push_str(&format!(" · {pending} pending"));
    }
    if failed > 0 {
        state.push_str(&format!(" · {failed} failed or uncertain"));
    }
    let direction = match string(cfg, "direction") {
        "incoming" => format!("Receive Records from {provider}"),
        "outgoing" => format!("Publish Records to {provider}"),
        _ => format!("Records · Two-way sync with {provider}"),
    };
    Process {
        key: Key::Plugin(string(cfg, "uid").into()),
        name: string(cfg, "name").into(),
        direction,
        state,
        enabled,
        attention: failed > 0 || enabled && !available,
        available,
    }
}

fn processes(folders: &Value, plugins: &Value) -> Vec<Process> {
    let mut items = Vec::new();
    if let Some((cfg, status)) = folder(folders, &Key::Personal) {
        items.push(from_folder(folders, Key::Personal, cfg, status));
    }
    for entry in rows(folders, "directories") {
        let cfg = &entry["settings"];
        items.push(from_folder(
            folders,
            Key::Folder(string(cfg, "uid").into()),
            cfg,
            entry,
        ));
    }
    items.extend(
        rows(plugins, "bindings")
            .iter()
            .map(|entry| from_plugin(plugins, entry)),
    );
    let mut counts = std::collections::HashMap::new();
    for item in &items {
        *counts
            .entry(item.name.trim().to_lowercase())
            .or_insert(0usize) += 1;
    }
    for item in &mut items {
        if counts[&item.name.trim().to_lowercase()] > 1 {
            let id = match &item.key {
                Key::Folder(id) | Key::Plugin(id) => id.as_str(),
                Key::Personal => PERSONAL_FILE_ORIGIN,
            };
            item.name.push_str(&format!(" · {id}"));
        }
    }
    items.sort_by_key(|item| (!item.attention, item.name.to_lowercase()));
    items
}

fn link(w: &mut W, body: Node, label: &str, detail: &str, open: impl Fn(&mut W) + 'static) -> Node {
    let row = w.node(
        body,
        NodeKind::Box,
        look::column_layout()
            .gap(look::INPUT_PAD)
            .pad(look::COLUMN_GAP),
        look::control_visual(),
    );
    look::paragraph(w, row, look::LEAD, look::INK, label);
    look::paragraph(w, row, look::SMALL, look::MUTED, detail);
    look::hover_visual(
        w,
        row,
        look::control_visual(),
        Visual {
            fill: look::HOVER_TINT,
            ..look::control_visual()
        },
    );
    look::make_button(w, row, Some(label.into()), open);
    w.set_navigates(row, true);
    row
}

fn selectable(w: &mut W, body: Node, text: &str) {
    let n = look::paragraph(w, body, look::BODY, look::INK, text);
    look::copyable_output(w, n);
}

fn plugin_action(id: &str, op: &str) -> Request {
    Request::Plugin(plugins::Command::Operation(
        json!({"operation":op,"binding":id}),
    ))
}

impl Hub {
    pub(super) fn home(&self, w: &mut W, body: Node) {
        directory::practice(&self.panel, w, body);
        if w.cell_source(self.panel.item).is_none()
            && let Some(host) = w.ext::<directory::WorkspaceControls>() {
            (host.0)(w, body);
        }
        let (folders, plugins) = (self.folders, self.plugins);
        let items = w.memo(move |w| {
            let data = w.get(folders);
            let pk = w.get(plugins);
            processes(&data, &pk)
        });
        let full = self.full;
        look::status(w, body, "Sync summary", move |w| {
            let list = w.read(items);
            let active = list.iter().filter(|p| p.enabled && p.available).count();
            let issues = list.iter().filter(|p| p.attention).count();
            let mut summary = format!("{active} active");
            if issues > 0 {
                let verb = if issues == 1 { "needs" } else { "need" };
                summary.push_str(&format!(" · {issues} {verb} attention"));
            }
            if w.get(folders).is_null() || full && w.get(plugins).is_null() {
                summary.push_str(" · Loading…");
            } else if list.is_empty() {
                summary = look::tr_text(if full {
                    "No syncs yet. Choose Add sync to connect a folder or plugin."
                } else {
                    "No syncs yet. Choose Add sync to connect a folder."
                })
                .into();
            }
            summary.into()
        });
        let list = look::column(w, body, look::CASTLE_GAP);
        let hub = self.clone();
        look::keyed(
            w,
            list,
            move |w| w.read(items).into_iter().filter(|p| p.enabled).collect(),
            move |w, parent, item| hub.row(w, parent, item),
        );
        let expanded = w.signal(false);
        let paused = look::column(w, body, 2.);
        w.effect(move |w| {
            let list = w.read(items);
            let count = list.iter().filter(|p| !p.enabled).count();
            if count > 0 {
                let open = w.get(expanded);
                let mut label = format!("{} paused ({count})", if open { "Hide" } else { "Show" });
                let issues = list.iter().filter(|p| !p.enabled && p.attention).count();
                if issues > 0 {
                    label.push_str(&format!(" · {issues} with issues"));
                }
                let toggle = look::named_button(w, paused, &label, "Paused syncs", move |w| {
                    w.set(expanded, !open)
                });
                lince_controls::dropdown::set_expanded(w, toggle, open);
            }
        });
        let hub = self.clone();
        let hidden = look::column(w, body, look::CASTLE_GAP);
        look::keyed(
            w,
            hidden,
            move |w| {
                if w.get(expanded) {
                    w.read(items).into_iter().filter(|p| !p.enabled).collect()
                } else {
                    Vec::new()
                }
            },
            move |w, parent, item| hub.row(w, parent, item),
        );
        let reload = self.reload;
        let actions = look::wrap_row(w, body);
        if full && w.ext::<lince_component_hosts::SyncActivity>().is_some() {
            let nav = self.nav;
            look::button(w, actions, look::tr_text("Activity"), move |w| {
                nav.open(w, Route::Activity)
            });
        }
        look::text_button(w, actions, look::tr_text("Reload syncs"), move |w| {
            let next = w.get(reload).wrapping_add(1);
            w.set(reload, next);
        });
    }

    fn row(&self, w: &mut W, parent: Node, item: &Process) -> Node {
        let row = look::row(w, parent, 4.);
        let nav = self.nav;
        let key = item.key.clone();
        let main = link(w, row, &item.name, &item.direction, move |w| {
            nav.open(w, Route::Details(key.clone()))
        });
        look::paragraph(
            w,
            main,
            look::SMALL,
            if item.attention {
                look::WARNING
            } else if !item.enabled {
                look::MUTED
            } else {
                look::INK
            },
            &item.state,
        );
        let p = self.panel.clone();
        let item = item.clone();
        let label = format!("Actions for {}", item.name);
        let mut options = vec![];
        if item.enabled || item.available {
            options.push(if item.enabled { "Pause" } else { "Resume" });
        }
        if item.available || !matches!(item.key, Key::Plugin(_)) {
            options.push("Edit");
        }
        options.push("Remove");
        let commands = options.clone();
        if item.key == Key::Personal && item.enabled && w.cell_source(self.panel.item).is_some() {
            let practice = item.clone();
            let panel = p.clone();
            button(w, row, "File sync: on", move |w| {
                change_enabled(&panel, w, &practice)
            });
        }
        menu(
            w,
            row,
            "…",
            &label,
            options,
            move |w, index| match commands[index] {
                "Edit" => nav.open(w, Route::Edit(item.key.clone())),
                "Remove" => nav.open(w, Route::Remove(item.key.clone())),
                _ => change_enabled(&p, w, &item),
            },
        );
        row
    }

    pub(super) fn add(&self, w: &mut W, body: Node) {
        let (folders, plugins, nav, full) = (self.folders, self.plugins, self.nav, self.full);
        look::section_heading(w, body, look::tr_text("Records and folders"));
        note(
            w,
            body,
            look::tr_text(
                "Both folder types sync edits and deletions in both directions. Choose Lingua or Markdown during setup.",
            ),
        );
        link(
            w,
            body,
            look::tr_text("Named folder"),
            look::tr_text(
                "Give a project its own file origin and folder. Create one sync for each separate folder.",
            ),
            move |w| {
                nav.open(w, Route::New(Key::Folder(String::new())));
            },
        );
        let personal = look::column(w, body, 2.);
        w.effect(move |w| {
            let data = w.get(folders);
            if data.is_null() { note(w, personal, look::tr_text("Checking personal folder…")); return; }
            let saved = directory::personal(&data["config"]);
            link(w, personal, look::tr_text("Personal folder"), if saved {
                look::tr_text("One folder for personal Records is already configured. Open it to change its settings.")
            } else {
                look::tr_text("Sync Records with the personal file origin. You can have one personal folder.")
            }, move |w| nav.open(w, if saved { Route::Details(Key::Personal) } else { Route::New(Key::Personal) }));
        });
        if !full {
            return;
        }
        look::section_heading(w, body, look::tr_text("Plugin syncs"));
        let choices = look::column(w, body, 2.);
        w.effect(move |w| {
            let data = w.get(plugins);
            let mut found = false;
            for (target, c, _) in providers(&data).filter(|(_, _, on)| *on) {
                found = true;
                let detail = match (c["incoming"] == true, c["outgoing"] == true) {
                    (true, true) => look::tr_text("Receive, publish or sync both ways"),
                    (true, false) => look::tr_text("Receive Records from this plugin"),
                    _ => look::tr_text("Publish selected Records to this plugin"),
                };
                link(
                    w,
                    choices,
                    string(c, "name"),
                    &format!("{detail} · {target}"),
                    move |w| nav.open(w, Route::New(Key::Plugin(target.clone()))),
                );
            }
            if !found {
                note(
                    w,
                    choices,
                    if data.is_null() {
                        look::tr_text("Checking installed plugins…")
                    } else {
                        look::tr_text("No enabled plugins provide syncs.")
                    },
                );
            }
        });
        button(w, body, look::tr_text("Manage plugins"), move |w| {
            nav.open(w, Route::Plugins)
        });
    }
}

fn change_enabled(panel: &Rc<Panel>, w: &mut W, item: &Process) {
    let stop = item.enabled && !matches!(item.key, Key::Plugin(_));
    if stop && !w.operation_allowed("stop a folder sync") {
        return;
    }
    let enabled = !item.enabled;
    let command = match &item.key {
        Key::Personal => Request::Directory(Command::Enable(enabled)),
        Key::Folder(uid) => Request::Directory(Command::SetEnabled {
            uid: uid.clone(),
            enabled,
        }),
        Key::Plugin(uid) => plugin_action(uid, if enabled { "start" } else { "stop" }),
    };
    let id = panel.item;
    panel.call(w, command, move |w, _| {
        if stop {
            w.report_operation(id, "stop a folder sync");
        }
    });
}

impl Hub {
    fn get(&self, w: &mut W, key: &Key) -> Option<Process> {
        match key {
            Key::Plugin(uid) => {
                let data = w.get(self.plugins);
                Some(from_plugin(&data, binding(&data, uid)?))
            }
            _ => {
                let data = w.get(self.folders);
                let (cfg, status) = folder(&data, key)?;
                Some(from_folder(&data, key.clone(), cfg, status))
            }
        }
    }

    pub(super) fn details(&self, w: &mut W, body: Node, key: &Key) {
        let (hub, key) = (self.clone(), key.clone());
        w.effect(move |w| {
            let item = hub.get(w, &key);
            w.untrack(|w| {
                let Some(item) = item else {
                    note(w, body, look::tr_text("This sync is no longer available."));
                    return;
                };
                section(w, body, &item.name);
                selectable(w, body, &item.direction);
                let state = look::paragraph(
                    w,
                    body,
                    look::BODY,
                    if item.attention {
                        look::WARNING
                    } else {
                        look::INK
                    },
                    &item.state,
                );
                look::copyable_output(w, state);
                let actions = look::wrap_row(w, body);
                let nav = hub.nav;
                if item.available || !matches!(key, Key::Plugin(_)) {
                    let edit = key.clone();
                    button(w, actions, "Edit settings", move |w| {
                        nav.open(w, Route::Edit(edit.clone()))
                    });
                }
                if item.enabled || item.available {
                    let (p, change) = (hub.panel.clone(), item.clone());
                    button(
                        w,
                        actions,
                        if item.enabled { "Pause" } else { "Resume" },
                        move |w| change_enabled(&p, w, &change),
                    );
                }
                if hub.full && w.ext::<lince_component_hosts::SyncActivity>().is_some() {
                    button(w, actions, "All activity", move |w| {
                        nav.open(w, Route::Activity)
                    });
                }
                match &key {
                    Key::Plugin(uid) => {
                        let data = w.get(hub.plugins);
                        let cfg = &binding(&data, uid).unwrap()["binding"];
                        let seconds = cfg["interval_seconds"].as_u64().unwrap_or(60);
                        note(w, body, &format!("Refresh interval · {seconds} seconds"));
                        if !item.available {
                            button(w, body, look::tr_text("Manage plugins"), move |w| {
                                nav.open(w, Route::Plugins)
                            });
                        } else if item.enabled {
                            let (p, id) = (hub.panel.clone(), uid.clone());
                            button(w, body, "Refresh now", move |w| {
                                p.send(w, plugin_action(&id, "run"))
                            });
                        }
                        let replay = providers(&data).any(|(id, c, enabled)| {
                            enabled && id == string(cfg, "provider") && c["replay_safe"] == true
                        });
                        for d in rows(&data, "deliveries")
                            .iter()
                            .filter(|d| d["binding"] == uid.as_str())
                        {
                            plugins::delivery(&hub.panel, w, body, d, replay);
                        }
                    }
                    _ => {
                        let data = w.get(hub.folders);
                        let (cfg, status) = folder(&data, &key).unwrap();
                        let uid = if key == Key::Personal {
                            PERSONAL_FILE_ORIGIN
                        } else {
                            string(cfg, "uid")
                        };
                        selectable(w, body, &format!("File origin · {uid}"));
                        let seconds = cfg["interval_secs"].as_u64().unwrap_or(5);
                        note(
                            w,
                            body,
                            &format!(
                                "{} · Check interval {seconds} seconds",
                                directory::format_name(string(cfg, "format"))
                            ),
                        );
                        if !item.enabled {
                            note(w, body, "Changes will sync when you resume.");
                        }
                        if !rows(status, "conflicts").is_empty() {
                            look::section_heading(w, body, "Conflicts");
                            for conflict in rows(status, "conflicts") {
                                selectable(w, body, string(conflict, "path"));
                                selectable(w, body, string(conflict, "reason"));
                            }
                        }
                    }
                }
                let id = key.clone();
                let remove = look::action_button(
                    w,
                    body,
                    look::tr_text("Remove sync"),
                    hub.panel.busy,
                    look::ActionStyle::Destructive,
                    move |w| nav.open(w, Route::Remove(id.clone())),
                );
                w.set_navigates(remove, true);
            });
        });
    }

    pub(super) fn editor(
        &self,
        w: &mut W,
        body: Node,
        key: &Key,
        route: &Route,
        status: Signal<Arc<str>>,
    ) {
        let create = matches!(route, Route::New(_));
        let nav = self.nav;
        let page = route.clone();
        let saved = move |w: &mut W| nav.done(w, &page);
        let actions = match key {
            Key::Plugin(uid) => {
                let data = w.get(self.plugins);
                let existing = if create {
                    Value::Null
                } else if let Some(row) = binding(&data, uid) {
                    row["binding"].clone()
                } else {
                    note(w, body, look::tr_text("This sync is no longer available."));
                    return;
                };
                let provider = if create {
                    uid.as_str()
                } else {
                    string(&existing, "provider")
                };
                let Some((target, descriptor, _)) =
                    providers(&data).find(|(id, _, enabled)| *enabled && id == provider)
                else {
                    note(w, body, "Enable this plugin before editing its settings.");
                    button(w, body, look::tr_text("Manage plugins"), move |w| {
                        nav.open(w, Route::Plugins)
                    });
                    return;
                };
                plugins::edit(
                    &self.panel,
                    w,
                    body,
                    plugins::PluginEditor {
                        target,
                        descriptor: descriptor.clone(),
                        existing,
                        proteins: rows(&data, "proteins").to_vec(),
                        status,
                    },
                    saved,
                );
                body
            }
            _ => {
                let data = w.get(self.folders);
                let settings = if create {
                    &Value::Null
                } else if let Some((cfg, _)) = folder(&data, key) {
                    cfg
                } else {
                    note(w, body, look::tr_text("This sync is no longer available."));
                    return;
                };
                directory::edit(
                    &self.panel,
                    w,
                    body,
                    directory::Editor {
                        data: &data,
                        settings,
                        personal: key == &Key::Personal,
                        create,
                        status,
                    },
                    saved,
                )
            }
        };
        button(w, actions, look::tr(look::Tr::Cancel), move |w| nav.back(w));
    }

    fn removal_target(&self, w: &mut W, key: &Key) -> Option<Value> {
        match key {
            Key::Plugin(uid) => {
                let data = w.get(self.plugins);
                let entry = binding(&data, uid)?;
                Some(json!([entry["binding"], entry["pending"], entry["failed"]]))
            }
            _ => {
                let data = w.get(self.folders);
                let (cfg, _) = folder(&data, key)?;
                Some(json!([
                    cfg["uid"],
                    cfg["name"],
                    cfg["path"],
                    cfg["protein"],
                    cfg["format"],
                    cfg["enabled"]
                ]))
            }
        }
    }

    pub(super) fn remove(&self, w: &mut W, body: Node, key: &Key) {
        let Some(item) = self.get(w, key) else {
            note(w, body, look::tr_text("This sync is no longer available."));
            return;
        };
        section(w, body, &item.name);
        selectable(w, body, &item.direction);
        note(
            w,
            body,
            match key {
                Key::Personal => look::tr_text(
                    "Remove the personal folder settings. Existing Records and files will stay where they are.",
                ),
                Key::Folder(_) => look::tr_text(
                    "Existing Records and files will stay where they are. This file origin cannot be reused. Pause instead if you plan to resume.",
                ),
                Key::Plugin(_) => look::tr_text(
                    "Remove this connection and its delivery queue. Existing Records and previously published data will remain.",
                ),
            },
        );
        if matches!(key, Key::Plugin(_)) {
            selectable(w, body, &item.state);
        }
        let (p, key, nav) = (self.panel.clone(), key.clone(), self.nav);
        let selected = self.removal_target(w, &key);
        let (hub, target) = (self.clone(), key.clone());
        let stale =
            w.memo(move |w| selected.is_none() || hub.removal_target(w, &target) != selected);
        let notice = look::column(w, body, 0.);
        let busy = p.busy;
        let disabled = w.signal(false);
        w.effect(move |w| {
            let changed = w.read(stale);
            let pending = w.get(busy);
            w.set(disabled, pending || changed);
            if changed {
                w.untrack(|w| {
                    look::paragraph(
                        w,
                        notice,
                        look::BODY,
                        look::WARNING,
                        look::tr_text(
                            "This sync changed. Go back and review it before removing it.",
                        ),
                    );
                });
            }
        });
        let actions = look::wrap_row(w, body);
        button(w, actions, look::tr(look::Tr::Cancel), move |w| nav.back(w));
        look::action_button(
            w,
            actions,
            look::tr_text("Confirm removal"),
            disabled,
            look::ActionStyle::Destructive,
            move |w| {
                if w.read(stale) {
                    return;
                }
                let stop = item.enabled && !matches!(key, Key::Plugin(_));
                if stop && !w.operation_allowed("stop a folder sync") {
                    return;
                }
                let request = match &key {
                    Key::Personal => {
                        Request::Directory(Command::Remove(PERSONAL_FILE_ORIGIN.into()))
                    }
                    Key::Folder(uid) => Request::Directory(Command::Remove(uid.clone())),
                    Key::Plugin(uid) => plugin_action(uid, "remove_binding"),
                };
                let page = Route::Remove(key.clone());
                let id = p.item;
                p.call(w, request, move |w, _| {
                    if stop {
                        w.report_operation(id, "stop a folder sync");
                    }
                    nav.done(w, &page);
                });
            },
        );
    }
}
