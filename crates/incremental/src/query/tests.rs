use super::*;

/// Four numbers; whether each is even; how many are even; a number doubled; a query that reads
/// itself.
struct Numbers;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Q {
    Even(u32),
    CountEven,
    Double(u32),
    Loop,
}

impl Rules for Numbers {
    type Input = u32;
    type Query = Q;
    type Value = u64;

    fn compute(&self, query: Q, cx: &mut Cx<'_, Numbers>) -> u64 {
        match query {
            Q::Even(i) => u64::from(cx.input(i).unwrap_or(0).is_multiple_of(2)),
            Q::CountEven => (0..4).map(|i| cx.query(Q::Even(i))).sum(),
            Q::Double(i) => cx.input(i).unwrap_or(0) * 2,
            Q::Loop => cx.query(Q::Loop),
        }
    }
}

fn engine() -> Engine<Numbers> {
    let mut engine = Engine::new();
    for i in 0..4 {
        engine.set(i, u64::from(i) * 2);
    }
    engine
}

fn outcomes(engine: &mut Engine<Numbers>) -> Vec<(Q, Outcome)> {
    engine
        .take_log()
        .into_iter()
        .map(|entry| (entry.query, entry.outcome))
        .collect()
}

#[test]
fn a_result_that_keeps_its_value_stops_propagation() {
    let mut engine = engine();
    assert_eq!(engine.get(&Numbers, Q::CountEven), 4);
    engine.take_log();
    engine.take_stats();

    assert!(engine.set(0, 10));
    assert_eq!(engine.get(&Numbers, Q::CountEven), 4);
    assert_eq!(
        outcomes(&mut engine),
        [
            (Q::Even(0), Outcome::Unchanged),
            (Q::CountEven, Outcome::Reused)
        ]
    );
    let stats = engine.take_stats();
    assert_eq!((stats.ran, stats.unchanged, stats.marked), (1, 1, 2));
}

#[test]
fn setting_the_same_value_marks_nothing() {
    let mut engine = engine();
    engine.get(&Numbers, Q::CountEven);
    engine.take_stats();
    assert!(!engine.set(1, 2));
    assert_eq!(engine.take_stats().marked, 0);
    assert_eq!(engine.state(Q::CountEven), Some(false));
}

#[test]
fn a_value_changed_back_is_recalled_without_running() {
    let mut engine = engine();
    engine.get(&Numbers, Q::CountEven);
    engine.set(0, 3);
    assert_eq!(engine.get(&Numbers, Q::CountEven), 3);
    engine.take_log();
    engine.take_stats();

    engine.set(0, 0);
    assert_eq!(engine.get(&Numbers, Q::CountEven), 4);
    assert_eq!(
        outcomes(&mut engine),
        [
            (Q::Even(0), Outcome::Recalled),
            (Q::CountEven, Outcome::Recalled)
        ]
    );
    assert_eq!(engine.take_stats().ran, 0);
}

#[test]
fn a_released_query_is_not_marked_or_run() {
    let mut engine = engine();
    assert_eq!(engine.get(&Numbers, Q::Double(1)), 4);
    engine.get(&Numbers, Q::CountEven);
    assert!(engine.release(Q::Double(1)));
    assert!(!engine.release(Q::Even(1)), "CountEven still reads it");
    engine.take_stats();
    engine.take_log();

    engine.set(1, 7);
    let stats = engine.take_stats();
    assert_eq!(stats.marked, 2, "Even(1) and CountEven only");
    assert_eq!(engine.state(Q::Double(1)), None);
    assert!(engine.take_log().is_empty(), "nothing runs until asked");
}

#[test]
fn an_unasked_query_stays_dirty_and_does_not_run() {
    let mut engine = engine();
    engine.get(&Numbers, Q::Double(2));
    engine.take_log();
    engine.set(2, 9);
    assert_eq!(engine.state(Q::Double(2)), Some(true));
    assert!(engine.take_log().is_empty());
    assert_eq!(engine.get(&Numbers, Q::Double(2)), 18);
}

#[test]
#[should_panic(expected = "reads itself")]
fn a_cycle_is_refused() {
    let mut engine = engine();
    engine.get(&Numbers, Q::Loop);
}
