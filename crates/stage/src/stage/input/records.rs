use super::{AxisFrame, Grab, Hit, Mode, Stage, Target};
use crate::host::Host;
use crate::input::bindings::{CHORD_MODS, fold_letter};
use crate::input::gesture::Gesture;
use crate::input::keyboard::KEY_ESCAPE;
use crate::scene::overlay::{Segment, point};
use crate::shell::placements::{ContentRef, Row};
use lince_wire::{ItemId, Mods, UiEvent, button, event::RecordInput, screen::command};
use std::collections::BTreeSet;

#[derive(Debug, Default)]
pub(super) struct Gestures {
    amount: Option<Amount>,
    stroke: Option<Stroke>,
}

#[derive(Debug)]
struct Amount {
    key: u32,
    key_down: bool,
    held: u32,
    items: Vec<ItemId>,
    text: String,
}

#[derive(Debug, PartialEq)]
enum Edit {
    Preview,
    Commit,
    Cancel,
    Wait,
}

impl Amount {
    fn update(&mut self, key: u32, pressed: bool, mods: Mods) -> Edit {
        if key == KEY_ESCAPE && pressed {
            return Edit::Cancel;
        }
        if !pressed {
            if fold_letter(key) == self.key {
                self.key_down = false;
            }
            let released = match key {
                0xffe1 | 0xffe2 => Mods::SHIFT,
                0xffe3 | 0xffe4 => Mods::CTRL,
                0xffe9 | 0xffea => Mods::ALT,
                0xffeb | 0xffec => Mods::SUPER,
                _ => 0,
            };
            self.held &= mods.0 & !released;
            return if !self.key_down && self.held == 0 {
                if self.text.bytes().any(|b| b.is_ascii_digit()) {
                    Edit::Commit
                } else {
                    Edit::Cancel
                }
            } else {
                Edit::Wait
            };
        }
        if fold_letter(key) == self.key || !self.key_down || self.held == 0 {
            return Edit::Wait;
        }
        match key {
            0xff08 => {
                self.text.pop();
            }
            _ if self.text.len() >= 64 => return Edit::Wait,
            0x30..=0x39 => self.text.push(key as u8 as char),
            0xffb0..=0xffb9 => self.text.push((key - 0xffb0 + 48) as u8 as char),
            0x2d | 0xffad if self.text.is_empty() => self.text.push('-'),
            0x2e | 0x2c | 0xffae if !self.text.contains('.') => {
                if matches!(self.text.as_str(), "" | "-") {
                    self.text.push('0');
                }
                self.text.push('.');
            }
            _ => return Edit::Wait,
        }
        Edit::Preview
    }
}

#[derive(Debug)]
struct Stroke {
    view: u32,
    workspace: usize,
    button: u32,
    start: [f64; 2],
    source: Option<ItemId>,
    items: Vec<ItemId>,
    at: [f64; 2],
    crossed: BTreeSet<(ItemId, ItemId)>,
}

fn crosses(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    if (0..2).any(|i| a[i].min(b[i]) > c[i].max(d[i]) || a[i].max(b[i]) < c[i].min(d[i])) {
        return false;
    }
    let side = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let (first, last) = (side(c, d, a), side(c, d, b));
    first * last <= 0.0 && (first != 0.0 || last != 0.0) && side(a, b, c) * side(a, b, d) < 0.0
}

impl<H: Host> Stage<H> {
    pub(crate) fn record_command(&mut self, command: u32) {
        if self.active_mode() == Mode::Normal && !self.session_locked {
            self.send_ui(UiEvent::Command {
                seq: self.next_input_seq(),
                item: None,
                command,
            });
        }
    }

