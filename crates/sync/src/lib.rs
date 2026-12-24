//! Components for reviewing or changing the current Cell's sharing settings.
//! Privileged requests enter the program through a native control; only an
//! opaque, single-use handle crosses the text-based run bus.
pub mod access;
pub mod backup;
pub mod blobs;
pub mod directory;
pub mod location;
pub mod offers;
pub mod organ;
pub mod plugins;
mod policy;
pub mod remote;
pub mod transfer;
pub mod transfer_policy;
pub mod workspace;

use lince_content::{
    bus::MutationId,
    reactive::{RtExt, ScopeId, Signal},
    rows::{NodeIdx, NodeKind, Role, Semantics},
    runs::RunState,
    style::{LayoutStyle, Sizing, Visual},
    vocab::{FileMode, FileScope, ItemId},
    world::{Builder, ShellEvent, World},
};
use lince_controls::look;
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Directory,
    Files,
    Offers,
    Plugins,
    Access,
    Transfers,
    Location,
    Workspace,
    Organs,
}
pub enum Request {
    Watch(Page),
    Directory(directory::Command),
    Offer(offers::Command),
    Plugin(plugins::Command),
    Blob(blobs::Command),
    Access(access::Command),
    Transfer(transfer::Command),
    Location(location::Command),
    Workspace(workspace::Command),
    Organ(organ::Command),
}
pub struct Uid(pub Rc<dyn Fn() -> String>);
pub struct Host(pub Rc<dyn Fn(&mut World, ItemId, Request) -> Result<MutationId, String>>);
/// A one-use handoff keeps the native arguments and completion callback
/// inside the originating panel. Credentials never enter the behavior draft.
pub struct Delivery {
    pub request: Request,
    pub scope: ScopeId,
    pub stream: bool,
    pub complete: Rc<dyn Fn(&mut World,&Value)>,
}

pub struct Behaviors {
    pub mount: Rc<dyn Fn(&mut World,&Rc<Panel>,NodeIdx,bool)>,
    pub capture: Rc<dyn Fn(&mut World,&Rc<Panel>,Delivery)->Option<Delivery>>,
}
pub struct Data(pub Arc<Value>);
pub struct ResultData {
    pub value: Value,
    pub message: String,
}
pub type Node = NodeIdx;
pub type W = World;

