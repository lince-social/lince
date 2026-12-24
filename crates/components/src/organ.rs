use crate::composition::{self, MAX_BYTES};
use lince_content::bus::{MutationId, RecordId, SubDemand, SubId, Value};
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::store::ReceiptState;
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, ShellEvent, World};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub const QUERY: &str =
    r#"{"source":"record","where":[{"kind_eq":"sand"}],"fields":["uid","head","body"]}"#;

pub const PACKAGES: &str = r#"{"source":"sand-packages","organ":null,"offset":0}"#;

pub const PACKAGE_FIELDS: [&str; 8] = [
    "name",
    "kind",
    "author",
    "execution",
    "public",
    "origin_verified",
    "origin",
    "version",
];

pub const MANIFEST_FIELDS: [&str; 5] = ["name", "permissions", "licenses", "credits", "payload"];

pub fn package_query(package: u64) -> String {
    format!(r#"{{"source":"sand-package","package":{package}}}"#)
}

pub fn receive_action(package: u64) -> String {
    format!(r#"{{"action":"sand-package","operation":"receive","package":{package}}}"#)
}

use crate::look::{INK, MUTED};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrganDef {
    pub sub: SubId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrganOp {
    Add { name: Arc<str>, body: Arc<str> },
    Save { name: Arc<str>, items: Vec<ItemId> },
    Replace {
        record: RecordId,
        name: Arc<str>,
        items: Vec<ItemId>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum RemoteAsk {
    Connect,
    Login {
        username: String,
        password: String,
    },
    Query(serde_json::Value),
    Act(serde_json::Value),
}

pub struct RemoteOrgan {
    #[expect(
        clippy::type_complexity,
        reason = "a host's callback, spelled where it is installed"
    )]
    pub ask: Rc<
        dyn Fn(&mut World, ItemId, Arc<str>, RemoteAsk, Rc<dyn Fn(&mut World, &serde_json::Value)>),
    >,
    #[expect(
        clippy::type_complexity,
        reason = "a host's callback, spelled where it is installed"
    )]
    pub uid: Rc<dyn Fn(&World, RecordId) -> Option<Arc<str>>>,
}

pub const CONTACTS: &str = r#"{"source":"record","where":[{"kind_eq":"organ"}],"fields":["uid","head","slug"],"order":[{"asc":"head"}],"limit":32}"#;

pub fn remote_query() -> serde_json::Value {
    serde_json::json!({"source":"record","where":[{"kind_eq":"sand"},{"text_contains":composition::FORMAT}],"fields":["uid","head","body"],"order":[{"asc":"head"}],"limit":null})
}

pub fn package_action(kind: &str, license: &str, text: &str, credits: &[String]) -> String {
    serde_json::json!({"action":"sand-package","operation":"save","kind":kind,"license":license,"license_text":text,"credits":credits}).to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Inspected {
    Checking,
    Ok {
        name: Arc<str>,
        parts: usize,
        origin: Option<Arc<str>>,
        bytes: usize,
    },
    Rejected(Arc<str>),
}

type Checked = (Arc<str>, usize, Option<Arc<str>>);

pub struct Organ {
    pub status: Signal<Option<Arc<str>>>,
    pub open: Signal<Option<(RecordId, Inspected)>>,
    pub pending: Signal<Option<(MutationId, &'static str)>>,
    pub package: Signal<Option<(u64, SubId)>>,
    pub source: Signal<Option<(Arc<str>, Arc<str>)>>,
    #[expect(
        clippy::type_complexity,
        reason = "a signal of the shown values, spelled where it is read"
    )]
    pub remote: Signal<Option<Arc<Vec<(Arc<str>, Arc<str>, Arc<str>)>>>>,
    pub remote_open: Signal<Option<(Arc<str>, Inspected)>>,
    pub login: Signal<bool>,
    pub selection: Signal<Vec<ItemId>>,
    libraries: RefCell<Vec<ItemId>>,
    remote_compose: RefCell<Option<(ItemId, Option<Arc<str>>)>>,
    ops: RefCell<Vec<OrganOp>>,
}

impl std::fmt::Debug for Organ {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Organ").finish_non_exhaustive()
    }
}

pub fn create_action(name: &str, body: &str) -> String {
    let esc = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"{{"action":"create-record","kind":"sand","head":{},"body":{}}}"#,
        esc(name),
        esc(body)
    )
}

