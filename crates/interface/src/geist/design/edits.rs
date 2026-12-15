//! Edit the native desk under its own grant. Imported layers are reviewed
//! and undone as part of the design branch, with their source kept by digest.
use super::*;
use crate::driver::furnish_room::live;
use lince_journal::model::{
    context,
    delegation::{Available, Operation as Movement},
    query::{Fields, Grant, Server, Source as Origin},
};
use lince_scene::{
    doc::{Coordinate, DocOp, Occurrence, Pose},
    ids::{RevisionId, SlotId},
};
use lince_world::{
    imported::{self, Edit, SourceStore, Target},
    model::elements::{ElementKey, Source},
};
use schemars::JsonSchema;

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "op", content = "args", rename_all = "kebab-case", deny_unknown_fields)]
enum DeskAction {
    PlaceCopy { source: String, at: [f64; 3] },
    Move { target: String, to: [f64; 3] },
    Undo { request: String },
    Place { asset: String, parent: Option<String>, at: [f64; 3] },
}

#[derive(Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Transform {
    at_m: [f64; 3],
    rotation_xyzw: Option<[f64; 4]>,
    scale: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "op", content = "args", rename_all = "kebab-case", deny_unknown_fields)]
enum ImportedAction {
    Hide,
    Show,
    Place { asset: Option<String>, pose: Transform },
    Overlay { slot: String, definition: String, pose: Transform },
}

pub(super) fn desk_schema() -> Value { json!(schemars::schema_for!(DeskAction)) }
pub(super) fn imported_schema() -> Value { json!(schemars::schema_for!(ImportedAction)) }

pub(super) fn known(member: &str) -> bool {
    matches!(member,
        "desk/place-copy" | "desk/move" | "desk/undo" | "desk/place" |
        "imported/hide" | "imported/show" | "imported/place" | "imported/overlay")
}

fn decode<T: serde::de::DeserializeOwned>(call: &Call) -> Result<T, String> {
    let (_, op) = call.member.split_once('/').ok_or("Choose a design action")?;
    let mut command = json!({"op":op});
    if !call.args.is_null() {
        command["args"] = call.args.clone();
    }
    serde_json::from_value(command).map_err(error)
}

fn uid(id: &str) -> Result<Pid, String> {
    Pid::from_ulid(id).filter(|p| !p.is_nil()).ok_or("Choose a persistent design UID".into())
}

fn point(v: [f64; 3]) -> Result<[Coordinate; 3], String> {
    let xyz = v.map(Coordinate::binary);
    if xyz.iter().all(Coordinate::valid) {
        Ok(xyz)
    } else {
        Err("Enter three finite coordinates in metres".into())
    }
}

impl Transform {
    fn pose(&self) -> Result<Pose, String> {
        let mut pose = Pose::at(point(self.at_m)?);
        if let Some(rotation) = self.rotation_xyzw { pose.rotation = rotation; }
        if let Some(scale) = self.scale { pose.scale = scale; }
        pose.valid().then_some(pose).ok_or("Invalid pose, rotation or uniform scale".into())
    }
}

impl DeskAction {
    fn operation(self) -> Result<Movement, String> {
        Ok(match self {
            Self::PlaceCopy { source, at } => Movement::PlaceCopy { source: SlotId(uid(&source)?), at: point(at)? },
            Self::Move { target, to } => Movement::Move { target: SlotId(uid(&target)?), to: point(to)? },
            Self::Undo { request } => Movement::Undo { request: request.into() },
            Self::Place { asset, parent, at } => Movement::Place {
                asset: RevisionId(uid(&asset)?),
                parent: parent.as_deref().map(uid).transpose()?.map(SlotId),
                at: point(at)?,
            },
        })
    }
}

fn option(op: &Available) -> Value {
    match op {
        Available::PlaceCopy { source } => json!({"member":"desk/place-copy","args":{"source":source.pid().ulid()}}),
        Available::Move { target } => json!({"member":"desk/move","args":{"target":target.pid().ulid()}}),
        Available::Undo { request } => json!({"member":"desk/undo","args":{"request":request}}),
        Available::Place { asset, parent } => json!({"member":"desk/place","args":{
            "asset":asset.pid().ulid(),"parent":parent.map(|slot|slot.pid().ulid())}}),
    }
}

