use crate::host::Host;
use crate::stage::Stage;
use crate::stage::input::Hit;
use lince_scene::TileMode;
use lince_wire::screen::command;

pub(crate) fn towards(rects: &[[f64; 4]], from: usize, dir: [i32; 2]) -> Option<usize> {
    let mid = |r: &[f64; 4]| [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5];
    let at = mid(rects.get(from)?);
    let (dx, dy) = (f64::from(dir[0]), f64::from(dir[1]));
    rects
        .iter()
        .enumerate()
        .filter(|(k, _)| *k != from)
        .filter_map(|(k, r)| {
            let m = mid(r);
            let (vx, vy) = (m[0] - at[0], m[1] - at[1]);
            let (along, across) = (vx * dx + vy * dy, (vx * dy - vy * dx).abs());
            (along > 0.5 && along >= across).then_some((k, along + 2.0 * across))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
        .map(|(k, _)| k)
}

fn direction(cmd: u32) -> [i32; 2] {
    match (cmd - command::FOCUS_MONITOR_LEFT) & 3 {
        0 => [-1, 0],
        1 => [1, 0],
        2 => [0, -1],
        _ => [0, 1],
    }
}

impl<H: Host> Stage<H> {
    pub(crate) fn output_rects(&self) -> impl Iterator<Item = [f64; 4]> + '_ {
        let mut x = 0.0;
        self.outputs.iter().enumerate().map(move |(o, output)| {
            let d = &output.desc;
            let s = f64::from(d.scale.max(1e-3));
            let (w, h) = (f64::from(d.width) / s, f64::from(d.height) / s);
            let origin = self.host.output_origin(o).unwrap_or([x, 0.0]);
            x = x.max(origin[0] + w);
            [origin[0], origin[1], w, h]
        })
    }

    pub(crate) fn monitor_command(&mut self, cmd: u32) -> bool {
        if !(command::FOCUS_MONITOR_LEFT..=command::WORKSPACE_MONITOR_DOWN).contains(&cmd) {
            return false;
        }
        let dir = direction(cmd);
        let from = self.active_output();
        let rects: Vec<_> = self.output_rects().collect();
        let shown: Vec<usize> = (0..rects.len())
            .filter(|&o| self.available_canvas(o))
            .collect();
        let picked: Vec<[f64; 4]> = shown.iter().map(|&o| rects[o]).collect();
        let to = shown
            .iter()
            .position(|&o| o == from)
            .and_then(|k| towards(&picked, k, dir))
            .map(|k| shown[k]);
        let (Some(to), Some(here)) = (to, self.canvas_view(from)) else {
            return true;
        };
        let Some(there) = self.canvas_view(to) else {
            return true;
        };
        let (ws_here, ws_there) = (
            self.shell.views[here as usize].workspace,
            self.shell.views[there as usize].workspace,
        );
        match (cmd - command::FOCUS_MONITOR_LEFT) >> 2 {
            0 => {
                self.pointer_to_output(to);
                if self.workspace_mode(ws_there) == crate::input::gesture::Mode::Edit {
                    self.release_workspace_focus();
                    return true;
                }
                if self.key_owner().is_none()
                    && let Some(Hit::Window { row, .. } | Hit::Item { row, .. }) =
                        self.hit_displayed(to, self.seat.pos)
                    && self
                        .switch_entry(row)
                        .is_some_and(|e| e.workspace == ws_there)
                    && !self.shell.placements.hidden(row)
                    && let Some(target) = self.target_of(row)
                {
                    self.set_focus(target, false);
                } else {
                    self.focus_remembered();
                }
            }
            1 | 2 => {
                let mut rows = self.move_targets();
                if cmd >= command::COLUMN_MONITOR_LEFT
                    && let [row] = *rows
                    && let Some(s) = self
                        .shell
                        .tiling
                        .strips
                        .get(&ws_here)
                        .filter(|s| s.mode == TileMode::Columns)
                    && let Some((c, _)) = s.find(row)
                {
                    rows = s.columns[c]
                        .tiles
                        .iter()
                        .flat_map(|t| t.members.iter().copied())
                        .collect();
                }
                if self.ask_workspace_move(cmd, ws_there, &rows) {
                    self.pointer_to_output(to);
                }
            }
            _ => {
                if ws_here != ws_there {
                    self.restore_view_workspace(there, ws_here);
                    self.restore_view_workspace(here, ws_there);
                    self.pointer_to_output(to);
                }
            }
        }
        true
    }

    fn pointer_to_output(&mut self, o: usize) {
        self.activate_output(o);
        let d = &self.outputs[o].desc;
        let mid = [f64::from(d.width) * 0.5, f64::from(d.height) * 0.5];
        self.shell.focus.warp = None;
        if self.host.warp_pointer(o, mid) {
            self.pointer(
                o,
                mid,
                crate::stage::PointerCtl::Motion,
                crate::time::now_ns(),
            );
            self.flush_motion();
        } else {
            self.seat.output = o;
            self.seat.pos = mid;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    fn answer_configures<H: Host>(s: &mut Stage<H>) {
        for input in std::mem::take(&mut s.seat.program) {
            if let crate::stage::ProgramEv::Configure { serial, size, .. } = input.ev {
                s.set_window_tree(input.window, size, &[]);
                s.window_configured(input.window, serial);
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_maximised_window_carries_only_its_free_geometry_to_the_other_strip() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::input::route::Target;
        use crate::shell::placements::Pose;
        use lince_wire::screen::command::{TOGGLE_MAXIMISED as F, TOGGLE_TILING as T};

        let mut cfg = NullStageConfig::default();
        let mut external = cfg.outputs[0].clone();
        external.name = "External".into();
        external.width = 1920;
        external.height = 1080;
        cfg.outputs.push(external);
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(cfg, ends, |s| {
            let (a, b) = (s.add_workspace(), s.add_workspace());
            s.add_view(0, a);
            s.add_view(1, b);
            s.set_usable(1, Some([0., 36., 1920., 1044.]));
            let app = s
                .map_window(a, Pose::flat(52., -16.), [260., 180.], &[])
                .unwrap();
            let row = s.window_row(app).unwrap();
            s.set_focus(Target::Program(app), false);
            s.tiling_command(F);
            answer_configures(s);
            assert!(s.monitor_command(command::ITEM_MONITOR_RIGHT));
            let moves = s.take_workspace_moves();
            s.carry_out_workspace_move(&moves[0]);
            for (cmd, size) in [
                (None, [1920., 1044.]),
                (Some(T), [1920., 1044.]),
                (Some(F), [960., 1044.]),
                (Some(T), [260., 180.]),
            ] {
                if let Some(cmd) = cmd {
                    s.tiling_command(cmd);
                }
                s.tiling_tick();
                answer_configures(s);
                assert_eq!(s.wanted_size(row), size);
                assert_eq!(s.keyboard_target(), Target::Program(app));
                assert_eq!(s.active_workspace(), Some(b));
                assert_eq!(
                    s.window_placement(app),
                    Some((b, [52., -16.], [260., 180.]))
                );
                let old = &s.shell.tiling.strips[&a];
                assert!(old.find(row).is_none() && !old.authored.contains_key(&row));
            }
            assert_eq!(s.wanted_box(row), ([52., -16.], [260., 180.]));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn monitor_shortcuts_move_a_native_group_both_ways_while_its_text_field_keeps_typing() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::input::route::Target;
        use crate::shell::placements::{Authority, Pose};
        use lince_wire::{ImeState, Mods, UiEvent};

        let mut cfg = NullStageConfig::default();
        let mut other = cfg.outputs[0].clone();
        other.name = "External".into();
        cfg.outputs.push(other);
        let (ends, mut content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, field) = spawn_null(cfg, ends, |s| {
            let (a, b) = (s.add_workspace(), s.add_workspace());
            s.add_view(0, a);
            s.add_view(1, b);
            let mut add = || {
                s.add_item(
                    a,
                    Pose::flat(0., 0.),
                    [100., 80., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap()
            };
            let (area, field) = (add(), add());
            let rows = [area, field].map(|i| s.item_row(i).unwrap());
            s.group_rows(&rows, None);
            s.set_focus(Target::Native(field), false);
            s.seat.ime = Some(ImeState {
                item: field,
                node: 0,
                caret: [0., 0., 1., 16.],
                surrounding: Some(("".into(), 0, 0)),
                multiline: false,
                secret: false,
            });
            s.seat.keyboard.set_names("br", "", "").unwrap();
            let shift = Mods(Mods::SUPER | Mods::SHIFT);
            s.set_binding(shift, 0x4f, Some(command::ITEM_MONITOR_RIGHT));
            s.set_binding(shift, 0x59, Some(command::ITEM_MONITOR_LEFT));
            s.set_global_commands(&[command::ITEM_MONITOR_LEFT, command::ITEM_MONITOR_RIGHT]);
            assert!(!s.bound_key(0x63, true, Mods(Mods::SUPER)));
            assert!(!s.bound_key(0x7a, true, Mods(Mods::CTRL)));
            assert!(!s.bound_key(0x5a, true, Mods(Mods::CTRL | Mods::SHIFT)));
            for (key, to, letter) in [(24, b, 16), (21, a, 19)] {
                for code in [125, 42, key] {
                    s.raw_key(code, true, crate::time::now_ns());
                }
                for code in [key, 42, 125] {
                    s.raw_key(code, false, crate::time::now_ns());
                }
                let moves = s.take_workspace_moves();
                assert_eq!(moves.len(), 1);
                assert_eq!(moves[0].to, to);
                s.carry_out_workspace_move(&moves[0]);
                assert!(rows.iter().all(|&r| s.row_workspace(r) == to));
                assert_eq!(s.active_workspace(), Some(to));
                assert_eq!(s.keyboard_target(), Target::Native(field));
                assert_eq!(s.seat.ime.as_ref().unwrap().item, field);
                s.raw_key(letter, true, crate::time::now_ns());
                s.raw_key(letter, false, crate::time::now_ns());
            }
            for modifier in [29, 42] {
                s.raw_key(modifier, true, crate::time::now_ns());
                s.raw_key(21, true, crate::time::now_ns());
                s.raw_key(21, false, crate::time::now_ns());
                s.raw_key(modifier, false, crate::time::now_ns());
            }
            field
        })
        .unwrap();
        stage.stop().unwrap();
        let mut typed = Vec::new();
        while let Some(event) = content.ui_rx.recv() {
            if let UiEvent::Key {
                item,
                code,
                pressed,
                mods,
                ..
            } = event
                && matches!(code, 16 | 19 | 21 | 24)
            {
                assert_eq!(item, field);
                assert!(!mods.has(Mods::SUPER));
                if pressed {
                    typed.push((code, mods.0));
                }
            }
        }
        assert_eq!(
            typed,
            [(16, 0), (19, 0), (21, Mods::CTRL), (21, Mods::SHIFT)]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn moving_a_window_keeps_maximise_and_tiling_on_its_destination() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::input::route::Target;
        use crate::shell::placements::Pose;
        use crate::stage::PointerCtl;
        use lince_scene::PlacementFlags;
        use lince_wire::Mods;

        let mut cfg = NullStageConfig::default();
        let mut external = cfg.outputs[0].clone();
        external.name = "External".into();
        external.width = 1920;
        external.height = 1080;
        cfg.outputs.push(external);
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(cfg, ends, |s| {
            let (a, b) = (s.add_workspace(), s.add_workspace());
            let left = s.add_view(0, a);
            s.add_view(1, b);
            let other = s
                .map_window(a, Pose::flat(-140., 0.), [200.; 2], &[])
                .unwrap();
            let app = s
                .map_window(a, Pose::flat(140., 0.), [200.; 2], &[])
                .unwrap();
            let row = s.window_row(app).unwrap();
            let second = s.window_row(other).unwrap();
            s.set_selected(&[second]);
            s.set_focus(Target::Program(app), false);
            s.seat.keyboard.set_names("br", "", "").unwrap();
            let shift = Mods(Mods::SUPER | Mods::SHIFT);
            let mods = Mods(Mods::SUPER);
            s.set_binding(shift, 0x4f, Some(command::ITEM_MONITOR_RIGHT));
            s.set_binding(shift, 0x59, Some(command::ITEM_MONITOR_LEFT));
            s.set_binding(mods, 0x66, Some(command::TOGGLE_MAXIMISED));
            s.set_binding(mods, 0x74, Some(command::TOGGLE_TILING));
            s.raw_key(125, true, crate::time::now_ns());
            s.raw_key(20, true, crate::time::now_ns());
            s.raw_key(20, false, crate::time::now_ns());
            answer_configures(s);
            assert!(s.tiled_member(row));
            for (key, output, from, to) in [(24, 1, a, b), (21, 0, b, a)] {
                let tiled = s.workspace_tiled(to);
                for (code, down) in [(42, true), (key, true), (key, false), (42, false)] {
                    s.raw_key(code, down, crate::time::now_ns());
                }
                let moves = s.take_workspace_moves();
                assert_eq!(moves.len(), 1);
                assert_eq!(moves[0].to, to);
                s.carry_out_workspace_move(&moves[0]);
                assert!(s.shell.tiling.strips[&from].find(row).is_none());
                assert_eq!(s.keyboard_target(), Target::Program(app));
                assert_eq!(s.output_for_row(row, None), Some(output));
                assert_eq!(s.output_for_row(second, None), Some(0));
                let before = s.shell.tiling.bits(row);
                s.raw_key(33, true, crate::time::now_ns());
                s.raw_key(33, false, crate::time::now_ns());
                s.tiling_tick();
                answer_configures(s);
                assert_eq!(s.shell.tiling.bits(row), before ^ PlacementFlags::MAXIMISED);
                assert_eq!(s.active_workspace(), Some(to));
                s.raw_key(20, true, crate::time::now_ns());
                s.raw_key(20, false, crate::time::now_ns());
                assert_eq!(s.workspace_tiled(to), !tiled);
                assert!(s.workspace_tiled(from));
                answer_configures(s);
                if from == a {
                    let now = crate::time::now_ns();
                    for time in [now, now + 2_000_000_000] {
                        if let Some(centre) = s.slide_centre(left, time) {
                            s.set_camera(left, centre, s.view_camera(left).unwrap().1);
                        }
                    }
                    let [x, y, _] = s.shell.placements.resolved[second as usize].pos;
                    let [x, y] = s.world_to_device(left, [x, y]);
                    assert!((0.0..800.0).contains(&x) && (0.0..480.0).contains(&y));
                }
                let p = [80., 80.];
                s.pointer(1 - output, p, PointerCtl::Motion, 1);
                s.pointer(1 - output, p, PointerCtl::Wheel { steps: [0., 1.] }, 2);
                assert_eq!(s.active_workspace(), Some(to));
                assert_eq!(s.row_workspace(row), to);
                assert_eq!(s.keyboard_target(), Target::Program(app));
                assert!(!s.shell.placements.hidden(row));
                let view = s.view_of_row(output, row).unwrap();
                let [x, y, _] = s.shell.placements.resolved[row as usize].pos;
                let [x, y] = s.world_to_device(view, [x, y]);
                let d = &s.outputs[output].desc;
                assert!(
                    (0.0..f64::from(d.width)).contains(&x)
                        && (0.0..f64::from(d.height)).contains(&y)
                );
                s.raw_key(125, false, crate::time::now_ns());
                let start = s.seat.program.len();
                for pressed in [true, false] {
                    s.raw_key(30, pressed, crate::time::now_ns());
                }
                assert!(s.seat.program[start..].iter().any(|e| e.window == app
                    && matches!(
                        e.ev,
                        crate::stage::ProgramEv::Key {
                            code: 30,
                            pressed: true,
                            ..
                        }
                    )));
                if output == 1 {
                    s.raw_key(125, true, crate::time::now_ns());
                }
            }
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn changing_monitors_focuses_whats_under_the_pointer_before_recent_items() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::input::route::Target;
        use crate::shell::placements::{Authority, Pose};
        use crate::shell::view::{Lod, VisRow};
        use crate::stage::PointerCtl;
        use lince_wire::{Mods, button};

        let mut cfg = NullStageConfig::default();
        let mut other = cfg.outputs[0].clone();
        other.name = "External".into();
        other.width = 1920;
        other.height = 1080;
        cfg.outputs.push(other);
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(cfg, ends, |s| {
            let (a, b) = (s.add_workspace(), s.add_workspace());
            let (left, right) = (s.add_view(0, a), s.add_view(1, b));
            let centre = Pose::flat(0., 0.);
            let app = s.map_window(b, centre, [100.; 2], &[]).unwrap();
            let side = s
                .map_window(b, Pose::flat(240., 0.), [100.; 2], &[])
                .unwrap();
            let native = s
                .add_item(a, centre, [50., 50., 0.], 0, Authority::Authored)
                .unwrap();
            let live = |row| VisRow {
                row,
                lod: Lod::Live,
                occluded: false,
            };
            s.shell.views[left as usize].visible = vec![live(s.item_row(native).unwrap())];
            s.shell.views[right as usize].visible = vec![
                live(s.window_row(app).unwrap()),
                live(s.window_row(side).unwrap()),
            ];
            let mods = Mods(Mods::SUPER);
            s.set_binding(mods, 0x6f, Some(command::FOCUS_MONITOR_RIGHT));
            s.set_binding(mods, 0x79, Some(command::FOCUS_MONITOR_LEFT));
            s.set_focus(Target::Program(side), false);
            assert_eq!(s.active_output(), 1);
            let button = button::LEFT;
            s.pointer(0, [60., 70.], PointerCtl::Press { button }, 1);
            s.pointer(0, [60., 70.], PointerCtl::Release { button }, 2);
            s.focus_opened_window(side, Some(true));
            assert_eq!(s.keyboard_target(), Target::Program(side));
            s.key_event(0xffeb, 125, true, false, mods, None, 3);
            s.key_event(0xffeb, 125, false, false, Mods(0), None, 4);
            assert_eq!(s.active_output(), 0);
            s.key_event(0x61, 30, true, false, Mods(0), Some("a".into()), 5);
            s.key_event(0x61, 30, false, false, Mods(0), None, 6);
            assert_eq!(s.active_output(), 1);
            s.pointer(0, [60., 70.], PointerCtl::Press { button }, 7);
            s.pointer(0, [60., 70.], PointerCtl::Release { button }, 8);
            s.set_focus(Target::None, false);
            s.pointer(1, [60., 70.], PointerCtl::Motion, 9);
            s.flush_motion();
            assert_eq!(s.pointer_output(), 1);
            assert!(s.bound_key(0x6f, true, mods));
            assert_eq!(s.active_workspace(), Some(b));
            assert_eq!(s.seat.pos, [960., 540.]);
            assert_eq!(s.keyboard_target(), Target::Program(app));
            s.pointer(0, [400., 240.], PointerCtl::Motion, 10);
            s.flush_motion();
            s.pointer(0, [400., 240.], PointerCtl::Wheel { steps: [0., 1.] }, 11);
            assert_eq!(s.pointer_output(), 0);
            assert_eq!(s.active_output(), 1);
            assert!(s.bound_key(0x79, true, mods));
            assert_eq!(s.active_workspace(), Some(a));
            assert_eq!(s.keyboard_target(), Target::Native(native));
            s.set_edit_mode(true);
            assert!(s.monitor_command(command::FOCUS_MONITOR_RIGHT));
            assert_eq!(s.active_workspace(), Some(b));
            assert_eq!(s.keyboard_target(), Target::Program(app));
            assert!(s.monitor_command(command::FOCUS_MONITOR_LEFT));
            assert_eq!(s.active_workspace(), Some(a));
            assert_eq!(s.keyboard_target(), Target::None);
            s.set_edit_mode(false);
            s.shell.views[right as usize].visible.clear();
            assert!(s.monitor_command(command::FOCUS_MONITOR_RIGHT));
            assert_eq!(s.keyboard_target(), Target::Program(app));
            assert_eq!(s.active_output(), 1);
            s.host_mut().simulate_display_controls();
            s.host_mut()
                .change_output(1, crate::host::OutputChange::Enabled(false))
                .unwrap();
            s.host_output_changed(1);
            assert_eq!(s.active_output(), 0);
            assert_eq!(s.active_workspace(), Some(a));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn monitor_shortcuts_send_the_next_key_to_maximised_and_fullscreen_apps() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::input::route::Target;
        use crate::shell::placements::Pose;
        use crate::shell::view::{Lod, VisRow};
        use crate::stage::ProgramEv;
        use lince_wire::Mods;
        use lince_wire::screen::{CoverRect, layer};

        let mut cfg = NullStageConfig::default();
        let mut external = cfg.outputs[0].clone();
        external.name = "External".into();
        cfg.outputs.push(external);
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(cfg, ends, |s| {
            let (a, b) = (s.add_workspace(), s.add_workspace());
            s.add_view(0, a);
            s.add_view(1, b);
            let left = s.map_window(a, Pose::flat(0., 0.), [200.; 2], &[]).unwrap();
            let right = s.map_window(b, Pose::flat(0., 0.), [200.; 2], &[]).unwrap();
            assert!(s.program_maximise(left, true));
            s.fill_row_on(
                s.window_row(right).unwrap(),
                Some(CoverRect::Output),
                Some(1),
            );
            answer_configures(s);
            s.seat.held.clear();
            for (output, id) in [(0, left), (1, right)] {
                let row = s.window_row(id).unwrap();
                let view = s.view_of_row(output, row).unwrap() as usize;
                assert!(s.shell.views[view].is_overlay());
                s.shell.views[view].visible = vec![VisRow {
                    row,
                    lod: Lod::Live,
                    occluded: false,
                }];
                let d = &s.outputs[output].desc;
                let mid = [f64::from(d.width) * 0.5, f64::from(d.height) * 0.5];
                assert!(matches!(
                    s.hit_displayed(output, mid),
                    Some(Hit::Window { window, .. }) if window == id
                ));
            }
            s.seat.keyboard.set_names("us", "", "").unwrap();
            let mods = Mods(Mods::SUPER);
            s.set_binding(mods, 0x6f, Some(command::FOCUS_MONITOR_RIGHT));
            s.set_binding(mods, 0x79, Some(command::FOCUS_MONITOR_LEFT));
            s.set_focus(Target::Program(left), false);
            for (from, to, workspace, direction, key) in
                [(left, right, b, 24, 57), (right, left, a, 21, 32)]
            {
                s.seat.program.clear();
                for (code, pressed) in [
                    (125, true),
                    (direction, true),
                    (direction, false),
                    (125, false),
                    (key, true),
                    (key, false),
                ] {
                    s.raw_key(code, pressed, crate::time::now_ns());
                }
                assert_eq!(s.active_workspace(), Some(workspace));
                assert_eq!(s.keyboard_target(), Target::Program(to));
                let events: Vec<_> = s
                    .seat
                    .program
                    .iter()
                    .filter_map(|i| match i.ev {
                        ProgramEv::Focus { gained, .. } => Some((i.window, "focus", gained)),
                        ProgramEv::Key {
                            code,
                            pressed,
                            mods: Mods(0),
                            ..
                        } if code == key => Some((i.window, "key", pressed)),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    events,
                    [
                        (from, "focus", false),
                        (to, "focus", true),
                        (to, "key", true),
                        (to, "key", false)
                    ]
                );
            }
            let overlay = s.panel_workspace(1).unwrap();
            let panel = s
                .map_window(overlay, Pose::flat(0., 0.), [40.; 2], &[])
                .unwrap();
            s.place_panel(panel, overlay, [20., 20.], layer::PANEL, true);
            s.set_focus(Target::Program(panel), false);
            s.activate_output(1);
            s.focus_remembered();
            assert_eq!(s.keyboard_target(), Target::Program(right));
            s.focus_toggle();
            s.focus_toggle();
            assert_eq!(s.keyboard_target(), Target::Program(right));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn the_monitor_on_a_side_is_the_nearest_one_that_way() {
        let rects = [
            [0.0, 0.0, 1920.0, 1080.0],
            [1920.0, 0.0, 2560.0, 1440.0],
            [0.0, -1080.0, 1920.0, 1080.0],
        ];
        assert_eq!(towards(&rects, 0, [1, 0]), Some(1));
        assert_eq!(
            towards(&rects, 1, [-1, 0]),
            Some(0),
            "the one level with it, not the one above"
        );
        assert_eq!(towards(&rects, 0, [0, -1]), Some(2));
        assert_eq!(towards(&rects, 2, [0, 1]), Some(0));
        assert_eq!(towards(&rects, 0, [-1, 0]), None, "nothing on the left");
        assert_eq!(towards(&rects, 0, [0, 1]), None);
        assert_eq!(towards(&rects, 5, [1, 0]), None, "no such output");
        assert_eq!(direction(command::FOCUS_MONITOR_LEFT), [-1, 0]);
        assert_eq!(direction(command::ITEM_MONITOR_RIGHT), [1, 0]);
        assert_eq!(direction(command::COLUMN_MONITOR_UP), [0, -1]);
        assert_eq!(direction(command::WORKSPACE_MONITOR_DOWN), [0, 1]);
    }
}
