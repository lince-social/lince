use super::*;

pub(super) fn foods(view: &mut Page, state: &DemeterCastle) {
    let Some(id) = food_picker(view, state, true) else {
        return;
    };
    let Some(food) = state.config.foods.iter().find(|f| f.food == id) else {
        return;
    };

    view.button("Remove from plan", Operation::Remove(id.into()));
    view.label("All amounts below are usable grams in this exact preparation. Maximum zero excludes a food; equal minimum and maximum fix its amount. Weekly bounds use seven-day blocks from the start date; a partial block is prorated.");
    for (period, name, caption) in [
        (Period::Day, "day", "Per day"),
        (Period::Week, "week", "Per week"),
        (Period::Horizon, "period", "Over the food-planning period"),
    ] {
        let bounds = food
            .bounds
            .iter()
            .find(|b| b.period == period)
            .map(|b| b.bounds.clone())
            .unwrap_or_default();
        field(view, state,
            &format!("food:{id}:{name}:lower"),
            &format!("{caption} — minimum g"),
            number(bounds.lower),
        );
        field(view, state,
            &format!("food:{id}:{name}:upper"),
            &format!("{caption} — maximum g"),
            number(bounds.upper),
        );
    }
    field(view, state,
        &format!("food:{id}:volume"),
        "Measured volume (mL per usable g; optional)",
        number(food.volume_ml_per_g),
    );
    let excluded = food
        .bounds
        .iter()
        .any(|b| b.period == Period::Day && b.bounds.upper.is_some_and(|u| u.to_f64() == 0.0));

    view.button(
        if excluded {
            "Allow this food"
        } else {
            "Exclude this food"
        },
        Operation::Exclude(!excluded),
    );
    field(view, state,
        &format!("food:{id}:fixed"),
        "Fixed daily amount (g)",
        "",
    );

    view.button("Fix daily amount", Operation::Fixed);
}

fn food_picker<'a>(
    view: &mut Page,
    state: &'a DemeterCastle,
    catalogue: bool,
) -> Option<&'a str> {
    let selected = state.selected_food.as_deref();
    if let Some(id) = selected {
        view.label(format!("Preparation: {}", food_label(state, id)));

        view.button(
            if state.food_picker_open {
                "Close food picker"
            } else if catalogue {
                "Choose or add food"
            } else {
                "Choose food"
            },
            Operation::ToggleFoodPicker,
        );
    }
    if !state.food_picker_open && selected.is_some() {
        return selected;
    }
    if !catalogue && state.config.foods.is_empty() {
        view.label("Add foods on the Food limits page.");
        return None;
    }
    field(view, state, "search", "Search food preparations", &state.search);

    view.button("Search", Operation::Search);
    let search = state.search.to_lowercase();
    let matches = |id: &str| food_label(state, id).to_lowercase().contains(&search);
    if catalogue {
        view.label("Selected foods");
    }
    for food in state
        .config
        .foods
        .iter()
        .filter(|food| matches(&food.food))
        .take(30)
    {
        view.choice(
            food_label(state, &food.food), Operation::Select(food.food.clone()), state.selected_food.as_deref() == Some(food.food.as_str()));
    }
    if catalogue && let Some(items) = state.catalog["foods"].as_array() {
        view.label("Add from food catalogue");
        for id in items
            .iter()
            .filter_map(|item| item["uid"].as_str())
            .filter(|id| matches(id) && !state.config.foods.iter().any(|food| &food.food == id))
            .take(30)
        {
            view.choice(
                food_label(state, id), Operation::Select(id.into()), state.selected_food.as_deref() == Some(id));
        }
        view.label("Narrow your search to see a specific preparation.");
    }
    None
}

