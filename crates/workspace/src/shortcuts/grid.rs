use super::{
    DEFAULT_MSG, EditorState, Model, UNBOUND_MSG, capture_key, mark_affected, names, say,
    start_capture,
};
use crate::keys::{Bindings, CommandDef};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::Mods;
use lince_content::world::World;
use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, ACCENT, BODY, INK, MUTED, SMALL};
use std::rc::Rc;

pub const ROW_H: f32 = 108.;

pub fn group(c: &CommandDef) -> (u8, &'static str) {
    if c.id.contains(".monitor-") {
        return (5, "Monitors");
    }
    match c.id.split('.').next().unwrap_or_default() {
        "launch" | "session" => (0, "Apps & session"),
        "hardware" if c.id.starts_with("hardware.volume") || c.id.contains("microphone") => {
            (1, "Audio")
        }
        "media" => (2, "Media"),
        "hardware" => (3, "Displays"),
        "capture" => (4, "Screen capture"),
        "window" => (6, "Windows"),
        "focus" => (7, "Focus"),
        "workspace" => (8, "Workspaces"),
        "view" => (9, "View"),
        "layout" | "row" => (10, "Layout"),
        "item" => (11, "Items"),
        "selection" | "edit" => (12, "Editing"),
        "pointer" => (13, "Pointer"),
        "camera" => (14, "Camera"),
        "record" => (15, "Records"),
        "accessibility" => (16, "Accessibility"),
        _ => (17, c.scope.label()),
    }
}

