mod entry;
use super::*;
use ::simulation::{fixtures, scenario::Scenario};
use lince_life::karma::sim;
use lince_spaces::simulation::{Castle, Draft, Types};

const MAX_DRAFT_BYTES: usize = 3 * 1024 * 1024;

fn prepared(scenario: Scenario, current: bool) -> Draft {
    let through = scenario
        .start_ms
        .saturating_add(2 * 86_400_000)
        .min(scenario.end_ms);
    Draft {
        current_database: current,
        selected_cell: scenario
            .cells
            .first()
            .map(|c| c.name.clone())
            .unwrap_or_default(),
        through: chrono::DateTime::from_timestamp_millis(through)
            .map_or_else(|| through.to_string(), |d| d.to_rfc3339()),
        scenario: serde_json::to_string_pretty(&scenario).unwrap_or_default(),
        ..Default::default()
    }
}
fn preset(i: usize) -> Draft {
    prepared(
        match i {
            1 => fixtures::network(false),
            2 => fixtures::network(true),
            3 => fixtures::transfer::sale(),
            4 => fixtures::current_database(nucleus::execution::now().timestamp_millis()),
            _ => fixtures::daily(),
        },
        i == 4,
    )
}
fn instant(text: &str) -> Result<i64, String> {
    if let Ok(ms) = text.trim().parse() {
        return Ok(ms);
    }
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(text.trim()) {
        return Ok(d.timestamp_millis());
    }
    chrono::NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|d| d.and_utc().timestamp_millis())
        .ok_or_else(|| "Use an ISO date, UTC timestamp or Unix milliseconds".into())
}
const TYPES: Types = Types {
    preset,
    instant,
    uid: nucleus::new_uid,
    validate: |v| {
        serde_json::from_value::<Scenario>(v.clone())
            .map_err(|e| e.to_string())?
            .validate()
            .map_err(|e| e.to_string())
    },
    amount_text: |v| {
        serde_json::from_value::<nucleus::DecimalValue>(v.clone())
            .ok()
            .map(|d| d.canonical())
    },
    decimal: |s| {
        serde_json::to_value(nucleus::DecimalValue::parse_inferred(s).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    },
    share: |v| {
        let body = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
        nucleus::simulation::sharing::Shared::parse(&body)
            .ok_or("Choose public terms from a single Transfer revision")?;
        Ok(body)
    },
};
pub(crate) fn transfer(w: &mut World, request: lince_component_hosts::TransferSimulationRequest, apply: bool) -> Result<(), String> {
    let draft = entry::draft(request).map_err(|e| e.to_string())?;
    place(w, draft, apply)
}

fn place(w: &mut World, draft: Draft, apply: bool) -> Result<(), String> {
    let text = serde_json::to_string(&draft).map_err(|e| e.to_string())?;
    // A larger setting would reopen as the default scenario.
    if text.len() > MAX_DRAFT_BYTES {
        return Err("Choose a smaller simulation draft".into());
    }
    if !apply {
        return Ok(());
    }
    let item = NewItem {
        placement: new_placement(
            Content::Native {
                kind: SIMULATION.into(),
            },
            [32., 32.],
            SIMULATION_ENTRY.size,
            "Simulation",
        ),
        area: None,
        settings: vec![("simulation.castle".into(), Value::Text(text.into()))],
    };
    if !store::add(w, vec![item]) {
        return Err("The workspace could not queue this simulation draft".into());
    }
    Ok(())
}
pub(super) fn install(w: &mut World, uids: Arc<Mutex<Interner>>) {
    w.set_ext(Rc::new(lince_component_hosts::OpenSimulation(Rc::new(
        |w, body| {
            if body.len() > 1024 * 1024 {
                return;
            }
            let result = serde_json::from_str::<Scenario>(&body)
                .map_err(|e| e.to_string())
                .and_then(|s| {
                    s.validate().map_err(|e| e.to_string())?;
                    let current = s.cells.len() == 1
                        && s.cells[0].name == "current"
                        && s.cells[0].database.is_none();
                    Ok(prepared(s, current))
                });
            if let Err(e) = result.and_then(|d| place(w, d, true)) {
                w.notices.push(e.into());
            }
        },
    ))));
    w.set_ext(Rc::new(lince_component_hosts::TransferSimulation(Rc::new(
        |w, request| {
            if let Err(e) = transfer(w, request, true) {
                w.notices.push(e.into());
            }
        },
    ))));
    let event = w.rt.event_name(sim::OPEN_SIMULATION);
    let root = w.rt.root();
    w.within(root, |w| {
        w.listen(event, move |w, msg| {
            let mut draft = preset(4);
            if let Some(record) = msg.payload.downcast_ref::<u64>() {
                let ids = uids.lock().unwrap_or_else(PoisonError::into_inner);
                let source =
                    crate::workspace::active(w).and_then(|pid| crate::practice::source(w, pid));
                if ids.source(*record).map(|s| s.as_ref()) != source.as_deref() {
                    return;
                }
                let Some(uid) = ids.uid(*record) else { return };
                draft.record = uid.to_string();
            } else if msg.payload.downcast_ref::<ItemId>().is_none() {
                return;
            }
            if let Err(e) = place(w, draft, true) {
                w.notices.push(e.into());
            }
        })
    });
}
pub(super) fn declare(
    w: &mut World,
    item: ItemId,
    title: &str,
    saved: &[(Text, Value)],
    pid: Pid,
    ws: u8,
) {
    let draft = saved
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(t) if &**k == "simulation.castle" && t.len() <= MAX_DRAFT_BYTES => {
                serde_json::from_str::<Draft>(t).ok()
            }
            _ => None,
        })
        .unwrap_or_else(|| Draft {
            scenario: serde_json::to_string_pretty(&fixtures::daily()).unwrap_or_default(),
            ..Default::default()
        });
    let kept = w.kept_scope(item);
    let state = w.within(kept, |w| {
        let panel = Castle::new(w, item, draft, TYPES);
        crate::geist::simulation::register(w, item, &panel);
        panel
    });
    let wanted = w.rt.event_name(sim::SIMULATION_LIMITS_WANTED);
    let reply = w.rt.event_name(sim::SIMULATION_LIMITS);
    let c = state.clone();
    w.within(kept, |w| {
        w.listen(wanted, move |w, msg| {
            let Some(&token) = msg.payload.downcast_ref::<u64>() else {
                return;
            };
            let origin = (token >> 32) as ItemId;
            if !w.items.contains_key(&origin)
                || w.cell_source(origin) != w.cell_source(item)
                || crate::workspace::pid_of_stage(w, ws) != crate::workspace::active(w)
            {
                return;
            }
            let data = c.limits(token);
            w.emit(msg.origin, reply, Rc::new(data));
        })
    });
    w.add_item(item, title, state.builder());
    crate::saving::watch(
        w,
        item,
        pid,
        saved,
        Rc::new(move |_, _| {
            vec![(
                "simulation.castle".into(),
                Value::Text(state.snapshot().into()),
            )]
        }),
    );
}
