//! Independent inspection of one routed revision. No tool is started
//! here. Inputs include the raw routing and per-corner timing receipts.
pub mod connectivity;
pub mod power;
pub mod switches;
use super::{
    gates::Plan,
    geometry::{self, Drawing, check},
    jobs::{Outcome, Record, Request, Step, timing::Margins},
    layout::{
        Layout,
        wiring::{self, Element, Survey},
    },
    library::Technology,
    models::{Behavior, Channel},
    process::Process,
    spef::{self, Parasitics},
    technology::Conditions,
    *,
};
use lince_mixed_signal::hdl::sv::pixels::Vector;
use power::{Activity, Budget, Heat};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Inverter {
    pub name: String,
    pub output_ff: f64,
    pub wire_ohm: f64,
    pub before_ps: f64,
    pub after_ps: f64,
}
/// One RC step for the selected inverter. Its branch sum is conservative
/// for the lumped exercise. Distributed timing comes from the STA job.
pub fn inverter(
    t: &Technology,
    d: &Drawing,
    point: &Conditions,
    load_ff: f64,
) -> Result<Inverter, String> {
    let cell = d.circuit(t)?;
    if cell.behavior != Behavior::Inverter || !(0.0..=1e7).contains(&load_ff) {
        return Err("Choose an inverter and a capacitive load in fF.".into());
    }
    let a = check::inspect(d, t)?;
    if !a.findings.is_empty() {
        return Err(a.describe());
    }
    let mut output_ff = 0.;
    let mut wire_ohm = 0.;
    for id in a.highlight(d, t, &cell.output)? {
        let element = Element::read(&d.shapes[&id], t)?;
        output_ff += element.ff;
        wire_ohm += element.ohm;
    }
    let mut drive = [0.0f64; 2];
    for m in cell.transistors.values() {
        if m.drain != cell.output && m.source != cell.output {
            continue;
        }
        let model = &t.models.devices[&m.model];
        let index = usize::from(model.channel == Channel::P);
        let ratio =
            (t.models.reference_voltage - model.threshold_v) / (point.voltage - model.threshold_v);
        let slope = (t.models.delay_per_k * (point.temperature_c - t.models.reference_c)).exp();
        drive[index] +=
            model.on_ohm_um / (f64::from(m.width_nm) * 1e-3) * ratio * slope / point.process_factor;
    }
    if !drive.iter().all(|v| v.is_finite() && *v > 0.) {
        return Err("Both polarities need a valid drive model.".into());
    }
    let drive = drive[0].max(drive[1]);
    let factor = std::f64::consts::LN_2 * 1e-3;
    Ok(Inverter {
        name: d.cell.clone(),
        output_ff,
        wire_ohm,
        before_ps: factor * drive * load_ff,
        after_ps: factor * (drive + wire_ohm) * (output_ff + load_ff),
    })
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PointReport {
    pub point: Conditions,
    pub timing: Margins,
    pub heat: Option<Heat>,
    pub inverter: Option<Inverter>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub study: String,
    pub choice: Selection,
    pub mapped_pairs: usize,
    pub nominal_slack_ps: f64,
    pub switches: BTreeMap<String, usize>,
    pub survey: Survey,
    /// DEF instance origins and external contact centres, in die nm.
    pub endpoints: BTreeMap<String, geometry::XY>,
    /// Routed signal names after contracting inserted buffers.
    pub signals: BTreeMap<String, String>,
    pub activity: Option<Activity>,
    pub corners: Vec<PointReport>,
    pub issues: Vec<String>,
    pub handoffs: Vec<String>,
}
impl Report {
    pub fn passed(&self) -> bool {
        self.issues.is_empty()
            && self.survey.findings.is_empty()
            && self.survey.omitted == 0
            && self.mapped_pairs == 65536
            && self.activity.is_some()
            && !self.corners.is_empty()
            && self
                .corners
                .iter()
                .map(|v| &v.point.corner)
                .eq(&self.choice.corners)
            && self.corners.iter().all(|v| {
                v.timing.passed()
                    && v.inverter.is_some()
                    && v.heat
                        .as_ref()
                        .is_some_and(|h| h.power_margin_mw >= 0. && h.thermal_margin_c >= 0.)
            })
    }
    pub fn summary(&self) -> String {
        let state = if self.passed() {
            "study checks met"
        } else {
            "findings open"
        };
        let mut rows = vec![format!(
            "{} · {state} · {} mapped input pairs · nominal setup {:.3} ps\n{} transformed shapes · {} contacts · {} connected groups · {} geometric findings\nSwitch comparisons {:?}",
            self.study,
            self.mapped_pairs,
            self.nominal_slack_ps,
            self.survey.pieces.len(),
            self.survey.contacts,
            self.survey.islands,
            self.survey.findings.len() + self.survey.omitted,
            self.switches
        )];
        if !self.survey.exercise_masters.is_empty() {
            rows.push(format!(
                "Exercise masters {:?} cannot support independent manufacture.",
                self.survey.exercise_masters
            ))
        }
        if let Some(a) = &self.activity {
            rows.push(format!("{} pairs · effective switched capacitance {:.4} fF before routing · {:.4} fF after extraction",a.pairs,a.capacitive_ff,a.with_wires_ff))
        }
        for row in &self.corners {
            let p = &row.point;
            rows.push(format!(
                "{} · process {} · {} V · {} °C\n{}",
                p.corner,
                p.process_factor,
                p.voltage,
                p.temperature_c,
                row.timing.describe()
            ));
            if let Some(h) = &row.heat {
                rows.push(format!("Switching {:.6} → {:.6} mW · leakage {:.6} mW · with reserve {:.6} mW · margin {:.6} mW · junction {:.3} °C · margin {:.3} °C in {} iterations",
                  h.before_mw,h.dynamic_mw,h.leakage_mw,h.reserved_mw,h.power_margin_mw,h.junction_c,h.thermal_margin_c,h.iterations))
            }
            if let Some(inv) = &row.inverter {
                rows.push(format!(
                    "{} · output wiring {:.5} Ω · {:.5} fF · lumped delay {:.3} → {:.3} ps",
                    inv.name, inv.wire_ohm, inv.output_ff, inv.before_ps, inv.after_ps
                ))
            }
        }
        rows.extend(self.issues.iter().take(32).cloned());
        for (i, f) in self.survey.findings.iter().take(32).enumerate() {
            rows.push(format!(
                "{} · {:?} · {} · {:?} nm · {} · {}",
                i + 1,
                f.kind,
                f.object,
                f.at,
                f.related.as_deref().unwrap_or(""),
                f.detail
            ))
        }
        rows.extend(self.handoffs.iter().cloned());
        rows.join("\n")
    }
    pub fn inspect(&self, s: &Session, q: &str) -> Result<String, String> {
        let pieces = self.survey.area(q)?;
        let mut rows = vec![
            "Local sheet estimates · length along the longer edge, area plus edge capacitance"
                .into(),
        ];
        let mut nets = BTreeSet::new();
        for p in pieces.iter().take(64) {
            rows.push(format!(
                "{} · {} · {}",
                p.id,
                p.expected,
                p.element.describe()
            ));
            nets.insert(p.expected.as_str());
        }
        let file = product(&self.study, "extraction", "parasitics.spef")?;
        let extracted = spef::parse(
            std::str::from_utf8(s.bytes_of(&file).ok_or("No SPEF available.")?)
                .map_err(|e| e.to_string())?,
        )?;
        for net in nets.into_iter().take(12) {
            if let Some(rc) = extracted.get(net) {
                rows.push(format!("Extracted network {net}\n{}", rc.describe()))
            }
        }
        Ok(rows.join("\n"))
    }
}
pub struct Frozen {
    pub inputs: Versions,
    study: String,
    choice: Selection,
    plan: Plan,
    tech: Technology,
    masters: BTreeMap<String, Drawing>,
    tile: Vec<Vector>,
    budget: Budget,
    def: String,
    netlist: String,
    parasitics: String,
    route: Record,
    timing: Vec<Record>,
}
impl Frozen {
    pub fn read(
        s: &Session,
        study: &str,
        c: &Selection,
        plan: Plan,
        versions: Versions,
        tile: Vec<Vector>,
        budget: Budget,
    ) -> Result<Self, String> {
        budget.check()?;
        if budget.output_load_ff != plan.clock.output_load_ff {
            return Err(format!(
                "Use the mapped output load of {} fF for the power comparison, or update the SDC and repeat routing and timing.",
                plan.clock.output_load_ff
            ));
        }
        let p = Process::read(s, &c.process)?;
        let tech = Technology::read(s, &p, c)?;
        let masters = geometry::masters(s, &p, c)?;
        let reviewed =
            |step| Request::prepare(s, study, c, &plan, versions.clone(), step)?.review(s);
        let route = reviewed(Step::Route)?;
        let mut inputs = versions.clone();
        route.carry(s, &mut inputs)?;
        let mut timing = vec![];
        for key in &c.corners {
            let r = reviewed(Step::Timing(key.clone()))?;
            r.carry(s, &mut inputs)?;
            timing.push(r)
        }
        let read = |stage, file| -> Result<String, String> {
            let p = product(study, stage, file)?;
            std::str::from_utf8(s.bytes_of(&p).ok_or_else(|| format!("Missing {p}."))?)
                .map(str::to_owned)
                .map_err(|e| e.to_string())
        };
        Ok(Self {
            inputs,
            study: study.into(),
            choice: c.clone(),
            plan,
            tech,
            masters,
            tile,
            budget,
            def: read("layout", "route.def")?,
            netlist: read("layout", "layout.v")?,
            parasitics: read("extraction", "parasitics.spef")?,
            route,
            timing,
        })
    }
    pub fn layout(&self) -> Result<Layout, String> {
        Layout::read(&self.def, &self.tech, &self.plan)
    }
    pub fn installed(
        &self,
        s: &Session,
        inputs: &mut Versions,
        bonds: &str,
        module: &str,
        run: &str,
    ) -> Result<package::Computer, String> {
        package::Computer::read(s, inputs, bonds, module, run, &self.layout()?, &self.tech)
    }
    pub fn assemble(
        &self,
        machine: package::Computer,
        report: &Report,
    ) -> Result<(package::Assessment, stream::Artwork), String> {
        let artwork = stream::Artwork::from_design(
            &self.layout()?,
            &self.tech,
            &self.masters,
            &report.survey,
        )?;
        let assessment =
            machine.assess(report, &self.tech, self.plan.clock.period_ns, self.budget)?;
        Ok((assessment, artwork))
    }
    pub fn compare(&self) -> Result<Report, String> {
        let t = &self.tech;
        let l = Layout::read(&self.def, t, &self.plan)?;
        let spef = spef::parse(&self.parasitics)?;
        let mut issues = spef::compare(&l, &spef);
        let mut survey = wiring::survey(&l, t, &self.masters)?;
        survey.exercise_masters.extend(
            self.masters
                .values()
                .filter(|d| d.exercise_only)
                .map(|d| d.cell.clone()),
        );
        if !self.route.outcome.passed() {
            issues.push(self.route.outcome.describe())
        }
        let mut switches = BTreeMap::new();
        for (cell, model) in &t.models.circuits {
            match switches::compare(model, t) {
                Ok(cases) => {
                    switches.insert(cell.clone(), cases);
                }
                Err(e) => issues.push(format!("Device function {cell} · {e}")),
            }
        }
        if let Err(e) = connectivity::netlist(&self.netlist, &l, t) {
            issues.push(e)
        }
        let endpoints = l
            .components
            .iter()
            .map(|(id, c)| (id.clone(), c.origin))
            .chain(
                l.pins
                    .iter()
                    .filter_map(|(id, p)| Some((id.clone(), p.contacts.first()?.rect.centre()))),
            )
            .collect();
        let mut signals = BTreeMap::new();
        let activity = match connectivity::correspondence(&l, &self.plan, t).and_then(|logic| {
            signals = logic;
            power::activity(&l, &self.plan, t, &spef, &self.tile, &signals, self.budget)
        }) {
            Ok(result) => Some(result),
            Err(e) => {
                issues.push(e);
                None
            }
        };
        let mapped_pairs = self.plan.equivalence()?;
        let inv = self.masters.values().find(|d| {
            t.models
                .circuits
                .get(&d.cell)
                .is_some_and(|x| x.behavior == Behavior::Inverter)
        });
        let mut corners = vec![];
        let mut handoffs=vec![
            format!("{} · registered map → DEF {} DBU/µm · explicit single-cut vias and orthogonal wires · no diagonal or multi-cut expansion",self.route.producer,l.dbu),
            format!("One routed layout and extracted network at {} · {} · clock {} ns · uncertainty {} ns · all IO delays constrained · no timing exceptions",
                self.route.operating.corner,self.route.operating.extraction,self.plan.clock.period_ns,self.plan.clock.uncertainty_ns),
            "Switch model uses settled complementary phases. Dynamic power repeats the measured tile at one pair per clock including IO loads. Glitch power is outside this model.".into(),
            format!("Ambient {} °C · {:.4} K/W · leakage evaluated at the hotter of junction and library point · {}% power reserve · output {} fF · inverter uses a lumped RC step",
                self.budget.ambient_c,self.budget.k_per_w,self.budget.reserve_percent,self.budget.output_load_ff),
        ];
        let hot = t
            .operating
            .iter()
            .map(|c| c.temperature_c)
            .fold(f64::NEG_INFINITY, f64::max);
        let cold = t
            .operating
            .iter()
            .map(|c| c.temperature_c)
            .fold(f64::INFINITY, f64::min);
        for record in self.timing.iter().cloned() {
            let point = record.operating;
            let Outcome::Timed(timing) = record.outcome else {
                return Err("Wrong corner record.".into());
            };
            handoffs.push(format!(
                "{} · {} · SHA-256 {}",
                point.corner, record.producer, record.program_sha256
            ));
            if !timing.passed() {
                issues.push(format!("{} · timing violation", point.corner))
            }
            let heat=activity.as_ref().and_then(|a|match a.solve(&t.models,&point,self.plan.clock.period_ns,self.budget,t.kit.temperature_c[1]){
                Ok(h)=>{
                    if h.power_margin_mw<0. || h.thermal_margin_c<0.{issues.push(format!("{} · power or junction limit exceeded",point.corner))}
                    if h.junction_c>hot || self.budget.ambient_c<cold || self.budget.ambient_c<t.kit.temperature_c[0]{
                        issues.push(format!("{} · the selected temperatures do not bracket ambient and junction",point.corner))
                    }
                    Some(h)
                }
                Err(e)=>{issues.push(e);None}
            });
            let inverter = match inv
                .ok_or_else(|| {
                    "Include an inverter master for the extraction comparison.".to_owned()
                })
                .and_then(|d| inverter(t, d, &point, self.budget.output_load_ff))
            {
                Ok(v) => Some(v),
                Err(e) => {
                    issues.push(e);
                    None
                }
            };
            corners.push(PointReport {
                point,
                timing,
                heat,
                inverter,
            })
        }
        Ok(Report {
            study: self.study.clone(),
            choice: self.choice.clone(),
            nominal_slack_ps: self.plan.slack_ps,
            mapped_pairs,
            switches,
            survey,
            endpoints,
            signals,
            activity,
            corners,
            issues,
            handoffs,
        })
    }
}
