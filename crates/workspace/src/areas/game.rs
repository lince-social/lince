//! Opt-in Area adapter. The scenario sees member roles and private room input only.
use super::{Areas, Entry};
use crate::kamalie_room::{GOAL, Room, SIDE};
use lince_content::{
    reactive::RtExt, rows::NodeIdx, style::LayoutStyle, vocab::ItemId, world::World,
};
use lince_controls::look;
use std::{collections::BTreeMap, rc::Rc, sync::Arc};
#[derive(Clone, PartialEq)]
struct Trial {
    room: Room,
    obstacles: BTreeMap<(usize, usize), ItemId>,
    hud: Option<ItemId>,
    reaction: String,
}
impl Trial {
    fn new() -> Self {
        Self {
            room: Room::generate(27),
            obstacles: BTreeMap::new(),
            hud: None,
            reaction: String::new(),
        }
    }
    fn step(&mut self, dx: isize, dy: isize, member: impl Fn(ItemId) -> bool) {
        self.obstacles.retain(|_, id| member(*id));
        self.hud = self.hud.filter(|id| member(*id));
        let mut next = self.room.clone();
        next.step(dx, dy);
        let to = next.actor();
        if to != self.room.actor()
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
    let spec = e.spec;
    let a = areas.clone();
    // A member: an element the Area holds, by the dynamics' crossings or added to it (the
    // crossings never report what was inside from the start), and not immune to it.
    let member = move |w: &World, id: ItemId| {
        w.items.contains_key(&id)
            && w.peek(spec).is_some_and(|s| {
                !s.immune.contains(&id) && (s.members.contains(&id) || a.inside(id).contains(&area))
            })
    };
    let board = w.bound_label(
        parent,
        LayoutStyle::default(),
        look::text(look::BODY, look::INK),
        move |w| {
            let Some(t) = w.get(run) else {
                return Arc::from("Enter the Area trial to play.");
            };
            let mut lines = Vec::new();
            for y in 0..SIDE {
                let row = t
                    .room
                    .row(y)
                    .chars()
                    .enumerate()
                    .map(|(x, c)| {
                        if t.obstacles.contains_key(&(x, y)) && (x, y) != t.room.actor() {
                            '▣'
                        } else {
                            c
                        }
                    })
                    .collect::<String>();
                lines.push(row);
            }
            if t.room.actor() == GOAL {
                lines.push("Room finished.".into());
            }
            if !t.reaction.is_empty() {
                lines.push(t.reaction);
            }
            if let Some(item) = t.hud.and_then(|id| w.items.get(&id)) {
                lines.push(format!("HUD · {}", item.title));
            }
            lines.join("\n").into()
        },
    );
    look::make_button(w, board, Some("Focus Area run".into()), move |w| {
        w.set_focus(Some(board))
    });
    let valid = member.clone();
    look::on_key(w, board, move |w, _, key, _| {
        if key == 0xff1b {
            w.set(run, None);
            w.set_focus(None);
            return true;
        }
        let Some(mut t) = w.peek(run).flatten() else {
            return false;
        };
        if !w.peek(spec).is_some_and(|s| s.enabled) {
            w.set(run, None);
            return false;
        }
        let (dx, dy) = match key {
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
    look::button(w, row, "Enter Area run", move |w| {
        if w.peek(spec).is_some_and(|s| s.enabled) {
            w.set(run, Some(Trial::new()));
            w.set_focus(Some(board));
        }
    });
    look::button(w, row, "Discard Area run", move |w| {
        w.set(run, None);
        w.set_focus(None);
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
