//! A turn-based Kamalie room drawn on the host's retained surface. Each Castle
//! has its own seed, actor and scoped state; drawing and input use the host loop.
use std::rc::Rc;

use lince_content::reactive::RtExt;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_workspace::kamalie_room::{GOAL, Room, SIDE};
use lince_workspace::model::StoreGroup;

use crate::store::{ComponentKinds, Entry};

const KIND: &str = "game.kamalie";
pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Kamalie",
    description: "Explore a seeded dungeon room with the arrow keys.",
    size: [400.0, 430.0],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    seeded: "game.kamalie.seeded",
    starting: |_| Vec::new(),
    seed_ops: |_, _| Vec::new(),
};

fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    _: Pid,
    _: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let seed = settings
        .iter()
        .find_map(|(k, v)| match v {
            Value::Int(n) if k.as_ref() == "kamalie.seed" => Some(*n as u64),
            _ => None,
        })
        .unwrap_or(27);
    let scope = w.kept_scope(item);
    let room = w.within(scope, |w| w.signal(Room::generate(seed)));
    w.add_item(
        item,
        title,
        Rc::new(move |w, item, root| {
            let panel = look::column(w, root, 4.0);
            let bar = look::row(w, panel, 8.0);
            let handle = w.label(
                bar,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(22.0, look::INK),
                "Kamalie",
            );
            w.rows.handlers.entry(handle).or_default().drag = true;
            let close = w.label(
                bar,
                LayoutStyle::default(),
                look::text(16.0, look::ACCENT),
                "Close",
            );
            look::make_button(w, close, Some("Close Kamalie".into()), move |w| {
                w.remove(&[item])
            });
            let board = look::column(w, panel, 0.0);
            for y in 0..SIDE {
                look::value_label(
                    w,
                    board,
                    LayoutStyle::default(),
                    22.0,
                    look::INK,
                    &format!("Kamalie row {}", y + 1),
                    move |w| w.get(room).row(y).into(),
                );
            }
            look::make_button(w, board, Some("Play Kamalie".into()), move |w| {
                w.set_focus(Some(board))
            });
            look::on_key(w, board, move |w, _, key, _| {
                let mut state = w.get(room);
                match key {
                    0xff51 => state.step(-1, 0),
                    0xff52 => state.step(0, -1),
                    0xff53 => state.step(1, 0),
                    0xff54 => state.step(0, 1),
                    0x52 | 0x72 => state = Room::generate(seed),
                    0xff1b => {
                        w.set_focus(None);
                        return true;
                    }
                    _ => return false,
                }
                w.set(room, state);
                true
            });
            look::value_label(
                w,
                panel,
                LayoutStyle::default(),
                15.0,
                look::INK,
                "Kamalie status",
                move |w| {
                    if w.get(room).actor() == GOAL {
                        "Room finished. Press R to restart."
                    } else if w.focus_tracked() == Some(board) {
                        "Reach ◇ with the arrow keys. R restarts. Esc releases focus."
                    } else {
                        "Click the room to play."
                    }
                    .into()
                },
            );
        }),
    );
    true
}
