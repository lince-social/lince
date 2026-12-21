//! Named thermal regions with explicit face couplings and inspectable powers.
mod detail;
pub(crate) mod winding;
use super::super::super::studies::{
    self, Field, Key,
    forms::{self, Study},
    jobs::Job,
};
use super::*;
use lince_world::connected_heat::{Contact, Heat, Network, Surface, Trace};
pub(in crate::driver::ailuros_project) const SOLVER: &str = "Ailuros connected slabs/1";
pub(super) struct Thermal;

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Part {
    pub name: String,
    pub path: String,
    pub slot: Option<String>,
    pub faces: [String; 2],
    pub start: f64,
    pub cells: usize,
}
#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct Source {
    owner: String,
    target: String,
    manual: Option<f64>,
    loss: Option<Pick>,
}
#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub parts: Vec<Part>,
    contacts: Vec<Contact>,
    surfaces: Vec<Surface>,
    sources: Vec<Source>,
    ambient: f64,
    run: Option<(f64, usize)>,
}

pub(super) fn rows<T>(text: &str, read: impl Fn(&[&str]) -> Result<T, String>) -> Result<Vec<T>, String> {
    text.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|line| {
            read(&line.split_whitespace().collect::<Vec<_>>()).map_err(|e| format!("{line} · {e}"))
        })
        .collect()
}
pub(super) fn parse(
    s: &Session,
    [parts, contacts, surfaces, sources, ambient, run]: [String; 6],
) -> Result<Config, String> {
    let parts = rows(&parts, |row| {
        let [name, path, start, cells] = row else {
            return Err("Give region, part or @slot, initial K, cells".into());
        };
        studies::name(name)?;
        let slot = path.strip_prefix('@')
            .map(|entry| occurrence_input(s, entry))
            .transpose()?;
        let path = if let Some(id) = &slot {
            member(s, id)?.design
        } else if path.starts_with("mechanical/") {
            (*path).into()
        } else {
            format!("mechanical/{path}.json")
        };
        let b = spatial::geometry(s, &path)?;
        Ok(Part {
            name: (*name).into(),
            path,
            slot,
            faces: [
                spatial::reference(&b, "bottom")?,
                spatial::reference(&b, "top")?,
            ],
            start: forms::positive(start)?,
            cells: cells.parse().map_err(|_| "Give 2–64 cells")?,
        })
    })?;
    let contacts = rows(&contacts, |row| {
        let [a, b, g, area] = row else {
            return Err("Give two faces, W/K and mm²".into());
        };
        Ok(Contact {
            a: (*a).into(),
            b: (*b).into(),
            conductance_w_k: forms::positive(g)?,
            area_m2: forms::positive(area)? * 1e-6,
        })
    })?;
    let surfaces = rows(&surfaces, |row| {
        let [face, h, e] = row else {
            return Err("Give exposed face, film W/(m² K) and emissivity".into());
        };
        Ok(Surface {
            face: (*face).into(),
            film_w_m2k: forms::number(h)?,
            emissivity: forms::number(e)?,
        })
    })?;
    let sources = rows(&sources, |row| {
        let [owner, target, rest @ ..] = row else {
            return Err("Give owner, target and power or site".into());
        };
        let (manual, loss) = match rest {
            [w] => (Some(forms::number(w)?), None),
            [_, _, _, _] => (None, Some(Pick::parse(&rest.join(" "))?)),
            _ => return Err("Give watts or a time-stamped location".into()),
        };
        Ok(Source {
            owner: (*owner).into(),
            target: (*target).into(),
            manual,
            loss,
        })
    })?;
    let run = if run == "steady" {
        None
    } else {
        let (time, steps) = run
            .split_once(',')
            .ok_or("Give steady or seconds per step, step count")?;
        Some((
            forms::positive(time)?,
            steps.trim().parse().map_err(|_| "Use a whole step count")?,
        ))
    };
    let config = Config {
        parts,
        contacts,
        surfaces,
        sources,
        ambient: forms::positive(&ambient)?,
        run,
    };
    let _ = assemble(s, &config, &mut Inputs::default())?;
    Ok(config)
}

fn thermal_properties(m: &MaterialRevision) -> [&'static str; 3] {
    let cp = if m.properties.contains_key("specific_heat_capacity") {
        "specific_heat_capacity"
    } else {
        "specific_heat"
    };
    ["thermal_conductivity", "density", cp]
}

