use super::*;
use protein::{ExtensionInclude, Include, Predicate, Protein};
use serde_json::Value as Json;
use std::collections::BTreeSet;

#[derive(Default)]
struct Access {
    query_rows: BTreeMap<String, Vec<String>>,
    records: BTreeSet<String>,
    proteins: BTreeMap<String, [u8; 32]>,
    details: Vec<String>,
}

async fn lookup(
    engine: &engine::Engine,
    input: Input,
    token: &str,
) -> Result<(String, Json), String> {
    let mut query = Protein {
        source: protein::Source::Record,
        filter: vec![if nucleus::valid_uid(token, "r") {
            Predicate::UidEq(token.into())
        } else if nucleus::valid_slug(token) {
            Predicate::SlugEq(token.into())
        } else {
            return Err("Enter a Record UID or local slug.".into());
        }],
        fields: Some(vec!["uid".into()]),
        include: Include::default(),
        aggregate: None,
        order: vec![],
        limit: Some(2),
    };
    if input == Input::Protein {
        query.filter.push(Predicate::KindEq(
            nucleus::RecordKind::Protein.as_str().into(),
        ));
        query.include.extension = Some(ExtensionInclude {
            namespace: "lince.protein".into(),
        });
        query.fields = Some(vec!["uid".into(), "extension".into()]);
    }
    let rows = protein::execute_for(&engine.store, &query, None)
        .await
        .map_err(|e| e.to_string())?;
    let [row] = rows.as_slice() else {
        return Err("Choose one readable local Record of the requested type.".into());
    };
    let uid = row["uid"].as_str().ok_or("No readable Record identity.")?;
    Ok((uid.into(), row["extension"].clone()))
}

fn record_query(ast: Json) -> Result<Protein, String> {
    let query: Protein =
        serde_json::from_value(ast).map_err(|_| "Choose a saved local Record Protein.")?;
    if query.source != protein::Source::Record || query.aggregate.is_some() {
        return Err("Choose a local Record list without an aggregate.".into());
    }
    protein::validate(&query).map_err(|e| e.to_string())?;
    Ok(query)
}

impl Access {
    fn crossings(&mut self, name: &str, cfg: &Json) -> Result<(), String> {
        for (key, label) in [("enter", "entry"), ("leave", "exit")] {
            if let Some(value) = cfg.get(key).filter(|v| !v.is_null()) {
                let rule = crate::canvas_host::review_area_crossing(value)?;
                self.details.push(format!(
                    "{name} on {label} would change matching Records ({}). Review this rule in the Area before enabling it.",
                    rule.describe()
                ));
            }
        }
        Ok(())
    }

    fn board(&mut self, name: &str, data: &Json) -> Result<(), String> {
        if data.as_object().is_some_and(|m| m.is_empty()) {
            return Ok(());
        }
        let areas = data
            .get("areas")
            .and_then(Json::as_array)
            .filter(|a| a.len() == 1 + lince_components::kanban::COLUMNS.len())
            .ok_or("Review all Kanban Areas before copying.")?;
        for (index, area) in areas.iter().enumerate() {
            let cfg = &area["settings"]["configuration"];
            if ["enter", "leave"]
                .iter()
                .any(|key| cfg["overrides"].get(*key).is_some())
            {
                return Err("Review the column overrides with the Kanban owner.".into());
            }
            for query in [
                &cfg["filter"],
                &cfg["overrides"]["filter"],
                &cfg["protein"]["draft"]["query"],
                &cfg["column_filter"]["draft"]["query"],
                &cfg["change_filter"]["draft"]["query"],
            ] {
                if !query.is_null() && query != "" {
                    record_query(query.clone())?;
                }
            }
            self.crossings(
                &format!("Kanban {name} Area {}", index + 1),
                &cfg["changes"],
            )?;
        }
        Ok(())
    }

