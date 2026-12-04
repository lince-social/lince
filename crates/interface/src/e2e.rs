//! The whole path without a window: the saved scene from the journal, the backend in process,
//! the adapter, Content's store and components and encoder, Dynamics, and the real Stage on its
//! null host (stage D-60): the fixture's relation view through the Stage's graph path (P-27), its
//! cards bound to the backend's Records, and a card of one Record that the edits change.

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
use lince_stage::stage::proto::StageCtl;
use lince_wire::{Kind, Lod};

use crate::access::Access;
use crate::adapter;
use crate::adapter::rows::Interner;
use crate::backend::Backend;
use crate::bus::Request;
use crate::config::{Config, E2eOptions};
use crate::fields;
use crate::window::{ECHO_AT, ECHO_SIZE, literal_colour};

/// The saved scene's relation view: its Area.
pub struct Relation {
    pub area: lince_scene::Pid,
    pub title: String,
    /// The Area's centre, size and colour: what the window shows of it before anything else.
    pub pos: [f64; 2],
    pub size: [f32; 2],
    pub colour: u32,
    pub query: String,
    /// The workspace's camera centre.
    pub camera: [f64; 2],
}

impl Relation {
    /// The natural size of the Area's cards (`05o` §3).
    pub fn member_size(&self) -> [f32; 2] {
        crate::fixtures::CARD
    }
}

/// The relation Area of the saved scene: its query and place.
pub fn relation(scene: &lince_scene::Scene) -> io::Result<Relation> {
    let area = scene
        .placements
        .values()
        .filter(|p| p.content == Shown::Area)
        .find(|p| matches!(scene.settings.get(&(p.pid, "area.layout".into())), Some(SceneValue::Text(t)) if &**t == "relation"))
        .ok_or_else(|| io::Error::other("the saved scene has no relation view: run `lince-interface fixtures` first"))?;
    let query = match scene.settings.get(&(area.pid, "area.protein".into())) {
        Some(SceneValue::Text(q)) => q.to_string(),
        _ => return Err(io::Error::other("the relation view has no query")),
    };
    let ws = scene
        .workspaces
        .get(&area.workspace)
        .ok_or_else(|| io::Error::other("the relation view has no workspace"))?;
    let centre = ws.cameras.flat.centre.to_units();
    let pos = area.pos.to_units();
    Ok(Relation {
        area: area.pid,
        title: area.summary.title.to_string(),
        pos: [pos[0], pos[1]],
        size: area.natural,
        colour: area.summary.colour,
        query,
        camera: [centre[0], centre[1]],
    })
}

/// The relation view's Protein Area definition (subscription 1), from the saved settings.
pub fn relation_def(
    scene: &lince_scene::Scene,
    rel: &Relation,
) -> io::Result<lince_components::protein::ProteinDef> {
    crate::components::protein_def(scene, rel.area, 1, rel.member_size())
        .ok_or_else(|| io::Error::other("the relation view has no query"))
}

fn glyphs(prims: &[lince_wire::Prim]) -> usize {
    prims
        .iter()
        .filter(|p| p.kind_bits() == Kind::Glyph as u32)
        .count()
}

