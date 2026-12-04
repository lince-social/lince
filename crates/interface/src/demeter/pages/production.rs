use super::*;
use nucleus::demeter::production::Template;

pub(super) fn production(view: &mut Page, state: &DemeterCastle) {
    field(
        view,
        state,
        "horizon",
        "Recurring demand projection (days; 365 is about 12 months)",
        state.config.horizon_days,
    );

    view.row(|r| {
        r.choice(
            "Buy everything at supermarket",
            Operation::SupermarketAll(true),
            state.config.buy_all,
        );
        r.choice(
            "Use individual acquisition choices",
            Operation::SupermarketAll(false),
            !state.config.buy_all,
        );
    });
    view.label(if state.config.buy_all {
        "Whole-plan supermarket override is enabled. Save and solve to replace pending work."
    } else {
        "Individual food acquisition choices are enabled."
    });
    for food in &state.config.foods {
        view.row(|r| {
            r.choice(
                food_label(state, &food.food),
                Operation::Select(food.food.clone()),
                state.selected_food.as_deref() == Some(food.food.as_str()),
            )
        });
    }
    if let Some(food) = &state.selected_food {
        view.label(format!("Production for {}", food_label(state, food)));

        let acquisition = state
            .config
            .foods
            .iter()
            .find(|f| &f.food == food)
            .map(|f| f.acquisition);
        view.row(|r| {
            for (label, mode) in [
                ("Buy this item", Acquisition::Buy),
                ("Grow this item", Acquisition::Grow),
            ] {
                r.choice(label, Operation::Acquire(mode), acquisition == Some(mode));
            }
        });
        let choice = state.config.production.iter().find(|c| &c.food == food);
        if let Some(templates) = state.catalog["templates"].as_array() {
            for item in templates.iter().filter(|item| {
                item["template"]["food_outputs"]
                    .as_array()
                    .is_none_or(|outputs| {
                        outputs.is_empty() || outputs.iter().any(|output| output == food)
                    })
            }) {
                if let Some(id) = item["uid"].as_str() {
                    view.row(|r| {
                        r.choice(
                            item["label"].as_str().unwrap_or(id),
                            Operation::Template(id.into()),
                            choice.is_some_and(|c| c.template == id),
                        )
                    });
                }
            }
        }
        if let Some(choice) = choice {
            let template = state
                .catalog
                .find(catalog::Rows::Templates, &choice.template)
                .and_then(|v| Template::deserialize(&v["template"]).ok());
            if let Some(template) = template {
                view.label(format!(
                    "{} — {}. {}",
                    template.species, template.method, template.assumption
                ));

                view.button(
                    "Production template and sources",
                    Operation::Reference(template.id),
                );
            }
            field(
                view,
                state,
                "production:start",
                "Establish on / existing establishment date",
                &choice.start_on,
            );
            field(
                view,
                state,
                "production:yield",
                "Confirmed output per unit per harvest (g)",
                number(choice.yield_override_g),
            );
            field(
                view,
                state,
                "production:lead",
                "Days from establishment to first harvest",
                choice
                    .lead_days_override
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            );
            field(
                view,
                state,
                "production:months",
                "Allowed establishment months (comma-separated)",
                choice
                    .season_months
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            );
            field(
                view,
                state,
                "production:usable",
                "Usable g per declared output g",
                choice.usable_yield,
            );
            field(
                view,
                state,
                "production:shelf",
                "Harvest shelf life (days)",
                choice.shelf_life_days,
            );
            field(
                view,
                state,
                "production:capacity",
                "Maximum simultaneous plants / animals (optional)",
                choice.max_units.map(|v| v.to_string()).unwrap_or_default(),
            );
            field(
                view,
                state,
                "production:existing",
                "Confirmed existing plant / animal count (optional)",
                choice
                    .existing_units
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            );
            field(
                view,
                state,
                "production:cost",
                "Declared cost per usable g in the plan currency",
                choice.cost_per_usable_g,
            );

            view.button(
                if choice.confirmed {
                    "Withdraw parameter confirmation"
                } else {
                    "Confirm local parameters"
                },
                Operation::ConfirmProduction,
            );
            view.label(
                if choice.confirmed {
                    "Parameters confirmed. Expected output stays separate from actual inventory."
                } else {
                    "Confirm or replace the example yield, season, timing, cost, and care capacity before use."
                },
            );

            view.button(
                if choice.supermarket_fallback {
                    "Disable supermarket fallback"
                } else {
                    "Allow supermarket fallback"
                },
                Operation::Fallback,
            );
            field(
                view,
                state,
                "resource:name",
                "Resource and unit (for example bed-m2)",
                "",
            );
            field(
                view,
                state,
                "resource:per",
                "Resource per plant / animal",
                "",
            );
            field(view, state, "resource:capacity", "Available resource", "");

            view.button("Add resource capacity", Operation::AddResource);
            for (name, per) in &choice.resources_per_unit {
                view.label(format!(
                    "{name}: {per} per unit; capacity {:?}",
                    choice.resource_capacity.get(name).map(ToString::to_string)
                ));

                view.button(
                    "Remove capacity constraint",
                    Operation::RemoveResource(name.clone()),
                );
            }
            view.label("An explicitly declared future harvest can supply meals only from its availability date. Confirm actual harvest weights before recording inventory.");
            field(
                view,
                state,
                "forecast:grams",
                "Forecast harvest usable grams",
                "",
            );
            field(view, state,
                "forecast:from",
                "Expected available date",
                demeter::date(&choice.start_on).ok().and_then(|at| {
                    let lead = choice.lead_days_override.or_else(|| state.catalog.find(catalog::Rows::Templates, &choice.template)?["template"]["first_harvest_days"].as_u64().and_then(|n| u32::try_from(n).ok())).unwrap_or(0);
                    at.checked_add_days(chrono::Days::new(u64::from(lead)))
                }).map(|at| at.to_string()).unwrap_or_else(|| choice.start_on.clone()),
            );
            field(
                view,
                state,
                "forecast:until",
                "Forecast expires on (optional)",
                "",
            );

            view.button("Add declared harvest forecast", Operation::AddForecast);
            for forecast in state
                .config
                .forecasts
                .iter()
                .filter(|f| &f.stock.food == food)
            {
                view.label(format!(
                    "Expected {} usable g from {}",
                    forecast.stock.usable_g, forecast.stock.available_on
                ));

                view.button(
                    "Remove forecast",
                    Operation::RemoveForecast(forecast.stock.id.clone()),
                );
            }
        }
    }

    view.row(|r| {
        r.button("Preview dated tasks", Operation::Preview);
        r.button("Accept reviewed tasks", Operation::Accept);
    });
    if let Some(projection) = &state.projection {
        for gap in &projection.gaps {
            view.label(gap);
        }
        for (food, date) in &projection.earliest_harvest {
            view.label(format!(
                "{} — earliest harvest {date}",
                food_label(state, food)
            ));
        }
        for (food, grams) in &projection.surplus_g {
            view.label(format!(
                "{} — unallocated expected output {grams:.1} g",
                food_label(state, food)
            ));
        }
        let pages = projection.tasks.len().div_ceil(100).max(1);
        let page = usize::from(state.task_page).min(pages - 1);
        view.label(format!(
            "{} proposed tasks — page {}/{pages}",
            projection.tasks.len(),
            page + 1
        ));
        for task in projection.tasks.iter().skip(page * 100).take(100) {
            view.label(format!(
                "{} — {} — {} {}",
                task.on, task.title, task.amount, task.unit
            ));
        }

        view.row(|r| {
            r.button("Previous tasks", Operation::TaskPage(-1));
            r.button("Next tasks", Operation::TaskPage(1));
        });
    }
    if !state.managed_tasks.is_empty() {
        let pages = state.managed_tasks.len().div_ceil(100).max(1);
        let page = usize::from(state.task_page).min(pages - 1);
        view.label("Accepted work: completed and started tasks are retained when pending work is replaced.");
        for item in state.managed_tasks.iter().skip(page * 100).take(100) {
            view.label(format!(
                "[{}] {} — {}",
                item["state"].as_str().unwrap_or_default(),
                item["task"]["on"].as_str().unwrap_or_default(),
                item["task"]["title"].as_str().unwrap_or_default()
            ));
        }
        view.label(format!("Accepted work — page {}/{pages}", page + 1));
        if state.projection.is_none() {
            view.row(|r| {
                r.button("Previous tasks", Operation::TaskPage(-1));
                r.button("Next tasks", Operation::TaskPage(1));
            });
        }
    }
}
