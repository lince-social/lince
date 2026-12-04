use super::*;

/// The foods of the plan and the catalogue, then the selected food: its bounds, acquisition,
/// prices, pantry and composition.
pub(super) fn foods(view: &mut Page, state: &DemeterCastle) {
    field(
        view,
        state,
        "search",
        "Search food preparations",
        &state.search,
    );
    view.row(|r| r.button("Search", Operation::Search));
    view.label("Selected foods");
    for food in &state.config.foods {
        view.row(|r| {
            r.choice(
                food_label(state, &food.food),
                Operation::Select(food.food.clone()),
                state.selected_food.as_deref() == Some(food.food.as_str()),
            );
            r.button("Remove", Operation::Remove(food.food.clone()));
        });
    }
    if let Some(items) = state.catalog["foods"].as_array() {
        let query = state.search.to_lowercase();
        for item in items
            .iter()
            .filter(|v| {
                v["label"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&query)
            })
            .take(30)
        {
            if let Some(uid) = item["uid"].as_str() {
                view.row(|r| {
                    r.choice(
                        item["label"].as_str().unwrap_or(uid),
                        Operation::Select(uid.into()),
                        state.selected_food.as_deref() == Some(uid),
                    )
                });
            }
        }
        view.label("Showing up to 30 matches. Search to narrow the catalogue.");
    }
    let Some(id) = state.selected_food.as_deref() else {
        view.label("Select a food to set its bounds, offers, and stock.");
        return;
    };
    let Some(food) = state.config.foods.iter().find(|f| f.food == id) else {
        return;
    };
    view.label(format!("Preparation: {}", food_label(state, id)));
    view.row(|r| {
        r.button(
            "Food composition and source",
            Operation::Reference(id.into()),
        )
    });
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
        field(
            view,
            state,
            &format!("food:{id}:{name}:lower"),
            &format!("{caption} — minimum g"),
            number(bounds.lower),
        );
        field(
            view,
            state,
            &format!("food:{id}:{name}:upper"),
            &format!("{caption} — maximum g"),
            number(bounds.upper),
        );
    }
    field(
        view,
        state,
        &format!("food:{id}:volume"),
        "Measured volume (mL per usable g; optional)",
        number(food.volume_ml_per_g),
    );
    view.row(|r| {
        r.choice(
            "Use supermarket",
            Operation::Acquire(Acquisition::Buy),
            food.acquisition == Acquisition::Buy,
        );
        r.choice(
            "Plan growing",
            Operation::Acquire(Acquisition::Grow),
            food.acquisition == Acquisition::Grow,
        );
    });
    view.label(format!("Acquisition: {:?}", food.acquisition));
    let excluded = food
        .bounds
        .iter()
        .any(|b| b.period == Period::Day && b.bounds.upper.is_some_and(|u| u.to_f64() == 0.0));
    view.row(|r| {
        r.button(
            if excluded {
                "Allow this food"
            } else {
                "Exclude this food"
            },
            Operation::Exclude(!excluded),
        )
    });
    field(
        view,
        state,
        &format!("food:{id}:fixed"),
        "Fixed daily amount (g)",
        "",
    );
    view.row(|r| r.button("Fix daily amount", Operation::Fixed));
    prices(view, state, id);
    pantry(view, state, id);
    composition(view, state, id);
}

fn prices(view: &mut Page, state: &DemeterCastle, id: &str) {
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
                view.row(|r| {
                    r.choice(
                        &caption,
                        Operation::UseOffer(uid.into()),
                        state.config.offers.iter().any(|offer| offer == uid),
                    )
                });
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
                &format!("Remove unavailable offer {uid}"),
                Operation::UseOffer(uid.clone()),
                true,
            );
        }
    }
    field(view, state, "offer:vendor", "Seller / market", "");
    field(
        view,
        state,
        "offer:price",
        "Package price in the plan currency (required)",
        "",
    );
    field(
        view,
        state,
        "offer:package",
        "Purchased package mass (g)",
        "1000",
    );
    field(
        view,
        state,
        "offer:yield",
        "Usable g per purchased g (explicit preparation yield)",
        "1",
    );
    field(
        view,
        state,
        "offer:observed",
        "Price observed on",
        &state.config.start,
    );
    field(
        view,
        state,
        "offer:available",
        "Offer available from",
        &state.config.start,
    );
    field(
        view,
        state,
        "offer:until",
        "Offer valid until (optional)",
        "",
    );
    field(
        view,
        state,
        "offer:limit",
        "Maximum available packages (whole count; optional)",
        "",
    );
    field(
        view,
        state,
        "offer:url",
        "Price source / receipt reference",
        "",
    );

    view.row(|r| r.button("Save price assertion", Operation::SaveOffer));
}

fn pantry(view: &mut Page, state: &DemeterCastle, id: &str) {
    view.label("Existing inventory has zero additional purchase cost. Count usable grams and keep availability and expiry separate.");
    field(view, state, "stock:grams", "Stock quantity (usable g)", "");
    field(
        view,
        state,
        "stock:from",
        "Stock available from",
        &state.config.start,
    );
    field(
        view,
        state,
        "stock:until",
        "Stock expires on (optional)",
        "",
    );

    view.row(|r| r.button("Add inventory lot", Operation::AddStock));
    for stock in state.config.stock.iter().filter(|s| s.food == id) {
        view.label(format!(
            "{} g from {}, expiry {}",
            stock.usable_g,
            stock.available_on,
            stock.expires_on.as_deref().unwrap_or("none declared")
        ));

        view.row(|r| {
            r.button(
                "Remove inventory lot",
                Operation::RemoveStock(stock.id.clone()),
            )
        });
    }
}

fn composition(view: &mut Page, state: &DemeterCastle, id: &str) {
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
