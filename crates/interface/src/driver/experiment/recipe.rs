//! The recipe, the generated decks and the traces, kept apart (Ailuros 13, "Save the recipe
//! separately from generated decks and traces").
//!
//! Three things, three roles, never conflated:
//!
//! | Thing | Role | What it is |
//! | --- | --- | --- |
//! | [`Recipe`] | [`Role::Source`] | What to ask again: editable, round-trips through `Experiment::save`/`open` |
//! | [`Generated`] | [`Role::Derived`] | A deck or compiled graph, naming its actual inputs and its producer |
//! | [`Trace`] | [`Role::Derived`] | A result, bound to the exact read set that produced it |
//!
//! A hand-written reference deck a Record publishes is a fourth thing again — [`Role::Reference`]
//! — and never a product of this project's sources. [`Study::sources`] reports all of them with
//! the role each actually has, which is what the Castle's `Project contents` shows.
//!
//! **Staleness is decided by [`lince_network_instruments::Results::reproduces`], not by a
//! timestamp.** A result whose digest the experiment no longer records is stale *for that input*
//! and stays readable; it is never deleted and never silently presented as current.

use std::collections::BTreeMap;

use lince_ailuros_package::Role;
use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_network_instruments::experiment::{Experiment, Results};

use super::circuit::Which;

/// The first line of a saved recipe.
const HEADER: &str = "lince recipe 1";

/// The editable recipe: what to ask again. Saved as a project source.
#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    /// The experiment itself: probes, overrides, timeline, sweep, assertions, tolerances, limits.
    pub experiment: Experiment,
    /// Which implementation of the selected circuit it runs.
    pub which: Which,
    /// The independent reference it is compared against, when one is bound.
    pub reference: Option<ObjectRef>,
}

impl Recipe {
    /// A recipe on the given experiment and implementation.
    pub fn new(experiment: Experiment, which: Which) -> Recipe {
        Recipe {
            experiment,
            which,
            reference: None,
        }
    }

    /// A reference deck held as a package source of the Experiments discipline.
    #[allow(dead_code, reason = "only tests use it; no caller yet")]
    pub fn against(mut self, project: &ProjectId, path: &str) -> Recipe {
        self.reference = Some(ObjectRef {
            project: project.clone(),
            occurrence: Vec::new(),
            discipline: Discipline::Experiments,
            key: ObjectKey::Source {
                path: path.to_string(),
            },
        });
        self
    }

    /// The recipe as text: its own two lines, then the experiment's own saved form.
    ///
    /// The reference is written as [`ObjectRef::to_text`], which escapes the separator, so it is
    /// always one field of one line however the path or the pin number is spelled.
    #[allow(dead_code, reason = "only tests use it; no caller yet")]
    pub fn save(&self) -> String {
        let reference = match &self.reference {
            Some(object) => object.to_text(),
            None => "-".to_string(),
        };
        format!(
            "{HEADER}\nwhich {}\nreference {reference}\n{}",
            self.which.name(),
            self.experiment.save()
        )
    }

    /// Read a recipe back.
    ///
    /// Any reference round-trips, a placement and a sheet pin included: the `reference` line is
    /// [`ObjectRef::to_text`], read back by [`ObjectRef::from_text`]. That form is written out in
    /// `lince_ailuros_project::objects` rather than derived with `serde`, because the scene ids a
    /// reference carries are encoded on disk by `lince-journal` under a compatibility contract —
    /// a derive would be a second encoding of the same identities — and because `from_text`
    /// builds through `ObjectRef::new`, so a recipe cannot carry an empty identity component or a
    /// nil id that no editor could resolve. A line this reader cannot rebuild names the field
    /// that failed; nothing is guessed at.
    #[allow(dead_code, reason = "only tests use it; no caller yet")]
    pub fn open(text: &str) -> Result<Recipe, String> {
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err(format!("a recipe begins with {HEADER:?}"));
        }
        let which = match lines.next().and_then(|l| l.strip_prefix("which ")) {
            Some("As drawn") => Which::AsDrawn,
            Some("As wired") => Which::AsWired,
            Some("As routed") => Which::AsRouted,
            other => return Err(format!("unknown implementation {other:?}")),
        };
        let reference = match lines.next().and_then(|l| l.strip_prefix("reference ")) {
            None => return Err("a recipe names its reference or `-`".to_string()),
            Some("-") => None,
            Some(rest) => Some(ObjectRef::from_text(rest).map_err(|why| why.to_string())?),
        };
        let body: Vec<&str> = lines.collect();
        let experiment = Experiment::open(&body.join("\n")).map_err(|e| e.to_string())?;
        Ok(Recipe {
            experiment,
            which,
            reference,
        })
    }
}

