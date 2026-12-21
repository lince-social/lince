//! Pin each repeat to the earlier observed workload, including the
//! installations that stayed in place while the left pod was exchanged.
use super::*;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Repeat {
    pub previous: Link,
    pub drawing: String,
    /// Stable placement names. The serial at the left placement changes.
    pub left: String,
    pub right: String,
}

pub fn pin(
    s: &Session,
    build: &Build,
    prior: &str,
    pods: &str,
    drawing: String,
) -> Result<Repeat, String> {
    let [a, b] = pods
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "Give left and right installed serials.")?;
    let (left, _) = build.unit(a)?;
    let (right, _) = build.unit(b)?;
    let path = Run::path(prior);
    let (_, digest) = read::<Run>(s, &path, MEASURED, Role::Evidence)?;
    Ok(Repeat {
        previous: Link {
            id: prior.into(),
            digest,
        },
        drawing,
        left: left.into(),
        right: right.into(),
    })
}

fn compare(before: &Plan, after: &Plan, t: &Repeat) -> Result<(), String> {
    let previous = match after.mode {
        Mode::Mobile => Mode::Desk,
        Mode::Repaired => Mode::Mobile,
        Mode::HeldOut => Mode::Repaired,
        Mode::Desk => return Err("A desk trial starts a sequence.".into()),
    };
    if previous != before.mode
        || after.workload != before.workload
        || after.held_out != before.held_out
        || before.build.inputs.get(&t.drawing).is_none()
        || after.build.inputs.get(&t.drawing) != before.build.inputs.get(&t.drawing)
    {
        return Err(format!(
            "Repeat the {} workload with the same saved drawing and held-out choice.",
            previous.label()
        ));
    }
    let units = &after.build.units;
    if t.left == t.right
        || [&t.left, &t.right]
            .iter()
            .any(|k| units.get(*k).is_none_or(|u| u.calibration.is_none()))
    {
        return Err("Identify and calibrate both distinct pod installations.".into());
    }
    if after.mode == Mode::Mobile {
        return Ok(());
    }
    let old = before
        .repeat
        .as_ref()
        .ok_or("Missing earlier matched pod trial.")?;
    if old.left != t.left
        || old.right != t.right
        || old.drawing != t.drawing
        || before.course != after.course
        || before.calibration_surface != after.calibration_surface
        || before.rule != after.rule
        || before.procedure != after.procedure
    {
        return Err("Repeat the same course, pod positions, measurement and criterion.".into());
    }
    if after.mode == Mode::HeldOut {
        if before.build.units != *units
            || before.build.firmware != after.build.firmware
            || before.build.inputs != after.build.inputs
            || before.sensor != after.sensor
            || before.calibration != after.calibration
            || after.surface != before.held_out
        {
            return Err(
                "Change only the reserved load or surface after the repaired comparison.".into(),
            );
        }
    } else {
        let old = &before.build.units;
        let previous = old.get(&t.left).ok_or("Missing original left pod.")?;
        let fitted = &units[&t.left];
        let same_instrument =
            before.sensor == after.sensor && before.calibration == after.calibration;
        let replaced_instrument = before.sensor == previous.serial && after.sensor == fitted.serial;
        if before.surface != after.surface
            || !(same_instrument || replaced_instrument)
            || old.len() != units.len()
            || !old.contains_key(&t.right)
            || old
                .iter()
                .any(|(k, u)| k != &t.left && units.get(k) != Some(u))
            || previous.serial == fitted.serial
            || previous.exchange.checked_add(1) != Some(fitted.exchange)
        {
            return Err("Exchange just the left pod at the original load and surface. Keep every other installation.".into());
        }
    }
    Ok(())
}

