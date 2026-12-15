//! Narrow boundary to the open Workspace and its native journal.
use super::*;
use lince_journal::model::query::{Bounds, Fields, Grant, Server, Source};
use lince_laboratory::geist::site::context::{Host, Question};
use lince_scene::{
    doc::{DocOp, finish::Feature},
    ids::{DocumentId, OccurrenceId},
};
use nucleus::karma::CanonicalHash;

type SavedId = (Pid, PathBuf, CanonicalHash);

fn selected(poster: &Poster) -> Result<SavedId, String> {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    poster.post(move |w| {
        let _ = sender.send(crate::scene_doc::canvas::saved_for_design(w));
    });
    let (identity, stage) = receiver
        .recv_timeout(Duration::from_secs(3))
        .map_err(|_| "Workspace selection expired")??;
    let current = stage
        .canvas_view()
        .and_then(|rx| rx.recv_timeout(Duration::from_millis(750)).ok())
        .ok_or("Canvas no longer available")?;
    if current.locked || current.active != Some(identity.0) {
        return Err("Workspace no longer available".into());
    }
    Ok(identity)
}

/// Hold the native journal's writer lease until the import decision. A
/// selection change invalidates the snapshot even if the folder survives.
pub(super) struct Saved {
    identity: SavedId,
    store: ModelStore,
}

impl Saved {
    pub(super) fn open(poster: &Poster) -> Result<Self, String> {
        let identity = selected(poster)?;
        if !store::workspace_scene::is_store(&identity.1) {
            return Err("Save the scene to a current document folder before importing it".into());
        }
        let store = ModelStore::open_dir(&identity.1)
            .map_err(|_| "Workspace journal unavailable")?
            .0;
        if store::workspace_scene::revision_of(&store.revision()).map_err(error)? != identity.2 {
            return Err("The saved scene has changed. Reopen it before forking".into());
        }
        Ok(Self { identity, store })
    }
    pub(super) fn current(&self, poster: &Poster) -> Result<(), String> {
        if selected(poster)? != self.identity {
            return Err("Workspace or saved scene changed".into());
        }
        Ok(())
    }
    pub(super) fn revision(&self) -> (String, Digest) {
        (self.identity.0.ulid(), self.store.revision().0)
    }
    pub(super) fn source(&self) -> String {
        store::workspace_scene::model::text("doc", self.store.document().id.pid())
    }
}

pub(super) fn initial(actor: Digest, base: Option<&Saved>) -> Document {
    let mut doc = base.map(|s| s.store.document().clone()).unwrap_or_default();
    // Stable identities allow the reviewed scratch store and a newly
    // created durable store to have the exact same source revision.
    let mut a = [0; 16];
    let mut b = [0; 16];
    a.copy_from_slice(&actor[..16]);
    b.copy_from_slice(&actor[16..]);
    doc.id = DocumentId(Pid(u128::from_le_bytes(a).max(1)));
    doc.root = OccurrenceId(Pid(u128::from_le_bytes(b).max(1)));
    doc.canvas = None;
    doc
}

pub(super) fn capture(
    model: &ModelStore,
    actor: Digest,
    args: &Arguments,
) -> Result<Selection, String> {
    let [min, max] = args.bounds.ok_or("Choose scene bounds in native metres")?;
    let extent = args
        .proxy_m
        .ok_or("Declare fallback proxy dimensions in site metres")?;
    if !extent.into_iter().all(|n| (1e-9..=1e7).contains(&n)) {
        return Err("Invalid fallback dimensions".into());
    }
    let bounds = Bounds { min, max };
    if !bounds.valid() {
        return Err("Invalid selection box".into());
    }
    let doc = model.document();
    let task = digest(&("local-design/1", actor, doc.id.pid().ulid()))?;
    let principal = "local-design";
    let mut server = Server::new(4.);
    // Only the local document operator reaches this path. The projection
    // deliberately omits Record bindings and unrelated behavior parameters.
    let grant = Grant::new(
        doc.definitions.values().map(Source::of),
        Fields::POSE.with(Fields::NAME),
    );
    server.grant(doc, principal, grant);
    let mut host = Host::new(principal);
    let question = Question {
        task,
        objectives: "Locate occurrences in the requested volume",
        tools: &[],
        images: &[],
        cap: 32768,
        token_limit: 32768,
        reply_tokens: 0,
    };
    let selection = host.capture_store(&server, model, bounds, 256, question, |bytes| {
        Some(bytes.len())
    })?;
    let mut out = selection.project(model, &server, principal, task, |_| Some(extent))?;
    for id in out.world.parts.keys().copied().collect::<Vec<_>>() {
        let key = out.occurrence(id).ok_or("Missing selected occurrence")?;
        let item = server
            .item(principal, key)
            .map_err(|_| "Unavailable occurrence")?
            .ok_or("Unavailable occurrence")?;
        if let Some(name) = &item.name
            && !name.is_empty()
            && name.len() <= 256
            && !name.contains(char::is_control)
        {
            out.world.parts.get_mut(&id).ok_or("Missing proxy")?.name = name.to_string();
        }
    }
    out.measure(doc)?;
    Ok(out)
}