/// A generated deck or compiled graph: derived, with its inputs and producer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Generated {
    /// Where it belongs in the package.
    pub path: String,
    /// The package paths it was actually generated from.
    pub inputs: Vec<String>,
    /// What produced it.
    pub producer: String,
    /// Its bytes.
    pub bytes: Vec<u8>,
}

impl Generated {
    /// A generated file, with its inputs taken from the read set that produced it.
    pub fn new(
        path: &str,
        read: &BTreeMap<String, String>,
        producer: &str,
        bytes: Vec<u8>,
    ) -> Self {
        Generated {
            path: path.to_string(),
            inputs: read.keys().cloned().collect(),
            producer: producer.to_string(),
            bytes,
        }
    }

    /// Its contents as text, where it is text.
    #[allow(dead_code, reason = "no caller yet, not even a test")]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// A trace: derived, bound to the exact read set that produced it.
#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    /// What the run read: package path to content digest.
    pub read: BTreeMap<String, String>,
    /// The results, with the revision they ran on.
    pub results: Results,
}

impl Trace {
    /// Whether this trace is still the experiment's current result.
    ///
    /// It compares the recorded digest, not a time: an experiment moved onto another revision
    /// records nothing, so its old trace reads as stale for the new input while staying
    /// perfectly readable for its own.
    pub fn current(&self, experiment: &Experiment) -> bool {
        self.results.reproduces(experiment)
    }

    /// Its package path, which carries the digest of the read set it is bound to.
    pub fn path(&self, id: &str) -> String {
        format!("evidence/{id}-{:016x}.csv", self.results.digest())
    }

    /// The reference this trace belongs to: a result keyed by its experiment and read set.
    #[allow(dead_code, reason = "no caller yet, not even a test")]
    pub fn object(&self, project: &ProjectId, id: &str) -> ObjectRef {
        ObjectRef {
            project: project.clone(),
            occurrence: Vec::new(),
            discipline: Discipline::Evidence,
            key: ObjectKey::Result {
                experiment: id.to_string(),
                digest: format!("{:016x}", self.results.digest()),
            },
        }
    }
}

/// One saved experiment: its recipe, its generated products and its traces.
#[derive(Clone, Debug, PartialEq)]
pub struct Study {
    /// The recipe's stable id inside `experiments/`.
    pub id: String,
    /// The editable recipe.
    pub recipe: Recipe,
    /// Generated decks and compiled graphs.
    pub generated: Vec<Generated>,
    /// Recorded traces.
    pub traces: Vec<Trace>,
}

impl Study {
    /// A study of one recipe with nothing generated or recorded yet.
    pub fn new(id: &str, recipe: Recipe) -> Study {
        Study {
            id: id.to_string(),
            recipe,
            generated: Vec::new(),
            traces: Vec::new(),
        }
    }

    /// Where the recipe is saved.
    pub fn recipe_path(&self) -> String {
        format!("experiments/{}.json", self.id)
    }

    /// The reference this recipe belongs to.
    #[allow(dead_code, reason = "no caller yet, not even a test")]
    pub fn object(&self, project: &ProjectId) -> ObjectRef {
        ObjectRef {
            project: project.clone(),
            occurrence: Vec::new(),
            discipline: Discipline::Experiments,
            key: ObjectKey::Experiment {
                id: self.id.clone(),
            },
        }
    }

    /// Every file of this study with the role it actually has, in path order.
    ///
    /// The recipe is a source, the deck and the trace are derived, and a hand-written reference
    /// deck is a reference. A generated file reported as a source would let an edit to it survive
    /// a regeneration, which is exactly what the roles exist to prevent.
    pub fn sources(&self) -> Vec<(String, Role)> {
        let mut out = vec![(self.recipe_path(), Role::Source)];
        if let Some(ObjectRef {
            key: ObjectKey::Source { path },
            ..
        }) = &self.recipe.reference
        {
            out.push((path.clone(), Role::Reference));
        }
        for g in &self.generated {
            out.push((g.path.clone(), Role::Derived));
        }
        for t in &self.traces {
            out.push((t.path(&self.id), Role::Derived));
        }
        out.sort();
        out.dedup();
        out
    }

