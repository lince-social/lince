use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_life::castle::EDIT_SCHEDULE_SOURCE;
use lince_records::protein;
use serde_json::{Value as J, json};

const INVALID: &str = "Choose a valid Cell and Record query for the clock";
const CUSTOM: &str = "Custom schedule";

pub fn is_clock(w: &World, item: ItemId) -> bool {
    w.ext::<super::Installed>()
        .is_some_and(|i| i.life.castle_settings(w, item).is_some())
}

pub fn query_of(w: &World, item: ItemId) -> Option<Arc<str>> {
    let def = w.ext::<super::Installed>()?.life.castle_settings(w, item)?;
    let filters = serde_json::from_str::<J>(&def.source)
        .ok()
        .filter(J::is_array)
        .unwrap_or_else(|| json!([{ "all": [] }]));
    let mut query = protein::ProteinDef::new(0)
        .query
        .parse::<J>()
        .unwrap_or_else(|_| json!({ "source": "record" }));
    query["source"] = json!("record");
    query["where"] = filters;
    query["order"] = order_json(&def.order);
    Some(Arc::from(query.to_string()))
}

fn order_json(text: &str) -> J {
    let mut out = Vec::new();
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let mut words = part.split_whitespace();
        let key = words.next().unwrap_or_default();
        out.push(if words.next() == Some("asc") {
            json!({ "asc": key })
        } else {
            json!({ "desc": key })
        });
    }
    if out.is_empty() {
        out.push(json!({ "desc": "#task" }));
    }
    J::Array(out)
}

fn order_text(order: Option<&J>) -> String {
    let mut out = Vec::new();
    for rule in order.and_then(J::as_array).map_or(&[][..], Vec::as_slice) {
        for (way, word) in [("asc", "asc"), ("desc", "desc")] {
            if let Some(key) = rule
                .get(way)
                .and_then(J::as_str)
                .filter(|k| k.starts_with('#'))
            {
                out.push(format!("{key} {word}"));
            }
        }
    }
    out.join(", ")
}

pub fn source_of(query: &str) -> Result<(Arc<str>, Arc<str>, Arc<str>), &'static str> {
    let v = serde_json::from_str::<J>(query).map_err(|_| INVALID)?;
    if v.get("source").and_then(J::as_str) != Some("record") {
        return Err(INVALID);
    }
    let filters = v.get("where").cloned().unwrap_or(J::Null);
    let every = match &filters {
        J::Null => true,
        J::Array(list) => list.iter().all(|f| {
            f.get("all")
                .and_then(J::as_array)
                .is_some_and(Vec::is_empty)
        }),
        _ => return Err(INVALID),
    };
    let source: Arc<str> = if every {
        Arc::from("")
    } else {
        Arc::from(filters.to_string())
    };
    let name: Arc<str> = Arc::from(if every { "" } else { CUSTOM });
    Ok((source, Arc::from(order_text(v.get("order"))), name))
}

pub fn install(w: &mut World) {
    let root = w.rt.root();
    let (edit, edit_query, ran) = (
        w.rt.event_name(EDIT_SCHEDULE_SOURCE),
        w.rt.event_name(protein::EDIT_QUERY),
        w.rt.event_name(protein::QUERY_RUN),
    );
    w.within(root, |w| {
        w.listen(edit, move |w, msg| {
            if let Some(clock) = msg
                .payload
                .downcast_ref::<ItemId>()
                .copied()
                .filter(|c| is_clock(w, *c))
            {
                let at = w.rt.root();
                w.emit(at, edit_query, std::rc::Rc::new(clock));
            }
        });
        w.listen(ran, |w, msg| {
            let Some(run) = msg.payload.downcast_ref::<protein::QueryRun>() else {
                return;
            };
            if !is_clock(w, run.owner) {
                return;
            }
            let Some(installed) = w.ext::<super::Installed>() else {
                return;
            };
            match source_of(&run.query) {
                Ok((source, order, name)) => installed
                    .life
                    .set_castle_schedule(w, run.owner, source, order, name),
                Err(why) => installed.life.castle_say(w, run.owner, why),
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_query_becomes_the_clocks_filters_and_work_order() {
        let (source, order, name) = source_of(r##"{"source":"record","where":[{"all":[{"has":"#task"}]}],"order":[{"desc":"#task"},{"asc":"head"},{"asc":"#priority"}]}"##).expect("a Record query");
        assert_eq!(&*source, r##"[{"all":[{"has":"#task"}]}]"##);
        assert_eq!(
            &*order, "#task desc, #priority asc",
            "a sort that is not an assertion key is not a work order"
        );
        assert_eq!(&*name, CUSTOM);
        let (source, order, name) =
            source_of(r#"{"source":"record","where":[{"all":[]}],"order":[]}"#)
                .expect("a Record query");
        assert_eq!(
            (&*source, &*order, &*name),
            ("", "", ""),
            "no filter: every Record, the default order"
        );
        assert_eq!(source_of(r#"{"source":"calendar"}"#), Err(INVALID));
        assert_eq!(order_json(""), json!([{ "desc": "#task" }]));
        assert_eq!(
            order_json("#priority asc, #task desc"),
            json!([{ "asc": "#priority" }, { "desc": "#task" }])
        );
    }
}
