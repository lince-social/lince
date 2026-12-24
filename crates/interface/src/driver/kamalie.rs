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
                look::text(look::LEAD, look::ACCENT),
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

    const LEFT: u32 = 0xff51;
    const RIGHT: u32 = 0xff53;
    const DOWN: u32 = 0xff54;

    fn route() -> impl Iterator<Item = u32> {
        [
            (RIGHT, 4),
            (DOWN, 2),
            (RIGHT, 2),
            (DOWN, 2),
            (LEFT, 6),
            (DOWN, 2),
            (RIGHT, 6),
        ]
        .into_iter()
        .flat_map(|(key, count)| std::iter::repeat_n(key, count))
    }

    fn idle(d: &mut StageDouble) {
        assert!(d.frame_requests.is_empty());
        assert_eq!(d.stats.frames_answered, 0);
        assert_eq!(d.w().next_timer(), None);
        assert_eq!(d.w().jobs.in_flight(), 0);
        assert!(!d.c.has_work());
        assert_eq!(d.pump(), 0);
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
        idle(&mut d);
        click(&mut d, 1, "Play Kamalie");
        assert_eq!(d.c.w.focus, Some((1, node(&d, 1, "Play Kamalie"))));
        d.press(LEFT);
        assert_eq!(replay(&d, 1), start);
        d.press(RIGHT);
        let moved = replay(&d, 1);
        assert!(moved.starts_with("1 moves"));
        assert_eq!(replay(&d, 2), start);
        d.press('r' as u32);
        assert_eq!(replay(&d, 1), start);
        for key in route() {
            d.press(key);
        }
        let finished = replay(&d, 1);
        assert!(finished.starts_with("24 moves"));
        assert_eq!(
            value(&d, 1, "Kamalie status"),
            "Room finished. Press R to restart."
        );
        d.press(LEFT);
        assert_eq!(replay(&d, 1), finished);
        d.press('r' as u32);
        d.press(0xff1b);
        assert!(d.c.w.focus.is_none());
        d.press(RIGHT);
        assert_eq!(replay(&d, 1), start);
        idle(&mut d);
        click(&mut d, 2, "Play Kamalie");
        d.press(RIGHT);
        assert_eq!(replay(&d, 2), moved);
        assert_eq!(replay(&d, 1), start);
        click(&mut d, 2, "Close Kamalie");
        assert!(!d.c.w.items.contains_key(&2));
        idle(&mut d);
        assert_eq!(replay(&d, 1), start);
        click(&mut d, 1, "Close Kamalie");
        assert!(!d.c.w.items.contains_key(&1));
        idle(&mut d);
    }

    fn area_and_castle() -> StageDouble {
        use lince_wire::{Lod, UiEvent};
        use lince_workspace::{
            areas::{Areas, Outline, Spec, page},
            kamalie_room::register_call_panel,
        };
        use std::sync::Arc;

        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(content, block, [1500., 1600.]);
        assert!(declare(d.w(), 1, KIND, "Kamalie", &[], Pid::generate(), 0));
        let areas = Areas::of(d.w());
        areas.insert(d.w(), 5, 0, Spec::new(Outline::Square));
        d.w().set(areas.chosen, Some(5));
        d.w().add_item(
            2,
            "Areas",
            Rc::new(|w, _, root| {
                let col = look::column(w, root, 4.);
                page::page(w, col, 0);
            }),
        );
        let audio = d.w().signal(Arc::<str>::from("Connected"));
        d.w().add_item(
            3,
            "Call",
            Rc::new(move |w, _, root| {
                let col = look::column(w, root, 4.);
                look::status(w, col, "Call state", move |w| w.get(audio));
                look::button(w, col, "Toggle microphone", move |w| {
                    let muted = w.get(audio).as_ref() == "Muted";
                    w.set(audio, Arc::from(if muted { "Connected" } else { "Muted" }));
                });
            }),
        );
        register_call_panel(d.w(), 0, 3);
        d.w().add_item(
            4,
            "Outside",
            Rc::new(|w, _, root| {
                look::button(w, root, "Outside control", |_| {});
            }),
        );
        d.w().add_item(5, "Area", Rc::new(|_, _, _| {}));
        for (id, pos, size) in [
            (1, [0., 0.], [400., 470.]),
            (2, [440., 0.], [640., 1550.]),
            (3, [1130., 0.], [300., 180.]),
            (4, [1130., 220.], [300., 160.]),
            (5, [0., 520.], [360., 360.]),
        ] {
            d.place(id, pos, size, Lod::Live);
        }
        for (window, workspace) in [(7, 1), (9, 0)] {
            d.send(UiEvent::MountedWindow {
                window,
                workspace: Some(workspace),
            });
        }
        d.pump();
        click(&mut d, 2, "Kamalie trial");
        d
    }

    #[test]
    fn area_returns_focus_across_a_split_pointer_transfer_but_not_a_blur() {
        use lince_wire::UiEvent;

        for (end, blur) in [
            ("Exit run", false),
            ("Discard Area run", false),
            ("Exit run", true),
        ] {
            let mut d = area_and_castle();
            click(&mut d, 4, "Outside control");
            let outside = Some((4, node(&d, 4, "Outside control")));
            assert_eq!(d.c.w.focus, outside);
            d.send(UiEvent::KeyboardHeld { on: true });
            d.send(UiEvent::Focus {
                item: 4,
                gained: false,
                by_keyboard: false,
            });
            d.pump();
            assert!(d.c.w.focus.is_none());
            if blur {
                d.send(UiEvent::KeyboardHeld { on: false });
                d.pump();
                d.send(UiEvent::KeyboardHeld { on: true });
            }
            d.send(UiEvent::Focus {
                item: 2,
                gained: true,
                by_keyboard: false,
            });
            d.pump();
            click(&mut d, 2, "Enter Area run");
            click(&mut d, 2, "Bind next mounted application");
            d.press(RIGHT);
            assert!(value(&d, 2, "Area run").contains("Bumped mounted application"));
            click(&mut d, 2, end);
            assert_eq!(d.c.w.focus, if blur { None } else { outside });
            if !blur {
                assert_eq!(d.focus, Some(4));
            }
        }
    }

    #[test]
    fn remounting_a_window_does_not_rebind_the_area_obstacle() {
        use lince_wire::UiEvent;

        let mut d = area_and_castle();
        let area = |d: &StageDouble| value(d, 2, "Area run");
        click(&mut d, 2, "Enter Area run");
        click(&mut d, 2, "Bind next mounted application");
        // Losing a different window and turning the bound window in place
        // leave this mount intact.
        for (window, workspace) in [(7, None), (9, Some(0))] {
            d.send(UiEvent::MountedWindow { window, workspace });
        }
        d.pump();
        d.press(RIGHT);
        assert!(area(&d).contains("Bumped mounted application #9."));

        // Both receipts arrive before the next key. The window is available
        // again, but binding it to the trial requires an explicit choice.
        for workspace in [None, Some(0)] {
            d.send(UiEvent::MountedWindow {
                window: 9,
                workspace,
            });
        }
        d.pump();
        assert!(area(&d).contains("Application #9 left the room."));
        d.press(RIGHT);
        assert!(area(&d).starts_with("1 moves"));
        d.press('r' as u32);
        click(&mut d, 2, "Bind next mounted application");
        d.press(RIGHT);
        assert!(area(&d).contains("Bumped mounted application #9."));

        // Moving the still-mounted window to another workspace and back
        // also ends its old binding.
        for workspace in [1, 0] {
            d.send(UiEvent::MountedWindow {
                window: 9,
                workspace: Some(workspace),
            });
        }
        d.pump();
        d.press(RIGHT);
        assert!(area(&d).starts_with("1 moves"));
    }

    #[test]
    fn seed_27_area_and_castle_keep_matching_obstacles_through_the_exit() {
        const UP: u32 = 0xff52;
        let mut d = area_and_castle();
        let mut room = Room::generate(27);
        let castle = |d: &StageDouble| value(d, 1, "Kamalie replay");
        let area = |d: &StageDouble| value(d, 2, "Area run");
        click(&mut d, 2, "Enter Area run");
        assert_eq!(area(&d), castle(&d));

        // Move sixteen steps to the final bend. Both adapters can put a
        // blocker on the corridor we just left, without blocking the exit.
        // Bump it, move away, return and bump it again before finishing.
        let keys = route()
            .take(16)
            .chain([RIGHT, DOWN, UP, RIGHT])
            .chain(route().skip(16));
        for (i, key) in keys.enumerate() {
            click(&mut d, 1, "Play Kamalie");
            if i == 16 {
                assert_eq!(room.actor(), (1, 5));
                assert_eq!(room.neighbour(), Some((2, 5)));
                d.press('o' as u32);
            }
            d.press(key);
            let replay = castle(&d);
            if i == 16 {
                click(&mut d, 2, "Bind next mounted application");
            } else {
                click(&mut d, 2, "Focus Area run");
            }
            d.press(key);
            let trial = area(&d);

            // A blocked key must leave both the actor and accepted route
            // unchanged. Only the Area can name the synthetic window.
            let blocked = matches!(i, 16 | 19);
            assert_eq!(trial.contains("Bumped mounted application #9."), blocked);
            if !blocked {
                match key {
                    LEFT => room.step(-1, 0),
                    RIGHT => room.step(1, 0),
                    UP => room.step(0, -1),
                    DOWN => room.step(0, 1),
                    _ => unreachable!(),
                }
            }
            let (entities, accepted, trace) = room.signature();
            let expected = format!("{accepted} moves · {entities:016x} · {trace:016x}");
            assert_eq!(replay, expected, "Castle after key {i}");
            assert_eq!(
                trial.lines().next(),
                Some(replay.as_str()),
                "Area after key {i}"
            );
        }
        assert_eq!(room.actor(), GOAL);
        assert_eq!(room.signature().1, 26);
        assert!(area(&d).contains("Room finished."));
        assert_eq!(
            value(&d, 1, "Kamalie status"),
            "Room finished. Press R to restart."
        );
    }

    #[test]
    fn area_and_castle_replay_seed_27_without_moving_or_redirecting_the_desktop() {
        use lince_wire::ShellRequest;
        use lince_workspace::kamalie_room::forget_call_panels;

        let mut d = area_and_castle();
        let placements = |d: &StageDouble| {
            [1, 2, 3, 4, 5].map(|id| {
                let item = &d.items[&id];
                (item.pos, item.size, item.level)
            })
        };
        let before = placements(&d);
        let mounted = d.c.w.mounted_windows.clone();
        let castle = |d: &StageDouble| value(d, 1, "Kamalie replay");
        let area = |d: &StageDouble| value(d, 2, "Area run");
        click(&mut d, 1, "Play Kamalie");
        let start = castle(&d);
        d.press('o' as u32);
        for key in [LEFT, RIGHT] {
            d.press(key);
            assert_eq!(castle(&d), start);
        }

        // The mounted application occupies the same cell as the Castle's O
        // obstacle. Only the Area's local collision text may name the proxy.
        for (end, status) in [("Exit run", "Muted"), ("Discard Area run", "Connected")] {
            click(&mut d, 4, "Outside control");
            let focus = d.c.w.focus;
            assert_eq!(focus, Some((4, node(&d, 4, "Outside control"))));
            d.keep_txns = true;
            d.txns.clear();
            d.shell.clear();
            click(&mut d, 2, "Enter Area run");
            click(&mut d, 2, "Bind next mounted application");
            for key in [LEFT, RIGHT] {
                d.press(key);
                assert_eq!(area(&d).lines().next(), Some(start.as_str()));
            }
            assert!(area(&d).contains("Bumped mounted application #9."));
            click(&mut d, 2, "Pin live call panel");
            assert!(area(&d).contains("HUD · Call"));
            assert!(matches!(
                d.shell.last(),
                Some(ShellRequest::TrialHud {
                    owner: 5,
                    panel: Some(3)
                })
            ));
            click(&mut d, 3, "Toggle microphone");
            assert_eq!(value(&d, 3, "Call state"), status);
            if end == "Discard Area run" {
                forget_call_panels(d.w(), &[3]);
                click(&mut d, 2, "Focus Area run");
                d.press(LEFT);
                assert!(!area(&d).contains("HUD · Call"));
                assert!(matches!(
                    d.shell.last(),
                    Some(ShellRequest::TrialHud {
                        owner: 5,
                        panel: None
                    })
                ));
            }
            click(&mut d, 2, end);
            assert_eq!(area(&d), "Enter the Area trial to play.");
            assert!(matches!(
                d.shell.last(),
                Some(ShellRequest::TrialHud {
                    owner: 5,
                    panel: None
                })
            ));
            assert!(
                d.shell
                    .iter()
                    .all(|r| matches!(r, ShellRequest::TrialHud { owner: 5, .. }))
            );
            assert!(
                d.txns
                    .iter()
                    .all(|t| t.focus_change.is_none() && t.tab_out.is_none())
            );
            d.keep_txns = false;
            assert_eq!(d.c.w.focus, focus);
            assert_eq!(d.focus, Some(4));
            assert_eq!(d.c.w.mounted_windows, mounted);
            assert_eq!(placements(&d), before);
        }

        // Both adapters now have no obstacle. Compare the room entities and
        // accepted route after every key, ignoring Area-only messages.
        click(&mut d, 1, "Play Kamalie");
        d.press('o' as u32);
        let expected: Vec<_> = route()
            .map(|key| {
                d.press(key);
                castle(&d)
            })
            .collect();
        click(&mut d, 2, "Enter Area run");
        for (key, replay) in route().zip(&expected) {
            d.press(key);
            assert_eq!(area(&d).lines().next(), Some(replay.as_str()));
        }
        assert!(area(&d).contains("Room finished."));
        d.press('r' as u32);
        assert_eq!(area(&d), start);
        d.press(0xff1b);
        assert_eq!(area(&d), "Enter the Area trial to play.");
        assert_eq!(d.c.w.focus, Some((1, node(&d, 1, "Play Kamalie"))));
        assert_eq!(placements(&d), before);
    }
}
