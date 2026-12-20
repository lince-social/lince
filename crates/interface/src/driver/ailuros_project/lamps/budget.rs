//! Compare the same observed lamps without advancing the user's room. Only
//! the snapshot is taken on the content thread. There is no worker, lease or
//! subscription in this synchronous native path.
use super::{Circuit, Lamps, SCOPE_INTERVALS, SCOPE_SAMPLES, TICK_NS, TRACE, cpu_ns};
use crate::heap_audit;
use lince_ailuros_project::jobs::{Budget, JobKind};
use lince_content::reactive::RtExt;
use lince_content::world::World;
use lince_network_solver::policy::budget::Policy;
use serde_json::{Value, json};
use std::time::Instant;

mod material;

const ROOM: usize = 256;
const OWNER: &str = "ailuros-lamps";
const DURATION_NS: u64 = 10_000_000_000 + TICK_NS;
const RETURNS: usize = 100;
pub(super) const STALE: usize = 16;
pub(super) const CANCELLED: &str = "Cancelled before the circuit took over";

pub(super) fn allowance() -> usize {
    Budget::for_kind(JobKind::NativeBench).memory_bytes as usize
}

// Reserve both models through publication. Include the queue, trace and
// sample buffers even when empty. Audit the actual simultaneous peak below.
fn reservation(copies: usize, solvers: usize) -> usize {
    (32 * 1024usize)
        .saturating_mul(copies)
        .saturating_add((128 * 1024usize).saturating_mul(solvers))
}

pub(super) fn admit(copies: usize, solvers: usize, available: usize) -> Result<(), String> {
    let need = reservation(copies, solvers);
    Policy::prepared(0).admit(need, available).map_err(|_| {
        format!("Memory limit: {solvers} circuits in {copies} lamps need {need} bytes together, {available} available")
    })
}

fn size(available: usize) -> Result<(usize, Vec<String>), String> {
    let mut refusals = Vec::new();
    for n in [ROOM, 64, 16, 1] {
        match admit(n, n, available) {
            Ok(()) => return Ok((n, refusals)),
            Err(reason) => refusals.push(reason),
        }
    }
    Err(refusals.join("\n"))
}

pub(crate) fn source(w: &mut World) -> Result<Circuit, String> {
    let views = w
        .ext::<super::super::Sessions>()
        .ok_or("No open room")?
        .views
        .borrow()
        .clone();
    for view in views.iter().filter(|v| !v.gone.get() && v.is_attached()) {
        let Some(shared) = view.shared(w) else {
            continue;
        };
        let room = shared.work.lamps.borrow();
        if room.len() == ROOM
            && room.live_timers() == ROOM as u64
            && room.solvers() == 0
            && room.nominal() == Circuit::BLINK
        {
            return Ok(room.nominal());
        }
    }
    Err("The comparison needs the running room of 256 timed Blink lamps.".into())
}

/// Inspect the live room after each half minute. The per-lamp trace holds
/// 64 entries, so the two windows cover every edge without growing it.
pub(crate) fn observe(w: &mut World, count: u64, paused: bool) -> Result<Value, String> {
    let views = w.ext::<super::super::Sessions>().ok_or("No open room")?
        .views.borrow().clone();
    for view in views.iter().filter(|v| !v.gone.get() && v.is_attached()) {
        if super::super::is_background(w, view.item) {
            continue;
        }
        let Some(shared) = view.shared(w) else { continue };
        let room = shared.work.lamps.borrow();
        let total = count * ROOM as u64;
        if room.len() != ROOM || room.nominal() != Circuit::BLINK {
            continue;
        }
        if shared.work.paused_at.get().is_some() != paused
            || shared.work.wake.get().is_some() == paused
            || w.peek(shared.work.edges) != Some(total)
            || w.peek(shared.work.view_edges) != Some(total)
            || room.total_edges() != total || room.events() != total || room.backlog() != 0
            || room.solvers() != 0 || room.steps() != 0 || room.live_timers() != ROOM as u64
        {
            return Err(format!(
                "Expected {total} observed events on 256 timers, paused={paused}. Got {} events, {} steps and {} solvers",
                room.events(), room.steps(), room.solvers()
            ));
        }
        const HALF: u64 = 500_000_000;
        let start = room.lamps[0].started_ns;
        let first = count.saturating_sub(60);
        if super::now(&shared).checked_sub(start) != Some(count * HALF) {
            return Err("The lamp clock and observation instant disagree".into());
        }
        for (n, lamp) in room.lamps.iter().enumerate() {
            if lamp.started_ns != start || lamp.edges != count || !lamp.on
                || !matches!(lamp.behavior, super::Behavior::Timed { due_ns, .. }
                    if due_ns == start + (count + 1) * HALF)
                || !lamp.trace.iter().rev().take(60).copied().eq(
                    (first + 1..=count).rev().map(|i| start + i * HALF))
            {
                return Err(format!("Copy {} differs from the exact timed orbit at edge {count}", n+1));
            }
        }
        return Ok(json!({
            "initial_lights":ROOM, "edges":room.total_edges(), "start_ns":start,
            "timer_events":room.events(), "backlog":room.backlog(),
            "verified_from_exclusive":first, "verified_through":count, "period_ns":2 * HALF,
            "timer_count":room.live_timers(), "solvers":room.solvers(), "steps":room.steps(),
            "paused":paused, "wake":shared.work.wake.get().is_some(),
        }));
    }
    Err("No live foreground room of 256 timed lamps".into())
}

