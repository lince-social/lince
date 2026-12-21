//! Behavior from a permitted import (Behavior, "In **New component**, start from … a permitted
//! import", and "Use a separate adapter for the existing `spice-passive/1` import subset. Record
//! the supported subset for each backend. Never interpret arbitrary SPICE commands as
//! expressions.").
//!
//! `Import source` names a passive SPICE subcircuit the project holds: a SPICE file member, or a
//! kept part's `fork.json`, whose pinned closure packs the SPICE model local use allows
//! ([`lince_ailuros_project::parts`]). `Import behavior` reads it against the ports the variant's
//! own `Terminal map` gives, in that order:
//!
//! - **The import preview is shown before anything is committed.** The first press shows
//!   [`spice_preview`] — whether the existing reader admits the subcircuit, the value it takes for
//!   each element and both readings where a Lince value field would read the text otherwise —
//!   with the `ailuros.behavior/1` model the adapter would write. Only the next press, with the
//!   same source bytes, terminal map, evaluator and component, makes that model the component's
//!   behavior; `Publish revision` then publishes it as any other model.
//! - **The SPICE text is read once, by the existing reader** ([`PassiveModel::parse`]), and the
//!   separate adapter ([`spice::document`]) writes what it admitted: R, C and L as registry
//!   primitives with literal SI values. Nothing in the text becomes an expression.
//! - **The pinned bytes and their terms travel with the model**: the member's digest, or the
//!   packed file's hash, is the model's provenance digest, and the reuse terms say where the
//!   bytes came from.
//! - The supported subset of each backend is shown beside the control ([`spice::SUBSETS`]).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::{parts, session::Session};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::catalogue::ArtifactKind;
use lince_ecad::kicad::component::{ComponentDraft, ModelLink};
use lince_mixed_signal::behavior::{self, spice};
use lince_mixed_signal::dialect::{PassiveModel, Profile, Provenance};

use super::super::super::Castle;
use super::super::super::bench::values::spice_preview;
use super::Authored;

/// The SPICE text an import reads, with where it came from.
pub(crate) struct Source {
    pub(crate) text: String,
    /// What it is, as the builder named it, and the packed file for a kept part.
    pub(crate) origin: String,
    /// The digest that pins these bytes.
    pub(crate) digest: String,
    /// The terms the bytes may be used under.
    pub(crate) reuse_terms: String,
}

/// The SPICE source `path` names in the project: a member as it is, or a kept part's packed SPICE
/// model. Refused by name when the project holds no such member, it is not text, or a kept part
/// packs no SPICE model.
pub(crate) fn source(session: &Session, path: &str) -> Result<Source, String> {
    let path = path.trim();
    let staged = session.require_current(path)?;
    if !path.starts_with(parts::DIRECTORY) {
        let text = std::str::from_utf8(&staged.bytes)
            .map_err(|_| format!("{path} is not text, so it is no SPICE source"))?;
        return Ok(Source {
            text: text.to_owned(),
            origin: path.to_owned(),
            digest: staged.digest.clone(),
            reuse_terms: "a member of this project, imported for use in it".to_owned(),
        });
    }
    // An attached .lib is another view of a supplier asset, with the
    // same provenance and reuse restrictions as the packaged source.
    let at = parts::place(path)?;
    let package_path = match at.member {
        parts::Member::Fork | parts::Member::Closure => path.to_owned(),
        parts::Member::Spice => {
            let folder = at.folder();
            [parts::FORK, parts::CLOSURE].into_iter()
                .map(|member| format!("{folder}{member}"))
                .find(|p| session.sources().contains_key(p))
                .ok_or_else(|| format!("No kept supplier package for {path}."))?
        }
        parts::Member::Model => return Err(format!("{path} is a mechanical model.")),
    };
    let package = parts::pinned(&package_path, &session.require_current(&package_path)?.bytes)?;
    let packed = package.file(ArtifactKind::Simulation)
        .ok_or_else(|| format!("{package_path} holds no SPICE source."))?;
    if at.member == parts::Member::Spice && packed.sha256 != staged.digest {
        return Err(format!("{path} differs from its kept simulation source in {package_path}."));
    }
    if !package.inspection.artifacts_of(ArtifactKind::Simulation)
        .any(|a| a.path == packed.path && a.rights.local_use == lince_ecad::catalogue::Permission::Allowed)
    {
        return Err(format!("Review local use of {} before importing it.",packed.path));
    }
    let text = std::str::from_utf8(&packed.bytes)
        .map_err(|_| format!("{path}: packed {} is not text", packed.path))?;
    Ok(Source {
        text: text.to_owned(),
        origin: format!("{package_path} · packed {}", packed.path),
        digest: packed.sha256.clone(),
        reuse_terms: format!(
            "packed in the kept part because local use allows it; redistribution {:?}",
            packed.redistribute
        ),
    })
}

