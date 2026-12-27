use super::*;
use nucleus::component::ComponentState;

struct Binding<'a> {
    kind: &'static str,
    key: &'static str,
    uid: &'a str,
}

impl<'a> Binding<'a> {
    fn read(component: &'a api::Component) -> Option<Self> {
        match component {
            api::Component::Builtin {
                state:
                    ComponentState::Record {
                        record,
                        start_call: None,
                        ..
                    },
            } => Some(Self {
                kind: "record",
                key: "",
                uid: record,
            }),
            api::Component::Native {
                kind,
                settings,
                bindings,
            } => {
                let (kind, key) = match kind.as_str() {
                    "todo" => ("todo", "todo.protein"),
                    "kanban" => ("kanban", "kanban.query"),
                    _ => return None,
                };
                let [uid] = bindings.as_slice() else {
                    return None;
                };
                if settings.get(key)?.as_str()? != uid
                    || settings
                        .get("state")
                        .and_then(Json::as_str)
                        .is_some_and(|s| s.contains(uid))
                {
                    return None;
                }
                Some(Self { kind, key, uid })
            }
            _ => None,
        }
    }

    fn digest(&self, id: &str) -> Result<[u8; 32], String> {
        nucleus::json::sha256(&(id, self.kind, self.uid)).map_err(|e| e.to_string())
    }

    fn input(&self) -> Input {
        if self.kind == "record" {
            Input::Record
        } else {
            Input::Protein
        }
    }

    fn replace(&self, live: &api::Placement, next: &str) -> api::Mutation {
        let placement = live.id.clone();
        let mut component = live.component.clone();
        if let api::Component::Native {
            settings, bindings, ..
        } = &mut component
        {
            settings.insert(self.key.into(), Json::String(next.into()));
            bindings[0] = next.into();
            api::Mutation::Configure {
                placement,
                component,
            }
        } else {
            api::Mutation::Rebind {
                placement,
                records: BTreeMap::from([(self.uid.into(), next.into())]),
            }
        }
    }
}

pub(in super::super) struct Edit {
    pub plan: journal::Plan,
    prior: BTreeMap<String, (Input, String)>,
    proteins: BTreeMap<String, [u8; 32]>,
}

impl Edit {
    pub(in super::super) async fn check(
        &self,
        engine: &engine::Engine,
        live: &Inspection,
    ) -> Result<(), String> {
        let mut access = Access::default();
        for (id, (kind, uid)) in &self.prior {
            if !live.items.get(id).is_some_and(|item| {
                item.workspace == self.plan.active
                    && Binding::read(&item.component).is_some_and(|binding| binding.uid == uid)
            }) {
                return Err("The previous binding changed. Review setup again.".into());
            }
            access.resolve(engine, *kind, uid, false).await?;
        }
        if self.proteins != access.proteins
            || self.plan.approvals.baseline(
                live.revision,
                self.plan.active,
                &self.plan.after.key,
            )? != self.plan.before
        {
            return Err("A previous input changed. Preview the refresh again.".into());
        }
        Ok(())
    }

    pub(in super::super) fn placements(&self) -> BTreeSet<String> {
        self.plan.after.bindings.keys().cloned().collect()
    }
}

pub(super) async fn review(
    engine: &engine::Engine,
    approvals: journal::Approvals,
    selection: &Selection,
    live: &Inspection,
    key: String,
    copy: api::Mutation,
    labels: BTreeMap<String, String>,
) -> Result<(api::Mutation, Option<String>, Edit), String> {
    let active = selection.active;
    let before = approvals.baseline(live.revision, active, &key)?;
    if before.is_none() && !live.items.is_empty() {
        return Err(
            "This setup has existing items without a verified history. Your edits were kept."
                .into(),
        );
    }
    let mut after = before.clone().unwrap_or_else(|| journal::Baseline {
        key,
        bindings: BTreeMap::new(),
    });
    let mut access = Access::default();
    let mut prior = BTreeMap::new();
    let mut mutations = Vec::new();
    let mut changes = Vec::new();
    let mut kept = Vec::new();
    for action in copy.operations() {
        let api::Mutation::AddWithMetadata {
            placement,
            component,
            ..
        } = action
        else {
            continue;
        };
        let Some(label) = labels.get(placement) else {
            continue;
        };
        let Some(to) = Binding::read(component) else {
            kept.push(label.as_str());
            continue;
        };
        if let Some(existing) = &before {
            let Some(item) = live.items.get(placement).filter(|p| p.workspace == active) else {
                kept.push(label.as_str());
                continue;
            };
            let Some(from) = Binding::read(&item.component) else {
                kept.push(label.as_str());
                continue;
            };
            if from.kind != to.kind
                || existing.bindings.get(placement) != Some(&from.digest(placement)?)
            {
                kept.push(label.as_str());
                continue;
            }
            if from.uid == to.uid {
                continue;
            }
            access
                .resolve(engine, from.input(), from.uid, false)
                .await?;
            prior.insert(placement.clone(), (from.input(), from.uid.to_string()));
            mutations.push(from.replace(item, to.uid));
            changes.push(format!(
                "{label} ({placement}) from {} to {}.",
                from.uid, to.uid
            ));
        }
        after
            .bindings
            .insert(placement.clone(), to.digest(placement)?);
    }
    let (mutation, summary) = if before.is_none() {
        (copy, None)
    } else {
        let protected = if kept.is_empty() {
            String::new()
        } else {
            format!(
                " Kept edited, missing or owner-managed items unchanged ({}).",
                kept.join(", ")
            )
        };
        if mutations.is_empty() {
            return Err(format!(
                "This template has already been set up. No binding changes to apply.{protected}"
            ));
        }
        let summary = format!(
            "Refresh {} existing bindings in this workspace. {} Keep layout, settings, added items and deleted items as they are. This changes no Records or permissions.{protected}",
            mutations.len(),
            changes.join(" ")
        );
        (api::Mutation::Batch { mutations }, Some(summary))
    };
    Ok((
        mutation,
        summary,
        Edit {
            plan: journal::Plan {
                approvals,
                active,
                before,
                after,
            },
            prior,
            proteins: access.proteins,
        },
    ))
}