fn memory() -> Option<(usize, usize)> {
    heap_audit::scope_interval(OWNER)
}

fn check_peak(peak: Option<usize>, bound: usize) -> Result<(), String> {
    if let Some(used) = peak
        && used > bound
    {
        return Err(format!(
            "The lamps used {used} bytes, above their {bound} byte reservation"
        ));
    }
    Ok(())
}

fn run(circuit: Circuit, n: usize, detailed: usize, pair: usize) -> Result<(u64, Value), String> {
    admit(n, detailed, allowance())?;
    let before = memory().map(|m| m.0);
    let split = super::super::workload::counting();
    let mut room = heap_audit::scope(OWNER, || -> Result<_, String> {
        let mut room = Lamps::new(circuit);
        for i in 0..n {
            room.place_at(0, i >= detailed)?;
        }
        Ok(room)
    })?;
    if room.solvers() != detailed
        || room.live_timers() != (n - detailed) as u64
        || !room.lamps.iter().all(|lamp| lamp.on && lamp.edges == 0)
    {
        return Err("The comparison did not start with identical powered lights".into());
    }
    let (mut timers, mut solve, mut idle, mut idle_ticks, mut samples) = (0, 0, 0, 0, 0);
    let mut observer = vec![0u64; n];
    let wall = Instant::now();
    let start = cpu_ns();
    heap_audit::scope(OWNER, || -> Result<(), String> {
        for tick in 1..=DURATION_NS / TICK_NS {
            let now = tick * TICK_NS;
            let old = (room.events(), room.steps());
            let changes = if split {
                let first = cpu_ns();
                let mut boundary = first;
                let result = room.advance_observed(now, usize::MAX, || boundary = cpu_ns())?;
                let end = cpu_ns();
                timers += boundary - first;
                if detailed == 0 {
                    idle += end - boundary;
                } else {
                    solve += end - boundary;
                }
                result.emitted
            } else {
                room.advance(now)?
            };
            // Read the same signal on every copy, at every observation. Do not
            // walk the traces, allocate samples or serialize inside the interval.
            let mut seen = 0;
            for (lamp, prev) in room.lamps.iter().zip(&mut observer) {
                if lamp.edges != *prev {
                    if lamp.edges != *prev + 1 || lamp.on != lamp.edges.is_multiple_of(2) {
                        return Err(format!(
                            "A missing or out-of-order light change at {now} ns"
                        ));
                    }
                    *prev = lamp.edges;
                    seen += 1;
                }
            }
            if seen != changes {
                return Err(format!(
                    "Expected {changes} signals, saw {seen} at {now} ns"
                ));
            }
            if changes == 0 && (room.events(), room.steps()) == old {
                idle_ticks += 1;
            }
            samples += n;
        }
        Ok(())
    })?;
    let cpu = cpu_ns() - start;
    let elapsed = wall.elapsed().as_nanos() as u64;
    let measured = memory();
    check_peak(measured.map(|m| m.1), reservation(n, detailed))?;
    let mut worst_edge = 0f64;
    let mut worst_interval = 0f64;
    let mut worst_timer = 0u64;
    for (i, lamp) in room.lamps.iter().enumerate() {
        if observer[i] != 20 || lamp.trace.len() != 20 {
            return Err(format!(
                "Copy {} delivered {} of 20 edges",
                i + 1,
                observer[i]
            ));
        }
        let mut last = 0;
        for (index, &edge) in lamp.trace.iter().enumerate() {
            let number = index as u64 + 1;
            if i >= detailed {
                worst_timer = worst_timer.max(edge.abs_diff(number * 500_000_000));
            }
            let error = edge as f64 - number as f64 * circuit.half_ns();
            worst_edge = worst_edge.max(error.abs());
            worst_interval = worst_interval.max(((edge - last) as f64 - circuit.half_ns()).abs());
            last = edge;
        }
    }
    if worst_edge > 2e6
        || worst_interval > 1e6
        || worst_timer != 0
        || room.events() != (20 * (n - detailed)) as u64
        || room.backlog() != 0
        || (room.steps() == 0) != (detailed == 0)
        || (detailed == 0 && idle_ticks != DURATION_NS / TICK_NS - 20)
    {
        return Err(format!(
            "{detailed} circuits: {worst_edge} ns orbit error, {worst_interval} ns interval error, {worst_timer} ns timer error, {} events, {} steps, {} pending",
            room.events(),
            room.steps(),
            room.backlog()
        ));
    }
    let row = json!({
        "pair": pair + 1, "active_groups": detailed, "live_timers": room.live_timers(),
        "sim_ns": room.at_ns(), "cpu_ns": cpu, "elapsed_ns": elapsed,
        "timer_dispatch_cpu_ns": split.then_some(timers), "solver_cpu_ns": split.then_some(solve),
        "idle_dispatch_cpu_ns": split.then_some(idle),
        "retained_bytes": measured.map(|m| m.0), "peak_bytes": measured.map(|m| m.1),
        "initial": n, "samples": samples, "changes": room.total_edges(),
        "events": room.events(), "steps": room.steps(), "idle_ticks": idle_ticks,
        "max_orbit_error_ns": worst_edge, "max_interval_error_ns": worst_interval,
        "max_integer_deadline_error_ns": worst_timer,
    });
    drop(room);
    if memory().map(|m| m.0) != before {
        return Err("The comparison retained allocations after closing its room".into());
    }
    Ok((cpu, row))
}

