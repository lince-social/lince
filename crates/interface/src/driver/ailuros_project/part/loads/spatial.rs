//! Selected-part elasticity. References are saved as feature identities, so
//! reusing a friendly face name never retargets a deleted support on reload.
use super::super::super::studies::{
    Field as ResultField, Key,
    forms::{self, Study},
    jobs::Job,
};
use super::*;
use lince_world::elasticity::selected::{self, Field, Fixture, Problem, Quality};

struct Spatial(Rc<Editor>);

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub part: String,
    faces: [String; 2],
    load: [f64; 3],
    fixture: Fixture,
    pub frame: Option<String>,
    reaction: Option<Pick>,
    at_k: f64,
    refinement: u8,
}

pub(super) fn geometry(s: &Session, part: &str) -> Result<Built, String> {
    if !library::valid_region(part) {
        return Err("Choose a mechanical part path".into());
    }
    let h = cad::from_json(s.bytes_of(part).ok_or_else(|| format!("Missing {part}"))?)
        .map_err(|e| e.to_string())?;
    cad::rebuild(&h).map_err(|e| cad::describe(&e))
}

pub(super) fn reference(b: &Built, face: &str) -> Result<String, String> {
    let found = b
        .references
        .iter()
        .filter(|r| r.role == "face" && (r.to_string() == face || r.tag == face))
        .collect::<Vec<_>>();
    match found.as_slice() {
        [id] => Ok(id.to_string()),
        [] => Err(format!("Review missing face {face}")),
        _ => Err(format!("More than one {face}. Enter the feature reference")),
    }
}

fn problem(c: &Config) -> Result<Problem, String> {
    let face = |i: usize, role: &str| -> Result<Region, String> {
        Ok(Region {
            name: role.into(),
            reference: parse_reference(&c.faces[i]).map_err(|e| e.to_string())?,
        })
    };
    Ok(Problem {
        support: face(0, "support")?,
        loaded: face(1, "load")?,
        force_n: c.load,
        fixture: c.fixture.clone(),
        at_k: c.at_k,
        settings: StudySettings {
            refinement: c.refinement,
            ..StudySettings::default()
        },
    })
}

fn mesh_report(q: &Quality) -> String {
    format!(
        "grid {:?} · pitch {:.4?} mm · aspect {:.3} · Jacobian {:.6} mm³ · volume {:.3} mm³ · {} held on {} nodes · {} carries load on {} nodes over {:.4} mm²",
        q.grid,
        q.pitch_mm,
        q.aspect,
        q.jacobian_mm3,
        q.volume_mm3,
        q.support.reference,
        q.support.weights.len(),
        q.loaded.reference,
        q.loaded.weights.len(),
        q.loaded.area_mm2
    )
}

fn parse(
    s: &Session,
    part: String,
    [hold, load, force, temp, level]: [String; 5],
) -> Result<Config, String> {
    let b = geometry(s, &part)?;
    let c = Config {
        part,
        faces: [reference(&b, &hold)?, reference(&b, &load)?],
        load: forms::vector(&force)?,
        fixture: Fixture::default(),
        frame: None,
        reaction: None,
        at_k: forms::positive(&temp)?,
        refinement: level.parse().map_err(|_| "Choose refinement 0, 1 or 2")?,
    };
    let m = material_frame(s, &c.part, &b)?.0;
    selected::inspect(&b, &m, &problem(&c)?)?;
    Ok(c)
}

pub(super) fn orientation(s: &Session, c: &Config) -> Result<[f64; 4], String> {
    let Some(slot) = &c.frame else {
        return Ok([0., 0., 0., 1.]);
    };
    let member = member(s, slot)?;
    if member.design != c.part {
        return Err("The selected occurrence holds another design".into());
    }
    let root = model::assembly(s.scene())?.ok_or("Missing assembly")?;
    let poses = model::poses(s.scene(), root, &model::Travel::new())?;
    Ok(poses
        .get(&member.slot)
        .ok_or("Unsolved occurrence")?
        .rotation)
}

