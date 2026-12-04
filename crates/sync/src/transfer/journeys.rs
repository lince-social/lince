use super::*;
use model::workspace::{Panel as JourneyPanel, Workflow, Workspace};

pub(super) fn mount(
    panel: &Rc<Panel>,
    w: &mut W,
    root: Node,
    snap: Signal<Value>,
    person: Signal<String>,
    selected: Signal<String>,
    draft: Signal<Value>,
    on: Signal<bool>,
    saved: Signal<Value>,
) {
    let panel = panel.clone();
    w.effect(move |w| {
        if !w.get(on) {
            return;
        }
        let data = w.get(snap);
        let who = w.get(person);
        let organ = string(&data["context"], "organ");
        if organ.is_empty() || who.is_empty() {
            return;
        }
        let scope = format!("{organ}/{who}");
        let mut state: Workspace = serde_json::from_value(w.get(saved))
            .ok()
            .filter(Workspace::valid)
            .unwrap_or_default();
        if !state.matches_scope(&scope) || state.workflow != Workflow::Transport {
            state.enter(&scope, &w.peek(selected).unwrap_or_default());
            w.set(saved, json!(state));
            return;
        }
        let all = rows(&data, "transfers");
        let available = state.rows(all, &who);
        let current = available.iter().find(|v| v["uid"] == state.selected);
        title(w, root, "Transport workspace");
        for (label, tab) in [
            ("Summary", JourneyPanel::Summary),
            ("Journeys", JourneyPanel::List),
            ("Journey details", JourneyPanel::Details),
            ("Journey options", JourneyPanel::Options),
            ("Route map", JourneyPanel::Map),
        ] {
            let mut next = state.clone();
            next.panel = tab;
            let value = json!(next);
            button(w, root, label, move |w| {
                if w.peek(draft).is_none_or(|v| v.is_null()) {
                    w.set(saved, value.clone());
                }
            });
        }
        let mut previous = state.clone();
        let back = previous.back();
        let back_state = json!(previous);
        button(w, root, "Back", move |w| {
            if w.peek(draft).is_some_and(|v| !v.is_null()) {
                return;
            }
            w.set(saved, back_state.clone());
            if let Some(id) = &back {
                w.set(selected, id.clone());
                w.set(on, false);
            }
        });
        match state.panel {
            JourneyPanel::Summary => note(
                w,
                root,
                &format!("{} journeys in this view", available.len()),
            ),
            JourneyPanel::List => {
                let mut next = state.clone();
                next.history = !state.history;
                next.page = 0;
                let history = json!(next);
                button(
                    w,
                    root,
                    if state.history {
                        "Active journeys"
                    } else {
                        "Show journey history"
                    },
                    move |w| w.set(saved, history.clone()),
                );
                for (name, delta) in [("Previous journeys", -1), ("More journeys", 1)] {
                    let mut next = state.clone();
                    next.page = next
                        .page
                        .saturating_add_signed(delta)
                        .min(available.len().saturating_sub(1) / 20);
                    let value = json!(next);
                    button(w, root, name, move |w| w.set(saved, value.clone()));
                }
                for row in available
                    .iter()
                    .skip(state.page.saturating_mul(20))
                    .take(20)
                {
                    let uid = string(row, "uid").to_owned();
                    let mut next = state.clone();
                    next.select(&uid);
                    let value = json!(next);
                    button(w, root, &model::title(row), move |w| {
                        w.set(selected, uid.clone());
                        w.set(saved, value.clone());
                    });
                }
            }
            JourneyPanel::Details => {
                if let Some(row) = current {
                    info(w, root, &row["journey"]);
                    info(w, root, &row["transport_capacity"]);
                }
            }
            JourneyPanel::Map => {
                if let Some(row) = current {
                    let records = Workspace::records(row);
                    button(w, root, "Open this route", move |w| {
                        if let Some(h) = w.ext::<lince_component_hosts::OpenMap>() {
                            (h.0)(
                                w,
                                lince_component_hosts::MapTarget {
                                    records: records.clone(),
                                    person: who.clone(),
                                    authority: None,
                                    invitation: None,
                                },
                            );
                        }
                    });
                }
            }
            JourneyPanel::Options => {
                if let Some(row) = current {
                    let record = model::transport::sharing_record(row, &who);
                    let uid = string(row, "uid");
                    super::super::location::record_panel(&panel, w, root, &record, &who, uid);
                }
            }
        }
    });
}
