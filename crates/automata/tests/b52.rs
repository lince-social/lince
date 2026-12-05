//! Fixture B52 — cellular automata (stage 046a, AUT.W01): a two-state rule with a known
//! oscillator and a known glider on 256 × 256 cells, and one rule with mismatched types. Proofs:
//! the known period and displacement, an equal state hash at generation 1,000 on two runs, no
//! wake-ups while paused, the mismatched rule refused by the kernel's one checker. And a cell
//! painted while paused, one step, undo, save and reopen.

use std::sync::Arc;

use lince_automata::garden::{GENERATION_PORT, LIVE, PAINT, X, Y};
use lince_automata::rule::{life, mismatched, two_species};
use lince_automata::{CLOCK, CellRule, Garden, GardenState, Pattern, RuleError, compile};
use lince_kernel::{Master, Refusal, SECOND, Stepping, Ty, Value, drive};

const SIDE: u32 = 256;

const BLINKER: [[i64; 2]; 3] = [[0, 0], [1, 0], [2, 0]];
/// The glider that travels one cell right and one down (rows grow down) every four
/// generations.
const GLIDER: [[i64; 2]; 5] = [[1, 0], [2, 1], [0, 2], [1, 2], [2, 2]];
/// A still life.
const BLOCK: [[i64; 2]; 4] = [[0, 0], [1, 0], [0, 1], [1, 1]];

fn rule(def: lince_automata::RuleDef) -> Arc<CellRule> {
    Arc::new(compile(&def).expect("the rule checks"))
}

/// The pulsar, period 3: on a 13 × 13 square, rows 0, 5, 7 and 12 hold columns 2–4 and 8–10,
/// and the same with rows and columns exchanged.
fn pulsar() -> Vec<[i64; 2]> {
    let mut cells = Vec::new();
    for a in [0, 5, 7, 12] {
        for b in [2, 3, 4, 8, 9, 10] {
            cells.push([b, a]);
            cells.push([a, b]);
        }
    }
    cells
}

fn garden(def: lince_automata::RuleDef, pattern: &Pattern) -> Garden {
    Garden::new("Cell garden", rule(def), pattern)
}

fn with(cells: &[[i64; 2]], at: [i64; 2]) -> Pattern {
    let mut p = Pattern::new(SIDE, SIDE);
    p.place(at, cells, 1);
    p
}

/// Generation by generation, cell by cell, with the rule's own answers: the reference the
/// stencil kernel must equal.
fn reference(rule: &CellRule, p: &Pattern) -> Pattern {
    let mut next = Pattern::new(p.width(), p.height());
    for y in 0..i64::from(p.height()) {
        for x in 0..i64::from(p.width()) {
            let mut around = Vec::with_capacity(8);
            for (dx, dy) in [
                (-1, 0),
                (1, 0),
                (0, -1),
                (0, 1),
                (-1, -1),
                (1, -1),
                (-1, 1),
                (1, 1),
            ] {
                around.push(p.get(x + dx, y + dy));
            }
            next.set(x, y, rule.next(p.get(x, y), &around));
        }
    }
    next
}

#[test]
fn a_blinker_and_a_pulsar_return_to_their_start_after_their_periods() {
    for (cells, period) in [(BLINKER.to_vec(), 2u64), (pulsar(), 3)] {
        let start = with(&cells, [120, 120]);
        let mut g = garden(life(), &start);
        let first = g.state_hash();
        for t in 1..period {
            g.advance_to(CLOCK.time_of(t));
            assert_ne!(g.pattern(), start, "not back before its period ({t})");
        }
        g.advance_to(CLOCK.time_of(period));
        assert_eq!(g.pattern(), start, "back after {period} generations");
        assert_eq!(g.live(), start.live() as i64);
        assert_ne!(g.state_hash(), first, "the generation is part of the state");
        g.advance_to(CLOCK.time_of(10 * period));
        assert_eq!(g.pattern(), start, "and after ten periods");
    }
}

#[test]
fn a_glider_moves_one_cell_diagonally_every_four_generations() {
    let mut g = garden(life(), &with(&GLIDER, [10, 10]));
    let worked = g.advance_to(CLOCK.time_of(400));
    assert_eq!(worked.work, 400);
    assert_eq!(worked.reached, CLOCK.time_of(400));
    assert_eq!(g.generation(), 400);
    assert_eq!(
        g.pattern(),
        with(&GLIDER, [110, 110]),
        "100 cells right and down"
    );
    assert_eq!(g.live(), 5);
    // Across the far corner of the region the glider meets the fixed empty boundary.
    g.advance_to(CLOCK.time_of(2_000));
    assert!(g.live() <= 5);
}

#[test]
fn the_same_seed_gives_the_same_state_hash_at_generation_1000() {
    let run = || {
        let mut g = garden(life(), &Pattern::scatter(SIDE, SIDE, 46, 2, 30));
        g.advance_to(CLOCK.time_of(1_000));
        (g.generation(), g.state_hash(), g.pattern())
    };
    let (a, b) = (run(), run());
    assert_eq!(a.0, 1_000);
    assert_eq!(a, b, "two runs from one seed agree");
    let start = garden(life(), &Pattern::scatter(SIDE, SIDE, 46, 2, 30));
    assert_ne!(start.state_hash(), a.1);
}

