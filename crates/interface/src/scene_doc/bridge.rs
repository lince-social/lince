//! The link between a scene document's placement and a canvas item in a Room (the workspace
//! components' `scene::bridge`, parity EM61 and EM62): the Program's part.
//!
//! The scene's root uses one Room's frame: a placement's metres are the item's place in that
//! frame, 100 canvas units to the metre, turned by the Room's home orientation around its home.
//! A binding names the Room and the item by their persistent ids, written as the backend's
//! placement identities (`placement_` and the id's 26 digits), so a binding saved here is one the
//! backend accepts.
//!
//! Everything here is plain computation over a [`Canvas`]: the saved scene as the journal holds
//! it, what is selected, and the Records attached to those items. It is gathered once per
//! command — the Stage thread gives the selection and the journal's copy ([`StageFacts`]), a
//! thread of its own waits for the copy — and the command then runs on a worker with it. What
//! must change on the canvas comes back as a [`Move`], which the Stage carries out and saves
//! (`Adder::carry`).
//!
//! A drag of the linked item reaches the document through the batches the Stage saves
//! ([`saw`], called where the Stage's sink takes a batch): a new position of a watched placement
//! that this module did not ask for is told to Content, which records the scene edit.

use std::sync::{Arc, Mutex, mpsc};

use lince_content::jobs::Poster;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_scene::{Batch, Content, Pid, PlacementValue, Quat, SceneOp, WorldPos};
use lince_workspace::scene::bridge as ui;
use nucleus::canvas::scene::{CanvasBinding, Handle, Scene};
use nucleus::karma::DecimalValue;

/// What the Stage thread knows for a command: the selected elements with their persistent ids,
/// the element of the placement asked about, and the journal's copy of the saved scene on its way.
pub struct StageFacts {
    pub selected: Vec<(ItemId, Option<Pid>)>,
    pub linked: Option<ItemId>,
    pub scene: Option<mpsc::Receiver<lince_scene::Scene>>,
}

impl std::fmt::Debug for StageFacts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StageFacts")
            .field("selected", &self.selected)
            .field("linked", &self.linked)
            .finish_non_exhaustive()
    }
}

/// What the Stage thread hands its facts to, there (it only sends them on).
pub type Facts = Box<dyn FnOnce(StageFacts) + Send>;

/// What a command reads of the canvas.
#[derive(Clone, Debug, Default)]
pub struct Canvas {
    /// The saved workspace the canvas shows.
    pub active: Option<Pid>,
    /// The selected elements' persistent ids (`None`: an element that is not saved).
    pub selected: Vec<Option<Pid>>,
    /// The saved scene (`None`: the journal did not answer).
    pub scene: Option<lince_scene::Scene>,
    /// The Records attached to elements through Item controls, by placement.
    pub attached: Vec<(Pid, Arc<str>)>,
}

/// The linked item and its Room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub placement: Pid,
    pub room: Pid,
}

/// A linked item's new place on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    pub placement: Pid,
    pub pos: WorldPos,
}

const DIGITS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const PREFIX: &str = "placement_";

/// A persistent id as the backend's placement identity.
pub fn uid(pid: Pid) -> String {
    let mut out = String::with_capacity(PREFIX.len() + 26);
    out.push_str(PREFIX);
    for index in (0..26).rev() {
        out.push(char::from(DIGITS[((pid.0 >> (index * 5)) & 31) as usize]));
    }
    out
}

/// The persistent id a placement identity written by [`uid`] names.
pub fn pid_of(uid: &str) -> Option<Pid> {
    let body = uid.strip_prefix(PREFIX)?;
    if body.len() != 26 {
        return None;
    }
    let mut value: u128 = 0;
    for (i, byte) in body.bytes().enumerate() {
        let digit = DIGITS.iter().position(|d| *d == byte)? as u128;
        if i == 0 && digit > 7 {
            return None;
        }
        value = (value << 5) | digit;
    }
    Some(Pid(value))
}

