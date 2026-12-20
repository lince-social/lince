//! Compare a selected Heat network history to one capacity with the same
//! initial storage and power. Only the spatial replay can answer a request
//! for location or a full temperature field.
use super::*;
use lince_network_solver::thermal_model;

struct Detail;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Choice {
    heat: String,
    observation: String,
    biot_bound: f64,
    // Absolute bounds on the state map, displayed temperature and storage.
    limits: [f64; 3],
    at: usize,
    hot: Option<usize>,
}
impl Choice {
    fn check(&self) -> Result<(), String> {
        if !matches!(self.observation.as_str(), "mean" | "top" | "bottom") {
            return Err(
                "Choose mean, top or bottom. For the hottest location request spatial replay."
                    .into(),
            );
        }
        if !self.limits.iter().all(|&x| x.is_finite() && x >= 0.) {
            return Err("Declare nonnegative absolute errors in K, K and J.".into());
        }
        if !(0.0..0.1).contains(&self.biot_bound) {
            return Err(
                "The declared Biot upper bound must be nonnegative and strictly below 0.1.".into(),
            );
        }
        if self.hot.is_some_and(|t| t <= self.at) {
            return Err("Request the hot spot at a later sample than the projection.".into());
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    step: usize,
    ns: u64,
    spatial_k: f64,
    stored_j: f64,
    lumped_k: f64,
    lumped_j: f64,
    deviation: f64,
}
impl Row {
    fn errors(&self) -> [f64; 3] {
        [
            self.deviation,
            (self.spatial_k - self.lumped_k).abs(),
            (self.stored_j - self.lumped_j).abs(),
        ]
    }
    fn text(&self) -> String {
        format!(
            "Step {} · {} ns\nSpatial {:.8} K · {:.7} J stored\nOne capacity {:.8} K · {:.7} J stored\nAbsolute errors {:?} · deviation K, output K, storage J",
            self.step,
            self.ns,
            self.spatial_k,
            self.stored_j,
            self.lumped_k,
            self.lumped_j,
            self.errors()
        )
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Comparison {
    summary: String,
    admitted: bool,
    samples: Vec<Row>,
    // Independent replay from the source, never a reconstructed profile.
    replay: Option<Trace>,
    thickness_mm: f64,
    region: String,
}
impl Comparison {
    fn hot(&self, i: usize, start: Option<usize>) -> Result<String, String> {
        let replay = self.replay.as_ref().ok_or(
            "Request spatial replay in the study and run again. A scalar cannot locate a peak.",
        )?;
        if !start.is_some_and(|first| i >= first) {
            return Err("Choose a sample at or after the spatial return.".into());
        }
        let f = replay
            .frames
            .get(i)
            .ok_or("Choose a recorded spatial step.")?;
        let nodes = f
            .temperatures_k
            .get(&self.region)
            .ok_or("Missing spatial region.")?;
        let (index, k) = nodes
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .ok_or("Missing mesh points.")?;
        if nodes.len() < 3 {
            return Err("Missing slab mesh.".into());
        }
        Ok(format!(
            "Spatial replay from step 0 · step {i} · {} s · {}\nPeak {k:.8} K at node {index}, {:.7} mm from the bottom · sampled through thickness\nProfile in K · {:.7?}",
            f.seconds,
            self.region,
            self.thickness_mm * index as f64 / (nodes.len() - 1) as f64,
            nodes
        ))
    }
}

fn compare(c: &Choice, n: &Network, trace: &Trace) -> Result<Comparison, String> {
    c.check()?;
    let [body] = n.regions.as_slice() else {
        return Err(
            "Select a single slab. A second thermal region needs a coupled replacement.".into(),
        );
    };
    if !n.contacts.is_empty() || n.surfaces.iter().any(|f| f.emissivity != 0.) {
        return Err(
            "This projection requires no contacts or radiation. Keep the spatial network.".into(),
        );
    }
    let mut slab = body.slab;
    slab.film = match n.surfaces.as_slice() {
        [] => 0.,
        [a, b] if a.film_w_m2k == b.film_w_m2k && a.face != b.face => a.film_w_m2k,
        _ => return Err(
            "Use equal end films or an insulated slab. Retain spatial detail for unequal losses."
                .into(),
        ),
    };
    let biot = slab.biot();
    if biot > c.biot_bound {
        return Err(format!(
            "Actual Biot {biot:.7} exceeds the declared bound {}.",
            c.biot_bound
        ));
    }
    let cap = slab.capacity();
    let conductance = 2. * slab.film * slab.area;
    let last = trace
        .frames
        .len()
        .checked_sub(1)
        .ok_or("No thermal samples.")?;
    let until = c.hot.unwrap_or(last);
    if until > last || until <= c.at {
        return Err(format!("Choose a nonempty interval between 0 and {last}."));
    }
    let mut state: Option<(u64, thermal_model::Projection)> = None;
    let mut samples = Vec::new();
    let mut first = None;
    let mut worst = [0f64; 3];
    for step in c.at..=until {
        let f = &trace.frames[step];
        let clock = f.seconds * 1e9;
        if !(0.0..u64::MAX as f64).contains(&clock) || (clock - clock.round()).abs() > 0.001 {
            return Err("Use whole nanosecond sample times within the experiment clock.".into());
        }
        let ns = clock.round() as u64;
        let nodes = f
            .temperatures_k
            .get(&body.name)
            .ok_or("Missing spatial temperature.")?;
        let measured = thermal_model::project(nodes, cap, c.biot_bound, f64::MAX)?;
        let lumped = if let Some((previous, old)) = state {
            old.held(previous, ns, conductance, n.ambient_k, trace.applied_w)?
        } else {
            thermal_model::project(nodes, cap, c.biot_bound, c.limits[0])?
        };
        state = Some((ns, lumped));
        let spatial_k = match c.observation.as_str() {
            "top" => nodes[nodes.len() - 1],
            "bottom" => nodes[0],
            _ => measured.kelvin,
        };
        let sample = Row {
            step,
            ns,
            spatial_k,
            stored_j: *f
                .stored_j
                .get(&body.name)
                .ok_or("Missing spatial energy.")?,
            lumped_k: lumped.kelvin,
            lumped_j: cap * (lumped.kelvin - body.start_k),
            deviation: measured.max_error_k,
        };
        for (i, error) in sample.errors().into_iter().enumerate() {
            worst[i] = worst[i].max(error);
            if error > c.limits[i] && first.is_none() {
                first = Some(format!(
                    "Refused at step {step} · {} {error:.8} exceeds {:.8}",
                    ["gradient error K", "temperature error K", "heat error J"][i],
                    c.limits[i]
                ))
            }
        }
        samples.push(sample);
    }
    let admitted = first.is_none();
    let decision =
        first.unwrap_or_else(|| "Within the declared bounds at every sampled time".into());
    let summary = format!(
        "{decision}\n{} · {} · steps {} to {until} · {} J/K · {} W · Biot {:.7}, declared upper bound {}\nMaximum local deviation, {} error and stored heat error · {:.8?} against {:?} (K, K, J)\n{}",
        c.heat,
        body.name,
        c.at,
        cap,
        trace.applied_w,
        biot,
        c.biot_bound,
        c.observation,
        worst,
        c.limits,
        samples.last().ok_or("Missing comparison.")?.text()
    );
    Ok(Comparison {
        admitted,
        samples,
        summary,
        replay: None,
        region: body.name.clone(),
        thickness_mm: slab.length * 1000.,
    })
}

fn study(model: Model, source: Config, c: &Choice) -> Result<Comparison, String> {
    if source.run.is_none() {
        return Err(
            "Choose a transient Heat network with an initial state and a time interval.".into(),
        );
    }
    let trace = model.solve(&source)?;
    let mut result = compare(c, &model.network, &trace)?;
    if let Some(start) = c.hot {
        // The scalar has no admitted inverse map. Restart the spatial owner
        // with the original sources, geometry, mesh and material checks.
        result.replay = Some(model.solve(&source)?);
        let peak = result.hot(start, c.hot)?;
        result
            .summary
            .push_str(&format!("\nReturned to spatial detail by replay.\n{peak}"));
    }
    Ok(result)
}

impl Study<6> for Detail {
    type Config = Choice;
    type Output = Comparison;
    const KIND: &'static str = "thermal-detail";
    const TITLE: &'static str = "Thermal detail";
    const BUDGET_MS: u64 = 10000;
    fn parse(
        &self,
        _: &Shared,
        [heat, observation, bi, limits, at, hot]: [String; 6],
    ) -> Result<Choice, String> {
        let index = |s: &str| {
            s.parse::<usize>()
                .map_err(|_| "Enter whole thermal step numbers.")
        };
        let c = Choice {
            heat,
            observation,
            biot_bound: forms::number(&bi)?,
            limits: forms::vector(&limits)?,
            at: index(&at)?,
            hot: (!hot.is_empty()).then(|| index(&hot)).transpose()?,
        };
        c.check()?;
        Ok(c)
    }
    fn fields(&self, c: &Choice) -> [String; 6] {
        [
            c.heat.clone(),
            c.observation.clone(),
            c.biot_bound.to_string(),
            forms::list(c.limits),
            c.at.to_string(),
            c.hot.map(|v| v.to_string()).unwrap_or_default(),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, c: Choice) -> Result<Job, String> {
        c.check()?;
        let heat = Key::new(Thermal::KIND, &c.heat)?;
        let mut read = key.inputs(s, [heat.path()])?;
        let source = heat.read::<Config>(s)?;
        let model = assemble(s, &source, &mut read)?;
        Ok(Box::new(move || {
            let data = study(model, source, &c)?;
            key.produce(read, "thermal-detail/1", data, vec![])
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        c: &Choice,
        f: &Field<Comparison>,
        query: &str,
    ) -> Result<String, String> {
        let t = &f.data;
        if query == "summary" || query.is_empty() {
            return Ok(t.summary.clone());
        }
        let step = query
            .trim_start_matches("hot ")
            .parse()
            .map_err(|_| "Inspect summary, a step or hot followed by a step.")?;
        if query.starts_with("hot ") {
            return t.hot(step, c.hot);
        }
        Ok(t.samples
            .iter()
            .find(|p| p.step == step)
            .ok_or("Choose a step in the comparison interval.")?
            .text())
    }
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    forms::panel(
        w,
        body,
        v,
        Detail,
        &[
            "Compare the same transient Heat network with one capacity. Use one insulated slab or two equal films without radiation. Choose mean, top or bottom. Storage uses the original initial K.",
            "Set absolute bounds for local deviation, the selected temperature and total stored heat. Set a hot spot step to return by spatial replay. Inspect summary, a step or hot followed by a step.",
        ],
        [
            ("Heat network to compare", "first", 120.),
            ("Temperature output", "mean", 105.),
            ("Biot upper bound", "0.05", 100.),
            ("Error K, K, J", "0.1,0.001,0.1", 165.),
            ("Project at step", "0", 85.),
            ("Hot spot at step", "", 95.),
        ],
        "summary",
    );
}
#[cfg(test)]
mod tests {
    use super::super::super::tests::{apply, project};
    use super::*;
    #[test]
    fn thermal_detail() {
        let (mut s, _, _) = project();
        let heat = Key::new("heat", "bar").unwrap();
        let network = super::super::parse(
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
        apply(&mut s, heat.edit(&network).unwrap());
        let mut c = Choice {
            heat: heat.id.clone(),
            observation: "mean".into(),
            biot_bound: 0.05,
            limits: [0.1, 0.001, 0.1],
            at: 5,
            hot: Some(60),
        };
        let key = Key::new(Detail::KIND, "compare").unwrap();
        apply(&mut s, key.edit(&c).unwrap());
        Detail.prepare(&s, key.clone(), c.clone()).unwrap()()
            .unwrap()
            .stage(&mut s)
            .unwrap();
        let result = key.result::<Comparison>(&s).unwrap().data;
        assert!(result.admitted);
        let f = result.samples.last().unwrap();
        assert!((f.lumped_j - 120.).abs() <= 0.1 && (f.stored_j - 120.).abs() <= 0.1);
        assert!((f.lumped_k - 294.35).abs() <= 0.001 && (f.spatial_k - 294.35).abs() <= 0.001);
        assert!(result.hot(60, c.hot).unwrap().contains("Spatial replay"));
        assert!(result.hot(59, c.hot).is_err());
        let m = assemble(&s, &network, &mut Inputs::default()).unwrap();
        let mut trace = m.solve(&network).unwrap();
        trace.frames[60]
            .temperatures_k
            .insert("body".into(), vec![293.35, 293.85, 294.35, 294.85, 295.35]);
        let failed = compare(&c, &m.network, &trace).unwrap();
        assert!(!failed.admitted && failed.summary.contains("gradient"));
        assert!((failed.samples.last().unwrap().deviation - 1.).abs() < 1e-8);
        c.at = 60;
        c.hot = None;
        assert!(compare(&c, &m.network, &trace).is_err());
        c.at = 0;
        c.biot_bound = 0.1;
        assert!(c.check().is_err());
    }
}