    pub(crate) fn record_key(&mut self, key: u32, pressed: bool, mods: Mods) -> bool {
        if key == KEY_ESCAPE && self.seat.records.stroke.is_some() {
            self.cancel_record_input();
            return true;
        }
        if let Some(mut amount) = self.seat.records.amount.take() {
            let edit = amount.update(key, pressed, mods);
            if edit == Edit::Cancel {
                self.send_ui(UiEvent::RecordInput(RecordInput::Cancel));
                return true;
            }
            if edit != Edit::Wait {
                self.send_ui(UiEvent::RecordInput(RecordInput::Quantity {
                    items: if edit == Edit::Commit {
                        std::mem::take(&mut amount.items)
                    } else {
                        Vec::new()
                    },
                    value: amount.text.clone(),
                    commit: edit == Edit::Commit,
                }));
            }
            if edit != Edit::Commit {
                self.seat.records.amount = Some(amount);
            }
            return true;
        }
        if self.active_mode() != Mode::Normal
            || self.key_owner().is_some()
            || self.seat.program_drag
            || self.seat.grab != Grab::None
            || self.seat.records.stroke.is_some()
            || matches!(self.seat.router.focus(), Target::Program(_))
            || self.seat.ime.is_some()
        {
            return false;
        }
        let Some(cmd) = self.seat.bindings.command(mods, key) else {
            return false;
        };
        if !(command::RECORD_QUANTITY..=command::RECORD_REDO).contains(&cmd) {
            return false;
        }
        if !pressed {
            return true;
        }
        if cmd == command::RECORD_QUANTITY {
            let items = self.selection();
            if items.is_empty() {
                return true;
            }
            self.seat.records.amount = Some(Amount {
                key: fold_letter(key),
                key_down: true,
                held: mods.0 & CHORD_MODS,
                items: items.clone(),
                text: String::new(),
            });
            self.send_ui(UiEvent::RecordInput(RecordInput::Quantity {
                items,
                value: String::new(),
                commit: false,
            }));
        } else {
            self.record_command(cmd);
        }
        true
    }

    pub(super) fn record_click(&mut self, row: Row) -> bool {
        if self.active_mode() != Mode::Normal {
            return false;
        }
        if self.seat.mods.has(Mods::SHIFT) {
            let mut rows = self.seat.selection.rows().to_vec();
            if let Some(at) = rows.iter().position(|r| *r == row) {
                rows.remove(at);
            } else {
                rows.push(row);
            }
            self.select_rows(&rows);
            true
        } else {
            self.select_rows(&[row]);
            false
        }
    }

    pub(super) fn record_press(&mut self, hit: Hit, btn: u32, pos: [f64; 2]) -> bool {
        if self.seat.records.stroke.is_some() {
            return true;
        }
        if self.seat.records.amount.is_some() {
            self.cancel_record_input();
        }
        if self.active_mode() != Mode::Normal
            || self.seat.grab != Grab::None
            || self.key_owner().is_some()
        {
            return false;
        }
        let view = hit.view();
        let v = &self.shell.views[view as usize];
        if v.is_overlay() || matches!(hit, Hit::Window { .. }) {
            return false;
        }
        let workspace = v.workspace as usize;
        let source = match self
            .seat
            .bindings
            .command(self.seat.mods, command::pointer_key(btn))
        {
            Some(command::RECORD_LINK) => {
                let Hit::Item { row, item, .. } = hit else {
                    return false;
                };
                if !self.cards.is_card(item) {
                    return false;
                }
                if !self.seat.selection.contains(row) {
                    self.select_rows(&[row]);
                }
                Some(item)
            }
            Some(command::RECORD_CUT) if !self.shell.workspaces[workspace].edges.is_empty() => None,
            _ => return false,
        };
        self.seat.records.stroke = Some(Stroke {
            view,
            workspace,
            button: btn,
            start: pos,
            source,
            items: self.selection(),
            at: hit.world(),
            crossed: BTreeSet::new(),
        });
        true
    }

