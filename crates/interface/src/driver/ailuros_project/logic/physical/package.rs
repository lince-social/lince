//! Package studies and the independent sign-off boundary.
use super::*;
use chip::{
    package::Bonds,
    stream::Format,
    submission::{self, Candidate, Fabrication, Qualification},
    verification::Report,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    verification: String,
    bonds: String,
}
struct Package;
impl Study<2> for Package {
    type Config = Config;
    type Output = submission::Study;
    const KIND: &'static str = submission::KIND;
    const TITLE: &'static str = "Package and computer";
    const BUDGET_MS: u64 = 180_000;
    fn parse(&self, _: &Shared, [verification, bonds]: [String; 2]) -> Result<Config, String> {
        campaign::name(&verification)?;
        campaign::name(&bonds)?;
        Ok(Config {
            verification,
            bonds,
        })
    }
    fn fields(&self, c: &Config) -> [String; 2] {
        [c.verification.clone(), c.bonds.clone()]
    }
    fn prepare(&self, s: &Session, k: Key, c: Config) -> Result<Job, String> {
        campaign::name(&k.id)?;
        let check = Key::new(verification::Verify::KIND, &c.verification)?;
        let recipe = check.read::<verification::Config>(s)?;
        let prior = check.result::<Report>(s)?;
        let frozen = verification::freeze(s, &recipe)?;
        let mut original = check.inputs(s, [])?;
        original.include(&Inputs(frozen.inputs.0.clone()))?;
        if prior.inputs != original || prior.producer != "silicon-review/1" {
            return Err("Recompute the silicon review with these inputs.".into());
        }
        let bytes = s
            .bytes_of(&check.output())
            .ok_or("Missing review.")?
            .to_vec();
        let physical = recipe.study;
        let saved = Key::new(Physical::KIND, &physical)?.read::<StudyConfig>(s)?;
        let spec = Key::new(Native::KIND, &saved.case.measured)?.read::<Spec>(s)?;
        let fabrication = Fabrication::read(s, &saved.choice)?;
        let mut inputs = k.inputs(s, [check.output()])?;
        inputs.include(&original)?;
        let mut read = Versions(inputs.0);
        let computer = frozen.installed(s, &mut read, &c.bonds, &spec.module, &spec.run)?;
        let format = Format::select(&computer.bonds.accepted, &fabrication.formats)?;
        Ok(Box::new(move || {
            let report = frozen.compare()?;
            if check
                .produce(original, "silicon-review/1", &report, vec![])?
                .bytes
                != bytes
            {
                return Err(
                    "The saved comparison differs from its physical inputs. Review again.".into(),
                );
            }
            let (installed, artwork) = frozen.assemble(computer, &report)?;
            let (stream, layout) = artwork.emit(format)?;
            let exchange = submission::Study::artwork(&k.id, &physical, format)?;
            let data = submission::Study {
                physical,
                verification: c.verification,
                bonds: c.bonds,
                choice: report.choice,
                revision: submission::revision(&read)?,
                exchange: exchange.clone(),
                layout,
                exercises: report.survey.exercise_masters,
                fabrication,
                installed,
            };
            let mut out = k.produce(Inputs(read.0), submission::PRODUCER, data, vec![])?;
            out.files.push((exchange, stream));
            Ok(out)
        }))
    }
    fn inspect(
        &self,
        s: &Session,
        c: &Config,
        r: &Field<submission::Study>,
        q: &str,
    ) -> Result<String, String> {
        let d = &r.data;
        if d.verification != c.verification
            || d.bonds != c.bonds
            || d.revision != submission::revision(&Versions(r.inputs.0.clone()))?
            || s.sources()
                .get(&d.exchange)
                .is_none_or(|m| m.digest != d.layout.sha256 || m.inputs != r.inputs.paths())
        {
            return Err("Recompute the package and its artwork.".into());
        }
        match q {
            "" | "summary" => Ok(d.summary()),
            "inputs" => Ok(r
                .inputs
                .0
                .iter()
                .map(|(p, h)| format!("{p} · {h}"))
                .collect::<Vec<_>>()
                .join("\n")),
            "contacts" => d.installed.contacts(""),
            _ if q.starts_with("timing ") => {
                let name = q.trim_start_matches("timing ").trim();
                let corner = d
                    .installed
                    .corners
                    .iter()
                    .find(|p| p.name == name)
                    .ok_or("Choose a timing corner.")?;
                Ok([("setup", &corner.setup), ("hold", &corner.hold)]
                    .into_iter()
                    .flat_map(|(k, paths)| {
                        paths.iter().map(move |p| {
                            format!(
                                "{k} · line {} · {} → {} · die {} ns · installed {} ns",
                                p.line, p.start, p.end, p.die_ns, p.installed_ns
                            )
                        })
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            _ => d.installed.contacts(q),
        }
    }
}

fn open(
    w: &mut World,
    v: &Rc<Castle>,
    source: impl FnOnce(&mut World, &Session) -> Result<(String, String), String>,
) {
    let Some(shared) = v.shared(w) else {
        return v.say(w, "Open the project.");
    };
    let record = source(w, &shared.session.borrow());
    match record {
        Ok((path, starter)) => editor::open(w, v, &path, &starter),
        Err(why) => v.say(w, why),
    }
}
fn bonds(w: &mut World, s: &Session, f: forms::Form<2>) -> Result<(String, String), String> {
    let [verification, bonds] = values(w, f.entries);
    let file = Bonds::path(&bonds)?;
    if s.bytes_of(&file).is_some() {
        return Ok((file, String::new()));
    }
    let check =
        Key::new(verification::Verify::KIND, &verification)?.read::<verification::Config>(s)?;
    let physical = Key::new(Physical::KIND, &check.study)?.read::<StudyConfig>(s)?;
    let spec = Key::new(Native::KIND, &physical.case.measured)?.read::<Spec>(s)?;
    let layout = verification::freeze(s, &check)?.layout()?;
    let template = Bonds::draft(&spec.module, &spec.pins, &layout);
    Ok((
        file,
        serde_json::to_string_pretty(&template).map_err(|e| e.to_string())?,
    ))
}
pub(super) fn controls(w: &mut World, parent: NodeIdx, v: &Rc<Castle>) {
    section(
        w,
        parent,
        v,
        "Die, package and submission",
        |w, panel, v| {
            let f = forms::panel(
                w,
                panel,
                v,
                Package,
                &[
                    "Choose the silicon review and include the fabrication terms in the physical study. Independent qualification needs project and manufacturing permission for each selected process view. In the bond map choose a routed contact number, terminal, package pin, net, delay bounds, load and rail resistance. Accepted formats are oasis and gdsii.",
                    "Use passing intervals from the measured configuration and workload. For U1 use U1 pad voltage in V, computer current in A and U1 local ambient in °C. Supply limits need temperature data.",
                    "Inspect summary, contacts, inputs, a net, a package pin or timing followed by a corner name. Study artwork is generated directly from the reviewed die and read back before saving.",
                ],
                [
                    ("Silicon review", "first", 135.),
                    ("Bond map", "first", 135.),
                ],
                "summary",
            );
            let view = v.clone();
            look::button(w, panel, "Edit package map", move |w| {
                open(w, &view, |w, s| bonds(w, s, f))
            });
            show(w, panel, v, "Numbered die contacts", move |w, s| {
                let key = Key::new(verification::Verify::KIND, &string(w, f.entries[0]))?;
                let cfg = key.read::<verification::Config>(s)?;
                let l = verification::freeze(s, &cfg)?.layout()?;
                let mut out = vec![];
                for (id, pin) in l.pins {
                    for (n, shape) in pin.contacts.iter().enumerate() {
                        out.push(format!(
                            "{id} · {} · {} · {:?}–{:?} nm",
                            n + 1,
                            shape.layer,
                            shape.rect.lo,
                            shape.rect.hi
                        ))
                    }
                }
                Ok(out.join("\n"))
            });
            let [id, who, when, why] = fields(
                w,
                panel,
                [
                    ("Candidate", "", 145.),
                    ("Reviewer", "", 135.),
                    ("Recorded", "", 155.),
                    ("Decision and basis", "", 300.),
                ],
            );
            let row = look::wrap_row(w, panel);
            action(w, row, v, "Keep reviewed candidate", move |w, s| {
                let name = string(w, id);
                let c = Candidate::new(
                    s,
                    &name,
                    &string(w, f.id),
                    &string(w, who),
                    &string(w, when),
                    &string(w, why),
                )?;
                c.keep(s)?;
                Ok(format!(
                    "Reviewed {name} · revision {} · independent qualification open",
                    c.revision
                ))
            });
            show(w, panel, v, "Review record", move |w, s| {
                let name = string(w, id);
                let (c, hash) = campaign::read::<Candidate>(
                    s,
                    &Candidate::path(&name),
                    submission::REVIEW,
                    lince_ailuros_package::Role::Evidence,
                )?;
                let state = Candidate::read(s, &name)
                    .map_or_else(|why| format!("Historical · {why}"), |_| "Current".into());
                Ok(format!(
                    "{state} · {} · {} · {}\n{}\nRevision {} · artwork {} · review {hash}",
                    c.id, c.reviewer, c.recorded, c.decision, c.revision, c.artwork
                ))
            });
            caption(
                w,
                panel,
                "Supply an independent examiner’s report for each check. Include the exact report text, SHA-256 and provider. Record the matching provider digests in Dependencies for silicon.<physical study>.openroad, opensta and each named check. Saving evidence never contacts a foundry.",
            );
            let [qualified] = fields(w, panel, [("Qualification", "", 165.)]);
            let row = look::wrap_row(w, panel);
            let view = v.clone();
            look::button(w, row, "Open independent record", move |w| {
                open(w, &view, |w, s| {
                    let key = string(w, qualified);
                    let file = Qualification::draft(&key)?;
                    if s.bytes_of(&file).is_some() {
                        return Ok((file, String::new()));
                    }
                    let q = Qualification::template(s, &key, &string(w, id))?;
                    Ok((
                        file,
                        serde_json::to_string_pretty(&q).map_err(|e| e.to_string())?,
                    ))
                })
            });
            action(w, row, v, "Record qualification", move |w, s| {
                let key = string(w, qualified);
                Qualification::keep(s, &key)?;
                Ok(format!(
                    "Kept examiner’s decision {key}. Submission remains separate."
                ))
            });
            show(w, panel, v, "Inspect qualification", move |w, s| {
                Ok(Qualification::read(s, &string(w, qualified))?.describe(s))
            });
            action(w, row, v, "Stage manufacturing submission", move |w, s| {
                let target = submission::stage(s, &string(w, qualified))?;
                Ok(format!(
                    "Staged {target} in this project. Nothing was transmitted."
                ))
            });
        },
    )
}
