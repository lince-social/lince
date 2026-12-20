//! A pre-publication set can travel to another workshop for inspection.
//! All bytes live in one derived member, separate from the accepted release.
//! The recipient can reproduce the set without the sender's session or tools.
use super::super::studies::{Generated, Inputs, Key};
use super::{Castle, DeliveryKind, ObjectKey, Prepared, Session, caption, value};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use lince_ailuros_package::Role;
use lince_ailuros_project::session::{revision_except, sha256_hex};
use lince_content::{
    reactive::RtExt,
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    world::World,
};
use lince_controls::look;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, rc::Rc, sync::Arc};

const TOOL: &str = concat!(
    "lince-interface ",
    env!("CARGO_PKG_VERSION"),
    " · workshop preview/1"
);
const SCHEMA: &str = "ailuros.workshop-preview/1";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    kind: String,
    board: Option<String>,
    tolerance: String,
}
impl Scope {
    fn read(
        s: &Session,
        typed: &str,
        selection: Option<&ObjectKey>,
        class: &str,
    ) -> Result<Self, String> {
        let (kind, board) = super::target(s, typed, selection)?;
        if !matches!(
            kind,
            DeliveryKind::Board | DeliveryKind::Mount | DeliveryKind::Kit
        ) {
            return Err("Choose a board, mount or kit for a fabrication review".into());
        }
        Ok(Self {
            kind: kind.id().to_owned(),
            board,
            tolerance: super::drawing::Class::parse(class)?.name(),
        })
    }
    fn prepare(&self, s: &Session) -> Result<Prepared, String> {
        let selection = self.board.clone().map(|path| ObjectKey::Source { path });
        if self != &Self::read(s, &self.kind, selection.as_ref(), &self.tolerance)? {
            return Err("The target or tolerance changed".into());
        }
        super::prepare(s, &self.kind, selection.as_ref(), &self.tolerance)
    }
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Output {
    at: String,
    bytes_base64: String,
    sha256: String,
    producer: String,
    basis: String,
    inputs: Inputs,
}
#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Inspection {
    what: String,
    method: String,
    acceptance: String,
    evidence: Option<String>,
}
#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    schema: String,
    inspected: String,
    target: String,
    files: BTreeMap<String, Output>,
    checks: BTreeMap<String, Inspection>,
    thermal: BTreeMap<String, String>,
}

impl Preview {
    fn collect(s: &Session, key: &Key, job: &Prepared, at: &str) -> Result<(Inputs, Self), String> {
        let delivery = &job.delivery;
        if super::revision(s) != delivery.revision {
            return Err("The project changed after inspection. Prepare handoff again.".into());
        }
        let scope: Scope = key.read(s)?;
        let board = scope.board.as_ref().map(|p| format!("board {p}"));
        if scope.kind != delivery.kind.id()
            || scope.tolerance != job.drawings.class.name()
            || board.as_ref().is_some_and(|p| p != &job.target)
        {
            return Err("The prepared handoff and saved workshop scope differ".into());
        }
        if !job.unread.is_empty() || !job.findings.is_empty() {
            return Err(format!(
                "Resolve the readback findings · {}",
                job.unread
                    .iter()
                    .cloned()
                    .chain(job.findings.iter().map(|f| f.text.clone()))
                    .collect::<Vec<_>>()
                    .join(" · ")
            ));
        }
        if delivery.files.is_empty()
            || (matches!(delivery.kind, DeliveryKind::Board | DeliveryKind::Kit)
                && delivery.readback.is_none())
        {
            return Err(
                "The workshop needs generated files and a readable board when included".into(),
            );
        }
        if delivery.kind == DeliveryKind::Kit
            && (job.drawings.sheets.is_empty()
                || !delivery
                    .files
                    .keys()
                    .any(|p| p.as_str() == super::drawing::ASSEMBLY_SVG))
        {
            return Err("Include the mount and its assembly drawing in the kit".into());
        }
        delivery.stage().map_err(|e| e.to_string())?;
        let share = delivery.shareable(&s.verified_review());
        if !share.refused.is_empty()
            || !share.excluded.is_empty()
            || !share.needs_review.is_empty()
            || share.included.len() != delivery.files.len()
        {
            return Err(
                "The recipient cannot receive this complete set. Review its dependencies.".into(),
            );
        }
        let mut read = key.inputs(s, delivery.sources.iter().map(|c| c.path.to_string()))?;
        for check in &delivery.sources {
            if read.0.get(check.path.as_str()) != Some(&check.inspected) {
                return Err(format!("Inspect {} again", check.path));
            }
        }
        let mut files = BTreeMap::new();
        for (path, output) in &delivery.files {
            let basis = output
                .basis
                .as_ref()
                .filter(|b| b.stated())
                .ok_or_else(|| format!("Missing units, origin or process for {path}"))?;
            s.registry()
                .validate(path.as_str(), &output.bytes)
                .map_err(|e| e.to_string())?;
            let mut inputs = Inputs::default();
            for input in output.input_paths() {
                inputs.add(s, input.as_str())?;
            }
            read.include(&inputs)?;
            files.insert(
                path.to_string(),
                Output {
                    at: at.to_owned(),
                    bytes_base64: STANDARD.encode(&output.bytes),
                    sha256: output.sha256.clone(),
                    producer: output.producer.clone(),
                    basis: basis.text(),
                    inputs,
                },
            );
        }
        let mut checks = BTreeMap::new();
        for step in &super::current(s, job).inspection {
            if let Some(source) = step.evidence.as_ref().and_then(|o| o.path()) {
                read.add(s, source)?;
            }
            checks.insert(
                step.id.clone(),
                Inspection {
                    what: step.what.clone(),
                    method: step.method.clone(),
                    acceptance: step.acceptance.clone(),
                    evidence: step.evidence.as_ref().map(|o| o.to_text()),
                },
            );
        }
        let mut thermal = BTreeMap::new();
        for (part, _) in &job.materials {
            if let Some((path, inputs, text)) = super::super::part::loads::reviewed_heat(s, part)? {
                read.include(&inputs)?;
                thermal.insert(path, text);
            }
        }
        read.ensure(s)?;
        Ok((
            read,
            Self {
                schema: SCHEMA.into(),
                inspected: at.into(),
                target: job.target.clone(),
                files,
                checks,
                thermal,
            },
        ))
    }

