//! Fixtures for the development data directory (`05o` §3, the workloads as data).
//!
//! - **Records:** 1,000 for the relation view of H1 and H3, linked by 2,000 links in 25 clusters
//!   (most links inside a cluster, so the force layout makes visible groups), plus 300 behind the
//!   daily scene's Areas. Made through the engine, as the program's own edits are.
//! - **Scene:** two daily workspaces with 30 native items of 13 kinds, 8 inactive Areas and two
//!   program windows; a graph workspace with one relation Area over the 1,000 Records, physics on.
//!   The Area's cards are derived from its result, not saved (only a user's change to one would
//!   be, keyed by the Area and the row). Written through the journal.
//!
//! Re-running keeps Records that are there and rebuilds nothing unless asked.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lince_journal::{Journal, Options};
use lince_scene::{
    Area, Batch, Cameras, Content, FlatCamera, NewPlacement, NewWorkspace, Output, Pid, Placement, Reach, SceneOp, Shape, Summary,
    Text, Value, WorldPos, Workspace, ZAt,
};
use transport::{ClientMessage, ServerMessage};

use crate::backend::Backend;
use crate::config::FixtureOptions;

/// Marks the relation view's Records in their body; the queries select by it.
pub const GRAPH_TAG: &str = "[h1]";
/// Marks the daily scene's Records.
pub const DAILY_TAG: &str = "[daily]";
/// The link kind of the fixture links.
pub const LINK_KIND: &str = "relates";
/// Size of a card in the relation view, in units (`05o` §3).
pub const CARD: [f32; 2] = [280.0, 112.0];
/// Clusters of the link graph.
pub const CLUSTERS: usize = 25;

/// The relation view's query: the tagged Records, the fields a card shows, their links.
pub fn graph_query() -> String {
    serde_json::json!({
        "source": "record",
        "where": [{ "text_contains": GRAPH_TAG }],
        // An include is applied only when its field is asked for (`links` among the fields).
        "fields": ["head", "quantity", "kind", "due_date", "slug", "links"],
        "include": { "links": { "kinds": [LINK_KIND], "direction": "out", "depth": 1 } }
    })
    .to_string()
}

/// A daily Area's query: the daily Records.
pub fn daily_query() -> String {
    serde_json::json!({ "source": "record", "where": [{ "text_contains": DAILY_TAG }], "fields": ["head", "quantity", "kind"] }).to_string()
}

/// SplitMix64, seeded: fixtures are the same on every machine.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len() as u64) as usize]
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

const VERBS: [&str; 16] = ["Review", "Draft", "Plan", "Fix", "Call", "Buy", "Write", "Test", "Measure", "Ship", "Read", "Sketch", "Order", "Book", "Clean", "Answer"];
const OBJECTS: [&str; 16] = [
    "the shader cache",
    "oat milk",
    "the quarterly report",
    "the bike brakes",
    "the Protein filter",
    "the garden bed",
    "the release notes",
    "Ana's reply",
    "the build pipeline",
    "the grant proposal",
    "the kitchen lights",
    "the map tiles",
    "thesis chapter 3",
    "the dentist",
    "the train tickets",
    "the calibration table",
];
const TAILS: [&str; 6] = ["", "", " before Friday", " (second pass)", " with Bruno", " for the demo"];

fn title(rng: &mut Rng) -> String {
    format!("{} {}{}", rng.pick(&VERBS), rng.pick(&OBJECTS), rng.pick(&TAILS))
}

/// What a fixture run made or found.
#[derive(Debug, Default)]
pub struct Report {
    pub graph_records: usize,
    pub daily_records: usize,
    pub links: usize,
    pub created_records: usize,
    pub created_links: usize,
    pub scene_written: bool,
    pub placements: usize,
    pub workspaces: usize,
    pub records_time: Duration,
    pub scene_time: Duration,
}

/// The uids a query returns, in result order.
pub async fn query_uids(runtime: &cell::CellRuntime, query: &str) -> io::Result<Vec<(String, serde_json::Value)>> {
    let protein: protein::Protein = serde_json::from_str(query).map_err(io::Error::other)?;
    let mut session = runtime.local_session();
    let id = "fixture-probe".to_string();
    let replies = session.handle(ClientMessage::Subscribe { id: id.clone(), protein }).await;
    let _ = session.handle(ClientMessage::Unsubscribe { id }).await;
    for reply in replies {
        match reply {
            ServerMessage::Snapshot { rows, .. } => {
                return Ok(rows
                    .iter()
                    .filter_map(|r| Some((r.get("uid")?.as_str()?.to_string(), r.clone())))
                    .collect());
            }
            ServerMessage::Error { message, .. } => return Err(io::Error::other(message)),
            _ => {}
        }
    }
    Err(io::Error::other("the query gave no answer"))
}

