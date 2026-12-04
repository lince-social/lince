use super::{DemeterCastle, Effect, Reply, Tab, edited, editor, page};
use engine::demeter::{Command, Config};
use nucleus::demeter::{self, Profile};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

fn refs(catalog: &Value) -> Vec<String> {
    catalog["references"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["uid"].as_str().map(str::to_owned))
        .collect()
}

fn solve_status(data: &Value) -> String {
    let state = data["state"].as_str().unwrap_or("unknown");
    match data["message"].as_str() {
        Some(message) => format!("Solve {state}: {message}"),
        None => format!("Solve {state}"),
    }
}

fn offer(s: &mut DemeterCastle, data: &Value) -> Result<(), String> {
    let id = data["offer"]
        .as_str()
        .ok_or("The offer was not returned.")?;
    let market = &data["market"];
    let food = market["offer"]["food"]
        .as_str()
        .ok_or("The offer has no food.")?;
    let vendor = &market["vendor"];
    if let Some(rows) = s.catalog["offers"].as_array() {
        let replaced: Vec<_> = rows
            .iter()
            .filter(|v| v["market"]["offer"]["food"] == food && &v["market"]["vendor"] == vendor)
            .filter_map(|v| v["uid"].as_str())
            .collect();
        s.config
            .offers
            .retain(|offer| !replaced.contains(&offer.as_str()));
    }
    if !s.config.offers.iter().any(|offer| offer == id) {
        s.config.offers.push(id.to_owned());
    }
    let catalog = s.catalog.edit();
    if !catalog.is_object() {
        *catalog = json!({});
    }
    if !catalog["offers"].is_array() {
        catalog["offers"] = json!([]);
    }
    if let Some(rows) = catalog["offers"].as_array_mut() {
        rows.retain(|row| row["uid"] != id);
        rows.push(json!({"uid": id, "market": market}));
    }
    let key = format!("{food}|offer:id");
    if s.drafts.get(&key).is_some_and(|offer| offer == id) {
        s.drafts.remove(&key);
    }
    edited(s);
    Ok(())
}

