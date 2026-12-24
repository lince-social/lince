//! Narrow edits on ordinary native placements. All validation, including
//! resolving forward links, completes before the single journal commit.
use super::*;
use crate::adding::{NewItem, new_placement};
use lince_controls::theme::{Token, TokenOverrides, TokenValue};
use lince_sands::sand::TextArea;
use lince_scene::{Group, NewPlacement, PlacementValue, Value as Setting, WorldPos, ZAt};

/// Keep optimistic journal checks in one place. Tests use the same operations
/// on an isolated scene and can interleave user edits before commit.
pub(super) trait Canvas {
    fn read(&mut self) -> Result<(View, u64, Scene), String>;
    fn commit(
        &mut self,
        version: u64,
        ops: Vec<SceneOp>,
        refresh: Vec<NewItem>,
        scene: &Scene,
        live: Box<dyn FnOnce() -> bool + Send>,
    ) -> Result<bool, String>;
}
impl Canvas for Host {
    fn read(&mut self) -> Result<(View, u64, Scene), String> {
        Host::read(self)
    }
    fn commit(
        &mut self,
        version: u64,
        ops: Vec<SceneOp>,
        refresh: Vec<NewItem>,
        scene: &Scene,
        live: Box<dyn FnOnce() -> bool + Send>,
    ) -> Result<bool, String> {
        Host::commit(self, version, ops, refresh, scene, live)
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Piece {
    id: String,
    kind: Option<String>,
    text: Option<String>,
    from_text: Option<String>,
    button: Option<String>,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f32>,
    height: Option<f32>,
    group: Option<String>,
    target: Option<String>,
    tone: Option<String>,
}

/// A new note or label can ask for its own button in one object. Expand
/// it before grouping, layout and validation so the saved sketch has the
/// same two independent pieces and local link as an explicit square.
fn pair_buttons(list: &mut Vec<Piece>, pieces: &Pieces, automatic: bool) -> Result<(), String> {
    if !list.iter().any(|p| p.button.is_some()) {
        return Ok(());
    }
    let mut ids: BTreeSet<_> = pieces.ids.keys().cloned().collect();
    ids.extend(list.iter().map(|p| p.id.clone()));
    let mut buttons = Vec::new();
    for (index, p) in list.iter().enumerate() {
        let Some(label) = &p.button else { continue };
        if !automatic
            || !matches!(p.kind.as_deref(), Some("note" | "text"))
            || label.trim().is_empty()
            || p.target.is_some()
            || list
                .iter()
                .any(|q| q.target.as_deref() == Some(p.id.as_str()))
        {
            return Err(
                "The button could not be paired. Nothing changed. Retry the whole edit \
                 using button only on a new note or text. Give it a visible label. \
                 Omit positions and separate squares for the same item."
                    .into(),
            );
        }
        // Leave room in the 64-character alias for "_button" and a
        // three-digit suffix. A sketch holds at most 128 pieces.
        let stem = p.id.chars().take(54).collect::<String>();
        let mut id = format!("{stem}_button");
        let mut suffix = 2;
        while !ids.insert(id.clone()) {
            id = format!("{stem}_button{suffix}");
            suffix += 1;
        }
        buttons.push((
            index,
            Piece {
                id,
                kind: Some("square".into()),
                target: Some(p.id.clone()),
                text: Some(label.clone()),
                group: p.group.clone(),
                ..Piece::default()
            },
        ));
    }
    for (index, button) in buttons.into_iter().rev() {
        list.insert(index + 1, button);
    }
    Ok(())
}

impl Pieces {
    fn remember_note(&mut self, scene: &Scene, pid: Pid) {
        let Some(item) = saved(scene, pid) else {
            return;
        };
        if kind(&item.placement) == Some(sands::EDITABLE)
            && let Some(first) = sands::sand_def(sands::EDITABLE, &item.settings)
                .areas
                .first()
        {
            self.written.insert(pid, first.text.clone());
        }
    }

    fn edited_since_write(&self, pid: Pid, text: &str) -> bool {
        self.written.get(&pid).is_some_and(|last| &**last != text)
    }
}

fn alias(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err("Choose a short id using letters, digits, - or _".into());
    }
    Ok(())
}

/// A model may say "Gate 12" instead of "gate12". Keep every possible id
/// literal. For a new button, words that cannot be an id can name exactly
/// one fixed label created in its group by this same edit. Never search the
/// canvas, guess between duplicates or relink a person's existing button.
fn button_target<'a>(button: &'a Piece, batch: &'a [Piece]) -> Option<&'a str> {
    let target = button.target.as_deref()?;
    if button.kind.as_deref() != Some("square")
        || button.group.is_none()
        || target.trim().is_empty()
        || alias(target).is_ok()
    {
        return Some(target);
    }
    let mut labels = batch.iter().filter(|p| {
        p.group == button.group
            && p.kind.as_deref() == Some("text")
            && p.text.as_deref() == Some(target)
    });
    match (labels.next(), labels.next()) {
        (Some(label), None) => Some(&label.id),
        _ => Some(target),
    }
}

// Fiote can already have chosen a name like "copy_3" or "copy_group_1".
// Keep every original address stable when adding an independent copy.
fn name_copy(names: &mut BTreeMap<String, Pid>, prefix: &str, pid: Pid) {
    let mut number = names.len();
    while names.contains_key(&format!("{prefix}_{number}")) {
        number += 1;
    }
    names.insert(format!("{prefix}_{number}"), pid);
}

fn apply_tone(own: &mut TokenOverrides, tone: &str) -> Result<(), String> {
    let (bg, ink, border) = match tone {
        "ink" => ([26, 31, 39, 255], [244, 247, 250, 255], [63, 72, 87, 255]),
        "paper" => (
            [245, 246, 248, 255],
            [31, 39, 50, 255],
            [215, 219, 226, 255],
        ),
        "accent" => (
            [37, 80, 140, 255],
            [255, 255, 255, 255],
            [67, 110, 170, 255],
        ),
        _ => return Err("Use ink, paper or accent for tone".into()),
    };
    for (key, value) in [
        (Token::SandBackground, bg),
        (Token::SandInk, ink),
        (Token::SandBorder, border),
    ] {
        own.set(key, TokenValue::Color(value));
    }
    Ok(())
}

pub(crate) fn free(scene: &Scene, ws: Pid, anchor: Option<Pid>, size: [f64; 2]) -> [f64; 2] {
    let space = &scene.workspaces[&ws];
    let [cx, cy, _] = space.cameras.flat.centre.to_units();
    let [x, y] = anchor
        .and_then(|id| scene.placements.get(&id))
        .map_or([cx, cy], |p| {
            let [x, y, _] = p.pos.to_units();
            [x + (p.natural[0] as f64 + size[0]) * 0.5 + 32., y]
        });
    free_near(scene, ws, [x, y], size, Direction::Nearest)
}

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    Nearest,
    Right,
}