fn features(shape: &lince_scene::doc::finish::Shape) -> Vec<project::Finish> {
    shape
        .features
        .iter()
        .copied()
        .map(project::Finish::from)
        .collect()
}
fn relations(rows: &[lince_scene::doc::Relation]) -> Value {
    Value::Array(rows.iter().map(|r|json!({"name":r.name.to_string(),"motion":r.motion.name(),
        "writer":r.writer.name(),"value":r.value,"unit":if r.motion.is_angular(){"rad"}else{"frame unit"},
        "limits":r.limits.map(|l|[l.lower,l.upper])})).collect())
}

pub(super) fn author(
    model: &ModelStore,
    s: &Selection,
    args: &Arguments,
) -> Result<Vec<Value>, String> {
    let doc = model.document();
    let mut out = Vec::new();
    for &id in s
        .world
        .parts
        .keys()
        .skip(args.offset)
        .take(args.limit.unwrap_or(64).clamp(1, 256))
    {
        let key = s.occurrence(id).ok_or("Missing selected part")?;
        let own = doc.resolve(key).map_err(error)?.own;
        let p = &doc.placements[&key.placement];
        let mut commands = Vec::new();
        if !key.path.is_empty() || (p.relations.is_empty() && p.mount.is_none()) {
            commands.push(project::DesignCommand::Pose {
                part: id,
                local: own.metres(),
                rotation_xyzw: own.rotation,
            });
        }
        let mut row =
            json!({"part":id,"local":own.metres(),"rotation_xyzw":own.rotation,"scale":own.scale});
        if key.path.is_empty() {
            row["relations"] = relations(&p.relations);
            row["frame_unit_m"] = json!(doc.pose_unit(key.placement).to_metres());
            for r in p
                .relations
                .iter()
                .filter(|r| r.motion.has_value() && r.writer == lince_scene::doc::Writer::Author)
            {
                commands.push(project::DesignCommand::Joint {
                    part: id,
                    name: r.name.to_string(),
                    value: r.value,
                });
            }
            if let Some(m) = p.mount.filter(|m| m.attached) {
                commands.push(project::DesignCommand::Mount {
                    part: id,
                    offset_m: m.offset,
                    turn_degrees: m.turn,
                });
            }
            if let Some(shape) = &p.shape {
                let exact = lince_world::exact_finish::evaluate(&shape.features).map_err(error)?;
                row["volume_frame_units_cubed"] = json!(exact.volume());
                row["anchors"] = json!(
                    shape
                        .anchors
                        .iter()
                        .map(|a| json!({"relation":a.relation.to_string(),"face":a.face}))
                        .collect::<Vec<_>>()
                );
                commands.push(project::DesignCommand::Shape {
                    part: id,
                    features: features(shape),
                });
            }
        }
        row["commands"] = json!(commands);
        out.push(row);
    }
    Ok(out)
}

