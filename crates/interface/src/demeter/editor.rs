//! Demeter Castle drafts, exact quantities and plan edits. A rejected entry
//! remains editable without replacing the last valid plan configuration.
use super::{Command, DemeterCastle, Operation, Reply, catalog};
use engine::demeter::OfferDraft;
use nucleus::{
    DecimalValue,
    demeter::{
        self, Bounds, FoodBound, Forecast, NutrientBound, Period, Profile, ReferenceGroup,
        Requirements, Stock, Unit, production,
    },
};
use serde::Deserialize;
use std::collections::BTreeMap;

fn optional(value: &str) -> Result<Option<DecimalValue>, String> {
    if value.trim().is_empty() {
        Ok(None)
    } else {
        demeter::exact(value.trim()).map(Some)
    }
}
fn required(value: &str) -> Result<DecimalValue, String> {
    optional(value)?.ok_or_else(|| "Enter a number".into())
}
pub(super) fn key(s: &DemeterCastle, key: &str) -> String {
    if ["offer:", "stock:", "production:", "forecast:", "resource:"]
        .iter()
        .any(|prefix| key.starts_with(prefix))
    {
        if let Some(food) = &s.selected_food {
            return format!("{food}|{key}");
        }
    }
    key.into()
}
pub(super) fn text<'a>(s: &'a DemeterCastle, name: &str) -> &'a str {
    s.drafts
        .get(&key(s, name))
        .map(String::as_str)
        .unwrap_or("")
}

pub(super) fn retain_auxiliary(drafts: &mut BTreeMap<String, String>) {
    drafts.retain(|key, _| {
        key == "search"
            || key.starts_with("shopping:")
            || key.starts_with("new:")
            || key.ends_with(":fixed")
            || ["|offer:", "|stock:", "|forecast:", "|resource:"]
                .iter()
                .any(|part| key.contains(part))
    });
}
pub(super) fn reminder_time(state: &DemeterCastle) -> Result<String, String> {
    use chrono::TimeZone;
    let date = demeter::date(text(state, "shopping:date").trim())?;
    let time = chrono::NaiveTime::parse_from_str(text(state, "shopping:time").trim(), "%H:%M")
        .map_err(|_| "Enter a local reminder time as HH:MM".to_owned())?;
    chrono::Local
        .from_local_datetime(&date.and_time(time))
        .single()
        .map(|instant| instant.to_rfc3339())
        .ok_or_else(|| "Choose an unambiguous local reminder time".into())
}

fn read_number(s: &DemeterCastle, key: &str) -> Result<DecimalValue, String> {
    required(text(s, key)).map_err(|e| format!("{key}: {e}"))
}
fn read_optional(s: &DemeterCastle, key: &str) -> Result<Option<DecimalValue>, String> {
    optional(text(s, key)).map_err(|e| format!("{key}: {e}"))
}
fn integer(s: &DemeterCastle, key: &str) -> Result<u32, String> {
    text(s, key)
        .trim()
        .parse()
        .map_err(|_| format!("{key}: enter a whole nonnegative number"))
}

