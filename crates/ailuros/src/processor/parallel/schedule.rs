//! Event scheduler. One half-duplex DMA link, one issue port, a shared
//! memory port with independently serviced banks and a lane array can
//! overlap across resident contexts. Each port grants a whole instruction.
use super::*;
use kernel::Context;
const LINK: usize = 0;
const ISSUE: usize = 1;
const SHARED: usize = 2;
const LANES: usize = 3;
const PORT: [usize; 6] = [LINK, ISSUE, SHARED, LANES, SHARED, LINK];

struct Pending {
    group: Group,
    phase: usize,
    earliest: u64,
}
fn pending(
    input: &[Vector],
    d: Device,
    slot: usize,
    width: usize,
    first: usize,
    free: u64,
) -> Option<Pending> {
    if first >= input.len() {
        return None;
    }
    let count = width.min(input.len() - first);
    // DMA starts once the entire source group is available. No extrapolation
    // of the next sample and no double charging overlap as elapsed time.
    let ready = (input[first + count - 1].ns * u64::from(d.mhz)).div_ceil(1000);
    Some(Pending {
        group: Group {
            first,
            count,
            slot,
            ready,
            phases: [[0; 2]; 6],
            input_wait: ready.saturating_sub(free),
            queues: [0; 4],
            conflicts: 0,
        },
        phase: 0,
        earliest: free.max(ready),
    })
}
fn memory_cost(d: Device, count: usize) -> (u64, u64) {
    let mut cycles = 0;
    let mut issued = 0;
    for base in (0..count).step_by(d.lanes as usize) {
        let mut banks = [0u32; 128];
        for word in base..count.min(base + d.lanes as usize) {
            let bank = (word * d.stride as usize) % d.banks as usize;
            banks[bank] += 1
        }
        cycles += u64::from(banks.into_iter().max().unwrap_or(1));
        issued += 1
    }
    (cycles, cycles - issued)
}
fn duration(d: Device, g: &mut Group, phase: usize) -> u64 {
    match phase {
        0 | 5 => {
            let payload = g.count as u64 * if phase == 0 { 2 } else { 1 };
            u64::from(d.setup_cycles) + payload.div_ceil(u64::from(d.link_bytes))
        }
        1 => 1,
        2 | 4 => {
            let (cycles, conflicts) = memory_cost(d, g.count);
            g.conflicts += conflicts;
            cycles
        }
        _ => {
            (g.count as u64).div_ceil(u64::from(d.lanes))
                * match d.engine {
                    Engine::Vector { .. } => 1,
                    Engine::Array { .. } => 2,
                }
        }
    }
}
pub(super) fn simulate(input: &[Vector], tolerance: u8, d: Device) -> Result<Profile, String> {
    let width = d.group()?;
    let capacity = d.shared_bytes as usize / (2 * width * d.stride as usize);
    let residents = capacity
        .min(d.residents as usize)
        .min(input.len().div_ceil(width));
    let mut contexts = (0..residents)
        .map(|_| Context::new(width, d))
        .collect::<Vec<_>>();
    let mut work = (0..residents)
        .map(|i| pending(input, d, i, width, i * width, 0))
        .collect::<Vec<_>>();
    let (mut cursor, mut next) = (0, residents * width);
    let mut available = [0u64; 4];
    let mut busy = [0u64; 4];
    let mut groups = vec![];
    let mut values = vec![0; input.len()];
    let mut saturated = 0;
    while let Some((start, _, slot)) = work
        .iter()
        .enumerate()
        .filter_map(|(i, entry)| {
            let p = entry.as_ref()?;
            let ready = p.earliest.max(available[PORT[p.phase]]);
            let priority = match d.policy {
                Policy::RoundRobin => (i + residents - cursor) % residents,
                Policy::Oldest => p.group.first,
            };
            Some((ready, priority, i))
        })
        .min()
    {
        let mut p = work[slot].take().ok_or("Missing scheduled group.")?;
        let port = PORT[p.phase];
        let time = duration(d, &mut p.group, p.phase);
        let end = start + time;
        available[port] = end;
        busy[port] += time;
        p.group.phases[p.phase] = [start, end];
        p.group.queues[port] += start - p.earliest;
        let unit = &mut contexts[slot];
        let range = p.group.first..p.group.first + p.group.count;
        match p.phase {
            0 => unit.receive(&input[range]),
            1 => unit.dispatch(input.len() - p.group.first),
            2 => unit.load(),
            3 => saturated += unit.execute(d.lanes as usize),
            4 => unit.store(),
            _ => unit.send(&mut values[range]),
        }
        cursor = (slot + 1) % residents;
        p.phase += 1;
        p.earliest = end;
        if p.phase == 6 {
            groups.push(p.group);
            work[slot] = pending(input, d, slot, width, next, end);
            next += width;
        } else {
            work[slot] = Some(p)
        }
    }
    groups.sort_by_key(|g| g.first);
    let elapsed_cycles = available[LINK];
    let elapsed_ns = elapsed_cycles as f64 * 1000. / f64::from(d.mhz);
    let bytes = input.len() as u64 * 3;
    let c = d.energy;
    let idle_nj = c.idle_mw * elapsed_ns / 1000.;
    let instructions = match d.engine {
        Engine::Vector { .. } => 4,
        Engine::Array { .. } => 5, // launch, load, widen/add, clamp, store
    };
    let dynamic_nj = (input.len() as f64 * (c.lane_pj + 2. * c.shared_pj)
        + bytes as f64 * c.link_pj
        + (groups.len() * instructions) as f64 * c.issue_pj)
        / 1000.;
    let first_difference = values
        .iter()
        .zip(input)
        .position(|(&v, s)| s.expected().abs_diff(v) > tolerance);
    let vxsat = matches!(d.engine, Engine::Vector { .. }).then(|| contexts.iter().any(|v| v.vxsat));
    Ok(Profile {
        residents,
        bytes,
        link_cycles: busy[LINK],
        shared_cycles: busy[SHARED],
        compute_cycles: busy[LANES],
        slot_wait: groups.iter().map(|g| g.input_wait).sum(),
        queue_cycles: std::array::from_fn(|i| groups.iter().map(|g| g.queues[i]).sum()),
        bank_conflicts: groups.iter().map(|g| g.conflicts).sum(),
        elapsed_cycles,
        elapsed_ns,
        idle_nj,
        dynamic_nj,
        saturated,
        vxsat,
        values,
        first_difference,
        groups,
    })
}