pub(super) fn scene(
    model: &ModelStore,
    head: Option<Digest>,
    args: &Arguments,
) -> Result<Value, String> {
    let doc = model.document();
    let limit = args.limit.unwrap_or(64).clamp(1, 256);
    let mut placements = Vec::new();
    for (&id, p) in doc.placements.iter().skip(args.offset).take(limit) {
        let frame = doc.frame(id).map_err(error)?;
        let def = doc
            .definitions
            .get(&p.definition)
            .ok_or("Missing native definition")?;
        let size = match p.shape.as_ref().and_then(|s| s.features.first()) {
            Some(Feature::Block { size }) => Some(*size),
            _ => None,
        };
        placements.push(json!({
            "slot":id.pid().ulid(),"definition":p.definition.pid().ulid(),"name":def.name.to_string(),
            "at_m":frame.metres(),"rotation_xyzw":frame.rotation,"scale":frame.scale,
            "parent":p.parent.map(|v|v.pid().ulid()),"block_size":size,"nested_slots":def.slots.len(),
            "constrained":p.mount.is_some()||!p.relations.is_empty(),
        }));
    }
    let end = args.offset.saturating_add(placements.len());
    Ok(
        json!({"head":head,"document":doc.id.pid().ulid(),"revision":model.revision().0,
        "sequence":model.seen(),"placements":placements,"next":(end<doc.placements.len()).then_some(end)}),
    )
}

