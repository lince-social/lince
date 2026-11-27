//! Content time per event for the Time Castle (`05ah` step 6), on the stage double: no GPU, Content's
//! time only (its handlers, turns and deferred units; the double's own work is excluded).
//!
//! A 420 × 420 clock with a day's schedule (40 entries over the window, 12 of them within the
//! aperture), and these events, each repeated; the median and the spread (max − min) are printed
//! with the most computations one event ran:
//!
//! - a tick with the moving cursor (the countdowns' text; the face untouched);
//! - the seam's redraw (the hand and the band ends at it, every ~1.4 s at this size);
//! - a tick with the cursor fixed at the top that turns the face (the dial's ticks and bands, every
//!   ~1.4 s at this size);
//! - one entry's time changing (a field patch: its band moves);
//! - the schedule's answer arriving whole (40 entries);
//! - a press that selects a band ("Record selected");
//! - opening and closing the controls.
//!
//! `crates/tools-life/scripts/cargo.sh build -p lince-tools-life --profile fast --example measure`

#[path = "../tests/common/mod.rs"]
mod common;

use common::{pass, row, setup, snapshot, T0};
use lince_content::bus::{Row, Value};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_tools_life::castle::geometry::Cursor;
use lince_tools_life::castle::CastleDef;
use lince_tools_life::civil::MINUTE;
use lince_tools_life::Kind;
use std::sync::Arc;

const SUB: u32 = 70;

fn entry(key: u64, from: i64, until: i64) -> Row {
    row(key, &[
        ("head", Value::Text(format!("Task {key}").into())),
        ("origin", Value::Text("manual".into())),
        ("schedule_category", Value::Text("timed".into())),
        ("from_ms", Value::Int(T0 + from * MINUTE)),
        ("until_ms", Value::Int(T0 + until * MINUTE)),
        ("source_record", Value::Ids(Arc::from(vec![key + 1000]))),
        ("quantity", Value::Int(-1)),
    ])
}

/// 40 entries: 12 within the next hour (some overlapping), the rest before and after.
fn day() -> Vec<Row> {
    let mut v = Vec::new();
    for i in 0..40u64 {
        let from = -60 + i as i64 * 7;
        v.push(entry(i + 1, from, from + 5 + (i as i64 % 3) * 6));
    }
    v
}

fn timed(d: &mut StageDouble, f: impl FnOnce(&mut StageDouble)) -> (f64, u64) {
    let (c0, r0) = (d.content_ns, d.c.w.rt.stats.runs);
    f(d);
    ((d.content_ns - c0) as f64 / 1e3, d.c.w.rt.stats.runs - r0)
}

fn report(name: &str, v: &mut [(f64, u64)]) {
    if v.is_empty() {
        return println!("{name}: no events");
    }
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n = v.len();
    let runs = v.iter().map(|x| x.1).max().unwrap_or(0);
    let p90 = v[(n * 9 / 10).min(n - 1)].0;
    println!("{name}: median {:.1} µs, p90 {p90:.1} µs, max {:.1} µs over {n} events; at most {runs} computations", v[n / 2].0, v[n - 1].0);
}

fn main() {
    let (mut d, life, clock) = setup();
    let mut def = CastleDef::new(SUB, SUB + 1, "UTC");
    def.past_tasks = true;
    d.w().add_item(1, "Time Castle", life.builder(Kind::TimeCastle(def)));
    d.place(1, [0.0, 0.0], [420.0, 420.0], Lod::Live);
    d.pump();
    let mut answers = Vec::new();
    for rev in 1..=21u64 {
        // Every other answer moves each entry by a minute: a real change each time.
        let mut rows = day();
        if rev % 2 == 0 {
            for r in rows.iter_mut() {
                for (f, v) in r.values.iter_mut() {
                    if *f == common::field("from_ms") && let Value::Int(t) = v {
                        *t += MINUTE;
                    }
                }
            }
        }
        answers.push(timed(&mut d, |d| {
            snapshot(d, SUB, rev, rows);
            d.pump();
        }));
    }
    report("the schedule's answer (40 entries)", &mut answers[1..]);
    // Ticks with the moving cursor: the countdowns each time; the seam about every 1.7 s (its tail).
    let mut ticks = Vec::new();
    for _ in 0..120 {
        ticks.push(timed(&mut d, |d| pass(d, &clock, 1000)));
    }
    report("a tick, moving cursor (the countdowns; the seam in the tail)", &mut ticks);
    // One entry's time changing.
    let mut patches = Vec::new();
    let mut rev = 21;
    for i in 0..40 {
        patches.push(timed(&mut d, |d| {
            common::patch(d, SUB, rev, 40, 5, "from_ms", Value::Int(T0 + (10 + i % 5) * MINUTE));
            d.pump();
        }));
        rev += 1;
    }
    report("one entry's time changing (its band moves)", &mut patches);
    // A press selecting a band: entry 10 from 10:03 to 10:08, ahead of now; at 10:05:30 it is 33°
    // round the dial (the moving cursor keeps instants at their local-time angle), in its lane.
    d.attach();
    let mut presses = Vec::new();
    let a = std::f64::consts::TAU * 5.5 / 60.0;
    let p = [210.0 + 174.0 * a.sin() as f32, 210.0 - 174.0 * a.cos() as f32];
    for _ in 0..40 {
        presses.push(timed(&mut d, |d| {
            d.click_at(p);
            d.pump();
        }));
    }
    report("a press near a band (selection and its event)", &mut presses);
    // Opening and closing the controls.
    let mut opens = Vec::new();
    for _ in 0..20 {
        d.attach();
        opens.push(timed(&mut d, |d| {
            d.click(Role::Button, "Memento mori. Clock controls").unwrap();
            d.pump();
        }));
        d.attach();
        let _ = d.click(Role::Button, "Hide clock controls");
        d.pump();
    }
    report("opening the controls (the Clock tab)", &mut opens);
    // The cursor fixed at the top: the face turns.
    let mut fixed = Vec::new();
    {
        let k = life.castle_settings(&d.c.w, 1).expect("settings");
        assert_eq!(k.cursor, Cursor::Moving);
    }
    d.attach();
    d.click(Role::Button, "Memento mori. Clock controls").unwrap();
    d.pump();
    d.attach();
    d.click(Role::Button, "Cursor stays at top").unwrap();
    d.pump();
    d.attach();
    let _ = d.click(Role::Button, "Hide clock controls");
    d.pump();
    for _ in 0..120 {
        fixed.push(timed(&mut d, |d| pass(d, &clock, 1000)));
    }
    report("a tick, fixed cursor (the face turning about every 1.7 s, in the tail)", &mut fixed);
    println!("ticks run by the shared second: {}", life.clock().ticks());
}
