use super::*;
use crate::harness::{NullStageConfig, spawn_null};
use crate::input::route::Target;
use crate::shell::placements::Pose;
use crate::stage::ProgramEv;
use lince_wire::screen::command::{
    FOCUS_DOWN, TOGGLE_FULLSCREEN as S, TOGGLE_MAXIMISED as F, TOGGLE_TILING as T,
};

fn answer<H: Host>(s: &mut Stage<H>) {
    for input in std::mem::take(&mut s.seat.program) {
        if let ProgramEv::Configure { serial, size, .. } = input.ev {
            s.set_window_tree(input.window, size, &[]);
            s.window_configured(input.window, serial);
        }
    }
}

#[test]
fn fullscreen_covers_a_reserved_bar_but_yields_to_an_overlay_for_drawing_and_input() {
    use crate::stage::input::Hit;
    use crate::surfaces::TreeSurface;
    use lince_wire::screen::layer;

    fn check<H: Host>(s: &mut Stage<H>, expected: u32) {
        answer(s);
        let row = s.window_row(expected).unwrap();
        let view = s.view_of_row(0, row).unwrap();
        let v = &mut s.shell.views[view as usize];
        let w = &s.shell.workspaces[v.workspace as usize];
        v.update(
            &s.shell.placements,
            &w.members,
            &w.z_list,
            |_| None,
            &mut Vec::new(),
        );
        assert_eq!(v.visible.last().unwrap().row, row);
        assert!(
            matches!(s.hit(0, [400., 466.]), Some(Hit::Window { window, .. }) if window == expected)
        );
    }

    let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
    let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        s.add_view(0, ws);
        let app = s
            .map_window(ws, Pose::flat(20., 30.), [300., 200.], &[])
            .unwrap();
        let row = s.window_row(app).unwrap();
        let target = Target::Program(app);
        s.set_focus(target, false);
        let overlay = s.panel_workspace(0).unwrap();
        let part = TreeSurface {
            surface: 1,
            offset: [0.; 2],
            size: [800., 28.],
        };
        let bar = s
            .map_window(overlay, Pose::flat(0., 0.), part.size, &[part])
            .unwrap();
        s.place_panel(bar, overlay, [400., 466.], layer::PANEL, false);
        s.set_usable(0, Some([0., 0., 800., 452.]));
        s.tiling_command(F);
        check(s, bar);
        assert_eq!(s.wanted_box(row), ([400., 226.], [800., 452.]));
        assert!(s.program_fullscreen(app, true));
        check(s, app);
        assert_eq!(s.wanted_box(row), ([400., 240.], [800., 480.]));
        let menu = s
            .map_window(overlay, Pose::flat(0., 0.), [200., 80.], &[])
            .unwrap();
        s.place_panel(menu, overlay, [400., 440.], layer::MENU, true);
        s.set_focus(Target::Program(menu), false);
        check(s, menu);
        assert_eq!(s.keyboard_target(), Target::Program(menu));
        s.remove_panel(menu, target);
        s.place_panel(bar, overlay, [400., 466.], layer::PANEL, true);
        check(s, app);
        assert_eq!(s.keyboard_target(), target);
        s.tiling_command(S);
        check(s, bar);
        assert_eq!(s.wanted_size(row), [800., 452.]);
        s.tiling_command(S);
        check(s, app);
        assert!(s.program_fullscreen(app, false));
        check(s, bar);
        s.tiling_command(F);
        check(s, bar);
        assert_eq!(s.wanted_box(row), ([20., 30.], [300., 200.]));
    })
    .unwrap();
    stage.stop().unwrap();
}