fn free_near(
    scene: &Scene,
    ws: Pid,
    [x, y]: [f64; 2],
    size: [f64; 2],
    direction: Direction,
) -> [f64; 2] {
    let space = &scene.workspaces[&ws];
    // A Castle often covers the camera centre. Find the first free space
    // along each axis, so a new sketch can sit beside it without jumping a
    // whole grid cell or starting in a distant corner.
    let mut across = Vec::new();
    let mut down = Vec::new();
    for p in space
        .z_order
        .iter()
        .filter_map(|id| scene.placements.get(id))
    {
        if matches!(p.content, Content::Area) || (direction == Direction::Right && p.pin.is_some())
        {
            continue;
        }
        let [px, py, _] = p.pos.to_units();
        let [mut w, mut h] = p.natural.map(f64::from);
        if direction == Direction::Right && p.orientation.is_some() {
            w = w.hypot(h).hypot(f64::from(p.depth));
            h = w;
        }
        let dx = (size[0] + w) * 0.5 + 16.;
        let dy = (size[1] + h) * 0.5 + 16.;
        if (py - y).abs() < dy {
            across.push((px - dx, px + dx));
        }
        if direction == Direction::Nearest && (px - x).abs() < dx {
            down.push((py - dy, py + dy));
        }
    }
    // Merge overlapping blocked intervals. Positions exactly on the outer
    // edge still have the 16-unit gap.
    fn nearest(at: f64, mut spans: Vec<(f64, f64)>, direction: Direction) -> f64 {
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut run: Option<(f64, f64)> = None;
        for (lo, hi) in spans {
            if let Some((start, end)) = run
                && lo < end
            {
                run = Some((start, hi.max(end)));
            } else if lo < at {
                run = Some((lo, hi));
            } else {
                break;
            }
        }
        match run {
            Some((lo, hi)) if lo < at && at < hi => {
                if direction == Direction::Nearest && at - lo < hi - at {
                    lo
                } else {
                    hi
                }
            }
            _ => at,
        }
    }
    let side = nearest(x, across, direction);
    if direction == Direction::Right {
        return [side, y];
    }
    // On a landscape canvas there is usually more room on either side.
    let vertical = nearest(y, down, direction);
    if (side - x).abs() <= (vertical - y).abs() * 1.5 {
        [side, y]
    } else {
        [x, vertical]
    }
}

/// A list has one toggle per editable item in the same group. Match the
/// actual links, even when several buttons have the same caption. Leave
/// mixed cards, shared targets and unrelated groups in their supplied order.
fn list_buttons(pieces: &[Piece]) -> Option<BTreeMap<&str, usize>> {
    let group = pieces.first()?.group.as_ref()?;
    let mut notes = BTreeSet::new();
    let mut buttons = BTreeMap::new();
    for (i, piece) in pieces.iter().enumerate() {
        if piece.group.as_ref() != Some(group) {
            return None;
        }
        match piece.kind.as_deref()? {
            "note" => {
                notes.insert(piece.id.as_str());
            }
            "square" => {
                if buttons.insert(piece.target.as_deref()?, i).is_some() {
                    return None;
                }
            }
            _ => {}
        }
    }
    (notes.len() >= 2 && notes.iter().eq(buttons.keys())).then_some(buttons)
}

