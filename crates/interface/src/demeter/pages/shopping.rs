use super::*;

pub(super) fn shopping(view: &mut Page, state: &DemeterCastle) {
    view.label("Shopping");
    if !state.config.auto_shopping {
        view.label("Publish shopping Needs automatically after each successful solve.");
        view.button("Enable live shopping", Operation::AutoShopping(true));
    } else {
        view.label("Solves update this shopping list. Completed or started Needs are preserved.");
        view.button("Turn off automatic updates", Operation::AutoShopping(false));
    }
    let reminder = state
        .shopping
        .as_ref()
        .and_then(|data| data["reminder"].as_str());
    if let Some(rule) = reminder {
        view.button(
            "Open Karma reminder",
            Operation::OpenShoppingRule(rule.into()),
        );
    } else if state.config.auto_shopping {
        let next = chrono::Local::now() + chrono::Duration::hours(1);
        let next_date = demeter::date(&state.config.start)
            .map_or(next.date_naive(), |start| start.max(next.date_naive()));
        field(
            view,
            state,
            "shopping:date",
            "First reminder date (YYYY-MM-DD)",
            next_date,
        );
        field(
            view,
            state,
            "shopping:time",
            "Local time (HH:MM)",
            next.format("%H:%M"),
        );

        view.button("Create Karma reminder", Operation::ShoppingReminder);
        view.label(
            format!(
                "Set a reminder every {} days. It reads the current list. Change the dates in Plan for your next food period.",
                state.config.days
            ),
        );
    }
    if state.changed || state.stale {
        view.label("The list reflects the last published solve.");
    }
    let Some(shopping) = &state.shopping else {
        return;
    };
    if shopping["query"].is_object() {
        view.button("Open live shopping Protein", Operation::OpenShoppingProtein);
    }
    let Some(rows) = shopping["rows"].as_array() else {
        return;
    };
    if rows.is_empty() {
        view.label("No outstanding shopping Needs.");
    }
    let pages = rows.len().div_ceil(30).max(1);
    let page = usize::from(state.task_page).min(pages - 1);
    for item in rows.iter().skip(page * 30).take(30) {
        if let (Some(uid), Some(head)) = (item["uid"].as_str(), item["head"].as_str()) {
            let quantity = item["quantity"].as_str().unwrap_or_default();
            let date = item["extension"]["task"]["on"].as_str().unwrap_or_default();
            view.row(|r| {
                r.label(format!(
                    "{head} — {} g   {date}",
                    quantity.trim_start_matches('-')
                ));
                r.button("Bought", Operation::CompleteShopping(uid.into()));
            });
        }
    }
    if pages > 1 {
        view.row(|r| {
            if page > 0 {
                r.button("Previous items", Operation::TaskPage(-1));
            }
            if page + 1 < pages {
                r.button("Next items", Operation::TaskPage(1));
            }
        });
    }
}