pub(super) fn apply(
    s: &mut DemeterCastle,
    kind: Reply,
    data: Value,
) -> Result<Vec<Effect>, String> {
    let _span = nucleus::performance::Span::new("demeter-reply-application");
    let mut followups = Vec::new();
    let status: String = match kind {
        Reply::Catalog => {
            s.ready = true;
            if s.config.references.is_empty() && s.config.profile.is_some() {
                let references = refs(&data);
                if !references.is_empty() {
                    s.config.references = references;
                    s.edit_version = s.edit_version.saturating_add(1);
                }
            }
            s.catalog = data.into();
            "Catalogue refreshed. Select foods and enter local offers.".into()
        }
        Reply::Composition(food) => {
            if s.selected_food.as_deref() != Some(&food) {
                return Ok(Vec::new());
            }
            s.composition = Some(Arc::new(data["composition"].clone()));
            "Food composition loaded.".into()
        }
        Reply::ProfileRecord(version) => {
            if s.edit_version != version {
                return Ok(vec![Effect::Status(
                    "Profile reply received. Your newer editor changes are preserved.".into(),
                )]);
            }
            let record = data["record"]
                .as_str()
                .ok_or("The profile Record was not returned.")?;
            let profile = Profile::deserialize(&data["profile"]).map_err(|e| e.to_string())?;
            s.config.profile_record = Some(record.to_owned());
            s.config.profile = Some(profile);
            for key in [
                "profile-record",
                "age",
                "height",
                "weight",
                "activity",
                "energy",
            ] {
                s.drafts.remove(key);
            }
            if s.config.references.is_empty() {
                s.config.references = refs(&s.catalog);
            }
            edited(s);
            "Profile linked. Save the plan to use this Record.".into()
        }
        Reply::Shopping => {
            if s.plan.is_none() || data["plan"].as_str() != s.plan.as_deref() {
                return Ok(Vec::new());
            }
            s.shopping = Some(Arc::new(data));
            "Shopping list updated.".into()
        }
        Reply::ShoppingReminder => {
            followups.extend(page(s));
            "Frequency, Karma rule, and shopping Protein saved.".into()
        }
        Reply::Vocabulary => {
            let price = data["price_predicate"]
                .as_str()
                .ok_or("The price predicate was not returned.")?;
            let catalog = s.catalog.edit();
            if !catalog.is_object() {
                *catalog = json!({});
            }
            if !catalog["vocabulary"].is_object() {
                catalog["vocabulary"] = json!({});
            }
            catalog["vocabulary"]["price"] = json!(price);
            "Local price assertion and units are ready.".into()
        }
        Reply::Offer => {
            offer(s, &data)?;
            "Price assertion saved. Save the plan to use this observation.".into()
        }
        Reply::Save(solve, version) => {
            let plan = data["plan"]
                .as_str()
                .ok_or("Plan save returned no identity.")?;
            let revision = data["saved"]["revision"]
                .as_u64()
                .ok_or("Plan save returned no revision.")?;
            if s.plan.as_ref().is_some_and(|current| current != plan) || revision < s.revision {
                return Ok(Vec::new());
            }
            let current_config = if s.edit_version == version {
                Some(Config::deserialize(&data["saved"]["config"]).map_err(|e| e.to_string())?)
            } else {
                None
            };
            s.plan = Some(plan.to_owned());
            s.revision = revision;
            s.stale = true;
            if let Some(config) = current_config {
                s.config = config;
                s.changed = false;
                editor::retain_auxiliary(&mut s.drafts);
                if solve {
                    followups.push(Effect::Request(
                        Command::Solve {
                            plan: plan.to_owned(),
                            options: nucleus::optimization::Options {
                                time_limit_ms: s.budget_ms,
                                slice_ms: 100,
                            },
                        },
                        Reply::Start(revision),
                    ));
                }
                "Plan saved.".into()
            } else {
                "An earlier edit was saved. Save your newer edits before solving.".into()
            }
        }
        Reply::Inspect(target) => {
            if s.plan.as_deref() != Some(&target) || data["plan"].as_str() != Some(&target) {
                return Ok(Vec::new());
            }
            let revision = data["saved"]["revision"]
                .as_u64()
                .ok_or("The plan has no saved revision.")?;
            if revision < s.revision {
                return Ok(Vec::new());
            }
            if !s.changed {
                let mut config =
                    Config::deserialize(&data["saved"]["config"]).map_err(|e| e.to_string())?;
                if let Ok(profile) = Profile::deserialize(&data["linked_profile"]) {
                    config.profile = Some(profile);
                }
                if !config
                    .foods
                    .iter()
                    .any(|food| Some(&food.food) == s.selected_food.as_ref())
                {
                    s.selected_food = config.foods.first().map(|food| food.food.clone());
                    s.composition = None;
                    s.composition_expanded = false;
                }
                s.config = config;
                s.revision = revision;
                editor::retain_auxiliary(&mut s.drafts);
            }
            s.stale = data["last"]["stale"].as_bool().unwrap_or(true) || s.changed;
            s.managed_tasks = Arc::new(data["tasks"].as_array().cloned().unwrap_or_default());
            let run = data["saved"]["last_run"].as_str().map(str::to_owned);
            if s.run != run {
                s.result = None;
                s.projection = None;
                s.running = false;
                s.meal_day = 0;
            }
            s.run = run;
            s.run_revision = (!s.stale).then_some(revision);
            if let Some(run) = &s.run {
                followups.push(Effect::Request(
                    Command::Poll { run: run.clone() },
                    Reply::Poll,
                ));
            }
            followups.extend(page(s));
            data["error"]
                .as_str()
                .unwrap_or("Plan loaded. Local unsaved editor values are preserved.")
                .into()
        }
        Reply::Start(revision) => {
            if s.run_revision.is_some_and(|running| running > revision) {
                return Ok(Vec::new());
            }
            let run = data["run"]
                .as_str()
                .ok_or("The Cell returned no solve identity.")?;
            s.run = Some(run.to_owned());
            s.run_revision = Some(revision);
            s.stale = s.changed || s.revision != revision;
            s.result = None;
            s.projection = None;
            s.meal_day = 0;
            s.tab = Tab::Results;
            s.running = true;
            "Solving in the background. You can cancel this run.".into()
        }
        Reply::Poll => {
            if s.run.is_none()
                || data["run"].as_str() != s.run.as_deref()
                || data["plan"].as_str() != s.plan.as_deref()
            {
                return Ok(Vec::new());
            }
            s.running = matches!(data["state"].as_str(), Some("running" | "cancelling"));
            let status = solve_status(&data);
            if !data["result"].is_object() {
                nucleus::performance::add("demeter-status-only-replies", 1);
                return Ok(vec![Effect::Status(status)]);
            }
            let result =
                demeter::Outcome::deserialize(&data["result"]).map_err(|e| e.to_string())?;
            s.result = Some(Arc::new(result));
            if let Some(tasks) = data["managed_tasks"].as_array() {
                s.managed_tasks = Arc::new(tasks.clone());
            }
            if let Some(error) = data["shopping_error"].as_str() {
                format!("{status} Shopping list update failed: {error}")
            } else if data["shopping_published"] == true {
                followups.extend(page(s));
                format!("{status} Shopping list updated.")
            } else {
                status
            }
        }
        Reply::Project | Reply::Accept => {
            if s.plan.is_none() || data["plan"].as_str() != s.plan.as_deref() {
                return Ok(Vec::new());
            }
            let result =
                demeter::Outcome::deserialize(&data["result"]).map_err(|e| e.to_string())?;
            let projection = demeter::production::Projection::deserialize(&data["projection"])
                .map_err(|e| e.to_string())?;
            if let Some(tasks) = data["managed_tasks"].as_array() {
                s.managed_tasks = Arc::new(tasks.clone());
            }
            s.result = Some(Arc::new(result));
            s.projection = Some(Arc::new(projection));
            s.tab = Tab::Production;
            if data["accepted"] == true {
                format!(
                    "Tasks accepted. {} completed, started, or ongoing-care tasks were preserved.",
                    data["preserved"].as_u64().unwrap_or(0)
                )
            } else {
                "Review the dated tasks and gaps, then accept them.".into()
            }
        }
    };
    followups.insert(0, Effect::Status(status));
    Ok(followups)
}
