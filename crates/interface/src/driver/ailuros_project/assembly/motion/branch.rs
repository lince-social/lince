//! A simulation fork uses the same mounting frames and wheel contacts. The
//! project design and the physical service ledger are never edited here.
use super::*;
use lince_scene::doc::mount::MateKind;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Branch {
    pub parent: String,
    pub step: usize,
    pub digest: String,
    pub side: usize,
    pub replacement: String,
    pub designs: BTreeMap<String, String>,
    pub time_ns: u64,
    pub base: Pose2,
    pub ground: Pose2,
    pub previous_loads: [f64; 3],
    pub joints: Vec<f64>,
}
impl Branch {
    pub fn text(&self) -> String {
        format!(
            "{} {} {} off {}",
            self.parent,
            self.step,
            if self.side == 0 { "left" } else { "right" },
            self.replacement
        )
    }
}
pub(super) fn read(
    s: &Session,
    c: &Config,
    row: &str,
    inputs: &mut Inputs,
) -> Result<Option<Branch>, String> {
    if row.trim().is_empty() {
        return Ok(None);
    }
    let words = row.split_whitespace().collect::<Vec<_>>();
    let [id, at, side, "off", design] = words.as_slice() else {
        return Err("Give parent, step, left or right, off, and measured or a design path".into());
    };
    let k = key(id)?;
    let side = match *side {
        "left" => 0,
        "right" => 1,
        _ => return Err("Choose the left or right pod".into()),
    };
    let t = trace(s, id, inputs)?;
    let old = k.read::<Config>(s)?;
    let step = index(&t, at)?;
    let stopped = &t.samples[step];
    if step == 0 || !stopped.at_rest || stopped.shafts.iter().any(|d| d.powered) {
        return Err("Stop all wheels and joints, switch off every drive and hold for a full step before swapping".into());
    }
    if let Some(j) = stopped.joints.iter().find(|j| {
        j.free_rotation_rad > 1e-7 || j.free_translation_m.iter().any(|v| v.abs() > 1e-7)
    }) {
        return Err(format!(
            "Return mate {} to its locating pose before swapping. Free motion cannot be restored by a single travel setting",
            j.mate + 1
        ));
    }
    let ground = stopped
        .contact
        .filter(|p| p.stopped && !p.separated.contains(&true))
        .ok_or("Wait for the chassis to stop on all three contacts")?;
    if old.contacts != c.contacts
        || old.chassis != c.chassis
        || old.radius_mm != c.radius_mm
        || c.floor != old.floor
    {
        return Err(
            "Keep the parent wheel frames, chassis, radius and ground for a pod swap".into(),
        );
    }
    let pod = &c.contacts[side].slot;
    if *pod == c.chassis || *pod == c.contacts[1 - side].slot || *pod == c.contacts[2].slot {
        return Err("Select a separate drive pod occurrence".into());
    }
    let within = |m: &mass::Measurement| m.slot.split('/').next() == Some(pod.as_str());
    let unchanged = old
        .measured
        .iter()
        .filter(|m| !within(m))
        .eq(c.measured.iter().filter(|m| !within(m)));
    if !unchanged {
        return Err("Only the selected pod can change during a swap".into());
    }
    let mut designs = old
        .branch
        .as_ref()
        .map(|b| b.designs.clone())
        .unwrap_or_default();
    if *design == "measured" {
        let weight = c.measured.iter().find(|v| &v.slot == pod).ok_or(
            "Give the replacement pod mass, centre, inertia and evidence in Measured bodies",
        )?;
        if let Some(last) = old.measured.iter().find(|v| &v.slot == pod)
            && last.kg == weight.kg
            && last.centre_mm == weight.centre_mm
            && last.inertia == weight.inertia
        {
            return Err("The pod's mass properties did not change".into());
        }
    } else {
        let base = snapshot(s)?;
        let original = base
            .members
            .iter()
            .find(|m| m.slot.to_string() == *pod)
            .ok_or("The selected pod has gone")?;
        if *design == designs.get(pod).unwrap_or(&original.design) {
            return Err("Select a different replacement design".into());
        }
        if old
            .measured
            .iter()
            .any(|m| within(m) && c.measured.contains(m))
        {
            return Err("Remove the old pod measurement or give the new pod's evidence".into());
        }
        model::design(&s.project().0, s.generation().0, s, design)?;
        designs.insert(pod.clone(), design.to_string());
    }
    Ok(Some(Branch {
        parent: k.id.clone(),
        step,
        digest: s.sources()[&k.output()].digest.clone(),
        side,
        replacement: design.to_string(),
        designs,
        time_ns: stopped.at_ns,
        base: stopped.pose,
        ground: ground.pose,
        previous_loads: stopped.normal_n,
        joints: stopped.joints.iter().map(|j| j.q).collect(),
    }))
}

