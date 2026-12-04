//! Local Demeter editor actions. The host delivers requests to the Castle's
//! Cell and matches replies to its current editor session.
use super::{DemeterCastle, Operation, Reply, Tab, editor};
use engine::demeter::Command;
use nucleus::demeter::{self, Acquisition, Bounds, FoodBound, FoodChoice, Period};
use serde_json::Value;

mod replies;

pub(super) enum Effect {
    Request(Command, Reply),
    Status(String),
    OpenRecord(String),
    ShoppingProtein(String),
    OpenShoppingRule(String),
    Sources,
}

pub(super) fn can_navigate_with_invalid_draft(op: &Operation) -> bool {
    matches!(
        op,
        Operation::Tab(_)
            | Operation::OpenShoppingRule(_)
            | Operation::New
            | Operation::Refresh
            | Operation::Open(_)
            | Operation::Cancel
            | Operation::Sources
            | Operation::Reference(_)
    )
}

fn edited(s: &mut DemeterCastle) {
    s.changed = true;
    s.stale = true;
    s.edit_version = s.edit_version.saturating_add(1);
}

fn save(s: &DemeterCastle, solve: bool) -> Effect {
    Effect::Request(
        Command::Save {
            plan: s.plan.clone(),
            expected_revision: s.revision,
            config: s.config.clone(),
        },
        Reply::Save(solve, s.edit_version),
    )
}

fn inspect(plan: String) -> Effect {
    Effect::Request(
        Command::Inspect { plan: plan.clone() },
        Reply::Inspect(plan),
    )
}

/// What the page reads from the Cell when it opens: the selected food's composition on Foods /
/// prices, the plan's shopping list on Results.
fn page(s: &DemeterCastle) -> Option<Effect> {
    match s.tab.page() {
        Tab::Foods => {
            let food = s.selected_food.clone()?;
            Some(Effect::Request(
                Command::FoodComposition { food: food.clone() },
                Reply::Composition(food),
            ))
        }
        Tab::Results => Some(Effect::Request(
            Command::Shopping {
                plan: s.plan.clone()?,
            },
            Reply::Shopping,
        )),
        _ => None,
    }
}

pub(super) fn poll(s: &DemeterCastle) -> Option<(Command, Reply)> {
    if !s.running {
        return None;
    }
    Some((
        Command::Poll {
            run: s.run.clone()?,
        },
        Reply::Poll,
    ))
}

pub(super) fn failed(s: &mut DemeterCastle, kind: &Reply) {
    match kind {
        Reply::Catalog => s.ready = true,
        Reply::Start(_) | Reply::Poll => s.running = false,
        _ => {}
    }
}

pub(super) fn reply(
    s: &mut DemeterCastle,
    kind: Reply,
    data: Value,
) -> Result<Vec<Effect>, String> {
    replies::apply(s, kind, data)
}

