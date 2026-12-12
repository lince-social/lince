use super::*;
use lince_content::{
    rows::{NodeIdx, NodeKind, ValueSpec},
    style::{Dir, LayoutStyle, Sizing},
};
use lince_controls::look;
use std::{cell::RefCell, rc::Rc};

struct Settings(Backend, PathBuf);

pub(super) fn install(w: &mut World, backend: Backend, data: PathBuf) {
    w.set_ext(Rc::new(Settings(backend, data)));
    w.set_ext(Rc::new(lince_workspace::scene::invite::Network(controls)));
}

struct Panel {
    ui: Ui,
    settings: Rc<Settings>,
    actions: RefCell<Option<mpsc::Sender<Action>>>,
}

impl Panel {
    fn start(&self, w: &mut World, start: Start) {
        let Some((handle, cell)) = self.settings.0.0.get() else {
            w.set(self.ui.notice, Arc::from("Waiting for the Cell to open"));
            return;
        };
        if self
            .actions
            .borrow()
            .as_ref()
            .is_some_and(|tx| !tx.is_closed())
        {
            w.set(
                self.ui.notice,
                Arc::from("Stop the current document session first"),
            );
            return;
        }
        let (tx, rx) = mpsc::channel(32);
        self.actions.replace(Some(tx));
        let ui = self.ui.clone();
        let cell = cell.clone();
        let data = self.settings.1.clone();
        w.set(ui.notice, Arc::from("Opening shared document…"));
        handle.spawn(async move {
            let result = run(start, cell, data, ui.clone(), rx).await;
            ui.put(ui.ticket, "");
            ui.put(ui.document, "");
            ui.clear_pointers();
            ui.say(
                result
                    .err()
                    .unwrap_or_else(|| "Document session closed".into()),
            );
        });
    }

    fn send(&self, w: &mut World, action: Action) {
        let actions = self.actions.borrow();
        if let Some(tx) = actions.as_ref().filter(|tx| !tx.is_closed()) {
            if tx.try_send(action).is_err() {
                w.set(self.ui.notice, Arc::from("Waiting for the previous action"));
            }
        } else {
            w.set(
                self.ui.notice,
                Arc::from("Host or join the shared document first"),
            );
        }
    }
}

