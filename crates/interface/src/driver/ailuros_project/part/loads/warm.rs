//! Free thermal strain at an explicit datum. A study never moves the accepted
//! poses or changes a requirement's evidence. Each revision stores its choices.
use super::super::super::{
    assembly::handoff,
    studies::{
        Field, Key,
        forms::{self, Study},
        jobs::Job,
    },
};
use super::*;
use lince_ailuros_project::requirements;
use lince_specimen::properties::material::{Answer, query, to_si};
use lince_world::{connected_heat::Trace, interference::spatial as contact};

struct Warm;
const SOLVER: &str = "Ailuros warm clearance/1";

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Rule {
    label: String,
    obstacle: String,
    minimum_mm: Option<f64>,
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Config {
    slot: String,
    source: String,
    datum: String,
    start_k: f64,
    uncertainty_k: f64,
    rules: Vec<Rule>,
    support: Option<String>,
}

fn from_trace(trace: &Trace, region: &str, step: &str) -> Result<Vec<f64>, String> {
    let sample = if step == "last" {
        trace.frames.last()
    } else {
        trace.frames.get(
            step.parse::<usize>()
                .map_err(|_| "Give a step number or last")?,
        )
    };
    sample
        .and_then(|f| f.temperatures_k.get(region))
        .cloned()
        .ok_or_else(|| format!("Missing {region} at {step}"))
}

fn profile(s: &Session, c: &Config, read: &mut Inputs) -> Result<(String, Vec<f64>), String> {
    let target = member(s, &c.slot)?;
    let input = c.source.split_whitespace().collect::<Vec<_>>();
    let (key, region, step, variant) = match input.as_slice() {
        ["mount"] => {
            let part = target.design;
            let r = saved(s, &part)?;
            if r.occurrence.as_deref().is_some_and(|id| id != c.slot) {
                return Err("Mount study was run on another occurrence".into());
            }
            let h = cad::from_json(s.bytes_of(&part).ok_or("Missing hot part")?)
                .map_err(|e| e.to_string())?;
            let (field, _) = resolved(s, &part, &h)?;
            read.include(&field.inputs)?;
            read.add(s, &paths(&part)?[1])?;
            return Ok((part, field.temperatures_k));
        }
        ["heat", name, region, step] => (Key::new("heat", name)?, *region, *step, None),
        ["vents", name, variant, region, step] => {
            (Key::new("vents", name)?, *region, *step, Some(*variant))
        }
        _ => {
            return Err(
                "Use mount, heat name region step, or vents name variant region step".into(),
            );
        }
    };
    let (heat, temps) = if let Some(v) = variant {
        let cfg = key.read::<vents::Config>(s)?;
        let results = key.result::<vents::Scenarios>(s)?;
        if results.producer != vents::SOLVER {
            return Err("Recompute the ventilation comparison".into());
        }
        read.include(&results.inputs)?;
        let case = results
            .data
            .get(v)
            .ok_or("Use original, blocked or replacement")?;
        let trace = case.trace.as_ref().ok_or_else(|| {
            case.unresolved
                .clone()
                .unwrap_or_else(|| "Missing temperature profile".into())
        })?;
        (
            Key::new("heat", &cfg.heat)?,
            from_trace(trace, region, step)?,
        )
    } else {
        let results = key.result::<Trace>(s)?;
        if results.producer != network::SOLVER {
            return Err("Recompute the heat network".into());
        }
        read.include(&results.inputs)?;
        (key.clone(), from_trace(&results.data, region, step)?)
    };
    read.add(s, &key.output())?;
    let recipe = heat.read::<network::Config>(s)?;
    let part = recipe
        .parts
        .into_iter()
        .find(|r| r.name == region)
        .ok_or("The heat region no longer exists")?;
    if target.design != part.path || part.slot.as_ref().is_some_and(|id| id != &c.slot) {
        return Err("The thermal field belongs to a different occurrence or design".into());
    }
    if temps.len().checked_sub(1) != Some(part.cells) || !(2..=64).contains(&part.cells) {
        return Err(format!("Review the temperature nodes on {region}"));
    }
    Ok((part.path, temps))
}

struct Limit {
    label: String,
    obstacle: String,
    lower: Option<f64>,
    upper: Option<f64>,
    conditional: bool,
}
impl Limit {
    fn make(s: &Session, r: &Rule, read: &mut Inputs) -> Result<Self, String> {
        let mut out = Self {
            label: r.label.clone(),
            obstacle: r.obstacle.clone(),
            lower: r.minimum_mm,
            upper: None,
            conditional: false,
        };
        if r.minimum_mm.is_none() {
            read.add(s, requirements::PATH)?;
            let set = s.requirements().map_err(|e| e.to_string())?;
            let req = set
                .get(&r.label)
                .ok_or_else(|| format!("Unknown requirement {}", r.label))?;
            if req.unit != "mm" {
                return Err(format!(
                    "{} is in {}. Choose a clearance in mm",
                    r.label, req.unit
                ));
            }
            let (lo, hi) = req.bound.interval()?;
            out.lower = lo.map(|d| d.to_f64());
            out.upper = hi.map(|d| d.to_f64());
            out.conditional = !req.conditions.is_empty();
            out.label = req.line();
        }
        Ok(out)
    }

    fn status(&self, lo: f64, hi: f64) -> String {
        let min = self.lower.unwrap_or(f64::NEG_INFINITY);
        let max = self.upper.unwrap_or(f64::INFINITY);
        if self.conditional {
            return "uncertain · verify the requirement conditions first".into();
        }
        if hi < min || lo > max {
            return format!(
                "fail · outside by at least {:.7} mm",
                (min - hi).max(lo - max)
            );
        }
        if lo >= min && hi <= max {
            return format!("pass · margin {:.7} mm", (lo - min).min(max - hi));
        }
        "uncertain · interval crosses a limit".into()
    }
}

fn expansion(m: &MaterialRevision, t: &[f64], c: &Config) -> Result<([f64; 2], f64), String> {
    if t.len() < 2 {
        return Err("Run a study with a retained temperature profile".into());
    }
    let property = if m.properties.contains_key("thermal_expansion") {
        "thermal_expansion"
    } else {
        "thermal_expansion_coefficient"
    };
    if m.directions.contains_key(property) {
        return Err("Free isotropic expansion requires an isotropic coefficient".into());
    }
    let at = |k: f64| -> Result<[f64; 2], String> {
        let (value, unit, u) = match query(m, property, None, k) {
            Answer::Value {
                value,
                unit,
                uncertainty,
            } => (
                value,
                unit,
                uncertainty.ok_or("State the coefficient uncertainty")?,
            ),
            Answer::Unavailable { reason, .. } => return Err(reason),
        };
        let (alpha, unit_si) = to_si(value, &unit)?;
        if unit_si != "1/K" {
            return Err("Expansion must be in 1/K or ppm/K".into());
        }
        Ok([alpha, to_si(u, &unit)?.0])
    };
    let alpha = at(c.start_k)?;
    let mean = Slab::mean(t);
    let mut gradient = 0f64;
    let (mut lo, mut hi) = (c.start_k, c.start_k);
    for &k in t {
        gradient = gradient.max((k - mean).abs());
        lo = lo.min(k - c.uncertainty_k);
        hi = hi.max(k + c.uncertainty_k);
    }
    at(lo)?;
    at(hi)?;
    constant_over(m, property, lo, hi)?;
    Ok((alpha, gradient))
}

fn moved(
    mut cold: model::WorldBox,
    t: &[f64],
    c: &Config,
    alpha: [f64; 2],
    gradient: f64,
    shift: [f64; 3],
) -> Result<(model::WorldBox, String), String> {
    if !matches!(cold.geometry, contact::Geometry::Box) {
        return Err("Only an accepted solid prism can take this temperature field".into());
    }
    let sign = match c.datum.as_str() {
        "bottom" => 1.,
        "top" => -1.,
        _ => return Err("Select bottom or top as the fixed datum".into()),
    };
    let mut growth = [0.; 3];
    let mut bound = [0.; 3];
    for d in 0..3 {
        let err = c.uncertainty_k + if d == 2 { 0. } else { gradient };
        let (travel, range) = lince_laboratory::thermal_expansion::transfer_mm(
            2. * cold.half[d],
            t,
            c.start_k,
            alpha,
            err,
        )?;
        cold.half[d] += 0.5 * travel;
        growth[d] = travel;
        bound[d] = if d == 2 { range } else { 0.5 * range };
    }
    let radial = bound[0].hypot(bound[1]).hypot(bound[2]);
    for d in 0..3 {
        cold.centre[d] += shift[d] + cold.axes[2][d] * sign * growth[2] / 2.;
    }
    cold.limit_mm += radial;
    Ok((
        cold,
        format!(
            "free expansion about {} centre · part Δxyz {growth:.7?} mm · thermal bound ±{radial:.7} mm · support translation {shift:.7?} mm",
            c.datum
        ),
    ))
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Evaluation {
    summary: String,
    rows: Vec<String>,
}

fn measure(
    hot: &model::WorldBox,
    others: &[model::WorldBox],
    rule: &Limit,
    gradient: f64,
) -> Result<String, String> {
    let body = hot.spatial()?;
    let mut low = f64::INFINITY;
    let mut high = f64::INFINITY;
    let mut witness = None;
    let mut preview = false;
    for b in others
        .iter()
        .filter(|b| b.slot.to_string() == rule.obstacle)
    {
        let other = b.spatial()?;
        if other.preview {
            preview = true;
            continue;
        }
        let clearance = contact::clearance(&body, &other)?.with_limits(hot.limit_mm + b.limit_mm);
        let (lo, hi) = clearance.interval_mm();
        if lo < low {
            low = lo;
            witness = Some((b.name.clone(), clearance.witness.map(|w| w.point_mm)));
        }
        if !other.envelope {
            high = high.min(hi)
        }
    }
    if preview || !low.is_finite() {
        return Ok(format!(
            "{} · uncertain · missing or unmeasured obstacle geometry",
            rule.label
        ));
    }
    let (name, points) = witness.ok_or("Missing clearance witness")?;
    let status = if gradient > 1e-6 {
        "uncertain · nonuniform temperature can cause bending. Free-strain estimate only".into()
    } else {
        rule.status(low, high)
    };
    let upper = if high.is_finite() {
        format!("{high:.7}")
    } else {
        "unbounded envelope".into()
    };
    Ok(format!(
        "{} · {status} · gap [{low:.7}, {upper}] mm to {} {name} · witnesses {points:.6?} mm",
        rule.label, rule.obstacle
    ))
}

fn support(
    s: &Session,
    c: &Config,
    input: &handoff::MotionInput,
    read: &mut Inputs,
) -> Result<[f64; 3], String> {
    let Some(id) = &c.support else {
        return Ok([0.; 3]);
    };
    let key = Key::new("elastic", id)?;
    let selected = key.read::<spatial::Config>(s)?;
    let support = selected
        .frame
        .as_ref()
        .ok_or("The support study must use its assembly occurrence")?;
    let k = &input.kinematics;
    let coupled = k.constraints.iter().any(|j| {
        let a = k.paths[j.a][0].to_string();
        let b = k.paths[j.b][0].to_string();
        j.kind.name() == "fixed"
            && ((a == c.slot && &b == support) || (b == c.slot && &a == support))
    });
    if !coupled || support == &c.slot {
        return Err("Select a distinct support with a fixed mate to the heated occurrence".into());
    }
    let result = key.result::<lince_world::elasticity::selected::Field>(s)?;
    if result.producer != lince_world::elasticity::selected::SOLVER {
        return Err("Recompute the support".into());
    }
    read.include(&result.inputs)?;
    read.add(s, &key.output())?;
    Ok(lince_scene::doc::rotate(
        spatial::orientation(s, &selected)?,
        result.data.mean_loaded_mm,
    ))
}

fn prepare(s: &Session, key: Key, c: Config) -> Result<Job, String> {
    let mut read = key.inputs(
        s,
        [
            lince_ailuros_project::scene::PATH.into(),
            library::PATH.into(),
        ],
    )?;
    let input = handoff::transfer(s, s.generation().0, &model::Travel::new())?;
    for path in s.sources().keys().filter(|path| {
        path.starts_with("mechanical/")
            || path.starts_with("assembly/")
            || path.starts_with("bench/")
            || path.ends_with(".kicad_pcb")
            || path.as_str() == materials::layups::PATH
    }) {
        read.add(s, path)?;
    }
    let (part, temperatures) = profile(s, &c, &mut read)?;
    let built = spatial::geometry(s, &part)?;
    let (mat, _, _) = material_frame(s, &part, &built)?;
    let (alpha, gradient) = expansion(&mat, &temperatures, &c)?;
    let shift = support(s, &c, &input, &mut read)?;
    let rules = c
        .rules
        .iter()
        .map(|r| Limit::make(s, r, &mut read))
        .collect::<Result<Vec<_>, _>>()?;
    let bodies = input.boxes;
    let targets = bodies
        .iter()
        .filter(|b| b.slot.to_string() == c.slot)
        .collect::<Vec<_>>();
    let [target] = targets.as_slice() else {
        return Err("Choose a single solid occurrence".into());
    };
    let cold = (*target).clone();
    let (hot, description) = moved(cold.clone(), &temperatures, &c, alpha, gradient, shift)?;
    Ok(Box::new(move || {
        let mut rows = Vec::new();
        for rule in rules {
            let before = measure(&cold, &bodies, &rule, 0.)?;
            let after = measure(&hot, &bodies, &rule, gradient)?;
            rows.push(format!("Reference {before} · warm {after}"));
        }
        let result = Evaluation {
            summary: format!(
                "{} · {} · mean {:.6} K · {description}",
                c.source,
                c.slot,
                Slab::mean(&temperatures)
            ),
            rows,
        };
        key.produce(read, SOLVER, result, vec![])
    }))
}

fn parse(
    s: &Session,
    [slot, source, datum, temp, uncertainty, rules, support]: [String; 7],
) -> Result<Config, String> {
    let slot = occurrence_input(s, &slot)?;
    let uncertainty_k = forms::number(&uncertainty)?;
    if uncertainty_k < 0. || !matches!(datum.as_str(), "bottom" | "top") {
        return Err("Choose a datum face and give nonnegative temperature uncertainty".into());
    }
    let rules = network::rows(&rules, |row| {
        let (label, obstacle, minimum_mm) =
            match row {
                [label, id, min] => (*label, *id, Some(forms::number(min)?)),
                [label, id] if label.starts_with('@') => (&label[1..], *id, None),
                _ => return Err(
                    "Give requirement name, other slot and minimum mm, or @requirement and slot"
                        .into(),
                ),
            };
        let obstacle = occurrence_input(s, obstacle)?;
        if label.is_empty() || obstacle == slot {
            return Err("Give a requirement and a different obstacle".into());
        }
        Ok(Rule {
            label: label.into(),
            obstacle,
            minimum_mm,
        })
    })?;
    if rules.is_empty() || rules.len() > 64 {
        return Err("Add 1 to 64 clearance requirements".into());
    }
    Ok(Config {
        slot,
        source,
        datum,
        start_k: forms::positive(&temp)?,
        uncertainty_k,
        rules,
        support: (!support.is_empty()).then_some(support),
    })
}

impl Study<7> for Warm {
    type Config = Config;
    type Output = Evaluation;
    const KIND: &'static str = "expansion";
    const TITLE: &'static str = "Warm clearance";
    fn parse(&self, shared: &Shared, entries: [String; 7]) -> Result<Config, String> {
        parse(&shared.session.borrow(), entries)
    }
    fn fields(&self, c: &Config) -> [String; 7] {
        [
            c.slot.clone(),
            c.source.clone(),
            c.datum.clone(),
            c.start_k.to_string(),
            c.uncertainty_k.to_string(),
            c.rules
                .iter()
                .map(|r| match r.minimum_mm {
                    Some(n) => format!("{} {} {n}", r.label, r.obstacle),
                    None => format!("@{} {}", r.label, r.obstacle),
                })
                .collect::<Vec<_>>()
                .join("; "),
            c.support.clone().unwrap_or_default(),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, c: Config) -> Result<Job, String> {
        prepare(s, key, c)
    }
    fn inspect(
        &self,
        _: &Session,
        _: &Config,
        field: &Field<Evaluation>,
        query: &str,
    ) -> Result<String, String> {
        let mut rows = field
            .data
            .rows
            .iter()
            .filter(|v| v.contains(query))
            .collect::<Vec<_>>();
        if rows.is_empty() {
            return Err("No matching requirements. Clear the filter.".into());
        }
        rows.insert(0, &field.data.summary);
        Ok(rows
            .into_iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" | "))
    }
}

fn alternative(
    s: &Session,
    old: &Key,
    id: &str,
    role: &str,
    choice: &str,
) -> Result<(Config, Edit), String> {
    let next = Key::new("expansion", id)?;
    if s.bytes_of(&next.path()).is_some() {
        return Err("Choose an unused name to keep the previous design".into());
    }
    let mut c = old.read::<Config>(s)?;
    match role {
        "support" if c.support.as_deref() != Some(choice) => c.support = Some(choice.into()),
        "vent" | "spreader" => {
            let source = format!("{} {choice}", if role == "vent" { "vents" } else { "heat" });
            if source == c.source {
                return Err("Select a different temperature field".into());
            }
            c.source = source;
        }
        _ => return Err("Choose a different support".into()),
    }
    let mut read = Inputs::default();
    let _ = profile(s, &c, &mut read)?;
    if c.support.is_some() {
        let input = handoff::transfer(s, s.generation().0, &model::Travel::new())?;
        support(s, &c, &input, &mut read)?;
    }
    let edit = next.edit(&c)?;
    Ok((c, edit))
}

pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    let form = forms::panel(
        w,
        body,
        v,
        Warm,
        &[
            "Free expansion from the bottom or top centre of one prism. Surrounding parts stay at reference temperature. A nonuniform profile needs a bending review.",
            "Use an occurrence number or slot and mount, heat name region step, or vents name variant region step. Use last for the final sample. Assign thermal_expansion in ppm/K or 1/K.",
            "For each gap give a label, obstacle number or slot and minimum mm or @requirement-id and occurrence. Separate rows with semicolons. Inspect filters by label or result.",
            "A saved Spatial support on a fixed neighbour can translate the datum by its mean loaded-face displacement. This assumes a rigid connection without tilt.",
        ],
        [
            ("Heated occurrence", "", 195.),
            ("Temperature field", "mount", 230.),
            ("Expansion datum", "bottom", 100.),
            ("Reference K", "293.15", 95.),
            ("Temperature error K", "", 110.),
            ("Warm gap requirements", "", 270.),
            ("Supporting study", "", 125.),
        ],
        "",
    );
    caption(
        w,
        form.section,
        "Branch from the saved warm design. Choose a vent comparison (name variant region step), spreader heat network (name region step) or support study (name). Run the new design, then save a separate project revision.",
    );
    let row = look::wrap_row(w, form.section);
    let new = forms::input(w, row, "New thermal design", "", 135.);
    let choice = forms::input(w, row, "Alternate study", "", 230.);
    for role in ["vent", "spreader", "support"] {
        let v = v.clone();
        look::button(w, row, &format!("Alternate {role}"), move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let id = look::field_text(w, new);
            let response =
                Key::new("expansion", look::field_text(w, form.id).trim()).and_then(|key| {
                    alternative(
                        &shared.session.borrow(),
                        &key,
                        id.trim(),
                        role,
                        look::field_text(w, choice).trim(),
                    )
                });
            match response {
                Err(e) => v.say(w, e),
                Ok((c, edit)) => {
                    super::super::super::apply_edit(w, &v, &shared, "New thermal design", edit);
                    if Key::new("expansion", id.trim())
                        .and_then(|k| k.read::<Config>(&shared.session.borrow()))
                        .ok()
                        == Some(c)
                    {
                        w.set_field_text(form.id, id.trim());
                        if let Ok(k) = Key::new("expansion", id.trim())
                            && let Ok(saved) = k.read::<Config>(&shared.session.borrow())
                        {
                            for (node, value) in form.entries.into_iter().zip(Warm.fields(&saved)) {
                                w.set_field_text(node, &value)
                            }
                        }
                    }
                }
            }
        });
    }
    let v = v.clone();
    look::button(w, row, "Save thermal revision", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let result = Key::new("expansion", look::field_text(w, form.id).trim()).and_then(|k| {
            let s = shared.session.borrow();
            k.result::<Evaluation>(&s)?;
            let saved = k.read::<Config>(&s)?;
            let typed = parse(
                &s,
                form.entries
                    .map(|node| look::field_text(w, node).trim().to_owned()),
            )?;
            if saved != typed {
                return Err("Save and run the changed thermal design first".into());
            }
            Ok(())
        });
        match result {
            Err(e) => v.say(w, e),
            Ok(()) => super::super::super::project::save_requested(w, &v, false),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::tests::{PART, apply, project};
    use super::*;
    #[test]
    fn numbered_study_entries_pin_the_slot_when_an_occurrence_is_replaced() {
        let (mut s, _, _) = project();
        let add = |s: &mut Session, z: &str| {
            let d = |text| lince_ailuros_project::scene::parse_decimal(text).unwrap();
            let (ops, slot) =
                model::add_occurrence(s.scene(), PART, [d("0"), d("0"), d(z)], d("0")).unwrap();
            apply(s, Edit::Scene(ops));
            slot.to_string()
        };
        let mount = add(&mut s, "0");
        let cap = add(&mut s, "5.5");
        assert_eq!(occurrence_input(&s, "#1").unwrap(), mount);
        assert_eq!(occurrence_input(&s, &cap).unwrap(), cap);
        assert!(occurrence_input(&s, "0").is_err());
        assert!(occurrence_input(&s, "3").is_err());
        let input = |gap: &str| {
            ["1", "mount", "bottom", "293.15", "0", gap, ""].map(str::to_owned)
        };
        let design = parse(&s, input("limit 2 0.49")).unwrap();
        assert_eq!(design.slot, mount);
        assert_eq!(design.rules[0].obstacle, cap);
        assert!(parse(&s, input(&format!("self {mount} 0.1"))).is_err());
        let heat = network::parse(
            &s,
            ["body @2 293.15 4", "", "", "board body 1", "293.15", "1,60"]
                .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(heat.parts[0].slot.as_deref(), Some(cap.as_str()));
        assert!(member(&s, "2").is_err());
        s.undo().unwrap();
        let replacement = add(&mut s, "5.5");
        assert_ne!(cap, replacement);
        assert_eq!(occurrence_input(&s, "2").unwrap(), replacement);
        assert!(parse(&s, Warm.fields(&design)).is_err());
        assert!(network::assemble(&s, &heat, &mut Inputs::default()).is_err());
        assert_eq!(member(&s, &mount).unwrap().number, 1);
    }

    #[test]
    fn warm_clearance_in_the_solved_assembly() {
        let (mut s, _, _) = project();
        let mut place = |z: &str| {
            let d = |text| lince_ailuros_project::scene::parse_decimal(text).unwrap();
            let (ops, slot) =
                model::add_occurrence(s.scene(), PART, [d("0"), d("0"), d(z)], d("0")).unwrap();
            apply(&mut s, Edit::Scene(ops));
            slot.to_string()
        };
        let slot = place("0");
        let cap = place("5.5");
        let heat = Key::new("heat", "original").unwrap();
        let recipe = network::parse(
            &s,
            [
                "body mount 293.15 4",
                "",
                "",
                "board body 2",
                "293.15",
                "1,60",
            ]
            .map(str::to_owned),
        )
        .unwrap();
        apply(&mut s, heat.edit(&recipe).unwrap());
        network::Thermal.prepare(&s, heat, recipe).unwrap()()
            .unwrap()
            .stage(&mut s)
            .unwrap();
        let key = Key::new("expansion", "first").unwrap();
        let gaps = format!("ok {cap} 0.49; too-close {cap} 0.49999; borderline {cap} 0.49994");
        let c = parse(
            &s,
            [
                slot,
                "heat original body last".into(),
                "bottom".into(),
                "293.15".into(),
                "0".into(),
                gaps,
                String::new(),
            ],
        )
        .unwrap();
        apply(&mut s, key.edit(&c).unwrap());
        prepare(&s, key.clone(), c).unwrap()()
            .unwrap()
            .stage(&mut s)
            .unwrap();
        let result = key.result::<Evaluation>(&s).unwrap().data;
        // 5 mm at 10 ppm/K × 1.2 K closes 0.000060 mm of the gap.
        assert!(result.rows[0].contains("warm ok · pass"));
        assert!(result.rows[1].contains("warm too-close · fail"));
        assert!(result.rows[2].contains("warm borderline · uncertain"));
        assert!(alternative(&s, &key, "first", "spreader", "old").is_err());
    }
}
