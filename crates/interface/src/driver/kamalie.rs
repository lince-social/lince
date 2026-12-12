//! A turn-based Kamalie room drawn on the host's retained surface. Each Castle
//! has its own seed, actor and scoped state; drawing and input use the host loop.
use std::rc::Rc;

use lince_content::reactive::RtExt;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_workspace::kamalie_room::{GOAL, Room, draw};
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
            let obstacle = w.signal(None);
            let board = draw(w, panel, 351., move |w| {
                Some((w.get(room), w.get(obstacle).into_iter().collect()))
            });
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
                    0x52 | 0x72 => {
                        w.set(obstacle, None);
                        state = Room::generate(seed);
                    }
                    0x4f | 0x6f => {
                        let next = if w.get(obstacle).is_some() {
                            None
                        } else {
                            state.neighbour()
                        };
                        w.set(obstacle, next);
                        return true;
                    }
                    0xff1b => {
                        w.set_focus(None);
                        return true;
                    }
                    _ => return false,
                }
                if w.get(obstacle) != Some(state.actor()) {
                    w.set(room, state);
                }
                true
            });
            look::value_label(
                w,
                panel,
                LayoutStyle::default(),
                12.,
                look::MUTED,
                "Kamalie replay",
                move |w| {
                    let (entities, accepted, trace) = w.get(room).signature();
                    format!("{accepted} moves · {entities:016x} · {trace:016x}").into()
                },
            );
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
                        "Arrows move · O obstacle · R restart · Esc leave"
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

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::harness::{StageDouble, headless_content};

    fn node(d: &StageDouble, item: ItemId, name: &str) -> u32 {
        let rows = &d.c.w.rows;
        rows.semantics
            .iter()
            .find_map(|(&n, s)| {
                (rows.item[n as usize] == item && s.name.as_deref() == Some(name)).then_some(n)
            })
            .unwrap()
    }

    fn value(d: &StageDouble, item: ItemId, label: &str) -> String {
        d.c.w.rows.text[&node(d, item, label)].text.to_string()
    }

    fn click(d: &mut StageDouble, item: ItemId, name: &str) {
        let [x, y, w, h] = d.node_rect(node(d, item, name)).unwrap();
        assert!(d.click_at([x + w * 0.5, y + h * 0.5]));
    }

    #[test]
    fn two_seed_27_castles_move_restart_finish_and_release_focus_independently() {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(content, block, [1000., 520.]);
        for item in [1, 2] {
            assert!(declare(
                d.w(),
                item,
                KIND,
                "Kamalie",
                &[("kamalie.seed".into(), Value::Int(27))],
                Pid::generate(),
                0
            ));
            d.place(
                item,
                [450. * (item - 1) as f32, 0.],
                [400., 450.],
                lince_wire::Lod::Live,
            );
        }
        d.pump();
        let replay = |d: &StageDouble, item| value(d, item, "Kamalie replay");
        let start = replay(&d, 1);
        assert_eq!(start, replay(&d, 2));
        assert_eq!(d.pump(), 0);
        click(&mut d, 1, "Play Kamalie");
        assert_eq!(d.c.w.focus, Some((1, node(&d, 1, "Play Kamalie"))));
        let (left, right, down) = (0xff51, 0xff53, 0xff54);
        d.press(left);
        assert_eq!(replay(&d, 1), start);
        d.press(right);
        let moved = replay(&d, 1);
        assert!(moved.starts_with("1 moves"));
        assert_eq!(replay(&d, 2), start);
        d.press('r' as u32);
        assert_eq!(replay(&d, 1), start);
        for (direction, count) in [
            (right, 4),
            (down, 2),
            (right, 2),
            (down, 2),
            (left, 6),
            (down, 2),
            (right, 6),
        ] {
            for _ in 0..count {
                d.press(direction);
            }
        }
        let finished = replay(&d, 1);
        assert!(finished.starts_with("24 moves"));
        assert_eq!(
            value(&d, 1, "Kamalie status"),
            "Room finished. Press R to restart."
        );
        d.press(left);
        assert_eq!(replay(&d, 1), finished);
        d.press('r' as u32);
        d.press(0xff1b);
        assert!(d.c.w.focus.is_none());
        d.press(right);
        assert_eq!(replay(&d, 1), start);
        click(&mut d, 2, "Play Kamalie");
        d.press(right);
        assert_eq!(replay(&d, 2), moved);
        assert_eq!(replay(&d, 1), start);
        click(&mut d, 2, "Close Kamalie");
        assert!(!d.c.w.items.contains_key(&2));
        assert_eq!(d.pump(), 0);
        assert_eq!(replay(&d, 1), start);
    }
}