pub(super) fn invoke(
    poster: &Poster, call: Call, decision: Decision, cancel: Arc<Cancel>,
) -> Result<Value, String> {
    live::with_desk(poster, call.subject.clone(), move |session| {
        desk(session, &call, decision, &cancel)
    })
}

fn desk(session: &mut live::Session, call: &Call, decision: Decision, cancel: &Cancel) -> Result<Value, String> {
    if !session.is_local() || cancel.is_cancelled() {
        return Err("Use an active local behavior grant".into());
    }
    let grant = session.desk.delegation(&session.id).ok_or("Grant unavailable")?;
    let offer = session.desk.inspect(&session.store, Some(&session.id)).map_err(error)?;
    // Fail closed on a journal edit written just before a crash that
    // interrupted the separate grant save. Never spend that edit twice.
    if session.store.receipts().filter(|r| r.actor == Some(grant.actor)).count() != grant.used as usize {
        return Err("Reconcile the desk history with its saved grant before continuing".into());
    }
    let left = grant.left();
    let guard = json!({"call":name(call)?,"grant":grant.id,"actor":grant.actor.ulid(),
        "revision":offer.revision.0,"sequence":offer.seen,"edits_left":left});
    if matches!(decision, Decision::Read) {
        if !call.args.is_null() && call.args != json!({}) {
            return Err("The desk returns only the current delegation".into());
        }
        if offer.targets.len() > 512 || offer.available.len() > 1024 || offer.receipts.len() > 256 {
            return Err("Choose a smaller delegation".into());
        }
        let targets = offer.targets.iter().map(|t| json!({
            "uid":t.slot.pid().ulid(),"name":t.name,"at_m":t.metres,"parent":t.parent
                .filter(|s|offer.targets.iter().any(|t| t.slot==*s)).map(|s| s.pid().ulid())
        })).collect::<Vec<_>>();
        let allowed = offer.available.iter().filter(|_|left>0).map(option).collect::<Vec<_>>();
        let assets = offer.assets.iter().map(|a|json!({"uid":a.key.pid().ulid(),"name":a.name})).collect::<Vec<_>>();
        let receipts = offer.receipts.iter().map(|done|json!({
            "request":done.receipt.request,"sequence":done.receipt.seq,"undone_by":done.undone_by
        })).collect::<Vec<_>>();
        let room = session.desk.room_of(&session.id).map(|r| json!({
            "frame": r.frame.pid().ulid(), "min_m":r.min,"max_m":r.max
        }));
        return Ok(json!({"uid":call.subject,"guard":guard,"edits_left":left,"targets":targets,
            "available":allowed,"assets":assets,"receipts":receipts,"room":room}));
    }
    let op = decode::<DeskAction>(call)?.operation()?;
    let delivery = if let Decision::Apply { ticket,guard:original,.. } = &decision {
        let key = format!("geist-{}", name(&("desk/1", &session.id,ticket))?);
        if let Some(receipt) = session.store.receipt(&key) {
            if receipt.actor != Some(grant.actor) || original["call"] != name(call)?
                || !offer.receipts.iter().any(|h| h.receipt.request.as_ref() == key) {
                return Err("This delivery does not name an authorized desk receipt".into());
            }
            let done = session.desk.answer(&mut session.store, &key, &op).map_err(error)?;
            return Ok(desk_receipt(session,ticket,&done,true));
        }
        key
    } else { String::new() };
    if left == 0 || !offer.available.contains(&Available::of(&op)) {
        return Err("The desk does not offer this operation under the current grant".into());
    }
    if let Some(room) = session.desk.room_of(&session.id) {
        let to = match &op {
            Movement::Move{to,..} => Some(to),
            Movement::PlaceCopy{at,..} | Movement::Place{at,..} => Some(at),
            _ => None,
        };
        if to.is_some_and(|p| !room.contains(p)) {
            return Err("The proposed position is outside the delegated room".into());
        }
    }
    let Decision::Apply { guard: expected, ticket, expires_at_ms } = decision else {
        return Ok(json!({"guard":guard,"review":true,"proposed":option(&Available::of(&op))}));
    };
    if guard != expected || now() >= expires_at_ms || cancel.is_cancelled() {
        return Err("The desk, its grant or the proposed operation changed".into());
    }
    let principal = grant.delegator.clone();
    let doc = session.store.document();
    let mut server = Server::new(1.);
    server.grant(doc, &principal, Grant::new(
        offer.targets.iter().filter_map(|t| doc.placements.get(&t.slot))
            .filter_map(|p| doc.definitions.get(&p.definition)).map(Origin::of),
        Fields::POSE.with(Fields::NAME),
    ));
    let selected = offer.targets.iter().map(|t|Occurrence::top(t.slot)).collect::<Vec<_>>();
    let mut reader = context::Session::new(&principal);
    let request = session.desk.ask_in_context(
        &session.store, &session.id, &server, &mut reader, &selected, context::CAP,
    ).map_err(error)?;
    if now() >= expires_at_ms || cancel.is_cancelled() {
        let _ = session.desk.cancel(&request.request);
        return Err("Desk request expired".into());
    }
    if let Err(why) = session.desk.bind_delivery(&session.store,&request.request,&delivery) {
        let _ = session.desk.cancel(&request.request);
        return Err(error(why));
    }
    let done = session.desk.answer(&mut session.store, &delivery, &op).map_err(error)?;
    session.save()?;
    Ok(desk_receipt(session, &ticket, &done, false))
}

