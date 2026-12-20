use super::*;
pub(super) use spatial::motor::{Drive, Shaft};

pub(super) fn parse(text: &str) -> Result<Vec<Drive>, String> {
    let mut drives = vec![];
    for line in text.split(';').filter(|x| !x.trim().is_empty()) {
        let words = line.split_whitespace().collect::<Vec<_>>();
        let [number, pose, parameters, off] = words.as_slice() else {
            return Err(
                "A drive row takes mate, target, seven motor values and switch-off seconds".into(),
            );
        };
        let mate = number
            .parse::<usize>()
            .ok()
            .and_then(|i| i.checked_sub(1))
            .ok_or("Give a mate number starting at 1")?;
        let [
            effort,
            speed,
            reduction,
            backlash,
            damping,
            stiffness,
            efficiency,
        ] = forms::vector(parameters)?;
        drives.push(Drive {
            mate,
            target: forms::number(pose)?,
            effort,
            speed,
            reduction,
            backlash,
            damping,
            stiffness,
            efficiency,
            off_ns: ns(off, 1e9)?,
        });
    }
    Ok(drives)
}
pub(super) fn text(d: &Drive) -> String {
    format!(
        "{} {} {} {}",
        d.mate + 1,
        d.target,
        forms::list([
            d.effort,
            d.speed,
            d.reduction,
            d.backlash,
            d.damping,
            d.stiffness,
            d.efficiency
        ]),
        d.off_ns as f64 * 1e-9
    )
}
pub(super) fn check(a: &Assembly, c: &Config) -> Result<String, String> {
    let mut names = vec![];
    let mut used = std::collections::BTreeSet::new();
    for d in &c.drives {
        if !used.insert(d.mate) {
            return Err("A mate may have only one drive".into());
        }
        let joint = a
            .constraints
            .get(d.mate)
            .filter(|_| matches!(a.sources.get(d.mate), Some(Source::Mate(_))))
            .ok_or("Missing drive mate")?;
        d.check(joint.kind, joint.limits, c.settings.step_ns)
            .map_err(|why| format!("Mate {} · {why}", d.mate + 1))?;
    }
    for (i, (joint, source)) in a.constraints.iter().zip(&a.sources).enumerate() {
        if !matches!(source, Source::Mate(_)) {
            continue;
        }
        let mode = match c.drives.iter().find(|d| d.mate == i) {
            Some(d) if d.effort > 0. => format!(
                "motor limit {} at stall · no-load speed {} · gear {} · backlash {} · damping {} · efficiency {} · off {} ns",
                d.effort, d.speed, d.reduction, d.backlash, d.damping, d.efficiency, d.off_ns
            ),
            Some(d) => format!("passive · damping {}", d.damping),
            None => "passive".into(),
        };
        let stops = joint
            .limits
            .map(|(lo, hi)| format!(" · stops {lo} to {hi}"))
            .unwrap_or_default();
        names.push(format!(
            "mate {} · {}{stops} · {mode}",
            i + 1,
            joint.kind.name()
        ))
    }
    Ok(names.join(" | "))
}
pub(super) fn advance(
    c: &Config,
    model: &Model,
    rig: &mut Mechanism,
    gravity: [f64; 3],
    previous: Option<&Sample>,
) -> Result<(Vec<spatial::Reading>, Vec<Shaft>), String> {
    let Some(old) = previous else {
        return Ok((
            branch::readings(c, rig)?,
            c.drives
                .iter()
                .map(|d| {
                    let mut shaft = d.initial();
                    if let Some(b) = &c.branch {
                        shaft.input = b.joints[d.mate]
                    }
                    shaft
                })
                .collect(),
        ));
    };
    let dt = c.settings.step_ns as f64 * 1e-9;
    let mut effort = vec![0.; old.joints.len()];
    let mut actuators = Vec::new();
    for (d, past) in c.drives.iter().zip(&old.shafts) {
        let now = d.command(past, &old.joints[d.mate], old.at_ns, dt);
        effort[d.mate] = now.output_effort + now.damping_effort;
        actuators.push(now);
    }
    let support = [0, 1, 2].map(|i| {
        let site = &model.assembly.constraints[model.floor[i]];
        spatial::Support {
            body: site.b,
            point_m: site.anchor_a.origin_m,
            force_n: [0., 0., old.normal_n[i]],
        }
    });
    rig.advance_supported(gravity, &effort, &support)?;
    let next = branch::readings(c, rig)?;
    for (d, shaft) in c.drives.iter().zip(&mut actuators) {
        d.finish(shaft, &old.joints[d.mate], &next[d.mate], dt)?;
    }
    Ok((next, actuators))
}
pub(super) fn controls(
    w: &mut World,
    view: &Rc<Castle>,
    form: &forms::Form<14>,
    state: Rc<RefCell<State>>,
) {
    let row = look::wrap_row(w, form.section);
    let mate = forms::input(w, row, "Dragged mate", "1", 74.);
    let input = form.entries[11];
    let v = view.clone();
    look::button(w, row, "Use dragged pose", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let result = (|| -> Result<String, String> {
            let s = shared.session.borrow();
            let i = forms::text(w, mate)
                .trim()
                .parse()
                .map_err(|_| "Give the number of the dragged mate")?;
            let root = model::assembly(s.scene())?.ok_or("Add occurrences first")?;
            let j = model::joint(s.scene(), root, i)?;
            let current = *state
                .borrow()
                .travel
                .get(&j.key)
                .ok_or("Drag or set the joint travel in Assembly first")?;
            use lince_scene::doc::mount::MateKind;
            let target = match j.kind {
                MateKind::Revolute => current.to_radians(),
                MateKind::Prismatic => current,
                _ => return Err("Select a revolute or sliding joint".into()),
            };
            let mut drives = parse(&forms::text(w, input))?;
            if let Some(d) = drives.iter_mut().find(|d| d.mate == i - 1) {
                d.target = target;
            } else {
                drives.push(Drive {
                    mate: i - 1,
                    target,
                    effort: 0.,
                    speed: 0.,
                    reduction: 1.,
                    backlash: 0.,
                    damping: 0.,
                    stiffness: 0.,
                    efficiency: 1.,
                    off_ns: 0,
                })
            }
            Ok(drives.iter().map(text).collect::<Vec<_>>().join("; "))
        })();
        match result {
            Ok(rows) => {
                w.set_field_text(input, &rows);
                v.say(w,"Copied comparison target in radians or metres. New rows are passive. Save the study to compare under gravity.")
            }
            Err(e) => v.say(w, e),
        }
    });
}
