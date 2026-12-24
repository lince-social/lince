use crate::form::Form;
use serde_json::{Value as J, json};

macro_rules! whats {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum What { $($(#[$doc])* $name),* }

        impl What {
            pub const ALL: &'static [What] = &[$(What::$name),*];

            pub fn name(self) -> &'static str {
                match self { $(What::$name => stringify!($name)),* }
            }
        }
    };
}

whats! {
    Context,
    PreviewContact,
    PublishContact,
    ImportContact,
    ListContacts,
    InspectContact,
    ExportContact,
    ReviseContact,
    ContactPaths,
    PreviewIdentity,
    AcceptIdentity,
    Analyze,
    SaveQuery,
    LoadQuery,
    ListQueries,
    ResolveMeasurement,
    ClaimPreview,
    ClaimPublish,
    ClaimImport,
    ClaimList,
    ClaimInspect,
    ClaimExport,
    ClaimCheck,
    ClaimInspectSnapshot,
    ClaimCheckSnapshot,
    ClaimRevise,
    OpenSnapshot,
    RecipePreview,
    RecipeSave,
    RecipeList,
    RecipeInspect,
    RecipeRecompute,
    RecipeControl,
    RecipeRevise,
    RootInspect,
    RootExport,
    RootPreview,
    RootAccept,
    ServingPreview,
    ServingPublish,
    ServingList,
    ServingInspect,
    ServingStop,
    CustodyLoad,
    CustodySave,
    CustodyInventory,
    CustodyOutbox,
    CustodyCancel,
    CustodyInspect,
    CustodyCleanup,
    RemotePreview,
    RemoteStart,
    RemoteVerify,
    RemoteCancel,
    RemoteForget,
    RemoteInspect,
    RemoteRetain,
    RemoteContext,
    ArtifactText,
}

impl What {
    pub fn parse(name: &str) -> Option<What> {
        What::ALL.iter().copied().find(|w| w.name() == name)
    }

    pub fn long(self) -> bool {
        matches!(
            self,
            What::Analyze
                | What::ContactPaths
                | What::ClaimCheck
                | What::ClaimCheckSnapshot
                | What::RemotePreview
                | What::RemoteStart
                | What::RemoteVerify
                | What::RecipeRecompute
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrustRun {
    pub what: What,
    pub arg: J,
    pub form: Form,
}

impl TrustRun {
    pub fn spec(&self) -> String {
        json!({ "trust": self.what.name(), "arg": self.arg, "form": self.form.to_json() })
            .to_string()
    }

    pub fn parse(spec: &str) -> Option<TrustRun> {
        let v: J = serde_json::from_str(spec).ok()?;
        let what = What::parse(v.get("trust")?.as_str()?)?;
        Some(TrustRun {
            what,
            arg: v.get("arg").cloned().unwrap_or(J::Null),
            form: Form::from_json(v.get("form")?),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answer(pub J);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::form::{F, T};

    #[test]
    fn every_question_round_trips() {
        let mut form = Form::default();
        form.texts[T::Subject as usize] = "r_subject".into();
        form.flags[F::Receiving as usize] = 1;
        for &what in What::ALL {
            let run = TrustRun {
                what,
                arg: json!({ "record": "r_1", "withdrawn": true }),
                form: form.clone(),
            };
            assert_eq!(TrustRun::parse(&run.spec()), Some(run), "{}", what.name());
        }
        assert_eq!(
            TrustRun::parse(r#"{"life":"ask","what":"x","form":{}}"#),
            None,
            "another component's run"
        );
        assert_eq!(TrustRun::parse(r#"{"trust":"Nothing","form":{}}"#), None);
        assert!(What::Analyze.long() && !What::Context.long());
    }
}
