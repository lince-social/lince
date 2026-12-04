//! The Stage's text ensure per transaction (C6.5): a transaction that replaces chunks of an item
//! makes the Stage ask for the glyphs those chunks use, and only those (DR-49). Measured as the
//! Stage thread's CPU per transaction for a Markdown document (paragraph chunks, each listing its
//! glyphs) and a terminal's take (60 row chunks; the glyphs listed by one chunk of the view as
//! Content's C-95 does, or by every row as before it). The measurement is ignored and built with
//! `--features measure` only.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_wire::{
    ArenaRange, ChunkPatch, ContentEnds, FontDef, GlyphDef, GlyphUses, ItemId, ItemUpdate, Rect,
    Txn,
};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
const FONT: u32 = 1;

/// A document of `chunks` chunks; chunk `k` uses `glyphs(k)` (glyph slots), none when empty.
struct Doc {
    chunks: u32,
    glyphs: fn(u32) -> Vec<u32>,
}

fn uses(slots: Vec<u32>) -> Option<GlyphUses> {
    (!slots.is_empty()).then(|| vec![(FONT, slots.into_boxed_slice())].into_boxed_slice())
}

fn chunk_bounds(k: u32) -> Rect {
    Rect::from_xywh(0.0, k as f32 * 16.0, 600.0, 16.0)
}

/// A Stage with one item of 640 × 1,000 in view, and Content's ends.
fn start() -> (StageHandle, ContentEnds, ItemId) {
    let (ends, content, _dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(_dynamics);
    let (stage, _grants, item) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [320.0, 500.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("item")
    })
    .expect("stage");
    std::mem::forget(_grants);
    (stage, content, item)
}

fn send(content: &mut ContentEnds, txn: Txn) {
    content.txn_tx.send(Box::new(txn));
    content.txn_tx.flush();
}

fn drain(content: &mut ContentEnds) {
    while content.free_rx.recv().is_some() {}
    while content.ui_rx.recv().is_some() {}
}

fn applied(stage: &StageHandle) -> u64 {
    stage.status.txns.load(Ordering::Relaxed)
}

