//! Keep evidence for every override, and never count a measured parent
//! alongside the leaf masses that it replaces.
use super::*;
use lince_specimen::properties::library::{self, Library};
use lince_world::cad::{history as cad, moments};
use std::collections::BTreeSet;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Measurement {
    pub slot: String,
    pub kg: f64,
    pub uncertainty_kg: f64,
    pub centre_mm: [f64; 3],
    pub inertia: [f64; 6],
    pub evidence: String,
}

impl Measurement {
    fn value(&self) -> Result<MassProperties, String> {
        let [x, y, z, xy, yz, xz] = self.inertia;
        if !(self.kg > self.uncertainty_kg && self.uncertainty_kg >= 0.)
            || self.evidence.trim().is_empty()
            || self.evidence.len() > 256
            || self.evidence.contains(';')
        {
            return Err(
                "Give positive mass, its nonnegative uncertainty and a measurement reference"
                    .into(),
            );
        }
        let inertia_kg_m2 = [[x, xy, xz], [xy, y, yz], [xz, yz, z]];
        let value = MassProperties {
            mass_kg: self.kg,
            centre_m: self.centre_mm.map(|c| c * 1e-3),
            inertia_kg_m2,
            provenance: Provenance::Measured {
                source: format!("{} ±{} kg", self.evidence, self.uncertainty_kg),
            },
        };
        let body = study::BodySpec {
            occurrence: vec![],
            mass_kg: self.kg,
            centre_m: value.centre_m,
            inertia_kg_m2,
            frame: Basis::common("part"),
        };
        if let Some(reason) = body.invalid() {
            return Err(format!("Review {} · {reason}", self.slot));
        }
        spatial::principal(inertia_kg_m2).map_err(|e| format!("{} · {e}", self.slot))?;
        Ok(value)
    }

    pub fn text(&self) -> String {
        format!(
            "{} {},{} {} {} {}",
            self.slot,
            self.kg,
            self.uncertainty_kg,
            forms::list(self.centre_mm),
            forms::list(self.inertia),
            self.evidence
        )
    }
}

pub(super) fn parse(
    geometry: &handoff::MotionInput,
    text: &str,
) -> Result<Vec<Measurement>, String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut rows = Vec::new();
    for row in text.split(';').filter(|r| !r.trim().is_empty()) {
        let mut fields = row.split_whitespace();
        let path = occurrence(geometry, fields.next().ok_or("Choose an occurrence")?)?;
        if !seen.insert(path.clone()) {
            return Err("An occurrence has two measured masses".into());
        }
        let [kg, uncertainty_kg] = forms::vector(fields.next().ok_or("Give kg,uncertainty")?)?;
        let m = Measurement {
            slot: label(&path),
            kg,
            uncertainty_kg,
            centre_mm: forms::vector(fields.next().ok_or("Give x,y,z in mm")?)?,
            inertia: forms::vector(
                fields
                    .next()
                    .ok_or("Give the six centre inertia components")?,
            )?,
            evidence: fields.collect::<Vec<_>>().join(" "),
        };
        m.value()?;
        rows.push(m);
    }
    disjoint(&seen)?;
    Ok(rows)
}