/// What an import would make: the preview lines, the model and its link to `draft`.
pub(crate) struct Imported {
    pub(crate) preview: Vec<String>,
    pub(crate) authored: Authored,
    pub(crate) link: ModelLink,
    /// The digest of the source bytes it was read from.
    pub(crate) digest: String,
}

/// Read the SPICE source `path` names against `draft`'s terminal map `map`, through the existing
/// passive reader and the separate adapter, on `evaluator`. Nothing is kept: the caller shows the
/// preview and commits the model only on the next press.
pub(crate) fn import(
    session: &Session,
    path: &str,
    draft: &ComponentDraft,
    map: &str,
    evaluator: &str,
) -> Result<Imported, String> {
    let source = source(session, path)?;
    let preview = spice_preview(&source.text);
    let refused = |why: String| format!("{why} · {}", preview.join(" · "));
    let ports = draft.variant_ports(map)?;
    let order: Vec<&str> = ports.iter().map(|(_, port)| port.as_str()).collect();
    let evaluator = evaluator.trim();
    behavior::admit(behavior::SCHEMA, evaluator).map_err(|e| {
        format!(
            "Evaluator {evaluator:?}: {e}; this installation runs {}",
            behavior::EVALUATORS.join(", ")
        )
    })?;
    let model = PassiveModel::parse(
        Profile::PassiveSpiceV1,
        &source.text,
        &order,
        Provenance {
            revision: source.digest.clone(),
            origin: source.origin.clone(),
            reuse_terms: source.reuse_terms.clone(),
        },
    )
    .map_err(|why| refused(format!("{}: {why}", source.origin)))?;
    let name: String = model
        .name()
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' => c,
            'A'..='Z' => c.to_ascii_lowercase(),
            _ => '_',
        })
        .collect();
    let id = format!("spice_{name}_{}", &source.digest[..12.min(source.digest.len())]);
    let document = spice::document(&model, &order, &id, evaluator, &source.digest)
        .map_err(|e| refused(format!("{}: {e}", source.origin)))?;
    let authored = super::read_back(&id, &document).map_err(refused)?;
    let link = super::link(&authored, draft, map).map_err(refused)?;
    Ok(Imported {
        preview,
        authored,
        link,
        digest: source.digest,
    })
}

/// What a press showed: the source, its digest, the terminal map, the evaluator and the component.
type Shown = (String, String, String, String, String, String);