/// Give a new, unpositioned sketch real positions in the journal. Otherwise
/// the display separates overlapping pieces but inspection, saving and later
/// edits still see every centre at the origin.
fn arrange(
    scene: &Scene,
    ws: Pid,
    origin: [f64; 2],
    pieces: &[Piece],
    ops: &mut [SceneOp],
) -> Result<(), String> {
    const GAP: f64 = 16.;
    const HEIGHT: f64 = 480.;
    let mut placed: Vec<_> = ops
        .iter_mut()
        .filter_map(|op| match op {
            SceneOp::AddPlacement(item) => Some(&mut item.placement),
            _ => None,
        })
        .collect();
    if placed.len() != pieces.len() {
        return Err("Automatic layout needs one new placement per piece".into());
    }
    let buttons = list_buttons(pieces);
    let mut stack = Vec::new();
    let mut columns: Vec<[f64; 2]> = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        if buttons.is_some() && piece.kind.as_deref() == Some("square") {
            continue;
        }
        let button = buttons
            .as_ref()
            .and_then(|b| b.get(piece.id.as_str()))
            .copied();
        // Reserve the complete pair before wrapping. Oversize controls
        // still get individual columns, as do other tall pieces.
        let pair_height =
            button.map(|b| f64::from(placed[i].natural[1]) + GAP + f64::from(placed[b].natural[1]));
        for part in std::iter::once(i).chain(button) {
            let [width, height] = placed[part].natural.map(f64::from);
            let needed = pair_height
                .filter(|h| part == i && *h <= HEIGHT)
                .unwrap_or(height);
            if columns.last().is_none_or(|c| c[1] + GAP + needed > HEIGHT) {
                columns.push([0., 0.]);
            }
            let index = columns.len() - 1;
            let column = &mut columns[index];
            let top = if column[1] == 0. { 0. } else { column[1] + GAP };
            column[0] = column[0].max(width);
            column[1] = top + height;
            stack.push((part, index, top + height / 2.));
        }
    }
    let width = columns.iter().map(|c| c[0] + GAP).sum::<f64>() - GAP;
    let height = columns.iter().map(|c| c[1]).fold(0., f64::max);
    let [x, y] = free_near(scene, ws, origin, [width, height], Direction::Nearest);
    let mut left = x - width / 2.;
    let mut starts = Vec::new();
    for [width, height] in columns {
        starts.push([left + width / 2., y - height / 2.]);
        left += width + GAP;
    }
    for (piece, index, offset) in stack {
        let [x, top] = starts[index];
        let y = top + offset;
        if (x - origin[0]).abs() > 32768. || (y - origin[1]).abs() > 32768. {
            return Err("Create a smaller sketch near the workspace".into());
        }
        placed[piece].pos = WorldPos::from_units([x, y, 0.]);
    }
    Ok(())
}

/// Store placement is intentionally separate from copying a saved sketch.
/// Resolve exact public names and common "Demeter Sand" / "Demeter" shorthand.
/// Never guess from a partial match or synthesize a multi-item placement.
pub(super) fn store_castle(request: &Value) -> Result<crate::store::Entry, &'static str> {
    let name = request["name"]
        .as_str()
        .ok_or("Choose a Store Castle")?
        .trim()
        .to_lowercase();
    fn base(name: &str) -> &str {
        name.strip_suffix(" castle")
            .or_else(|| name.strip_suffix(" sand"))
            .unwrap_or(name)
    }
    let mut matches = crate::store::KINDS.iter().filter(|e| {
        e.group == lince_workspace::model::StoreGroup::Castles
            && (e.kind == name || base(&e.name.to_lowercase()) == base(&name))
    });
    let entry = *matches
        .next()
        .ok_or("No built-in Castle with that name. Use the exact Store name.")?;
    if matches.next().is_some() {
        return Err("Several Castles match. Ask which Store entry to use.");
    }
    if matches!(
        entry.kind,
        crate::files::COMMAND | crate::records::RELATION | "kanban" | crate::fiote::KIND
    ) || snapshot::protected_kind(entry.kind)
    {
        return Err("This Castle needs its own setup. Place it from the Store.");
    }
    Ok(entry)
}

/// Keep the requested direction even if the immediately adjacent spot is
/// occupied. No other placement is moved or exposed to the provider.
fn place_right(
    scene: &Scene,
    ws: Pid,
    anchor: Pid,
    entry: &crate::store::Entry,
) -> Result<NewItem, String> {
    let source = scene
        .placements
        .get(&anchor)
        .filter(|p| {
            p.workspace == ws
                && kind(p) == Some(crate::fiote::KIND)
                && p.pin.is_none()
                && p.room.is_none()
                && p.orientation.is_none()
        })
        .ok_or("The sending Fiote must be on this flat workspace. Send the request again there.")?;
    let [cx, y, _] = source.pos.to_units();
    let size = entry.size.map(f64::from);
    let start = cx + (f64::from(source.natural[0]) + size[0]) / 2. + 32.;
    let [x, y] = free_near(scene, ws, [start, y], size, Direction::Right);
    let mut item = crate::store::native_item(entry);
    item.placement.workspace = ws;
    item.placement.pos = WorldPos::from_units([x, y, 0.]);
    Ok(item)
}