fn desk_receipt(
    session: &live::Session, ticket: &str, done: &lince_journal::model::delegation::Done, replayed:bool,
) -> Value {
    json!({"owner":"design","ticket":ticket,"outcome":{"applied":true,"replayed":replayed,
        "request":done.receipt.request,"actor":done.receipt.actor.map(Pid::ulid),
        "revision":done.receipt.revision.0,"sequence":done.receipt.seq,"grant":session.id,
        "created":done.created.iter().map(|s|s.pid().ulid()).collect::<Vec<_>>(),
        "changed":done.changed.iter().map(|s|s.pid().ulid()).collect::<Vec<_>>(),
        "commit_us":done.commit_us}})
}

const MAX_ASSET: u64 = 128 << 20;

fn copy_target(part: &[String]) -> Result<(SlotId, Option<ElementKey>), String> {
    let index = |s: &str| s.parse::<u32>().map_err(error);
    let slot = SlotId(uid(part.first().ok_or("Specify an imported copy UID in part")?)?);
    let element = match &part[1..] {
        [] => None,
        [node] => Some(ElementKey::Node(index(node)?)),
        [node, primitive] => Some(ElementKey::Primitive { node:index(node)?, primitive:index(primitive)? }),
        _ => return Err("Supply the copy UID, optional node and optional primitive".into()),
    };
    Ok((slot,element))
}

fn copy_path(slot: SlotId, key: ElementKey) -> Vec<String> {
    let id = slot.pid().ulid();
    match key {
        ElementKey::Node(n) => vec![id,n.to_string()],
        ElementKey::Primitive { node, primitive } => vec![id,node.to_string(),primitive.to_string()],
    }
}

fn asset_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::open(path).map_err(|_| "Pinned model is unavailable")?
        .take(MAX_ASSET + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_ASSET {
        return Err("Use a model between one byte and 128 MiB".into());
    }
    Ok(bytes)
}

fn copy_operations(
    doc: &Document, source: &Source, slot: SlotId, element: Option<ElementKey>, action: ImportedAction,
) -> Result<Vec<DocOp>, String> {
    let target = Target::Copy { placement:slot, element };
    let edit = match action {
        ImportedAction::Hide => Edit::Hide,
        ImportedAction::Show => Edit::Show,
        ImportedAction::Place { asset: None, pose } => Edit::Place(pose.pose()?),
        ImportedAction::Place { asset: Some(_), pose } => {
            if element.is_some() || doc.placements.contains_key(&slot) {
                return Err("Use a new copy UID with no element to place an asset".into());
            }
            let mut ops = imported::ensure(doc, source, "Imported model").map_err(error)?;
            ops.push(imported::place_copy(source, slot, pose.pose()?));
            return Ok(ops);
        }
        ImportedAction::Overlay { slot, definition, pose } => Edit::Overlay {
            slot:SlotId(uid(&slot)?), definition:RevisionId(uid(&definition)?), pose:pose.pose()?,
        },
    };
    imported::edit(doc, source, &target, &edit).map_err(error)
}