    fn check(&self, s: &Session, at: &str) -> Result<(), String> {
        if self.schema != SCHEMA || self.inspected != at || self.files.is_empty() {
            return Err(
                "The workshop review belongs to a different revision. Prepare it again.".into(),
            );
        }
        for (path, file) in &self.files {
            let bytes = STANDARD
                .decode(&file.bytes_base64)
                .map_err(|_| format!("Malformed file {path}"))?;
            if file.at != at
                || sha256_hex(&bytes) != file.sha256
                || !path.starts_with("release/")
                || file.inputs.0.is_empty()
            {
                return Err(format!("Foreign or altered generated file · {path}"));
            }
            file.inputs.ensure(s)?;
            s.registry()
                .validate(path, &bytes)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    fn describe(&self, action: &str) -> String {
        let files = self
            .files
            .iter()
            .map(|(path, f)| {
                format!(
                    "{path} · {} · {} · {} · {}",
                    f.sha256,
                    f.producer,
                    f.basis,
                    f.inputs.paths().join(", ")
                )
            })
            .collect::<Vec<_>>();
        let pending = self
            .checks
            .iter()
            .filter(|(_, step)| step.evidence.is_none())
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>();
        format!(
            "{action} · {} file(s) at inspected revision {} · {} · for review only · pending observations {} · {} · {}",
            files.len(),
            self.inspected,
            self.target,
            if pending.is_empty() {
                "none".into()
            } else {
                pending.join(", ")
            },
            files.join(" | "),
            self.thermal
                .values()
                .cloned()
                .collect::<Vec<_>>()
                .join(" | ")
        )
    }
}

fn generate(s: &Session, key: &Key, job: &Prepared) -> Result<(Generated, String), String> {
    if s.bytes_of(&key.output()).is_some() {
        return Err("Choose a fresh workshop review name for a new inspection".into());
    }
    let revision = &job.delivery.revision.0;
    let (inputs, review) = Preview::collect(s, key, job, revision)?;
    review.check(s, revision)?;
    let report = review.describe("Generated");
    Ok((key.produce(inputs, TOOL, review, vec![])?, report))
}

fn verify(s: &Session, key: &Key) -> Result<(Prepared, String), String> {
    let output = key.output();
    let field = key.result::<Preview>(s)?;
    let member = &s.sources()[&output];
    if field.producer != TOOL
        || member.role != Role::Derived
        || member.digest != sha256_hex(&member.bytes)
        || !field.points.is_empty()
    {
        return Err(format!(
            "Unexpected workshop producer, role or data in {output}"
        ));
    }
    let inspected = revision_except(s.project(), s.entry(), s.sources(), Some(&output));
    field.data.check(s, &inspected.0)?;
    // Rebuild from the editable inputs, independently of every path, count,
    // check and digest declared by the producer in the review member.
    let prepared = key.read::<Scope>(s)?.prepare(s)?;
    let (read, rebuilt) = Preview::collect(s, key, &prepared, &inspected.0)?;
    if read != field.inputs || rebuilt != field.data {
        return Err("The complete regenerated set differs from the inspected files, inputs or inspection steps".into());
    }
    Ok((
        prepared,
        field.data.describe("Offline reproduction matched"),
    ))
}

pub(in super::super) fn controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    deliver: NodeIdx,
    class: NodeIdx,
) {
    let row = look::wrap_row(w, section);
    caption(w, row, "Workshop review name");
    let name = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(132.)),
        "Workshop review name",
        "review",
        96,
    );
    let status = w.signal(None::<(String, String, Arc<str>)>);
    let v = view.clone();
    look::button(w, row, "Save workshop scope", move |w| {
        let Some(shared) = v.shared(w) else { return };
        let made = (|| {
            let key = Key::new("workshop", look::field_text(w, name).trim())?;
            let s = shared.session.borrow();
            if s.bytes_of(&key.output()).is_some() {
                return Err("Use a new name. This workshop already has a generated set.".into());
            }
            let target = shared.selected().map(|o| o.key);
            let scope = Scope::read(
                &s,
                &look::field_text(w, deliver),
                target.as_ref(),
                &look::field_text(w, class),
            )?;
            key.edit(&scope)
        })();
        match made {
            Ok(edit) => super::super::apply_edit(w, &v, &shared, "Save workshop scope", edit),
            Err(why) => v.say(w, why),
        }
    });
    for (label, check) in [
        ("Generate delivery", false),
        ("Verify generated files", true),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else { return };
            let result = (|| -> Result<String, String> {
                let key = Key::new("workshop", look::field_text(w, name).trim())?;
                if check {
                    let (job, said) = verify(&shared.session.borrow(), &key)?;
                    super::keep(&shared.project, job);
                    Ok(said)
                } else {
                    let mut session = shared.session.borrow_mut();
                    let job = super::last(&shared.project).ok_or("Prepare handoff first")?;
                    let (result, said) = generate(&session, &key, &job)?;
                    result.stage(&mut session)?;
                    *shared.work.contents.borrow_mut() =
                        super::super::project::staged_contents(&session);
                    Ok(said)
                }
            })();
            let said = result.unwrap_or_else(|why| format!("{label} refused · {why}"));
            let at = super::revision(&shared.session.borrow());
            w.set(
                status,
                Some((shared.project.0.clone(), at.0, Arc::from(said.as_str()))),
            );
            shared.changed(w);
            v.say(w, said);
        });
    }
    let v = view.clone();
    value(w, section, "Workshop files", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("Open a project");
        };
        let _ = w.get(shared.turn);
        let Some((project, at, said)) = w.get(status) else {
            return Arc::from("Generate or verify a workshop review");
        };
        if project != shared.project.0 {
            return Arc::from("Verify this project's files");
        }
        if super::revision(&shared.session.borrow()).0 != at {
            return Arc::from("Workshop inputs changed · verify the inspected revision again");
        }
        said
    });
}

