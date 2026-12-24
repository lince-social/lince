use super::*;
use serde_json::json;

pub enum Command {
    Install(String),
    Operation(Value),
}

pub(super) fn mount(panel: &Rc<Panel>, w: &mut W, root: Node) {
    let snap = w.signal(Value::Null);
    panel.watch(w, Page::Plugins, move |w, v| {
        if !v.is_null() {
            w.set(snap, v.clone());
        }
    });
    build(panel, w, root, snap);
}
fn build(panel: &Rc<Panel>, w: &mut W, root: Node, snap: Signal<Value>) {
    catalog(panel, w, root, snap, true);
}

pub(super) fn packages(panel: &Rc<Panel>, w: &mut W, root: Node, snap: Signal<Value>) {
    catalog(panel, w, root, snap, false);
}

fn catalog(panel: &Rc<Panel>, w: &mut W, root: Node, snap: Signal<Value>, standalone: bool) {
    if standalone {
        line(w, root, "Plugin syncs");
    }
    line(
        w,
        root,
        "Install or update a local package, reload packages, then review and enable it. Native plugins run with your computer account’s access. Removing a package preserves Records, Sync settings and plugin state.",
    );
    let p = panel.clone();
    picker(
        w,
        root,
        "Install / update package",
        p.item,
        FileMode::Read,
        FileScope::Folder,
        move |w, g, _| p.send(w, Request::Plugin(Command::Install(g.into()))),
    );
    operation(
        panel,
        w,
        root,
        "Reload packages",
        json!({"operation":"reload"}),
    );
    operation(
        panel,
        w,
        root,
        "Clear completed delivery details",
        json!({"operation":"clear_history"}),
    );
    let loading = w.signal(true);
    look::status(w, root, "Plugin status", move |w| {
        if w.get(loading) {
            "Loading installed packages…".into()
        } else {
            "".into()
        }
    });
    let list = look::stack(w, root);
    let editor = w.signal(None::<(String, Value, Value, Vec<Value>)>);
    let licenses = w.signal(None::<Value>);
    let p = panel.clone();
    w.effect(move|w|{
        let data=&w.get(snap);
        if data.is_null(){return;}
        w.untrack(|w|{
        w.set(loading,false);
        for d in rows(data,"diagnostics"){line(w,list,d.as_str().unwrap_or(""));}
        let packages=rows(data,"packages");
        if packages.is_empty(){line(w,list,"Install with cargo xtask plugin-example, plugin-activitypub or plugin-irc <data-directory>, then reload packages here.");}
        let contribution=|target:&str|packages.iter().flat_map(|pk|rows(&pk["manifest"],"contributions").iter().map(move|c|(format!("{}/{}",string(&pk["manifest"],"id"),string(c,"id")),c))).find(|(t,_)|t==target).map(|(_,c)|c.clone());
        let mut replay=std::collections::HashMap::new();
        for status in rows(data,"bindings"){
            let b=&status["binding"];let target=string(b,"provider").to_owned();
            replay.insert(string(b,"uid").to_owned(),contribution(&target).is_some_and(|c|c["replay_safe"]==true));
            if !standalone {continue;}
            let row=look::stack(w,list);
            line(w,row,&format!("{} · {} · {} pending · {} need attention",string(b,"name"),string(status,"status"),status["pending"],status["failed"]));
            if let Some(c)=contribution(&target){let draft=(target.clone(),c,b.clone(),rows(data,"proteins").to_vec());button(w,row,"Edit",move|w|w.set(editor,Some(draft.clone())));}
            let on=b["enabled"]==true;
            let ops:&[(&str,&str)]=if on{&[("Refresh now","run"),("Stop Sync","stop")]}else{&[("Start Sync","start")]};
            for (name,op) in ops{operation(&p,w,row,name,json!({"operation":op,"binding":b["uid"]}));}
            let asking=w.signal(false);let (p2,uid)=(p.clone(),b["uid"].clone());
            w.effect(move|w|{if w.get(asking){let (p,uid)=(p2.clone(),uid.clone());w.untrack(|w|{
                operation(&p,w,row,"Confirm removal",json!({"operation":"remove_binding","binding":uid}));
                button(w,row,look::tr(look::Tr::Cancel),move|w|w.set(asking,false));
            });}else{w.untrack(|w|{button(w,row,"Remove Sync",move|w|w.set(asking,true));});}});
        }
        for package in packages{
            let manifest=&package["manifest"];let id=string(manifest,"id");let enabled=package["enabled"]==true;let compatibility=&manifest["compatibility"];
            let row=look::stack(w,list);
            line(w,row,&format!("Declared publisher: {} · Origin: {}",string(compatibility,"publisher"),string(compatibility,"origin")));
            if !rows(compatibility,"dependencies").is_empty(){line(w,row,&format!("Required packages: {}",compatibility["dependencies"]));}
            operation(&p,w,row,"Remove package; keep saved data",json!({"operation":"remove","plugin":id,"digest":package["digest"]}));
            line(w,row,&format!("{} · version {} · {}",string(manifest,"name"),string(manifest,"version"),if enabled{"Enabled"}else{"Disabled"}));
            operation(&p,w,row,if enabled{"Disable package"}else{"Enable trusted native package"},json!({"operation":"enable","plugin":id,"digest":package["digest"],"enabled":!enabled}));
            let shown=manifest.clone();button(w,row,"Licenses and credits",move|w|{w.set(editor,None);w.set(licenses,Some(shown.clone()));});
            for c in rows(manifest,"contributions"){
                let target=format!("{id}/{}",string(c,"id"));
                if c["feature"]=="schema"{line(w,row,&format!("Record schema: {} · {}",string(c,"name"),string(c,"namespace")));continue;}
                if !enabled || (!standalone && c["feature"]=="sync"){line(w,row,string(c,"name"));continue;}
                let draft=(target,c.clone(),Value::Null,rows(data,"proteins").to_vec());
                button(w,row,string(c,"name"),move|w|w.set(editor,Some(draft.clone())));
            }
        }
        for d in rows(data,"deliveries"){
            delivery(&p,w,list,d,replay.get(string(d,"binding")).copied().unwrap_or(false));
        }
        });
    });
    let p = panel.clone();
    let status = panel.feedback();
    w.effect(move |w| {
        let Some((target, descriptor, existing, proteins)) = w.get(editor) else {
            return;
        };
        w.untrack(|w| {
            if w.peek(licenses).is_some_and(|l| l.is_some()) {
                w.set(licenses, None);
            }
        });
        edit(
            &p,
            w,
            root,
            PluginEditor {
                target,
                descriptor,
                existing,
                proteins,
                status,
            },
            |_| {},
        );
        button(w, root, "Close plugin settings", move |w| {
            w.set(editor, None)
        });
    });
    w.effect(move |w| {
        let Some(manifest) = w.get(licenses) else {
            return;
        };
        w.untrack(|w| {
            for credit in rows(&manifest, "credits") {
                line(w, root, credit.as_str().unwrap_or(""));
            }
            for license in rows(&manifest, "licenses") {
                line(w, root, string(license, "name"));
                line(w, root, string(license, "text"));
            }
            button(w, root, "Close licenses", move |w| w.set(licenses, None));
        });
    });
}
pub(super) fn delivery(p: &Rc<Panel>, w: &mut W, list: Node, d: &Value, replay: bool) {
    let row = look::stack(w, list);
    let state = string(d, "state");
    line(
        w,
        row,
        &format!(
            "Delivery {} · {state} · {}",
            string(d, "record"),
            string(d, "result")
        ),
    );
    if matches!(state, "failed" | "uncertain") && replay {
        operation(
            p,
            w,
            row,
            "Retry same prepared publication",
            json!({"operation":"retry","delivery":d["uid"]}),
        );
    }
    if matches!(state, "queued" | "failed" | "uncertain") {
        operation(
            p,
            w,
            row,
            "Resolve locally without resending",
            json!({"operation":"resolve_delivery","delivery":d["uid"]}),
        );
    }
}