pub(super) fn geometry(
    s: &Session,
    c: &Config,
    inputs: &mut Inputs,
) -> Result<handoff::MotionInput, String> {
    let Some(b) = &c.branch else {
        return snapshot(s);
    };
    if read(s, c, &b.text(), inputs)?.as_ref() != Some(b) {
        return Err("Parent motion changed. Review and save the branch again".into());
    }
    let doc = s.scene();
    let root = model::assembly(doc)?.ok_or("Missing assembly")?;
    if b.joints.len() != doc.placements[&root].mates.len() {
        return Err("Parent mate set changed".into());
    }
    let mut travel = Travel::new();
    for (i, q) in b.joints.iter().enumerate() {
        let Ok(j) = model::joint(doc, root, i + 1) else {
            continue;
        };
        let amount = match j.kind {
            MateKind::Revolute => q.to_degrees(),
            MateKind::Prismatic | MateKind::Cylindrical => *q,
            _ => {
                return Err(format!(
                    "Return multi-axis mate {} to its locating pose before service",
                    i + 1
                ));
            }
        };
        let (value, _) = j.held(amount);
        if (amount - value).abs() > 1e-7 {
            return Err(format!("Mate {} stopped outside its travel. Refine the parent study", i + 1));
        }
        travel.insert(j.key, value);
    }
    let mut scene = scene_of(
        s,
        &model::designs(&s.project().0, s.generation().0, s),
        &travel,
    )?;
    // A different design can reuse a slot under the same mount and contact
    // interface. Measure its geometry afresh, including nested leaves.
    for (id, name) in &b.designs {
        let member = scene
            .members
            .iter_mut()
            .find(|m| m.slot.to_string() == *id)
            .ok_or("Missing replacement slot")?;
        scene.designs.insert(
            name.clone(),
            model::design(&s.project().0, s.generation().0, s, name)?,
        );
        member.design = name.clone();
    }
    let poses = model::poses(doc, root, &travel)?;
    scene.boxes = model::world_boxes(&scene.members, &poses, &scene.designs);
    let plan = routing::read(s)?;
    let (intervals, kinematics) = handoff::inspect(doc, &scene, &travel, &plan)?;
    handoff::apply_limits(doc, &mut scene, &travel, &plan)?;
    Ok(handoff::MotionInput {
        root,
        members: scene.members,
        boxes: scene.boxes,
        poses,
        intervals,
        kinematics,
    })
}
pub(super) fn shift(a: &mut Assembly, c: &Config) -> String {
    let Some(b) = &c.branch else {
        return String::new();
    };
    for (joint, &q) in a.constraints.iter_mut().zip(&b.joints) {
        joint.limits = joint.limits.map(|(lo, hi)| (lo - q, hi - q));
        if matches!(joint.kind, study::MateKind::Prismatic | study::MateKind::Cylindrical) {
            joint.anchor_a.origin_m = joint.anchor_b.origin_m;
        }
    }
    format!(
        "Power off · branched from {} at {} ns · {} pod {} · times from restart · parent loads {:.6?} N · mounting frames retained",
        b.parent,
        b.time_ns,
        ["left", "right"][b.side],
        b.replacement,
        b.previous_loads
    )
}
pub(super) fn readings(c: &Config, rig: &Mechanism) -> Result<Vec<spatial::Reading>, String> {
    let mut joints = rig.readings()?;
    if let Some(b) = &c.branch {
        for (j, q) in joints.iter_mut().zip(&b.joints) {
            j.q += q;
        }
    }
    Ok(joints)
}