pub(super) fn prices(view: &mut Page, state: &DemeterCastle) {
    let Some(id) = food_picker(view, state, false) else {
        return;
    };
    view.label("Local offers — prices are personal assertions. A new observation keeps the old offer in history. Explicit zero prices are allowed.");
    if let Some(offers) = state.catalog["offers"].as_array() {
        for info in offers
            .iter()
            .filter(|v| v["market"]["offer"]["food"] == *id)
        {
            let market = &info["market"];
            let offer = &market["offer"];
            let uid = info["uid"].as_str().unwrap_or_default();
            let price = nucleus::DecimalValue::deserialize(&offer["price"])
                .map(|v| v.to_string())
                .unwrap_or_default();
            let currency = state.catalog["vocabulary"]
                .as_object()
                .and_then(|units| {
                    units
                        .iter()
                        .find(|(_, uid)| **uid == offer["currency"])
                        .map(|(name, _)| name.as_str())
                })
                .unwrap_or_else(|| offer["currency"].as_str().unwrap_or("currency"));
            let package = nucleus::DecimalValue::deserialize(&offer["package_g"])
                .map(|v| v.to_string())
                .unwrap_or_default();
            let usable = nucleus::DecimalValue::deserialize(&offer["usable_yield"])
                .map(|v| v.to_string())
                .unwrap_or_default();
            let caption = format!(
                "{} {} — {} {} / {package} purchased g × {usable} usable g/g ({}){}",
                if state.config.offers.iter().any(|v| v == uid) {
                    "Using"
                } else {
                    "Use"
                },
                market["vendor"].as_str().unwrap_or("offer"),
                price,
                currency,
                market["observed_on"].as_str().unwrap_or_default(),
                if info["valid"] == false {
                    " — invalid price assertion"
                } else {
                    ""
                }
            );

            if info["valid"] != false || state.config.offers.iter().any(|v| v == uid) {
                view.choice(&caption, Operation::UseOffer(uid.into()), state.config.offers.iter().any(|offer| offer == uid));
            } else {
                view.label(caption);
            }
        }
    }
    for uid in &state.config.offers {
        if !state.catalog["offers"]
            .as_array()
            .is_some_and(|offers| offers.iter().any(|o| o["uid"] == *uid))
        {
            view.choice(
                &format!("Remove unavailable offer {uid}"), Operation::UseOffer(uid.clone()), true);
        }
    }
    field(view, state, "offer:vendor", "Seller / market", "");
    field(view, state, "offer:price", "Package price in the plan currency (required)", "");
    field(view, state, "offer:package", "Purchased package mass (g)", "1000");
    field(view, state, "offer:yield", "Usable g per purchased g (explicit preparation yield)", "1");
    field(view, state, "offer:observed", "Price observed on", &state.config.start);
    field(view, state, "offer:available", "Offer available from", &state.config.start);
    field(view, state, "offer:until", "Offer valid until (optional)", "");
    field(view, state, "offer:limit", "Maximum available packages (whole count; optional)", "");
    field(view, state, "offer:url", "Price source / receipt reference", "");

    view.button("Save price assertion", Operation::SaveOffer);
}

pub(super) fn pantry(view: &mut Page, state: &DemeterCastle) {
    let Some(id) = food_picker(view, state, false) else {
        return;
    };
    view.label("Existing inventory has zero additional purchase cost. Count usable grams and keep availability and expiry separate.");
    field(view, state, "stock:grams", "Stock quantity (usable g)", "");
    field(view, state, "stock:from", "Stock available from", &state.config.start);
    field(view, state, "stock:until", "Stock expires on (optional)", "");

    view.button("Add inventory lot", Operation::AddStock);
    for stock in state.config.stock.iter().filter(|s| s.food == id) {
        view.label(
            format!(
                "{} g from {}, expiry {}",
                stock.usable_g,
                stock.available_on,
                stock.expires_on.as_deref().unwrap_or("none declared")
            ),
        );

        view.button("Remove inventory lot", Operation::RemoveStock(stock.id.clone()));
    }
}

pub(super) fn composition(view: &mut Page, state: &DemeterCastle) {
    let Some(id) = food_picker(view, state, false) else {
        return;
    };
    let Some(data) = &state.composition else {
        view.label("Loading food composition.");
        return;
    };
    view.label(format!("Composition per {} g", data["basis_g"]));
    let solved = state
        .result
        .as_ref()
        .and_then(|result| result.days.get(state.meal_day))
        .and_then(|day| day.foods_g.get(id).map(|grams| (&day.date, *grams)))
        .filter(|(_, grams)| *grams > 1e-7);
    if let Some((date, grams)) = solved {
        let description = if state.changed || state.stale {
            "Previous result"
        } else {
            "Solved contribution"
        };
        view.label(format!("{description} on {date}, at {grams:.1} g"));
    }
    if let Some(source) = data["source"].as_str() {
        view.label(source);
    }

    view.button("Open source Record", Operation::Reference(id.into()));
    view.button(
        if state.composition_expanded {
            "Show key nutrients"
        } else {
            "Show all measurements"
        },
        Operation::ExpandComposition,
    );
    if let Some(nutrients) = data["nutrients"].as_object() {
        for (field, amount) in nutrients {
            if state.composition_expanded
                || [
                    "energy_kcal",
                    "protein_g",
                    "fiber_g",
                    "fat_total_g",
                    "carbohydrate_by_difference_g",
                ]
                .contains(&field.as_str())
            {
                let contribution = solved.and_then(|(_, grams)| {
                    let basis = data["basis_g"].as_f64().filter(|basis| *basis > 0.0)?;
                    Some(grams * amount.as_f64()? / basis)
                });
                let amount = amount.as_str().map(str::to_owned).unwrap_or_else(|| {
                    if amount.is_null() {
                        "unavailable".into()
                    } else {
                        amount.to_string()
                    }
                });
                let daily = contribution
                    .map(|value| format!(" · {value:.2} in the day"))
                    .unwrap_or_default();
                view.label(format!("{} — {amount}{daily}", field.replace('_', " ")));
            }
        }
    }
}