fn add(n: NewItem) -> SceneOp {
    SceneOp::AddPlacement(Box::new(NewPlacement {
        placement: n.placement,
        settings: n.settings,
        area: n.area,
        at: ZAt::Top,
    }))
}
fn fingerprint(scene: &Scene, id: Pid) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    if let Some(p) = scene.placements.get(&id) {
        hash.update(format!("{p:?}").as_bytes());
        for (key, value) in scene.settings_of(id) {
            hash.update(format!("{key:?}={value:?}").as_bytes());
        }
    }
    hash.finalize()
}

impl Session {
    pub(super) fn revision(&self, scene: &Scene) -> String {
        let mut hash = blake3::Hasher::new();
        hash.update(&self.grant.ws.0.to_le_bytes());
        for (name, id) in &self.pieces.ids {
            hash.update(name.as_bytes());
            hash.update(fingerprint(scene, *id).as_bytes());
        }
        for id in &self.pieces.placed {
            hash.update(&id.0.to_le_bytes());
            if let Some(p) = scene.placements.get(id) {
                hash.update(format!("{:?}", (p.workspace, p.pos, p.natural, kind(p))).as_bytes());
            }
        }
        for id in self.pieces.groups.values() {
            hash.update(format!("{:?}", scene.groups.get(id)).as_bytes());
        }
        hash.finalize().to_hex()[..24].to_owned()
    }
    pub(super) fn inspect(&self, scene: &Scene) -> Answer {
        let mut pieces = Vec::new();
        for (id, &pid) in &self.pieces.ids {
            let Some(p) = scene.placements.get(&pid) else {
                continue;
            };
            if p.workspace != self.grant.ws || snapshot::protected(scene, p) {
                return Err("A piece left the agreed scope".into());
            }
            let [x, y, _] = p.pos.to_units();
            let group = self
                .pieces
                .groups
                .iter()
                .find(|(_, g)| Some(**g) == p.group)
                .map(|(k, _)| k);
            let native = kind(p);
            let piece_kind = match native {
                Some(sands::EDITABLE) => Some("note"),
                Some(sands::TEXT) => Some("text"),
                Some(sands::SQUARE) => Some("square"),
                other => other,
            };
            let mut piece = json!({
                "id":id, "placement":placement_id(scene,pid), "kind":piece_kind, "group":group,
                "x":x-self.origin[0], "y":y-self.origin[1], "width":p.natural[0], "height":p.natural[1],
                "fiote_can_edit":id!="subject"||self.grant.editable
            });
            if let Some(k @ (sands::EDITABLE | sands::TEXT | sands::SQUARE)) = native {
                let d = sands::sand_def(k, &saved(scene, pid).unwrap().settings);
                // An agent can change a static label without the person
                // being able to type into that label on the canvas.
                let area = d.areas.first();
                piece["text"] = json!(area.map(|a| &*a.text));
                piece["user_can_type"] = json!(area.is_some_and(|a| a.editable));
                if area.is_some_and(|a| self.pieces.edited_since_write(pid, &a.text)) {
                    piece["edited_since_write"] = json!(true);
                }
                piece["target"] = json!(d.local_target.and_then(|t| {
                    self.pieces
                        .ids
                        .iter()
                        .find(|(_, i)| i.0 == t)
                        .map(|(k, _)| k)
                }));
                piece["tokens"] = json!(super::super::setting(scene, pid, crate::theme::ITEM_KEY));
            }
            pieces.push(piece);
        }
        Ok(
            json!({"revision":self.revision(scene),"pieces":pieces,"origin":self.origin,"coordinates":"centres in workspace units relative to origin, y increases down","tones":["ink","paper","accent"],"view":if self.grant.images.load(Ordering::Acquire){"shared on request"}else{"controls only, sketch view not shared"}}),
        )
    }

