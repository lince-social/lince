use super::*;
use crate::adding::{NewItem, new_placement};
use engine::canvas::{WorkspacePosition as Position, WorkspaceSide as Side};
use lince_controls::theme::{Token, TokenOverrides, TokenValue};
use lince_sands::sand::TextArea;
use lince_scene::{Group, NewPlacement, PlacementValue, Value as Setting, WorldPos, ZAt};

pub(super) trait Canvas {
    fn read(&mut self) -> Result<(View, u64, Scene), String>;
}
impl Canvas for Host {
    fn read(&mut self) -> Result<(View, u64, Scene), String> {
        Host::read(self)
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
    #[serde(default)]
    tokens: BTreeMap<String, Option<String>>,
}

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
    pub(super) fn remember_note(&mut self, scene: &Scene, pid: Pid) {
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

pub(super) fn alias(name: &str) -> Result<(), String> {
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
    free_near(scene, ws, [x, y], size, None)
}

fn destination(
    scene: &Scene,
    ws: Pid,
    anchor: Option<Pid>,
    size: [f64; 2],
    position: Position,
) -> Result<[f64; 2], String> {
    if let Position::At(point) = position {
        return Ok(point);
    }
    let (mut origin, bounds) = match anchor {
        Some(id) => {
            let p = scene
                .placements
                .get(&id)
                .filter(|p| {
                    p.workspace == ws
                        && p.pin.is_none()
                        && p.room.is_none()
                        && p.orientation.is_none()
                })
                .ok_or("Choose an anchor on the flat workspace or specify an exact x and y.")?;
            let [x, y, _] = p.pos.to_units();
            ([x, y], p.natural.map(f64::from))
        }
        None => {
            let [x, y, _] = scene.workspaces[&ws].cameras.flat.centre.to_units();
            ([x, y], [0., 0.])
        }
    };
    let side = match position {
        Position::Beside(side) => side,
        _ if anchor.is_some() => Side::Right,
        _ => return Ok(free_near(scene, ws, origin, size, None)),
    };
    let (axis, sign) = match side {
        Side::Left => (0, -1.),
        Side::Right => (0, 1.),
        Side::Above => (1, -1.),
        Side::Below => (1, 1.),
    };
    origin[axis] += sign * ((bounds[axis] + size[axis]) * 0.5 + 32.);
    Ok(free_near(scene, ws, origin, size, Some(side)))
}

fn free_near(
    scene: &Scene,
    ws: Pid,
    origin: [f64; 2],
    size: [f64; 2],
    direction: Option<Side>,
) -> [f64; 2] {
    let space = &scene.workspaces[&ws];
    let occupied = space
        .z_order
        .iter()
        .filter_map(|id| scene.placements.get(id))
        .filter_map(|p| {
            if (matches!(p.content, Content::Area) && !crate::store::store_relation(scene, p.pid))
                || (direction.is_some() && p.pin.is_some())
            {
                return None;
            }
            let [px, py, _] = p.pos.to_units();
            let [mut w, mut h] = p.natural.map(f64::from);
            if direction.is_some() && p.orientation.is_some() {
                w = w.hypot(h).hypot(f64::from(p.depth));
                h = w;
            }
            Some([px, py, w, h])
        });
    vacant(origin, size, direction, occupied)
}

pub(crate) fn free_beside(
    [x, y]: [f64; 2],
    half_width: f64,
    size: [f64; 2],
    occupied: impl Iterator<Item = [f64; 4]>,
) -> [f64; 2] {
    let origin = [x + half_width + size[0] * 0.5 + 32., y];
    vacant(origin, size, None, occupied)
}

fn vacant(
    [x, y]: [f64; 2],
    size: [f64; 2],
    direction: Option<Side>,
    occupied: impl Iterator<Item = [f64; 4]>,
) -> [f64; 2] {
    let mut across = Vec::new();
    let mut down = Vec::new();
    for [px, py, w, h] in occupied {
        let dx = (size[0] + w) * 0.5 + 16.;
        let dy = (size[1] + h) * 0.5 + 16.;
        if !matches!(direction, Some(Side::Above | Side::Below)) && (py - y).abs() < dy {
            across.push((px - dx, px + dx));
        }
        if !matches!(direction, Some(Side::Left | Side::Right)) && (px - x).abs() < dx {
            down.push((py - dy, py + dy));
        }
    }
    fn nearest(at: f64, mut spans: Vec<(f64, f64)>, direction: Option<Side>) -> f64 {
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
                if matches!(direction, Some(Side::Left | Side::Above))
                    || (direction.is_none() && at - lo < hi - at)
                {
                    lo
                } else {
                    hi
                }
            }
            _ => at,
        }
    }
    let side = nearest(x, across, direction);
    if matches!(direction, Some(Side::Left | Side::Right)) {
        return [side, y];
    }
    let vertical = nearest(y, down, direction);
    if direction.is_none() && (side - x).abs() <= (vertical - y).abs() * 1.5 {
        [side, y]
    } else {
        [x, vertical]
    }
}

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
    let [x, y] = free_near(scene, ws, origin, [width, height], None);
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