fn select(
    w: &mut W,
    parent: Node,
    name: &str,
    options: Vec<(String, String)>,
    selected: Signal<String>,
) {
    use lince_controls::dropdown::{DropdownDef, dropdown};
    let (ids, names): (Vec<_>, Vec<Arc<str>>) = options
        .into_iter()
        .map(|(id, label)| (id, label.into()))
        .unzip();
    let keys = ids.clone();
    look::label(w, parent, look::BODY, look::INK, name);
    dropdown(
        w,
        parent,
        DropdownDef {
            name,
            placeholder: "Choose…",
        },
        move |_| names.clone(),
        move |w| {
            let id = w.get(selected);
            keys.iter().position(|k| k == &id)
        },
        move |w, i| {
            if let Some(key) = ids.get(i) {
                w.set(selected, key.clone());
            }
        },
    );
}

pub(super) struct PluginEditor {
    pub target: String,
    pub descriptor: Value,
    pub existing: Value,
    pub proteins: Vec<Value>,
    pub status: Signal<Arc<str>>,
}

pub(super) fn edit(
    p: &Rc<Panel>,
    w: &mut W,
    root: Node,
    draft: PluginEditor,
    saved: impl Fn(&mut W) + Clone + 'static,
) {
    let PluginEditor {
        target,
        descriptor,
        existing,
        proteins,
        status,
    } = draft;
    let sync = descriptor["feature"] == "sync";
    title(w, root, string(&descriptor, "name"));
    if sync {
        note(
            w,
            root,
            "Incoming syncs read from the plugin. Outgoing syncs publish selected Records. Preview the current selection before publishing.",
        );
    }
    let mut inputs = Vec::new();
    for f in rows(&descriptor, if sync { "settings" } else { "arguments" }) {
        let key = string(f, "id");
        let initial = existing["settings"].get(key).unwrap_or(&f["default"]);
        let text = if initial.is_null() {
            String::new()
        } else if let Some(s) = initial.as_str() {
            s.into()
        } else {
            initial.to_string()
        };
        inputs.push((
            key.to_owned(),
            string(f, "kind").to_owned(),
            f["required"] == true,
            field(w, root, string(f, "name"), &text, 8192),
        ));
    }
    let name = sync.then(|| {
        field(
            w,
            root,
            "Binding name",
            existing["name"]
                .as_str()
                .unwrap_or(string(&descriptor, "name")),
            256,
        )
    });
    let interval = sync.then(|| {
        field(
            w,
            root,
            "Refresh interval in seconds",
            &existing["interval_seconds"]
                .as_u64()
                .unwrap_or(60)
                .to_string(),
            12,
        )
    });
    let filter = sync.then(|| {
        field(
            w,
            root,
            "Incoming Protein filter",
            &existing
                .get("incoming_filter")
                .cloned()
                .unwrap_or(json!([]))
                .to_string(),
            8192,
        )
    });
    let protein = w.signal(string(&existing, "protein_uid").to_owned());
    let direction = w.signal(
        existing["direction"]
            .as_str()
            .unwrap_or(if descriptor["incoming"] == true {
                "incoming"
            } else {
                "outgoing"
            })
            .to_owned(),
    );
    if sync {
        let mut options = vec![("".to_owned(), "No Protein".to_owned())];
        options.extend(
            proteins
                .iter()
                .filter_map(|r| Some((r[0].as_str()?.to_owned(), r[1].as_str()?.to_owned()))),
        );
        select(w, root, "Outgoing Protein", options, protein);
        select(
            w,
            root,
            "Direction",
            ["incoming", "outgoing", "both"]
                .into_iter()
                .filter(|&d| {
                    (d == "incoming" || descriptor["outgoing"] == true)
                        && (d == "outgoing" || descriptor["incoming"] == true)
                })
                .map(|d| (d.into(), d.into()))
                .collect(),
            direction,
        );
    }
    let new_uid = w.ext::<Uid>().map(|new| (new.0)()).unwrap_or_default();
    let preview = w.signal(None::<(Value, String)>);
    let result = w.signal(Arc::<str>::from(""));
    let fields = Rc::new(move |w: &mut W| -> Result<Value, String> {
        let mut settings = json!({});
        for (key, kind, required, n) in &inputs {
            let raw = value(w, *n);
            if raw.is_empty() {
                if *required {
                    return Err(format!("{key} is required"));
                }
                continue;
            }
            settings[key] = match kind.as_str() {
                "text" => Value::String(raw),
                "integer" => json!(
                    raw.parse::<i64>()
                        .map_err(|_| format!("{key} needs an integer"))?
                ),
                "boolean" => json!(
                    raw.parse::<bool>()
                        .map_err(|_| format!("{key} needs true or false"))?
                ),
                _ => serde_json::from_str(&raw).map_err(|e| format!("{key}: {e}"))?,
            };
        }
        if !sync {
            return Ok(json!({"operation":"invoke","contribution":target,"arguments":settings}));
        }
        Ok(
            json!({"uid":existing["uid"].as_str().unwrap_or(&new_uid),"revision":existing["revision"].as_u64().unwrap_or(0),"provider":target,"name":value(w,name.unwrap()),"interval_seconds":value(w,interval.unwrap()).parse::<u64>().map_err(|_|"Choose a positive interval")?,"incoming_filter":serde_json::from_str::<Value>(&value(w,filter.unwrap())).map_err(|e|e.to_string())?,"protein_uid":Some(w.get(protein)).filter(|s|!s.is_empty()),"direction":w.get(direction),"enabled":existing["enabled"].as_bool().unwrap_or(true),"settings":settings}),
        )
    });
    for (label, review) in if sync {
        vec![("Preview binding", true), ("Save binding", false)]
    } else {
        vec![("Invoke", false)]
    } {
        let saved = saved.clone();
        let p = p.clone();
        let fields = fields.clone();
        button(w, root, label, move |w| {
            let draft = match fields(w) {
                Ok(v) => v,
                Err(e) => {
                    w.set(status, e.into());
                    return;
                }
            };
            let cmd = if !sync {
                draft.clone()
            } else if review {
                json!({"operation":"preview","binding":draft})
            } else {
                let proof = w
                    .get(preview)
                    .filter(|(b, _)| b == &draft)
                    .map(|(_, proof)| proof);
                if draft["direction"] != "incoming" && proof.is_none() {
                    w.set(status, "Preview these outgoing settings first".into());
                    return;
                }
                json!({"operation":"save_binding","binding":draft,"preview":proof})
            };
            let saved = saved.clone();
            p.call(w, Request::Plugin(Command::Operation(cmd)), move |w, v| {
                if !w.rt.signal_alive(result.id) {
                    return;
                }
                if review && let Some(token) = v["preview"].as_str() {
                    w.set(preview, Some((draft.clone(), token.into())));
                }
                if sync && !review {
                    saved(w);
                } else {
                    w.set(result, pretty(v).into());
                }
            });
        });
    }
    look::status(w, root, "Result", move |w| w.get(result));
}

