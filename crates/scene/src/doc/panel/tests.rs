//! Stage 025's completion check on stage 022's wall and Sand.

use super::*;
use crate::doc::mount::{wall_and_sand, wall_surface};
use crate::doc::surface::FRONT;
use crate::doc::{apply_all, from_degrees};

const SIZE: [f64; 2] = [0.4, 0.3];

fn close(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
}

fn close3(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
}

/// The wall and the Sand, the Sand mounted on the wall's front face, and its content.
fn mounted() -> (Document, crate::doc::mount::WallAndSand, Content) {
    let (mut doc, ids) = wall_and_sand();
    let pose = doc.frame(ids.sand).expect("placed");
    let mount = mount_at(&doc, &pose, ids.wall, &wall_surface(1), FRONT).expect("on the front");
    apply_all(
        &mut doc,
        &[DocOp::Mount {
            slot: ids.sand,
            from: None,
            to: Some(mount),
        }],
    )
    .expect("mounted");
    let mut content = Content::start(ids.content, 7, SIZE).expect("a valid size");
    content.lifecycle.mounted = 1;
    (doc, ids, content)
}

#[test]
fn typing_needs_the_focus_and_escape_gives_it_back_to_the_canvas() {
    let (doc, ids, mut content) = mounted();
    let eye = [0.3, 1.2, 0.0];
    let ahead = [0.0, 0.0, -1.0];
    // Keys before any click go to the canvas, not the panel.
    assert!(matches!(
        content.key(Focus::Canvas, ids.sand, Key::Text("x".into())),
        Err(PanelError::NotFocused)
    ));
    let (focus, at) = click(&doc, ids.sand, &mut content, Focus::Canvas, eye, ahead).unwrap();
    assert_eq!(focus, Focus::Panel(ids.sand));
    assert!(close(at.expect("on the panel"), [200.0, 150.0]));
    assert_eq!(content.lifecycle.focused, 1);
    let mut focus = content
        .key(focus, ids.sand, Key::Text("Hellp".into()))
        .unwrap();
    focus = content.key(focus, ids.sand, Key::Backspace).unwrap();
    focus = content
        .key(focus, ids.sand, Key::Text("o, wall".into()))
        .unwrap();
    assert_eq!(content.text, "Hello, wall");
    assert_eq!(content.caret, 11);
    let back = content.key(focus, ids.sand, Key::Escape).unwrap();
    assert_eq!(back, Focus::Canvas);
    assert!(matches!(
        content.key(back, ids.sand, Key::Text("!".into())),
        Err(PanelError::NotFocused)
    ));
    assert_eq!(
        content.text, "Hello, wall",
        "the canvas's keys did not reach the panel"
    );
    // A click beside the panel leaves the focus with the canvas.
    let (focus, at) = click(&doc, ids.sand, &mut content, back, [2.0, 1.2, 0.0], ahead).unwrap();
    assert_eq!((focus, at), (Focus::Canvas, None));
    // Clicks map to the panel's pixels from its top left.
    let off = hit(&doc, ids.sand, SIZE, [0.4, 1.25, 0.0], ahead).unwrap();
    assert!(close(off.expect("on the panel"), [300.0, 100.0]), "{off:?}");
}

#[test]
fn the_content_keeps_its_identity_through_a_reopen_a_resize_and_a_remount() {
    let (mut doc, ids, mut content) = mounted();
    let (focus, _) = click(
        &doc,
        ids.sand,
        &mut content,
        Focus::Canvas,
        [0.3, 1.2, 0.0],
        [0.0, 0.0, -1.0],
    )
    .unwrap();
    content
        .key(focus, ids.sand, Key::Text("Notes".into()))
        .unwrap();
    // Reopened: the same Record, the same instance, the lifecycle counted on, not restarted.
    let back = Content::decode(&content.encode()).expect("reads back");
    assert_eq!(back, content);
    assert_eq!(
        (back.record, back.instance, back.lifecycle.started),
        (ids.content, 7, 1)
    );
    let mut content = back;
    // Resized on its face: the pixels follow, the identity stays; sizes off the face's bounds
    // are refused.
    content.resize([0.8, 0.45]).unwrap();
    assert_eq!(content.pixels(), [800, 450]);
    assert_eq!(content.lifecycle.resized, 1);
    assert!(matches!(content.resize([0.0, 1.0]), Err(PanelError::Size)));
    assert!(matches!(content.resize([5.0, 1.0]), Err(PanelError::Size)));
    // Unmounted: it stays where it was, no longer a panel to click.
    let before = doc.frame(ids.sand).unwrap();
    let ops = unmount(&doc, ids.sand, &mut content).unwrap();
    apply_all(&mut doc, &ops).expect("unmounted");
    assert_eq!(doc.placements[&ids.sand].mount, None);
    assert!(close3(
        doc.frame(ids.sand).unwrap().metres(),
        before.metres()
    ));
    assert!(matches!(
        hit(
            &doc,
            ids.sand,
            content.size,
            [0.3, 1.2, 0.0],
            [0.0, 0.0, -1.0]
        ),
        Err(PanelError::NotMounted)
    ));
    // Mounted again where it stands: the same content, counted.
    let op = remount(
        &doc,
        ids.sand,
        ids.wall,
        &wall_surface(1),
        FRONT,
        &mut content,
    )
    .unwrap();
    apply_all(&mut doc, &[op]).expect("mounted again");
    assert!(close3(
        doc.frame(ids.sand).unwrap().metres(),
        before.metres()
    ));
    assert_eq!(
        (
            content.lifecycle.started,
            content.lifecycle.mounted,
            content.lifecycle.unmounted
        ),
        (1, 2, 1)
    );
    assert_eq!((content.record, content.instance), (ids.content, 7));
    assert_eq!(content.text, "Notes");
}

