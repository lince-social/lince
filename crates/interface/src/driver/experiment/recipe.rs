use std::collections::BTreeMap;

#[cfg(test)]
use lince_ailuros_package::Role;
#[cfg(test)]
use lince_ailuros_project::ProjectId;
#[cfg(test)]
use lince_ailuros_project::objects::Discipline;
#[cfg(test)]
use lince_ailuros_project::objects::ObjectKey;
use lince_ailuros_project::objects::ObjectRef;
use lince_network_instruments::experiment::{Experiment, Results};

use super::circuit::Which;

#[cfg(test)]
const HEADER: &str = "lince recipe 1";

#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    pub experiment: Experiment,
    pub which: Which,
    pub reference: Option<ObjectRef>,
}

impl Recipe {
    pub fn new(experiment: Experiment, which: Which) -> Recipe {
        Recipe {
            experiment,
            which,
            reference: None,
        }
    }

    #[cfg(test)]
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

    #[cfg(test)]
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

    #[cfg(test)]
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

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Generated {
    pub path: String,
    pub inputs: Vec<String>,
    pub producer: String,
    pub bytes: Vec<u8>,
}

#[cfg(test)]
impl Generated {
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

}

#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    pub read: BTreeMap<String, String>,
    pub results: Results,
}

impl Trace {
    #[cfg(test)]
    pub fn current(&self, experiment: &Experiment) -> bool {
        self.results.reproduces(experiment)
    }

    #[cfg(test)]
    pub fn path(&self, id: &str) -> String {
        format!("evidence/{id}-{:016x}.csv", self.results.digest())
    }

}

#[derive(Clone, Debug, PartialEq)]
pub struct Study {
    pub id: String,
    pub recipe: Recipe,
    #[cfg(test)]
    pub generated: Vec<Generated>,
    pub traces: Vec<Trace>,
}

impl Study {
    pub fn new(id: &str, recipe: Recipe) -> Study {
        Study {
            id: id.to_string(),
            recipe,
            #[cfg(test)]
            generated: Vec::new(),
            traces: Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn recipe_path(&self) -> String {
        format!("experiments/{}.json", self.id)
    }

    #[cfg(test)]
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

    #[cfg(test)]
    pub fn generating(mut self, generated: Generated) -> Study {
        self.generated.push(generated);
        self
    }

    #[cfg(test)]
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

    fn recipe() -> Recipe {
        let circuit = Revision {
            name: "divider".to_string(),
            revision: 1,
            reference: 0,
            elements: Vec::new(),
        };
        Recipe::new(Experiment::new("divider", &circuit, 1, 1), Which::AsDrawn)
    }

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
