use super::*;

pub(super) fn results(view: &mut Page, state: &DemeterCastle) {
    field(
        view,
        state,
        "budget",
        "Solve budget (seconds, up to 30)",
        state.budget_ms / 1000,
    );

    view.row(|r| r.button("Cancel solve", Operation::Cancel));
    let Some(result) = &state.result else {
        view.label("Save and solve to see daily grams, nutrients, and shopping quantities.");
        return;
    };
    view.label(format!(
        "Result: {:?} — {} ms",
        result.solution.status, result.solution.elapsed_ms
    ));
    if let Some(message) = &result.solution.message {
        view.label(message);
    }
    for diagnostic in &result.solution.diagnostics {
        view.label(format!(
            "{}: {} (gap {:?})",
            diagnostic.constraint, diagnostic.reason, diagnostic.shortfall
        ));
    }
    if let Some(cost) = result.solution.objective {
        view.label(
            format!(
                "Continuous acquisition cost: {cost:.2} {}. Rounded shopping bill: {:.2}. Declared production cost included in the model: {:.2}.",
                state.config.currency, result.rounded_bill, result.forecast_cost
            ),
        );
    }
    view.label("Package rounding is performed after the continuous solve; the rounded bill is not a proven checkout optimum.");
    for item in &result.shopping {
        let vendor = state
            .catalog
            .find(catalog::Rows::Offers, &item.offer)
            .and_then(|o| o["market"]["vendor"].as_str())
            .unwrap_or("selected offer");
        view.label(
            format!(
                "{} — {vendor}: {} packages, {:.0} purchased g, {:.0} usable g allocated, {:.0} usable g left; bill {:.2}",
                food_label(state, &item.food),
                item.packages,
                item.bought_g,
                item.used_usable_g,
                item.leftover_usable_g,
                item.bill
            ),
        );
    }
    view.label("Food totals for the selected period");
    for (food, grams) in &result.totals_g {
        if *grams > 1e-7 {
            view.label(format!("{}: {grams:.1} g", food_label(state, food)));
        }
    }
    for block in result.days.chunks(7) {
        let mut total = BTreeMap::<String, f64>::new();
        for day in block {
            for (food, grams) in &day.foods_g {
                *total.entry(food.clone()).or_default() += grams;
            }
        }
        view.label(format!(
            "Week from {} ({} days)",
            block[0].date,
            block.len()
        ));
        for (food, grams) in total {
            if grams > 1e-7 {
                view.label(format!("{}: {grams:.1} g", food_label(state, &food)));
            }
        }
    }
    for (index, day) in result.days.iter().enumerate() {
        view.label(&day.date);
        for (food, grams) in &day.foods_g {
            if *grams > 1e-7 {
                view.label(format!("{}: {grams:.1} g", food_label(state, food)));
            }
        }
        for (nutrient, value) in &day.nutrients {
            let target = result
                .solution
                .achieved
                .iter()
                .find(|r| r.name == format!("nutrient:{nutrient}:{index}"));
            let limits = target
                .map(|t| {
                    format!(
                        "minimum {}, maximum {}",
                        t.lower
                            .map(|v| format!("{v:.3}"))
                            .unwrap_or_else(|| "omitted".into()),
                        t.upper
                            .map(|v| format!("{v:.3}"))
                            .unwrap_or_else(|| "unlimited".into())
                    )
                })
                .unwrap_or_default();
            view.label(format!(
                "{}: {value:.3} ({limits})",
                nutrient.replace('_', " ")
            ));
        }
    }
    let pages = result.missing.len().div_ceil(120).max(1);
    let page = usize::from(state.missing_page).min(pages - 1);
    view.label(format!(
        "{} missing / null / trace measurements contribute zero. Page {}/{pages}.",
        result.missing.len(),
        page + 1
    ));
    for missing in result.missing.iter().skip(page * 120).take(120) {
        view.label(format!(
            "{} — {}: {}",
            food_label(state, &missing.food),
            missing.nutrient,
            missing
                .original
                .as_ref()
                .map(Value::to_string)
                .unwrap_or_else(|| "absent".into())
        ));
    }
    view.row(|r| {
        r.button("Previous missing measurements", Operation::MissingPage(-1));
        r.button("Next missing measurements", Operation::MissingPage(1));
    });
    view.row(|r| r.button("Preview acquire / grow tasks", Operation::Preview));
}

pub(super) fn meals(view: &mut Page, state: &DemeterCastle) {
    view.label("Meal portions");
    let shares = state
        .config
        .meals
        .iter()
        .map(|meal| format!("{}={}", meal.name, meal.percent))
        .collect::<Vec<_>>()
        .join(", ");
    field(
        view,
        state,
        "meals",
        "Meal percentages, for example Lunch=50, Dinner=50",
        shares,
    );
    view.label("Each share divides that day’s solved grams and nutrients. Leave blank to use daily totals.");
    let Some(result) = &state.result else {
        view.label("Solve the plan to see daily and meal amounts.");
        return;
    };
    if state.changed || state.stale {
        view.label("Food amounts are from the previous solve.");
    }
    let Some(day) = result.days.get(state.meal_day) else {
        return;
    };
    view.row(|r| {
        if state.meal_day > 0 {
            r.button("Previous day", Operation::MealDay(-1));
        }
        r.label(&day.date);
        if state.meal_day + 1 < result.days.len() {
            r.button("Next day", Operation::MealDay(1));
        }
    });
    if state.config.meals.is_empty() {
        meal_portion(view, state, day, "Daily totals", 100);
    } else {
        for meal in &state.config.meals {
            meal_portion(view, state, day, &meal.name, meal.percent);
        }
    }
}

fn meal_portion(
    view: &mut Page,
    state: &DemeterCastle,
    day: &demeter::DaySummary,
    name: &str,
    percent: u8,
) {
    view.label(name);
    let share = f64::from(percent) / 100.0;
    for (id, grams) in day.foods_g.iter().filter(|(_, grams)| **grams > 1e-7) {
        view.label(format!(
            "{} — {:.1} g",
            food_label(state, id),
            grams * share
        ));
    }
    for (nutrient, amount) in &day.nutrients {
        view.label(format!(
            "{} — {:.2}",
            nutrient.replace('_', " "),
            amount * share
        ));
    }
}
