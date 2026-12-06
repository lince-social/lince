//! The Laboratory's mounted panel (Workspace stage 025: Mounted apps 07.T03, D07.9, D04.4), on
//! `lince_scene::doc::panel` and the one store.
//!
//! Stage 022's wall and Sand are written to a store in a scratch directory and the Sand, bound to
//! its Record, is mounted on the wall's front face. The panel is clicked from the eye (the click
//! mapped to its pixels gives it the focus), typed into, and Escape gives the focus back to the
//! canvas, whose keys then do not reach the panel. The panel is resized; the wall is turned and a
//! click from in front of the turned face lands at the same pixel; the store and the Record view
//! are closed and reopened, and the content's identity (the Record and the instance started
//! once) and lifecycle survive. Then it is unmounted (it stays where it was) and mounted again,
//! and D07.9's drawing rules are read: the buffer scale from the projected density, the frame
//! callbacks withheld when unseen, the popup moved inside or shown over the canvas. Nothing is
//! kept: the directory goes with the run.

use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::mount::{wall_and_sand, wall_surface};
use lince_scene::doc::panel::{
    self, Callbacks, Content, Eye, Focus, Key, Popup, buffer_scale, callbacks, click, popup,
};
use lince_scene::doc::surface::FRONT;
use lince_scene::doc::{DocOp, from_degrees, mount_at};
use lince_scene::model::Text;

/// The panel's button.
pub const TITLE: &str = "Mounted panel";
pub const WORKING: &str = "Mounted panel: mounting the Sand on the wall…";
pub const NO_THREAD: &str = "Mounted panel: no thread could be started for the run";

/// The content's instance: started once, before the first mount.
const INSTANCE: u64 = 25;

fn edit(request: &str, ops: Vec<DocOp>) -> Edit {
    Edit {
        request: Text::from(request),
        actor: None,
        ops,
    }
}

/// "Mounted panel": the status line and the lines under it.
pub fn showcase() -> (String, Vec<String>) {
    match run() {
        Ok(out) => out,
        Err(why) => (format!("{TITLE}: {why}"), Vec::new()),
    }
}