#[test]
fn a_grouped_area_and_its_matching_sand_share_a_single_tile_and_keyboard_target() {
    use lince_wire::{AreaDef, DrawnArea, Reach, Shape};

    let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
    let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let other = s.add_workspace();
        s.add_view(0, ws);
        let [area, sand] = [10., 10.49].map(|x| {
            s.add_item(
                ws,
                Pose::flat(x, -20.),
                [130., 85., 0.],
                0,
                Authority::Authored,
            )
            .unwrap()
        });
        let [under, over] = [area, sand].map(|i| s.item_row(i).unwrap());
        s.set_item_pid(area, Pid(1));
        s.set_item_pid(sand, Pid(2));
        let def = AreaDef {
            rect: [0., 0., 260., 170.],
            drawn: Some(Box::new(DrawnArea {
                navigation: None,
                shape: Shape::Rect { half: [130., 85.] },
                reach: Reach::Unlimited,
                forces: Vec::new(),
                scale: 1.,
                depth: 170.,
                selector: None,
                active: true,
                graph: None,
                binding: None,
                members: Default::default(),
                immune: Default::default(),
            })),
            ..Default::default()
        };
        s.mark_drawn_area(area);
        assert!(!s.area_body_eligible(under, false));
        assert!(s.tile_eligible(under));
        assert!(s.switch_entry(under).is_some());
        assert!(s.area_body_eligible(over, false));
        s.restore_item_group(sand, Pid(3));
        s.restore_item_group(area, Pid(3));
        assert!(!s.area_body_eligible(over, false));
        assert!(s.switch_entry(under).is_none());
        assert!(s.switch_entry(over).is_some());
        s.set_owner_areas(area, &[def]);
        let original = [under, over].map(|r| s.wanted_box(r));
        for focused in [area, sand] {
            s.set_focus(Target::Native(focused), false);
            s.tiling_command(T);
            s.tiling_tick();
            assert_eq!(s.keyboard_target(), Target::Native(sand));
            let strip = &s.shell.tiling.strips[&ws];
            assert_eq!(strip.focus, Some(over));
            assert_eq!(strip.members().collect::<Vec<_>>(), [over]);
            assert!(s.shell.placements.hidden(under));
            assert!(!s.shell.placements.hidden(over));
            assert!(s.switch_entry(under).is_none());
            s.tiling_command(T);
            assert!(!s.shell.placements.hidden(under));
            assert_eq!([under, over].map(|r| s.wanted_box(r)), original);
        }
        s.tiling_command(T);
        s.select_items(&[sand]);
        s.run_command(command::UNGROUP);
        s.tiling_tick();
        assert!(s.tiled_member(under));
        assert!(!s.shell.placements.hidden(under));
        s.restore_item_group(area, Pid(4));
        s.restore_item_group(sand, Pid(4));
        s.tiling_tick();
        assert!(s.shell.placements.hidden(under));
        s.move_row_to_workspace(under, other);
        assert!(!s.shell.placements.hidden(under));
        assert!(s.switch_entry(under).is_some());
        s.move_row_to_workspace(under, ws);
        s.tiling_tick();
        assert!(s.shell.placements.hidden(under));
        s.remove_items(&[sand]);
        s.tiling_tick();
        assert!(!s.shell.placements.hidden(under));
        assert!(s.switch_entry(under).is_some());
        assert!(s.tiled_member(under));
        s.tiling_command(T);
        s.set_edit_mode(true);
        s.select_items(&[area]);
        assert_eq!(s.selection(), [area]);
    })
    .unwrap();
    stage.stop().unwrap();
}

#[test]
fn closing_a_fullscreen_tile_releases_the_slot_on_its_canvas() {
    let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
    let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        s.add_view(0, ws);
        let [app, other] = [-100., 100.].map(|x| {
            s.map_window(ws, Pose::flat(x, 0.), [120., 80.], &[])
                .unwrap()
        });
        let closed = s.window_row(app).unwrap();
        let remaining = s.window_row(other).unwrap();
        s.set_focus(Target::Program(app), false);
        for command in [T, S] {
            s.tiling_command(command);
            answer(s);
        }
        assert_eq!(s.row_fill(closed), Some(CoverRect::Output));
        assert_eq!(s.shell.tiling.strips[&ws].find(remaining), Some((1, 0)));
        s.unmap_window(app);
        s.tiling_tick();
        answer(s);
        let strip = &s.shell.tiling.strips[&ws];
        assert_eq!(strip.find(remaining), Some((0, 0)));
        assert_eq!(strip.slots[&remaining].0[0], 0.);
        assert!(strip.find(closed).is_none());
        assert!(!strip.authored.contains_key(&closed));
        assert_eq!(s.row_fill(closed), None);
        assert_eq!(s.row_pin(closed), None);
        assert_ne!(s.keyboard_target(), Target::Program(app));
    })
    .unwrap();
    stage.stop().unwrap();
}