fn conditions(s: &Session, c: &Config, read: &mut Inputs) -> Result<Problem, String> {
    let mut p = problem(c)?;
    let [x, y, z, w] = orientation(s, c)?;
    let local = |v| lince_scene::doc::rotate([-x, -y, -z, w], v);
    if c.frame.is_some() {
        read.add(s, lince_ailuros_project::scene::PATH)?;
    }
    p.fixture.gravity_m_s2 = local(c.fixture.gravity_m_s2);
    p.force_n = local(c.load);
    if let Some(pick) = &c.reaction {
        if c.load != [0.; 3] {
            return Err("Use one motion reaction or a manual face force".into());
        }
        let point = pick.resolve(s, read)?;
        if Some(&point.occurrence) != c.frame.as_ref() {
            return Err(format!(
                "Select the reaction occurrence {}",
                point.occurrence
            ));
        }
        p.fixture.point_mm = Some(point.at_mm);
        p.fixture.couple_nm = point.moment_nm.ok_or("This reaction has no reported moment")?;
        p.force_n = point.force_n.ok_or("This sample has no force")?;
    }
    p.fixture.check()?;
    Ok(p)
}

fn freeze(s: &Session, key: Key, c: Config) -> Result<Job, String> {
    let b = geometry(s, &c.part)?;
    let (m, _, assignment) = material_frame(s, &c.part, &b)?;
    let mut inputs = key.inputs(s, [c.part.clone(), library::PATH.into()])?;
    let p = conditions(s, &c, &mut inputs)?;
    if assignment != c.part {
        inputs.add(s, materials::layups::PATH)?;
    }
    Ok(Box::new(move || {
        let result = selected::solve(&b, &m, &p)?;
        use lince_ailuros_project::study::portable::{Calculation, Details};
        use serde_json::json;
        let q=&result.mesh;
        let calculation = Calculation::new("Hex8 static elasticity",true,Details{
            settings:json!({"temperature_k":p.at_k,"refinement":p.settings.refinement,
                "max_elements":p.settings.max_elements,"max_wall_ms":p.settings.max_wall_ms,"modes":p.fixture.modes}),
            mesh:json!({"origin_mm":q.origin_mm,"grid":q.grid,"pitch_mm":q.pitch_mm,
                "aspect":q.aspect,"jacobian_mm3":q.jacobian_mm3,"volume_mm3":q.volume_mm3,
                "geometry":q.geometry_hash,"material":q.material_hash,"settings":q.settings_hash}),
            boundaries:json!({"support":q.support,"loaded_face":q.loaded,"occurrence":c.frame}),
            loads:json!({"force_n":p.force_n,"couple_nm":p.fixture.couple_nm,
                "point_mm":p.fixture.point_mm,"gravity_m_s2":p.fixture.gravity_m_s2}),
            contact:json!({"stiffness_n_mm":p.fixture.stiffness_n_mm,"seated_friction":p.fixture.seated_friction,
                "fixture":if p.fixture.stiffness_n_mm.is_some() {"distributed springs"}else{"rigid clamp"},
                "interface":if p.fixture.seated_friction.is_some() {"compression and stick"}else{"bonded"}}),
            time:json!({"static":true}),
            errors:json!({"relative_equilibrium_residual":result.residual,
                "limit":p.settings.tolerance,"estimate":"equilibrium residual only"}),
        });
        key.computed(inputs, selected::SOLVER, result, Vec::new(),calculation)
    }))
}