fn rotate(q: Quat, v: [f64; 3]) -> [f64; 3] {
    let [x, y, z, s] = q.map(f64::from);
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let u = [x, y, z];
    let uv = cross(u, v);
    let uuv = cross(u, uv);
    [
        v[0] + 2.0 * (s * uv[0] + uuv[0]),
        v[1] + 2.0 * (s * uv[1] + uuv[1]),
        v[2] + 2.0 * (s * uv[2] + uuv[2]),
    ]
}

fn inverse(q: Quat) -> Quat {
    [-q[0], -q[1], -q[2], q[3]]
}

/// A decimal's value in canvas units.
fn units(metres: DecimalValue) -> f64 {
    metres.mantissa() as f64 / 10_f64.powi(i32::from(metres.scale())) * ui::UNITS_PER_METRE
}

/// Canvas units as exact metres: the shortest decimal that reads back as the same number.
fn metres(position: [f64; 3]) -> Result<[DecimalValue; 3], String> {
    let mut values = [DecimalValue::from_integer(0); 3];
    for (value, units) in values.iter_mut().zip(position) {
        let m = units / ui::UNITS_PER_METRE;
        *value = DecimalValue::parse_inferred(&m.to_string())
            .or_else(|_| {
                DecimalValue::parse_inferred(
                    format!("{m:.18}")
                        .trim_end_matches('0')
                        .trim_end_matches('.'),
                )
            })
            .map_err(|e| e.to_string())?;
    }
    Ok(values)
}

fn saved(canvas: &Canvas) -> Result<&lince_scene::Scene, String> {
    canvas
        .scene
        .as_ref()
        .ok_or_else(|| ui::NO_CANVAS.to_string())
}

/// The item and the Room a binding names, checked: both of the shown workspace, the item a
/// member of that Room, in no group.
pub fn resolve(canvas: &Canvas, b: &CanvasBinding) -> Result<Target, String> {
    let scene = saved(canvas)?;
    let (Some(placement), Some(room)) = (pid_of(&b.placement), pid_of(&b.room)) else {
        return Err(ui::MISSING.into());
    };
    let here = |workspace: Pid| canvas.active.is_none_or(|a| a == workspace);
    let p = scene
        .placements
        .get(&placement)
        .filter(|p| here(p.workspace))
        .ok_or(ui::MISSING)?;
    let r = scene
        .rooms
        .get(&room)
        .filter(|r| here(r.workspace))
        .ok_or(ui::MISSING)?;
    if !p.room.is_some_and(|m| m.room == r.pid) || !r.home.is_finite() {
        return Err(ui::NOT_A_MEMBER.into());
    }
    if p.group.is_some() {
        return Err(ui::NOT_LOCAL.into());
    }
    Ok(Target { placement, room })
}

/// The Record the canvas item stands for: the one of the row it shows, or the one attached to
/// it; two different ones are refused.
fn record(canvas: &Canvas, placement: Pid) -> Result<Option<String>, String> {
    let scene = saved(canvas)?;
    let produced = match scene.placements.get(&placement).map(|p| &p.content) {
        Some(Content::Member { record, .. }) if !record.is_empty() => Some(record.to_string()),
        _ => None,
    };
    let attached = canvas
        .attached
        .iter()
        .find(|(pid, _)| *pid == placement)
        .map(|(_, uid)| uid.to_string());
    if attached.is_some() && produced.is_some() && attached != produced {
        return Err(ui::TWO_RECORDS.into());
    }
    Ok(attached.or(produced))
}

/// The item's place in its Room's frame, in canvas units.
fn local(canvas: &Canvas, t: Target) -> Result<[f64; 3], String> {
    let scene = saved(canvas)?;
    let (Some(p), Some(r)) = (scene.placements.get(&t.placement), scene.rooms.get(&t.room)) else {
        return Err(ui::MISSING.into());
    };
    let at = p.pos.units_from(r.home.cell);
    let offset = [
        at[0] - r.home.offset[0],
        at[1] - r.home.offset[1],
        at[2] - r.home.offset[2],
    ];
    Ok(rotate(inverse(r.home_orient), offset))
}