pub(super) fn store_entry(request: &Value) -> Result<crate::store::Entry, &'static str> {
    Position::parse(request)?;
    let name = request["name"]
        .as_str()
        .ok_or("Choose a Store item")?
        .trim()
        .to_lowercase();
    fn base(name: &str) -> &str {
        name.strip_suffix(" castle")
            .or_else(|| name.strip_suffix(" sand"))
            .unwrap_or(name)
    }
    let exact = |e: &crate::store::Entry| e.kind == name || e.name.to_lowercase() == name;
    let has_exact = crate::store::KINDS.iter().any(exact);
    let mut matches = crate::store::KINDS.iter().filter(|entry| {
        if has_exact {
            exact(entry)
        } else {
            base(&entry.name.to_lowercase()) == base(&name)
        }
    });
    let entry = *matches
        .next()
        .ok_or("No built-in Sand or Castle with that name. Use the exact Store name.")?;
    if matches.next().is_some() {
        return Err("Several Store items match. Ask which Store entry to use.");
    }
    if matches!(
        entry.kind,
        crate::files::COMMAND | "kanban" | crate::fiote::KIND
    ) || snapshot::protected_kind(entry.kind)
    {
        return Err("This item needs its own setup. Place it from the Store.");
    }
    if request.get("protein").is_some() != request.get("resolved_query").is_some()
        || (request.get("protein").is_some()
            && !matches!(entry.kind, crate::records::ORBIT | crate::records::RELATION))
    {
        return Err("Choose Relation Orbit or Relation Castle with a saved Protein.");
    }
    Ok(entry)
}

pub(super) fn placement_description(request: &Value, anchor: Option<Pid>) -> String {
    let target = if anchor.is_some() {
        "the conversation"
    } else {
        "the view centre"
    };
    match Position::parse(request) {
        Ok(Position::At([x, y])) => format!("at ({x}, {y})"),
        Ok(Position::Beside(Side::Left)) => format!("to the left of {target}"),
        Ok(Position::Beside(Side::Above)) => format!("above {target}"),
        Ok(Position::Beside(Side::Below)) => format!("below {target}"),
        Ok(Position::Auto) if anchor.is_none() => format!("near {target}"),
        Ok(_) => format!("to the right of {target}"),
        Err(_) => "at an invalid location".into(),
    }
}

fn place(
    scene: &Scene,
    ws: Pid,
    anchor: Option<Pid>,
    entry: &crate::store::Entry,
    request: &Value,
) -> Result<NewItem, String> {
    if let Some(id) = anchor
        && scene.placements.get(&id).and_then(kind) != Some(crate::fiote::KIND)
    {
        return Err("The sending Fiote is unavailable. Inspect again.".into());
    }
    let mut item = crate::store::single_item(entry);
    if let Some(query) = request.get("resolved_query") {
        let key = crate::records::AREA_PROTEIN;
        item.settings.retain(|(k, _)| k.as_ref() != key);
        item.settings
            .push((key.into(), Setting::Text(query.to_string().into())));
    }
    let [x, y] = destination(
        scene,
        ws,
        anchor,
        item.placement.natural.map(f64::from),
        Position::parse(request)?,
    )?;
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
pub(super) fn fingerprint(scene: &Scene, id: Pid) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    if let Some(p) = scene.placements.get(&id) {
        hash.update(format!("{p:?}").as_bytes());
        for (key, value) in scene.settings_of(id) {
            if kind(p) == Some(crate::demeter::KIND)
                && key.as_ref() == crate::demeter::STATE_KEY
                && let Setting::Text(raw) = value
                && let Ok(mut state) = serde_json::from_str::<Value>(raw)
                && serde_json::from_value::<crate::demeter::Tab>(state["tab"].clone()).is_ok()
            {
                state["tab"] = Value::Null;
                hash.update(format!("{key:?}={state}").as_bytes());
                continue;
            }
            hash.update(format!("{key:?}={value:?}").as_bytes());
        }
    }
    hash.finalize()
}