    pub(super) fn record_motion(&mut self, pos: [f64; 2]) -> bool {
        let Some(stroke) = self.seat.records.stroke.as_ref() else {
            return false;
        };
        let ws = stroke.workspace;
        let now = self.view_point(stroke.view, pos);
        let pl = &self.shell.placements;
        let stroke = self.seat.records.stroke.as_mut().unwrap();
        let space = &mut self.shell.workspaces[ws];
        let lines = &mut space.overlay.gesture;
        if stroke.source.is_some() {
            lines.clear();
            lines.push(Segment {
                a: stroke.at,
                b: now,
                colour: 0xffffd674,
                arrow: true,
                force: false,
            });
        } else {
            let last = stroke.at;
            if now == last {
                return true;
            }
            stroke.at = now;
            if lines.len() < 1024 {
                lines.push(Segment {
                    a: last,
                    b: now,
                    colour: 0xff6099ff,
                    arrow: false,
                    force: false,
                });
            }
            for edge in &space.edges {
                let (ContentRef::Native(a), ContentRef::Native(b)) =
                    (pl.content[edge.a as usize], pl.content[edge.b as usize])
                else {
                    continue;
                };
                if pl.hidden(edge.a)
                    || pl.hidden(edge.b)
                    || !self.cards.is_card(a)
                    || !self.cards.is_card(b)
                {
                    continue;
                }
                let (c, d) = (point(pl, edge.a, None), point(pl, edge.b, None));
                if crosses(last, now, c, d)
                    && stroke.crossed.insert((a.min(b), a.max(b)))
                    && lines.len() < 1536
                {
                    lines.push(Segment {
                        a: c,
                        b: d,
                        colour: 0xff5050ff,
                        arrow: false,
                        force: false,
                    });
                }
            }
        }
        self.overlay_wake(ws);
        true
    }

    fn clear_record_stroke(&mut self, ws: usize) {
        if let Some(space) = self.shell.workspaces.get_mut(ws) {
            space.overlay.gesture.clear();
            self.overlay_wake(ws);
        }
    }

    pub(super) fn record_release(&mut self, o: usize, pos: [f64; 2], btn: u32) -> bool {
        let Some(stroke) = self.seat.records.stroke.as_ref() else {
            return false;
        };
        if stroke.button != btn && btn != 0 {
            return true;
        }
        self.record_motion(pos);
        let stroke = self.seat.records.stroke.take().unwrap();
        self.clear_record_stroke(stroke.workspace);
        if btn == 0 {
            return true;
        }
        if let Some(from) = stroke.source {
            let target = if (stroke.start[0] - pos[0]).hypot(stroke.start[1] - pos[1])
                < crate::shell::select::CLICK_PX
            {
                None
            } else {
                let Some(hit @ Hit::Item { item, view, .. }) = self.press_hit(o, pos) else {
                    return true;
                };
                if view != stroke.view
                    || item == from
                    || !self.cards.is_card(item)
                    || !self.gate_allows(&hit, Gesture::Content)
                {
                    return true;
                }
                Some(item)
            };
            self.send_ui(UiEvent::RecordInput(RecordInput::Link {
                items: stroke.items,
                target,
            }));
        } else if !stroke.crossed.is_empty() {
            self.send_ui(UiEvent::RecordInput(RecordInput::Cut {
                pairs: stroke.crossed.into_iter().collect(),
            }));
        }
        true
    }

    pub(super) fn record_wheel(&mut self, o: usize, pos: [f64; 2], frame: &AxisFrame) -> bool {
        if self.output_mode(o) != Mode::Normal
            || self.key_owner().is_some()
            || self
                .seat
                .bindings
                .command(self.seat.mods, command::pointer_key(button::LEFT))
                != Some(command::RECORD_LINK)
            || !matches!(self.press_hit(o,pos), Some(Hit::Item {item,..}) if self.cards.is_card(item))
        {
            return false;
        }
        if frame.steps[1] != 0.0 {
            self.send_ui(UiEvent::Command {
                seq: self.next_input_seq(),
                item: None,
                command: if frame.steps[1] < 0.0 {
                    command::RECORD_PREVIOUS
                } else {
                    command::RECORD_NEXT
                },
            });
        }
        true
    }