#[test]
fn turning_the_wall_carries_the_panel_and_its_input_mapping() {
    let (mut doc, ids, mut content) = mounted();
    let from = doc.placements[&ids.wall].pose;
    apply_all(
        &mut doc,
        &[DocOp::Move {
            slot: ids.wall,
            from,
            to: from.turned_to(from_degrees([0.0, 90.0, 0.0])),
        }],
    )
    .expect("turned");
    let pose = panel_pose(&doc, ids.sand).unwrap();
    assert!(
        close3(pose.metres(), [0.06, 1.2, -2.3]),
        "{:?}",
        pose.metres()
    );
    // The old ray misses; one from in front of the turned face lands at the centre.
    assert_eq!(
        hit(&doc, ids.sand, SIZE, [0.3, 1.2, 0.0], [0.0, 0.0, -1.0]).unwrap(),
        None
    );
    let (focus, at) = click(
        &doc,
        ids.sand,
        &mut content,
        Focus::Canvas,
        [1.0, 1.2, -2.3],
        [-1.0, 0.0, 0.0],
    )
    .unwrap();
    assert_eq!(focus, Focus::Panel(ids.sand));
    assert!(close(at.unwrap(), [200.0, 150.0]), "{at:?}");
}

#[test]
fn drawing_follows_the_projected_density_and_stops_when_unseen() {
    let (doc, ids, content) = mounted();
    let pose = panel_pose(&doc, ids.sand).unwrap();
    let at = pose.metres();
    let ahead = |d: f64| [at[0], at[1], at[2] + d];
    assert_eq!(buffer_scale(&pose, ahead(1.0), 1000.0), 1.0);
    assert_eq!(buffer_scale(&pose, ahead(2.0), 1000.0), 0.5);
    assert_eq!(buffer_scale(&pose, ahead(0.1), 1000.0), MAX_BUFFER_SCALE);
    assert_eq!(buffer_scale(&pose, ahead(100.0), 1000.0), MIN_BUFFER_SCALE);
    // Seen at 60° off its normal from a metre: half the density.
    let oblique = [at[0] + 60f64.to_radians().sin(), at[1], at[2] + 0.5];
    assert_eq!(buffer_scale(&pose, oblique, 1000.0), 0.5);
    let eye = Eye {
        at: [0.3, 1.2, 0.0],
        forward: [0.0, 0.0, -1.0],
        half_fov: 45.0,
        far: 20.0,
    };
    assert_eq!(callbacks(&pose, content.size, &eye, false), Callbacks::Run);
    assert_eq!(
        callbacks(&pose, content.size, &eye, true),
        Callbacks::Occluded
    );
    let behind_me = Eye {
        forward: [0.0, 0.0, 1.0],
        ..eye
    };
    assert_eq!(
        callbacks(&pose, content.size, &behind_me, false),
        Callbacks::OffScreen
    );
    let short = Eye { far: 1.0, ..eye };
    assert_eq!(
        callbacks(&pose, content.size, &short, false),
        Callbacks::Distant
    );
    let behind_the_wall = Eye {
        at: [0.3, 1.2, -3.0],
        forward: [0.0, 0.0, 1.0],
        ..eye
    };
    assert_eq!(
        callbacks(&pose, content.size, &behind_the_wall, false),
        Callbacks::FacingAway
    );
    // Popups: inside, moved inside, or over the canvas when larger than the panel.
    let panel = content.pixels();
    assert_eq!(
        popup(panel, [10, 10], [100, 50]),
        Popup::Inside { at: [10, 10] }
    );
    assert_eq!(
        popup(panel, [350, 280], [100, 50]),
        Popup::Moved { at: [300, 250] }
    );
    assert_eq!(
        popup(panel, [-20, 0], [100, 50]),
        Popup::Moved { at: [0, 0] }
    );
    assert_eq!(
        popup(panel, [0, 0], [500, 50]),
        Popup::Overlay { at: [0, 0] }
    );
}
