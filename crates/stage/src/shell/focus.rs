use crate::host::Host;
use crate::input::gesture::Mode;
use crate::input::route::Target;
use crate::shell::placements::Row;
use crate::stage::Stage;
use lince_scene::PlacementFlags;
use lince_wire::UiEvent;
use lince_wire::input::FocusPolicy;
use lince_wire::screen::command;

#[derive(Debug, Default)]
pub(crate) struct FocusRules {
    pub policy: FocusPolicy,
    pub over: Option<Row>,
    pub warp: Option<Row>,
    pub follow_transfer: Option<(Row, u8)>,
    active: Option<(usize, u8)>,
}

pub(crate) fn warp_point(pointer: [f64; 2], rect: [f64; 4]) -> Option<[f64; 2]> {
    let inside = pointer[0] >= rect[0]
        && pointer[0] <= rect[0] + rect[2]
        && pointer[1] >= rect[1]
        && pointer[1] <= rect[1] + rect[3];
    (!inside && rect[2] > 0.0 && rect[3] > 0.0)
        .then(|| [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5])
}

impl<H: Host> Stage<H> {
    pub fn active_output(&self) -> usize {
        self.shell.focus.active.map_or(0, |(o, _)| o)
    }

    pub fn active_workspace(&self) -> Option<u8> {
        self.shown_workspace(self.active_output())
    }

    pub(crate) fn available_canvas(&self, o: usize) -> bool {
        self.presentable(o)
            && self.canvas_view(o).is_some()
            && self.output_state(o).is_none_or(|s| s.enabled)
    }

    pub(crate) fn activate_output(&mut self, o: usize) {
        let Some(o) = [o, self.active_output()]
            .into_iter()
            .chain(0..self.outputs.len())
            .find(|&o| self.available_canvas(o))
        else {
            return;
        };
        if let Some(workspace) = self.shown_workspace(o)
            && self.shell.focus.active != Some((o, workspace))
        {
            if self
                .shell
                .focus
                .active
                .is_some_and(|(_, ws)| self.workspace_mode(ws) != self.workspace_mode(workspace))
            {
                self.cancel_record_input();
            }
            self.shell.focus.active = Some((o, workspace));
            self.send_ui(UiEvent::WorkspaceActive {
                output: o as u8,
                workspace,
            });
        }
    }

    pub(crate) fn activate_target(&mut self, target: Target) {
        if let Some(o) = self
            .target_row(target)
            .and_then(|r| self.output_for_row(r, None))
        {
            self.activate_output(o);
        }
    }

    pub fn set_focus_policy(&mut self, policy: FocusPolicy) {
        self.shell.focus.policy = policy;
        if !policy.warp {
            self.shell.focus.warp = None;
        }
    }

    pub fn focus_policy(&self) -> FocusPolicy {
        self.shell.focus.policy
    }

    pub fn focus_opened_window(&mut self, window: lince_wire::WindowId, rule: Option<bool>) {
        let Some(row) = self.window_row(window) else {
            return;
        };
        if !rule.unwrap_or(self.shell.focus.policy.on_open)
            || self.key_owner().is_some()
            || self.shell.recent.session.is_some()
            || !self.row_shown(row)
            || self.shell.placements.hidden(row)
            || self.shell.tiling.bits(row) & PlacementFlags::NON_INTERACTIVE != 0
        {
            return;
        }
        self.tiling_look(self.shell.placements.workspace[row as usize]);
        self.shell.focus.warp = None;
        self.route_focus(Target::Program(window), false);
    }

    pub(crate) fn holds_workspace_focus(&self, target: Target) -> bool {
        match target {
            Target::None => false,
            Target::Native(item) => self
                .item_row(item)
                .is_some_and(|row| !self.workspace_control(row)),
            Target::Program(_) => true,
        }
    }

    pub(crate) fn release_workspace_focus(&mut self) {
        self.shell.focus.warp = None;
        self.set_focus(Target::None, false);
        if let Some(view) = self.canvas_view(self.active_output())
            && let Some(slide) = self.seat.slides.get_mut(view as usize)
        {
            *slide = None;
        }
    }

