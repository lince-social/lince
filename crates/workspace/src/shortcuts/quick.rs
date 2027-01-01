use super::{Scope, capture_key, editor};
use crate::model::Model;
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, Mods, PopupSide, layer};
use lince_content::world::{Builder, World};
use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, ACCENT, INK, toolbar};
use lince_controls::{dropdown, popup};
use std::cell::Cell;
use std::rc::Rc;

const TITLE: &str = "Park shortcuts";

#[derive(Default)]
struct Trigger {
    button: Cell<NodeIdx>,
    popup: Cell<Option<ItemId>>,
    pinned: Cell<bool>,
}

pub fn button(w: &mut World, parent: NodeIdx, model: &Rc<Model>, workspace: u8) -> NodeIdx {
    let trigger = Rc::new(Trigger::default());
    let body = panel(model.clone(), workspace);
    let (t, build) = (trigger.clone(), body.clone());
    let button = toolbar::icon_button(w, parent, Icon::Keyboard, TITLE, move |w| {
        if let Some(item) = t.popup.get() {
            if t.pinned.replace(true) {
                popup::close(w, item);
                return;
            }
        } else {
            open(w, &t, &build, true);
        }
        if let Some(item) = t.popup.get()
            && let Some(&first) = w.focus_order(item).first()
        {
            w.set_focus(Some(first));
        }
    });
    trigger.button.set(button);
    w.rows.handlers.entry(button).or_default().tooltip = None;
    popup::picker_trigger(w, button);
    let binding = w.rows.ver[button as usize];
    let timer = Cell::new(None);
    w.on_hover(button, move |w, n, over| {
        if let Some(id) = timer.take() {
            w.cancel_timer(id);
        }
        if !over || trigger.popup.get().is_some() {
            return;
        }
        let (t, build) = (trigger.clone(), body.clone());
        timer.set(Some(w.after(220_000_000, move |w| {
            if w.rows.is_live(n)
                && w.rows.ver[n as usize] == binding
                && popup::open_popups().is_empty()
            {
                open(w, &t, &build, false);
            }
        })));
    });
    button
}

fn open(w: &mut World, trigger: &Rc<Trigger>, build: &Builder, pinned: bool) {
    let button = trigger.button.get();
    let binding = w.rows.ver[button as usize];
    let t = trigger.clone();
    let closed = Rc::new(move |w: &mut World| {
        t.popup.set(None);
        if w.rows.is_live(button) && w.rows.ver[button as usize] == binding {
            dropdown::set_expanded(w, button, false);
            w.set_visual(button, toolbar::BUTTON);
        }
    });
    let def = popup::PopupDef {
        title: TITLE.into(),
        size: [1096., 498.],
        side: PopupSide::AboveCentred,
        layer: layer::MENU,
    };
    if let Some(id) = popup::open(w, button, def, build.clone(), Some(closed)) {
        trigger.popup.set(Some(id));
        trigger.pinned.set(pinned);
        dropdown::set_expanded(w, button, true);
        w.set_visual(
            button,
            lince_content::style::Visual {
                fill: look::TINT,
                border_colour: ACCENT,
                ..toolbar::BUTTON
            },
        );
    }
}

fn panel(model: Rc<Model>, workspace: u8) -> Builder {
    Rc::new(move |w, item, root| {
        let st = model.panel(w, workspace).editor.clone();
        w.keep_tab(item, true);
        w.on_cleanup(move |w| w.keep_tab(item, false));
        look::edit_body(w, root);
        let fill = LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.));
        w.set_layout(root, fill);
        let frame = w.node(
            root,
            NodeKind::Box,
            fill.pad(14.).gap(8.),
            look::floating_visual(),
        );
        look::block_input(w, frame);
        w.semantics(
            frame,
            Semantics {
                role: Role::Dialog,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        let head = look::row(w, frame, 10.);
        icon::glyph(w, head, Icon::Keyboard, 21., ACCENT);
        w.label(
            head,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            look::text(look::TITLE, INK),
            TITLE,
        );
        let close = icon::icon_button_sized(
            w,
            head,
            Icon::Close,
            "Close Park shortcuts",
            16.,
            6.,
            move |w| popup::close(w, item),
        );
        look::flat_button(w, close, 0);
        editor(w, frame, &model, &st, item, None, Some(Scope::Park));
        let m = model.clone();
        w.rows.handlers.entry(root).or_default().key_mods = Some(Rc::new(
            move |w: &mut World, _n: NodeIdx, ks: u32, mods: Mods, repeat: bool| {
                capture_key(w, &st, &m, ks, mods, repeat)
            },
        ));
        popup::escape_closes(w, root, Rc::new(move |w| popup::close(w, item)));
    })
}