    fn plan(
        &self,
        scene: &Scene,
        pieces: &mut Pieces,
        input: Value,
    ) -> Result<Vec<SceneOp>, String> {
        let mut list: Vec<Piece> = serde_json::from_value(input).map_err(|e| e.to_string())?;
        if list.is_empty() || list.len() + list.iter().filter(|p| p.button.is_some()).count() > 48 {
            return Err("Edit 1 to 48 pieces at once".into());
        }
        // One new component per unpositioned batch. Never infer a group
        // around an existing piece, a selection or an explicitly placed item.
        let automatic = list
            .iter()
            .all(|p| p.kind.is_some() && p.x.is_none() && p.y.is_none());
        pair_buttons(&mut list, pieces, automatic)?;
        if automatic && list.len() > 1 && list.iter().all(|p| p.group.is_none()) {
            let mut name = "sketch".to_owned();
            let mut next = 2;
            while pieces.groups.contains_key(&name) {
                name = format!("sketch-{next}");
                next += 1;
            }
            for p in &mut list {
                p.group = Some(name.clone());
            }
        }
        let mut ops = Vec::new();
        let mut seen = BTreeSet::new();
        for c in &list {
            alias(&c.id).map_err(|_| {
                "A piece has an invalid name. Nothing changed. Retry the whole edit \
                 with 1–64 ASCII letters, digits, - or _ in each id. Use that id without \
                 spaces in target too. Keep the requested words and spaces in text."
            })?;
            if !seen.insert(&c.id) {
                return Err("Provide each piece once".into());
            }
            if c.kind.is_some() {
                if c.id == "subject" || pieces.ids.contains_key(&c.id) {
                    return Err(
                        "This edit tried to recreate an existing piece. Nothing changed. Retry the whole edit \
                         with the same revision. Omit kind for existing pieces. For wording changes \
                         send just two fields per changed item, id and text. Leave out target and untouched items.".into()
                    );
                }
                pieces.ids.insert(c.id.clone(), Pid::generate());
            }
            if let Some(g) = &c.group {
                alias(g)?;
                if !pieces.groups.contains_key(g) {
                    let pid = Pid::generate();
                    pieces.groups.insert(g.clone(), pid);
                    ops.push(SceneOp::AddGroup {
                        group: Box::new(Group {
                            pid,
                            parent: None,
                            name: Some(g.as_str().into()),
                            orientation: None,
                        }),
                        settings: vec![],
                    });
                }
            }
        }
        if pieces.ids.len() > 128 {
            return Err("This sketch already has 128 pieces".into());
        }
        for c in &list {
            let pid = *pieces
                .ids
                .get(&c.id)
                .ok_or("Unknown piece. Inspect and use its id")?;
            let source = Some(pid) == self.grant.subject;
            if source && (!self.grant.editable || c.group.is_some() || c.target.is_some()) {
                return Err(
                    "Keep the source separate. Only a shared Sand can be edited directly.".into(),
                );
            }
            let new = c.kind.is_some();
            let mut n = if let Some(k) = &c.kind {
                let (kind, title, size) = match k.as_str() {
                    "note" => (sands::EDITABLE, "Editable text", [280., 112.]),
                    "square" => (sands::SQUARE, "Square", [144., 56.]),
                    "text" => (sands::TEXT, "Plain text", [240., 56.]),
                    _ => return Err("Choose note, text or square".into()),
                };
                let mut p = new_placement(
                    Content::Native { kind: kind.into() },
                    self.origin,
                    size,
                    title,
                );
                p.workspace = self.grant.ws;
                p.pid = pid;
                NewItem {
                    placement: p,
                    settings: vec![],
                    area: None,
                }
            } else {
                saved(scene, pid).ok_or("The item was removed")?
            };
            let p = &mut n.placement;
            if p.workspace != self.grant.ws || p.pin.is_some() || snapshot::protected(scene, p) {
                return Err("This piece is unavailable".into());
            }
            let k = kind(p)
                .filter(|k| matches!(*k, sands::SQUARE | sands::TEXT | sands::EDITABLE))
                .ok_or("Choose a native Sand")?
                .to_owned();
            let mut d = sands::sand_def(&k, &n.settings);
            // The revision protects concurrent edits. A provider can also
            // inspect again, then resend its entire *old* list with that new
            // revision. Replacing a correction requires the current words.
            let current = d.areas.first().map_or("", |a| &*a.text);
            if let Some(expected) = c.from_text.as_deref() {
                if new || k != sands::EDITABLE || c.text.is_none() || expected != current {
                    return Err(
                        "The note does not match the proposed replacement. Nothing changed. Retry the whole edit \
                         after inspecting. Use from_text only with text on an existing editable note. \
                         It must match the current words exactly.".into()
                    );
                }
            } else if !new
                && c.text.as_deref().is_some_and(|v| v != current)
                && pieces.edited_since_write(pid, current)
            {
                return Err(
                    "A note was edited on the canvas. Nothing changed. Retry the whole edit \
                     leaving out notes marked edited_since_write. Only if the person asked to replace \
                     one, include its exact current text in from_text and the new words in text.".into()
                );
            }
            let mut pos = p.pos.to_units();
            for (i, v) in [c.x, c.y].into_iter().enumerate() {
                if let Some(v) = v {
                    if !v.is_finite() || v.abs() > 32768. {
                        return Err("Choose coordinates near this sketch".into());
                    }
                    pos[i] = self.origin[i] + v;
                }
            }
            p.pos = WorldPos::from_units(pos);
            for (i, v) in [c.width, c.height].into_iter().enumerate() {
                if let Some(v) = v {
                    if !(20.0..=4096.).contains(&v) {
                        return Err("Use sizes of 20 to 4096 units".into());
                    }
                    p.natural[i] = v;
                }
            }
            if let Some(g) = &c.group {
                p.group = Some(pieces.groups[g]);
            }
            let mut changes = Vec::new();
            if let Some(text) = c.text.as_deref() {
                if text.chars().count() > 4096 {
                    return Err("Shorten this note to 4096 characters".into());
                }
                if d.areas.is_empty() {
                    d.areas.push(TextArea::new(k == sands::EDITABLE, text));
                } else {
                    d.areas[0].text = text.into();
                }
            } else if new {
                d.areas.clear();
                if k != sands::SQUARE {
                    d.areas.push(TextArea::new(k == sands::EDITABLE, ""));
                }
            }
            // Match the Castle's reading scale without restyling shared text.
            if new && let Some(area) = d.areas.first_mut() {
                area.text_size = Some(if k == sands::SQUARE { 14. } else { 16. });
            }
            if let Some(target) = button_target(c, &list) {
                if k != sands::SQUARE || target == "subject" || target == c.id {
                    return Err("Link a Square to a different sketch piece".into());
                }
                d.local_target = if target.is_empty() {
                    None
                } else {
                    let to = pieces.ids.get(target).ok_or(
                        "The button needs something to show or hide. Nothing changed. Retry the whole edit \
                         with a separate piece whose id matches the target, or link to an \
                         existing piece from the sketch. Use kind \"text\" for a new label.",
                    )?;
                    if !scene.placements.contains_key(to) && self.pieces.ids.contains_key(target) {
                        return Err("The target was removed".into());
                    }
                    Some(to.0)
                };
                d.toggles = "".into();
                if d.local_target.is_none() {
                    changes.push((sands::key::LOCAL_TARGET.into(), None));
                }
            }
            // A provider sent a valid link and no caption. The result was an
            // empty rectangle with no way to tell what pressing it would do.
            if k == sands::SQUARE
                && d.local_target.is_some()
                && (new || c.target.is_some() || c.text.is_some())
                && d.areas.first().is_none_or(|a| a.text.trim().is_empty())
            {
                return Err(
                    "The button needs a visible label. Nothing changed. Retry the whole edit \
                     with the requested label in the square's text and the other piece's id in target."
                        .into(),
                );
            }
            for (key, v) in sands::sand_settings(&d) {
                if new
                    || (&*key == sands::key::AREAS && c.text.is_some())
                    || (matches!(&*key, sands::key::LOCAL_TARGET | sands::key::TOGGLES)
                        && c.target.is_some())
                {
                    changes.push((key, Some(v)));
                }
            }
            // Each Sand inset is twice the theme's Padding. Pink would leave
            // only 4 px inside a 56 px label. Reserve a line and its border on
            // short new pieces. Keep the theme's own padding on larger notes.
            let compact = new && !d.areas.is_empty() && p.natural[1] < 80.;
            // A linked Square should look clickable beside ordinary text.
            // Preserve explicit styling and leave existing items alone.
            let tone = c.tone.as_deref().or_else(|| {
                (new && k == sands::SQUARE && d.local_target.is_some()).then_some("accent")
            });
            if compact || tone.is_some() {
                let key = crate::theme::ITEM_KEY;
                let mut own = match super::super::setting(scene, pid, key) {
                    Some(s) => crate::theme::tokens_of(s).ok_or("Invalid existing style")?,
                    None => TokenOverrides::default(),
                };
                if compact {
                    let padding = ((p.natural[1] - 28.) / 4.).clamp(0., 8.);
                    own.set(Token::Padding, TokenValue::Number(padding));
                }
                if let Some(tone) = tone {
                    apply_tone(&mut own, tone)?;
                }
                let json = serde_json::to_string(&own).map_err(|e| e.to_string())?;
                changes.push((key.into(), Some(Setting::Text(json.into()))));
            }
            if new {
                n.settings = changes
                    .into_iter()
                    .filter_map(|(k, v)| v.map(|v| (k, v)))
                    .collect();
                ops.push(add(n));
            } else {
                let old = &scene.placements[&pid];
                let mut set = |value| ops.push(SceneOp::SetPlacement { pid, value });
                if old.pos != p.pos {
                    set(PlacementValue::Pos(p.pos));
                }
                if old.natural != p.natural {
                    set(PlacementValue::Natural(p.natural));
                }
                if old.group != p.group {
                    set(PlacementValue::Group(p.group));
                }
                for (key, value) in changes {
                    if scene.settings.get(&(pid, key.clone())) != value.as_ref() {
                        ops.push(SceneOp::Setting { pid, key, value });
                    }
                }
            }
        }
        if automatic {
            arrange(scene, self.grant.ws, self.origin, &list, &mut ops)?;
        }
        Ok(ops)
    }