fn label(path: &[SlotId]) -> String {
    path.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("/")
}
fn occurrence(g: &handoff::MotionInput, text: &str) -> Result<Vec<SlotId>, String> {
    let mut words = text.split('/');
    let mut p = vec![slot(g, words.next().ok_or("Choose an occurrence")?)?];
    for name in words {
        let ids = g
            .boxes
            .iter()
            .filter(|b| b.path.starts_with(&p))
            .filter_map(|b| b.path.get(p.len()).copied())
            .collect::<BTreeSet<_>>();
        let ordinal = name.strip_prefix('#').and_then(|n| n.parse::<usize>().ok());
        let next = ids
            .into_iter()
            .enumerate()
            .find(|(i, id)| Some(i + 1) == ordinal || id.to_string() == name)
            .ok_or_else(|| format!("Missing nested slot {name} in {text}"))?;
        p.push(next.1)
    }
    Ok(p)
}
fn disjoint(paths: &BTreeSet<Vec<SlotId>>) -> Result<(), String> {
    for path in paths {
        for i in 1..path.len() {
            if paths.contains(&path[..i]) {
                return Err(format!(
                    "{} would double count the measured subassembly {}",
                    label(path),
                    label(&path[..i])
                ));
            }
        }
    }
    Ok(())
}
fn derived(s: &Session, path: &str, inputs: &mut Inputs) -> Result<MassProperties, String> {
    let (kg, u, material) = materials::mass_of(s, path, 293.15)?;
    let h = cad::from_json(s.bytes_of(path).ok_or("Missing part")?).map_err(|e| e.to_string())?;
    let built = cad::rebuild(&h).map_err(|e| cad::describe(&e))?;
    let p = moments::integrate(&built)?;
    let mut centre = p.centre_mm;
    let mut c = p.covariance_mm2;
    let stacks = materials::layups::active(s, path)?;
    if let Some((_, layers)) = stacks.first_key_value() {
        if !p.uniform_section {
            return Err("A layered mass needs a uniform section through the stack".into());
        }
        let [lo, hi] = built.solid.extent_mm[2];
        if layers.last().is_none_or(|l| (l.z_mm[1] - (hi - lo)).abs() > 1e-6) {
            return Err("Match the layup thickness to the accepted solid before deriving inertia".into());
        }
        let lib = Library::read_or_empty(s.bytes_of(library::PATH))?;
        let mut first = 0.;
        let mut second = 0.;
        let mut total = 0.;
        for layer in layers {
            let revision = lib
                .revision(&layer.assigned)
                .ok_or("Missing layer revision")?;
            let (mass, _) = library::mass(revision, layer.volume_m3, 293.15)?;
            let [a, b] = layer.z_mm;
            let z = (a + b) * 0.5;
            first += mass * z;
            second += mass * (z * z + (b - a).powi(2) / 12.);
            total += mass;
        }
        if (kg - total).abs() > 1e-10 * kg {
            return Err("Check the layup coverage".into());
        }
        centre[2] = built.solid.extent_mm[2][0] + built.offset_mm[2] + first / kg;
        c[2][2] = second / kg - (first / kg).powi(2);
        for i in 0..2 {
            c[i][2] = 0.;
            c[2][i] = 0.
        }
    }
    let sum = c[0][0] + c[1][1] + c[2][2];
    let inertia_kg_m2 = [0, 1, 2]
        .map(|i| [0, 1, 2].map(|j| kg * 1e-6 * ((if i == j { sum } else { 0. }) - c[i][j])));
    spatial::principal(inertia_kg_m2)?;
    inputs.add(s, path)?;
    inputs.add(s, library::PATH)?;
    if s.bytes_of(materials::layups::PATH).is_some() {
        inputs.add(s, materials::layups::PATH)?
    }
    Ok(MassProperties {
        mass_kg: kg,
        centre_m: centre.map(|x| x * 1e-3),
        inertia_kg_m2,
        provenance: Provenance::Derived {
            solid: format!("{path} {}", s.sources()[path].digest),
            material: format!("{material} ±{u} kg at 293.15 K"),
        },
    })
}

struct Inventory<'a> {
    s: &'a Session,
    read: &'a mut Inputs,
    overrides: BTreeMap<Vec<SlotId>, MassProperties>,
    notes: Vec<String>,
}