async fn create_records(runtime: &cell::CellRuntime, rng: &mut Rng, count: usize, tag: &str, slug: &str) -> io::Result<Vec<String>> {
    let mut uids = Vec::with_capacity(count);
    for i in 0..count {
        let head = title(rng);
        let action = engine::actions::Action::CreateRecord {
            slug: Some(format!("{slug}-{i:04}")),
            kind: nucleus::RecordKind::Plain,
            head,
            body: format!("{tag} fixture record {i} of {count}"),
            quantity: rng.below(11) as f64 - 5.0,
        };
        let outcome = runtime.engine.act(action, None).await.map_err(io::Error::other)?;
        uids.push(outcome.created.ok_or_else(|| io::Error::other("CreateRecord returned no uid"))?);
    }
    Ok(uids)
}

/// Links in clusters: 80 % inside a cluster, the rest between clusters; no self links, no
/// duplicates. Pairs of indices into the Record list.
fn cluster_links(rng: &mut Rng, records: usize, links: usize) -> Vec<(usize, usize)> {
    let per = records.div_ceil(CLUSTERS).max(1);
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(links);
    let max = records.saturating_mul(records.saturating_sub(1));
    while out.len() < links.min(max) {
        let a = rng.below(records as u64) as usize;
        let b = if rng.unit() < 0.8 {
            let cluster = a / per;
            let start = cluster * per;
            start + rng.below(per.min(records - start) as u64) as usize
        } else {
            rng.below(records as u64) as usize
        };
        if a != b && seen.insert((a, b)) {
            out.push((a, b));
        }
    }
    out
}

/// Makes or finds the fixture Records and links.
async fn records(runtime: &cell::CellRuntime, opts: &FixtureOptions, report: &mut Report) -> io::Result<(Vec<(String, String)>, Vec<(String, String)>)> {
    let mut rng = Rng(opts.seed);
    let mut graph = query_uids(runtime, &graph_query()).await?;
    if graph.is_empty() {
        store::concepts::ensure(&runtime.store.pool, LINK_KIND).await.map_err(io::Error::other)?;
        let uids = create_records(runtime, &mut rng, opts.records, GRAPH_TAG, "h1").await?;
        report.created_records += uids.len();
        for (a, b) in cluster_links(&mut rng, uids.len(), opts.links) {
            let action = engine::actions::Action::AssertRecord { subject: uids[a].clone(), predicate: LINK_KIND.into(), object: Some(uids[b].clone()), quantity: None, unit: None };
            runtime.engine.act(action, None).await.map_err(io::Error::other)?;
            report.created_links += 1;
        }
        graph = query_uids(runtime, &graph_query()).await?;
    } else if graph.len() < opts.records {
        return Err(io::Error::other(format!("the data directory holds {} of {} fixture Records; start from an empty one", graph.len(), opts.records)));
    }
    let mut daily = query_uids(runtime, &daily_query()).await?;
    if daily.is_empty() && opts.daily_records > 0 {
        let uids = create_records(runtime, &mut rng, opts.daily_records, DAILY_TAG, "daily").await?;
        report.created_records += uids.len();
        daily = query_uids(runtime, &daily_query()).await?;
    }
    report.graph_records = graph.len();
    report.daily_records = daily.len();
    report.links = graph.iter().map(|(_, r)| r.get("links").and_then(serde_json::Value::as_array).map_or(0, Vec::len)).sum();
    let head = |r: &serde_json::Value| r.get("head").and_then(serde_json::Value::as_str).unwrap_or("").to_string();
    Ok((graph.iter().map(|(u, r)| (u.clone(), head(r))).collect(), daily.iter().map(|(u, r)| (u.clone(), head(r))).collect()))
}

/// A placement with a title and a size.
fn item(workspace: Pid, content: Content, x: f64, y: f64, size: [f32; 2], title: &str, colour: u32) -> NewPlacement {
    let mut p = Placement::new(Pid::generate(), workspace, content, WorldPos::from_units([x, y, 0.0]), size);
    p.summary = Summary { title: Text::from(title), colour, accent: 0x8AB4_F8FF, icon: 0 };
    NewPlacement { placement: p, at: ZAt::Top, area: None, settings: Vec::new() }
}