fn describe(f: &Field, query: &str) -> Result<String, String> {
    let q = &f.mesh;
    if q.grid.contains(&0) || q.grid.iter().any(|v| *v > 128) {
        return Err("Invalid saved grid".into());
    }
    if let Some(rest) = query.strip_prefix("mode ") {
        let (order, node) = rest
            .split_once(' ')
            .ok_or("Use mode 1 0 for the first mode at node 0")?;
        let mode = order
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| f.modes.get(i))
            .ok_or("Choose a saved mode, starting at 1")?;
        let i = node.parse::<usize>().map_err(|_| "Give a node index")?;
        let x = mode.shape.get(i).ok_or("Node outside the mesh")?;
        return Ok(format!(
            "Mode {order} · {:.6} Hz · node {i} · part axes {x:.6?} relative to peak · residual {:.2e}",
            mode.frequency_hz, mode.residual
        ));
    }
    let i = query
        .strip_prefix("node ")
        .or_else(|| query.strip_prefix("cell "))
        .unwrap_or(query)
        .trim()
        .parse::<usize>()
        .map_err(|_| "Inspect node N or cell N, starting with 0")?;
    let detail = if query.starts_with("node ") {
        let d = f.displacement_mm.get(i).ok_or("Node outside the mesh")?;
        let [nx, ny, _] = q.grid.map(|n| n + 1);
        let pos = [i % nx, (i / nx) % ny, i / nx / ny];
        let at = [0, 1, 2].map(|a| q.origin_mm[a] + pos[a] as f64 * q.pitch_mm[a]);
        let reaction = f
            .support_n
            .get(&i)
            .map(|v| format!(" · reaction {v:.6?} N"))
            .unwrap_or_default();
        format!("node {i} at {at:.4?} mm · displacement {d:.7?} mm{reaction}")
    } else {
        let stress = f
            .cell_stress_pa
            .get(i)
            .ok_or("Cell outside the mesh")?
            .map(|x| x * 1e-6);
        let [x, y, _] = q.grid;
        if x == 0 || y == 0 || x > 128 || y > 8 {
            return Err("Invalid saved grid".into());
        }
        let pos = [i % x, (i / x) % y, i / x / y];
        let at = [0, 1, 2].map(|a| q.origin_mm[a] + (pos[a] as f64 + 0.5) * q.pitch_mm[a]);
        let faces = [&q.support, &q.loaded]
            .into_iter()
            .filter(|s| s.cells.contains(&(i as u32)))
            .map(|s| s.reference.clone())
            .collect::<Vec<_>>();
        let strain = f.cell_strain.get(i).ok_or("Missing strain tensor")?;
        format!(
            "cell {i} at {at:.4?} mm · {} · stress xx yy zz xy yz xz {stress:.6?} MPa · strain {strain:.7?} with engineering shear",
            faces.join(", ")
        )
    };
    let modes = f
        .modes
        .iter()
        .map(|m| format!("{:.3}", m.frequency_hz))
        .collect::<Vec<_>>();
    let modal = if modes.is_empty() {
        String::new()
    } else {
        format!(" · undamped modes {} Hz", modes.join(", "))
    };
    Ok(format!(
        "{} · part axes · {:.6} kg · rigid reference {:.6?} mm · loaded displacement {:.6?} mm · reaction {:.5?} N · energy {:.6e} J · residual {:.3e}{modal} · {detail}",
        mesh_report(q),
        f.mass_kg,
        f.rigid_mm,
        f.mean_loaded_mm,
        f.reaction_n,
        f.energy_j,
        f.residual
    ))
}

