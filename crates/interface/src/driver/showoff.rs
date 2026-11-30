//! The Showoff workspace inside the running program, as the old interface made it
//! (`native/laboratory/showoff.rs` at 51684cbe; `.agents/parity/old/showoff/`): a real, saved
//! workspace named "showoff", opened from the Laboratory's "Showoff workspace" or the program's
//! `--showoff`.
//!
//! - **Opened once**: a workspace named "showoff" that exists is shown as it is — what the visitor
//!   moved, edited or removed stays so, its camera too. Otherwise it is created with its default
//!   elements ([`crate::workspace::create`]), shown once the Stage placed it, filled in one user
//!   action ([`items`]) around the origin of its canvas, and the camera frames what it holds (the
//!   old framing: the content's box, 80 px in from each side of the view, at most 65 %).
//! - **What it holds, where the old put it** (centres and sizes in workspace units): the note to
//!   edit, the Time Castle, the Square of the WGSL mesh with its caption, the Map (looking at
//!   Brazil), the physics playground — a circle Area of influence that attracts the three
//!   "Physics" pebbles to its centre, where they collide and settle —, the model workbench's
//!   note, the bracket, the gravity note and the 3D sculpture.
//! - **The pebbles' physics** are the drawn Area's ([`crate::areas`]) on the Stage's bodies
//!   (stage `area_bodies.rs`) in Dynamics: the old filter "Kind = showoff-physics" matched the
//!   pebbles' own Record properties; here each pebble has a Record of its own attached
//!   ([`crate::item_properties::KEY`]), made with the workspace and saying "kind: showoff-physics",
//!   and the Area's filter takes the Records whose text contains "showoff-physics" (R44). The
//!   workspace's physics is turned on, as the old workspaces ran (its settings' "Physics" toggle).
//!
//! **Not here, with the reason.** The Square's animated mesh: a shader effect is a Record's
//! (`effects`) and its mesh path is behind the unvalidated GPU gate, so the Square shows its
//! caption only. The sculpture is a 3D model: it shows when the workspace is in 3D (a flat
//! canvas shows its card). The workbench's Room around the bracket and the gravity note's height
//! above the canvas have no counterpart on this core's canvas items.

use std::sync::Arc;

use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::theme::{Token, TokenOverrides, TokenValue};
use lince_scene::{Content, Text, Value};
use lince_tools_records::actions::RecordAction;
use lince_tools_sands::sand::{SandDef, TextArea};
use lince_tools_workspace::areas::{Outline, Pull, Reach, Spec};
use lince_wire::screen::CameraOp;

use crate::adding::{NewItem, Request, new_placement};

/// The workspace's name: the one looked for, and the one created.
pub const NAME: &str = "showoff";

const NOTE: &str = "showoff\nA real, saved workspace. Edit this note, move it, tile it alongside Firefox, or add any Sand from the editor.";
const WORKBENCH: &str = "Model workbench\nEdit → Workspaces → Scene document\nTry the bracket example. Drag, undo and save. Open Accepted edits and measurements, or browse the example in Definition library.";
const BRACKET: &str = "Bracket\nDrag in Edit mode.";
const GRAVITY: &str = "Gravity\nRaise Y and release.";
const MESH: &str = "WGSL · generated, animated 3D geometry";
const PLAYGROUND: &str = "showoff · physics playground";
const SCULPTURE: &str = "Showoff sculpture";
/// The old pebbles' property (`{"kind": "showoff-physics"}`), the word the playground looks for,
/// and the description each pebble's Record holds.
const KIND: &str = "showoff-physics";
const KIND_TEXT: &str = "kind: showoff-physics";
const NO_ROOM: &str = "The Showoff workspace could not be made: no more workspaces can be kept.";

/// The old sculpture (`fixtures/showoff.glb` at 51684cbe), placed as a dropped model is.
const MODEL: &[u8] = include_bytes!("../../fixtures/showoff.glb");

/// The playground: its centre and side, its pull, its colour and opacity (the old Area's).
const AREA_AT: [f64; 2] = [620.0, 350.0];
const AREA_SIDE: f32 = 500.0;
const STRENGTH: f32 = 180.0;
const AREA_RGB: [u8; 3] = [80, 170, 210];
const AREA_OPACITY: f32 = 0.22;