/// The binding's target, with the Record of the canvas item equal to the linked placement's.
fn target(canvas: &Canvas, scene: &Scene) -> Result<Target, String> {
    let b = scene.canvas.as_ref().ok_or("No canvas binding.")?;
    let t = resolve(canvas, b)?;
    if record(canvas, t.placement)?
        != scene
            .slot(&b.handle)
            .ok_or("Missing linked occurrence.")?
            .record
    {
        return Err(ui::RECORD_DIFFERS.into());
    }
    Ok(t)
}

/// Links the one selected canvas item to placement `handle` of `scene`: the placement takes the
/// item's place in its Room and its Record.
pub fn bind(canvas: &Canvas, scene: &mut Scene, handle: &Handle) -> Result<(), String> {
    if scene.canvas.is_some() {
        return Err(ui::ALREADY_BOUND.into());
    }
    let placement = match canvas.selected.as_slice() {
        [Some(pid)] => *pid,
        [None] => return Err(ui::NEEDS_IDENTITY.into()),
        _ => return Err(ui::ONE_ITEM.into()),
    };
    let member = saved(canvas)?
        .placements
        .get(&placement)
        .ok_or(ui::MISSING)?
        .room
        .ok_or(ui::JOIN_FIRST)?;
    let binding = CanvasBinding {
        handle: handle.clone(),
        room: uid(member.room),
        placement: uid(placement),
    };
    let t = resolve(canvas, &binding)?;
    let record = record(canvas, t.placement)?;
    let slot = scene.slot(handle).ok_or("Select a model placement.")?;
    if slot.record.is_some() && slot.record != record {
        return Err(ui::OTHER_RECORD.into());
    }
    let mut next = scene.clone();
    next.edit(handle, metres(local(canvas, t)?)?, record)?;
    next.canvas = Some(binding);
    next.validate()?;
    *scene = next;
    Ok(())
}

/// Where the linked item goes for `scene`'s coordinates: `None` without a binding or when the
/// item stands there already, the reason when the binding does not hold. Everything is checked
/// before anything moves.
pub fn projection(canvas: Option<&Canvas>, scene: &Scene) -> Result<Option<Move>, String> {
    let Some(b) = &scene.canvas else {
        return Ok(None);
    };
    let canvas = canvas.ok_or(ui::NO_CANVAS)?;
    let t = target(canvas, scene)?;
    let room = saved(canvas)?.rooms.get(&t.room).ok_or(ui::MISSING)?;
    let coordinates = scene
        .slot(&b.handle)
        .ok_or("Missing linked occurrence.")?
        .metres;
    let turned = rotate(room.home_orient, coordinates.map(units));
    let pos = WorldPos {
        cell: room.home.cell,
        offset: [
            room.home.offset[0] + turned[0],
            room.home.offset[1] + turned[1],
            room.home.offset[2] + turned[2],
        ],
    };
    if !pos.is_finite() || pos.offset.iter().any(|v| v.abs() > 1e15) {
        return Err(ui::OUT_OF_RANGE.into());
    }
    let now = local(canvas, t)?;
    if coordinates
        .iter()
        .zip(now)
        .all(|(metres, now)| (units(*metres) - now).abs() <= IN_PLACE)
    {
        return Ok(None);
    }
    Ok(Some(Move {
        placement: t.placement,
        pos: pos.normalized(),
    }))
}

/// The linked placement's persistent id, when `scene` has a binding written here.
pub fn linked(scene: &Scene) -> Option<Pid> {
    scene.canvas.as_ref().and_then(|b| pid_of(&b.placement))
}

/// How far, in canvas units, the item may stand from its placement's coordinates and still be
/// in place: below what a decimal read back from a position can differ by.
const IN_PLACE: f64 = 1e-6;