    pub(crate) fn focus_toggle(&mut self) {
        if self.holds_workspace_focus(self.seat.router.focus()) {
            self.release_workspace_focus();
            return;
        }
        let Some(view) = self.canvas_view(self.active_output()) else {
            return;
        };
        let ws = self.shell.views[view as usize].workspace;
        match self.focus_pick(ws, view) {
            Some(row) => self.focus_by_key(row),
            None => self.send_ui(UiEvent::CommandRefused {
                command: command::FOCUS_TOGGLE,
                reason: "Nothing in this workspace can take the keyboard.".into(),
            }),
        }
    }

    pub(crate) fn focus_by_key(&mut self, row: Row) {
        self.activate_row(row);
        self.focus_warp_to(row);
    }

    pub(crate) fn focus_warp_to(&mut self, row: Row) {
        if self.shell.focus.policy.warp {
            self.shell.focus.warp = Some(row);
        }
    }

    pub(crate) fn stop_following(&mut self, row: Row) {
        for slide in &mut self.seat.slides {
            if slide.is_some_and(|(_, target)| target == row) {
                *slide = None;
            }
        }
    }

    fn focus_pick(&self, ws: u8, view: u32) -> Option<Row> {
        let pl = &self.shell.placements;
        let ok = |r| self.switch_entry(r).is_some_and(|e| e.workspace == ws);
        if let Some(r) = self.seat.selection.rows().iter().copied().find(|&r| ok(r)) {
            return Some(r);
        }
        if let Some(r) = self.shell.recent.order.iter().copied().find(|&r| ok(r)) {
            return Some(r);
        }
        let c = self.shell.views[view as usize].camera.centre;
        let d = |r: Row| {
            let p = pl.resolved[r as usize].pos;
            (p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)
        };
        self.shell
            .workspaces
            .get(ws as usize)?
            .z_list
            .iter()
            .copied()
            .filter(|&r| ok(r) && !pl.hidden(r))
            .min_by(|&a, &b| d(a).total_cmp(&d(b)).then(a.cmp(&b)))
    }

    pub(crate) fn focus_remembered(&mut self) {
        self.shell.focus.warp = None;
        let pl = &self.shell.placements;
        let last = match self.active_workspace() {
            Some(ws) if self.workspace_mode(ws) == Mode::Normal && self.key_owner().is_none() => {
                self.shell.recent.order.iter().copied().find(|&r| {
                    self.switch_entry(r).is_some_and(|e| e.workspace == ws)
                        && !pl.hidden(r)
                        && self.row_shown(r)
                })
            }
            _ => None,
        };
        let to = last.and_then(|r| self.target_of(r)).unwrap_or(Target::None);
        self.route_focus(to, false);
    }

    pub(crate) fn pointer_over(&mut self, row: Option<Row>) {
        let was = std::mem::replace(&mut self.shell.focus.over, row);
        if !self.shell.focus.policy.pointer_follow || row == was {
            return;
        }
        let Some(row) = row else {
            return;
        };
        if self.workspace_mode(self.row_workspace(row)) == Mode::Edit
            || self.key_owner().is_some()
            || self.shell.recent.session.is_some()
            || self.seat.gesture.is_some()
            || self.seat.program_drag
            || self.seat.keyboard.any_held()
            || self.switch_entry(row).is_none()
            || self.shell.placements.hidden(row)
        {
            return;
        }
        let Some(to) = self.target_of(row) else {
            return;
        };
        if self.seat.router.focus() != to {
            self.shell.focus.warp = None;
            self.route_focus(to, false);
        }
    }

    pub(crate) fn pointer_moved_by_user(&mut self) {
        self.shell.focus.warp = None;
    }