pub struct Panel {
    pub item: ItemId,
    pub transfer: Signal<transfer::Kept>,
    pub discussion: Signal<Option<String>>,
    pub page: Signal<Page>,
    pub status: Signal<Arc<str>>,
    pub pending: Cell<Option<MutationId>>,
    busy: Signal<bool>,
    /// The Organ Castle's remembered social servers, from its newest "servers" answer (the old
    /// `ServerChoices`): the endpoints its search, mailbox and publication forms start with.
    pub servers: RefCell<Vec<Value>>,
    /// The Organ whose shared workspaces a Sync Castle opens on (the Organ Castle's "Shared
    /// workspaces", the old `workspace_sync::open_organ`): its host typed and connected at once.
    pub shared_host: RefCell<Option<String>>,
}
impl Panel {
    pub fn new(w: &mut W, item: ItemId, page: Page) -> Rc<Self> {
        Rc::new(Self {
            item,
            transfer: w.signal(Default::default()),
            discussion: w.signal(None),
            page: w.signal(page),
            status: w.signal("".into()),
            pending: Default::default(),
            busy: w.signal(false),
            servers: Default::default(),
            shared_host: Default::default(),
        })
    }
    pub fn call(self: &Rc<Self>, w: &mut W, req: Request, end: impl Fn(&mut W, &Value) + 'static) {
        self.submit(w, req, false, Rc::new(end));
    }
    fn submit(self: &Rc<Self>, w: &mut W, request: Request, stream:bool, complete:Rc<dyn Fn(&mut W,&Value)>) {
        let delivery = Delivery {request, scope:w.current_scope(), stream, complete};
        let pending = match w.ext::<Behaviors>() {
            Some(bridge) => (bridge.capture)(w,self,delivery),
            None => Some(delivery),
        };
        if let Some(delivery) = pending && let Err(reason) = self.dispatch(w,delivery) {
            w.set(self.status,reason.into());
        }
    }
    pub fn dispatch(self:&Rc<Self>,w:&mut W,delivery:Delivery) -> Result<MutationId,String> {
        if !delivery.stream && self.pending.get().is_some() {
            return Err("Wait for the current request".into());
        }
        if !w.rt.scope_alive(delivery.scope) { return Err("The sharing control closed".into()); }
        let host = w.ext::<Host>().ok_or("Cell unavailable")?;
        let id = (host.0)(w,self.item,delivery.request)?;
        if delivery.stream {
            self.observe(w,id,delivery.complete);
        } else {
            self.finish(w,id,delivery.complete);
        }
        Ok(id)
    }
    fn finish(self:&Rc<Self>,w:&mut W,id:MutationId,end:Rc<dyn Fn(&mut W,&Value)>) {
        let alive = w.signal(());
        self.pending.set(Some(id));
        w.set(self.busy, true);
        w.set(self.status, "Working…".into());
        let p = self.clone();
        w.on_run_end(id, move |w, state| {
            p.pending.set(None);
            if w.peek(p.busy).is_some() {
                w.set(p.busy, false);
            }
            if w.rt.signal_alive(p.status.id) {
                match state.reply().and_then(|r| r.get::<ResultData>()) {
                    Some(reply) => {
                        w.set(p.status, reply.message.as_str().into());
                        if w.rt.signal_alive(alive.id) {
                            end(w, &reply.value);
                        }
                    }
                    None => w.set(
                        p.status,
                        match state {
                            RunState::Failed(e) => e.clone(),
                            _ => "Request stopped".into(),
                        },
                    ),
                }
            }
            w.forget_run(id);
        });
    }
    pub fn send(self: &Rc<Self>, w: &mut W, req: Request) {
        self.call(w, req, |_, _| ())
    }
    pub fn watch(
        self: &Rc<Self>,
        w: &mut W,
        page: Page,
        update: impl Fn(&mut W, &Value) + 'static,
    ) {
        self.follow(w, Request::Watch(page), update);
    }
    pub fn follow(
        self: &Rc<Self>,
        w: &mut W,
        req: Request,
        update: impl Fn(&mut W, &Value) + 'static,
    ) {
        self.submit(w,req,true,Rc::new(update));
    }
    fn observe(&self,w:&mut W,id:MutationId,update:Rc<dyn Fn(&mut W,&Value)>) {
        w.on_cleanup(move |w| w.forget_run(id));
        let status = self.status;
        w.effect(move |w| {
            if let Some(state) = w.run_state(id) {
                if let RunState::Failed(e) = &state {
                    w.set(status, e.clone());
                }
                if !matches!(state, RunState::Running(_)) {
                    w.untrack(|w| update(w, &Value::Null));
                    return;
                }
                if let Some(p) = state.progress() {
                    if let Some(note) = &p.note {
                        w.set(status, note.clone());
                    }
                    if let Some(data) = p.partial.as_ref().and_then(|r| r.get::<Data>()) {
                        w.untrack(|w| update(w, &data.0));
                    }
                }
            }
        });
    }
    pub fn builder(self: &Rc<Self>, full_sync: bool) -> Builder {
        let p = self.clone();
        Rc::new(move |w, _, root| {
            let sand = matches!(
                w.peek(p.page),
                Some(
                    Page::Directory
                        | Page::Files
                        | Page::Offers
                        | Page::Plugins
                        | Page::Workspace
                        | Page::Access
                        | Page::Organs
                )
            );
            let frame = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .clip(),
                if sand {
                    look::sand_visual()
                } else {
                    look::castle_visual()
                },
            );
            let (pad, gap) = match w.peek(p.page) {
                Some(Page::Transfers) => (14., 10.),
                Some(Page::Organs) => (look::PANEL_PAD, look::PANEL_GAP),
                _ => (12., 8.),
            };
            let body = if matches!(w.peek(p.page), Some(Page::Organs | Page::Transfers)) {
                w.node(
                    frame,
                    NodeKind::Box,
                    look::column_layout()
                        .h(Sizing::Fill(1.))
                        .pad(pad)
                        .gap(gap)
                        .clip(),
                    Visual::NONE,
                )
            } else {
                w.node(
                    frame,
                    NodeKind::Scroll,
                    look::column_layout()
                        .h(Sizing::Fill(1.))
                        .scroll_y()
                        .pad(pad)
                        .gap(gap),
                    Visual::NONE,
                )
            };
            look::block_input(w, body);
            p.mount(w, body, full_sync);
        })
    }
    pub fn mount(self: &Rc<Self>, w: &mut W, body: Node, full_sync: bool) {
        if let Some(bridge) = w.ext::<Behaviors>() {
            (bridge.mount)(w,self,body,full_sync);
        }
        if full_sync {
            look::label(w, body, 22., look::INK, "Sync");
            for page in [
                Page::Directory,
                Page::Files,
                Page::Offers,
                Page::Plugins,
                Page::Workspace,
            ] {
                let part = look::stack(w, body);
                match page {
                    Page::Directory => {
                        directory::mount(self, w, part);
                        if let Some(h) = w.ext::<lince_component_hosts::SyncSources>() {
                            let sources = look::stack(w, body);
                            (h.0)(w, sources);
                        }
                    }
                    Page::Files => blobs::mount(self, w, part),
                    Page::Offers => offers::mount(self, w, part),
                    Page::Plugins => plugins::mount(self, w, part),
                    _ => workspace::mount(self, w, part),
                }
            }
            if let Some(h) = w.ext::<lince_component_hosts::SyncActivity>() {
                (h.0)(w, body);
            }
            let status = self.status;
            look::status(w, body, "Status", move |w| w.get(status));
            return;
        }
        if !matches!(
            w.peek(self.page),
            Some(Page::Access | Page::Transfers | Page::Organs)
        ) {
            let status = self.status;
            look::status(w, body, "Status", move |w| w.get(status));
        }
        let p = self.clone();
        w.effect(move |w| {
            let page = w.get(p.page);
            w.untrack(|w| match page {
                Page::Directory => directory::mount(&p, w, body),
                Page::Files => blobs::mount(&p, w, body),
                Page::Offers => offers::mount(&p, w, body),
                Page::Plugins => plugins::mount(&p, w, body),
                Page::Access => access::mount(&p, w, body),
                Page::Transfers => transfer::mount(&p, w, body),
                Page::Location => location::mount(&p, w, body),
                Page::Workspace => workspace::mount(&p, w, body),
                Page::Organs => organ::mount(&p, w, body),
            });
        });
        if full_sync && let Some(h) = w.ext::<lince_component_hosts::SyncActivity>() {
            (h.0)(w, body);
        }
    }
}
/// A Castle's or a section's title: the old panels' 20 px heading.
pub fn title(w: &mut W, p: Node, s: &str) {
    look::heading(w, p, s);
}
/// A section's heading inside a Castle: the old 18 px.
pub fn section(w: &mut W, p: Node, s: &str) {
    look::label(w, p, look::SECTION, look::INK, s);
}
/// A note: the old 13 px Ink line.
pub fn note(w: &mut W, p: Node, s: &str) {
    look::paragraph(w, p, look::SMALL, look::INK, s);
}
/// A captioned one-line field (the old `sand_panel::field`).
pub fn field(w: &mut W, p: Node, name: &str, initial: &str, max: usize) -> Node {
    look::field(w, p, name, initial, max)
}
pub fn secret(w: &mut W, p: Node, name: &str) -> Node {
    let n = field(w, p, name, "", 4096);
    if let Some(f) = w.fields.get_mut(&n) {
        f.field.secret = true;
    }
    w.semantics(
        n,
        Semantics {
            role: Role::TextInput,
            name: Some(name.into()),
            secret: true,
            ..Default::default()
        },
    );
    n
}
pub fn value(w: &W, n: Node) -> String {
    w.field_text(n).unwrap_or_default().to_owned()
}
pub fn string<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or("")
}
pub fn rows<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}
pub fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}
pub fn info(w: &mut W, p: Node, v: &Value) {
    if !v.is_null() {
        note(w, p, &pretty(v));
    }
}
pub fn button(w: &mut W, p: Node, label: &str, f: impl Fn(&mut W) + 'static) {
    look::button(w, p, label, f);
}
pub fn toggle(w: &mut W, p: Node, label: &str, initial: bool) -> Signal<bool> {
    let selected = w.signal(initial);
    let label = label.to_owned();
    let b = look::toggle(
        w,
        p,
        move |w| format!("{} {label}", if w.get(selected) { "✓" } else { "○" }).into(),
        move |w| {
            if let Some(value) = w.peek(selected) {
                w.set(selected, !value);
            }
        },
    );
    w.effect(move |w| {
        let checked = w.get(selected);
        w.set_visual(b, look::option_visual(checked));
        if let Some(sem) = w.rows.semantics.get_mut(&b) {
            sem.checked = Some(checked);
            w.sem_dirty.insert(b);
        }
    });
    selected
}
type Picked = Rc<dyn Fn(&mut World, &str, &str)>;
#[derive(Default)]
struct Pickers(RefCell<std::collections::HashMap<ItemId, (Signal<()>, Picked)>>);
fn picker_router(w: &mut World) -> Rc<Pickers> {
    if let Some(router) = w.ext::<Pickers>() {
        return router;
    }
    let router = Rc::new(Pickers::default());
    w.set_ext(router.clone());
    let answers = router.clone();
    let root = w.rt.root();
    w.within(root, |w| {
        w.on_shell(Rc::new(move |w, event| match event {
            ShellEvent::FileGranted { item, grants } => {
                let pending = answers.0.borrow_mut().remove(item);
                if let Some((alive, done)) = pending
                    && w.rt.signal_alive(alive.id)
                {
                    for g in grants.iter() {
                        done(w, &g.source, &g.name);
                    }
                }
            }
            ShellEvent::FileRefused { item, reason } => {
                if answers.0.borrow_mut().remove(item).is_some() {
                    w.notices.push(reason.as_ref().into());
                }
            }
            _ => {}
        }))
    });
    router
}
pub fn picker(
    w: &mut W,
    p: Node,
    label: &str,
    item: ItemId,
    mode: FileMode,
    scope: FileScope,
    done: impl Fn(&mut W, &str, &str) + 'static,
) {
    let choose = chooser(w, item, mode, scope, done);
    button(w, p, label, choose);
}
/// What a press does to open the Stage's file picker for `item`; `done` gets each grant and its
/// name (paths stay with the Program).
pub fn chooser(
    w: &mut W,
    item: ItemId,
    mode: FileMode,
    scope: FileScope,
    done: impl Fn(&mut W, &str, &str) + 'static,
) -> impl Fn(&mut W) + 'static {
    let alive = w.signal(());
    let router = picker_router(w);
    let done: Picked = Rc::new(done);
    move |w| {
        if router.0.borrow().contains_key(&item) {
            w.notices
                .push("Finish choosing the current file first".into());
            return;
        }
        router.0.borrow_mut().insert(item, (alive, done.clone()));
        if w.pick_file(item, mode, scope, false).is_none() {
            router.0.borrow_mut().remove(&item);
        }
    }
}
pub fn choice(w: &mut W, p: Node, options: Vec<(String, String)>, selected: Signal<String>) {
    w.effect(move |w| {
        let current = w.get(selected);
        let row = look::wrap_row(w, p);
        for (key, title) in &options {
            let next = key.clone();
            button(
                w,
                row,
                &format!("{}{}", if &current == key { "✓ " } else { "" }, title),
                move |w| w.set(selected, next.clone()),
            );
        }
    });
}