fn area(workspace: Pid, x: f64, y: f64, size: [f32; 2], title: &str, enabled: bool, settings: Vec<(Text, Value)>) -> NewPlacement {
    let mut np = item(workspace, Content::Area, x, y, size, title, 0x1E2A_3A80);
    let pid = np.placement.pid;
    np.area = Some(Area { enabled, ..Area::new(pid) });
    np.settings = settings;
    np
}

/// The 13 kinds of the daily scene and their natural sizes.
const DAILY_KINDS: [(&str, [f32; 2]); 13] = [
    ("todo", [360.0, 480.0]),
    ("kanban", [900.0, 520.0]),
    ("table", [640.0, 360.0]),
    ("text", [320.0, 200.0]),
    ("clock", [240.0, 240.0]),
    ("note", [300.0, 300.0]),
    ("record-card", [320.0, 188.0]),
    ("calendar", [560.0, 420.0]),
    ("time-castle", [480.0, 480.0]),
    ("image", [400.0, 300.0]),
    ("map", [520.0, 380.0]),
    ("chat", [380.0, 520.0]),
    ("code", [640.0, 480.0]),
];

/// The fixture scene's batches, for tests of what reads it.
#[cfg(test)]
pub fn scene_batches(daily: &[(String, String)], seed: u64) -> Vec<Batch> {
    scene(daily, seed).0
}

/// The scene: two daily workspaces and the graph workspace.
fn scene(daily: &[(String, String)], seed: u64) -> (Vec<Batch>, usize) {
    let mut rng = Rng(seed ^ 0x5CE_E5CE);
    let (daily_a, daily_b, graph_ws) = (Pid::generate(), Pid::generate(), Pid::generate());
    let mut batches = Vec::new();
    let mut ws_ops = Vec::new();
    for (pid, name, order) in [(daily_a, "Daily", 0), (daily_b, "Daily 2", 1), (graph_ws, "Graph", 2)] {
        let mut w = Workspace::new(pid, name, order);
        if pid == graph_ws {
            w.physics = true;
            // H3 starts zoomed out to 0.164 over the whole graph (`05o` §3).
            w.cameras = Cameras { flat: FlatCamera { centre: WorldPos::ORIGIN, zoom: 0.164, rot: 0.0 }, ..Cameras::default() };
        }
        ws_ops.push(SceneOp::AddWorkspace(Box::new(NewWorkspace { workspace: w, settings: Vec::new() })));
    }
    batches.push(Batch { group: 0, ops: ws_ops });
    let mut placements = 0;

    // Daily: 30 native items of 13 kinds over two workspaces, 8 inactive Areas, two programs.
    for (index, ws) in [daily_a, daily_b].into_iter().enumerate() {
        let mut ops = Vec::new();
        let items = if index == 0 { 18 } else { 12 };
        for i in 0..items {
            let n = index * 18 + i;
            let (kind, size) = DAILY_KINDS[n % DAILY_KINDS.len()];
            let (col, row) = ((i % 5) as f64, (i / 5) as f64);
            let (x, y) = (col * 1_000.0 + rng.unit() * 60.0, row * 650.0 + rng.unit() * 40.0);
            let content = if kind == "record-card" && !daily.is_empty() {
                Content::Record { record: Text::from(daily[n % daily.len()].0.as_str()), owner: None }
            } else {
                Content::Native { kind: Text::from(kind) }
            };
            let title = if let Content::Record { .. } = content { daily[n % daily.len()].1.clone() } else { format!("{kind} {n}") };
            ops.push(SceneOp::AddPlacement(Box::new(item(ws, content, x, y, size, &title, 0x2A2A_2EFF))));
        }
        for a in 0..4 {
            let settings = vec![(Text::from("area.protein"), Value::Text(Text::from(daily_query()))), (Text::from("area.spawn"), Value::Text(Text::from("none")))];
            let x = -1_400.0 - (a as f64) * 50.0;
            let y = a as f64 * 700.0;
            ops.push(SceneOp::AddPlacement(Box::new(area(ws, x, y, [1_200.0, 600.0], &format!("Area {}", index * 4 + a + 1), false, settings))));
        }
        if index == 0 {
            ops.push(SceneOp::AddPlacement(Box::new(item(
                ws,
                Content::Program { app_id: Text::from("com.mitchellh.ghostty"), command: Some(Text::from("ghostty")) },
                1_800.0,
                2_100.0,
                [900.0, 600.0],
                "Terminal",
                0x1010_10FF,
            ))));
            ops.push(SceneOp::AddPlacement(Box::new(item(
                ws,
                Content::Program { app_id: Text::from("vkcube"), command: Some(Text::from("vkcube")) },
                2_900.0,
                2_100.0,
                [500.0, 500.0],
                "vkcube",
                0x1010_10FF,
            ))));
        }
        placements += ops.len();
        batches.push(Batch { group: 0, ops });
    }

    // Graph: one relation Area over the 1,000 Records. Its cards are derived from its result and
    // not saved; only a user's change to one would be (an override keyed by the Area and the row,
    // `Content::Member`). Until the Stage places spawned cards, the program lays them out
    // ([`member_layout`]).
    let mut ops = Vec::new();
    let graph_settings = vec![
        (Text::from("area.protein"), Value::Text(Text::from(graph_query()))),
        (Text::from("area.layout"), Value::Text(Text::from("relation"))),
        (Text::from("area.card"), Value::List(Arc::from([Value::Text(Text::from("head")), Value::Text(Text::from("quantity")), Value::Text(Text::from("kind"))]))),
        // R24: centre pull, repulsion, link spacing, clearance, settle rate.
        (Text::from("area.graph"), Value::List(Arc::from([Value::Float(0.02), Value::Float(900.0), Value::Float(160.0), Value::Float(24.0), Value::Float(0.9)]))),
    ];
    let mut relation = area(graph_ws, 0.0, 0.0, [20_000.0, 20_000.0], "Relation view", true, graph_settings);
    relation.at = ZAt::Bottom;
    if let Some(a) = &mut relation.area {
        a.shape = Shape::Box;
        a.reach = Reach::Unlimited;
    }
    ops.push(SceneOp::AddPlacement(Box::new(relation)));
    placements += ops.len();
    batches.push(Batch { group: 0, ops });
    batches.push(Batch {
        group: 0,
        ops: vec![
            SceneOp::SetOutput { key: Text::from("nested-1"), output: Some(Box::new(Output { workspace: Some(daily_a), history: vec![] })) },
            SceneOp::SetOutput { key: Text::from("nested-2"), output: Some(Box::new(Output { workspace: Some(graph_ws), history: vec![] })) },
        ],
    });
    (batches, placements)
}