    async fn resolve(
        &mut self,
        engine: &engine::Engine,
        input: Input,
        token: &str,
        preview: bool,
    ) -> Result<String, String> {
        if input == Input::Application {
            if !api::declaration::application_id(token) {
                return Err("Enter an application ID without a command or path.".into());
            }
            return Ok(token.into());
        }
        if input == Input::Record && self.records.contains(token)
            || input == Input::Protein && self.proteins.contains_key(token)
        {
            return Ok(token.into());
        }
        if self.records.len() >= api::MAX_PLACEMENTS {
            return Err("Too many Record dependencies to review in one copy.".into());
        }
        let (uid, ast) = lookup(engine, input, token).await?;
        self.records.insert(uid.clone());
        if input == Input::Protein {
            let mut query = record_query(ast)?;
            let digest = nucleus::json::sha256(&query).map_err(|e| e.to_string())?;
            self.proteins.insert(uid.clone(), digest);
            if preview {
                query.limit = Some(query.limit.unwrap_or(21).min(21));
                query.fields = Some(vec!["uid".into()]);
                query.include = Include::default();
                let rows = tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    protein::execute_for(&engine.store, &query, None),
                )
                .await
                .map_err(|_| "The Protein query exceeded five seconds.")?
                .map_err(|e| e.to_string())?;
                let ids = rows
                    .iter()
                    .map(|row| {
                        row["uid"]
                            .as_str()
                            .map(str::to_owned)
                            .ok_or("A saved Protein returned an invalid Record identity.")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let count = ids.len();
                self.query_rows.insert(uid.clone(), ids);
                let count = if count > 20 {
                    "20+".to_owned()
                } else {
                    count.to_string()
                };
                self.details.push(format!(
                    "Saved Protein {uid} currently matches {count} Records."
                ));
            }
        }
        Ok(uid)
    }

    async fn review(
        &mut self,
        engine: &engine::Engine,
        definition: &Definition,
    ) -> Result<(), String> {
        let mut inline = 0;
        for item in &definition.layout.items {
            if item.unavailable() {
                self.details.push(format!(
                    "{} needs {} version {}. This slot will remain inactive.",
                    item.id, item.kind, item.schema
                ));
                continue;
            }
            match item.kind.as_str() {
                "todo" | "kanban" => {
                    let (key, max) = if item.kind == "todo" {
                        ("protein", lince_components::todo::MAX_PROTEIN_BYTES)
                    } else {
                        ("query", lince_components::kanban::MAX_QUERY_BYTES)
                    };
                    if item.kind == "kanban"
                        && let Some(data) = item.state.get("data")
                    {
                        self.board(&item.id, data)?;
                    }
                    let value = item.config.get(key);
                    if let Some(query) = value.filter(|query| query.is_object()) {
                        record_query(query.clone())?;
                        inline += 1;
                    }
                    let raw = value.and_then(Json::as_str).unwrap_or_default();
                    if raw.len() > max {
                        return Err("The component cannot retain this entire Protein.".into());
                    }
                    if nucleus::valid_uid(raw, "r") {
                        self.resolve(engine, Input::Protein, raw, false).await?;
                    } else if !raw.is_empty() {
                        let query =
                            serde_json::from_str(raw).map_err(|_| "Invalid local Record query.")?;
                        record_query(query)?;
                        inline += 1;
                    }
                }
                "calendar" | "boards--calendar" => {
                    if let Some(area) = item.config.get("area") {
                        record_query(area["query"].clone())?;
                        inline += 1;
                    }
                }
                "area" => {
                    if let Some(cfg) = item.config.get("configuration") {
                        self.crossings(&format!("Area {}", item.id), cfg)?;
                    }
                }
                "program" => {
                    if let Some(id) = item.config.get("app_id").and_then(Json::as_str) {
                        self.details
                            .push(format!("{} waits for a matching {id} window.", item.id));
                    }
                }
                _ => (),
            }
            for uid in &item.bindings {
                self.resolve(engine, Input::Record, uid, false).await?;
            }
        }
        if inline > 0 {
            self.details.push(format!(
                "{inline} local Record queries will subscribe after creation."
            ));
        }
        Ok(())
    }
}

pub(super) struct Bound {
    pub definition: Definition,
    pub summary: String,
    pub proof: [u8; 32],
}

pub(super) async fn resolve(
    engine: &engine::Engine,
    template: &Template,
    values: &BTreeMap<String, String>,
    preview: bool,
) -> Result<Bound, String> {
    let selections = template.selections();
    if !template
        .inputs()
        .keys()
        .filter(|k| !selections.contains_key(*k))
        .eq(values.keys())
    {
        return Err("Fill in each declared input.".into());
    }
    let mut access = Access::default();
    let mut resolved = BTreeMap::new();
    let mut lists = BTreeMap::new();
    for (name, kind) in template.inputs() {
        if selections.contains_key(name) {
            continue;
        }
        let value = access
            .resolve(
                engine,
                *kind,
                values[name].trim(),
                preview || !selections.is_empty(),
            )
            .await?;
        access.details.push(format!(
            "{name} → {value} for {}.",
            template.destinations(name).collect::<Vec<_>>().join(", ")
        ));
        if !selections.is_empty() && *kind == Input::Protein {
            lists.insert(
                name.clone(),
                access
                    .query_rows
                    .get(&value)
                    .ok_or("Missing reviewed Protein rows.")?
                    .clone(),
            );
        }
        resolved.insert(name.clone(), value);
    }
    if !selections.is_empty() {
        let source = template.clone();
        let selected = tokio::task::spawn_blocking(move || source.select(&lists))
            .await
            .map_err(|_| "Setup evaluation stopped.")??;
        for (name, uid) in selected {
            let record = access.resolve(engine, Input::Record, &uid, false).await?;
            access.details.push(format!(
                "{name} → {record} for {}.",
                template.destinations(&name).collect::<Vec<_>>().join(", ")
            ));
            resolved.insert(name, record);
        }
    }
    let definition = template.bind(&resolved)?;
    access.review(engine, &definition).await?;
    let proof = nucleus::json::sha256(&(&resolved, &access.records, &access.proteins))
        .map_err(|e| e.to_string())?;
    Ok(Bound {
        definition,
        summary: access.details.join(" "),
        proof,
    })
}

pub(super) fn summary(definition: &Definition) -> String {
    let mut kinds = BTreeMap::<&str, usize>::new();
    let mut records = BTreeSet::new();
    for item in &definition.layout.items {
        *kinds.entry(&item.kind).or_default() += 1;
        records.extend(item.bindings.iter().map(String::as_str));
    }
    let kinds = kinds
        .into_iter()
        .map(|(kind, n)| format!("{n} × {kind}"))
        .collect::<Vec<_>>()
        .join(", ");
    let records = records.into_iter().collect::<Vec<_>>().join(", ");
    format!(
        "Create a private copy of “{}” with {} items ({kinds}). {} Notes, labels and descriptions may contain personal text. Rules and Areas start paused. Physics is off. This adds no permissions, launches no apps, publishes nothing and changes no Records. The original files stay separate.",
        definition.name,
        definition.layout.items.len(),
        if records.is_empty() {
            "No Record references.".into()
        } else {
            format!("Uses existing Records {records}.")
        }
    )
}

pub(super) async fn inspect(
    engine: &engine::Engine,
    target: &str,
    active: u64,
    placements: &BTreeSet<String>,
) -> Result<u64, String> {
    let mut offset = 0;
    let mut revision = None;
    loop {
        let api::Response::Snapshot { snapshot } = canvas(
            engine,
            Some(target.into()),
            api::Request::Inspect {
                workspace: placements.is_empty().then_some(active),
                selected_only: false,
                offset,
                limit: if placements.is_empty() { 1 } else { 32 },
            },
        )
        .await?
        else {
            return Err("Missing workspace inspection.".into());
        };
        if snapshot.active_workspace != active || revision.is_some_and(|r| r != snapshot.revision) {
            return Err("The active workspace changed. Review again.".into());
        }
        if placements.is_empty() {
            return Ok(snapshot.revision);
        }
        if let Some(item) = snapshot
            .placements
            .iter()
            .find(|p| placements.contains(&p.id))
        {
            let name = snapshot
                .workspaces
                .iter()
                .find(|s| s.id == item.workspace)
                .map(|s| s.name.as_str())
                .unwrap_or("the existing workspace");
            return Err(format!(
                "This template has already been set up in “{name}”. The existing items and your edits were kept."
            ));
        }
        let Some(next) = snapshot.next_offset else {
            return Ok(snapshot.revision);
        };
        if next <= offset {
            return Err("Unable to verify the existing setup.".into());
        }
        revision = Some(snapshot.revision);
        offset = next;
    }
}

pub(super) async fn preview(
    engine: &engine::Engine,
    selection: Arc<Selection>,
    values: BTreeMap<String, String>,
) -> Result<Proposal, String> {
    selection.source.check(engine)?;
    let bound = resolve(engine, &selection.template, &values, true).await?;
    let request_id = selection.template.setup_request(&selection.canvas)?;
    let key = request_id.clone();
    let is_setup = !selection.template.inputs().is_empty();
    let (summary, source, placements, export) = tokio::task::spawn_blocking(move || {
        let definition = &bound.definition;
        let expanded = definition.copy(&key)?;
        let mut placements = BTreeSet::new();
        if is_setup {
            for action in expanded.operations() {
                if let api::Mutation::AddWithMetadata { placement, .. } = action {
                    placements.insert(placement.clone());
                }
            }
        }
        let export = Template::export(definition).and_then(|template| {
            let project = template.render(false)?;
            if !project.parts.is_empty() || project.root.len() > api::MAX_BYTES {
                return Err("A portable template must fit one 256 KiB Lingua file.".into());
            }
            let inputs = template
                .inputs()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let note = if inputs.is_empty() {
                "The template needs no local inputs.".into()
            } else {
                format!("Template inputs {inputs} will replace local bindings.")
            };
            Ok(Export {
                note,
                bytes: Arc::from(project.root.into_bytes()),
            })
        });
        Ok::<_, String>((
            summary(definition),
            definition.render()?,
            placements,
            export,
        ))
    })
    .await
    .map_err(|e| e.to_string())??;
    let revision = inspect(engine, &selection.canvas, selection.active, &placements).await?;
    let request = api::Request::Mutate {
        request_id,
        expected_revision: revision,
        mutation: api::Mutation::CreateFrom { source },
    };
    request.validate()?;
    selection.source.check(engine)?;
    Ok(Proposal {
        selection,
        values,
        proof: bound.proof,
        request,
        summary: format!("{summary} {}", bound.summary),
        export,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn setup_previews_the_disarmed_board_and_rejects_bad_record_rules() {
        let query: Json = serde_json::from_str(&crate::component_settings::kanban_query()).unwrap();
        let mut data =
            json!({"areas":vec![json!({"settings":{"configuration":{"filter":query}}});8]});
        data["areas"][1]["settings"]["configuration"]["changes"] = json!({
            "enter":{"quantity":"+=0.125","assert":["waiting"],"retract":[]}
        });
        let mut access = Access::default();
        access.board("review", &data).unwrap();
        assert!(
            access
                .details
                .iter()
                .any(|detail| detail.contains("+=0.125")
                    && detail.contains("waiting")
                    && detail.contains("before enabling"))
        );
        let mut bad = data.clone();
        bad["areas"][1]["settings"]["configuration"]["changes"]["enter"]["assign"] =
            json!(["private-person"]);
        assert!(access.board("review", &bad).is_err());
        bad = data.clone();
        bad["areas"][1]["settings"]["configuration"]["changes"]["enter"]["quantity"] = json!("/=0");
        assert!(access.board("review", &bad).is_err());
        data["areas"][2]["settings"]["configuration"]["filter"] = json!({"source":"unsupported"});
        assert!(access.board("review", &data).is_err());
    }
}