#[test]
fn reopening_an_arrangement_drops_focus_that_moved_to_another_workspace() {
    let mut cfg = NullStageConfig::default();
    let mut external = cfg.outputs[0].clone();
    external.name = "External".into();
    cfg.outputs.push(external);
    let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
    let (stage, _, ()) = spawn_null(cfg, ends, |s| {
        let (a, b) = (s.add_workspace(), s.add_workspace());
        s.add_view(0, a);
        s.add_view(1, b);
        let [current, moved] = [-120., 120.].map(|x| {
            s.map_window(b, Pose::flat(x, 0.), [200., 120.], &[])
                .unwrap()
        });
        s.set_window_pid(current, Pid(1));
        s.set_window_pid(moved, Pid(2));
        s.set_focus(Target::Program(current), false);
        s.set_tile_mode(b, TileMode::Columns);
        let saved = Arrangement {
            focus: Some(Pid(2)),
            ..Arrangement::default()
        };
        s.set_arrangement(a, &saved);
        s.set_tile_mode(a, TileMode::Columns);
        assert_eq!(s.arrangement_of(a).unwrap().focus, None);
        assert_eq!(s.arrangement_of(b).unwrap().focus, Some(Pid(1)));
    })
    .unwrap();
    stage.stop().unwrap();
}

#[test]
fn reopening_a_tiled_workspace_restores_its_free_camera_once() {
    let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
    let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        s.set_workspace_camera(ws, [420., 240.], 1.);
        let saved = Arrangement {
            mode: TileMode::Columns,
            saved_camera: Some(lince_scene::FlatCamera {
                centre: WorldPos::from_units([13., -25., 0.]),
                zoom: 1.25,
                rot: 0.25,
            }),
            ..Arrangement::default()
        };
        s.set_arrangement(ws, &saved);
        assert_eq!(
            s.arrangement_of(ws).unwrap().saved_camera,
            saved.saved_camera
        );
        s.tiling_command(T);
        assert_eq!(s.view_camera(view), Some(([13., -25.], 1.25)));
        assert_eq!(s.shell.views[view as usize].camera.rot, 0.25);
        s.set_camera(view, [-85., 20.], 0.75);
        s.tiling_command(T);
        s.tiling_command(T);
        assert_eq!(s.view_camera(view), Some(([-85., 20.], 0.75)));
    })
    .unwrap();
    stage.stop().unwrap();
}