impl Organ {
    pub fn new(w: &mut World) -> Rc<Organ> {
        let root = w.rt().root();
        let o = w.within(root, |w| Organ {
            status: w.signal(None),
            open: w.signal(None),
            pending: w.signal(None),
            package: w.signal(None),
            source: w.signal(None),
            remote: w.signal(None),
            remote_open: w.signal(None),
            login: w.signal(false),
            selection: w.signal(Vec::new()),
            libraries: RefCell::new(Vec::new()),
            remote_compose: RefCell::new(None),
            ops: RefCell::new(Vec::new()),
        });
        let o = Rc::new(o);
        w.set_ext(o.clone());
        let heard = o.clone();
        w.within(root, |w| {
            w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
                if let ShellEvent::Selection { items, .. } = ev
                    && !items.is_empty()
                    && !items.iter().any(|i| heard.libraries.borrow().contains(i))
                {
                    w.set(heard.selection, items.clone());
                }
            }))
        });
        o
    }

    pub fn take_ops(&self) -> Vec<OrganOp> {
        std::mem::take(&mut *self.ops.borrow_mut())
    }

    pub fn save(&self, w: &mut World, name: &str, body: &str) -> Result<MutationId, Arc<str>> {
        let name = crate::castles::check_name(name).map_err(Arc::from)?;
        if body.len() > MAX_BYTES {
            return Err(Arc::from("A component is at most 256 KiB"));
        }
        composition::decode(body).map_err(Arc::<str>::from)?;
        let id = w.action(None, &create_action(&name, body));
        w.set(self.pending, Some((id, "Saved to the Organ")));
        Ok(id)
    }

    pub fn delete(&self, w: &mut World, record: RecordId) {
        let id = w.delete_record(record);
        w.set(self.pending, Some((id, "Deleted")));
        if w.peek(self.open)
            .flatten()
            .is_some_and(|(r, _)| r == record)
        {
            w.set(self.open, None);
        }
    }

    pub fn inspect(self: &Rc<Self>, w: &mut World, record: RecordId, body: Arc<str>) {
        w.set(self.open, Some((record, Inspected::Checking)));
        let me = self.clone();
        let bytes = body.len();
        w.job(
            move || {
                let origin = serde_json::from_str::<composition::Document>(&body)
                    .ok()
                    .and_then(|d| d.composition.origin)
                    .map(|o| {
                        Arc::<str>::from(format!("agent {} · conversation {}", o.agent, o.thread))
                    });
                composition::decode(&body)
                    .map(|c| (c.name.clone(), c.parts.len(), origin))
                    .map_err(Arc::<str>::from)
            },
            move |w: &mut World, r: Result<Checked, Arc<str>>| {
                let still = w.peek(me.open).flatten().is_some_and(|(o, _)| o == record);
                if still {
                    let shown = match r {
                        Ok((name, parts, origin)) => Inspected::Ok {
                            name,
                            parts,
                            origin,
                            bytes,
                        },
                        Err(e) => Inspected::Rejected(e),
                    };
                    w.set(me.open, Some((record, shown)));
                }
            },
        );
    }

    pub fn inspect_remote(self: &Rc<Self>, w: &mut World, uid: Arc<str>, body: Arc<str>) {
        w.set(self.remote_open, Some((uid.clone(), Inspected::Checking)));
        let me = self.clone();
        let bytes = body.len();
        w.job(
            move || {
                let origin = serde_json::from_str::<composition::Document>(&body)
                    .ok()
                    .and_then(|d| d.composition.origin)
                    .map(|o| {
                        Arc::<str>::from(format!("agent {} · conversation {}", o.agent, o.thread))
                    });
                composition::decode(&body)
                    .map(|c| (c.name.clone(), c.parts.len(), origin))
                    .map_err(Arc::<str>::from)
            },
            move |w: &mut World, r: Result<Checked, Arc<str>>| {
                if w.peek(me.remote_open)
                    .flatten()
                    .is_some_and(|(o, _)| o == uid)
                {
                    let shown = match r {
                        Ok((name, parts, origin)) => Inspected::Ok {
                            name,
                            parts,
                            origin,
                            bytes,
                        },
                        Err(e) => Inspected::Rejected(e),
                    };
                    w.set(me.remote_open, Some((uid.clone(), shown)));
                }
            },
        );
    }

    pub fn add(&self, name: Arc<str>, body: Arc<str>) {
        self.ops.borrow_mut().push(OrganOp::Add { name, body });
    }

    pub fn save_selection(&self, w: &mut World, name: &str) -> Result<(), Arc<str>> {
        let name = crate::castles::check_name(name)
            .map_err(|_| Arc::<str>::from("Use a component name of 1–80 characters"))?;
        let items = w.peek(self.selection).unwrap_or_default();
        if items.is_empty() {
            return Err(Arc::from("Select Sands or a group on your canvas first"));
        }
        self.ops.borrow_mut().push(OrganOp::Save { name, items });
        w.set(self.status, Some(Arc::from("Saving…")));
        Ok(())
    }

    pub fn replace(&self, w: &mut World, record: RecordId, name: &str) -> Result<(), Arc<str>> {
        let name = crate::castles::check_name(name)
            .map_err(|_| Arc::<str>::from("Use a component name of 1–80 characters"))?;
        let items = w.peek(self.selection).unwrap_or_default();
        if items.is_empty() {
            return Err(Arc::from("Select Sands or a group on your canvas first"));
        }
        self.ops.borrow_mut().push(OrganOp::Replace {
            record,
            name,
            items,
        });
        w.set(self.status, Some(Arc::from("Saving…")));
        Ok(())
    }

    pub fn rename(
        &self,
        w: &mut World,
        record: RecordId,
        name: &str,
    ) -> Result<MutationId, Arc<str>> {
        let name = crate::castles::check_name(name)
            .map_err(|_| Arc::<str>::from("Use a component name of 1–80 characters"))?;
        let head = w
            .schema
            .id("head")
            .ok_or_else(|| Arc::<str>::from("Component names are unavailable"))?;
        let id = w.mutate(record, head, Value::Text(name));
        w.set(self.pending, Some((id, "Renamed")));
        Ok(id)
    }

    pub fn composed(
        self: &Rc<Self>,
        w: &mut World,
        target: Option<RecordId>,
        name: &str,
        body: Result<String, String>,
    ) {
        let remote = self.remote_compose.borrow_mut().take();
        let body = match body {
            Ok(b) => b,
            Err(e) => return w.set(self.status, Some(Arc::from(e))),
        };
        if let Some((item, replaced)) = remote {
            if body.len() > MAX_BYTES {
                return w.set(
                    self.status,
                    Some(Arc::from("A component is at most 256 KiB")),
                );
            }
            if let Err(e) = composition::decode(&body) {
                return w.set(self.status, Some(Arc::from(e)));
            }
            let (action, done) = match replaced {
                None => (
                    serde_json::from_str(&create_action(name, &body)).unwrap_or_default(),
                    "Saved to the Organ",
                ),
                Some(uid) => (
                    serde_json::json!({"action":"edit-record-text","target":&*uid,"head":name,"body":body}),
                    "Component replaced",
                ),
            };
            return self.remote_change(w, item, action, done);
        }
        let Some(record) = target else {
            if let Err(e) = self.save(w, name, &body) {
                w.set(self.status, Some(e));
            }
            return;
        };
        if let Err(e) = composition::decode(&body) {
            return w.set(self.status, Some(Arc::from(e)));
        }
        if self.rename(w, record, name).is_err() {
            return;
        }
        let Some(field) = w.schema.id("body") else {
            return;
        };
        let id = w.mutate(record, field, Value::Text(Arc::from(body)));
        w.set(self.pending, Some((id, "Component replaced")));
    }

    pub fn save_package(
        &self,
        w: &mut World,
        record: RecordId,
        kind: &str,
        license: &str,
        text: &str,
        credits: &str,
    ) -> MutationId {
        let credits: Vec<String> = credits
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();
        let id = w.action(
            Some(record),
            &package_action(kind, license.trim(), text, &credits),
        );
        w.set(self.pending, Some((id, "Package saved. Select it in your local library to review its publication and execution choices.")));
        id
    }

    pub fn choose(
        self: &Rc<Self>,
        w: &mut World,
        item: ItemId,
        organ: Option<(Arc<str>, Arc<str>)>,
    ) {
        w.set(self.source, organ.clone());
        w.set(self.remote, None);
        w.set(self.remote_open, None);
        w.set(self.open, None);
        w.set(self.login, false);
        self.refresh(w, item);
    }

    pub fn refresh(self: &Rc<Self>, w: &mut World, item: ItemId) {
        if w.peek(self.source).flatten().is_none() {
            return w.set(self.status, Some(Arc::from("Components loaded")));
        }
        w.set(self.status, Some(Arc::from("Connecting…")));
        self.remote_ask(w, item, RemoteAsk::Connect, move |me, w, v| {
            if v["login_required"] == true {
                w.set(me.login, true);
                w.set(
                    me.status,
                    Some(Arc::from("Log in to this Organ to see its components")),
                );
            } else {
                me.list(w, item);
            }
        });
    }

    pub fn log_in(
        self: &Rc<Self>,
        w: &mut World,
        item: ItemId,
        username: String,
        password: String,
    ) {
        w.set(self.status, Some(Arc::from("Logging in…")));
        self.remote_ask(
            w,
            item,
            RemoteAsk::Login { username, password },
            move |me, w, _| {
                w.set(me.login, false);
                me.list(w, item);
            },
        );
    }

    fn list(self: &Rc<Self>, w: &mut World, item: ItemId) {
        self.remote_ask(w, item, RemoteAsk::Query(remote_query()), |me, w, v| {
            let text = |r: &serde_json::Value, k: &str| r[k].as_str().map(Arc::<str>::from);
            let rows = v
                .as_array()
                .map(|rows| {
                    rows.iter()
                        .filter_map(|r| {
                            Some((
                                text(r, "uid")?,
                                text(r, "head").unwrap_or_else(|| Arc::from("Component")),
                                text(r, "body").unwrap_or_else(|| Arc::from("")),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            w.set(me.remote, Some(Arc::new(rows)));
            w.set(me.status, Some(Arc::from("Components loaded")));
        });
    }

    pub fn save_selection_remote(
        &self,
        w: &mut World,
        item: ItemId,
        name: &str,
        replaced: Option<Arc<str>>,
    ) -> Result<(), Arc<str>> {
        let previous = self.remote_compose.replace(Some((item, replaced)));
        self.save_selection(w, name).inspect_err(|_| {
            self.remote_compose.replace(previous);
        })
    }

    pub fn rename_remote(
        self: &Rc<Self>,
        w: &mut World,
        item: ItemId,
        uid: &str,
        name: &str,
    ) -> Result<(), Arc<str>> {
        let name = crate::castles::check_name(name)
            .map_err(|_| Arc::<str>::from("Use a component name of 1–80 characters"))?;
        self.remote_change(
            w,
            item,
            serde_json::json!({"action":"edit-record-text","target":uid,"head":&*name}),
            "Renamed",
        );
        Ok(())
    }

    pub fn delete_remote(self: &Rc<Self>, w: &mut World, item: ItemId, uid: &str) {
        w.set(self.remote_open, None);
        self.remote_change(
            w,
            item,
            serde_json::json!({"action":"delete-record","target":uid}),
            "Deleted",
        );
    }

    fn remote_change(
        self: &Rc<Self>,
        w: &mut World,
        item: ItemId,
        action: serde_json::Value,
        done: &'static str,
    ) {
        w.set(self.status, Some(Arc::from("Saving…")));
        self.remote_ask(w, item, RemoteAsk::Act(action), move |me, w, _| {
            w.set(me.status, Some(Arc::from(done)));
            me.list(w, item);
        });
    }

    fn remote_ask(
        self: &Rc<Self>,
        w: &mut World,
        item: ItemId,
        ask: RemoteAsk,
        then: impl Fn(&Rc<Self>, &mut World, &serde_json::Value) + 'static,
    ) {
        let Some((uid, _)) = w.peek(self.source).flatten() else {
            return;
        };
        let Some(hook) = w.ext::<RemoteOrgan>() else {
            return w.set(
                self.status,
                Some(Arc::from(
                    "Connecting to other Organs is not available here",
                )),
            );
        };
        let (me, asked) = (self.clone(), uid.clone());
        (hook.ask)(
            w,
            item,
            uid,
            ask,
            Rc::new(move |w: &mut World, v: &serde_json::Value| {
                if w.peek(me.source).flatten().is_some_and(|(u, _)| u == asked) {
                    then(&me, w, v);
                }
            }),
        );
    }

    pub fn show_package(&self, w: &mut World, item: ItemId, package: u64) {
        if let Some((_, old)) = w.peek(self.package).flatten() {
            w.unsubscribe(old);
        }
        let sub = w.own_sub();
        let fields: Vec<_> = MANIFEST_FIELDS
            .iter()
            .chain(PACKAGE_FIELDS.iter())
            .filter_map(|f| w.schema.id(f))
            .collect();
        w.open_query(
            item,
            sub,
            Arc::from(package_query(package)),
            SubDemand {
                live: true,
                window: 0..1,
                fields: fields.into(),
                keys_only: false,
            },
        );
        w.set(self.package, Some((package, sub)));
    }

    pub fn receive(&self, w: &mut World) -> Option<MutationId> {
        let (package, sub) = w.peek(self.package).flatten()?;
        manifest(w, sub)?;
        let id = w.action(None, &receive_action(package));
        w.set(
            self.pending,
            Some((
                id,
                "Received into the Organ: add it to the canvas from the list above",
            )),
        );
        Some(id)
    }
}

fn manifest(w: &mut World, sub: SubId) -> Option<[Arc<str>; 4]> {
    let key = *w.sub_keys(sub).first()?;
    let record = w.sub_record(sub, key)?;
    let field = |w: &mut World, name: &str| {
        w.schema
            .id(name)
            .map(|f| w.cell(record, f).display())
            .unwrap_or_else(|| Arc::from(""))
    };
    Some([
        field(w, "name"),
        field(w, "permissions"),
        field(w, "licenses"),
        field(w, "credits"),
    ])
}

pub fn asks_for(permissions: &str) -> String {
    let inner = permissions
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .replace('"', "");
    let each: Vec<&str> = inner
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if each.is_empty() {
        "It asks for no permissions.".to_string()
    } else {
        format!("It asks for: {}.", each.join(", "))
    }
}

fn packages(w: &mut World, item: ItemId, col: NodeIdx, organ: &Rc<Organ>) {
    let heading = w.label(
        col,
        LayoutStyle::default(),
        text(18.0, INK),
        "Public Sands and Castles",
    );
    w.semantics(
        heading,
        Semantics {
            role: Role::Label,
            name: Some("packages".into()),
            ..Default::default()
        },
    );
    w.label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), text(14.0, INK), "Choose an Organ contact to browse its published packages. Saved and received packages start private. Receiving preserves a package in your library; adding it to the canvas is a separate action.");
    let psub = w.own_sub();
    let fields: Vec<_> = PACKAGE_FIELDS
        .iter()
        .filter_map(|f| w.schema.id(f))
        .collect();
    w.open_query(
        item,
        psub,
        Arc::from(PACKAGES),
        SubDemand {
            live: true,
            window: 0..u32::MAX,
            fields: fields.into(),
            keys_only: false,
        },
    );
    let list = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    let o = organ.clone();
    w.effect(move |w| {
        let keys = w.sub_keys(psub);
        if keys.is_empty() {
            w.label(
                list,
                LayoutStyle::default(),
                text(13.0, MUTED),
                "No packages from contacts.",
            );
            return;
        }
        for key in keys.iter().copied() {
            let Some(record) = w.sub_record(psub, key) else {
                continue;
            };
            let get = |w: &mut World, name: &str| {
                w.schema
                    .id(name)
                    .map(|f| w.store.peek(record, f).display())
                    .unwrap_or_else(|| Arc::from(""))
            };
            let (name, author, version, verified) = (
                get(w, "name"),
                get(w, "author"),
                get(w, "version"),
                get(w, "origin_verified"),
            );
            let r = w.node(
                list,
                NodeKind::Box,
                LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0),
                Visual::NONE,
            );
            let by = if author.is_empty() {
                String::new()
            } else {
                format!(" by {author}")
            };
            let v = if version.is_empty() {
                String::new()
            } else {
                format!(" · {version}")
            };
            let checked = if &*verified == "true" {
                " · origin verified"
            } else {
                ""
            };
            let line = w.label(
                r,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                text(13.0, INK),
                &format!("{name}{by}{v}{checked}"),
            );
            w.semantics(
                line,
                Semantics {
                    role: Role::Label,
                    name: Some(name.clone()),
                    ..Default::default()
                },
            );
            let o1 = o.clone();
            button(w, r, "Show", &format!("Show package {name}"), move |w| {
                o1.show_package(w, item, key)
            });
        }
    });
    let shown = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    let o = organ.clone();
    w.effect(move |w| {
        let Some((_, sub)) = w.get(o.package) else {
            return;
        };
        let Some([name, permissions, licenses, credits]) = manifest(w, sub) else {
            w.label(
                shown,
                LayoutStyle::default(),
                text(12.0, MUTED),
                "Loading the package…",
            );
            return;
        };
        let asks = w.label(
            shown,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            text(13.0, INK),
            &format!("“{name}”. {}", asks_for(&permissions)),
        );
        w.semantics(
            asks,
            Semantics {
                role: Role::Label,
                name: Some("asks for".into()),
                ..Default::default()
            },
        );
        for (what, v) in [("Licences", licenses), ("Credits", credits)] {
            if !v.trim().is_empty() {
                let l = w.label(
                    shown,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    text(12.0, MUTED),
                    &format!("{what}: {v}"),
                );
                w.semantics(
                    l,
                    Semantics {
                        role: Role::Label,
                        name: Some(what.to_lowercase().into()),
                        ..Default::default()
                    },
                );
            }
        }
        let o1 = o.clone();
        button(w, shown, "Receive", &format!("Receive {name}"), move |w| {
            o1.receive(w);
        });
    });
    w.label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), text(14.0, INK), "Create a package from a component selected in the local Organ library below. Include its license text and any dependency licenses and credits. This saves an immutable private snapshot; publication is a separate choice.");
    let license = crate::parts::field(w, col, "License name", "License name");
    let license_text = text_area(w, col, "License text (include dependency licenses)");
    let credits = text_area(w, col, "Credits (one per line)");
    let controls = crate::parts::row(w, col);
    for (caption, kind) in [
        ("Save private Sand package", "sand"),
        ("Save private Castle package", "castle"),
    ] {
        let o = organ.clone();
        button(w, controls, caption, caption, move |w| {
            if w.peek(o.source).flatten().is_some() {
                return w.set(
                    o.status,
                    Some(Arc::from(
                        "Select a component in the local Organ library first",
                    )),
                );
            }
            let Some((record, _)) = w.peek(o.open).flatten() else {
                return w.set(
                    o.status,
                    Some(Arc::from("Select a saved local component first")),
                );
            };
            let field = |w: &World, f: NodeIdx| w.field_text(f).unwrap_or_default().to_string();
            let (l, t, c) = (field(w, license), field(w, license_text), field(w, credits));
            o.save_package(w, record, kind, &l, &t, &c);
        });
    }
}

