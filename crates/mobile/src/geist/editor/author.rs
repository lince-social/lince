//! Pin the selected revision in a Karma draft or Act route. Editing the draft
//! never installs or enables it, even when a job returned a new artifact.
use bevy::prelude::World;
use nucleus::{
    geist::{Action, Call, Draft, Request},
    karma::{Consequence, GeistBinding, rule_field::RuleConsequence},
};
use serde_json::json;

use super::{Editor, Mobile, binding, error, put, read};

pub(super) const DEFAULT_BINDING: &str =
    r#"{"operation":"decide","budget_ms":10000,"review":true}"#;
pub(super) const DEFAULT_BRANCH: &str = r#"{"do":"inspect"}"#;

fn activation(state: &Mobile) -> Result<GeistBinding, String> {
    let revision = binding(state)?;
    let mut options: serde_json::Value =
        serde_json::from_str(&read(state, "activation", DEFAULT_BINDING)).map_err(error)?;
    let fields = options
        .as_object_mut()
        .ok_or("Use a Karma activation object")?;
    fields.insert("uid".into(), revision.uid.into());
    fields.insert("revision".into(), revision.revision.into());
    let binding: GeistBinding = serde_json::from_value(options).map_err(error)?;
    binding.validate()?;
    Ok(binding)
}

pub(super) fn consequence(world: &mut World) -> Result<(), String> {
    let state = world.resource::<Mobile>();
    let target = read(state, "target", "");
    if target.trim().is_empty() {
        return Err("Choose a destination Record".into());
    }
    let source = RuleConsequence {
        target,
        consequences: vec![Consequence::InvokeGeist {
            binding: activation(state)?,
        }],
    }
    .as_text();
    RuleConsequence::parse(&source)?;
    crate::pages::write_karma_consequence(world, source)
}

pub(super) fn edit(world: &mut World, action: Editor) -> Result<(), String> {
    let state = world.resource::<Mobile>();
    let source = read(state, "draft", "");
    let mut draft: Draft = if source.trim().is_empty()
        && matches!(&action, Editor::AddReading | Editor::AddAction)
    {
        serde_json::from_value(json!({"name":"Behavior","reads":{},"runtime":"rule","budget_ms":10000,"result":{"read":"/reads"}})).map_err(error)?
    } else {
        serde_json::from_str(&source).map_err(error)?
    };
    match action {
        Editor::AddReading | Editor::AddAction => {
            let call: Call =
                serde_json::from_str(&read(state, "call", super::DEFAULT_CALL)).map_err(error)?;
            call.validate()?;
            if call.owner == "mobile" && super::catalog::operator_only(&call.member) {
                return Err("Choose a delegable control".into());
            }
            if matches!(action, Editor::AddReading) {
                let key = read(state, "reading", "input");
                if draft.reads.contains_key(&key) {
                    return Err("Choose a new reading name".into());
                }
                draft.reads.insert(key, call);
            } else {
                draft.actions.push(Action {
                    call,
                    when: None,
                    slots: Default::default(),
                    review: true,
                });
            }
        }
        Editor::Grant => {
            let program = read(state, "program", "");
            if !draft.karma.contains(&program) {
                draft.karma.push(program);
            }
        }
        Editor::Fiote(allow) => {
            let uid = read(state, "fiote", "").trim().to_owned();
            if uid.is_empty() {
                return Err("Choose a Fiote or conversation UID".into());
            }
            draft.fiotes.retain(|current| current != &uid);
            if allow {
                draft.fiotes.push(uid);
            }
        }
        Editor::Runtime => {
            draft.runtime =
                serde_json::from_str(&read(state, "runtime", r#""rule""#)).map_err(error)?;
        }
        _ => return Err("Choose a draft edit".into()),
    }
    draft.validate()?;
    put(
        world,
        "draft",
        serde_json::to_string_pretty(&draft).map_err(error)?,
    );
    Ok(())
}

pub(super) fn request(state: &Mobile, action: Editor) -> Result<Request, String> {
    let program = || read(state, "program", "");
    let job = || read(state, "job", "");
    Ok(match action {
        Editor::Job(name) => {
            let provider = read(state, "provider", "");
            Request::Train {
                operation: json!({(name):{"id":job()}}),
                provider: (!provider.is_empty()).then_some(provider),
            }
        }
        Editor::Publish => Request::Model {
            task: json!({"job":job()}),
        },
        Editor::Attach(attach) => Request::Provider {
            name: read(state, "connection", "laboratory"),
            socket: attach.then(|| read(state, "socket", "")),
        },
        Editor::Site => Request::Site {
            branch: read(state, "branch", "main"),
            operation: serde_json::from_str(&read(state, "site", DEFAULT_BRANCH)).map_err(error)?,
        },
        Editor::Connect(attach) => Request::Connect {
            program: program(),
            template: read(state, "template", ""),
            target: read(state, "target", ""),
            binding: attach.then(|| activation(state)).transpose()?,
        },
        Editor::Trigger => Request::Trigger {
            program: program(),
            ticket: nucleus::new_uid("trigger"),
        },
        _ => return Err("Choose an operation".into()),
    })
}