fn run() -> Result<(String, Vec<String>), String> {
    let e = |e: std::io::Error| e.to_string();
    let p = |e: panel::PanelError| e.to_string();
    let dir = tempfile::tempdir().map_err(e)?;
    let place = dir.path().join("place");
    let view_file = dir.path().join("record-view");
    let mut out = Vec::new();
    let mut outside: Vec<&str> = Vec::new();

    // The wall and the Sand on the one store; the Sand mounted on the front face.
    let (doc, ids) = wall_and_sand();
    let mut store = ModelStore::create_dir(&place, doc).map_err(e)?;
    let here = store
        .document()
        .frame(ids.sand)
        .map_err(|e| format!("{e:?}"))?;
    let mount = mount_at(store.document(), &here, ids.wall, &wall_surface(1), FRONT)
        .map_err(|e| e.to_string())?;
    store
        .accept(&edit(
            "panel-mount",
            vec![DocOp::Mount {
                slot: ids.sand,
                from: None,
                to: Some(mount),
            }],
        ))
        .map_err(|r| format!("the mount was refused: {r:?}"))?;
    let mut content = Content::start(ids.content, INSTANCE, [0.4, 0.3]).map_err(p)?;
    content.lifecycle.mounted = 1;
    out.push(format!(
        "Mounted the Sand on face Front of the wall · a panel of {} × {} px showing its Record",
        content.pixels()[0],
        content.pixels()[1]
    ));

    // Click, type, give the focus back.
    let ahead = [0.0, 0.0, -1.0];
    let (focus, at) = click(
        store.document(),
        ids.sand,
        &mut content,
        Focus::Canvas,
        [0.4, 1.25, 0.0],
        ahead,
    )
    .map_err(p)?;
    let mut focus = content
        .key(focus, ids.sand, Key::Text("Shopping lisy".into()))
        .map_err(p)?;
    focus = content.key(focus, ids.sand, Key::Backspace).map_err(p)?;
    focus = content
        .key(focus, ids.sand, Key::Text("t: bread".into()))
        .map_err(p)?;
    let focus = content.key(focus, ids.sand, Key::Escape).map_err(p)?;
    let refused = content.key(focus, ids.sand, Key::Text("!".into())).is_err();
    if at.is_none() || focus != Focus::Canvas || !refused || content.text != "Shopping list: bread"
    {
        outside.push("the focus");
    }
    out.push(format!(
        "Clicked the panel at ({:.0}, {:.0}) px · typed \"{}\" · Escape gave the focus back to the \
         canvas, whose keys did not reach the panel",
        at.map_or(0.0, |a| a[0]),
        at.map_or(0.0, |a| a[1]),
        content.text
    ));

    // Resize on the face.
    content.resize([0.8, 0.45]).map_err(p)?;
    let pixels = content.pixels();
    if pixels != [800, 450] {
        outside.push("the resize");
    }
    out.push(format!(
        "Resized to 0.8 × 0.45 m · {} × {} px · the same Record and instance",
        pixels[0], pixels[1]
    ));

    // Turn the wall: the panel and its input mapping follow.
    let from = store.document().placements[&ids.wall].pose;
    store
        .accept(&edit(
            "panel-turn-the-wall",
            vec![DocOp::Move {
                slot: ids.wall,
                from,
                to: from.turned_to(from_degrees([0.0, 90.0, 0.0])),
            }],
        ))
        .map_err(|r| format!("the turn was refused: {r:?}"))?;
    let (turned_focus, turned_at) = click(
        store.document(),
        ids.sand,
        &mut content,
        Focus::Canvas,
        [1.0, 1.2, -2.3],
        [-1.0, 0.0, 0.0],
    )
    .map_err(p)?;
    let centre =
        turned_at.is_some_and(|a| (a[0] - 400.0).abs() < 1e-6 && (a[1] - 225.0).abs() < 1e-6);
    if turned_focus != Focus::Panel(ids.sand) || !centre {
        outside.push("the turned wall");
    }
    out.push(format!(
        "Turned the wall 90° · a click from in front of the turned face lands at ({:.0}, {:.0}) px, \
         the panel's centre",
        turned_at.map_or(0.0, |a| a[0]),
        turned_at.map_or(0.0, |a| a[1])
    ));
    let focus = content
        .key(turned_focus, ids.sand, Key::Escape)
        .map_err(p)?;

    // Close the store and the Record view; reopen both.
    std::fs::write(&view_file, content.encode()).map_err(e)?;
    let before = content.clone();
    drop(store);
    drop(content);
    let (mut store, opened) = ModelStore::open_dir(&place).map_err(e)?;
    let bytes = std::fs::read(&view_file).map_err(e)?;
    let mut content = Content::decode(&bytes).ok_or("the Record view did not read back")?;
    let attached = store.document().placements[&ids.sand]
        .mount
        .is_some_and(|m| m.attached && m.support == ids.wall);
    let survived = content == before
        && content.record == ids.content
        && content.instance == INSTANCE
        && content.lifecycle.started == 1;
    if !attached || !survived || !opened.notices.is_empty() {
        outside.push("the reopen");
    }
    out.push(format!(
        "Reopened · mounted on the turned wall · the same Record and instance {INSTANCE}, started \
         {} time · \"{}\" · focused {} times",
        content.lifecycle.started, content.text, content.lifecycle.focused
    ));

    // Unmount (it stays where it was), then mount again.
    let standing = store
        .document()
        .frame(ids.sand)
        .map_err(|e| format!("{e:?}"))?;
    let ops = panel::unmount(store.document(), ids.sand, &mut content).map_err(p)?;
    store
        .accept(&edit("panel-unmount", ops))
        .map_err(|r| format!("the unmount was refused: {r:?}"))?;
    let stayed = store.document().frame(ids.sand).is_ok_and(|f| {
        f.metres()
            .iter()
            .zip(standing.metres())
            .all(|(a, b)| (a - b).abs() < 1e-9)
    });
    let op = panel::remount(
        store.document(),
        ids.sand,
        ids.wall,
        &wall_surface(1),
        FRONT,
        &mut content,
    )
    .map_err(p)?;
    store
        .accept(&edit("panel-remount", vec![op]))
        .map_err(|r| format!("the remount was refused: {r:?}"))?;
    let again = panel::panel_pose(store.document(), ids.sand).is_ok();
    if !stayed || !again || content.lifecycle.started != 1 {
        outside.push("the unmount");
    }
    out.push(format!(
        "Unmounted · it {} · mounted again · started {} time, mounted {} times, unmounted {}",
        panel::UNMOUNTED_BODY,
        content.lifecycle.started,
        content.lifecycle.mounted,
        content.lifecycle.unmounted
    ));

    // D07.9: buffer scale, frame callbacks, popups.
    let pose = panel::panel_pose(store.document(), ids.sand).map_err(p)?;
    let at = pose.metres();
    let near = buffer_scale(&pose, [at[0] + 1.0, at[1], at[2]], 1000.0);
    let far = buffer_scale(&pose, [at[0] + 4.0, at[1], at[2]], 1000.0);
    let seen = Eye {
        at: [1.0, 1.2, -2.3],
        forward: [-1.0, 0.0, 0.0],
        half_fov: 45.0,
        far: 20.0,
    };
    let away = Eye {
        forward: [1.0, 0.0, 0.0],
        ..seen
    };
    let run = callbacks(&pose, content.size, &seen, false);
    let hidden = callbacks(&pose, content.size, &away, false);
    let occluded = callbacks(&pose, content.size, &seen, true);
    let moved = popup(content.pixels(), [760, 400], [200, 120]);
    let over = popup(content.pixels(), [0, 0], [1000, 120]);
    if near != 1.0
        || far != 0.25
        || run != Callbacks::Run
        || hidden != Callbacks::OffScreen
        || occluded != Callbacks::Occluded
        || moved != (Popup::Moved { at: [600, 330] })
        || !matches!(over, Popup::Overlay { .. })
    {
        outside.push("the drawing rules");
    }
    out.push(format!(
        "Buffer scale {near} at 1 m, {far} at 4 m · frame callbacks: in view {run:?}, behind the \
         eye {hidden:?}, occluded {occluded:?} · a popup leaving the panel {moved:?}, one larger \
         than it {over:?}"
    ));
    let _ = focus;
    drop(store);
    drop(dir);

    let status = if outside.is_empty() {
        format!(
            "{TITLE}: typed into the mounted view, gave the focus back to the canvas and reopened \
             the mount; its content identity and lifecycle survived"
        )
    } else {
        format!("{TITLE}: outside the expectation at {}", outside.join(", "))
    };
    Ok((status, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mounted_panel_keeps_its_content_through_focus_and_a_reopen() {
        let (status, lines) = showcase();
        assert_eq!(
            status,
            "Mounted panel: typed into the mounted view, gave the focus back to the canvas and \
             reopened the mount; its content identity and lifecycle survived",
            "{lines:#?}"
        );
        assert!(lines.iter().any(|l| {
            l.starts_with("Clicked the panel at (300, 100) px · typed \"Shopping list: bread\"")
        }));
        assert!(lines.iter().any(|l| l.starts_with(
            "Reopened · mounted on the turned wall · the same Record and instance 25, started 1 time"
        )));
    }
}