impl Work {
    fn model_source(&self, bytes: &[u8], scratch: &Path) -> Result<Source, String> {
        self.cancelled()?;
        let launcher = Launcher::this_program(scratch).map_err(error)?;
        let (source, _) = crate::driver::editable_import::bounded_with(&launcher, bytes, &self.cancel)?;
        self.cancelled()?;
        Ok(source)
    }

    fn pinned(&self, doc: &Document, slot: SlotId, scratch: &Path) -> Result<Source, String> {
        let folder = self.dir.join("sources");
        let p = doc.placements.get(&slot).ok_or("Unknown imported copy")?;
        let pin = doc.definitions.get(&p.definition).and_then(|d|d.source)
            .ok_or("Choose a copy of an imported model")?;
        if !folder.is_dir() { return Err("The design has no pinned imports".into()); }
        let sources = SourceStore::open(&folder).map_err(error)?;
        let hash = sources.find(pin).map_err(error)?.ok_or("The pinned source is missing")?;
        if imported::base(&hash) != p.definition { return Err("Wrong model definition".into()); }
        let bytes = asset_bytes(&folder.join(lince_world::model::elements::hex(&hash)))?;
        if lince_world::model::elements::digest(&bytes) != hash {
            return Err("The source package has changed".into());
        }
        self.model_source(&bytes, scratch)
    }

    pub(super) fn inspect_copy(
        &self, model: &ModelStore, head: Option<Digest>, scratch: &Path,
    ) -> Result<Value, String> {
        let limit = self.args.limit.unwrap_or(64).clamp(1, 256);
        let offset = self.args.offset;
        let doc = model.document();
        if self.call.part.is_empty() {
            return native::scene(model, head, &self.args);
        }
        let (slot, element) = copy_target(&self.call.part)?;
        let source = self.pinned(doc, slot, scratch)?;
        let view = imported::inspect(doc, &source, slot).map_err(error)?;
        let mut rows = view.elements.iter().filter(|e|element.is_none_or(|key|key==e.key))
            .skip(offset).peekable();
        let page = rows.by_ref().take(limit).map(|e| json!({
            "part":copy_path(slot,e.key),"name":e.name,"hidden":e.hidden,"hidden_here":e.hid,
            "moved":e.moved,"shared":e.shared(),"bounds_m":e.bounds,"at_m":e.pose.metres(),
            "rotation_xyzw":e.pose.rotation,"scale":e.pose.scale,
        })).collect::<Vec<_>>();
        let next = rows.peek().is_some().then_some(offset.saturating_add(page.len()));
        let overlays = view.overlays.iter().skip(offset).take(limit).map(|(s,n)|
            json!({"slot":s.pid().ulid(),"name":n})).collect::<Vec<_>>();
        Ok(json!({"head":head,"revision":model.revision().0,"pin":source.digest,"elements":page,
            "overlays":overlays,"next":next,"overlay_count":view.overlays.len()}))
    }

