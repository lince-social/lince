use super::*;
use lince_scene::{PlacementValue, SceneOp, ZAt};
use lince_wire::screen::command;

pub(crate) fn pin_where_shown(
    top_left: [f32; 2],
    size: [f32; 2],
    scale: f32,
    area: [f32; 4],
) -> ScreenPin {
    let anchor = |k: usize| {
        let room = area[2 + k] - size[k];
        if room > 0.5 {
            ((top_left[k] - area[k]) / room).clamp(0.0, 1.0)
        } else {
            0.5
        }
    };
    let natural = [size[0] / scale.max(1e-6), size[1] / scale.max(1e-6)];
    ScreenPin {
        anchor: [anchor(0), anchor(1)],
        offset: [0.0, 0.0],
        scale,
    }
    .moved_to(top_left, natural, area)
}

pub(crate) fn restacked<T: Copy>(rows: &[T], chosen: &[bool], up: bool, all: bool) -> Vec<T> {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    if all {
        let (mut picked, mut rest): (Vec<usize>, Vec<usize>) =
            order.iter().partition(|&&i| chosen[i]);
        order = if up {
            rest.append(&mut picked);
            rest
        } else {
            picked.append(&mut rest);
            picked
        };
    } else if up {
        for k in (0..order.len().saturating_sub(1)).rev() {
            if chosen[order[k]] && !chosen[order[k + 1]] {
                order.swap(k, k + 1);
            }
        }
    } else {
        for k in 1..order.len() {
            if chosen[order[k]] && !chosen[order[k - 1]] {
                order.swap(k, k - 1);
            }
        }
    }
    order.into_iter().map(|i| rows[i]).collect()
}

impl Screen {
    pub(crate) fn order_layers(&self, shell: &mut crate::shell::Shell, ws: u8) {
        if self.layers.is_empty() {
            return;
        }
        let Some(workspace) = shell.workspaces.get_mut(ws as usize) else {
            return;
        };
        let layer = |row: &Row| self.layer_of(*row);
        if workspace.z_list.iter().map(layer).is_sorted() {
            return;
        }
        workspace.z_list.sort_by_key(layer);
        for (rank, &row) in workspace.z_list.iter().enumerate() {
            shell.placements.z_rank[row as usize] = rank as u32;
        }
        workspace.proxies.dirty = true;
        shell.mark_placements_changed(ws);
    }
}

impl<H: Host> Stage<H> {
    fn chosen_rows(&self) -> Vec<Row> {
        let rows = self.with_groups(self.seat.selection.rows());
        if !rows.is_empty() {
            return rows;
        }
        self.acted_row().into_iter().collect()
    }

    pub(crate) fn stacking_command(&mut self, cmd: u32) -> bool {
        if !(command::PIN_TOGGLE..=command::SEND_TO_BACK).contains(&cmd) {
            return false;
        }
        let rows: Vec<_> = self
            .chosen_rows()
            .into_iter()
            .filter(|&row| {
                !self.workspace_control_locked(row)
                    && (cmd != command::PIN_TOGGLE || !self.workspace_control(row))
            })
            .collect();
        if rows.is_empty() {
            self.send_ui(UiEvent::CommandRefused {
                command: cmd,
                reason: "Select an item first.".into(),
            });
            return true;
        }
        match cmd {
            command::PIN_TOGGLE => self.toggle_pins(cmd, &rows),
            command::BRING_TO_FRONT => self.restack_rows(&rows, true, true),
            command::BRING_FORWARD => self.restack_rows(&rows, true, false),
            command::SEND_BACKWARD => self.restack_rows(&rows, false, false),
            _ => self.restack_rows(&rows, false, true),
        }
        true
    }