/// The pebbles: where the old placed them, their size, and each one's own Sand background.
const PEBBLES: [[f64; 2]; 3] = [[435.0, 270.0], [800.0, 300.0], [590.0, 475.0]];
const PEBBLE: [f32; 2] = [144.0, 96.0];
const PEBBLE_FILLS: [[u8; 4]; 3] = [[80, 120, 200, 255], [135, 80, 190, 255], [185, 125, 50, 255]];
const PEBBLE_ROUNDNESS: f32 = 12.0;

/// The old framing of the opened workspace (`showoff/screenshot.rs::frame_workspace`).
const FRAME_MARGIN: f64 = 80.0;
const FRAME_MAX_ZOOM: f64 = 0.65;

/// One of the store's kinds at `at` (the centre of its box, from the canvas's origin), `size`
/// (`None`: the store's), with the settings a new one starts with.
fn tool(kind: &str, at: [f64; 2], size: Option<[f32; 2]>) -> Option<NewItem> {
    let entry = crate::store::KINDS.iter().find(|e| e.kind == kind)?;
    Some(NewItem { placement: new_placement(Content::Native { kind: Text::from(entry.kind) }, at, size.unwrap_or(entry.size), entry.name), area: None, settings: crate::store::starting_settings(entry.kind) })
}

/// A Sand of `kind` holding `text` in one area, titled by its first line.
fn sand(kind: &str, text: &str, editable: bool, at: [f64; 2], size: [f32; 2]) -> NewItem {
    let def = SandDef { areas: vec![TextArea::new(editable, text)], ..SandDef::default() };
    let title = text.lines().next().unwrap_or("Note");
    NewItem { placement: new_placement(Content::Native { kind: Text::from(kind) }, at, size, title), area: None, settings: crate::sands::sand_settings(&def) }
}

/// A text Sand holding `text`.
fn note(text: &str, editable: bool, at: [f64; 2], size: [f32; 2]) -> NewItem {
    sand(if editable { crate::sands::EDITABLE } else { crate::sands::TEXT }, text, editable, at, size)
}

/// Pebble `i`: a plain text Sand in its own Sand background and roundness, with Record `uid`
/// attached.
fn pebble(i: usize, uid: &str) -> NewItem {
    let mut n = note(&format!("Physics {}", i + 1), false, PEBBLES[i], PEBBLE);
    let mut own = TokenOverrides::default();
    own.set(Token::SandBackground, TokenValue::Color(PEBBLE_FILLS[i]));
    own.set(Token::Roundness, TokenValue::Number(PEBBLE_ROUNDNESS));
    if let Ok(json) = serde_json::to_string(&own) {
        n.settings.push((Text::from(crate::theme::ITEM_KEY), Value::Text(Text::from(json.as_str()))));
    }
    n.settings.push((Text::from(crate::item_properties::KEY), Value::Text(Text::from(uid))));
    n
}

/// The Protein filter of what the playground's force moves: the Records that say "showoff-physics"
/// (the pebbles' Records hold [`KIND_TEXT`]), as the old rule "Kind = showoff-physics" took the
/// Sands whose properties said so.
fn filter() -> String {
    serde_json::json!({ "source": "record", "where": [{ "any": [{ "text_contains": KIND }] }] }).to_string()
}

/// The physics playground: a circle that attracts the pebbles' Records to its centre, its reach
/// the circle itself.
fn playground() -> NewItem {
    let mut spec = Spec::new(Outline::Circle);
    spec.name = Arc::from(PLAYGROUND);
    spec.reach = Reach::Shape(0.0);
    spec.pull = Some(Pull { repel: false, newtonian: false, strength: STRENGTH });
    spec.filter = Arc::from(filter());
    let alpha = (AREA_OPACITY * 255.0).round() as u8;
    spec.background = Some([AREA_RGB[0], AREA_RGB[1], AREA_RGB[2], alpha]);
    let size = [AREA_SIDE, AREA_SIDE];
    let mut placement = new_placement(Content::Area, AREA_AT, size, PLAYGROUND);
    // Its stand-in while it is not built shows the canvas through, as a drawn Area's does.
    placement.summary.colour = 0;
    let record = crate::areas::record_of(placement.pid, &spec, size);
    NewItem { placement, area: Some(record), settings: crate::areas::settings_of(&spec) }
}

