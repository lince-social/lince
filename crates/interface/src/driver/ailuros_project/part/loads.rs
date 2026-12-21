//! 07 · The selected feature history owns the studied regions. The experiment
//! stores persistent face references. Mesh indices belong only to one result.
mod sites;
pub(in crate::driver::ailuros_project) mod spatial;
pub(in crate::driver::ailuros_project) mod network;
pub(crate) use network::winding;
mod vents;
mod warm;
use super::super::{
    assembly::model,
    studies::{Generated, Inputs, Pick},
};
use super::*;
use lince_ailuros_project::session::{Session, sha256_hex};
use lince_specimen::properties::library;
#[cfg(test)]
use lince_specimen::properties::library::Library;
use lince_specimen::properties::material::MaterialRevision;
use lince_world::elasticity::study::{Mount, axial};
use lince_world::steady_heat::{self, Face};
use lince_world::study::{self, Boundary, Region, StudySettings};
use lince_world::transient_heat::{self, Slab};
use serde::{Deserialize, Serialize};

const INPUT: &str = "ailuros.mount/1";
const OUTPUT: &str = "ailuros.mount-fields/1";
type Entry = [String; 10];

fn paths(part: &str) -> Result<[String; 2], String> {
    if !library::valid_region(part) {
        return Err("Choose a mechanical part first".into());
    }
    let id = part
        .trim_start_matches("mechanical/")
        .trim_end_matches(".json");
    Ok([
        format!("experiments/{id}.mount.json"),
        format!("experiments/{id}.mount-fields.json"),
    ])
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Recipe {
    schema: String,
    part: String,
    /// Root slot of an imposed-load study in the assembled pose.
    occurrence: Option<String>,
    reaction: Option<Pick>,
    loss: Option<Pick>,
    source_face: String,
    // Support, loaded, lower and upper thermal faces, in that order.
    faces: [String; 4],
    force_n: Option<f64>,
    start_k: f64,
    // "none" = mechanics only, "insulated" = imposed volumetric source,
    // "fixed" = steady conduction with both face temperatures imposed.
    heat: String,
    source_w: f64,
    duration_s: f64,
    top_k: f64,
    refinement: u8,
}

fn settings(r: &Recipe) -> Result<StudySettings, String> {
    let settings = StudySettings {
        refinement: r.refinement,
        ..StudySettings::default()
    };
    settings.admits().map_err(|e| e.to_string())?;
    if r.schema != INPUT
        || !(1.0..=5000.).contains(&r.start_k)
        || r.force_n.is_some_and(|n| !n.is_finite())
    {
        return Err("Check the study schema, force and initial temperature".into());
    }
    if !matches!(r.source_face.as_str(), "volume" | "bottom" | "top")
        || (r.source_face != "volume" && r.heat != "insulated")
    {
        return Err("Choose volume, or bottom or top for an insulated surface load".into());
    }
    match r.heat.as_str() {
        "none" if r.force_n.is_some() => {}
        "none" => return Err("Supply an axial force or choose a thermal study".into()),
        "insulated" if r.duration_s > 0. && r.duration_s.is_finite() && r.source_w.is_finite() => {}
        "fixed" if r.source_w == 0. && (1.0..=5000.).contains(&r.top_k) => {}
        "fixed" => {
            return Err("Fixed faces require a top temperature and zero internal power".into());
        }
        _ => return Err("Use none, insulated with a positive duration, or fixed".into()),
    }
    Ok(settings)
}

fn saved(session: &Session, part: &str) -> Result<Recipe, String> {
    let [path, _] = paths(part)?;
    let bytes = session
        .bytes_of(&path)
        .ok_or("Save a mount study on this part first")?;
    let r: Recipe = serde_json::from_slice(bytes).map_err(|e| format!("{path} · {e}"))?;
    if r.part != part {
        return Err(format!("{path} belongs to a different part"));
    }
    settings(&r)?;
    Ok(r)
}

fn recipe(part: &str, built: &Built, typed: Entry) -> Result<Recipe, String> {
    let [
        hold,
        pull,
        lower,
        upper,
        force,
        start,
        heat,
        power,
        duration,
        refinement,
    ] = typed;
    let num = |name: &str, s: &str| {
        s.trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("Give a finite {name}"))
    };
    let face = |s: &str| -> Result<String, String> {
        let name = s.trim();
        if name.is_empty() {
            return Ok(String::new());
        }
        let mut matches = built
            .references
            .iter()
            .filter(|r| r.role == "face" && (r.tag == name || r.to_string() == name));
        let found = matches
            .next()
            .ok_or_else(|| format!("Unresolved face {name}"))?;
        if matches.next().is_some() {
            return Err(format!("Give the full reference for {name}"));
        }
        Ok(found.to_string())
    };
    let force_n = if force.trim().is_empty() {
        None
    } else {
        Some(num("force", &force)?)
    };
    let heat = heat.trim().to_owned();
    let mut faces = std::array::from_fn(|_| String::new());
    if force_n.is_some() {
        faces[0] = face(&hold)?;
        faces[1] = face(&pull)?;
    }
    if heat != "none" {
        faces[2] = face(&lower)?;
        faces[3] = face(&upper)?;
    }
    let r = Recipe {
        schema: INPUT.into(),
        part: part.into(),
        occurrence: None,
        reaction: None,
        loss: None,
        source_face: "volume".into(),
        faces,
        force_n,
        start_k: num("temperature", &start)?,
        source_w: if heat == "none" {
            0.
        } else {
            num("power", &power)?
        },
        duration_s: if heat == "insulated" {
            num("duration", &duration)?
        } else {
            0.
        },
        top_k: if heat == "fixed" {
            num("top temperature", &duration)?
        } else {
            0.
        },
        refinement: refinement
            .trim()
            .parse()
            .map_err(|_| "Choose a whole refinement level")?,
        heat,
    };
    settings(&r)?;
    Ok(r)
}