    fn save(
        &mut self,
        host: &mut impl Canvas,
        work: &Work,
        scene: &Scene,
        library: &castles::Library,
    ) -> Answer {
        let request = &work.call.request;
        let name = lince_components::castles::check_name(request["name"].as_str().unwrap_or(""))?;
        let g = self
            .pieces
            .groups
            .get(request["group"].as_str().ok_or("Choose a group")?)
            .ok_or("Unknown sketch group")?;
        let ids: Vec<_> = self
            .pieces
            .ids
            .values()
            .copied()
            .filter(|id| {
                scene
                    .placements
                    .get(id)
                    .is_some_and(|p| p.group == Some(*g))
            })
            .collect();
        let preview = castles::review(scene, &ids)?;
        let c = castles::capture(scene, &ids, &name)?;
        if c.items != ids.len()
            || ids
                .iter()
                .any(|i| !c.scene.placements.contains_key(i) || Some(*i) == self.grant.subject)
        {
            return Err(format!(
                "The saved group would include other items. {}. Review it by hand.",
                preview.summary
            ));
        }
        let digest = blake3::hash(&lince_journal::snapshot::encode(&c.scene, 0, 0));
        let entry = library.save_if(&name, &castles::encode(&c.scene), c.items as u32, || {
            work.live()
                && host.read().is_ok_and(|(view, _, latest)| {
                    view.active == Some(self.grant.ws)
                        && castles::review(&latest, &ids).is_ok_and(|p| p.digest == preview.digest)
                })
                && work.live()
        })?;
        self.files.insert(
            name.to_string(),
            SavedCastle {
                file: entry.file.to_string(),
                digest,
                source_group: *g,
            },
        );
        let revision = self.revision(scene);
        // A copy refers to its source by the exact public name. Return the
        // optional next request so a model needn't invent a destination name.
        Ok(json!({
            "name": &*entry.name,
            "status": format!("Saved {} · {} items", entry.name, entry.items),
            "count": entry.items,
            "revision": revision,
            "if_copy_requested": {"op": "add", "name": &*entry.name, "revision": revision}
        }))
    }