/// Where the relation view's cards go until the Stage places an Area's spawned cards (P-22): a
/// card the user changed where the user left it (its override, by row key); a fixture Record
/// (slug `h1-NNNN`) in its cluster on the ring of radius 6,000, as the fixture links cluster them;
/// any other Record in a grid at the ring's centre, by its place in the result.
pub fn member_layout(rows: &[(String, serde_json::Value)], overrides: &HashMap<u64, ([f64; 2], [f32; 2])>) -> Vec<crate::e2e::Card> {
    let fixture = |row: &serde_json::Value| row.get("slug").and_then(serde_json::Value::as_str).and_then(|s| s.strip_prefix("h1-")).and_then(|n| n.parse::<usize>().ok());
    let total = rows.iter().filter(|(_, r)| fixture(r).is_some()).count().max(1);
    let per = total.div_ceil(CLUSTERS).max(1);
    let mut others = 0usize;
    rows.iter()
        .map(|(uid, row)| {
            let placed = match fixture(row) {
                Some(index) => {
                    let angle = (index / per) as f64 / CLUSTERS as f64 * std::f64::consts::TAU;
                    let k = index % per;
                    [angle.cos() * 6_000.0 + (k % 6) as f64 * 320.0 - 800.0, angle.sin() * 6_000.0 + (k / 6) as f64 * 150.0 - 500.0]
                }
                None => {
                    others += 1;
                    let j = others - 1;
                    [(j % 10) as f64 * 320.0 - 1_600.0, (j / 10) as f64 * 150.0 - 750.0]
                }
            };
            let (pos, natural) = overrides.get(&nucleus::rows::key_of(uid).0).copied().unwrap_or((placed, CARD));
            let title = row.get("head").and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
            crate::e2e::Card { uid: uid.clone(), title, pos, natural, colour: 0x2A2A_2EFF }
        })
        .collect()
}