fn properties(m: &MaterialRevision, at: f64) -> Result<[f64; 3], String> {
    let [k, rho, cp] = thermal_properties(m);
    let v = |name| study::property(m, name, Some([0., 0., 1.]), at).map_err(|e| e.to_string());
    Ok([v(k)?, v(rho)?, v(cp)?])
}

fn uniform(m: &MaterialRevision, lo: f64, hi: f64) -> Result<(), String> {
    properties(m, lo)?;
    properties(m, hi)?;
    for name in thermal_properties(m) {
        constant_over(m, name, lo, hi)?;
    }
    Ok(())
}
pub(super) struct Model {
    pub network: Network,
    materials: BTreeMap<String, MaterialRevision>,
}

pub(super) fn assemble(s: &Session, c: &Config, inputs: &mut Inputs) -> Result<Model, String> {
    inputs.add(s, library::PATH)?;
    let mut materials = BTreeMap::new();
    let mut regions = Vec::new();
    let mut targets = std::collections::BTreeSet::new();
    if c.parts.len() > 24 || c.sources.len() > 256 {
        return Err("Use at most 24 regions and 256 heat sources".into());
    }
    for r in &c.parts {
        inputs.add(s, &r.path)?;
        if !targets.insert((r.path.clone(), r.slot.clone())) {
            return Err(format!(
                "Repeated physical region {}. Use distinct occurrences",
                r.path
            ));
        }
        if let Some(slot) = &r.slot {
            if member(s, slot)?.design != r.path {
                return Err(format!("Review {}. Its occurrence changed design", r.name));
            }
            inputs.add(s, lince_ailuros_project::scene::PATH)?;
        }
        let b = spatial::geometry(s, &r.path)?;
        for (i, tag) in ["bottom", "top"].into_iter().enumerate() {
            let face = parse_reference(&r.faces[i]).map_err(|e| e.to_string())?;
            if face.role != "face" || face.tag != tag || !b.references.contains(&face) {
                return Err(format!("Review {} on {}", r.faces[i], r.path));
            }
        }
        let [x, y, z] = b.solid.extent_mm.map(|[a, b]| b - a);
        if b.bodies.len() != 1
            || !b.solid.holes.is_empty()
            || !b.solid.volume_mm3.is_finite()
            || (x * y * z - b.solid.volume_mm3).abs() > 1e-9 * x * y * z
            || z * (x + y) > x * y
        {
            return Err(format!(
                "{} needs an uncut slab with small insulated sides",
                r.path
            ));
        }
        let (m, _, key) = material_frame(s, &r.path, &b)?;
        if key != r.path {
            inputs.add(s, materials::layups::PATH)?;
        }
        let [k, density, cp] = properties(&m, r.start)?;
        let slab = Slab {
            length: z * 1e-3,
            area: x * y * 1e-6,
            k,
            density,
            cp,
            source_w: 0.,
            ambient: c.ambient,
            film: 0.,
            emissivity: 0.,
        };
        regions.push(lince_world::connected_heat::Region {
            name: r.name.clone(),
            slab,
            start_k: r.start,
            cells: r.cells,
        });
        materials.insert(r.name.clone(), m);
    }
    let mut sources = Vec::new();
    let mut picks = std::collections::BTreeSet::new();
    for h in &c.sources {
        let watts = match (&h.loss, h.manual) {
            (None, Some(w)) => w,
            (Some(pick), None) => {
                if !picks.insert((pick.key.output(), pick.site.clone())) {
                    return Err("A loss site was entered twice".into());
                }
                let point = pick.resolve(s, inputs)?;
                let (id, face) = h
                    .target
                    .split_once('.')
                    .ok_or("Choose a named end face for a loss")?;
                let r = c
                    .parts
                    .iter()
                    .find(|r| r.name == id)
                    .ok_or("Missing thermal region")?;
                if r.slot.as_ref() != Some(&point.occurrence) {
                    return Err(format!("Loss belongs to occurrence {}", point.occurrence));
                }
                sites::on_face(&point, &spatial::geometry(s, &r.path)?, face)?;
                point.loss_w.ok_or("No heat loss at this site")?
            }
            _ => return Err("Enter either a measured power or a loss sample".into()),
        };
        sources.push(Heat {
            owner: h.owner.clone(),
            target: h.target.clone(),
            watts,
        })
    }
    let network = Network {
        regions,
        sources,
        contacts: c.contacts.clone(),
        surfaces: c.surfaces.clone(),
        ambient_k: c.ambient,
    };
    network.validate(&StudySettings::default())?;
    Ok(Model { network, materials })
}

