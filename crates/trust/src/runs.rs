//! The runs the Trust Castle starts (`World::run`, Content's C-122): every question it asks of the
//! Cell is a run — an analysis, a path search and asking around are long work the user can Stop,
//! and every one of them is answered with data. The contract with the Program's adapter, typed,
//! with one source of truth: the component starts a run with [`TrustRun::spec`]; the adapter
//! (`crates/interface/src/adapter/trust.rs`) reads it with [`TrustRun::parse`], builds the backend's
//! request from the [`Form`] (what the user typed, checked there: a refusal is the run's error, in
//! the user's words), and answers with an [`Answer`].
//!
//! An answer is the Cell's reply as JSON, its `kind` saying what it is (`contact_context`,
//! `query_analysis`, `claim_check`, `remote_progress`, …), with what the adapter adds:
//!
//! - `form`: a patch of the form ([`crate::form`]) when the reply fills fields — a saved query
//!   loaded, a claim or a recipe revised, custody settings read, an activity definition resolved;
//! - `notice`: a line for the status when the reply is only a patch (`kind: "form"`);
//! - `text`: the canonical bytes of a signed original as text (`kind: "text"`), for the clipboard;
//! - `decimal` beside every `ieee754_binary64`: the recorded number as the Cell writes it;
//! - `offer_hash` on a custody delivery whose offer can still be cancelled;
//! - an identity reply as `{"kind": "identity", "value": ..}`, an activity definition as
//!   `{"kind": "measurement", "measurement": ..}`.
//!
//! [`What::RemoteStart`] is the one run that reports as it goes: it starts the reviewed questions
//! and follows the job once a second, each `remote_progress` its partial result, until the job
//! rests; stopping it makes the Cell forget the job.

use crate::form::Form;
use serde_json::{Value as J, json};

macro_rules! whats {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        /// A question of the Trust Castle. Its argument is JSON: nothing, a Record uid, a page
        /// cursor (or null), or an object the variant names.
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
    /// The identity choices: the acting Person, this Organ, whether the Person administers it,
    /// the profiles to choose from.
    Context,
    PreviewContact,
    /// Argument: the `contact_review` reply.
    PublishContact,
    ImportContact,
    /// Argument: the page cursor.
    ListContacts,
    /// Argument: the disclosure's Record.
    InspectContact,
    ExportContact,
    /// Argument: `{document, withdrawn}`; answered with a patch.
    ReviseContact,
    ContactPaths,
    /// The signing key inside the disclosure in the import field, to compare.
    PreviewIdentity,
    /// Argument: the `person_key_preview` value shown.
    AcceptIdentity,
    Analyze,
    SaveQuery,
    /// Argument: the saved query's Record.
    LoadQuery,
    ListQueries,
    /// The exact versions of the activity and unit Concepts typed.
    ResolveMeasurement,
    ClaimPreview,
    /// Argument: the `claim_review` reply.
    ClaimPublish,
    ClaimImport,
    ClaimList,
    ClaimInspect,
    ClaimExport,
    ClaimCheck,
    ClaimInspectSnapshot,
    ClaimCheckSnapshot,
    /// Argument: `{document, withdrawn}`; answered with a patch.
    ClaimRevise,
    /// Argument: `{document, notice}`: a signed claim document to inspect as a profile snapshot
    /// (the notice optional); a patch.
    OpenSnapshot,
    RecipePreview,
    /// Argument: the `recipe_review` reply.
    RecipeSave,
    RecipeList,
    RecipeInspect,
    RecipeRecompute,
    /// Argument: `{record, revision, mode}`, the mode "paused", "enabled" or "revoked".
    RecipeControl,
    /// Argument: the recipe; a patch.
    RecipeRevise,
    RootInspect,
    RootExport,
    RootPreview,
    /// Argument: the `organ_root_preview` value shown.
    RootAccept,
    ServingPreview,
    /// Argument: the `serving_preview` reply.
    ServingPublish,
    ServingList,
    ServingInspect,
    /// Argument: the approval's Record, which is deleted.
    ServingStop,
    CustodyLoad,
    CustodySave,
    /// Argument: the page cursor (a number).
    CustodyInventory,
    CustodyOutbox,
    /// Argument: `{record, offer_hash}`.
    CustodyCancel,
    CustodyInspect,
    CustodyCleanup,
    RemotePreview,
    /// Argument: the `remote_review` reply. Reports as it goes.
    RemoteStart,
    /// Argument: the job.
    RemoteVerify,
    RemoteCancel,
    RemoteForget,
    /// Argument: `{job, artifact}`, the artifact's hash.
    RemoteInspect,
    /// Argument: the artifact shown, retained as an owned copy.
    RemoteRetain,
    /// Argument: the `remote_verified` reply: its public proof sources and contact subjects join
    /// the form (a patch).
    RemoteContext,
    /// Argument: `{artifact, notice}`: a signed original, answered with its canonical text.
    ArtifactText,
}

impl What {
    pub fn parse(name: &str) -> Option<What> {
        What::ALL.iter().copied().find(|w| w.name() == name)
    }

    /// Long work: an analysis, a path search, a check against evidence, asking around. The others
    /// are short questions.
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

/// A run of the Trust Castle.
#[derive(Clone, Debug, PartialEq)]
pub struct TrustRun {
    pub what: What,
    pub arg: J,
    pub form: Form,
}

impl TrustRun {
    /// The run's spec, as `World::run` sends it.
    pub fn spec(&self) -> String {
        json!({ "trust": self.what.name(), "arg": self.arg, "form": self.form.to_json() })
            .to_string()
    }

    /// The Trust run a spec names, if it is one (the adapter's side).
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

/// The Cell's answer: plain JSON as the module describes it.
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
