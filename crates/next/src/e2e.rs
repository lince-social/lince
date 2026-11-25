//! The whole path without a window: the saved scene from the journal, the backend in process,
//! the adapter, Content's store and components and encoder, and the real Stage on its null host
//! (stage D-60): the fixture's relation view, its cards bound to the backend's Records.

use std::io;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lince_content::bus::{BusEnds, FieldCatalogue, access_ring, bus_ring};
use lince_content::content::Content;
use lince_journal::{Journal, Options};
use lince_scene::{Content as Shown, Value as SceneValue};
use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::shell::placements::{Authority, Pose};
use lince_wire::{Kind, Lod};

use crate::access::Access;
use crate::adapter::rows::Interner;
use crate::adapter;
use crate::backend::Backend;
use crate::bus::Request;
use crate::config::{Config, E2eOptions};
use crate::fields;

/// A card of the relation view, as saved.
pub struct Card {
    pub uid: String,
    pub title: String,
    pub pos: [f64; 2],
    pub natural: [f32; 2],
    pub colour: u32,
}

/// The saved scene's relation view: its Area and the overrides of the cards it derives.
pub struct Relation {
    pub area: lince_scene::Pid,
    pub title: String,
    /// The Area's centre, size and colour: what the window shows of it before anything else.
    pub pos: [f64; 2],
    pub size: [f32; 2],
    pub colour: u32,
    pub query: String,
    /// What the user changed of the Area's cards, by row key: centre and size.
    pub overrides: std::collections::HashMap<u64, ([f64; 2], [f32; 2])>,
    /// The workspace's camera centre.
    pub camera: [f64; 2],
}

impl Relation {
    /// The natural size of the Area's cards (the stand-in's, P-22).
    pub fn member_size(&self) -> [f32; 2] {
        crate::fixtures::CARD
    }

    /// The Area's cards for its current result, laid out by the stand-in (P-22), and the rows.
    pub fn cards(&self, backend: &Backend) -> io::Result<(Vec<Card>, Vec<(String, serde_json::Value)>)> {
        let rows = backend.block_on(crate::fixtures::query_uids(backend.cell(), &self.query))?;
        Ok((crate::fixtures::member_layout(&rows, &self.overrides), rows))
    }
}

/// The relation Area of the saved scene: its query, place and overrides.
pub fn relation(scene: &lince_scene::Scene) -> io::Result<Relation> {
    let area = scene
        .placements
        .values()
        .filter(|p| p.content == Shown::Area)
        .find(|p| matches!(scene.settings.get(&(p.pid, "area.layout".into())), Some(SceneValue::Text(t)) if &**t == "relation"))
        .ok_or_else(|| io::Error::other("the saved scene has no relation view: run `lince-next fixtures` first"))?;
    let query = match scene.settings.get(&(area.pid, "area.protein".into())) {
        Some(SceneValue::Text(q)) => q.to_string(),
        _ => return Err(io::Error::other("the relation view has no query")),
    };
    let ws = scene.workspaces.get(&area.workspace).ok_or_else(|| io::Error::other("the relation view has no workspace"))?;
    let overrides = scene
        .members_of(area.pid)
        .map(|(key, p)| {
            let c = p.pos.to_units();
            (key, ([c[0], c[1]], p.natural))
        })
        .collect();
    let centre = ws.cameras.flat.centre.to_units();
    let pos = area.pos.to_units();
    Ok(Relation {
        area: area.pid,
        title: area.summary.title.to_string(),
        pos: [pos[0], pos[1]],
        size: area.natural,
        colour: area.summary.colour,
        query,
        overrides,
        camera: [centre[0], centre[1]],
    })
}

/// The relation view's Protein Area definition (subscription 1), from the saved settings.
pub fn relation_def(scene: &lince_scene::Scene, rel: &Relation) -> io::Result<lince_components::protein::ProteinDef> {
    crate::tools::protein_def(scene, rel.area, 1, rel.member_size()).ok_or_else(|| io::Error::other("the relation view has no query"))
}

fn glyphs(prims: &[lince_wire::Prim]) -> usize {
    prims.iter().filter(|p| p.kind_bits() == Kind::Glyph as u32).count()
}