#[cfg(test)]
mod tests {
    use super::super::{blocking, tests::example};
    use super::*;
    use lince_ailuros_package::write::Expectation;

    fn board() -> (Session, Key, Prepared) {
        let mut session = example();
        let key = Key::new("workshop", "divider").unwrap();
        let scope = Scope::read(&session, "board", None, "m").unwrap();
        let preview = session.preview(&key.edit(&scope).unwrap()).unwrap();
        session.apply(preview).unwrap();
        let prepared = scope.prepare(&session).unwrap();
        (session, key, prepared)
    }

    #[test]
    fn a_recipient_can_recreate_the_files_but_still_needs_the_gauge_readings() {
        let (mut s, key, job) = board();
        let (generated, label) = generate(&s, &key, &job).unwrap();
        assert!(label.contains(&job.delivery.revision.0));
        generated.stage(&mut s).unwrap();
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("Review.ailuros");
        s.save_revision(&file, Expectation::absent()).unwrap();
        let mut recipient =
            super::super::super::validated(std::fs::read(file).unwrap(), "Review.ailuros")
                .unwrap()
                .session;
        let (again, said) = verify(&recipient, &key).unwrap();
        assert!(said.contains("Offline reproduction matched"));
        assert!(said.contains("release/divider.xml"));
        assert!(recipient.bytes_of("release/divider.xml").is_none());
        assert!(
            blocking(&recipient, &again)
                .iter()
                .any(|s| s.contains("drills has no recorded observation"))
        );
        let other = Key::new("workshop", "other").unwrap();
        let edit = other
            .edit(&Scope::read(&recipient, "board", None, "c").unwrap())
            .unwrap();
        let proposal = recipient.preview(&edit).unwrap();
        recipient.apply(proposal).unwrap();
        assert!(verify(&recipient, &key).is_err());
    }

    #[test]
    fn locally_consistent_result_metadata_cannot_hide_a_foreign_drawing_or_a_missing_check() {
        let (mut s, key, job) = board();
        for attack in 0..4 {
            let at = job.delivery.revision.0.as_str();
            let (inputs, mut review) = Preview::collect(&s, &key, &job, at).unwrap();
            let output = review.files.values_mut().next().unwrap();
            match attack {
                0 => output.at.push_str("-other"),
                1 => output.producer.push_str("-other"),
                2 => {
                    review.checks.remove("drills");
                }
                _ => {
                    output.inputs.0.remove("electronics/divider.kicad_pcb");
                }
            }
            key.produce(inputs, TOOL, review, vec![])
                .unwrap()
                .stage(&mut s)
                .unwrap();
            assert!(verify(&s, &key).is_err());
            s.unstage_source(&key.output()).unwrap();
        }
    }
}