impl Study<12> for Spatial {
    type Config = Config;
    type Output = Field;
    const KIND: &'static str = "elastic";
    const TITLE: &'static str = "Spatial support";
    fn parse(
        &self,
        shared: &Shared,
        [
            path,
            hold,
            load,
            force,
            temp,
            level,
            stiffness,
            friction,
            gravity,
            modes,
            frame,
            reaction,
        ]: [String; 12],
    ) -> Result<Config, String> {
        let part = if path.is_empty() {
            current(shared, &self.0)
                .ok_or("Open a part or give its path")?
                .0
        } else {
            path
        };
        let s = shared.session.borrow();
        let mut c = parse(
            &s,
            part,
            [
                hold,
                load,
                if force.is_empty() && !reaction.is_empty() {
                    "0,0,0".into()
                } else {
                    force
                },
                temp,
                level,
            ],
        )?;
        c.fixture = Fixture {
            stiffness_n_mm: (stiffness != "rigid")
                .then(|| forms::vector(&stiffness))
                .transpose()?,
            seated_friction: (friction != "bonded")
                .then(|| forms::number(&friction))
                .transpose()?,
            gravity_m_s2: forms::vector(&gravity)?,
            modes: modes
                .parse()
                .map_err(|_| "Give a mode count from 0 to 12")?,
            ..Default::default()
        };
        c.frame = (!frame.is_empty())
            .then(|| occurrence_input(&s, &frame))
            .transpose()?;
        c.reaction = (!reaction.is_empty())
            .then(|| Pick::parse(&reaction))
            .transpose()?;
        conditions(&s, &c, &mut Inputs::default())?;
        Ok(c)
    }
    fn fields(&self, c: &Config) -> [String; 12] {
        [
            c.part.clone(),
            c.faces[0].clone(),
            c.faces[1].clone(),
            forms::list(c.load),
            c.at_k.to_string(),
            c.refinement.to_string(),
            c.fixture
                .stiffness_n_mm
                .map(forms::list)
                .unwrap_or_else(|| "rigid".into()),
            c.fixture
                .seated_friction
                .map(|mu| mu.to_string())
                .unwrap_or_else(|| "bonded".into()),
            forms::list(c.fixture.gravity_m_s2),
            c.fixture.modes.to_string(),
            c.frame.clone().unwrap_or_default(),
            c.reaction.as_ref().map(Pick::text).unwrap_or_default(),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, c: Config) -> Result<Job, String> {
        freeze(s, key, c)
    }
    fn inspect(
        &self,
        s: &Session,
        c: &Config,
        field: &ResultField<Field>,
        query: &str,
    ) -> Result<String, String> {
        if field.producer != selected::SOLVER {
            return Err("Different element version. Run the support study again".into());
        }
        let q = orientation(s, c)?;
        let detail = describe(&field.data, query)?;
        let global = if let Some(slot) = &c.frame {
            let number = member(s, slot)?.number;
            format!(
                " · occurrence #{number} [{slot}] in assembly axes · displacement {:.6?} mm · reaction {:.5?} N",
                lince_scene::doc::rotate(q, field.data.mean_loaded_mm),
                lince_scene::doc::rotate(q, field.data.reaction_n)
            )
        } else {
            String::new()
        };
        Ok(format!("{} · {detail}{global}", c.part))
    }
}

pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>, editor: &Rc<Editor>) {
    let form = forms::panel(
        w,
        body,
        view,
        Spatial(editor.clone()),
        &[
            "Use the open prism or give its path. Assign isotropic youngs_modulus, poisson_ratio in 1 and density. Use left, right, front, back, bottom or top, or a full reference.",
            "Enter total force and gravity as x,y,z. Give an occurrence number or slot for assembly axes or leave it blank for part axes. A reaction sample replaces manual force and uses the same site and time fields as Loads and heat.",
            "Use rigid or three total spring stiffnesses in N/mm along part axes. For contact enter bonded or a friction coefficient to check compression and sticking at each support node.",
            "Inspect node N for displacement, cell N for stress and strain, or mode 1 N for the first shape at node N. Node and cell indices start at 0, x first. Modes use lumped masses at refinement 0 or 1.",
        ],
        [
            ("Spatial part", "", 175.),
            ("Spatial load held face", "left", 115.),
            ("Traction face", "right", 115.),
            ("Face force N", "", 130.),
            ("Spatial K", "293.15", 90.),
            ("Brick refinement", "0", 80.),
            ("Fastening N/mm", "rigid", 145.),
            ("Seat contact", "bonded", 95.),
            ("Gravity m/s²", "0,0,0", 135.),
            ("Mode count", "0", 70.),
            ("Support occurrence", "", 190.),
            ("Support reaction sample", "", 210.),
        ],
        "cell 0",
    );
    let (v, ed) = (view.clone(), editor.clone());
    look::button(w, form.section, "Inspect support mesh", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let report = || -> Result<String, String> {
            let c = Spatial(ed.clone()).parse(
                &shared,
                form.entries
                    .map(|i| look::field_text(w, i).trim().to_owned()),
            )?;
            let s = shared.session.borrow();
            let b = geometry(&s, &c.part)?;
            let m = material_frame(&s, &c.part, &b)?.0;
            Ok(mesh_report(&selected::inspect(&b, &m, &problem(&c)?)?))
        };
        let text = report().unwrap_or_else(|e| e);
        v.say(w, text)
    });
}