/// Runs the end-to-end path and returns its record.
pub fn run(config: &Config, opts: &E2eOptions) -> io::Result<serde_json::Value> {
    let t_start = Instant::now();
    let (journal, recovered, _senders) = Journal::open(&config.scene_dir(), Options::default())?;
    let rel = relation(&recovered.scene)?;
    let def = relation_def(&recovered.scene, &rel)?;
    let backend = Backend::open(&config.cell_dir(), config.backend_threads)?;
    let (cards, _) = rel.cards(&backend)?;
    let cards = &cards;

    // Cards are bound to Records before the query answers: the program interns their uids.
    let interner = Arc::new(Mutex::new(Interner::default()));
    let records: Vec<u64> = {
        let mut i = interner.lock().map_err(|_| io::Error::other("interner poisoned"))?;
        cards.iter().map(|c| i.id(&c.uid)).collect()
    };
    // The Stage on its null host: one output, the relation view's cards at their places.
    let fonts = lince_stage::text::font::ui_font_db().map_err(io::Error::other)?;
    let (stage_ends, content_ends, _dynamics_ends) = lince_wire::channels()?;
    // The backend bus: a mailbox on Content's own wake, fed by the adapter on the Cell's runtime;
    // Content acknowledges each applied revision, which bounds the deltas in flight (D7).
    let (bus_tx, bus_rx) = bus_ring(&content_ends.wake, 4_096);
    let (actions_tx, actions_rx) = access_ring(&content_ends.wake, 64);
    let link = adapter::start(&backend.handle(), backend.cell().clone(), Box::new(bus_tx), interner);
    // The accessibility tree goes to the adapter thread; without a platform adapter here, it only
    // keeps the tree (its size is part of the record).
    let access = Access::start(false, Some(actions_tx))?;
    let centre = opts.centre.unwrap_or(rel.camera);
    let zoom = opts.zoom;
    let geometry: Vec<([f64; 2], [f32; 2], u32)> = cards.iter().map(|c| (c.pos, c.natural, c.colour)).collect();
    let output = HeadlessOutput { name: "N".into(), width: 1280, height: 720, period_ns: 16_666_667, scale: 1.0, phase_offset_ns: 0 };
    let cfg = NullStageConfig { outputs: vec![output], fonts: Some(Arc::clone(&fonts)), ..NullStageConfig::default() };
    let (mut stage, grants, (area_item, items, rows)) = spawn_null(cfg, stage_ends, move |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, centre, zoom);
        // The relation Area's own item is left out until the Stage places spawned cards (P-22).
        let area: Option<u32> = None;
        let items = geometry.iter().map(|(p, n, colour)| stage.add_item(ws, Pose::flat(p[0], p[1]), [n[0] / 2.0, n[1] / 2.0, 0.0], *colour, Authority::Authored)).collect::<Vec<_>>();
        let rows: Vec<Option<u32>> = items.iter().map(|i| i.and_then(|i| stage.item_row(i))).collect();
        (area, items, rows)
    })
    .map_err(io::Error::other)?;
    let items: Vec<(u32, u64, String)> = items.into_iter().zip(&records).zip(cards).filter_map(|((item, record), card)| Some((item?, *record, card.title.clone()))).collect();
    let placed = items.len();
    // The Stage names what it draws by placement row: the card of each row.
    let card_of: std::collections::HashMap<u32, usize> = rows.iter().enumerate().filter_map(|(i, r)| Some(((*r)?, i))).collect();

    // Content: the field catalogue, the tools, the relation view's cards; its own loop over the
    // wire rings and the bus.
    let requests = link.requests.clone();
    let sink_acks = Arc::clone(&link.acks);
    let access_sink = access.sink();
    let area_title = rel.title.clone();
    let t_subscribe = Instant::now();
    let content = thread::Builder::new().name("content".into()).spawn(move || -> Result<(usize, u64, u64), String> {
        let mut c = Content::new(grants, fonts)?;
        let catalogue: Vec<(&str, u32)> = fields::FIELDS.iter().map(|(id, name)| (*name, *id)).collect();
        c.w.schema = FieldCatalogue::new(&catalogue);
        let _tools = crate::tools::install_relation(&mut c, &def, area_item.map(|i| (i, area_title.as_str())), &items);
        let bus = BusEnds {
            rx: bus_rx,
            req: Box::new(move |r: Request| {
                let _ = requests.send(r);
            }),
            acked: Some(Arc::new(move |sub, rev| sink_acks.set(sub, rev))),
            access: Some(access_sink),
            access_actions: Some(actions_rx),
        };
        let c = c.run(content_ends, Some(bus));
        Ok((c.records.len(), c.turn, c.w.store.stats.patches))
    })?;

    // The snapshot reaches Content, the cards in view are built, the Stage draws them.
    let snapshot_wait = Duration::from_secs(120);
    let deadline = Instant::now() + snapshot_wait;
    while link.stats.snapshots.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
    let snapshot_ms = (Instant::now() - t_subscribe).as_secs_f64() * 1e3;
    if link.stats.snapshots.load(Ordering::Relaxed) == 0 {
        return Err(io::Error::other("the query gave no snapshot"));
    }
    let settled = stage.settle(Duration::from_millis(300), Duration::from_secs(60));
    let first_ms = (Instant::now() - t_subscribe).as_secs_f64() * 1e3;
    let probe = stage.probe(0).ok_or_else(|| io::Error::other("the Stage did not answer"))?;
    let live = probe.visible.iter().filter(|(row, l)| *l == Lod::Live && card_of.contains_key(row)).count();
    let visible = probe.visible.len();
    let glyphs_before = glyphs(&probe.prims);

    // Edits through the backend: each reaches the screen as one frame.
    let engine = Arc::clone(&backend.cell().engine);
    let mut latencies = Vec::new();
    let shown: Vec<usize> = probe.visible.iter().filter(|(_, l)| *l == Lod::Live).filter_map(|(row, _)| card_of.get(row).copied()).collect();
    for i in 0..opts.edits {
        let Some(&row) = shown.get(i % shown.len().max(1)) else { break };
        let frames = stage.status.frames[0].load(Ordering::Relaxed);
        let title = if i % 2 == 0 { format!("Edited {i}: a longer title than before") } else { format!("E{i}") };
        let action = engine::actions::Action::EditRecordText { target: cards[row].uid.clone(), head: Some(title), body: None };
        let before = Instant::now();
        backend.block_on(engine.act(action, None)).map_err(io::Error::other)?;
        if stage.wait_until(Duration::from_secs(10), |s| s.frames[0].load(Ordering::Relaxed) > frames) {
            latencies.push(before.elapsed().as_secs_f64() * 1e3);
        }
        stage.settle(Duration::from_millis(50), Duration::from_secs(10));
    }
    let (after, frames_total) = stage.probe(0).map(|p| (glyphs(&p.prims), p.frames)).unwrap_or((0, 0));
    let report = stage.stop().map_err(io::Error::other)?;
    let (turn_records, turns, applied) = content.join().map_err(|_| io::Error::other("the Content thread panicked"))?.map_err(io::Error::other)?;
    let access_stats = access.stop();
    let stats = &link.stats;
    let mut sorted = latencies.clone();
    sorted.sort_by(f64::total_cmp);
    let record = serde_json::json!({
        "cards_saved": cards.len(),
        "cards_placed": placed,
        "camera": { "centre": centre, "zoom": zoom },
        "snapshot_sent_ms": snapshot_ms,
        "first_settled_ms": first_ms,
        "settled": settled,
        "visible": visible,
        "live": live,
        "glyphs_drawn": glyphs_before,
        "glyphs_after_edits": after,
        "edits": opts.edits,
        "edit_start_to_frame_ms": { "n": sorted.len(), "p50": sorted.get(sorted.len() / 2), "max": sorted.last() },
        "stage": { "frames": frames_total, "txns_applied": report.counters.txns_applied, "chunk_patches": report.counters.chunk_patches, "frames_skipped": report.counters.frames_skipped },
        "overruns": { "count": report.overruns.len(), "long": report.overruns.iter().filter(|o| o.long).count(), "worst_ms": report.overruns.iter().map(|o| o.seen_ns as f64 / 1e6).fold(0.0f64, f64::max) },
        "content": { "turns": turns, "turn_records": turn_records, "store_patches": applied },
        "adapter": { "deltas": stats.deltas.load(Ordering::Relaxed), "patches": stats.patches.load(Ordering::Relaxed), "snapshots": stats.snapshots.load(Ordering::Relaxed) },
        "access": { "updates": access_stats.updates.load(Ordering::Relaxed), "nodes_sent": access_stats.nodes.load(Ordering::Relaxed), "tree_nodes": access_stats.tree_nodes.load(Ordering::Relaxed) },
        "total_ms": t_start.elapsed().as_secs_f64() * 1e3,
    });
    backend.shutdown();
    journal.close();
    if live == 0 || glyphs_before == 0 {
        return Err(io::Error::other(format!("no card was drawn with its text:\n{record:#}")));
    }
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fixture's scene is what the end-to-end path reads: one relation view, its query, no
    /// saved cards.
    #[test]
    fn the_relation_view_of_the_fixture_scene() {
        let daily: Vec<(String, String)> = (0..30).map(|i| (format!("rec_d{i:025}"), format!("Daily {i}"))).collect();
        let mut scene = lince_scene::Scene::new();
        for batch in crate::fixtures::scene_batches(&daily, 3) {
            for op in &batch.ops {
                scene.apply(op).expect("the fixture applies");
            }
        }
        let rel = relation(&scene).expect("a relation view");
        assert_eq!(rel.query, crate::fixtures::graph_query());
        assert!(rel.overrides.is_empty(), "no card was changed by a user");
        assert_eq!(rel.member_size(), crate::fixtures::CARD);
        assert_eq!(rel.camera, [0.0, 0.0]);
        assert_eq!(rel.title, "Relation view");
    }
}