impl Inventory<'_> {
    /// A subassembly is a rigid design. Accumulate each direct child once in
    /// the parent frame, preserving its own products and parallel-axis term.
    fn node(&mut self, path: &[SlotId], design: &str) -> Result<MassProperties, String> {
        if path.len() > model::MAX_NESTING + 1 {
            return Err("Too many levels of subassemblies".into());
        }
        let id = label(path);
        if let Some(m) = self.overrides.remove(path) {
            let replaces = if design.starts_with(model::SUBASSEMBLY) {
                "covers all children".into()
            } else if let Ok(old) = derived(self.s, design, self.read) {
                format!(
                    "replaces {:.6} kg from {}",
                    old.mass_kg,
                    old.provenance.describe()
                )
            } else {
                "measured whole body".into()
            };
            self.notes.push(format!(
                "{id} · {design} · {replaces} · {}",
                m.provenance.describe()
            ));
            return Ok(m);
        }
        if !design.starts_with(model::SUBASSEMBLY) {
            return derived(self.s, design, self.read)
                .map_err(|why| format!("{id} {design} · {why}. Give measured mass properties"));
        }
        let session = self.s;
        let doc = session.scene();
        let (_, sub) = model::sub_definition(doc, design)?;
        let mut members = vec![];
        for (child, slot) in &sub.slots {
            if (slot.pose.scale - 1.).abs() > 1e-12 {
                return Err("A scaled subassembly cannot reuse the unscaled mass".into());
            }
            let key = doc
                .definitions
                .get(&slot.definition)
                .ok_or("Missing inner definition")?
                .name
                .to_string();
            let mut child_path = path.to_vec();
            child_path.push(*child);
            let m = self.node(&child_path, &key)?;
            let frame = Basis {
                name: label(&child_path),
                origin_m: slot.pose.metres(),
                basis: Basis::common("part")
                    .basis
                    .map(|v| lince_scene::doc::rotate(slot.pose.rotation, v)),
            };
            self.notes.push(format!(
                "{} · {key} · {:.6} kg · centre in {design} {:.6?} m · {}",
                frame.name,
                m.mass_kg,
                frame.to_common(m.centre_m),
                m.provenance.describe()
            ));
            members.push(study::BodySpec {
                occurrence: child_path,
                frame,
                mass_kg: m.mass_kg,
                centre_m: m.centre_m,
                inertia_kg_m2: m.inertia_kg_m2,
            });
        }
        let t = study::to_frame(&mut members, &Basis::common(&id)).map_err(|e| e.to_string())?;
        Ok(MassProperties {
            mass_kg: t.total_mass_kg,
            centre_m: t.centre_m,
            inertia_kg_m2: t.inertia_kg_m2,
            provenance: Provenance::Derived {
                solid: design.into(),
                material: format!("{} rigid children", t.bodies),
            },
        })
    }
}
pub(super) fn table(
    s: &Session,
    g: &handoff::MotionInput,
    c: &Config,
    inputs: &mut Inputs,
) -> Result<(MassTable, String), String> {
    let mut inventory = Inventory {
        s,
        read: inputs,
        overrides: BTreeMap::new(),
        notes: vec![],
    };
    let mut table = MassTable::default();
    for m in &c.measured {
        let p = occurrence(g, &m.slot)?;
        if inventory.overrides.insert(p, m.value()?).is_some() {
            return Err(format!("Repeated measurement for {}", m.slot));
        }
    }
    disjoint(&inventory.overrides.keys().cloned().collect())?;
    for member in &g.members {
        let key = vec![member.slot];
        let measured = inventory.overrides.contains_key(&key);
        let m = inventory.node(&key, &member.design)?;
        inventory.notes.push(format!(
            "#{} [{}] {} · {:.6} kg · {}",
            member.number,
            member.slot,
            member.design,
            m.mass_kg,
            m.provenance.describe()
        ));
        if measured {
            table.measured.insert(key, m);
        } else {
            table.derived.insert(key, m);
        }
    }
    if !inventory.overrides.is_empty() {
        return Err("A measured body was not reached by the assembly".into());
    }
    Ok((table, inventory.notes.join(" | ")))
}

pub(super) fn contributions(a: &Assembly) -> Vec<String> {
    a.contributions.iter().enumerate().map(|(i,b)|format!(
        "Body {} [{}] · {:.3}% by mass · centre {:.7?} m in axle axes · own tensor {:.9?} · parallel-axis contribution {:.9?} kg m² · {}",
        i+1,label(&b.occurrence),100.*b.share,b.centre_m,b.own_inertia_kg_m2,b.parallel_axis_kg_m2,b.provenance.describe())).collect()
}