pub(super) fn operation(op: &DocOp) -> Value {
    match op {
        DocOp::Place { slot, placement } => {
            let size = match placement.shape.as_ref().and_then(|s| s.features.first()) {
                Some(Feature::Block { size }) => Some(*size),
                _ => None,
            };
            json!({"add":slot.pid().ulid(),"definition":placement.definition.pid().ulid(),
            "parent":placement.parent.map(|p|p.pid().ulid()),"at":placement.pose.metres(),"block_size":size,
            "rotation_xyzw":placement.pose.rotation})
        }
        DocOp::Remove { slot, .. } => json!({"remove":slot.pid().ulid()}),
        DocOp::Reparent { slot, from, to } => {
            json!({"parent_of":slot.pid().ulid(),"from":from.map(|v|v.pid().ulid()),"to":to.map(|v|v.pid().ulid())})
        }
        DocOp::Define { key, definition } => {
            json!({"define":key.pid().ulid(),"name":definition.name.to_string()})
        }
        DocOp::Undefine { key, .. } => json!({"retire":key.pid().ulid()}),
        DocOp::Move { slot, from, to } => {
            json!({"move":slot.pid().ulid(),"from":from.metres(),"to":to.metres(),"from_rotation":from.rotation,"to_rotation":to.rotation})
        }
        DocOp::Shape { slot, from, to } => {
            json!({"shape":slot.pid().ulid(),"from":from.as_ref().map(features),"to":to.as_ref().map(features)})
        }
        DocOp::Relate { slot, from, to } => {
            json!({"relations":slot.pid().ulid(),"from":relations(from),"to":relations(to)})
        }
        DocOp::Mount { slot, from, to } => {
            json!({"mount":slot.pid().ulid(),"from":from.as_ref().map(|m|[m.offset,m.turn]),"to":to.as_ref().map(|m|[m.offset,m.turn])})
        }
        DocOp::Override {
            slot,
            path,
            from,
            to,
        } => {
            json!({"override":slot.pid().ulid(),"path":path.iter().map(|s|s.pid().ulid()).collect::<Vec<_>>(),
            "from":from.as_ref().map(|p|p.metres()),"to":to.as_ref().map(|p|p.metres())})
        }
        _ => json!({"native_fields":format!("{:?}",op.writes())}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reviewed_site_reopens_as_the_same_selectable_native_document() {
        let temp = tempfile::tempdir().unwrap();
        let site = temp.path().join("site");
        let scene_dir = temp.path().join("scene");
        let actor = digest(&"operator").unwrap();
        let scratch =
            ModelStore::create_dir(&temp.path().join("preview"), initial(actor, None)).unwrap();
        let mut branch = Branch::open_model(&site, &scratch).unwrap();
        let input = Request::example();
        let reply = project::execute(input.clone(), || false).unwrap();
        let preview = reply
            .review_model(&input, &branch, &scratch, None, actor, [2; 32])
            .unwrap();
        assert_eq!(preview.operations().len(), 2);
        let placed = operation(&preview.operations()[1]);
        assert_eq!(placed["block_size"], json!([4., 2., 0.2]));
        let mut store = ModelStore::create_dir(&scene_dir, initial(actor, None)).unwrap();
        assert_eq!(store.revision(), scratch.revision());
        let root = preview
            .keep(&mut branch, &mut store, |_, _| Ok(()))
            .unwrap();
        drop(store);
        drop(branch);
        let (mut store, _) = ModelStore::open_dir(&scene_dir).unwrap();
        let mut branch = Branch::open_model(&site, &store).unwrap();
        let args = Arguments {
            bounds: Some([[-6.; 3], [6.; 3]]),
            proxy_m: Some([2.; 3]),
            ..Default::default()
        };
        let doc = scene(&store, branch.head().unwrap(), &args).unwrap();
        assert_eq!(doc["placements"][0]["slot"], placed["add"]);
        let selected = capture(&store, actor, &args).unwrap();
        let first = selected.world.parts.values().next().unwrap();
        assert_eq!(first.name, "Canopy");
        assert!(selected.occurrence(first.id).is_some());
        let undo = NativeReview::undo(&branch, &store, root, actor, [3; 32]).unwrap();
        undo.keep(&mut branch, &mut store, |_, _| Ok(())).unwrap();
        assert!(store.document().placements.is_empty());
    }
}

/// One bounded picture per open editor. No live document, writer lease,
/// file handle or general query index is retained by the presentation.
pub(in crate::geist) struct WorkspacePreview {
    owner: std::sync::Weak<Engine>,
    saved: SavedId,
    bounds: Bounds,
    dimensions: [f64; 3],
    pub(in crate::geist) image: Arc<lince_wire::scale::ScaleView>,
}

impl WorkspacePreview {
    pub(in crate::geist) fn current(&self, w: &lince_content::world::World) -> bool {
        w.ext::<crate::driver::furnish_room::live::Setup>()
            .and_then(|backend| backend.0.engine())
            .is_some_and(|engine| self.owner.ptr_eq(&Arc::downgrade(&engine)))
            && crate::scene_doc::canvas::saved_for_design(w).is_ok_and(|(id, _)| id == self.saved)
    }

    pub(in crate::geist) async fn prepare(
        engine: Arc<Engine>,
        poster: Poster,
        text: String,
        cached: Option<Arc<Self>>,
    ) -> Result<Arc<Self>, String> {
        engine.behaviors.owner("design")?;
        engine.require_permission(None, "record:read").await.map_err(error)?;
        let owner = Arc::downgrade(&engine);
        let picture = tokio::task::spawn_blocking(move || {
            let args: Arguments = serde_json::from_str(&text).map_err(error)?;
            let [min, max] = args.bounds.ok_or("Choose scene bounds in native metres.")?;
            let dimensions = args.proxy_m.ok_or("Choose proxy dimensions in site metres.")?;
            let bounds = Bounds { min, max };
            if !args.workspace || !bounds.valid()
                || !dimensions.iter().all(|v| (1e-9..=1e7).contains(v))
            {
                return Err("Use Prepare Workspace copy and check the region and proxy dimensions.".to_string());
            }
            // Reuse only the identical saved revision on the active, unlocked
            // Canvas. A dirty or switched scene must be saved and selected again.
            if let Some(old) = cached
                && old.owner.ptr_eq(&owner)
                && old.bounds == bounds
                && old.dimensions == dimensions
                && old.saved == selected(&poster)?
            {
                return Ok(old);
            }
            let saved = Saved::open(&poster)?;
            let doc = saved.store.document();
            let principal = "workspace-preview";
            let task = digest(&(principal, &saved.store.revision().0))?;
            let mut server = Server::new(1.);
            server.grant(doc, principal,
                Grant::new(doc.definitions.values().map(Source::of), Fields::POSE));
            let q = Question {
                task, objectives: "Display the selected placement centres",
                tools: &[], images: &[], cap: 32_768, token_limit: 33_024, reply_tokens: 256,
            };
            let capture = Host::new(principal).capture_store(
                &server, &saved.store, bounds, 256, q, |b| Some(b.len()),
            )?;
            let image = crate::driver::geist::proxy::Preview::default()
                .show(&server, principal, task, &capture, dimensions)?;
            saved.current(&poster)?;
            Ok(Arc::new(Self { owner, saved: saved.identity, bounds, dimensions, image }))
        }).await.map_err(error)??;
        engine.behaviors.owner("design")?;
        engine.require_permission(None, "record:read").await.map_err(error)?;
        Ok(picture)
    }
}