impl Model {
    pub fn solve(&self, c: &Config) -> Result<Trace, String> {
        let settings = StudySettings::default();
        let trace = match c.run {
            None => steady_heat::solve_connected(&self.network, &settings)?,
            Some((dt, steps)) => {
                transient_heat::run_connected(&self.network, dt, steps, &settings)?
            }
        };
        for r in &c.parts {
            let m = &self.materials[&r.name];
            let (lo, hi) = trace.frames.iter()
                .flat_map(|f| &f.temperatures_k[&r.name])
                .fold((r.start, r.start), |(lo, hi), &t| (lo.min(t), hi.max(t)));
            uniform(m, lo, hi).map_err(|e| format!("{} · {e}", r.name))?;
        }
        Ok(trace)
    }
}

pub(super) fn report(t: &Trace, query: &str) -> Result<String, String> {
    let mut words = query.split_whitespace();
    let at = match words.next() {
        None | Some("last") => t.frames.len().checked_sub(1).ok_or("No samples")?,
        Some(n) => n.parse().map_err(
            |_| "Enter a sample index or last, optionally followed by the region or path",
        )?,
    };
    let frame = t
        .frames
        .get(at)
        .ok_or_else(|| format!("Choose a sample below {}", t.frames.len()))?;
    let mut rows = vec![format!(
        "sample {at}/{} · {:.5} s · applied {:.5} W · balance {:.3e} W",
        t.frames.len() - 1,
        frame.seconds,
        t.applied_w,
        frame.balance_w
    )];
    let query = words.next();
    if words.next().is_some() {
        return Err("Choose one region or path after the sample".into());
    }
    if let Some(path) = query
        && let Some(w) = frame.paths_w.get(path)
    {
        rows.push(format!("{path} · {w:.7} W"));
    } else {
        for (id, values) in &frame.temperatures_k {
            if query.is_some_and(|v| v != id) {
                continue;
            }
            let stored = frame.stored_j.get(id).ok_or("Missing energy")?;
            if values.len() < 2 {
                return Err("Missing face temperatures".into());
            }
            let mean = Slab::mean(values);
            rows.push(format!(
                "{id} bottom {:.5} · mean {mean:.5} · top {:.5} K · stored {stored:.6} J",
                values[0],
                values[values.len() - 1]
            ));
            if query.is_some() {
                rows.push(format!("{values:.5?} K"))
            }
        }
        if rows.len() == 1 {
            return Err("Unknown region or heat path".into());
        }
    }
    for (name, w) in &frame.paths_w {
        if name.contains('>') || query.is_some_and(|v| name.starts_with(&format!("{v}["))) {
            rows.push(format!("{name} · {w:.5} W"))
        }
    }
    for (name, w) in &frame.losses_w {
        rows.push(format!("{name} to ambient {w:.5} W"))
    }
    if let Some(lost) = t.lost_j {
        rows.push(format!("loss over run {lost:.6} J"))
    } else {
        rows.push("steady state".into())
    }
    Ok(rows.join(" · "))
}
impl Study<6> for Thermal {
    type Config = Config;
    type Output = Trace;
    const KIND: &'static str = "heat";
    const TITLE: &'static str = "Heat network";
    fn parse(&self, shared: &Shared, fields: [String; 6]) -> Result<Config, String> {
        parse(&shared.session.borrow(), fields)
    }
    fn fields(&self, c: &Config) -> [String; 6] {
        let join = |rows: Vec<String>| rows.join("; ");
        [
            join(
                c.parts
                    .iter()
                    .map(|r| {
                        format!(
                            "{} {} {} {}",
                            r.name,
                            r.slot
                                .as_ref()
                                .map(|slot| format!("@{slot}"))
                                .unwrap_or_else(|| r.path.clone()),
                            r.start,
                            r.cells
                        )
                    })
                    .collect(),
            ),
            join(
                c.contacts
                    .iter()
                    .map(|link| {
                        format!(
                            "{} {} {} {}",
                            link.a,
                            link.b,
                            link.conductance_w_k,
                            link.area_m2 / 1e-6
                        )
                    })
                    .collect(),
            ),
            join(
                c.surfaces
                    .iter()
                    .map(|f| format!("{} {} {}", f.face, f.film_w_m2k, f.emissivity))
                    .collect(),
            ),
            join(
                c.sources
                    .iter()
                    .map(|source| {
                        format!(
                            "{} {} {}",
                            source.owner,
                            source.target,
                            source
                                .loss
                                .as_ref()
                                .map(Pick::text)
                                .or_else(|| source.manual.map(|w| w.to_string()))
                                .unwrap_or_default()
                        )
                    })
                    .collect(),
            ),
            c.ambient.to_string(),
            c.run
                .map(|(dt, n)| format!("{dt},{n}"))
                .unwrap_or_else(|| "steady".into()),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, c: Config) -> Result<Job, String> {
        let mut inputs = key.inputs(s, [])?;
        let model = assemble(s, &c, &mut inputs)?;
        Ok(Box::new(move || {
            use lince_ailuros_project::study::portable::{Calculation, Details};
            use serde_json::json;
            let trace = model.solve(&c)?;
            let net = &model.network;
            let mesh = net.regions.iter().map(|r|json!({
                "region": r.name, "length_m": r.slab.length, "area_m2": r.slab.area,
                "start_k": r.start_k, "cells": r.cells, "conductivity_w_mk": r.slab.k,
                "density_kg_m3":r.slab.density, "heat_capacity_j_kgk":r.slab.cp,
            })).collect::<Vec<_>>();
            let peak = trace.frames.iter().map(|f|f.balance_w.abs()).fold(0., f64::max);
            let settings = StudySettings::default();
            let calculation = Calculation::new("Connected thermal slabs", true, Details {
                settings: json!({"max_elements":settings.max_elements,"max_wall_ms":settings.max_wall_ms,
                    "integration":if c.run.is_some() {"implicit"} else {"steady"}}),
                mesh:json!({"through_thickness":mesh}),
                boundaries:json!({"ambient_k":net.ambient_k,"surfaces":net.surfaces,"unconnected_sides":"insulated"}),
                loads:json!({"heat_sources":net.sources,"total_w":trace.applied_w}),
                contact:json!({"thermal_links":net.contacts}),
                time:match c.run{
                    Some((dt,n))=>json!({"start_s":0,"step_s":dt,"steps":n,"end_s":dt*n as f64}),
                    None=>json!({"steady":true}),
                },
                errors:json!({"max_absolute_balance_w":peak,"balance_limit_w":1e-5*trace.applied_w.max(1.),
                    "estimate":"power balance residual only"}),
            });
            key.computed(inputs, SOLVER, trace, Vec::new(), calculation)
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        c: &Config,
        field: &Field<Trace>,
        query: &str,
    ) -> Result<String, String> {
        if field.producer != SOLVER {
            return Err("Heat model changed. Recompute.".into());
        }
        let inputs = c
            .sources
            .iter()
            .map(|h| format!("{} on {}", h.owner, h.target))
            .collect::<Vec<_>>()
            .join(", ");
        Ok(format!("{} · {}", inputs, report(&field.data, query)?))
    }
}

pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    forms::panel(
        w,
        body,
        view,
        Thermal,
        &[
            "Separate rows with semicolons. Each region takes a name, part or @occurrence number or slot, initial K and cells. Example · body @1 293.15 4",
            "Connect two ends with conductance W/K and area mm². Example · body.top sink.bottom 2 50. Unconnected sides are insulated.",
            "For an exposed end give film coefficient W/(m² K) and emissivity. Example · sink.top 12 0.5. The ambient also sets enclosure K.",
            "Heat input takes owner, region or end, and watts or a held loss sample. Example · board/U1 body.top 2. Use a board total or individual parts.",
            "Run steady or give seconds per step, steps. Inspect last or a step number followed by a region or link such as 3 body or last body.top>sink.bottom.",
        ],
        [
            ("Heat regions", "", 235.),
            ("Thermal contacts", "", 245.),
            ("Surface losses", "", 200.),
            ("Region sources", "", 225.),
            ("Ambient K", "293.15", 95.),
            ("Heat time", "1,60", 100.),
        ],
        "last",
    );
    detail::controls(w, body, view);
}

#[cfg(test)]
mod tests {
    use super::super::tests::{PART, apply, project};
    use super::*;
    #[test]
    fn portable_transient_keeps_inputs_and_can_omit_an_optional_field() {
        use lince_ailuros_package::{Archive,Limits};
        use lince_ailuros_project::study::portable::Selection;
        let (mut s,_,_)=project();
        let c=parse(&s,["bar mount 293.15 4","","","heater bar 2","293.15","1,60"].map(str::to_owned)).unwrap();
        let key=Key::new("heat","bar").unwrap();
        apply(&mut s,key.edit(&c).unwrap());
        let (_,job)=repeat(&s,&key).unwrap();
        job().unwrap().stage(&mut s).unwrap();
        let field=key.output();
        let actual=Selection::current(&s,"heat","bar").unwrap();
        assert_eq!(actual.calculation.time["steps"],60);
        assert_eq!(actual.calculation.mesh["through_thickness"][0]["cells"],4);
        assert!(actual.calculation.errors["max_absolute_balance_w"].as_f64().unwrap()<1e-5);
        use lince_ailuros_project::study::{
            measurement::{Setup, trial::{Reading, Trial}}, portable::Attempt,
        };
        use studies::measurement::{freeze,review};
        let spec=["bar_hot","slab_17","bar","60000000000","0.05"].map(str::to_owned);
        freeze(&mut s,&key,spec.clone()).unwrap();
        assert!(freeze(&mut s,&key,spec).is_err());
        assert!(review(&s,"bar_hot").unwrap().contains("unrun"));
        let (_,pin)=Trial::open(&s,"bar_hot").unwrap();
        let reading=Reading{
            id:"tc1".into(),trial:"bar_hot".into(),trial_sha256:pin,
            acquisition:Setup::read("TC1","mean of slab","1784000000000","0.02","K").unwrap(),
            value:294.35,
        };
        reading.record(&mut s).unwrap();
        assert!(reading.record(&mut s).is_err());
        assert!(review(&s,"bar_hot").unwrap().contains("passed"));
        let first=Attempt::start(&mut s,"heat","bar").unwrap();
        let last=Attempt::start(&mut s,"heat","bar").unwrap();
        assert!(first.end(&mut s,true).is_err());
        assert!(review(&s,"bar_hot").unwrap().contains("inconclusive"));
        last.end(&mut s,false).unwrap();
        assert!(key.result::<Trace>(&s).is_err());
        assert!(key.historical::<Trace>(&s).is_ok());
        let blocked=review(&s,"bar_hot").unwrap();
        assert!(blocked.contains("Worker failed") && blocked.contains("TC1") && !blocked.contains("passed"));
        assert!(Selection::edit(&s,"heat","bar",true).is_err());
        let next=Attempt::start(&mut s,"heat","bar").unwrap();
        let (_,repeat_run)=repeat(&s,&key).unwrap();
        repeat_run().unwrap().stage(&mut s).unwrap();
        next.end(&mut s,true).unwrap();
        let edit=Selection::edit(&s,"heat","bar",true).unwrap();
        apply(&mut s,edit);
        let before=s.sources().clone();
        let copy=s.recipient_copy();
        assert!(copy.refusals.is_empty(),"{:?}",copy.refusals);
        assert!(copy.omitted_results.contains(&field));
        assert!(!copy.members.contains_key(&field));
        assert!(copy.members.contains_key(&key.path()));
        assert!(copy.members.contains_key(library::PATH));
        let out=tempfile::tempdir().unwrap();
        let file=out.path().join("Heat.ailuros");
        s.save_recipient(&file).unwrap();
        assert_eq!(s.sources(),&before);
        let mut archive=Archive::open_path(&file).unwrap();
        let (mut fresh,_)=Session::open(&mut archive,Limits::DEFAULT).unwrap();
        let receipt=Selection::saved(&fresh,"heat","bar").unwrap().unwrap();
        assert!(receipt.omitted(&fresh).unwrap());
        let change = s.choose_producer(&field, Some("thermal 2")).unwrap();
        apply(&mut s, change);
        assert!(!s.recipient_copy().refusals.is_empty());
        assert!(review(&s, "bar_hot").unwrap().contains("blocked"));
        s.undo().unwrap();
        assert!(s.recipient_copy().refusals.is_empty());
        assert!(review(&s, "bar_hot").unwrap().contains("passed"));
        assert!(key.result::<Trace>(&fresh).err().unwrap().contains("omitted"));
        let missing=review(&fresh,"bar_hot").unwrap();
        assert!(missing.contains("blocked") && missing.contains("294.35 K"));
        let reply=Attempt::start(&mut fresh,"heat","bar").unwrap();
        let (_,job)=repeat(&fresh,&key).unwrap();
        job().unwrap().stage(&mut fresh).unwrap();
        reply.end(&mut fresh,true).unwrap();
        assert!(review(&fresh,"bar_hot").unwrap().contains("passed"));
        let mut second=reading.clone();
        second.id="tc2".into();
        second.value=294.39;
        second.record(&mut fresh).unwrap();
        assert!(review(&fresh,"bar_hot").unwrap().contains("inconclusive"));
        let mut third=second.clone();
        third.id="tc3".into();
        third.value=294.44;
        third.record(&mut fresh).unwrap();
        assert!(review(&fresh,"bar_hot").unwrap().contains("failed"));
        let trace=key.result::<Trace>(&fresh).unwrap().data;
        // 100 x 8 x 5 mm at 2500 kg/m³ and 10 kJ/(kg K). The bar has
        // 100 J/K of heat capacity. With insulated faces, 120 J adds 1.2 K.
        assert!((trace.frames[60].stored_j["bar"]-120.).abs()<1e-5);
        for t in &trace.frames[60].temperatures_k["bar"] {
            assert!((t-294.35).abs()<1e-6);
        }
        assert_eq!(fresh.sources()[&field].digest,actual.output_sha256);
        fresh.unstage_source(PART).unwrap();
        let report=review(&fresh,"bar_hot").unwrap();
        assert!(report.contains("blocked") && report.contains("slab_17") && !report.contains("passed"));
        s.stage_derived("evidence/fit/peak.txt",b"294.35 K".to_vec(),vec![field],"peak 1".into()).unwrap();
        assert!(Selection::edit(&s,"heat","bar",true).is_err());
        assert!(!s.recipient_copy().refusals.is_empty());
        let send=Selection::edit(&s,"heat","bar",false).unwrap();
        apply(&mut s,send);
        assert!(s.recipient_copy().members.contains_key(&key.output()));
    }

    #[test]
    fn named_heat_network() {
        let (mut s, h, _) = project();
        let second = "mechanical/base.json";
        apply(
            &mut s,
            Edit::Part {
                path: second.into(),
                features: h.to_json(),
            },
        );
        let mut lib = Library::read_or_empty(s.bytes_of(library::PATH)).unwrap();
        lib.apply(&library::Change::Assign {
            region: second.into(),
            assigned: lib.assigned(PART).unwrap().clone(),
        })
        .unwrap();
        apply(
            &mut s,
            Edit::Source {
                path: library::PATH.into(),
                bytes: lib.write(),
            },
        );
        let mut entries = [
            "a mount 293.15 4; b base 293.15 4",
            "a.top b.bottom 2 800",
            "",
            "board/U1 a 2",
            "293.15",
            "1,60",
        ]
        .map(str::to_owned);
        let c = parse(&s, entries.clone()).unwrap();
        let key = Key::new("heat", "warm").unwrap();
        apply(&mut s, key.edit(&c).unwrap());
        let saved = key.read::<Config>(&s).unwrap();
        Thermal.prepare(&s, key.clone(), saved).unwrap()()
            .unwrap()
            .stage(&mut s)
            .unwrap();
        let f = key.result::<Trace>(&s).unwrap();
        let end = &f.data.frames[60];
        assert!((end.stored_j.values().sum::<f64>() - 120.).abs() < 1e-5);
        assert!(end.paths_w["a.top>b.bottom"] > 0.);
        assert!(
            Thermal
                .inspect(&s, &c, &f, "30 a")
                .unwrap()
                .contains("30.00000 s")
        );
        assert!(Thermal.inspect(&s, &c, &f, "30 a b").is_err());
        entries[3].push_str("; board b 3");
        assert!(parse(&s, entries).err().unwrap().contains("twice"));
    }
}

pub(in crate::driver::ailuros_project) fn repeat(
    s: &Session, key: &Key,
) -> Result<(&'static str, Job), String> {
    let job = Thermal.prepare(s,key.clone(),key.read(s)?)?;
    Ok((SOLVER, job))
}
