//! Material to light, on one selected occurrence in the same timed room.
//! Resolve the accepted property before compiling. Neither the solver nor
//! the substitute timer should have to consult the specimen again.
use super::{Circuit, Lamps, OWNER, ROOM, TICK_NS, cpu_ns};
use crate::heap_audit;
use lince_specimen::properties::{
    library::{Change, Library},
    material::{MaterialRevision, Property, Source},
};
use serde_json::{Value, json};
use std::time::Instant;

fn queries() -> Option<u64> {
    #[cfg(feature = "measure")]
    if super::super::super::workload::counting() {
        return Some(lince_specimen::properties::material::query_count());
    }
    None
}

fn timed<T>(run: impl FnOnce() -> Result<T, String>) -> Result<(T, Value), String> {
    let _ = super::memory();
    let begin = Instant::now();
    let start = cpu_ns();
    let value = heap_audit::scope(OWNER, run)?;
    let elapsed = cpu_ns() - start;
    let wall = begin.elapsed().as_nanos() as u64;
    let heap = super::memory();
    Ok((
        value,
        json!({"cpu_ns":elapsed,"elapsed_ns":wall,
        "live_bytes":heap.map(|m|m.0),"peak_bytes":heap.map(|m|m.1)}),
    ))
}

fn unchanged(room: &Lamps, at: u64) -> Result<(), String> {
    const HALF: u64 = 500_000_000;
    let due = (at / HALF + 1) * HALF;
    for index in 1..ROOM {
        let lamp = &room.lamps[index];
        if room.due(index) != Some(due)
            || lamp.edges != at / HALF
            || lamp
                .trace
                .iter()
                .enumerate()
                .any(|(k, &edge)| edge != (k as u64 + 1) * HALF)
        {
            return Err(format!("At {at} ns the strip changed copy {}", index + 1));
        }
    }
    Ok(())
}

fn sample(
    library: &Library,
    circuit: Circuit,
    id: &str,
    ohms: f64,
    half: u64,
) -> Result<Value, String> {
    let mut room = heap_audit::scope(OWNER, || -> Result<Lamps, String> {
        let mut room = Lamps::new(circuit);
        room.add(0)?;
        for _ in 1..ROOM {
            room.add_timed(0);
        }
        Ok(room)
    })?;
    let first = queries();
    let (strip, material) =
        timed(|| super::super::strip_fork(library, id, [10e-3, 1e-3, 10e-6, 20.0], circuit))?;
    let resistance = strip.circuit.r1_ohms;
    let read = queries();
    if (resistance - ohms).abs() > 0.01
        || strip.half_ns != half
        || read.zip(first).is_some_and(|(end, start)| end != start + 1)
    {
        return Err(format!(
            "{id} produced {resistance} Ω with {} ns half-period",
            strip.half_ns
        ));
    }
    let (_, compile) = timed(|| room.fork(0, 0, strip))?;
    unchanged(&room, 0)?;
    let end = 20 * half + TICK_NS;
    let (_, solve) = timed(|| {
        for tick in 1..=end / TICK_NS {
            room.advance(tick * TICK_NS)?;
        }
        Ok(())
    })?;
    let steps = room.steps();
    let trace = &room.lamps[0].trace;
    let worst = trace
        .iter()
        .enumerate()
        .map(|(index, &edge)| edge.abs_diff((index as u64 + 1) * half))
        .max()
        .unwrap_or(u64::MAX);
    if steps == 0 || trace.len() != 20 || worst > 1_000_000 || queries() != read {
        return Err(format!(
            "{id} lost the detailed orbit or evaluated the material again: {steps} steps, {trace:?}"
        ));
    }
    unchanged(&room, end)?;
    let (_, transition) = timed(|| {
        room.time(0, end)?;
        room.recheck(0)?;
        Ok(())
    })?;
    let due = room.due(0).ok_or("Missing substitute timer")?;
    if due.abs_diff(21 * half) > 1_000_000
        || room.live_timers() != ROOM as u64
        || room.solvers() != 0
        || room.accounting.counted().len() != ROOM
    {
        return Err(format!("{id} failed to transfer light, phase and energy"));
    }
    let stop = end + 10 * half;
    let (_, steady) = timed(|| {
        for tick in (end / TICK_NS + 1)..=stop / TICK_NS {
            room.advance(tick * TICK_NS)?;
        }
        Ok(())
    })?;
    unchanged(&room, stop)?;
    let trace = &room.lamps[0].trace;
    if trace.len() != 30
        || trace[20..]
            .iter()
            .enumerate()
            .any(|(i, &edge)| edge != due + i as u64 * half)
        || room.steps() != steps
        || room.solvers() != 0
        || queries() != read
    {
        return Err(format!(
            "{id} lost a deadline or repeated an evaluation on the timer"
        ));
    }
    Ok(json!({
        "revision":id, "r1_ohms":resistance, "period_ns":2 * half,
        "material":material, "circuit_compile":compile, "circuit_solve":solve,
        "transition":transition, "steady_timer":steady, "steps":steps,
        "solve_ns":end, "timer_ns":stop-end, "worst_edge_error_ns":worst,
        "other_schedules_verified": ROOM-1, "timer_steps":room.steps()-steps,
        "queries_after_resolution": queries().zip(read).map(|(end, start)|end-start),
    }))
}

pub(super) fn compare(circuit: Circuit) -> Result<Value, String> {
    let mut library = Library::default();
    for (id, conductivity) in [("A", 13.862_943_611_2), ("B", 6.931_471_805_6)] {
        let mut material = MaterialRevision::new("sense-strip", id)?;
        material.accept(Property::new(
            "electrical_conductivity",
            "S/m",
            conductivity,
            1e-6,
            (283.15, 303.15),
            Source::Supplier {
                reference: "synthetic strip".into(),
            },
            id,
        )?)?;
        let change = if id == "A" {
            Change::Start(material)
        } else {
            Change::Revise(material)
        };
        library.apply(&change)?;
    }
    let a = sample(&library, circuit, "sense-strip@A", 72_134.752, 500_000_000)?;
    let b = sample(
        &library,
        circuit,
        "sense-strip@B",
        144_269.504,
        1_000_000_000,
    )?;
    Ok(json!([a, b]))
}