/// The scene after the linked item was moved on the canvas: its placement takes the item's
/// place on the axes that moved. `None` when the item stands where the placement says.
pub fn dragged(canvas: &Canvas, scene: &Scene) -> Result<Option<Scene>, String> {
    let t = target(canvas, scene)?;
    let handle = scene
        .canvas
        .as_ref()
        .ok_or("No canvas binding.")?
        .handle
        .clone();
    let slot = scene.slot(&handle).ok_or("Missing linked occurrence.")?;
    let now = local(canvas, t)?;
    let exact = metres(now)?;
    let mut coordinates = slot.metres;
    let mut moved = false;
    for i in 0..3 {
        if (now[i] - units(slot.metres[i])).abs() > IN_PLACE {
            coordinates[i] = exact[i];
            moved = true;
        }
    }
    if !moved {
        return Ok(None);
    }
    let mut next = scene.clone();
    next.edit(&handle, coordinates, slot.record.clone())?;
    Ok((next != *scene).then_some(next))
}

/// The placements whose saved positions are watched, each with the position this module asked
/// for last (its own move is not a drag), and Content's poster.
struct Watching {
    poster: Poster,
    placements: Vec<(Pid, Option<[f64; 3]>)>,
}

static WATCH: Mutex<Option<Watching>> = Mutex::new(None);

/// Watches exactly `placements` (the linked items of the open documents).
pub fn watch(poster: Poster, placements: &[Pid]) {
    let Ok(mut guard) = WATCH.lock() else { return };
    if placements.is_empty() {
        *guard = None;
        return;
    }
    let before = guard.take().map(|w| w.placements).unwrap_or_default();
    let placements = placements
        .iter()
        .map(|pid| {
            (
                *pid,
                before.iter().find(|(p, _)| p == pid).and_then(|(_, e)| *e),
            )
        })
        .collect();
    *guard = Some(Watching { poster, placements });
}

/// The next saved position of `placement` equal to `pos` is this module's own.
pub fn expect(placement: Pid, pos: WorldPos) {
    if let Ok(mut guard) = WATCH.lock()
        && let Some(entry) = guard
            .as_mut()
            .and_then(|w| w.placements.iter_mut().find(|(p, _)| *p == placement))
    {
        entry.1 = Some(pos.to_units());
    }
}