    pub(crate) fn cancel_record_input(&mut self) {
        if self.seat.records.amount.take().is_some() {
            self.send_ui(UiEvent::RecordInput(RecordInput::Cancel));
        }
        if let Some(stroke) = self.seat.records.stroke.take() {
            self.clear_record_stroke(stroke.workspace);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount() -> Amount {
        Amount {
            key: 120,
            key_down: true,
            held: Mods::SUPER,
            items: vec![1, 2],
            text: String::new(),
        }
    }

    #[test]
    fn selected_records_receive_one_edit_after_both_releases() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::{Authority, Pose};
        let (ends, mut content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, items) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            let first = s
                .add_item(
                    ws,
                    Pose::flat(0., 0.),
                    [16., 16., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            let second = s
                .add_item(
                    ws,
                    Pose::flat(64., 0.),
                    [16., 16., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            let a = s.item_row(first).unwrap();
            let b = s.item_row(second).unwrap();
            assert!(!s.record_click(a));
            s.set_mods(Mods(Mods::SHIFT));
            assert!(s.record_click(b));
            assert_eq!(s.selection(), [first, second]);
            assert!(s.record_click(b));
            assert_eq!(s.selection(), [first]);
            s.record_click(b);
            s.set_binding(Mods(Mods::SUPER), 120, Some(command::RECORD_QUANTITY));
            assert!(s.bound_key(120, true, Mods(Mods::SUPER)));
            for b in "-186".bytes() {
                assert!(s.bound_key(b as u32, true, Mods(Mods::SUPER)));
                assert!(s.bound_key(b as u32, false, Mods(Mods::SUPER)));
            }
            assert!(s.bound_key(0xffeb, false, Mods(0)));
            assert!(s.seat.records.amount.is_some());
            assert!(s.bound_key(120, false, Mods(0)));
            assert_eq!(s.selection(), [first, second]);
            assert!(s.bound_key(120, true, Mods(Mods::SUPER)));
            s.bound_key(49, true, Mods(Mods::SUPER));
            s.host_keyboard_left(4);
            assert!(s.seat.records.amount.is_none());
            vec![first, second]
        })
        .unwrap();
        stage.stop().unwrap();
        let committed = std::iter::from_fn(|| content.ui_rx.recv())
            .filter_map(|event| match event {
                UiEvent::RecordInput(RecordInput::Quantity {
                    items,
                    value,
                    commit: true,
                }) => Some((items, value)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(committed, vec![(items, "-186".into())]);
    }

    #[test]
    fn rectangle_assert_link_and_cut_use_the_selected_orbit_cards_at_low_zoom() {
        use super::super::{PointerCtl, pl_flags};
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::{
            EdgeRec,
            placements::{Authority, Pose},
        };
        use lince_wire::{
            cards::{NO_GROUP, SpawnMode, SpawnRow},
            gpu::StyleId,
        };
        let (ends, mut content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, items) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            s.set_camera(view, [0., 0.], 0.2);
            let owner = s
                .add_item(
                    ws,
                    Pose::flat(0., 0.),
                    [10., 10., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            let rows = [1, 2, 3].map(|key| SpawnRow {
                key,
                record: key,
                order: key as u32,
                group: [NO_GROUP; 2],
                size: [22., 22.],
                title: "Node".into(),
                colour: 0,
            });
            s.spawn_cards(owner, 1, &rows, &SpawnMode::AtSource);
            let items = rows.map(|r| s.cards.card(owner, r.key).unwrap());
            let [a, b, c] = items.map(|item| s.item_row(item).unwrap());
            for (row, pos) in [(a, [200., 200.]), (b, [200., 260.]), (c, [400., 200.])] {
                let [x, y] = s.view_point(view, pos);
                let pl = &mut s.shell.placements;
                pl.flags[row as usize] |= pl_flags::ORBIT;
                pl.resolved[row as usize] = Pose::flat(x, y);
                pl.refresh_bounds(row);
            }
            s.set_edges(
                ws,
                [(a, c), (c, a)]
                    .map(|(a, b)| EdgeRec {
                        a,
                        b,
                        style: StyleId(0),
                        colour: 0,
                        flags: 0,
                    })
                    .to_vec(),
            );
            let space = &s.shell.workspaces[ws as usize];
            s.shell.views[view as usize].update(
                &s.shell.placements,
                &space.members,
                &space.z_list,
                |_| None,
                &mut Vec::new(),
            );
            s.held_back_flipped(0, s.serial + 1);
            let link = Mods(Mods::SUPER | Mods::CTRL);
            let cut = Mods(Mods::SUPER | Mods::SHIFT);
            let key = command::pointer_key(button::LEFT);
            s.set_binding(link, key, Some(command::RECORD_LINK));
            s.set_binding(cut, key, Some(command::RECORD_CUT));
            s.set_mods(Mods(Mods::CTRL));
            s.pointer(
                0,
                [175., 175.],
                PointerCtl::Press {
                    button: button::RIGHT,
                },
                1,
            );
            s.pointer(0, [225., 275.], PointerCtl::Motion, 2);
            s.pointer(
                0,
                [225., 275.],
                PointerCtl::Release {
                    button: button::RIGHT,
                },
                3,
            );
            assert_eq!(s.selection().len(), 2);
            assert!(s.selection().contains(&items[0]) && s.selection().contains(&items[1]));
            let button = button::LEFT;
            s.set_mods(link);
            s.pointer(0, [200., 200.], PointerCtl::Press { button }, 4);
            s.pointer(0, [200., 200.], PointerCtl::Release { button }, 5);
            s.pointer(0, [200., 200.], PointerCtl::Press { button }, 6);
            s.pointer(0, [400., 200.], PointerCtl::Motion, 7);
            assert_eq!(s.shell.workspaces[ws as usize].overlay.gesture.len(), 1);
            s.pointer(0, [400., 200.], PointerCtl::Release { button }, 8);
            s.set_mods(cut);
            s.pointer(0, [300., 160.], PointerCtl::Press { button }, 9);
            s.pointer(0, [300., 240.], PointerCtl::Motion, 10);
            s.pointer(0, [300., 240.], PointerCtl::Release { button }, 11);
            assert!(s.shell.workspaces[ws as usize].overlay.gesture.is_empty());
            assert_eq!(s.selection().len(), 2);
            items
        })
        .unwrap();
        stage.stop().unwrap();
        let edits = std::iter::from_fn(|| content.ui_rx.recv())
            .filter_map(|e| match e {
                UiEvent::RecordInput(edit) => Some(edit),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(edits.len(), 3, "{edits:?}");
        for (edit, target) in edits[..2].iter().zip([None, Some(items[2])]) {
            let RecordInput::Link {
                items: sources,
                target: to,
            } = edit
            else {
                panic!("Missing link edit")
            };
            assert_eq!(sources.len(), 2);
            assert!(sources.contains(&items[0]) && sources.contains(&items[1]));
            assert_eq!(target, *to);
        }
        assert!(matches!(&edits[2],RecordInput::Cut{pairs} if pairs==&[(items[0],items[2])]));
    }

    #[test]
    fn signed_quantities_commit_only_when_both_keys_are_up() {
        for (first, second) in [(120, 0xffeb), (0xffeb, 120)] {
            let mut edit = amount();
            for b in "-186.4".bytes() {
                assert_eq!(
                    edit.update(b as u32, true, Mods(Mods::SUPER)),
                    Edit::Preview
                );
            }
            edit.update(0xff08, true, Mods(Mods::SUPER));
            edit.update(0x35, true, Mods(Mods::SUPER));
            assert_eq!(edit.text, "-186.5");
            assert_eq!(
                edit.update(
                    first,
                    false,
                    Mods(if first == 120 { Mods::SUPER } else { 0 })
                ),
                Edit::Wait
            );
            assert_eq!(edit.update(second, false, Mods(0)), Edit::Commit);
        }
    }

    #[test]
    fn incomplete_or_cancelled_entries_do_not_commit() {
        let mut edit = amount();
        edit.update(45, true, Mods(Mods::SUPER));
        assert_eq!(edit.update(120, false, Mods(0)), Edit::Cancel);
        assert_eq!(
            amount().update(KEY_ESCAPE, true, Mods(Mods::SUPER)),
            Edit::Cancel
        );
    }

    #[test]
    fn a_cut_crosses_the_line_interior_in_either_direction() {
        let (a, b) = ([0., 0.], [5., 5.]);
        assert!(crosses(a, b, [1., 4.], [4., 1.]));
        assert!(crosses(b, a, [1., 4.], [4., 1.]));
        assert!(!crosses(a, b, [1., 1.], [2., 2.]));
        assert!(!crosses(a, b, [1., 7.], [3., 6.]));
    }
}