/// Fills the development data directory.
pub fn generate(backend: &Backend, scene_dir: &Path, opts: &FixtureOptions) -> io::Result<Report> {
    let mut report = Report::default();
    let t0 = Instant::now();
    let (_graph, daily) = backend.block_on(records(backend.cell(), opts, &mut report))?;
    report.records_time = t0.elapsed();

    let t1 = Instant::now();
    if opts.fresh_scene && scene_dir.exists() {
        std::fs::remove_dir_all(scene_dir)?;
    }
    let (journal, recovered, mut senders) = Journal::open(scene_dir, Options { senders: 1, ..Options::default() })?;
    report.workspaces = recovered.scene.workspaces.len();
    report.placements = recovered.scene.placements.len();
    if recovered.scene.workspaces.is_empty() {
        let (batches, placements) = scene(&daily, opts.seed);
        let sender = senders.pop().ok_or_else(|| io::Error::other("no journal sender"))?;
        let mut sender = sender;
        for batch in batches {
            sender.push(batch);
        }
        sender.flush_blocking(Duration::from_secs(30)).map_err(|e| io::Error::other(format!("{e:?}")))?;
        drop(sender);
        report.scene_written = true;
        report.placements = placements;
        report.workspaces = 3;
    }
    let mut journal = journal;
    while let Some(event) = journal.poll_event() {
        if let lince_journal::Event::Rejected { error, .. } = event {
            return Err(io::Error::other(format!("the scene journal refused a fixture op: {error}")));
        }
    }
    journal.close();
    report.scene_time = t1.elapsed();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_clustered_unique_and_never_loops() {
        let mut rng = Rng(1);
        let links = cluster_links(&mut rng, 1_000, 2_000);
        assert_eq!(links.len(), 2_000);
        let unique: HashSet<_> = links.iter().collect();
        assert_eq!(unique.len(), 2_000);
        assert!(links.iter().all(|(a, b)| a != b));
        let per = 1_000usize.div_ceil(CLUSTERS);
        let inside = links.iter().filter(|(a, b)| a / per == b / per).count();
        assert!(inside > 1_500, "{inside} of 2,000 links inside a cluster");
    }

    #[test]
    fn the_scene_applies_and_holds_what_the_workloads_need() {
        let daily: Vec<(String, String)> = (0..300).map(|i| (format!("rec_d{i:025}"), format!("Daily {i}"))).collect();
        let (batches, placements) = scene(&daily, 7);
        let mut s = lince_scene::Scene::new();
        for b in &batches {
            for op in &b.ops {
                s.apply(op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
            }
        }
        s.check().expect("consistent");
        assert_eq!(s.workspaces.len(), 3);
        assert_eq!(s.placements.len(), placements);
        let natives = s.placements.values().filter(|p| matches!(p.content, Content::Native { .. } | Content::Record { owner: None, .. })).count();
        assert_eq!(natives, 30, "30 native items in the daily scene");
        let kinds: HashSet<String> = s
            .placements
            .values()
            .filter_map(|p| match &p.content {
                Content::Native { kind } => Some(kind.to_string()),
                Content::Record { owner: None, .. } => Some("record-card".into()),
                _ => None,
            })
            .collect();
        assert_eq!(kinds.len(), 13, "13 kinds");
        let areas = s.areas.len();
        assert_eq!(areas, 9, "8 inactive daily Areas and the relation view");
        let derived = s.placements.values().filter(|p| matches!(p.content, Content::Record { owner: Some(_), .. } | Content::Member { .. })).count();
        assert_eq!(derived, 0, "an Area's derived cards are not saved");
    }

    #[test]
    fn members_are_laid_out_by_cluster_with_overrides_first() {
        let rows: Vec<(String, serde_json::Value)> = (0..1_000)
            .rev()
            .map(|i| (format!("r_{i:04}"), serde_json::json!({ "uid": format!("r_{i:04}"), "head": format!("Card {i}"), "slug": format!("h1-{i:04}") })))
            .chain(std::iter::once(("r_new".to_string(), serde_json::json!({ "uid": "r_new", "head": "New card" }))))
            .collect();
        let moved = nucleus::rows::key_of("r_0001").0;
        let overrides = HashMap::from([(moved, ([1.0, 2.0], [300.0, 200.0]))]);
        let cards = member_layout(&rows, &overrides);
        assert_eq!(cards.len(), 1_001);
        let at = |uid: &str| cards.iter().find(|c| c.uid == uid).map(|c| (c.pos, c.natural)).expect("a card");
        // The fixture's first Record opens the first cluster at (6000, 0) − (800, 500).
        assert_eq!(at("r_0000"), ([5_200.0, -500.0], CARD));
        assert_eq!(at("r_0001"), ([1.0, 2.0], [300.0, 200.0]), "where the user left it");
        let per = 1_000usize.div_ceil(CLUSTERS);
        let a = std::f64::consts::TAU / CLUSTERS as f64;
        let p = at(&format!("r_{per:04}")).0;
        assert!((p[0] - (a.cos() * 6_000.0 - 800.0)).abs() < 1e-6 && (p[1] - (a.sin() * 6_000.0 - 500.0)).abs() < 1e-6, "{p:?}");
        assert_eq!(cards.iter().find(|c| c.uid == "r_new").map(|c| (c.title.as_str(), c.pos)), Some(("New card", [-1_600.0, -750.0])), "other Records at the centre");
    }
}
