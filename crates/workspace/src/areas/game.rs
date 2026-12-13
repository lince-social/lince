//! Opt-in Area adapter. The scenario sees member roles and private room input only.
use super::{Areas, Entry};
use crate::kamalie_room::{GOAL, Room, call_panel, draw};
use lince_content::{
    reactive::RtExt,
    rows::NodeIdx,
    style::LayoutStyle,
    vocab::ItemId,
    world::{ShellEvent, World},
};
use lince_controls::look;
use std::{collections::BTreeMap, rc::Rc, sync::Arc};
#[derive(Clone, PartialEq)]
struct Trial {
    room: Room,
    obstacles: BTreeMap<(usize, usize), ItemId>,
    hud: Option<ItemId>,
    application: Option<((usize, usize), u32)>,
    live_call: Option<ItemId>,
    reaction: String,
}
impl Trial {
    fn new() -> Self {
        Self {
            room: Room::generate(27),
            obstacles: BTreeMap::new(),
            hud: None,
            application: None,
            live_call: None,
            reaction: String::new(),
        }
    }
    fn step(&mut self, dx: isize, dy: isize, member: impl Fn(ItemId) -> bool) {
        self.obstacles.retain(|_, id| member(*id));
        self.hud = self.hud.filter(|id| member(*id));
        let mut next = self.room.clone();
        next.step(dx, dy);
        let to = next.actor();
        if let Some((cell, window)) = self.application
            && to != self.room.actor()
            && to == cell
        {
            // A proxy has no surface or input API. Collision consumes the move.
            self.reaction = format!("Bumped mounted application #{window}.");
        } else if to != self.room.actor()
            && let Some(proxy) = self.obstacles.get(&to)
        {
            self.reaction = format!("Bumped obstacle #{proxy}.");
        } else {
            self.room = next;
            self.reaction.clear();
        }
    }
}
pub(super) fn section(w: &mut World, parent: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    let run = w.signal(None::<Trial>);
    let chosen = w.signal(None::<ItemId>);
    let area = e.item;
    let workspace = e.workspace;
    let spec = e.spec;
    let previous = Rc::new(std::cell::Cell::new(None::<(ItemId, NodeIdx, u32)>));
    let restore = previous.clone();
    // The scope's signals are already gone at cleanup. Preserve the HUD lease
    // separately, including runs entered while there was no previous focus.
    let active = Rc::new(std::cell::Cell::new(false));
    let leaving = active.clone();
    let leave = Rc::new(move |w: &mut World| {
        if !leaving.replace(false) {
            return;
        }
        w.trial_hud(area, None);
        if w.peek(run).is_some() {
            w.set(run, None);
        }
        w.set_focus(restore.take().and_then(|(item, n, version)| {
            (w.rows.is_live(n)
                && w.rows.item[n as usize] == item
                && w.rows.ver[n as usize] == version)
                .then_some(n)
        }));
    });
    let end = leave.clone();
    w.on_cleanup(move |w| end(w));
    let end = leave.clone();
    w.effect(move |w| {
        if !w.get(spec).enabled {
            w.untrack(|w| end(w));
        }
    });
    // A window can be unmounted and remounted between two keys. Clear its
    // proxy in event order so the board and collision test agree immediately.
    w.on_shell(Rc::new(move |w, event| {
        if let ShellEvent::WindowUnmounted { window } = event
            && let Some(mut trial) = w.peek(run).flatten()
            && trial.application.is_some_and(|(_, id)| id == *window)
        {
            trial.application = None;
            trial.reaction = format!("Application #{window} left the room.");
            w.set(run, Some(trial));
        }
    }));
    let a = areas.clone();
    // A member: an element the Dynamics reports inside the Area's drawn shape. Membership is
    // kept by the Area's physics id, not by the item that draws it.
    let member = move |w: &World, id: ItemId| {
        w.items.contains_key(&id)
            && w.area_id(area, 0)
                .is_some_and(|physics| a.inside(id).contains(&physics))
    };
    let board = draw(w, parent, 234., move |w| {
        let t = w.get(run)?;
        let mut obstacles: Vec<_> = t.obstacles.keys().copied().collect();
        if let Some((cell, _)) = t.application {
            obstacles.push(cell);
        }
        Some((t.room, obstacles))
    });
    look::value_label(
        w,
        parent,
        LayoutStyle::default(),
        look::SMALL,
        look::INK,
        "Area run",
        move |w| {
            let Some(t) = w.get(run) else {
                return Arc::from("Enter the Area trial to play.");
            };
            let (entities, accepted, trace) = t.room.signature();
            let mut lines = vec![format!("{accepted} moves · {entities:016x} · {trace:016x}")];
            if t.room.actor() == GOAL {
                lines.push("Room finished.".into());
            }
            if !t.reaction.is_empty() {
                lines.push(t.reaction);
            }
            if let Some(item) = t.hud.or(t.live_call).and_then(|id| w.items.get(&id)) {
                lines.push(format!("HUD · {}", item.title));
            }
            lines.join("\n").into()
        },
    );
    let exit = leave.clone();
    look::make_button(w, board, Some("Focus Area run".into()), move |w| {
        w.set_focus(Some(board))
    });
    let valid = member.clone();
    look::on_key(w, board, move |w, _, key, _| {
        if key == 0xff1b {
            exit(w);
            return true;
        }
        let Some(mut t) = w.peek(run).flatten() else {
            return false;
        };
        if !w.peek(spec).is_some_and(|s| s.enabled) {
            exit(w);
            return true;
        }
        if t.live_call.is_some() && t.live_call != call_panel(w, workspace) {
            w.trial_hud(area, None);
            t.live_call = None;
        }
        let (dx, dy) = match key {
            0x52 | 0x72 => {
                t.room = Room::generate(27);
                t.reaction.clear();
                w.set(run, Some(t));
                return true;
            }
            0xff51 => (-1, 0),
            0xff52 => (0, -1),
            0xff53 => (1, 0),
            0xff54 => (0, 1),
            _ => return false,
        };
        t.step(dx, dy, |id| valid(w, id));
        w.set(run, Some(t));
        true
    });
    let row = look::row(w, parent, 4.);
    let entered = active.clone();
    let enter = look::button(w, row, "Enter Area run", move |w| {
        if w.peek(spec).is_some_and(|s| s.enabled) {
            entered.set(true);
            w.trial_hud(area, None);
            w.set(run, Some(Trial::new()));
            w.set_focus(Some(board));
        }
    });
    // Stage can report the old item's focus loss a turn before the pointer
    // press on Enter. Keep its return target across that handoff. A real blur,
    // an explicit clear within the item, or keyboard navigation supersedes it.
    w.effect(move |w| {
        let focus = w.focus_tracked();
        if active.get() || (focus == Some(enter) && !w.focus_by_keyboard) {
            return;
        }
        if focus.is_none()
            && w.keyboard_held()
            && previous
                .get()
                .is_some_and(|(item, ..)| w.stage_focus != Some(item))
        {
            return;
        }
        previous.set(w.focus.map(|(item, n)| (item, n, w.rows.ver[n as usize])));
    });
    let end = leave.clone();
    look::button(w, row, "Exit run", move |w| end(w));
    look::button(w, parent, "Discard Area run", move |w| leave(w));
    look::button(w, parent, "Bind next mounted application", move |w| {
        let Some(mut t) = w.peek(run).flatten() else {
            return;
        };
        let mut windows: Vec<_> = w
            .mounted_windows
            .iter()
            .filter_map(|(&id, &ws)| (ws == workspace).then_some(id))
            .collect();
        windows.sort_unstable();
        let next = t
            .application
            .and_then(|(_, id)| windows.iter().position(|&w| w == id))
            .and_then(|i| windows.get(i + 1))
            .or_else(|| windows.first())
            .copied();
        t.application = t.room.neighbour().zip(next);
        t.reaction = if let Some((_, id)) = t.application {
            format!("Application #{id} blocks the adjacent tile.")
        } else {
            "Mount an application in this room first.".into()
        };
        w.set(run, Some(t));
        w.set_focus(Some(board));
    });
    look::button(w, parent, "Pin live call panel", move |w| {
        let Some(mut t) = w.peek(run).flatten() else {
            return;
        };
        let panel = call_panel(w, workspace);
        w.trial_hud(area, panel);
        t.hud = None;
        t.live_call = panel;
        t.reaction = if panel.is_some() {
            "Call controls stay with the call.".into()
        } else {
            "No call panel is available here.".into()
        };
        w.set(run, Some(t));
        w.set_focus(Some(board));
    });
    let pick = member.clone();
    look::button(w, parent, "Choose next Area member", move |w| {
        let mut ids = w
            .items
            .keys()
            .copied()
            .filter(|id| pick(w, *id))
            .collect::<Vec<_>>();
        ids.sort_unstable();
        let old = w.peek(chosen).flatten();
        let next = old
            .and_then(|id| ids.iter().position(|i| *i == id))
            .and_then(|i| ids.get(i + 1))
            .or_else(|| ids.first())
            .copied();
        w.set(chosen, next);
    });
    look::status(w, parent, "Trial member", move |w| {
        w.get(chosen)
            .and_then(|id| w.items.get(&id).map(|i| i.title.clone()))
            .unwrap_or_else(|| Arc::from("No member chosen."))
    });
    for (label, obstacle) in [
        ("Place obstacle at actor", true),
        ("Pin member as HUD", false),
    ] {
        let valid = member.clone();
        look::button(w, parent, label, move |w| {
            let Some(id) = w.peek(chosen).flatten().filter(|id| valid(w, *id)) else {
                return;
            };
            let Some(mut t) = w.peek(run).flatten() else {
                return;
            };
            if obstacle {
                t.obstacles.insert(t.room.actor(), id);
            } else {
                w.trial_hud(area, None);
                t.live_call = None;
                t.hud = Some(id);
            }
            w.set(run, Some(t));
            w.set_focus(Some(board));
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bump_is_local_and_a_departed_member_stops_blocking() {
        let mut t = Trial::new();
        let (dx, dy) = [(1, 0), (0, 1)]
            .into_iter()
            .find(|&(dx, dy)| {
                let mut r = t.room.clone();
                r.step(dx, dy);
                r.actor() != t.room.actor()
            })
            .unwrap();
        let mut target = t.room.clone();
        target.step(dx, dy);
        t.obstacles.insert(target.actor(), 17);
        t.hud = Some(18);
        t.step(dx, dy, |_| true);
        assert_ne!(t.room.actor(), target.actor());
        assert!(t.reaction.contains("17"));
        t.step(dx, dy, |_| false);
        assert_eq!(t.room.actor(), target.actor());
        assert!(t.hud.is_none());
    }
}