    fn pin_refusal(&self, row: Row) -> Option<&'static str> {
        if self.is_graph_card(row) || self.is_anchored_card(row) {
            return Some(
                "A card of a graph stays with its owner: it cannot be pinned to the screen.",
            );
        }
        if self.screen.fills.contains_key(&row)
            || self.shell.tiling.bits(row)
                & (lince_scene::PlacementFlags::FULLSCREEN | lince_scene::PlacementFlags::MAXIMISED)
                != 0
        {
            return Some("Leave fullscreen or maximised before pinning to the screen.");
        }
        if self.shell.placements.flags[row as usize] & pl_flags::ANCHORED != 0 {
            return Some("An element that follows a window keeps its place beside it.");
        }
        None
    }

    fn shown_box(&self, row: Row) -> Option<([f32; 2], [f32; 2], f32)> {
        let ws = self.shell.placements.workspace[row as usize];
        let o = self.output_of_workspace(ws)?;
        let view = self.outputs[o].views.iter().rev().copied().find(|&v| {
            self.shell.views[v as usize].workspace == ws && !self.shell.views[v as usize].preview
        })?;
        let v = &self.shell.views[view as usize];
        let out_scale = f64::from(self.outputs[o].desc.scale.max(1e-3));
        let (pose, h) = (
            self.shell.placements.resolved[row as usize],
            self.shell.placements.half_ext[row as usize],
        );
        let k = v.px_per_unit() * f64::from(pose.scale) / out_scale;
        let centre = self.world_to_device(view, [pose.pos[0], pose.pos[1]]);
        let size = [
            (2.0 * f64::from(h[0]) * k) as f32,
            (2.0 * f64::from(h[1]) * k) as f32,
        ];
        let top_left = [
            (centre[0] / out_scale) as f32 - size[0] * 0.5,
            (centre[1] / out_scale) as f32 - size[1] * 0.5,
        ];
        Some((top_left, size, k as f32))
    }

    fn toggle_pins(&mut self, cmd: u32, rows: &[Row]) {
        let pinned =
            |s: &Self, r: Row| s.is_screen_workspace(s.shell.placements.workspace[r as usize]);
        let mut ops = Vec::new();
        if rows.iter().all(|&r| pinned(self, r)) {
            for &row in rows {
                if self
                    .screen_canvas(self.shell.placements.workspace[row as usize])
                    .is_none()
                    || self.shell.placements.flags[row as usize] & pl_flags::ANCHORED != 0
                {
                    continue;
                }
                self.pin_row(row, None);
                if let Some(pid) = self.saved.pid(row) {
                    let p = self.shell.placements.resolved[row as usize].pos;
                    ops.push(SceneOp::SetPlacement {
                        pid,
                        value: PlacementValue::Pin(None),
                    });
                    ops.push(SceneOp::SetPlacement {
                        pid,
                        value: PlacementValue::Pos(lince_scene::WorldPos::from_units([
                            p[0], p[1], p[2],
                        ])),
                    });
                }
            }
            self.save_action(ops);
            return;
        }
        if let Some(reason) = rows
            .iter()
            .filter(|&&r| !pinned(self, r))
            .find_map(|&r| self.pin_refusal(r))
        {
            self.send_ui(UiEvent::CommandRefused {
                command: cmd,
                reason: reason.into(),
            });
            return;
        }
        for &row in rows {
            if pinned(self, row) {
                continue;
            }
            let Some((top_left, size, scale)) = self.shown_box(row) else {
                continue;
            };
            let screen = self.screen_for(row);
            let canvas = self.shell.placements.workspace[row as usize];
            let Some(area) = self
                .output_of_workspace(canvas)
                .and_then(|o| self.screen_rect(o, CoverRect::Usable))
                .or_else(|| self.screen_area(screen, CoverRect::Usable))
            else {
                continue;
            };
            let pin = pin_where_shown(top_left, size, scale, area);
            if !pin.is_valid() {
                continue;
            }
            self.leave_tiles(row);
            self.pin_row(row, Some(pin));
            if let Some(pid) = self.saved.pid(row) {
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Pin(Some(lince_scene::Pin {
                        anchor: pin.anchor,
                        offset: pin.offset,
                        scale: pin.scale,
                    })),
                });
            }
        }
        self.save_action(ops);
    }

    fn restack_rows(&mut self, rows: &[Row], up: bool, all: bool) {
        let mut spaces: Vec<u8> = rows
            .iter()
            .map(|&r| self.shell.placements.workspace[r as usize])
            .collect();
        spaces.sort_unstable();
        spaces.dedup();
        let mut ops = Vec::new();
        for ws in spaces {
            self.screen.order_layers(&mut self.shell, ws);
            let Some(w) = self.shell.workspaces.get(ws as usize) else {
                continue;
            };
            let before = w.z_list.clone();
            let mut after: Vec<Row> = Vec::with_capacity(before.len());
            let mut k = 0;
            while k < before.len() {
                let layer = self.row_layer(before[k]);
                let end = before[k..]
                    .iter()
                    .position(|&r| self.row_layer(r) != layer)
                    .map_or(before.len(), |n| k + n);
                let span = &before[k..end];
                let chosen: Vec<bool> = span.iter().map(|r| rows.contains(r)).collect();
                after.extend(restacked(span, &chosen, up, all));
                k = end;
            }
            if after == before {
                continue;
            }
            for (at, &row) in after.iter().enumerate() {
                if self.shell.placements.z_rank[row as usize] as usize != at {
                    self.shell.place_in_stack(row, at);
                }
            }
            let Some(ws_pid) = self.saved.ws_pid(self.screen_canvas(ws).unwrap_or(ws)) else {
                continue;
            };
            let mut below: Option<lince_scene::Pid> = None;
            for &row in &after {
                let pid = self.saved.pid(row);
                if let Some(pid) = pid.filter(|_| rows.contains(&row)) {
                    ops.push(SceneOp::Stack {
                        pid,
                        workspace: ws_pid,
                        at: below.map_or(ZAt::Bottom, ZAt::Above),
                    });
                }
                below = pid.or(below);
            }
            for &row in rows {
                if self.shell.placements.workspace[row as usize] != ws {
                    continue;
                }
                let h = self.shell.placements.half_ext[row as usize];
                self.damage_row(
                    row,
                    &crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]),
                );
            }
        }
        self.save_action(ops);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_made_where_a_box_shows_keeps_its_fraction_of_the_free_room() {
        let area = [0.0, 40.0, 1000.0, 600.0];
        let pin = pin_where_shown([200.0, 540.0], [200.0, 100.0], 2.0, area);
        assert_eq!(pin.anchor, [0.25, 1.0]);
        assert!(
            pin.offset[0].abs() < 1e-3 && pin.offset[1].abs() < 1e-3,
            "inside the area: no offset"
        );
        assert_eq!(pin.scale, 2.0);
        let b = pin.place([100.0, 50.0], area);
        assert!(
            (b[0] - 200.0).abs() < 1e-3
                && (b[1] - 540.0).abs() < 1e-3
                && b[2] == 200.0
                && b[3] == 100.0,
            "placed where it showed: {b:?}"
        );
        let wide = [0.0, 40.0, 1800.0, 900.0];
        let b = pin.place([100.0, 50.0], wide);
        assert!((b[0] - 400.0).abs() < 1e-3 && (b[1] - 840.0).abs() < 1e-3);
        let out = pin_where_shown([-50.0, 40.0], [200.0, 100.0], 1.0, area);
        assert_eq!(out.anchor, [0.0, 0.0]);
        assert!((out.offset[0] + 50.0).abs() < 1e-3);
        assert!(out.is_valid());
    }

    #[test]
    fn a_tooltip_created_before_two_windows_stays_above_their_replayed_stack() {
        let mut shell = crate::shell::Shell::default();
        let ws = shell.add_workspace();
        let [base, tip, front, back] = std::array::from_fn(|i| {
            shell
                .add_placement(
                    ws,
                    Pose::flat(i as f64, 0.0),
                    [1.0, 1.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .unwrap()
        });
        let mut screen = Screen::default();
        screen.layers.insert(tip, layer::TOOLTIP);
        screen.order_layers(&mut shell, ws);
        assert_eq!(
            shell.workspaces[ws as usize].z_list,
            [base, front, back, tip]
        );
        shell.place_in_stack(front, 2);
        screen.order_layers(&mut shell, ws);
        let stack = &shell.workspaces[ws as usize].z_list;
        assert_eq!(stack, &[base, back, front, tip]);
        for (rank, &row) in stack.iter().enumerate() {
            assert_eq!(shell.placements.z_rank[row as usize], rank as u32);
        }
    }

    #[test]
    fn the_chosen_rows_are_raised_and_lowered_keeping_their_order() {
        let rows = ['a', 'b', 'c', 'd', 'e'];
        let pick = |s: &str| rows.iter().map(|r| s.contains(*r)).collect::<Vec<bool>>();
        let text = |v: Vec<char>| v.into_iter().collect::<String>();
        assert_eq!(
            text(restacked(&rows, &pick("b"), true, true)),
            "acdeb",
            "to the front"
        );
        assert_eq!(text(restacked(&rows, &pick("bd"), true, true)), "acebd");
        assert_eq!(
            text(restacked(&rows, &pick("bd"), false, true)),
            "bdace",
            "to the back"
        );
        assert_eq!(
            text(restacked(&rows, &pick("b"), true, false)),
            "acbde",
            "one place up"
        );
        assert_eq!(
            text(restacked(&rows, &pick("bc"), true, false)),
            "adbce",
            "two neighbours rise together"
        );
        assert_eq!(
            text(restacked(&rows, &pick("e"), true, false)),
            "abcde",
            "the top one stays"
        );
        assert_eq!(
            text(restacked(&rows, &pick("bd"), false, false)),
            "badce",
            "one place down each"
        );
        assert_eq!(
            text(restacked(&rows, &pick("ab"), false, false)),
            "abcde",
            "the bottom ones stay"
        );
    }
}