fn action(w: &mut World, line: NodeIdx, glyph: Icon, name: &str, f: impl Fn(&mut World) + 'static) {
    let button = w.node(
        line,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(28., 28.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    icon::glyph(w, button, glyph, 15., MUTED);
    look::make_button(w, button, Some(name.into()), f);
    look::flat_button(w, button, 0);
    look::tip(w, button, name, false);
}

fn keycaps(w: &mut World, parent: NodeIdx, chord: &str) {
    if chord == "Unbound" {
        look::label(w, parent, SMALL, ACCENT, "+  Assign shortcut");
        return;
    }
    for (i, key) in chord.split('+').enumerate() {
        if i > 0 {
            w.label(
                parent,
                LayoutStyle::default(),
                look::text(SMALL, MUTED),
                "+",
            );
        }
        let label = match key {
            "XF86AudioRaiseVolume" => "Volume up",
            "XF86AudioLowerVolume" => "Volume down",
            "XF86AudioMute" => "Mute",
            "XF86AudioMicMute" => "Mic mute",
            "XF86AudioPlay" => "Play / Pause",
            "XF86AudioNext" => "Next track",
            "XF86AudioPrev" => "Previous track",
            "XF86MonBrightnessDown" => "Brightness down",
            "XF86MonBrightnessUp" => "Brightness up",
            _ => key,
        };
        let cap = w.label(
            parent,
            LayoutStyle::default().pad_xy(6., 2.),
            look::text(SMALL, INK),
            label,
        );
        w.set_visual(
            cap,
            Visual {
                fill: look::SURFACE,
                border: 1.,
                border_colour: look::BORDER,
                radius: 5.,
                ..Visual::NONE
            },
        );
    }
}

fn card(
    w: &mut World,
    slot: NodeIdx,
    c: &CommandDef,
    st: &Rc<EditorState>,
    m: &Rc<Model>,
    d: &Bindings,
    active: &Bindings,
    cmds: &[CommandDef],
) {
    let name = look::tr_text(&c.name);
    let conflicts = d.others(cmds, &c.id);
    let changed = d.changed(active, c);
    let card = w.node(
        slot,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .pad_xy(10., 7.)
            .gap(3.)
            .clip(),
        Visual {
            fill: look::SUBTLE,
            border: 1.,
            border_colour: if changed || !conflicts.is_empty() {
                ACCENT
            } else {
                look::BORDER
            },
            radius: 8.,
            ..Visual::NONE
        },
    );
    w.semantics(
        card,
        Semantics {
            role: Role::ListItem,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    let note = if !conflicts.is_empty() {
        format!("Conflicts with: {}", names(cmds, &conflicts))
    } else if changed {
        let was = active.of(c).map_or_else(
            || "Unbound".to_string(),
            |x| x.physical_text(active.mod_key),
        );
        format!("Was {was} · changed in draft")
    } else {
        group(c).1.to_string()
    };
    let caption = look::row(w, card, 6.);
    w.node(
        caption,
        NodeKind::Box,
        LayoutStyle::default().fixed(6., 6.),
        Visual {
            fill: if conflicts.is_empty() {
                ACCENT
            } else {
                look::DANGER
            },
            radius: 3.,
            ..Visual::NONE
        },
    );
    let tag = look::label(w, caption, 12., MUTED, &note);
    w.set_layout(
        tag,
        LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fixed(16.))
            .clip(),
    );
    w.label(
        card,
        LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .clip(),
        look::text(BODY + 1., INK),
        name,
    );
    let line = look::row(w, card, 4.);
    let combo = w.node(
        line,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fixed(28.))
            .gap(4.)
            .align(Align::Start, Align::Centre)
            .clip(),
        Visual::NONE,
    );
    let chord = d.of(c).map_or_else(|| "Unbound".to_string(), |x| x.text());
    keycaps(w, combo, &chord);
    let (s, id) = (st.clone(), c.id.clone());
    look::make_button(
        w,
        combo,
        Some(format!("Change {name}: {chord}").into()),
        move |w| {
            start_capture(w, &s, w.rows.item[combo as usize], id.clone());
        },
    );
    look::flat_button(w, combo, 0);
    let (s, model) = (st.clone(), m.clone());
    w.rows.handlers.entry(combo).or_default().key_mods = Some(Rc::new(
        move |w: &mut World, _n: NodeIdx, ks: u32, mods: Mods, repeat: bool| {
            capture_key(w, &s, &model, ks, mods, repeat)
        },
    ));
    for (glyph, label, message) in [
        (Icon::Minus, "Unbind", UNBOUND_MSG),
        (Icon::Reset, "Restore default", DEFAULT_MSG),
    ] {
        if (glyph == Icon::Minus && chord == "Unbound")
            || (glyph == Icon::Reset && !d.set.contains_key(&c.id))
        {
            continue;
        }
        let (s, model, id) = (st.clone(), m.clone(), c.id.clone());
        action(w, line, glyph, label, move |w| {
            let mut d = w.peek(s.draft).unwrap_or_default();
            if glyph == Icon::Minus {
                d.set.insert(id.clone(), None);
            } else {
                d.set.remove(&id);
            }
            w.set(s.draft, d);
            let cmds = w.peek(model.command_table).unwrap_or_default();
            mark_affected(w, &s, &cmds);
            say(w, &s, message);
        });
    }
}

pub fn show(
    w: &mut World,
    parent: NodeIdx,
    m: &Rc<Model>,
    st: &Rc<EditorState>,
    shown: Memo<Rc<Vec<CommandDef>>>,
    cols: usize,
    list_h: Option<f32>,
) {
    let (s, model) = (st.clone(), m.clone());
    let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
        let row = w.owner_node(
            list,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fixed(ROW_H))
                .gap(8.)
                .pad_xy(0., 4.),
            Visual::NONE,
        );
        for col in 0..cols {
            let slot = w.node(
                row,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.)),
                Visual::NONE,
            );
            let (s, model) = (s.clone(), model.clone());
            w.effect(move |w| {
                let i = w.get(index) as usize * cols + col;
                let commands = w.read(shown);
                let Some(c) = commands.get(i) else { return };
                let d = w.get(s.draft);
                let active = w.get(model.bindings);
                let cmds = w.get(model.command_table);
                w.untrack(|w| card(w, slot, c, &s, &model, &d, &active, &cmds));
            });
        }
        row
    });
    let count = w.untrack(|w| w.read(shown).len().div_ceil(cols) as u32);
    let list = w.list(
        parent,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(list_h.map_or(Sizing::Fill(1.), Sizing::Fixed)),
        Visual::NONE,
        ListDef {
            count,
            row_h: ROW_H,
            estimate: None,
        },
        build,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Commands".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let n = w.read(shown).len().div_ceil(cols) as u32;
        w.untrack(|w| {
            w.set_list_count(list, n);
            if n > 0 {
                w.list_scroll_to(list, 0);
            }
        });
    });
}
