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