/// A batch the Stage saves (on the Stage thread, where its sink takes it): a watched
/// placement's new position that was not asked for here is a drag, told to Content. Costs one
/// uncontended lock while nothing is linked.
pub fn saw(batch: &Batch) {
    let Ok(mut guard) = WATCH.lock() else { return };
    let Some(watching) = guard.as_mut() else {
        return;
    };
    for op in &batch.ops {
        let SceneOp::SetPlacement {
            pid,
            value: PlacementValue::Pos(pos),
        } = op
        else {
            continue;
        };
        let Some(entry) = watching.placements.iter_mut().find(|(p, _)| p == pid) else {
            continue;
        };
        if entry.1.take() == Some(pos.to_units()) {
            continue;
        }
        let placement = *pid;
        watching
            .poster
            .post(move |w: &mut World| super::moved(w, placement));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::{Placement, Room, RoomMember, RoomRole};

    fn canvas_with(pos: [f64; 3], home: [f64; 3], orient: Quat) -> (Canvas, Pid, Pid) {
        let (ws, room, item) = (Pid::generate(), Pid::generate(), Pid::generate());
        let mut scene = lince_scene::Scene::default();
        scene.rooms.insert(
            room,
            Room {
                pid: room,
                workspace: ws,
                name: "Workshop".into(),
                home: WorldPos::from_units(home),
                home_orient: orient,
                ambient: [1.0; 4],
                parent: None,
            },
        );
        let mut p = Placement::new(
            item,
            ws,
            Content::Native {
                kind: "square".into(),
            },
            WorldPos::from_units(pos),
            [100.0, 100.0],
        );
        p.room = Some(RoomMember {
            room,
            role: RoomRole::Content,
        });
        scene.placements.insert(item, p);
        (
            Canvas {
                active: Some(ws),
                selected: vec![Some(item)],
                scene: Some(scene),
                attached: Vec::new(),
            },
            item,
            room,
        )
    }

    #[test]
    fn an_identity_reads_back_as_its_id() {
        let pid = Pid::generate();
        let text = uid(pid);
        assert!(nucleus::valid_uid(&text, "placement"), "{text}");
        assert_eq!(pid_of(&text), Some(pid));
        assert_eq!(pid_of("placement_short"), None);
        assert_eq!(pid_of(&text.replace("placement_", "canvas_")), None);
    }

    #[test]
    fn linking_takes_the_items_place_in_its_room() {
        let (canvas, item, room) = canvas_with(
            [350.0, -120.0, 25.0],
            [100.0, 80.0, 0.0],
            lince_scene::IDENTITY,
        );
        let mut scene = Scene::default();
        let handle = scene.add_part("Bracket").unwrap();
        bind(&canvas, &mut scene, &handle).unwrap();
        let b = scene.canvas.clone().unwrap();
        assert_eq!(
            (pid_of(&b.placement), pid_of(&b.room)),
            (Some(item), Some(room))
        );
        let m = scene.slot(&handle).unwrap().metres.map(|d| d.to_string());
        assert_eq!(m, ["2.5".to_string(), "-2".to_string(), "0.25".to_string()]);
        assert_eq!(projection(Some(&canvas), &scene), Ok(None));
        assert_eq!(dragged(&canvas, &scene).unwrap(), None);
        assert_eq!(
            bind(&canvas, &mut scene, &handle),
            Err(ui::ALREADY_BOUND.to_string())
        );
        let three = DecimalValue::parse_inferred("3").unwrap();
        let slot = scene.slot(&handle).unwrap().clone();
        scene
            .edit(
                &handle,
                [three, slot.metres[1], slot.metres[2]],
                slot.record,
            )
            .unwrap();
        let mv = projection(Some(&canvas), &scene).unwrap().expect("a move");
        assert_eq!(
            (mv.placement, mv.pos.to_units()),
            (item, [400.0, -120.0, 25.0])
        );
        assert_eq!(projection(None, &scene), Err(ui::NO_CANVAS.to_string()));
    }

    #[test]
    fn a_drag_changes_only_the_axes_that_moved() {
        let (mut canvas, item, _) =
            canvas_with([100.0, 0.0, 0.0], [0.0, 0.0, 0.0], lince_scene::IDENTITY);
        let mut scene = Scene::default();
        let handle = scene.add_part("Bracket").unwrap();
        bind(&canvas, &mut scene, &handle).unwrap();
        canvas
            .scene
            .as_mut()
            .unwrap()
            .placements
            .get_mut(&item)
            .unwrap()
            .pos = WorldPos::from_units([100.0, 250.0, 0.0]);
        let next = dragged(&canvas, &scene).unwrap().expect("moved");
        assert_eq!(
            next.slot(&handle).unwrap().metres.map(|d| d.to_string()),
            ["1".to_string(), "2.5".to_string(), "0".to_string()]
        );
    }

    #[test]
    fn linking_is_refused_with_its_reason() {
        let (mut canvas, item, _) = canvas_with([0.0; 3], [0.0; 3], lince_scene::IDENTITY);
        let mut scene = Scene::default();
        let handle = scene.add_part("Bracket").unwrap();
        canvas.selected = Vec::new();
        assert_eq!(
            bind(&canvas, &mut scene, &handle),
            Err(ui::ONE_ITEM.to_string())
        );
        canvas.selected = vec![None];
        assert_eq!(
            bind(&canvas, &mut scene, &handle),
            Err(ui::NEEDS_IDENTITY.to_string())
        );
        canvas.selected = vec![Some(item)];
        canvas
            .scene
            .as_mut()
            .unwrap()
            .placements
            .get_mut(&item)
            .unwrap()
            .room = None;
        assert_eq!(
            bind(&canvas, &mut scene, &handle),
            Err(ui::JOIN_FIRST.to_string())
        );
    }

    #[test]
    fn a_room_turned_a_quarter_turns_the_frame() {
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let (canvas, _, _) = canvas_with([0.0, 200.0, 0.0], [0.0; 3], [0.0, 0.0, h, h]);
        let mut scene = Scene::default();
        let handle = scene.add_part("Bracket").unwrap();
        bind(&canvas, &mut scene, &handle).unwrap();
        let m = scene.slot(&handle).unwrap().metres;
        assert!(
            (units(m[0]) - 200.0).abs() < 1e-3 && units(m[1]).abs() < 1e-3,
            "{m:?}"
        );
    }
}