/// `Import source` and `Import behavior` beside the Behavior controls, reading the variant's
/// `Terminal map` and `Evaluator` fields; and the value `Import subsets`.
pub(crate) fn controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    terminals: NodeIdx,
    evaluator: NodeIdx,
) {
    let row = look::wrap_row(w, section);
    let chosen = super::super::field(w, row, "Import source", "", 260.);
    let shown: Rc<RefCell<Option<Shown>>> = Rc::default();
    let v = view.clone();
    look::button(w, row, "Import behavior", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open or start a project first.");
        };
        let library = &shared.work.library;
        let Some(draft) = library.component.borrow().clone() else {
            shown.replace(None);
            return v.say(
                w,
                "Press New component first: an imported behavior belongs to a component.",
            );
        };
        let path = look::field_text(w, chosen).trim().to_owned();
        let map = look::field_text(w, terminals);
        let typed_evaluator = look::field_text(w, evaluator);
        let imported = import(&shared.session.borrow(), &path, &draft, &map, &typed_evaluator);
        let imported = match imported {
            Ok(imported) => imported,
            Err(why) => {
                shown.replace(None);
                // Refused by name; the previous model and the draft's link stay as they were.
                return v.say(
                    w,
                    format!(
                        "Refused: {why}. The previous model revision and the component's link \
                         are kept; nothing was imported."
                    ),
                );
            }
        };
        let now = (
            path.clone(),
            imported.digest.clone(),
            imported.link.digest.clone(),
            map.trim().to_owned(),
            typed_evaluator.trim().to_owned(),
            draft.name.clone(),
        );
        if shown.borrow().as_ref() != Some(&now) {
            shown.replace(Some(now));
            return v.say(
                w,
                format!(
                    "Import preview of {path} · {} · it would become {} · {} selects it through \
                     its terminal map {} · shown, not committed: press Import behavior again to \
                     make it this component's behavior",
                    imported.preview.join(" · "),
                    super::describe(&imported.authored),
                    draft.name,
                    imported.link.map_text()
                ),
            );
        }
        shown.replace(None);
        let said = format!(
            "{} imported from {path} as shown · {} selects it through its terminal map {}. \
             Nothing is published until Publish revision.",
            imported.authored.definition.id,
            draft.name,
            imported.link.map_text()
        );
        if let Some(open) = library.component.borrow_mut().as_mut() {
            open.link_model(Some(imported.link));
        }
        library.composer.take();
        *library.model.borrow_mut() = Some(imported.authored);
        library.refused.borrow_mut().take();
        shared.changed(w);
        v.say(w, said);
    });
    let subsets: Arc<str> = Arc::from(spice::subsets_lines().join(" | "));
    look::status(w, section, "Import subsets", move |_| subsets.clone());
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::Role;
    use lince_ailuros_project::session::Seed;
    use lince_mixed_signal::behavior::{Analysis, Inputs, OccurrenceKey};
    use lince_network_solver::Model;

    /// The supplied package permits local use only. Replace the sample's
    /// simulation member in a private library copy with a two-terminal
    /// passive response before the catalogue takes any of its digests.
    #[test]
    fn a_supplier_model_requires_current_permission_and_a_reproducible_conversion() {
        use lince_ailuros_project::{
            acceptance::campaign::component::supplier,
            dependencies::{Change, Decision},
            session::{Edit, sha256_hex},
            sources::{MODEL_SELECTIONS_PATH, ModelSelection, write_model_selections},
        };
        use lince_ecad::catalogue::Fork;

        fn change(s: &mut Session, change: Change) {
            let preview = s.preview(&Edit::Dependency(change)).unwrap();
            s.apply(preview).unwrap();
        }

        const INPUT: &str = ".subckt LED_RED K A\nR1 K A 1k\n.ends LED_RED\n";
        const PATH: &str = "electronics/parts/Diodes/LED-RED-0603/fork.json";
        let copy = crate::driver::parts::samples::copy(false).unwrap();
        std::fs::write(copy.dir.path().join("spice/LED_Red.lib"), INPUT).unwrap();
        let package = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut cat = copy.open().await.unwrap();
                let row = cat.fetch("Diodes", "LED-RED-0603").await.unwrap();
                cat.close().await.unwrap();
                row.package()
            });
        drop(copy);
        let bytes = Fork::new(package).unwrap().save().unwrap();
        let (mut s, _) = Session::new_project("Adoption", Seed::Sheet).unwrap();
        s.stage_source(PATH, bytes, Role::Source).unwrap();
        let mut draft = ComponentDraft::new("Input", "R").unwrap();
        draft.draw_body("5.08", "10.16").unwrap();
        draft.add_pin("1", "K", "passive", "left").unwrap();
        draft.add_pin("2", "A", "passive", "right").unwrap();
        let output = import(&s, PATH, &draft, "1=K,2=A", behavior::EVALUATORS[0]).unwrap();
        assert_eq!(output.digest, sha256_hex(INPUT.as_bytes()));
        let model = output.authored;
        let selection = ModelSelection {
            occurrence: "R1".into(),
            variant: "Input".into(),
            interface_revision: "1".into(),
            model: model.definition.id.clone(),
            model_revision: model.definition.revision.clone(),
            file: model.file.clone(),
            digest: sha256_hex(&model.bytes),
            ports: [("K".into(), "1".into()), ("A".into(), "2".into())].into(),
            overrides: Default::default(),
        };
        s.stage_source(&model.file, model.bytes.clone(), Role::Source).unwrap();
        s.stage_source(
            MODEL_SELECTIONS_PATH,
            write_model_selections(&[selection]).unwrap(),
            Role::Source,
        )
        .unwrap();
        let review = |s: &Session| {
            supplier::Review::prepare(s, "accept", &model.file, "response", "Supplier", "Builder")
        };
        assert!(review(&s).unwrap_err().contains("Record a decision"));
        let mut dependency = crate::driver::ailuros_project::openness::declared(
            "response", "Local simulation only", "prohibited", "1", "check input",
            "manual measurement", "https://example.invalid/response",
        )
        .unwrap();
        dependency.sha256 = Some(output.digest.clone());
        dependency.digest_scope = Some("external file".into());
        dependency.kind = "simulation-model".into();
        change(&mut s, Change::Add(Box::new(dependency)));
        let decision = Decision::accept("response", "Reviewer");
        change(&mut s, Change::Record(Box::new(decision)));
        assert!(supplier::custom(&s).unwrap_err().contains("Review supplier model"));
        let mut edited = model.bytes.clone();
        edited.push(b'\n');
        s.stage_source(&model.file, edited, Role::Source).unwrap();
        let refusal = review(&s).unwrap_err();
        assert!(refusal.contains("does not reproduce"), "{refusal}");
        s.stage_source(&model.file, model.bytes.clone(), Role::Source).unwrap();
        let proposal = review(&s).unwrap();
        assert_eq!(proposal.source_digest, output.digest);
        assert_eq!(proposal.model_digest, sha256_hex(&model.bytes));
        assert_eq!(proposal.fork, PATH);
        assert_eq!(proposal.redistribution, "denied");
        assert_eq!(proposal.decision_by, "Reviewer");
        assert_eq!(proposal.by, "Builder");
        proposal.record(&mut s).unwrap();
        supplier::custom(&s).unwrap();
        change(&mut s, Change::Invalidate { item: "response".into() });
        assert!(review(&s).is_err());
        assert!(supplier::custom(&s).is_err());
    }

    /// An RC low-pass as a supplier ships it: `1k` is 1 kΩ and `1u` is 1 µF to the SPICE
    /// reader, and `1M` is one milliohm (not a megohm).
    const RC: &str = "* a supplier's low-pass\n.subckt LOWPASS in out gnd\nR1 in mid 1k\nR2 mid \
                      out 1M\nC1 out gnd 1u\n.ends LOWPASS\n";

    /// A drawn three-pin variant: pins 1, 2, 3.
    fn variant() -> ComponentDraft {
        let mut draft = ComponentDraft::new("LOWPASS", "U").expect("a draft");
        draft.draw_body("5.08", "10.16").expect("a body");
        for (number, name) in [("1", "IN"), ("2", "OUT"), ("3", "GND")] {
            draft
                .add_pin(number, name, "passive", "left")
                .expect("a pin");
        }
        draft
    }

    /// A blank project holding `text` as a SPICE member.
    fn holding(text: &str) -> Session {
        let (mut session, _) = Session::new_project("Imports", Seed::Sheet).expect("a project");
        session
            .stage_source(
                "electronics/lowpass.cir",
                text.as_bytes().to_vec(),
                Role::Source,
            )
            .expect("the member is staged");
        session
    }

    /// Behavior, the import route: the preview first, then the adapter's model, whose elements
    /// carry the reader's values as literals. By hand from the SPICE suffix table: R1 = 1 k =
    /// 1000 Ω, R2 = 1M = 0.001 Ω, C1 = 1u = 1e-6 F starting at 0 V.
    #[test]
    fn a_passive_spice_import_is_previewed_then_adapted_without_expressions() {
        let session = holding(RC);
        let draft = variant();
        let imported = import(
            &session,
            "electronics/lowpass.cir",
            &draft,
            "1=IN,2=OUT,3=GND",
            behavior::EVALUATORS[0],
        )
        .expect("the subcircuit imports");
        // The preview: admitted, each value as the reader takes it, and `1M` read both ways.
        let preview = imported.preview.join("\n");
        assert!(preview.contains("admits subcircuit LOWPASS"), "{preview}");
        assert!(preview.contains("R1 1k: the passive SPICE reader takes 1000 Ω"), "{preview}");
        assert!(preview.contains("R2 1M") && preview.contains("both readings differ"), "{preview}");

        // The adapted model: the variant's ports in order, `mid` private, literal values only.
        let d = &imported.authored.definition;
        assert_eq!(d.ports, ["IN", "OUT", "GND"]);
        assert_eq!(d.private(), ["mid"]);
        assert_eq!(d.elements.len(), 3);
        let text = String::from_utf8(imported.authored.bytes.clone()).expect("UTF-8");
        assert!(!text.contains(".subckt") && !text.contains("\"1k\""), "{text}");
        assert!(text.contains(&imported.digest), "the pinned bytes travel with the model");
        assert!(imported.authored.file.starts_with("experiments/spice_lowpass_"));
        assert_eq!(imported.link.map_text(), "1=IN,2=OUT,3=GND");

        let expansion = d
            .expand(
                &OccurrenceKey {
                    occurrence: "U1".to_owned(),
                    ports: vec![1, 2, 0],
                    first_private_node: 10,
                    first_element: 100,
                },
                &Inputs::new(d, 1, Analysis::Dc),
            )
            .expect("the model expands");
        let mut found: Vec<(u64, u64, Model)> = expansion
            .elements
            .iter()
            .map(|e| (e.a, e.b, e.model))
            .collect();
        found.sort_by_key(|(a, b, _)| (*a, *b));
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-12 * b.abs();
        assert!(
            matches!(found.as_slice(), [
                (1, 10, Model::Resistor { ohms: r1 }),
                (2, 0, Model::Capacitor { farads, initial_volts }),
                (10, 2, Model::Resistor { ohms: r2 }),
            ] if close(*r1, 1000.) && close(*r2, 0.001) && close(*farads, 1e-6)
                && *initial_volts == 0.),
            "{found:?}"
        );
    }

    /// A permuted terminal map, a `.param` expression and a source letter are refused by the
    /// reader, never translated; an unknown member is refused by name.
    #[test]
    fn an_import_outside_the_subset_is_refused_by_name() {
        let draft = variant();
        let ev = behavior::EVALUATORS[0];
        let session = holding(RC);
        let why = import(&session, "electronics/lowpass.cir", &draft, "1=OUT,2=IN,3=GND", ev)
            .err()
            .expect("a permuted map is refused");
        assert!(why.contains("permuted"), "{why}");
        for text in [
            ".subckt LOWPASS in out gnd\n.param r=1k\nR1 in out {r}\n.ends\n",
            ".subckt LOWPASS in out gnd\nV1 in gnd 5\n.ends\n",
        ] {
            let session = holding(text);
            let why = import(&session, "electronics/lowpass.cir", &draft, "1=IN,2=OUT,3=GND", ev)
                .err()
                .expect("outside the subset");
            assert!(why.contains("refuses it"), "{why}");
        }
        let why = import(&session, "electronics/none.cir", &draft, "1=IN,2=OUT,3=GND", ev)
            .err()
            .expect("an absent member");
        assert!(why.contains("none.cir"), "{why}");
    }
}