fn text_area(w: &mut World, parent: NodeIdx, caption: &str) -> NodeIdx {
    crate::parts::label(w, parent, crate::parts::CAPTION, caption);
    let l = LayoutStyle::default()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fixed(
            AREA_LINES * crate::parts::INPUT * 1.25 + 2.0 * crate::parts::FIELD_PAD,
        ))
        .pad(crate::parts::FIELD_PAD)
        .scroll_y();
    let f = w.field(
        parent,
        l,
        crate::look::field_visual(),
        crate::parts::text(crate::parts::INPUT),
        lince_content::world::FieldBinding::Local,
        true,
    );
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = 65_536;
    }
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some(caption.to_string().into()),
            ..Default::default()
        },
    );
    f
}
const AREA_LINES: f32 = 3.0;

fn text(size: f32, colour: u32) -> TextStyle {
    let size = if size >= 15.0 { TITLE } else { LABEL };
    TextStyle {
        face: 0,
        size,
        line_height: 1.2,
        colour,
    }
}
const TITLE: f32 = 18.0;
const LABEL: f32 = 14.0;

fn button(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    crate::parts::named_button(w, parent, label, name, f)
}

pub fn organ_castle(def: OrganDef, organ: Rc<Organ>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let sub = def.sub;
        let fields: Vec<_> = ["head", "body"]
            .iter()
            .filter_map(|f| w.schema.id(f))
            .collect();
        w.open_query(
            item,
            sub,
            Arc::from(QUERY),
            SubDemand {
                live: true,
                window: 0..u32::MAX,
                fields: fields.into(),
                keys_only: false,
            },
        );
        let (head, body) = (w.schema.id("head"), w.schema.id("body"));
        if !organ.libraries.borrow().contains(&item) {
            organ.libraries.borrow_mut().push(item);
        }
        let frame = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(crate::parts::PANEL_PAD)
                .clip(),
            crate::look::card_visual(),
        );
        let scroll = w.node(
            frame,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .scroll_y(),
            Visual::NONE,
        );
        w.semantics(
            scroll,
            Semantics {
                role: Role::Group,
                name: Some("Organ library".into()),
                ..Default::default()
            },
        );
        let col = w.node(
            scroll,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .gap(crate::parts::GAP),
            Visual::NONE,
        );
        packages(w, item, col, &organ);
        let title = w.label(
            col,
            LayoutStyle::default(),
            text(18.0, INK),
            "Organ components",
        );
        w.semantics(
            title,
            Semantics {
                role: Role::Label,
                name: Some("Organ components".into()),
                ..Default::default()
            },
        );
        let o = organ.clone();
        let library = w.bound_label(col, LayoutStyle::default(), text(14.0, INK), move |w| {
            Arc::from(format!(
                "Library: {}",
                w.get(o.source)
                    .map_or_else(|| Arc::from("Local Organ"), |(_, title)| title)
            ))
        });
        w.semantics(
            library,
            Semantics {
                role: Role::Label,
                name: Some("Library".into()),
                ..Default::default()
            },
        );
        let organs = crate::parts::row(w, col);
        let csub = w.own_sub();
        let cfields: Vec<_> = ["head", "slug"]
            .iter()
            .filter_map(|f| w.schema.id(f))
            .collect();
        w.open_query(
            item,
            csub,
            Arc::from(CONTACTS),
            SubDemand {
                live: true,
                window: 0..32,
                fields: cfields.into(),
                keys_only: false,
            },
        );
        let slug = w.schema.id("slug");
        let o = organ.clone();
        w.effect(move |w| {
            let keys = w.sub_keys(csub);
            let o1 = o.clone();
            button(w, organs, "Local Organ", "Local Organ", move |w| {
                o1.choose(w, item, None)
            });
            let uid_of = w.ext::<RemoteOrgan>().map(|r| r.uid.clone());
            for key in keys {
                let Some(record) = w.sub_record(csub, key) else {
                    continue;
                };
                if slug.is_some_and(|f| &*w.store.peek(record, f).display() == "local-organ") {
                    continue;
                }
                let Some(uid) = uid_of.as_ref().and_then(|u| u(w, record)) else {
                    continue;
                };
                let title = head
                    .map(|f| w.store.peek(record, f).display())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| uid.clone());
                let o1 = o.clone();
                let chosen = (uid, title.clone());
                button(w, organs, &title, &format!("Organ {title}"), move |w| {
                    o1.choose(w, item, Some(chosen.clone()))
                });
            }
        });
        let o = organ.clone();
        button(
            w,
            col,
            "Refresh components",
            "Refresh components",
            move |w| o.refresh(w, item),
        );
        let o = organ.clone();
        let said = w.memo(move |w| {
            if let Some((id, done)) = w.get(o.pending) {
                match w.receipt(id) {
                    Some(ReceiptState::Pending) | Some(ReceiptState::Journaled) => {
                        return Arc::from("Working…");
                    }
                    Some(ReceiptState::Accepted { .. }) => return Arc::from(done),
                    Some(ReceiptState::Refused(why)) => return why,
                    None => {}
                }
            }
            w.get(o.status).unwrap_or_else(|| Arc::from(""))
        });
        let line = LayoutStyle::default().w(Sizing::Fill(1.0));
        let status = w.bound_label(col, line, text(14.0, INK), move |w| w.read(said));
        w.semantics(
            status,
            Semantics {
                role: Role::Label,
                live: Some(Live::Polite),
                ..Default::default()
            },
        );
        w.effect(move |w| {
            let empty = w.read(said).is_empty();
            w.untrack(|w| {
                w.set_layout(
                    status,
                    if empty {
                        line.h(Sizing::Fixed(0.0))
                    } else {
                        line
                    },
                )
            });
        });
        let login = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .gap(crate::parts::GAP),
            Visual::NONE,
        );
        let o = organ.clone();
        w.effect(move |w| {
            if !w.get(o.login) {
                return;
            }
            let o = o.clone();
            w.untrack(move |w| {
                let user = crate::parts::field(w, login, "Username", "Username");
                let password = crate::parts::field(w, login, "Password", "Password");
                if let Some(f) = w.fields.get_mut(&password) {
                    f.field.secret = true;
                }
                button(w, login, "Log in", "Log in", move |w| {
                    let (u, p) = (
                        w.field_text(user).unwrap_or_default().to_string(),
                        w.field_text(password).unwrap_or_default().to_string(),
                    );
                    w.set_field_text(password, "");
                    o.log_in(w, item, u, p);
                });
            });
        });
        w.label(
            col,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            text(14.0, INK),
            "Select Sands or a group on your canvas, then save a component to this Organ.",
        );
        let name = crate::parts::field(w, col, "Component name", "Component name");
        if let Some(f) = w.fields.get_mut(&name) {
            f.field.max_chars = 80;
        }
        let o = organ.clone();
        let chosen_name = w.memo(move |w| match (w.get(o.open), w.get(o.remote_open)) {
            (Some((record, _)), _) => head.map(|f| w.cell(record, f).display()),
            (_, Some((uid, _))) => w
                .get(o.remote)
                .and_then(|rows| rows.iter().find(|r| r.0 == uid).map(|r| r.1.clone())),
            _ => None,
        });
        w.effect(move |w| {
            if let Some(n) = w.read(chosen_name) {
                w.untrack(|w| w.set_field_text(name, &n));
            }
        });
        let remote = |w: &mut World, o: &Rc<Organ>| w.peek(o.source).flatten().is_some();
        let o = organ.clone();
        button(
            w,
            col,
            "Save selection as new component",
            "Save selection as new component",
            move |w| {
                let n = w.field_text(name).unwrap_or_default().to_string();
                let saved = if remote(w, &o) {
                    o.save_selection_remote(w, item, &n, None)
                } else {
                    o.save_selection(w, &n)
                };
                if let Err(e) = saved {
                    w.set(o.status, Some(e));
                }
            },
        );
        let list = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .gap(crate::parts::GAP),
            Visual::NONE,
        );
        let o = organ.clone();
        w.effect(move |w| {
            if w.get(o.source).is_some() {
                let rows = w.get(o.remote);
                let chosen = w.get(o.remote_open).map(|(u, _)| u);
                if rows.as_ref().is_none_or(|r| r.is_empty()) {
                    if rows.is_some() {
                        w.label(
                            list,
                            LayoutStyle::default(),
                            text(14.0, INK),
                            "No components in this Organ.",
                        );
                    }
                    return;
                }
                for (uid, name, doc) in rows.iter().flat_map(|r| r.iter()) {
                    let (uid, doc) = (uid.clone(), doc.clone());
                    let caption = if chosen.as_ref() == Some(&uid) {
                        format!("Selected: {name}")
                    } else {
                        name.to_string()
                    };
                    let o1 = o.clone();
                    button(w, list, &caption, &format!("Select {name}"), move |w| {
                        o1.inspect_remote(w, uid.clone(), doc.clone())
                    });
                }
                return;
            }
            let keys = w.sub_keys(sub);
            let chosen = w.get(o.open).map(|(r, _)| r);
            if keys.is_empty() {
                w.label(
                    list,
                    LayoutStyle::default(),
                    text(14.0, INK),
                    "No components in this Organ.",
                );
                return;
            }
            let records: Vec<RecordId> = w
                .store
                .subs
                .get(&sub)
                .map(|s| {
                    keys.iter()
                        .filter_map(|k| s.records.get(k).copied())
                        .collect()
                })
                .unwrap_or_default();
            for record in records {
                let name = head
                    .map(|f| w.store.peek(record, f).display())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| Arc::from("Component"));
                let caption = if chosen == Some(record) {
                    format!("Selected: {name}")
                } else {
                    name.to_string()
                };
                let o1 = o.clone();
                button(w, list, &caption, &format!("Select {name}"), move |w| {
                    let b = body
                        .map(|f| w.store.peek(record, f).display())
                        .unwrap_or_else(|| Arc::from(""));
                    o1.inspect(w, record, b);
                });
            }
        });
        let controls = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::wrap()
                .w(Sizing::Fill(1.0))
                .gaps(crate::parts::ROW_GAP[0], crate::parts::ROW_GAP[1]),
            Visual::NONE,
        );
        let o = organ.clone();
        button(
            w,
            controls,
            "Add independent local copy",
            "Add independent local copy",
            move |w| {
                if let Some((uid, _)) = w.peek(o.remote_open).flatten() {
                    let Some((_, n, b)) = w
                        .peek(o.remote)
                        .flatten()
                        .and_then(|rows| rows.iter().find(|r| r.0 == uid).cloned())
                    else {
                        return;
                    };
                    o.add(n.clone(), b);
                    w.set(o.status, Some(Arc::from(format!("Added {n} as an independent local copy. Its controls use your local Organ authority."))));
                    return;
                }
                let Some((record, _)) = w.peek(o.open).flatten() else {
                    w.set(o.status, Some(Arc::from("Select a component first")));
                    return;
                };
                let b = body
                    .map(|f| w.store.peek(record, f).display())
                    .unwrap_or_else(|| Arc::from(""));
                let n = head
                    .map(|f| w.store.peek(record, f).display())
                    .unwrap_or_else(|| Arc::from(""));
                o.add(n.clone(), b);
                w.set(
                    o.status,
                    Some(Arc::from(format!("Adding “{n}” to the canvas"))),
                );
            },
        );
        let o = organ.clone();
        button(w, controls, "Rename", "Rename", move |w| {
            if remote(w, &o) {
                let Some((uid, _)) = w.peek(o.remote_open).flatten() else {
                    return w.set(o.status, Some(Arc::from("Select a component first")));
                };
                let n = w.field_text(name).unwrap_or_default().to_string();
                if let Err(e) = o.rename_remote(w, item, &uid, &n) {
                    w.set(o.status, Some(e));
                }
                return;
            }
            let Some((record, _)) = w.peek(o.open).flatten() else {
                return w.set(o.status, Some(Arc::from("Select a component first")));
            };
            let n = w.field_text(name).unwrap_or_default().to_string();
            if let Err(e) = o.rename(w, record, &n) {
                w.set(o.status, Some(e));
            }
        });
        let o = organ.clone();
        button(
            w,
            controls,
            "Replace with selection",
            "Replace with selection",
            move |w| {
                if remote(w, &o) {
                    let Some((uid, _)) = w.peek(o.remote_open).flatten() else {
                        return w.set(o.status, Some(Arc::from("Select a component first")));
                    };
                    let n = w.field_text(name).unwrap_or_default().to_string();
                    if let Err(e) = o.save_selection_remote(w, item, &n, Some(uid)) {
                        w.set(o.status, Some(e));
                    }
                    return;
                }
                let Some((record, _)) = w.peek(o.open).flatten() else {
                    return w.set(o.status, Some(Arc::from("Select a component first")));
                };
                let n = w.field_text(name).unwrap_or_default().to_string();
                if let Err(e) = o.replace(w, record, &n) {
                    w.set(o.status, Some(e));
                }
            },
        );
        let o = organ.clone();
        button(
            w,
            controls,
            "Delete component",
            "Delete component",
            move |w| {
                if remote(w, &o) {
                    match w.peek(o.remote_open).flatten() {
                        Some((uid, _)) => o.delete_remote(w, item, &uid),
                        None => w.set(o.status, Some(Arc::from("Select a component first"))),
                    }
                    return;
                }
                match w.peek(o.open).flatten() {
                    Some((record, _)) => o.delete(w, record),
                    None => w.set(o.status, Some(Arc::from("Select a component first"))),
                }
            },
        );
        let o = organ.clone();
        let shown = w.bound_label(
            col,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            text(14.0, INK),
            move |w| {
                let open = w
                    .get(o.open)
                    .map(|(_, i)| i)
                    .or_else(|| w.get(o.remote_open).map(|(_, i)| i));
                Arc::from(match open.map(|i| ((), i)) {
                    None => String::new(),
                    Some((_, Inspected::Checking)) => "Checking…".to_string(),
                    Some((
                        _,
                        Inspected::Ok {
                            name,
                            parts,
                            origin,
                            bytes,
                        },
                    )) => {
                        let from = origin.map(|o| format!(", from {o}")).unwrap_or_default();
                        format!("“{name}”: {parts} parts, {} KB{from}", bytes.div_ceil(1024))
                    }
                    Some((_, Inspected::Rejected(why))) => {
                        format!("This component cannot be shown: {why}")
                    }
                })
            },
        );
        w.semantics(
            shown,
            Semantics {
                role: Role::Label,
                name: Some("inspected".into()),
                ..Default::default()
            },
        );
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_create_action_escapes_its_text() {
        let a = create_action("Day \"counter\"", "{\"format\":\"x\"}\n");
        let v: serde_json::Value = serde_json::from_str(&a).expect("valid JSON");
        assert_eq!(v["action"], "create-record");
        assert_eq!(v["kind"], "sand");
        assert_eq!(v["head"], "Day \"counter\"");
        assert_eq!(v["body"], "{\"format\":\"x\"}\n");
    }
}