pub(super) fn act(s: &mut DemeterCastle, op: Operation) -> Result<Vec<Effect>, String> {
    use Operation::*;
    let mut effects = Vec::new();
    match op {
        Refresh => {
            effects.push(Effect::Request(Command::Catalog, Reply::Catalog));
            effects.extend(s.plan.clone().map(inspect));
        }
        New => {
            *s = DemeterCastle::default();
            effects.push(Effect::Request(Command::Catalog, Reply::Catalog));
        }
        Open(plan) => {
            *s = DemeterCastle {
                plan: Some(plan.clone()),
                changed: false,
                tab: s.tab,
                catalog: s.catalog.clone(),
                ready: s.ready,
                search: s.search.clone(),
                budget_ms: s.budget_ms,
                ..DemeterCastle::default()
            };
            effects.push(inspect(plan));
        }
        Tab(tab) => {
            s.tab = tab.page();
            effects.extend(page(s));
        }
        OpenShoppingRule(rule) => effects.push(Effect::OpenShoppingRule(rule)),
        MealDay(step) => {
            let last_day = s
                .result
                .as_ref()
                .map_or(0, |r| r.days.len().saturating_sub(1));
            s.meal_day = s
                .meal_day
                .saturating_add_signed(isize::from(step))
                .min(last_day);
        }
        ExpandComposition => s.composition_expanded = !s.composition_expanded,
        ProfileRecord(write) => {
            let token = editor::text(s, "profile-record").trim();
            let record = if token.is_empty() {
                s.config.profile_record.clone()
            } else {
                Some(token.to_owned())
            };
            let profile = if write {
                Some(
                    s.config
                        .profile
                        .clone()
                        .ok_or("Choose an adult profile first.")?,
                )
            } else {
                None
            };
            effects.push(Effect::Request(
                Command::ProfileRecord { record, profile },
                Reply::ProfileRecord(s.edit_version),
            ));
        }
        UnlinkProfile => {
            s.config.profile_record = None;
            s.drafts.remove("profile-record");
            edited(s);
        }
        AutoShopping(enabled) => {
            if enabled && (!s.config.forecasts.is_empty() || !s.config.production.is_empty()) {
                return Err("Choose a supermarket-only plan for live shopping.".into());
            }
            s.config.auto_shopping = enabled;
            if enabled {
                s.config.buy_all = true;
                s.config.horizon_days = s.config.days;
                s.drafts.remove("horizon");
            }
            let solve = enabled
                && s.result.as_ref().is_some_and(|r| {
                    matches!(
                        r.solution.status,
                        nucleus::optimization::Status::Optimal
                            | nucleus::optimization::Status::Feasible
                    )
                });
            edited(s);
            effects.push(save(s, solve));
        }
        ShoppingReminder => {
            let plan = s
                .plan
                .clone()
                .ok_or("Save the plan before scheduling a reminder.")?;
            if s.changed {
                return Err("Save your changes before scheduling a reminder.".into());
            }
            let first_at = editor::reminder_time(s)?;
            effects.push(Effect::Request(
                Command::ShoppingReminder { plan, first_at },
                Reply::ShoppingReminder,
            ));
        }
        CompleteShopping(need) => {
            if let Some(plan) = &s.plan {
                effects.push(Effect::Request(
                    Command::CompleteShopping {
                        plan: plan.clone(),
                        need,
                    },
                    Reply::Shopping,
                ));
            }
        }
        OpenShoppingProtein => {
            let data = s.shopping.as_ref().ok_or("Load the shopping list first.")?;
            let query: protein::Protein =
                serde_json::from_value(data["query"].clone()).map_err(|e| e.to_string())?;
            effects.push(Effect::ShoppingProtein(
                serde_json::to_string(&query).map_err(|e| e.to_string())?,
            ));
        }
        Search => {}
        Select(food) => {
            if !s.config.foods.iter().any(|f| f.food == food) {
                s.config.foods.push(FoodChoice {
                    food: food.clone(),
                    bounds: Vec::new(),
                    acquisition: Acquisition::Buy,
                    volume_ml_per_g: None,
                });
                edited(s);
            }
            s.selected_food = Some(food);
            s.composition = None;
            s.composition_expanded = false;
            effects.extend(page(s));
        }
        Remove(food) => {
            s.config.foods.retain(|f| f.food != food);
            s.config.stock.retain(|f| f.food != food);
            s.config.forecasts.retain(|f| f.stock.food != food);
            s.config.production.retain(|f| f.food != food);
            s.selected_food = None;
            s.composition = None;
            edited(s);
        }
        Save(solve) => effects.push(save(s, solve)),
        Vocabulary => effects.push(Effect::Request(
            Command::Vocabulary {
                currency: s.config.currency.clone(),
            },
            Reply::Vocabulary,
        )),
        Profile(enabled) => {
            editor::profile_mode(s, enabled)?;
            edited(s);
        }
        Group(group) => {
            if let Some(profile) = &mut s.config.profile {
                profile.group = group;
            }
            edited(s);
        }
        ResetOverrides => {
            s.config.overrides.clear();
            s.config.disabled_nutrients.clear();
            s.config.energy_share_overrides = None;
            s.drafts
                .retain(|key, _| !key.starts_with("nutrient:") && !key.starts_with("share:"));
            edited(s);
        }
        ToggleNutrient(field) => {
            if s.config.profile.is_none() {
                s.config.manual.bounds.retain(|b| b.nutrient != field);
                s.config.overrides.retain(|b| b.nutrient != field);
            } else if s.config.disabled_nutrients.contains(&field) {
                s.config.disabled_nutrients.retain(|n| n != &field);
            } else {
                s.config.overrides.retain(|b| b.nutrient != field);
                s.config.disabled_nutrients.push(field);
            }
            edited(s);
        }
        RemoveShare(field) => {
            let mut targets = editor::requirements(s)?;
            targets.energy_shares.retain(|v| v.nutrient != field);
            s.config.energy_share_overrides = Some(targets.energy_shares);
            edited(s);
        }
        AddNutrient | Fixed | SaveOffer | AddStock | Template(_) | ConfirmProduction
        | AddForecast | AddResource => {
            let version = s.edit_version;
            if let Some((command, reply)) = editor::operation(s, &op)? {
                effects.push(Effect::Request(command, reply));
            }
            if s.edit_version == version {
                edited(s);
            }
        }
        UseOffer(offer) => {
            if s.config.offers.contains(&offer) {
                s.config.offers.retain(|v| v != &offer);
            } else {
                s.config.offers.push(offer);
            }
            edited(s);
        }
        RemoveStock(id) => {
            s.config.stock.retain(|v| v.id != id);
            edited(s);
        }
        RemoveForecast(id) => {
            s.config.forecasts.retain(|v| v.stock.id != id);
            edited(s);
        }
        Exclude(exclude) => {
            if let Some(id) = &s.selected_food {
                if let Some(food) = s.config.foods.iter_mut().find(|food| &food.food == id) {
                    food.bounds.retain(|b| b.period != Period::Day);
                    if exclude {
                        food.bounds.push(FoodBound {
                            period: Period::Day,
                            bounds: Bounds {
                                lower: None,
                                upper: Some(demeter::exact("0")?),
                            },
                        });
                    }
                }
                let prefix = format!("food:{id}:day:");
                s.drafts.retain(|key, _| !key.starts_with(&prefix));
            }
            edited(s);
        }
        Fallback => {
            if let Some(choice) = s
                .config
                .production
                .iter_mut()
                .find(|v| Some(&v.food) == s.selected_food.as_ref())
            {
                choice.supermarket_fallback = !choice.supermarket_fallback;
            }
            edited(s);
        }
        RemoveResource(resource) => {
            if let Some(choice) = s
                .config
                .production
                .iter_mut()
                .find(|v| Some(&v.food) == s.selected_food.as_ref())
            {
                choice.resources_per_unit.remove(&resource);
                choice.resource_capacity.remove(&resource);
            }
            edited(s);
        }
        MissingPage(delta) => {
            s.missing_page = s.missing_page.saturating_add_signed(delta).min(1000)
        }
        TaskPage(delta) => s.task_page = s.task_page.saturating_add_signed(delta).min(100),
        Acquire(acquisition) => {
            if let Some(food) = s
                .config
                .foods
                .iter_mut()
                .find(|v| Some(&v.food) == s.selected_food.as_ref())
            {
                food.acquisition = acquisition;
            }
            edited(s);
        }
        SupermarketAll(enabled) => {
            s.config.buy_all = enabled;
            edited(s);
        }
        Preview | Accept => {
            if s.changed || s.stale {
                return Err(
                    "Save and solve the current inputs before reviewing or accepting tasks.".into(),
                );
            }
            let (Some(plan), Some(run)) = (s.plan.clone(), s.run.clone()) else {
                return Err("Solve a saved plan first.".into());
            };
            effects.push(if matches!(op, Preview) {
                Effect::Request(Command::Project { plan, run }, Reply::Project)
            } else {
                Effect::Request(Command::Accept { plan, run }, Reply::Accept)
            });
        }
        Cancel => {
            if let Some(run) = &s.run {
                effects.push(Effect::Request(
                    Command::Cancel { run: run.clone() },
                    Reply::Poll,
                ));
            }
        }
        Sources => effects.push(Effect::Sources),
        Reference(token) => effects.push(Effect::OpenRecord(token)),
    }
    Ok(effects)
}
