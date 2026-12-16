use lince_laboratory::geist::learning::performance;

/// Both meters exercise exactly the same controller rows. Check coverage
/// before inspecting the tail latency or allocations of the prepared path.
pub fn complete(
    baseline: &[performance::Batch],
    owners: &[performance::OwnerBatch],
    schedule: performance::Schedule,
    wall_paced: bool,
) -> bool {
    use performance::Path;
    if schedule.warmup != 500
        || schedule.samples != 3000
        || schedule.repetitions != 5
        || schedule.wall_paced != wall_paced
    {
        return false;
    }
    let repetitions = usize::from(schedule.repetitions);
    if baseline.len() != 6 * repetitions || owners.len() != 12 * repetitions {
        return false;
    }
    for roles in [1, 10, 100] {
        let mut expected = None;
        for repetition in 0..schedule.repetitions {
            for enabled in [false, true] {
                if !baseline.iter().any(|r| {
                    r.instances == roles
                        && r.repetition == repetition
                        && r.enabled == enabled
                        && r.samples == schedule.samples
                        && r.wall_paced == wall_paced
                        && r.refusals == 0
                }) {
                    return false;
                }
            }
            for route in [
                Path::Passive,
                Path::Reference,
                Path::Prepared,
                Path::Checked,
            ] {
                let Some(row) = owners
                    .iter()
                    .find(|r| r.roles == roles && r.repetition == repetition && r.route == route)
                else {
                    return false;
                };
                if row.samples != schedule.samples
                    || row.wall_paced != wall_paced
                    || row.skipped != 0
                    || row.duplicate != 0
                    || row.refusals != 0
                    || row.hot_model_loads != 0
                {
                    return false;
                }
                if route != Path::Passive
                    && (row.model_loads == 0
                        || row.shared_instances != roles
                        || row.owner_calls == 0
                        || expected.replace(row.trace).is_some_and(|d| d != row.trace))
                {
                    return false;
                }
            }
        }
    }
    true
}