/// The Map Castle looking where the old one did (latitude −15, longitude −47, zoom 1.8).
fn map() -> Option<NewItem> {
    let mut n = tool(crate::spaces::tools::MAP, [-1_520.0, 100.0], None)?;
    let saved = serde_json::json!({ "camera": { "center": { "latitude": -15.0, "longitude": -47.0 }, "zoom": 1.8 } });
    n.settings.retain(|(k, _)| &**k != "map.castle");
    n.settings.push((Text::from("map.castle"), Value::Text(Text::from(saved.to_string().as_str()))));
    Some(n)
}

/// What a new Showoff workspace holds, bottom to top (the Area first, so the pebbles are above
/// it), for the pebbles' Records `uids`.
pub fn items(uids: &[Arc<str>; 3]) -> Vec<NewItem> {
    let mut out = vec![playground()];
    out.push(note(NOTE, true, [-650.0, -150.0], [340.0, 260.0]));
    out.extend(tool(crate::life::TIME_CASTLE, [640.0, -220.0], Some([360.0, 360.0])));
    out.push(sand(crate::sands::SQUARE, MESH, false, [-230.0, -230.0], [400.0, 340.0]));
    out.extend(map());
    out.push(note(WORKBENCH, false, [-740.0, 440.0], [375.0, 248.0]));
    out.push(note(BRACKET, false, [-240.0, 640.0], [238.0, 114.0]));
    out.push(note(GRAVITY, false, [150.0, 220.0], [218.0, 120.0]));
    out.extend((0..3).map(|i| pebble(i, &uids[i])));
    out
}

/// The box of `items`, workspace units: x, y, width, height.
fn bounds(items: &[NewItem]) -> [f64; 4] {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for n in items {
        let (c, s) = (n.placement.pos.offset, n.placement.natural);
        for k in 0..2 {
            lo[k] = lo[k].min(c[k] - f64::from(s[k]) * 0.5);
            hi[k] = hi[k].max(c[k] + f64::from(s[k]) * 0.5);
        }
    }
    [lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]]
}

/// "Showoff workspace": the workspace named "showoff" shown; made and filled first when there is
/// none.
pub fn open(w: &mut World) {
    if let Some((pid, _)) = crate::workspace::named(w).into_iter().find(|(_, name)| &**name == NAME) {
        crate::workspace::show(w, pid);
        return;
    }
    let made = crate::workspace::create(w, NAME, Box::new(|w: &mut World, stage: Option<u8>| placed(w, stage)));
    if made.is_none() {
        w.notices.push(Arc::from(NO_ROOM));
    }
}

/// The pebbles' Records, made in the user's Cell under identities chosen here, so the pebbles and
/// the playground's filter name them before they exist.
fn pebble_records(w: &mut World) -> [Arc<str>; 3] {
    let uids: [Arc<str>; 3] = std::array::from_fn(|_| lince_tools_records::create::identity());
    for (i, uid) in uids.iter().enumerate() {
        let action = RecordAction::Create {
            identity: uid.clone(),
            head: Arc::from(format!("Physics {}", i + 1)),
            body: Arc::from(KIND_TEXT),
            slug: None,
            quantity: None,
            start: None,
            due: None,
            estimate: None,
            assertions: Vec::new(),
            assignees: Vec::new(),
            logs: Vec::new(),
        };
        w.action(None, &action.json());
    }
    uids
}