// Exercise edits faster than the simulation clock. No stale entry can
// disappear just because the benchmark waited for its original deadline.
fn switches(circuit: Circuit) -> Result<Value, String> {
    let selected = 16;
    let at = 250_000_000;
    let needed = reservation(ROOM, 1);
    admit(ROOM, 1, allowance())?;
    let before = memory().map(|m| m.0);
    let mut room = heap_audit::scope(OWNER, || {
        let mut room = Lamps::new(circuit);
        for _ in 0..ROOM {
            room.add_timed(0);
        }
        room
    });
    room.advance(at)?;
    let due = room.due(selected);
    let denied = room
        .detail_unless(selected, at, needed - 1, || false)
        .err()
        .ok_or("An unaffordable transition ran")?;
    let aborted = room
        .detail_unless(selected, at, needed, || true)
        .err()
        .ok_or("A cancelled transition ran")?;
    if !denied.starts_with("Memory limit")
        || aborted != CANCELLED
        || room.due(selected) != due
        || room.agenda.generations().cancelled != 0
        || room.solvers() != 0
        || room.live_timers() != ROOM as u64
        || room.accounting.counted().len() != ROOM
    {
        return Err("A denied or cancelled switch changed the timer owner".into());
    }
    // Make the previous owner deliver the edge before starting the stress run.
    let now = due.ok_or("The selected lamp has no deadline")?;
    if heap_audit::scope(OWNER, || room.advance(now))? != ROOM as u64
        || room.on(selected) != Some(false)
    {
        return Err("The previous timers did not deliver exactly once after cancellation".into());
    }
    let due = room.due(selected);
    let estimates = room.accounting.counted().clone();
    let cycle = |room: &mut Lamps, cap| -> Result<(), String> {
        heap_audit::scope(OWNER, || {
            room.detail_unless(selected, now, cap, || false)?;
            if room.solvers() != 1
                || room.live_timers() != ROOM as u64 - 1
                || room.on(selected) != Some(false)
                || room.accounting.electrical_loads().len() != 1
                || room.accounting.counted().len() != ROOM - 1
            {
                return Err("The switch left two owners or lost the powered light".into());
            }
            room.time(selected, now)?;
            Ok(())
        })
    };
    for _ in 0..SCOPE_INTERVALS {
        cycle(&mut room, needed + 1)?;
    }
    let base = memory().map(|m| m.0);
    let mut rows = Vec::with_capacity(RETURNS);
    let mut peak = None;
    for turn in 0..RETURNS {
        let start = cpu_ns();
        cycle(&mut room, needed)?;
        let cpu = cpu_ns() - start;
        let measured = memory();
        peak = peak.max(measured.map(|m| m.1));
        let stale = room
            .agenda
            .len()
            .checked_sub(ROOM)
            .ok_or("Missing queued timers")?;
        let lamp = &room.lamps[selected];
        if room.solvers() != 0
            || room.live_timers() != ROOM as u64
            || stale > STALE
            || room.backlog() != 0
            || room.steps() != 0
            || room.total_edges() != ROOM as u64
            || lamp.trace.len() > TRACE
            || lamp.samples.len() > SCOPE_SAMPLES
            || lamp.intervals.len() != SCOPE_INTERVALS
            || (0..ROOM).any(|i| room.due(i) != due || room.on(i) != Some(false))
            || room.accounting.counted() != &estimates
            || !room.accounting.electrical_loads().is_empty()
            || measured.map(|m| m.0) != base
        {
            return Err(format!(
                "Return {} changed a light, phase, energy or ownership: {} timers, {stale} stale, {base:?} baseline vs {measured:?} bytes",
                turn + 1,
                room.live_timers()
            ));
        }
        rows.push(json!({
            "cycle": turn + 1, "cpu_ns": cpu, "stale": stale,
            "live_bytes": measured.map(|m| m.0), "peak_bytes": measured.map(|m| m.1),
        }));
    }
    check_peak(peak, needed)?;
    let retired = room.agenda.generations().cancelled;
    let compacted = room.agenda.compact_retired();
    if room.agenda.len() != ROOM
        || retired != (SCOPE_INTERVALS + RETURNS) as u64
        || room.advance(due.ok_or("Missing next edge")?)? != ROOM as u64
        || room.events() != 2 * ROOM as u64
    {
        return Err("Compaction lost or duplicated a live edge".into());
    }
    drop(room);
    if memory().map(|m| m.0) != before {
        return Err("The switch comparison retained state after closing".into());
    }
    Ok(json!({
        "selected": selected + 1, "returns": rows, "stale_limit": STALE,
        "cancelled_generations": retired, "final_compaction": compacted,
        "memory_denied": denied, "cancelled": aborted, "reserved_bytes": needed,
        "rest_bytes": base, "peak_bytes": peak, "timers_at_rest": ROOM,
        "native": "synchronous, no workers, leases or subscriptions",
    }))
}