fn wait_applied(stage: &StageHandle, content: &mut ContentEnds, n: u64) {
    let deadline = Instant::now() + PATIENCE;
    while applied(stage) < n {
        drain(content);
        assert!(
            Instant::now() < deadline,
            "transactions applied: {} of {n}",
            applied(stage)
        );
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// The Stage thread's time on a CPU so far, ns (`/proc/self/task/<tid>/schedstat`).
fn stage_cpu_ns(stage: &StageHandle) -> u64 {
    let tid = stage.stats.tid.load(Ordering::Relaxed);
    std::fs::read_to_string(format!("/proc/self/task/{tid}/schedstat"))
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
        .unwrap_or(0)
}

/// The document's first content, its glyphs defined, then `per_txn` chunks replaced by each of
/// `txns` transactions (round robin). Returns the Stage's CPU µs per transaction.
fn run(doc: &Doc, per_txn: u32, txns: u32) -> f64 {
    let (stage, mut content, item) = start();
    let mut turn = 1u64;
    let mut slots: Vec<u32> = (0..doc.chunks).flat_map(doc.glyphs).collect();
    slots.sort_unstable();
    slots.dedup();
    let glyph_defs = slots
        .iter()
        .map(|&s| GlyphDef {
            slot: s,
            face: 0,
            gid: 36 + (s % 90) as u16,
            g_local: s,
        })
        .collect();
    let first = (0..doc.chunks)
        .map(|k| ChunkPatch::Insert {
            at: k,
            range: ArenaRange {
                block: 0,
                first: k,
                count: 1,
            },
            bounds: chunk_bounds(k),
            flags: 0,
            glyph_uses: uses((doc.glyphs)(k)),
        })
        .collect();
    let mut n = applied(&stage) + 1;
    send(
        &mut content,
        Txn {
            turn,
            font_defs: vec![FontDef {
                font_inst: FONT,
                face: 0,
                size: 14.0,
            }],
            glyph_defs,
            items: vec![ItemUpdate {
                item,
                chunks: first,
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    wait_applied(&stage, &mut content, n);
    assert!(stage.settle(Duration::from_millis(50), PATIENCE), "at rest");
    let mut next = doc.chunks;
    let mut at = 0u32;
    let mut cpu = 0u64;
    let burst = 20;
    for _ in 0..txns / burst {
        let c0 = stage_cpu_ns(&stage);
        for _ in 0..burst {
            turn += 1;
            let chunks = (0..per_txn)
                .map(|_| {
                    let k = at % doc.chunks;
                    at += 1;
                    next += 1;
                    ChunkPatch::Replace {
                        slot: k,
                        range: ArenaRange {
                            block: 0,
                            first: next,
                            count: 1,
                        },
                        bounds: chunk_bounds(k),
                        flags: 0,
                        glyph_uses: uses((doc.glyphs)(k)),
                    }
                })
                .collect();
            send(
                &mut content,
                Txn {
                    turn,
                    items: vec![ItemUpdate {
                        item,
                        chunks,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
        }
        n += u64::from(burst);
        wait_applied(&stage, &mut content, n);
        cpu += stage_cpu_ns(&stage) - c0;
        assert!(stage.settle(Duration::from_millis(10), PATIENCE), "at rest");
    }
    stage.stop().expect("clean stop");
    cpu as f64 / f64::from(txns) / 1_000.0
}

/// A paragraph of 100 glyphs from a pool of 90 (Markdown: each chunk lists its own).
fn paragraph(k: u32) -> Vec<u32> {
    (0..100).map(|i| 1 + (k * 7 + i * 13) % 90).collect()
}

/// A terminal row of 60 glyphs listing its own (before Content's C-95).
#[cfg(feature = "measure")]
fn row_listing(k: u32) -> Vec<u32> {
    (0..60).map(|i| 1 + (k * 5 + i * 11) % 95).collect()
}

/// Rows that list nothing and one chunk after them listing the view's 95 glyphs (C-95).
#[cfg(feature = "measure")]
fn row_or_table(k: u32) -> Vec<u32> {
    if k == 60 {
        (1..=95).collect()
    } else {
        Vec::new()
    }
}

/// A document whose transactions replace chunks in place is applied whole, every transaction,
/// and the Stage comes to rest after them (the replaced chunks' text ensured once each, DR-49).
#[test]
fn replaced_chunks_are_applied_and_the_stage_rests() {
    let us = run(
        &Doc {
            chunks: 12,
            glyphs: paragraph,
        },
        3,
        40,
    );
    assert!(us > 0.0, "the Stage worked");
}

/// At a steady scale the view's exact context is set (DR-50): a replaced chunk's new glyph is
/// asked for at the view's scale, and a replaced chunk whose glyphs are all present asks for
/// nothing, however many other chunks the item has (DR-49).
#[test]
fn a_replaced_chunk_asks_for_its_new_glyphs_and_nothing_else() {
    let (stage, mut content, item) = start();
    let chunks = 12;
    let glyph_defs = (1..=91)
        .map(|s| GlyphDef {
            slot: s,
            face: 0,
            gid: 36 + (s % 90) as u16,
            g_local: s,
        })
        .collect();
    let first = (0..chunks)
        .map(|k| ChunkPatch::Insert {
            at: k,
            range: ArenaRange {
                block: 0,
                first: k,
                count: 1,
            },
            bounds: chunk_bounds(k),
            flags: 0,
            glyph_uses: uses(paragraph(k)),
        })
        .collect();
    let requests = |s: &StageHandle| s.status.raster_requests.load(Ordering::Relaxed);
    let r_start = requests(&stage);
    send(
        &mut content,
        Txn {
            turn: 1,
            font_defs: vec![FontDef {
                font_inst: FONT,
                face: 0,
                size: 14.0,
            }],
            glyph_defs,
            items: vec![ItemUpdate {
                item,
                chunks: first,
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    wait_applied(&stage, &mut content, 1);
    assert!(stage.settle(Duration::from_millis(50), PATIENCE), "at rest");
    let r0 = requests(&stage);
    assert!(
        r0 >= r_start + 2,
        "curves and exact rasters asked for: {} requests",
        r0 - r_start
    );
    let replace = |k: u32, first: u32, glyphs: Vec<u32>| ChunkPatch::Replace {
        slot: k,
        range: ArenaRange {
            block: 0,
            first,
            count: 1,
        },
        bounds: chunk_bounds(k),
        flags: 0,
        glyph_uses: uses(glyphs),
    };
    send(
        &mut content,
        Txn {
            turn: 2,
            items: vec![ItemUpdate {
                item,
                chunks: vec![replace(3, 100, paragraph(3))],
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    wait_applied(&stage, &mut content, 2);
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    assert_eq!(requests(&stage), r0, "nothing new to raster");
    let mut glyphs = paragraph(5);
    glyphs.push(91);
    send(
        &mut content,
        Txn {
            turn: 3,
            items: vec![ItemUpdate {
                item,
                chunks: vec![replace(5, 101, glyphs)],
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    wait_applied(&stage, &mut content, 3);
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    assert_eq!(requests(&stage), r0 + 1, "one request, for the new glyph");
    stage.stop().expect("clean stop");
}

#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement: build with --features measure"]
fn measure_the_text_ensure_per_transaction() {
    let cases: [(&str, Doc, u32); 4] = [
        (
            "markdown, 40 paragraphs, 1 replaced per transaction",
            Doc {
                chunks: 40,
                glyphs: paragraph,
            },
            1,
        ),
        (
            "markdown, 40 paragraphs, 10 replaced per transaction",
            Doc {
                chunks: 40,
                glyphs: paragraph,
            },
            10,
        ),
        (
            "terminal take, 60 rows listing their glyphs (before C-95)",
            Doc {
                chunks: 60,
                glyphs: row_listing,
            },
            60,
        ),
        (
            "terminal take, 60 rows and one glyph chunk (C-95)",
            Doc {
                chunks: 61,
                glyphs: row_or_table,
            },
            60,
        ),
    ];
    println!("Stage CPU per transaction, µs (null host, 240 Hz; three runs, median [min–max]):");
    for (name, doc, per) in &cases {
        let mut v: Vec<f64> = (0..3).map(|_| run(doc, *per, 200)).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!("  {name}: {:.1} [{:.1}–{:.1}]", v[1], v[0], v[2]);
    }
}