/// The new workspace placed by the Stage (or not: `None`): shown, filled, and framed. The
/// additions are carried out by the Stage thread after the show, into the workspace the canvas
/// shows then, at the canvas's origin whatever the view's camera is.
fn placed(w: &mut World, stage: Option<u8>) {
    let shown = stage.and_then(|_| crate::workspace::named(w).into_iter().find(|(_, name)| &**name == NAME));
    let Some((pid, _)) = shown else {
        w.notices.push(Arc::from(NO_ROOM));
        return;
    };
    crate::workspace::show(w, pid);
    // Its physics on, as the old workspaces ran: the playground moves the pebbles from the start.
    crate::workspace::set_physics(w, pid, true);
    let uids = pebble_records(w);
    let items = items(&uids);
    let frame = bounds(&items);
    let Some(adder) = w.ext::<crate::store::Placing>().and_then(|p| p.adder.clone().map(|a| (a, p.view))) else { return };
    let kept = items.clone();
    let sent = adder.0.send_at(Some([0.0, 0.0]), Request {
        items,
        groups: Vec::new(),
        world: Default::default(),
        view: adder.1,
        poster: w.poster(),
        done: Box::new(move |w: &mut World, ids: &[Option<ItemId>]| {
            for (n, id) in kept.iter().zip(ids) {
                if let Some(item) = *id {
                    crate::store::declare(w, item, n);
                }
            }
            // The camera frames what the workspace holds, as the old opened it.
            if let Some(item) = ids.iter().flatten().next() {
                w.camera(*item, CameraOp::Frame { rect: frame, margin: FRAME_MARGIN, max_zoom: FRAME_MAX_ZOOM });
            }
            crate::sands::place_model_bytes(w, MODEL, SCULPTURE, [-230.0, 400.0]);
        }),
    });
    if !sent {
        w.notices.push(Arc::from("The Showoff workspace is empty: its Sands could not be placed."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uids() -> [Arc<str>; 3] {
        std::array::from_fn(|_| lince_tools_records::create::identity())
    }

    #[test]
    fn the_showoff_places_the_old_items_where_the_old_did() {
        let all = items(&uids());
        // The Area, the note, the Time Castle, the mesh's Square, the Map, the workbench, the
        // bracket, the gravity note and three pebbles (the sculpture follows as a model).
        assert_eq!(all.len(), 11);
        assert!(matches!(all[0].placement.content, Content::Area) && all[0].area.is_some());
        assert!(crate::areas::is_drawn(&all[0].settings));
        let at = |title: &str| all.iter().find(|n| &*n.placement.summary.title == title).map(|n| (n.placement.pos.offset, n.placement.natural)).expect(title);
        assert_eq!(at("showoff"), ([-650.0, -150.0, 0.0], [340.0, 260.0]));
        assert_eq!(at("Time Castle"), ([640.0, -220.0, 0.0], [360.0, 360.0]));
        assert_eq!(at(PLAYGROUND), ([620.0, 350.0, 0.0], [500.0, 500.0]));
        assert_eq!(at("Physics 2"), ([800.0, 300.0, 0.0], [144.0, 96.0]));
        assert_eq!(at("Map").1, [900.0, 680.0]);
        // The content's box: from the Map's left edge to Physics 2's right (placed where the old
        // placed it, before the Area pulls it in), the Time Castle's top to the bracket's bottom.
        assert_eq!(bounds(&all), [-1_970.0, -400.0, 2_842.0, 1_097.0]);
    }

    #[test]
    fn the_playground_attracts_the_pebbles_records_only() {
        let u = uids();
        let all = items(&u);
        let spec = crate::areas::from_saved(PLAYGROUND, [500.0, 500.0], all[0].area.as_ref(), &all[0].settings);
        assert_eq!(spec.pull, Some(Pull { repel: false, newtonian: false, strength: 180.0 }));
        assert_eq!(spec.reach, Reach::Shape(0.0));
        assert_eq!(spec.background, Some([80, 170, 210, 56]));
        let _: protein::Protein = serde_json::from_str(&spec.filter).expect("the filter is a Protein");
        assert_eq!(lince_tools_workspace::areas::view::readable_filter(&spec.filter), "Text contains showoff-physics");
        for (i, uid) in u.iter().enumerate() {
            let p = all.iter().find(|n| &*n.placement.summary.title == format!("Physics {}", i + 1)).expect("pebble");
            assert!(p.settings.iter().any(|(k, v)| &**k == crate::item_properties::KEY && *v == Value::Text(Text::from(&**uid))));
            let own = p.settings.iter().find(|(k, _)| &**k == crate::theme::ITEM_KEY).and_then(|(_, v)| if let Value::Text(t) = v { crate::theme::tokens_of(t) } else { None }).expect("its own look");
            assert_eq!(own.0.get(&Token::SandBackground), Some(&TokenValue::Color(PEBBLE_FILLS[i])));
            assert_eq!(own.0.get(&Token::Roundness), Some(&TokenValue::Number(12.0)));
        }
    }
}