    pub(crate) fn focus_tick(&mut self) {
        let Some(row) = self.shell.focus.warp else {
            return;
        };
        let gone = self
            .shell
            .placements
            .flags
            .get(row as usize)
            .is_none_or(|f| f & crate::shell::placements::pl_flags::REMOVED != 0);
        if gone || self.target_of(row) != Some(self.seat.router.focus()) {
            self.shell.focus.warp = None;
            return;
        }
        let ws = self.shell.placements.workspace[row as usize];
        let Some(o) = self.output_of_workspace(ws) else {
            self.shell.focus.warp = None;
            return;
        };
        let Some(view) = self.outputs[o].views.iter().rev().copied().find(|&v| {
            self.shell.views[v as usize].workspace == ws && !self.shell.views[v as usize].preview
        }) else {
            self.shell.focus.warp = None;
            return;
        };
        if self.sliding(view, crate::time::now_ns()) {
            return;
        }
        self.shell.focus.warp = None;
        let (pose, h) = (
            self.shell.placements.resolved[row as usize],
            self.shell.placements.half_ext[row as usize],
        );
        let k = self.shell.views[view as usize].px_per_unit() * f64::from(pose.scale);
        let c = self.world_to_device(view, [pose.pos[0], pose.pos[1]]);
        let (w, hh) = (2.0 * f64::from(h[0]) * k, 2.0 * f64::from(h[1]) * k);
        let pointer = if self.seat.output == o {
            self.seat.pos
        } else {
            [f64::NEG_INFINITY; 2]
        };
        let Some(to) = warp_point(pointer, [c[0] - w * 0.5, c[1] - hh * 0.5, w, hh]) else {
            return;
        };
        let d = &self.outputs[o].desc;
        let to = [
            to[0].clamp(0.0, f64::from(d.width.max(1)) - 1.0),
            to[1].clamp(0.0, f64::from(d.height.max(1)) - 1.0),
        ];
        if self.host.warp_pointer(o, to) {
            self.pointer(
                o,
                to,
                crate::stage::PointerCtl::Motion,
                crate::time::now_ns(),
            );
            self.flush_motion();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn editing_an_unfocused_window_selects_moves_and_resizes_it_until_explicit_focus() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::input::gesture::edges;
        use crate::shell::placements::Pose;
        use crate::shell::view::{Lod, VisRow};
        use crate::stage::input::{Grab, PointerCtl};
        use lince_wire::button::{LEFT, RIGHT};

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let window = s
                .map_window(ws, Pose::flat(0., 0.), [200., 160.], &[])
                .unwrap();
            let row = s.window_row(window).unwrap();
            s.shell.views[view as usize].visible = vec![VisRow {
                row,
                lod: Lod::Live,
                occluded: false,
            }];
            s.focus_opened_window(window, None);
            s.set_edit_mode(true);
            let centre = [400., 240.];
            for button in [LEFT, RIGHT] {
                s.pointer(0, centre, PointerCtl::Press { button }, 1);
                assert!(matches!(s.seat.grab, Grab::Move { .. }));
                assert!(s.seat.selection.contains(row));
                s.pointer(0, centre, PointerCtl::Release { button }, 2);
                assert_eq!(s.keyboard_target(), Target::None);
            }
            let button = LEFT;
            s.pointer(0, [498., 240.], PointerCtl::Press { button }, 3);
            assert!(matches!(
                s.seat.grab,
                Grab::Resize {
                    edges: edges::RIGHT,
                    ..
                }
            ));
            s.pointer(0, [528., 240.], PointerCtl::Motion, 4);
            s.pointer(0, [528., 240.], PointerCtl::Release { button }, 5);
            assert_eq!(s.keyboard_target(), Target::None);
            s.focus_toggle();
            assert_eq!(s.keyboard_target(), Target::Program(window));
            s.pointer(0, centre, PointerCtl::Press { button }, 6);
            assert_eq!(s.seat.grab, Grab::Program { window, button });
            s.pointer(0, centre, PointerCtl::Release { button }, 7);
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn edit_mode_starts_unfocused_and_the_panel_does_not_block_restoring_focus() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::{Authority, Pose};
        use lince_wire::screen::WorkspaceControl;

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            let w = s
                .map_window(ws, Pose::flat(0., 0.), [100., 100.], &[])
                .unwrap();
            let panel = s
                .add_item(
                    ws,
                    Pose::flat(0., 0.),
                    [40., 40., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            s.set_workspace_control(
                panel,
                WorkspaceControl::Panel {
                    width: 420,
                    reserve: 52,
                },
            );
            s.focus_opened_window(w, None);
            assert!(s.window_focused_or_panel(w));
            s.set_edit_mode(true);
            assert_eq!(s.keyboard_target(), Target::None);
            assert!(!s.window_focused_or_panel(w));
            s.set_focus(Target::Native(panel), false);
            assert!(!s.holds_workspace_focus(s.keyboard_target()));
            s.focus_toggle();
            assert_eq!(s.keyboard_target(), Target::Program(w));
            s.set_edit_mode(true);
            assert!(s.window_focused_or_panel(w));
            s.focus_toggle();
            assert_eq!(s.keyboard_target(), Target::None);
            s.set_edit_mode(false);
            let overlay = s.panel_workspace(0).unwrap();
            s.place_panel(w, overlay, [50., 50.], 1, false);
            assert!(s.window_focused_or_panel(w));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn opening_focus_respects_rules_visibility_and_keyboard_ownership() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::Pose;

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let other = s.add_workspace();
            s.add_view(0, ws);
            let mut map = |at| {
                s.map_window(at, Pose::flat(0., 0.), [100., 100.], &[])
                    .unwrap()
            };
            let a = map(ws);
            let b = map(ws);
            let background = map(other);
            s.focus_opened_window(a, None);
            assert_eq!(s.seat.router.focus(), Target::Program(a));
            s.focus_opened_window(b, Some(false));
            assert_eq!(s.seat.router.focus(), Target::Program(a));
            s.focus_opened_window(b, None);
            assert_eq!(s.seat.router.focus(), Target::Program(b));

            s.set_focus_policy(FocusPolicy {
                on_open: false,
                ..FocusPolicy::default()
            });
            s.focus_opened_window(a, None);
            assert_eq!(s.seat.router.focus(), Target::Program(b));
            s.focus_opened_window(a, Some(true));
            assert_eq!(s.seat.router.focus(), Target::Program(a));
            s.focus_opened_window(background, Some(true));
            assert_eq!(s.seat.router.focus(), Target::Program(a));
            assert_eq!(s.shown_workspace(0), Some(ws));

            s.screen.modal = Some(1);
            s.focus_opened_window(b, Some(true));
            assert_eq!(s.seat.router.focus(), Target::Program(a));
            s.screen.modal = None;
            s.set_window_flags(b, PlacementFlags(PlacementFlags::MINIMISED));
            s.focus_opened_window(b, Some(true));
            assert_eq!(s.seat.router.focus(), Target::Program(a));
            s.set_window_flags(b, PlacementFlags(PlacementFlags::NON_INTERACTIVE));
            s.focus_opened_window(b, Some(true));
            assert_eq!(s.seat.router.focus(), Target::Program(a));
            s.set_session_locked(true);
            s.focus_opened_window(a, Some(true));
            assert_eq!(s.seat.router.focus(), Target::None);
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn direction_keys_reveal_the_keyboard_target_from_a_cover_or_full_width_column() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::Pose;
        use crate::stage::ProgramEv;
        use crate::stage::input::Hit;
        use lince_wire::Mods;

        fn shortcut<H: Host>(s: &mut Stage<H>, code: u32, ws: u8, window: u32) {
            for (key, down) in [(125, true), (code, true), (code, false), (125, false)] {
                s.raw_key(key, down, crate::time::now_ns());
            }
            s.tiling_tick();
            for input in std::mem::take(&mut s.seat.program) {
                if let ProgramEv::Configure { serial, size, .. } = input.ev {
                    s.set_window_tree(input.window, size, &[]);
                    s.window_configured(input.window, serial);
                }
            }
            let row = s.window_row(window).unwrap();
            assert_eq!(s.keyboard_target(), Target::Program(window));
            assert_eq!(s.active_workspace(), Some(ws));
            assert_eq!(s.row_workspace(row), ws);
            let canvas = s.canvas_view(0).unwrap();
            if let Some(c) = s.slide_centre(canvas, crate::time::now_ns() + 1_000_000_000) {
                s.set_camera(canvas, c, s.view_camera(canvas).unwrap().1);
            }
            let pl = &s.shell.placements;
            for view in &mut s.shell.views {
                let w = &s.shell.workspaces[view.workspace as usize];
                view.update(pl, &w.members, &w.z_list, |_| None, &mut Vec::new());
            }
            let p = pl.resolved[row as usize].pos;
            let at = s.world_to_device(s.view_of_row(0, row).unwrap(), [p[0], p[1]]);
            assert!(matches!(s.hit(0, at), Some(Hit::Window { window: id, .. }) if id == window));
            for down in [true, false] {
                s.raw_key(57, down, crate::time::now_ns());
                assert!(s.seat.program.iter().any(|i| {
                    i.window == window
                        && matches!(i.ev, ProgramEv::Key { code: 57, pressed, .. } if pressed == down)
                }));
            }
        }

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            s.set_camera(view, [3000., 900.], 0.75);
            let mut app = |x, y| {
                s.map_window(ws, Pose::flat(x, y), [240., 180.], &[])
                    .unwrap()
            };
            let left = app(-1200., -340.);
            let blocked = app(-1120., -340.);
            let right = app(-1040., -340.);
            let below = app(-1040., -180.);
            s.set_window_flags(blocked, PlacementFlags(PlacementFlags::NON_INTERACTIVE));
            s.set_focus(Target::Program(left), false);
            s.seat.keyboard.set_names("us", "", "").unwrap();
            for (symbol, cmd) in [
                (b'f', command::TOGGLE_MAXIMISED),
                (b't', command::TOGGLE_TILING),
                (b'h', command::FOCUS_LEFT),
                (b'j', command::FOCUS_DOWN),
                (b'k', command::FOCUS_UP),
                (b'l', command::FOCUS_RIGHT),
            ] {
                s.set_binding(Mods(Mods::SUPER), u32::from(symbol), Some(cmd));
            }
            let row = s.window_row(left).unwrap();
            let free = s.wanted_box(row);
            shortcut(s, 33, ws, left);
            assert_eq!(s.wanted_size(row), [800., 480.]);
            shortcut(s, 35, ws, left);
            shortcut(s, 38, ws, right);
            assert_eq!(s.wanted_box(row), free);
            assert!(s.workspace_covers(ws).is_empty());
            shortcut(s, 36, ws, below);
            shortcut(s, 37, ws, right);
            shortcut(s, 35, ws, left);
            let camera = s.view_camera(view).unwrap();
            shortcut(s, 20, ws, left);
            shortcut(s, 33, ws, left);
            assert_eq!(s.wanted_size(row), [800., 480.]);
            assert!(s.workspace_covers(ws).is_empty());
            shortcut(s, 38, ws, right);
            assert_eq!(s.wanted_size(row), [800., 480.]);
            shortcut(s, 35, ws, left);
            shortcut(s, 20, ws, left);
            assert_eq!(s.wanted_box(row), free);
            assert_eq!(s.view_camera(view).unwrap(), camera);

            assert!(s.program_maximise(below, true));
            assert!(s.program_minimise(below));
            assert!(s.program_maximise(right, true));
            assert!(s.program_fullscreen(left, true));
            shortcut(s, 38, ws, right);
            assert_eq!(s.wanted_box(row), free);
            assert_eq!(s.workspace_covers(ws), [s.window_row(right).unwrap()]);
            let hidden = s.window_row(below).unwrap();
            assert!(s.shell.placements.hidden(hidden));
            assert_ne!(s.shell.tiling.bits(hidden) & PlacementFlags::MAXIMISED, 0);
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn focus_follows_new_tiles_maximised_windows_and_fullscreen_windows() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::Pose;
        use lince_wire::screen::CoverRect;

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            s.tiling_command(command::LAYOUT_COLUMNS);
            for _ in 0..3 {
                let tile = s
                    .map_window(ws, Pose::flat(0., 0.), [200., 100.], &[])
                    .unwrap();
                s.focus_opened_window(tile, None);
                assert_eq!(s.seat.router.focus(), Target::Program(tile));
                assert_eq!(s.shell.tiling.strips[&ws].focus, s.window_row(tile));
            }
            s.tiling_command(command::LAYOUT_FREE);
            let maximised = s
                .map_window(ws, Pose::flat(0., 0.), [400., 320.], &[])
                .unwrap();
            assert!(s.program_maximise(maximised, true));
            s.focus_opened_window(maximised, None);
            assert_eq!(s.seat.router.focus(), Target::Program(maximised));
            let full = s
                .map_window(ws, Pose::flat(0., 0.), [800., 480.], &[])
                .unwrap();
            s.fill_row_on(
                s.window_row(full).unwrap(),
                Some(CoverRect::Output),
                Some(0),
            );
            s.focus_opened_window(full, None);
            assert_eq!(s.seat.router.focus(), Target::Program(full));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn a_warp_goes_to_the_middle_of_the_box_unless_the_pointer_is_inside() {
        assert_eq!(
            warp_point([10.0, 10.0], [100.0, 50.0, 200.0, 100.0]),
            Some([200.0, 100.0])
        );
        assert_eq!(
            warp_point([150.0, 60.0], [100.0, 50.0, 200.0, 100.0]),
            None,
            "over it already"
        );
        assert_eq!(
            warp_point([10.0, 10.0], [100.0, 50.0, 0.0, 100.0]),
            None,
            "an empty box"
        );
    }
}