pub(super) fn requirements(state: &DemeterCastle) -> Result<Requirements, String> {
    let mut r = if let Some(profile) = &state.config.profile {
        let refs = state.catalog["references"]
            .as_array()
            .ok_or("Refresh the catalogue after importing Nutrition Needs")?;
        let refs: Vec<_> = refs
            .iter()
            .filter(|v| state.config.references.iter().any(|uid| v["uid"] == *uid))
            .map(|v| demeter::Reference::deserialize(&v["reference"]).map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        if refs.is_empty() {
            return Err("Import Nutrition Needs in Sync, then refresh the catalogue".into());
        }
        demeter::select_references(
            &refs,
            profile,
            &state.config.overrides,
            &state.config.disabled_nutrients,
        )?
    } else {
        let mut r = state.config.manual.clone();
        for b in &state.config.overrides {
            r.bounds.retain(|v| v.nutrient != b.nutrient);
            r.bounds.push(b.clone());
        }
        r
    };
    if let Some(shares) = &state.config.energy_share_overrides {
        r.energy_shares = shares.clone();
    }
    Ok(r)
}

fn changed_field(
    values: &BTreeMap<String, String>,
    initial: &BTreeMap<String, String>,
    name: &str,
) -> bool {
    values
        .get(name)
        .is_some_and(|v| initial.get(name).is_some_and(|old| old != v))
}

fn semantic_field(key: &str) -> bool {
    key.starts_with("nutrient:")
        || key.starts_with("share:")
        || key.starts_with("food:")
        || key.contains("|production:")
        || matches!(
            key,
            "name"
                | "start"
                | "days"
                | "currency"
                | "age"
                | "weight"
                | "height"
                | "activity"
                | "energy"
                | "volume"
                | "horizon"
                | "meals"
        )
}

fn read_bounds(s: &DemeterCastle, lower: &str, upper: &str) -> Result<Bounds, String> {
    let bounds = Bounds {
        lower: read_optional(s, lower)?,
        upper: read_optional(s, upper)?,
    };
    if bounds.lower.is_some_and(DecimalValue::is_negative)
        || bounds.upper.is_some_and(DecimalValue::is_negative)
        || bounds
            .lower
            .zip(bounds.upper)
            .is_some_and(|(a, b)| a.exact_numeric_cmp(b).is_gt())
    {
        return Err("Bounds must be nonnegative and minimum cannot exceed maximum".into());
    }
    Ok(bounds)
}

fn share_fraction(s: &DemeterCastle, field: &str) -> Result<DecimalValue, String> {
    let percent = read_number(s, field)?;
    if percent.is_negative()
        || percent
            .exact_numeric_cmp(DecimalValue::from_integer(100))
            .is_gt()
    {
        return Err(format!("{field}: enter a percentage from 0 to 100"));
    }
    let mut mantissa = percent.mantissa();
    let mut scale = percent.scale() + 2;
    while scale > 0 && mantissa % 10 == 0 {
        mantissa /= 10;
        scale -= 1;
    }
    DecimalValue::from_mantissa(scale, mantissa).map_err(|e| format!("{field}: {e}"))
}

fn optional_integer(s: &DemeterCastle, field: &str) -> Result<Option<u32>, String> {
    if text(s, field).trim().is_empty() {
        Ok(None)
    } else {
        integer(s, field).map(Some)
    }
}

fn check_window(from: &str, until: Option<&str>) -> Result<(), String> {
    let start = demeter::date(from)?;
    if until
        .map(demeter::date)
        .transpose()?
        .is_some_and(|end| end < start)
    {
        return Err("Availability cannot follow expiry".into());
    }
    Ok(())
}

fn stock_lot(s: &DemeterCastle, food: String, prefix: &str) -> Result<Stock, String> {
    let grams = read_number(s, &format!("{prefix}:grams"))?;
    if grams.is_negative() {
        return Err("Usable grams cannot be negative".into());
    }
    let from = text(s, &format!("{prefix}:from")).trim();
    let until = text(s, &format!("{prefix}:until")).trim();
    let expires = (!until.is_empty()).then_some(until);
    check_window(from, expires)?;
    Ok(Stock {
        id: nucleus::new_uid("r"),
        food,
        usable_g: grams,
        available_on: from.to_owned(),
        expires_on: expires.map(str::to_owned),
    })
}

pub(super) fn capture(
    state: &mut DemeterCastle,
    values: &BTreeMap<String, String>,
    initial: &BTreeMap<String, String>,
    bounds: &Requirements,
) -> Result<(), String> {
    let edited = values
        .iter()
        .any(|(k, v)| state.drafts.get(k).or_else(|| initial.get(k)) != Some(v));
    for (k, v) in initial {
        state.drafts.entry(k.clone()).or_insert_with(|| v.clone());
    }
    for (k, v) in values {
        if state.drafts.get(k) != Some(v) {
            state.drafts.insert(k.clone(), v.clone());
        }
    }
    if edited {
        state.edit_version = state.edit_version.saturating_add(1);
    }
    if initial
        .keys()
        .any(|k| semantic_field(k) && changed_field(&state.drafts, initial, k))
    {
        state.changed = true;
        state.stale = true;
    }
    let mut config = state.config.clone();
    let mut budget_ms = state.budget_ms;
    if state.drafts.contains_key("name") {
        config.name = text(state, "name").into();
        config.start = text(state, "start").into();
        config.currency = text(state, "currency").into();
        config.days = integer(state, "days")?
            .try_into()
            .map_err(|_| "Food period is too long")?;
    }
    if state.drafts.contains_key("budget") {
        budget_ms = u64::from(integer(state, "budget")?)
            .checked_mul(1000)
            .ok_or("Solve budget overflow")?;
        if budget_ms > 30_000 {
            return Err("Solve budget must be at most 30 seconds".into());
        }
    }
    if state.drafts.contains_key("volume") {
        config.volume_ml_per_day = read_optional(state, "volume")?;
        if config.volume_ml_per_day.is_some_and(|v| !v.is_positive()) {
            return Err("Daily volume must be positive".into());
        }
    }
    if let Some(group) = config.profile.as_ref().map(|p| p.group)
        && state.drafts.contains_key("age")
    {
        config.profile = Some(Profile {
            age: integer(state, "age")?
                .try_into()
                .map_err(|_| "Age is outside the adult reference range")?,
            group,
            weight_kg: read_number(state, "weight")?,
            height_cm: read_number(state, "height")?,
            activity_factor: read_number(state, "activity")?,
            energy_override_kcal: read_optional(state, "energy")?,
        });
    }
    for bound in &bounds.bounds {
        let lower = format!("nutrient:{}:lower", bound.nutrient);
        let upper = format!("nutrient:{}:upper", bound.nutrient);
        let changed = changed_field(&state.drafts, initial, &lower)
            || changed_field(&state.drafts, initial, &upper);
        if changed && state.drafts.contains_key(&lower) {
            let mut b = bound.clone();
            b.bounds = read_bounds(state, &lower, &upper)?;
            b.source = "Personal override".into();
            config.overrides.retain(|v| v.nutrient != b.nutrient);
            config.overrides.push(b);
        }
    }
    let mut shares = bounds.energy_shares.clone();
    let mut share_changed = false;
    for share in &mut shares {
        let lo = format!("share:{}:lower", share.nutrient);
        let hi = format!("share:{}:upper", share.nutrient);
        if changed_field(&state.drafts, initial, &lo) {
            share.lower = share_fraction(state, &lo)?;
            share_changed = true;
        }
        if changed_field(&state.drafts, initial, &hi) {
            share.upper = share_fraction(state, &hi)?;
            share_changed = true;
        }
        if share.lower.exact_numeric_cmp(share.upper).is_gt() {
            return Err(format!(
                "{}: minimum energy share exceeds maximum",
                share.nutrient
            ));
        }
    }
    if share_changed {
        config.energy_share_overrides = Some(shares);
    }
    if let Some(selected) = &state.selected_food {
        if let Some(index) = config.foods.iter().position(|f| &f.food == selected) {
            let mut food = config.foods[index].clone();
            for (period, name) in [
                (Period::Day, "day"),
                (Period::Week, "week"),
                (Period::Horizon, "period"),
            ] {
                let lo = format!("food:{selected}:{name}:lower");
                let hi = format!("food:{selected}:{name}:upper");
                if state.drafts.contains_key(&lo) {
                    let bounds = read_bounds(state, &lo, &hi)?;
                    food.bounds.retain(|b| b.period != period);
                    if bounds.lower.is_some() || bounds.upper.is_some() {
                        food.bounds.push(FoodBound { period, bounds });
                    }
                }
            }
            let density = format!("food:{selected}:volume");
            if state.drafts.contains_key(&density) {
                food.volume_ml_per_g = read_optional(state, &density)?;
                if food.volume_ml_per_g.is_some_and(|v| !v.is_positive()) {
                    return Err("Measured volume per usable gram must be positive".into());
                }
            }
            config.foods[index] = food;
        }
        if state.drafts.contains_key(&key(state, "production:start")) {
            if let Some(index) = config.production.iter().position(|c| &c.food == selected) {
                let mut choice = config.production[index].clone();
                choice.start_on = text(state, "production:start").into();
                choice.yield_override_g = read_optional(state, "production:yield")?;
                choice.lead_days_override = optional_integer(state, "production:lead")?;
                choice.max_units = optional_integer(state, "production:capacity")?;
                choice.existing_units = optional_integer(state, "production:existing")?;
                choice.usable_yield = read_number(state, "production:usable")?;
                choice.shelf_life_days = integer(state, "production:shelf")?;
                choice.cost_per_usable_g = read_number(state, "production:cost")?;
                choice.season_months = text(state, "production:months")
                    .split(',')
                    .map(|s| {
                        s.trim()
                            .parse::<u32>()
                            .map_err(|_| "Enter month numbers separated by commas".to_owned())
                    })
                    .collect::<Result<_, _>>()?;
                demeter::date(&choice.start_on)?;
                if choice.yield_override_g.is_some_and(|v| !v.is_positive())
                    || !choice.usable_yield.is_positive()
                    || choice.cost_per_usable_g.is_negative()
                {
                    return Err(
                        "Production yield must be positive and cost must be nonnegative".into(),
                    );
                }
                if choice.season_months.iter().any(|m| !(1..=12).contains(m)) {
                    return Err("Use month numbers from 1 to 12".into());
                }
                choice.currency = config.currency.clone();
                config.production[index] = choice;
            }
        }
    }
    if initial.contains_key("meals") {
        let content = text(state, "meals").trim();
        config.meals = if content.is_empty() {
            Vec::new()
        } else {
            content
                .split(',')
                .map(|entry| {
                    let (name, percent) = entry
                        .split_once('=')
                        .ok_or("Use Name=percentage for each meal")?;
                    let name = name.trim();
                    let percent = percent
                        .trim()
                        .parse::<u8>()
                        .map_err(|_| "Enter a whole percentage for each meal")?;
                    Ok::<_, &str>(engine::demeter::MealSlot {
                        name: name.into(),
                        percent,
                    })
                })
                .collect::<Result<Vec<_>, _>>()?
        };
    }
    if config.auto_shopping {
        config.horizon_days = config.days;
    } else if state.drafts.contains_key("horizon") {
        config.horizon_days = integer(state, "horizon")?
            .try_into()
            .map_err(|_| "Projection horizon is too long")?;
    }
    config.validate()?;
    let search = state.drafts.get("search");
    if !state.editor_valid() || search.is_some_and(|s| s.len() > 256) {
        return Err("Editor state exceeds its limits".into());
    }
    if state.config != config {
        state.changed = true;
        state.stale = true;
        state.config = config;
    }
    state.budget_ms = budget_ms;
    if let Some(search) = search {
        state.search.clone_from(search);
    }
    Ok(())
}

pub(super) fn profile_mode(current: &mut DemeterCastle, enabled: bool) -> Result<(), String> {
    let mut state = current.clone();
    if enabled {
        if state.config.profile.is_none() {
            let mut profile = DemeterCastle::default()
                .config
                .profile
                .ok_or("The default adult profile is unavailable")?;
            if let Ok(age) = integer(&state, "age") {
                if let Ok(age) = age.try_into() {
                    profile.age = age;
                }
            }
            if let Ok(v) = read_number(&state, "weight") {
                profile.weight_kg = v;
            }
            if let Ok(v) = read_number(&state, "height") {
                profile.height_cm = v;
            }
            if let Ok(v) = read_number(&state, "activity") {
                profile.activity_factor = v;
            }
            if let Ok(v) = read_optional(&state, "energy") {
                profile.energy_override_kcal = v;
            }
            if text(&state, "profile:group") == "female" {
                profile.group = ReferenceGroup::Female;
            }
            state.config.profile = Some(profile);
        }
        if state.config.references.is_empty() {
            state.config.references = state.catalog["references"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r["uid"].as_str().map(str::to_owned))
                .collect();
        }
    } else {
        if let Ok(r) = requirements(&state) {
            state.config.manual = r;
        }
        if let Some(profile) = &state.config.profile {
            state.drafts.insert(
                "profile:group".into(),
                if profile.group == ReferenceGroup::Female {
                    "female"
                } else {
                    "male"
                }
                .into(),
            );
        }
        state.config.profile = None;
        state.config.profile_record = None;
        state.drafts.remove("profile-record");
        state.config.overrides.clear();
        state.config.disabled_nutrients.clear();
    }
    state.changed = true;
    state.stale = true;
    state
        .drafts
        .retain(|k, _| !k.starts_with("nutrient:") && !k.starts_with("share:"));
    state.config.validate()?;
    *current = state;
    Ok(())
}

pub(super) fn operation(
    current: &mut DemeterCastle,
    operation: &Operation,
) -> Result<Option<(Command, Reply)>, String> {
    let mut state = current.clone();
    let selected = state.selected_food.clone();
    match operation {
        Operation::Fixed => {
            let food = selected.ok_or("Select a food first")?;
            let value = read_number(&state, &format!("food:{food}:fixed"))?;
            if value.is_negative() {
                return Err("Fixed grams cannot be negative".into());
            }
            let selected = state
                .config
                .foods
                .iter_mut()
                .find(|f| f.food == food)
                .ok_or("Select a food first")?;
            selected.bounds.retain(|b| b.period != Period::Day);
            selected.bounds.push(FoodBound {
                period: Period::Day,
                bounds: Bounds {
                    lower: Some(value),
                    upper: Some(value),
                },
            });
            state
                .drafts
                .retain(|k, _| !k.starts_with(&format!("food:{food}:day:")));
        }
        Operation::AddNutrient => {
            let field = text(&state, "new:nutrient").trim().to_owned();
            let unit = Unit::for_field(&field)?;
            let bound = NutrientBound {
                nutrient: field.clone(),
                unit,
                bounds: read_bounds(&state, "new:lower", "new:upper")?,
                scope: "total".into(),
                source: "Personal target".into(),
            };
            state.config.overrides.retain(|b| b.nutrient != field);
            state.config.overrides.push(bound);
        }
        Operation::SaveOffer => {
            let food = selected.ok_or("Select a food preparation first")?;
            let offer_key = key(&state, "offer:id");
            let id = state
                .drafts
                .entry(offer_key)
                .or_insert_with(|| nucleus::new_uid("r"))
                .clone();
            let draft = OfferDraft {
                id,
                food,
                currency: state.config.currency.clone(),
                price_predicate: state.catalog["vocabulary"]["price"]
                    .as_str()
                    .unwrap_or("price")
                    .into(),
                price: read_number(&state, "offer:price")?,
                package_g: read_number(&state, "offer:package")?,
                usable_yield: read_number(&state, "offer:yield")?,
                vendor: text(&state, "offer:vendor").into(),
                observed_on: text(&state, "offer:observed").into(),
                source_url: text(&state, "offer:url").into(),
                available_on: text(&state, "offer:available").into(),
                valid_until: (!text(&state, "offer:until").is_empty())
                    .then(|| text(&state, "offer:until").into()),
                max_packages: read_optional(&state, "offer:limit")?,
            };
            if draft.price.is_negative()
                || !draft.package_g.is_positive()
                || !draft.usable_yield.is_positive()
                || draft
                    .max_packages
                    .is_some_and(|n| n.is_negative() || n.rescale(0).is_none())
            {
                return Err("Use a nonnegative price, positive package and yield, and a whole package limit".into());
            }
            demeter::date(&draft.observed_on)?;
            check_window(&draft.available_on, draft.valid_until.as_deref())?;
            *current = state;
            return Ok(Some((Command::SaveOffer { offer: draft }, Reply::Offer)));
        }
        Operation::AddStock => {
            let lot = stock_lot(&state, selected.ok_or("Select a food first")?, "stock")?;
            state.config.stock.push(lot);
        }
        Operation::Template(id) => {
            let food = selected.ok_or("Select a food first")?;
            let item = state
                .catalog
                .find(catalog::Rows::Templates, id)
                .ok_or("Refresh production templates")?;
            let template: production::Template =
                production::Template::deserialize(&item["template"]).map_err(|e| e.to_string())?;
            state.config.production.retain(|c| c.food != food);
            state.config.production.push(production::Choice {
                food,
                template: id.clone(),
                confirmed: false,
                start_on: state.config.start.clone(),
                yield_override_g: Some(demeter::exact(&template.usable_g_per_harvest)?),
                lead_days_override: Some(template.first_harvest_days),
                season_months: template.season_months,
                usable_yield: demeter::exact("1")?,
                shelf_life_days: 7,
                max_units: None,
                existing_units: None,
                cost_per_usable_g: demeter::exact("0")?,
                currency: state.config.currency.clone(),
                supermarket_fallback: true,
                resources_per_unit: BTreeMap::new(),
                resource_capacity: BTreeMap::new(),
            });
            state.drafts.retain(|k, _| {
                !k.starts_with(&format!(
                    "{}|production:",
                    state.selected_food.as_deref().unwrap_or_default()
                ))
            });
        }
        Operation::ConfirmProduction => {
            let selected = selected.ok_or("Select a food first")?;
            let choice = state
                .config
                .production
                .iter_mut()
                .find(|c| c.food == selected)
                .ok_or("Choose a production template")?;
            choice.confirmed = !choice.confirmed;
        }
        Operation::AddForecast => {
            let food = selected.ok_or("Select a food first")?;
            let choice = state
                .config
                .production
                .iter()
                .find(|c| c.food == food)
                .ok_or("Choose a production process first")?;
            if !choice.confirmed {
                return Err(
                    "Confirm the process parameters before declaring a harvest forecast".into(),
                );
            }
            state.config.forecasts.push(Forecast {
                stock: stock_lot(&state, food, "forecast")?,
                cost_per_usable_g: choice.cost_per_usable_g,
                currency: state.config.currency.clone(),
                process: choice.template.clone(),
            });
        }
        Operation::AddResource => {
            let food = selected.ok_or("Select a food first")?;
            let name = text(&state, "resource:name").trim().to_owned();
            if name.is_empty() {
                return Err("Name the resource and its unit, such as bed-m2".into());
            }
            let per = read_number(&state, "resource:per")?;
            let capacity = read_number(&state, "resource:capacity")?;
            if !per.is_positive() || capacity.is_negative() {
                return Err(
                    "Resource use must be positive and capacity must be nonnegative".into(),
                );
            }
            let choice = state
                .config
                .production
                .iter_mut()
                .find(|c| c.food == food)
                .ok_or("Choose a production process first")?;
            choice.resources_per_unit.insert(name.clone(), per);
            choice.resource_capacity.insert(name, capacity);
        }
        _ => return Err("Unsupported editor operation".into()),
    }
    state.changed = true;
    state.stale = true;
    state.edit_version = state.edit_version.saturating_add(1);
    state.config.validate()?;
    *current = state;
    Ok(None)
}