pub fn matched(s: &Session, p: &Plan) -> Result<(), String> {
    if p.mode == Mode::Desk && p.repeat.is_none() {
        return Ok(());
    }
    let repeat = p.repeat.as_ref().ok_or("Select the preceding run.")?;
    let (r, before) = observation(s, &repeat.previous.id)?;
    if s.sources()[&Run::path(&r.id)].digest != repeat.previous.digest {
        return Err("Earlier workload observation changed.".into());
    }
    if !matches!(
        decide(&before, Some(&r)).status,
        Status::Passed | Status::Failed
    ) {
        return Err("Complete the earlier bounded comparison before changing conditions.".into());
    }
    compare(&before, p, repeat)
}
pub fn ready(s: &Session, p: &Plan) -> Result<(), String> {
    matched(s, p)?;
    if let Some(guard) = &p.safety {
        guard.current(s, p)?
    }
    if p.mode == Mode::Repaired {
        let t = p.repeat.as_ref().ok_or("Missing replacement identity.")?;
        let (_, prior) = observation(s, &t.previous.id)?;
        let previous = &prior.build.units[&t.left];
        let (slot, placement) = s
            .scene()
            .placements
            .iter()
            .find(|(k, _)| k.to_string() == t.left)
            .ok_or("The left pod is absent.")?;
        if s.service_phase(*slot).map_err(|e| e.to_string())?
            != Some(crate::service::Phase::Returned)
            || placement.service.earlier.last().is_none_or(|was| {
                was.unit.to_string() != previous.serial || was.from != previous.installed
            })
        {
            return Err(
                "Power down, exchange, identify and return the left pod through Physical units."
                    .into(),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pod(serial: &str) -> Unit {
        Unit {
            serial: serial.into(),
            design: "pod".into(),
            installed: 1,
            exchange: 0,
            calibration: Some("measured".into()),
        }
    }
    #[test]
    fn held_out_load_follows_a_matched_single_exchange() {
        let t = Repeat {
            previous: Link {
                id: "mobile".into(),
                digest: "a".repeat(64),
            },
            drawing: "drawing".into(),
            left: "L".into(),
            right: "R".into(),
        };
        let m = Plan {
            id: "baseline".into(),
            mode: Mode::Mobile,
            build: Build {
                project: "pair".into(),
                configuration: "two pods".into(),
                revision: "r".into(),
                units: BTreeMap::from([("L".into(), pod("A")), ("R".into(), pod("B"))]),
                firmware: Pins::new(),
                inputs: Pins::from([("drawing".into(), "digest".into())]),
            },
            course: "straight".into(),
            workload: "edit".into(),
            surface: "oak".into(),
            calibration_surface: "oak".into(),
            held_out: "tile".into(),
            sensor: "B".into(),
            calibration: "gauge".into(),
            procedure: "travel check".into(),
            rule: Rule {
                quantity: "travel".into(),
                unit: "mm".into(),
                limit: Limit::AtMost(10.),
                method: "ruler".into(),
                measure: Measure::Last,
                basis: Basis::Hard,
            },
            prediction: Some(Prediction {
                solver: None,
                interval: [5., 7.],
                source: "odometer".into(),
                basis: Basis::Hard,
            }),
            predecessor: None,
            repeat: Some(t.clone()),
            safety: None,
        };
        let mut repaired = m.clone();
        repaired.mode = Mode::Repaired;
        assert!(compare(&m, &repaired, &t).is_err());
        repaired.build.units.insert(
            "L".into(),
            Unit {
                exchange: 1,
                ..pod("C")
            },
        );
        assert!(compare(&m, &repaired, &t).is_ok());
        let mut alternate = repaired.clone();
        alternate.mode = Mode::HeldOut;
        alternate.surface = "tile".into();
        assert!(compare(&m, &alternate, &t).is_err());
        assert!(compare(&repaired, &alternate, &t).is_ok());
        let mut changed = alternate.clone();
        changed.rule.basis = Basis::Statistical;
        assert!(compare(&repaired, &changed, &t).is_err());
        let mut changed = alternate.clone();
        changed
            .build
            .inputs
            .insert("mechanical/mount.json".into(), "other".into());
        assert!(compare(&repaired, &changed, &t).is_err());
        let mut changed = alternate.clone();
        changed.sensor = "C".into();
        assert!(compare(&repaired, &changed, &t).is_err());
        alternate.build.units.insert("R".into(), pod("D"));
        assert!(compare(&repaired, &alternate, &t).is_err());
    }
}