#[cfg(test)]
mod tests {
    use super::super::tests::{PART, apply, project};
    use super::*;
    #[test]
    fn selected_bricks_keep_the_loaded_face() {
        let (mut s, mut h, _) = project();
        let cfg = parse(
            &s,
            PART.into(),
            ["left", "right", "200,0,0", "293.15", "1"].map(str::to_owned),
        )
        .unwrap();
        let key = Key::new("elastic", "post").unwrap();
        apply(&mut s, key.edit(&cfg).unwrap());
        let job = freeze(&s, key.clone(), cfg).unwrap();
        job().unwrap().stage(&mut s).unwrap();
        let field = key.result::<Field>(&s).unwrap().data;
        assert_eq!(field.mesh.grid, [8, 2, 2]);
        assert!((field.mesh.jacobian_mm3 - 4000. / (32. * 8.)).abs() < 1e-10);
        assert!((field.mean_loaded_mm[0] - 0.01).abs() < 1e-7);
        assert!((field.reaction_n[0] + 200.).abs() < 1e-5);
        assert!((field.energy_j - 0.001).abs() < 1e-8);
        assert!(
            field
                .cell_stress_pa
                .iter()
                .all(|stress| (stress[0] - 5e6).abs() < 1.)
        );
        assert!(describe(&field, "node 9000").is_err());
        let c = key.read::<Config>(&s).unwrap();
        let face = parse_reference(&c.faces[1]).unwrap();
        let _ = cad::remove_reference(&mut h, &face);
        apply(
            &mut s,
            Edit::Part {
                path: PART.into(),
                features: h.to_json(),
            },
        );
        assert!(key.result::<Field>(&s).is_err());
        let error = freeze(&s, key, c).unwrap()().err().unwrap();
        assert!(error.contains("Review load"), "{error}");
    }

    #[test]
    fn joint_compliance_and_gravity() {
        let (mut s, _, _) = project();
        let mut cfg = parse(
            &s,
            PART.into(),
            ["left", "right", "-200,0,0", "293.15", "0"].map(str::to_owned),
        )
        .unwrap();
        cfg.fixture.stiffness_n_mm = Some([10000.; 3]);
        cfg.fixture.seated_friction = Some(0.3);
        cfg.fixture.modes = 4;
        let key = Key::new("elastic", "spring").unwrap();
        apply(&mut s, key.edit(&cfg).unwrap());
        freeze(&s, key.clone(), cfg).unwrap()()
            .unwrap()
            .stage(&mut s)
            .unwrap();
        let f = key.result::<Field>(&s).unwrap().data;
        // Force / K = 0.020 mm support travel in series with 0.010 mm axial.
        assert!((f.rigid_mm[0] + 0.01).abs() < 1e-7);
        assert!((f.mean_loaded_mm[0] + 0.03).abs() < 1e-7);
        assert!((f.cell_strain[0][0] + 0.0001).abs() < 1e-9);
        assert_eq!(f.modes.len(), 4);
        assert!(
            f.modes
                .windows(2)
                .all(|m| m[0].frequency_hz > 0. && m[1].frequency_hz >= m[0].frequency_hz)
        );
        // A rigid translation is an admissible trial mode for the compliant base.
        assert!(f.modes[0].frequency_hz <= (1e7f64 / 0.01).sqrt() / std::f64::consts::TAU);
        assert!(describe(&f, "mode 1 2").is_ok());
        let mut cfg = key.read::<Config>(&s).unwrap();
        cfg.load[0] = 200.;
        apply(&mut s, key.edit(&cfg).unwrap());
        assert!(
            freeze(&s, key.clone(), cfg).unwrap()()
                .err()
                .unwrap()
                .contains("separate")
        );
        let mut cfg = key.read::<Config>(&s).unwrap();
        cfg.load = [0.; 3];
        cfg.fixture = Fixture {
            gravity_m_s2: [0., 0., -9.81],
            ..Default::default()
        };
        apply(&mut s, key.edit(&cfg).unwrap());
        freeze(&s, key.clone(), cfg).unwrap()()
            .unwrap()
            .stage(&mut s)
            .unwrap();
        let f = key.result::<Field>(&s).unwrap().data;
        assert!((f.reaction_n[2] - 0.0981).abs() < 1e-8);
    }
}

pub(in crate::driver::ailuros_project) fn repeat(
    s: &Session, key: &Key,
) -> Result<(&'static str, Job), String> {
    let job = freeze(s,key.clone(),key.read(s)?)?;
    Ok((selected::SOLVER, job))
}