    pub(super) fn copy_edit(
        &self, model: &ModelStore, branch: &Branch<'_>, head: Option<Digest>, tx: Digest, scratch: &Path,
    ) -> Result<(Publication, Option<String>, Value), String> {
        let (slot, element) = copy_target(&self.call.part)?;
        let action: ImportedAction = decode(&self.call)?;
        let mut original = None;
        let source = if let ImportedAction::Place { asset:Some(id),.. } = &action {
            if !lince_scene::spatial::is_asset_id(id) {
                return Err("Choose an imported model from the local asset store".into());
            }
            let (send,read) = std::sync::mpsc::sync_channel(1);
            self.poster.post(move |w| { let _ = send.send(crate::sands::assets(w)); });
            let dir = read.recv_timeout(Duration::from_secs(3)).map_err(error)?
                .ok_or("Local assets unavailable")?;
            let path = lince_world::records::asset_source(&dir.join(id), lince_world::records::AssetKind::Model)
                .ok_or("Import the model first")?;
            let bytes = asset_bytes(&path)?;
            let source = self.model_source(&bytes, scratch)?;
            original = Some(bytes);
            source
        } else {
            self.pinned(model.document(), slot, scratch)?
        };
        let ops = copy_operations(model.document(), &source, slot, element, action)?;
        let review = NativeReview::layer(branch, model, head, self.actor, tx, source.digest, ops)?;
        let pin = blake3::Hash::from_bytes(source.digest).to_string();
        if let (Some(bytes), Decision::Apply { guard, .. }) = (original, &self.decision) {
            if guard["source"] != pin || guard["call"] != name(&self.call)?
                || guard["revision"] != json!(model.revision().0) || guard["head"] != json!(head)
                || guard["edit"] != blake3::Hash::from_bytes(review.operations_digest()).to_string() {
                return Err("The reviewed model, branch or placement changed".into());
            }
            self.cancelled()?;
            private(&self.dir)?;
            let sources = SourceStore::open(&self.dir.join("sources")).map_err(error)?;
            if sources.put(&bytes).map_err(error)? != source.digest
                || sources.get(&source.digest).map_err(error)? != bytes {
                return Err("Cannot pin the chosen model".into());
            }
        }
        let impact = json!({"copy":slot.pid().ulid(),"part":self.call.part,"pin":pin,"source_unchanged":true});
        Ok((Publication::Native(review),Some(pin),impact))
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desk_rejects_an_edit_outside_delegation() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = live::Session::local(dir.path(), false).unwrap();
        let cancel = Cancel::new().unwrap();
        let mut call = Call {
            owner:"design".into(), member:"desk".into(), version:1, subject:"local".into(),
            part:vec![], args:Value::Null,
        };
        let page = desk(&mut session,&call,Decision::Read,&cancel).unwrap();
        assert_eq!(page["targets"].as_array().unwrap().len(),1);
        call.member = "desk/move".into();
        call.args = json!({"target":SlotId::generate().pid().ulid(),"to":[0,0,0]});
        assert!(desk(&mut session,&call,Decision::Check,&cancel).is_err());
        call.args = json!({"target":page["targets"][0]["uid"],"to":[1,0,0]});
        let proposal = desk(&mut session,&call,Decision::Check,&cancel).unwrap();
        let apply = || Decision::Apply {
            ticket:"manual".into(), expires_at_ms:i64::MAX, guard:proposal["guard"].clone()
        };
        assert_eq!(session.store.seen(),0);
        let receipt = desk(&mut session,&call,apply(),&cancel).unwrap();
        assert_eq!(receipt["outcome"]["grant"],session.id.as_ref());
        assert_eq!(session.desk.delegation(&session.id).unwrap().left(),2);
        let retry = desk(&mut session,&call,apply(),&cancel).unwrap();
        assert_eq!(retry["outcome"]["replayed"],true);
        assert_eq!(retry["outcome"]["sequence"],receipt["outcome"]["sequence"]);
        assert_eq!(session.store.seen(),1);
        assert!(desk(&mut session,&call,Decision::Apply {
            guard:proposal["guard"].clone(),ticket:"another".into(),expires_at_ms:i64::MAX
        },&cancel).is_err());
        session.desk.revoke(&session.id).unwrap();
        assert!(desk(&mut session,&call,Decision::Check,&cancel).is_err());
    }

    #[test]
    fn imported_copy_edits_leave_the_source_pinned() {
        use lince_scene::doc::apply_all;
        use lince_world::model::elements::{fixture, import_source};
        let source = import_source(&fixture()).unwrap();
        let mut doc = Document::new();
        let (a,b) = (SlotId::generate(),SlotId::generate());
        for slot in [a,b] {
            let edits = copy_operations(&doc,&source,slot,None,
                ImportedAction::Place{asset:Some("sample".into()),pose:Transform::default()}).unwrap();
            apply_all(&mut doc,&edits).unwrap();
        }
        let original = doc.definitions.clone();
        let key = ElementKey::Node(3);
        let path = copy_path(b,key);
        assert_eq!(copy_target(&path).unwrap(),(b,Some(key)));
        let ops = copy_operations(&doc,&source,b,Some(key),ImportedAction::Hide).unwrap();
        apply_all(&mut doc,&ops).unwrap();
        assert!(!imported::inspect(&doc,&source,a).unwrap().element(key).unwrap().hidden);
        assert!(imported::inspect(&doc,&source,b).unwrap().element(key).unwrap().hidden);
        assert_eq!(doc.definitions,original);
        let ops = copy_operations(&doc,&source,b,Some(key),ImportedAction::Show).unwrap();
        apply_all(&mut doc,&ops).unwrap();
        assert!(!imported::inspect(&doc,&source,b).unwrap().element(key).unwrap().hidden);
        assert_eq!(doc.definitions,original);
    }
}