    /// The study with one more generated product.
    pub fn generating(mut self, generated: Generated) -> Study {
        self.generated.push(generated);
        self
    }

    /// The study with one more recorded trace.
    #[allow(dead_code, reason = "no caller yet, not even a test")]
    pub fn recording(mut self, trace: Trace) -> Study {
        self.traces.push(trace);
        self
    }

    /// The traces that are no longer current for the recipe as it now stands, with the reason.
    ///
    /// A stale trace stays in the study: "Keep the earlier result identified as stale for the new
    /// input" is not the same as discarding it.
    pub fn stale(&self) -> Vec<(String, String)> {
        self.traces
            .iter()
            .filter(|t| !t.current(&self.recipe.experiment))
            .map(|t| {
                (
                    t.path(&self.id),
                    format!(
                        "recorded on revision {} (fingerprint {:016x}); the recipe now asks \
                         revision {} (fingerprint {:016x})",
                        t.results.circuit.revision,
                        t.results.circuit.fingerprint,
                        self.recipe.experiment.circuit.revision,
                        self.recipe.experiment.circuit.fingerprint
                    ),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use lince_network_instruments::experiment::Revision;
    use lince_scene::ids::SlotId;

    use super::*;

    /// A recipe on a circuit with nothing in it: enough to carry a reference through save and
    /// open.
    fn recipe() -> Recipe {
        let circuit = Revision {
            name: "divider".to_string(),
            revision: 1,
            reference: 0,
            elements: Vec::new(),
        };
        Recipe::new(Experiment::new("divider", &circuit, 1, 1), Which::AsDrawn)
    }

    /// The project every reference below belongs to.
    fn project() -> ProjectId {
        ProjectId("ailuros-divider".to_string())
    }

    #[test]
    fn a_recipe_names_a_sheet_pin_reference_which_it_could_not_before() {
        let reference = ObjectRef::new(
            project(),
            vec![SlotId::generate(), SlotId::generate()],
            Discipline::Electronics,
            ObjectKey::SheetPin {
                sheet_path: "/8f2c0f1e-0000-4000-8000-000000000001/".to_string(),
                symbol: "4a1b2c3d-0000-4000-8000-000000000002".to_string(),
                pin: "2".to_string(),
            },
        )
        .expect("a sheet pin is an identity");
        let mut saved = recipe();
        saved.reference = Some(reference.clone());

        let text = saved.save();
        assert!(text.starts_with(HEADER), "{text}");
        let reopened = Recipe::open(&text).expect("the recipe reopens");
        assert_eq!(reopened, saved);
        assert_eq!(
            reopened.reference,
            Some(reference),
            "the occurrence path, the discipline and all three key fields survive"
        );
    }

    #[test]
    fn a_reference_path_holding_the_separator_survives_the_recipe() {
        let mut saved = recipe();
        saved.reference = Some(
            ObjectRef::new(
                project(),
                Vec::new(),
                Discipline::Experiments,
                ObjectKey::Source {
                    path: "experiments/a|b %x ü.cir".to_string(),
                },
            )
            .expect("a path is an identity"),
        );
        let reopened = Recipe::open(&saved.save()).expect("the recipe reopens");
        assert_eq!(reopened.reference, saved.reference);
    }

    #[test]
    fn a_package_source_reference_and_no_reference_both_round_trip() {
        let bound = recipe().against(&project(), "experiments/divider.cir");
        assert_eq!(
            Recipe::open(&bound.save()).expect("the bound recipe reopens"),
            bound
        );
        let unbound = recipe();
        assert_eq!(
            Recipe::open(&unbound.save())
                .expect("the unbound recipe reopens")
                .reference,
            None
        );
    }

    #[test]
    fn a_document_that_is_not_a_recipe_and_a_reference_this_version_cannot_read_are_both_named() {
        assert_eq!(
            Recipe::open("nonsense").unwrap_err(),
            String::from("a recipe begins with \"lince recipe 1\"")
        );
        let future = recipe().save().replace(
            "reference -",
            "reference ref2|ailuros-divider||experiments|source|a.cir",
        );
        let why = Recipe::open(&future).unwrap_err();
        assert!(why.contains("\"ref2\""), "{why}");
        let unknown = recipe().save().replace(
            "reference -",
            "reference ref1|ailuros-divider||astrology|source|a.cir",
        );
        let why = Recipe::open(&unknown).unwrap_err();
        assert!(why.contains("astrology"), "{why}");
    }
}