fn controls(w: &mut World, page: NodeIdx) {
    let Some(settings) = w.ext::<Settings>() else {
        return;
    };
    let ui = Ui {
        poster: w.poster(),
        notice: w.signal(Arc::from(
            "Open a workspace or paste an invitation from another Cell.",
        )),
        document: w.signal(Arc::from("")),
        pointers: w.signal(Arc::from("")),
        markers: w.signal(Vec::new()),
        workspace: w.signal(Arc::from("")),
        ticket: w.signal(Arc::from("")),
    };
    let panel = Rc::new(Panel {
        ui: ui.clone(),
        settings,
        actions: RefCell::default(),
    });
    let p = panel.clone();
    w.on_cleanup(move |_| {
        p.actions.borrow_mut().take();
    });
    let fill = || LayoutStyle::default().w(Sizing::Fill(1.0));
    look::label(
        w,
        page,
        look::BODY,
        look::INK,
        "Live document over the Cell network",
    );
    look::paragraph(
        w,
        page,
        look::SMALL,
        look::MUTED,
        "A new workspace saves 10,000 placements. Closing these controls ends the session. Keep invitation codes private.",
    );
    for (label, visitors) in [
        ("Create private workspace", false),
        ("Create workspace allowing visitors", true),
    ] {
        let p = panel.clone();
        look::button(w, page, label, move |w| {
            p.start(w, Start::Create { visitors })
        });
    }
    let workspace = look::input(w, page, fill(), "Hosted workspace UID", "", 96);
    let uid = ui.workspace;
    w.effect(move |w| {
        let value = w.get(uid);
        if !value.is_empty() {
            w.set_field_text(workspace, &value);
        }
    });
    let p = panel.clone();
    look::button(w, page, "Resume hosting by workspace UID", move |w| {
        let id = look::field_text(w, workspace);
        p.start(w, Start::Host(id));
    });
    let actor = look::input(
        w,
        page,
        fill(),
        "Person UID with an active login grant for their Cell",
        "",
        64,
    );
    for (name, role) in [
        ("Allow as editor", Some(Role::Editor)),
        ("Allow as viewer only", Some(Role::Viewer)),
        ("Remove person from workspace", None),
    ] {
        let p = panel.clone();
        look::button(w, page, name, move |w| {
            let uid = look::field_text(w, actor);
            p.send(w, Action::SetRole(uid, role));
        });
    }
    let p = panel.clone();
    look::button(w, page, "Invite by workspace role", move |w| {
        let uid = look::field_text(w, actor);
        p.send(w, Action::Invite(Some(uid)));
    });
    let p = panel.clone();
    look::button(w, page, "Issue visitor invitation", move |w| {
        p.send(w, Action::Invite(None))
    });
    let ticket = look::input(
        w,
        page,
        fill(),
        "Invitation code to copy or paste",
        "",
        4096,
    );
    let slot = ui.ticket;
    w.effect(move |w| {
        let value = w.get(slot);
        w.set_field_text(ticket, &value);
    });
    let p = panel.clone();
    look::button(w, page, "Join with invitation code", move |w| {
        let code = look::field_text(w, ticket);
        w.set_field_text(ticket, "");
        p.start(w, Start::Join(code));
    });
    for (name, slot) in [
        ("Live document status", ui.notice),
        ("Shared revision", ui.document),
        ("Pointers in view", ui.pointers),
    ] {
        look::value_label(w, page, fill(), look::BODY, look::INK, name, move |w| {
            w.get(slot)
        });
    }
    look::paragraph(
        w,
        page,
        look::SMALL,
        look::MUTED,
        "Drag to share a pointer in assembly 1. Other pointers appear in your view, from −1 to 2 m in X and Z.",
    );
    const SIDE: f32 = 180.;
    let pad = w.node(
        page,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..Default::default()
        }
        .fixed(SIDE, SIDE),
        look::button_visual(),
    );
    let markers = ui.markers;
    look::keyed(
        w,
        pad,
        move |w| w.get(markers).iter().map(|(handle, _)| *handle).collect(),
        move |w, parent, handle: &u16| {
            let id = *handle;
            let marker = w.label(
                parent,
                LayoutStyle::default(),
                look::text(look::SMALL, look::ACCENT),
                &format!("+{id}"),
            );
            w.effect(move |w| {
                if let Some((_, [x, z])) = w.get(markers).into_iter().find(|(key, _)| *key == id) {
                    let scale =
                        |v: f32| ((v + 1.) * (SIDE - 24.) / 3.).clamp(0., SIDE - 24.).round();
                    w.set_layout(
                        marker,
                        LayoutStyle {
                            free_pos: [scale(x), scale(1. - z)],
                            ..Default::default()
                        },
                    );
                }
            });
            marker
        },
    );
    let p = panel.clone();
    w.rows.handlers.entry(pad).or_default().value = Some((
        ValueSpec {
            axes: [true, true],
            ..Default::default()
        },
        Rc::new(move |w, _, point, _| p.send(w, Action::Cursor(Some(point)))),
    ));
    w.hit_dirty.insert(w.rows.item[pad as usize]);
    let button = |w: &mut World, name: &str, action: fn() -> Action| {
        let p = panel.clone();
        look::button(w, page, name, move |w| p.send(w, action()));
    };
    button(w, "Stop sharing pointer", || Action::Cursor(None));
    button(w, "Switch view between root and assembly 2", || {
        Action::View
    });
    button(w, "Move first assembly 100 mm", || Action::Move(0, 1));
    button(w, "Move second assembly 100 mm", || Action::Move(1, 1));
    button(w, "Ten 10 mm moves of first assembly", || {
        Action::Move(0, 10)
    });
    button(w, "Disconnect and keep replica", || Action::Disconnect);
    button(w, "Reconnect with held revision", || Action::Reconnect);
    button(w, "Revoke all document invitations and sessions", || {
        Action::Revoke
    });
    button(w, "Stop document session", || Action::Stop);
}
