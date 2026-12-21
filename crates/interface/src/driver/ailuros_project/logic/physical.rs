//! Optional handoff from a measured Logic study and exhaustive verification.
//! A purchased implementation remains selected during a chip study.
mod geometry;
mod jobs;
mod library;
mod package;
mod verification;
#[cfg(test)]
mod reference;
use super::*;
use external::{Receipt, path};
use lince_ailuros_project::objects::{Discipline, ObjectRef};
use lince_ailuros_project::silicon::{
    self as chip, Selection, Versions,
    clock::Clock,
    gates::{self, Library, Origin, Plan},
    process::{Process, View},
};
use lince_content::reactive::RtExt;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Case {
    measured: String,
    verified: String,
    reason: String,
}
struct Proof {
    host: ObjectRef,
    inputs: Inputs,
    origins: [Origin; 3],
    context: String,
}
impl Case {
    fn check(&self, s: &Session) -> Result<Proof, String> {
        campaign::label("reason for trying a custom chip", &self.reason)?;
        let key = Key::new(Native::KIND, &self.verified)?;
        let all = key.read::<Spec>(s)?;
        let mut inputs = key.inputs(s, [])?;
        let baseline = Key::new(Native::KIND, &self.measured)?;
        let tile = baseline.read::<Spec>(s)?;
        if all.mode != "all"
            || all.tolerance != 0
            || tile.mode != "measured"
            || all.host != tile.host
            || all.source != tile.source
            || all.ports != tile.ports
            || all.pins != tile.pins
            || all.module != tile.module
            || all.slot != tile.slot
            || all.top != tile.top
            || all.boundary != tile.boundary
        {
            return Err("Use all and measured studies of the same kernel, host, energy boundary and connected module.".into());
        }
        all.paths(s, &mut inputs)?;
        let context = tile.paths(s, &mut inputs)?;
        for (k, c) in [(&key, &all), (&baseline, &tile)] {
            let result = k.result::<Analysis>(s)?;
            inputs.add(s, &k.path())?;
            inputs.add(s, &k.output())?;
            inputs.include(&result.inputs)?;
            if result.data.report.failed != 0 || result.data.report.vectors != c.vectors(s)? {
                return Err(format!(
                    "Resolve or refresh the native comparison for {}.",
                    k.id
                ));
            }
        }
        for phase in ["icarus", "registered"] {
            Receipt::read(s, &key.id, phase)?.carry(s, &mut inputs)?
        }
        let source = design(s, &all.source)?;
        let wrapper = implementation::listing(&all, &source, true)?;
        if s.bytes_of(&path(&key.id, "registered.sv.txt")) != Some(wrapper.as_slice()) {
            return Err("Verify the current registered block and its one-edge latency.".into());
        }
        let d = Design::parse(&source, &all.top)?;
        let mut origins = vec![];
        for name in &all.ports {
            let sig = &d.signals()[d.id(name)?];
            origins.push(Origin {
                source: all.source.clone(),
                operation: sig.operation.unwrap_or(sig.declaration),
                signal: name.clone(),
            })
        }
        let origins = origins.try_into().map_err(|_| "Choose a pixel kernel.")?;
        // Both paths have checked the observation's installation interval.
        // Recover that host by identity even if the IDE selected the testbench.
        let slot = s
            .scene()
            .installed_at(&tile.host)
            .ok_or_else(|| format!("Keep the observed unit {} fitted.", tile.host))?;
        let host = ObjectRef::new(
            s.project().clone(),
            Vec::new(),
            Discipline::Assembly,
            ObjectKey::Placement(slot),
        )
        .map_err(|e| e.to_string())?;
        Ok(Proof {
            host,
            inputs,
            origins,
            context: format!("{context}\nReason to study a chip · {}", self.reason),
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct StudyConfig {
    case: Case,
    choice: Selection,
}
#[derive(Debug, Serialize, Deserialize)]
struct Mapping {
    plan: Plan,
    context: String,
    pairs: usize,
}
struct Physical;
fn source(s: &Session, path: &str) -> Result<Vec<u8>, String> {
    Ok(chip::text(s, path)?.as_bytes().to_vec())
}
fn report(
    s: &Session,
    f: forms::Form<9>,
    w: &mut World,
) -> Result<(Key, StudyConfig, Field<Mapping>), String> {
    let key = Key::new(Physical::KIND, &string(w, f.id))?;
    let c = key.read(s)?;
    let r = key.result(s)?;
    Ok((key, c, r))
}
impl Study<9> for Physical {
    type Config = StudyConfig;
    type Output = Mapping;
    const TITLE: &'static str = "Physical design";
    const KIND: &'static str = "physical";
    const BUDGET_MS: u64 = 30000;
    fn parse(
        &self,
        _: &Shared,
        [
            measured,
            verified,
            reason,
            process,
            views,
            corners,
            constraints,
            util,
            aspect,
        ]: [String; 9],
    ) -> Result<StudyConfig, String> {
        let choice = Selection {
            process,
            views: views.split_whitespace().map(str::to_owned).collect(),
            corners: corners.split_whitespace().map(str::to_owned).collect(),
            constraints,
            utilization_percent: util
                .parse()
                .map_err(|_| "Use a percentage for cell area.")?,
            aspect: aspect.parse().map_err(|_| "Use a height/width ratio.")?,
        };
        choice.check()?;
        Ok(StudyConfig {
            case: Case {
                measured,
                verified,
                reason,
            },
            choice,
        })
    }
    fn fields(&self, c: &StudyConfig) -> [String; 9] {
        let p = &c.choice;
        [
            c.case.measured.clone(),
            c.case.verified.clone(),
            c.case.reason.clone(),
            p.process.clone(),
            p.views.iter().cloned().collect::<Vec<_>>().join(" "),
            p.corners.join(" "),
            p.constraints.clone(),
            p.utilization_percent.to_string(),
            p.aspect.to_string(),
        ]
    }
    fn destination(&self, s: &Session, _: &Key, c: &StudyConfig) -> Result<(), String> {
        c.case.check(s).map(|_| ())
    }
    fn prepare(&self, s: &Session, k: Key, c: StudyConfig) -> Result<Job, String> {
        let proof = c.case.check(s)?;
        let mut inputs = k.inputs(s, [])?;
        inputs.include(&proof.inputs)?;
        let kit = Process::read(s, &c.choice.process)?;
        let Versions(tech) = kit.freeze(s, &c.choice, false)?;
        inputs.include(&Inputs(tech))?;
        inputs.add(s, &c.choice.constraints)?;
        let clock = Clock::parse(chip::text(s, &c.choice.constraints)?)?;
        let cells = source(s, &kit.asset(&c.choice, View::Logic)?.member)?;
        Ok(Box::new(move || {
            let library = Library::read(&cells)?;
            let plan = gates::map(library, &c.choice, clock, proof.origins)?;
            let pairs = plan.equivalence()?;
            let code = plan.netlist()?;
            let mut result = k.produce(
                inputs,
                "registered-pixel-map/1",
                Mapping {
                    plan,
                    context: proof.context,
                    pairs,
                },
                vec![],
            )?;
            result.files.push((
                chip::product(&k.id, "layout", "mapped.v")?,
                code.into_bytes(),
            ));
            Ok(result)
        }))
    }
    fn inspect(
        &self,
        s: &Session,
        c: &StudyConfig,
        f: &Field<Mapping>,
        q: &str,
    ) -> Result<String, String> {
        let plan = &f.data.plan;
        let pin = &plan.gates[plan.select(q)?].origin;
        let line = chip::text(s, &pin.source)?
            .lines()
            .nth(pin.operation.saturating_sub(1))
            .ok_or("Source changed.")?;
        Ok(format!(
            "{}\n{} · corners {} · mapped {} pairs · registered output at n+1\n{}\n{} L{} · {}",
            f.data.context,
            c.choice.process,
            c.choice.corners.join(", "),
            f.data.pairs,
            plan.describe(q)?,
            pin.source,
            pin.operation,
            line.trim()
        ))
    }
}
#[derive(Debug, Serialize, Deserialize)]
struct Finding {
    study: String,
    inputs: Inputs,
    gate: String,
    xy_nm: [u32; 2],
    target: Origin,
    details: String,
    note: String,
}
fn finding_path(study: &str, id: &str) -> Result<String, String> {
    campaign::name(id)?;
    chip::product(study, "verification", &format!("finding-{id}.json"))
}
fn read_finding(s: &Session, study: &str, id: &str) -> Result<Finding, String> {
    let path = finding_path(study, id)?;
    let m = s
        .sources()
        .get(&path)
        .ok_or_else(|| format!("No finding at {path}."))?;
    let a: Finding = chip::decode(&m.bytes)?;
    if a.study != study
        || m.role != lince_ailuros_package::Role::Derived
        || m.inputs != a.inputs.paths()
        || m.producer.as_deref() != Some("physical-finding/1")
    {
        return Err("Review the finding's study and input set.".into());
    }
    Ok(a)
}
/// All views of a signal and both kinds of finding use the same gate.
#[derive(Clone, Copy)]
struct FindingFields {
    instance: NodeIdx,
    id: NodeIdx,
    note: NodeIdx,
}

fn attach(
    w: &mut World,
    s: &mut Session,
    f: forms::Form<9>,
    FindingFields { instance, id, note }: FindingFields,
    trace: Option<&verification::Trace>,
) -> Result<String, String> {
    let (k, _, r) = report(s, f, w)?;
    let plan = &r.data.plan;
    let g = plan.focus(&string(w, f.query), &string(w, instance))?;
    let note = string(w, note);
    campaign::label("observation", &note)?;
    let mut inputs = r.inputs.clone();
    inputs.add(s, &k.output())?;
    let (xy_nm, details) = if let Some(t) = trace {
        if t.study != k.id || t.gate.as_deref() != Some(g.name.as_str()) {
            return Err("Select a review finding linked to this exact gate first.".into());
        }
        t.inputs.ensure(s)?;
        inputs.include(&t.inputs)?;
        (t.at, format!("{}\n{}", t.details, plan.describe(&g.name)?))
    } else {
        (
            g.xy_nm,
            format!("Provisional gate position\n{}", plan.describe(&g.name)?),
        )
    };
    let finding = Finding {
        study: k.id,
        inputs,
        gate: g.name.clone(),
        xy_nm,
        target: g.origin.clone(),
        details,
        note,
    };
    let path = finding_path(&finding.study, &string(w, id))?;
    if s.bytes_of(&path).is_some() {
        return Err("Use a new finding name.".into());
    }
    s.stage_derived(
        &path,
        serde_json::to_vec(&finding).map_err(|e| e.to_string())?,
        finding.inputs.paths(),
        "physical-finding/1".into(),
    )
    .map_err(|e| e.to_string())?;
    Ok(format!(
        "Attached {} to {} L{}.",
        finding.gate, finding.target.source, finding.target.operation
    ))
}
fn tools(
    w: &mut World,
    panel: NodeIdx,
    v: &Rc<Castle>,
    f: forms::Form<9>,
    instance: NodeIdx,
) -> FindingFields {
    let row = look::wrap_row(w, panel);
    let edit = v.clone();
    look::button(w, row, "Edit clock constraints", move |w| {
        let file = string(w, f.entries[6]);
        if !file.ends_with(".sdc") {
            return edit.say(w, "Choose an editable .sdc source.");
        }
        match Clock::default().sdc() {
            Ok(starter) => editor::open(w, &edit, &file, &starter),
            Err(e) => edit.say(w, e),
        }
    });
    let edit = v.clone();
    look::button(w, row, "Edit process index", move |w| {
        let id = string(w, f.entries[3]);
        if let Err(e) = campaign::name(&id) {
            return edit.say(w, e);
        }
        let kit = Process {
            id: id.clone(),
            revision: "1".into(),
            assets: Default::default(),
            corners: Default::default(),
        };
        match serde_json::to_string_pretty(&kit) {
            Ok(starter) => editor::open(w, &edit, &Process::path(&id), &starter),
            Err(e) => edit.say(w, e.to_string()),
        }
    });
    show(w, panel, v, "Allowed process views", move |w, s| {
        let kit = Process::read(s, &string(w, f.entries[3]))?;
        Ok(format!(
            "{} · {}\n{}",
            kit.id,
            kit.revision,
            kit.inspect(s, false).join("\n")
        ))
    });
    let [id, note] = fields(
        w,
        panel,
        [
            ("Finding name", "first", 135.),
            ("Timing or geometry note", "", 330.),
        ],
    );
    let row = look::wrap_row(w, panel);
    let notes = FindingFields { instance, id, note };
    show(w, panel, v, "Gate for finding", move |w, s| {
        let (_, _, r) = report(s, f, w)?;
        let g = r
            .data
            .plan
            .focus(&string(w, f.query), &string(w, instance))?;
        Ok(format!(
            "{} · {} → {} · {} L{}",
            g.name,
            g.from.join(", "),
            g.to,
            g.origin.source,
            g.origin.operation
        ))
    });
    action(w, row, v, "Attach provisional map note", move |w, s| {
        attach(w, s, f, notes, None)
    });
    let go = v.clone();
    look::button(w, row, "Return finding to IDE", move |w| {
        let Some(shared) = go.shared(w) else {
            return go.say(w, "Open a project first.");
        };
        let found = (|| -> Result<_, String> {
            let s = shared.session.borrow();
            let study = string(w, f.id);
            let name = string(w, id);
            s.require_current(&finding_path(&study, &name)?)?;
            let a = read_finding(&s, &study, &name)?;
            a.inputs.ensure(&s)?;
            let path = a.target.source.clone();
            let line = design(&s, &path)?
                .lines()
                .nth(a.target.operation.saturating_sub(1))
                .ok_or("Source operation changed.")?
                .trim()
                .to_string();
            Ok((a, path, line))
        })();
        match found {
            Err(e) => go.say(w, e),
            Ok((a, path, line)) => {
                crate::ide::open_tab(
                    w,
                    &members::key(&shared.project, &path),
                    path.rsplit('/').next().unwrap_or(&path),
                );
                go.say(
                    w,
                    format!(
                        "{} L{} · {line}\n{} · {} at {:?} nm",
                        path, a.target.operation, a.note, a.gate, a.xy_nm
                    ),
                )
            }
        }
    });
    show(w, panel, v, "Finding and original path", move |w, s| {
        let a = read_finding(s, &string(w, f.id), &string(w, id))?;
        let state = a.inputs.ensure(s).err().unwrap_or_else(|| "current".into());
        Ok(format!("{} · {state} · {}\n{}", a.study, a.note, a.details))
    });
    notes
}
fn controls(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, case: &Case) {
    let row = look::wrap_row(w, panel);
    let instance = forms::input(w, row, "Instance in query", "", 135.);
    let f = forms::panel_with_selection(
        w,
        panel,
        v,
        Physical,
        &[
            "Map the registered pixel kernel to a selected, authorized cell set. This optional study leaves the purchased computer available.",
            "Enter view keys and corners separated by spaces. Set timing in ns and result load in fF in the editable SDC. The map estimates cell positions and unextracted paths. Inspect critical, a gate name, a signal, a wrapper bit or line=N.",
        ],
        [
            ("Measured logic", &case.measured, 125.),
            ("Exhaustive logic", &case.verified, 125.),
            ("Reason", &case.reason, 295.),
            ("Logic process", "lab", 145.),
            (
                "Views",
                "kit tech cells logic rules devices rcx layers",
                345.,
            ),
            ("Corners", "typical", 165.),
            ("Constraints", "logic/adder.sdc", 180.),
            ("Cell area %", "52", 100.),
            ("Height / width", "1", 100.),
        ],
        "critical",
        move |w, field, query| {
            let gate = field.data.plan.focus(&query, &string(w, instance))?;
            Ok(gate.name.clone())
        },
    );
    let notes = tools(w, panel, v, f, instance);
    library::controls(w, panel, v, f, notes.instance);
    jobs::controls(w, panel, v, f);
    geometry::controls(w, panel, v, f, notes.instance);
    verification::controls(w, panel, v, f, notes);
    package::controls(w, panel, v);
}
pub(super) fn eligibility(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, f: forms::Form<10>) {
    section(w, panel, v, "Chip study eligibility", move |w, panel, v| {
        caption(
            w,
            panel,
            "Start from the exhaustive Logic study above. Compare all pairs with Icarus and registered IO. Select a measured study of that kernel and record the reason for investigating a chip.",
        );
        let [work, reason] = fields(
            w,
            panel,
            [
                ("Measured study", "measured", 150.),
                ("Why study a chip", "", 350.),
            ],
        );
        // Authorize the exact handoff reviewed by the designer. Selecting a
        // different study or replacing an upstream input hides the controls
        // until the reviewed evidence matches again. No tool runs on a read.
        let state = w.signal(None::<Rc<(Case, Inputs)>>);
        let selected = move |w: &mut World| Case {
            measured: string(w, work),
            verified: string(w, f.id),
            reason: string(w, reason),
        };
        let view = v.clone();
        let row = look::wrap_row(w, panel);
        look::button(w, row, "Review logic handoff", move |w| {
            let Some(shared) = view.shared(w) else {
                return view.say(w, "Open the project first.");
            };
            let case = selected(w);
            let result = case.check(&shared.session.borrow());
            match result {
                Ok(proof) => {
                    // Only an explicit successful review moves the selection.
                    // Neither editing a study name nor receiving a job does so.
                    shared.select(w, Some(proof.host));
                    w.set(state, Some(Rc::new((case, proof.inputs))));
                    view.say(w, "Registered block verified. Physical design is available.")
                }
                Err(e) => {
                    w.set(state, None);
                    view.say(w, e)
                }
            }
        });
        let current = v.clone();
        let view = v.clone();
        look::keyed(
            w,
            panel,
            move |w| {
                let Some(reviewed) = w.get(state) else {
                    return Vec::new();
                };
                let Some(shared) = current.shared(w) else {
                    return Vec::new();
                };
                let _ = w.get(shared.turn);
                let (case, inputs) = reviewed.as_ref();
                if &selected(w) == case && inputs.ensure(&shared.session.borrow()).is_ok() {
                    vec![case.clone()]
                } else {
                    Vec::new()
                }
            },
            move |w, parent, case| {
                let host = look::column(w, parent, look::CASTLE_GAP);
                controls(w, host, &view, case);
                host
            },
        )
    })
}