impl Session {
    pub(super) fn revision(&self, scene: &Scene) -> String {
        let mut hash = blake3::Hasher::new();
        hash.update(&self.grant.ws.0.to_le_bytes());
        hash.update(&self.grant.generation.load(Ordering::Acquire).to_le_bytes());
        if let Some(parts) = &self.inspection {
            hash.update(parts.digest().as_bytes());
        }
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
            let native = kind(p).or_else(|| relation(scene, p));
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
            if id == "subject" && self.grant.relation {
                if relation(scene, p).is_none() {
                    return Err("The chosen Relation graph is no longer available.".into());
                }
                piece["fiote_can_edit"] = json!(true);
                piece["edit_scope"] = json!(
                    "Change this graph's saved Protein only. Send op edit with protein set to the saved slug or UID and this revision. Omit pieces."
                );
            }
            if let Some(k @ (sands::EDITABLE | sands::TEXT | sands::SQUARE)) = native
                && !(id == "subject" && self.grant.parts.is_some())
            {
                let d = sands::sand_def(k, &saved(scene, pid).unwrap().settings);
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
                let own = super::super::setting(scene, pid, crate::theme::ITEM_KEY)
                    .and_then(crate::theme::tokens_of)
                    .unwrap_or_default();
                piece["tokens"] = json!(
                    own.0
                        .iter()
                        .map(|(token, value)| (token.identifier(), value.display()))
                        .collect::<BTreeMap<_, _>>()
                );
            }
            if id == "subject" && self.grant.parts.is_some() {
                self.inspect_parts(scene, &mut piece)?;
            }
            pieces.push(piece);
        }
        Ok(
            json!({"revision":self.revision(scene),"pieces":pieces,"origin":self.origin,"coordinates":"edit piece centres are relative to origin. Place and add use absolute workspace centres. Positive y is down.", "view_centre": &scene.workspaces[&self.grant.ws].cameras.flat.centre.to_units()[..2],"tones":["ink","paper","accent"],"view":if self.grant.images.load(Ordering::Acquire){"shared on request"}else{"controls only, sketch view not shared"}}),
        )
    }

    pub(super) fn plan(
        &self,
        scene: &Scene,
        pieces: &mut Pieces,
        input: Value,
    ) -> Result<Vec<SceneOp>, String> {
        let mut list: Vec<Piece> = serde_json::from_value(input).map_err(|e| e.to_string())?;
        if list.is_empty() || list.len() + list.iter().filter(|p| p.button.is_some()).count() > 48 {
            return Err("Edit 1 to 48 pieces at once".into());
        }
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
            if let Some(g) = c.group.as_ref().filter(|g| !g.is_empty()) {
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
            if p.workspace != self.grant.ws || !parts::shareable(p) || snapshot::protected(scene, p)
            {
                return Err("This piece is unavailable".into());
            }
            let k = kind(p)
                .filter(|k| matches!(*k, sands::SQUARE | sands::TEXT | sands::EDITABLE))
                .ok_or("Choose a native Sand")?
                .to_owned();
            let mut d = sands::sand_def(&k, &n.settings);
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
                if p.group
                    .is_some_and(|group| !pieces.groups.values().any(|id| *id == group))
                {
                    return Err("Share the group before changing its members.".into());
                }
                p.group = (!g.is_empty()).then(|| pieces.groups[g]);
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
            let compact = new && !d.areas.is_empty() && p.natural[1] < 80.;
            let tone = c.tone.as_deref().or_else(|| {
                (new && k == sands::SQUARE && d.local_target.is_some()).then_some("accent")
            });
            if compact || tone.is_some() || !c.tokens.is_empty() {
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
                for (name, display) in &c.tokens {
                    let token = Token::from_identifier(name)
                        .filter(|t| {
                            matches!(
                                t,
                                Token::SandBackground
                                    | Token::SandInk
                                    | Token::SandBorder
                                    | Token::Padding
                                    | Token::Roundness
                            )
                        })
                        .ok_or("Choose a supported Sand token.")?;
                    if let Some(display) = display {
                        let value = token.parse(display).ok_or("Invalid Sand token value.")?;
                        if matches!(value,TokenValue::Color([_,_,_,a]) if a != 255) {
                            return Err("Use an opaque color for a shared sketch.".into());
                        }
                        own.set(token, value);
                    } else {
                        own.0.remove(&token);
                    }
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
        let data = castles::library_data(&c.scene);
        let digest = blake3::hash(&data.bytes);
        let entry = library.save_if(&name, &data, c.items as u32, || {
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
            let mut names = self.files.keys();
            if let (Some(saved), None) = (names.next(), names.next()) {
                format!("To add a copy, use the exact saved name {}.", json!(saved))
            } else {
                "Choose a Castle saved in this conversation".to_owned()
            }
        })?;
        if let Some(group) = request.get("group")
            && group.as_str().and_then(|g| self.pieces.groups.get(g)) != Some(&saved.source_group)
        {
            return Err("That group does not match the saved Castle. Check the source.".into());
        }
        let c = library.load_checked(&saved.file, Some(saved.digest))?;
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
        let at = match Position::parse(request)? {
            Position::Auto => free(scene, self.grant.ws, self.grant.subject, size),
            position => destination(scene, self.grant.ws, self.grant.subject, size, position)?,
        };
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

    pub(super) fn needs_action(&self, request: &Value) -> bool {
        matches!(
            request["op"].as_str(),
            Some("edit" | "undo" | "add" | "place")
        ) && request["request_id"]
            .as_str()
            .is_none_or(|id| !self.receipts.contains_key(id))
    }

    pub(super) fn proposed_ops(
        &self,
        scene: &Scene,
        pieces: &mut Pieces,
        work: &Work,
        library: &castles::Library,
    ) -> Result<Vec<SceneOp>, String> {
        let r = &work.call.request;
        match r["op"].as_str() {
            Some("edit") if r.get("protein").is_some() => {
                let pid = self
                    .grant
                    .subject
                    .filter(|id| {
                        self.grant.relation
                            && self.pieces.ids.get("subject") == Some(id)
                            && scene
                                .placements
                                .get(id)
                                .is_some_and(|p| relation(scene, p).is_some())
                    })
                    .ok_or(
                        "Inspect the existing Relation graph and ask for Protein changes first.",
                    )?;
                let query = r
                    .get("resolved_query")
                    .filter(|q| q.is_object())
                    .ok_or("Choose a saved Protein visible to this session.")?;
                if r.get("pieces").is_some() || !r["protein"].is_string() {
                    return Err("Choose one saved Protein without sketch pieces.".into());
                }
                Ok(vec![SceneOp::Setting {
                    pid,
                    key: crate::records::AREA_PROTEIN.into(),
                    value: Some(Setting::Text(query.to_string().into())),
                }])
            }
            Some("edit") => self.plan(scene, pieces, r["pieces"].clone()),
            Some("add") => self.copy(scene, library, pieces, r),
            Some("place") => {
                let (anchor, entry) = work
                    .placement
                    .ok_or("Confirm this Store placement first.")?;
                if store_entry(r)? != entry {
                    return Err("The requested Store item changed. Ask again.".into());
                }
                let item = place(scene, self.grant.ws, anchor, &entry, r)?;
                pieces.placed.insert(item.placement.pid);
                Ok(vec![add(item)])
            }
            _ => Err("Choose a workspace operation".into()),
        }
    }

    pub(super) fn save_or_replay(
        &mut self,
        host: &mut impl Canvas,
        work: &Work,
        scene: &Scene,
        library: &castles::Library,
    ) -> Answer {
        let r = &work.call.request;
        let request_id = r["request_id"].as_str().ok_or("Include request_id")?;
        alias(request_id)?;
        let hash = blake3::hash(r.to_string().as_bytes());
        if let Some(receipt) = self.receipts.get(request_id) {
            if !work.live() {
                return Err("Workspace permission expired.".into());
            }
            self.inspect(scene)?;
            if receipt.hash != hash {
                return Err("Choose a new request_id for a changed operation".into());
            }
            if r["op"] == "place" {
                if receipt.undone
                    || !work.live()
                    || receipt.result["verified"] != true
                    || receipt.created.len() != 1
                    || receipt
                        .created
                        .iter()
                        .any(|(&id, digest)| fingerprint(scene, id) != *digest)
                    || receipt
                        .anchor
                        .is_some_and(|(id, digest)| fingerprint(scene, id) != digest)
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
            let mut result = if receipt.canvas.is_some() {
                let mut live = self.inspect(scene)?;
                for key in ["status", "receipt", "flushed"] {
                    live[key] = receipt.result[key].clone();
                }
                live["verified"] = json!(
                    !receipt.undone
                        && receipt.result["verified"] == true
                        && live["revision"] == receipt.result["revision"]
                );
                live
            } else {
                receipt.result.clone()
            };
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
        if r["op"] != "save" {
            return Err("Choose a workspace operation".into());
        }
        let mut result = self.save(host, work, scene, library)?;
        result["receipt"] = json!(request_id);
        self.receipts.insert(
            request_id.into(),
            Receipt {
                hash,
                canvas: None,
                result: result.clone(),
                created: Default::default(),
                anchor: None,
                undone: false,
            },
        );
        Ok(result)
    }
}