    fn copy(
        &self,
        scene: &Scene,
        library: &castles::Library,
        pieces: &mut Pieces,
        request: &Value,
    ) -> Result<Vec<SceneOp>, String> {
        let name = request["name"].as_str().ok_or("Choose a saved name")?;
        let saved = self.files.get(name).ok_or_else(|| {
            // Never guess a source or reveal names from the wider library.
            let mut names = self.files.keys();
            if let (Some(saved), None) = (names.next(), names.next()) {
                format!("To add a copy, use the exact saved name {}.", json!(saved))
            } else {
                "Choose a Castle saved in this conversation".to_owned()
            }
        })?;
        // A provider can repeat the source group from save. Check it against
        // this file before creating a new, independent group for the copy.
        if let Some(group) = request.get("group")
            && group.as_str().and_then(|g| self.pieces.groups.get(g)) != Some(&saved.source_group)
        {
            return Err("That group does not match the saved Castle. Check the source.".into());
        }
        let c = library.load(&saved.file)?;
        if blake3::hash(&lince_journal::snapshot::encode(&c.scene, 0, 0)) != saved.digest {
            return Err("The Castle file changed. Review it by hand.".into());
        }
        let (items, groups, _) = castles::instantiate(&c.scene);
        if pieces.ids.len() + items.len() > 128 {
            return Err("Too many sketch pieces".into());
        }
        let mut ops = Vec::new();
        for g in groups {
            name_copy(&mut pieces.groups, "copy_group", g.pid);
            ops.push(SceneOp::AddGroup {
                group: Box::new(g),
                settings: vec![],
            });
        }
        let mut size = [0f64; 2];
        for i in &items {
            for (k, v) in size.iter_mut().enumerate() {
                *v =
                    v.max(i.placement.natural[k] as f64 + 2. * i.placement.pos.to_units()[k].abs());
            }
        }
        let at = free(scene, self.grant.ws, self.grant.subject, size);
        for mut i in items {
            let p = &mut i.placement;
            p.workspace = self.grant.ws;
            let [x, y, z] = p.pos.to_units();
            p.pos = WorldPos::from_units([x + at[0], y + at[1], z]);
            name_copy(&mut pieces.ids, "copy", p.pid);
            ops.push(add(i));
        }
        Ok(ops)
    }