pub(crate) fn compare(circuit: Circuit) -> Result<Value, String> {
    let (n, refusals) = size(allowance())?;
    let mut runs = Vec::new();
    let mut times = [[0u64; 5]; 3];
    let modes = [0, 1, n];
    for pair in 0..5 {
        let order = if pair % 2 == 0 { [0, 1, 2] } else { [2, 1, 0] };
        for mode in order {
            let (cpu, row) = run(circuit, n, modes[mode], pair)?;
            times[mode][pair] = cpu;
            runs.push(row);
        }
    }
    let medians = times.map(|mut values| {
        values.sort_unstable();
        values[2]
    });
    if medians[0] >= medians[2] {
        return Err(format!(
            "The timed room did not save simulation CPU: {medians:?} ns for {n} lamps, samples {times:?}"
        ));
    }
    Ok(json!({
        "copies": n, "memory_limit_bytes": allowance(), "refused": refusals,
        "tick_ns": TICK_NS, "runs": runs, "switches": switches(circuit)?,
        "material_to_light": material::compare(circuit)?,
        "median_cpu_ns": { "timed": medians[0], "one_detailed": medians[1], "detailed": medians[2] },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_admission_uses_the_largest_equal_size_that_fits_both_models() {
        for (n, lower) in [(256, 64), (64, 16), (16, 1)] {
            let peak = reservation(n, n);
            let (fewer, reasons) = size(peak - 1).unwrap();
            assert_eq!(fewer, lower);
            assert!(!reasons.is_empty());
            assert_eq!(size(peak).unwrap().0, n);
            assert_eq!(size(peak + 1).unwrap().0, n);
        }
        assert!(size(reservation(1, 1) - 1).is_err());
    }
}