#[test]
fn consecutive_layout_commands_preserve_focus_and_restore_the_free_camera_and_geometry() {
    let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
    let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        s.set_usable(0, Some([8., 30., 760., 420.]));
        s.set_camera(view, [13., -25.], 1.25);
        s.shell.views[view as usize].camera.rot = 0.25;
        let original = ([58., -40.], [240., 170.]);
        let app = s
            .map_window(ws, Pose::flat(58., -40.), original.1, &[])
            .unwrap();
        let row = s.window_row(app).unwrap();
        s.set_focus(Target::Program(app), false);
        for deferred in [false, true] {
            for sequence in [
                "FF", "TT", "TFFT", "FTFT", "TFT", "FTT", "SS", "FSSF", "TSST", "TFSSFT", "TSTS",
            ] {
                let (mut tiled, mut full, mut max) = (false, false, false);
                for key in sequence.chars() {
                    let cmd = match key {
                        'F' => {
                            max = !max;
                            F
                        }
                        'S' => {
                            full = !full;
                            S
                        }
                        'T' => {
                            tiled = !tiled;
                            max &= tiled;
                            T
                        }
                        _ => unreachable!(),
                    };
                    assert!(s.tiling_command(cmd));
                    s.tiling_tick();
                    if !deferred {
                        answer(s);
                    }
                    assert_eq!(s.keyboard_target(), Target::Program(app));
                    assert_eq!(s.active_workspace(), Some(ws));
                    assert_eq!(s.row_workspace(row), ws);
                    assert_eq!(s.tiled_member(row), tiled);
                    assert_eq!(
                        s.shell.tiling.bits(row) & PlacementFlags::MAXIMISED != 0,
                        max
                    );
                    assert_eq!(
                        s.row_fill(row),
                        if full {
                            Some(CoverRect::Output)
                        } else if max && !tiled {
                            Some(CoverRect::Usable)
                        } else {
                            None
                        }
                    );
                    let size = match (full, max, tiled) {
                        (true, _, _) => [800., 480.],
                        (_, true, _) => [760., 420.],
                        (_, _, true) => [380., 420.],
                        _ => original.1,
                    };
                    assert_eq!(s.wanted_size(row), size, "{sequence} at {key}");
                    assert_eq!(s.window_placement(app), Some((ws, original.0, original.1)));
                    if !deferred && !tiled && max && !full {
                        assert_eq!(s.wanted_box(row).0, [388., 240.]);
                    }
                }
                answer(s);
                assert_eq!(
                    s.wanted_box(row),
                    original,
                    "{sequence}, deferred={deferred}"
                );
                assert_eq!(s.row_pin(row), None);
                assert_eq!(s.view_camera(view), Some(([13., -25.], 1.25)));
                assert_eq!(s.shell.views[view as usize].camera.rot, 0.25);
                assert!(s.shell.tiling.strips[&ws].authored.is_empty());
            }
        }
    })
    .unwrap();
    stage.stop().unwrap();
}

#[test]
fn a_nonfirst_column_expands_and_restores_from_either_row_without_stretching_natural_items() {
    let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
    let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        s.set_usable(0, Some([0., 32., 800., 448.]));
        let [a, b, c] = [(-150., 0.), (20., -80.), (20., 80.)].map(|(x, y)| {
            s.add_item(
                ws,
                Pose::flat(x, y),
                [75., 50., 0.],
                0xff202020,
                Authority::Authored,
            )
            .unwrap()
        });
        let [left, top, bottom] = [a, b, c].map(|i| s.item_row(i).unwrap());
        s.set_tile_fit(a, Fit::Natural);
        let strip = s.shell.tiling.strips.entry(ws).or_default();
        strip.columns = vec![
            new_column(left),
            Col {
                width: WidthSpec::Px(315.),
                tiles: vec![TileRec::one(top), TileRec::one(bottom)],
            },
        ];
        strip.focus = Some(left);
        s.set_focus(Target::Native(b), false);
        s.tiling_command(T);
        assert_eq!(s.shell.tiling.strips[&ws].focus, Some(top));
        assert_eq!(s.wanted_size(left), [150., 100.]);
        assert_eq!(s.wanted_size(top), [315., 224.]);
        s.tiling_command(F);
        assert_eq!(s.wanted_size(bottom), [800., 224.]);
        assert_eq!(s.shell.tiling.strips[&ws].strip_x, 400.);
        if let Some(centre) = s.slide_centre(view, crate::time::now_ns() + 2_000_000_000) {
            s.set_camera(view, centre, 1.);
        }
        assert_eq!(s.world_to_device(view, s.wanted_box(top).0), [400., 144.]);
        s.tiling_command(FOCUS_DOWN);
        assert_eq!(s.keyboard_target(), Target::Native(c));
        s.tiling_command(F);
        assert_eq!(s.wanted_size(top), [315., 224.]);
        assert_eq!(s.wanted_size(bottom), [315., 224.]);
        s.tiling_command(T);
        assert_eq!(s.wanted_box(bottom), ([20., 80.], [150., 100.]));
        s.set_focus(Target::Native(a), false);
        s.tiling_command(T);
        assert_eq!(s.shell.tiling.strips[&ws].focus, Some(left));
        assert_eq!(s.keyboard_target(), Target::Native(a));
    })
    .unwrap();
    stage.stop().unwrap();
}