#[test]
fn the_stencil_kernel_equals_a_cell_by_cell_reference_across_brick_edges() {
    for (def, states) in [(life(), 2), (two_species(), 3)] {
        let r = compile(&def).expect("checks");
        let mut want = Pattern::scatter(64, 64, 52, states, 35);
        let mut g = garden(def, &want);
        for t in 1..=24 {
            want = reference(&r, &want);
            g.advance_to(CLOCK.time_of(t));
            assert_eq!(g.pattern(), want, "{} generation {t}", r.name());
        }
    }
}

#[test]
fn a_paused_field_makes_no_wake_ups() {
    let mut m = Master::new();
    let d = m.add(Box::new(garden(life(), &with(&GLIDER, [10, 10]))));
    assert_eq!(drive(&mut m, SECOND), 100, "one wake-up a generation");
    let generation = |m: &Master| m.domain(d).and_then(|g| g.output(GENERATION_PORT));
    assert_eq!(generation(&m), Some(Value::Int(100)));

    m.pause(d);
    assert_eq!(m.next_due(), None, "a paused field is not due");
    assert_eq!(drive(&mut m, 60 * SECOND), 0, "no wake-up in a minute");
    assert_eq!(generation(&m), Some(Value::Int(100)));

    // Step, while paused: one generation, no wake-up of the master.
    let wakes = m.wakes();
    m.step(d);
    assert_eq!(generation(&m), Some(Value::Int(101)));
    assert_eq!(m.wakes(), wakes);

    // Run again: it goes on from where it stood.
    m.run(d);
    assert!(m.next_due().is_some());
    m.reset(d).expect("reset");
    assert_eq!(generation(&m), Some(Value::Int(0)), "Reset: the seed again");
}

#[test]
fn a_field_at_rest_makes_no_wake_ups_until_a_cell_is_painted() {
    let mut m = Master::new();
    let d = m.add(Box::new(garden(life(), &with(&BLOCK, [40, 40]))));
    assert_eq!(
        drive(&mut m, SECOND),
        1,
        "one generation finds it unchanged"
    );
    assert_eq!(m.next_due(), None);
    assert_eq!(drive(&mut m, 60 * SECOND), 0);

    // A blinker painted beside the block wakes it.
    for (x, y) in [(100, 100), (101, 100), (102, 100)] {
        m.set_input(d, X, Value::Int(x)).expect("x");
        m.set_input(d, Y, Value::Int(y)).expect("y");
        m.set_input(d, PAINT, Value::Int(1)).expect("paint");
    }
    assert_eq!(
        m.domain(d).and_then(|g| g.output(LIVE)),
        Some(Value::Int(7))
    );
    assert!(m.next_due().is_some(), "painted: due again");
    assert_eq!(
        drive(&mut m, SECOND),
        99,
        "generations 2 to 100: the blinker never rests"
    );
}

#[test]
fn a_rule_with_mismatched_types_is_refused_by_the_shared_checker() {
    assert_eq!(
        compile(&mismatched()),
        Err(RuleError::Refused(Refusal::TypeMismatch {
            op: "if",
            left: Ty::Bool,
            right: Ty::Int,
        }))
    );
    let mut units = life();
    units.expression = "if n == 3 m then 1 else 0".into();
    assert!(matches!(
        compile(&units),
        Err(RuleError::Refused(Refusal::TypeMismatch { op: "=", .. }))
    ));
}

#[test]
fn paint_while_paused_step_once_undo_save_and_reopen() {
    let seed = with(&BLOCK, [40, 40]);
    let mut m = Master::new();
    let d = m.add(Box::new(garden(life(), &seed)));
    m.pause(d);

    // Paint a blinker while paused; what Undo goes back to is the state before the step.
    for x in 60..63 {
        m.set_input(d, X, Value::Int(x)).expect("x");
        m.set_input(d, Y, Value::Int(60)).expect("y");
        m.set_input(d, PAINT, Value::Int(1)).expect("paint");
    }
    let before = m.snapshots();
    m.step(d);
    let stepped = m.state_hashes();
    assert_ne!(stepped[0], before[0].hash);
    m.restore(&before).expect("undo");
    assert_eq!(m.state_hashes()[0], before[0].hash, "undone");

    // Save: the generation and the cells as text; reopen: a new garden from the seed, then the
    // saved state.
    let saved = m.domain(d).expect("the garden").get_state();
    let state = saved
        .state
        .downcast_ref::<GardenState>()
        .expect("a garden's state")
        .clone();
    let text = state.pattern.encode();
    let reopened_pattern = Pattern::decode(&text).expect("reads back");
    let r = rule(life());
    let mut reopened = Garden::new("Cell garden", r.clone(), &seed);
    reopened
        .set_state(
            &GardenState {
                generation: state.generation,
                pattern: reopened_pattern,
            }
            .snapshot(&r),
        )
        .expect("the same shape");
    assert_eq!(reopened.state_hash(), saved.hash, "reopened equal");
    assert_eq!(reopened.live(), 7);
}

/// The frame budget for one generation of 256 × 256 cells: 1/60 s. A timing, so only in a
/// release build: `cargo test --release -p lince-automata -- --ignored`.
#[test]
#[ignore = "a timing: run in a release build with --ignored"]
fn a_region_of_256_by_256_steps_inside_the_frame_budget() {
    let mut g = garden(life(), &Pattern::scatter(SIDE, SIDE, 46, 2, 30));
    let mut took = Vec::new();
    for t in 1..=61 {
        let start = std::time::Instant::now();
        g.advance_to(CLOCK.time_of(t));
        took.push(start.elapsed());
    }
    took.sort();
    let median = took[took.len() / 2];
    assert!(
        median.as_secs_f64() < 1.0 / 60.0,
        "median generation {median:?}"
    );
}