impl Recipe {
    fn fields(&self) -> Entry {
        let [a, b, c, d] = self.faces.clone();
        [
            a,
            b,
            c,
            d,
            self.force_n.map_or_else(String::new, |v| v.to_string()),
            self.start_k.to_string(),
            self.heat.clone(),
            self.source_w.to_string(),
            if self.heat == "fixed" {
                self.top_k
            } else {
                self.duration_s
            }
            .to_string(),
            self.refinement.to_string(),
        ]
    }

    fn edit(&self) -> Result<Edit, String> {
        Ok(Edit::Source {
            path: paths(&self.part)?[0].clone(),
            bytes: serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fields {
    schema: String,
    recipe_hash: String,
    inputs: Inputs,
    axis: [f64; 3],
    scene_hash: Option<String>,
    geometry_hash: String,
    material_hash: String,
    settings_hash: String,
    summary: String,
    // Cell-centred displacement in mesh order and temperature nodes across z.
    grid: [usize; 3],
    displacement_mm: Vec<f64>,
    temperatures_k: Vec<f64>,
    regions: BTreeMap<String, Vec<u32>>,
}

pub(super) fn material_frame(
    s: &Session,
    part: &str,
    built: &Built,
) -> Result<(MaterialRevision, [f64; 3], String), String> {
    let lib = materials::project_library(s)?;
    let stacks = materials::layups::active(s, part)?;
    let (key, axis) = if stacks.is_empty() {
        (part.to_owned(), [1., 0., 0.])
    } else {
        let (scope, layers) = stacks.first_key_value().ok_or("Missing layers")?;
        let height = built.solid.extent_mm[2];
        if stacks.len() != 1
            || scope.starts_with("region:")
            || built.bodies.len() != 1
            || layers.len() != 1
            || layers[0].fill != 1.
            || (layers[0].z_mm[1] - (height[1] - height[0])).abs() > 1e-6
        {
            return Err(
                "Use one homogeneous full-density solid matching the accepted thickness".into(),
            );
        }
        (layers[0].region.clone(), layers[0].axis)
    };
    let assigned = lib
        .assigned(&key)
        .ok_or("Assign a material to the part or solid first")?;
    let revision = lib
        .revision(assigned)
        .cloned()
        .ok_or_else(|| format!("Missing {}", assigned.identity()))?;
    Ok((revision, axis, key))
}

/// These solvers use a single coefficient across each slab. Check intervening
/// table knots as well as the two temperatures that bound the field. Endpoints
/// alone miss a peak crossed during a step or between adjacent nodes.
fn constant_over(
    m: &MaterialRevision,
    name: &str,
    start: f64,
    end: f64,
) -> Result<(), String> {
    use lince_specimen::properties::material::Relation;
    let Some(curve) = m.relations.get(name) else { return Ok(()) };
    let (low, high) = (start.min(end), start.max(end));
    let initial = curve.at(low)?;
    if curve.at(high)? != initial
        || matches!(curve, Relation::Linear { per_k, .. } if low < high && *per_k != 0.)
        || matches!(curve, Relation::Table { points, .. } if points.iter()
            .any(|&[t, v]| low < t && t < high && v != initial))
    {
        return Err(format!(
            "{name} varies across {low}–{high} K. Use a variable-property study"
        ));
    }
    Ok(())
}

#[cfg(test)]
fn solve(
    r: &Recipe,
    built: &Built,
    mat: &MaterialRevision,
    hash: String,
) -> Result<Fields, String> {
    solve_oriented(r, built, mat, hash, [1., 0., 0.])
}

fn solve_oriented(
    r: &Recipe,
    built: &Built,
    mat: &MaterialRevision,
    recipe_hash: String,
    axis: [f64; 3],
) -> Result<Fields, String> {
    let settings = settings(r)?;
    let started = std::time::Instant::now();
    let size = built.solid.extent_mm.map(|[lo, hi]| hi - lo);
    let volume: f64 = size.iter().product();
    if built.bodies.len() != 1
        || !built.solid.volume_mm3.is_finite()
        || !built.solid.holes.is_empty()
        || (volume - built.solid.volume_mm3).abs() > 1e-9 * volume
    {
        return Err("Use one uncut rectangular prism for this mesh".into());
    }
    let mesh = study::mesh(built, &settings).map_err(|e| e.to_string())?;
    let pitch = [0, 1, 2].map(|i| size[i] / mesh.grid[i] as f64);
    let aspect =
        pitch.into_iter().fold(0., f64::max) / pitch.into_iter().fold(f64::INFINITY, f64::min);
    let mut summary = vec![format!(
        "{} · {} · grid {:?} · {} cells · pitch {pitch:.4?} mm · aspect {aspect:.3}",
        r.part,
        mat.identity(),
        mesh.grid,
        mesh.entities.len()
    )];
    let [c, sine, z] = axis;
    if z.abs() > 1e-12 || (c.hypot(sine) - 1.).abs() > 1e-9 {
        return Err("Unsupported material frame".into());
    }
    summary.push(format!("material x in part axes {axis:.5?}"));
    let mut regions = BTreeMap::<String, Vec<u32>>::new();
    let mut pick = |i: usize, name: &str, tag: &str| -> Result<Region, String> {
        if i == 0 && r.faces[i].is_empty() {
            return Err("Free motion · select a support".into());
        }
        let reference = parse_reference(&r.faces[i]).map_err(|e| e.to_string())?;
        let region = Region {
            name: name.into(),
            reference,
        };
        let mapped = study::entities(&mesh, &region)
            .map_err(|e| format!("Unresolved support or boundary · {e}"))?;
        if region.reference.tag != tag || region.reference.role != "face" {
            return Err(format!(
                "Unsupported {name} boundary. This model requires {tag}"
            ));
        }
        regions.insert(r.faces[i].clone(), mapped.iter().map(|id| id.0).collect());
        Ok(region)
    };
    let mut displacement_mm = Vec::new();
    if let Some(load) = r.force_n {
        let mount = Mount {
            support: pick(0, "support", "left")?,
            loaded: pick(1, "load", "right")?,
            boundaries: BTreeMap::from([
                ("support".into(), Boundary::Fixed),
                ("load".into(), Boundary::Load { n: [load, 0., 0.] }),
            ]),
            orientation: BTreeMap::from([("load".into(), [c, -sine, 0.])]),
            settings: settings.clone(),
        };
        let result = axial(&mesh, built, &mount, mat, r.start_k).map_err(|e| e.to_string())?;
        displacement_mm = result.displacement.by_entity.values().copied().collect();
        summary.push(format!(
            "part x · {} displacement {:.6} mm · {} reaction {:.3} N · strain {:.6e} · stress {:.6} MPa",
            r.faces[1], result.extension_mm, r.faces[0], result.reaction_n,
            result.extension_mm / size[0], load / (size[1] * size[2])
        ));
    }
    let mut temperatures_k = Vec::new();
    if r.heat != "none" {
        pick(2, "bottom", "bottom")?;
        pick(3, "top", "top")?;
        let geometry = steady_heat::SlabGeometry {
            length_m: size[2] / 1000.,
            area_m2: size[0] * size[1] * 1e-6,
        };
        steady_heat::admits(geometry).map_err(|e| e.to_string())?;
        // Use the actual perimeter as well as the equivalent-square check.
        if size[2] * (size[0] + size[1]) > size[0] * size[1] {
            return Err("Insulated sides exceed the area of the two conducting faces".into());
        }
        let mut inputs = vec!["thermal_conductivity"];
        let thermal = |name: &str, at: f64| {
            study::property(mat, name, Some([0., 0., 1.]), at).map_err(|e| e.to_string())
        };
        let k = thermal("thermal_conductivity", r.start_k)?;
        let cells = settings.grid()[0];
        if r.heat == "fixed" {
            let field = steady_heat::solve_region(
                geometry,
                k,
                [Face::Fixed(r.start_k), Face::Fixed(r.top_k)],
                cells,
            )
            .map_err(|e| e.to_string())?;
            temperatures_k = field.samples.iter().map(|p| p.1).collect();
            summary.push(format!(
                "steady flow along z {:.6} W · residual {:.3e}",
                field.power, field.residual
            ));
        } else {
            let cp = if mat.properties.contains_key("specific_heat_capacity") {
                "specific_heat_capacity"
            } else {
                "specific_heat"
            };
            inputs.extend(["density", cp]);
            let slab = Slab {
                length: geometry.length_m,
                area: geometry.area_m2,
                k,
                density: thermal("density", r.start_k)?,
                cp: thermal(cp, r.start_k)?,
                source_w: if r.source_face == "volume" {
                    r.source_w
                } else {
                    0.
                },
                ambient: r.start_k,
                film: 0.,
                emissivity: 0.,
            };
            let steps = cells * 15;
            let dt = r.duration_s / steps as f64;
            let (face_w, mode) = match r.source_face.as_str() {
                "top" => ([0., r.source_w], "top face heating"),
                "bottom" => ([r.source_w, 0.], "bottom face heating"),
                _ => ([0.; 2], "uniform heating"),
            };
            let run = transient_heat::run_with_faces(
                slab,
                &vec![r.start_k; cells + 1],
                dt,
                steps,
                face_w,
                &settings,
            )
            .map_err(|e| e.to_string())?;
            summary.push(format!(
                "{mode} · {} steps × {dt:.6} s · rise {:.6} K · stored {:.6} J · lost {:.6} J",
                run.steps, run.rise_k, run.stored_j, run.lost_j
            ));
            temperatures_k = run.temperature;
        }
        let (lo, hi) = temperatures_k.iter().fold((r.start_k, r.start_k), |(lo, hi), &t| {
            (lo.min(t), hi.max(t))
        });
        for name in &inputs {
            thermal(name, lo)?;
            thermal(name, hi)?;
            constant_over(mat, name, lo, hi)?;
        }
        summary.push(format!(
            "{} {:.5} K · {} {:.5} K",
            r.faces[2], temperatures_k[0], r.faces[3], temperatures_k[cells]
        ));
    }
    for (face, ids) in &regions {
        let mut text = format!("{face} · {} boundary cells", ids.len());
        if !displacement_mm.is_empty() {
            let mut range = [f64::INFINITY, f64::NEG_INFINITY];
            for &id in ids {
                let x = displacement_mm[id as usize];
                range[0] = range[0].min(x);
                range[1] = range[1].max(x);
            }
            text.push_str(&format!(
                " · centres {:.6} to {:.6} mm along x",
                range[0], range[1]
            ));
        }
        if !temperatures_k.is_empty() {
            let (first, last) = (temperatures_k[0], temperatures_k[temperatures_k.len() - 1]);
            if face == &r.faces[2] {
                text.push_str(&format!(" · {first:.6} K"))
            } else if face == &r.faces[3] {
                text.push_str(&format!(" · {last:.6} K"))
            } else {
                let min = temperatures_k.iter().copied().fold(f64::INFINITY, f64::min);
                let max = temperatures_k
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max);
                text.push_str(&format!(" · {min:.6} to {max:.6} K"))
            }
        }
        summary.push(text);
    }
    if started.elapsed().as_millis() > u128::from(settings.max_wall_ms) {
        return Err(format!("Mount study exceeded {} ms", settings.max_wall_ms));
    }
    let binding = settings.binds_to(&study::geometry_hash(built), &study::material_hash(mat));
    Ok(Fields {
        schema: OUTPUT.into(),
        recipe_hash,
        inputs: Inputs::default(),
        axis,
        scene_hash: None,
        geometry_hash: binding.geometry_hash,
        material_hash: binding.material_hash,
        settings_hash: binding.settings_hash,
        summary: summary.join(" · "),
        grid: settings.grid(),
        displacement_mm,
        temperatures_k,
        regions,
    })
}

// Assembly displays one-based occurrence numbers. Resolve them at the editor
// boundary only. A saved recipe always names the slot, even if the row is
// later renumbered or another copy of the same part occupies that row.
fn occurrence_input(s: &Session, entry: &str) -> Result<String, String> {
    if let Ok(number) = entry.strip_prefix('#').unwrap_or(entry).parse::<usize>() {
        let doc = s.scene();
        let root = model::assembly(doc)?.ok_or("Add an assembly occurrence first")?;
        return model::members(doc, root)
            .into_iter()
            .find(|m| m.number == number)
            .map(|m| m.slot.to_string())
            .ok_or_else(|| format!("Occurrence {entry} is missing. Pick a new occurrence."));
    }
    Ok(member(s, entry)?.slot.to_string())
}

fn member(s: &Session, slot: &str) -> Result<model::Member, String> {
    let doc = s.scene();
    let root = model::assembly(doc)?.ok_or("Add an assembly occurrence first")?;
    model::members(doc, root)
        .into_iter()
        .find(|m| m.slot.to_string() == slot)
        .ok_or_else(|| format!("Occurrence {slot} is missing. Pick a new occurrence."))
}

fn frame(s: &Session, r: &Recipe) -> Result<Option<(String, String)>, String> {
    let Some(id) = &r.occurrence else {
        return Ok(None);
    };
    let selected = member(s, id)?;
    if selected.design != r.part {
        return Err("The selected occurrence no longer holds this part. Pick it again.".into());
    }
    let root = model::assembly(s.scene())?.ok_or("Missing assembly")?;
    let poses = model::poses(s.scene(), root, &model::Travel::new())?;
    let pose = poses
        .get(&selected.slot)
        .ok_or("The selected occurrence has no solved pose")?;
    let digest = s
        .sources()
        .get(lince_ailuros_project::scene::PATH)
        .ok_or("Missing assembly source")?
        .digest
        .clone();
    let mut text = format!(
        "occurrence #{} [{id}] · solved assembly at zero travel",
        selected.number
    );
    if let Some(force) = r.force_n {
        let reaction = lince_scene::doc::rotate(pose.rotation, [-force, 0., 0.]);
        text.push_str(&format!(
            " · support reaction in assembly axes {reaction:.4?} N"
        ));
    }
    Ok(Some((digest, text)))
}

/// Predictions for a pending material edit never stage a result or alter the saved study.
pub(super) fn impact(
    s: &Session,
    region: &str,
    before: &MaterialRevision,
    after: &MaterialRevision,
) -> Option<String> {
    let part = region.split('#').next()?;
    s.bytes_of(&paths(part).ok()?[0])?;
    let compare = || -> Result<String, String> {
        let r = saved(s, part)?;
        frame(s, &r)?;
        let history =
            cad::from_json(s.bytes_of(part).ok_or("Missing part")?).map_err(|e| e.to_string())?;
        let built = cad::rebuild(&history).map_err(|e| cad::describe(&e))?;
        sites::read(s, &built, &r, &mut Inputs::default())?;
        let (_, axis, assigned) = material_frame(s, part, &built)?;
        if assigned != region {
            return Ok(format!("Uses {assigned}. Changing {region} leaves this study unchanged"));
        }
        let preview = |m| {
            solve_oriented(&r, &built, m, String::new(), axis)
                .map(|f| f.summary)
                .unwrap_or_else(|e| format!("unresolved ({e})"))
        };
        Ok(format!("{} → {}", preview(before), preview(after)))
    };
    Some(format!(
        "Loads and heat · {region} · {}",
        compare().unwrap_or_else(|e| format!("review {part} ({e})"))
    ))
}

fn mount_inputs(
    s: &Session,
    r: &Recipe,
    b: &Built,
    region: &str,
) -> Result<(Inputs, Vec<String>), String> {
    let [input, _] = paths(&r.part)?;
    let mut inputs = Inputs::default();
    for path in [input.as_str(), r.part.as_str(), library::PATH] {
        inputs.add(s, path)?;
    }
    if r.occurrence.is_some() {
        inputs.add(s, lince_ailuros_project::scene::PATH)?;
    }
    if region != r.part {
        inputs.add(s, materials::layups::PATH)?;
    }
    let samples = sites::read(s, b, r, &mut inputs)?;
    Ok((inputs, samples))
}

fn prepare(
    s: &Session,
    part: &str,
) -> Result<impl FnOnce() -> Result<Generated, String> + Send + 'static + use<>, String> {
    let [input, output] = paths(part)?;
    let r = saved(s, part)?;
    let history =
        cad::from_json(s.bytes_of(part).ok_or("Missing part")?).map_err(|e| e.to_string())?;
    let built = cad::rebuild(&history).map_err(|e| cad::describe(&e))?;
    let assembly = frame(s, &r)?;
    let (mat, axis, region) = material_frame(s, part, &built)?;
    let hash = s.sources()[&input].digest.clone();
    let (inputs, samples) = mount_inputs(s, &r, &built, &region)?;
    Ok(move || {
        let mut fields = solve_oriented(&r, &built, &mat, hash, axis)?;
        if let Some((digest, axes)) = assembly {
            fields.scene_hash = Some(digest);
            fields.summary.push_str(&format!(" · {axes}"));
        }
        for sample in samples {
            fields.summary.push_str(&format!(" · {sample}"));
        }
        fields.inputs = inputs.clone();
        Ok(Generated {
            files: vec![],
            path: output,
            inputs,
            producer: "Ailuros mount/1".into(),
            bytes: serde_json::to_vec(&fields).map_err(|e| e.to_string())?,
        })
    })
}

#[cfg(test)]
fn run(s: &mut Session, part: &str) -> Result<(), String> {
    prepare(s, part)?()?.stage(s)
}

fn resolved(s: &Session, part: &str, history: &History) -> Result<(Fields, Built), String> {
    let [input, output] = paths(part)?;
    let recipe = saved(s, part)?;
    let bytes = s
        .bytes_of(&output)
        .ok_or("Study saved. Run the mount study.")?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("Mount fields exceed the supported grid budget".into());
    }
    let fields: Fields = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let built = cad::rebuild(history).map_err(|e| cad::describe(&e))?;
    let (mat, axis, region) = material_frame(s, part, &built)?;
    let settings = settings(&recipe)?;
    let binding = settings.binds_to(&study::geometry_hash(&built), &study::material_hash(&mat));
    let scene_hash = frame(s, &recipe)?.map(|(hash, _)| hash);
    let (expected, _) = mount_inputs(s, &recipe, &built, &region)?;
    let staged = s.require_current(&output)
        .map_err(|why| format!("Stale mount fields. {why}"))?;
    if fields.schema != OUTPUT
        || fields.axis != axis
        || fields.inputs != expected
        || staged.inputs != fields.inputs.paths()
        || staged.producer.as_deref() != Some("Ailuros mount/1")
        || fields.scene_hash != scene_hash
        || fields.recipe_hash != sha256_hex(s.bytes_of(&input).unwrap_or_default())
        || fields.geometry_hash != binding.geometry_hash
        || fields.material_hash != binding.material_hash
        || fields.settings_hash != binding.settings_hash
    {
        return Err("Stale mount fields. Review the named faces and rerun the study.".into());
    }
    fields.inputs.ensure(s)?;
    let mesh = study::mesh(&built, &settings).map_err(|e| e.to_string())?;
    for (i, tag) in ["left", "right", "bottom", "top"].into_iter().enumerate() {
        let required = if i < 2 { recipe.force_n.is_some() } else { recipe.heat != "none" };
        let face = &recipe.faces[i];
        if !required && face.is_empty() {
            continue;
        }
        let reference = parse_reference(face).map_err(|e| e.to_string())?;
        if !required || reference.role != "face" || reference.tag != tag
            || !mesh.faces.get(&reference).is_some_and(|actual| {
                fields.regions.get(face).is_some_and(|saved| {
                    !saved.is_empty() && actual.iter().map(|id| id.0).eq(saved.iter().copied())
                })
            })
        {
            return Err(format!("Review {tag}. The saved boundary cells no longer match {face}"));
        }
    }
    let count = if recipe.force_n.is_some() {
        settings.elements()
    } else {
        0
    };
    let nodes = if recipe.heat == "none" {
        0
    } else {
        settings.grid()[0] + 1
    };
    if fields.grid != settings.grid()
        || fields.displacement_mm.len() != count
        || fields.temperatures_k.len() != nodes
        || fields.regions.len() != recipe.faces.iter().filter(|f| !f.is_empty()).count()
    {
        return Err("Field dimensions differ from the study mesh. Recompute the study.".into());
    }
    Ok((fields, built))
}

/// A workshop review can cite the stored temperature field only if it still
/// resolves on this part, material, assembly and thermal boundary.
pub(crate) fn reviewed_heat(s: &Session, part: &str) -> Result<Option<(String, Inputs, String)>,String> {
    let [recipe, output] = paths(part)?;
    if s.bytes_of(&recipe).is_none() || saved(s, part)?.heat == "none" {
        return Ok(None);
    }
    let history = cad::from_json(s.bytes_of(part).ok_or("Missing thermal part")?)
        .map_err(|e| e.to_string())?;
    let (fields, _) = resolved(s, part, &history)?;
    let mut inputs = fields.inputs;
    inputs.add(s, &output)?;
    let peak = fields.temperatures_k.into_iter().reduce(f64::max)
        .filter(|v| v.is_finite()).ok_or("Missing temperature nodes")?;
    Ok(Some((output, inputs, format!("{} · peak {peak:.6} K", fields.summary))))
}

#[cfg(test)]
fn result(s: &Session, part: &str, history: &History) -> Result<String, String> {
    resolved(s, part, history).map(|(fields, _)| fields.summary)
}

/// Both supported solutions are constant across any plane normal to their
/// study axis. Draw the actual XZ section with its axial cells or thermal nodes.
fn section_map(built: &Built, fields: &Fields, heat: bool) -> (Arc<[u8]>, String) {
    let [x, _, z] = built.solid.extent_mm;
    let (width, height) = (x[1] - x[0], z[1] - z[0]);
    let scale = (232. / width).min(82. / height);
    let values = if heat {
        fields.temperatures_k.as_slice()
    } else {
        fields
            .displacement_mm
            .get(..fields.grid[0])
            .unwrap_or_default()
    };
    if values.is_empty() {
        return (
            section_pixels(None),
            "This study has no field for the selected quantity.".into(),
        );
    }
    let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut pixels = section_pixels(None).to_vec();
    for (i, pixel) in pixels.chunks_exact_mut(4).enumerate() {
        let x = (i % SECTION[0] as usize) as f64;
        let y = (i / SECTION[0] as usize) as f64;
        if (x - 127.5).abs() > width * scale / 2. || !(0.0..=height * scale).contains(&(89.5 - y)) {
            continue;
        }
        let value = if heat {
            let f = ((89.5 - y) / (scale * height)).clamp(0., 1.) * (values.len() - 1) as f64;
            let j = f.floor() as usize;
            values[j] + (values[(j + 1).min(values.len() - 1)] - values[j]) * f.fract()
        } else {
            let f = (0.5 + (x - 127.5) / (scale * width)).clamp(0., 1.);
            values[((f * values.len() as f64) as usize).min(values.len() - 1)]
        };
        let t = if hi - lo > 1e-10 {
            (value - lo) / (hi - lo)
        } else {
            0.5
        };
        pixel.copy_from_slice(&[
            (42. + 207. * t) as u8,
            (134. + 54. * t) as u8,
            (234. - 170. * t) as u8,
            255,
        ]);
    }
    let unit = if heat {
        "temperature in K"
    } else {
        "cell displacement in mm"
    };
    (
        pixels.into(),
        format!("XZ section · {unit} · blue {lo:.6} to gold {hi:.6}"),
    )
}

pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>, editor: &Rc<Editor>) {
    let section = group(w, body, "Loads and heat");
    caption(
        w,
        section,
        "Use the open uncut prism. Pick its named faces below or enter full feature references.",
    );
    caption(
        w,
        section,
        "Axial force acts along part x. Leave it blank for heat only. Thermal boundaries act across z.",
    );
    caption(
        w,
        section,
        "Heat mode · none, insulated with uniform power and seconds, or fixed with zero power and a top temperature. Start K sets the fixed bottom.",
    );
    let row = look::wrap_row(w, section);
    let col = look::column(w, row, 2.);
    caption(w, col, "Mount occurrence · number or slot, blank for part alone");
    let occurrence = field(w, col, "Mount occurrence", "", 190.);
    let (v, ed) = (view.clone(), editor.clone());
    look::button(w, row, "Use picked occurrence", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let Some(ObjectKey::Placement(slot)) = shared.selected().map(|o| o.key) else {
            return v.say(w, "Pick a part in Assembly first.");
        };
        let pick = || -> Result<(String, History), String> {
            let s = shared.session.borrow();
            let picked = member(&s, &slot.to_string())?;
            let bytes = s
                .bytes_of(&picked.design)
                .ok_or("Pick a part with a feature history")?;
            let h = cad::from_json(bytes).map_err(|_| "Pick a mechanical part in Assembly")?;
            Ok((picked.design, h))
        };
        match pick() {
            Err(why) => v.say(w, why),
            Ok((path, h)) => {
                *ed.part.borrow_mut() = Some(path.clone());
                ed.plane.set(first_plane(&h));
                ed.proposal.borrow_mut().take();
                ed.bump(w);
                w.set_field_text(occurrence, &slot.to_string());
                v.say(
                    w,
                    format!("Studying {path} at {slot}. Loads use the part axes."),
                );
            }
        }
    });
    let row = look::wrap_row(w, section);
    let fields = [
        ("Support face", "left"),
        ("Loaded face", "right"),
        ("Lower thermal face", "bottom"),
        ("Upper thermal face", "top"),
        ("Axial force N", ""),
        ("Start K", "293.15"),
        ("Heat mode", "none"),
        ("Uniform power W", "0"),
        ("Seconds or top K", "60"),
        ("Mount refinement", "0"),
    ]
    .map(|(name, initial)| {
        let col = look::column(w, row, 2.);
        caption(w, col, name);
        field(w, col, name, initial, 115.)
    });
    let links = sites::controls(w, section, view, fields[4], fields[7]);
    let row = look::wrap_row(w, section);
    for (i, tag) in ["left", "right", "bottom", "top"].into_iter().enumerate() {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, &format!("Pick {tag} face"), move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let Some((_, h, _)) = current(&shared, &e) else {
                return v.say(w, "Open a part first.");
            };
            let built = match cad::rebuild(&h) {
                Ok(b) => b,
                Err(why) => return v.say(w, cad::describe(&why)),
            };
            let choices: Vec<_> = built
                .references
                .iter()
                .filter(|r| r.role == "face" && r.tag == tag)
                .collect();
            match choices.as_slice() {
                [face] => {
                    w.set_field_text(fields[i], &face.to_string());
                }
                [] => v.say(w, format!("No {tag} face is published.")),
                _ => v.say(w, "More than one face matches. Enter the full reference."),
            }
        });
    }
    for label in ["Save mount study", "Load mount study", "Run mount study"] {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let Some((part, h, _)) = current(&shared, &e) else {
                return v.say(w, "Open a part first.");
            };
            if label == "Load mount study" {
                let read = saved(&shared.session.borrow(), &part);
                match read {
                    Ok(r) => {
                        w.set_field_text(occurrence, r.occurrence.as_deref().unwrap_or(""));
                        w.set_field_text(links[0], &r.source_face);
                        for (f, link) in [(links[1], &r.reaction), (links[2], &r.loss)] {
                            w.set_field_text(f, &link.as_ref().map(Pick::text).unwrap_or_default());
                        }
                        for (f, text) in fields.into_iter().zip(r.fields()) {
                            w.set_field_text(f, &text);
                        }
                        v.say(w, format!("Loaded study for {part}."));
                    }
                    Err(why) => v.say(w, why),
                }
                return;
            }
            let made = cad::rebuild(&h)
                .map_err(|e| cad::describe(&e))
                .and_then(|b| {
                    let mut r = recipe(&part, &b, fields.map(|f| look::field_text(w, f)))?;
                    sites::set(&mut r, links.map(|f| look::field_text(w, f)))?;
                    let slot = look::field_text(w, occurrence);
                    r.occurrence = (!slot.trim().is_empty())
                        .then(|| occurrence_input(&shared.session.borrow(), slot.trim()))
                        .transpose()?;
                    sites::read(&shared.session.borrow(), &b, &r, &mut Inputs::default())?;
                    Ok(r)
                });
            let r = match made {
                Ok(r) => r,
                Err(why) => return v.say(w, why),
            };
            if let Err(why) = frame(&shared.session.borrow(), &r) {
                return v.say(w, why);
            }
            if label == "Save mount study" {
                match r.edit() {
                    Ok(edit) => super::super::apply_edit(w, &v, &shared, label, edit),
                    Err(why) => v.say(w, why),
                }
                return;
            }
            let read = saved(&shared.session.borrow(), &part);
            match read {
                Err(why) => return v.say(w, why),
                Ok(previous) if previous != r => {
                    return v.say(
                        w,
                        "Inputs changed. Save or reload the study before running.",
                    );
                }
                _ => {}
            }
            let job = prepare(&shared.session.borrow(), &part);
            match job {
                Ok(job) => super::super::studies::jobs::submit(
                    w,
                    &v,
                    &shared,
                    "Mount study",
                    StudySettings::default().max_wall_ms,
                    job,
                ),
                Err(why) => v.say(w, format!("Mount study refused · {why}")),
            }
        });
    }
    let heat = w.signal(false);
    let row = look::wrap_row(w, section);
    for (label, thermal) in [("Show displacement", false), ("Show temperature", true)] {
        look::button(w, row, label, move |w| {
            w.set(heat, thermal);
        });
    }
    let picture = w.image_canvas(SECTION);
    let image = w.image(
        section,
        LayoutStyle::default().fixed(SECTION[0] as f32, SECTION[1] as f32),
        Visual::NONE,
        picture,
        ImageFit::Fill,
    );
    w.semantics(
        image,
        Semantics {
            role: Role::Image,
            name: Some("Mount section".into()),
            ..Default::default()
        },
    );
    let (v, e) = (view.clone(), editor.clone());
    let report = w.signal(Arc::<str>::from("Choose a part."));
    w.effect(move |w| {
        let _ = w.get(e.tick);
        let thermal = w.get(heat);
        let shown = v
            .shared(w)
            .map(|shared| {
                let _ = w.get(shared.turn);
                let (part, h, _) = current(&shared, &e).ok_or("Open a mechanical part first.")?;
                resolved(&shared.session.borrow(), &part, &h)
            })
            .unwrap_or_else(|| Err("Open a project first.".into()));
        let (pixels, text) = match shown {
            Ok((fields, built)) => {
                let (pixels, legend) = section_map(&built, &fields, thermal);
                (pixels, format!("{} · {legend}", fields.summary))
            }
            Err(why) => (section_pixels(None), why),
        };
        w.set_image_pixels(picture, SECTION, pixels);
        w.set(report, Arc::from(text));
    });
    look::status(w, section, "Mount fields", move |w| w.get(report));
    spatial::controls(w, body, view, editor);
    network::controls(w, body, view);
    vents::controls(w,body,view);
    warm::controls(w,body,view);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::{Limits, read::Archive};
    use lince_ailuros_project::session::{Expectation, Seed};
    use lince_specimen::properties::library::{Assigned, Change as MaterialChange};
    use lince_specimen::properties::material::{Property, Source};

    pub(super) fn apply(s: &mut Session, e: Edit) {
        let preview = s.preview(&e).unwrap();
        s.apply(preview).unwrap();
    }

    pub(super) const PART: &str = "mechanical/mount.json";
    pub(super) fn project() -> (Session, History, Built) {
        let part = PART;
        let (mut s, _) = Session::new_project("Mount", Seed::Sheet).unwrap();
        s.install_writer(Discipline::Mechanical, super::super::writer);
        let mut history = cad::plate(100., 8., 5., 2.).unwrap();
        history.features.pop(); // no bore in the 40 mm² section
        history.placement = None;
        let built = cad::rebuild(&history).unwrap();
        apply(
            &mut s,
            Edit::Part {
                path: part.into(),
                features: history.to_json(),
            },
        );
        let mut alloy = MaterialRevision::new("alloy", "1").unwrap();
        for (name, value, unit) in [
            ("youngs_modulus", 50., "GPa"),
            ("poisson_ratio", 0., "1"),
            ("thermal_expansion", 10., "ppm/K"),
            ("density", 2500., "kg/m3"),
            ("specific_heat", 10000., "J/(kg K)"),
            ("thermal_conductivity", 1., "W/(m K)"),
        ] {
            alloy
                .accept(
                    Property::new(
                        name,
                        unit,
                        value,
                        value * 0.01,
                        (273., 330.),
                        Source::Supplier {
                            reference: "synthetic control".into(),
                        },
                        "1",
                    )
                    .unwrap(),
                )
                .unwrap();
        }
        let mut lib = Library::default();
        lib.apply(&MaterialChange::Start(alloy)).unwrap();
        lib.apply(&MaterialChange::Assign {
            region: part.into(),
            assigned: Assigned::parse("alloy@1").unwrap(),
        })
        .unwrap();
        apply(
            &mut s,
            Edit::Source {
                path: library::PATH.into(),
                bytes: lib.write(),
            },
        );

        (s, history, built)
    }

    #[test]
    fn intermediate_material_table_peak_needs_variable_properties() {
        let (s, _, b) = project();
        let mut m = material_frame(&s, PART, &b).unwrap().0;
        m.relate("thermal_conductivity", lince_specimen::properties::material::Relation::Table {
            input_unit: "K".into(),
            output_unit: "W/(m K)".into(),
            points: vec![[280., 1.], [290., 1.], [300., 2.], [310., 1.]],
        }).unwrap();
        assert!(constant_over(&m, "thermal_conductivity", 310., 290.).is_err());
        constant_over(&m, "thermal_conductivity", 285., 290.).unwrap();
    }

    #[test]
    fn mount_study() {
        let (mut s, history, built) = project();
        let part = PART;
        // An occurrence turned +90° about z carries the -x reaction to -y.
        let d = |text| lince_ailuros_project::scene::parse_decimal(text).unwrap();
        let (ops, slot) = model::add_occurrence(s.scene(), part, [d("0"); 3], d("90")).unwrap();
        apply(&mut s, Edit::Scene(ops));
        // 200 × 100 / (40 × 50,000) = 0.010 mm. The 0.010 kg bar holds
        // 100 J/K, so 2 W for 60 s raises its mean by 1.2 K.
        for level in ["0", "1"] {
            let mut study = recipe(
                part,
                &built,
                [
                    "left",
                    "right",
                    "bottom",
                    "top",
                    "200",
                    "293.15",
                    "insulated",
                    "2",
                    "60",
                    level,
                ]
                .map(str::to_owned),
            )
            .unwrap();
            study.occurrence = Some(slot.to_string());
            apply(&mut s, study.edit().unwrap());
            run(&mut s, part).unwrap();
            let report = result(&s, part, &history).unwrap();
            assert!(report.contains(", -200.0000, "), "{report}");
            let (field, _) = resolved(&s, part, &history).unwrap();
            let n = if level == "0" { 4 } else { 8 };
            assert_eq!(field.grid, [n, n / 4, n / 4]);
            for (i, mm) in field.displacement_mm.iter().enumerate() {
                let expected = 0.010 * ((i % n) as f64 + 0.5) / n as f64;
                assert!((mm - expected).abs() <= expected * 0.001);
            }
            assert!(
                field
                    .temperatures_k
                    .iter()
                    .all(|k| (k - 293.15 - 1.2).abs() < 0.0012)
            );
            assert_eq!(field.regions[&study.faces[1]].len(), (n / 4).pow(2));
            for expected in ["0.010000 mm", "-200.000 N", "1.200000 K", "120.000000 J"] {
                assert!(report.contains(expected), "{report}");
            }
        }
        let before = result(&s, part, &history).unwrap();
        let original = s.bytes_of(&paths(part).unwrap()[1]).unwrap().to_vec();
        let outstanding = prepare(&s, part).unwrap();
        let mut missing = history.clone();
        let r = saved(&s, part).unwrap();
        let support = parse_reference(&r.faces[0]).unwrap();
        let _ = cad::remove_reference(&mut missing, &support);
        apply(
            &mut s,
            Edit::Part {
                path: part.into(),
                features: missing.to_json(),
            },
        );
        assert!(result(&s, part, &missing).is_err());
        assert!(outstanding().unwrap().stage(&mut s).is_err());
        assert!(run(&mut s, part).unwrap_err().contains("Unresolved"));
        s.undo().unwrap();
        run(&mut s, part).unwrap();
        assert_eq!(result(&s, part, &history).unwrap(), before);
        assert_eq!(
            s.bytes_of(&paths(part).unwrap()[1]),
            Some(original.as_slice())
        );

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Mount.ailuros");
        s.save_revision(&file, Expectation::absent())
            .unwrap()
            .receipt()
            .unwrap();
        let mut a = Archive::open_path(&file).unwrap();
        let (s, _) = Session::open(&mut a, Limits::DEFAULT).unwrap();
        assert_eq!(result(&s, part, &history).unwrap(), before);
        let mut unsupported = saved(&s, part).unwrap();
        let m = material_frame(&s, part, &built).unwrap().0;
        let mut oriented = m.clone();
        oriented.direct("youngs_modulus", [1., 0., 0.]).unwrap();
        assert!(
            solve_oriented(&unsupported, &built, &oriented, String::new(), [0., 1., 0.]).is_err()
        );
        let mut large = saved(&s, part).unwrap();
        large.refinement = 8;
        assert!(settings(&large).is_err());
        unsupported.faces[0].clear();
        assert!(
            solve(&unsupported, &built, &m, String::new())
                .err()
                .unwrap()
                .contains("Free motion")
        );
        unsupported.force_n = None;
        unsupported.start_k = 329.9;
        assert!(solve(&unsupported, &built, &m, String::new()).is_err());

        // A point source heats only the matching face. Its integral is still
        // 2 W × 60 s. A changed motion recipe must invalidate this input.
        use crate::driver::ailuros_project::studies::{Key, Point};
        let mut s = s;
        let key = Key::new("motion", "bench").unwrap();
        apply(&mut s, key.edit(&200u32).unwrap());
        let mut at = built.solid.extent_mm.map(|[lo, hi]| (hi + lo) / 2.);
        let point = |at| Point {
            site: "motor".into(),
            occurrence: slot.to_string(),
            at_ns: 510,
            at_mm: built.assembly_mm(at),
            force_n: None,
            moment_nm: None,
            loss_w: Some(2.),
        };
        at[2] = built.solid.extent_mm[2][1];
        let read = key.inputs(&s, [part.into()]).unwrap();
        key.produce(read, "location control/1", (), vec![point(at)])
            .unwrap()
            .stage(&mut s)
            .unwrap();
        let mut linked = saved(&s, part).unwrap();
        linked.loss = Some(Pick::parse("motion bench motor 510").unwrap());
        linked.source_face = "bottom".into();
        assert!(sites::read(&s, &built, &linked, &mut Inputs::default()).is_err());
        linked.source_face = "top".into();
        apply(&mut s, linked.edit().unwrap());
        run(&mut s, part).unwrap();
        let (field, _) = resolved(&s, part, &history).unwrap();
        let t = &field.temperatures_k;
        assert!(t[0] < *t.last().unwrap());
        assert!((Slab::mean(t) - 294.35).abs() < 1e-6);
        apply(&mut s, key.edit(&201u32).unwrap());
        assert!(result(&s, part, &history).is_err());
        assert!(run(&mut s, part).is_err());
    }
}
