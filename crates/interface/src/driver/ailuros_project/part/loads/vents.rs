//! Compare three flow paths against the same saved heat inputs.
use super::super::super::studies::{
    Field, Key,
    forms::{self, Study},
    jobs::Job,
};
use super::*;
use lince_laboratory::laminar_channel::vents::{self as channel, Air, Duct, Fan, Flow};
use lince_world::connected_heat::{Network, Surface, Trace};
use network::rows;

struct Ventilation;
pub(super) const SOLVER: &str = "Ailuros parallel vents/1";
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Cooling {
    intake: String,
    face: String,
    effectiveness: f64,
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub heat: String,
    air: Air,
    baseline: Vec<Duct>,
    blocked: String,
    module: String,
    replacement: Vec<Duct>,
    cooling: Vec<Cooling>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Scenario {
    pub flow: Flow,
    pub trace: Option<Trace>,
    pub unresolved: Option<String>,
}
pub(super) type Scenarios = BTreeMap<String, Scenario>;

fn duct(row: &[&str]) -> Result<Duct, String> {
    let [id, module, from, to, length, width, gap, open, fan @ ..] = row else {
        return Err("Give passage, module, from, to, length, width, gap and open %".into());
    };
    let fan = match fan {
        [] => None,
        [head, capacity] => Some(Fan {
            head_pa: forms::positive(head)?,
            free_m3_s: forms::positive(capacity)? * 1e-3,
        }),
        _ => return Err("Fan takes shutoff Pa and free L/s".into()),
    };
    Ok(Duct {
        id: (*id).into(),
        module: (*module).into(),
        from: (*from).into(),
        to: (*to).into(),
        length_m: forms::positive(length)? * 1e-3,
        width_m: forms::positive(width)? * 1e-3,
        gap_m: forms::positive(gap)? * 1e-3,
        open: forms::number(open)? / 100.,
        fan,
    })
}
fn ducts(rows: &[Duct]) -> String {
    rows.iter()
        .map(|d| {
            let fan = d
                .fan
                .as_ref()
                .map(|f| format!(" {} {}", f.head_pa, f.free_m3_s / 1e-3))
                .unwrap_or_default();
            format!(
                "{} {} {} {} {} {} {} {}{fan}",
                d.id,
                d.module,
                d.from,
                d.to,
                d.length_m / 1e-3,
                d.width_m / 1e-3,
                d.gap_m / 1e-3,
                d.open * 100.
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn scenarios(c: &Config) -> Result<[(&'static str, Vec<Duct>); 3], String> {
    let mut blocked = c.baseline.clone();
    let d = blocked
        .iter_mut()
        .find(|d| d.id == c.blocked && d.open > 0.)
        .ok_or("Block one open passage by name")?;
    d.open = 0.;
    let mut changed = c.baseline.clone();
    changed.retain(|p| p.module != c.module);
    if changed.len() == c.baseline.len() || c.replacement.is_empty() {
        return Err("Choose an existing module and give its replacement passages".into());
    }
    let removed = c
        .baseline
        .iter()
        .filter(|p| p.module == c.module)
        .collect::<Vec<_>>();
    if removed
        .iter()
        .map(|d| {
            (
                &d.from, &d.to, d.length_m, d.width_m, d.gap_m, d.open, &d.fan,
            )
        })
        .eq(c.replacement.iter().map(|d| {
            (
                &d.from, &d.to, d.length_m, d.width_m, d.gap_m, d.open, &d.fan,
            )
        }))
    {
        return Err("The replacement leaves the flow path unchanged".into());
    }
    changed.extend(c.replacement.clone());
    Ok([
        ("original", c.baseline.clone()),
        ("blocked", blocked),
        ("replacement", changed),
    ])
}

fn cool(c: &Config, n: &mut Network, flow: &Flow) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    if c.cooling.is_empty() {
        return Err("Connect at least one fresh-air intake to an exposed face".into());
    }
    for effect in &c.cooling {
        if !seen.insert(&effect.intake)
            || !(0.0..=1.).contains(&effect.effectiveness)
            || effect.effectiveness == 0.
        {
            return Err("Give one cooling face per intake with effectiveness in (0,1]".into());
        }
        let Some((id, end)) = effect.face.split_once('.') else {
            return Err("Give a region.top or region.bottom face".into());
        };
        if !matches!(end, "top" | "bottom") {
            return Err("Choose a top or bottom face".into());
        }
        let area = n
            .regions
            .iter()
            .find(|r| r.name == id)
            .ok_or("Unknown cooled region")?
            .slab
            .area
            - n.contacts
                .iter()
                .filter(|a| a.a == effect.face || a.b == effect.face)
                .map(|a| a.area_m2)
                .sum::<f64>();
        if area <= 0. {
            return Err(format!("No exposed area on {}", effect.face));
        }
        let branch = flow
            .branches
            .get(&effect.intake)
            .ok_or_else(|| format!("Map the fresh intake {} in every module", effect.intake))?;
        // Single-pass exchanger. The stated effectiveness bounds cooling by
        // the sensible heat capacity rate of the fresh air.
        let h = effect.effectiveness
            * c.air.density_kg_m3
            * c.air.specific_heat_j_kg_k
            * branch.fresh_m3_s
            / area;
        if let Some(surface) = n.surfaces.iter_mut().find(|f| f.face == effect.face) {
            surface.film_w_m2k += h
        } else {
            n.surfaces.push(Surface {
                face: effect.face.clone(),
                film_w_m2k: h,
                emissivity: 0.,
            })
        }
    }
    Ok(())
}

fn parse(
    s: &Session,
    [heat, air, paths, blocked, module, replacement, cooling]: [String; 7],
) -> Result<Config, String> {
    let [viscosity_pa_s, density_kg_m3, specific_heat_j_kg_k] = forms::vector(&air)?;
    let c = Config {
        heat,
        air: Air {
            viscosity_pa_s,
            density_kg_m3,
            specific_heat_j_kg_k,
        },
        baseline: rows(&paths, duct)?,
        blocked,
        module,
        replacement: rows(&replacement, duct)?,
        cooling: rows(&cooling, |row| {
            let [intake, face, eff] = row else {
                return Err("Give intake, face and effectiveness".into());
            };
            Ok(Cooling {
                intake: (*intake).into(),
                face: (*face).into(),
                effectiveness: forms::number(eff)?,
            })
        })?,
    };
    let recipe = Key::new("heat", &c.heat)?.read::<network::Config>(s)?;
    let model = network::assemble(s, &recipe, &mut Inputs::default())?;
    for (name, ducts) in scenarios(&c)? {
        let f = channel::solve(&c.air, &ducts).map_err(|e| format!("{name} · {e}"))?;
        for cooling in &c.cooling {
            if !ducts
                .iter()
                .any(|d| d.id == cooling.intake && (d.from == "ambient" || d.to == "ambient"))
            {
                return Err(format!(
                    "{} must connect to ambient in {name}",
                    cooling.intake
                ));
            }
            if name == "original" && f.branches[&cooling.intake].fresh_m3_s <= 0. {
                return Err(format!("{} is not drawing fresh air", cooling.intake));
            }
        }
        cool(&c, &mut model.network.clone(), &f)?;
    }
    Ok(c)
}

fn freeze(s: &Session, key: Key, c: Config) -> Result<Job, String> {
    let heat = Key::new("heat", &c.heat)?;
    let recipe = heat.read::<network::Config>(s)?;
    let mut inputs = key.inputs(s, [heat.path()])?;
    let mut model = network::assemble(s, &recipe, &mut inputs)?;
    Ok(Box::new(move || {
        let mut results = Scenarios::new();
        let initial = model.network.clone();
        for (id, paths) in scenarios(&c)? {
            model.network = initial.clone();
            let flow = channel::solve(&c.air, &paths)?;
            cool(&c, &mut model.network, &flow)?;
            let (trace, unresolved) = match model.solve(&recipe) {
                Ok(t) => (Some(t), None),
                Err(e) => (None, Some(e)),
            };
            results.insert(
                id.into(),
                Scenario {
                    flow,
                    trace,
                    unresolved,
                },
            );
        }
        key.produce(inputs, SOLVER, results, vec![])
    }))
}
impl Study<7> for Ventilation {
    type Config = Config;
    type Output = Scenarios;
    const KIND: &'static str = "vents";
    const TITLE: &'static str = "Vent comparison";
    const BUDGET_MS: u64 = 7000;
    fn parse(&self, shared: &Shared, v: [String; 7]) -> Result<Config, String> {
        parse(&shared.session.borrow(), v)
    }
    fn prepare(&self, s: &Session, key: Key, c: Config) -> Result<Job, String> {
        freeze(s, key, c)
    }
    fn fields(&self, c: &Config) -> [String; 7] {
        [
            c.heat.clone(),
            forms::list([
                c.air.viscosity_pa_s,
                c.air.density_kg_m3,
                c.air.specific_heat_j_kg_k,
            ]),
            ducts(&c.baseline),
            c.blocked.clone(),
            c.module.clone(),
            ducts(&c.replacement),
            c.cooling
                .iter()
                .map(|x| format!("{} {} {}", x.intake, x.face, x.effectiveness))
                .collect::<Vec<_>>()
                .join("; "),
        ]
    }
    fn inspect(
        &self,
        _: &Session,
        c: &Config,
        f: &Field<Scenarios>,
        query: &str,
    ) -> Result<String, String> {
        let mut lines = vec![format!(
            "Heat network {} · assumed single-pass exchanger",
            c.heat
        )];
        for (id, case) in &f.data {
            let flow = &case.flow;
            let branch = flow
                .branches
                .iter()
                .map(|(name, b)| {
                    format!(
                        "{name} {:.6} L/s · Re {:.2} · fan {:.5} W hydraulic",
                        b.flow_m3_s * 1000.,
                        b.reynolds,
                        b.fan_w
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            let thermal = match &case.trace {
                Some(t) => network::report(t, query)?,
                None => format!(
                    "Unresolved · {}",
                    case.unresolved.as_deref().unwrap_or("no field")
                ),
            };
            lines.push(format!(
                "{id} · fresh {:.6} L/s · pressure {:.5?} Pa · {branch} · {thermal}",
                flow.throughput_m3_s * 1e3,
                flow.pressure_pa
            ));
        }
        Ok(lines.join(" | "))
    }
}

pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    forms::panel(
        w,
        body,
        v,
        Ventilation,
        &[
            "Start with a saved Heat network. Air data are viscosity Pa s, density kg/m³ and specific heat J/(kg K). Edit the assumptions for your fluid.",
            "Passage rows take name, module, from, to, length mm, width mm, gap mm, open %, optional fan shutoff Pa and free L/s. Separate rows with semicolons.",
            "Use ambient for the outside. Example · intake base ambient box 100 100 2 100 1 1; grille pod box ambient 100 100 2 100",
            "Name one passage to block. Separately replace all passages of one module. Each intake row takes passage, exposed face and effectiveness from 0 to 1. The same intake name must exist in all variants.",
        ],
        [
            ("Vent heat study", "first", 120.),
            ("Fluid assumptions", "0.000018,1.2,1005", 180.),
            ("Vent passages", "", 315.),
            ("Block passage", "", 125.),
            ("Replace module", "", 125.),
            ("Replacement passages", "", 270.),
            ("Intake cooling", "", 210.),
        ],
        "last",
    );
}

#[cfg(test)]
mod tests {
    use super::super::tests::{apply, project};
    use super::*;
    #[test]
    fn blocked_vent_reuses_the_load() {
        let (mut s, _, _) = project();
        let c = network::parse(
            &s,
            [
                "a mount 293.15 4",
                "",
                "a.top 10 0",
                "board a 1",
                "293.15",
                "1,30",
            ]
            .map(str::to_owned),
        )
        .unwrap();
        apply(
            &mut s,
            Key::new("heat", "original").unwrap().edit(&c).unwrap(),
        );
        let config = parse(
            &s,
            [
                "original",
                "0.00002,1.2,1000",
                "fan base ambient box 100 100 2 100 1 1; exhaust pod box ambient 100 100 2 100",
                "exhaust",
                "pod",
                "new spare box ambient 100 100 1 100",
                "fan a.top 0.8",
            ]
            .map(str::to_owned),
        )
        .unwrap();
        let key = Key::new("vents", "change").unwrap();
        apply(&mut s, key.edit(&config).unwrap());
        freeze(&s, key.clone(), config).unwrap()()
            .unwrap()
            .stage(&mut s)
            .unwrap();
        let f = key.result::<Scenarios>(&s).unwrap();
        let temp = |id: &str| {
            let t = f.data[id].trace.as_ref().unwrap();
            assert!((t.applied_w - 1.).abs() < 1e-9);
            Slab::mean(&t.frames[30].temperatures_k["a"])
        };
        assert!(temp("blocked") > temp("replacement") && temp("replacement") > temp("original"));
    }
}