/// Runs the end-to-end path and returns its record.
pub fn run(config: &Config, opts: &E2eOptions) -> io::Result<serde_json::Value> {
    #[cfg(feature = "measure")]
    let t_start = Instant::now();
    let (journal, recovered, _senders) = Journal::open(&config.scene_dir(), Options::default())?;
    let rel = relation(&recovered.scene)?;
    let def = relation_def(&recovered.scene, &rel)?;
    let backend = Backend::open(&config.cell_dir(), config.backend_threads)?;
    let rows = backend.block_on(crate::fixtures::query_uids(backend.cell(), &rel.query))?;
    let (target, target_title) = rows
        .first()
        .map(|(uid, row)| {
            (
                uid.clone(),
                row.get("head")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .ok_or_else(|| io::Error::other("the relation view's query gave no rows"))?;
    let interner = Arc::new(Mutex::new(Interner::default()));
    let record = interner
        .lock()
        .map_err(|_| io::Error::other("interner poisoned"))?
        .id(&target);

    let fonts = lince_stage::text::font::ui_font_db().map_err(io::Error::other)?;
    let (stage_ends, content_ends, dynamics_ends) = lince_wire::channels()?;
    let dynamics = lince_dynamics::spawn(
        lince_dynamics::Config::default(),
        lince_dynamics::Links::from_wire(dynamics_ends),
    );
    let (bus_tx, bus_rx) = bus_ring(&content_ends.wake, 4_096);
    let (actions_tx, actions_rx) = access_ring(&content_ends.wake, 64);
    let link = adapter::start(
        &backend.handle(),
        backend.cell().clone(),
        Box::new(bus_tx),
        interner,
    );
    let access = Access::start(false, Some(actions_tx))?;
    let centre = opts.centre.unwrap_or(rel.camera);
    let zoom = opts.zoom;
    let area_geometry = (rel.pos, rel.size, literal_colour(rel.colour));
    let output = HeadlessOutput {
        name: "N".into(),
        width: 1280,
        height: 720,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    };
    let cfg = NullStageConfig {
        outputs: vec![output],
        fonts: Some(Arc::clone(&fonts)),
        ..NullStageConfig::default()
    };
    let (mut stage, grants, placed) = spawn_null(cfg, stage_ends, move |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, centre, zoom);
        let (p, n, colour) = area_geometry;
        let area = stage.add_item(
            ws,
            Pose::flat(p[0], p[1]),
            [n[0] / 2.0, n[1] / 2.0, 0.0],
            colour,
            Authority::Authored,
        );
        let edited = stage.add_item(
            ws,
            Pose::flat(ECHO_AT[0], ECHO_AT[1]),
            [ECHO_SIZE[0] / 2.0, ECHO_SIZE[1] / 2.0, 0.0],
            literal_colour(0x2A2A_2EFF),
            Authority::Authored,
        );
        let rows: Vec<u32> = [area, edited]
            .into_iter()
            .flatten()
            .filter_map(|i| stage.item_row(i))
            .collect();
        (area, edited, rows)
    })
    .map_err(io::Error::other)?;
    let (area_item, edited_item, own_rows) = placed;

    let requests = link.requests.clone();
    let sink_acks = Arc::clone(&link.acks);
    let access_sink = access.sink();
    let area_title = rel.title.clone();
    let members: Vec<(u32, u64, String)> = edited_item
        .map(|i| (i, record, target_title.clone()))
        .into_iter()
        .collect();
    #[cfg(feature = "measure")]
    let t_subscribe = Instant::now();
    let content = thread::Builder::new().name("content".into()).spawn(
        move || -> Result<serde_json::Value, String> {
            let mut c = Content::new(grants, fonts)?;
            let catalogue: Vec<(&str, u32)> = fields::FIELDS
                .iter()
                .map(|(id, name)| (*name, *id))
                .collect();
            c.w.schema = FieldCatalogue::new(&catalogue);
            let _components = crate::components::install_relation(
                &mut c,
                &def,
                area_item.map(|i| (i, area_title.as_str())),
                &members,
            );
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
            let content =
                serde_json::json!({ "turns": c.turn, "store_patches": c.w.store.stats.patches });
            #[cfg(feature = "measure")]
            let content = {
                let mut content = content;
                content["turn_records"] = serde_json::json!(c.records.len());
                content
            };
            Ok(content)
        },
    )?;

    let deadline = Instant::now() + Duration::from_secs(120);
    while link.stats.snapshots.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
    #[cfg(feature = "measure")]
    let snapshot_ms = (Instant::now() - t_subscribe).as_secs_f64() * 1e3;
    if link.stats.snapshots.load(Ordering::Relaxed) == 0 {
        return Err(io::Error::other("the query gave no snapshot"));
    }
    let (mut glyphs_base, mut drawn) = (None, false);
    #[cfg(feature = "measure")]
    let (mut shown_ms, mut first_ms) = (None, None);
    let (mut shown, mut live, mut glyphs_now) = (0, 0, 0);
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if let Some(p) = stage.probe(0) {
            let cards: Vec<Lod> = p
                .visible
                .iter()
                .filter(|(row, _)| !own_rows.contains(row))
                .map(|(_, l)| *l)
                .collect();
            shown = cards.len();
            live = cards.iter().filter(|l| **l == Lod::Live).count();
            glyphs_now = glyphs(&p.prims);
            if shown > 0 && glyphs_base.is_none() {
                #[cfg(feature = "measure")]
                {
                    shown_ms = Some((Instant::now() - t_subscribe).as_secs_f64() * 1e3);
                }
                glyphs_base = Some(glyphs_now);
            }
            if live > 0 && glyphs_base.is_some_and(|b| glyphs_now >= b + 20) {
                drawn = true;
                #[cfg(feature = "measure")]
                {
                    first_ms = Some((Instant::now() - t_subscribe).as_secs_f64() * 1e3);
                }
                break;
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    let settled = stage.settle(Duration::from_millis(300), Duration::from_secs(60));

    stage.send(StageCtl::Camera {
        view: 0,
        centre: ECHO_AT,
        zoom: 1.0,
    });
    stage.settle(Duration::from_millis(300), Duration::from_secs(30));
    let engine = Arc::clone(&backend.cell().engine);
    let mut reached = 0;
    #[cfg(feature = "measure")]
    let mut latencies = Vec::new();
    for i in 0..opts.edits {
        let frames = stage.status.frames[0].load(Ordering::Relaxed);
        let title = if i % 2 == 0 {
            format!("Edited {i}: a longer title than before")
        } else {
            format!("E{i}")
        };
        let action = engine::actions::Action::EditRecordText {
            target: target.clone(),
            head: Some(title),
            body: None,
        };
        #[cfg(feature = "measure")]
        let before = Instant::now();
        backend
            .block_on(engine.act(action, None))
            .map_err(io::Error::other)?;
        if stage.wait_until(Duration::from_secs(10), |s| {
            s.frames[0].load(Ordering::Relaxed) > frames
        }) {
            reached += 1;
            #[cfg(feature = "measure")]
            latencies.push(before.elapsed().as_secs_f64() * 1e3);
        }
        stage.settle(Duration::from_millis(50), Duration::from_secs(10));
    }
    let (after, frames_total) = stage
        .probe(0)
        .map(|p| (glyphs(&p.prims), p.frames))
        .unwrap_or((0, 0));
    let report = stage.stop().map_err(io::Error::other)?;
    let content = content
        .join()
        .map_err(|_| io::Error::other("the Content thread panicked"))?
        .map_err(io::Error::other)?;
    let dyn_report = dynamics
        .join()
        .map_err(|_| io::Error::other("the Dynamics thread panicked"))?;
    let access_stats = access.stop();
    let stats = &link.stats;
    let record = serde_json::json!({
        "rows": rows.len(),
        "camera": { "centre": centre, "zoom": zoom },
        "drawn": drawn,
        "settled": settled,
        "shown": shown,
        "live": live,
        "glyphs_when_shown": glyphs_base,
        "glyphs_drawn": glyphs_now,
        "glyphs_after_edits": after,
        "edits": opts.edits,
        "edits_shown": reached,
        "stage": { "frames": frames_total, "txns_applied": report.counters.txns_applied, "chunk_patches": report.counters.chunk_patches, "frames_skipped": report.counters.frames_skipped },
        "physics": { "steps": dyn_report.steps, "late_ticks": dyn_report.late_ticks },
        "content": content,
        "adapter": { "deltas": stats.deltas.load(Ordering::Relaxed), "patches": stats.patches.load(Ordering::Relaxed), "snapshots": stats.snapshots.load(Ordering::Relaxed) },
        "access": { "updates": access_stats.updates.load(Ordering::Relaxed), "nodes_sent": access_stats.nodes.load(Ordering::Relaxed), "tree_nodes": access_stats.tree_nodes.load(Ordering::Relaxed) },
    });
    #[cfg(feature = "measure")]
    let record = {
        let mut record = record;
        let mut sorted = latencies;
        sorted.sort_by(f64::total_cmp);
        record["snapshot_sent_ms"] = serde_json::json!(snapshot_ms);
        record["cards_shown_ms"] = serde_json::json!(shown_ms);
        record["first_live_ms"] = serde_json::json!(first_ms);
        record["edit_start_to_frame_ms"] = serde_json::json!({ "n": sorted.len(), "p50": sorted.get(sorted.len() / 2), "max": sorted.last() });
        record["overruns"] = serde_json::json!({ "count": report.overruns.len(), "long": report.overruns.iter().filter(|o| o.long).count(), "worst_ms": report.overruns.iter().map(|o| o.seen_ns as f64 / 1e6).fold(0.0f64, f64::max) });
        record["physics"]["step_ms_max"] = serde_json::json!(dyn_report.step_ns_max as f64 / 1e6);
        record["total_ms"] = serde_json::json!(t_start.elapsed().as_secs_f64() * 1e3);
        record
    };
    backend.shutdown();
    journal.close();
    if !drawn {
        return Err(io::Error::other(format!(
            "no card was drawn with its text:\n{record:#}"
        )));
    }
    if opts.edits > 0 && reached < opts.edits {
        return Err(io::Error::other(format!(
            "an edit did not reach the screen:\n{record:#}"
        )));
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
        let daily: Vec<(String, String)> = (0..30)
            .map(|i| (format!("rec_d{i:025}"), format!("Daily {i}")))
            .collect();
        let mut scene = lince_scene::Scene::new();
        for batch in crate::fixtures::scene_batches(&daily, 3) {
            for op in &batch.ops {
                scene.apply(op).expect("the fixture applies");
            }
        }
        let rel = relation(&scene).expect("a relation view");
        assert_eq!(rel.query, crate::fixtures::graph_query());
        assert_eq!(
            scene.members_of(rel.area).count(),
            0,
            "no card was changed by a user"
        );
        assert_eq!(rel.member_size(), crate::fixtures::CARD);
        assert_eq!(rel.camera, [0.0, 0.0]);
        assert_eq!(rel.title, "Relation view");
    }
}