fn line(w: &mut W, p: Node, s: &str) {
    look::paragraph(w, p, look::SMALL, look::INK, s);
}
fn operation(p: &Rc<Panel>, w: &mut W, root: Node, label: &str, operation: Value) {
    let p = p.clone();
    button(w, root, label, move |w| {
        p.send(w, Request::Plugin(Command::Operation(operation.clone())))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::testing::double;

    #[test]
    fn a_package_shows_its_licenses_and_credits() {
        let kept = Rc::new(Cell::new(None::<Signal<Value>>));
        let k = kept.clone();
        let mut d = double(move |w, item, root| {
            w.set_ext(Rc::new(Host(Rc::new(|_, _, _| Err("offline".into())))));
            let p = Panel::new(w, item, Page::Plugins);
            let snap = w.signal(Value::Null);
            build(&p, w, root, snap);
            k.set(Some(snap));
        });
        let snap = kept.get().expect("built");
        d.w().set(snap,json!({"packages":[{"enabled":false,"digest":"d","manifest":{"id":"example","name":"Example","version":"1","contributions":[],"compatibility":{},
            "licenses":[{"name":"Test license","text":"License text"}],"credits":["Author"]}}]}));
        d.pump();
        d.click(Role::Button, "Licenses and credits")
            .expect("the package's button");
        d.pump();
        for text in ["Author", "Test license", "License text"] {
            assert!(d.find(Role::Label, text).is_some(), "{text}");
        }
        d.click(Role::Button, "Close licenses")
            .expect("Close licenses");
        d.pump();
        assert!(d.find(Role::Label, "Test license").is_none());
    }
}