    pub(super) fn change(
        &mut self,
        host: &mut impl Canvas,
        work: &Work,
        version: u64,
        scene: &Scene,
        library: &castles::Library,
    ) -> Answer {
        let r = &work.call.request;
        let request_id = r["request_id"].as_str().ok_or("Include request_id")?;
        alias(request_id)?;
        let hash = blake3::hash(r.to_string().as_bytes());
        if let Some(receipt) = self.receipts.get(request_id) {
            if receipt.hash != hash {
                return Err("Choose a new request_id for a changed operation".into());
            }
            // A receipt proves a write happened. It cannot establish that
            // the Castle is still beside the sending Fiote after a hand edit.
            if r["op"] == "place" {
                if receipt.undone
                    || !work.live()
                    || receipt.result["verified"] != true
                    || receipt.created.len() != 1
                    || receipt
                        .created
                        .iter()
                        .any(|(&id, digest)| fingerprint(scene, id) != *digest)
                    || !receipt
                        .anchor
                        .is_some_and(|(id, digest)| fingerprint(scene, id) == digest)
                {
                    return Err("This placement is no longer confirmed. Inspect the workspace again before making a change.".into());
                }
                let mut result = self.inspect(scene)?;
                for key in ["placed", "receipt", "status"] {
                    result[key] = receipt.result[key].clone();
                }
                result["replayed"] = json!(true);
                result["verified"] = json!(true);
                result["placement_current"] = json!(true);
                return Ok(result);
            }
            let mut result = receipt.result.clone();
            result["replayed"] = json!(true);
            result["undone"] = json!(receipt.undone);
            return Ok(result);
        }
        if self.receipts.len() >= 512 {
            return Err("Renew access for another editing session".into());
        }
        if r["revision"] != self.revision(scene) {
            return Err(WorkspaceCall::CHANGED.into());
        }
        self.inspect(scene)?;
        let mut pieces = self.pieces.clone();
        let mut inverse = Vec::new();
        let mut created = BTreeMap::new();
        let mut undo = None;
        let op = r["op"].as_str().ok_or("Choose a workspace operation")?;
        let mut result = if op == "save" {
            self.save(host, work, scene, library)?
        } else {
            let ops = match op {
                "edit" => self.plan(scene, &mut pieces, r["pieces"].clone())?,
                "add" => self.copy(scene, library, &mut pieces, r)?,
                "place" => {
                    let (anchor, entry) = work
                        .placement
                        .ok_or("Confirm this Store placement first.")?;
                    if store_castle(r)? != entry {
                        return Err("The requested Castle changed. Ask again.".into());
                    }
                    let item = place_right(scene, self.grant.ws, anchor, &entry)?;
                    pieces.placed.insert(item.placement.pid);
                    vec![add(item)]
                }
                "undo" => {
                    let id = r["receipt"].as_str().ok_or("Choose the edit receipt")?;
                    let prev = self
                        .receipts
                        .get(id)
                        .filter(|p| !p.undone && !p.inverse.is_empty())
                        .ok_or("Choose a completed canvas edit")?;
                    if prev
                        .created
                        .iter()
                        .any(|(&pid, d)| fingerprint(scene, pid) != *d)
                    {
                        return Err("A person changed a created piece. Keep their edits.".into());
                    }
                    let mut check = scene.clone();
                    for g in &prev.inverse {
                        if !check.holds(&g.expect) {
                            return Err("The edited property changed since that operation".into());
                        }
                        check.apply(&g.op).map_err(|e| e.to_string())?;
                    }
                    pieces
                        .ids
                        .retain(|_, pid| check.placements.contains_key(pid));
                    pieces
                        .placed
                        .retain(|pid| check.placements.contains_key(pid));
                    pieces
                        .written
                        .retain(|pid, _| check.placements.contains_key(pid));
                    pieces
                        .groups
                        .retain(|_, pid| check.groups.contains_key(pid));
                    undo = Some(id);
                    prev.inverse.iter().map(|v| v.op.clone()).collect()
                }
                _ => return Err("Choose inspect, navigate, edit, place, save, add or undo".into()),
            };
            let mut after = scene.clone();
            let mut refresh = BTreeSet::new();
            for op in &ops {
                let mut changes = after.apply(op).map_err(|e| e.to_string())?;
                changes.append(&mut inverse);
                inverse = changes;
                match op {
                    SceneOp::Setting { pid, key, .. } => {
                        refresh.insert(*pid);
                        if &**key == sands::key::AREAS {
                            pieces.remember_note(&after, *pid);
                        }
                    }
                    SceneOp::AddPlacement(n) => {
                        created.insert(n.placement.pid, fingerprint(&after, n.placement.pid));
                        pieces.remember_note(&after, n.placement.pid);
                    }
                    _ => {}
                }
            }
            let refresh = refresh
                .into_iter()
                .filter_map(|id| saved(&after, id))
                .collect();
            if !work.live() {
                return Err("Stopped before editing".into());
            }
            let flushed =
                ops.is_empty() || host.commit(version, ops, refresh, scene, work.guard())?;
            self.pieces = pieces;
            if let Some(id) = undo {
                self.receipts.get_mut(id).unwrap().undone = true;
            }
            // Commit is final. Even if the user changed something during replay or
            // readback failed, record the receipt so a retry cannot write twice.
            let mut result = match host.read() {
                Ok((view, _, current)) if view.active == Some(self.grant.ws) && work.live() => {
                    let mut current_result = self.inspect(&current).unwrap_or_else(|_| json!({}));
                    current_result["verified"] =
                        json!(self.revision(&current) == self.revision(&after));
                    current_result
                }
                _ => json!({"verified":false}),
            };
            result["status"] = json!(match op {
                _ if result["verified"] != true => "Edit applied · inspect again before continuing",
                "undo" => "Edit undone",
                "add" => "Copy added",
                _ => "Sketch updated",
            });
            if let Some((_, entry)) = work.placement
                && result["verified"] == true
            {
                result["status"] = json!(format!(
                    "Placed {} to the right of the conversation",
                    entry.name
                ));
                result["placed"] = json!({"name":entry.name, "kind":entry.kind, "side":"right"});
            }
            result["flushed"] = json!(flushed);
            result
        };
        result["receipt"] = json!(request_id);
        self.receipts.insert(
            request_id.into(),
            Receipt {
                hash,
                result: result.clone(),
                inverse,
                created,
                anchor: work.placement.map(|(id, _)| (id, fingerprint(scene, id))),
                undone: false,
            },
        );
        Ok(result)
    }
}
